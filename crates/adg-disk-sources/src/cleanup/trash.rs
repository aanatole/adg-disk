//! Corbeille native macOS (`~/.Trash` et `/Volumes/<vol>/.Trashes/<uid>`).

use std::ffi::{OsStr, OsString};
use std::fs::{self, DirBuilder, File, FileTimes, Metadata};
use std::io::ErrorKind;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

use adg_disk_core::MountTable;
use anyhow::{Context, Result, bail};

use super::protect::is_plain_absolute;

/// Déplace un fichier, lien symbolique ou dossier vers la Corbeille macOS.
///
/// Un élément situé sur un volume externe est déplacé vers `/Volumes/<vol>/.Trashes/<uid>` ;
/// si elle n'est pas utilisable, il est copié dans `~/.Trash` puis supprimé.
/// Le dernier composant n'est jamais suivi.
pub fn move_to_trash(path: &Path) -> Result<PathBuf> {
    let source = Source::resolve(path)?;
    let home = home_trash_dir()?;

    if device_of(&home)? != source.meta.dev() {
        if let Ok(volume_trash) = volume_trash_dir(&source.path) {
            match store_in(&volume_trash, &source, Transfer::Rename) {
                Err(err) if is_cross_device(&err) => {}
                result => return result,
            }
        }
        return store_in(&home, &source, Transfer::Copy);
    }

    match store_in(&home, &source, Transfer::Rename) {
        Err(err) if is_cross_device(&err) => store_in(&home, &source, Transfer::Copy),
        result => result,
    }
}

/// Corbeille personnelle macOS (`~/.Trash`).
pub(super) fn home_trash_dir() -> Result<PathBuf> {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .context("HOME introuvable")?;
    Ok(home.join(".Trash"))
}

fn volume_trash_dir(source_path: &Path) -> Result<PathBuf> {
    let mounts = MountTable::load();
    let mount_point = mounts
        .mount_for_path(source_path)
        .context("point de montage introuvable")?
        .mount_point
        .clone();
    let uid = unsafe { libc::geteuid() };
    let root = mount_point.join(".Trashes").join(uid.to_string());
    create_private_dir(&root)?;
    let meta = fs::symlink_metadata(&root)?;
    if !meta.is_dir() || meta.uid() != uid {
        bail!("corbeille de volume non fiable : {}", root.display());
    }
    Ok(root)
}

/// Vide définitivement le contenu d'une corbeille (`~/.Trash`).
pub(super) fn empty_trash(trash: &Path) -> Result<()> {
    let entries = match fs::read_dir(trash) {
        Ok(entries) => entries,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(err).with_context(|| format!("lecture de {}", trash.display())),
    };
    for entry in entries {
        remove_any(&entry?.path())?;
    }
    Ok(())
}

/// Supprime un fichier, un lien (sans toucher à sa cible) ou un répertoire complet.
pub(super) fn remove_any(path: &Path) -> Result<()> {
    let meta = fs::symlink_metadata(path)?;
    if meta.is_dir() {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    }
    .with_context(|| format!("suppression de {}", path.display()))
}

struct Source {
    path: PathBuf,
    name: OsString,
    meta: Metadata,
}

impl Source {
    fn resolve(path: &Path) -> Result<Self> {
        if !is_plain_absolute(path) {
            bail!("chemin relatif, `.` ou `..` refusé : {}", path.display());
        }
        let meta = fs::symlink_metadata(path)
            .with_context(|| format!("chemin inexistant : {}", path.display()))?;
        let parent = path
            .parent()
            .context("racine impossible à mettre à la corbeille")?;
        let name = path.file_name().context("nom de fichier manquant")?;
        let parent = fs::canonicalize(parent)
            .with_context(|| format!("parent inaccessible : {}", parent.display()))?;
        Ok(Self {
            path: parent.join(name),
            name: name.to_os_string(),
            meta,
        })
    }
}

#[derive(Clone, Copy)]
enum Transfer {
    Rename,
    Copy,
}

fn device_of(path: &Path) -> Result<u64> {
    path.ancestors()
        .find_map(|dir| fs::metadata(dir).ok())
        .map(|meta| meta.dev())
        .context("corbeille inaccessible")
}

