//! Catalogue de nettoyage sûr, corbeille XDG FreeDesktop et journal d'audit.

use std::fs::{self, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::detectors::measure_dir_fs;
use crate::pacman::PacmanDb;

/// Niveau de prudence d'une action de nettoyage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SafetyLevel {
    Safe,
    Confirm,
    Info,
}

impl SafetyLevel {
    pub fn label_fr(self) -> &'static str {
        match self {
            Self::Safe => "Sûr",
            Self::Confirm => "À confirmer",
            Self::Info => "Information",
        }
    }
}

/// Identifiants fermés (whitelist) des actions de nettoyage autorisées.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CleanupActionId {
    PaccacheKeep2,
    AurCachePurge,
    JournalVacuum,
    CoredumpClean,
    CargoCleanProject,
    CargoGc,
    UserCacheTrash,
    FlatpakUnused,
    DockerPrune,
    PodmanPrune,
    PacmanOrphansRemove,
    SnapperDeleteOld,
    Qcow2Compact,
    TrashEmpty,
    MoveToTrash,
    RestartProcessInfo,
}

impl CleanupActionId {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::PaccacheKeep2 => "paccache_keep2",
            Self::AurCachePurge => "aur_cache_purge",
            Self::JournalVacuum => "journal_vacuum",
            Self::CoredumpClean => "coredump_clean",
            Self::CargoCleanProject => "cargo_clean_project",
            Self::CargoGc => "cargo_gc",
            Self::UserCacheTrash => "user_cache_trash",
            Self::FlatpakUnused => "flatpak_unused",
            Self::DockerPrune => "docker_prune",
            Self::PodmanPrune => "podman_prune",
            Self::PacmanOrphansRemove => "pacman_orphans_remove",
            Self::SnapperDeleteOld => "snapper_delete_old",
            Self::Qcow2Compact => "qcow2_compact",
            Self::TrashEmpty => "trash_empty",
            Self::MoveToTrash => "move_to_trash",
            Self::RestartProcessInfo => "restart_process_info",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim() {
            "paccache_keep2" => Some(Self::PaccacheKeep2),
            "aur_cache_purge" => Some(Self::AurCachePurge),
            "journal_vacuum" => Some(Self::JournalVacuum),
            "coredump_clean" => Some(Self::CoredumpClean),
            "cargo_clean_project" => Some(Self::CargoCleanProject),
            "cargo_gc" => Some(Self::CargoGc),
            "user_cache_trash" => Some(Self::UserCacheTrash),
            "flatpak_unused" => Some(Self::FlatpakUnused),
            "docker_prune" => Some(Self::DockerPrune),
            "podman_prune" => Some(Self::PodmanPrune),
            "pacman_orphans_remove" => Some(Self::PacmanOrphansRemove),
            "snapper_delete_old" => Some(Self::SnapperDeleteOld),
            "qcow2_compact" => Some(Self::Qcow2Compact),
            "trash_empty" => Some(Self::TrashEmpty),
            "move_to_trash" => Some(Self::MoveToTrash),
            "restart_process_info" => Some(Self::RestartProcessInfo),
            _ => None,
        }
    }

    /// Actions système sans chemin libre autorisées dans le helper root (`cendre-helper`).
    pub fn allowed_in_root_helper(self) -> bool {
        matches!(
            self,
            Self::PaccacheKeep2
                | Self::JournalVacuum
                | Self::CoredumpClean
                | Self::DockerPrune
                | Self::PacmanOrphansRemove
                | Self::SnapperDeleteOld
        )
    }
}

/// Description statique d'une entrée du catalogue de nettoyage.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CleanupActionSpec {
    pub id: CleanupActionId,
    pub id_str: String,
    pub title: String,
    pub description: String,
    pub safety: SafetyLevel,
    pub reversible: bool,
    pub requires_root: bool,
}

/// Paramètres d'une demande de simulation ou d'exécution.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CleanupRequest {
    pub action_id: String,
    pub path: Option<PathBuf>,
    pub keep_count: Option<u32>,
    pub permanent: bool,
}

/// Résultat d'une simulation à blanc (`--dry-run`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DryRunResult {
    pub action_id: String,
    pub title: String,
    pub exact_command: String,
    pub estimated_bytes: u64,
    pub safety: SafetyLevel,
    pub reversible: bool,
    pub requires_root: bool,
    pub active_process_warning: Option<String>,
    pub details: String,
}

/// Résultat d'une exécution réelle.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExecutionResult {
    pub action_id: String,
    pub exact_command: String,
    pub bytes_freed: u64,
    pub success: bool,
    pub message: String,
}

/// Entrée du journal d'actions (`~/.local/state/cendre/actions.log`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActionLogEntry {
    pub timestamp: String,
    pub action_id: String,
    pub command: String,
    pub dry_run: bool,
    pub bytes_freed: u64,
    pub success: bool,
    pub message: String,
}

/// Journal persistant des actions de nettoyage.
#[derive(Debug, Clone)]
pub struct ActionLog {
    pub path: PathBuf,
}

