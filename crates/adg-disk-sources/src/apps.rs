//! Registre des applications et paquets macOS :
//! - Bundles `.app` (`/Applications`, `~/Applications`, `/System/Applications`, ...)
//! - Formules et casks Homebrew (`/opt/homebrew`, `/usr/local`)
//! - Reçus d'installation Apple (`/var/db/receipts/*.plist`)

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Type d'application ou paquet indexé.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PackageKind {
    AppBundle,
    HomebrewFormula,
    HomebrewCask,
    AppleReceipt,
}

impl PackageKind {
    pub fn label_fr(self) -> &'static str {
        match self {
            Self::AppBundle => "Application (.app)",
            Self::HomebrewFormula => "Homebrew",
            Self::HomebrewCask => "Homebrew Cask",
            Self::AppleReceipt => "Paquet Apple",
        }
    }
}

/// Métadonnées d'une application ou d'un paquet macOS installé.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstalledPackage {
    pub name: String,
    pub version: String,
    pub bundle_id: Option<String>,
    pub kind: PackageKind,
    pub installed_size: u64,
    /// `true` si installé explicitement par l'utilisateur (pour Homebrew `brew autoremove`).
    pub installed_on_request: bool,
    pub depends: Vec<String>,
    pub install_paths: Vec<String>,
    pub executable: Option<String>,
}

/// Index en mémoire des applications, formules Homebrew et reçus Apple installés.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AppRegistry {
    pub packages: Vec<InstalledPackage>,
    pub name_to_idx: HashMap<String, usize>,
    pub bundle_id_to_idx: HashMap<String, usize>,
    /// Chemins de préfixe (sans `/` initial, ex: `"Applications/Safari.app"`) -> index.
    pub path_prefix_to_pkg: HashMap<String, usize>,
    /// Fichiers ou liens exacts (sans `/` initial, ex: `"opt/homebrew/bin/git"`) -> index.
    pub file_to_pkg: HashMap<String, usize>,
}

