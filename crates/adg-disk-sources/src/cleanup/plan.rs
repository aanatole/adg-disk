//! Plan d'exécution typé des actions de nettoyage macOS.

use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime};

use adg_disk_core::{format_bytes, parse_size};
use anyhow::{Context, Result, bail};

use super::CleanupRequest;
use super::catalog::CleanupActionId;
use super::protect::{active_warning_for_path, is_protected_path};
use super::trash::{empty_trash, home_trash_dir, move_to_trash, remove_any};
use crate::apps::AppRegistry;
use crate::detectors::measure_dir_fs;

const CRASH_REPORTS_MAX_AGE: Duration = Duration::from_secs(7 * 24 * 3600);
const USER_LOGS_MAX_AGE: Duration = Duration::from_secs(30 * 24 * 3600);
const TM_THIN_BYTES: &str = "10000000000";

/// Commande externe et ses arguments, sans interprétation par un shell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct CommandSpec {
    pub program: &'static str,
    pub args: Vec<OsString>,
}

impl CommandSpec {
    pub(super) fn new<I, S>(program: &'static str, args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<OsString>,
    {
        Self {
            program,
            args: args.into_iter().map(Into::into).collect(),
        }
    }

    fn run(&self) -> Result<(bool, String)> {
        let out = Command::new(self.program)
            .args(&self.args)
            .output()
            .with_context(|| format!("impossible d'exécuter {}", self.program))?;
        let stdout = String::from_utf8_lossy(&out.stdout);
        let stderr = String::from_utf8_lossy(&out.stderr);
        let message = format!("{}\n{}", stdout.trim(), stderr.trim());
        Ok((out.status.success(), message.trim().to_string()))
    }
}

impl fmt::Display for CommandSpec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.program)?;
        for arg in &self.args {
            write!(f, " {}", shell_quote(arg))?;
        }
        Ok(())
    }
}

/// Opération unique affichée en simulation puis exécutée à l'identique.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Operation {
    Commands(Vec<CommandSpec>),
    MoveToTrash(PathBuf),
    Delete(PathBuf),
    EmptyDirContents(PathBuf),
    EmptyTrash(PathBuf),
    PurgeOlderThan { dir: PathBuf, max_age: Duration },
    Nothing(&'static str),
}

impl fmt::Display for Operation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Commands(commands) => {
                for (idx, command) in commands.iter().enumerate() {
                    if idx > 0 {
                        f.write_str(" && ")?;
                    }
                    write!(f, "{command}")?;
                }
                Ok(())
            }
            Self::MoveToTrash(path) => write!(f, "corbeille-macos {}", shell_quote(path)),
            Self::Delete(path) => write!(f, "rm -rf {}", shell_quote(path)),
            Self::EmptyDirContents(path) => write!(f, "rm -rf {}/*", shell_quote(path)),
            Self::EmptyTrash(trash) => write!(f, "rm -rf {}/*", shell_quote(trash)),
            Self::PurgeOlderThan { dir, max_age } => {
                let days = max_age.as_secs() / (24 * 3600);
                write!(
                    f,
                    "find {} -type f -mtime +{days} -delete",
                    shell_quote(dir)
                )
            }
            Self::Nothing(message) => write!(f, "aucune commande ({message})"),
        }
    }
}

/// Résultat brut d'un plan exécuté.
pub(super) struct Outcome {
    pub success: bool,
    pub bytes_freed: Option<u64>,
    pub message: String,
}

/// Plan validé d'une demande de nettoyage.
pub(super) struct ActionPlan {
    id: CleanupActionId,
    pub operation: Operation,
    measured: Option<PathBuf>,
    details: String,
    pub blocker: Option<String>,
}

impl ActionPlan {
    pub fn build(id: CleanupActionId, req: &CleanupRequest, apps: &AppRegistry) -> Result<Self> {
        let target = if id.takes_path() {
            let path = req
                .path
                .as_deref()
                .with_context(|| format!("un chemin cible est requis pour {}", id.as_str()))?;
            if is_protected_path(path, apps) {
                bail!("chemin protégé par adg-disk : {}", path.display());
            }
            Some(path)
        } else {
            None
        };

        let mut plan = Self::describe(id, req, target)?;
        plan.blocker = plan
            .missing_tool()
            .or_else(|| target.and_then(active_warning_for_path));
        Ok(plan)
    }

