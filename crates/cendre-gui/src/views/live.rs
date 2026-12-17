//! Vue 5 : Activité d'écriture en direct (complétée au jalon J5 avec cgroups + fanotify).

use egui::RichText;

use crate::theme::TEXT_MUTED;

pub fn draw_live_view(ui: &mut egui::Ui) {
    ui.heading("Écritures en direct");
    ui.add_space(8.0);
    ui.label(
        RichText::new(
            "Les compteurs cgroups v2, /proc/<pid>/io et le flux fanotify seront branchés au jalon J5.",
        )
        .color(TEXT_MUTED),
    );
}
