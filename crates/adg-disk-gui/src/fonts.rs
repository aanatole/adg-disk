//! Polices du système macOS : Inter / SF Pro pour le texte, JetBrains Mono / SF Mono pour les chemins.
//!
//! Sans elles, egui garde ses polices intégrées : l'application reste lisible sans dépendance.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use egui::{FontData, FontDefinitions, FontFamily};

const TEXT_FILES: [&str; 4] = [
    "Inter-Regular.otf",
    "Inter-Regular.ttf",
    "InterVariable.ttf",
    "SFNS.ttf",
];
const MONO_FILES: [&str; 4] = [
    "JetBrainsMonoNerdFont-Regular.ttf",
    "JetBrainsMono-Regular.ttf",
    "SFNSMono.ttf",
    "Andale Mono.ttf",
];

fn font_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        dirs.push(home.join("Library/Fonts"));
    }
    dirs.push(PathBuf::from("/Library/Fonts"));
    dirs.push(PathBuf::from("/System/Library/Fonts"));
    dirs.push(PathBuf::from("/System/Library/Fonts/Supplemental"));
    dirs
}

pub fn install(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let dirs = font_dirs();
    prefer(&mut fonts, FontFamily::Proportional, &dirs, &TEXT_FILES);
    prefer(&mut fonts, FontFamily::Monospace, &dirs, &MONO_FILES);
    ctx.set_fonts(fonts);
}

fn prefer(fonts: &mut FontDefinitions, family: FontFamily, bases: &[PathBuf], files: &[&str]) {
    let Some(path) = bases.iter().find_map(|base| find_font(base, files)) else {
        return;
    };
    let Ok(data) = std::fs::read(&path) else {
        return;
    };
    let name = files[0].to_string();
    fonts
        .font_data
        .insert(name.clone(), Arc::new(FontData::from_owned(data)));
    fonts.families.entry(family).or_default().insert(0, name);
}

/// Cherche dans `base` et deux niveaux de sous-dossiers, dans l'ordre de `files`.
fn find_font(base: &Path, files: &[&str]) -> Option<PathBuf> {
    let mut dirs = vec![base.to_path_buf()];
    let mut next = 0;
    while next < dirs.len() {
        let dir = dirs[next].clone();
        next += 1;
        let depth = dir.strip_prefix(base).map_or(0, |p| p.components().count());
        if depth < 2
            && let Ok(entries) = std::fs::read_dir(&dir)
        {
            dirs.extend(entries.flatten().map(|e| e.path()).filter(|p| p.is_dir()));
        }
    }
    files
        .iter()
        .find_map(|file| dirs.iter().map(|d| d.join(file)).find(|p| p.is_file()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn find_font_follows_file_order_and_ignores_missing_dir() {
        let tmp = tempfile::tempdir().unwrap();
        let nested = tmp.path().join("Inter");
        std::fs::create_dir_all(&nested).unwrap();
        std::fs::write(tmp.path().join("b.ttf"), b"").unwrap();
        std::fs::write(nested.join("a.otf"), b"").unwrap();

        assert_eq!(
            find_font(tmp.path(), &["a.otf", "b.ttf"]),
            Some(nested.join("a.otf"))
        );
        assert_eq!(find_font(tmp.path(), &["c.ttf"]), None);
        assert_eq!(find_font(&tmp.path().join("absent"), &["a.otf"]), None);
    }
}
