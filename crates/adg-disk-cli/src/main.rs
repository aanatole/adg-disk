//! Interface en ligne de commande `adg-disk` pour macOS.

mod volumes;

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use adg_disk_core::{
    DirSummary, NodeId, ScanError, ScanOptions, ScannerBackend, export_ncdu_json, format_bar,
    format_bytes, format_optional_bytes, format_rate, format_signed_bytes, scan, scan_open_deleted,
};
use adg_disk_index::{
    HistoryStore, IndexPaths, load_app_registry_smart, load_attribution_cache,
    save_app_registry_cache, save_attribution_cache, save_snapshot,
};
use adg_disk_sources::{
    ActionLog, AppRegistry, CleanupRequest, DetectorContext, ElevationMode, LibraryResolver,
    LiveIoMonitor, SystemCommandRunner, attribute_tree, execute_action, execute_elevated,
    list_catalog, run_all_detectors, simulate_action,
};
use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand, ValueEnum};
use serde::Serialize;

#[derive(Parser, Debug)]
#[command(
    name = "adg-disk",
    version,
    about = "Gestionnaire de stockage natif pour macOS : analyse, nettoyage, volumes APFS et santé SMART",
    after_help = "Codes de sortie : 0 succès, 1 erreur, nettoyage en échec ou disque défaillant, 2 arguments invalides."
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Clone, Copy, Debug, ValueEnum)]
enum BackendArg {
    Posix,
    Jwalk,
}

#[derive(Subcommand, Debug)]
enum Commands {
    /// Scanne un répertoire ou système de fichiers
    Scan {
        /// Chemin racine à analyser
        #[arg(default_value = ".")]
        path: PathBuf,

        /// Rester sur le même système de fichiers (équivalent du -x, gère les firmlinks APFS)
        #[arg(short = 'x', long = "one-file-system", default_value_t = true, action = clap::ArgAction::Set)]
        one_file_system: bool,

        /// Nombre de threads de parcours
        #[arg(short = 't', long)]
        threads: Option<usize>,

        /// Moteur de parcours
        #[arg(long, value_enum, default_value_t = BackendArg::Posix)]
        backend: BackendArg,

        /// Ignore ce répertoire et son contenu (répétable)
        #[arg(long, value_name = "CHEMIN")]
        exclude: Vec<PathBuf>,

        /// Sortie JSON : totaux et répertoires classés
        #[arg(long, conflicts_with = "json_ncdu")]
        json: bool,

        /// Exporte l'arbre au format JSON compatible ncdu sur stdout
        #[arg(long)]
        json_ncdu: bool,

        /// Sauvegarde l'instantané zstd et l'historique redb (scan complet uniquement)
        #[arg(long, conflicts_with = "exclude")]
        save: bool,

        /// Nombre maximal de répertoires affichés
        #[arg(long, default_value_t = 20)]
        top: usize,

        /// Profondeur maximale du classement des répertoires
        #[arg(long, default_value_t = 3)]
        depth: usize,
    },

    /// Affiche le tableau de bord des sources macOS détectées
    Sources {
        /// Chemin racine (pour les détections contextuelles)
        #[arg(default_value = "/")]
        path: PathBuf,

        /// Sortie JSON
        #[arg(long)]
        json: bool,
    },

    /// Attribue l'espace disque par application/programme (4 couches macOS)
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

    /// Rafraîchit le cache des applications (.app), Homebrew et reçus Apple
    RefreshAppIndex,

    /// Liste les fichiers supprimés encore ouverts par un processus (lsof +L1)
    OpenDeleted {
        /// Sortie JSON
        #[arg(long)]
        json: bool,
    },

    /// Simule ou exécute une action de nettoyage sûre (liste blanche)
    Clean {
        /// Identifiant de l'action (voir --list)
        action: Option<String>,

        /// Liste les actions autorisées du catalogue
        #[arg(long)]
        list: bool,

        /// Simule uniquement (par défaut tant que --execute n'est pas passé)
        #[arg(long)]
        dry_run: bool,

        /// Exécute réellement l'action après affichage de la commande exacte
        #[arg(long)]
        execute: bool,

        /// Ne demande pas de confirmation interactive
        #[arg(short = 'y', long)]
        yes: bool,

        /// Chemin cible (ex: projet cargo ou dossier cache)
        #[arg(long)]
        path: Option<PathBuf>,

        /// Suppression définitive au lieu de la Corbeille macOS (~/.Trash)
        #[arg(long)]
        permanent: bool,
    },

