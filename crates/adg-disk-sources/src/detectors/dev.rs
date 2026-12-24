//! Détecteurs liés au développement sur macOS (cargo, rustup, CocoaPods, SwiftPM, npm, pip, uv, go, gradle, etc.).

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use adg_disk_core::Confidence;

use super::{DetectorContext, SourceCategory, SourceDetailItem, SourceDetector, SourceFinding};
use crate::markers::parse_cargo_package_name;

/// Artefacts `*/target/` de Cargo.
pub struct CargoTargetsDetector;

impl SourceDetector for CargoTargetsDetector {
    fn id(&self) -> &'static str {
        "cargo_targets"
    }

    fn detect(&self, ctx: &DetectorContext<'_>) -> Option<SourceFinding> {
        let mut target_dirs: HashSet<PathBuf> = HashSet::new();

        for dir in ctx.find_dirs_matching(|p| {
            p.file_name().and_then(|n| n.to_str()) == Some("target")
                && (p.join("CACHEDIR.TAG").is_file()
                    || p.parent()
                        .is_some_and(|par| par.join("Cargo.toml").is_file()))
        }) {
            target_dirs.insert(dir);
        }

        if ctx.tree.is_none() {
            for base in [
                ctx.home.clone(),
                ctx.home.join("Developer"),
                ctx.home.join("Projets"),
                ctx.home.join("Projects"),
                ctx.home.join("Code"),
                ctx.home.join("src"),
                ctx.home.join("dev"),
            ] {
                if base.is_dir() {
                    scan_for_cargo_targets(&base, 0, 4, &mut target_dirs);
                }
            }
        }

        let mut items = Vec::new();
        let mut total_alloc = 0u64;
        let mut total_app = 0u64;
        let mut paths = Vec::new();

        for dir in target_dirs {
            let (alloc, app, _) = ctx.measure_path(&dir);
            if alloc == 0 {
                continue;
            }
            let proj_name = dir
                .parent()
                .and_then(|p| {
                    parse_cargo_package_name(&p.join("Cargo.toml"))
                        .or_else(|| p.file_name().map(|n| n.to_string_lossy().into_owned()))
                })
                .unwrap_or_else(|| dir.to_string_lossy().into_owned());

            total_alloc = total_alloc.saturating_add(alloc);
            total_app = total_app.saturating_add(app);
            paths.push(dir.clone());
            items.push(SourceDetailItem {
                label: proj_name,
                path: Some(dir),
                allocated_bytes: alloc,
                apparent_bytes: app,
            });
        }

        if items.is_empty() {
            return None;
        }
        items.sort_unstable_by_key(|i| std::cmp::Reverse(i.allocated_bytes));

        Some(SourceFinding {
            id: self.id().to_string(),
            name: "Artefacts Cargo (target/)".to_string(),
            program: "cargo".to_string(),
            category: SourceCategory::Dev,
            allocated_bytes: total_alloc,
            apparent_bytes: total_app,
            paths,
            items,
            recommended_action: Some("cargo clean (par projet)".to_string()),
            action_id: Some("cargo_clean_project".to_string()),
            confidence: Confidence::Certain,
            requires_root: false,
            notes: Some("Détectés via CACHEDIR.TAG ou Cargo.toml voisin".to_string()),
        })
    }
}

fn scan_for_cargo_targets(dir: &Path, depth: usize, max_depth: usize, out: &mut HashSet<PathBuf>) {
    if depth > max_depth {
        return;
    }
    let name = dir.file_name().and_then(|n| n.to_str()).unwrap_or("");
    if name == ".git" || name == "node_modules" || name == "Library" {
        return;
    }
    if name == "target"
        && (dir.join("CACHEDIR.TAG").is_file()
            || dir.parent().is_some_and(|p| p.join("Cargo.toml").is_file()))
    {
        out.insert(dir.to_path_buf());
        return;
    }
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                scan_for_cargo_targets(&p, depth + 1, max_depth, out);
            }
        }
    }
}

/// Caches globaux Cargo & Rustup (`~/.cargo/registry`, `~/.cargo/git`, `~/.rustup/toolchains`).
pub struct CargoRustupCacheDetector;

