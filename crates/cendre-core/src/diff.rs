//! Comparaison entre deux scans (ou deux agrégats de répertoires).

use std::collections::{BTreeSet, HashMap};

use serde::{Deserialize, Serialize};

use crate::tree::ScanTree;

/// Entrée de différence entre deux états.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiffEntry {
    pub path: String,
    pub old_allocated: u64,
    pub new_allocated: u64,
    pub delta_allocated: i64,
    pub old_apparent: u64,
    pub new_apparent: u64,
    pub delta_apparent: i64,
}

/// Résultat global d'un diff entre deux scans.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScanDiff {
    pub total_old_allocated: u64,
    pub total_new_allocated: u64,
    pub total_delta_allocated: i64,
    pub entries: Vec<DiffEntry>,
}

/// Compare deux `ScanTree` jusqu'à la profondeur `max_depth`.
pub fn diff_trees(old: &ScanTree, new: &ScanTree, max_depth: usize) -> ScanDiff {
    let old_map = old.summary_at_depth(max_depth);
    let new_map = new.summary_at_depth(max_depth);
    let old_total = old.nodes.first().map(|n| n.allocated_bytes).unwrap_or(0);
    let new_total = new.nodes.first().map(|n| n.allocated_bytes).unwrap_or(0);
    diff_maps(&old_map, &new_map, old_total, new_total)
}

/// Compare deux cartes `chemin -> (allocated, apparent)`.
pub fn diff_maps(
    old_map: &HashMap<String, (u64, u64)>,
    new_map: &HashMap<String, (u64, u64)>,
    total_old_allocated: u64,
    total_new_allocated: u64,
) -> ScanDiff {
    let keys: BTreeSet<&String> = old_map.keys().chain(new_map.keys()).collect();
    let mut entries = Vec::new();
    for key in keys {
        let (old_alloc, old_app) = old_map.get(key).copied().unwrap_or((0, 0));
        let (new_alloc, new_app) = new_map.get(key).copied().unwrap_or((0, 0));
        let delta_alloc = new_alloc as i64 - old_alloc as i64;
        let delta_app = new_app as i64 - old_app as i64;
        if delta_alloc != 0 || delta_app != 0 {
            entries.push(DiffEntry {
                path: key.clone(),
                old_allocated: old_alloc,
                new_allocated: new_alloc,
                delta_allocated: delta_alloc,
                old_apparent: old_app,
                new_apparent: new_app,
                delta_apparent: delta_app,
            });
        }
    }
    entries.sort_unstable_by(|a, b| {
        b.delta_allocated
            .abs()
            .cmp(&a.delta_allocated.abs())
            .then_with(|| a.path.cmp(&b.path))
    });
    ScanDiff {
        total_old_allocated,
        total_new_allocated,
        total_delta_allocated: total_new_allocated as i64 - total_old_allocated as i64,
        entries,
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use crate::tree::{FileKind, ScanTree};

    use super::*;

    #[test]
    fn diff_detects_growth_and_shrink() {
        let mut old = ScanTree::new(PathBuf::from("/data"));
        let r1 = old.add_root(0, 0, 1);
        let d1 = old.add_child(r1, b"cache", FileKind::Directory, 0, 0, 1);
        old.add_child(d1, b"a.bin", FileKind::File, 4096, 4096, 1);
        old.aggregate_bottom_up();

        let mut new = ScanTree::new(PathBuf::from("/data"));
        let r2 = new.add_root(0, 0, 2);
        let d2 = new.add_child(r2, b"cache", FileKind::Directory, 0, 0, 2);
        new.add_child(d2, b"a.bin", FileKind::File, 4096, 4096, 2);
        new.add_child(d2, b"b.bin", FileKind::File, 8192, 8192, 2);
        new.aggregate_bottom_up();

        let diff = diff_trees(&old, &new, 2);
        assert_eq!(diff.total_delta_allocated, 8192);
        let cache_diff = diff
            .entries
            .iter()
            .find(|e| e.path == "/data/cache")
            .unwrap();
        assert_eq!(cache_diff.delta_allocated, 8192);
    }
}
