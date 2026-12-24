//! Parseurs plist de `diskutil list -plist`, `diskutil info -plist` et `diskutil apfs list -plist`.

use std::collections::HashMap;
use std::io::Cursor;
use std::path::PathBuf;

use anyhow::{Context, Result};
use plist::{Dictionary, Value};

use crate::model::{
    Drive, DriveKind, Health, HealthStatus, StorageState, Usage, Volume, VolumeContent,
};

/// Métadonnées extraites de `diskutil list -plist`.
#[derive(Debug, Clone, Default)]
pub struct DiskList {
    pub whole_disks: Vec<String>,
    pub partitions_by_disk: HashMap<String, Vec<String>>,
    pub apfs_physical_to_container: HashMap<String, String>,
    pub apfs_container_volumes: HashMap<String, Vec<String>>,
}

/// Parse `diskutil list -plist` (XML ou binaire).
pub fn parse_diskutil_list(bytes: &[u8]) -> Result<DiskList> {
    let val = Value::from_reader(Cursor::new(bytes)).context("plist diskutil list invalide")?;
    let dict = val
        .as_dictionary()
        .context("diskutil list : dictionnaire attendu")?;

    let mut out = DiskList::default();
    if let Some(arr) = dict.get("WholeDisks").and_then(Value::as_array) {
        out.whole_disks = arr
            .iter()
            .filter_map(Value::as_string)
            .map(ToOwned::to_owned)
            .collect();
    }

    if let Some(arr) = dict.get("AllDisksAndPartitions").and_then(Value::as_array) {
        for item in arr {
            let Some(d) = item.as_dictionary() else {
                continue;
            };
            let Some(disk_id) = dict_str(d, "DeviceIdentifier") else {
                continue;
            };
            if let Some(parts) = d.get("Partitions").and_then(Value::as_array) {
                let mut ids = Vec::new();
                for part in parts {
                    if let Some(pd) = part.as_dictionary()
                        && let Some(pid) = dict_str(pd, "DeviceIdentifier")
                    {
                        ids.push(pid.to_string());
                    }
                }
                out.partitions_by_disk.insert(disk_id.to_string(), ids);
            }
            if let Some(vols) = d.get("APFSVolumes").and_then(Value::as_array) {
                let mut vids = Vec::new();
                for vol in vols {
                    if let Some(vd) = vol.as_dictionary()
                        && let Some(vid) = dict_str(vd, "DeviceIdentifier")
                    {
                        vids.push(vid.to_string());
                    }
                }
                out.apfs_container_volumes.insert(disk_id.to_string(), vids);
            }
        }
    }

    Ok(out)
}

/// Parse `diskutil apfs list -plist` pour associer chaque conteneur APFS à ses disques physiques.
pub fn parse_apfs_list(bytes: &[u8]) -> Result<HashMap<String, Vec<String>>> {
    let val = Value::from_reader(Cursor::new(bytes)).context("plist apfs list invalide")?;
    let dict = val
        .as_dictionary()
        .context("diskutil apfs list : dictionnaire attendu")?;

    let mut container_to_physicals: HashMap<String, Vec<String>> = HashMap::new();
    if let Some(containers) = dict.get("Containers").and_then(Value::as_array) {
        for c in containers {
            let Some(cd) = c.as_dictionary() else {
                continue;
            };
            let Some(cid) = dict_str(cd, "ContainerReference") else {
                continue;
            };
            let mut phys = Vec::new();
            if let Some(stores) = cd.get("PhysicalStores").and_then(Value::as_array) {
                for store in stores {
                    if let Some(sd) = store.as_dictionary()
                        && let Some(sid) = dict_str(sd, "DeviceIdentifier")
                    {
                        phys.push(sid.to_string());
                    }
                }
            }
            container_to_physicals.insert(cid.to_string(), phys);
        }
    }
    Ok(container_to_physicals)
}

/// Métadonnées extraites de `diskutil info -plist <id>`.
#[derive(Debug, Clone, Default)]
pub struct DiskInfo {
    pub disk_id: String,
    pub device_node: PathBuf,
    pub media_name: Option<String>,
    pub volume_name: Option<String>,
    pub volume_uuid: Option<String>,
    pub fs_type: Option<String>,
    pub mount_point: Option<PathBuf>,
    pub total_size: u64,
    pub removable: bool,
    pub internal: bool,
    pub solid_state: bool,
    pub virtual_or_image: bool,
    pub bus_protocol: Option<String>,
    pub parent_whole_disk: Option<String>,
    pub encrypted: bool,
    pub locked: bool,
    pub read_only: bool,
    pub smart_status: Option<String>,
    pub content: Option<String>,
}

