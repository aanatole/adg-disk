//! Vue 4 : Croissance entre scans (complétée au jalon J3 avec cendre-index).

use egui::RichText;

use crate::theme::TEXT_MUTED;

pub fn draw_growth_view(ui: &mut egui::Ui) {
    ui.heading("Croissance entre scans");
    ui.add_space(8.0);
    ui.label(
        RichText::new(
            "L'historique persistant redb et les courbes par propriétaire seront branchés au jalon J3.",
        )
        .color(TEXT_MUTED),
    );
}
