//! Nettoyage sûr : simulation et exécution des actions du catalogue.

mod audit;
mod catalog;
mod protect;
mod trash;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::detectors::measure_dir_fs;
use crate::pacman::PacmanDb;

pub use audit::{ActionLog, ActionLogEntry};
pub use catalog::{CleanupActionId, CleanupActionSpec, SafetyLevel, list_catalog};
pub use protect::{is_process_running, is_protected_path};
pub use trash::move_to_xdg_trash;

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
