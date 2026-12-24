//! Détecteurs spécifiques macOS : Xcode / simulateurs, cache Homebrew, dépendances inutilisées, sauvegardes iOS.

use adg_disk_core::Confidence;

use super::dev::collect_paths_finding;
use super::{DetectorContext, SourceCategory, SourceDetailItem, SourceDetector, SourceFinding};

/// Données Xcode : DerivedData, Archives, DeviceSupport et simulateurs CoreSimulator.
pub struct XcodeDetector;

impl SourceDetector for XcodeDetector {
    fn id(&self) -> &'static str {
        "xcode_derived_data"
    }

    fn detect(&self, ctx: &DetectorContext<'_>) -> Option<SourceFinding> {
        let dev = ctx.home.join("Library/Developer");
        let candidates = [
            ("DerivedData", dev.join("Xcode/DerivedData")),
            ("Archives", dev.join("Xcode/Archives")),
            ("iOS DeviceSupport", dev.join("Xcode/iOS DeviceSupport")),
            (
                "watchOS DeviceSupport",
                dev.join("Xcode/watchOS DeviceSupport"),
            ),
            ("tvOS DeviceSupport", dev.join("Xcode/tvOS DeviceSupport")),
            (
                "visionOS DeviceSupport",
                dev.join("Xcode/visionOS DeviceSupport"),
            ),
            ("CoreSimulator Caches", dev.join("CoreSimulator/Caches")),
            ("CoreSimulator Devices", dev.join("CoreSimulator/Devices")),
        ];
        collect_paths_finding(
            self.id(),
            "Xcode & simulateurs",
            "Xcode",
            SourceCategory::Dev,
            &candidates,
            Some("Suppression de DerivedData / xcrun simctl delete unavailable"),
            Some("xcode_derived_data_clean"),
            ctx,
        )
    }
}

/// Cache des téléchargements Homebrew.
pub struct HomebrewCacheDetector;

impl SourceDetector for HomebrewCacheDetector {
    fn id(&self) -> &'static str {
        "homebrew_cache"
    }

    fn detect(&self, ctx: &DetectorContext<'_>) -> Option<SourceFinding> {
        let candidates = [
            (
                "~/Library/Caches/Homebrew",
                ctx.home.join("Library/Caches/Homebrew"),
            ),
            ("/opt/homebrew/Caches", ctx.sys_path("/opt/homebrew/Caches")),
            (
                "/usr/local/Caches/Homebrew",
                ctx.sys_path("/usr/local/Caches/Homebrew"),
            ),
        ];
        collect_paths_finding(
            self.id(),
            "Cache Homebrew",
            "Homebrew",
            SourceCategory::PackageManager,
            &candidates,
            Some("brew cleanup --prune=all"),
            Some("brew_cleanup"),
            ctx,
        )
    }
}

/// Dépendances Homebrew devenues inutiles (`brew autoremove`).
pub struct HomebrewAutoremoveDetector;

impl SourceDetector for HomebrewAutoremoveDetector {
    fn id(&self) -> &'static str {
        "homebrew_autoremove"
    }

    fn detect(&self, ctx: &DetectorContext<'_>) -> Option<SourceFinding> {
        let unused = ctx.apps.find_unused_brew_deps();
        if unused.is_empty() {
            return None;
        }
        let items: Vec<SourceDetailItem> = unused
            .iter()
            .map(|pkg| SourceDetailItem {
                label: if pkg.version.is_empty() {
                    pkg.name.clone()
                } else {
                    format!("{} {}", pkg.name, pkg.version)
                },
                path: None,
                allocated_bytes: pkg.installed_size,
                apparent_bytes: pkg.installed_size,
            })
            .collect();
        let total: u64 = unused.iter().map(|p| p.installed_size).sum();

        Some(SourceFinding {
            id: self.id().to_string(),
            name: format!("Dépendances Homebrew inutilisées ({})", unused.len()),
            program: "Homebrew".to_string(),
            category: SourceCategory::PackageManager,
            allocated_bytes: total,
            apparent_bytes: total,
            paths: Vec::new(),
            items,
            recommended_action: Some("brew autoremove".to_string()),
            action_id: Some("brew_autoremove".to_string()),
            confidence: Confidence::Certain,
            requires_root: false,
            notes: Some("Formules installées comme dépendances et non requises".to_string()),
        })
    }
}