impl ActionLog {
    pub fn default_user() -> Self {
        let state_home = std::env::var_os("XDG_STATE_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")))
            .unwrap_or_else(|| PathBuf::from("/tmp"));
        Self {
            path: state_home.join("cendre/actions.log"),
        }
    }

    pub fn append(&self, entry: &ActionLogEntry) -> Result<()> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut f = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)?;
        let line = serde_json::to_string(entry)?;
        writeln!(f, "{line}")?;
        Ok(())
    }

    pub fn read_recent(&self, limit: usize) -> Vec<ActionLogEntry> {
        let Ok(file) = fs::File::open(&self.path) else {
            return Vec::new();
        };
        let reader = BufReader::new(file);
        let mut entries: Vec<ActionLogEntry> = reader
            .lines()
            .map_while(Result::ok)
            .filter_map(|l| serde_json::from_str::<ActionLogEntry>(&l).ok())
            .collect();
        if entries.len() > limit {
            entries = entries.split_off(entries.len() - limit);
        }
        entries.reverse();
        entries
    }
}

/// Vérifie qu'un chemin n'est pas protégé contre la suppression directe.
///
/// Refuse systématiquement :
/// - tout chemin relatif ou contenant `.` / `..`
/// - `/`, `/usr`, `/etc`, `/opt`, `/boot`, `/root`, `/bin`, `/sbin`, `/lib`, `/lib64`,
///   `/proc`, `/sys`, `/dev`, `/run`, `/var/lib`, `/.snapshots`, `/timeshift-btrfs`
/// - `/home` et le dossier d'un autre utilisateur (ou tout `/home` en tant que root)
/// - tout chemin dont un ancêtre (après résolution du parent sans suivre le dernier composant)
///   pointe vers une zone protégée ou appartient à un paquet pacman.
pub fn is_protected_path(path: &Path, pacman: &PacmanDb) -> bool {
    use std::path::Component;

    if !path.is_absolute() {
        return true;
    }

    for comp in path.components() {
        if matches!(comp, Component::ParentDir | Component::CurDir) {
            return true;
        }
    }

    if is_protected_lexical(path, pacman) {
        return true;
    }

    // Résoudre le parent existant le plus proche sans jamais canonicaliser le dernier composant.
    if let Some(parent) = path.parent() {
        let mut suffix_parts: Vec<&std::ffi::OsStr> = Vec::new();
        if let Some(name) = path.file_name() {
            suffix_parts.push(name);
        }
        let mut cur = Some(parent);
        while let Some(anc) = cur {
            if fs::symlink_metadata(anc).is_ok() {
                let Ok(canon_anc) = fs::canonicalize(anc) else {
                    return true;
                };
                let mut resolved = canon_anc;
                for part in suffix_parts.iter().rev() {
                    resolved.push(part);
                }
                if is_protected_lexical(&resolved, pacman) {
                    return true;
                }
                break;
            }
            if let Some(name) = anc.file_name() {
                suffix_parts.push(name);
            }
            cur = anc.parent();
        }
    }

    false
}

fn is_protected_lexical(path: &Path, pacman: &PacmanDb) -> bool {
    if path == Path::new("/") {
        return true;
    }

    let protected_prefixes = [
        "/usr",
        "/etc",
        "/opt",
        "/boot",
        "/root",
        "/bin",
        "/sbin",
        "/lib",
        "/lib64",
        "/proc",
        "/sys",
        "/dev",
        "/run",
        "/var/lib",
        "/.snapshots",
        "/timeshift-btrfs",
    ];
    for prefix in protected_prefixes {
        let p = Path::new(prefix);
        if path == p || path.starts_with(prefix) {
            return true;
        }
    }

    // Protéger /home lui-même, les dossiers des autres utilisateurs, et tout /home en root.
    if path == Path::new("/home") {
        return true;
    }
    if path.starts_with("/home") {
        let is_root = unsafe { libc::geteuid() } == 0;
        if is_root {
            return true;
        }
        if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
            if !home.starts_with("/home") || !path.starts_with(&home) || path == home {
                return true;
            }
        } else {
            return true;
        }
    }

    pacman.owner_of(path).is_some()
}

/// Vérifie si l'un des processus donnés tourne actuellement via `/proc/*/comm`.
pub fn is_process_running(names: &[&str]) -> bool {
    let Ok(entries) = fs::read_dir("/proc") else {
        return false;
    };
    for entry in entries.flatten() {
        let fname = entry.file_name();
        let Some(pid_str) = fname.to_str() else {
            continue;
        };
        if !pid_str.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        if let Ok(comm) = fs::read_to_string(entry.path().join("comm")) {
            let trimmed = comm.trim();
            if names.iter().any(|n| trimmed.eq_ignore_ascii_case(n)) {
                return true;
            }
        }
    }
    false
}

