//! Client D-Bus réutilisable par `hdg-disk-cli` et `hdg-disk-gui`.

use std::collections::HashMap;
use std::path::Path;
use std::process::Command;

use anyhow::{Context, Result, bail};
use hdg_disk_sources::{
    CleanupActionId, CleanupRequest, DryRunResult, ExecutionResult, SourceFinding,
};

use crate::dbus_service::FanotifyEventDto;

#[zbus::proxy(
    interface = "io.github.hdg_zero.Disk",
    default_service = "io.github.hdg_zero.Disk",
    default_path = "/io/github/hdg_zero/Disk"
)]
pub trait Helper {
    fn ping(&self) -> zbus::Result<String>;
    fn list_allowed_actions(&self) -> zbus::Result<String>;
    fn simulate_action(&self, action_id: &str, params_json: &str) -> zbus::Result<String>;
    fn execute_action(&self, action_id: &str, params_json: &str) -> zbus::Result<String>;
    fn get_root_source_stats(&self) -> zbus::Result<String>;
    fn get_recent_fanotify_events(&self, since_seq: u64) -> zbus::Result<String>;
    fn fanotify_status(&self) -> zbus::Result<(bool, u64)>;
    fn get_observed_creators(&self) -> zbus::Result<String>;
}

/// Seul binaire que `pkexec` peut lancer : installé par le paquet et modifiable par root uniquement.
const HELPER_BIN: &str = "/usr/lib/hdg-disk/hdg-disk-helper";

/// Client synchrone vers le service D-Bus `io.github.hdg_zero.Disk`.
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
            let _ = proxy
                .ping()
                .await
                .context("hdg-disk-helper ne répond pas")?;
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

    /// Créateurs observés par fanotify que l'utilisateur appelant peut consulter.
    pub fn observed_creators(&self) -> Result<HashMap<String, String>> {
        let json = self.rt.block_on(self.proxy.get_observed_creators())?;
        Ok(serde_json::from_str(&json)?)
    }
}

/// Charge les créateurs observés (Couche 5) via le helper ; vide si le helper est absent.
pub fn load_observed_creators() -> HashMap<String, String> {
    HelperClient::connect(false)
        .and_then(|client| client.observed_creators())
        .unwrap_or_else(|err| {
            tracing::debug!("créateurs observés indisponibles : {err:#}");
            HashMap::new()
        })
}

/// Exécute en secours une action système whitelistée via `pkexec` (aucun chemin libre).
pub fn execute_via_pkexec(req: &CleanupRequest) -> Result<ExecutionResult> {
    let id = CleanupActionId::parse(&req.action_id)
        .ok_or_else(|| anyhow::anyhow!("action non whitelistée : {}", req.action_id))?;
    if !id.allowed_in_root_helper() {
        bail!(
            "action réservée à l'espace utilisateur (interdite via pkexec) : {}",
            req.action_id
        );
    }
    if req.path.is_some() {
        bail!("aucun chemin libre n'est autorisé pour les actions système privilégiées");
    }

    if !Path::new(HELPER_BIN).exists() {
        bail!("binaire {HELPER_BIN} introuvable : installez le paquet ou `install.sh --system`");
    }
    let mut cmd = Command::new("pkexec");
    cmd.arg(HELPER_BIN)
        .arg("--exec-whitelisted")
        .arg(id.as_str());
    if let Some(k) = req.keep_count {
        cmd.arg("--keep-count").arg(k.to_string());
    }

    let out = cmd
        .output()
        .with_context(|| format!("échec de lancement de pkexec {HELPER_BIN}"))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        if stderr.is_empty() {
            bail!(
                "pkexec a échoué (statut {}, annulation ou erreur d'autorisation)",
                out.status
            );
        }
        bail!("pkexec : {stderr}");
    }

    let stdout = String::from_utf8_lossy(&out.stdout);
    let parsed: ExecutionResult = serde_json::from_str(stdout.trim())
        .with_context(|| format!("réponse JSON invalide de hdg-disk-helper : {stdout}"))?;
    Ok(parsed)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    #[test]
    fn pkexec_rejects_unlisted_and_free_path_requests() {
        let err_unlisted = execute_via_pkexec(&CleanupRequest {
            action_id: "shell_exec".into(),
            ..Default::default()
        })
        .unwrap_err();
        assert!(err_unlisted.to_string().contains("non whitelistée"));

        let err_user = execute_via_pkexec(&CleanupRequest {
            action_id: "move_to_trash".into(),
            path: Some(PathBuf::from("/tmp/x")),
            ..Default::default()
        })
        .unwrap_err();
        assert!(err_user.to_string().contains("interdite"));

        let err_path = execute_via_pkexec(&CleanupRequest {
            action_id: "paccache_keep2".into(),
            path: Some(PathBuf::from("/var/cache/pacman/pkg")),
            ..Default::default()
        })
        .unwrap_err();
        assert!(err_path.to_string().contains("aucun chemin libre"));
    }
}
