//! Client synchrone d'UDisks2 et surveillance des branchements.

use std::collections::HashMap;
use std::ops::ControlFlow;
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use futures_util::StreamExt;
use zbus::fdo::ManagedObjects;
use zbus::message::Type;
use zbus::{Connection, MatchRule, MessageStream, OwnedVariant, Variant, block_on};
use zeroize::Zeroizing;

use crate::busy::processes_using;
use crate::model::{Drive, IFACE_ATA, IFACE_NVME, StorageState, Volume, VolumeContent};

const SERVICE: &str = "org.freedesktop.UDisks2";
const ROOT: &str = "/org/freedesktop/UDisks2";
/// Un branchement émet des dizaines de signaux : ils sont regroupés avant de relire l'état.
const SETTLE: Duration = Duration::from_millis(200);
/// Délai au-delà duquel l'état est relu même si les signaux continuent.
const MAX_DELAY: Duration = Duration::from_secs(1);

type Options<'a> = HashMap<&'a str, Variant<'a>>;

pub struct Client {
    conn: Connection,
}

impl Client {
    /// Se connecte au bus système. UDisks2 est démarré par D-Bus à la première demande.
    pub fn connect() -> Result<Self> {
        let conn = block_on(Connection::system()).context("connexion au bus système impossible")?;
        Ok(Self::with_connection(conn))
    }

    pub fn with_connection(conn: Connection) -> Self {
        Self { conn }
    }

    /// Lit les disques et volumes présents.
    pub fn state(&self) -> Result<StorageState> {
        let reply = self.call(
            ROOT,
            "org.freedesktop.DBus.ObjectManager",
            "GetManagedObjects",
            &(),
        )?;
        let objects: ManagedObjects = reply.body().deserialize()?;

        let mut nvme_attributes = HashMap::new();
        for (path, interfaces) in &objects {
            if !interfaces.keys().any(|name| name.as_str() == IFACE_NVME) {
                continue;
            }
            // Échoue tant que le disque n'a pas été lu : ses attributs restent alors inconnus.
            match self.nvme_attributes(path.as_str()) {
                Ok(attributes) => {
                    nvme_attributes.insert(path.to_string(), attributes);
                }
                Err(err) => tracing::debug!("attributs NVMe de {path} : {err:#}"),
            }
        }
        Ok(StorageState::from_objects(objects, &nvme_attributes))
    }

    fn nvme_attributes(&self, drive: &str) -> Result<HashMap<String, OwnedVariant>> {
        let reply = self.call(drive, IFACE_NVME, "SmartGetAttributes", &(Options::new(),))?;
        Ok(reply.body().deserialize()?)
    }

    /// Monte le volume et renvoie son point de montage.
    pub fn mount(&self, volume: &Volume, read_only: bool) -> Result<PathBuf> {
        match &volume.content {
            VolumeContent::Filesystem { mount_points, .. } => {
                if let Some(path) = mount_points.first() {
                    bail!(
                        "{} est déjà monté sur {}",
                        volume.display_name(),
                        path.display()
                    );
                }
            }
            VolumeContent::Encrypted { .. } => {
                bail!(
                    "{} est chiffré : déverrouillez-le d'abord",
                    volume.display_name()
                )
            }
            _ => bail!(
                "{} ne contient pas de système de fichiers",
                volume.display_name()
            ),
        }
        let mut options = Options::new();
        if read_only {
            options.insert("options", Variant::from("ro"));
        }
        let reply = self
            .call(
                &volume.object,
                "org.freedesktop.UDisks2.Filesystem",
                "Mount",
                &(options,),
            )
            .with_context(|| format!("montage de {}", volume.display_name()))?;
        let path: String = reply.body().deserialize()?;
        Ok(path.into())
    }

    /// Démonte le volume de tous ses points de montage.
    pub fn unmount(&self, volume: &Volume) -> Result<()> {
        if volume.is_critical() {
            bail!("{} est utilisé par le système", volume.display_name());
        }
        let mount_points = volume.mount_points();
        if mount_points.is_empty() {
            bail!("{} n'est pas monté", volume.display_name());
        }
        for mount_point in mount_points {
            self.call(
                &volume.object,
                "org.freedesktop.UDisks2.Filesystem",
                "Unmount",
                &(Options::new(),),
            )
            .map_err(|err| match processes_using(mount_point) {
                users if users.is_empty() => err,
                users => anyhow!("utilisé par {}", users.join(", ")),
            })
            .with_context(|| format!("démontage de {}", mount_point.display()))?;
        }
        Ok(())
    }

    /// Déverrouille un volume chiffré et monte son contenu si c'est un système de fichiers.
    pub fn unlock(
        &self,
        volume: &Volume,
        passphrase: Zeroizing<String>,
    ) -> Result<Option<PathBuf>> {
        match &volume.content {
            VolumeContent::Encrypted { unlocked: None } => {}
            VolumeContent::Encrypted { .. } => {
                bail!("{} est déjà déverrouillé", volume.display_name())
            }
            _ => bail!("{} n'est pas chiffré", volume.display_name()),
        }
        self.call(
            &volume.object,
            "org.freedesktop.UDisks2.Encrypted",
            "Unlock",
            &(passphrase.as_str(), Options::new()),
        )
        .with_context(|| format!("déverrouillage de {}", volume.display_name()))?;

        let state = self.state()?;
        let inner = state
            .volumes()
            .find(|candidate| candidate.object == volume.object)
            .and_then(|container| container.with_contents().nth(1));
        match inner {
            Some(inner) if matches!(inner.content, VolumeContent::Filesystem { .. }) => {
                match inner.mount_points().first() {
                    Some(path) => Ok(Some(path.clone())),
                    None => self.mount(inner, false).map(Some),
                }
            }
            _ => Ok(None),
        }
    }

