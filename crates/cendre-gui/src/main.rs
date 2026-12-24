//! Point d'entrée de l'interface graphique `cendre-gui`.

mod app;
mod cleanup_modal;
mod icons;
mod marks;
mod theme;
mod views;
mod widgets;

fn main() -> eframe::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!(
            "cendre-gui {} — Interface graphique egui pour Cendre\n\nUsage: cendre-gui [CHEMIN]\n\nOptions:\n  -h, --help     Affiche cette aide\n  -V, --version  Affiche la version",
            env!("CARGO_PKG_VERSION")
        );
        return Ok(());
    }
    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("cendre-gui {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }

    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn")),
        )
        .init();

    let initial_path = args.get(1).map(std::path::PathBuf::from);
    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Cendre — Analyseur de stockage Arch Linux")
            .with_inner_size([1400.0, 860.0])
            .with_min_inner_size([1020.0, 640.0]),
        ..Default::default()
    };

    eframe::run_native(
        "Cendre",
        native_options,
        Box::new(move |cc| Ok(Box::new(app::CendreApp::new(cc, initial_path)))),
    )
}
