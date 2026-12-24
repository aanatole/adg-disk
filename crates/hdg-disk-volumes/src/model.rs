//! Modèle des disques et volumes, construit à partir des objets publiés par UDisks2.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use anyhow::{Result, bail};
use serde::Serialize;
use zbus::OwnedVariant;
use zbus::fdo::ManagedObjects;

use crate::props::Props;

const IFACE_BLOCK: &str = "org.freedesktop.UDisks2.Block";
const IFACE_DRIVE: &str = "org.freedesktop.UDisks2.Drive";
const IFACE_ENCRYPTED: &str = "org.freedesktop.UDisks2.Encrypted";
const IFACE_FILESYSTEM: &str = "org.freedesktop.UDisks2.Filesystem";
const IFACE_PARTITION: &str = "org.freedesktop.UDisks2.Partition";
const IFACE_PARTITION_TABLE: &str = "org.freedesktop.UDisks2.PartitionTable";
const IFACE_SWAP: &str = "org.freedesktop.UDisks2.Swapspace";
pub(crate) const IFACE_ATA: &str = "org.freedesktop.UDisks2.Drive.Ata";
pub(crate) const IFACE_NVME: &str = "org.freedesktop.UDisks2.NVMe.Controller";

/// Points de montage dont le démontage rendrait la session ou le système inutilisable.
const CRITICAL_MOUNTS: [&str; 8] = [
    "/",
    "/boot",
    "/boot/efi",
    "/efi",
    "/home",
    "/nix",
    "/usr",
    "/var",
];

type Interfaces = HashMap<String, HashMap<String, OwnedVariant>>;

