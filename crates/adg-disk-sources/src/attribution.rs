//! Moteur d'attribution par programme en 4 couches (macOS).

use std::collections::HashMap;
use std::path::PathBuf;

use adg_disk_core::{Confidence, FileKind, NodeId, ScanTree};
use serde::{Deserialize, Serialize};

use crate::apps::AppRegistry;
use crate::detectors::SourceFinding;
use crate::library::LibraryResolver;
use crate::markers::detect_project_marker;

/// Couche d'attribution ayant reconnu un chemin.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum OwnerLayer {
    AppOrPackage,
    KnownSource,
    ProjectMarker,
    LibraryPath,
    Orphan,
}

impl OwnerLayer {
    pub fn label_fr(self) -> &'static str {
        match self {
            Self::AppOrPackage => "1. App / Homebrew",
            Self::KnownSource => "2. Source connue",
            Self::ProjectMarker => "3. Marqueur projet",
            Self::LibraryPath => "4. Bibliothèque macOS",
            Self::Orphan => "Orphelin",
        }
    }
}

/// Agrégat d'espace disque rattaché à un programme / propriétaire.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProgramUsage {
    pub owner_id: u32,
    pub name: String,
    pub layer: OwnerLayer,
    pub confidence: Confidence,
    pub allocated_bytes: u64,
    pub apparent_bytes: u64,
    pub entry_count: u64,
    pub top_paths: Vec<(String, u64)>,
}

/// Rapport complet d'attribution sur un `ScanTree`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AttributionReport {
    pub programs: Vec<ProgramUsage>,
    pub orphan_bytes: u64,
    pub orphan_apparent_bytes: u64,
    pub total_allocated_bytes: u64,
    pub owner_names: Vec<String>,
    pub owner_layers: Vec<OwnerLayer>,
}

impl AttributionReport {
    pub fn owner_name(&self, owner_id: u32) -> &str {
        if owner_id == u32::MAX {
            "Orphelin"
        } else {
            self.owner_names
                .get(owner_id as usize)
                .map(String::as_str)
                .unwrap_or("Orphelin")
        }
    }
}

struct OwnerRegistry {
    key_to_id: HashMap<(String, OwnerLayer), u32>,
    names: Vec<String>,
    layers: Vec<OwnerLayer>,
    confidences: Vec<Confidence>,
}

impl OwnerRegistry {
    fn new() -> Self {
        Self {
            key_to_id: HashMap::new(),
            names: Vec::new(),
            layers: Vec::new(),
            confidences: Vec::new(),
        }
    }

    fn intern(&mut self, name: String, layer: OwnerLayer, conf: Confidence) -> u32 {
        let key = (name.clone(), layer);
        if let Some(&id) = self.key_to_id.get(&key) {
            return id;
        }
        let id = self.names.len() as u32;
        self.key_to_id.insert(key, id);
        self.names.push(name);
        self.layers.push(layer);
        self.confidences.push(conf);
        id
    }
}