/// Déplace un fichier, lien symbolique ou dossier vers la corbeille XDG FreeDesktop (`files/` + `info/*.trashinfo`).
///
/// Ne canonicalise jamais le dernier composant : un lien symbolique est mis à la corbeille en tant que lien,
/// sans toucher à sa cible.
pub fn move_to_xdg_trash(path: &Path, trash_dir_override: Option<&Path>) -> Result<PathBuf> {
    use std::path::Component;

    if !path.is_absolute() {
        bail!("chemin relatif refusé : {}", path.display());
    }
    if path
        .components()
        .any(|c| matches!(c, Component::ParentDir | Component::CurDir))
    {
        bail!("composant . ou .. refusé : {}", path.display());
    }

    let meta = fs::symlink_metadata(path)
        .with_context(|| format!("chemin inexistant : {}", path.display()))?;

    // Résoudre uniquement le parent sans suivre le dernier composant.
    let parent = path
        .parent()
        .context("racine impossible à mettre à la corbeille")?;
    let file_name = path.file_name().context("nom de fichier manquant")?;
    let canon_parent = fs::canonicalize(parent)
        .with_context(|| format!("parent inaccessible : {}", parent.display()))?;
    let abs_path = canon_parent.join(file_name);

    let trash_root = match trash_dir_override {
        Some(dir) => dir.to_path_buf(),
        None => {
            let data_home = std::env::var_os("XDG_DATA_HOME")
                .map(PathBuf::from)
                .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
                .context("HOME / XDG_DATA_HOME introuvable")?;
            data_home.join("Trash")
        }
    };

    let files_dir = trash_root.join("files");
    let info_dir = trash_root.join("info");
    fs::create_dir_all(&files_dir)?;
    fs::create_dir_all(&info_dir)?;

    let base_name = abs_path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "item".to_string());

    let mut candidate_name = base_name.clone();
    let mut counter = 1u32;
    while files_dir.join(&candidate_name).exists()
        || fs::symlink_metadata(files_dir.join(&candidate_name)).is_ok()
        || info_dir
            .join(format!("{candidate_name}.trashinfo"))
            .exists()
    {
        candidate_name = format!("{base_name}.{counter}");
        counter += 1;
    }

    let dest_file = files_dir.join(&candidate_name);
    let dest_info = info_dir.join(format!("{candidate_name}.trashinfo"));
    let deletion_date = chrono::Local::now().format("%Y-%m-%dT%H:%M:%S");
    let info_content = format!(
        "[Trash Info]\nPath={}\nDeletionDate={}\n",
        percent_encode_trash_path(&abs_path),
        deletion_date
    );
    fs::write(&dest_info, info_content)?;

    if fs::rename(&abs_path, &dest_file).is_err() {
        // Repli si changement de système de fichiers (EXDEV).
        if meta.file_type().is_symlink() {
            let target = fs::read_link(&abs_path)?;
            std::os::unix::fs::symlink(target, &dest_file)?;
            fs::remove_file(&abs_path)?;
        } else if meta.is_dir() {
            copy_dir_recursive(&abs_path, &dest_file)?;
            fs::remove_dir_all(&abs_path)?;
        } else {
            fs::copy(&abs_path, &dest_file)?;
            fs::remove_file(&abs_path)?;
        }
    }

    Ok(dest_file)
}

fn percent_encode_trash_path(path: &Path) -> String {
    let s = path.to_string_lossy();
    let mut out = String::with_capacity(s.len());
    for b in s.as_bytes() {
        match *b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'/' | b'-' | b'_' | b'.' => {
                out.push(*b as char)
            }
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let p = entry.path();
        let target = dst.join(entry.file_name());
        if p.is_dir() {
            copy_dir_recursive(&p, &target)?;
        } else {
            fs::copy(&p, &target)?;
        }
    }
    Ok(())
}