impl AppRegistry {
    /// Emplacements par défaut macOS pour la détection de fraîcheur du cache.
    pub fn default_watch_dirs() -> Vec<PathBuf> {
        let mut dirs = vec![
            PathBuf::from("/Applications"),
            PathBuf::from("/opt/homebrew/Cellar"),
            PathBuf::from("/usr/local/Cellar"),
            PathBuf::from("/opt/homebrew/Caskroom"),
            PathBuf::from("/usr/local/Caskroom"),
        ];
        if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
            dirs.push(home.join("Applications"));
        }
        dirs
    }

    /// Charge le registre par défaut depuis les répertoires standards macOS.
    pub fn load_default() -> Self {
        let mut app_dirs = vec![
            PathBuf::from("/Applications"),
            PathBuf::from("/System/Applications"),
            PathBuf::from("/System/Applications/Utilities"),
        ];
        if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
            app_dirs.push(home.join("Applications"));
        }
        let brew_prefixes = vec![PathBuf::from("/opt/homebrew"), PathBuf::from("/usr/local")];
        let receipts_dir = PathBuf::from("/var/db/receipts");
        Self::load_from(&app_dirs, &brew_prefixes, Some(&receipts_dir))
    }

    /// Charge un registre depuis des répertoires injectables (utile pour les tests).
    pub fn load_from(
        app_dirs: &[PathBuf],
        brew_prefixes: &[PathBuf],
        receipts_dir: Option<&Path>,
    ) -> Self {
        let mut reg = Self::default();
        for dir in app_dirs {
            reg.index_app_bundles(dir);
        }
        for prefix in brew_prefixes {
            reg.index_homebrew_cellar(prefix);
            reg.index_homebrew_caskroom(prefix);
        }
        if let Some(dir) = receipts_dir {
            reg.index_apple_receipts(dir);
        }
        reg
    }

    fn insert_package(&mut self, pkg: InstalledPackage) -> usize {
        let idx = self.packages.len();
        self.name_to_idx
            .entry(pkg.name.to_lowercase())
            .or_insert(idx);
        if let Some(bid) = &pkg.bundle_id {
            self.bundle_id_to_idx
                .entry(bid.to_lowercase())
                .or_insert(idx);
        }
        for path in &pkg.install_paths {
            let trimmed = path.trim_matches('/').to_string();
            if !trimmed.is_empty() {
                self.path_prefix_to_pkg.insert(trimmed, idx);
            }
        }
        self.packages.push(pkg);
        idx
    }

    fn index_app_bundles(&mut self, dir: &Path) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
                continue;
            };
            if ext != "app" {
                continue;
            }
            let fallback_name = path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            let info_plist = path.join("Contents/Info.plist");
            let (name, version, bundle_id, executable) = parse_info_plist(&info_plist).unwrap_or((
                fallback_name.clone(),
                String::new(),
                None,
                None,
            ));

            let pkg = InstalledPackage {
                name: if name.is_empty() { fallback_name } else { name },
                version,
                bundle_id,
                kind: PackageKind::AppBundle,
                installed_size: 0,
                installed_on_request: true,
                depends: Vec::new(),
                install_paths: vec![path.to_string_lossy().trim_start_matches('/').to_string()],
                executable,
            };
            self.insert_package(pkg);
        }
    }

    fn index_homebrew_cellar(&mut self, prefix: &Path) {
        let cellar = prefix.join("Cellar");
        let Ok(formulae) = fs::read_dir(&cellar) else {
            return;
        };
        let bin_dir = prefix.join("bin");

        for entry in formulae.flatten() {
            let formula_dir = entry.path();
            if !formula_dir.is_dir() {
                continue;
            }
            let formula_name = entry.file_name().to_string_lossy().into_owned();
            let Some((ver_dir, version)) = latest_version_dir(&formula_dir) else {
                continue;
            };
            let receipt_path = ver_dir.join("INSTALL_RECEIPT.json");
            let (installed_on_request, depends) =
                parse_brew_receipt(&receipt_path).unwrap_or((true, Vec::new()));

            let install_path = ver_dir
                .to_string_lossy()
                .trim_start_matches('/')
                .to_string();
            let pkg = InstalledPackage {
                name: formula_name.clone(),
                version,
                bundle_id: None,
                kind: PackageKind::HomebrewFormula,
                installed_size: 0,
                installed_on_request,
                depends,
                install_paths: vec![install_path],
                executable: Some(formula_name.clone()),
            };
            let idx = self.insert_package(pkg);

            let formula_bin = ver_dir.join("bin");
            if let Ok(bins) = fs::read_dir(&formula_bin) {
                for bin in bins.flatten() {
                    let link_path = bin_dir.join(bin.file_name());
                    let rel = link_path
                        .to_string_lossy()
                        .trim_start_matches('/')
                        .to_string();
                    self.file_to_pkg.insert(rel, idx);
                }
            }
        }
    }

    fn index_homebrew_caskroom(&mut self, prefix: &Path) {
        let caskroom = prefix.join("Caskroom");
        let Ok(casks) = fs::read_dir(&caskroom) else {
            return;
        };
        for entry in casks.flatten() {
            let cask_dir = entry.path();
            if !cask_dir.is_dir() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            let version = latest_version_dir(&cask_dir)
                .map(|(_, v)| v)
                .unwrap_or_default();
            let pkg = InstalledPackage {
                name,
                version,
                bundle_id: None,
                kind: PackageKind::HomebrewCask,
                installed_size: 0,
                installed_on_request: true,
                depends: Vec::new(),
                install_paths: vec![
                    cask_dir
                        .to_string_lossy()
                        .trim_start_matches('/')
                        .to_string(),
                ],
                executable: None,
            };
            self.insert_package(pkg);
        }
    }

    fn index_apple_receipts(&mut self, receipts_dir: &Path) {
        let Ok(entries) = fs::read_dir(receipts_dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("plist") {
                continue;
            }
            let Ok(value) = plist::Value::from_file(&path) else {
                continue;
            };
            let Some(dict) = value.as_dictionary() else {
                continue;
            };
            let Some(pkg_id) = dict.get("PackageIdentifier").and_then(|v| v.as_string()) else {
                continue;
            };
            let version = dict
                .get("PackageVersion")
                .and_then(|v| v.as_string())
                .unwrap_or("")
                .to_string();
            let name = pkg_id.rsplit('.').next().unwrap_or(pkg_id).to_string();
            let pkg = InstalledPackage {
                name,
                version,
                bundle_id: Some(pkg_id.to_string()),
                kind: PackageKind::AppleReceipt,
                installed_size: 0,
                installed_on_request: true,
                depends: Vec::new(),
                install_paths: Vec::new(),
                executable: None,
            };
            self.insert_package(pkg);
        }
    }

    /// Retourne le paquet/app propriétaire exact ou par préfixe (bundle `.app`, formule Cellar).
    pub fn owner_of(&self, path: &Path) -> Option<&InstalledPackage> {
        let raw = path.to_string_lossy();
        let trimmed = raw.trim_matches('/');
        if let Some(&idx) = self.file_to_pkg.get(trimmed) {
            return self.packages.get(idx);
        }
        if let Some(&idx) = self.path_prefix_to_pkg.get(trimmed) {
            return self.packages.get(idx);
        }
        let mut cur = trimmed;
        while let Some((parent, _)) = cur.rsplit_once('/') {
            if let Some(&idx) = self.path_prefix_to_pkg.get(parent) {
                return self.packages.get(idx);
            }
            cur = parent;
        }
        None
    }

    /// Indique si un paquet ou bundle possède au moins un élément sous `dir`.
    pub fn owns_files_under(&self, dir: &Path) -> bool {
        let raw = dir.to_string_lossy();
        let trimmed = raw.trim_matches('/');
        if trimmed.is_empty() {
            return !self.is_empty();
        }
        let prefix = format!("{trimmed}/");
        self.file_to_pkg
            .keys()
            .any(|p| p == trimmed || p.starts_with(&prefix))
            || self
                .path_prefix_to_pkg
                .keys()
                .any(|p| p == trimmed || p.starts_with(&prefix))
    }

    pub fn by_bundle_id(&self, bundle_id: &str) -> Option<&InstalledPackage> {
        self.bundle_id_to_idx
            .get(&bundle_id.to_lowercase())
            .and_then(|&idx| self.packages.get(idx))
    }

    pub fn package_by_name(&self, name: &str) -> Option<&InstalledPackage> {
        self.name_to_idx
            .get(&name.to_lowercase())
            .and_then(|&idx| self.packages.get(idx))
    }

    /// Formules Homebrew installées comme dépendances et non requises par d'autres formules.
    pub fn find_unused_brew_deps(&self) -> Vec<&InstalledPackage> {
        let mut required: HashSet<&str> = HashSet::new();
        for pkg in &self.packages {
            if pkg.kind == PackageKind::HomebrewFormula {
                for dep in &pkg.depends {
                    required.insert(dep.as_str());
                }
            }
        }
        let mut unused: Vec<&InstalledPackage> = self
            .packages
            .iter()
            .filter(|pkg| {
                pkg.kind == PackageKind::HomebrewFormula
                    && !pkg.installed_on_request
                    && !required.contains(pkg.name.as_str())
            })
            .collect();
        unused.sort_by(|a, b| a.name.cmp(&b.name));
        unused
    }

    pub fn is_empty(&self) -> bool {
        self.packages.is_empty()
    }
}

