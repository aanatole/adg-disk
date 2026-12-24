//! Client de gestion des volumes macOS (`diskutil`, `smartctl`, `lsof`) et surveillance `/Volumes` + `/dev`.

use std::collections::{BTreeSet, HashMap};
use std::io::Write;
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use zeroize::Zeroizing;

use crate::busy::processes_using;
use crate::demo;
use crate::diskutil::{
    DiskInfo, build_storage_state, parse_apfs_list, parse_diskutil_info, parse_diskutil_list,
};
use crate::model::{Drive, StorageState, Volume, VolumeContent};
use crate::smart::parse_smartctl_json;

const WATCH_INTERVAL: Duration = Duration::from_secs(1);

pub struct Client {
    demo: bool,
}

impl Client {
    /// Crée un client volumes macOS (bascule en mode démo si `ADG_DISK_DEMO_VOLUMES=1`).
    pub fn connect() -> Result<Self> {
        let demo = std::env::var("ADG_DISK_DEMO_VOLUMES").is_ok_and(|v| v == "1");
        Ok(Self { demo })
    }

    pub fn is_demo(&self) -> bool {
        self.demo
    }

    /// Lit l'état actuel des disques et volumes.
    pub fn state(&self) -> Result<StorageState> {
        if self.demo {
            return Ok(demo::state());
        }
        if !cfg!(target_os = "macos") {
            return Ok(StorageState::default());
        }

        let list_bytes = run_cmd_bytes("diskutil", &["list", "-plist"])?;
        let list = parse_diskutil_list(&list_bytes)?;

        let apfs_containers = run_cmd_bytes("diskutil", &["apfs", "list", "-plist"])
            .ok()
            .and_then(|b| parse_apfs_list(&b).ok())
            .unwrap_or_default();

        let mut ids_to_query: BTreeSet<String> = BTreeSet::new();
        for w in &list.whole_disks {
            ids_to_query.insert(w.clone());
        }
        for parts in list.partitions_by_disk.values() {
            for p in parts {
                ids_to_query.insert(p.clone());
            }
        }
        for vols in list.apfs_container_volumes.values() {
            for v in vols {
                ids_to_query.insert(v.clone());
            }
        }
        for stores in apfs_containers.values() {
            for s in stores {
                ids_to_query.insert(s.clone());
            }
        }

        let mut infos: HashMap<String, DiskInfo> = HashMap::new();
        for id in ids_to_query {
            if let Ok(bytes) = run_cmd_bytes("diskutil", &["info", "-plist", &id])
                && let Ok(info) = parse_diskutil_info(&bytes)
            {
                infos.insert(id, info);
            }
        }

        let mut smart_health = HashMap::new();
        for whole in &list.whole_disks {
            if let Some(info) = infos.get(whole)
                && let Ok(out) = Command::new("smartctl")
                    .args(["-j", "-a"])
                    .arg(&info.device_node)
                    .output()
                && let Some(h) = parse_smartctl_json(&String::from_utf8_lossy(&out.stdout))
            {
                smart_health.insert(whole.clone(), h);
            }
        }

        Ok(build_storage_state(
            &list,
            &apfs_containers,
            &infos,
            &smart_health,
        ))
    }

    pub fn mount(&self, volume: &Volume, read_only: bool) -> Result<PathBuf> {
        if self.demo {
            return demo::mount(&volume.disk_id, read_only);
        }
        match &volume.content {
            VolumeContent::Filesystem { mount_points, .. } => {
                if let Some(mp) = mount_points.first() {
                    bail!(
                        "{} est déjà monté sur {}",
                        volume.display_name(),
                        mp.display()
                    );
                }
            }
            VolumeContent::Encrypted { unlocked: None } => {
                bail!(
                    "{} est chiffré : déverrouillez-le d'abord",
                    volume.display_name()
                );
            }
            _ => {}
        }
        let mut args = vec!["mount"];
        if read_only {
            args.push("readOnly");
        }
        args.push(&volume.disk_id);
        let out = Command::new("diskutil")
            .args(&args)
            .output()
            .with_context(|| format!("montage de {}", volume.display_name()))?;
        if !out.status.success() {
            bail!(
                "échec montage de {} : {}",
                volume.display_name(),
                String::from_utf8_lossy(&out.stderr).trim()
            );
        }
        let updated = self.state()?;
        let mp = updated
            .find_volume(&volume.disk_id)
            .ok()
            .and_then(|v| v.mount_points().first().cloned())
            .unwrap_or_else(|| PathBuf::from(format!("/Volumes/{}", volume.display_name())));
        Ok(mp)
    }

    pub fn unmount(&self, volume: &Volume) -> Result<()> {
        if self.demo {
            return demo::unmount(&volume.disk_id);
        }
        if volume.is_critical() {
            bail!("{} est utilisé par macOS", volume.display_name());
        }
        let mount_points = volume.mount_points();
        let out = Command::new("diskutil")
            .args(["unmount", &volume.disk_id])
            .output()
            .with_context(|| format!("démontage de {}", volume.display_name()))?;
        if !out.status.success() {
            let users: Vec<String> = mount_points
                .iter()
                .flat_map(|mp| processes_using(mp))
                .collect();
            if !users.is_empty() {
                return Err(anyhow!("utilisé par {}", users.join(", ")));
            }
            bail!(
                "échec démontage de {} : {}",
                volume.display_name(),
                String::from_utf8_lossy(&out.stderr).trim()
            );
        }
        Ok(())
    }

