//! Démon D-Bus privilégié `cendre-helper` + surveillance `fanotify` optionnelle.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use anyhow::Result;
use clap::Parser;

use cendre_helper::dbus_service::{BUS_NAME, CendreHelperService, FanotifyEventLog, OBJECT_PATH};
use cendre_helper::fanotify::FanotifyWatcher;

#[derive(Parser, Debug)]
#[command(
    name = "cendre-helper",
    version,
    about = "Service D-Bus privilégié (Polkit) et démon fanotify optionnel pour Cendre"
)]
struct Args {
    /// Écouter sur le bus système (défaut en production)
    #[arg(long, default_value_t = true, conflicts_with = "session")]
    system: bool,

    /// Écouter sur le bus session utilisateur (tests locaux sans Polkit)
    #[arg(long)]
    session: bool,

    /// Active la surveillance fanotify du système de fichiers (ou via CENDRE_FANOTIFY=1)
    #[arg(long, env = "CENDRE_FANOTIFY", default_value_t = false)]
    fanotify_daemon: bool,

    /// Racine du système de fichiers à surveiller avec fanotify (ou via CENDRE_WATCH_PATH)
    #[arg(long, env = "CENDRE_WATCH_PATH", default_value = "/")]
    watch_path: PathBuf,
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    let args = Args::parse();
    let fanotify_log = Arc::new(Mutex::new(FanotifyEventLog {
        enabled: args.fanotify_daemon,
        ..Default::default()
    }));
    let stop_flag = Arc::new(AtomicBool::new(false));

    if args.fanotify_daemon {
        let watcher = FanotifyWatcher::new(
            args.watch_path.clone(),
            Arc::clone(&fanotify_log),
            Arc::clone(&stop_flag),
        );
        std::thread::spawn(move || {
            if let Err(err) = watcher.run() {
                tracing::error!("fanotify arrêté : {err}");
            }
        });
    }

    let enforce_polkit = !args.session && args.system;
    let service = CendreHelperService::new(enforce_polkit, fanotify_log);

    let builder = if args.session {
        zbus::connection::Builder::session()
    } else {
        zbus::connection::Builder::system()
    };

    let _conn = builder
        .name(BUS_NAME)
        .serve_at(OBJECT_PATH, service)
        .build()
        .await?;

    tracing::info!(
        "cendre-helper prêt sur {} ({}, fanotify={})",
        OBJECT_PATH,
        if args.session { "session" } else { "system" },
        args.fanotify_daemon
    );
    tokio::signal::ctrl_c().await?;
    stop_flag.store(true, Ordering::Relaxed);
    Ok(())
}
