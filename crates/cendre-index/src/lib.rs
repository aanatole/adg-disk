//! Persistance de Cendre : instantanés compressés `zstd`, état système `/var/lib/cendre` et historique `redb`.

pub mod history;
pub mod snapshot;

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use cendre_sources::{PacmanDb, pacman::DEFAULT_PACMAN_LOCAL_DIR};

pub use history::{
    GrowthSummary, HistoryStore, OwnerDiff, OwnerSeries, ScanRecord, TimeSeriesPoint,
};
pub use snapshot::{
    ObservedCreator, load_attribution_cache, load_observed_creators_file, load_pacman_cache,
    load_snapshot, save_attribution_cache, save_observed_creators, save_pacman_cache,
    save_snapshot,
};

/// Répertoire d'état système partagé (écrit par root/hook/helper, lisible par tous).
pub const SYSTEM_STATE_DIR: &str = "/var/lib/cendre";

/// Emplacements standards des fichiers d'index Cendre.
#[derive(Debug, Clone)]
pub struct IndexPaths {
    pub base_dir: PathBuf,
    pub snapshots_dir: PathBuf,
    pub history_db_path: PathBuf,
    pub pacman_cache_path: PathBuf,
    pub system_pacman_cache_path: PathBuf,
    pub system_observed_path: PathBuf,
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
        let sys_dir = PathBuf::from(SYSTEM_STATE_DIR);
        Self {
            snapshots_dir: base_dir.join("snapshots"),
            history_db_path: base_dir.join("history.redb"),
            pacman_cache_path: base_dir.join("pacman-db.zst"),
            system_pacman_cache_path: sys_dir.join("pacman-db.zst"),
            system_observed_path: sys_dir.join("observed.zst"),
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

/// Charge la base pacman en préférant le cache système `/var/lib/cendre/pacman-db.zst`
/// puis le cache utilisateur, tout en invalidant automatiquement tout cache plus ancien
/// que `/var/lib/pacman/local`.
pub fn load_pacman_db_smart(paths: &IndexPaths) -> PacmanDb {
    load_pacman_db_smart_from(
        Path::new(DEFAULT_PACMAN_LOCAL_DIR),
        &paths.system_pacman_cache_path,
        &paths.pacman_cache_path,
    )
}

pub fn load_pacman_db_smart_from(
    pacman_local_dir: &Path,
    system_cache: &Path,
    user_cache: &Path,
) -> PacmanDb {
    let local_mtime = fs::metadata(pacman_local_dir)
        .and_then(|m| m.modified())
        .ok();

    if is_cache_fresh(system_cache, local_mtime)
        && let Ok(db) = load_pacman_cache(system_cache)
    {
        return db;
    }

    if is_cache_fresh(user_cache, local_mtime)
        && let Ok(db) = load_pacman_cache(user_cache)
    {
        return db;
    }

    let db = PacmanDb::load_from(pacman_local_dir);
    if !db.is_empty() {
        let target = if unsafe { libc::geteuid() } == 0 {
            system_cache
        } else {
            user_cache
        };
        let _ = save_pacman_cache(&db, target);
    }
    db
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

/// Charge les créateurs observés (Couche 5) accessibles à l'utilisateur `uid` :
/// combine `/var/lib/cendre/observed.zst` (filtré sur `uid == 0 || uid == current_uid`)
/// et l'historique utilisateur `history.redb`.
pub fn load_observed_creators_for_uid(paths: &IndexPaths, uid: u32) -> HashMap<String, String> {
    let mut merged = HashMap::new();
    if let Ok(sys_map) = load_observed_creators_file(&paths.system_observed_path) {
        for (path, entry) in sys_map {
            if entry.uid == 0 || entry.uid == uid {
                merged.insert(path, entry.owner);
            }
        }
    }
    if let Ok(history) = HistoryStore::open(&paths.history_db_path)
        && let Ok(user_map) = history.load_observed_creators()
    {
        merged.extend(user_map);
    }
    merged
}

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread::sleep;
    use std::time::Duration;

    #[test]
    fn stale_pacman_cache_is_invalidated_automatically() {
        let tmp = tempfile::tempdir().unwrap();
        let pacman_dir = tmp.path().join("pacman_local");
        let sys_cache = tmp.path().join("sys/pacman-db.zst");
        let user_cache = tmp.path().join("user/pacman-db.zst");

        fs::create_dir_all(pacman_dir.join("pkg1-1.0-1")).unwrap();
        fs::write(
            pacman_dir.join("pkg1-1.0-1/desc"),
            "%NAME%\npkg1\n%VERSION%\n1.0-1\n",
        )
        .unwrap();

        let db1 = load_pacman_db_smart_from(&pacman_dir, &sys_cache, &user_cache);
        assert_eq!(db1.packages.len(), 1);
        assert!(user_cache.exists());

        // Simuler une transaction pacman ultérieure mettant à jour le répertoire local.
        sleep(Duration::from_millis(50));
        fs::create_dir_all(pacman_dir.join("pkg2-1.0-1")).unwrap();
        fs::write(
            pacman_dir.join("pkg2-1.0-1/desc"),
            "%NAME%\npkg2\n%VERSION%\n1.0-1\n",
        )
        .unwrap();
        // Toucher le dossier parent pour mettre à jour son mtime de manière certaine
        let marker = pacman_dir.join(".touch");
        fs::write(&marker, b"").unwrap();
        fs::remove_file(&marker).unwrap();

        let db2 = load_pacman_db_smart_from(&pacman_dir, &sys_cache, &user_cache);
        assert_eq!(
            db2.packages.len(),
            2,
            "le cache obsolète aurait dû être invalidé"
        );
    }
}
