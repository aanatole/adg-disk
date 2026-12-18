//! Vue 2 : Programmes — taille, couche d'attribution et niveau de confiance.

use std::collections::HashMap;

use cendre_core::{format_bytes, format_signed_bytes};
use cendre_sources::{AliasTable, AttributionReport, OwnerLayer};
use egui::{Align, CornerRadius, CursorIcon, Layout, Margin, Pos2, Rect, RichText, Sense, Vec2};

use crate::icons::Icon;
use crate::theme::{
    ACCENT_EMBER, BG_ELEVATED, BG_HOVER, DANGER_RED, OK_GREEN, TEXT_MUTED, TEXT_PRIMARY,
    TEXT_SECONDARY, WARN_YELLOW, confidence_color,
};
use crate::widgets::{
    card_frame, empty_state_card, filter_chip, kpi_card, pill_badge, primary_button, search_input,
    status_dot, subtle_card_frame, usage_bar,
};

#[derive(Default)]
pub struct ProgramsViewState {
    pub filter_text: String,
    pub selected_layer: Option<OwnerLayer>,
    pub selected_program_idx: Option<usize>,
    pub alias_key_input: String,
    pub alias_owner_input: String,
    pub alias_status: Option<String>,
    pub growth_by_owner: HashMap<String, i64>,
}

const LAYERS: [(OwnerLayer, &str); 6] = [
    (OwnerLayer::Pacman, "Paquet"),
    (OwnerLayer::KnownSource, "Source"),
    (OwnerLayer::ProjectMarker, "Projet"),
    (OwnerLayer::Xdg, "XDG"),
    (OwnerLayer::Observed, "Observé"),
    (OwnerLayer::Orphan, "Orphelin"),
];