/// Catalogue complet des actions de nettoyage sûres.
pub fn list_catalog() -> Vec<CleanupActionSpec> {
    vec![
        CleanupActionSpec {
            id: CleanupActionId::PaccacheKeep2,
            id_str: "paccache_keep2".into(),
            title: "Nettoyer le cache pacman".into(),
            description:
                "Conserve les 2 dernières versions et purge les paquets désinstallés (paccache)"
                    .into(),
            safety: SafetyLevel::Safe,
            reversible: false,
            requires_root: true,
        },
        CleanupActionSpec {
            id: CleanupActionId::AurCachePurge,
            id_str: "aur_cache_purge".into(),
            title: "Purger le cache de builds AUR".into(),
            description: "Nettoie les caches paru/yay".into(),
            safety: SafetyLevel::Safe,
            reversible: false,
            requires_root: false,
        },
        CleanupActionSpec {
            id: CleanupActionId::JournalVacuum,
            id_str: "journal_vacuum".into(),
            title: "Réduire le journal systemd à 500 Mio".into(),
            description: "Exécute journalctl --vacuum-size=500M".into(),
            safety: SafetyLevel::Safe,
            reversible: false,
            requires_root: true,
        },
        CleanupActionSpec {
            id: CleanupActionId::CoredumpClean,
            id_str: "coredump_clean".into(),
            title: "Supprimer les coredumps > 7 jours".into(),
            description: "Purge /var/lib/systemd/coredump anciens".into(),
            safety: SafetyLevel::Safe,
            reversible: false,
            requires_root: true,
        },
        CleanupActionSpec {
            id: CleanupActionId::CargoCleanProject,
            id_str: "cargo_clean_project".into(),
            title: "Nettoyer un target/ Cargo".into(),
            description: "Exécute cargo clean sur le projet cible ou l'envoie à la corbeille"
                .into(),
            safety: SafetyLevel::Safe,
            reversible: false,
            requires_root: false,
        },
        CleanupActionSpec {
            id: CleanupActionId::CargoGc,
            id_str: "cargo_gc".into(),
            title: "GC du cache global Cargo".into(),
            description: "Nettoie ~/.cargo/registry via cargo cache/gc".into(),
            safety: SafetyLevel::Safe,
            reversible: false,
            requires_root: false,
        },
        CleanupActionSpec {
            id: CleanupActionId::UserCacheTrash,
            id_str: "user_cache_trash".into(),
            title: "Mettre un cache utilisateur à la corbeille".into(),
            description: "Vérifie que l'application est fermée puis déplace vers la corbeille XDG"
                .into(),
            safety: SafetyLevel::Safe,
            reversible: true,
            requires_root: false,
        },
        CleanupActionSpec {
            id: CleanupActionId::FlatpakUnused,
            id_str: "flatpak_unused".into(),
            title: "Supprimer les runtimes Flatpak inutilisés".into(),
            description: "Exécute flatpak uninstall --unused -y".into(),
            safety: SafetyLevel::Confirm,
            reversible: false,
            requires_root: false,
        },
        CleanupActionSpec {
            id: CleanupActionId::DockerPrune,
            id_str: "docker_prune".into(),
            title: "Pruner Docker (images/build cache inutilisés)".into(),
            description: "Exécute docker system prune -f".into(),
            safety: SafetyLevel::Confirm,
            reversible: false,
            requires_root: true,
        },
        CleanupActionSpec {
            id: CleanupActionId::PodmanPrune,
            id_str: "podman_prune".into(),
            title: "Pruner Podman".into(),
            description: "Exécute podman system prune -f".into(),
            safety: SafetyLevel::Confirm,
            reversible: false,
            requires_root: false,
        },
        CleanupActionSpec {
            id: CleanupActionId::PacmanOrphansRemove,
            id_str: "pacman_orphans_remove".into(),
            title: "Désinstaller les paquets orphelins pacman".into(),
            description: "Exécute pacman -Rns sur les paquets orphelins détectés".into(),
            safety: SafetyLevel::Confirm,
            reversible: false,
            requires_root: true,
        },
        CleanupActionSpec {
            id: CleanupActionId::SnapperDeleteOld,
            id_str: "snapper_delete_old".into(),
            title: "Supprimer les anciens snapshots snapper".into(),
            description: "Supprime via snapper delete en gardant les N derniers".into(),
            safety: SafetyLevel::Confirm,
            reversible: false,
            requires_root: true,
        },
        CleanupActionSpec {
            id: CleanupActionId::Qcow2Compact,
            id_str: "qcow2_compact".into(),
            title: "Compacter une image qcow2".into(),
            description: "Compacte via qemu-img convert (VM arrêtée, copie conservée)".into(),
            safety: SafetyLevel::Confirm,
            reversible: true,
            requires_root: false,
        },
        CleanupActionSpec {
            id: CleanupActionId::TrashEmpty,
            id_str: "trash_empty".into(),
            title: "Vider la corbeille utilisateur".into(),
            description: "Supprime définitivement ~/.local/share/Trash/{files,info}".into(),
            safety: SafetyLevel::Confirm,
            reversible: false,
            requires_root: false,
        },
        CleanupActionSpec {
            id: CleanupActionId::MoveToTrash,
            id_str: "move_to_trash".into(),
            title: "Mettre un chemin marqué à la corbeille".into(),
            description: "Déplacement réversible vers la corbeille XDG (sauf --permanent)".into(),
            safety: SafetyLevel::Safe,
            reversible: true,
            requires_root: false,
        },
        CleanupActionSpec {
            id: CleanupActionId::RestartProcessInfo,
            id_str: "restart_process_info".into(),
            title: "Fichier supprimé encore ouvert (info)".into(),
            description: "Aucune suppression : redémarrer le processus qui tient le descripteur"
                .into(),
            safety: SafetyLevel::Info,
            reversible: true,
            requires_root: false,
        },
    ]
}

fn active_warning_for_path(path: Option<&Path>) -> Option<String> {
    let p = path?;
    let s = p.to_string_lossy().to_lowercase();
    if s.contains("mozilla") || s.contains("firefox") {
        if is_process_running(&["firefox", "firefox-esr", "firefox-bin"]) {
            return Some("Attention : Firefox est actuellement ouvert.".into());
        }
    } else if (s.contains("chromium") || s.contains("chrome"))
        && is_process_running(&["chromium", "chrome", "google-chrome"])
    {
        return Some("Attention : Chromium/Chrome est actuellement ouvert.".into());
    } else if s.contains("code") && is_process_running(&["code", "codium"]) {
        return Some("Attention : VS Code/Codium est actuellement ouvert.".into());
    }
    None
}