/// Disques physiques et volumes sans disque connu (LVM, images, zram).
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct StorageState {
    pub drives: Vec<Drive>,
    pub other_volumes: Vec<Volume>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Drive {
    #[serde(skip)]
    pub(crate) object: String,
    pub name: String,
    /// Périphérique du disque entier, absent pour un lecteur vide.
    pub device: Option<PathBuf>,
    pub kind: DriveKind,
    pub size: u64,
    pub removable: bool,
    /// Faux pour un lecteur vide.
    pub media_available: bool,
    #[serde(skip)]
    pub(crate) can_power_off: bool,
    #[serde(skip)]
    pub(crate) ejectable: bool,
    /// Vrai si le disque sait publier sa santé.
    pub smart: bool,
    /// `None` si elle n'a jamais été lue.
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

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Volume {
    #[serde(skip)]
    pub(crate) object: String,
    pub device: PathBuf,
    pub label: Option<String>,
    pub uuid: Option<String>,
    /// Type détecté : `btrfs`, `vfat`, `crypto_LUKS`…
    pub format: Option<String>,
    pub size: u64,
    pub read_only: bool,
    /// Volume d'un disque interne : le monter demande une authentification.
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
    /// Conteneur chiffré, avec son contenu une fois déverrouillé.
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HealthStatus {
    Good,
    Warning,
    Failing,
}

/// Santé SMART. Une mesure que le disque ne publie pas vaut `None`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Health {
    pub status: HealthStatus,
    /// Raisons d'un état autre que « bon ».
    pub warnings: Vec<String>,
    /// Secondes depuis l'époque Unix.
    pub updated_at: u64,
    pub temperature_celsius: Option<f64>,
    pub power_on_hours: Option<u64>,
    /// Part de la durée de vie consommée ; peut dépasser 100.
    pub wear_percent: Option<u64>,
    pub spare_percent: Option<u64>,
    pub bytes_written: Option<u64>,
    pub power_cycles: Option<u64>,
    pub unsafe_shutdowns: Option<u64>,
    pub media_errors: Option<u64>,
    pub bad_sectors: Option<u64>,
}

impl StorageState {
    /// Construit l'état à partir des objets D-Bus et des attributs NVMe par objet de disque.
    pub(crate) fn from_objects(
        objects: ManagedObjects,
        nvme_attributes: &HashMap<String, HashMap<String, OwnedVariant>>,
    ) -> Self {
        let objects: HashMap<String, Interfaces> = objects
            .into_iter()
            .map(|(path, interfaces)| {
                let interfaces = interfaces
                    .into_iter()
                    .map(|(name, props)| (name.to_string(), props))
                    .collect();
                (path.to_string(), interfaces)
            })
            .collect();

        let mut drives: Vec<Drive> = objects
            .iter()
            .filter_map(|(path, interfaces)| {
                Drive::from_interfaces(path, interfaces, nvme_attributes.get(path))
            })
            .collect();
        drives.sort_by(|a, b| {
            (a.removable, &a.name, &a.object).cmp(&(b.removable, &b.name, &b.object))
        });

        let mut other_volumes = Vec::new();
        for (path, interfaces) in &objects {
            let Some(block) = props(interfaces, IFACE_BLOCK) else {
                continue;
            };
            // Le contenu déverrouillé est rattaché à son conteneur.
            if block.object("CryptoBackingDevice").is_some() {
                continue;
            }
            let mut drive = block
                .object("Drive")
                .and_then(|id| drives.iter_mut().find(|drive| drive.object == id));
            if let Some(drive) = &mut drive
                && !interfaces.contains_key(IFACE_PARTITION)
            {
                drive.device = block
                    .path("PreferredDevice")
                    .or_else(|| block.path("Device"));
            }
            let Some(volume) = Volume::from_objects(path, &objects) else {
                continue;
            };
            match drive {
                Some(drive) => drive.volumes.push(volume),
                None if volume.content != VolumeContent::Other => other_volumes.push(volume),
                None => {}
            }
        }
        for drive in &mut drives {
            drive
                .volumes
                .sort_by_key(|volume| natural_key(&volume.device));
        }
        other_volumes.sort_by_key(|volume| natural_key(&volume.device));

        Self {
            drives,
            other_volumes,
        }
    }

    /// Tous les volumes, contenus déverrouillés compris.
    pub fn volumes(&self) -> impl Iterator<Item = &Volume> {
        self.drives
            .iter()
            .flat_map(|drive| &drive.volumes)
            .chain(&self.other_volumes)
            .flat_map(Volume::with_contents)
    }

    /// Volume désigné par son périphérique, son étiquette, son UUID ou son point de montage.
    pub fn find_volume(&self, query: &str) -> Result<&Volume> {
        let path = canonical(query);
        let found: Vec<&Volume> = self
            .volumes()
            .filter(|volume| {
                volume.device == path
                    || volume.mount_points().contains(&path)
                    || volume.label.as_deref() == Some(query)
                    || volume.uuid.as_deref() == Some(query)
            })
            .collect();
        match found[..] {
            [volume] => Ok(volume),
            [] => bail!("volume introuvable : {query} (voir `hdg-disk volumes`)"),
            _ => bail!("plusieurs volumes correspondent à {query} : utilisez le périphérique"),
        }
    }

    /// Disque désigné par son périphérique (`/dev/sda`), l'un de ses volumes ou son nom.
    pub fn find_drive(&self, query: &str) -> Result<&Drive> {
        let path = canonical(query);
        let found: Vec<&Drive> = self
            .drives
            .iter()
            .filter(|drive| {
                drive.name == query
                    || drive.device.as_ref() == Some(&path)
                    || drive
                        .volumes
                        .iter()
                        .flat_map(Volume::with_contents)
                        .any(|volume| {
                            volume.device == path
                                || volume.mount_points().contains(&path)
                                || volume.label.as_deref() == Some(query)
                        })
            })
            .collect();
        match found[..] {
            [drive] => Ok(drive),
            [] => bail!("disque introuvable : {query} (voir `hdg-disk volumes`)"),
            _ => bail!("plusieurs disques correspondent à {query}"),
        }
    }
}

impl Drive {
    fn from_interfaces(
        path: &str,
        interfaces: &Interfaces,
        nvme_attributes: Option<&HashMap<String, OwnedVariant>>,
    ) -> Option<Self> {
        let drive = props(interfaces, IFACE_DRIVE)?;
        let nvme = props(interfaces, IFACE_NVME);
        let ata = props(interfaces, IFACE_ATA)
            .filter(|ata| ata.flag("SmartSupported") && ata.flag("SmartEnabled"));
        let name = [drive.text("Vendor"), drive.text("Model")]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" ");

        let kind = match drive.text("ConnectionBus").as_deref() {
            Some("usb") => DriveKind::Usb,
            Some("sdio") => DriveKind::Card,
            _ if is_optical(&drive) => DriveKind::Optical,
            _ if nvme.is_some() => DriveKind::Nvme,
            _ if drive.signed("RotationRate") == Some(0) => DriveKind::Ssd,
            _ => DriveKind::HardDisk,
        };

        Some(Self {
            object: path.to_string(),
            device: None,
            name: if name.is_empty() {
                "Disque sans nom".into()
            } else {
                name
            },
            kind,
            size: drive.unsigned("Size").unwrap_or(0),
            removable: drive.flag("Removable") || drive.flag("MediaRemovable"),
            media_available: drive.flag("MediaAvailable"),
            can_power_off: drive.flag("CanPowerOff"),
            ejectable: drive.flag("Ejectable"),
            smart: nvme.is_some() || ata.is_some(),
            health: nvme
                .and_then(|nvme| Health::from_nvme(nvme, nvme_attributes.map(Props::new)))
                .or_else(|| ata.and_then(Health::from_ata)),
            volumes: Vec::new(),
        })
    }

    pub fn is_nvme(&self) -> bool {
        self.kind == DriveKind::Nvme
    }

    /// Vrai si le disque peut être retiré à chaud sans toucher au système.
    pub fn can_eject(&self) -> bool {
        (self.can_power_off || self.ejectable)
            && self.removable
            && self.media_available
            && !self
                .volumes
                .iter()
                .flat_map(Volume::with_contents)
                .any(Volume::is_critical)
    }
}

impl DriveKind {
    pub fn label_fr(self) -> &'static str {
        match self {
            Self::Nvme => "NVMe",
            Self::Ssd => "SSD",
            Self::HardDisk => "Disque dur",
            Self::Usb => "USB",
            Self::Card => "Carte mémoire",
            Self::Optical => "Lecteur optique",
        }
    }
}

