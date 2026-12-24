//! État principal et boucle d'interface `DiskApp`.

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, mpsc};
use std::time::Duration;

use adg_disk_core::{
    NodeId, ScanOptions, ScanProgress, ScanTree, format_bytes, format_optional_bytes, scan,
};
use adg_disk_index::{
    HistoryStore, IndexPaths, load_app_registry_smart, load_attribution_cache, load_snapshot,
    save_attribution_cache, save_snapshot,
};
use adg_disk_sources::{
    ActionLog, ActionLogEntry, AppRegistry, AttributionReport, CleanupRequest, DetectorContext,
    LibraryResolver, SourceFinding, SystemCommandRunner, attribute_tree, run_all_detectors,
};
use egui::{Align, CornerRadius, CursorIcon, Frame, Layout, Margin, RichText, Sense, Stroke, Vec2};

use crate::cleanup_modal::{CleanupModal, Completed, ModalEvent};
use crate::icons::{Icon, draw_icon, draw_logo, paint_icon};
use crate::theme::{
    ACCENT, BG_CANVAS, BG_SIDEBAR, BORDER_SUBTLE, DANGER_RED, OK_GREEN, TEXT_MUTED, TEXT_PRIMARY,
    TEXT_SECONDARY, apply_theme,
};
use crate::views::growth::{GrowthViewState, draw_growth_view};
use crate::views::live::{LiveViewState, draw_live_view};
use crate::views::programs::{ProgramsViewState, draw_programs_view};
use crate::views::sources::{SourcesViewState, draw_sources_view};
use crate::views::tree::{TreeViewState, draw_tree_view};
use crate::views::volumes::{VolumesViewState, draw_volumes_view};
use crate::widgets::{
    card_frame, copy_button, danger_icon_button, pill_badge, primary_icon_button, secondary_button,
    sidebar_nav_item, status_dot, subtle_card_frame,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveTab {
    Sources,
    Programs,
    Tree,
    Growth,
    Live,
    Volumes,
}

struct ScanCompleted {
    tree: Result<ScanTree, String>,
    findings: Vec<SourceFinding>,
    report: Option<AttributionReport>,
    apps: Arc<AppRegistry>,
}

struct ScanHandle {
    progress: Arc<ScanProgress>,
    rx: mpsc::Receiver<ScanCompleted>,
}

pub struct DiskApp {
    root_input: String,
    active_tab: ActiveTab,
    tree: Option<ScanTree>,
    findings: Vec<SourceFinding>,
    attribution: Option<AttributionReport>,
    apps: Arc<AppRegistry>,
    last_error: Option<String>,
    last_cleanup_notice: Option<(String, Option<u64>)>,
    scan_handle: Option<ScanHandle>,
    /// Un autre dossier a été demandé pendant un scan : il est lancé à la fin de celui-ci.
    scan_queued: bool,
    index_paths: IndexPaths,
    show_action_log: bool,
    recent_logs: Vec<ActionLogEntry>,
    cleanup_modal: Option<CleanupModal>,
    sources_state: SourcesViewState,
    programs_state: ProgramsViewState,
    tree_state: TreeViewState,
    growth_state: GrowthViewState,
    live_state: LiveViewState,
    volumes_state: VolumesViewState,
}

impl DiskApp {
    pub fn new(cc: &eframe::CreationContext<'_>, initial_path: Option<PathBuf>) -> Self {
        apply_theme(&cc.egui_ctx);
        let default_root = initial_path
            .or_else(|| std::env::var_os("HOME").map(PathBuf::from))
            .unwrap_or_else(|| PathBuf::from("/"));

        let index_paths = IndexPaths::default_user();
        let recent_logs = ActionLog::default_user().read_recent(30);

        let mut app = Self {
            root_input: default_root.to_string_lossy().into_owned(),
            active_tab: ActiveTab::Sources,
            tree: None,
            findings: Vec::new(),
            attribution: None,
            apps: Arc::new(AppRegistry::default()),
            last_error: None,
            last_cleanup_notice: None,
            scan_handle: None,
            scan_queued: false,
            index_paths,
            show_action_log: false,
            recent_logs,
            cleanup_modal: None,
            sources_state: SourcesViewState::default(),
            programs_state: ProgramsViewState::default(),
            tree_state: TreeViewState::default(),
            growth_state: GrowthViewState::default(),
            live_state: LiveViewState::default(),
            volumes_state: VolumesViewState::default(),
        };

        app.try_load_cached(&default_root);
        app.refresh_growth_state(&default_root);
        app.start_scan();
        app
    }

    fn try_load_cached(&mut self, root: &PathBuf) {
        let canonical = std::fs::canonicalize(root).unwrap_or_else(|_| root.clone());
        let snap_path = self.index_paths.snapshot_path_for(&canonical);
        if snap_path.exists()
            && let Ok(tree) = load_snapshot(&snap_path)
        {
            self.tree = Some(tree);
        }
        let attr_path = self.index_paths.attribution_path_for(&canonical);
        if attr_path.exists()
            && let Ok(attr) = load_attribution_cache(&attr_path)
        {
            self.attribution = Some(attr);
        }
    }

    fn refresh_growth_state(&mut self, root: &PathBuf) {
        let canonical = std::fs::canonicalize(root).unwrap_or_else(|_| root.clone());
        let Ok(history) = HistoryStore::open(&self.index_paths.history_db_path) else {
            return;
        };
        if let Ok(scans) = history.list_scans(Some(&canonical)) {
            self.growth_state.scans = scans;
            if self.growth_state.scans.len() >= 2 {
                let len = self.growth_state.scans.len();
                self.growth_state.selected_old_idx = len - 2;
                self.growth_state.selected_new_idx = len - 1;
                let old_id = self.growth_state.scans[len - 2].scan_id;
                let new_id = self.growth_state.scans[len - 1].scan_id;
                if let Ok(sum) = history.growth_between(old_id, new_id) {
                    self.programs_state.growth_by_owner = sum
                        .owner_diffs
                        .iter()
                        .map(|d| ((d.layer, d.owner.clone()), d.delta_allocated))
                        .collect();
                    self.growth_state.summary = Some(sum);
                }
            }
        }
        if let Ok(ts) = history.top_owners_timeseries(Some(&canonical), 6) {
            self.growth_state.timeseries = ts;
        }
    }

    fn start_scan(&mut self) {
        if self.scan_handle.is_some() {
            return;
        }
        let path = PathBuf::from(self.root_input.trim());
        let progress = Arc::new(ScanProgress::default());
        let progress_bg = Arc::clone(&progress);
        let idx_paths = self.index_paths.clone();
        let (tx, rx) = mpsc::channel();

        std::thread::spawn(move || {
            let opts = ScanOptions::new(path.clone());
            let apps = Arc::new(load_app_registry_smart(&idx_paths));
            let runner = SystemCommandRunner::default();
            let res = scan(&opts, Some(&progress_bg));
            match res {
                Ok(mut tree) => {
                    let ctx = DetectorContext::system(
                        tree.root_path.clone(),
                        &apps,
                        Some(&tree),
                        &runner,
                    );
                    let findings = run_all_detectors(&ctx);
                    let home = ctx.home.clone();
                    let library = LibraryResolver::load(&home, &apps);
                    let report = attribute_tree(&mut tree, &apps, &findings, &library);

                    if !progress_bg.is_cancelled() {
                        let _ = save_snapshot(&tree, &idx_paths.snapshot_path_for(&tree.root_path));
                        let _ = save_attribution_cache(
                            &report,
                            &idx_paths.attribution_path_for(&tree.root_path),
                        );
                        if let Ok(mut history) = HistoryStore::open(&idx_paths.history_db_path) {
                            let _ = history.record_scan(&tree, &report, 4);
                        }
                    }

                    let _ = tx.send(ScanCompleted {
                        tree: Ok(tree),
                        findings,
                        report: Some(report),
                        apps,
                    });
                }
                Err(err) => {
                    let ctx = DetectorContext::system(path, &apps, None, &runner);
                    let findings = run_all_detectors(&ctx);
                    let _ = tx.send(ScanCompleted {
                        tree: Err(err.to_string()),
                        findings,
                        report: None,
                        apps,
                    });
                }
            }
        });

        self.scan_handle = Some(ScanHandle { progress, rx });
    }

    /// Répercute des nettoyages réussis sur les vues, sans attendre un nouveau scan.
    fn apply_completed_cleanups(&mut self, completed: &[Completed]) {
        let Some((_, last)) = completed.last() else {
            return;
        };
        for (req, res) in completed {
            match &req.path {
                Some(path) => self.forget_path(path),
                None => {
                    self.reduce_findings(&req.action_id, res.bytes_freed.unwrap_or_default());
                }
            }
        }

        let mut message = match completed.len() {
            1 => last.message.clone(),
            count => format!("{count} éléments traités"),
        };
        if let Some(warning) = completed.iter().find_map(|(_, r)| r.audit_warning.as_ref()) {
            message = format!("{message}\n{warning}");
        }
        let bytes_freed = completed.iter().map(|(_, r)| r.bytes_freed).sum();
        self.last_cleanup_notice = Some((message, bytes_freed));
    }

    fn forget_path(&mut self, target: &Path) {
        self.tree_state.marks.remove_tree(target);
        for finding in &mut self.findings {
            let mut removed_bytes = 0u64;
            finding.items.retain(|item| {
                let removed = item.path.as_deref() == Some(target);
                if removed {
                    removed_bytes = removed_bytes.saturating_add(item.allocated_bytes);
                }
                !removed
            });
            finding.paths.retain(|p| p != target);
            finding.allocated_bytes = finding.allocated_bytes.saturating_sub(removed_bytes);
            finding.apparent_bytes = finding.apparent_bytes.saturating_sub(removed_bytes);
        }
        self.findings
            .retain(|f| f.allocated_bytes > 0 || !f.items.is_empty());
    }

    fn reduce_findings(&mut self, action_id: &str, bytes_freed: u64) {
        for finding in &mut self.findings {
            if finding.action_id.as_deref() == Some(action_id) {
                finding.allocated_bytes = finding.allocated_bytes.saturating_sub(bytes_freed);
                finding.apparent_bytes = finding.apparent_bytes.saturating_sub(bytes_freed);
            }
        }
    }

    fn open_cleanup_modal(&mut self, requests: Vec<CleanupRequest>) {
        self.cleanup_modal = Some(CleanupModal::new(
            requests,
            Arc::clone(&self.apps),
            self.index_paths.clone(),
        ));
    }

    fn draw_cleanup_modal(&mut self, ctx: &egui::Context) {
        let Some(modal) = &mut self.cleanup_modal else {
            return;
        };
        let event = modal.show(ctx);
        if !modal.is_open() {
            self.cleanup_modal = None;
        }
        if let ModalEvent::Executed(completed) = event {
            self.recent_logs = ActionLog::default_user().read_recent(30);
            self.apply_completed_cleanups(&completed);
        }
    }

    fn poll_scan(&mut self, ctx: &egui::Context) {
        let Some(handle) = &self.scan_handle else {
            return;
        };

        if let Ok(done) = handle.rx.try_recv() {
            self.findings = done.findings;
            self.apps = done.apps;
            match done.tree {
                Ok(t) => {
                    let root_p = t.root_path.clone();
                    self.tree_state.marks.sync_with(&t);
                    self.tree = Some(t);
                    self.attribution = done.report;
                    self.tree_state.current_dir = NodeId::ROOT;
                    self.last_error = None;
                    self.refresh_growth_state(&root_p);
                }
                Err(e) => {
                    self.last_error = Some(e);
                }
            }
            self.scan_handle = None;
            if std::mem::take(&mut self.scan_queued) {
                self.start_scan();
            }
            ctx.request_repaint();
        } else {
            ctx.request_repaint_after(Duration::from_millis(80));
        }
    }

    fn draw_sidebar(&mut self, ui: &mut egui::Ui) {
        egui::Panel::left("sidebar")
            .default_size(226.0)
            .resizable(false)
            .frame(
                Frame::new()
                    .fill(BG_SIDEBAR)
                    .stroke(Stroke::new(1.0, BORDER_SUBTLE))
                    .inner_margin(Margin::symmetric(12, 14)),
            )
            .show(ui, |ui| {
                // En-tête marque
                ui.horizontal(|ui| {
                    let (logo_rect, _) = ui.allocate_exact_size(Vec2::splat(32.0), Sense::hover());
                    draw_logo(ui.painter(), logo_rect);
                    ui.add_space(4.0);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        ui.label(
                            RichText::new("adg-disk")
                                .size(18.0)
                                .strong()
                                .color(TEXT_PRIMARY),
                        );
                        ui.label(
                            RichText::new(format!("v{}", env!("CARGO_PKG_VERSION")))
                                .small()
                                .color(TEXT_MUTED),
                        );
                    });
                });

                ui.add_space(18.0);
                ui.label(RichText::new("ANALYSE").small().strong().color(TEXT_MUTED));
                ui.add_space(4.0);

                let sources_badge =
                    (!self.findings.is_empty()).then(|| self.findings.len().to_string());
                let programs_badge = self
                    .attribution
                    .as_ref()
                    .map(|a| a.programs.len().to_string());
                let growth_badge = (self.growth_state.scans.len() >= 2)
                    .then(|| self.growth_state.scans.len().to_string());
                let live_badge: Option<String> = None;

                if sidebar_nav_item(
                    ui,
                    Icon::Sources,
                    "Sources",
                    self.active_tab == ActiveTab::Sources,
                    sources_badge.as_deref(),
                )
                .clicked()
                {
                    self.active_tab = ActiveTab::Sources;
                }
                if sidebar_nav_item(
                    ui,
                    Icon::Programs,
                    "Programmes",
                    self.active_tab == ActiveTab::Programs,
                    programs_badge.as_deref(),
                )
                .clicked()
                {
                    self.active_tab = ActiveTab::Programs;
                }
                if sidebar_nav_item(
                    ui,
                    Icon::Tree,
                    "Arborescence",
                    self.active_tab == ActiveTab::Tree,
                    None,
                )
                .clicked()
                {
                    self.active_tab = ActiveTab::Tree;
                }
                if sidebar_nav_item(
                    ui,
                    Icon::Growth,
                    "Croissance",
                    self.active_tab == ActiveTab::Growth,
                    growth_badge.as_deref(),
                )
                .clicked()
                {
                    self.active_tab = ActiveTab::Growth;
                }
                if sidebar_nav_item(
                    ui,
                    Icon::Live,
                    "En direct",
                    self.active_tab == ActiveTab::Live,
                    live_badge.as_deref(),
                )
                .clicked()
                {
                    self.active_tab = ActiveTab::Live;
                }

                ui.add_space(14.0);
                ui.label(RichText::new("DISQUES").small().strong().color(TEXT_MUTED));
                ui.add_space(4.0);
                let volumes_badge = self
                    .volumes_state
                    .drive_count()
                    .map(|count| count.to_string());
                if sidebar_nav_item(
                    ui,
                    Icon::Drive,
                    "Volumes",
                    self.active_tab == ActiveTab::Volumes,
                    volumes_badge.as_deref(),
                )
                .clicked()
                {
                    self.active_tab = ActiveTab::Volumes;
                }

                // Pied de barre latérale
                ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
                    ui.label(
                        RichText::new("Doublons : czkawka-gui")
                            .small()
                            .color(TEXT_MUTED),
                    );
                    ui.add_space(6.0);

                    let log_label = format!("Journal ({})", self.recent_logs.len());
                    if sidebar_nav_item(ui, Icon::Log, &log_label, self.show_action_log, None)
                        .clicked()
                    {
                        self.show_action_log = !self.show_action_log;
                        if self.show_action_log {
                            self.recent_logs = ActionLog::default_user().read_recent(30);
                        }
                    }

                    ui.add_space(6.0);
                    subtle_card_frame().show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            paint_icon(ui, Icon::Shield, 15.0, OK_GREEN);
                            ui.label(RichText::new("macOS natif").small().color(TEXT_SECONDARY));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.label(
                                    RichText::new("Sans démon").small().strong().color(OK_GREEN),
                                );
                                status_dot(ui, OK_GREEN, 7.0);
                            });
                        });
                    });
                });
            });
    }

    fn draw_action_log_drawer(&mut self, ui: &mut egui::Ui) {
        if !self.show_action_log {
            return;
        }
        egui::Panel::right("action_log_panel")
            .default_size(360.0)
            .frame(
                Frame::new()
                    .fill(BG_SIDEBAR)
                    .stroke(Stroke::new(1.0, BORDER_SUBTLE))
                    .inner_margin(Margin::same(14)),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    paint_icon(ui, Icon::Log, 17.0, ACCENT);
                    ui.label(
                        RichText::new("Journal des actions")
                            .size(16.0)
                            .strong()
                            .color(TEXT_PRIMARY),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let (r, resp) = ui.allocate_exact_size(Vec2::splat(22.0), Sense::click());
                        draw_icon(ui.painter(), r.shrink(3.0), Icon::Close, TEXT_SECONDARY);
                        if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                            self.show_action_log = false;
                        }
                    });
                });
                ui.add_space(8.0);
                ui.separator();
                ui.add_space(8.0);

                egui::ScrollArea::vertical().show(ui, |ui| {
                    if self.recent_logs.is_empty() {
                        ui.label(RichText::new("Aucune action enregistrée.").color(TEXT_MUTED));
                    }
                    for entry in &self.recent_logs {
                        card_frame().inner_margin(Margin::same(10)).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(&entry.action_id).strong().color(TEXT_PRIMARY),
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    pill_badge(
                                        ui,
                                        if entry.success { "OK" } else { "Erreur" },
                                        if entry.success { OK_GREEN } else { DANGER_RED },
                                    );
                                });
                            });
                            ui.label(RichText::new(&entry.timestamp).small().color(TEXT_MUTED));
                            ui.add_space(4.0);
                            subtle_card_frame()
                                .inner_margin(Margin::same(7))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        let cw = (ui.available_width() - 32.0).max(120.0);
                                        ui.allocate_ui_with_layout(
                                            Vec2::new(cw, 0.0),
                                            Layout::top_down(Align::Min),
                                            |ui| {
                                                ui.label(
                                                    RichText::new(&entry.command)
                                                        .small()
                                                        .monospace()
                                                        .color(TEXT_SECONDARY),
                                                );
                                            },
                                        );
                                        ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                                            copy_button(ui, &entry.command);
                                        });
                                    });
                                });
                            ui.add_space(4.0);
                            ui.label(
                                RichText::new(format!(
                                    "{} — {}",
                                    format_optional_bytes(entry.bytes_freed),
                                    entry.message
                                ))
                                .small()
                                .color(if entry.success {
                                    OK_GREEN
                                } else {
                                    DANGER_RED
                                }),
                            );
                        });
                        ui.add_space(6.0);
                    }
                });
            });
    }

    fn draw_top_header(&mut self, ui: &mut egui::Ui) {
        egui::Panel::top("header")
            .frame(
                Frame::new()
                    .fill(BG_CANVAS)
                    .stroke(Stroke::new(1.0, BORDER_SUBTLE))
                    .inner_margin(Margin::symmetric(18, 12)),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Cible").small().strong().color(TEXT_MUTED));
                    let path_resp = subtle_card_frame()
                        .inner_margin(Margin::symmetric(10, 5))
                        .show(ui, |ui| {
                            ui.add(
                                egui::TextEdit::singleline(&mut self.root_input)
                                    .frame(Frame::NONE)
                                    .desired_width(270.0),
                            )
                        })
                        .inner;
                    if path_resp.lost_focus()
                        && ui.input(|i| i.key_pressed(egui::Key::Enter))
                        && self.scan_handle.is_none()
                    {
                        self.start_scan();
                    }

                    if secondary_button(ui, "/").clicked() {
                        self.root_input = "/".to_string();
                        if self.scan_handle.is_none() {
                            self.start_scan();
                        }
                    }
                    if secondary_button(ui, "~").clicked()
                        && let Some(home) = std::env::var_os("HOME")
                    {
                        self.root_input = home.to_string_lossy().into_owned();
                        if self.scan_handle.is_none() {
                            self.start_scan();
                        }
                    }

                    if let Some(handle) = &self.scan_handle {
                        if danger_icon_button(ui, Icon::Stop, "Annuler").clicked() {
                            handle.progress.cancel();
                        }
                        ui.spinner();
                        let files = handle.progress.files_scanned.load(Ordering::Relaxed);
                        let bytes = handle.progress.allocated_bytes.load(Ordering::Relaxed);
                        pill_badge(
                            ui,
                            &format!("{files} fichiers | {}", format_bytes(bytes)),
                            ACCENT,
                        );
                    } else if primary_icon_button(ui, Icon::Scan, "Scanner").clicked() {
                        self.start_scan();
                    }

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if let Some(tree) = &self.tree {
                            let root_alloc = tree
                                .get(NodeId::ROOT)
                                .map(|n| n.allocated_bytes)
                                .unwrap_or(0);
                            pill_badge(
                                ui,
                                &format!(
                                    "{} | {} ms",
                                    format_bytes(root_alloc),
                                    tree.scan_duration_ms
                                ),
                                TEXT_SECONDARY,
                            );
                        }
                    });
                });
            });
    }
}