impl SourceDetector for CargoRustupCacheDetector {
    fn id(&self) -> &'static str {
        "cargo_rustup_cache"
    }

    fn detect(&self, ctx: &DetectorContext<'_>) -> Option<SourceFinding> {
        let candidates = [
            ("cargo registry", ctx.home.join(".cargo/registry")),
            ("cargo git", ctx.home.join(".cargo/git")),
            ("rustup toolchains", ctx.home.join(".rustup/toolchains")),
        ];
        collect_paths_finding(
            self.id(),
            "Caches Cargo & Rustup",
            "cargo / rustup",
            SourceCategory::Dev,
            &candidates,
            Some("cargo-cache -a / rustup toolchain uninstall"),
            Some("cargo_gc"),
            ctx,
        )
    }
}

/// Autres caches de développement macOS (SwiftPM, CocoaPods, npm, Yarn, pnpm, pip, uv, Go, Gradle, JetBrains, sccache, Blender, Godot).
pub struct OtherDevCachesDetector;

impl SourceDetector for OtherDevCachesDetector {
    fn id(&self) -> &'static str {
        "other_dev_caches"
    }

    fn detect(&self, ctx: &DetectorContext<'_>) -> Option<SourceFinding> {
        let lib_caches = ctx.home.join("Library/Caches");
        let candidates = [
            ("SwiftPM", lib_caches.join("org.swift.swiftpm")),
            ("CocoaPods", lib_caches.join("CocoaPods")),
            ("npm", ctx.home.join(".npm")),
            ("Yarn", lib_caches.join("Yarn")),
            ("pnpm", ctx.home.join("Library/pnpm/store")),
            ("pip (macOS)", lib_caches.join("pip")),
            ("pip (~/.cache)", ctx.home.join(".cache/pip")),
            ("uv", ctx.home.join(".cache/uv")),
            ("go-build (macOS)", lib_caches.join("go-build")),
            ("go-build (~/.cache)", ctx.home.join(".cache/go-build")),
            ("gradle", ctx.home.join(".gradle/caches")),
            ("JetBrains", lib_caches.join("JetBrains")),
            ("sccache", lib_caches.join("Mozilla.sccache")),
            (
                "Blender",
                ctx.home.join("Library/Application Support/Blender"),
            ),
            ("Godot", ctx.home.join("Library/Application Support/Godot")),
        ];
        collect_paths_finding(
            self.id(),
            "Autres caches dev (SwiftPM, CocoaPods, npm, pip, Go…)",
            "outils dev",
            SourceCategory::Dev,
            &candidates,
            Some("Purge ciblée par outil / corbeille macOS"),
            Some("user_cache_trash"),
            ctx,
        )
    }
}

/// Utilitaire réutilisable : agrège une liste `(label, path)` en un `SourceFinding`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn collect_paths_finding(
    id: &str,
    name: &str,
    program: &str,
    category: SourceCategory,
    candidates: &[(&str, PathBuf)],
    recommended_action: Option<&str>,
    action_id: Option<&str>,
    ctx: &DetectorContext<'_>,
) -> Option<SourceFinding> {
    let mut items = Vec::new();
    let mut paths = Vec::new();
    let mut total_alloc = 0u64;
    let mut total_app = 0u64;
    let mut denied = false;

    for (label, path) in candidates {
        if !path.exists() {
            continue;
        }
        let (alloc, app, d) = ctx.measure_path(path);
        if d {
            denied = true;
        }
        if alloc == 0 && app == 0 && !d {
            continue;
        }
        total_alloc = total_alloc.saturating_add(alloc);
        total_app = total_app.saturating_add(app);
        paths.push(path.clone());
        items.push(SourceDetailItem {
            label: (*label).to_string(),
            path: Some(path.clone()),
            allocated_bytes: alloc,
            apparent_bytes: app,
        });
    }

    if items.is_empty() {
        return None;
    }
    items.sort_unstable_by_key(|i| std::cmp::Reverse(i.allocated_bytes));

    Some(SourceFinding {
        id: id.to_string(),
        name: name.to_string(),
        program: program.to_string(),
        category,
        allocated_bytes: total_alloc,
        apparent_bytes: total_app,
        paths,
        items,
        recommended_action: recommended_action.map(ToOwned::to_owned),
        action_id: action_id.map(ToOwned::to_owned),
        confidence: Confidence::Certain,
        requires_root: false,
        notes: if denied {
            Some("Lecture partielle (autorisation Accès complet au disque requise)".to_string())
        } else {
            None
        },
    })
}
