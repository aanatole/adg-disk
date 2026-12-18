//! Treemap squarified interactif peint via `egui::Painter`.

use cendre_core::{FileKind, NodeId, ScanTree, format_bytes};
use egui::{Color32, CornerRadius, CursorIcon, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2};

use crate::theme::{BG_CANVAS, BORDER_SUBTLE, TEXT_MUTED, TEXT_PRIMARY, palette_color};

/// Bornes géométriques génériques pour le calcul squarified (testable sans contexte GUI).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RectBounds {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl RectBounds {
    pub fn area(self) -> f32 {
        (self.w.max(0.0)) * (self.h.max(0.0))
    }
}

/// Rectangle calculé pour un nœud du treemap.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TreemapRect {
    pub node_id: u32,
    pub weight: u64,
    pub bounds: RectBounds,
}

/// Algorithme Squarified Treemap (Bruls, Huizing, van Wijk).
pub fn compute_squarified_layout(items: &[(u32, u64)], rect: RectBounds) -> Vec<TreemapRect> {
    let mut filtered: Vec<(u32, u64)> = items.iter().copied().filter(|&(_, w)| w > 0).collect();
    if filtered.is_empty() || rect.w <= 0.0 || rect.h <= 0.0 {
        return Vec::new();
    }
    filtered.sort_unstable_by_key(|item| std::cmp::Reverse(item.1));

    let total_weight: f64 = filtered.iter().map(|&(_, w)| w as f64).sum();
    let total_area = rect.area() as f64;
    if total_weight <= 0.0 || total_area <= 0.0 {
        return Vec::new();
    }

    let scaled: Vec<(u32, u64, f64)> = filtered
        .into_iter()
        .map(|(id, w)| (id, w, (w as f64 / total_weight) * total_area))
        .collect();

    let mut out = Vec::with_capacity(scaled.len());
    squarify(&scaled, Vec::new(), rect, &mut out);
    out
}

fn squarify(
    remaining: &[(u32, u64, f64)],
    mut row: Vec<(u32, u64, f64)>,
    rect: RectBounds,
    out: &mut Vec<TreemapRect>,
) {
    if remaining.is_empty() {
        layout_row(&row, rect, out);
        return;
    }

    let short_side = rect.w.min(rect.h) as f64;
    if short_side <= 0.0 {
        return;
    }

    let head = remaining[0];
    if row.is_empty() {
        row.push(head);
        squarify(&remaining[1..], row, rect, out);
        return;
    }

    let cur_worst = worst_aspect(&row, short_side);
    let mut candidate = row.clone();
    candidate.push(head);
    let new_worst = worst_aspect(&candidate, short_side);

    if new_worst <= cur_worst {
        squarify(&remaining[1..], candidate, rect, out);
    } else {
        let next_rect = layout_row(&row, rect, out);
        squarify(remaining, Vec::new(), next_rect, out);
    }
}

fn worst_aspect(row: &[(u32, u64, f64)], short_side: f64) -> f64 {
    let sum: f64 = row.iter().map(|r| r.2).sum();
    if sum <= 0.0 || short_side <= 0.0 {
        return f64::INFINITY;
    }
    let s2 = sum * sum;
    let w2 = short_side * short_side;
    let mut worst = 0.0f64;
    for &(_, _, area) in row {
        if area <= 0.0 {
            continue;
        }
        let r1 = (w2 * area) / s2;
        let r2 = s2 / (w2 * area);
        worst = worst.max(r1.max(r2));
    }
    worst
}

fn layout_row(row: &[(u32, u64, f64)], rect: RectBounds, out: &mut Vec<TreemapRect>) -> RectBounds {
    let row_area: f64 = row.iter().map(|r| r.2).sum();
    if row.is_empty() || row_area <= 0.0 || rect.w <= 0.0 || rect.h <= 0.0 {
        return rect;
    }

    if rect.w >= rect.h {
        let col_w = (row_area / rect.h as f64) as f32;
        let col_w = col_w.min(rect.w);
        let mut cy = rect.y;
        for &(id, weight, area) in row {
            let item_h = if col_w > 0.0 {
                (area / col_w as f64) as f32
            } else {
                0.0
            };
            let clamped_h = item_h.min((rect.y + rect.h) - cy).max(0.0);
            out.push(TreemapRect {
                node_id: id,
                weight,
                bounds: RectBounds {
                    x: rect.x,
                    y: cy,
                    w: col_w,
                    h: clamped_h,
                },
            });
            cy += clamped_h;
        }
        RectBounds {
            x: rect.x + col_w,
            y: rect.y,
            w: (rect.w - col_w).max(0.0),
            h: rect.h,
        }
    } else {
        let row_h = (row_area / rect.w as f64) as f32;
        let row_h = row_h.min(rect.h);
        let mut cx = rect.x;
        for &(id, weight, area) in row {
            let item_w = if row_h > 0.0 {
                (area / row_h as f64) as f32
            } else {
                0.0
            };
            let clamped_w = item_w.min((rect.x + rect.w) - cx).max(0.0);
            out.push(TreemapRect {
                node_id: id,
                weight,
                bounds: RectBounds {
                    x: cx,
                    y: rect.y,
                    w: clamped_w,
                    h: row_h,
                },
            });
            cx += clamped_w;
        }
        RectBounds {
            x: rect.x,
            y: rect.y + row_h,
            w: rect.w,
            h: (rect.h - row_h).max(0.0),
        }
    }
}

/// Action utilisateur émise par le treemap.
pub enum TreemapAction {
    None,
    EnterDir(NodeId),
    GoUp,
}