/// Attribue chaque nœud de `tree` selon les 4 couches macOS :
/// 1. Bundle `.app`, formule/cask Homebrew ou reçu Apple
/// 2. Source connue (détecteurs macOS)
/// 3. Marqueur de projet (`Cargo.toml`, `Package.swift`, `.xcodeproj`, `package.json`…)
/// 4. Chemin `~/Library`, `/Library` ou `~/.cache`
pub fn attribute_tree(
    tree: &mut ScanTree,
    apps: &AppRegistry,
    findings: &[SourceFinding],
    library: &LibraryResolver,
) -> AttributionReport {
    if tree.nodes.is_empty() {
        return AttributionReport::default();
    }

    let mut source_paths: HashMap<PathBuf, String> = HashMap::new();
    for f in findings {
        for p in &f.paths {
            source_paths.insert(p.clone(), f.program.clone());
        }
    }

    let mut registry = OwnerRegistry::new();
    let n = tree.nodes.len();
    let mut dir_paths: HashMap<u32, PathBuf> = HashMap::new();
    let mut scratch_path = PathBuf::new();
    let mut node_layers: Vec<OwnerLayer> = vec![OwnerLayer::Orphan; n];

    for idx in 0..n {
        let id = NodeId(idx as u32);
        let node = tree.nodes[idx];
        let is_dir = node.kind == FileKind::Directory;
        let path: &PathBuf = if idx == 0 {
            dir_paths.insert(0, tree.root_path.clone());
            dir_paths.get(&0).expect("racine insérée")
        } else {
            let parent_path = dir_paths
                .get(&node.parent)
                .expect("répertoire parent déjà indexé");
            scratch_path.clear();
            scratch_path.push(parent_path);
            scratch_path.push(tree.node_name_os(id));
            if is_dir {
                dir_paths.insert(idx as u32, scratch_path.clone());
            }
            &scratch_path
        };

        let (inherited_owner, inherited_layer, inherited_conf) = if idx == 0 {
            (u32::MAX, OwnerLayer::Orphan, Confidence::None)
        } else {
            let p_idx = node.parent as usize;
            (
                tree.nodes[p_idx].owner_id,
                node_layers[p_idx],
                tree.nodes[p_idx].confidence,
            )
        };

        let mut direct: Option<(String, OwnerLayer, Confidence, bool)> = None;

        // Couche 1 : bundle `.app`, Homebrew Cellar/Caskroom ou reçu Apple.
        if let Some(pkg) = apps.owner_of(path) {
            direct = Some((
                pkg.name.clone(),
                OwnerLayer::AppOrPackage,
                Confidence::Certain,
                false,
            ));
        }

        // Couche 2 : source connue exacte.
        if direct.is_none()
            && let Some(prog) = source_paths.get(path)
        {
            direct = Some((
                prog.clone(),
                OwnerLayer::KnownSource,
                Confidence::Certain,
                true,
            ));
        }

        // Couche 3 : marqueur de projet sur un répertoire.
        if direct.is_none()
            && is_dir
            && let Some(marker) = detect_project_marker(path)
        {
            direct = Some((
                marker.owner_label,
                OwnerLayer::ProjectMarker,
                Confidence::Strong,
                marker.is_artifact_dir,
            ));
        }

        // Couche 4 : chemin ~/Library, /Library ou ~/.cache.
        if direct.is_none()
            && inherited_layer == OwnerLayer::Orphan
            && let Some(res) = library.resolve_path(path)
        {
            direct = Some((res.owner, OwnerLayer::LibraryPath, res.confidence, false));
        }

        let (chosen_owner, chosen_layer, chosen_conf) = match direct {
            Some((name, layer, conf, force_override))
                if force_override || conf >= inherited_conf || inherited_owner == u32::MAX =>
            {
                let oid = registry.intern(name, layer, conf);
                (oid, layer, conf)
            }
            _ => (inherited_owner, inherited_layer, inherited_conf),
        };

        tree.nodes[idx].owner_id = chosen_owner;
        tree.nodes[idx].confidence = chosen_conf;
        node_layers[idx] = chosen_layer;
    }

    let owner_count = registry.names.len();
    let mut alloc_by_owner = vec![0u64; owner_count];
    let mut app_by_owner = vec![0u64; owner_count];
    let mut count_by_owner = vec![0u64; owner_count];
    let mut paths_by_owner: Vec<Vec<(String, u64)>> = vec![Vec::new(); owner_count];
    let mut orphan_bytes = 0u64;
    let mut orphan_apparent_bytes = 0u64;

    for (idx, &node) in tree.nodes.iter().enumerate() {
        let id = NodeId(idx as u32);
        let (child_alloc, child_app) = if node.kind == FileKind::Directory {
            tree.children(id).fold((0u64, 0u64), |(a, p), cid| {
                let c = &tree.nodes[cid.0 as usize];
                (
                    a.saturating_add(c.allocated_bytes),
                    p.saturating_add(c.apparent_bytes),
                )
            })
        } else {
            (0, 0)
        };
        let own_alloc = node.allocated_bytes.saturating_sub(child_alloc);
        let own_app = node.apparent_bytes.saturating_sub(child_app);

        if node.owner_id == u32::MAX {
            orphan_bytes = orphan_bytes.saturating_add(own_alloc);
            orphan_apparent_bytes = orphan_apparent_bytes.saturating_add(own_app);
        } else {
            let oid = node.owner_id as usize;
            alloc_by_owner[oid] = alloc_by_owner[oid].saturating_add(own_alloc);
            app_by_owner[oid] = app_by_owner[oid].saturating_add(own_app);
            count_by_owner[oid] += 1;
            if own_alloc > 0 && paths_by_owner[oid].len() < 32 {
                paths_by_owner[oid]
                    .push((tree.node_path(id).to_string_lossy().into_owned(), own_alloc));
            }
        }
    }

    let mut programs: Vec<ProgramUsage> = (0..owner_count)
        .filter(|&oid| alloc_by_owner[oid] > 0 || app_by_owner[oid] > 0)
        .map(|oid| {
            let mut top_paths = std::mem::take(&mut paths_by_owner[oid]);
            top_paths.sort_unstable_by_key(|(_, s)| std::cmp::Reverse(*s));
            top_paths.truncate(5);
            ProgramUsage {
                owner_id: oid as u32,
                name: registry.names[oid].clone(),
                layer: registry.layers[oid],
                confidence: registry.confidences[oid],
                allocated_bytes: alloc_by_owner[oid],
                apparent_bytes: app_by_owner[oid],
                entry_count: count_by_owner[oid],
                top_paths,
            }
        })
        .collect();
    programs.sort_unstable_by_key(|p| std::cmp::Reverse(p.allocated_bytes));

    let total_allocated_bytes = tree
        .get(NodeId::ROOT)
        .map(|n| n.allocated_bytes)
        .unwrap_or(0);

    AttributionReport {
        programs,
        orphan_bytes,
        orphan_apparent_bytes,
        total_allocated_bytes,
        owner_names: registry.names,
        owner_layers: registry.layers,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apps::{InstalledPackage, PackageKind};
    use crate::detectors::SourceCategory;

    #[test]
    fn attributes_across_four_layers_without_double_counting() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        let app_file = home.join("Applications/Demo.app/Contents/MacOS/Demo");
        let cache_dir = home.join("Library/Caches/com.apple.Safari");
        let proj_dir = home.join("Developer/myproj");
        let unknown_dir = home.join("Divers");
        std::fs::create_dir_all(app_file.parent().unwrap()).unwrap();
        std::fs::create_dir_all(&cache_dir).unwrap();
        std::fs::create_dir_all(&proj_dir).unwrap();
        std::fs::create_dir_all(&unknown_dir).unwrap();
        std::fs::write(proj_dir.join("Package.swift"), "// swift").unwrap();

        let mut tree = ScanTree::new(home.clone());
        let root = tree.add_root(0, 0, 1);

        let apps_n = tree.add_child(root, b"Applications", FileKind::Directory, 0, 0, 1);
        let demo_n = tree.add_child(apps_n, b"Demo.app", FileKind::Directory, 0, 0, 1);
        tree.add_child(demo_n, b"bin", FileKind::File, 4096, 4096, 1);

        let lib_n = tree.add_child(root, b"Library", FileKind::Directory, 0, 0, 1);
        let caches_n = tree.add_child(lib_n, b"Caches", FileKind::Directory, 0, 0, 1);
        let safari_n = tree.add_child(caches_n, b"com.apple.Safari", FileKind::Directory, 0, 0, 1);
        tree.add_child(safari_n, b"cache.db", FileKind::File, 8192, 8192, 1);

        let dev_n = tree.add_child(root, b"Developer", FileKind::Directory, 0, 0, 1);
        let proj_n = tree.add_child(dev_n, b"myproj", FileKind::Directory, 0, 0, 1);
        tree.add_child(proj_n, b"Package.swift", FileKind::File, 2048, 2048, 1);

        let div_n = tree.add_child(root, b"Divers", FileKind::Directory, 0, 0, 1);
        tree.add_child(div_n, b"notes.txt", FileKind::File, 1024, 1024, 1);
        tree.aggregate_bottom_up();

        let mut apps = AppRegistry::default();
        let demo_rel = home
            .join("Applications/Demo.app")
            .to_string_lossy()
            .trim_start_matches('/')
            .to_string();
        apps.packages.push(InstalledPackage {
            name: "Demo".into(),
            version: "1.0".into(),
            bundle_id: Some("com.example.Demo".into()),
            kind: PackageKind::AppBundle,
            installed_size: 0,
            installed_on_request: true,
            depends: Vec::new(),
            install_paths: vec![demo_rel.clone()],
            executable: Some("Demo".into()),
        });
        apps.path_prefix_to_pkg.insert(demo_rel, 0);

        let findings = vec![SourceFinding {
            id: "test_source".into(),
            name: "Cache Test".into(),
            program: "SafariSource".into(),
            category: SourceCategory::Browser,
            allocated_bytes: 8192,
            apparent_bytes: 8192,
            paths: vec![cache_dir],
            items: Vec::new(),
            recommended_action: None,
            action_id: None,
            confidence: Confidence::Certain,
            requires_root: false,
            notes: None,
        }];

        let library = LibraryResolver::load(&home, &apps);
        let report = attribute_tree(&mut tree, &apps, &findings, &library);

        let sum_programs: u64 = report.programs.iter().map(|p| p.allocated_bytes).sum();
        assert_eq!(
            sum_programs + report.orphan_bytes,
            report.total_allocated_bytes
        );
        assert_eq!(report.total_allocated_bytes, 4096 + 8192 + 2048 + 1024);
        assert_eq!(report.orphan_bytes, 1024);
        assert!(
            report
                .programs
                .iter()
                .any(|p| p.name == "Demo" && p.layer == OwnerLayer::AppOrPackage)
        );
        assert!(
            report
                .programs
                .iter()
                .any(|p| p.name == "SafariSource" && p.layer == OwnerLayer::KnownSource)
        );
        assert!(
            report
                .programs
                .iter()
                .any(|p| p.name == "projet swift: myproj" && p.layer == OwnerLayer::ProjectMarker)
        );
    }
}
