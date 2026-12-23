//! Corbeille XDG FreeDesktop.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

/// Déplace un fichier, lien symbolique ou dossier vers la corbeille XDG FreeDesktop (`files/` + `info/*.trashinfo`).
///
/// Ne canonicalise jamais le dernier composant : un lien symbolique est mis à la corbeille en tant que lien,
/// sans toucher à sa cible.
pub fn move_to_xdg_trash(path: &Path, trash_dir_override: Option<&Path>) -> Result<PathBuf> {
    use std::path::Component;

    if !path.is_absolute() {
        bail!("chemin relatif refusé : {}", path.display());
    }
    if path
        .components()
        .any(|c| matches!(c, Component::ParentDir | Component::CurDir))
    {
        bail!("composant . ou .. refusé : {}", path.display());
    }

    let meta = fs::symlink_metadata(path)
        .with_context(|| format!("chemin inexistant : {}", path.display()))?;

    // Résoudre uniquement le parent sans suivre le dernier composant.
    let parent = path
        .parent()
        .context("racine impossible à mettre à la corbeille")?;
    let file_name = path.file_name().context("nom de fichier manquant")?;
    let canon_parent = fs::canonicalize(parent)
        .with_context(|| format!("parent inaccessible : {}", parent.display()))?;
    let abs_path = canon_parent.join(file_name);

    let trash_root = match trash_dir_override {
        Some(dir) => dir.to_path_buf(),
        None => {
            let data_home = std::env::var_os("XDG_DATA_HOME")
                .map(PathBuf::from)
                .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
                .context("HOME / XDG_DATA_HOME introuvable")?;
            data_home.join("Trash")
        }
    };

    let files_dir = trash_root.join("files");
    let info_dir = trash_root.join("info");
    fs::create_dir_all(&files_dir)?;
    fs::create_dir_all(&info_dir)?;

    let base_name = abs_path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "item".to_string());

    let mut candidate_name = base_name.clone();
    let mut counter = 1u32;
    while files_dir.join(&candidate_name).exists()
        || fs::symlink_metadata(files_dir.join(&candidate_name)).is_ok()
        || info_dir
            .join(format!("{candidate_name}.trashinfo"))
            .exists()
    {
        candidate_name = format!("{base_name}.{counter}");
        counter += 1;
    }

    let dest_file = files_dir.join(&candidate_name);
    let dest_info = info_dir.join(format!("{candidate_name}.trashinfo"));
    let deletion_date = chrono::Local::now().format("%Y-%m-%dT%H:%M:%S");
    let info_content = format!(
        "[Trash Info]\nPath={}\nDeletionDate={}\n",
        percent_encode_trash_path(&abs_path),
        deletion_date
    );
    fs::write(&dest_info, info_content)?;

    if fs::rename(&abs_path, &dest_file).is_err() {
        // Repli si changement de système de fichiers (EXDEV).
        if meta.file_type().is_symlink() {
            let target = fs::read_link(&abs_path)?;
            std::os::unix::fs::symlink(target, &dest_file)?;
            fs::remove_file(&abs_path)?;
        } else if meta.is_dir() {
            copy_dir_recursive(&abs_path, &dest_file)?;
            fs::remove_dir_all(&abs_path)?;
        } else {
            fs::copy(&abs_path, &dest_file)?;
            fs::remove_file(&abs_path)?;
        }
    }

    Ok(dest_file)
}

fn percent_encode_trash_path(path: &Path) -> String {
    let s = path.to_string_lossy();
    let mut out = String::with_capacity(s.len());
    for b in s.as_bytes() {
        match *b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'/' | b'-' | b'_' | b'.' => {
                out.push(*b as char)
            }
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let p = entry.path();
        let target = dst.join(entry.file_name());
        if p.is_dir() {
            copy_dir_recursive(&p, &target)?;
        } else {
            fs::copy(&p, &target)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xdg_trash_creates_trashinfo_and_moves_file() {
        let tmp = tempfile::tempdir().unwrap();
        let trash = tmp.path().join("Trash");
        let file = tmp.path().join("old cache.bin");
        fs::write(&file, b"hello").unwrap();

        let dest = move_to_xdg_trash(&file, Some(&trash)).unwrap();
        assert!(!file.exists());
        assert!(dest.exists());
        let info = fs::read_to_string(trash.join("info/old cache.bin.trashinfo")).unwrap();
        assert!(info.contains("[Trash Info]"));
        assert!(info.contains("%20"));
    }

    #[test]
    fn xdg_trash_moves_symlink_without_touching_target() {
        let tmp = tempfile::tempdir().unwrap();
        let trash = tmp.path().join("Trash");
        let project_dir = tmp.path().join("braise_project");
        fs::create_dir_all(&project_dir).unwrap();
        let target_file = project_dir.join("Cargo.toml");
        fs::write(&target_file, b"[package]\nname = \"braise\"\n").unwrap();

        let symlink_in_cache = tmp.path().join("cache_link");
        std::os::unix::fs::symlink(&target_file, &symlink_in_cache).unwrap();

        let dest = move_to_xdg_trash(&symlink_in_cache, Some(&trash)).unwrap();
        assert!(
            fs::symlink_metadata(&symlink_in_cache).is_err(),
            "le lien doit avoir été déplacé"
        );
        assert!(
            fs::symlink_metadata(&dest)
                .unwrap()
                .file_type()
                .is_symlink(),
            "l'objet dans la corbeille doit être le lien symbolique"
        );
        assert!(target_file.exists(), "la cible du lien doit rester intacte");
    }
}