impl eframe::App for DiskApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.poll_scan(&ctx);
        self.volumes_state.poll();
        if self.active_tab == ActiveTab::Live {
            ctx.request_repaint_after(Duration::from_millis(1500));
        }
        self.draw_cleanup_modal(&ctx);

        // Ordre important : gauche et droite avant haut pour une barre latérale pleine hauteur
        self.draw_sidebar(ui);
        self.draw_action_log_drawer(ui);
        self.draw_top_header(ui);

        egui::CentralPanel::default()
            .frame(
                Frame::central_panel(ui.style())
                    .fill(BG_CANVAS)
                    .inner_margin(Margin::same(18)),
            )
            .show(ui, |ui| {
                if let Some(err) = self.last_error.clone() {
                    Frame::new()
                        .fill(DANGER_RED.gamma_multiply(0.14))
                        .stroke(Stroke::new(1.0, DANGER_RED.gamma_multiply(0.5)))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin::symmetric(12, 8))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                paint_icon(ui, Icon::Warning, 16.0, DANGER_RED);
                                ui.colored_label(DANGER_RED, format!("Erreur : {err}"));
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    let (r, resp) =
                                        ui.allocate_exact_size(Vec2::splat(16.0), Sense::click());
                                    draw_icon(ui.painter(), r, Icon::Close, DANGER_RED);
                                    if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                        self.last_error = None;
                                    }
                                    copy_button(ui, &err);
                                });
                            });
                        });
                    ui.add_space(10.0);
                }

                if let Some((msg, freed)) = self.last_cleanup_notice.clone() {
                    Frame::new()
                        .fill(OK_GREEN.gamma_multiply(0.12))
                        .stroke(Stroke::new(1.0, OK_GREEN.gamma_multiply(0.45)))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin::symmetric(12, 8))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                status_dot(ui, OK_GREEN, 8.0);
                                ui.colored_label(
                                    OK_GREEN,
                                    format!(
                                        "Nettoyage terminé (espace libéré : {}) : {msg}",
                                        format_optional_bytes(freed)
                                    ),
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    let (r, resp) =
                                        ui.allocate_exact_size(Vec2::splat(16.0), Sense::click());
                                    draw_icon(ui.painter(), r, Icon::Close, OK_GREEN);
                                    if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                        self.last_cleanup_notice = None;
                                    }
                                    if self.scan_handle.is_none()
                                        && secondary_button(ui, "Rescanner").clicked()
                                    {
                                        self.last_cleanup_notice = None;
                                        self.start_scan();
                                    }
                                });
                            });
                        });
                    ui.add_space(10.0);
                }

                match self.active_tab {
                    ActiveTab::Sources => {
                        if let Some(req) =
                            draw_sources_view(ui, &self.findings, &mut self.sources_state)
                        {
                            self.open_cleanup_modal(vec![req]);
                        }
                    }
                    ActiveTab::Programs => {
                        draw_programs_view(ui, self.attribution.as_ref(), &mut self.programs_state);
                    }
                    ActiveTab::Tree => {
                        let empty_owners: Vec<String> = Vec::new();
                        let owners = self
                            .attribution
                            .as_ref()
                            .map(|a| a.owner_names.as_slice())
                            .unwrap_or(&empty_owners);
                        let trash_paths =
                            draw_tree_view(ui, self.tree.as_ref(), owners, &mut self.tree_state);
                        if !trash_paths.is_empty() {
                            let requests = trash_paths.into_iter().map(|path| CleanupRequest {
                                action_id: "move_to_trash".into(),
                                path: Some(path),
                                ..Default::default()
                            });
                            self.open_cleanup_modal(requests.collect());
                        }
                    }
                    ActiveTab::Growth => {
                        if let Some((old_id, new_id)) = draw_growth_view(ui, &mut self.growth_state)
                            && let Ok(history) =
                                HistoryStore::open(&self.index_paths.history_db_path)
                            && let Ok(sum) = history.growth_between(old_id, new_id)
                        {
                            self.growth_state.summary = Some(sum);
                        }
                    }
                    ActiveTab::Live => draw_live_view(ui, &mut self.live_state),
                    ActiveTab::Volumes => {
                        if let Some(path) = draw_volumes_view(ui, &mut self.volumes_state) {
                            self.root_input = path.to_string_lossy().into_owned();
                            self.active_tab = ActiveTab::Tree;
                            if let Some(handle) = &self.scan_handle {
                                handle.progress.cancel();
                                self.scan_queued = true;
                            } else {
                                self.start_scan();
                            }
                        }
                    }
                }
            });
    }
}
