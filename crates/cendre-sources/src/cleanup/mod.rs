//! Nettoyage sûr : simulation et exécution des actions du catalogue.

mod audit;
mod catalog;
mod plan;
mod protect;
mod trash;

use std::path::PathBuf;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::pacman::PacmanDb;

pub use audit::{ActionLog, ActionLogEntry};
pub use catalog::{CleanupActionId, CleanupActionSpec, SafetyLevel, list_catalog};
pub use protect::{is_process_running, is_protected_path};
pub use trash::move_to_xdg_trash;

use plan::ActionPlan;

/// Paramètres d'une demande de simulation ou d'exécution.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CleanupRequest {
    pub action_id: String,
    pub path: Option<PathBuf>,
    pub keep_count: Option<u32>,
    pub permanent: bool,
}

/// Résultat d'une simulation à blanc (`--dry-run`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DryRunResult {
    pub action_id: String,
    pub title: String,
    pub exact_command: String,
    /// `None` quand aucune mesure fiable n'existe avant l'exécution.
    pub estimated_bytes: Option<u64>,
    /// L'espace n'est récupéré qu'au vidage de la corbeille.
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
    /// `None` quand l'espace libéré n'a pas pu être mesuré.
    pub bytes_freed: Option<u64>,
    pub success: bool,
    pub message: String,
    /// Renseigné si l'action a été exécutée mais n'a pas pu être journalisée.
    #[serde(default)]
    pub audit_warning: Option<String>,
}

/// Simule une action (dry-run) et retourne la commande exacte + estimation.
pub fn simulate_action(req: &CleanupRequest, pacman: &PacmanDb) -> Result<DryRunResult> {
    let spec = find_spec(&req.action_id)?;
    let plan = ActionPlan::build(spec.id, req, pacman)?;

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

/// Exécute une action whitelistée et enregistre son résultat, succès ou échec, dans `log`.
///
/// Un journal inaccessible ne masque jamais le résultat de l'action : il est signalé dans
/// `ExecutionResult::audit_warning`.
pub fn execute_action(
    req: &CleanupRequest,
    pacman: &PacmanDb,
    log: &ActionLog,
) -> Result<ExecutionResult> {
    let spec = find_spec(&req.action_id)?;
    let plan = ActionPlan::build(spec.id, req, pacman)?;
    let command = plan.operation.to_string();
    let outcome = plan.run();

    let (success, bytes_freed, message) = match &outcome {
        Ok(done) => (done.success, done.bytes_freed, done.message.clone()),
        Err(err) => (false, None, format!("{err:#}")),
    };
    let logged = log.append(&ActionLogEntry {
        timestamp: chrono::Utc::now().to_rfc3339(),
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
    use std::fs;

    use super::*;

    #[test]
    fn action_log_and_simulation_catalog_work() {
        let tmp = tempfile::tempdir().unwrap();
        let log = ActionLog {
            path: tmp.path().join("actions.log"),
        };
        log.append(&ActionLogEntry {
            timestamp: "2026-12-17T16:00:00Z".into(),
            action_id: "trash_empty".into(),
            command: "rm -rf ...".into(),
            dry_run: false,
            bytes_freed: Some(1024),
            success: true,
            message: "ok".into(),
        })
        .unwrap();
        assert_eq!(log.read_recent(10).len(), 1);

        let db = PacmanDb::default();
        assert_eq!(list_catalog().len(), 16);
        let sim = simulate_action(
            &CleanupRequest {
                action_id: "journal_vacuum".into(),
                ..Default::default()
            },
            &db,
        )
        .unwrap();
        assert!(sim.exact_command.contains("journalctl"));
        assert!(
            simulate_action(
                &CleanupRequest {
                    action_id: "rm_rf_root".into(),
                    ..Default::default()
                },
                &db,
            )
            .is_err()
        );
    }

    #[test]
    fn unwritable_log_does_not_hide_a_successful_action() {
        let tmp = tempfile::tempdir().unwrap();
        let target = tmp.path().join("cache");
        fs::write(&target, b"x").unwrap();
        let req = CleanupRequest {
            action_id: "move_to_trash".into(),
            path: Some(target.clone()),
            permanent: true,
            ..Default::default()
        };
        let log = ActionLog {
            path: "/proc/cendre/actions.log".into(),
        };

        let res = execute_action(&req, &PacmanDb::default(), &log).unwrap();

        assert!(res.success);
        assert!(!target.exists());
        assert!(res.audit_warning.is_some());
    }

    #[test]
    fn failed_action_is_logged() {
        let tmp = tempfile::tempdir().unwrap();
        let log = ActionLog {
            path: tmp.path().join("actions.log"),
        };
        let req = CleanupRequest {
            action_id: "move_to_trash".into(),
            path: Some(tmp.path().join("absent")),
            permanent: true,
            ..Default::default()
        };

        assert!(execute_action(&req, &PacmanDb::default(), &log).is_err());
        let entries = log.read_recent(1);
        assert_eq!(entries.len(), 1);
        assert!(!entries[0].success);
    }
}
