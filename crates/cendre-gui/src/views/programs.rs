//! Vue 2 : Programmes — vue Maître-Détail plein écran, tableau aligné et inspecteur permanent.

use std::collections::HashMap;

use cendre_core::{format_bytes, format_signed_bytes};
use cendre_sources::{AliasTable, AttributionReport, OwnerLayer, ProgramUsage};
use egui::{
    Align, Color32, CornerRadius, CursorIcon, Layout, Margin, Rect, RichText, Sense, UiBuilder,
    Vec2,
};

use crate::icons::Icon;
use crate::theme::{
    ACCENT_AMBER, ACCENT_EMBER, ACCENT_SKY, BG_ELEVATED, BG_HOVER, DANGER_RED, OK_GREEN,
    TEXT_MUTED, TEXT_PRIMARY, TEXT_SECONDARY, WARN_YELLOW, confidence_color,
};
use crate::widgets::{
    ColSpec, card_frame, copy_button, empty_state_card, filter_chip, kpi_card, pill_badge,
    primary_button, search_input, segmented_bar, status_dot, subtle_card_frame,
    table_columns_rects, usage_bar,
};

#[derive(Default)]
pub struct ProgramsViewState {
    pub filter_text: String,
    pub selected_layer: Option<OwnerLayer>,
    pub selected_program_idx: Option<usize>,
    pub alias_key_input: String,
    pub alias_owner_input: String,
    pub alias_status: Option<String>,
    pub growth_by_owner: HashMap<(OwnerLayer, String), i64>,
}

const LAYERS: [(OwnerLayer, &str); 6] = [
    (OwnerLayer::Pacman, "Paquet"),
    (OwnerLayer::KnownSource, "Source"),
    (OwnerLayer::ProjectMarker, "Projet"),
    (OwnerLayer::Xdg, "XDG"),
    (OwnerLayer::Observed, "Observé"),
    (OwnerLayer::Orphan, "Orphelin"),
];

fn layer_color(layer: OwnerLayer) -> Color32 {
    match layer {
        OwnerLayer::Pacman => OK_GREEN,
        OwnerLayer::KnownSource => ACCENT_EMBER,
        OwnerLayer::ProjectMarker => ACCENT_SKY,
        OwnerLayer::Xdg => ACCENT_AMBER,
        OwnerLayer::Observed => Color32::from_rgb(167, 139, 250),
        OwnerLayer::Orphan => WARN_YELLOW,
    }
}

fn layer_short(layer: OwnerLayer) -> &'static str {
    match layer {
        OwnerLayer::Pacman => "Paquet",
        OwnerLayer::KnownSource => "Source",
        OwnerLayer::ProjectMarker => "Projet",
        OwnerLayer::Xdg => "XDG",
        OwnerLayer::Observed => "Observé",
        OwnerLayer::Orphan => "Orphelin",
    }
}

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
                RichText::new(
                    "Attribution multi-couches des octets alloués et inspection détaillée",
                )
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

    // Compteurs et sommes par couche
    let mut layer_counts: HashMap<OwnerLayer, usize> = HashMap::new();
    let mut layer_bytes: HashMap<OwnerLayer, u64> = HashMap::new();
    for p in &report.programs {
        *layer_counts.entry(p.layer).or_insert(0) += 1;
        *layer_bytes.entry(p.layer).or_insert(0) += p.allocated_bytes;
    }

    let query = state.filter_text.trim().to_lowercase();
    let filtered: Vec<(usize, &ProgramUsage)> = report
        .programs
        .iter()
        .enumerate()
        .filter(|(_, p)| {
            state.selected_layer.is_none_or(|l| p.layer == l)
                && (query.is_empty() || p.name.to_lowercase().contains(&query))
        })
        .collect();

    // Auto-sélection du premier élément visible pour garder l'inspecteur utile
    if !filtered.is_empty()
        && state
            .selected_program_idx
            .is_none_or(|idx| !filtered.iter().any(|&(o, _)| o == idx))
    {
        state.selected_program_idx = Some(filtered[0].0);
    }

    ui.add_space(8.0);
    ui.horizontal_wrapped(|ui| {
        if filter_chip(
            ui,
            state.selected_layer.is_none(),
            &format!("Tous ({})", report.programs.len()),
            None,
        )
        .clicked()
        {
            state.selected_layer = None;
        }
        for (layer, short_label) in LAYERS {
            let count = *layer_counts.get(&layer).unwrap_or(&0);
            if count == 0 {
                continue;
            }
            let selected = state.selected_layer == Some(layer);
            if filter_chip(
                ui,
                selected,
                &format!("{short_label} ({count})"),
                Some(layer_color(layer)),
            )
            .clicked()
            {
                state.selected_layer = if selected { None } else { Some(layer) };
            }
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(
                RichText::new(format!("{} affichés", filtered.len()))
                    .small()
                    .color(TEXT_MUTED),
            );
        });
    });

    ui.add_space(8.0);
    let total_alloc = report.total_allocated_bytes.max(1) as f64;
    let max_prog_alloc = report
        .programs
        .first()
        .map(|p| p.allocated_bytes)
        .unwrap_or(1)
        .max(1) as f32;

    let avail_w = ui.available_width();
    let body_h = ui.available_height().max(300.0);

    if avail_w >= 820.0 {
        let gap = 12.0;
        let left_w = ((avail_w - gap) * 0.62).max(460.0);
        let right_w = (avail_w - gap - left_w).max(280.0);
        ui.horizontal_top(|ui| {
            ui.allocate_ui_with_layout(
                Vec2::new(left_w, body_h),
                Layout::top_down(Align::Min),
                |ui| {
                    draw_programs_table(ui, &filtered, total_alloc, max_prog_alloc, body_h, state);
                },
            );
            ui.add_space(gap);
            ui.allocate_ui_with_layout(
                Vec2::new(right_w, body_h),
                Layout::top_down(Align::Min),
                |ui| {
                    let selected_prog = state
                        .selected_program_idx
                        .and_then(|idx| report.programs.get(idx));
                    draw_program_inspector(
                        ui,
                        selected_prog,
                        total_alloc,
                        &layer_bytes,
                        body_h,
                        state,
                    );
                },
            );
        });
    } else {
        draw_programs_table(ui, &filtered, total_alloc, max_prog_alloc, 320.0, state);
        ui.add_space(10.0);
        let selected_prog = state
            .selected_program_idx
            .and_then(|idx| report.programs.get(idx));
        draw_program_inspector(ui, selected_prog, total_alloc, &layer_bytes, 240.0, state);
    }
}

