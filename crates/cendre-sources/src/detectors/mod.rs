//! Catalogue des détecteurs de sources Arch Linux (Couche 2 : confiance Certaine).

pub mod apps;
pub mod arch;
pub mod dev;
pub mod system;

use std::collections::HashSet;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use cendre_core::{Confidence, NodeId, ScanTree};
use serde::{Deserialize, Serialize};

use crate::pacman::PacmanDb;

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
            Self::PackageManager => "Paquets & AUR",
            Self::System => "Système",
            Self::Container => "Conteneurs",
            Self::Virtualization => "Virtualisation",
            Self::Browser => "Navigateurs",
            Self::Desktop => "Bureau",
        }
    }
}

/// Sous-élément détaillé d'une source (ex: un projet cargo, une image Docker, un binaire fautif).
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

/// Sortie d'une commande externe (abstraite pour les tests unitaires).
#[derive(Debug, Clone, Default)]
pub struct CommandOutput {
    pub status_code: i32,
    pub stdout: String,
    pub stderr: String,
}

impl CommandOutput {
    pub fn success(&self) -> bool {
        self.status_code == 0
    }
}

/// Exécuteur de commandes externes injectable pour les tests.
pub trait CommandRunner: Send + Sync {
    fn run(&self, program: &str, args: &[&str]) -> Option<CommandOutput>;
}

/// Implémentation système réelle via `std::process::Command` avec délai maximal de 5 s.
#[derive(Debug, Default)]
pub struct SystemCommandRunner;

impl CommandRunner for SystemCommandRunner {
    fn run(&self, program: &str, args: &[&str]) -> Option<CommandOutput> {
        use std::io::Read;
        use std::process::Stdio;
        use std::time::{Duration, Instant};

        let mut child = Command::new(program)
            .args(args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .ok()?;

        let deadline = Instant::now() + Duration::from_secs(5);
        let status = loop {
            match child.try_wait().ok()? {
                Some(s) => break s,
                None if Instant::now() >= deadline => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
                None => std::thread::sleep(Duration::from_millis(25)),
            }
        };

        let mut stdout = String::new();
        let mut stderr = String::new();
        if let Some(mut out) = child.stdout.take() {
            let _ = out.read_to_string(&mut stdout);
        }
        if let Some(mut err) = child.stderr.take() {
            let _ = err.read_to_string(&mut stderr);
        }

        Some(CommandOutput {
            status_code: status.code().unwrap_or(-1),
            stdout,
            stderr,
        })
    }
}

/// Contexte d'exécution partagé entre les détecteurs.
pub struct DetectorContext<'a> {
    pub root: PathBuf,
    pub home: PathBuf,
    pub pacman: &'a PacmanDb,
    pub tree: Option<&'a ScanTree>,
    pub runner: &'a dyn CommandRunner,
    pub include_open_deleted: bool,
}

impl<'a> DetectorContext<'a> {
    /// Construit un contexte système par défaut.
    pub fn system(
        root: PathBuf,
        pacman: &'a PacmanDb,
        tree: Option<&'a ScanTree>,
        runner: &'a dyn CommandRunner,
    ) -> Self {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/root"));
        Self {
            root,
            home,
            pacman,
            tree,
            runner,
            include_open_deleted: true,
        }
    }

    /// Résout un chemin système relatif à `root` (utile pour les tests en chroot temporaire).
    pub fn sys_path(&self, abs_unix_path: &str) -> PathBuf {
        if self.root == Path::new("/") {
            PathBuf::from(abs_unix_path)
        } else {
            self.root.join(abs_unix_path.trim_start_matches('/'))
        }
    }

    /// Mesure `(allocated, apparent)` d'un chemin en utilisant l'arbre scanné si disponible,
    /// sinon par parcours direct (avec déduplication des liens durs).
    pub fn measure_path(&self, path: &Path) -> (u64, u64, bool) {
        if let Some(tree) = self.tree
            && let Some(id) = tree.find_path(path)
            && let Some(node) = tree.get(id)
        {
            return (node.allocated_bytes, node.apparent_bytes, false);
        }
        measure_dir_fs(path)
    }

