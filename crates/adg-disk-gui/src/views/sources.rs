//! Vue 1 : Tableau de bord des sources macOS détectées + aide (?) + nettoyage sûr.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use adg_disk_core::format_bytes;
use adg_disk_sources::{CleanupActionId, CleanupRequest, SourceCategory, SourceFinding};
use egui::{Align, Color32, Layout, Margin, RichText};

use crate::icons::Icon;
use crate::theme::{
    ACCENT, ACCENT_SKY, OK_GREEN, TEXT_MUTED, TEXT_PRIMARY, TEXT_SECONDARY, WARN_YELLOW,
    category_color,
};
use crate::widgets::{
    card_frame, empty_state_card, filter_chip, help_badge, kpi_card, pill_badge, search_input,
    secondary_button, segmented_bar, status_dot, subtle_card_frame, usage_bar,
};

#[derive(Default)]
pub struct SourcesViewState {
    pub filter_text: String,
    pub selected_category: Option<SourceCategory>,
    pub pinned_help: HashSet<String>,
}

const CATEGORIES: [SourceCategory; 7] = [
    SourceCategory::Dev,
    SourceCategory::PackageManager,
    SourceCategory::System,
    SourceCategory::Container,
    SourceCategory::Virtualization,
    SourceCategory::Browser,
    SourceCategory::Desktop,
];

pub(crate) struct SourceHelpInfo {
    pub what_it_is: &'static str,
    pub delete_impact: &'static str,
    pub safety_label: &'static str,
    pub safety_color: Color32,
}

