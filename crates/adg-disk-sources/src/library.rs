//! Résolution des chemins `~/Library`, `/Library` et `~/.cache` sur macOS (Couche 4 : confiance Moyenne).

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use adg_disk_core::Confidence;
use anyhow::Result;
use serde::{Deserialize, Serialize};

use crate::apps::AppRegistry;

/// Emplacement par défaut du fichier d'alias utilisateur sur macOS.
pub fn default_alias_path(home: &Path) -> PathBuf {
    home.join("Library/Application Support/adg-disk/aliases.toml")
}

/// Table d'alias configurable (intégrée + `~/Library/Application Support/adg-disk/aliases.toml`).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AliasTable {
    #[serde(default)]
    pub aliases: HashMap<String, String>,
}

impl AliasTable {
    pub fn with_builtins() -> Self {
        let mut aliases = HashMap::new();
        let defaults = [
            ("com.apple.safari", "Safari"),
            ("com.apple.mail", "Mail"),
            ("com.apple.mobilesms", "Messages"),
            ("com.apple.dt.xcode", "Xcode"),
            ("com.google.chrome", "Google Chrome"),
            ("org.mozilla.firefox", "Firefox"),
            ("com.brave.browser", "Brave Browser"),
            ("company.thebrowser.browser", "Arc"),
            ("com.microsoft.edgemac", "Microsoft Edge"),
            ("com.microsoft.vscode", "VS Code"),
            ("com.todesktop.230313mzl4w4u92", "Cursor"),
            ("com.docker.docker", "Docker Desktop"),
            ("dev.orbstack.orbstack", "OrbStack"),
            ("com.utmapp.utm", "UTM"),
            ("com.spotify.client", "Spotify"),
            ("com.tinyspeck.slackmacgap", "Slack"),
            ("com.hnc.discord", "Discord"),
            ("us.zoom.xos", "Zoom"),
            ("org.swift.swiftpm", "SwiftPM"),
            ("cocoapods", "CocoaPods"),
            ("homebrew", "Homebrew"),
            ("mozilla", "Firefox"),
            ("google", "Google Chrome"),
            ("bravesoftware", "Brave Browser"),
            ("pip", "pip"),
            ("uv", "uv"),
            ("go-build", "Go"),
            ("yarn", "Yarn"),
            ("pnpm", "pnpm"),
            ("jetbrains", "JetBrains"),
            ("mozilla.sccache", "sccache"),
            ("blender", "Blender"),
            ("godot", "Godot"),
            ("adg-disk", "adg-disk"),
        ];
        for (k, v) in defaults {
            aliases.insert(k.to_string(), v.to_string());
        }
        Self { aliases }
    }

    pub fn load_with_file(path: &Path) -> Self {
        let mut table = Self::with_builtins();
        if let Ok(content) = fs::read_to_string(path)
            && let Ok(user_table) = toml::from_str::<AliasTable>(&content)
        {
            for (k, v) in user_table.aliases {
                table.aliases.insert(k.to_lowercase(), v);
            }
        }
        table
    }

    pub fn save_alias(&mut self, key: &str, owner: &str, path: &Path) -> Result<()> {
        self.aliases.insert(key.to_lowercase(), owner.to_string());
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let content = toml::to_string_pretty(self)?;
        fs::write(path, content)?;
        Ok(())
    }
}

/// Résultat d'une résolution `~/Library` / `/Library`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibraryResolution {
    pub owner: String,
    pub confidence: Confidence,
    pub detail: String,
}

/// Résolveur des dossiers de données/caches utilisateur et système macOS.
#[derive(Debug, Clone)]
pub struct LibraryResolver {
    home: PathBuf,
    aliases: AliasTable,
    bundle_id_to_name: HashMap<String, String>,
    app_names: HashMap<String, String>,
    brew_names: HashMap<String, String>,
}

impl LibraryResolver {
    pub fn load(home: &Path, apps: &AppRegistry) -> Self {
        Self::load_with_alias_file(home, &default_alias_path(home), apps)
    }