impl Volume {
    fn from_objects(path: &str, objects: &HashMap<String, Interfaces>) -> Option<Self> {
        let interfaces = objects.get(path)?;
        let block = props(interfaces, IFACE_BLOCK)?;
        let size = block.unsigned("Size").unwrap_or(0);
        let is_container = interfaces.contains_key(IFACE_PARTITION_TABLE)
            || props(interfaces, IFACE_PARTITION).is_some_and(|part| part.flag("IsContainer"));
        if size == 0 || is_container || block.flag("HintIgnore") {
            return None;
        }

        let content = if let Some(filesystem) = props(interfaces, IFACE_FILESYSTEM) {
            let mount_points = filesystem.paths("MountPoints");
            VolumeContent::Filesystem {
                usage: mount_points.first().and_then(|path| Usage::of(path)),
                mount_points,
            }
        } else if interfaces.contains_key(IFACE_ENCRYPTED) {
            // La propriété `CleartextDevice` manque avant UDisks2 2.10 : le lien inverse suffit.
            let unlocked = objects.iter().find_map(|(inner, candidate)| {
                let backing = props(candidate, IFACE_BLOCK)?.object("CryptoBackingDevice")?;
                (backing == path && inner != path).then_some(inner)
            });
            VolumeContent::Encrypted {
                unlocked: unlocked
                    .and_then(|inner| Self::from_objects(inner, objects))
                    .map(Box::new),
            }
        } else if let Some(swap) = props(interfaces, IFACE_SWAP) {
            VolumeContent::Swap {
                active: swap.flag("Active"),
            }
        } else {
            VolumeContent::Other
        };

        Some(Self {
            object: path.to_string(),
            device: block
                .path("PreferredDevice")
                .or_else(|| block.path("Device"))
                .unwrap_or_default(),
            label: block.text("IdLabel").or_else(|| {
                props(interfaces, IFACE_PARTITION).and_then(|partition| partition.text("Name"))
            }),
            uuid: block.text("IdUUID"),
            format: block.text("IdType"),
            size,
            read_only: block.flag("ReadOnly"),
            system: block.flag("HintSystem"),
            content,
        })
    }

    /// Nom affiché : l'étiquette, sinon le périphérique.
    pub fn display_name(&self) -> String {
        self.label
            .clone()
            .unwrap_or_else(|| self.device.display().to_string())
    }

    pub fn mount_points(&self) -> &[PathBuf] {
        match &self.content {
            VolumeContent::Filesystem { mount_points, .. } => mount_points,
            _ => &[],
        }
    }

    /// Le volume, suivi de son contenu déverrouillé.
    pub fn with_contents(&self) -> impl Iterator<Item = &Volume> {
        std::iter::successors(Some(self), |volume| match &volume.content {
            VolumeContent::Encrypted { unlocked } => unlocked.as_deref(),
            _ => None,
        })
    }

    /// Vrai si le démonter couperait le système en marche.
    pub fn is_critical(&self) -> bool {
        matches!(self.content, VolumeContent::Swap { active: true })
            || self.mount_points().iter().any(|path| {
                CRITICAL_MOUNTS
                    .iter()
                    .any(|critical| path == Path::new(critical))
            })
    }
}

impl Usage {
    fn of(mount_point: &Path) -> Option<Self> {
        let stats = rustix::fs::statvfs(mount_point).ok()?;
        let total = stats.f_blocks.checked_mul(stats.f_frsize)?;
        let free = stats.f_bfree.checked_mul(stats.f_frsize)?;
        (total > 0).then(|| Self {
            used: total.saturating_sub(free),
            total,
        })
    }

