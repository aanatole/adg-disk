//! Catalogue des détecteurs de sources macOS (Couche 2 : confiance Certaine).

pub mod apps;
pub mod dev;
pub mod macos;
pub mod system;

use std::collections::HashSet;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use adg_disk_core::{Confidence, NodeId, ScanTree};
use serde::{Deserialize, Serialize};

use crate::apps::AppRegistry;
use crate::command::{CommandError, CommandOutput, CommandRunner};

/// Catégorie d'une source détectée.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SourceCategory {
    Dev,
    PackageManager,
    System,
    Container,
    Virtualization,
    Browser,
    Desktop,
}

impl SourceCategory {
    pub fn label_fr(self) -> &'static str {
        match self {
            Self::Dev => "Développement",
            Self::PackageManager => "Homebrew & Paquets",
            Self::System => "Système macOS",
            Self::Container => "Conteneurs",
            Self::Virtualization => "Virtualisation",
            Self::Browser => "Navigateurs",
            Self::Desktop => "Bureau & Apple",
        }
    }
}

/// Sous-élément détaillé d'une source (ex: un projet cargo, une archive Xcode, un crash log).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SourceDetailItem {
    pub label: String,
    pub path: Option<PathBuf>,
    pub allocated_bytes: u64,
    pub apparent_bytes: u64,
}

/// Résultat produit par un détecteur de source.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SourceFinding {
    pub id: String,
    pub name: String,
    pub program: String,
    pub category: SourceCategory,
    pub allocated_bytes: u64,
    pub apparent_bytes: u64,
    pub paths: Vec<PathBuf>,
    pub items: Vec<SourceDetailItem>,
    pub recommended_action: Option<String>,
    pub action_id: Option<String>,
    pub confidence: Confidence,
    pub requires_root: bool,
    pub notes: Option<String>,
}

/// Contexte d'exécution partagé entre les détecteurs.
pub struct DetectorContext<'a> {
    pub root: PathBuf,
    pub home: PathBuf,
    pub apps: &'a AppRegistry,
    pub tree: Option<&'a ScanTree>,
    pub runner: &'a dyn CommandRunner,
    pub include_open_deleted: bool,
}

impl<'a> DetectorContext<'a> {
    /// Construit un contexte système par défaut.
    pub fn system(
        root: PathBuf,
        apps: &'a AppRegistry,
        tree: Option<&'a ScanTree>,
        runner: &'a dyn CommandRunner,
    ) -> Self {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/var/root"));
        Self {
            root,
            home,
            apps,
            tree,
            runner,
            include_open_deleted: true,
        }
    }

    /// Exécute une commande de mesure. L'erreur, lisible, est destinée aux notes de la source ;
    /// elle est absente si l'outil n'est simplement pas installé.
    pub fn query(&self, program: &str, args: &[&str]) -> Result<CommandOutput, Option<String>> {
        match self.runner.run(program, args) {
            Ok(out) if out.success() => Ok(out),
            Ok(out) => Err(Some(format!(
                "{program} a échoué (code {})",
                out.status_code
            ))),
            Err(CommandError::NotFound) => Err(None),
            Err(err) => Err(Some(format!("{program} : {err}"))),
        }
    }

    /// Résout un chemin système relatif à `root` (utile pour les tests).
    pub fn sys_path(&self, abs_unix_path: &str) -> PathBuf {
        if self.root == Path::new("/") {
            PathBuf::from(abs_unix_path)
        } else {
            self.root.join(abs_unix_path.trim_start_matches('/'))
        }
    }

    /// Mesure l'espace alloué/apparent d'un chemin depuis l'arbre scanné ou le FS.
    pub fn measure_path(&self, path: &Path) -> (u64, u64, bool) {
        if let Some(tree) = self.tree
            && let Some(id) = tree.find_path(path)
            && let Some(node) = tree.get(id)
        {
            return (node.allocated_bytes, node.apparent_bytes, false);
        }
        measure_dir_fs(path)
    }