pub fn draw_programs_view(
    ui: &mut egui::Ui,
    report: Option<&AttributionReport>,
    state: &mut ProgramsViewState,
) {
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.label(
                RichText::new("Programmes")
                    .size(20.0)
                    .strong()
                    .color(TEXT_PRIMARY),
            );
            ui.label(
                RichText::new("Attribution multi-couches des octets alloués par propriétaire")
                    .small()
                    .color(TEXT_SECONDARY),
            );
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            search_input(ui, &mut state.filter_text, "Filtrer un programme...", 240.0);
        });
    });

    let Some(report) = report else {
        empty_state_card(
            ui,
            Icon::Programs,
            "Aucune attribution disponible",
            "Lancez un scan pour attribuer chaque fichier à son paquet, source, projet ou dossier XDG.",
        );
        return;
    };

    ui.add_space(10.0);
    let attributed = report
        .total_allocated_bytes
        .saturating_sub(report.orphan_bytes);
    let attributed_pct = if report.total_allocated_bytes > 0 {
        attributed as f64 / report.total_allocated_bytes as f64 * 100.0
    } else {
        0.0
    };

    ui.columns(3, |cols| {
        kpi_card(
            &mut cols[0],
            "Total analysé",
            &format_bytes(report.total_allocated_bytes),
            &format!("{} propriétaires", report.programs.len()),
            ACCENT_EMBER,
        );
        kpi_card(
            &mut cols[1],
            "Espace attribué",
            &format!("{attributed_pct:.1}%"),
            &format_bytes(attributed),
            OK_GREEN,
        );
        kpi_card(
            &mut cols[2],
            "Orphelins",
            &format_bytes(report.orphan_bytes),
            "Non rattachés aux couches 1 à 5",
            WARN_YELLOW,
        );
    });

    ui.add_space(10.0);
    ui.horizontal_wrapped(|ui| {
        if filter_chip(ui, state.selected_layer.is_none(), "Tous", None).clicked() {
            state.selected_layer = None;
        }
        for (layer, short_label) in LAYERS {
            let selected = state.selected_layer == Some(layer);
            if filter_chip(ui, selected, short_label, None).clicked() {
                state.selected_layer = if selected { None } else { Some(layer) };
            }
        }
    });

    ui.add_space(10.0);
    let query = state.filter_text.trim().to_lowercase();
    let filtered: Vec<(usize, &cendre_sources::ProgramUsage)> = report
        .programs
        .iter()
        .enumerate()
        .filter(|(_, p)| {
            state.selected_layer.is_none_or(|l| p.layer == l)
                && (query.is_empty() || p.name.to_lowercase().contains(&query))
        })
        .collect();

    let total_alloc = report.total_allocated_bytes.max(1) as f64;
    let max_prog_alloc = report
        .programs
        .first()
        .map(|p| p.allocated_bytes)
        .unwrap_or(1)
        .max(1) as f32;

    let table_max_h = if state.selected_program_idx.is_some() {
        310.0
    } else {
        (ui.available_height() - 24.0).max(240.0)
    };

    card_frame().inner_margin(Margin::same(10)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        let avail = ui.available_width();
        let w_size = 132.0;
        let w_growth = 90.0;
        let w_bar = 96.0;
        let w_conf = 96.0;
        let w_layer = 136.0;
        let w_name = (avail - w_size - w_growth - w_bar - w_conf - w_layer - 46.0).max(120.0);

        // En-tête de tableau aligné
        egui::Frame::new()
            .fill(BG_ELEVATED)
            .corner_radius(CornerRadius::same(6))
            .inner_margin(Margin::symmetric(8, 6))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    header_cell(ui, w_name, Align::Min, "Programme");
                    header_cell(ui, w_layer, Align::Min, "Couche");
                    header_cell(ui, w_conf, Align::Min, "Confiance");
                    header_cell(ui, w_bar, Align::Min, "Part relative");
                    header_cell(ui, w_growth, Align::Max, "Croissance");
                    header_cell(ui, w_size, Align::Max, "Alloué");
                });
            });

        ui.add_space(4.0);
        let row_height = 30.0;

        egui::ScrollArea::vertical()
            .max_height(table_max_h)
            .show_rows(ui, row_height, filtered.len(), |ui, row_range| {
                for row_idx in row_range {
                    let (orig_idx, prog) = filtered[row_idx];
                    let selected = state.selected_program_idx == Some(orig_idx);
                    let pct = prog.allocated_bytes as f64 / total_alloc * 100.0;
                    let rel = prog.allocated_bytes as f32 / max_prog_alloc;
                    let conf_col = confidence_color(prog.confidence);

                    let row_w = ui.available_width();
                    let (row_rect, row_resp) =
                        ui.allocate_exact_size(Vec2::new(row_w, row_height - 2.0), Sense::click());
                    let row_resp = row_resp.on_hover_cursor(CursorIcon::PointingHand);

                    if selected {
                        ui.painter().rect_filled(
                            row_rect,
                            CornerRadius::same(6),
                            ACCENT_EMBER.gamma_multiply(0.18),
                        );
                    } else if row_resp.hovered() {
                        ui.painter()
                            .rect_filled(row_rect, CornerRadius::same(6), BG_HOVER);
                    } else if row_idx % 2 == 1 {
                        ui.painter().rect_filled(
                            row_rect,
                            CornerRadius::same(6),
                            BG_ELEVATED.gamma_multiply(0.42),
                        );
                    }

                    if row_resp.clicked() {
                        state.selected_program_idx = Some(orig_idx);
                        if prog.layer == OwnerLayer::Xdg {
                            state.alias_owner_input = prog.name.clone();
                        }
                    }

                    let inner = row_rect.shrink2(Vec2::new(8.0, 2.0));
                    let mut child_ui = ui.new_child(
                        egui::UiBuilder::new()
                            .max_rect(inner)
                            .layout(Layout::left_to_right(Align::Center)),
                    );

                    child_ui.allocate_ui_with_layout(
                        Vec2::new(w_name, inner.height()),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(&prog.name).strong().color(if selected {
                                        ACCENT_EMBER
                                    } else {
                                        TEXT_PRIMARY
                                    }),
                                )
                                .truncate(),
                            );
                        },
                    );
                    child_ui.allocate_ui_with_layout(
                        Vec2::new(w_layer, inner.height()),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(prog.layer.label_fr())
                                        .small()
                                        .color(TEXT_SECONDARY),
                                )
                                .truncate(),
                            );
                        },
                    );
                    child_ui.allocate_ui_with_layout(
                        Vec2::new(w_conf, inner.height()),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            pill_badge(ui, prog.confidence.label_fr(), conf_col);
                        },
                    );
                    child_ui.allocate_ui_with_layout(
                        Vec2::new(w_bar, inner.height()),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            usage_bar(ui, rel, w_bar - 12.0, 6.0, conf_col);
                        },
                    );
                    child_ui.allocate_ui_with_layout(
                        Vec2::new(w_growth, inner.height()),
                        Layout::right_to_left(Align::Center),
                        |ui| {
                            if let Some(&delta) = state.growth_by_owner.get(&prog.name)
                                && delta != 0
                            {
                                let col = if delta > 0 { DANGER_RED } else { OK_GREEN };
                                ui.label(
                                    RichText::new(format_signed_bytes(delta))
                                        .monospace()
                                        .small()
                                        .color(col),
                                );
                            } else {
                                ui.label(RichText::new("-").small().color(TEXT_MUTED));
                            }
                        },
                    );
                    child_ui.allocate_ui_with_layout(
                        Vec2::new(w_size, inner.height()),
                        Layout::right_to_left(Align::Center),
                        |ui| {
                            ui.label(
                                RichText::new(format!(
                                    "{} ({pct:.1}%)",
                                    format_bytes(prog.allocated_bytes)
                                ))
                                .monospace()
                                .small()
                                .strong()
                                .color(TEXT_PRIMARY),
                            );
                        },
                    );

                    let _ = Pos2::ZERO;
                    let _ = Rect::NOTHING;
                }
            });
    });

    if let Some(idx) = state.selected_program_idx
        && let Some(prog) = report.programs.get(idx)
    {
        ui.add_space(10.0);
        card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(&prog.name)
                        .size(16.0)
                        .strong()
                        .color(TEXT_PRIMARY),
                );
                pill_badge(ui, prog.layer.label_fr(), TEXT_SECONDARY);
                pill_badge(
                    ui,
                    prog.confidence.label_fr(),
                    confidence_color(prog.confidence),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(
                        RichText::new(format!(
                            "Alloué : {} | Apparent : {} | {} entrées",
                            format_bytes(prog.allocated_bytes),
                            format_bytes(prog.apparent_bytes),
                            prog.entry_count
                        ))
                        .small()
                        .monospace()
                        .color(TEXT_SECONDARY),
                    );
                });
            });

            if !prog.top_paths.is_empty() {
                ui.add_space(6.0);
                subtle_card_frame().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    for (path, size) in &prog.top_paths {
                        ui.horizontal(|ui| {
                            status_dot(ui, ACCENT_EMBER, 6.0);
                            ui.label(RichText::new(path).monospace().small().color(TEXT_PRIMARY));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.label(
                                    RichText::new(format_bytes(*size))
                                        .monospace()
                                        .small()
                                        .color(TEXT_SECONDARY),
                                );
                            });
                        });
                    }
                });
            }

            if prog.layer == OwnerLayer::Xdg {
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Corriger l'alias XDG :")
                            .small()
                            .color(TEXT_SECONDARY),
                    );
                    subtle_card_frame()
                        .inner_margin(Margin::symmetric(8, 4))
                        .show(ui, |ui| {
                            ui.add(
                                egui::TextEdit::singleline(&mut state.alias_key_input)
                                    .frame(egui::Frame::NONE)
                                    .hint_text("clé dossier (ex: .mozilla)")
                                    .desired_width(150.0),
                            );
                        });
                    subtle_card_frame()
                        .inner_margin(Margin::symmetric(8, 4))
                        .show(ui, |ui| {
                            ui.add(
                                egui::TextEdit::singleline(&mut state.alias_owner_input)
                                    .frame(egui::Frame::NONE)
                                    .hint_text("programme")
                                    .desired_width(150.0),
                            );
                        });
                    if primary_button(ui, "Enregistrer alias").clicked()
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

fn header_cell(ui: &mut egui::Ui, width: f32, align: Align, text: &str) {
    let layout = if align == Align::Max {
        Layout::right_to_left(Align::Center)
    } else {
        Layout::left_to_right(Align::Center)
    };
    ui.allocate_ui_with_layout(Vec2::new(width, 18.0), layout, |ui| {
        ui.label(RichText::new(text).small().strong().color(TEXT_MUTED));
    });
}