    /// Parcourt les répertoires dans l'arbre scanné s'il est disponible.
    pub fn find_dirs_matching<F>(&self, mut pred: F) -> Vec<PathBuf>
    where
        F: FnMut(&Path) -> bool,
    {
        if let Some(tree) = self.tree {
            let mut out = Vec::new();
            for idx in 0..tree.nodes.len() {
                let id = NodeId(idx as u32);
                if tree.nodes[idx].kind == cendre_core::FileKind::Directory {
                    let p = tree.node_path(id);
                    if pred(&p) {
                        out.push(p);
                    }
                }
            }
            return out;
        }
        Vec::new()
    }
}

/// Trait implémenté par chacun des détecteurs de sources Arch.
pub trait SourceDetector: Send + Sync {
    fn id(&self) -> &'static str;
    fn detect(&self, ctx: &DetectorContext<'_>) -> Option<SourceFinding>;
}

/// Retourne la liste complète des détecteurs enregistrés.
pub fn all_detectors() -> Vec<Box<dyn SourceDetector>> {
    vec![
        Box::new(dev::CargoTargetsDetector),
        Box::new(dev::CargoRustupCacheDetector),
        Box::new(arch::PacmanCacheDetector),
        Box::new(arch::AurBuildsDetector),
        Box::new(arch::PacmanOrphansDetector),
        Box::new(system::SystemdJournalDetector),
        Box::new(system::SystemdCoredumpDetector),
        Box::new(apps::BrowsersDetector),
        Box::new(apps::FlatpakDetector),
        Box::new(apps::DockerDetector),
        Box::new(apps::PodmanDetector),
        Box::new(system::BtrfsSnapshotsDetector),
        Box::new(apps::VirtualMachinesDetector),
        Box::new(apps::TrashDetector),
        Box::new(dev::OtherDevCachesDetector),
        Box::new(system::OpenDeletedDetector),
    ]
}

/// Exécute tous les détecteurs et trie les résultats par taille allouée décroissante.
pub fn run_all_detectors(ctx: &DetectorContext<'_>) -> Vec<SourceFinding> {
    let mut findings: Vec<SourceFinding> = all_detectors()
        .into_iter()
        .filter_map(|d| d.detect(ctx))
        .collect();
    findings.sort_unstable_by_key(|f| std::cmp::Reverse(f.allocated_bytes));
    findings
}

/// Mesure récursive d'un chemin sur disque avec déduplication des liens durs.
/// Retourne `(allocated_bytes, apparent_bytes, permission_denied_encountered)`.
pub fn measure_dir_fs(root: &Path) -> (u64, u64, bool) {
    let Ok(root_meta) = fs::symlink_metadata(root) else {
        let denied = matches!(
            fs::symlink_metadata(root),
            Err(ref e) if e.kind() == std::io::ErrorKind::PermissionDenied
        );
        return (0, 0, denied);
    };

    if !root_meta.is_dir() {
        return (
            root_meta.blocks().saturating_mul(512),
            root_meta.len(),
            false,
        );
    }

    let mut alloc = root_meta.blocks().saturating_mul(512);
    let mut apparent = root_meta.len();
    let mut denied = false;
    let mut seen_hardlinks: HashSet<(u64, u64)> = HashSet::new();
    let mut stack = vec![root.to_path_buf()];

    while let Some(dir) = stack.pop() {
        let entries = match fs::read_dir(&dir) {
            Ok(rd) => rd,
            Err(e) => {
                if e.kind() == std::io::ErrorKind::PermissionDenied {
                    denied = true;
                }
                continue;
            }
        };
        for entry in entries.flatten() {
            let p = entry.path();
            let Ok(meta) = fs::symlink_metadata(&p) else {
                continue;
            };
            if meta.is_dir() {
                alloc = alloc.saturating_add(meta.blocks().saturating_mul(512));
                apparent = apparent.saturating_add(meta.len());
                stack.push(p);
            } else {
                if meta.nlink() > 1 && !seen_hardlinks.insert((meta.dev(), meta.ino())) {
                    continue;
                }
                alloc = alloc.saturating_add(meta.blocks().saturating_mul(512));
                apparent = apparent.saturating_add(meta.len());
            }
        }
    }

    (alloc, apparent, denied)
}