    /// Liste les disques physiques et leurs volumes APFS/exFAT/FAT
    Volumes {
        /// Sortie JSON
        #[arg(long)]
        json: bool,
    },

    /// Monte un volume via diskutil
    Mount {
        /// Périphérique, nom ou UUID
        volume: String,

        /// Monte en lecture seule
        #[arg(long)]
        read_only: bool,
    },

    /// Démonte un volume via diskutil
    Unmount {
        /// Périphérique, nom, UUID ou point de montage
        volume: String,
    },

    /// Déverrouille un volume APFS chiffré et monte son contenu
    ///
    /// La phrase secrète est demandée au clavier, ou lue sur l'entrée standard si elle est redirigée.
    Unlock {
        /// Périphérique, nom ou UUID du volume chiffré
        volume: String,
    },

    /// Démonte et verrouille un volume APFS chiffré
    Lock {
        /// Périphérique, nom ou UUID du volume chiffré
        volume: String,
    },

    /// Éjecte un disque amovible et ses volumes
    Eject {
        /// Disque, ou l'un de ses volumes
        drive: String,
    },

    /// Affiche la santé SMART des disques (smartctl / diskutil)
    Health {
        /// Disque, ou l'un de ses volumes (tous par défaut)
        drive: Option<String>,

        /// Relit les données du disque via smartctl
        #[arg(long)]
        refresh: bool,

        /// Sortie JSON
        #[arg(long)]
        json: bool,
    },

    /// Affiche les débits d'écriture en direct (libproc sur macOS)
    Live {
        /// Intervalle en secondes entre les relevés
        #[arg(short = 'i', long, default_value_t = 2)]
        interval: u64,

        /// Nombre de relevés à effectuer (0 = continu jusqu'à Ctrl+C)
        #[arg(short = 'n', long, default_value_t = 5)]
        count: usize,
    },
}

/// Résultat de `adg-disk scan --json`.
#[derive(Serialize)]
struct ScanSummary<'a> {
    root_path: &'a Path,
    allocated_bytes: u64,
    apparent_bytes: u64,
    duration_ms: u64,
    total_inodes: u64,
    hardlinks_deduped: u64,
    errors: &'a [ScanError],
    directories: Vec<DirSummary>,
}

fn resolve_excludes(paths: &[PathBuf]) -> Result<Vec<PathBuf>> {
    paths
        .iter()
        .map(|path| {
            std::fs::canonicalize(path)
                .with_context(|| format!("--exclude {} introuvable", path.display()))
        })
        .collect()
}

