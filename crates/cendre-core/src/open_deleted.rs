//! Détection des fichiers supprimés encore ouverts (équivalent `lsof +L1` via `/proc/*/fd`).

use std::collections::HashSet;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// Descripteur pointant vers un fichier supprimé toujours tenu par un processus.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OpenDeletedFile {
    pub pid: u32,
    pub comm: String,
    pub exe: Option<PathBuf>,
    pub path: String,
    pub allocated_bytes: u64,
    pub apparent_bytes: u64,
    pub inode: u64,
    pub dev: u64,
}

/// Rapport des fichiers supprimés encore ouverts.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct OpenDeletedReport {
    pub files: Vec<OpenDeletedFile>,
    pub total_allocated_bytes: u64,
    pub unreadable_pids: usize,
}

/// Scanne `/proc/*/fd` pour recenser les fichiers supprimés encore ouverts.
pub fn scan_open_deleted() -> OpenDeletedReport {
    let mut report = OpenDeletedReport::default();
    let mut seen_inodes: HashSet<(u64, u64)> = HashSet::new();

    let Ok(proc_entries) = fs::read_dir("/proc") else {
        return report;
    };

    for entry in proc_entries.flatten() {
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        let Ok(pid) = name_str.parse::<u32>() else {
            continue;
        };

        let fd_dir = entry.path().join("fd");
        let Ok(fds) = fs::read_dir(&fd_dir) else {
            report.unreadable_pids += 1;
            continue;
        };

        let comm = fs::read_to_string(entry.path().join("comm"))
            .map(|s| s.trim().to_string())
            .unwrap_or_else(|_| format!("pid:{pid}"));
        let exe = fs::read_link(entry.path().join("exe")).ok();

        for fd_entry in fds.flatten() {
            let fd_path = fd_entry.path();
            let Ok(target) = fs::read_link(&fd_path) else {
                continue;
            };
            let target_str = target.to_string_lossy();
            if !target_str.ends_with(" (deleted)") {
                continue;
            }
            // Ignorer les pseudo-descripteurs anonymes du noyau (pipe, socket, anon_inode).
            if target_str.starts_with("anon_inode:")
                || target_str.starts_with("pipe:")
                || target_str.starts_with("socket:")
                || target_str.starts_with("/memfd:")
            {
                continue;
            }

            let Ok(meta) = fs::metadata(&fd_path) else {
                continue;
            };
            if !meta.is_file() {
                continue;
            }
            let dev = meta.dev();
            let ino = meta.ino();
            if !seen_inodes.insert((dev, ino)) {
                continue;
            }

            let allocated = meta.blocks().saturating_mul(512);
            let apparent = meta.len();
            report.total_allocated_bytes = report.total_allocated_bytes.saturating_add(allocated);
            report.files.push(OpenDeletedFile {
                pid,
                comm: comm.clone(),
                exe: exe.clone(),
                path: target_str.trim_end_matches(" (deleted)").to_string(),
                allocated_bytes: allocated,
                apparent_bytes: apparent,
                inode: ino,
                dev,
            });
        }
    }

    report
        .files
        .sort_unstable_by_key(|a| std::cmp::Reverse(a.allocated_bytes));
    report
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn detects_unlinked_open_file() {
        let dir = tempfile::tempdir().unwrap();
        let file_path = dir.path().join("ghost.bin");
        let mut f = fs::File::create(&file_path).unwrap();
        let data = vec![b'x'; 64 * 1024];
        f.write_all(&data).unwrap();
        f.sync_all().unwrap();
        fs::remove_file(&file_path).unwrap();

        let report = scan_open_deleted();
        let found = report
            .files
            .iter()
            .find(|entry| entry.path == file_path.to_string_lossy());
        assert!(
            found.is_some(),
            "le fichier supprimé ouvert doit être détecté"
        );
        assert!(found.unwrap().allocated_bytes >= 64 * 1024);
        drop(f);
    }
}