/// Dessine le treemap interactif pour les enfants de `current_dir`.
pub fn draw_treemap(
    ui: &mut egui::Ui,
    tree: &ScanTree,
    current_dir: NodeId,
    owner_names: &[String],
) -> TreemapAction {
    let available = ui.available_size();
    let size = Vec2::new(available.x.max(120.0), available.y.max(200.0));
    let (response, painter) = ui.allocate_painter(size, Sense::click());
    let rect = response.rect;

    painter.rect_filled(rect, CornerRadius::same(8), BG_CANVAS);
    painter.rect_stroke(
        rect,
        CornerRadius::same(8),
        Stroke::new(1.0, BORDER_SUBTLE),
        StrokeKind::Inside,
    );

    let children = tree.sorted_children(current_dir);
    let items: Vec<(u32, u64)> = children
        .iter()
        .take(120)
        .filter_map(|&cid| {
            let n = tree.get(cid)?;
            (n.allocated_bytes > 0).then_some((cid.0, n.allocated_bytes))
        })
        .collect();

    if items.is_empty() {
        painter.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            "Répertoire vide",
            egui::FontId::proportional(14.0),
            TEXT_MUTED,
        );
        return TreemapAction::None;
    }

    let bounds = RectBounds {
        x: rect.min.x + 4.0,
        y: rect.min.y + 4.0,
        w: (rect.width() - 8.0).max(0.0),
        h: (rect.height() - 8.0).max(0.0),
    };
    let rects = compute_squarified_layout(&items, bounds);
    let parent_alloc = tree
        .get(current_dir)
        .map(|n| n.allocated_bytes)
        .unwrap_or(1)
        .max(1) as f64;

    let pointer_pos = ui.ctx().pointer_hover_pos();
    let mut hovered_node: Option<NodeId> = None;

    for tr in &rects {
        if tr.bounds.w < 3.0 || tr.bounds.h < 3.0 {
            continue;
        }
        let r = Rect::from_min_size(
            Pos2::new(tr.bounds.x + 1.5, tr.bounds.y + 1.5),
            Vec2::new((tr.bounds.w - 3.0).max(1.0), (tr.bounds.h - 3.0).max(1.0)),
        );
        let nid = NodeId(tr.node_id);
        let Some(node) = tree.get(nid) else {
            continue;
        };

        let color_seed = if node.owner_id != u32::MAX {
            node.owner_id
        } else {
            tr.node_id
        };
        let mut fill = palette_color(color_seed);
        if node.kind != FileKind::Directory {
            fill = fill.gamma_multiply(0.68);
        }

        let is_hovered = pointer_pos.is_some_and(|p| r.contains(p));
        if is_hovered {
            hovered_node = Some(nid);
            fill = fill.gamma_multiply(1.22);
        }

        let radius = CornerRadius::same(5);
        painter.rect_filled(r, radius, fill);
        painter.rect_stroke(
            r,
            radius,
            Stroke::new(
                if is_hovered { 1.5 } else { 0.8 },
                if is_hovered {
                    TEXT_PRIMARY
                } else {
                    BG_CANVAS.gamma_multiply(0.9)
                },
            ),
            StrokeKind::Inside,
        );

        if r.width() > 54.0 && r.height() > 26.0 {
            let name = tree.node_name(nid);
            let label = if r.height() > 44.0 {
                format!("{name}\n{}", format_bytes(node.allocated_bytes))
            } else {
                name
            };
            let clipped = painter.with_clip_rect(r.shrink(5.0));
            clipped.text(
                r.min + Vec2::new(6.0, 5.0),
                egui::Align2::LEFT_TOP,
                label,
                egui::FontId::proportional(11.5),
                Color32::from_rgb(248, 250, 252),
            );
        }
    }

    if let Some(nid) = hovered_node
        && let Some(node) = tree.get(nid)
    {
        let owner = if node.owner_id == u32::MAX {
            "Orphelin"
        } else {
            owner_names
                .get(node.owner_id as usize)
                .map(String::as_str)
                .unwrap_or("Orphelin")
        };
        let pct = node.allocated_bytes as f64 / parent_alloc * 100.0;
        let resp = if node.kind == FileKind::Directory {
            response.clone().on_hover_cursor(CursorIcon::PointingHand)
        } else {
            response.clone()
        };
        resp.on_hover_text(format!(
            "{}\nAlloué : {} ({:.1}%)\nApparent : {}\nPropriétaire : {}",
            tree.node_name(nid),
            format_bytes(node.allocated_bytes),
            pct,
            format_bytes(node.apparent_bytes),
            owner
        ));
    }

    if response.clicked()
        && let Some(nid) = hovered_node
        && tree.get(nid).is_some_and(|n| n.kind == FileKind::Directory)
    {
        return TreemapAction::EnterDir(nid);
    }
    if response.secondary_clicked() {
        return TreemapAction::GoUp;
    }

    TreemapAction::None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn squarified_layout_preserves_bounds_and_area() {
        let items = vec![(1, 600), (2, 300), (3, 100), (4, 0)];
        let bounds = RectBounds {
            x: 0.0,
            y: 0.0,
            w: 1000.0,
            h: 500.0,
        };
        let rects = compute_squarified_layout(&items, bounds);
        assert_eq!(rects.len(), 3);

        let sum_area: f32 = rects.iter().map(|r| r.bounds.area()).sum();
        assert!((sum_area - bounds.area()).abs() < 1.0);
        for r in rects {
            assert!(r.bounds.x >= 0.0 && r.bounds.y >= 0.0);
            assert!(r.bounds.x + r.bounds.w <= bounds.w + 0.01);
            assert!(r.bounds.y + r.bounds.h <= bounds.h + 0.01);
        }

        assert!(compute_squarified_layout(&[], bounds).is_empty());
    }
}