fn parse_info_plist(path: &Path) -> Option<(String, String, Option<String>, Option<String>)> {
    let val = plist::Value::from_file(path).ok()?;
    let dict = val.as_dictionary()?;
    let name = dict
        .get("CFBundleDisplayName")
        .or_else(|| dict.get("CFBundleName"))
        .and_then(|v| v.as_string())
        .unwrap_or("")
        .to_string();
    let version = dict
        .get("CFBundleShortVersionString")
        .or_else(|| dict.get("CFBundleVersion"))
        .and_then(|v| v.as_string())
        .unwrap_or("")
        .to_string();
    let bundle_id = dict
        .get("CFBundleIdentifier")
        .and_then(|v| v.as_string())
        .map(ToOwned::to_owned);
    let executable = dict
        .get("CFBundleExecutable")
        .and_then(|v| v.as_string())
        .map(ToOwned::to_owned);
    Some((name, version, bundle_id, executable))
}

fn parse_brew_receipt(path: &Path) -> Option<(bool, Vec<String>)> {
    let content = fs::read_to_string(path).ok()?;
    let json: serde_json::Value = serde_json::from_str(&content).ok()?;
    let installed_on_request = json
        .get("installed_on_request")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    let depends = json
        .get("runtime_dependencies")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|dep| dep.get("full_name").and_then(|n| n.as_str()))
                .map(ToOwned::to_owned)
                .collect()
        })
        .unwrap_or_default();
    Some((installed_on_request, depends))
}

