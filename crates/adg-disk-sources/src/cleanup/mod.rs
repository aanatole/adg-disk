//! Nettoyage sûr : simulation, exécution et élévation ponctuelle macOS.

mod audit;
mod catalog;
mod elevation;
mod plan;
mod protect;
mod trash;

use std::path::PathBuf;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::apps::AppRegistry;

pub use audit::{ActionLog, ActionLogEntry};
pub use catalog::{CleanupActionId, CleanupActionSpec, SafetyLevel, list_catalog};
pub use elevation::{ElevationMode, build_osascript_command, execute_elevated};
pub use protect::{is_process_running, is_protected_path, match_running_processes};
pub use trash::move_to_trash;

use plan::ActionPlan;

/// Paramètres d'une demande de simulation ou d'exécution.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CleanupRequest {
    pub action_id: String,
    pub path: Option<PathBuf>,
    pub permanent: bool,
}

/// Résultat d'une simulation à blanc (`--dry-run`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DryRunResult {
    pub action_id: String,
    pub title: String,
    pub exact_command: String,
    pub estimated_bytes: Option<u64>,
    pub moves_to_trash: bool,
    pub safety: SafetyLevel,
    pub reversible: bool,
    pub requires_root: bool,
    pub active_process_warning: Option<String>,
    pub details: String,
}

/// Résultat d'une exécution réelle.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExecutionResult {
    pub action_id: String,
    pub exact_command: String,
    pub bytes_freed: Option<u64>,
    pub success: bool,
    pub message: String,
    pub audit_warning: Option<String>,
}

/// Simule une action (dry-run) et retourne la commande exacte + estimation.
pub fn simulate_action(req: &CleanupRequest, apps: &AppRegistry) -> Result<DryRunResult> {
    let spec = find_spec(&req.action_id)?;
    let plan = ActionPlan::build(spec.id, req, apps)?;

    Ok(DryRunResult {
        action_id: spec.id_str,
        title: spec.title,
        exact_command: plan.operation.to_string(),
        estimated_bytes: plan.estimate(),
        moves_to_trash: plan.moves_to_trash(),
        safety: spec.safety,
        reversible: spec.reversible && !req.permanent,
        requires_root: spec.requires_root,
        details: plan.details(),
        active_process_warning: plan.blocker,
    })
}

/// Exécute une action whitelistée et enregistre son résultat dans `log`.
pub fn execute_action(
    req: &CleanupRequest,
    apps: &AppRegistry,
    log: &ActionLog,
) -> Result<ExecutionResult> {
    let spec = find_spec(&req.action_id)?;
    let plan = ActionPlan::build(spec.id, req, apps)?;
    let command = plan.operation.to_string();
    let outcome = plan.run();

    let (success, bytes_freed, message) = match &outcome {
        Ok(done) => (done.success, done.bytes_freed, done.message.clone()),
        Err(err) => (false, None, format!("{err:#}")),
    };
    let logged = log.append(&ActionLogEntry {
        timestamp: jiff::Timestamp::now().to_string(),
        action_id: spec.id_str.clone(),
        command: command.clone(),
        dry_run: false,
        bytes_freed,
        success,
        message: message.clone(),
    });
    outcome?;

    Ok(ExecutionResult {
        action_id: spec.id_str,
        exact_command: command,
        bytes_freed,
        success,
        message,
        audit_warning: logged
            .err()
            .map(|err| format!("Journal {} non écrit : {err:#}", log.path.display())),
    })
}

fn find_spec(action_id: &str) -> Result<CleanupActionSpec> {
    let id = CleanupActionId::parse(action_id)
        .with_context(|| format!("action non autorisée : {action_id}"))?;
    list_catalog()
        .into_iter()
        .find(|spec| spec.id == id)
        .with_context(|| format!("action absente du catalogue : {action_id}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn action_log_and_simulation_catalog_work() {
        let tmp = tempfile::tempdir().unwrap();
        let log = ActionLog {
            path: tmp.path().join("actions.log"),
        };
        log.append(&ActionLogEntry {
            timestamp: "2026-12-24T12:00:00Z".into(),
            action_id: "trash_empty".into(),
            command: "rm -rf ~/.Trash/*".into(),
            dry_run: false,
            bytes_freed: Some(1024),
            success: true,
            message: "ok".into(),
        })
        .unwrap();
        assert_eq!(log.read_recent(10).len(), 1);

        let apps = AppRegistry::default();
        assert_eq!(list_catalog().len(), 16);
        let sim = simulate_action(
            &CleanupRequest {
                action_id: "tm_thin_snapshots".into(),
                path: None,
                permanent: false,
            },
            &apps,
        )
        .unwrap();
        assert!(sim.requires_root);
        assert!(sim.exact_command.contains("tmutil"));
    }
}