    /// Trouve tous les répertoires dans l'arbre scanné satisfaisant `pred`.
    pub fn find_dirs_matching(&self, pred: impl Fn(&Path) -> bool) -> Vec<PathBuf> {
        let Some(tree) = self.tree else {
            return Vec::new();
        };
        let mut results = Vec::new();
        for (idx, node) in tree.nodes.iter().enumerate() {
            if node.kind == adg_disk_core::FileKind::Directory {
                let p = tree.node_path(NodeId(idx as u32));
                if pred(&p) {
                    results.push(p);
                }
            }
        }
        results
    }
}

/// Mesure récursive tolérante aux permissions (sans traverser les liens symboliques ni dupliquer les liens durs).
pub fn measure_dir_fs(path: &Path) -> (u64, u64, bool) {
    let mut alloc = 0u64;
    let mut app = 0u64;
    let mut denied = false;
    let mut seen: HashSet<(u64, u64)> = HashSet::new();
    measure_recursive(path, &mut alloc, &mut app, &mut denied, &mut seen);
    (alloc, app, denied)
}

fn measure_recursive(
    path: &Path,
    alloc: &mut u64,
    app: &mut u64,
    denied: &mut bool,
    seen: &mut HashSet<(u64, u64)>,
) {
    let meta = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(err) => {
            if err.kind() == std::io::ErrorKind::PermissionDenied {
                *denied = true;
            }
            return;
        }
    };
    if meta.is_symlink() {
        *alloc = alloc.saturating_add(meta.blocks().saturating_mul(512));
        *app = app.saturating_add(meta.len());
        return;
    }
    if meta.is_file() {
        if meta.nlink() > 1 && !seen.insert((meta.dev(), meta.ino())) {
            return;
        }
        *alloc = alloc.saturating_add(meta.blocks().saturating_mul(512));
        *app = app.saturating_add(meta.len());
        return;
    }
    *alloc = alloc.saturating_add(meta.blocks().saturating_mul(512));
    *app = app.saturating_add(meta.len());
    if meta.is_dir() {
        let entries = match fs::read_dir(path) {
            Ok(e) => e,
            Err(err) => {
                if err.kind() == std::io::ErrorKind::PermissionDenied {
                    *denied = true;
                }
                return;
            }
        };
        for entry in entries.flatten() {
            measure_recursive(&entry.path(), alloc, app, denied, seen);
        }
    }
}

/// Interface commune des détecteurs de sources macOS.
pub trait SourceDetector: Send + Sync {
    fn id(&self) -> &'static str;
    fn detect(&self, ctx: &DetectorContext<'_>) -> Option<SourceFinding>;
}

/// Exécute tous les détecteurs macOS et trie par espace alloué décroissant.
pub fn run_all_detectors(ctx: &DetectorContext<'_>) -> Vec<SourceFinding> {
    let detectors: Vec<Box<dyn SourceDetector>> = vec![
        Box::new(macos::XcodeDetector),
        Box::new(macos::HomebrewCacheDetector),
        Box::new(macos::HomebrewAutoremoveDetector),
        Box::new(macos::IosBackupsDetector),
        Box::new(dev::CargoTargetsDetector),
        Box::new(dev::CargoRustupCacheDetector),
        Box::new(dev::OtherDevCachesDetector),
        Box::new(system::MacosLogsDetector),
        Box::new(system::CrashReportsDetector),
        Box::new(system::TimeMachineSnapshotsDetector),
        Box::new(system::OpenDeletedDetector),
        Box::new(apps::BrowsersDetector),
        Box::new(apps::DockerDetector),
        Box::new(apps::PodmanDetector),
        Box::new(apps::VmImagesDetector),
        Box::new(apps::AppleAppCachesDetector),
        Box::new(apps::TrashDetector),
    ];

    let mut findings: Vec<SourceFinding> = detectors
        .into_iter()
        .filter_map(|d| d.detect(ctx))
        .collect();
    findings.sort_unstable_by_key(|f| std::cmp::Reverse(f.allocated_bytes));
    findings
}
