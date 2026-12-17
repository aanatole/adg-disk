//! Sérialisation binaire (`postcard`) compressée `zstd` avec écriture atomique.

use std::fs;
use std::path::Path;

use anyhow::{Context, Result};
use cendre_core::ScanTree;
use cendre_sources::{AttributionReport, PacmanDb};
use serde::{Serialize, de::DeserializeOwned};

const ZSTD_LEVEL: i32 = 3;

fn save_compressed<T: Serialize>(value: &T, path: &Path) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("création répertoire {}", parent.display()))?;
    }
    let encoded = postcard::to_stdvec(value).context("sérialisation postcard")?;
    let compressed = zstd::stream::encode_all(encoded.as_slice(), ZSTD_LEVEL)
        .context("compression zstd")?;
    let tmp_path = path.with_extension("tmp");
    fs::write(&tmp_path, compressed)
        .with_context(|| format!("écriture temporaire {}", tmp_path.display()))?;
    fs::rename(&tmp_path, path)
        .with_context(|| format!("remplacement atomique {}", path.display()))?;
    Ok(())
}

fn load_compressed<T: DeserializeOwned>(path: &Path) -> Result<T> {
    let raw = fs::read(path).with_context(|| format!("lecture {}", path.display()))?;
    let decoded = zstd::stream::decode_all(raw.as_slice()).context("décompression zstd")?;
    postcard::from_bytes(&decoded).context("désérialisation postcard")
}

pub fn save_snapshot(tree: &ScanTree, path: &Path) -> Result<()> {
    save_compressed(tree, path)
}

pub fn load_snapshot(path: &Path) -> Result<ScanTree> {
    load_compressed(path)
}

pub fn save_attribution_cache(report: &AttributionReport, path: &Path) -> Result<()> {
    save_compressed(report, path)
}

pub fn load_attribution_cache(path: &Path) -> Result<AttributionReport> {
    load_compressed(path)
}

pub fn save_pacman_cache(db: &PacmanDb, path: &Path) -> Result<()> {
    save_compressed(db, path)
}

pub fn load_pacman_cache(path: &Path) -> Result<PacmanDb> {
    load_compressed(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cendre_core::{FileKind, NodeId};
    use std::path::PathBuf;
    use std::time::Instant;

    #[test]
    fn snapshot_roundtrip_is_fast_and_lossless() {
        let tmp = tempfile::tempdir().unwrap();
        let snap_path = tmp.path().join("snapshots/root.cendre.zst");

        let mut tree = ScanTree::new(PathBuf::from("/"));
        let root = tree.add_root(4096, 4096, 100);
        for i in 0..5000u64 {
            let name = format!("file_{i:04}.bin");
            tree.add_child(root, name.as_bytes(), FileKind::File, 4096, 4096, 100);
        }
        tree.aggregate_bottom_up();

        save_snapshot(&tree, &snap_path).unwrap();

        let t0 = Instant::now();
        let loaded = load_snapshot(&snap_path).unwrap();
        let elapsed_ms = t0.elapsed().as_millis();

        assert_eq!(loaded.nodes.len(), tree.nodes.len());
        assert_eq!(
            loaded.get(NodeId::ROOT).unwrap().allocated_bytes,
            tree.get(NodeId::ROOT).unwrap().allocated_bytes
        );
        assert!(elapsed_ms < 300, "rechargement trop lent : {elapsed_ms} ms");
    }
}
