//! Persistance de Cendre : instantanés compressés `zstd` (< 300 ms) et historique `redb`.

pub mod history;
pub mod snapshot;

use std::path::{Path, PathBuf};

pub use history::{
    GrowthSummary, HistoryStore, OwnerDiff, OwnerSeries, ScanRecord, TimeSeriesPoint,
};
pub use snapshot::{
    load_attribution_cache, load_pacman_cache, load_snapshot, save_attribution_cache,
    save_pacman_cache, save_snapshot,
};

/// Emplacements standards des fichiers d'index Cendre (`~/.local/share/cendre`).
#[derive(Debug, Clone)]
pub struct IndexPaths {
    pub base_dir: PathBuf,
    pub snapshots_dir: PathBuf,
    pub history_db_path: PathBuf,
    pub pacman_cache_path: PathBuf,
}

impl IndexPaths {
    pub fn default_user() -> Self {
        let data_home = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
            .unwrap_or_else(|| PathBuf::from("/tmp"));
        Self::from_base(data_home.join("cendre"))
    }

    pub fn from_base(base_dir: PathBuf) -> Self {
        Self {
            snapshots_dir: base_dir.join("snapshots"),
            history_db_path: base_dir.join("history.redb"),
            pacman_cache_path: base_dir.join("pacman-db.zst"),
            base_dir,
        }
    }

    /// Chemin déterministe de l'instantané pour une racine scannée.
    pub fn snapshot_path_for(&self, root: &Path) -> PathBuf {
        let hash = fnv1a_64(root.to_string_lossy().as_bytes());
        self.snapshots_dir.join(format!("{hash:016x}.cendre.zst"))
    }

    /// Chemin du cache d'attribution pour une racine scannée.
    pub fn attribution_path_for(&self, root: &Path) -> PathBuf {
        let hash = fnv1a_64(root.to_string_lossy().as_bytes());
        self.snapshots_dir.join(format!("{hash:016x}.attr.zst"))
    }
}

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}
