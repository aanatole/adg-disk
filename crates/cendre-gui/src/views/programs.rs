//! Vue 2 : Programmes — taille, couche d'attribution et niveau de confiance.

use std::collections::HashMap;

use cendre_core::{format_bytes, format_signed_bytes};
use cendre_sources::{AliasTable, AttributionReport, OwnerLayer};
use egui::RichText;

use crate::theme::{ACCENT_EMBER, BG_PANEL, DANGER_RED, OK_GREEN, TEXT_MUTED, confidence_color};

#[derive(Default)]
pub struct ProgramsViewState {
    pub filter_text: String,
    pub selected_program_idx: Option<usize>,
    pub alias_key_input: String,
    pub alias_owner_input: String,
    pub alias_status: Option<String>,
    pub growth_by_owner: HashMap<String, i64>,
}

pub fn draw_programs_view(
    ui: &mut egui::Ui,
    report: Option<&AttributionReport>,
    state: &mut ProgramsViewState,
) {
    let Some(report) = report else {
        ui.label(
            RichText::new("Lancez un scan pour afficher l'attribution par programme.")
                .color(TEXT_MUTED),
        );
        return;
    };

    ui.horizontal(|ui| {
        ui.heading("Programmes");
        ui.add_space(12.0);
        ui.label(
            RichText::new(format!(
                "{} propriétaires • Total : {} • Orphelins : {}",
                report.programs.len(),
                format_bytes(report.total_allocated_bytes),
                format_bytes(report.orphan_bytes)
            ))
            .color(ACCENT_EMBER),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.add(
                egui::TextEdit::singleline(&mut state.filter_text)
                    .hint_text("Filtrer un programme...")
                    .desired_width(220.0),
            );
        });
    });

    ui.add_space(6.0);
    let query = state.filter_text.trim().to_lowercase();
    let filtered: Vec<(usize, &cendre_sources::ProgramUsage)> = report
        .programs
        .iter()
        .enumerate()
        .filter(|(_, p)| query.is_empty() || p.name.to_lowercase().contains(&query))
        .collect();

    let total_alloc = report.total_allocated_bytes.max(1) as f64;
    let row_height = 24.0;

    egui::Frame::group(ui.style())
        .fill(BG_PANEL)
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.strong("Programme");
                ui.add_space(180.0);
                ui.strong("Couche");
                ui.add_space(90.0);
                ui.strong("Confiance");
                ui.add_space(50.0);
                ui.strong("Alloué / Part");
            });
            ui.separator();

            egui::ScrollArea::vertical().max_height(360.0).show_rows(
                ui,
                row_height,
                filtered.len(),
                |ui, row_range| {
                    for row_idx in row_range {
                        let (orig_idx, prog) = filtered[row_idx];
                        let selected = state.selected_program_idx == Some(orig_idx);
                        let pct = prog.allocated_bytes as f64 / total_alloc * 100.0;
                        ui.horizontal(|ui| {
                            if ui.selectable_label(selected, &prog.name).clicked() {
                                state.selected_program_idx = Some(orig_idx);
                                if prog.layer == OwnerLayer::Xdg {
                                    state.alias_owner_input = prog.name.clone();
                                }
                            }
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.label(format!(
                                        "{:>10} ({:>4.1}%)",
                                        format_bytes(prog.allocated_bytes),
                                        pct
                                    ));
                                    if let Some(&delta) = state.growth_by_owner.get(&prog.name)
                                        && delta != 0
                                    {
                                        let col = if delta > 0 { DANGER_RED } else { OK_GREEN };
                                        ui.colored_label(col, format_signed_bytes(delta));
                                    }
                                    ui.colored_label(
                                        confidence_color(prog.confidence),
                                        prog.confidence.label_fr(),
                                    );
                                    ui.label(
                                        RichText::new(prog.layer.label_fr()).color(TEXT_MUTED),
                                    );
                                },
                            );
                        });
                    }
                },
            );
        });

    if let Some(idx) = state.selected_program_idx
        && let Some(prog) = report.programs.get(idx)
    {
        ui.add_space(8.0);
        egui::Frame::group(ui.style())
            .fill(BG_PANEL)
            .show(ui, |ui| {
                ui.label(RichText::new(format!("Détails — {}", prog.name)).strong());
                ui.label(format!(
                    "Alloué : {} | Apparent : {} | Entrées : {}",
                    format_bytes(prog.allocated_bytes),
                    format_bytes(prog.apparent_bytes),
                    prog.entry_count
                ));
                for (path, size) in &prog.top_paths {
                    ui.label(format!("  • {} ({})", path, format_bytes(*size)));
                }

                if prog.layer == OwnerLayer::Xdg {
                    ui.separator();
                    ui.horizontal(|ui| {
                        ui.label("Corriger l'alias XDG :");
                        ui.add(
                            egui::TextEdit::singleline(&mut state.alias_key_input)
                                .hint_text("clé dossier (ex: .mozilla)")
                                .desired_width(140.0),
                        );
                        ui.add(
                            egui::TextEdit::singleline(&mut state.alias_owner_input)
                                .hint_text("programme")
                                .desired_width(140.0),
                        );
                        if ui.button("Enregistrer alias").clicked()
                            && !state.alias_key_input.trim().is_empty()
                            && !state.alias_owner_input.trim().is_empty()
                        {
                            let home = std::env::var_os("HOME")
                                .map(std::path::PathBuf::from)
                                .unwrap_or_else(|| std::path::PathBuf::from("/tmp"));
                            let path = home.join(".config/cendre/aliases.toml");
                            let mut table = AliasTable::load_with_file(&path);
                            match table.save_alias(
                                state.alias_key_input.trim(),
                                state.alias_owner_input.trim(),
                                &path,
                            ) {
                                Ok(()) => {
                                    state.alias_status =
                                        Some(format!("Alias enregistré dans {}", path.display()));
                                }
                                Err(e) => {
                                    state.alias_status = Some(format!("Erreur : {e}"));
                                }
                            }
                        }
                    });
                    if let Some(msg) = &state.alias_status {
                        ui.label(RichText::new(msg).small().color(TEXT_MUTED));
                    }
                }
            });
    }
}
