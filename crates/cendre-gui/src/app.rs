//! État principal et boucle d'interface `CendreApp`.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::{Arc, mpsc};
use std::time::Duration;

use cendre_core::{NodeId, ScanOptions, ScanProgress, ScanTree, format_bytes, scan};
use cendre_sources::{
    AttributionReport, DetectorContext, PacmanDb, SourceFinding, SystemCommandRunner, XdgResolver,
    attribute_tree, run_all_detectors,
};
use egui::RichText;

use crate::theme::{ACCENT_EMBER, BG_PANEL, TEXT_MUTED, apply_cendre_theme};
use crate::views::growth::draw_growth_view;
use crate::views::live::draw_live_view;
use crate::views::programs::{ProgramsViewState, draw_programs_view};
use crate::views::sources::{SourcesViewState, draw_sources_view};
use crate::views::tree::{TreeViewState, draw_tree_view};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveTab {
    Sources,
    Programs,
    Tree,
    Growth,
    Live,
}

struct ScanCompleted {
    tree: Result<ScanTree, String>,
    findings: Vec<SourceFinding>,
    report: Option<AttributionReport>,
}

struct ScanHandle {
    progress: Arc<ScanProgress>,
    rx: mpsc::Receiver<ScanCompleted>,
}

pub struct CendreApp {
    root_input: String,
    active_tab: ActiveTab,
    tree: Option<ScanTree>,
    findings: Vec<SourceFinding>,
    attribution: Option<AttributionReport>,
    last_error: Option<String>,
    scan_handle: Option<ScanHandle>,
    sources_state: SourcesViewState,
    programs_state: ProgramsViewState,
    tree_state: TreeViewState,
}

impl CendreApp {
    pub fn new(cc: &eframe::CreationContext<'_>, initial_path: Option<PathBuf>) -> Self {
        apply_cendre_theme(&cc.egui_ctx);
        let default_root = initial_path
            .or_else(|| std::env::var_os("HOME").map(PathBuf::from))
            .unwrap_or_else(|| PathBuf::from("/"));

        let mut app = Self {
            root_input: default_root.to_string_lossy().into_owned(),
            active_tab: ActiveTab::Sources,
            tree: None,
            findings: Vec::new(),
            attribution: None,
            last_error: None,
            scan_handle: None,
            sources_state: SourcesViewState::default(),
            programs_state: ProgramsViewState::default(),
            tree_state: TreeViewState::default(),
        };
        app.start_scan();
        app
    }

    fn start_scan(&mut self) {
        if self.scan_handle.is_some() {
            return;
        }
        let path = PathBuf::from(self.root_input.trim());
        let progress = Arc::new(ScanProgress::default());
        let progress_bg = Arc::clone(&progress);
        let (tx, rx) = mpsc::channel();

        std::thread::spawn(move || {
            let opts = ScanOptions::new(path.clone());
            let pacman = PacmanDb::load_default();
            let runner = SystemCommandRunner;
            let res = scan(&opts, Some(&progress_bg));
            match res {
                Ok(mut tree) => {
                    let ctx = DetectorContext::system(
                        tree.root_path.clone(),
                        &pacman,
                        Some(&tree),
                        &runner,
                    );
                    let findings = run_all_detectors(&ctx);
                    let home = ctx.home.clone();
                    let xdg = XdgResolver::load(&home, &pacman);
                    let report = attribute_tree(
                        &mut tree,
                        &pacman,
                        &findings,
                        &xdg,
                        &HashMap::new(),
                    );
                    let _ = tx.send(ScanCompleted {
                        tree: Ok(tree),
                        findings,
                        report: Some(report),
                    });
                }
                Err(err) => {
                    let ctx = DetectorContext::system(path, &pacman, None, &runner);
                    let findings = run_all_detectors(&ctx);
                    let _ = tx.send(ScanCompleted {
                        tree: Err(err.to_string()),
                        findings,
                        report: None,
                    });
                }
            }
        });

        self.scan_handle = Some(ScanHandle { progress, rx });
    }

