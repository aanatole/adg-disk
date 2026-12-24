//! Détection des fichiers supprimés encore ouverts (via `lsof -nP +L1 -F pcnstDi`).

use std::collections::HashSet;
use std::path::PathBuf;
use std::process::Command;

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

/// Exécute `lsof -nP +L1 -F pcnstDi` pour recenser les fichiers supprimés encore ouverts.
pub fn scan_open_deleted() -> OpenDeletedReport {
    let Ok(out) = Command::new("lsof")
        .args(["-nP", "+L1", "-F", "pcnstDi"])
        .output()
    else {
        return OpenDeletedReport::default();
    };
    let stdout = String::from_utf8_lossy(&out.stdout);
    parse_lsof_open_deleted(&stdout)
}

/// Parse la sortie machine `lsof -F pcnstDi` et déduplique par `(dev, inode)`.
pub fn parse_lsof_open_deleted(output: &str) -> OpenDeletedReport {
    let mut report = OpenDeletedReport::default();
    let mut seen_inodes: HashSet<(u64, u64)> = HashSet::new();

    let mut cur_pid: Option<u32> = None;
    let mut cur_comm = String::new();

    let mut fd_type = String::new();
    let mut fd_size: u64 = 0;
    let mut fd_dev: u64 = 0;
    let mut fd_inode: u64 = 0;
    let mut fd_open = false;

    for line in output.lines() {
        let Some((prefix, value)) = line.split_at_checked(1) else {
            continue;
        };
        match prefix {
            "p" => {
                cur_pid = value.parse::<u32>().ok();
                cur_comm.clear();
                fd_open = false;
            }
            "c" => {
                cur_comm = value.to_string();
            }
            "f" => {
                fd_open = true;
                fd_type.clear();
                fd_size = 0;
                fd_dev = 0;
                fd_inode = 0;
            }
            "t" => {
                fd_type = value.to_string();
            }
            "s" => {
                fd_size = value.parse::<u64>().unwrap_or(0);
            }
            "D" => {
                let hex = value.strip_prefix("0x").unwrap_or(value);
                fd_dev = u64::from_str_radix(hex, 16)
                    .or_else(|_| value.parse::<u64>())
                    .unwrap_or(0);
            }
            "i" => {
                fd_inode = value.parse::<u64>().unwrap_or(0);
            }
            "n" => {
                if !fd_open {
                    continue;
                }
                fd_open = false;
                let Some(pid) = cur_pid else {
                    continue;
                };
                if fd_type != "REG" || fd_size == 0 {
                    continue;
                }
                if fd_inode != 0 && !seen_inodes.insert((fd_dev, fd_inode)) {
                    continue;
                }
                report.total_allocated_bytes = report.total_allocated_bytes.saturating_add(fd_size);
                report.files.push(OpenDeletedFile {
                    pid,
                    comm: if cur_comm.is_empty() {
                        format!("pid:{pid}")
                    } else {
                        cur_comm.clone()
                    },
                    exe: None,
                    path: value.to_string(),
                    allocated_bytes: fd_size,
                    apparent_bytes: fd_size,
                    inode: fd_inode,
                    dev: fd_dev,
                });
            }
            _ => {}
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

    #[test]
    fn parses_lsof_open_deleted_and_deduplicates_inodes() {
        let sample = "\
p1234
cGoogle\\x20Chrome
f12
tREG
s52428800
D0x1000004
i998877
n/Users/alice/Library/Caches/temp.bin
f13
tREG
s52428800
D0x1000004
i998877
n/Users/alice/Library/Caches/temp.bin
f14
tFIFO
s1024
D0x0
i55
npipe
p4567
cXcode
f20
tREG
s104857600
D0x1000004
i112233
n/Users/alice/Library/Developer/DerivedData/build.db
";
        let report = parse_lsof_open_deleted(sample);
        assert_eq!(report.files.len(), 2);
        assert_eq!(report.total_allocated_bytes, 157_286_400);
        assert_eq!(report.files[0].pid, 4567);
        assert_eq!(report.files[0].comm, "Xcode");
        assert_eq!(report.files[0].allocated_bytes, 104_857_600);
        assert_eq!(report.files[1].pid, 1234);
        assert_eq!(report.files[1].inode, 998877);
    }
}
