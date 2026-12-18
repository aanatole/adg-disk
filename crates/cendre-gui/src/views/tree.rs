//! Vue 3 : Arborescence virtualisée + marquage style dua + Treemap synchronisé.

use std::collections::HashSet;
use std::path::PathBuf;

use cendre_core::{FileKind, NodeId, ScanTree, format_bytes};
use egui::{Align, CornerRadius, CursorIcon, Layout, Margin, RichText, Sense, Vec2};

use crate::icons::{Icon, paint_icon};
use crate::theme::{
    ACCENT_AMBER, ACCENT_EMBER, ACCENT_SKY, BG_ELEVATED, BG_HOVER, TEXT_MUTED, TEXT_PRIMARY,
    TEXT_SECONDARY,
};
use crate::views::treemap::{TreemapAction, draw_treemap};
use crate::widgets::{
    card_frame, danger_icon_button, empty_state_card, pill_badge, secondary_button,
    secondary_icon_button, usage_bar,
};

pub struct TreeViewState {
    pub current_dir: NodeId,
    pub marked_nodes: HashSet<NodeId>,
    pub trash_feedback: Option<String>,
}

impl Default for TreeViewState {
    fn default() -> Self {
        Self {
            current_dir: NodeId::ROOT,
            marked_nodes: HashSet::new(),
            trash_feedback: None,
        }
    }
}

