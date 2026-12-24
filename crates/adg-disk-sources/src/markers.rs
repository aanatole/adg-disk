//! Détection des marqueurs de projet (Couche 3 : confiance Forte).

use std::fs;
use std::path::Path;

use adg_disk_core::Confidence;

/// Résultat d'identification par marqueur de projet sur un répertoire.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectMarker {
    pub tool: String,
    pub project_name: String,
    pub owner_label: String,
    pub confidence: Confidence,
    pub is_artifact_dir: bool,
}

/// Inspecte un répertoire `dir` (et son parent pour `target/` / `node_modules/` / `.venv/`)
/// pour déterminer s'il appartient à un outil de développement et un projet précis.
pub fn detect_project_marker(dir: &Path) -> Option<ProjectMarker> {
    if [
        "/System",
        "/usr",
        "/bin",
        "/sbin",
        "/private/var/db",
        "/Library/Apple",
    ]
    .iter()
    .any(|prefix| dir.starts_with(prefix))
    {
        return None;
    }
    let dir_name = dir.file_name()?.to_string_lossy();

    // 1. Dossiers d'artefacts typiques rattachés au projet parent.
    if dir_name == "target"
        && let Some(parent) = dir.parent()
    {
        if parent.join("Cargo.toml").is_file() {
            let proj = parse_cargo_package_name(&parent.join("Cargo.toml")).unwrap_or_else(|| {
                parent
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "inconnu".to_string())
            });
            return Some(ProjectMarker {
                tool: "cargo".to_string(),
                project_name: proj.clone(),
                owner_label: format!("cargo ({proj})"),
                confidence: Confidence::Strong,
                is_artifact_dir: true,
            });
        }
        if dir.join("CACHEDIR.TAG").is_file() {
            let proj = parent
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "cache".to_string());
            return Some(ProjectMarker {
                tool: "cargo".to_string(),
                project_name: proj.clone(),
                owner_label: format!("cargo ({proj})"),
                confidence: Confidence::Strong,
                is_artifact_dir: true,
            });
        }
    }

    if dir_name == "node_modules"
        && let Some(parent) = dir.parent()
        && parent.join("package.json").is_file()
    {
        let proj = parse_package_json_name(&parent.join("package.json")).unwrap_or_else(|| {
            parent
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "js".to_string())
        });
        return Some(ProjectMarker {
            tool: "npm".to_string(),
            project_name: proj.clone(),
            owner_label: format!("npm ({proj})"),
            confidence: Confidence::Strong,
            is_artifact_dir: true,
        });
    }

    if (dir_name == ".venv" || dir_name == "venv")
        && let Some(parent) = dir.parent()
        && (parent.join("pyproject.toml").is_file() || parent.join("requirements.txt").is_file())
    {
        let proj = parent
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "python".to_string());
        return Some(ProjectMarker {
            tool: "python".to_string(),
            project_name: proj.clone(),
            owner_label: format!("python ({proj})"),
            confidence: Confidence::Strong,
            is_artifact_dir: true,
        });
    }

    if dir_name == ".build"
        && let Some(parent) = dir.parent()
        && parent.join("Package.swift").is_file()
    {
        let proj = parent
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "swift".to_string());
        return Some(ProjectMarker {
            tool: "swift".to_string(),
            project_name: proj.clone(),
            owner_label: format!("swift ({proj})"),
            confidence: Confidence::Strong,
            is_artifact_dir: true,
        });
    }

    if dir_name == "Pods"
        && let Some(parent) = dir.parent()
        && parent.join("Podfile").is_file()
    {
        let proj = parent
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "pods".to_string());
        return Some(ProjectMarker {
            tool: "cocoapods".to_string(),
            project_name: proj.clone(),
            owner_label: format!("cocoapods ({proj})"),
            confidence: Confidence::Strong,
            is_artifact_dir: true,
        });
    }

    if dir.join("Package.swift").is_file() {
        let proj = dir_name.to_string();
        return Some(ProjectMarker {
            tool: "swift".to_string(),
            project_name: proj.clone(),
            owner_label: format!("projet swift: {proj}"),
            confidence: Confidence::Strong,
            is_artifact_dir: false,
        });
    }

    if dir_name.ends_with(".xcodeproj") || dir_name.ends_with(".xcworkspace") {
        let proj = dir_name
            .strip_suffix(".xcodeproj")
            .or_else(|| dir_name.strip_suffix(".xcworkspace"))
            .unwrap_or(&dir_name)
            .to_string();
        return Some(ProjectMarker {
            tool: "xcode".to_string(),
            project_name: proj.clone(),
            owner_label: format!("xcode ({proj})"),
            confidence: Confidence::Strong,
            is_artifact_dir: false,
        });
    }

    // 2. Racine de projet ou répertoire portant CACHEDIR.TAG.
    if dir.join("CACHEDIR.TAG").is_file() {
        return Some(ProjectMarker {
            tool: "cache".to_string(),
            project_name: dir_name.to_string(),
            owner_label: format!("cache ({dir_name})"),
            confidence: Confidence::Strong,
            is_artifact_dir: true,
        });
    }

    if dir.join("Cargo.toml").is_file() {
        let proj = parse_cargo_package_name(&dir.join("Cargo.toml"))
            .unwrap_or_else(|| dir_name.to_string());
        return Some(ProjectMarker {
            tool: "cargo".to_string(),
            project_name: proj.clone(),
            owner_label: format!("projet cargo: {proj}"),
            confidence: Confidence::Strong,
            is_artifact_dir: false,
        });
    }

    if dir.join("package.json").is_file() {
        let proj = parse_package_json_name(&dir.join("package.json"))
            .unwrap_or_else(|| dir_name.to_string());
        return Some(ProjectMarker {
            tool: "node".to_string(),
            project_name: proj.clone(),
            owner_label: format!("projet node: {proj}"),
            confidence: Confidence::Strong,
            is_artifact_dir: false,
        });
    }

    if dir.join("project.godot").is_file() {
        return Some(ProjectMarker {
            tool: "godot".to_string(),
            project_name: dir_name.to_string(),
            owner_label: format!("projet godot: {dir_name}"),
            confidence: Confidence::Strong,
            is_artifact_dir: false,
        });
    }

    if dir.join("go.mod").is_file() {
        return Some(ProjectMarker {
            tool: "go".to_string(),
            project_name: dir_name.to_string(),
            owner_label: format!("projet go: {dir_name}"),
            confidence: Confidence::Strong,
            is_artifact_dir: false,
        });
    }

    if dir.join("pyproject.toml").is_file() {
        return Some(ProjectMarker {
            tool: "python".to_string(),
            project_name: dir_name.to_string(),
            owner_label: format!("projet python: {dir_name}"),
            confidence: Confidence::Strong,
            is_artifact_dir: false,
        });
    }

    if dir.join("CMakeLists.txt").is_file() {
        return Some(ProjectMarker {
            tool: "cmake".to_string(),
            project_name: dir_name.to_string(),
            owner_label: format!("projet cmake: {dir_name}"),
            confidence: Confidence::Strong,
            is_artifact_dir: false,
        });
    }

    if dir.join(".git").is_dir() {
        return Some(ProjectMarker {
            tool: "git".to_string(),
            project_name: dir_name.to_string(),
            owner_label: format!("dépôt git: {dir_name}"),
            confidence: Confidence::Strong,
            is_artifact_dir: false,
        });
    }

    None
}

