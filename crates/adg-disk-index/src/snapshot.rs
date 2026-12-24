//! Sérialisation binaire (`postcard`) compressée `zstd` avec en-tête versionné `ADGD` et `fsync`.

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;

use adg_disk_core::ScanTree;
use adg_disk_sources::{AppRegistry, AttributionReport};
use anyhow::{Context, Result, bail};
use serde::{Serialize, de::DeserializeOwned};

const ZSTD_LEVEL: i32 = 3;
const MAGIC: &[u8; 4] = b"ADGD";
const SNAPSHOT_VERSION: u32 = 1;
const ATTRIBUTION_VERSION: u32 = 1;
const APP_REGISTRY_CACHE_VERSION: u32 = 1;

const MODE_PRIVATE: u32 = 0o600;

fn save_compressed<T: Serialize>(value: &T, path: &Path, version: u32, mode: u32) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("création répertoire {}", parent.display()))?;
    }
    let encoded = postcard::to_stdvec(value).context("sérialisation postcard")?;
    let compressed =
        zstd::stream::encode_all(encoded.as_slice(), ZSTD_LEVEL).context("compression zstd")?;

    let tmp_path = path.with_extension("tmp");
    {
        let mut f = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(mode)
            .open(&tmp_path)
            .with_context(|| format!("écriture temporaire {}", tmp_path.display()))?;
        f.set_permissions(fs::Permissions::from_mode(mode))?;
        f.write_all(MAGIC)?;
        f.write_all(&version.to_le_bytes())?;
        f.write_all(&compressed)?;
        f.sync_all()
            .with_context(|| format!("fsync {}", tmp_path.display()))?;
    }

    fs::rename(&tmp_path, path)
        .with_context(|| format!("remplacement atomique {}", path.display()))?;
    if let Some(parent) = path.parent()
        && let Ok(dir) = File::open(parent)
    {
        let _ = dir.sync_all();
    }
    Ok(())
}

fn load_compressed<T: DeserializeOwned>(path: &Path, expected_version: u32) -> Result<T> {
    let raw = fs::read(path).with_context(|| format!("lecture {}", path.display()))?;
    if raw.len() < 8 || &raw[0..4] != MAGIC {
        bail!("en-tête adg-disk invalide dans {}", path.display());
    }
    let version = u32::from_le_bytes(raw[4..8].try_into().expect("4 octets"));
    if version != expected_version {
        bail!(
            "version de format non supportée ({version} != {expected_version}) dans {}",
            path.display()
        );
    }
    let decoded = zstd::stream::decode_all(&raw[8..]).context("décompression zstd")?;
    postcard::from_bytes(&decoded).context("désérialisation postcard")
}

pub fn save_snapshot(tree: &ScanTree, path: &Path) -> Result<()> {
    save_compressed(tree, path, SNAPSHOT_VERSION, MODE_PRIVATE)
}

pub fn load_snapshot(path: &Path) -> Result<ScanTree> {
    load_compressed(path, SNAPSHOT_VERSION)
}

pub fn save_attribution_cache(report: &AttributionReport, path: &Path) -> Result<()> {
    save_compressed(report, path, ATTRIBUTION_VERSION, MODE_PRIVATE)
}

pub fn load_attribution_cache(path: &Path) -> Result<AttributionReport> {
    load_compressed(path, ATTRIBUTION_VERSION)
}

pub fn save_app_registry_cache(reg: &AppRegistry, path: &Path) -> Result<()> {
    save_compressed(reg, path, APP_REGISTRY_CACHE_VERSION, MODE_PRIVATE)
}

pub fn load_app_registry_cache(path: &Path) -> Result<AppRegistry> {
    load_compressed(path, APP_REGISTRY_CACHE_VERSION)
}