    pub fn unlock(
        &self,
        volume: &Volume,
        passphrase: Zeroizing<String>,
    ) -> Result<Option<PathBuf>> {
        if self.demo {
            return demo::unlock(&volume.disk_id, passphrase);
        }
        let mut child = Command::new("diskutil")
            .args(["apfs", "unlockVolume", &volume.disk_id, "-stdinpassphrase"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .with_context(|| format!("déverrouillage de {}", volume.display_name()))?;
        if let Some(mut stdin) = child.stdin.take() {
            stdin.write_all(passphrase.as_bytes())?;
            stdin.write_all(b"\n")?;
        }
        let out = child.wait_with_output()?;
        if !out.status.success() {
            bail!(
                "échec déverrouillage de {} : {}",
                volume.display_name(),
                String::from_utf8_lossy(&out.stderr).trim()
            );
        }
        let updated = self.state()?;
        Ok(updated.find_volume(&volume.disk_id).ok().and_then(|v| {
            v.with_contents()
                .find_map(|c| c.mount_points().first().cloned())
        }))
    }

    pub fn lock(&self, volume: &Volume) -> Result<()> {
        if self.demo {
            return demo::lock(&volume.disk_id);
        }
        if volume.is_critical() {
            bail!("{} est utilisé par macOS", volume.display_name());
        }
        // Sur macOS, démonter un volume APFS chiffré le reverrouille automatiquement.
        let out = Command::new("diskutil")
            .args(["unmount", &volume.disk_id])
            .output()
            .with_context(|| format!("verrouillage (démontage) de {}", volume.display_name()))?;
        if !out.status.success() {
            bail!(
                "échec verrouillage de {} : {}",
                volume.display_name(),
                String::from_utf8_lossy(&out.stderr).trim()
            );
        }
        Ok(())
    }

    pub fn eject(&self, drive: &Drive) -> Result<()> {
        if self.demo {
            return demo::eject(&drive.disk_id);
        }
        if drive.is_critical() {
            bail!("{} porte des volumes système macOS", drive.name);
        }
        let out = Command::new("diskutil")
            .args(["eject", &drive.disk_id])
            .output()
            .with_context(|| format!("éjection de {}", drive.name))?;
        if !out.status.success() {
            bail!(
                "échec éjection de {} : {}",
                drive.name,
                String::from_utf8_lossy(&out.stderr).trim()
            );
        }
        Ok(())
    }

    pub fn refresh_health(&self, drive: &Drive) -> Result<()> {
        if self.demo {
            return demo::refresh_health(&drive.disk_id);
        }
        let Some(dev) = &drive.device else {
            bail!("aucun périphérique associé à {}", drive.name);
        };
        let out = Command::new("smartctl")
            .args(["-j", "-a"])
            .arg(dev)
            .output()
            .context("smartctl introuvable (installez smartmontools via Homebrew)")?;
        if parse_smartctl_json(&String::from_utf8_lossy(&out.stdout)).is_none() {
            bail!("aucune donnée SMART lisible pour {}", drive.name);
        }
        Ok(())
    }
}

/// Surveille `/Volumes` et `/dev/disk*` et rappelle `on_state` à chaque changement.
pub fn watch(
    client: &Client,
    mut on_state: impl FnMut(Result<StorageState>) -> ControlFlow<()>,
) -> Result<()> {
    if on_state(client.state()).is_break() {
        return Ok(());
    }
    if client.is_demo() {
        loop {
            std::thread::sleep(WATCH_INTERVAL);
            if on_state(client.state()).is_break() {
                return Ok(());
            }
        }
    }
    let mut prev = dir_snapshot();
    loop {
        std::thread::sleep(WATCH_INTERVAL);
        let cur = dir_snapshot();
        if cur != prev {
            prev = cur;
            if on_state(client.state()).is_break() {
                return Ok(());
            }
        }
    }
}

fn dir_snapshot() -> (BTreeSet<String>, BTreeSet<String>) {
    let volumes = list_names(Path::new("/Volumes"), None);
    let disks = list_names(Path::new("/dev"), Some("disk"));
    (volumes, disks)
}

fn list_names(dir: &Path, prefix: Option<&str>) -> BTreeSet<String> {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            if prefix.is_none_or(|p| name.starts_with(p)) {
                Some(name)
            } else {
                None
            }
        })
        .collect()
}

fn run_cmd_bytes(program: &str, args: &[&str]) -> Result<Vec<u8>> {
    let out = Command::new(program)
        .args(args)
        .output()
        .with_context(|| format!("exécution de {program}"))?;
    if !out.status.success() {
        bail!(
            "{program} a échoué : {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(out.stdout)
}
