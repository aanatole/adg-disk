//! Détecteurs système macOS : journaux, rapports de plantage, snapshots Time Machine, fichiers ouverts supprimés.

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::MetadataExt;

use adg_disk_core::{Confidence, scan_open_deleted};

use super::dev::collect_paths_finding;
use super::{DetectorContext, SourceCategory, SourceDetailItem, SourceDetector, SourceFinding};

/// Journaux macOS (`~/Library/Logs`, `/Library/Logs`, `/private/var/db/diagnostics`).
pub struct MacosLogsDetector;

impl SourceDetector for MacosLogsDetector {
    fn id(&self) -> &'static str {
        "macos_logs"
    }

    fn detect(&self, ctx: &DetectorContext<'_>) -> Option<SourceFinding> {
        let candidates = [
            ("~/Library/Logs", ctx.home.join("Library/Logs")),
            ("/Library/Logs", ctx.sys_path("/Library/Logs")),
            (
                "Unified Logs (/private/var/db/diagnostics)",
                ctx.sys_path("/private/var/db/diagnostics"),
            ),
        ];
        collect_paths_finding(
            self.id(),
            "Journaux macOS",
            "logd / apps",
            SourceCategory::System,
            &candidates,
            Some("Nettoyer ~/Library/Logs (> 30 jours)"),
            Some("user_logs_clean"),
            ctx,
        )
    }
}

/// Rapports de plantage macOS (`DiagnosticReports`), regroupés par application.
pub struct CrashReportsDetector;

impl SourceDetector for CrashReportsDetector {
    fn id(&self) -> &'static str {
        "crash_reports"
    }

    fn detect(&self, ctx: &DetectorContext<'_>) -> Option<SourceFinding> {
        let dirs = [
            ctx.home.join("Library/Logs/DiagnosticReports"),
            ctx.sys_path("/Library/Logs/DiagnosticReports"),
        ];

        let mut by_app: BTreeMap<String, (u64, u64)> = BTreeMap::new();
        let mut total_alloc = 0u64;
        let mut total_app = 0u64;
        let mut found_paths = Vec::new();

        for dir in dirs {
            if !dir.is_dir() {
                continue;
            }
            let Ok(entries) = fs::read_dir(&dir) else {
                continue;
            };
            let mut dir_has_files = false;
            for entry in entries.flatten() {
                let p = entry.path();
                let Ok(meta) = fs::symlink_metadata(&p) else {
                    continue;
                };
                if !meta.is_file() {
                    continue;
                }
                let fname = entry.file_name().to_string_lossy().into_owned();
                let lower = fname.to_ascii_lowercase();
                if !(lower.ends_with(".ips")
                    || lower.ends_with(".crash")
                    || lower.ends_with(".diag")
                    || lower.ends_with(".spin"))
                {
                    continue;
                }
                dir_has_files = true;
                let alloc = meta.blocks().saturating_mul(512);
                let app_bytes = meta.len();
                let app_name = crash_app_name(&fname);
                let slot = by_app.entry(app_name).or_insert((0, 0));
                slot.0 = slot.0.saturating_add(alloc);
                slot.1 = slot.1.saturating_add(app_bytes);
                total_alloc = total_alloc.saturating_add(alloc);
                total_app = total_app.saturating_add(app_bytes);
            }
            if dir_has_files {
                found_paths.push(dir);
            }
        }

        if total_alloc == 0 && total_app == 0 {
            return None;
        }

        let mut items: Vec<SourceDetailItem> = by_app
            .into_iter()
            .map(|(app_name, (alloc, app_bytes))| SourceDetailItem {
                label: app_name,
                path: None,
                allocated_bytes: alloc,
                apparent_bytes: app_bytes,
            })
            .collect();
        items.sort_unstable_by_key(|i| std::cmp::Reverse(i.allocated_bytes));

        Some(SourceFinding {
            id: self.id().to_string(),
            name: "Rapports de plantage (DiagnosticReports)".to_string(),
            program: "ReportCrash".to_string(),
            category: SourceCategory::System,
            allocated_bytes: total_alloc,
            apparent_bytes: total_app,
            paths: found_paths,
            items,
            recommended_action: Some("Supprimer les rapports > 7 jours".to_string()),
            action_id: Some("crash_reports_clean".to_string()),
            confidence: Confidence::Certain,
            requires_root: false,
            notes: Some("Regroupés par application fautive (.ips / .crash / .diag)".to_string()),
        })
    }
}

