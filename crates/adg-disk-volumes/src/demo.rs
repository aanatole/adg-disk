//! État macOS simulé en mémoire (activé par `ADG_DISK_DEMO_VOLUMES=1`).

use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

use anyhow::{Result, bail};
use zeroize::Zeroizing;

use crate::model::{
    Drive, DriveKind, Health, HealthStatus, StorageState, Usage, Volume, VolumeContent,
};

const GIB: u64 = 1024 * 1024 * 1024;

fn demo_store() -> &'static Mutex<StorageState> {
    static STORE: OnceLock<Mutex<StorageState>> = OnceLock::new();
    STORE.get_or_init(|| Mutex::new(initial_demo_state()))
}

fn initial_demo_state() -> StorageState {
    let mut nvme_health = Health::new(1_766_580_000);
    nvme_health.temperature_celsius = Some(37.0);
    nvme_health.power_on_hours = Some(1_240);
    nvme_health.wear_percent = Some(4);
    nvme_health.spare_percent = Some(100);
    nvme_health.bytes_written = Some(18_400 * GIB);
    nvme_health.power_cycles = Some(212);

    let mut ext_health = Health::new(1_766_580_000);
    ext_health.temperature_celsius = Some(41.0);
    ext_health.power_on_hours = Some(680);
    ext_health.wear_percent = Some(12);
    ext_health.media_errors = Some(1);
    ext_health.flag(HealthStatus::Warning, "1 erreur d'intégrité NVMe");

    StorageState {
        drives: vec![
            Drive {
                disk_id: "disk0".into(),
                name: "APPLE SSD AP1024Z".into(),
                device: Some(PathBuf::from("/dev/disk0")),
                kind: DriveKind::Nvme,
                size: 1000 * GIB,
                removable: false,
                media_available: true,
                smart: true,
                health: Some(nvme_health),
                volumes: vec![
                    Volume {
                        disk_id: "disk3s1s1".into(),
                        device: PathBuf::from("/dev/disk3s1s1"),
                        label: Some("Macintosh HD".into()),
                        uuid: Some("11111111-2222-3333-4444-555555555555".into()),
                        format: Some("apfs".into()),
                        size: 1000 * GIB,
                        read_only: true,
                        system: true,
                        content: VolumeContent::Filesystem {
                            mount_points: vec![PathBuf::from("/")],
                            usage: Some(Usage {
                                used: 11 * GIB,
                                total: 1000 * GIB,
                            }),
                        },
                    },
                    Volume {
                        disk_id: "disk3s5".into(),
                        device: PathBuf::from("/dev/disk3s5"),
                        label: Some("Data".into()),
                        uuid: Some("AAAAAAAA-BBBB-CCCC-DDDD-EEEEEEEEEEEE".into()),
                        format: Some("apfs".into()),
                        size: 1000 * GIB,
                        read_only: false,
                        system: true,
                        content: VolumeContent::Filesystem {
                            mount_points: vec![PathBuf::from("/System/Volumes/Data")],
                            usage: Some(Usage {
                                used: 428 * GIB,
                                total: 1000 * GIB,
                            }),
                        },
                    },
                ],
            },
            Drive {
                disk_id: "disk4".into(),
                name: "SanDisk Extreme Pro Thunderbolt".into(),
                device: Some(PathBuf::from("/dev/disk4")),
                kind: DriveKind::Usb,
                size: 2000 * GIB,
                removable: true,
                media_available: true,
                smart: true,
                health: Some(ext_health),
                volumes: vec![Volume {
                    disk_id: "disk5s1".into(),
                    device: PathBuf::from("/dev/disk5s1"),
                    label: Some("ARCHIVES".into()),
                    uuid: Some("99999999-8888-7777-6666-555555555555".into()),
                    format: Some("apfs".into()),
                    size: 2000 * GIB,
                    read_only: false,
                    system: false,
                    content: VolumeContent::Encrypted { unlocked: None },
                }],
            },
            Drive {
                disk_id: "disk6".into(),
                name: "Clé USB Samsung Bar Plus".into(),
                device: Some(PathBuf::from("/dev/disk6")),
                kind: DriveKind::Usb,
                size: 128 * GIB,
                removable: true,
                media_available: true,
                smart: false,
                health: None,
                volumes: vec![Volume {
                    disk_id: "disk6s1".into(),
                    device: PathBuf::from("/dev/disk6s1"),
                    label: Some("PHOTOS".into()),
                    uuid: Some("CAFE-BABE".into()),
                    format: Some("exfat".into()),
                    size: 128 * GIB,
                    read_only: false,
                    system: false,
                    content: VolumeContent::Filesystem {
                        mount_points: vec![PathBuf::from("/Volumes/PHOTOS")],
                        usage: Some(Usage {
                            used: 44 * GIB,
                            total: 128 * GIB,
                        }),
                    },
                }],
            },
        ],
        other_volumes: Vec::new(),
    }
}