/// Simule une action (dry-run) et retourne la commande exacte + estimation.
pub fn simulate_action(req: &CleanupRequest, pacman: &PacmanDb) -> Result<DryRunResult> {
    let id = CleanupActionId::parse(&req.action_id)
        .with_context(|| format!("action non autorisée : {}", req.action_id))?;

    if let Some(p) = &req.path
        && id != CleanupActionId::RestartProcessInfo
        && is_protected_path(p, pacman)
    {
        bail!("chemin protégé par Cendre : {}", p.display());
    }

    let spec = list_catalog()
        .into_iter()
        .find(|s| s.id == id)
        .expect("spec présente");

    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"));

    let mut tool_warning: Option<String> = None;

    let (cmd, est, details) = match id {
        CleanupActionId::PaccacheKeep2 => {
            let dry = Command::new("paccache").args(["-d", "-k2"]).output();
            let details = match dry {
                Ok(o) => {
                    let stdout = String::from_utf8_lossy(&o.stdout).trim().to_string();
                    let stderr = String::from_utf8_lossy(&o.stderr).trim().to_string();
                    if !stdout.is_empty() {
                        stdout
                    } else if !stderr.is_empty() {
                        stderr
                    } else {
                        "Aucun ancien paquet supplémentaire à purger.".into()
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    tool_warning = Some(
                        "L'outil 'paccache' n'est pas installé. Installez-le avec : sudo pacman -S pacman-contrib"
                            .to_string(),
                    );
                    "Paquet requis : pacman-contrib (sudo pacman -S pacman-contrib)".into()
                }
                Err(e) => format!("Simulation paccache impossible : {e}"),
            };
            let (alloc, _, _) = measure_dir_fs(Path::new("/var/cache/pacman/pkg"));
            ("paccache -rk2 && paccache -ruk0".into(), alloc / 2, details)
        }
        CleanupActionId::AurCachePurge => {
            let paru = home.join(".cache/paru");
            let yay = home.join(".cache/yay");
            let est = measure_dir_fs(&paru).0 + measure_dir_fs(&yay).0;
            (
                "paru -Sccd / yay -Sc".into(),
                est,
                "Purge des caches AUR".into(),
            )
        }
        CleanupActionId::JournalVacuum => {
            let est = measure_dir_fs(Path::new("/var/log/journal"))
                .0
                .saturating_sub(500 * 1024 * 1024);
            (
                "journalctl --vacuum-size=500M".into(),
                est,
                "Conserve les 500 Mio les plus récents".into(),
            )
        }
        CleanupActionId::CoredumpClean => (
            "find /var/lib/systemd/coredump -type f -mtime +7 -delete".into(),
            measure_dir_fs(Path::new("/var/lib/systemd/coredump")).0,
            "Suppression des coredumps de plus de 7 jours".into(),
        ),
        CleanupActionId::CargoCleanProject => {
            let p = req.path.clone().unwrap_or_else(|| PathBuf::from("."));
            let manifest = if p.file_name().and_then(|n| n.to_str()) == Some("target") {
                p.parent().unwrap_or(&p).join("Cargo.toml")
            } else {
                p.join("Cargo.toml")
            };
            let est = measure_dir_fs(&p).0;
            let dry = Command::new("cargo")
                .args(["clean", "--dry-run", "--manifest-path"])
                .arg(&manifest)
                .output();
            let details = dry
                .map(|o| String::from_utf8_lossy(&o.stderr).into_owned())
                .unwrap_or_default();
            (
                format!("cargo clean --manifest-path {}", manifest.display()),
                est,
                details,
            )
        }
        CleanupActionId::CargoGc => {
            let reg = home.join(".cargo/registry");
            (
                "cargo cache -a / rustup toolchain list".into(),
                measure_dir_fs(&reg).0 / 3,
                "Nettoyage du cache cargo".into(),
            )
        }
        CleanupActionId::UserCacheTrash | CleanupActionId::MoveToTrash => {
            let p = req
                .path
                .clone()
                .context("un chemin cible est requis pour la corbeille")?;
            let est = measure_dir_fs(&p).0;
            let cmd = if req.permanent {
                format!("rm -rf {}", p.display())
            } else {
                format!("corbeille-xdg {}", p.display())
            };
            (cmd, est, format!("Cible : {}", p.display()))
        }
        CleanupActionId::FlatpakUnused => (
            "flatpak uninstall --unused -y".into(),
            0,
            "Supprime les runtimes Flatpak orphelins".into(),
        ),
        CleanupActionId::DockerPrune => (
            "docker system prune -f".into(),
            measure_dir_fs(Path::new("/var/lib/docker")).0 / 4,
            "Supprime conteneurs arrêtés, réseaux et images dangling".into(),
        ),
        CleanupActionId::PodmanPrune => (
            "podman system prune -f".into(),
            measure_dir_fs(&home.join(".local/share/containers/storage")).0 / 4,
            "Supprime conteneurs arrêtés et images inutilisées Podman".into(),
        ),
        CleanupActionId::PacmanOrphansRemove => {
            let orphans = pacman.find_orphans();
            let est: u64 = orphans.iter().map(|p| p.installed_size).sum();
            let names: Vec<&str> = orphans.iter().map(|p| p.name.as_str()).collect();
            (
                format!("pacman -Rns --noconfirm {}", names.join(" ")),
                est,
                format!("{} paquets orphelins", orphans.len()),
            )
        }
        CleanupActionId::SnapperDeleteOld => {
            let keep = req.keep_count.unwrap_or(5);
            (
                format!("snapper cleanup number (garder {keep})"),
                0,
                "Suppression via snapper uniquement".into(),
            )
        }
        CleanupActionId::Qcow2Compact => {
            let p = req
                .path
                .clone()
                .unwrap_or_else(|| PathBuf::from("vm.qcow2"));
            let compact = p.with_extension("compact.qcow2");
            (
                format!(
                    "qemu-img convert -O qcow2 -c {} {}",
                    p.display(),
                    compact.display()
                ),
                0,
                "Vérifiez que la VM est arrêtée ; l'original reste intact jusqu'à validation"
                    .into(),
            )
        }
        CleanupActionId::TrashEmpty => {
            let trash = home.join(".local/share/Trash");
            (
                format!(
                    "rm -rf {}/files/* {}/info/*",
                    trash.display(),
                    trash.display()
                ),
                measure_dir_fs(&trash).0,
                "Vidage définitif de la corbeille".into(),
            )
        }
        CleanupActionId::RestartProcessInfo => (
            "systemctl restart <service> (ou redémarrer l'application)".into(),
            0,
            "Action manuelle uniquement : l'espace sera libéré à la fermeture du descripteur"
                .into(),
        ),
    };

    Ok(DryRunResult {
        action_id: spec.id_str,
        title: spec.title,
        exact_command: cmd,
        estimated_bytes: est,
        safety: spec.safety,
        reversible: spec.reversible && !req.permanent,
        requires_root: spec.requires_root,
        active_process_warning: tool_warning
            .or_else(|| active_warning_for_path(req.path.as_deref())),
        details,
    })
}

/// Exécute une action whitelistée et enregistre son résultat dans `ActionLog`.
pub fn execute_action(
    req: &CleanupRequest,
    pacman: &PacmanDb,
    log: &ActionLog,
) -> Result<ExecutionResult> {
    let sim = simulate_action(req, pacman)?;
    if sim.active_process_warning.is_some() {
        let msg = sim
            .active_process_warning
            .clone()
            .unwrap_or_else(|| "Processus actif".into());
        let _ = log.append(&ActionLogEntry {
            timestamp: chrono::Utc::now().to_rfc3339(),
            action_id: sim.action_id.clone(),
            command: sim.exact_command.clone(),
            dry_run: false,
            bytes_freed: 0,
            success: false,
            message: msg.clone(),
        });
        bail!("{msg}");
    }

    let id = CleanupActionId::parse(&req.action_id).expect("validé par simulate_action");
    let res = match id {
        CleanupActionId::UserCacheTrash | CleanupActionId::MoveToTrash => {
            let p = req.path.as_ref().context("chemin cible manquant")?;
            if is_protected_path(p, pacman) {
                bail!("chemin protégé : {}", p.display());
            }
            let size = measure_dir_fs(p).0;
            if req.permanent {
                if p.is_dir() {
                    fs::remove_dir_all(p)?;
                } else {
                    fs::remove_file(p)?;
                }
                ExecutionResult {
                    action_id: sim.action_id.clone(),
                    exact_command: sim.exact_command.clone(),
                    bytes_freed: size,
                    success: true,
                    message: format!("Supprimé définitivement : {}", p.display()),
                }
            } else {
                let trashed = move_to_xdg_trash(p, None)?;
                ExecutionResult {
                    action_id: sim.action_id.clone(),
                    exact_command: sim.exact_command.clone(),
                    bytes_freed: size,
                    success: true,
                    message: format!("Déplacé vers la corbeille : {}", trashed.display()),
                }
            }
        }
        CleanupActionId::TrashEmpty => {
            let home = std::env::var_os("HOME")
                .map(PathBuf::from)
                .context("HOME introuvable")?;
            let trash = home.join(".local/share/Trash");
            let size = measure_dir_fs(&trash).0;
            for sub in ["files", "info"] {
                let dir = trash.join(sub);
                if dir.is_dir() {
                    for entry in fs::read_dir(&dir)? {
                        let p = entry?.path();
                        if p.is_dir() {
                            fs::remove_dir_all(p)?;
                        } else {
                            fs::remove_file(p)?;
                        }
                    }
                }
            }
            ExecutionResult {
                action_id: sim.action_id.clone(),
                exact_command: sim.exact_command.clone(),
                bytes_freed: size,
                success: true,
                message: "Corbeille vidée".into(),
            }
        }
        CleanupActionId::PaccacheKeep2 => {
            let pkg_dir = Path::new("/var/cache/pacman/pkg");
            let before = measure_dir_fs(pkg_dir).0;
            let r1 = run_cmd("paccache", &["-rk2"])?;
            let r2 = run_cmd("paccache", &["-ruk0"])?;
            let after = measure_dir_fs(pkg_dir).0;
            ExecutionResult {
                action_id: sim.action_id.clone(),
                exact_command: sim.exact_command.clone(),
                bytes_freed: before.saturating_sub(after),
                success: r1.0 && r2.0,
                message: format!("{}\n{}", r1.1, r2.1).trim().to_string(),
            }
        }
        CleanupActionId::JournalVacuum => {
            let (ok, msg) = run_cmd("journalctl", &["--vacuum-size=500M"])?;
            ExecutionResult {
                action_id: sim.action_id.clone(),
                exact_command: sim.exact_command.clone(),
                bytes_freed: if ok { sim.estimated_bytes } else { 0 },
                success: ok,
                message: msg,
            }
        }
        CleanupActionId::CargoCleanProject => {
            let p = req.path.as_ref().context("chemin cible manquant")?;
            let manifest = if p.file_name().and_then(|n| n.to_str()) == Some("target") {
                p.parent().unwrap_or(p).join("Cargo.toml")
            } else {
                p.join("Cargo.toml")
            };
            let before = measure_dir_fs(p).0;
            let (ok, msg) = run_cmd(
                "cargo",
                &["clean", "--manifest-path", &manifest.to_string_lossy()],
            )?;
            let after = measure_dir_fs(p).0;
            ExecutionResult {
                action_id: sim.action_id.clone(),
                exact_command: sim.exact_command.clone(),
                bytes_freed: before.saturating_sub(after),
                success: ok,
                message: msg,
            }
        }
        CleanupActionId::FlatpakUnused => {
            let (ok, msg) = run_cmd("flatpak", &["uninstall", "--unused", "-y"])?;
            ExecutionResult {
                action_id: sim.action_id.clone(),
                exact_command: sim.exact_command.clone(),
                bytes_freed: 0,
                success: ok,
                message: msg,
            }
        }
        CleanupActionId::DockerPrune => {
            let (ok, msg) = run_cmd("docker", &["system", "prune", "-f"])?;
            ExecutionResult {
                action_id: sim.action_id.clone(),
                exact_command: sim.exact_command.clone(),
                bytes_freed: if ok { sim.estimated_bytes } else { 0 },
                success: ok,
                message: msg,
            }
        }
        CleanupActionId::PodmanPrune => {
            let (ok, msg) = run_cmd("podman", &["system", "prune", "-f"])?;
            ExecutionResult {
                action_id: sim.action_id.clone(),
                exact_command: sim.exact_command.clone(),
                bytes_freed: if ok { sim.estimated_bytes } else { 0 },
                success: ok,
                message: msg,
            }
        }
        CleanupActionId::PacmanOrphansRemove => {
            let orphans = pacman.find_orphans();
            if orphans.is_empty() {
                ExecutionResult {
                    action_id: sim.action_id.clone(),
                    exact_command: sim.exact_command.clone(),
                    bytes_freed: 0,
                    success: true,
                    message: "Aucun paquet orphelin".into(),
                }
            } else {
                let mut args = vec!["-Rns", "--noconfirm"];
                let names: Vec<&str> = orphans.iter().map(|p| p.name.as_str()).collect();
                args.extend(names);
                let (ok, msg) = run_cmd("pacman", &args)?;
                ExecutionResult {
                    action_id: sim.action_id.clone(),
                    exact_command: sim.exact_command.clone(),
                    bytes_freed: if ok { sim.estimated_bytes } else { 0 },
                    success: ok,
                    message: msg,
                }
            }
        }
        CleanupActionId::SnapperDeleteOld => {
            let (ok, msg) = run_cmd("snapper", &["cleanup", "number"])?;
            ExecutionResult {
                action_id: sim.action_id.clone(),
                exact_command: sim.exact_command.clone(),
                bytes_freed: 0,
                success: ok,
                message: msg,
            }
        }
        CleanupActionId::RestartProcessInfo => ExecutionResult {
            action_id: sim.action_id.clone(),
            exact_command: sim.exact_command.clone(),
            bytes_freed: 0,
            success: true,
            message: sim.details,
        },
        CleanupActionId::AurCachePurge => {
            let (ok, msg) = run_cmd("paru", &["-Sccd", "--noconfirm"])
                .or_else(|_| run_cmd("yay", &["-Sc", "--noconfirm"]))?;
            ExecutionResult {
                action_id: sim.action_id.clone(),
                exact_command: sim.exact_command.clone(),
                bytes_freed: if ok { sim.estimated_bytes } else { 0 },
                success: ok,
                message: msg,
            }
        }
        CleanupActionId::CoredumpClean => {
            let dir = Path::new("/var/lib/systemd/coredump");
            let mut freed = 0u64;
            if dir.is_dir() {
                let cutoff =
                    std::time::SystemTime::now() - std::time::Duration::from_secs(7 * 24 * 3600);
                for entry in fs::read_dir(dir)? {
                    let p = entry?.path();
                    if let Ok(meta) = fs::metadata(&p)
                        && meta.is_file()
                        && meta.modified().is_ok_and(|m| m < cutoff)
                    {
                        let sz = measure_dir_fs(&p).0;
                        if fs::remove_file(&p).is_ok() {
                            freed = freed.saturating_add(sz);
                        }
                    }
                }
            }
            ExecutionResult {
                action_id: sim.action_id.clone(),
                exact_command: sim.exact_command.clone(),
                bytes_freed: freed,
                success: true,
                message: "Coredumps > 7 jours nettoyés".into(),
            }
        }
        CleanupActionId::CargoGc => {
            let (ok, msg) = run_cmd("cargo", &["cache", "-a"])?;
            ExecutionResult {
                action_id: sim.action_id.clone(),
                exact_command: sim.exact_command.clone(),
                bytes_freed: if ok { sim.estimated_bytes } else { 0 },
                success: ok,
                message: msg,
            }
        }
        CleanupActionId::Qcow2Compact => {
            let p = req.path.as_ref().context("chemin qcow2 manquant")?;
            let compact = p.with_extension("compact.qcow2");
            let (ok, msg) = run_cmd(
                "qemu-img",
                &[
                    "convert",
                    "-O",
                    "qcow2",
                    "-c",
                    &p.to_string_lossy(),
                    &compact.to_string_lossy(),
                ],
            )?;
            ExecutionResult {
                action_id: sim.action_id.clone(),
                exact_command: sim.exact_command.clone(),
                bytes_freed: 0,
                success: ok,
                message: msg,
            }
        }
    };

    log.append(&ActionLogEntry {
        timestamp: chrono::Utc::now().to_rfc3339(),
        action_id: res.action_id.clone(),
        command: res.exact_command.clone(),
        dry_run: false,
        bytes_freed: res.bytes_freed,
        success: res.success,
        message: res.message.clone(),
    })?;

    Ok(res)
}

fn missing_tool_package(program: &str) -> Option<&'static str> {
    match program {
        "paccache" => Some("pacman-contrib"),
        "snapper" => Some("snapper"),
        "docker" => Some("docker"),
        "podman" => Some("podman"),
        "flatpak" => Some("flatpak"),
        "qemu-img" => Some("qemu-img"),
        _ => None,
    }
}

