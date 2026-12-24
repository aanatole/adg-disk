//! Disques, volumes APFS, montage, chiffrement et santé SMART sur macOS (`diskutil`, `smartctl`, `lsof`).

pub mod busy;
pub mod client;
pub mod demo;
pub mod diskutil;
pub mod model;
pub mod smart;

pub use busy::{parse_lsof_busy, processes_using};
pub use client::{Client, watch};
pub use diskutil::{
    DiskInfo, DiskList, build_storage_state, parse_apfs_list, parse_diskutil_info,
    parse_diskutil_list,
};
pub use model::{
    Drive, DriveKind, Health, HealthStatus, StorageState, Usage, Volume, VolumeContent,
};
pub use smart::parse_smartctl_json;