pub fn state() -> StorageState {
    demo_store().lock().expect("demo store").clone()
}

pub fn mount(disk_id: &str, read_only: bool) -> Result<PathBuf> {
    let mut store = demo_store().lock().expect("demo store");
    let vol = find_vol_mut(&mut store, disk_id)?;
    let mp = PathBuf::from(format!("/Volumes/{}", vol.display_name()));
    vol.read_only = read_only;
    match &mut vol.content {
        VolumeContent::Filesystem { mount_points, .. } => {
            *mount_points = vec![mp.clone()];
            Ok(mp)
        }
        _ => bail!(
            "{} ne contient pas de système de fichiers",
            vol.display_name()
        ),
    }
}

pub fn unmount(disk_id: &str) -> Result<()> {
    let mut store = demo_store().lock().expect("demo store");
    let vol = find_vol_mut(&mut store, disk_id)?;
    if vol.is_critical() {
        bail!("{} est utilisé par macOS", vol.display_name());
    }
    match &mut vol.content {
        VolumeContent::Filesystem { mount_points, .. } => mount_points.clear(),
        VolumeContent::Encrypted {
            unlocked: Some(inner),
        } => {
            if let VolumeContent::Filesystem { mount_points, .. } = &mut inner.content {
                mount_points.clear();
            }
        }
        _ => {}
    }
    Ok(())
}

pub fn unlock(disk_id: &str, _passphrase: Zeroizing<String>) -> Result<Option<PathBuf>> {
    let mut store = demo_store().lock().expect("demo store");
    let vol = find_vol_mut(&mut store, disk_id)?;
    let mp = PathBuf::from(format!("/Volumes/{}", vol.display_name()));
    let inner = Volume {
        disk_id: vol.disk_id.clone(),
        device: vol.device.clone(),
        label: vol.label.clone(),
        uuid: vol.uuid.clone(),
        format: vol.format.clone(),
        size: vol.size,
        read_only: vol.read_only,
        system: vol.system,
        content: VolumeContent::Filesystem {
            mount_points: vec![mp.clone()],
            usage: Some(Usage {
                used: 620 * GIB,
                total: vol.size,
            }),
        },
    };
    vol.content = VolumeContent::Encrypted {
        unlocked: Some(Box::new(inner)),
    };
    Ok(Some(mp))
}

pub fn lock(disk_id: &str) -> Result<()> {
    let mut store = demo_store().lock().expect("demo store");
    let vol = find_vol_mut(&mut store, disk_id)?;
    if vol.is_critical() {
        bail!("{} est utilisé par macOS", vol.display_name());
    }
    vol.content = VolumeContent::Encrypted { unlocked: None };
    Ok(())
}

pub fn eject(disk_id: &str) -> Result<()> {
    let mut store = demo_store().lock().expect("demo store");
    let Some(idx) = store.drives.iter().position(|d| d.disk_id == disk_id) else {
        bail!("disque introuvable : {disk_id}");
    };
    if store.drives[idx].is_critical() {
        bail!("{} porte des volumes système macOS", store.drives[idx].name);
    }
    store.drives.remove(idx);
    Ok(())
}

pub fn refresh_health(disk_id: &str) -> Result<()> {
    let mut store = demo_store().lock().expect("demo store");
    let Some(drive) = store.drives.iter_mut().find(|d| d.disk_id == disk_id) else {
        bail!("disque introuvable : {disk_id}");
    };
    if let Some(health) = &mut drive.health {
        health.updated_at = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(health.updated_at);
    }
    Ok(())
}

fn find_vol_mut<'a>(store: &'a mut StorageState, disk_id: &str) -> Result<&'a mut Volume> {
    for drive in &mut store.drives {
        if let Some(vol) = drive.volumes.iter_mut().find(|v| v.disk_id == disk_id) {
            return Ok(vol);
        }
    }
    for vol in &mut store.other_volumes {
        if vol.disk_id == disk_id {
            return Ok(vol);
        }
    }
    bail!("volume introuvable : {disk_id}")
}