fn run_cmd(program: &str, args: &[&str]) -> Result<(bool, String)> {
    let out = match Command::new(program).args(args).output() {
        Ok(o) => o,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            if let Some(pkg) = missing_tool_package(program) {
                bail!(
                    "outil '{program}' introuvable : installez le paquet '{pkg}' (sudo pacman -S {pkg})"
                );
            }
            bail!("outil '{program}' introuvable dans PATH");
        }
        Err(e) => {
            return Err(e).with_context(|| format!("impossible d'exécuter {program}"));
        }
    };
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    let msg = format!("{stdout}\n{stderr}").trim().to_string();
    Ok((out.status.success(), msg))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protected_paths_are_rejected() {
        let tmp = tempfile::tempdir().unwrap();
        let pacman_dir = tmp.path().join("pacman");
        fs::create_dir_all(pacman_dir.join("bash-5.2-1")).unwrap();
        fs::write(
            pacman_dir.join("bash-5.2-1/desc"),
            "%NAME%\nbash\n%VERSION%\n5.2-1\n",
        )
        .unwrap();
        let pkg_file = tmp.path().join("owned_by_pkg");
        fs::write(&pkg_file, b"bin").unwrap();
        let rel_pkg = pkg_file
            .to_string_lossy()
            .trim_start_matches('/')
            .to_string();
        fs::write(
            pacman_dir.join("bash-5.2-1/files"),
            format!("%FILES%\n{rel_pkg}\n"),
        )
        .unwrap();
        let db = PacmanDb::load_from(&pacman_dir);

        assert!(is_protected_path(Path::new("/"), &db));
        assert!(is_protected_path(Path::new("/usr/bin/ls"), &db));
        assert!(is_protected_path(Path::new("/etc/fstab"), &db));
        assert!(is_protected_path(Path::new("/boot/vmlinuz-linux"), &db));
        assert!(is_protected_path(Path::new("/root/.bashrc"), &db));
        assert!(is_protected_path(Path::new("/var/lib/pacman/local"), &db));
        assert!(is_protected_path(
            Path::new("/.snapshots/1/snapshot/etc"),
            &db
        ));
        // Contournement via .. et chemins relatifs
        assert!(is_protected_path(
            Path::new("/home/x/../../etc/shadow"),
            &db
        ));
        assert!(is_protected_path(Path::new("relative/path"), &db));
        assert!(is_protected_path(
            Path::new("/home/autre_utilisateur/secret"),
            &db
        ));
        // Ancêtre lien symbolique pointant vers /etc
        let sym_etc = tmp.path().join("sym_etc");
        std::os::unix::fs::symlink("/etc", &sym_etc).unwrap();
        assert!(is_protected_path(&sym_etc.join("shadow"), &db));
        // Fichier possédé par un paquet pacman
        assert!(is_protected_path(&pkg_file, &db));
        // Chemin légitime sous /tmp autorisé
        let ok_cache = tmp.path().join("user_cache/mesa");
        fs::create_dir_all(&ok_cache).unwrap();
        assert!(!is_protected_path(&ok_cache, &db));
    }

    #[test]
    fn xdg_trash_creates_trashinfo_and_moves_file() {
        let tmp = tempfile::tempdir().unwrap();
        let trash = tmp.path().join("Trash");
        let file = tmp.path().join("old cache.bin");
        fs::write(&file, b"hello").unwrap();

        let dest = move_to_xdg_trash(&file, Some(&trash)).unwrap();
        assert!(!file.exists());
        assert!(dest.exists());
        let info = fs::read_to_string(trash.join("info/old cache.bin.trashinfo")).unwrap();
        assert!(info.contains("[Trash Info]"));
        assert!(info.contains("%20"));
    }

    #[test]
    fn xdg_trash_moves_symlink_without_touching_target() {
        let tmp = tempfile::tempdir().unwrap();
        let trash = tmp.path().join("Trash");
        let project_dir = tmp.path().join("braise_project");
        fs::create_dir_all(&project_dir).unwrap();
        let target_file = project_dir.join("Cargo.toml");
        fs::write(&target_file, b"[package]\nname = \"braise\"\n").unwrap();

        let symlink_in_cache = tmp.path().join("cache_link");
        std::os::unix::fs::symlink(&target_file, &symlink_in_cache).unwrap();

        let dest = move_to_xdg_trash(&symlink_in_cache, Some(&trash)).unwrap();
        assert!(
            fs::symlink_metadata(&symlink_in_cache).is_err(),
            "le lien doit avoir été déplacé"
        );
        assert!(
            fs::symlink_metadata(&dest)
                .unwrap()
                .file_type()
                .is_symlink(),
            "l'objet dans la corbeille doit être le lien symbolique"
        );
        assert!(target_file.exists(), "la cible du lien doit rester intacte");
    }

    #[test]
    fn action_log_and_simulation_catalog_work() {
        let tmp = tempfile::tempdir().unwrap();
        let log = ActionLog {
            path: tmp.path().join("actions.log"),
        };
        log.append(&ActionLogEntry {
            timestamp: "2026-12-17T16:00:00Z".into(),
            action_id: "trash_empty".into(),
            command: "rm -rf ...".into(),
            dry_run: false,
            bytes_freed: 1024,
            success: true,
            message: "ok".into(),
        })
        .unwrap();
        assert_eq!(log.read_recent(10).len(), 1);

        let db = PacmanDb::default();
        assert_eq!(list_catalog().len(), 16);
        let sim = simulate_action(
            &CleanupRequest {
                action_id: "journal_vacuum".into(),
                ..Default::default()
            },
            &db,
        )
        .unwrap();
        assert!(sim.exact_command.contains("journalctl"));
        assert!(
            simulate_action(
                &CleanupRequest {
                    action_id: "rm_rf_root".into(),
                    ..Default::default()
                },
                &db,
            )
            .is_err()
        );
    }

    #[test]
    fn missing_tool_errors_and_package_hints_are_explicit() {
        assert_eq!(missing_tool_package("paccache"), Some("pacman-contrib"));
        let err = run_cmd("cendre_nonexistent_tool_xyz", &[]).unwrap_err();
        assert!(err.to_string().contains("introuvable"));
    }
}
