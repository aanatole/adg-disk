//! Client D-Bus réutilisable par `cendre-cli` et `cendre-gui`.

use anyhow::{Context, Result};
use cendre_sources::{CleanupRequest, DryRunResult, ExecutionResult, SourceFinding};

use crate::dbus_service::FanotifyEventDto;

#[zbus::proxy(
    interface = "org.cendre.Helper",
    default_service = "org.cendre.Helper",
    default_path = "/org/cendre/Helper"
)]
pub trait Helper {
    fn ping(&self) -> zbus::Result<String>;
    fn list_allowed_actions(&self) -> zbus::Result<String>;
    fn simulate_action(&self, action_id: &str, params_json: &str) -> zbus::Result<String>;
    fn execute_action(&self, action_id: &str, params_json: &str) -> zbus::Result<String>;
    fn get_root_source_stats(&self) -> zbus::Result<String>;
    fn get_recent_fanotify_events(&self, since_seq: u64) -> zbus::Result<String>;
    fn fanotify_status(&self) -> zbus::Result<(bool, u64)>;
}

/// Client synchrone vers le service D-Bus `org.cendre.Helper`.
pub struct HelperClient {
    rt: tokio::runtime::Runtime,
    proxy: HelperProxy<'static>,
}

impl HelperClient {
    /// Tente de se connecter sur le bus système (ou session si `use_session == true`).
    pub fn connect(use_session: bool) -> Result<Self> {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;

        let proxy = rt.block_on(async {
            let conn = if use_session {
                zbus::Connection::session()
                    .await
                    .context("connexion D-Bus session")?
            } else {
                zbus::Connection::system()
                    .await
                    .context("connexion D-Bus système")?
            };
            let proxy = HelperProxy::new(&conn).await?;
            let _ = proxy.ping().await.context("cendre-helper ne répond pas")?;
            Ok::<_, anyhow::Error>(proxy)
        })?;

        Ok(Self { rt, proxy })
    }

    pub fn is_system_available() -> bool {
        Self::connect(false).is_ok()
    }

    pub fn simulate(&self, req: &CleanupRequest) -> Result<DryRunResult> {
        let params = serde_json::to_string(req)?;
        let json = self
            .rt
            .block_on(self.proxy.simulate_action(&req.action_id, &params))?;
        Ok(serde_json::from_str(&json)?)
    }

    pub fn execute(&self, req: &CleanupRequest) -> Result<ExecutionResult> {
        let params = serde_json::to_string(req)?;
        let json = self
            .rt
            .block_on(self.proxy.execute_action(&req.action_id, &params))?;
        Ok(serde_json::from_str(&json)?)
    }

    pub fn root_source_stats(&self) -> Result<Vec<SourceFinding>> {
        let json = self.rt.block_on(self.proxy.get_root_source_stats())?;
        Ok(serde_json::from_str(&json)?)
    }

    pub fn recent_fanotify_events(&self, since_seq: u64) -> Result<Vec<FanotifyEventDto>> {
        let json = self
            .rt
            .block_on(self.proxy.get_recent_fanotify_events(since_seq))?;
        Ok(serde_json::from_str(&json)?)
    }

    pub fn fanotify_status(&self) -> Result<(bool, u64)> {
        Ok(self.rt.block_on(self.proxy.fanotify_status())?)
    }
}