    fn describe(id: CleanupActionId, req: &CleanupRequest, target: Option<&Path>) -> Result<Self> {
        let commands = Operation::Commands;
        let single = |program, args: &[&str]| {
            Operation::Commands(vec![CommandSpec::new(program, args.iter().copied())])
        };
        let target_path = || target.map(Path::to_path_buf).unwrap_or_default();

        let (operation, measured, details): (Operation, Option<PathBuf>, String) = match id {
            CleanupActionId::XcodeDerivedDataClean => {
                let dd = home_dir()?.join("Library/Developer/Xcode/DerivedData");
                (
                    Operation::EmptyDirContents(dd.clone()),
                    Some(dd),
                    "Vide les artefacts compilés de Xcode DerivedData".into(),
                )
            }
            CleanupActionId::XcodeSimulatorsPrune => (
                single("xcrun", &["simctl", "delete", "unavailable"]),
                Some(home_dir()?.join("Library/Developer/CoreSimulator/Devices")),
                "Supprime les simulateurs iOS/watchOS/tvOS indisponibles".into(),
            ),
            CleanupActionId::BrewCleanup => (
                single("brew", &["cleanup", "--prune=all"]),
                Some(home_dir()?.join("Library/Caches/Homebrew")),
                "Supprime les archives et anciennes versions Homebrew en cache".into(),
            ),
            CleanupActionId::BrewAutoremove => (
                single("brew", &["autoremove"]),
                None,
                "Désinstalle les dépendances Homebrew qui ne sont plus requises".into(),
            ),
            CleanupActionId::TimeMachineThin => (
                single("tmutil", &["thinlocalsnapshots", "/", TM_THIN_BYTES, "4"]),
                None,
                "Demande à macOS de purger les snapshots locaux Time Machine (10 Go cible)".into(),
            ),
            CleanupActionId::CrashReportsClean => {
                let dir = home_dir()?.join("Library/Logs/DiagnosticReports");
                (
                    Operation::PurgeOlderThan {
                        dir: dir.clone(),
                        max_age: CRASH_REPORTS_MAX_AGE,
                    },
                    Some(dir),
                    "Supprime les rapports de plantage (.ips/.crash/.diag) de plus de 7 jours"
                        .into(),
                )
            }
            CleanupActionId::UserLogsClean => {
                let dir = home_dir()?.join("Library/Logs");
                (
                    Operation::PurgeOlderThan {
                        dir: dir.clone(),
                        max_age: USER_LOGS_MAX_AGE,
                    },
                    Some(dir),
                    "Supprime les fichiers journaux de plus de 30 jours dans ~/Library/Logs".into(),
                )
            }
            CleanupActionId::CargoCleanProject => {
                let path = target_path();
                let project = match path.parent() {
                    Some(parent) if path.ends_with("target") => parent,
                    _ => &path,
                };
                let manifest = project.join("Cargo.toml");
                (
                    commands(vec![CommandSpec::new(
                        "cargo",
                        [
                            OsString::from("clean"),
                            "--manifest-path".into(),
                            manifest.into(),
                        ],
                    )]),
                    Some(path),
                    "Supprime les artefacts de compilation Rust du projet".into(),
                )
            }
            CleanupActionId::CargoGc => (
                single("cargo-cache", &["cache", "-a"]),
                Some(home_dir()?.join(".cargo/registry")),
                "Nettoie le cache global Cargo".into(),
            ),
            CleanupActionId::UserCacheTrash | CleanupActionId::MoveToTrash => {
                let path = target_path();
                let (operation, details) = if req.permanent {
                    (
                        Operation::Delete(path),
                        "Suppression définitive sans retour",
                    )
                } else {
                    (
                        Operation::MoveToTrash(path),
                        "L'espace n'est récupéré qu'au vidage de la Corbeille",
                    )
                };
                (
                    operation,
                    target.map(Path::to_path_buf),
                    details.to_string(),
                )
            }
            CleanupActionId::DockerPrune => (
                commands(vec![
                    CommandSpec::new("docker", ["system", "prune", "-f"]),
                    CommandSpec::new("docker", ["builder", "prune", "-f"]),
                ]),
                None,
                "Supprime conteneurs arrêtés, images orphelines et cache de build Docker".into(),
            ),
            CleanupActionId::PodmanPrune => (
                single("podman", &["system", "prune", "-f"]),
                None,
                "Supprime les images et conteneurs Podman inutilisés".into(),
            ),
            CleanupActionId::Qcow2Compact => {
                let path = target_path();
                let compact = path.with_extension("compact.qcow2");
                (
                    commands(vec![CommandSpec::new(
                        "qemu-img",
                        [
                            OsString::from("convert"),
                            "-O".into(),
                            "qcow2".into(),
                            "-c".into(),
                            path.clone().into(),
                            compact.into(),
                        ],
                    )]),
                    None,
                    "Crée une copie compactée de l'image disque (la source reste intacte)".into(),
                )
            }
            CleanupActionId::TrashEmpty => {
                let trash = home_trash_dir()?;
                (
                    Operation::EmptyTrash(trash.clone()),
                    Some(trash),
                    "Vide définitivement la Corbeille personnelle (~/.Trash)".into(),
                )
            }
            CleanupActionId::RestartProcessInfo => (
                Operation::Nothing("redémarrez l'application indiquée par `adg-disk open-deleted`"),
                None,
                "Les fichiers supprimés encore ouverts sont libérés à la fermeture du processus"
                    .into(),
            ),
        };

        Ok(Self {
            id,
            operation,
            measured,
            details,
            blocker: None,
        })
    }

