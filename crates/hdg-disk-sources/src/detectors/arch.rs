//! Détecteurs spécifiques Arch Linux : cache pacman, builds AUR, paquets orphelins.

use hdg_disk_core::Confidence;

use super::dev::collect_paths_finding;
use super::{DetectorContext, SourceCategory, SourceDetailItem, SourceDetector, SourceFinding};

/// 3. Cache des paquets pacman (`/var/cache/pacman/pkg`).
pub struct PacmanCacheDetector;

impl SourceDetector for PacmanCacheDetector {
    fn id(&self) -> &'static str {
        "pacman_cache"
    }

    fn detect(&self, ctx: &DetectorContext<'_>) -> Option<SourceFinding> {
        let pkg_dir = ctx.sys_path("/var/cache/pacman/pkg");
        if !pkg_dir.exists() {
            return None;
        }
        let (alloc, app, denied) = ctx.measure_path(&pkg_dir);
        if alloc == 0 && !denied {
            return None;
        }
        Some(SourceFinding {
            id: self.id().to_string(),
            name: "Cache pacman".to_string(),
            program: "pacman".to_string(),
            category: SourceCategory::PackageManager,
            allocated_bytes: alloc,
            apparent_bytes: app,
            paths: vec![pkg_dir.clone()],
            items: vec![SourceDetailItem {
                label: "/var/cache/pacman/pkg".to_string(),
                path: Some(pkg_dir),
                allocated_bytes: alloc,
                apparent_bytes: app,
            }],
            recommended_action: Some("paccache -rk2 && paccache -ruk0".to_string()),
            action_id: Some("paccache_keep2".to_string()),
            confidence: Confidence::Certain,
            requires_root: true,
            notes: if denied {
                Some("Lecture partielle sans privilèges root".to_string())
            } else {
                None
            },
        })
    }
}

/// 4. Caches de builds AUR (`~/.cache/paru`, `~/.cache/yay`).
pub struct AurBuildsDetector;

impl SourceDetector for AurBuildsDetector {
    fn id(&self) -> &'static str {
        "aur_builds"
    }

    fn detect(&self, ctx: &DetectorContext<'_>) -> Option<SourceFinding> {
        let candidates = [
            ("paru", ctx.home.join(".cache/paru")),
            ("yay", ctx.home.join(".cache/yay")),
        ];
        collect_paths_finding(
            self.id(),
            "Builds AUR (paru / yay)",
            "paru / yay",
            SourceCategory::PackageManager,
            &candidates,
            Some("paru -Sccd / yay -Sc"),
            Some("aur_cache_purge"),
            ctx,
        )
    }
}

/// 5. Paquets orphelins (`pacman -Qdtq` résolu directement depuis la base locale).
pub struct PacmanOrphansDetector;

impl SourceDetector for PacmanOrphansDetector {
    fn id(&self) -> &'static str {
        "pacman_orphans"
    }

    fn detect(&self, ctx: &DetectorContext<'_>) -> Option<SourceFinding> {
        let orphans = ctx.pacman.find_orphans();
        if orphans.is_empty() {
            return None;
        }

        let mut total_size = 0u64;
        let mut items = Vec::with_capacity(orphans.len());
        for pkg in orphans {
            total_size = total_size.saturating_add(pkg.installed_size);
            items.push(SourceDetailItem {
                label: format!("{} {}", pkg.name, pkg.version),
                path: None,
                allocated_bytes: pkg.installed_size,
                apparent_bytes: pkg.installed_size,
            });
        }

        Some(SourceFinding {
            id: self.id().to_string(),
            name: "Paquets orphelins pacman".to_string(),
            program: "pacman".to_string(),
            category: SourceCategory::PackageManager,
            allocated_bytes: total_size,
            apparent_bytes: total_size,
            paths: Vec::new(),
            items,
            recommended_action: Some("pacman -Rns $(pacman -Qdtq)".to_string()),
            action_id: Some("pacman_orphans_remove".to_string()),
            confidence: Confidence::Certain,
            requires_root: true,
            notes: Some("Dépendances installées qui ne sont plus requises".to_string()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::SystemCommandRunner;
    use crate::pacman::PacmanDb;
    use std::fs;

    #[test]
    fn detects_pacman_cache_aur_and_orphans() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("root");
        let home = tmp.path().join("home");
        let pkg_cache = root.join("var/cache/pacman/pkg");
        fs::create_dir_all(&pkg_cache).unwrap();
        fs::write(
            pkg_cache.join("linux-7.3.9-1-x86_64.pkg.tar.zst"),
            vec![9u8; 32 * 1024],
        )
        .unwrap();

        let paru = home.join(".cache/paru/clone");
        fs::create_dir_all(&paru).unwrap();
        fs::write(paru.join("src.tar.gz"), vec![7u8; 16 * 1024]).unwrap();

        let pacman_dir = tmp.path().join("pacman_local");
        fs::create_dir_all(pacman_dir.join("orphan-1.0-1")).unwrap();
        fs::write(
            pacman_dir.join("orphan-1.0-1/desc"),
            "%NAME%\norphan\n%VERSION%\n1.0-1\n%SIZE%\n4194304\n%REASON%\n1\n",
        )
        .unwrap();
        fs::write(pacman_dir.join("orphan-1.0-1/files"), "%FILES%\n").unwrap();

        let db = PacmanDb::load_from(&pacman_dir);
        let runner = SystemCommandRunner::default();
        let ctx = DetectorContext {
            root,
            home,
            pacman: &db,
            tree: None,
            runner: &runner,
            include_open_deleted: false,
        };

        assert!(PacmanCacheDetector.detect(&ctx).unwrap().allocated_bytes >= 32 * 1024);
        assert!(AurBuildsDetector.detect(&ctx).unwrap().allocated_bytes >= 16 * 1024);
        let orphans = PacmanOrphansDetector.detect(&ctx).unwrap();
        assert_eq!(orphans.allocated_bytes, 4194304);
    }
}
