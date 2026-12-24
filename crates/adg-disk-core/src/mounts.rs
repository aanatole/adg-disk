//! Lecture des montages macOS/APFS (via `getfsstat` sur macOS, ou repli `mount`)
//! et règles d'exclusion des pseudo-FS, volumes système, snapshots Time Machine et firmlinks.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// Entrée de montage macOS/POSIX.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MountEntry {
    pub mount_point: PathBuf,
    pub fs_type: String,
    pub source: String,
    pub options: Vec<String>,
    pub dev: u64,
}

/// Table des montages actifs.
#[derive(Debug, Clone, Default)]
pub struct MountTable {
    pub entries: Vec<MountEntry>,
    mount_points: HashSet<PathBuf>,
}

const PSEUDO_FS_TYPES: &[&str] = &[
    "devfs", "autofs", "fdesc", "volfs", "synthfs", "mtmfs", "nullfs", "tmpfs", "procfs", "sysfs",
];

const EXCLUDED_SYSTEM_DIRS: &[&str] = &[
    "/dev",
    "/System/Volumes/VM",
    "/System/Volumes/Preboot",
    "/System/Volumes/Update",
    "/System/Volumes/Hardware",
    "/System/Volumes/xarts",
    "/System/Volumes/iSCPreboot",
    "/System/Volumes/FieldService",
    "/System/Volumes/FieldServiceDiagnostic",
    "/System/Volumes/FieldServiceRepair",
    "/System/Volumes/BasebandData",
    "/System/Volumes/Recovery",
    "/.vol",
];

const APFS_DATA_VOLUME: &str = "/System/Volumes/Data";
const VOLUMES_ROOT: &str = "/Volumes";
const TIME_MACHINE_DIR: &str = "/Volumes/.timemachine";
const MOBILE_BACKUPS_DIR: &str = "/.MobileBackups";

impl MountTable {
    /// Charge les montages du système (`getfsstat` sur macOS, `mount` en repli).
    pub fn load() -> Self {
        #[cfg(target_os = "macos")]
        {
            load_via_getfsstat()
        }
        #[cfg(not(target_os = "macos"))]
        {
            match std::process::Command::new("mount").output() {
                Ok(out) if out.status.success() => {
                    let content = String::from_utf8_lossy(&out.stdout);
                    Self::from_mount_output(&content)
                }
                _ => Self::default(),
            }
        }
    }

    pub fn from_entries(entries: Vec<MountEntry>) -> Self {
        let mount_points = entries.iter().map(|e| e.mount_point.clone()).collect();
        Self {
            entries,
            mount_points,
        }
    }

    pub fn from_mount_output(content: &str) -> Self {
        Self::from_entries(parse_mount_output(content))
    }

    /// Trouve le point de montage englobant `path` (correspondance la plus longue).
    pub fn mount_for_path(&self, path: &Path) -> Option<&MountEntry> {
        self.entries
            .iter()
            .filter(|e| path.starts_with(&e.mount_point))
            .max_by_key(|e| e.mount_point.as_os_str().len())
    }

    /// Indique si `fs_type` est un pseudo-système de fichiers à ignorer.
    pub fn is_pseudo_fs(fs_type: &str) -> bool {
        PSEUDO_FS_TYPES.contains(&fs_type)
    }

    /// Indique si `data_mount` appartient au même conteneur APFS que `root_mount`.
    fn data_volume_for<'a>(&'a self, root_mount: &MountEntry) -> Option<&'a MountEntry> {
        if root_mount.mount_point != Path::new("/") || root_mount.fs_type != "apfs" {
            return None;
        }
        self.entries.iter().find(|entry| {
            entry.mount_point == Path::new(APFS_DATA_VOLUME)
                && entry.fs_type == "apfs"
                && same_apfs_container(&root_mount.source, &entry.source)
        })
    }

    /// Indique si un répertoire doit être ignoré pendant le parcours.
    pub fn should_skip_dir(
        &self,
        path: &Path,
        root_mount: Option<&MountEntry>,
        one_file_system: bool,
        dir_dev: Option<u64>,
    ) -> bool {
        for excluded in EXCLUDED_SYSTEM_DIRS {
            if path == Path::new(excluded) {
                return true;
            }
        }

        if is_time_machine_path(path) {
            return true;
        }

        // Lors d'un scan de `/`, ignorer `/System/Volumes/Data` (évite le double-comptage
        // des firmlinks `/Users`, `/Applications`, `/Library`, etc.) et `/Volumes`.
        let scanning_root = root_mount.is_some_and(|r| r.mount_point == Path::new("/"));
        if scanning_root && (path == Path::new(APFS_DATA_VOLUME) || path == Path::new(VOLUMES_ROOT))
        {
            return true;
        }

        if let Some(entry) = self.entries.iter().find(|e| e.mount_point == path) {
            if Self::is_pseudo_fs(&entry.fs_type) {
                return true;
            }
            if is_time_machine_source(&entry.source) {
                return true;
            }

            if one_file_system
                && let Some(root) = root_mount
                && path != root.mount_point
            {
                // Autoriser le firmlink s'il pointe vers le volume Data apparié à `/`.
                if let Some(data_vol) = self.data_volume_for(root)
                    && entry.fs_type == "apfs"
                    && same_apfs_container(&root.source, &entry.source)
                    && entry.mount_point == data_vol.mount_point
                {
                    return true;
                }
                return true;
            }
        }

        if !one_file_system {
            return false;
        }

        let Some(root) = root_mount else {
            return false;
        };

        if path != root.mount_point && self.mount_points.contains(path) {
            return true;
        }

        if let Some(dev) = dir_dev
            && dev != root.dev
        {
            // Sur macOS Catalina+, les firmlinks depuis `/` (`/Users`, `/Applications`,
            // `/Library`...) portent le `st_dev` du volume APFS Data apparié.
            if let Some(data_vol) = self.data_volume_for(root)
                && data_vol.dev != 0
                && dev == data_vol.dev
            {
                return false;
            }
            return true;
        }

        false
    }
}

