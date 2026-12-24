//! Journal d'audit JSONL des actions de nettoyage sur macOS.

use std::fs::{self, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;

use anyhow::Result;
use serde::{Deserialize, Serialize};

const SYSTEM_LOG_PATH: &str = "/Library/Logs/adg-disk/actions.log";

/// Entrée du journal d'actions.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActionLogEntry {
    pub timestamp: String,
    pub action_id: String,
    pub command: String,
    pub dry_run: bool,
    pub bytes_freed: Option<u64>,
    pub success: bool,
    pub message: String,
}

/// Journal persistant des actions de nettoyage.
#[derive(Debug, Clone)]
pub struct ActionLog {
    pub path: PathBuf,
}

impl ActionLog {
    /// Journal des actions système (exécutées avec élévation).
    pub fn system() -> Self {
        Self {
            path: PathBuf::from(SYSTEM_LOG_PATH),
        }
    }

    /// Journal de l'utilisateur courant (`~/Library/Logs/adg-disk/actions.log` sur macOS).
    pub fn default_user() -> Self {
        if let Some(dir) = std::env::var_os("ADG_DISK_STATE_DIR").map(PathBuf::from) {
            return Self {
                path: dir.join("actions.log"),
            };
        }
        #[cfg(target_os = "macos")]
        {
            let home = std::env::var_os("HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("/tmp"));
            Self {
                path: home.join("Library/Logs/adg-disk/actions.log"),
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let state_home = std::env::var_os("XDG_STATE_HOME")
                .map(PathBuf::from)
                .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")))
                .unwrap_or_else(|| PathBuf::from("/tmp"));
            Self {
                path: state_home.join("adg-disk/actions.log"),
            }
        }
    }

    pub fn append(&self, entry: &ActionLogEntry) -> Result<()> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut f = OpenOptions::new()
            .create(true)
            .append(true)
            .mode(0o600)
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