fn draw_programs_table(
    ui: &mut egui::Ui,
    filtered: &[(usize, &ProgramUsage)],
    total_alloc: f64,
    max_prog_alloc: f32,
    panel_h: f32,
    state: &mut ProgramsViewState,
) {
    const COL_SPECS: [ColSpec; 4] = [
        ColSpec::Flex(160.0),
        ColSpec::Fixed(86.0),
        ColSpec::Fixed(116.0),
        ColSpec::Fixed(116.0),
    ];

    card_frame().inner_margin(Margin::same(10)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.set_min_height((panel_h - 22.0).max(220.0));

        // En-tête aligné avec la zone interne (marge 12 px pour la scrollbar à droite)
        let hdr_w = ui.available_width();
        let (hdr_rect, _) = ui.allocate_exact_size(Vec2::new(hdr_w, 28.0), Sense::hover());
        ui.painter()
            .rect_filled(hdr_rect, CornerRadius::same(6), BG_ELEVATED);

        let hdr_inner = Rect::from_min_max(
            hdr_rect.min + Vec2::new(8.0, 0.0),
            hdr_rect.max - Vec2::new(20.0, 0.0),
        );
        let hdr_cols = table_columns_rects(hdr_inner, &COL_SPECS, 8.0);
        if hdr_cols.len() == 4 {
            paint_header_cell(ui, hdr_cols[0], Align::Min, "Programme");
            paint_header_cell(ui, hdr_cols[1], Align::Min, "Confiance");
            paint_header_cell(ui, hdr_cols[2], Align::Min, "Part");
            paint_header_cell(ui, hdr_cols[3], Align::Max, "Taille");
        }

        ui.add_space(4.0);
        if filtered.is_empty() {
            empty_state_card(
                ui,
                Icon::Search,
                "Aucun programme",
                "Aucun propriétaire ne correspond à votre recherche.",
            );
            return;
        }

        let row_height = 34.0;
        let scroll_h = (panel_h - 68.0).max(160.0);

        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .max_height(scroll_h)
            .show_rows(ui, row_height, filtered.len(), |ui, row_range| {
                for row_idx in row_range {
                    let (orig_idx, prog) = filtered[row_idx];
                    let selected = state.selected_program_idx == Some(orig_idx);
                    let pct = prog.allocated_bytes as f64 / total_alloc * 100.0;
                    let rel = prog.allocated_bytes as f32 / max_prog_alloc;
                    let conf_col = confidence_color(prog.confidence);
                    let l_col = layer_color(prog.layer);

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
                            BG_ELEVATED.gamma_multiply(0.38),
                        );
                    }

                    if row_resp.clicked() {
                        state.selected_program_idx = Some(orig_idx);
                        if prog.layer == OwnerLayer::Xdg {
                            state.alias_owner_input = prog.name.clone();
                        }
                    }

                    let row_inner = row_rect.shrink2(Vec2::new(8.0, 2.0));
                    let cols = table_columns_rects(row_inner, &COL_SPECS, 8.0);
                    if cols.len() != 4 {
                        continue;
                    }

                    // Col 0 : point couleur couche + nom + tag couche discret
                    let mut c0 = ui.new_child(
                        UiBuilder::new()
                            .max_rect(cols[0])
                            .layout(Layout::left_to_right(Align::Center)),
                    );
                    c0.set_clip_rect(cols[0]);
                    status_dot(&mut c0, l_col, 7.0);
                    c0.add(
                        egui::Label::new(RichText::new(&prog.name).strong().color(if selected {
                            ACCENT_EMBER
                        } else {
                            TEXT_PRIMARY
                        }))
                        .truncate(),
                    );
                    c0.label(
                        RichText::new(layer_short(prog.layer))
                            .small()
                            .color(TEXT_MUTED),
                    );

                    // Col 1 : badge confiance
                    let mut c1 = ui.new_child(
                        UiBuilder::new()
                            .max_rect(cols[1])
                            .layout(Layout::left_to_right(Align::Center)),
                    );
                    c1.set_clip_rect(cols[1]);
                    pill_badge(&mut c1, prog.confidence.label_fr(), conf_col);

                    // Col 2 : barre de part + pourcentage
                    let mut c2 = ui.new_child(
                        UiBuilder::new()
                            .max_rect(cols[2])
                            .layout(Layout::left_to_right(Align::Center)),
                    );
                    c2.set_clip_rect(cols[2]);
                    usage_bar(&mut c2, rel, 60.0, 6.0, conf_col);
                    c2.label(
                        RichText::new(format!("{pct:>4.1}%"))
                            .monospace()
                            .small()
                            .color(TEXT_SECONDARY),
                    );

                    // Col 3 : taille allouée (+ delta si dispo)
                    let mut c3 = ui.new_child(
                        UiBuilder::new()
                            .max_rect(cols[3])
                            .layout(Layout::right_to_left(Align::Center)),
                    );
                    c3.set_clip_rect(cols[3]);
                    c3.label(
                        RichText::new(format_bytes(prog.allocated_bytes))
                            .monospace()
                            .small()
                            .strong()
                            .color(TEXT_PRIMARY),
                    );
                    if let Some(&delta) =
                        state.growth_by_owner.get(&(prog.layer, prog.name.clone()))
                        && delta != 0
                    {
                        let col = if delta > 0 { DANGER_RED } else { OK_GREEN };
                        c3.label(
                            RichText::new(format_signed_bytes(delta))
                                .monospace()
                                .small()
                                .color(col),
                        );
                    }
                }
            });
    });
}

