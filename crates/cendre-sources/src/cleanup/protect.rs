//! Garde-fous : chemins protégés et processus actifs.

use std::fs;
use std::path::{Path, PathBuf};

use crate::pacman::PacmanDb;

/// Vérifie qu'un chemin n'est pas protégé contre la suppression directe.
///
/// Refuse systématiquement :
/// - tout chemin relatif ou contenant `.` / `..`
/// - `/`, `/usr`, `/etc`, `/opt`, `/boot`, `/root`, `/bin`, `/sbin`, `/lib`, `/lib64`,
///   `/proc`, `/sys`, `/dev`, `/run`, `/var/lib`, `/.snapshots`, `/timeshift-btrfs`
/// - `/home` et le dossier d'un autre utilisateur (ou tout `/home` en tant que root)
/// - tout chemin dont un ancêtre (après résolution du parent sans suivre le dernier composant)
///   pointe vers une zone protégée ou appartient à un paquet pacman.
pub fn is_protected_path(path: &Path, pacman: &PacmanDb) -> bool {
    use std::path::Component;

    if !path.is_absolute() {
        return true;
    }

    for comp in path.components() {
        if matches!(comp, Component::ParentDir | Component::CurDir) {
            return true;
        }
    }

    if is_protected_lexical(path, pacman) {
        return true;
    }

    // Résoudre le parent existant le plus proche sans jamais canonicaliser le dernier composant.
    if let Some(parent) = path.parent() {
        let mut suffix_parts: Vec<&std::ffi::OsStr> = Vec::new();
        if let Some(name) = path.file_name() {
            suffix_parts.push(name);
        }
        let mut cur = Some(parent);
        while let Some(anc) = cur {
            if fs::symlink_metadata(anc).is_ok() {
                let Ok(canon_anc) = fs::canonicalize(anc) else {
                    return true;
                };
                let mut resolved = canon_anc;
                for part in suffix_parts.iter().rev() {
                    resolved.push(part);
                }
                if is_protected_lexical(&resolved, pacman) {
                    return true;
                }
                break;
            }
            if let Some(name) = anc.file_name() {
                suffix_parts.push(name);
            }
            cur = anc.parent();
        }
    }

    false
}

fn is_protected_lexical(path: &Path, pacman: &PacmanDb) -> bool {
    if path == Path::new("/") {
        return true;
    }

    let protected_prefixes = [
        "/usr",
        "/etc",
        "/opt",
        "/boot",
        "/root",
        "/bin",
        "/sbin",
        "/lib",
        "/lib64",
        "/proc",
        "/sys",
        "/dev",
        "/run",
        "/var/lib",
        "/.snapshots",
        "/timeshift-btrfs",
    ];
    for prefix in protected_prefixes {
        let p = Path::new(prefix);
        if path == p || path.starts_with(prefix) {
            return true;
        }
    }

    // Protéger /home lui-même, les dossiers des autres utilisateurs, et tout /home en root.
    if path == Path::new("/home") {
        return true;
    }
    if path.starts_with("/home") {
        let is_root = unsafe { libc::geteuid() } == 0;
        if is_root {
            return true;
        }
        if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
            if !home.starts_with("/home") || !path.starts_with(&home) || path == home {
                return true;
            }
        } else {
            return true;
        }
    }

    pacman.owner_of(path).is_some()
}

/// Vérifie si l'un des processus donnés tourne actuellement via `/proc/*/comm`.
pub fn is_process_running(names: &[&str]) -> bool {
    let Ok(entries) = fs::read_dir("/proc") else {
        return false;
    };
    for entry in entries.flatten() {
        let fname = entry.file_name();
        let Some(pid_str) = fname.to_str() else {
            continue;
        };
        if !pid_str.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        if let Ok(comm) = fs::read_to_string(entry.path().join("comm")) {
            let trimmed = comm.trim();
            if names.iter().any(|n| trimmed.eq_ignore_ascii_case(n)) {
                return true;
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protected_paths_are_rejected() {
        let tmp = tempfile::tempdir().unwrap();
        let pacman_dir = tmp.path().join("pacman");
        fs::create_dir_all(pacman_dir.join("bash-5.2-1")).unwrap();
        fs::write(
            pacman_dir.join("bash-5.2-1/desc"),
            "%NAME%\nbash\n%VERSION%\n5.2-1\n",
        )
        .unwrap();
        let pkg_file = tmp.path().join("owned_by_pkg");
        fs::write(&pkg_file, b"bin").unwrap();
        let rel_pkg = pkg_file
            .to_string_lossy()
            .trim_start_matches('/')
            .to_string();
        fs::write(
            pacman_dir.join("bash-5.2-1/files"),
            format!("%FILES%\n{rel_pkg}\n"),
        )
        .unwrap();
        let db = PacmanDb::load_from(&pacman_dir);

        assert!(is_protected_path(Path::new("/"), &db));
        assert!(is_protected_path(Path::new("/usr/bin/ls"), &db));
        assert!(is_protected_path(Path::new("/etc/fstab"), &db));
        assert!(is_protected_path(Path::new("/boot/vmlinuz-linux"), &db));
        assert!(is_protected_path(Path::new("/root/.bashrc"), &db));
        assert!(is_protected_path(Path::new("/var/lib/pacman/local"), &db));
        assert!(is_protected_path(
            Path::new("/.snapshots/1/snapshot/etc"),
            &db
        ));
        // Contournement via .. et chemins relatifs
        assert!(is_protected_path(
            Path::new("/home/x/../../etc/shadow"),
            &db
        ));
        assert!(is_protected_path(Path::new("relative/path"), &db));
        assert!(is_protected_path(
            Path::new("/home/autre_utilisateur/secret"),
            &db
        ));
        // Ancêtre lien symbolique pointant vers /etc
        let sym_etc = tmp.path().join("sym_etc");
        std::os::unix::fs::symlink("/etc", &sym_etc).unwrap();
        assert!(is_protected_path(&sym_etc.join("shadow"), &db));
        // Fichier possédé par un paquet pacman
        assert!(is_protected_path(&pkg_file, &db));
        // Chemin légitime sous /tmp autorisé
        let ok_cache = tmp.path().join("user_cache/mesa");
        fs::create_dir_all(&ok_cache).unwrap();
        assert!(!is_protected_path(&ok_cache, &db));
    }
}
