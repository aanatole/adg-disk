//! Garde-fous macOS : chemins protégés et processus actifs.

use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::{fs, io};

use crate::apps::AppRegistry;

/// Zones système macOS jamais supprimées directement.
const PROTECTED_PREFIXES: &[&str] = &[
    "/System",
    "/usr",
    "/bin",
    "/sbin",
    "/etc",
    "/private/etc",
    "/var/db",
    "/private/var/db",
    "/var/root",
    "/private/var/root",
    "/dev",
    "/Library/Apple",
    "/Library/System",
    "/Library/LaunchDaemons",
    "/Library/LaunchAgents",
    "/Library/Preferences",
    "/Applications",
    "/cores",
    "/opt/homebrew",
    "/usr/local",
];

/// Secrets de l'utilisateur, relatifs à son dossier personnel (tout contenu inclus protégé).
const SENSITIVE_HOME_DIRS: &[&str] = &[
    ".ssh",
    ".gnupg",
    ".password-store",
    "Library/Keychains",
    "Library/Cookies",
    "Library/Accounts",
    "Library/IdentityServices",
    "Library/Passwords",
];

/// Dossiers personnels majeurs protégés contre la suppression en bloc (mais pas leurs sous-caches ciblés).
const PROTECTED_HOME_TOP_DIRS: &[&str] = &[
    "Library",
    "Documents",
    "Desktop",
    "Downloads",
    "Pictures",
    "Movies",
    "Music",
    "Applications",
];

struct Caller {
    home: Option<PathBuf>,
    is_root: bool,
}

impl Caller {
    fn current() -> Self {
        Self {
            home: std::env::var_os("HOME").map(PathBuf::from),
            is_root: unsafe { libc::geteuid() } == 0,
        }
    }
}

/// Vérifie qu'un chemin n'est pas protégé contre la suppression directe.
///
/// Refuse systématiquement :
/// - tout chemin relatif ou contenant `.` / `..`
/// - `/`, les zones de `PROTECTED_PREFIXES` et leurs ancêtres
/// - le dossier personnel, ses secrets (`SENSITIVE_HOME_DIRS`) et leurs ancêtres
/// - la suppression en bloc des dossiers majeurs (`~/Library`, `~/Documents`, etc.)
/// - `/Users` et le dossier d'un autre utilisateur (ou tout `/Users` en tant que root)
/// - tout fichier/dossier appartenant à une application ou formule du registre
pub fn is_protected_path(path: &Path, apps: &AppRegistry) -> bool {
    is_protected_for(path, apps, &Caller::current())
}

fn is_protected_for(path: &Path, apps: &AppRegistry, caller: &Caller) -> bool {
    if !is_plain_absolute(path) || is_protected_lexical(path, apps, caller) {
        return true;
    }
    match resolve_parent(path) {
        Ok(resolved) => resolved != path && is_protected_lexical(&resolved, apps, caller),
        Err(_) => true,
    }
}

/// Chemin absolu sans composant `.` ni `..`.
pub(super) fn is_plain_absolute(path: &Path) -> bool {
    path.is_absolute()
        && !path
            .components()
            .any(|c| matches!(c, Component::ParentDir | Component::CurDir))
}

/// Résout l'ancêtre existant le plus proche, sans canonicaliser le dernier composant.
fn resolve_parent(path: &Path) -> io::Result<PathBuf> {
    for ancestor in path.ancestors().skip(1) {
        if fs::symlink_metadata(ancestor).is_ok() {
            let suffix = path.strip_prefix(ancestor).unwrap_or(path);
            return Ok(fs::canonicalize(ancestor)?.join(suffix));
        }
    }
    Ok(path.to_path_buf())
}

fn overlaps(path: &Path, zone: &Path) -> bool {
    path.starts_with(zone) || zone.starts_with(path)
}

fn is_protected_lexical(path: &Path, apps: &AppRegistry, caller: &Caller) -> bool {
    if PROTECTED_PREFIXES
        .iter()
        .any(|zone| overlaps(path, Path::new(zone)))
    {
        return true;
    }

    if let Some(home) = &caller.home {
        if home.starts_with(path)
            || SENSITIVE_HOME_DIRS
                .iter()
                .any(|dir| overlaps(path, &home.join(dir)))
        {
            return true;
        }
        // Interdit de supprimer `~/Library`, `~/Documents`, etc. en bloc (tout en autorisant
        // `~/Library/Caches/exemple` ou `~/Downloads/fichier.dmg`).
        if PROTECTED_HOME_TOP_DIRS
            .iter()
            .any(|dir| home.join(dir).starts_with(path))
        {
            return true;
        }
    }

    if path.starts_with("/Users") {
        let in_own_home = caller
            .home
            .as_ref()
            .is_some_and(|home| home.starts_with("/Users") && path.starts_with(home));
        if caller.is_root || !in_own_home {
            return true;
        }
    }

    apps.owner_of(path).is_some() || apps.owns_files_under(path)
}

