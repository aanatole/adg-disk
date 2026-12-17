//! Détecteurs système : journald, coredump, snapshots btrfs (qgroups), fichiers ouverts supprimés.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use cendre_core::{Confidence, scan_open_deleted};

use super::{DetectorContext, SourceCategory, SourceDetailItem, SourceDetector, SourceFinding};

/// 6. Journal systemd (`/var/log/journal`).
pub struct SystemdJournalDetector;

impl SourceDetector for SystemdJournalDetector {
    fn id(&self) -> &'static str {
        "systemd_journal"
    }

    fn detect(&self, ctx: &DetectorContext<'_>) -> Option<SourceFinding> {
        let journal_dir = ctx.sys_path("/var/log/journal");
        let (mut alloc, mut app, denied) = if journal_dir.exists() {
            ctx.measure_path(&journal_dir)
        } else {
            (0, 0, false)
        };

        if let Some(out) = ctx.runner.run("journalctl", &["--disk-usage"])
            && out.success()
            && let Some(parsed) = parse_journalctl_disk_usage(&out.stdout)
            && parsed > alloc
        {
            alloc = parsed;
            app = parsed;
        }

        if alloc == 0 && !denied {
            return None;
        }

        Some(SourceFinding {
            id: self.id().to_string(),
            name: "Journal systemd".to_string(),
            program: "systemd-journald".to_string(),
            category: SourceCategory::System,
            allocated_bytes: alloc,
            apparent_bytes: app,
            paths: if journal_dir.exists() {
                vec![journal_dir.clone()]
            } else {
                Vec::new()
            },
            items: vec![SourceDetailItem {
                label: "/var/log/journal".to_string(),
                path: Some(journal_dir),
                allocated_bytes: alloc,
                apparent_bytes: app,
            }],
            recommended_action: Some("journalctl --vacuum-size=500M".to_string()),
            action_id: Some("journal_vacuum".to_string()),
            confidence: Confidence::Certain,
            requires_root: true,
            notes: Some(
                "Plafond durable via SystemMaxUse= dans /etc/systemd/journald.conf".to_string(),
            ),
        })
    }
}

/// Parse `"Archived and active journals take up 1.4G in the file system."`
pub fn parse_journalctl_disk_usage(output: &str) -> Option<u64> {
    let idx = output.find("take up ")?;
    let rest = &output[idx + "take up ".len()..];
    let token = rest.split_whitespace().next()?;
    parse_human_size(token)
}

fn parse_human_size(token: &str) -> Option<u64> {
    let t = token.trim();
    if t.is_empty() {
        return None;
    }
    let split = t
        .find(|c: char| !c.is_ascii_digit() && c != '.')
        .unwrap_or(t.len());
    let num: f64 = t[..split].parse().ok()?;
    let unit = t[split..].to_ascii_uppercase();
    let mult = match unit.as_str() {
        "" | "B" => 1.0,
        "K" | "KB" | "KIB" => 1024.0,
        "M" | "MB" | "MIB" => 1024.0 * 1024.0,
        "G" | "GB" | "GIB" => 1024.0 * 1024.0 * 1024.0,
        "T" | "TB" | "TIB" => 1024.0 * 1024.0 * 1024.0 * 1024.0,
        _ => return None,
    };
    Some((num * mult) as u64)
}

/// 7. Coredumps systemd (`/var/lib/systemd/coredump`), regroupés par binaire fautif.
pub struct SystemdCoredumpDetector;