fn is_time_machine_path(path: &Path) -> bool {
    path == Path::new(MOBILE_BACKUPS_DIR)
        || path.starts_with(MOBILE_BACKUPS_DIR)
        || path == Path::new(TIME_MACHINE_DIR)
        || path.starts_with(TIME_MACHINE_DIR)
}

fn is_time_machine_source(source: &str) -> bool {
    source.contains("com.apple.TimeMachine.")
}

/// Extrait le préfixe de conteneur APFS (ex: `/dev/disk3s1s1` -> `/dev/disk3`).
pub fn apfs_container_prefix(device: &str) -> Option<&str> {
    let trimmed = device.strip_prefix("/dev/")?;
    let after_disk = trimmed.strip_prefix("disk")?;
    let digits_len = after_disk.bytes().take_while(u8::is_ascii_digit).count();
    if digits_len == 0 {
        return None;
    }
    Some(&device[.."/dev/disk".len() + digits_len])
}

fn same_apfs_container(a: &str, b: &str) -> bool {
    match (apfs_container_prefix(a), apfs_container_prefix(b)) {
        (Some(pa), Some(pb)) => pa == pb,
        _ => false,
    }
}

/// Parse la sortie de la commande `mount` au format macOS :
/// `/dev/disk3s1s1 on / (apfs, sealed, local, read-only, journaled)`
pub fn parse_mount_output(content: &str) -> Vec<MountEntry> {
    let mut entries = Vec::new();
    for line in content.lines() {
        let trimmed = line.trim();
        let Some((source, rest)) = trimmed.split_once(" on ") else {
            continue;
        };
        let Some((mount_point_str, opts_raw)) = rest.rsplit_once(" (") else {
            continue;
        };
        let Some(opts_inner) = opts_raw.strip_suffix(')') else {
            continue;
        };
        let mut parts = opts_inner
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let Some(fs_type) = parts.next() else {
            continue;
        };
        let options = parts.map(ToOwned::to_owned).collect();
        entries.push(MountEntry {
            mount_point: PathBuf::from(mount_point_str),
            fs_type: fs_type.to_string(),
            source: source.to_string(),
            options,
            dev: 0,
        });
    }
    entries
}

