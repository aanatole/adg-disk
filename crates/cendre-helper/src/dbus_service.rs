//! Interface D-Bus fermée `org.cendre.Helper` (actions whitelistées uniquement).

use std::sync::{Arc, Mutex};

use cendre_sources::{
    ActionLog, CleanupActionId, CleanupRequest, DetectorContext, PacmanDb, SystemCommandRunner,
    execute_action, list_catalog, run_all_detectors, simulate_action,
};
use serde::{Deserialize, Serialize};

use crate::polkit::{ACTION_CLEANUP, ACTION_READ_ROOT, check_polkit_authorization};

pub const BUS_NAME: &str = "org.cendre.Helper";
pub const OBJECT_PATH: &str = "/org/cendre/Helper";

/// Événement fanotify sérialisable transmis sur D-Bus.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FanotifyEventDto {
    pub seq: u64,
    pub timestamp: i64,
    pub pid: u32,
    pub comm: String,
    pub owner: String,
    pub path: String,
    pub kind: String,
}

/// Tampon circulaire partagé entre le démon fanotify et le service D-Bus.
#[derive(Debug, Default)]
pub struct FanotifyEventLog {
    pub next_seq: u64,
    pub overflow_count: u64,
    pub events: Vec<FanotifyEventDto>,
}

impl FanotifyEventLog {
    pub fn push(&mut self, mut ev: FanotifyEventDto) {
        self.next_seq += 1;
        ev.seq = self.next_seq;
        self.events.push(ev);
        if self.events.len() > 256 {
            let drain = self.events.len() - 256;
            self.events.drain(0..drain);
        }
    }

    pub fn since(&self, since_seq: u64) -> Vec<FanotifyEventDto> {
        self.events
            .iter()
            .filter(|e| e.seq > since_seq)
            .cloned()
            .collect()
    }
}

/// Service D-Bus `org.cendre.Helper`.
pub struct CendreHelperService {
    pub enforce_polkit: bool,
    pub fanotify_log: Arc<Mutex<FanotifyEventLog>>,
}

impl CendreHelperService {
    pub fn new(enforce_polkit: bool, fanotify_log: Arc<Mutex<FanotifyEventLog>>) -> Self {
        Self {
            enforce_polkit,
            fanotify_log,
        }
    }

    async fn ensure_authorized(
        &self,
        conn: &zbus::Connection,
        header: &zbus::message::Header<'_>,
        action_id: &str,
    ) -> zbus::fdo::Result<()> {
        if !self.enforce_polkit {
            return Ok(());
        }
        let sender = header
            .sender()
            .ok_or_else(|| zbus::fdo::Error::AccessDenied("émetteur D-Bus inconnu".into()))?;
        let ok = check_polkit_authorization(conn, sender.as_str(), action_id)
            .await
            .map_err(|e| zbus::fdo::Error::AccessDenied(format!("Polkit indisponible : {e}")))?;
        if !ok {
            return Err(zbus::fdo::Error::AccessDenied(
                "autorisation Polkit refusée".into(),
            ));
        }
        Ok(())
    }

    /// Point d'entrée pur (testable sans bus D-Bus) pour valider & simuler une action.
    pub fn simulate_whitelisted(action_id: &str, params_json: &str) -> Result<String, String> {
        if CleanupActionId::parse(action_id).is_none() {
            return Err(format!("action non whitelistée : {action_id}"));
        }
        let mut req: CleanupRequest = if params_json.trim().is_empty() {
            CleanupRequest::default()
        } else {
            serde_json::from_str(params_json).map_err(|e| format!("JSON invalide : {e}"))?
        };
        req.action_id = action_id.to_string();
        let pacman = PacmanDb::load_default();
        let sim = simulate_action(&req, &pacman).map_err(|e| e.to_string())?;
        serde_json::to_string(&sim).map_err(|e| e.to_string())
    }

    /// Point d'entrée pur pour exécuter une action whitelistée.
    pub fn execute_whitelisted(action_id: &str, params_json: &str) -> Result<String, String> {
        if CleanupActionId::parse(action_id).is_none() {
            return Err(format!("action non whitelistée : {action_id}"));
        }
        let mut req: CleanupRequest = if params_json.trim().is_empty() {
            CleanupRequest::default()
        } else {
            serde_json::from_str(params_json).map_err(|e| format!("JSON invalide : {e}"))?
        };
        req.action_id = action_id.to_string();
        let pacman = PacmanDb::load_default();
        let log = ActionLog::default_user();
        let res = execute_action(&req, &pacman, &log).map_err(|e| e.to_string())?;
        serde_json::to_string(&res).map_err(|e| e.to_string())
    }
}

#[zbus::interface(name = "org.cendre.Helper")]
impl CendreHelperService {
    async fn ping(&self) -> String {
        format!("cendre-helper {}", env!("CARGO_PKG_VERSION"))
    }

    async fn list_allowed_actions(&self) -> String {
        serde_json::to_string(&list_catalog()).unwrap_or_else(|_| "[]".into())
    }

    async fn simulate_action(
        &self,
        action_id: &str,
        params_json: &str,
    ) -> zbus::fdo::Result<String> {
        Self::simulate_whitelisted(action_id, params_json).map_err(zbus::fdo::Error::InvalidArgs)
    }

    async fn execute_action(
        &self,
        #[zbus(connection)] conn: &zbus::Connection,
        #[zbus(header)] header: zbus::message::Header<'_>,
        action_id: &str,
        params_json: &str,
    ) -> zbus::fdo::Result<String> {
        self.ensure_authorized(conn, &header, ACTION_CLEANUP)
            .await?;
        Self::execute_whitelisted(action_id, params_json).map_err(zbus::fdo::Error::Failed)
    }

    async fn get_root_source_stats(
        &self,
        #[zbus(connection)] conn: &zbus::Connection,
        #[zbus(header)] header: zbus::message::Header<'_>,
    ) -> zbus::fdo::Result<String> {
        self.ensure_authorized(conn, &header, ACTION_READ_ROOT)
            .await?;
        let pacman = PacmanDb::load_default();
        let runner = SystemCommandRunner;
        let ctx = DetectorContext::system(std::path::PathBuf::from("/"), &pacman, None, &runner);
        let findings = run_all_detectors(&ctx);
        serde_json::to_string(&findings).map_err(|e| zbus::fdo::Error::Failed(e.to_string()))
    }

    async fn get_recent_fanotify_events(&self, since_seq: u64) -> String {
        let guard = self.fanotify_log.lock().expect("fanotify log mutex");
        let events = guard.since(since_seq);
        serde_json::to_string(&events).unwrap_or_else(|_| "[]".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_unlisted_actions_and_protected_paths() {
        let err = CendreHelperService::simulate_whitelisted("arbitrary_shell", "{}").unwrap_err();
        assert!(err.contains("non whitelistée"));

        let err2 =
            CendreHelperService::simulate_whitelisted("move_to_trash", r#"{"path":"/etc/passwd"}"#)
                .unwrap_err();
        assert!(err2.contains("protégé"));

        let ok = CendreHelperService::simulate_whitelisted("journal_vacuum", "{}").unwrap();
        assert!(ok.contains("journalctl"));
    }
}