    fn poll_scan(&mut self, ctx: &egui::Context) {
        let Some(handle) = &self.scan_handle else {
            return;
        };

        if let Ok(done) = handle.rx.try_recv() {
            self.findings = done.findings;
            match done.tree {
                Ok(t) => {
                    self.tree = Some(t);
                    self.attribution = done.report;
                    self.tree_state.current_dir = NodeId::ROOT;
                    self.last_error = None;
                }
                Err(e) => {
                    self.last_error = Some(e);
                }
            }
            self.scan_handle = None;
            ctx.request_repaint();
        } else {
            // Redessin réactif uniquement tant qu'un scan tourne (0 % CPU au repos).
            ctx.request_repaint_after(Duration::from_millis(80));
        }
    }
}

impl eframe::App for CendreApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.poll_scan(&ctx);

        egui::Panel::top("cendre_topbar").show(ui, |ui| {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("🔥 CENDRE").strong().size(18.0).color(ACCENT_EMBER));
                ui.separator();
                ui.label("Racine :");
                ui.add(egui::TextEdit::singleline(&mut self.root_input).desired_width(240.0));
                if ui.button("/").clicked() {
                    self.root_input = "/".to_string();
                }
                if ui.button("~").clicked()
                    && let Some(home) = std::env::var_os("HOME")
                {
                    self.root_input = home.to_string_lossy().into_owned();
                }

                if let Some(handle) = &self.scan_handle {
                    if ui.button("Annuler").clicked() {
                        handle.progress.cancel();
                    }
                    let files = handle.progress.files_scanned.load(Ordering::Relaxed);
                    let bytes = handle.progress.allocated_bytes.load(Ordering::Relaxed);
                    ui.spinner();
                    ui.label(format!("{files} fichiers • {}", format_bytes(bytes)));
                } else if ui.button("Scanner").clicked() {
                    self.start_scan();
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        RichText::new("Doublons : utiliser czkawka-gui")
                            .small()
                            .color(TEXT_MUTED),
                    );
                    if let Some(tree) = &self.tree {
                        let root_alloc = tree.get(NodeId::ROOT).map(|n| n.allocated_bytes).unwrap_or(0);
                        ui.label(
                            RichText::new(format!(
                                "{} en {} ms",
                                format_bytes(root_alloc),
                                tree.scan_duration_ms
                            ))
                            .small()
                            .color(TEXT_MUTED),
                        );
                    }
                });
            });

            ui.add_space(4.0);
            ui.horizontal(|ui| {
                for (tab, label) in [
                    (ActiveTab::Sources, "Sources"),
                    (ActiveTab::Programs, "Programmes"),
                    (ActiveTab::Tree, "Arborescence"),
                    (ActiveTab::Growth, "Croissance"),
                    (ActiveTab::Live, "En direct"),
                ] {
                    if ui
                        .selectable_label(self.active_tab == tab, label)
                        .clicked()
                    {
                        self.active_tab = tab;
                    }
                }
            });
            ui.add_space(4.0);
        });

        egui::CentralPanel::default()
            .frame(egui::Frame::central_panel(ui.style()).fill(BG_PANEL))
            .show(ui, |ui| {
                if let Some(err) = &self.last_error {
                    ui.colored_label(egui::Color32::LIGHT_RED, format!("Erreur : {err}"));
                }

                match self.active_tab {
                    ActiveTab::Sources => {
                        draw_sources_view(ui, &self.findings, &mut self.sources_state);
                    }
                    ActiveTab::Programs => {
                        draw_programs_view(
                            ui,
                            self.attribution.as_ref(),
                            &mut self.programs_state,
                        );
                    }
                    ActiveTab::Tree => {
                        let empty_owners: Vec<String> = Vec::new();
                        let owners = self
                            .attribution
                            .as_ref()
                            .map(|a| a.owner_names.as_slice())
                            .unwrap_or(&empty_owners);
                        draw_tree_view(ui, self.tree.as_ref(), owners, &mut self.tree_state);
                    }
                    ActiveTab::Growth => draw_growth_view(ui),
                    ActiveTab::Live => draw_live_view(ui),
                }
            });
    }
}
