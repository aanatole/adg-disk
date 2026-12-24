//! Modèle des disques physiques et volumes macOS / APFS.

use std::path::{Path, PathBuf};

use anyhow::{Result, bail};
use serde::Serialize;

/// Points de montage système macOS protégés contre démontage, verrouillage et éjection.
const CRITICAL_MOUNTS: [&str; 10] = [
    "/",
    "/System/Volumes/Data",
    "/System/Volumes/VM",
    "/System/Volumes/Preboot",
    "/System/Volumes/Update",
    "/System/Volumes/Recovery",
    "/System/Volumes/Hardware",
    "/System/Volumes/xarts",
    "/System/Volumes/iSCPreboot",
    "/private/var/vm",
];

/// Disques physiques et volumes sans disque parent connu (images disque DMG, volumes réseau…).
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct StorageState {
    pub drives: Vec<Drive>,
    pub other_volumes: Vec<Volume>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Drive {
    pub disk_id: String,
    pub name: String,
    /// Périphérique du disque entier (`/dev/disk0`, `/dev/disk4`, …).
    pub device: Option<PathBuf>,
    pub kind: DriveKind,
    pub size: u64,
    pub removable: bool,
    pub media_available: bool,
    pub smart: bool,
    pub health: Option<Health>,
    pub volumes: Vec<Volume>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DriveKind {
    Nvme,
    Ssd,
    HardDisk,
    Usb,
    Card,
    Optical,
}

impl DriveKind {
    pub fn label_fr(self) -> &'static str {
        match self {
            Self::Nvme => "SSD NVMe",
            Self::Ssd => "SSD",
            Self::HardDisk => "Disque dur",
            Self::Usb => "USB / Thunderbolt",
            Self::Card => "Carte mémoire",
            Self::Optical => "Lecteur optique",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Volume {
    pub disk_id: String,
    pub device: PathBuf,
    pub label: Option<String>,
    pub uuid: Option<String>,
    /// Type détecté : `apfs`, `exfat`, `msdos`, `hfs`, …
    pub format: Option<String>,
    pub size: u64,
    pub read_only: bool,
    /// Volume interne au système macOS.
    pub system: bool,
    pub content: VolumeContent,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum VolumeContent {
    Filesystem {
        mount_points: Vec<PathBuf>,
        usage: Option<Usage>,
    },
    /// Volume chiffré (FileVault / APFS chiffré), avec son contenu une fois déverrouillé.
    Encrypted {
        unlocked: Option<Box<Volume>>,
    },
    Swap {
        active: bool,
    },
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Usage {
    pub used: u64,
    pub total: u64,
}

impl Usage {
    #[allow(clippy::unnecessary_cast)]
    pub fn for_mount(mount_point: &Path) -> Option<Self> {
        use std::ffi::CString;
        use std::mem::MaybeUninit;
        use std::os::unix::ffi::OsStrExt;

        let c_path = CString::new(mount_point.as_os_str().as_bytes()).ok()?;
        let mut st = MaybeUninit::<libc::statvfs>::uninit();
        let rc = unsafe { libc::statvfs(c_path.as_ptr(), st.as_mut_ptr()) };
        if rc != 0 {
            return None;
        }
        let st = unsafe { st.assume_init() };
        let frsize = if st.f_frsize > 0 {
            st.f_frsize as u64
        } else {
            st.f_bsize as u64
        };
        let total = (st.f_blocks as u64).saturating_mul(frsize);
        if total == 0 {
            return None;
        }
        let free = (st.f_bavail as u64).saturating_mul(frsize);
        Some(Self {
            used: total.saturating_sub(free),
            total,
        })
    }

    pub fn ratio(self) -> f32 {
        if self.total == 0 {
            0.0
        } else {
            self.used as f32 / self.total as f32
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HealthStatus {
    Good,
    Warning,
    Failing,
}

impl HealthStatus {
    pub fn label_fr(self) -> &'static str {
        match self {
            Self::Good => "Bon",
            Self::Warning => "À surveiller",
            Self::Failing => "Défaillant",
        }
    }
}

/// Santé SMART / NVMe. Une mesure absente vaut `None`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Health {
    pub status: HealthStatus,
    pub warnings: Vec<String>,
    pub updated_at: u64,
    pub temperature_celsius: Option<f64>,
    pub power_on_hours: Option<u64>,
    pub wear_percent: Option<u64>,
    pub spare_percent: Option<u64>,
    pub bytes_written: Option<u64>,
    pub power_cycles: Option<u64>,
    pub unsafe_shutdowns: Option<u64>,
    pub media_errors: Option<u64>,
    pub bad_sectors: Option<u64>,
}

impl Health {
    pub fn new(updated_at: u64) -> Self {
        Self {
            status: HealthStatus::Good,
            warnings: Vec::new(),
            updated_at,
            temperature_celsius: None,
            power_on_hours: None,
            wear_percent: None,
            spare_percent: None,
            bytes_written: None,
            power_cycles: None,
            unsafe_shutdowns: None,
            media_errors: None,
            bad_sectors: None,
        }
    }

    pub fn flag(&mut self, status: HealthStatus, warning: impl Into<String>) {
        if self.status != HealthStatus::Failing {
            self.status = status;
        }
        self.warnings.push(warning.into());
    }
}

impl StorageState {
    pub fn volumes(&self) -> impl Iterator<Item = &Volume> {
        self.drives
            .iter()
            .flat_map(|d| d.volumes.iter())
            .chain(self.other_volumes.iter())
    }

    pub fn find_volume(&self, query: &str) -> Result<&Volume> {
        let q = query.trim();
        let dev_query = if q.starts_with("disk") {
            format!("/dev/{q}")
        } else {
            q.to_string()
        };
        let found = self.volumes().flat_map(Volume::with_contents).find(|v| {
            v.disk_id.eq_ignore_ascii_case(q)
                || v.device == Path::new(q)
                || v.device == Path::new(&dev_query)
                || v.label
                    .as_deref()
                    .is_some_and(|l| l.eq_ignore_ascii_case(q))
                || v.uuid.as_deref().is_some_and(|u| u.eq_ignore_ascii_case(q))
                || v.mount_points().iter().any(|mp| mp == Path::new(q))
        });
        match found {
            Some(v) => Ok(v),
            None => bail!("volume introuvable : {query}"),
        }
    }

    pub fn find_drive(&self, query: &str) -> Result<&Drive> {
        let q = query.trim();
        let dev_query = if q.starts_with("disk") {
            format!("/dev/{q}")
        } else {
            q.to_string()
        };
        let found = self.drives.iter().find(|d| {
            d.disk_id.eq_ignore_ascii_case(q)
                || d.name.eq_ignore_ascii_case(q)
                || d.device
                    .as_deref()
                    .is_some_and(|dev| dev == Path::new(q) || dev == Path::new(&dev_query))
                || d.volumes.iter().any(|v| {
                    v.with_contents().any(|sub| {
                        sub.disk_id.eq_ignore_ascii_case(q)
                            || sub.device == Path::new(q)
                            || sub.device == Path::new(&dev_query)
                            || sub
                                .label
                                .as_deref()
                                .is_some_and(|l| l.eq_ignore_ascii_case(q))
                            || sub
                                .uuid
                                .as_deref()
                                .is_some_and(|u| u.eq_ignore_ascii_case(q))
                            || sub.mount_points().iter().any(|mp| mp == Path::new(q))
                    })
                })
        });
        match found {
            Some(d) => Ok(d),
            None => bail!("disque introuvable : {query}"),
        }
    }
}

impl Volume {
    pub fn display_name(&self) -> String {
        if let Some(label) = &self.label
            && !label.is_empty()
        {
            return label.clone();
        }
        self.disk_id.clone()
    }

    pub fn mount_points(&self) -> &[PathBuf] {
        match &self.content {
            VolumeContent::Filesystem { mount_points, .. } => mount_points,
            _ => &[],
        }
    }

    pub fn with_contents(&self) -> Box<dyn Iterator<Item = &Volume> + '_> {
        match &self.content {
            VolumeContent::Encrypted {
                unlocked: Some(inner),
            } => Box::new(std::iter::once(self).chain(inner.with_contents())),
            _ => Box::new(std::iter::once(self)),
        }
    }

    pub fn is_critical(&self) -> bool {
        self.with_contents().any(|v| {
            v.mount_points()
                .iter()
                .any(|mp| CRITICAL_MOUNTS.iter().any(|c| mp == Path::new(c)))
        })
    }
}

impl Drive {
    pub fn is_critical(&self) -> bool {
        self.volumes.iter().any(Volume::is_critical)
    }

    pub fn can_eject(&self) -> bool {
        self.removable && !self.is_critical()
    }
}
