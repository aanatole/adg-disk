//! Lecture de `/proc/self/mountinfo` et règles d'exclusion des pseudo-FS et autres montages.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// Entrée de montage extraite de `/proc/self/mountinfo`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MountEntry {
    pub root: String,
    pub mount_point: PathBuf,
    pub fs_type: String,
    pub source: String,
    pub dev_major: u32,
    pub dev_minor: u32,
}

/// Table des montages actifs.
#[derive(Debug, Clone, Default)]
pub struct MountTable {
    pub entries: Vec<MountEntry>,
    mount_points: HashSet<PathBuf>,
}

const PSEUDO_FS_TYPES: &[&str] = &[
    "proc",
    "sysfs",
    "devtmpfs",
    "devpts",
    "tmpfs",
    "cgroup",
    "cgroup2",
    "pstore",
    "securityfs",
    "debugfs",
    "tracefs",
    "configfs",
    "fusectl",
    "efivarfs",
    "hugetlbfs",
    "mqueue",
    "autofs",
    "binfmt_misc",
    "bpf",
    "ramfs",
    "rpc_pipefs",
    "nsfs",
    "overlay",
];

const EXCLUDED_SYSTEM_DIRS: &[&str] = &["/proc", "/sys", "/dev", "/run"];
const SNAPSHOT_MOUNT_DIRS: &[&str] = &["/.snapshots", "/timeshift-btrfs"];

impl MountTable {
    /// Charge `/proc/self/mountinfo`. En cas d'échec, retourne une table vide.
    pub fn load() -> Self {
        match std::fs::read_to_string("/proc/self/mountinfo") {
            Ok(content) => Self::from_mountinfo(&content),
            Err(_) => Self::default(),
        }
    }