pub(crate) fn source_help_info(id: &str) -> SourceHelpInfo {
    match id {
        "xcode_derived_data" => SourceHelpInfo {
            what_it_is: "Artefacts de compilation, archives, DeviceSupport et simulateurs Xcode dans ~/Library/Developer.",
            delete_impact: "La suppression de DerivedData n'affecte aucun code source : Xcode recompilera à la demande.",
            safety_label: "Sûr",
            safety_color: OK_GREEN,
        },
        "homebrew_cache" => SourceHelpInfo {
            what_it_is: "Archives téléchargées et anciennes versions conservées par Homebrew dans ~/Library/Caches/Homebrew.",
            delete_impact: "`brew cleanup --prune=all` retire les fichiers de cache sans toucher aux paquets installés.",
            safety_label: "Sûr",
            safety_color: OK_GREEN,
        },
        "homebrew_autoremove" => SourceHelpInfo {
            what_it_is: "Formules Homebrew installées comme dépendances et dont aucun paquet n'a plus besoin.",
            delete_impact: "`brew autoremove` les désinstalle. Vérifiez la liste avant de valider.",
            safety_label: "À confirmer",
            safety_color: WARN_YELLOW,
        },
        "ios_backups" => SourceHelpInfo {
            what_it_is: "Sauvegardes locales d'iPhone / iPad stockées dans ~/Library/Application Support/MobileSync/Backup.",
            delete_impact: "Envoi vers la Corbeille macOS. Vérifiez que vous disposez d'une sauvegarde iCloud ou récente avant de vider.",
            safety_label: "À confirmer",
            safety_color: WARN_YELLOW,
        },
        "cargo_targets" => SourceHelpInfo {
            what_it_is: "Artefacts de compilation Rust (dossiers target/ debug/release).",
            delete_impact: "Aucune perte de code source. Le prochain `cargo build` recompilera le projet.",
            safety_label: "Sûr",
            safety_color: OK_GREEN,
        },
        "cargo_rustup_cache" => SourceHelpInfo {
            what_it_is: "Crates téléchargés (~/.cargo/registry, ~/.cargo/git) et chaînes d'outils Rustup.",
            delete_impact: "Nettoie le cache Cargo ; les crates manquantes seront retéléchargées au besoin.",
            safety_label: "Sûr",
            safety_color: OK_GREEN,
        },
        "other_dev_caches" => SourceHelpInfo {
            what_it_is: "Caches locaux SwiftPM, CocoaPods, npm, Yarn, pnpm, pip, uv, Go, Gradle, JetBrains, sccache, Blender, Godot.",
            delete_impact: "Déplacé vers la Corbeille macOS (réversible). Les prochains builds recréeront ces caches.",
            safety_label: "Sûr (corbeille)",
            safety_color: OK_GREEN,
        },
        "macos_logs" => SourceHelpInfo {
            what_it_is: "Journaux applicatifs et système (~/Library/Logs, /Library/Logs, /private/var/db/diagnostics).",
            delete_impact: "Supprime uniquement les journaux utilisateur de plus de 30 jours dans ~/Library/Logs.",
            safety_label: "Sûr",
            safety_color: OK_GREEN,
        },
        "crash_reports" => SourceHelpInfo {
            what_it_is: "Rapports de plantage DiagnosticReports (.ips, .crash, .diag) regroupés par application.",
            delete_impact: "Supprime les rapports de plus de 7 jours (utiles uniquement pour le débogage).",
            safety_label: "Sûr",
            safety_color: OK_GREEN,
        },
        "timemachine_snapshots" => SourceHelpInfo {
            what_it_is: "Instantanés locaux APFS créés par Time Machine sur le disque interne.",
            delete_impact: "`tmutil thinlocalsnapshots` demande à macOS de purger jusqu'à 10 Go de snapshots (mot de passe admin requis).",
            safety_label: "À confirmer",
            safety_color: WARN_YELLOW,
        },
        "open_deleted" => SourceHelpInfo {
            what_it_is: "Fichiers déjà supprimés sur disque mais toujours maintenus ouverts par une application (lsof +L1).",
            delete_impact: "Aucune suppression directe : l'espace est libéré à la fermeture ou au redémarrage de l'application.",
            safety_label: "Informatif",
            safety_color: ACCENT_SKY,
        },
        "browsers" => SourceHelpInfo {
            what_it_is: "Caches HTTP et médias stockés par Safari, Chrome, Firefox, Brave, Arc, Edge et Chromium.",
            delete_impact: "Déplacé vers la Corbeille macOS (navigateur fermé). Favoris et mots de passe restent intacts.",
            safety_label: "Sûr (corbeille)",
            safety_color: OK_GREEN,
        },
        "docker" => SourceHelpInfo {
            what_it_is: "Images, conteneurs arrêtés et cache de build Docker Desktop, OrbStack ou Colima.",
            delete_impact: "`docker system prune` supprime les ressources inutilisées. Les images retirées seront retéléchargées.",
            safety_label: "À confirmer",
            safety_color: WARN_YELLOW,
        },
        "podman" => SourceHelpInfo {
            what_it_is: "Machines et stockage local Podman (~/.local/share/containers).",
            delete_impact: "`podman system prune` supprime conteneurs arrêtés et images orphelines.",
            safety_label: "À confirmer",
            safety_color: WARN_YELLOW,
        },
        "vm_images" => SourceHelpInfo {
            what_it_is: "Disques virtuels UTM, Parallels, VMware Fusion ou Lima.",
            delete_impact: "`qemu-img convert` compacte une image qcow2 (VM arrêtée, copie conservée).",
            safety_label: "À confirmer",
            safety_color: WARN_YELLOW,
        },
        "apple_messages_mail" => SourceHelpInfo {
            what_it_is: "Pièces jointes locales de Messages et téléchargements temporaires de Mail.",
            delete_impact: "Information seule : gérez ces éléments depuis Réglages Système > Stockage.",
            safety_label: "Informatif",
            safety_color: ACCENT_SKY,
        },
        "trash" => SourceHelpInfo {
            what_it_is: "Éléments mis à la Corbeille macOS dans ~/.Trash.",
            delete_impact: "Vide définitivement la Corbeille personnelle.",
            safety_label: "À confirmer",
            safety_color: WARN_YELLOW,
        },
        _ => SourceHelpInfo {
            what_it_is: "Poste de stockage détecté automatiquement par le catalogue macOS d'adg-disk.",
            delete_impact: "Utilisez 'Simuler / Nettoyer' pour afficher la commande exacte avant toute modification.",
            safety_label: "Vérification requise",
            safety_color: ACCENT_SKY,
        },
    }
}