fn latest_version_dir(dir: &Path) -> Option<(PathBuf, String)> {
    let mut versions: Vec<(PathBuf, String)> = fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            if !p.is_dir() {
                return None;
            }
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                return None;
            }
            Some((p, name))
        })
        .collect();
    versions.sort_by(|a, b| a.1.cmp(&b.1));
    versions.pop()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn indexes_app_bundles_and_homebrew_with_unused_deps() {
        let tmp = tempfile::tempdir().unwrap();
        let apps_dir = tmp.path().join("Applications");
        let safari_contents = apps_dir.join("Safari.app/Contents");
        fs::create_dir_all(&safari_contents).unwrap();
        fs::write(
            safari_contents.join("Info.plist"),
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key><string>Safari</string>
    <key>CFBundleShortVersionString</key><string>18.2</string>
    <key>CFBundleIdentifier</key><string>com.apple.Safari</string>
    <key>CFBundleExecutable</key><string>Safari</string>
</dict>
</plist>"#,
        )
        .unwrap();

        let brew = tmp.path().join("homebrew");
        let jq_dir = brew.join("Cellar/jq/1.7.1");
        let onig_dir = brew.join("Cellar/oniguruma/6.9.9");
        let orphan_dir = brew.join("Cellar/libunused/1.0");
        fs::create_dir_all(jq_dir.join("bin")).unwrap();
        fs::create_dir_all(&onig_dir).unwrap();
        fs::create_dir_all(&orphan_dir).unwrap();
        fs::write(jq_dir.join("bin/jq"), b"").unwrap();
        fs::write(
            jq_dir.join("INSTALL_RECEIPT.json"),
            r#"{"installed_on_request":true,"runtime_dependencies":[{"full_name":"oniguruma"}]}"#,
        )
        .unwrap();
        fs::write(
            onig_dir.join("INSTALL_RECEIPT.json"),
            r#"{"installed_on_request":false,"runtime_dependencies":[]}"#,
        )
        .unwrap();
        fs::write(
            orphan_dir.join("INSTALL_RECEIPT.json"),
            r#"{"installed_on_request":false,"runtime_dependencies":[]}"#,
        )
        .unwrap();

        let reg = AppRegistry::load_from(
            std::slice::from_ref(&apps_dir),
            std::slice::from_ref(&brew),
            None,
        );
        assert_eq!(reg.by_bundle_id("com.apple.Safari").unwrap().name, "Safari");
        assert_eq!(
            reg.owner_of(&apps_dir.join("Safari.app/Contents/MacOS/Safari"))
                .unwrap()
                .name,
            "Safari"
        );
        assert_eq!(reg.owner_of(&brew.join("bin/jq")).unwrap().name, "jq");
        let unused = reg.find_unused_brew_deps();
        assert_eq!(unused.len(), 1);
        assert_eq!(unused[0].name, "libunused");
    }
}