    pub fn load_with_alias_file(home: &Path, alias_path: &Path, apps: &AppRegistry) -> Self {
        let aliases = AliasTable::load_with_file(alias_path);
        let mut bundle_id_to_name = HashMap::new();
        let mut app_names = HashMap::new();
        let mut brew_names = HashMap::new();

        for pkg in &apps.packages {
            if let Some(bid) = &pkg.bundle_id {
                bundle_id_to_name.insert(bid.to_lowercase(), pkg.name.clone());
            }
            if let Some(exec) = &pkg.executable {
                app_names.insert(exec.to_lowercase(), pkg.name.clone());
            }
            match pkg.kind {
                crate::apps::PackageKind::HomebrewFormula
                | crate::apps::PackageKind::HomebrewCask => {
                    brew_names.insert(pkg.name.to_lowercase(), pkg.name.clone());
                }
                _ => {
                    app_names.insert(pkg.name.to_lowercase(), pkg.name.clone());
                }
            }
        }

        Self {
            home: home.to_path_buf(),
            aliases,
            bundle_id_to_name,
            app_names,
            brew_names,
        }
    }

    /// Résout un chemin `~/Library/...`, `/Library/...` ou `~/.cache/...`.
    pub fn resolve_path(&self, path: &Path) -> Option<LibraryResolution> {
        let (candidate, origin) = self.extract_candidate(path)?;
        if candidate.is_empty() || candidate.starts_with('.') {
            return None;
        }
        let cleaned = strip_known_suffixes(&candidate);
        let key = cleaned.to_lowercase();

        // 1. Alias explicite utilisateur ou intégré.
        if let Some(owner) = self.aliases.aliases.get(&key) {
            return Some(LibraryResolution {
                owner: owner.clone(),
                confidence: Confidence::Medium,
                detail: format!("{origin} (alias)"),
            });
        }

        // 2. Correspondance directe par bundle identifier (ex: com.apple.Safari).
        if let Some(owner) = self.bundle_id_to_name.get(&key) {
            return Some(LibraryResolution {
                owner: owner.clone(),
                confidence: Confidence::Medium,
                detail: format!("{origin} (bundle ID)"),
            });
        }

        // 3. Group Container avec Team ID devant (ex: UBF8T346G9.com.microsoft.Office).
        if let Some((_, rest)) = cleaned.split_once('.')
            && is_team_id_prefix(cleaned.split('.').next().unwrap_or(""))
        {
            let rest_lower = rest.to_lowercase();
            if let Some(owner) = self
                .aliases
                .aliases
                .get(&rest_lower)
                .or_else(|| self.bundle_id_to_name.get(&rest_lower))
            {
                return Some(LibraryResolution {
                    owner: owner.clone(),
                    confidence: Confidence::Medium,
                    detail: format!("{origin} (Group Container)"),
                });
            }
            let guessed = guess_name_from_bundle_id(rest);
            return Some(LibraryResolution {
                owner: guessed,
                confidence: Confidence::Medium,
                detail: format!("{origin} (Group Container)"),
            });
        }

        // 4. Nom d'application .app ou exécutable.
        if let Some(owner) = self.app_names.get(&key) {
            return Some(LibraryResolution {
                owner: owner.clone(),
                confidence: Confidence::Medium,
                detail: format!("{origin} (application)"),
            });
        }

        // 5. Formule ou cask Homebrew.
        if let Some(owner) = self.brew_names.get(&key) {
            return Some(LibraryResolution {
                owner: owner.clone(),
                confidence: Confidence::Medium,
                detail: format!("{origin} (Homebrew)"),
            });
        }

        // 6. Heuristique reverse-DNS (ex: com.acme.MyTool -> MyTool).
        if is_reverse_dns(cleaned) {
            return Some(LibraryResolution {
                owner: guess_name_from_bundle_id(cleaned),
                confidence: Confidence::Medium,
                detail: format!("{origin} (reverse-DNS)"),
            });
        }

        Some(LibraryResolution {
            owner: cleaned.to_string(),
            confidence: Confidence::Medium,
            detail: origin.to_string(),
        })
    }

