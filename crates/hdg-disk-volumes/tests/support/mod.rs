//! Faux service UDisks2 en mémoire : trois disques, dont une clé avec un volume chiffré.
//!
//! Partagé par les tests et par `examples/fake_udisks.rs`, qui le publie sur un vrai bus.

use std::collections::HashMap;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use zbus::connection::Builder;
use zbus::fdo::ObjectManager;
use zbus::object_server::SignalEmitter;
use zbus::{ObjectServer, OwnedObjectPath, OwnedVariant, Result, Variant, interface};

pub const ROOT: &str = "/org/freedesktop/UDisks2";
pub const PASSPHRASE: &str = "ouvre-toi";
const GIB: u64 = 1024 * 1024 * 1024;

type Options<'a> = HashMap<&'a str, Variant<'a>>;

#[derive(Debug, zbus::DBusError)]
#[zbus(prefix = "org.freedesktop.UDisks2.Error")]
pub enum Error {
    #[zbus(error)]
    ZBus(zbus::Error),
    Failed(String),
    DeviceBusy(String),
    NotAuthorizedDismissed(String),
}

fn object(kind: &str, name: &str) -> OwnedObjectPath {
    format!("{ROOT}/{kind}/{name}").try_into().unwrap()
}

fn none() -> OwnedObjectPath {
    "/".try_into().unwrap()
}

fn c_bytes(path: impl AsRef<Path>) -> Vec<u8> {
    let mut bytes = path.as_ref().as_os_str().as_bytes().to_vec();
    bytes.push(0);
    bytes
}

struct Drive {
    vendor: &'static str,
    model: &'static str,
    bus: &'static str,
    size: u64,
    removable: bool,
    blocks: Vec<&'static str>,
}