fn restore_default_sigpipe() {
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_DFL);
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("Erreur : {err:#}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<()> {
    restore_default_sigpipe();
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
            exclude,
            json,
            json_ncdu,
            save,
            top,
            depth,
        } => {
            let mut opts = ScanOptions::new(path);
            opts.one_file_system = one_file_system;
            opts.exclude_paths = resolve_excludes(&exclude)?;
            if let Some(t) = threads {
                opts.threads = t;
            }
            opts.backend = match backend {
                BackendArg::Posix => ScannerBackend::Posix,
                BackendArg::Jwalk => ScannerBackend::Jwalk,
            };

            let mut tree = scan(&opts, None)?;
            if save {
                let apps = load_app_registry_smart(&idx_paths);
                let runner = SystemCommandRunner::default();
                let ctx =
                    DetectorContext::system(tree.root_path.clone(), &apps, Some(&tree), &runner);
                let findings = run_all_detectors(&ctx);
                let home = ctx.home.clone();
                let library = LibraryResolver::load(&home, &apps);
                let mut history = HistoryStore::open(&idx_paths.history_db_path)?;
                let report = attribute_tree(&mut tree, &apps, &findings, &library);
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
            if json {
                let summary = ScanSummary {
                    root_path: &tree.root_path,
                    allocated_bytes: root.allocated_bytes,
                    apparent_bytes: root.apparent_bytes,
                    duration_ms: tree.scan_duration_ms,
                    total_inodes: tree.total_inodes,
                    hardlinks_deduped: tree.hardlinks_deduped,
                    errors: &tree.errors,
                    directories: tree.top_directories(depth, top),
                };
                println!("{}", serde_json::to_string_pretty(&summary)?);
                return Ok(());
            }
            println!(
                "adg-disk — {} ({} en {} ms | {} inodes, {} liens durs dédupliqués, {} erreurs)",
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
            let apps = load_app_registry_smart(&idx_paths);
            let runner = SystemCommandRunner::default();
            let ctx = DetectorContext::system(path, &apps, None, &runner);
            let findings = run_all_detectors(&ctx);

            if json {
                println!("{}", serde_json::to_string_pretty(&findings)?);
                return Ok(());
            }

            let total: u64 = findings.iter().map(|f| f.allocated_bytes).sum();
            println!(
                "Sources macOS détectées : {} ({} au total)\n",
                findings.len(),
                format_bytes(total)
            );
            println!(
                "{:<12} {:<18} {:<38} Action",
                "Alloué", "Catégorie", "Source"
            );
            for f in &findings {
                println!(
                    "{:<12} {:<18} {:<38} {}",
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
                bail!(
                    "aucun instantané en cache pour {0} : exécutez `adg-disk scan {0} --save`",
                    canonical.display()
                );
            } else {
                let mut opts = ScanOptions::new(canonical.clone());
                opts.one_file_system = one_file_system;
                let mut tree = scan(&opts, None)?;
                let apps = load_app_registry_smart(&idx_paths);
                let runner = SystemCommandRunner::default();
                let ctx =
                    DetectorContext::system(tree.root_path.clone(), &apps, Some(&tree), &runner);
                let findings = run_all_detectors(&ctx);
                let home = ctx.home.clone();
                let library = LibraryResolver::load(&home, &apps);
                attribute_tree(&mut tree, &apps, &findings, &library)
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
                "{:<12} {:<7} {:<22} {:<10} Programme",
                "Alloué", "Part", "Couche", "Confiance"
            );
            let total = report.total_allocated_bytes.max(1) as f64;
            for p in report.programs.iter().take(top) {
                let pct = p.allocated_bytes as f64 / total * 100.0;
                println!(
                    "{:<12} {:>5.1}%  {:<22} {:<10} {}",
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
                    "{:<12} {:>5.1}%  {:<22} {:<10} Orphelin",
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
                bail!(
                    "historique insuffisant pour {} : au moins 2 `adg-disk scan --save` requis",
                    canonical.display()
                );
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
                    "  {:<28} {:<22} {:>12} (maintenant {})",
                    od.owner,
                    od.layer.label_fr(),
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
        Commands::RefreshAppIndex => {
            let reg = AppRegistry::load_default();
            save_app_registry_cache(&reg, &idx_paths.app_registry_cache_path)?;
            println!(
                "Registre d'applications rafraîchi ({}) : {} entrées, {} dépendances Homebrew inutilisées.",
                idx_paths.app_registry_cache_path.display(),
                reg.packages.len(),
                reg.find_unused_brew_deps().len()
            );
        }
        Commands::OpenDeleted { json } => {
            let report = scan_open_deleted();
            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
                return Ok(());
            }
            println!(
                "Fichiers supprimés encore ouverts : {} ({})",
                report.files.len(),
                format_bytes(report.total_allocated_bytes),
            );
            for f in report.files.iter().take(30) {
                println!(
                    "  PID {:<7} {:<20} {:<10} {}",
                    f.pid,
                    f.comm,
                    format_bytes(f.allocated_bytes),
                    f.path
                );
            }
        }
        Commands::Clean {
            action,
            list,
            dry_run,
            execute,
            yes,
            path,
            permanent,
        } => {
            if list || action.is_none() {
                println!(
                    "{:<26} {:<12} {:<10} {:<6} Description",
                    "Action", "Niveau", "Réversible", "Admin"
                );
                for spec in list_catalog() {
                    println!(
                        "{:<26} {:<12} {:<10} {:<6} {}",
                        spec.id_str,
                        spec.safety.label_fr(),
                        if spec.reversible { "Oui" } else { "Non" },
                        if spec.requires_root { "Oui" } else { "Non" },
                        spec.description
                    );
                }
                return Ok(());
            }

            let action_id = action.expect("vérifié ci-dessus");
            let req = CleanupRequest {
                action_id,
                path,
                permanent,
            };
            let apps = load_app_registry_smart(&idx_paths);
            let sim = simulate_action(&req, &apps)?;

            println!("Action   : {} [{}]", sim.title, sim.safety.label_fr());
            println!("Commande : {}", sim.exact_command);
            println!(
                "{} : {} | Réversible : {} | Admin requis : {}",
                if sim.moves_to_trash {
                    "Récupérable au vidage"
                } else {
                    "Gain est."
                },
                format_optional_bytes(sim.estimated_bytes),
                if sim.reversible { "Oui" } else { "Non" },
                if sim.requires_root { "Oui" } else { "Non" },
            );
            if !sim.details.trim().is_empty() {
                println!("Détails  :\n{}", sim.details.trim());
            }
            if let Some(warn) = &sim.active_process_warning {
                println!("ALERTE   : {warn}");
            }

            if dry_run || !execute {
                println!("\n(Simulation uniquement — ajoutez `--execute` pour appliquer)");
                return Ok(());
            }

            if !yes {
                use std::io::Write;
                print!("\nConfirmer l'exécution ? [o/N] ");
                std::io::stdout().flush()?;
                let mut answer = String::new();
                std::io::stdin().read_line(&mut answer)?;
                let a = answer.trim().to_lowercase();
                if a != "o" && a != "oui" && a != "y" && a != "yes" {
                    println!("Annulé.");
                    return Ok(());
                }
            }

            let log = ActionLog::default_user();
            let res = if sim.requires_root && unsafe { libc::geteuid() } != 0 {
                execute_elevated(&req, &apps, &log, ElevationMode::Sudo)?
            } else {
                execute_action(&req, &apps, &log)?
            };

            println!(
                "\nRésultat : {} (espace libéré : {})\n{}",
                if res.success { "Succès" } else { "Échec" },
                format_optional_bytes(res.bytes_freed),
                res.message
            );
            if let Some(warning) = &res.audit_warning {
                eprintln!("ALERTE   : {warning}");
            }
            if !res.success {
                std::process::exit(1);
            }
        }
        Commands::Volumes { json } => volumes::list(json)?,
        Commands::Mount { volume, read_only } => volumes::mount(&volume, read_only)?,
        Commands::Unmount { volume } => volumes::unmount(&volume)?,
        Commands::Unlock { volume } => volumes::unlock(&volume)?,
        Commands::Lock { volume } => volumes::lock(&volume)?,
        Commands::Eject { drive } => volumes::eject(&drive)?,
        Commands::Health {
            drive,
            refresh,
            json,
        } => volumes::health(drive.as_deref(), refresh, json)?,
        Commands::Live { interval, count } => {
            let mut monitor = LiveIoMonitor::new();
            let _ = monitor.sample();

            let iterations = if count == 0 { usize::MAX } else { count };
            for i in 0..iterations {
                std::thread::sleep(std::time::Duration::from_secs(interval.max(1)));
                let snap = monitor.sample();
                println!(
                    "=== Relevé #{} (apps: {}, procs: {}, illisibles: {}) ===",
                    i + 1,
                    snap.apps.len(),
                    snap.procs.len(),
                    snap.unreadable_procs
                );
                println!("Top applications (libproc) :");
                for app in snap.apps.iter().take(8) {
                    println!(
                        "  {:<26} W: {:<12} R: {:<12} ({} proc, cumul W: {})",
                        app.name,
                        format_rate(app.write_bytes_per_sec),
                        format_rate(app.read_bytes_per_sec),
                        app.process_count,
                        format_bytes(app.write_bytes_total),
                    );
                }
                println!("Top processus :");
                for pr in snap.procs.iter().take(8) {
                    println!(
                        "  PID {:<7} {:<20} W: {:<12} R: {:<12}",
                        pr.pid,
                        pr.comm,
                        format_rate(pr.write_bytes_per_sec),
                        format_rate(pr.read_bytes_per_sec),
                    );
                }
                println!();
            }
        }
    }

    Ok(())
}