/// Parse `diskutil info -plist <id>`.
pub fn parse_diskutil_info(bytes: &[u8]) -> Result<DiskInfo> {
    let val = Value::from_reader(Cursor::new(bytes)).context("plist diskutil info invalide")?;
    let d = val
        .as_dictionary()
        .context("diskutil info : dictionnaire attendu")?;

    let disk_id = dict_str(d, "DeviceIdentifier")
        .unwrap_or_default()
        .to_string();
    let device_node = dict_str(d, "DeviceNode")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(format!("/dev/{disk_id}")));
    let total_size = dict_u64(d, "TotalSize")
        .or_else(|| dict_u64(d, "Size"))
        .unwrap_or(0);
    let mount_point = dict_str(d, "MountPoint")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);
    let virtual_or_image = dict_bool(d, "VirtualOrPhysical")
        .map(|_| false)
        .unwrap_or_else(|| {
            dict_str(d, "VirtualOrPhysical").is_some_and(|s| s.eq_ignore_ascii_case("virtual"))
        });

    Ok(DiskInfo {
        disk_id,
        device_node,
        media_name: dict_str(d, "MediaName")
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned),
        volume_name: dict_str(d, "VolumeName")
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned),
        volume_uuid: dict_str(d, "VolumeUUID")
            .or_else(|| dict_str(d, "DiskUUID"))
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned),
        fs_type: dict_str(d, "FilesystemType")
            .or_else(|| dict_str(d, "FilesystemName"))
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned),
        mount_point,
        total_size,
        removable: dict_bool(d, "RemovableMedia").unwrap_or(false)
            || dict_bool(d, "Removable").unwrap_or(false)
            || !dict_bool(d, "Internal").unwrap_or(true),
        internal: dict_bool(d, "Internal").unwrap_or(true),
        solid_state: dict_bool(d, "SolidState").unwrap_or(false),
        virtual_or_image,
        bus_protocol: dict_str(d, "BusProtocol").map(ToOwned::to_owned),
        parent_whole_disk: dict_str(d, "ParentWholeDisk").map(ToOwned::to_owned),
        encrypted: dict_bool(d, "Encryption").unwrap_or(false)
            || dict_bool(d, "FileVault").unwrap_or(false),
        locked: dict_bool(d, "Locked").unwrap_or(false),
        read_only: dict_bool(d, "Writable").map(|w| !w).unwrap_or(false)
            || dict_bool(d, "VolumeReadOnly").unwrap_or(false),
        smart_status: dict_str(d, "SMARTStatus")
            .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("Not Supported"))
            .map(ToOwned::to_owned),
        content: dict_str(d, "Content").map(ToOwned::to_owned),
    })
}

/// Construit un `StorageState` cohérent à partir des données `diskutil` + `smartctl` optionnel.
pub fn build_storage_state(
    list: &DiskList,
    apfs_containers: &HashMap<String, Vec<String>>,
    infos: &HashMap<String, DiskInfo>,
    smart_health: &HashMap<String, Health>,
) -> StorageState {
    // Associer chaque conteneur APFS synthétisé à son disque physique parent.
    let mut container_to_parent_disk: HashMap<String, String> = HashMap::new();
    for (container_id, physical_stores) in apfs_containers {
        if let Some(store_id) = physical_stores.first()
            && let Some(store_info) = infos.get(store_id)
            && let Some(parent) = &store_info.parent_whole_disk
        {
            container_to_parent_disk.insert(container_id.clone(), parent.clone());
        }
    }

    let mut drives_map: HashMap<String, Drive> = HashMap::new();
    let mut drive_order: Vec<String> = Vec::new();
    let mut other_volumes: Vec<Volume> = Vec::new();

    for whole_id in &list.whole_disks {
        let Some(info) = infos.get(whole_id) else {
            continue;
        };
        // Les conteneurs APFS synthétisés sont rattachés à leur disque physique parent.
        if container_to_parent_disk.contains_key(whole_id) {
            continue;
        }
        let kind = classify_drive(info);
        let smart_from_diskutil = info
            .smart_status
            .as_deref()
            .and_then(health_from_smart_status);
        let health = smart_health.get(whole_id).cloned().or(smart_from_diskutil);
        let smart_supported = info.smart_status.is_some() || smart_health.contains_key(whole_id);

        let drive = Drive {
            disk_id: whole_id.clone(),
            name: info
                .media_name
                .clone()
                .unwrap_or_else(|| format!("Disque {whole_id}")),
            device: Some(info.device_node.clone()),
            kind,
            size: info.total_size,
            removable: info.removable,
            media_available: info.total_size > 0,
            smart: smart_supported,
            health,
            volumes: Vec::new(),
        };
        drives_map.insert(whole_id.clone(), drive);
        drive_order.push(whole_id.clone());
    }

    // Ajouter les partitions classiques (non-Conteneur APFS).
    for (whole_id, part_ids) in &list.partitions_by_disk {
        let Some(drive) = drives_map.get_mut(whole_id) else {
            continue;
        };
        for pid in part_ids {
            let Some(pinfo) = infos.get(pid) else {
                continue;
            };
            if pinfo.content.as_deref() == Some("Apple_APFS") {
                continue;
            }
            drive.volumes.push(volume_from_info(pinfo));
        }
    }

    // Ajouter les volumes APFS rattachés à leur disque physique parent.
    for (container_id, vol_ids) in &list.apfs_container_volumes {
        let parent_disk = container_to_parent_disk.get(container_id);
        for vid in vol_ids {
            let Some(vinfo) = infos.get(vid) else {
                continue;
            };
            let vol = volume_from_info(vinfo);
            if let Some(pid) = parent_disk
                && let Some(drive) = drives_map.get_mut(pid)
            {
                drive.volumes.push(vol);
            } else {
                other_volumes.push(vol);
            }
        }
    }

    let drives = drive_order
        .into_iter()
        .filter_map(|id| drives_map.remove(&id))
        .collect();

    StorageState {
        drives,
        other_volumes,
    }
}