#[interface(name = "org.freedesktop.UDisks2.Drive")]
impl Drive {
    #[zbus(property)]
    fn vendor(&self) -> &str {
        self.vendor
    }
    #[zbus(property)]
    fn model(&self) -> &str {
        self.model
    }
    #[zbus(property)]
    fn connection_bus(&self) -> &str {
        self.bus
    }
    #[zbus(property)]
    fn size(&self) -> u64 {
        self.size
    }
    #[zbus(property)]
    fn rotation_rate(&self) -> i32 {
        0
    }
    #[zbus(property)]
    fn removable(&self) -> bool {
        self.removable
    }
    #[zbus(property)]
    fn media_available(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn can_power_off(&self) -> bool {
        self.removable
    }

    /// Le disque et ses blocs disparaissent du bus, comme lors d'un vrai retrait.
    async fn power_off(
        &self,
        #[zbus(object_server)] server: &ObjectServer,
        #[zbus(header)] header: zbus::message::Header<'_>,
        _options: Options<'_>,
    ) -> std::result::Result<(), Error> {
        for name in &self.blocks {
            let path = object("block_devices", name);
            if let Ok(filesystem) = server.interface::<_, Filesystem>(&path).await
                && filesystem.get().await.mounted.is_some()
            {
                return Err(Error::DeviceBusy(format!("{name} is mounted")));
            }
        }
        // Un bloc n'a pas forcément chaque interface : une absence n'est pas une erreur.
        for name in &self.blocks {
            let path = object("block_devices", name);
            let _ = server.remove::<Filesystem, _>(&path).await;
            let _ = server.remove::<Encrypted, _>(&path).await;
            server.remove::<Block, _>(&path).await?;
        }
        if let Some(path) = header.path() {
            server.remove::<Self, _>(path).await?;
        }
        Ok(())
    }
}

struct Ata;

#[interface(name = "org.freedesktop.UDisks2.Drive.Ata")]
impl Ata {
    #[zbus(property)]
    fn smart_supported(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn smart_enabled(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn smart_updated(&self) -> u64 {
        1_766_000_000
    }
    #[zbus(property)]
    fn smart_failing(&self) -> bool {
        false
    }
    #[zbus(property)]
    fn smart_temperature(&self) -> f64 {
        308.15
    }
    #[zbus(property)]
    fn smart_power_on_seconds(&self) -> u64 {
        21_400 * 3600
    }
    #[zbus(property)]
    fn smart_num_attributes_failing(&self) -> i32 {
        0
    }
    #[zbus(property)]
    fn smart_num_bad_sectors(&self) -> i64 {
        3
    }
    fn smart_update(&self, _options: Options<'_>) -> std::result::Result<(), Error> {
        Err(Error::NotAuthorizedDismissed("dismissed".into()))
    }
}

struct Nvme {
    updated: u64,
}

#[interface(name = "org.freedesktop.UDisks2.NVMe.Controller")]
impl Nvme {
    #[zbus(property)]
    fn smart_updated(&self) -> u64 {
        self.updated
    }
    #[zbus(property)]
    fn smart_critical_warning(&self) -> Vec<String> {
        Vec::new()
    }
    #[zbus(property)]
    fn smart_power_on_hours(&self) -> u64 {
        5_230
    }
    #[zbus(property)]
    fn smart_temperature(&self) -> u16 {
        314
    }
    fn smart_get_attributes(&self, _options: Options<'_>) -> HashMap<String, OwnedVariant> {
        [
            ("percent_used", OwnedVariant::from(4u8)),
            ("avail_spare", OwnedVariant::from(100u8)),
            ("total_data_written", OwnedVariant::from(18_700 * GIB)),
            ("power_cycles", OwnedVariant::from(812u64)),
            ("unsafe_shutdowns", OwnedVariant::from(9u64)),
            ("media_errors", OwnedVariant::from(0u64)),
        ]
        .map(|(name, value)| (name.to_string(), value))
        .into()
    }
    async fn smart_update(
        &mut self,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
        _options: Options<'_>,
    ) -> std::result::Result<(), Error> {
        self.updated += 60;
        self.smart_updated_changed(&emitter).await?;
        Ok(())
    }
}

#[derive(Default)]
struct Block {
    device: String,
    drive: &'static str,
    backing: &'static str,
    size: u64,
    format: &'static str,
    label: &'static str,
    system: bool,
}

#[interface(name = "org.freedesktop.UDisks2.Block")]
impl Block {
    #[zbus(property)]
    fn preferred_device(&self) -> Vec<u8> {
        c_bytes(&self.device)
    }
    #[zbus(property)]
    fn drive(&self) -> OwnedObjectPath {
        match self.drive {
            "" => none(),
            name => object("drives", name),
        }
    }
    #[zbus(property)]
    fn crypto_backing_device(&self) -> OwnedObjectPath {
        match self.backing {
            "" => none(),
            name => object("block_devices", name),
        }
    }
    #[zbus(property)]
    fn size(&self) -> u64 {
        self.size
    }
    #[zbus(property)]
    fn id_type(&self) -> &str {
        self.format
    }
    #[zbus(property)]
    fn id_label(&self) -> &str {
        self.label
    }
    #[zbus(property)]
    fn hint_system(&self) -> bool {
        self.system
    }
}

struct PartitionTable;

#[interface(name = "org.freedesktop.UDisks2.PartitionTable")]
impl PartitionTable {}

struct Partition;

#[interface(name = "org.freedesktop.UDisks2.Partition")]
impl Partition {
    #[zbus(property)]
    fn is_container(&self) -> bool {
        false
    }
}

struct Swapspace;

#[interface(name = "org.freedesktop.UDisks2.Swapspace")]
impl Swapspace {
    #[zbus(property)]
    fn active(&self) -> bool {
        true
    }
}

struct Filesystem {
    mounted: Option<Vec<PathBuf>>,
    /// Dossier créé au montage, comme `/run/media/$USER/<étiquette>`.
    target: PathBuf,
}

#[interface(name = "org.freedesktop.UDisks2.Filesystem")]
impl Filesystem {
    #[zbus(property)]
    fn mount_points(&self) -> Vec<Vec<u8>> {
        self.mounted.iter().flatten().map(c_bytes).collect()
    }

    async fn mount(
        &mut self,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
        _options: Options<'_>,
    ) -> std::result::Result<String, Error> {
        std::fs::create_dir_all(&self.target).map_err(|err| Error::Failed(err.to_string()))?;
        self.mounted = Some(vec![self.target.clone()]);
        self.mount_points_changed(&emitter).await?;
        Ok(self.target.display().to_string())
    }

    async fn unmount(
        &mut self,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
        _options: Options<'_>,
    ) -> std::result::Result<(), Error> {
        if self.target.join("occupe").exists() {
            return Err(Error::DeviceBusy("target is busy".into()));
        }
        self.mounted = None;
        self.mount_points_changed(&emitter).await?;
        Ok(())
    }
}

struct Encrypted {
    inner: &'static str,
    target: PathBuf,
}

#[interface(name = "org.freedesktop.UDisks2.Encrypted")]
impl Encrypted {
    async fn unlock(
        &self,
        #[zbus(object_server)] server: &ObjectServer,
        passphrase: &str,
        _options: Options<'_>,
    ) -> std::result::Result<OwnedObjectPath, Error> {
        if passphrase != PASSPHRASE {
            return Err(Error::Failed(
                "Error unlocking: Failed to activate device: Incorrect passphrase".into(),
            ));
        }
        let path = object("block_devices", self.inner);
        let block = Block {
            device: "/dev/mapper/coffre".into(),
            backing: "sdb2",
            size: 40 * GIB,
            format: "ext4",
            label: "Coffre",
            ..Default::default()
        };
        let filesystem = Filesystem {
            mounted: None,
            target: self.target.clone(),
        };
        server.at(&path, block).await?;
        server.at(&path, filesystem).await?;
        Ok(path)
    }

    async fn lock(
        &self,
        #[zbus(object_server)] server: &ObjectServer,
        _options: Options<'_>,
    ) -> std::result::Result<(), Error> {
        let path = object("block_devices", self.inner);
        server.remove::<Filesystem, _>(&path).await?;
        server.remove::<Block, _>(&path).await?;
        Ok(())
    }
}

/// Ajoute les faux disques à une connexion en construction. Les montages vont dans `mounts`.
pub fn serve(builder: Builder<'static>, mounts: &Path) -> Result<Builder<'static>> {
    let block = |name: &str| object("block_devices", name);
    let nvme = "WDC_SN850X";
    let ssd = "Samsung_870";
    let usb = "Kingston_DT";
    let builder = builder
        .serve_at(ROOT, ObjectManager)
        // Disque système : /boot et un volume chiffré déjà ouvert.
        .serve_at(
            object("drives", nvme),
            Drive {
                vendor: "",
                model: "WD_BLACK SN850X 2000GB",
                bus: "",
                size: 1863 * GIB,
                removable: false,
                blocks: vec![],
            },
        )
        .serve_at(
            object("drives", nvme),
            Nvme {
                updated: 1_766_000_000,
            },
        )
        .serve_at(block("nvme0n1"), disk("nvme0n1", nvme, 1863, true))
        .serve_at(block("nvme0n1"), PartitionTable)
        .serve_at(block("nvme0n1p1"), Partition)
        .serve_at(
            block("nvme0n1p1"),
            Block {
                format: "vfat",
                ..disk("nvme0n1p1", nvme, 1, true)
            },
        )
        .serve_at(
            block("nvme0n1p1"),
            Filesystem {
                mounted: Some(vec!["/boot".into()]),
                target: "/boot".into(),
            },
        )
        .serve_at(block("nvme0n1p2"), Partition)
        .serve_at(
            block("nvme0n1p2"),
            Block {
                format: "crypto_LUKS",
                ..disk("nvme0n1p2", nvme, 1862, true)
            },
        )
        .serve_at(
            block("nvme0n1p2"),
            Encrypted {
                inner: "dm_0",
                target: "/".into(),
            },
        )
        .serve_at(
            block("dm_0"),
            Block {
                backing: "nvme0n1p2",
                format: "btrfs",
                label: "Arch",
                ..disk("mapper/root", "", 1862, true)
            },
        )
        .serve_at(
            block("dm_0"),
            Filesystem {
                mounted: Some(vec!["/".into(), "/home".into()]),
                target: "/".into(),
            },
        )
        // Disque interne de données, non monté.
        .serve_at(
            object("drives", ssd),
            Drive {
                vendor: "",
                model: "Samsung SSD 870 EVO 1TB",
                bus: "",
                size: 931 * GIB,
                removable: false,
                blocks: vec![],
            },
        )
        .serve_at(object("drives", ssd), Ata)
        .serve_at(block("sda"), disk("sda", ssd, 931, true))
        .serve_at(block("sda"), PartitionTable)
        .serve_at(block("sda1"), Partition)
        .serve_at(
            block("sda1"),
            Block {
                format: "ext4",
                label: "Archives",
                ..disk("sda1", ssd, 931, true)
            },
        )
        .serve_at(
            block("sda1"),
            Filesystem {
                mounted: None,
                target: mounts.join("Archives"),
            },
        )
        // Clé USB : un volume simple et un volume chiffré.
        .serve_at(
            object("drives", usb),
            Drive {
                vendor: "Kingston",
                model: "DataTraveler",
                bus: "usb",
                size: 115 * GIB,
                removable: true,
                blocks: vec!["sdb1", "sdb2", "sdb"],
            },
        )
        .serve_at(block("sdb"), disk("sdb", usb, 115, false))
        .serve_at(block("sdb"), PartitionTable)
        .serve_at(block("sdb1"), Partition)
        .serve_at(
            block("sdb1"),
            Block {
                format: "exfat",
                label: "PHOTOS",
                ..disk("sdb1", usb, 75, false)
            },
        )
        .serve_at(
            block("sdb1"),
            Filesystem {
                mounted: None,
                target: mounts.join("PHOTOS"),
            },
        )
        .serve_at(block("sdb2"), Partition)
        .serve_at(
            block("sdb2"),
            Block {
                format: "crypto_LUKS",
                ..disk("sdb2", usb, 40, false)
            },
        )
        .serve_at(
            block("sdb2"),
            Encrypted {
                inner: "dm_1",
                target: mounts.join("Coffre"),
            },
        )
        // Sans disque physique.
        .serve_at(
            block("zram0"),
            Block {
                format: "swap",
                ..disk("zram0", "", 16, true)
            },
        )
        .serve_at(block("zram0"), Swapspace);
    Ok(builder)
}

fn disk(name: &str, drive: &'static str, gib: u64, system: bool) -> Block {
    Block {
        device: format!("/dev/{name}"),
        drive,
        size: gib * GIB,
        system,
        ..Default::default()
    }
}