    pub fn moves_to_trash(&self) -> bool {
        matches!(self.operation, Operation::MoveToTrash(_))
    }

    pub fn details(&self) -> String {
        self.details.clone()
    }

    pub fn estimate(&self) -> Option<u64> {
        match &self.operation {
            Operation::MoveToTrash(p) | Operation::Delete(p) | Operation::EmptyDirContents(p) => {
                measure_exact(p)
            }
            Operation::EmptyTrash(p) => measure_exact(p),
            Operation::PurgeOlderThan { dir, max_age } => measure_older_than(dir, *max_age),
            _ => None,
        }
    }

    fn missing_tool(&self) -> Option<String> {
        let Operation::Commands(cmds) = &self.operation else {
            return None;
        };
        for cmd in cmds {
            if !tool_in_path(cmd.program) {
                return Some(format!(
                    "Outil requis introuvable dans PATH : {}",
                    cmd.program
                ));
            }
        }
        None
    }

    pub fn run(&self) -> Result<Outcome> {
        if let Some(blocker) = &self.blocker {
            bail!("{blocker}");
        }

        let before = self.measured.as_deref().and_then(measure_exact);
        let outcome = match &self.operation {
            Operation::Commands(cmds) => {
                let mut logs = Vec::new();
                let mut all_ok = true;
                let mut reclaimed_total: Option<u64> = None;
                for cmd in cmds {
                    let (ok, out) = cmd.run()?;
                    if matches!(
                        self.id,
                        CleanupActionId::DockerPrune | CleanupActionId::PodmanPrune
                    ) && let Some(reclaimed) = parse_reclaimed_space(&out)
                    {
                        reclaimed_total = Some(reclaimed_total.unwrap_or(0) + reclaimed);
                    }
                    if !out.is_empty() {
                        logs.push(out);
                    }
                    if !ok {
                        all_ok = false;
                        break;
                    }
                }
                let bytes_freed = reclaimed_total.or_else(|| {
                    let after = self.measured.as_deref().and_then(measure_exact);
                    before.zip(after).map(|(b, a)| b.saturating_sub(a))
                });
                Outcome {
                    success: all_ok,
                    bytes_freed,
                    message: if logs.is_empty() {
                        if all_ok {
                            "Terminé".into()
                        } else {
                            "Échec".into()
                        }
                    } else {
                        logs.join("\n")
                    },
                }
            }
            Operation::MoveToTrash(path) => {
                let dest = move_to_trash(path)?;
                Outcome {
                    success: true,
                    bytes_freed: Some(0),
                    message: format!("Déplacé vers {}", dest.display()),
                }
            }
            Operation::Delete(path) => {
                remove_any(path)?;
                Outcome {
                    success: true,
                    bytes_freed: before,
                    message: format!("Supprimé : {}", path.display()),
                }
            }
            Operation::EmptyDirContents(dir) => {
                let mut removed = 0usize;
                if dir.is_dir() {
                    for entry in fs::read_dir(dir)? {
                        remove_any(&entry?.path())?;
                        removed += 1;
                    }
                }
                let after = measure_exact(dir);
                Outcome {
                    success: true,
                    bytes_freed: before.zip(after).map(|(b, a)| b.saturating_sub(a)),
                    message: format!("{removed} élément(s) supprimé(s) dans {}", dir.display()),
                }
            }
            Operation::EmptyTrash(trash) => {
                empty_trash(trash)?;
                let after = measure_exact(trash);
                Outcome {
                    success: true,
                    bytes_freed: before.zip(after).map(|(b, a)| b.saturating_sub(a)),
                    message: format!("Corbeille vidée ({})", trash.display()),
                }
            }
            Operation::PurgeOlderThan { dir, max_age } => {
                let removed = purge_files_older_than(dir, *max_age)?;
                let after = measure_exact(dir);
                Outcome {
                    success: true,
                    bytes_freed: before.zip(after).map(|(b, a)| b.saturating_sub(a)),
                    message: format!(
                        "{removed} fichier(s) ancien(s) supprimé(s) dans {} ({})",
                        dir.display(),
                        format_bytes(
                            before
                                .zip(after)
                                .map(|(b, a)| b.saturating_sub(a))
                                .unwrap_or(0)
                        )
                    ),
                }
            }
            Operation::Nothing(msg) => Outcome {
                success: true,
                bytes_freed: Some(0),
                message: (*msg).to_string(),
            },
        };
        Ok(outcome)
    }
}