fn store_in(trash_dir: &Path, source: &Source, transfer: Transfer) -> Result<PathBuf> {
    create_private_dir(trash_dir)?;
    let dest = unique_dest_path(trash_dir, &source.name);

    match transfer {
        Transfer::Rename => fs::rename(&source.path, &dest).map_err(anyhow::Error::from)?,
        Transfer::Copy => {
            copy_tree(&source.path, &dest, source.meta.dev()).inspect_err(|_| {
                let _ = remove_any(&dest);
            })?;
            remove_any(&source.path)?;
        }
    }
    Ok(dest)
}

fn unique_dest_path(trash_dir: &Path, name: &OsStr) -> PathBuf {
    let direct = trash_dir.join(name);
    if fs::symlink_metadata(&direct).is_err() {
        return direct;
    }
    let name_str = name.to_string_lossy();
    let (stem, ext) = split_stem_ext(&name_str);
    for n in 2u32..10_000 {
        let candidate_name = if ext.is_empty() {
            format!("{stem} {n}")
        } else {
            format!("{stem} {n}.{ext}")
        };
        let candidate = trash_dir.join(candidate_name);
        if fs::symlink_metadata(&candidate).is_err() {
            return candidate;
        }
    }
    trash_dir.join(format!("{}-{}.trash", name_str, std::process::id()))
}

fn split_stem_ext(name: &str) -> (&str, &str) {
    if let Some((stem, ext)) = name.rsplit_once('.')
        && !stem.is_empty()
    {
        (stem, ext)
    } else {
        (name, "")
    }
}

fn is_cross_device(err: &anyhow::Error) -> bool {
    err.downcast_ref::<std::io::Error>()
        .and_then(|io| io.raw_os_error())
        == Some(libc::EXDEV)
}

fn create_private_dir(path: &Path) -> Result<()> {
    if path.exists() {
        return Ok(());
    }
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)
        .with_context(|| format!("création de {}", path.display()))
}

fn copy_tree(src: &Path, dst: &Path, root_dev: u64) -> Result<()> {
    let meta = fs::symlink_metadata(src)?;
    if meta.dev() != root_dev {
        bail!("montage imbriqué refusé : {}", src.display());
    }
    let file_type = meta.file_type();
    if file_type.is_symlink() {
        let target = fs::read_link(src)?;
        std::os::unix::fs::symlink(target, dst)?;
        return Ok(());
    }
    if file_type.is_file() {
        fs::copy(src, dst)?;
        fs::set_permissions(dst, meta.permissions())?;
        if let Ok(mtime) = meta.modified()
            && let Ok(f) = File::options().write(true).open(dst)
        {
            let _ = f.set_times(FileTimes::new().set_modified(mtime));
        }
        return Ok(());
    }
    if file_type.is_dir() {
        DirBuilder::new()
            .mode(meta.permissions().mode() | 0o700)
            .create(dst)?;
        for entry in fs::read_dir(src)? {
            let entry = entry?;
            let child_src = entry.path();
            let child_dst = dst.join(entry.file_name());
            copy_tree(&child_src, &child_dst, root_dev)?;
        }
        fs::set_permissions(dst, fs::Permissions::from_mode(meta.permissions().mode()))?;
        return Ok(());
    }
    let _ = OsStr::from_bytes(b"");
    bail!("type de fichier spécial non supporté : {}", src.display());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stores_in_trash_and_avoids_name_collisions() {
        let tmp = tempfile::tempdir().unwrap();
        let trash = tmp.path().join(".Trash");
        fs::create_dir_all(&trash).unwrap();

        let f1 = tmp.path().join("rapport.pdf");
        let f2_dir = tmp.path().join("sub");
        fs::create_dir_all(&f2_dir).unwrap();
        let f2 = f2_dir.join("rapport.pdf");
        fs::write(&f1, b"first").unwrap();
        fs::write(&f2, b"second").unwrap();

        let s1 = Source::resolve(&f1).unwrap();
        let d1 = store_in(&trash, &s1, Transfer::Rename).unwrap();
        assert_eq!(d1.file_name().unwrap(), "rapport.pdf");
        assert!(!f1.exists());

        let s2 = Source::resolve(&f2).unwrap();
        let d2 = store_in(&trash, &s2, Transfer::Rename).unwrap();
        assert_eq!(d2.file_name().unwrap(), "rapport 2.pdf");
        assert!(!f2.exists());

        empty_trash(&trash).unwrap();
        assert!(fs::read_dir(&trash).unwrap().next().is_none());
    }
}
