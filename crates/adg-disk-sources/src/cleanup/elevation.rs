//! Élévation ponctuelle de privilèges sur macOS (sans démon permanent).
//!
//! - En CLI : `sudo <commande>`
//! - En GUI : `/usr/bin/osascript -e 'do shell script "<commande>" with administrator privileges'`
//!
//! Seules les actions whitelistées sans chemin libre (`CleanupActionId::allowed_with_elevation`)
//! sont autorisées.

use std::process::Command;

use anyhow::{Context, Result, bail};

use super::audit::{ActionLog, ActionLogEntry};
use super::catalog::CleanupActionId;
use super::plan::{ActionPlan, Operation, shell_quote};
use super::{CleanupRequest, ExecutionResult};
use crate::apps::AppRegistry;

/// Mode d'élévation administrateur.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ElevationMode {
    Sudo,
    GuiPrompt,
}

/// Exécute une action whitelistée avec privilèges administrateur ponctuels.
pub fn execute_elevated(
    req: &CleanupRequest,
    apps: &AppRegistry,
    log: &ActionLog,
    mode: ElevationMode,
) -> Result<ExecutionResult> {
    let id = CleanupActionId::parse(&req.action_id)
        .with_context(|| format!("action non autorisée : {}", req.action_id))?;
    if !id.allowed_with_elevation() {
        bail!(
            "l'action {} n'est pas autorisée avec élévation administrateur",
            id.as_str()
        );
    }
    if req.path.is_some() {
        bail!("aucun chemin libre n'est accepté en mode privilégié");
    }

    let plan = ActionPlan::build(id, req, apps)?;
    let command_display = plan.operation.to_string();
    let Operation::Commands(cmds) = &plan.operation else {
        bail!("opération privilégiée invalide");
    };
    let shell_line = cmds
        .iter()
        .map(|c| {
            let mut parts = vec![shell_quote(c.program)];
            for arg in &c.args {
                parts.push(shell_quote(arg));
            }
            parts.join(" ")
        })
        .collect::<Vec<_>>()
        .join(" && ");

    let (success, message) = match mode {
        ElevationMode::Sudo => run_via_sudo(cmds)?,
        ElevationMode::GuiPrompt => run_via_osascript(&shell_line)?,
    };

    let logged = log.append(&ActionLogEntry {
        timestamp: jiff::Timestamp::now().to_string(),
        action_id: id.as_str().to_string(),
        command: command_display.clone(),
        dry_run: false,
        bytes_freed: None,
        success,
        message: message.clone(),
    });

    if !success {
        bail!("{message}");
    }

    Ok(ExecutionResult {
        action_id: id.as_str().to_string(),
        exact_command: command_display,
        bytes_freed: None,
        success,
        message,
        audit_warning: logged
            .err()
            .map(|err| format!("Journal {} non écrit : {err:#}", log.path.display())),
    })
}

fn run_via_sudo(cmds: &[super::plan::CommandSpec]) -> Result<(bool, String)> {
    for cmd in cmds {
        let status = Command::new("sudo")
            .arg(cmd.program)
            .args(&cmd.args)
            .status()
            .with_context(|| format!("impossible d'exécuter sudo {}", cmd.program))?;
        if !status.success() {
            return Ok((
                false,
                format!(
                    "sudo {} a échoué (code {})",
                    cmd.program,
                    status.code().unwrap_or(-1)
                ),
            ));
        }
    }
    Ok((true, "Terminé avec privilèges administrateur".into()))
}

/// Construit le script AppleScript sécurisé pour une commande shell déjà échappée.
pub fn build_osascript_command(shell_line: &str) -> String {
    let escaped = shell_line.replace('\\', "\\\\").replace('"', "\\\"");
    format!("do shell script \"{escaped}\" with administrator privileges")
}

fn run_via_osascript(shell_line: &str) -> Result<(bool, String)> {
    if !cfg!(target_os = "macos") {
        bail!("l'invite administrateur osascript n'est disponible que sur macOS");
    }
    let script = build_osascript_command(shell_line);
    let out = Command::new("/usr/bin/osascript")
        .args(["-e", &script])
        .output()
        .context("impossible de lancer osascript")?;
    let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
    let message = if !stdout.is_empty() {
        stdout
    } else if !stderr.is_empty() {
        stderr
    } else if out.status.success() {
        "Terminé avec privilèges administrateur".into()
    } else {
        "Autorisation annulée ou commande en échec".into()
    };
    Ok((out.status.success(), message))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn osascript_escapes_quotes_and_backslashes() {
        assert_eq!(
            build_osascript_command(r#"tmutil "test" \a"#),
            r#"do shell script "tmutil \"test\" \\a" with administrator privileges"#
        );
    }

    #[test]
    fn rejects_non_whitelisted_and_path_bearing_requests() {
        let tmp = tempfile::tempdir().unwrap();
        let log = ActionLog {
            path: tmp.path().join("actions.log"),
        };
        let apps = AppRegistry::default();

        let err = execute_elevated(
            &CleanupRequest {
                action_id: "move_to_trash".into(),
                path: Some("/tmp/x".into()),
                ..Default::default()
            },
            &apps,
            &log,
            ElevationMode::GuiPrompt,
        )
        .unwrap_err();
        assert!(err.to_string().contains("non") || err.to_string().contains("autorisée"));

        let err_path = execute_elevated(
            &CleanupRequest {
                action_id: "tm_thin_snapshots".into(),
                path: Some("/tmp/evil".into()),
                ..Default::default()
            },
            &apps,
            &log,
            ElevationMode::Sudo,
        )
        .unwrap_err();
        assert!(err_path.to_string().contains("chemin"));
    }
}