pub fn draw_sources_view(
    ui: &mut egui::Ui,
    findings: &[SourceFinding],
    state: &mut SourcesViewState,
) -> Option<CleanupRequest> {
    let mut requested_cleanup: Option<CleanupRequest> = None;

    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.label(
                RichText::new("Sources macOS détectées")
                    .size(20.0)
                    .strong()
                    .color(TEXT_PRIMARY),
            );
            ui.label(
                RichText::new(
                    "Postes de stockage connus — survolez ou cliquez sur (?) pour comprendre chaque poste",
                )
                .small()
                .color(TEXT_SECONDARY),
            );
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            search_input(ui, &mut state.filter_text, "Filtrer une source...", 240.0);
        });
    });

    if findings.is_empty() {
        empty_state_card(
            ui,
            Icon::Sources,
            "Aucune source détectée",
            "Lancez un scan sur / ou ~ pour identifier les caches Xcode, Homebrew, Cargo, conteneurs et journaux macOS.",
        );
        return None;
    }

    ui.add_space(10.0);
    let total_bytes: u64 = findings.iter().map(|f| f.allocated_bytes).sum();
    let top_finding = findings.iter().max_by_key(|f| f.allocated_bytes);

    ui.columns(3, |cols| {
        kpi_card(
            &mut cols[0],
            "Espace identifié",
            &format_bytes(total_bytes),
            &format!("{} postes détectés", findings.len()),
            ACCENT,
        );
        let actionable_count = findings.iter().filter(|f| f.action_id.is_some()).count();
        kpi_card(
            &mut cols[1],
            "Actions disponibles",
            &actionable_count.to_string(),
            "Nettoyables avec simulation préalable",
            ACCENT_SKY,
        );
        if let Some(top) = top_finding {
            kpi_card(
                &mut cols[2],
                "Poste principal",
                &format_bytes(top.allocated_bytes),
                &top.name,
                category_color(top.category),
            );
        }
    });

    // Répartition globale par catégorie
    ui.add_space(8.0);
    let mut by_cat: HashMap<SourceCategory, u64> = HashMap::new();
    let mut count_by_cat: HashMap<SourceCategory, usize> = HashMap::new();
    for f in findings {
        *by_cat.entry(f.category).or_insert(0) += f.allocated_bytes;
        *count_by_cat.entry(f.category).or_insert(0) += 1;
    }
    let mut segments: Vec<(&str, u64, Color32)> = CATEGORIES
        .iter()
        .filter_map(|&cat| {
            let bytes = *by_cat.get(&cat).unwrap_or(&0);
            (bytes > 0).then(|| (cat.label_fr(), bytes, category_color(cat)))
        })
        .collect();
    segments.sort_unstable_by_key(|s| std::cmp::Reverse(s.1));

    if !segments.is_empty() {
        card_frame()
            .inner_margin(Margin::symmetric(12, 10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Répartition par catégorie")
                            .small()
                            .strong()
                            .color(TEXT_SECONDARY),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(
                            RichText::new(format!("Total : {}", format_bytes(total_bytes)))
                                .small()
                                .monospace()
                                .color(TEXT_MUTED),
                        );
                    });
                });
                ui.add_space(5.0);
                segmented_bar(ui, &segments, 10.0);
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    for &(label, bytes, col) in &segments {
                        status_dot(ui, col, 8.0);
                        ui.label(
                            RichText::new(format!("{label} ({})", format_bytes(bytes)))
                                .small()
                                .color(TEXT_SECONDARY),
                        );
                        ui.add_space(8.0);
                    }
                });
            });
    }

    // Filtres par catégorie avec compteurs
    let query = state.filter_text.trim().to_lowercase();
    let filtered: Vec<&SourceFinding> = findings
        .iter()
        .filter(|f| {
            state.selected_category.is_none_or(|c| f.category == c)
                && (query.is_empty()
                    || f.name.to_lowercase().contains(&query)
                    || f.program.to_lowercase().contains(&query))
        })
        .collect();

    ui.add_space(8.0);
    ui.horizontal_wrapped(|ui| {
        if filter_chip(
            ui,
            state.selected_category.is_none(),
            &format!("Toutes ({})", findings.len()),
            None,
        )
        .clicked()
        {
            state.selected_category = None;
        }
        for cat in CATEGORIES {
            let count = *count_by_cat.get(&cat).unwrap_or(&0);
            if count == 0 {
                continue;
            }
            let selected = state.selected_category == Some(cat);
            let label = format!("{} ({count})", cat.label_fr());
            if filter_chip(ui, selected, &label, Some(category_color(cat))).clicked() {
                state.selected_category = if selected { None } else { Some(cat) };
            }
        }
    });

    ui.add_space(8.0);
    let max_bytes = findings
        .iter()
        .map(|f| f.allocated_bytes)
        .max()
        .unwrap_or(1)
        .max(1) as f32;
    let total_f64 = total_bytes.max(1) as f64;

    if filtered.is_empty() {
        empty_state_card(
            ui,
            Icon::Search,
            "Aucun résultat",
            "Aucune source ne correspond aux filtres sélectionnés.",
        );
        return None;
    }

    let avail_w = ui.available_width();
    let use_two_cols = filtered.len() >= 2 && avail_w >= 760.0;

    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if use_two_cols {
                ui.columns(2, |cols| {
                    for (idx, &f) in filtered.iter().enumerate() {
                        let col_ui = &mut cols[idx % 2];
                        if let Some(req) = draw_source_card(col_ui, f, max_bytes, total_f64, state)
                        {
                            requested_cleanup = Some(req);
                        }
                        col_ui.add_space(8.0);
                    }
                });
            } else {
                for &f in &filtered {
                    if let Some(req) = draw_source_card(ui, f, max_bytes, total_f64, state) {
                        requested_cleanup = Some(req);
                    }
                    ui.add_space(8.0);
                }
            }
        });

    requested_cleanup
}