/// Sauvegardes locales iPhone / iPad (`MobileSync/Backup`).
pub struct IosBackupsDetector;

impl SourceDetector for IosBackupsDetector {
    fn id(&self) -> &'static str {
        "ios_backups"
    }

    fn detect(&self, ctx: &DetectorContext<'_>) -> Option<SourceFinding> {
        let backup_dir = ctx
            .home
            .join("Library/Application Support/MobileSync/Backup");
        if !backup_dir.is_dir() {
            return None;
        }
        let mut items = Vec::new();
        let mut total_alloc = 0u64;
        let mut total_app = 0u64;
        let mut denied = false;
        if let Ok(entries) = std::fs::read_dir(&backup_dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if !p.is_dir() {
                    continue;
                }
                let (alloc, app, d) = ctx.measure_path(&p);
                denied |= d;
                if alloc == 0 && !d {
                    continue;
                }
                total_alloc = total_alloc.saturating_add(alloc);
                total_app = total_app.saturating_add(app);
                items.push(SourceDetailItem {
                    label: entry.file_name().to_string_lossy().into_owned(),
                    path: Some(p),
                    allocated_bytes: alloc,
                    apparent_bytes: app,
                });
            }
        }
        if total_alloc == 0 && !denied {
            return None;
        }
        items.sort_unstable_by_key(|i| std::cmp::Reverse(i.allocated_bytes));

        Some(SourceFinding {
            id: self.id().to_string(),
            name: "Sauvegardes iOS / iPadOS".to_string(),
            program: "Finder / MobileSync".to_string(),
            category: SourceCategory::Desktop,
            allocated_bytes: total_alloc,
            apparent_bytes: total_app,
            paths: vec![backup_dir],
            items,
            recommended_action: Some("Gérer via Finder ou mettre à la corbeille".to_string()),
            action_id: Some("user_cache_trash".to_string()),
            confidence: Confidence::Certain,
            requires_root: false,
            notes: if denied {
                Some("Accès complet au disque requis pour lire MobileSync/Backup".to_string())
            } else {
                Some("Vérifiez avant de supprimer une sauvegarde d'appareil".to_string())
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apps::{AppRegistry, InstalledPackage, PackageKind};
    use crate::command::SystemCommandRunner;
    use std::fs;

    #[test]
    fn detects_xcode_homebrew_and_ios_backups() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("root");
        let home = tmp.path().join("home");

        let dd = home.join("Library/Developer/Xcode/DerivedData/MyApp");
        fs::create_dir_all(&dd).unwrap();
        fs::write(dd.join("build.o"), vec![1u8; 32 * 1024]).unwrap();

        let brew_cache = home.join("Library/Caches/Homebrew");
        fs::create_dir_all(&brew_cache).unwrap();
        fs::write(brew_cache.join("git.tar.gz"), vec![2u8; 16 * 1024]).unwrap();

        let ios = home.join("Library/Application Support/MobileSync/Backup/00008110-ABCD");
        fs::create_dir_all(&ios).unwrap();
        fs::write(ios.join("Manifest.db"), vec![3u8; 24 * 1024]).unwrap();

        let mut apps = AppRegistry::default();
        apps.packages.push(InstalledPackage {
            name: "old-dep".into(),
            version: "1.2".into(),
            bundle_id: None,
            kind: PackageKind::HomebrewFormula,
            installed_size: 4096,
            installed_on_request: false,
            depends: Vec::new(),
            install_paths: Vec::new(),
            executable: None,
        });

        let runner = SystemCommandRunner::default();
        let ctx = DetectorContext {
            root,
            home,
            apps: &apps,
            tree: None,
            runner: &runner,
            include_open_deleted: false,
        };

        assert!(XcodeDetector.detect(&ctx).unwrap().allocated_bytes >= 32 * 1024);
        assert!(HomebrewCacheDetector.detect(&ctx).unwrap().allocated_bytes >= 16 * 1024);
        assert!(HomebrewAutoremoveDetector.detect(&ctx).is_some());
        assert!(IosBackupsDetector.detect(&ctx).unwrap().allocated_bytes >= 24 * 1024);
    }
}