#[cfg(target_os = "macos")]
fn load_via_getfsstat() -> MountTable {
    use std::ffi::CStr;
    use std::mem::MaybeUninit;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::MetadataExt;
    use std::ptr;

    unsafe {
        let count = libc::getfsstat(ptr::null_mut(), 0, libc::MNT_NOWAIT);
        if count <= 0 {
            return MountTable::default();
        }
        let mut buf: Vec<MaybeUninit<libc::statfs>> = Vec::with_capacity(count as usize);
        buf.resize_with(count as usize, MaybeUninit::uninit);
        let buf_bytes = (buf.len() * std::mem::size_of::<libc::statfs>()) as libc::c_int;
        let filled = libc::getfsstat(buf.as_mut_ptr().cast(), buf_bytes, libc::MNT_NOWAIT);
        if filled <= 0 {
            return MountTable::default();
        }

        let mut entries = Vec::with_capacity(filled as usize);
        for item in buf.into_iter().take(filled as usize) {
            let stfs = item.assume_init();
            let mp_bytes = CStr::from_ptr(stfs.f_mntonname.as_ptr()).to_bytes();
            let mount_point = PathBuf::from(std::ffi::OsStr::from_bytes(mp_bytes));
            let fs_type = CStr::from_ptr(stfs.f_fstypename.as_ptr())
                .to_string_lossy()
                .into_owned();
            let source = CStr::from_ptr(stfs.f_mntfromname.as_ptr())
                .to_string_lossy()
                .into_owned();
            let dev = std::fs::metadata(&mount_point)
                .map(|m| m.dev())
                .unwrap_or(0);
            let mut options = Vec::new();
            if stfs.f_flags & (libc::MNT_RDONLY as u32) != 0 {
                options.push("read-only".to_string());
            }
            if stfs.f_flags & (libc::MNT_LOCAL as u32) != 0 {
                options.push("local".to_string());
            }
            entries.push(MountEntry {
                mount_point,
                fs_type,
                source,
                options,
                dev,
            });
        }
        MountTable::from_entries(entries)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_MACOS_MOUNT: &str = "\
/dev/disk3s1s1 on / (apfs, sealed, local, read-only, journaled)
devfs on /dev (devfs, local, nobrowse)
/dev/disk3s6 on /System/Volumes/VM (apfs, local, noexec, journaled, noatime, nobrowse)
/dev/disk3s2 on /System/Volumes/Preboot (apfs, local, journaled, nobrowse)
/dev/disk3s4 on /System/Volumes/Update (apfs, local, journaled, nobrowse)
/dev/disk1s2 on /System/Volumes/xarts (apfs, local, noexec, journaled, noatime, nobrowse)
/dev/disk3s5 on /System/Volumes/Data (apfs, local, journaled, nobrowse, protect, root data)
map auto_home on /System/Volumes/Data/home (autofs, automounted, nobrowse)
/dev/disk5s1 on /Volumes/SSD Externe (apfs, local, nodev, nosuid, journaled)
com.apple.TimeMachine.2026-12-20-120000.local@/dev/disk3s5 on /Volumes/.timemachine/snap (apfs, local, read-only)
";

    #[test]
    fn parses_macos_mount_and_handles_apfs_firmlinks() {
        let mut entries = parse_mount_output(SAMPLE_MACOS_MOUNT);
        for entry in &mut entries {
            entry.dev = match entry.mount_point.to_str() {
                Some("/") => 100,
                Some("/System/Volumes/Data") => 200,
                Some("/Volumes/SSD Externe") => 300,
                _ => 400,
            };
        }
        let table = MountTable::from_entries(entries);
        let root_mount = table.mount_for_path(Path::new("/")).unwrap();
        assert_eq!(root_mount.fs_type, "apfs");
        assert_eq!(root_mount.source, "/dev/disk3s1s1");

        // Pseudo-FS, volumes système, Data (doublon firmlinks), /Volumes et Time Machine ignorés.
        assert!(table.should_skip_dir(Path::new("/dev"), Some(root_mount), true, Some(400)));
        assert!(table.should_skip_dir(
            Path::new("/System/Volumes/VM"),
            Some(root_mount),
            true,
            Some(400)
        ));
        assert!(table.should_skip_dir(
            Path::new("/System/Volumes/Data"),
            Some(root_mount),
            true,
            Some(200)
        ));
        assert!(table.should_skip_dir(Path::new("/Volumes"), Some(root_mount), true, Some(100)));
        assert!(table.should_skip_dir(
            Path::new("/Volumes/SSD Externe"),
            Some(root_mount),
            true,
            Some(300)
        ));
        assert!(table.should_skip_dir(
            Path::new("/Volumes/.timemachine/snap"),
            Some(root_mount),
            true,
            Some(400)
        ));
        assert!(table.should_skip_dir(
            Path::new("/.MobileBackups"),
            Some(root_mount),
            true,
            Some(200)
        ));

        // Un firmlink comme /Users porte le dev du volume Data apparié : il DOIT être parcouru.
        assert!(!table.should_skip_dir(Path::new("/Users"), Some(root_mount), true, Some(200)));
        // Un autre disque externe quelconque reste exclu en mode -x.
        assert!(table.should_skip_dir(Path::new("/mnt/other"), Some(root_mount), true, Some(999)));
    }

    #[test]
    fn apfs_container_prefix_extracts_parent_disk() {
        assert_eq!(apfs_container_prefix("/dev/disk3s1s1"), Some("/dev/disk3"));
        assert_eq!(apfs_container_prefix("/dev/disk3s5"), Some("/dev/disk3"));
        assert_eq!(apfs_container_prefix("/dev/disk12s2"), Some("/dev/disk12"));
        assert_eq!(apfs_container_prefix("devfs"), None);
    }

    #[test]
    fn mount_for_path_picks_longest_prefix_and_handles_spaces() {
        let table = MountTable::from_mount_output(SAMPLE_MACOS_MOUNT);
        let ext = table
            .mount_for_path(Path::new("/Volumes/SSD Externe/Photos"))
            .unwrap();
        assert_eq!(ext.mount_point, PathBuf::from("/Volumes/SSD Externe"));
        assert_eq!(ext.source, "/dev/disk5s1");
    }
}