    fn extract_candidate(&self, path: &Path) -> Option<(String, &'static str)> {
        if let Ok(rel) = path.strip_prefix(&self.home) {
            let comps: Vec<String> = rel
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect();
            if comps.len() >= 3 && comps[0] == "Library" {
                let area = comps[1].as_str();
                if matches!(
                    area,
                    "Caches"
                        | "Application Support"
                        | "Containers"
                        | "Group Containers"
                        | "Preferences"
                        | "Saved Application State"
                        | "Logs"
                        | "WebKit"
                        | "HTTPStorages"
                        | "Application Scripts"
                ) {
                    return Some((comps[2].clone(), "~/Library"));
                }
            }
            if comps.len() >= 2 && comps[0] == ".cache" {
                return Some((comps[1].clone(), "~/.cache"));
            }
            if comps.len() >= 2 && comps[0] == ".config" {
                return Some((comps[1].clone(), "~/.config"));
            }
            if comps.len() >= 3 && comps[0] == ".local" && comps[1] == "share" {
                return Some((comps[2].clone(), "~/.local/share"));
            }
        }

        if let Ok(rel) = path.strip_prefix("/Library") {
            let comps: Vec<String> = rel
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect();
            if comps.len() >= 2
                && matches!(comps[0].as_str(), "Caches" | "Application Support" | "Logs")
            {
                return Some((comps[1].clone(), "/Library"));
            }
        }

        None
    }
}

fn strip_known_suffixes(name: &str) -> &str {
    name.strip_suffix(".savedState")
        .or_else(|| name.strip_suffix(".plist"))
        .unwrap_or(name)
}

fn is_team_id_prefix(part: &str) -> bool {
    part.len() == 10
        && part
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
}

fn is_reverse_dns(name: &str) -> bool {
    let mut parts = name.split('.');
    let Some(first) = parts.next() else {
        return false;
    };
    let rest_count = parts.count();
    rest_count >= 2 && matches!(first, "com" | "org" | "net" | "io" | "dev" | "app" | "co")
}

fn guess_name_from_bundle_id(bundle_id: &str) -> String {
    bundle_id
        .rsplit('.')
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(bundle_id)
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apps::{InstalledPackage, PackageKind};

    #[test]
    fn resolves_library_containers_group_containers_and_aliases() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        let alias_file = tmp.path().join("aliases.toml");
        fs::write(&alias_file, "[aliases]\n\"custom-cache\" = \"MonOutil\"\n").unwrap();

        let mut apps = AppRegistry::default();
        apps.packages.push(InstalledPackage {
            name: "MonApp".into(),
            version: "1.0".into(),
            bundle_id: Some("com.example.MonApp".into()),
            kind: PackageKind::AppBundle,
            installed_size: 0,
            installed_on_request: true,
            depends: Vec::new(),
            install_paths: Vec::new(),
            executable: Some("MonApp".into()),
        });
        apps.bundle_id_to_idx.insert("com.example.monapp".into(), 0);
        apps.name_to_idx.insert("monapp".into(), 0);

        let resolver = LibraryResolver::load_with_alias_file(&home, &alias_file, &apps);

        assert_eq!(
            resolver
                .resolve_path(&home.join("Library/Caches/com.apple.Safari/data"))
                .unwrap()
                .owner,
            "Safari"
        );
        assert_eq!(
            resolver
                .resolve_path(&home.join("Library/Containers/com.example.MonApp/Data"))
                .unwrap()
                .owner,
            "MonApp"
        );
        assert_eq!(
            resolver
                .resolve_path(&home.join("Library/Group Containers/UBF8T346G9.com.microsoft.teams"))
                .unwrap()
                .owner,
            "teams"
        );
        assert_eq!(
            resolver
                .resolve_path(&home.join("Library/Caches/custom-cache/blob"))
                .unwrap()
                .owner,
            "MonOutil"
        );
        assert_eq!(
            resolver
                .resolve_path(
                    &home.join("Library/Saved Application State/com.vendor.SuperApp.savedState")
                )
                .unwrap()
                .owner,
            "SuperApp"
        );
        assert_eq!(
            resolver
                .resolve_path(&home.join(".cache/uv/archive"))
                .unwrap()
                .owner,
            "uv"
        );
    }
}
