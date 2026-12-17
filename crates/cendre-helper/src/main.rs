//! Démon D-Bus privilégié `cendre-helper`.

use std::sync::{Arc, Mutex};

use anyhow::Result;
use clap::Parser;

use cendre_helper::dbus_service::{BUS_NAME, CendreHelperService, FanotifyEventLog, OBJECT_PATH};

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
    let fanotify_log = Arc::new(Mutex::new(FanotifyEventLog::default()));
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
        "cendre-helper prêt sur {} ({})",
        OBJECT_PATH,
        if args.session { "session" } else { "system" }
    );
    std::future::pending::<()>().await;
    Ok(())
}