fn draw_program_inspector(
    ui: &mut egui::Ui,
    prog: Option<&ProgramUsage>,
    total_alloc: f64,
    layer_bytes: &HashMap<OwnerLayer, u64>,
    panel_h: f32,
    state: &mut ProgramsViewState,
) {
    card_frame().inner_margin(Margin::same(14)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.set_min_height((panel_h - 30.0).max(200.0));

        let Some(prog) = prog else {
            empty_state_card(
                ui,
                Icon::Programs,
                "Aucun programme sélectionné",
                "Cliquez sur une ligne du tableau pour afficher ses emplacements.",
            );
            return;
        };

        let conf_col = confidence_color(prog.confidence);
        let l_col = layer_color(prog.layer);
        let pct = prog.allocated_bytes as f64 / total_alloc * 100.0;

        ui.label(
            RichText::new(&prog.name)
                .size(17.5)
                .strong()
                .color(TEXT_PRIMARY),
        );
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            pill_badge(ui, prog.layer.label_fr(), l_col);
            pill_badge(ui, prog.confidence.label_fr(), conf_col);
        });

        ui.add_space(10.0);
        subtle_card_frame()
            .inner_margin(Margin::same(10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.columns(2, |cols| {
                    metric_pair(&mut cols[0], "Alloué", &format_bytes(prog.allocated_bytes));
                    metric_pair(&mut cols[1], "Part du disque", &format!("{pct:.2}%"));
                });
                ui.add_space(6.0);
                ui.columns(2, |cols| {
                    metric_pair(&mut cols[0], "Apparent", &format_bytes(prog.apparent_bytes));
                    metric_pair(&mut cols[1], "Entrées", &prog.entry_count.to_string());
                });
                if let Some(&delta) = state.growth_by_owner.get(&(prog.layer, prog.name.clone()))
                    && delta != 0
                {
                    ui.add_space(6.0);
                    let col = if delta > 0 { DANGER_RED } else { OK_GREEN };
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Croissance :").small().color(TEXT_MUTED));
                        ui.label(
                            RichText::new(format_signed_bytes(delta))
                                .monospace()
                                .small()
                                .strong()
                                .color(col),
                        );
                    });
                }
            });

        ui.add_space(10.0);
        ui.label(
            RichText::new("Principaux emplacements")
                .small()
                .strong()
                .color(TEXT_SECONDARY),
        );
        ui.add_space(4.0);

        let paths_max_h = if prog.layer == OwnerLayer::Xdg {
            (panel_h - 335.0).max(90.0)
        } else {
            (panel_h - 245.0).max(110.0)
        };

        subtle_card_frame()
            .inner_margin(Margin::same(8))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                egui::ScrollArea::vertical()
                    .id_salt("prog_inspector_paths")
                    .auto_shrink([false, false])
                    .max_height(paths_max_h)
                    .show(ui, |ui| {
                        if prog.top_paths.is_empty() {
                            ui.label(
                                RichText::new("Aucun chemin détaillé enregistré.")
                                    .small()
                                    .color(TEXT_MUTED),
                            );
                        }
                        for (path, size) in &prog.top_paths {
                            ui.horizontal(|ui| {
                                status_dot(ui, l_col, 6.0);
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(path).monospace().small().color(TEXT_PRIMARY),
                                    )
                                    .truncate(),
                                )
                                .on_hover_text(path);
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    copy_button(ui, path);
                                    ui.label(
                                        RichText::new(format_bytes(*size))
                                            .monospace()
                                            .small()
                                            .color(TEXT_SECONDARY),
                                    );
                                });
                            });
                            ui.add_space(2.0);
                        }
                    });
            });

        if prog.layer == OwnerLayer::Xdg {
            ui.add_space(8.0);
            subtle_card_frame()
                .inner_margin(Margin::same(10))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(
                        RichText::new("Corriger l'alias XDG")
                            .small()
                            .strong()
                            .color(TEXT_SECONDARY),
                    );
                    ui.add_space(4.0);
                    let field_w = ui.available_width().max(120.0);
                    card_frame()
                        .inner_margin(Margin::symmetric(8, 4))
                        .show(ui, |ui| {
                            ui.add(
                                egui::TextEdit::singleline(&mut state.alias_key_input)
                                    .frame(egui::Frame::NONE)
                                    .hint_text("clé dossier (ex: .mozilla)")
                                    .desired_width(field_w - 16.0),
                            );
                        });
                    card_frame()
                        .inner_margin(Margin::symmetric(8, 4))
                        .show(ui, |ui| {
                            ui.add(
                                egui::TextEdit::singleline(&mut state.alias_owner_input)
                                    .frame(egui::Frame::NONE)
                                    .hint_text("programme cible")
                                    .desired_width(field_w - 16.0),
                            );
                        });
                    if primary_button(ui, "Enregistrer l'alias").clicked()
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
                    if let Some(msg) = &state.alias_status {
                        ui.label(RichText::new(msg).small().color(TEXT_MUTED));
                    }
                });
        }

        // Répartition globale par couche en pied d'inspecteur
        let mut layer_segs: Vec<(&str, u64, Color32)> = LAYERS
            .iter()
            .filter_map(|&(layer, label)| {
                let bytes = *layer_bytes.get(&layer).unwrap_or(&0);
                (bytes > 0).then(|| (label, bytes, layer_color(layer)))
            })
            .collect();
        layer_segs.sort_unstable_by_key(|s| std::cmp::Reverse(s.1));
        if !layer_segs.is_empty() {
            ui.add_space(10.0);
            ui.label(
                RichText::new("Répartition globale par couche")
                    .small()
                    .color(TEXT_MUTED),
            );
            ui.add_space(4.0);
            segmented_bar(ui, &layer_segs, 8.0);
        }
    });
}

fn paint_header_cell(ui: &mut egui::Ui, rect: Rect, align: Align, text: &str) {
    let layout = if align == Align::Max {
        Layout::right_to_left(Align::Center)
    } else {
        Layout::left_to_right(Align::Center)
    };
    let mut cell = ui.new_child(UiBuilder::new().max_rect(rect).layout(layout));
    cell.set_clip_rect(rect);
    cell.label(RichText::new(text).small().strong().color(TEXT_MUTED));
}

fn metric_pair(ui: &mut egui::Ui, label: &str, value: &str) {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 1.0;
        ui.label(RichText::new(label).small().color(TEXT_MUTED));
        ui.label(
            RichText::new(value)
                .monospace()
                .strong()
                .color(TEXT_PRIMARY),
        );
    });
}
