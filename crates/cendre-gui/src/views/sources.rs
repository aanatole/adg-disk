//! Vue 1 : Tableau de bord des sources Arch Linux détectées.

use cendre_core::format_bytes;
use cendre_sources::{SourceCategory, SourceFinding};
use egui::{Color32, RichText};

use crate::theme::{ACCENT_EMBER, BG_PANEL, TEXT_MUTED, category_color};

#[derive(Default)]
pub struct SourcesViewState {
    pub filter_text: String,
    pub selected_category: Option<SourceCategory>,
    pub selected_action_preview: Option<(String, String)>,
}

pub fn draw_sources_view(
    ui: &mut egui::Ui,
    findings: &[SourceFinding],
    state: &mut SourcesViewState,
) {
    let total_bytes: u64 = findings.iter().map(|f| f.allocated_bytes).sum();

    ui.horizontal(|ui| {
        ui.heading("Sources Arch détectées");
        ui.add_space(12.0);
        ui.label(
            RichText::new(format!(
                "{} postes • {} récupérables/identifiés",
                findings.len(),
                format_bytes(total_bytes)
            ))
            .color(ACCENT_EMBER)
            .strong(),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.add(
                egui::TextEdit::singleline(&mut state.filter_text)
                    .hint_text("Filtrer une source...")
                    .desired_width(220.0),
            );
        });
    });

    ui.add_space(6.0);
    ui.horizontal_wrapped(|ui| {
        let all_selected = state.selected_category.is_none();
        if ui.selectable_label(all_selected, "Toutes").clicked() {
            state.selected_category = None;
        }
        for cat in [
            SourceCategory::Dev,
            SourceCategory::PackageManager,
            SourceCategory::System,
            SourceCategory::Container,
            SourceCategory::Virtualization,
            SourceCategory::Browser,
            SourceCategory::Desktop,
        ] {
            let selected = state.selected_category == Some(cat);
            if ui.selectable_label(selected, cat.label_fr()).clicked() {
                state.selected_category = Some(cat);
            }
        }
    });

    if let Some((title, cmd)) = state.selected_action_preview.clone() {
        ui.add_space(6.0);
        egui::Frame::group(ui.style())
            .fill(BG_PANEL)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(format!("Action ({title}) :")).strong());
                    ui.code(&cmd);
                    if ui.button("Fermer").clicked() {
                        state.selected_action_preview = None;
                    }
                });
            });
    }

    ui.add_space(8.0);
    if findings.is_empty() {
        ui.label(
            RichText::new("Aucune source détectée pour ce chemin (ou scan non effectué).")
                .color(TEXT_MUTED),
        );
        return;
    }

    let query = state.filter_text.trim().to_lowercase();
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

            egui::Frame::group(ui.style())
                .fill(BG_PANEL)
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        let cat_col = category_color(f.category);
                        ui.colored_label(cat_col, format!("[{}]", f.category.label_fr()));
                        ui.label(RichText::new(&f.name).strong().size(15.0));
                        ui.label(RichText::new(format!("({})", f.program)).color(TEXT_MUTED));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if let Some(cmd) = &f.recommended_action
                                && ui.button("Prévisualiser nettoyage").clicked()
                            {
                                state.selected_action_preview = Some((f.name.clone(), cmd.clone()));
                            }
                            ui.label(
                                RichText::new(format_bytes(f.allocated_bytes))
                                    .strong()
                                    .size(15.0)
                                    .color(Color32::WHITE),
                            );
                        });
                    });

                    if f.apparent_bytes != f.allocated_bytes {
                        ui.label(
                            RichText::new(format!(
                                "Taille apparente / référencée : {}",
                                format_bytes(f.apparent_bytes)
                            ))
                            .small()
                            .color(TEXT_MUTED),
                        );
                    }
                    if let Some(notes) = &f.notes {
                        ui.label(RichText::new(notes).small().color(TEXT_MUTED));
                    }

                    if !f.items.is_empty() {
                        egui::CollapsingHeader::new(format!("Détails ({})", f.items.len()))
                            .id_salt(&f.id)
                            .show(ui, |ui| {
                                for item in f.items.iter().take(25) {
                                    ui.horizontal(|ui| {
                                        ui.label(&item.label);
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                ui.label(format_bytes(item.allocated_bytes));
                                            },
                                        );
                                    });
                                }
                            });
                    }
                });
            ui.add_space(4.0);
        }
    });
}