    pub fn ratio(self) -> f32 {
        self.used as f32 / self.total as f32
    }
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

impl Health {
    fn new(updated_at: u64) -> Self {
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

    fn flag(&mut self, status: HealthStatus, warning: impl Into<String>) {
        if self.status != HealthStatus::Failing {
            self.status = status;
        }
        self.warnings.push(warning.into());
    }

    /// `None` tant que les données n'ont jamais été lues : les autres propriétés n'ont alors pas de sens.
    fn from_ata(ata: Props<'_>) -> Option<Self> {
        let updated_at = ata.unsigned("SmartUpdated").filter(|&at| at > 0)?;
        let mut health = Self::new(updated_at);
        health.temperature_celsius = ata.celsius("SmartTemperature");
        health.power_on_hours = ata
            .unsigned("SmartPowerOnSeconds")
            .filter(|&seconds| seconds > 0)
            .map(|seconds| seconds / 3600);
        health.bad_sectors = ata.unsigned("SmartNumBadSectors");

        if ata.flag("SmartFailing") {
            health.flag(
                HealthStatus::Failing,
                "le disque annonce une panne prochaine",
            );
        }
        if let Some(count @ 1..) = ata.unsigned("SmartNumAttributesFailing") {
            health.flag(
                HealthStatus::Warning,
                format!("{count} attribut(s) SMART sous le seuil"),
            );
        }
        if let Some(count @ 1..) = health.bad_sectors {
            health.flag(
                HealthStatus::Warning,
                format!("{count} secteur(s) défectueux"),
            );
        }
        Some(health)
    }

    fn from_nvme(nvme: Props<'_>, attributes: Option<Props<'_>>) -> Option<Self> {
        let updated_at = nvme.unsigned("SmartUpdated").filter(|&at| at > 0)?;
        let mut health = Self::new(updated_at);
        health.temperature_celsius = nvme.celsius("SmartTemperature");
        health.power_on_hours = nvme.unsigned("SmartPowerOnHours");
        if let Some(attributes) = attributes {
            health.wear_percent = attributes.unsigned("percent_used");
            health.spare_percent = attributes.unsigned("avail_spare");
            health.bytes_written = attributes.unsigned("total_data_written");
            health.power_cycles = attributes.unsigned("power_cycles");
            health.unsafe_shutdowns = attributes.unsigned("unsafe_shutdowns");
            health.media_errors = attributes.unsigned("media_errors");
        }

        for warning in nvme.texts("SmartCriticalWarning") {
            let (status, text) = match warning.as_str() {
                "spare" => (HealthStatus::Failing, "réserve de blocs épuisée"),
                "temperature" => (HealthStatus::Warning, "température hors limites"),
                "degraded" => (HealthStatus::Failing, "fiabilité dégradée"),
                "readonly" => (HealthStatus::Failing, "support passé en lecture seule"),
                "volatile_mem" => (HealthStatus::Failing, "sauvegarde de la mémoire en panne"),
                "pmr_readonly" => (
                    HealthStatus::Warning,
                    "mémoire persistante en lecture seule",
                ),
                other => (HealthStatus::Warning, other),
            };
            health.flag(status, text);
        }
        if let Some(count @ 1..) = health.media_errors {
            health.flag(
                HealthStatus::Warning,
                format!("{count} erreur(s) d'intégrité"),
            );
        }
        if let Some(wear @ 100..) = health.wear_percent {
            health.flag(
                HealthStatus::Warning,
                format!("durée de vie estimée atteinte ({wear} %)"),
            );
        }
        Some(health)
    }
}

fn props<'a>(interfaces: &'a Interfaces, name: &str) -> Option<Props<'a>> {
    interfaces.get(name).map(Props::new)
}

fn is_optical(drive: &Props<'_>) -> bool {
    drive
        .texts("MediaCompatibility")
        .iter()
        .any(|media| media.starts_with("optical"))
}

/// Suit les liens (`/dev/disk/by-label/…`) ; un chemin inexistant reste tel quel.
fn canonical(query: &str) -> PathBuf {
    std::fs::canonicalize(query).unwrap_or_else(|_| PathBuf::from(query))
}

/// Clé qui range `sda10` après `sda2`.
fn natural_key(device: &Path) -> (String, u64) {
    let text = device.to_string_lossy();
    let base = text.trim_end_matches(|c: char| c.is_ascii_digit());
    let number = text[base.len()..].parse().unwrap_or(0);
    (base.to_string(), number)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn natural_key_sorts_partitions_by_number() {
        let mut devices = ["/dev/sda10", "/dev/sda2", "/dev/sda1"];
        devices.sort_by_key(|device| natural_key(Path::new(device)));
        assert_eq!(devices, ["/dev/sda1", "/dev/sda2", "/dev/sda10"]);
    }
}