    pub fn from_mountinfo(content: &str) -> Self {
        let entries = parse_mountinfo(content);
        let mount_points = entries.iter().map(|e| e.mount_point.clone()).collect();
        Self {
            entries,
            mount_points,
        }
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

    /// Indique si un répertoire doit être ignoré pendant le parcours.
    pub fn should_skip_dir(
        &self,
        path: &Path,
        root_mount: Option<&MountEntry>,
        one_file_system: bool,
        dir_dev: Option<(u32, u32)>,
    ) -> bool {
        for excluded in EXCLUDED_SYSTEM_DIRS {
            if path == Path::new(excluded) {
                return true;
            }
        }

        if let Some(entry) = self.entries.iter().find(|e| e.mount_point == path) {
            if Self::is_pseudo_fs(&entry.fs_type) {
                return true;
            }

            if one_file_system
                && let Some(root) = root_mount
                && path != root.mount_point
            {
                // Ignorer toujours les montages de snapshots (mesurés via qgroups).
                if is_snapshot_mount(path, &entry.root) {
                    return true;
                }

                // Sur btrfs, des sous-volumes différents du même système de fichiers
                // (ex: /@ sur / et /@home sur /home) partagent la même source.
                // On les parcourt, sauf s'il s'agit d'un bind mount redondant.
                if root.fs_type == "btrfs"
                    && entry.fs_type == "btrfs"
                    && entry.source == root.source
                {
                    return is_redundant_bind_mount(root, entry);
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

        // Sur btrfs, chaque sous-volume non monté séparément a son propre `st_dev` :
        // on s'appuie donc sur `mountinfo` plutôt que sur `st_dev`.
        if root.fs_type != "btrfs"
            && let Some((maj, min)) = dir_dev
            && (maj, min) != (root.dev_major, root.dev_minor)
        {
            return true;
        }

        false
    }
}

fn is_snapshot_mount(mount_point: &Path, subvol_root: &str) -> bool {
    if SNAPSHOT_MOUNT_DIRS
        .iter()
        .any(|p| mount_point == Path::new(p))
    {
        return true;
    }
    let lower_root = subvol_root.to_lowercase();
    lower_root.contains(".snapshots") || lower_root.contains("timeshift")
}

fn is_redundant_bind_mount(root: &MountEntry, candidate: &MountEntry) -> bool {
    if candidate.root == root.root {
        return true;
    }
    let cand_norm = candidate.root.trim_end_matches('/');
    let root_norm = root.root.trim_end_matches('/');
    if cand_norm.is_empty() && !root_norm.is_empty() {
        return true;
    }
    !cand_norm.is_empty() && root_norm.starts_with(&format!("{cand_norm}/"))
}

/// Parse le format `/proc/self/mountinfo`.
pub fn parse_mountinfo(content: &str) -> Vec<MountEntry> {
    let mut result = Vec::new();
    for line in content.lines() {
        let Some((left, right)) = line.split_once(" - ") else {
            continue;
        };
        let left_fields: Vec<&str> = left.split(' ').collect();
        let right_fields: Vec<&str> = right.split(' ').collect();
        if left_fields.len() < 5 || right_fields.len() < 2 {
            continue;
        }
        let Some((maj_s, min_s)) = left_fields[2].split_once(':') else {
            continue;
        };
        let (Ok(dev_major), Ok(dev_minor)) = (maj_s.parse::<u32>(), min_s.parse::<u32>()) else {
            continue;
        };
        let root = unescape_mount_path(left_fields[3]);
        let mount_point = PathBuf::from(unescape_mount_path(left_fields[4]));
        let fs_type = right_fields[0].to_string();
        let source = unescape_mount_path(right_fields[1]);
        result.push(MountEntry {
            root,
            mount_point,
            fs_type,
            source,
            dev_major,
            dev_minor,
        });
    }
    result
}

fn unescape_mount_path(s: &str) -> String {
    s.replace("\\040", " ")
        .replace("\\011", "\t")
        .replace("\\012", "\n")
        .replace("\\134", "\\")
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_MOUNTINFO: &str = "\
22 1 0:21 / /proc rw,nosuid,nodev,noexec,relatime - proc proc rw
23 1 0:22 / /sys rw,nosuid,nodev,noexec,relatime - sysfs sysfs rw
24 1 0:5 / /dev rw,nosuid,relatime - devtmpfs devtmpfs rw,size=8G
25 1 0:24 / /run rw,nosuid,nodev - tmpfs tmpfs rw,mode=755
29 1 259:2 /@ / rw,noatime - btrfs /dev/nvme0n1p2 rw,compress=zstd:3,subvol=/@
35 29 259:2 /@home /home rw,noatime - btrfs /dev/nvme0n1p2 rw,compress=zstd:3,subvol=/@home
37 29 259:2 /@snapshots /.snapshots rw,noatime - btrfs /dev/nvme0n1p2 rw,subvol=/@snapshots
38 29 259:2 /@ /mnt/bind_root rw,noatime - btrfs /dev/nvme0n1p2 rw,subvol=/@
39 29 259:1 / /boot rw - vfat /dev/nvme0n1p1 rw
40 29 0:45 / /tmp rw,nosuid,nodev - tmpfs tmpfs rw
";

    #[test]
    fn parse_and_filter_mounts_with_btrfs_subvolumes() {
        let table = MountTable::from_mountinfo(SAMPLE_MOUNTINFO);
        let root_mount = table.mount_for_path(Path::new("/")).unwrap();
        assert_eq!(root_mount.fs_type, "btrfs");

        assert!(table.should_skip_dir(Path::new("/proc"), Some(root_mount), true, None));
        assert!(table.should_skip_dir(Path::new("/tmp"), Some(root_mount), true, None));
        assert!(table.should_skip_dir(Path::new("/boot"), Some(root_mount), true, None));
        assert!(table.should_skip_dir(Path::new("/.snapshots"), Some(root_mount), true, None));
        assert!(table.should_skip_dir(Path::new("/mnt/bind_root"), Some(root_mount), true, None));

        // @home sur la même source btrfs doit être parcouru lors d'un scan de /
        assert!(!table.should_skip_dir(Path::new("/home"), Some(root_mount), true, Some((0, 34)),));
    }
}
