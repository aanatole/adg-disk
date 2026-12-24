//! Persistance d'adg-disk : instantanés compressés `zstd`, registre d'applications et historique `redb`.

pub mod history;
pub mod snapshot;

use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use adg_disk_sources::AppRegistry;

pub use history::{
    GrowthSummary, HistoryStore, OwnerDiff, OwnerSeries, ScanRecord, TimeSeriesPoint,
};
pub use snapshot::{
    load_app_registry_cache, load_attribution_cache, load_snapshot, save_app_registry_cache,
    save_attribution_cache, save_snapshot,
};

/// Emplacements standards des fichiers d'index adg-disk.
#[derive(Debug, Clone)]
pub struct IndexPaths {
    pub base_dir: PathBuf,
    pub snapshots_dir: PathBuf,
    pub history_db_path: PathBuf,
    pub app_registry_cache_path: PathBuf,
}

impl IndexPaths {
    pub fn default_user() -> Self {
        if let Some(dir) = std::env::var_os("ADG_DISK_DATA_DIR").map(PathBuf::from) {
            return Self::from_base(dir);
        }
        #[cfg(target_os = "macos")]
        {
            let home = std::env::var_os("HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("/tmp"));
            Self::from_base(home.join("Library/Application Support/adg-disk"))
        }
        #[cfg(not(target_os = "macos"))]
        {
            let data_home = std::env::var_os("XDG_DATA_HOME")
                .map(PathBuf::from)
                .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
                .unwrap_or_else(|| PathBuf::from("/tmp"));
            Self::from_base(data_home.join("adg-disk"))
        }
    }

    pub fn from_base(base_dir: PathBuf) -> Self {
        Self {
            snapshots_dir: base_dir.join("snapshots"),
            history_db_path: base_dir.join("history.redb"),
            app_registry_cache_path: base_dir.join("app-registry.zst"),
            base_dir,
        }
    }

    /// Chemin déterministe de l'instantané pour une racine scannée.
    pub fn snapshot_path_for(&self, root: &Path) -> PathBuf {
        let hash = fnv1a_64(root.to_string_lossy().as_bytes());
        self.snapshots_dir.join(format!("{hash:016x}.zst"))
    }

    /// Chemin du cache d'attribution pour une racine scannée.
    pub fn attribution_path_for(&self, root: &Path) -> PathBuf {
        let hash = fnv1a_64(root.to_string_lossy().as_bytes());
        self.snapshots_dir.join(format!("{hash:016x}.attr.zst"))
    }
}

/// Charge le registre d'applications/Homebrew depuis le cache s'il est plus récent que les dossiers surveillés.
pub fn load_app_registry_smart(paths: &IndexPaths) -> AppRegistry {
    let newest_watch_mtime = AppRegistry::default_watch_dirs()
        .into_iter()
        .filter_map(|p| fs::metadata(p).and_then(|m| m.modified()).ok())
        .max();

    if is_cache_fresh(&paths.app_registry_cache_path, newest_watch_mtime)
        && let Ok(reg) = load_app_registry_cache(&paths.app_registry_cache_path)
    {
        return reg;
    }

    let reg = AppRegistry::load_default();
    if !reg.is_empty() {
        let _ = save_app_registry_cache(&reg, &paths.app_registry_cache_path);
    }
    reg
}

fn is_cache_fresh(cache_path: &Path, source_mtime: Option<SystemTime>) -> bool {
    let Ok(cache_mtime) = fs::metadata(cache_path).and_then(|m| m.modified()) else {
        return false;
    };
    match source_mtime {
        Some(src) => cache_mtime >= src,
        None => true,
    }
}

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

#[cfg(test)]
mod tests {
    use super::*;
    use adg_disk_core::{FileKind, ScanTree};
    use adg_disk_sources::{AttributionReport, OwnerLayer, ProgramUsage};

    #[test]
    fn snapshot_and_history_roundtrip() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = IndexPaths::from_base(tmp.path().join("idx"));

        let mut tree = ScanTree::new(PathBuf::from("/Users/alice"));
        let root = tree.add_root(0, 0, 1_700_000_000);
        let lib = tree.add_child(root, b"Library", FileKind::Directory, 0, 0, 1_700_000_000);
        tree.add_child(lib, b"cache.bin", FileKind::File, 8192, 8192, 1_700_000_000);
        tree.aggregate_bottom_up();

        let snap = paths.snapshot_path_for(&tree.root_path);
        save_snapshot(&tree, &snap).unwrap();
        let loaded = load_snapshot(&snap).unwrap();
        assert_eq!(loaded.root_path, tree.root_path);
        assert_eq!(loaded.nodes.len(), tree.nodes.len());

        let report = AttributionReport {
            programs: vec![ProgramUsage {
                owner_id: 0,
                name: "Safari".into(),
                layer: OwnerLayer::LibraryPath,
                confidence: adg_disk_core::Confidence::Medium,
                allocated_bytes: 8192,
                apparent_bytes: 8192,
                entry_count: 1,
                top_paths: Vec::new(),
            }],
            orphan_bytes: 0,
            orphan_apparent_bytes: 0,
            total_allocated_bytes: 8192,
            owner_names: vec!["Safari".into()],
            owner_layers: vec![OwnerLayer::LibraryPath],
        };
        let attr_path = paths.attribution_path_for(&tree.root_path);
        save_attribution_cache(&report, &attr_path).unwrap();
        let loaded_attr = load_attribution_cache(&attr_path).unwrap();
        assert_eq!(loaded_attr.programs[0].name, "Safari");

        let mut hist = HistoryStore::open(&paths.history_db_path).unwrap();
        let id = hist.record_scan(&tree, &report, 3).unwrap();
        assert_eq!(id, 1);
    }
}
