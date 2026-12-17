//! Interface en ligne de commande `cendre`.

use std::path::PathBuf;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand, ValueEnum};

use cendre_core::{
    NodeId, ScanOptions, ScannerBackend, export_ncdu_json, format_bar, format_bytes,
    format_signed_bytes, scan, scan_open_deleted,
};
use cendre_index::{
    HistoryStore, IndexPaths, load_attribution_cache, load_pacman_cache, save_attribution_cache,
    save_pacman_cache, save_snapshot,
};
use cendre_sources::{
    DetectorContext, PacmanDb, SystemCommandRunner, XdgResolver, attribute_tree, run_all_detectors,
};

#[derive(Parser, Debug)]
#[command(
    name = "cendre",
    version,
    about = "Analyseur de stockage natif pour Arch Linux avec attribution par programme"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Clone, Copy, Debug, ValueEnum)]
enum BackendArg {
    Statx,
    Jwalk,
}

#[derive(Subcommand, Debug)]
enum Commands {
    /// Scanne un répertoire ou système de fichiers
    Scan {
        /// Chemin racine à analyser
        #[arg(default_value = ".")]
        path: PathBuf,

        /// Rester sur le même système de fichiers (équivalent du -x)
        #[arg(short = 'x', long = "one-file-system", default_value_t = true, action = clap::ArgAction::Set)]
        one_file_system: bool,

        /// Nombre de threads de parcours
        #[arg(short = 't', long)]
        threads: Option<usize>,

        /// Moteur de parcours
        #[arg(long, value_enum, default_value_t = BackendArg::Statx)]
        backend: BackendArg,

        /// Exporte l'arbre au format JSON compatible ncdu sur stdout
        #[arg(long)]
        json_ncdu: bool,

        /// Sauvegarde l'instantané zstd et l'historique redb
        #[arg(long)]
        save: bool,

        /// Nombre maximal de répertoires affichés
        #[arg(long, default_value_t = 20)]
        top: usize,

        /// Profondeur maximale du classement des répertoires
        #[arg(long, default_value_t = 3)]
        depth: usize,
    },

    /// Affiche le tableau de bord des sources Arch détectées
    Sources {
        /// Chemin racine (pour les détections contextuelles)
        #[arg(default_value = "/")]
        path: PathBuf,

        /// Sortie JSON
        #[arg(long)]
        json: bool,
    },

    /// Attribue l'espace disque par programme (5 couches)
    Programs {
        /// Chemin racine à scanner et attribuer
        #[arg(default_value = "/")]
        path: PathBuf,

        /// Rester sur le même système de fichiers
        #[arg(short = 'x', long = "one-file-system", default_value_t = true, action = clap::ArgAction::Set)]
        one_file_system: bool,

        /// Utilise le dernier instantané en cache sans rescanner
        #[arg(long)]
        cached: bool,

        /// Nombre maximal de programmes affichés
        #[arg(long, default_value_t = 25)]
        top: usize,

        /// Sortie JSON
        #[arg(long)]
        json: bool,
    },

    /// Affiche ce qui a grossi depuis le scan précédent
    Growth {
        /// Chemin racine suivi
        #[arg(default_value = "/")]
        path: PathBuf,

        /// Nombre maximal d'entrées affichées
        #[arg(long, default_value_t = 20)]
        top: usize,

        /// Sortie JSON
        #[arg(long)]
        json: bool,
    },

    /// Rafraîchit l'index pacman local (appelé par le hook libalpm)
    RefreshPacmanIndex,

    /// Liste les fichiers supprimés encore ouverts par un processus
    OpenDeleted {
        /// Sortie JSON
        #[arg(long)]
        json: bool,
    },
}

fn load_pacman_fast(paths: &IndexPaths) -> PacmanDb {
    if paths.pacman_cache_path.exists()
        && let Ok(db) = load_pacman_cache(&paths.pacman_cache_path)
    {
        return db;
    }
    PacmanDb::load_default()
}

fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn")),
        )
        .init();

    let cli = Cli::parse();
    let idx_paths = IndexPaths::default_user();

    match cli.command {
        Commands::Scan {
            path,
            one_file_system,
            threads,
            backend,
            json_ncdu,
            save,
            top,
            depth,
        } => {
            let mut opts = ScanOptions::new(path);
            opts.one_file_system = one_file_system;
            if let Some(t) = threads {
                opts.threads = t;
            }
            opts.backend = match backend {
                BackendArg::Statx => ScannerBackend::Statx,
                BackendArg::Jwalk => ScannerBackend::Jwalk,
            };

            let mut tree = scan(&opts, None)?;
            if save {
                let pacman = load_pacman_fast(&idx_paths);
                let runner = SystemCommandRunner;
                let ctx = DetectorContext::system(
                    tree.root_path.clone(),
                    &pacman,
                    Some(&tree),
                    &runner,
                );
                let findings = run_all_detectors(&ctx);
                let home = ctx.home.clone();
                let xdg = XdgResolver::load(&home, &pacman);
                let history = HistoryStore::open(&idx_paths.history_db_path)?;
                let observed = history.load_observed_creators().unwrap_or_default();
                let report = attribute_tree(&mut tree, &pacman, &findings, &xdg, &observed);
                save_snapshot(&tree, &idx_paths.snapshot_path_for(&tree.root_path))?;
                save_attribution_cache(&report, &idx_paths.attribution_path_for(&tree.root_path))?;
                history.record_scan(&tree, &report, 4)?;
            }

            if json_ncdu {
                let stdout = std::io::stdout();
                export_ncdu_json(&tree, stdout.lock())?;
                return Ok(());
            }

            let root = tree.get(NodeId::ROOT).expect("racine présente");
            println!(
                "Cendre — {} ({} en {} ms | {} inodes, {} liens durs dédupliqués, {} erreurs)",
                tree.root_path.display(),
                format_bytes(root.allocated_bytes),
                tree.scan_duration_ms,
                tree.total_inodes,
                tree.hardlinks_deduped,
                tree.errors.len(),
            );
            println!(
                "Alloué : {} | Apparent : {}\n",
                format_bytes(root.allocated_bytes),
                format_bytes(root.apparent_bytes),
            );

            let dirs = tree.top_directories(depth, top);
            let total = root.allocated_bytes.max(1) as f64;
            println!(
                "{:<12} {:<12} {:<6} {:<20} Chemin",
                "Alloué", "Apparent", "Part", "Barre"
            );
            for d in dirs {
                let ratio = d.allocated_bytes as f64 / total;
                println!(
                    "{:<12} {:<12} {:>5.1}% {} {}",
                    format_bytes(d.allocated_bytes),
                    format_bytes(d.apparent_bytes),
                    ratio * 100.0,
                    format_bar(ratio, 18),
                    d.path
                );
            }
        }
        Commands::Sources { path, json } => {
            let pacman = load_pacman_fast(&idx_paths);
            let runner = SystemCommandRunner;
            let ctx = DetectorContext::system(path, &pacman, None, &runner);
            let findings = run_all_detectors(&ctx);

            if json {
                println!("{}", serde_json::to_string_pretty(&findings)?);
                return Ok(());
            }

            let total: u64 = findings.iter().map(|f| f.allocated_bytes).sum();
            println!(
                "Sources Arch détectées : {} ({} au total)\n",
                findings.len(),
                format_bytes(total)
            );
            println!(
                "{:<12} {:<14} {:<34} Action",
                "Alloué", "Catégorie", "Source"
            );
            for f in &findings {
                println!(
                    "{:<12} {:<14} {:<34} {}",
                    format_bytes(f.allocated_bytes),
                    f.category.label_fr(),
                    f.name,
                    f.recommended_action.as_deref().unwrap_or("-"),
                );
            }
        }
        Commands::Programs {
            path,
            one_file_system,
            cached,
            top,
            json,
        } => {
            let canonical = std::fs::canonicalize(&path).unwrap_or(path);
            let attr_cache_path = idx_paths.attribution_path_for(&canonical);
            let report = if cached && attr_cache_path.exists() {
                load_attribution_cache(&attr_cache_path)
                    .context("lecture du cache d'attribution")?
            } else if cached {
                println!(
                    "Aucun instantané en cache pour {} (exécutez `cendre scan {} --save` d'abord).",
                    canonical.display(),
                    canonical.display()
                );
                return Ok(());
            } else {
                let mut opts = ScanOptions::new(canonical.clone());
                opts.one_file_system = one_file_system;
                let mut tree = scan(&opts, None)?;
                let pacman = load_pacman_fast(&idx_paths);
                let runner = SystemCommandRunner;
                let ctx = DetectorContext::system(
                    tree.root_path.clone(),
                    &pacman,
                    Some(&tree),
                    &runner,
                );
                let findings = run_all_detectors(&ctx);
                let home = ctx.home.clone();
                let xdg = XdgResolver::load(&home, &pacman);
                let observed = HistoryStore::open(&idx_paths.history_db_path)
                    .ok()
                    .and_then(|h| h.load_observed_creators().ok())
                    .unwrap_or_default();
                attribute_tree(&mut tree, &pacman, &findings, &xdg, &observed)
            };

            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
                return Ok(());
            }

            println!(
                "Attribution par programme — {} ({} alloués | {} orphelins)\n",
                canonical.display(),
                format_bytes(report.total_allocated_bytes),
                format_bytes(report.orphan_bytes),
            );
            println!(
                "{:<12} {:<7} {:<20} {:<10} Programme",
                "Alloué", "Part", "Couche", "Confiance"
            );
            let total = report.total_allocated_bytes.max(1) as f64;
            for p in report.programs.iter().take(top) {
                let pct = p.allocated_bytes as f64 / total * 100.0;
                println!(
                    "{:<12} {:>5.1}%  {:<20} {:<10} {}",
                    format_bytes(p.allocated_bytes),
                    pct,
                    p.layer.label_fr(),
                    p.confidence.label_fr(),
                    p.name
                );
            }
            if report.orphan_bytes > 0 {
                let pct = report.orphan_bytes as f64 / total * 100.0;
                println!(
                    "{:<12} {:>5.1}%  {:<20} {:<10} Orphelin",
                    format_bytes(report.orphan_bytes),
                    pct,
                    "Orphelin",
                    "Orphelin",
                );
            }
        }
        Commands::Growth { path, top, json } => {
            let canonical = std::fs::canonicalize(&path).unwrap_or(path);
            let history = HistoryStore::open(&idx_paths.history_db_path)?;
            let Some((old, new, summary)) = history.growth_since_previous(&canonical)? else {
                println!(
                    "Pas encore assez d'historique pour {} (au moins 2 `cendre scan --save` requis).",
                    canonical.display()
                );
                return Ok(());
            };

            if json {
                println!("{}", serde_json::to_string_pretty(&summary)?);
                return Ok(());
            }

            println!(
                "Croissance sur {} : scan #{} -> #{} ({})\n",
                canonical.display(),
                old.scan_id,
                new.scan_id,
                format_signed_bytes(summary.dir_diff.total_delta_allocated),
            );
            println!("Par programme :");
            for od in summary.owner_diffs.iter().take(top) {
                println!(
                    "  {:<28} {:>12} (maintenant {})",
                    od.owner,
                    format_signed_bytes(od.delta_allocated),
                    format_bytes(od.new_allocated),
                );
            }
            println!("\nPar répertoire :");
            for dd in summary.dir_diff.entries.iter().take(top) {
                println!(
                    "  {:>12}  {} (maintenant {})",
                    format_signed_bytes(dd.delta_allocated),
                    dd.path,
                    format_bytes(dd.new_allocated),
                );
            }
        }
        Commands::RefreshPacmanIndex => {
            let db = PacmanDb::load_default();
            save_pacman_cache(&db, &idx_paths.pacman_cache_path)?;
            println!(
                "Index pacman rafraîchi : {} paquets, {} chemins, {} orphelins.",
                db.packages.len(),
                db.path_to_pkg.len(),
                db.find_orphans().len()
            );
        }
        Commands::OpenDeleted { json } => {
            let report = scan_open_deleted();
            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
                return Ok(());
            }
            println!(
                "Fichiers supprimés encore ouverts : {} ({}, {} PIDs illisibles sans root)",
                report.files.len(),
                format_bytes(report.total_allocated_bytes),
                report.unreadable_pids
            );
            for f in report.files.iter().take(30) {
                println!(
                    "  PID {:<7} {:<16} {:<10} {}",
                    f.pid,
                    f.comm,
                    format_bytes(f.allocated_bytes),
                    f.path
                );
            }
        }
    }

    Ok(())
}
