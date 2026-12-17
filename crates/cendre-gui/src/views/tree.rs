//! Vue 3 : Arborescence virtualisée + marquage style dua + Treemap synchronisé.

use std::collections::HashSet;
use std::path::PathBuf;

use cendre_core::{FileKind, NodeId, ScanTree, format_bytes};
use egui::RichText;

use crate::theme::{ACCENT_EMBER, BG_PANEL, TEXT_MUTED};
use crate::views::treemap::{TreemapAction, draw_treemap};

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
    let Some(tree) = tree else {
        ui.label(RichText::new("Lancez un scan pour explorer l'arborescence.").color(TEXT_MUTED));
        return trash_requests;
    };

    if tree.get(state.current_dir).is_none() {
        state.current_dir = NodeId::ROOT;
    }

    // Fil d'Ariane + barre d'actions sur sélection
    ui.horizontal(|ui| {
        if state.current_dir != NodeId::ROOT
            && ui.button("⬆ Parent").clicked()
            && let Some(node) = tree.get(state.current_dir)
            && node.parent != NodeId::NONE.0
        {
            state.current_dir = NodeId(node.parent);
        }

        let path_str = tree
            .node_path(state.current_dir)
            .to_string_lossy()
            .into_owned();
        ui.label(RichText::new(path_str).strong().color(ACCENT_EMBER));

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let marked_count = state.marked_nodes.len();
            if marked_count > 0 {
                let marked_bytes: u64 = state
                    .marked_nodes
                    .iter()
                    .filter_map(|&id| tree.get(id))
                    .map(|n| n.allocated_bytes)
                    .sum();
                if ui.button("Mettre à la corbeille").clicked() {
                    trash_requests = state
                        .marked_nodes
                        .iter()
                        .map(|&id| tree.node_path(id))
                        .collect();
                }
                if ui.button("Effacer sélection").clicked() {
                    state.marked_nodes.clear();
                }
                ui.label(
                    RichText::new(format!(
                        "{marked_count} marqué(s) : {}",
                        format_bytes(marked_bytes)
                    ))
                    .color(ACCENT_EMBER),
                );
            }
        });
    });

    if let Some(msg) = &state.trash_feedback {
        ui.label(RichText::new(msg).small().color(TEXT_MUTED));
    }

    ui.add_space(6.0);
    let children = tree.sorted_children(state.current_dir);
    let parent_alloc = tree
        .get(state.current_dir)
        .map(|n| n.allocated_bytes)
        .unwrap_or(1)
        .max(1) as f64;

    ui.columns(2, |cols| {
        // Colonne gauche : liste virtualisée
        egui::Frame::group(cols[0].style())
            .fill(BG_PANEL)
            .show(&mut cols[0], |ui| {
                let row_height = 24.0;
                egui::ScrollArea::vertical()
                    .max_height(ui.available_height().max(260.0))
                    .show_rows(ui, row_height, children.len(), |ui, range| {
                        for idx in range {
                            let cid = children[idx];
                            let Some(node) = tree.get(cid) else {
                                continue;
                            };
                            let mut is_marked = state.marked_nodes.contains(&cid);
                            ui.horizontal(|ui| {
                                if ui.checkbox(&mut is_marked, "").changed() {
                                    if is_marked {
                                        state.marked_nodes.insert(cid);
                                    } else {
                                        state.marked_nodes.remove(&cid);
                                    }
                                }
                                let icon = if node.kind == FileKind::Directory {
                                    "📁"
                                } else if node.kind == FileKind::Symlink {
                                    "🔗"
                                } else {
                                    "📄"
                                };
                                let label = format!("{icon} {}", tree.node_name(cid));
                                if ui.selectable_label(false, label).clicked()
                                    && node.kind == FileKind::Directory
                                {
                                    state.current_dir = cid;
                                }
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        let pct =
                                            node.allocated_bytes as f64 / parent_alloc * 100.0;
                                        ui.label(format!(
                                            "{:>9} ({:>4.1}%)",
                                            format_bytes(node.allocated_bytes),
                                            pct
                                        ));
                                    },
                                );
                            });
                        }
                    });
            });

        // Colonne droite : treemap synchronisé
        match draw_treemap(&mut cols[1], tree, state.current_dir, owner_names) {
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

    trash_requests
}