fn volume_from_info(info: &DiskInfo) -> Volume {
    let mount_points = info
        .mount_point
        .clone()
        .into_iter()
        .collect::<Vec<PathBuf>>();
    let usage = info.mount_point.as_deref().and_then(Usage::for_mount);
    let inner_fs = Volume {
        disk_id: info.disk_id.clone(),
        device: info.device_node.clone(),
        label: info.volume_name.clone(),
        uuid: info.volume_uuid.clone(),
        format: info.fs_type.clone(),
        size: info.total_size,
        read_only: info.read_only,
        system: info.internal,
        content: VolumeContent::Filesystem {
            mount_points,
            usage,
        },
    };

    if info.encrypted {
        let unlocked = if info.locked {
            None
        } else {
            Some(Box::new(inner_fs))
        };
        Volume {
            disk_id: info.disk_id.clone(),
            device: info.device_node.clone(),
            label: info.volume_name.clone(),
            uuid: info.volume_uuid.clone(),
            format: info.fs_type.clone().or_else(|| Some("apfs".into())),
            size: info.total_size,
            read_only: info.read_only,
            system: info.internal,
            content: VolumeContent::Encrypted { unlocked },
        }
    } else {
        inner_fs
    }
}

fn classify_drive(info: &DiskInfo) -> DriveKind {
    let bus = info
        .bus_protocol
        .as_deref()
        .unwrap_or("")
        .to_ascii_lowercase();
    if bus.contains("nvme") || (info.internal && info.solid_state) {
        DriveKind::Nvme
    } else if bus.contains("usb") || bus.contains("thunderbolt") {
        DriveKind::Usb
    } else if bus.contains("sd") || bus.contains("card") {
        DriveKind::Card
    } else if bus.contains("optical") || bus.contains("cd") || bus.contains("dvd") {
        DriveKind::Optical
    } else if info.solid_state {
        DriveKind::Ssd
    } else {
        DriveKind::HardDisk
    }
}

fn health_from_smart_status(status: &str) -> Option<Health> {
    let now = jiff::Timestamp::now().as_second().max(0) as u64;
    let mut h = Health::new(now);
    match status {
        "Verified" => Some(h),
        "Failing" => {
            h.flag(
                HealthStatus::Failing,
                "diskutil signale un état SMART défaillant",
            );
            Some(h)
        }
        _ => None,
    }
}

fn dict_str<'a>(dict: &'a Dictionary, key: &str) -> Option<&'a str> {
    dict.get(key).and_then(Value::as_string)
}

fn dict_bool(dict: &Dictionary, key: &str) -> Option<bool> {
    dict.get(key).and_then(Value::as_boolean)
}

fn dict_u64(dict: &Dictionary, key: &str) -> Option<u64> {
    dict.get(key)
        .and_then(Value::as_unsigned_integer)
        .or_else(|| {
            dict.get(key)
                .and_then(Value::as_signed_integer)
                .filter(|&v| v >= 0)
                .map(|v| v as u64)
        })
}