impl SourceDetector for SystemdCoredumpDetector {
    fn id(&self) -> &'static str {
        "systemd_coredump"
    }

    fn detect(&self, ctx: &DetectorContext<'_>) -> Option<SourceFinding> {
        let dir = ctx.sys_path("/var/lib/systemd/coredump");
        if !dir.exists() {
            return None;
        }
        let entries = fs::read_dir(&dir).ok()?;
        let mut by_binary: BTreeMap<String, (u64, u64)> = BTreeMap::new();
        let mut total_alloc = 0u64;
        let mut total_app = 0u64;

        for entry in entries.flatten() {
            let p = entry.path();
            let Ok(meta) = fs::symlink_metadata(&p) else {
                continue;
            };
            if !meta.is_file() {
                continue;
            }
            use std::os::unix::fs::MetadataExt;
            let alloc = meta.blocks().saturating_mul(512);
            let app = meta.len();
            let fname = entry.file_name().to_string_lossy().into_owned();
            let comm = fname
                .strip_prefix("core.")
                .and_then(|s| s.split('.').next())
                .unwrap_or("inconnu")
                .to_string();

            let slot = by_binary.entry(comm).or_insert((0, 0));
            slot.0 = slot.0.saturating_add(alloc);
            slot.1 = slot.1.saturating_add(app);
            total_alloc = total_alloc.saturating_add(alloc);
            total_app = total_app.saturating_add(app);
        }

        if total_alloc == 0 && total_app == 0 {
            return None;
        }

        let mut items: Vec<SourceDetailItem> = by_binary
            .into_iter()
            .map(|(comm, (alloc, app))| SourceDetailItem {
                label: comm,
                path: Some(dir.clone()),
                allocated_bytes: alloc,
                apparent_bytes: app,
            })
            .collect();
        items.sort_unstable_by_key(|i| std::cmp::Reverse(i.allocated_bytes));

        Some(SourceFinding {
            id: self.id().to_string(),
            name: "Coredumps systemd".to_string(),
            program: "systemd-coredump".to_string(),
            category: SourceCategory::System,
            allocated_bytes: total_alloc,
            apparent_bytes: total_app,
            paths: vec![dir],
            items,
            recommended_action: Some("Purge des coredumps > 7 jours".to_string()),
            action_id: Some("coredump_clean".to_string()),
            confidence: Confidence::Certain,
            requires_root: true,
            notes: Some("Regroupés par binaire fautif".to_string()),
        })
    }
}

/// 12. Snapshots btrfs (`/.snapshots`, `/timeshift-btrfs`), mesurés via qgroups exclusifs.
pub struct BtrfsSnapshotsDetector;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QgroupEntry {
    pub qgroupid: String,
    pub referenced: u64,
    pub exclusive: u64,
    pub path: Option<String>,
}

/// Parse la sortie de `btrfs qgroup show --raw -p <path>` ou `btrfs qgroup show --raw <path>`.
pub fn parse_btrfs_qgroup_show(output: &str) -> Vec<QgroupEntry> {
    let mut entries = Vec::new();
    for line in output.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty()
            || trimmed.starts_with("qgroupid")
            || trimmed.starts_with("Qgroupid")
            || trimmed.starts_with("---")
        {
            continue;
        }
        let cols: Vec<&str> = trimmed.split_whitespace().collect();
        if cols.len() < 3 || !cols[0].contains('/') {
            continue;
        }
        let Ok(referenced) = cols[1].parse::<u64>() else {
            continue;
        };
        let Ok(exclusive) = cols[2].parse::<u64>() else {
            continue;
        };
        let path = cols
            .get(3)
            .filter(|s| s.starts_with('/'))
            .map(|s| (*s).to_string());
        entries.push(QgroupEntry {
            qgroupid: cols[0].to_string(),
            referenced,
            exclusive,
            path,
        });
    }
    entries
}

impl SourceDetector for BtrfsSnapshotsDetector {
    fn id(&self) -> &'static str {
        "btrfs_snapshots"
    }

    fn detect(&self, ctx: &DetectorContext<'_>) -> Option<SourceFinding> {
        let candidates = [
            ("snapper", ctx.sys_path("/.snapshots")),
            ("timeshift-btrfs", ctx.sys_path("/timeshift-btrfs")),
        ];

        let mut existing_paths: Vec<(&str, PathBuf)> = Vec::new();
        for (label, p) in candidates {
            if p.exists() {
                existing_paths.push((label, p));
            }
        }
        if existing_paths.is_empty() {
            return None;
        }

        let mut items = Vec::new();
        let mut total_exclusive = 0u64;
        let mut total_referenced = 0u64;
        let mut quotas_disabled = false;

        if let Some(out) = ctx.runner.run(
            "btrfs",
            &["qgroup", "show", "--raw", ctx.root.to_str().unwrap_or("/")],
        ) {
            if out.success() {
                for q in parse_btrfs_qgroup_show(&out.stdout) {
                    if q.qgroupid.starts_with("0/") {
                        total_exclusive = total_exclusive.saturating_add(q.exclusive);
                        total_referenced = total_referenced.saturating_add(q.referenced);
                        items.push(SourceDetailItem {
                            label: q.path.unwrap_or_else(|| format!("qgroup {}", q.qgroupid)),
                            path: None,
                            allocated_bytes: q.exclusive,
                            apparent_bytes: q.referenced,
                        });
                    }
                }
            } else {
                quotas_disabled = true;
            }
        } else {
            quotas_disabled = true;
        }

        let paths: Vec<PathBuf> = existing_paths.iter().map(|(_, p)| p.clone()).collect();
        if items.is_empty() {
            for (label, p) in &existing_paths {
                let (alloc, app, _) = ctx.measure_path(p);
                total_exclusive = total_exclusive.saturating_add(alloc);
                total_referenced = total_referenced.saturating_add(app);
                items.push(SourceDetailItem {
                    label: (*label).to_string(),
                    path: Some(p.clone()),
                    allocated_bytes: alloc,
                    apparent_bytes: app,
                });
            }
        }

        Some(SourceFinding {
            id: self.id().to_string(),
            name: "Snapshots btrfs".to_string(),
            program: "snapper / timeshift".to_string(),
            category: SourceCategory::System,
            allocated_bytes: total_exclusive,
            apparent_bytes: total_referenced,
            paths,
            items,
            recommended_action: Some("snapper delete (garder les derniers)".to_string()),
            action_id: Some("snapper_delete_old".to_string()),
            confidence: Confidence::Certain,
            requires_root: true,
            notes: if quotas_disabled {
                Some(
                    "Quotas btrfs désactivés : taille exclusive exacte indisponible sans `btrfs quota enable` ou `btrfs filesystem du`"
                        .to_string(),
                )
            } else {
                Some("Taille exclusive mesurée par qgroups btrfs".to_string())
            },
        })
    }
}