/// Vérifie si l'un des processus donnés tourne actuellement via `ps -A -o comm=`.
pub fn is_process_running(names: &[&str]) -> bool {
    let Ok(out) = Command::new("ps").args(["-A", "-o", "comm="]).output() else {
        return false;
    };
    let stdout = String::from_utf8_lossy(&out.stdout);
    match_running_processes(&stdout, names)
}

/// Compare la sortie de `ps -A -o comm=` avec la liste de noms de processus cibles.
pub fn match_running_processes(ps_output: &str, names: &[&str]) -> bool {
    for line in ps_output.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let base = Path::new(trimmed)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(trimmed);
        if names
            .iter()
            .any(|n| trimmed.eq_ignore_ascii_case(n) || base.eq_ignore_ascii_case(n))
        {
            return true;
        }
    }
    false
}

struct RunningApp {
    label: &'static str,
    dirs: &'static [&'static str],
    processes: &'static [&'static str],
}

const GUARDED_APPS: &[RunningApp] = &[
    RunningApp {
        label: "Safari",
        dirs: &["com.apple.Safari", "Safari"],
        processes: &["Safari", "com.apple.WebKit.WebContent"],
    },
    RunningApp {
        label: "Firefox",
        dirs: &["Firefox", "mozilla", ".mozilla"],
        processes: &["firefox", "firefox-bin"],
    },
    RunningApp {
        label: "Google Chrome / Chromium",
        dirs: &["Chrome", "Chromium", "Brave-Browser", "Microsoft Edge"],
        processes: &[
            "Google Chrome",
            "Chromium",
            "Brave Browser",
            "Microsoft Edge",
        ],
    },
    RunningApp {
        label: "Arc",
        dirs: &["company.thebrowser.Browser", "Arc"],
        processes: &["Arc"],
    },
    RunningApp {
        label: "Xcode",
        dirs: &["DerivedData", "com.apple.dt.Xcode"],
        processes: &["Xcode"],
    },
    RunningApp {
        label: "VS Code",
        dirs: &["Code", "com.microsoft.VSCode", ".vscode"],
        processes: &["Code", "Electron"],
    },
];

/// Avertit si l'application propriétaire de `path` est en cours d'exécution.
pub(super) fn active_warning_for_path(path: &Path) -> Option<String> {
    guarded_app(path)
        .filter(|app| is_process_running(app.processes))
        .map(|app| format!("Attention : {} est actuellement ouvert.", app.label))
}

fn guarded_app(path: &Path) -> Option<&'static RunningApp> {
    GUARDED_APPS.iter().find(|app| {
        path.components()
            .any(|part| app.dirs.iter().any(|dir| part.as_os_str() == *dir))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apps::{InstalledPackage, PackageKind};

    #[test]
    fn protected_paths_and_secrets_are_rejected() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("Users/alice");
        fs::create_dir_all(home.join("Library/Caches/demo")).unwrap();
        fs::create_dir_all(home.join("Library/Keychains")).unwrap();
        fs::create_dir_all(home.join("Documents")).unwrap();

        let caller = Caller {
            home: Some(home.clone()),
            is_root: false,
        };
        let mut apps = AppRegistry::default();
        let pkg_file = tmp.path().join("owned.bin");
        fs::write(&pkg_file, b"x").unwrap();
        let rel = pkg_file
            .to_string_lossy()
            .trim_start_matches('/')
            .to_string();
        apps.packages.push(InstalledPackage {
            name: "OwnedApp".into(),
            version: "1.0".into(),
            bundle_id: None,
            kind: PackageKind::AppBundle,
            installed_size: 0,
            installed_on_request: true,
            depends: Vec::new(),
            install_paths: vec![rel.clone()],
            executable: None,
        });
        apps.path_prefix_to_pkg.insert(rel, 0);

        assert!(is_protected_for(Path::new("/"), &apps, &caller));
        assert!(is_protected_for(
            Path::new("/System/Library/CoreServices"),
            &apps,
            &caller
        ));
        assert!(is_protected_for(
            Path::new("/Applications/Safari.app"),
            &apps,
            &caller
        ));
        assert!(is_protected_for(
            Path::new("/opt/homebrew/Cellar/git"),
            &apps,
            &caller
        ));
        assert!(is_protected_for(
            Path::new("/Users/bob/Desktop"),
            &apps,
            &caller
        ));
        assert!(is_protected_for(Path::new("relative/path"), &apps, &caller));
        assert!(is_protected_for(
            &home.join("Library/Keychains/login.keychain-db"),
            &apps,
            &caller
        ));
        assert!(is_protected_for(&home.join("Library"), &apps, &caller));
        assert!(is_protected_for(&home.join("Documents"), &apps, &caller));
        assert!(is_protected_for(&pkg_file, &apps, &caller));
        assert!(!is_protected_for(
            &home.join("Library/Caches/demo"),
            &apps,
            &caller
        ));
    }

    #[test]
    fn matches_ps_output_case_insensitively() {
        let ps = "/Applications/Safari.app/Contents/MacOS/Safari\n/Applications/Xcode.app/Contents/MacOS/Xcode\n";
        assert!(match_running_processes(ps, &["safari"]));
        assert!(match_running_processes(ps, &["Xcode"]));
        assert!(!match_running_processes(ps, &["Firefox"]));
    }
}
