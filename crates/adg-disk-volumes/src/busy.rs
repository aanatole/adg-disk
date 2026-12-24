//! Processus qui empêchent un démontage sur macOS (via `lsof -nP -F pc`).

use std::collections::HashSet;
use std::path::Path;
use std::process::Command;

/// Processus visibles qui tiennent un fichier ou un dossier ouvert sous `mount_point`.
pub fn processes_using(mount_point: &Path) -> Vec<String> {
    let Ok(out) = Command::new("lsof")
        .args(["-nP", "-F", "pc", "--"])
        .arg(mount_point)
        .output()
    else {
        return Vec::new();
    };
    let stdout = String::from_utf8_lossy(&out.stdout);
    parse_lsof_busy(&stdout)
}

/// Parse la sortie `lsof -nP -F pc` en liste dédupliquée `nom (pid)`.
pub fn parse_lsof_busy(output: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut found = Vec::new();
    let mut cur_pid: Option<u32> = None;

    for line in output.lines() {
        let Some((prefix, val)) = line.split_at_checked(1) else {
            continue;
        };
        match prefix {
            "p" => {
                cur_pid = val.parse::<u32>().ok();
            }
            "c" => {
                if let Some(pid) = cur_pid
                    && seen.insert(pid)
                {
                    found.push(format!("{val} ({pid})"));
                }
            }
            _ => {}
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_lsof_busy_and_deduplicates_pids() {
        let sample = "p424\ncFinder\np424\ncFinder\np888\ncQuickTime\n";
        assert_eq!(
            parse_lsof_busy(sample),
            vec!["Finder (424)", "QuickTime (888)"]
        );
    }
}