fn home_dir() -> Result<PathBuf> {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .context("variable HOME introuvable")
}

fn measure_exact(path: &Path) -> Option<u64> {
    if !path.exists() {
        return Some(0);
    }
    let (alloc, _, denied) = measure_dir_fs(path);
    if denied { None } else { Some(alloc) }
}

fn measure_older_than(dir: &Path, max_age: Duration) -> Option<u64> {
    if !dir.is_dir() {
        return Some(0);
    }
    let cutoff = SystemTime::now().checked_sub(max_age)?;
    let mut total = 0u64;
    walk_older_than(dir, cutoff, &mut |path, meta| {
        use std::os::unix::fs::MetadataExt;
        let _ = path;
        total = total.saturating_add(meta.blocks().saturating_mul(512));
    });
    Some(total)
}

fn purge_files_older_than(dir: &Path, max_age: Duration) -> Result<usize> {
    if !dir.is_dir() {
        return Ok(0);
    }
    let cutoff = SystemTime::now()
        .checked_sub(max_age)
        .unwrap_or(SystemTime::UNIX_EPOCH);
    let mut victims = Vec::new();
    walk_older_than(dir, cutoff, &mut |path, _| victims.push(path.to_path_buf()));
    let mut count = 0usize;
    for path in victims {
        if fs::remove_file(&path).is_ok() {
            count += 1;
        }
    }
    Ok(count)
}

fn walk_older_than(dir: &Path, cutoff: SystemTime, cb: &mut impl FnMut(&Path, &fs::Metadata)) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        let Ok(meta) = fs::symlink_metadata(&p) else {
            continue;
        };
        if meta.is_dir() {
            walk_older_than(&p, cutoff, cb);
        } else if meta.is_file()
            && let Ok(mtime) = meta.modified()
            && mtime < cutoff
        {
            cb(&p, &meta);
        }
    }
}

pub(crate) fn parse_reclaimed_space(output: &str) -> Option<u64> {
    for line in output.lines() {
        if let Some((_, rest)) = line.split_once("Total reclaimed space:") {
            return parse_size(rest.trim());
        }
    }
    None
}

fn tool_in_path(program: &str) -> bool {
    if program.contains('/') {
        return Path::new(program).is_file();
    }
    let Some(path_var) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&path_var).any(|dir| dir.join(program).is_file())
}

pub(crate) fn shell_quote(arg: impl AsRef<OsStr>) -> String {
    let text = arg.as_ref().to_string_lossy();
    if !text.is_empty()
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_./:=@+".contains(&b))
    {
        return text.into_owned();
    }
    format!("'{}'", text.replace('\'', "'\\''"))
}