    /// Démonte le contenu d'un volume chiffré, puis le verrouille.
    pub fn lock(&self, volume: &Volume) -> Result<()> {
        let VolumeContent::Encrypted { unlocked } = &volume.content else {
            bail!("{} n'est pas chiffré", volume.display_name());
        };
        let Some(inner) = unlocked else {
            bail!("{} est déjà verrouillé", volume.display_name());
        };
        if inner.with_contents().any(Volume::is_critical) {
            bail!("{} est utilisé par le système", volume.display_name());
        }
        self.release(inner)?;
        self.call(
            &volume.object,
            "org.freedesktop.UDisks2.Encrypted",
            "Lock",
            &(Options::new(),),
        )
        .with_context(|| format!("verrouillage de {}", volume.display_name()))?;
        Ok(())
    }

    /// Démonte et verrouille ce qui doit l'être pour libérer le volume.
    fn release(&self, volume: &Volume) -> Result<()> {
        match &volume.content {
            VolumeContent::Filesystem { mount_points, .. } if !mount_points.is_empty() => {
                self.unmount(volume)
            }
            VolumeContent::Encrypted { unlocked: Some(_) } => self.lock(volume),
            _ => Ok(()),
        }
    }

    /// Libère tous les volumes du disque, puis l'éteint ou éjecte son support.
    pub fn eject(&self, drive: &Drive) -> Result<()> {
        if !drive.can_eject() {
            bail!("{} n'est pas amovible ou sert au système", drive.name);
        }
        for volume in &drive.volumes {
            self.release(volume)?;
        }
        let method = if drive.can_power_off {
            "PowerOff"
        } else {
            "Eject"
        };
        self.call(
            &drive.object,
            "org.freedesktop.UDisks2.Drive",
            method,
            &(Options::new(),),
        )
        .with_context(|| format!("éjection de {}", drive.name))?;
        Ok(())
    }

    /// Relit les données SMART du disque, quitte à le réveiller.
    pub fn refresh_health(&self, drive: &Drive) -> Result<()> {
        if !drive.smart {
            bail!("{} ne publie pas sa santé", drive.name);
        }
        let interface = if drive.is_nvme() {
            IFACE_NVME
        } else {
            IFACE_ATA
        };
        self.call(&drive.object, interface, "SmartUpdate", &(Options::new(),))
            .with_context(|| format!("lecture SMART de {}", drive.name))?;
        Ok(())
    }

    fn call<B>(&self, path: &str, interface: &str, method: &str, body: &B) -> Result<zbus::Message>
    where
        B: serde::Serialize + zbus::zvariant::DynamicType,
    {
        block_on(
            self.conn
                .call_method(Some(SERVICE), path, Some(interface), method, body),
        )
        .map_err(explain)
    }
}

/// Transmet l'état initial, puis l'état à chaque changement, tant que `on_change` le demande.
///
/// Bloque le thread appelant sans le réveiller entre deux signaux.
pub fn watch(
    client: &Client,
    mut on_change: impl FnMut(Result<StorageState>) -> ControlFlow<()>,
) -> Result<()> {
    let rule = MatchRule::builder()
        .msg_type(Type::Signal)
        .path_namespace(ROOT)
        .build()?;
    // Abonnement avant la première lecture : aucun changement ne passe entre les deux.
    let mut signals = block_on(MessageStream::for_match_rule(rule, &client.conn, None))?;
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        while let Some(Ok(_)) = block_on(signals.next()) {
            if tx.send(()).is_err() {
                break;
            }
        }
    });

    loop {
        if on_change(client.state()).is_break() {
            return Ok(());
        }
        rx.recv().context("connexion à UDisks2 perdue")?;
        let deadline = Instant::now() + MAX_DELAY;
        while Instant::now() < deadline && rx.recv_timeout(SETTLE).is_ok() {}
    }
}

/// Traduit les erreurs d'UDisks2 qui ont une cause simple.
fn explain(err: zbus::Error) -> anyhow::Error {
    let zbus::Error::MethodError(name, detail, _) = &err else {
        return err.into();
    };
    let text = match name.as_str().rsplit('.').next().unwrap_or_default() {
        "ServiceUnknown" | "SpawnServiceNotFound" => {
            "UDisks2 est absent : installez le paquet udisks2"
        }
        "NotAuthorized" | "NotAuthorizedCanObtain" => "autorisation refusée",
        "NotAuthorizedDismissed" => "authentification annulée",
        "DeviceBusy" => "le volume est occupé par un programme",
        "AlreadyMounted" => "le volume est déjà monté",
        "NotMounted" => "le volume n'est pas monté",
        "NotSupported" => "opération non prise en charge par ce disque",
        _ => match detail {
            Some(detail)
                if detail.contains("Incorrect passphrase")
                    || detail.contains("Failed to activate device: Operation not permitted") =>
            {
                "phrase secrète incorrecte"
            }
            Some(detail) => return anyhow!("{detail}"),
            None => return anyhow!("{name}"),
        },
    };
    anyhow!("{text}")
}
