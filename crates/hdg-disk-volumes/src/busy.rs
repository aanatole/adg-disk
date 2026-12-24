//! Processus qui empêchent un démontage.

use std::path::Path;

/// Processus visibles de l'utilisateur qui tiennent un fichier ou un dossier sous `mount_point`.
pub fn processes_using(mount_point: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for entry in entries.flatten() {
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|name| name.parse::<u32>().ok())
        else {
            continue;
        };
        let proc_dir = entry.path();
        let points_inside =
            |link: &Path| std::fs::read_link(link).is_ok_and(|path| path.starts_with(mount_point));
        let in_use = points_inside(&proc_dir.join("cwd"))
            || std::fs::read_dir(proc_dir.join("fd"))
                .is_ok_and(|fds| fds.flatten().any(|fd| points_inside(&fd.path())));
        if in_use {
            let name = std::fs::read_to_string(proc_dir.join("comm")).unwrap_or_default();
            found.push(format!("{} ({pid})", name.trim()));
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_current_process_by_its_working_directory() {
        let cwd = std::env::current_dir().unwrap();
        let pid = format!("({})", std::process::id());
        assert!(
            processes_using(&cwd)
                .iter()
                .any(|name| name.ends_with(&pid))
        );
        assert!(processes_using(Path::new("/chemin/absent")).is_empty());
    }
}
