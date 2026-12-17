//! Interface en ligne de commande `cendre`.

use std::collections::HashMap;
use std::path::PathBuf;

use anyhow::Result;
use clap::{Parser, Subcommand, ValueEnum};

use cendre_core::{
    NodeId, ScanOptions, ScannerBackend, export_ncdu_json, format_bar, format_bytes, scan,
    scan_open_deleted,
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

        /// Nombre maximal de programmes affichés
        #[arg(long, default_value_t = 25)]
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

fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn")),
        )
        .init();

    let cli = Cli::parse();
    match cli.command {
        Commands::Scan {
            path,
            one_file_system,
            threads,
            backend,
            json_ncdu,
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

            let tree = scan(&opts, None)?;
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
            let pacman = PacmanDb::load_default();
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
            top,
            json,
        } => {
            let mut opts = ScanOptions::new(path);
            opts.one_file_system = one_file_system;
            let mut tree = scan(&opts, None)?;
            let pacman = PacmanDb::load_default();
            let runner = SystemCommandRunner;
            let ctx = DetectorContext::system(tree.root_path.clone(), &pacman, Some(&tree), &runner);
            let findings = run_all_detectors(&ctx);
            let home = ctx.home.clone();
            let xdg = XdgResolver::load(&home, &pacman);
            let observed = HashMap::new();
            let report = attribute_tree(&mut tree, &pacman, &findings, &xdg, &observed);

            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
                return Ok(());
            }

            println!(
                "Attribution par programme — {} ({} alloués | {} orphelins)\n",
                tree.root_path.display(),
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
        Commands::RefreshPacmanIndex => {
            let db = PacmanDb::load_default();
            let state_dir = std::env::var_os("HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("/var/lib"))
                .join(".local/share/cendre");
            std::fs::create_dir_all(&state_dir)?;
            let meta = serde_json::json!({
                "refreshed_at": chrono::Utc::now().to_rfc3339(),
                "packages": db.packages.len(),
                "indexed_paths": db.path_to_pkg.len(),
                "orphans": db.find_orphans().len(),
            });
            std::fs::write(
                state_dir.join("pacman-index.json"),
                serde_json::to_string_pretty(&meta)?,
            )?;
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