/// 16. Fichiers supprimés encore ouverts (`lsof +L1` via `/proc/*/fd`).
pub struct OpenDeletedDetector;

impl SourceDetector for OpenDeletedDetector {
    fn id(&self) -> &'static str {
        "open_deleted"
    }

    fn detect(&self, ctx: &DetectorContext<'_>) -> Option<SourceFinding> {
        if !ctx.include_open_deleted {
            return None;
        }
        let report = scan_open_deleted();
        if report.files.is_empty() {
            return None;
        }

        let items = report
            .files
            .iter()
            .take(50)
            .map(|f| SourceDetailItem {
                label: format!("{} (PID {}) — {}", f.comm, f.pid, f.path),
                path: Some(PathBuf::from(&f.path)),
                allocated_bytes: f.allocated_bytes,
                apparent_bytes: f.apparent_bytes,
            })
            .collect();

        Some(SourceFinding {
            id: self.id().to_string(),
            name: "Fichiers supprimés encore ouverts".to_string(),
            program: "processus actifs".to_string(),
            category: SourceCategory::System,
            allocated_bytes: report.total_allocated_bytes,
            apparent_bytes: report
                .files
                .iter()
                .map(|f| f.apparent_bytes)
                .fold(0u64, u64::saturating_add),
            paths: Vec::new(),
            items,
            recommended_action: Some("Redémarrer le processus détenteur".to_string()),
            action_id: Some("restart_process_info".to_string()),
            confidence: Confidence::Certain,
            requires_root: false,
            notes: Some(format!(
                "{} PIDs non lisibles sans root",
                report.unreadable_pids
            )),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detectors::{CommandOutput, CommandRunner};

    struct MockRunner;
    impl CommandRunner for MockRunner {
        fn run(&self, program: &str, _args: &[&str]) -> Option<CommandOutput> {
            match program {
                "journalctl" => Some(CommandOutput {
                    status_code: 0,
                    stdout: "Archived and active journals take up 1.5G in the file system.\n"
                        .to_string(),
                    stderr: String::new(),
                }),
                "btrfs" => Some(CommandOutput {
                    status_code: 0,
                    stdout: "\
qgroupid         rfer         excl
--------         ----         ----
0/5       10000000000   1000000000
0/260     12000000000   2500000000
"
                    .to_string(),
                    stderr: String::new(),
                }),
                _ => None,
            }
        }
    }

    #[test]
    fn parses_journal_coredump_and_btrfs_qgroups() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("root");
        let coredump_dir = root.join("var/lib/systemd/coredump");
        fs::create_dir_all(&coredump_dir).unwrap();
        fs::write(
            coredump_dir.join("core.firefox.1000.abc.1234.zst"),
            vec![1u8; 32 * 1024],
        )
        .unwrap();
        fs::create_dir_all(root.join(".snapshots")).unwrap();

        let db = crate::pacman::PacmanDb::default();
        let runner = MockRunner;
        let ctx = DetectorContext {
            root,
            home: tmp.path().join("home"),
            pacman: &db,
            tree: None,
            runner: &runner,
            include_open_deleted: false,
        };

        let journal = SystemdJournalDetector.detect(&ctx).unwrap();
        assert!(journal.allocated_bytes > 1_000_000_000);

        let cd = SystemdCoredumpDetector.detect(&ctx).unwrap();
        assert_eq!(cd.items[0].label, "firefox");

        let btrfs = BtrfsSnapshotsDetector.detect(&ctx).unwrap();
        assert_eq!(btrfs.allocated_bytes, 3_500_000_000);
    }
}
