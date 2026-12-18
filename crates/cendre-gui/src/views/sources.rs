//! Vue 1 : Tableau de bord des sources Arch Linux détectées + déclenchement du nettoyage sûr.

use std::collections::HashMap;
use std::path::PathBuf;

use cendre_core::format_bytes;
use cendre_sources::{CleanupRequest, SourceCategory, SourceFinding};
use egui::{Align, Layout, Margin, RichText};

use crate::icons::Icon;
use crate::theme::{
    ACCENT_EMBER, ACCENT_SKY, TEXT_MUTED, TEXT_PRIMARY, TEXT_SECONDARY, category_color,
};
use crate::widgets::{
    card_frame, empty_state_card, filter_chip, kpi_card, pill_badge, search_input,
    secondary_button, segmented_bar, status_dot, usage_bar,
};

#[derive(Default)]
pub struct SourcesViewState {
    pub filter_text: String,
    pub selected_category: Option<SourceCategory>,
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
                RichText::new("Sources Arch détectées")
                    .size(20.0)
                    .strong()
                    .color(TEXT_PRIMARY),
            );
            ui.label(
                RichText::new("Postes de stockage connus et actions de nettoyage sûres")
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
            "Lancez un scan sur / ou ~ pour identifier les caches Arch, Cargo, conteneurs et journaux.",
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
            ACCENT_EMBER,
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
    ui.add_space(10.0);
    let mut by_cat: HashMap<SourceCategory, u64> = HashMap::new();
    for f in findings {
        *by_cat.entry(f.category).or_insert(0) += f.allocated_bytes;
    }
    let mut segments: Vec<(&str, u64, egui::Color32)> = CATEGORIES
        .iter()
        .filter_map(|&cat| {
            let bytes = *by_cat.get(&cat).unwrap_or(&0);
            (bytes > 0).then(|| (cat.label_fr(), bytes, category_color(cat)))
        })
        .collect();
    segments.sort_unstable_by_key(|s| std::cmp::Reverse(s.1));

    if !segments.is_empty() {
        card_frame().inner_margin(Margin::same(12)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(
                RichText::new("Répartition par catégorie")
                    .small()
                    .strong()
                    .color(TEXT_SECONDARY),
            );
            ui.add_space(6.0);
            segmented_bar(ui, &segments, 12.0);
            ui.add_space(8.0);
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

    // Filtres par catégorie
    ui.add_space(10.0);
    ui.horizontal_wrapped(|ui| {
        if filter_chip(ui, state.selected_category.is_none(), "Toutes", None).clicked() {
            state.selected_category = None;
        }
        for cat in CATEGORIES {
            let selected = state.selected_category == Some(cat);
            if filter_chip(ui, selected, cat.label_fr(), Some(category_color(cat))).clicked() {
                state.selected_category = if selected { None } else { Some(cat) };
            }
        }
    });

    ui.add_space(10.0);
    let query = state.filter_text.trim().to_lowercase();
    let max_bytes = findings
        .iter()
        .map(|f| f.allocated_bytes)
        .max()
        .unwrap_or(1)
        .max(1) as f32;

    egui::ScrollArea::vertical().show(ui, |ui| {
        for f in findings {
            if let Some(cat) = state.selected_category
                && f.category != cat
            {
                continue;
            }
            if !query.is_empty()
                && !f.name.to_lowercase().contains(&query)
                && !f.program.to_lowercase().contains(&query)
            {
                continue;
            }

            let cat_col = category_color(f.category);
            card_frame().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    pill_badge(ui, f.category.label_fr(), cat_col);
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(&f.name)
                            .size(15.0)
                            .strong()
                            .color(TEXT_PRIMARY),
                    );
                    ui.label(RichText::new(&f.program).small().color(TEXT_MUTED));

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if let Some(action_id) = &f.action_id
                            && secondary_button(ui, "Simuler / Nettoyer").clicked()
                        {
                            let first_path: Option<PathBuf> = f.paths.first().cloned();
                            requested_cleanup = Some(CleanupRequest {
                                action_id: action_id.clone(),
                                path: first_path,
                                keep_count: None,
                                permanent: false,
                            });
                        }
                        ui.add_space(6.0);
                        ui.label(
                            RichText::new(format_bytes(f.allocated_bytes))
                                .monospace()
                                .size(14.5)
                                .strong()
                                .color(TEXT_PRIMARY),
                        );
                    });
                });

                ui.add_space(6.0);
                let ratio = f.allocated_bytes as f32 / max_bytes;
                let bar_w = ui.available_width().max(80.0);
                usage_bar(ui, ratio, bar_w, 5.0, cat_col);

                if f.apparent_bytes != f.allocated_bytes || f.notes.is_some() {
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        if f.apparent_bytes != f.allocated_bytes {
                            ui.label(
                                RichText::new(format!(
                                    "Taille apparente : {}",
                                    format_bytes(f.apparent_bytes)
                                ))
                                .small()
                                .color(TEXT_MUTED),
                            );
                        }
                        if let Some(notes) = &f.notes {
                            ui.label(RichText::new(notes).small().color(TEXT_SECONDARY));
                        }
                    });
                }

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
                                ui.label(RichText::new(&item.label).color(TEXT_PRIMARY));
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if let (Some(action_id), Some(p)) = (&f.action_id, &item.path)
                                        && secondary_button(ui, "Nettoyer").clicked()
                                    {
                                        requested_cleanup = Some(CleanupRequest {
                                            action_id: action_id.clone(),
                                            path: Some(p.clone()),
                                            keep_count: None,
                                            permanent: false,
                                        });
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
            ui.add_space(8.0);
        }
    });

    requested_cleanup
}