fn crash_app_name(filename: &str) -> String {
    let base = filename.split(['-', '_']).next().unwrap_or(filename);
    base.trim_end_matches(".ips")
        .trim_end_matches(".crash")
        .trim_end_matches(".diag")
        .trim_end_matches(".spin")
        .to_string()
}

/// Snapshots locaux Time Machine (`tmutil listlocalsnapshots /`).
pub struct TimeMachineSnapshotsDetector;

/// Parse la sortie de `tmutil listlocalsnapshots /`.
pub fn parse_tmutil_local_snapshots(output: &str) -> Vec<String> {
    output
        .lines()
        .map(str::trim)
        .filter(|line| {
            line.starts_with("com.apple.TimeMachine.") || line.starts_with("com.apple.os.update-")
        })
        .map(ToOwned::to_owned)
        .collect()
}

impl SourceDetector for TimeMachineSnapshotsDetector {
    fn id(&self) -> &'static str {
        "timemachine_snapshots"
    }

    fn detect(&self, ctx: &DetectorContext<'_>) -> Option<SourceFinding> {
        let out = ctx.query("tmutil", &["listlocalsnapshots", "/"]).ok()?;
        let snaps = parse_tmutil_local_snapshots(&out.stdout);
        if snaps.is_empty() {
            return None;
        }
        let items: Vec<SourceDetailItem> = snaps
            .iter()
            .map(|name| SourceDetailItem {
                label: name.clone(),
                path: None,
                allocated_bytes: 0,
                apparent_bytes: 0,
            })
            .collect();

        Some(SourceFinding {
            id: self.id().to_string(),
            name: format!("Snapshots locaux Time Machine ({})", snaps.len()),
            program: "Time Machine".to_string(),
            category: SourceCategory::System,
            allocated_bytes: 0,
            apparent_bytes: 0,
            paths: Vec::new(),
            items,
            recommended_action: Some("tmutil thinlocalsnapshots / 10000000000 4".to_string()),
            action_id: Some("tm_thin_snapshots".to_string()),
            confidence: Confidence::Certain,
            requires_root: true,
            notes: Some(
                "APFS purge ces snapshots automatiquement ; taille exacte non exposée par tmutil"
                    .to_string(),
            ),
        })
    }
}

/// Fichiers supprimés encore tenus ouverts par un processus (`lsof +L1`).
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
        let items: Vec<SourceDetailItem> = report
            .files
            .iter()
            .take(20)
            .map(|f| SourceDetailItem {
                label: format!("{} (PID {}) — {}", f.comm, f.pid, f.path),
                path: None,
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
            apparent_bytes: report.total_allocated_bytes,
            paths: Vec::new(),
            items,
            recommended_action: Some("Redémarrer le processus concerné".to_string()),
            action_id: Some("restart_process_info".to_string()),
            confidence: Confidence::Certain,
            requires_root: false,
            notes: Some("Détectés via lsof -nP +L1".to_string()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apps::AppRegistry;
    use crate::command::{CommandError, CommandOutput, CommandRunner};

    struct FakeTmutil(&'static str);

    impl CommandRunner for FakeTmutil {
        fn run(&self, program: &str, _args: &[&str]) -> Result<CommandOutput, CommandError> {
            if program == "tmutil" {
                Ok(CommandOutput {
                    status_code: 0,
                    stdout: self.0.to_string(),
                    stderr: String::new(),
                })
            } else {
                Err(CommandError::NotFound)
            }
        }
    }

    #[test]
    fn parses_tmutil_snapshots_and_crash_reports() {
        let out = "\
Snapshots for disk /:
com.apple.TimeMachine.2026-12-20-120000.local
com.apple.TimeMachine.2026-12-21-093000.local
";
        let snaps = parse_tmutil_local_snapshots(out);
        assert_eq!(snaps.len(), 2);

        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        let diag = home.join("Library/Logs/DiagnosticReports");
        fs::create_dir_all(&diag).unwrap();
        fs::write(diag.join("Xcode-2026-12-20.ips"), vec![b'a'; 16 * 1024]).unwrap();

        let apps = AppRegistry::default();
        let runner = FakeTmutil(out);
        let ctx = DetectorContext {
            root: tmp.path().join("root"),
            home,
            apps: &apps,
            tree: None,
            runner: &runner,
            include_open_deleted: false,
        };

        let crashes = CrashReportsDetector.detect(&ctx).unwrap();
        assert_eq!(crashes.items[0].label, "Xcode");
        let tm = TimeMachineSnapshotsDetector.detect(&ctx).unwrap();
        assert_eq!(tm.items.len(), 2);
    }
}