fn draw_source_card(
    ui: &mut egui::Ui,
    f: &SourceFinding,
    max_bytes: f32,
    total_f64: f64,
    state: &mut SourcesViewState,
) -> Option<CleanupRequest> {
    let mut requested_cleanup = None;
    let cat_col = category_color(f.category);
    let help = source_help_info(&f.id);
    let is_pinned = state.pinned_help.contains(&f.id);
    let share_pct = f.allocated_bytes as f64 / total_f64 * 100.0;

    card_frame().inner_margin(Margin::same(12)).show(ui, |ui| {
        ui.set_width(ui.available_width());

        // Ligne 1 : catégorie + aide (?) + taille à droite
        ui.horizontal(|ui| {
            pill_badge(ui, f.category.label_fr(), cat_col);
            let help_resp = help_badge(
                ui,
                is_pinned,
                &f.name,
                help.what_it_is,
                help.delete_impact,
                help.safety_label,
                help.safety_color,
            );
            if help_resp.clicked() {
                if is_pinned {
                    state.pinned_help.remove(&f.id);
                } else {
                    state.pinned_help.insert(f.id.clone());
                }
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(
                    RichText::new(format!("({share_pct:.1}%)"))
                        .small()
                        .monospace()
                        .color(TEXT_MUTED),
                );
                ui.label(
                    RichText::new(format_bytes(f.allocated_bytes))
                        .monospace()
                        .size(14.5)
                        .strong()
                        .color(TEXT_PRIMARY),
                );
            });
        });

        ui.add_space(4.0);
        // Ligne 2 : nom du poste + programme rattaché
        ui.horizontal(|ui| {
            ui.add(
                egui::Label::new(
                    RichText::new(&f.name)
                        .size(14.5)
                        .strong()
                        .color(TEXT_PRIMARY),
                )
                .truncate(),
            );
            ui.label(RichText::new(&f.program).small().color(TEXT_MUTED));
        });

        ui.add_space(6.0);
        let ratio = f.allocated_bytes as f32 / max_bytes;
        let bar_w = ui.available_width().max(80.0);
        usage_bar(ui, ratio, bar_w, 5.0, cat_col);

        if is_pinned {
            ui.add_space(8.0);
            subtle_card_frame()
                .inner_margin(Margin::same(9))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        pill_badge(ui, help.safety_label, help.safety_color);
                        ui.label(
                            RichText::new("Fiche d'aide")
                                .small()
                                .strong()
                                .color(TEXT_SECONDARY),
                        );
                    });
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new("Qu'est-ce que c'est ?")
                            .small()
                            .strong()
                            .color(TEXT_MUTED),
                    );
                    ui.label(RichText::new(help.what_it_is).small().color(TEXT_PRIMARY));
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new("Effet de la suppression")
                            .small()
                            .strong()
                            .color(TEXT_MUTED),
                    );
                    ui.label(
                        RichText::new(help.delete_impact)
                            .small()
                            .color(TEXT_SECONDARY),
                    );
                });
        }

        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                if f.apparent_bytes != f.allocated_bytes {
                    ui.label(
                        RichText::new(format!("Apparent : {}", format_bytes(f.apparent_bytes)))
                            .small()
                            .color(TEXT_MUTED),
                    );
                }
                if let Some(notes) = &f.notes {
                    ui.add(
                        egui::Label::new(RichText::new(notes).small().color(TEXT_SECONDARY))
                            .truncate(),
                    )
                    .on_hover_text(notes);
                }
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if let Some(action_id) = &f.action_id
                    && secondary_button(ui, "Simuler / Nettoyer").clicked()
                {
                    let first_path: Option<PathBuf> = f.paths.first().cloned();
                    requested_cleanup = Some(build_cleanup_request(action_id, first_path));
                }
            });
        });

        if !f.items.is_empty() {
            ui.add_space(4.0);
            egui::CollapsingHeader::new(
                RichText::new(format!("Détails ({} éléments)", f.items.len()))
                    .small()
                    .color(TEXT_SECONDARY),
            )
            .id_salt(&f.id)
            .show(ui, |ui| {
                for item in f.items.iter().take(25) {
                    ui.horizontal(|ui| {
                        status_dot(ui, cat_col.gamma_multiply(0.8), 6.0);
                        let item_label = ui.add(
                            egui::Label::new(
                                RichText::new(&item.label).small().color(TEXT_PRIMARY),
                            )
                            .truncate(),
                        );
                        if let Some(p) = &item.path {
                            item_label.on_hover_text(p.display().to_string());
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if let (Some(action_id), Some(p)) = (&f.action_id, &item.path)
                                && secondary_button(ui, "Nettoyer").clicked()
                            {
                                requested_cleanup =
                                    Some(build_cleanup_request(action_id, Some(p.clone())));
                            }
                            ui.label(
                                RichText::new(format_bytes(item.allocated_bytes))
                                    .monospace()
                                    .small()
                                    .color(TEXT_SECONDARY),
                            );
                        });
                    });
                }
            });
        }
    });

    requested_cleanup
}

