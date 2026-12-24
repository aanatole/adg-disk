//! Démon D-Bus privilégié `cendre-helper` + surveillance `fanotify` optionnelle.

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use anyhow::Result;
use clap::Parser;

use cendre_helper::dbus_service::{BUS_NAME, CendreHelperService, FanotifyEventLog, OBJECT_PATH};
use cendre_helper::fanotify::FanotifyWatcher;
use cendre_index::IndexPaths;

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

    /// Active la surveillance fanotify du système de fichiers (ou via CENDRE_FANOTIFY=1/true)
    #[arg(
        long,
        env = "CENDRE_FANOTIFY",
        default_value_t = false,
        num_args = 0..=1,
        default_missing_value = "true",
        action = clap::ArgAction::Set,
        value_parser = clap::builder::BoolishValueParser::new()
    )]
    fanotify_daemon: bool,

    /// Racine du système de fichiers à surveiller avec fanotify (ou via CENDRE_WATCH_PATH)
    #[arg(long, env = "CENDRE_WATCH_PATH", default_value = "/")]
    watch_path: PathBuf,

    /// Exécute directement une action système whitelistée (mode one-shot via pkexec)
    #[arg(long)]
    exec_whitelisted: Option<String>,

    /// Paramètre `keep_count` optionnel pour `--exec-whitelisted`
    #[arg(long)]
    keep_count: Option<u32>,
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

    if let Some(action_id) = args.exec_whitelisted.as_deref() {
        let params_json = match args.keep_count {
            Some(k) => serde_json::json!({ "keep_count": k }).to_string(),
            None => "{}".to_string(),
        };
        let out = CendreHelperService::execute_whitelisted(action_id, &params_json)
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        println!("{out}");
        return Ok(());
    }

    if !args.session {
        restrict_observed_file();
    }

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

    wait_for_shutdown_signal().await?;
    stop_flag.store(true, Ordering::Relaxed);
    Ok(())
}

/// Retire l'accès public à `observed.zst`, que les versions antérieures à 0.1.7 créaient en `0644`.
fn restrict_observed_file() {
    let path = IndexPaths::default_user().system_observed_path;
    match std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => tracing::warn!("droits de {} non restreints : {err}", path.display()),
    }
}

async fn wait_for_shutdown_signal() -> Result<()> {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut sigterm = signal(SignalKind::terminate())?;
        tokio::select! {
            res = tokio::signal::ctrl_c() => res?,
            _ = sigterm.recv() => {},
        }
    }
    #[cfg(not(unix))]
    {
        tokio::signal::ctrl_c().await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_boolish_fanotify_and_oneshot_args() {
        let bare =
            Args::try_parse_from(["cendre-helper", "--system", "--fanotify-daemon"]).unwrap();
        assert!(bare.fanotify_daemon);

        let a0 =
            Args::try_parse_from(["cendre-helper", "--system", "--fanotify-daemon=0"]).unwrap();
        assert!(!a0.fanotify_daemon);

        let a1 =
            Args::try_parse_from(["cendre-helper", "--system", "--fanotify-daemon=1"]).unwrap();
        assert!(a1.fanotify_daemon);

        let af = Args::try_parse_from(["cendre-helper", "--fanotify-daemon=false"]).unwrap();
        assert!(!af.fanotify_daemon);

        let at = Args::try_parse_from(["cendre-helper", "--fanotify-daemon=true"]).unwrap();
        assert!(at.fanotify_daemon);

        let oneshot = Args::try_parse_from([
            "cendre-helper",
            "--exec-whitelisted",
            "paccache_keep2",
            "--keep-count",
            "2",
        ])
        .unwrap();
        assert_eq!(oneshot.exec_whitelisted.as_deref(), Some("paccache_keep2"));
        assert_eq!(oneshot.keep_count, Some(2));
    }
}
