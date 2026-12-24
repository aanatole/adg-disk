//! Polices du système : Inter pour le texte, JetBrains Mono pour les chemins et commandes.
//!
//! Sans elles, egui garde ses polices intégrées : l'application reste lisible sans dépendance.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use egui::{FontData, FontDefinitions, FontFamily};

const FONTS_DIR: &str = "/usr/share/fonts";
const TEXT_FILES: [&str; 3] = [
    "Inter-Regular.otf",
    "Inter-Regular.ttf",
    "InterVariable.ttf",
];
const MONO_FILES: [&str; 2] = [
    "JetBrainsMonoNerdFont-Regular.ttf",
    "JetBrainsMono-Regular.ttf",
];

pub fn install(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let base = Path::new(FONTS_DIR);
    prefer(&mut fonts, FontFamily::Proportional, base, &TEXT_FILES);
    prefer(&mut fonts, FontFamily::Monospace, base, &MONO_FILES);
    ctx.set_fonts(fonts);
}

/// Place la première police trouvée en tête de `family`, les polices intégrées servant de repli.
fn prefer(fonts: &mut FontDefinitions, family: FontFamily, base: &Path, files: &[&str]) {
    let Some(data) = find_font(base, files).and_then(|path| std::fs::read(path).ok()) else {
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
        let nested = tmp.path().join("opentype/inter");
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