fn build_cleanup_request(action_id: &str, candidate_path: Option<PathBuf>) -> CleanupRequest {
    let is_elevated =
        CleanupActionId::parse(action_id).is_some_and(|id| id.allowed_with_elevation());
    CleanupRequest {
        action_id: action_id.to_string(),
        path: if is_elevated { None } else { candidate_path },
        permanent: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_known_sources_have_dedicated_help_info() {
        const KNOWN_IDS: [&str; 17] = [
            "xcode_derived_data",
            "homebrew_cache",
            "homebrew_autoremove",
            "ios_backups",
            "cargo_targets",
            "cargo_rustup_cache",
            "other_dev_caches",
            "macos_logs",
            "crash_reports",
            "timemachine_snapshots",
            "open_deleted",
            "browsers",
            "docker",
            "podman",
            "vm_images",
            "apple_messages_mail",
            "trash",
        ];

        let fallback = source_help_info("unknown_test_id");
        for id in KNOWN_IDS {
            let info = source_help_info(id);
            assert!(!info.what_it_is.is_empty(), "missing description for {id}");
            assert!(!info.delete_impact.is_empty(), "missing impact for {id}");
            assert_ne!(
                info.what_it_is, fallback.what_it_is,
                "source {id} fell back to generic help"
            );
        }
    }
}