pub fn draw_tree_view(
    ui: &mut egui::Ui,
    tree: Option<&ScanTree>,
    owner_names: &[String],
    state: &mut TreeViewState,
) -> Vec<PathBuf> {
    let mut trash_requests = Vec::new();

    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        ui.label(
            RichText::new("Arborescence et treemap")
                .size(20.0)
                .strong()
                .color(TEXT_PRIMARY),
        );
        ui.label(
            RichText::new("Navigation synchronisée, marquage multiple et mise à la corbeille")
                .small()
                .color(TEXT_SECONDARY),
        );
    });

    let Some(tree) = tree else {
        empty_state_card(
            ui,
            Icon::Tree,
            "Arborescence vide",
            "Lancez un scan pour explorer les dossiers et visualiser le treemap interactif.",
        );
        return trash_requests;
    };

    if tree.get(state.current_dir).is_none() {
        state.current_dir = NodeId::ROOT;
    }

    ui.add_space(10.0);

    // Fil d'Ariane cliquable + barre d'actions sur sélection
    card_frame()
        .inner_margin(Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                if state.current_dir != NodeId::ROOT {
                    if secondary_icon_button(ui, Icon::ArrowUp, "Parent").clicked()
                        && let Some(node) = tree.get(state.current_dir)
                        && node.parent != NodeId::NONE.0
                    {
                        state.current_dir = NodeId(node.parent);
                    }
                    ui.add_space(4.0);
                }

                // Construction de la chaîne fil d'Ariane
                let crumbs = breadcrumb_chain(tree, state.current_dir);
                for (idx, (nid, label)) in crumbs.iter().enumerate() {
                    if idx > 0 {
                        paint_icon(ui, Icon::ChevronRight, 12.0, TEXT_MUTED);
                    }
                    let is_last = idx + 1 == crumbs.len();
                    let text = RichText::new(label).strong().color(if is_last {
                        ACCENT_EMBER
                    } else {
                        TEXT_PRIMARY
                    });
                    if ui
                        .add(egui::Button::new(text).frame(false))
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .clicked()
                    {
                        state.current_dir = *nid;
                    }
                }

                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let marked_count = state.marked_nodes.len();
                    if marked_count > 0 {
                        let marked_bytes: u64 = state
                            .marked_nodes
                            .iter()
                            .filter_map(|&id| tree.get(id))
                            .map(|n| n.allocated_bytes)
                            .sum();
                        if danger_icon_button(ui, Icon::Trash, "Corbeille").clicked() {
                            trash_requests = state
                                .marked_nodes
                                .iter()
                                .map(|&id| tree.node_path(id))
                                .collect();
                        }
                        if secondary_button(ui, "Effacer").clicked() {
                            state.marked_nodes.clear();
                        }
                        pill_badge(
                            ui,
                            &format!("{marked_count} marqué(s) | {}", format_bytes(marked_bytes)),
                            ACCENT_EMBER,
                        );
                    }
                });
            });
        });

    if let Some(msg) = &state.trash_feedback {
        ui.add_space(4.0);
        ui.label(RichText::new(msg).small().color(TEXT_SECONDARY));
    }

    ui.add_space(10.0);
    let children = tree.sorted_children(state.current_dir);
    let parent_alloc = tree
        .get(state.current_dir)
        .map(|n| n.allocated_bytes)
        .unwrap_or(1)
        .max(1) as f64;
    let max_child = children
        .first()
        .and_then(|&cid| tree.get(cid))
        .map(|n| n.allocated_bytes)
        .unwrap_or(1)
        .max(1) as f32;

    let panel_height = ui.available_height().max(300.0);

    ui.columns(2, |cols| {
        // Colonne gauche : liste virtualisée
        card_frame()
            .inner_margin(Margin::same(10))
            .show(&mut cols[0], |ui| {
                ui.set_min_height((panel_height - 22.0).max(260.0));
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!("Contenu ({} entrées)", children.len()))
                            .small()
                            .strong()
                            .color(TEXT_SECONDARY),
                    );
                });
                ui.add_space(6.0);

                let row_height = 30.0;
                let scroll_h = (panel_height - 54.0).max(220.0);
                egui::ScrollArea::vertical().max_height(scroll_h).show_rows(
                    ui,
                    row_height,
                    children.len(),
                    |ui, range| {
                        for idx in range {
                            let cid = children[idx];
                            let Some(node) = tree.get(cid) else {
                                continue;
                            };
                            let mut is_marked = state.marked_nodes.contains(&cid);
                            let row_w = ui.available_width();
                            let (row_rect, row_resp) = ui.allocate_exact_size(
                                Vec2::new(row_w, row_height - 2.0),
                                Sense::hover(),
                            );

                            if is_marked {
                                ui.painter().rect_filled(
                                    row_rect,
                                    CornerRadius::same(6),
                                    ACCENT_EMBER.gamma_multiply(0.14),
                                );
                            } else if row_resp.hovered() {
                                ui.painter()
                                    .rect_filled(row_rect, CornerRadius::same(6), BG_HOVER);
                            } else if idx % 2 == 1 {
                                ui.painter().rect_filled(
                                    row_rect,
                                    CornerRadius::same(6),
                                    BG_ELEVATED.gamma_multiply(0.4),
                                );
                            }

                            let inner = row_rect.shrink2(Vec2::new(6.0, 2.0));
                            let mut row_ui = ui.new_child(
                                egui::UiBuilder::new()
                                    .max_rect(inner)
                                    .layout(Layout::left_to_right(Align::Center)),
                            );

                            if row_ui.checkbox(&mut is_marked, "").changed() {
                                if is_marked {
                                    state.marked_nodes.insert(cid);
                                } else {
                                    state.marked_nodes.remove(&cid);
                                }
                            }

                            let (icon, icon_col) = match node.kind {
                                FileKind::Directory => (Icon::Folder, ACCENT_AMBER),
                                FileKind::Symlink => (Icon::Symlink, ACCENT_SKY),
                                _ => (Icon::File, TEXT_MUTED),
                            };
                            paint_icon(&mut row_ui, icon, 15.0, icon_col);

                            let name = tree.node_name(cid);
                            let pct = node.allocated_bytes as f64 / parent_alloc * 100.0;
                            let rel = node.allocated_bytes as f32 / max_child;

                            let name_w = (inner.width() - 220.0).max(80.0);
                            row_ui.allocate_ui_with_layout(
                                Vec2::new(name_w, inner.height()),
                                Layout::left_to_right(Align::Center),
                                |ui| {
                                    let label = if node.kind == FileKind::Directory {
                                        RichText::new(name).strong().color(TEXT_PRIMARY)
                                    } else {
                                        RichText::new(name).color(TEXT_SECONDARY)
                                    };
                                    let btn = ui
                                        .add(egui::Button::new(label).frame(false))
                                        .on_hover_cursor(if node.kind == FileKind::Directory {
                                            CursorIcon::PointingHand
                                        } else {
                                            CursorIcon::Default
                                        });
                                    if btn.clicked() && node.kind == FileKind::Directory {
                                        state.current_dir = cid;
                                    }
                                },
                            );

                            row_ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.label(
                                    RichText::new(format!(
                                        "{:>9} ({:>4.1}%)",
                                        format_bytes(node.allocated_bytes),
                                        pct
                                    ))
                                    .monospace()
                                    .small()
                                    .color(TEXT_PRIMARY),
                                );
                                usage_bar(ui, rel, 52.0, 5.0, icon_col);
                            });
                        }
                    },
                );
            });

        // Colonne droite : treemap synchronisé
        card_frame()
            .inner_margin(Margin::same(10))
            .show(&mut cols[1], |ui| {
                ui.set_min_height((panel_height - 22.0).max(260.0));
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Treemap")
                            .small()
                            .strong()
                            .color(TEXT_SECONDARY),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(
                            RichText::new("Clic : ouvrir | Clic droit : parent")
                                .small()
                                .color(TEXT_MUTED),
                        );
                    });
                });
                ui.add_space(6.0);
                match draw_treemap(ui, tree, state.current_dir, owner_names) {
                    TreemapAction::EnterDir(dir_id) => state.current_dir = dir_id,
                    TreemapAction::GoUp => {
                        if let Some(node) = tree.get(state.current_dir)
                            && node.parent != NodeId::NONE.0
                        {
                            state.current_dir = NodeId(node.parent);
                        }
                    }
                    TreemapAction::None => {}
                }
            });
    });

    trash_requests
}

fn breadcrumb_chain(tree: &ScanTree, current: NodeId) -> Vec<(NodeId, String)> {
    let mut chain = Vec::new();
    let mut cursor = current;
    let mut guard = 0;
    while guard < 64 {
        guard += 1;
        let Some(node) = tree.get(cursor) else {
            break;
        };
        let label = if cursor == NodeId::ROOT {
            tree.root_path.to_string_lossy().into_owned()
        } else {
            tree.node_name(cursor)
        };
        chain.push((cursor, label));
        if cursor == NodeId::ROOT || node.parent == NodeId::NONE.0 {
            break;
        }
        cursor = NodeId(node.parent);
    }
    chain.reverse();
    chain
}