/// Extrait le nom de paquet d'un `Cargo.toml` (ou le nom du workspace parent si absent).
pub fn parse_cargo_package_name(path: &Path) -> Option<String> {
    let content = fs::read_to_string(path).ok()?;
    let val: toml::Value = toml::from_str(&content).ok()?;
    val.get("package")
        .and_then(|p| p.get("name"))
        .and_then(|n| n.as_str())
        .map(ToOwned::to_owned)
}

/// Extrait le champ `"name"` d'un `package.json`.
pub fn parse_package_json_name(path: &Path) -> Option<String> {
    let content = fs::read_to_string(path).ok()?;
    let val: serde_json::Value = serde_json::from_str(&content).ok()?;
    val.get("name")
        .and_then(|n| n.as_str())
        .map(ToOwned::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_cargo_target_and_node_modules() {
        let tmp = tempfile::tempdir().unwrap();
        let rust_proj = tmp.path().join("braise");
        let rust_target = rust_proj.join("target");
        fs::create_dir_all(&rust_target).unwrap();
        fs::write(
            rust_proj.join("Cargo.toml"),
            "[package]\nname = \"braise-engine\"\nversion = \"0.1.0\"\n",
        )
        .unwrap();

        let marker = detect_project_marker(&rust_target).unwrap();
        assert_eq!(marker.tool, "cargo");
        assert_eq!(marker.project_name, "braise-engine");
        assert!(marker.is_artifact_dir);

        let js_proj = tmp.path().join("webapp");
        let nm = js_proj.join("node_modules");
        fs::create_dir_all(&nm).unwrap();
        fs::write(js_proj.join("package.json"), r#"{"name":"my-app"}"#).unwrap();

        let js_marker = detect_project_marker(&nm).unwrap();
        assert_eq!(js_marker.tool, "npm");
        assert_eq!(js_marker.project_name, "my-app");

        assert!(detect_project_marker(Path::new("/usr/lib/go/src")).is_none());
    }
}
