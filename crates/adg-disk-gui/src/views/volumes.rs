//! Vue Volumes : disques, montage, chiffrement APFS/FileVault, éjection et santé SMART.
//!
//! Un thread surveille `/Volumes` et `/dev/disk*` et un autre exécute l'opération demandée :
//! l'interface ne fait aucune entrée-sortie bloquante.

use std::ops::ControlFlow;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};

use adg_disk_core::format_bytes;
use adg_disk_volumes::{
    Client, Drive, Health, HealthStatus, StorageState, Usage, Volume, VolumeContent, watch,
};
use egui::{
    Align, Color32, CornerRadius, Frame, Layout, Margin, RichText, Stroke, UiBuilder, Vec2,
};
use zeroize::Zeroizing;

use crate::icons::{Icon, paint_icon};
use crate::theme::{
    ACCENT, BORDER_SUBTLE, DANGER_RED, OK_GREEN, TEXT_MUTED, TEXT_PRIMARY, TEXT_SECONDARY,
    WARN_YELLOW,
};
use crate::widgets::{
    ColSpec, card_frame, empty_state_card, pill_badge, primary_button, secondary_button,
    secondary_icon_button, table_columns_rects, usage_bar,
};

const ROW_HEIGHT: f32 = 46.0;
const INDENT: f32 = 22.0;
/// Seuils à partir desquels l'occupation change de couleur.
const USAGE_WARNING: f32 = 0.85;
const USAGE_CRITICAL: f32 = 0.95;

enum Event {
    State(StorageState),
    /// La surveillance s'est arrêtée : l'état affiché n'est plus tenu à jour.
    WatchEnded(String),
    Done(Result<String, String>),
}

/// Demande faite par l'utilisateur sur une ligne ou un disque.
enum Request {
    Mount(Volume),
    Unmount(Volume),
    AskPassphrase(Volume),
    Unlock(Volume, Zeroizing<String>),
    CancelUnlock,
    Lock(Volume),
    Eject(Drive),
    RefreshHealth(Drive),
    Scan(PathBuf),
}

struct UnlockPrompt {
    volume: Volume,
    passphrase: Zeroizing<String>,
    focus: bool,
}

pub struct VolumesViewState {
    tx: Sender<Event>,
    rx: Receiver<Event>,
    watching: bool,
    storage: Option<StorageState>,
    error: Option<String>,
    /// Opération en cours ; une seule à la fois.
    running: Option<String>,
    outcome: Option<Result<String, String>>,
    unlock: Option<UnlockPrompt>,
}

impl Default for VolumesViewState {
    fn default() -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            tx,
            rx,
            watching: false,
            storage: None,
            error: None,
            running: None,
            outcome: None,
            unlock: None,
        }
    }
}

impl VolumesViewState {
    /// Nombre de disques présents, une fois la vue ouverte.
    pub fn drive_count(&self) -> Option<usize> {
        self.storage.as_ref().map(|storage| storage.drives.len())
    }

    /// Prend en compte les événements reçus. À appeler à chaque image, même hors de l'onglet.
    pub fn poll(&mut self) {
        while let Ok(event) = self.rx.try_recv() {
            match event {
                Event::State(storage) => {
                    self.storage = Some(storage);
                    self.error = None;
                }
                Event::WatchEnded(err) => {
                    self.error = Some(err);
                    self.watching = false;
                }
                Event::Done(outcome) => {
                    self.running = None;
                    self.outcome = Some(outcome);
                }
            }
        }
    }

    fn start_watching(&mut self, ctx: &egui::Context) {
        self.watching = true;
        self.error = None;
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            let mut failure = None;
            let result = Client::connect().and_then(|client| {
                watch(&client, |state| {
                    let received = match state {
                        Ok(state) => tx.send(Event::State(state)).is_ok(),
                        Err(err) => {
                            failure = Some(err);
                            false
                        }
                    };
                    ctx.request_repaint();
                    if received {
                        ControlFlow::Continue(())
                    } else {
                        ControlFlow::Break(())
                    }
                })
            });
            if let Some(err) = result.err().or(failure) {
                let _ = tx.send(Event::WatchEnded(format!("{err:#}")));
                ctx.request_repaint();
            }
        });
    }

    /// Exécute une opération hors du thread d'interface, puis relit l'état.
    fn run(
        &mut self,
        ctx: &egui::Context,
        label: String,
        operation: impl FnOnce(&Client) -> anyhow::Result<String> + Send + 'static,
    ) {
        self.running = Some(label);
        self.outcome = None;
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            let outcome = Client::connect().and_then(|client| {
                let message = operation(&client);
                // Les signaux ne couvrent pas tout, comme l'espace occupé.
                if let Ok(state) = client.state() {
                    let _ = tx.send(Event::State(state));
                }
                message
            });
            let _ = tx.send(Event::Done(outcome.map_err(|err| format!("{err:#}"))));
            ctx.request_repaint();
        });
    }

    /// Applique une demande. Renvoie le dossier à analyser, le cas échéant.
    fn handle(&mut self, ctx: &egui::Context, request: Request) -> Option<PathBuf> {
        match request {
            Request::Scan(path) => return Some(path),
            Request::AskPassphrase(volume) => {
                self.unlock = Some(UnlockPrompt {
                    volume,
                    passphrase: Zeroizing::default(),
                    focus: true,
                });
            }
            Request::CancelUnlock => self.close_prompt(ctx),
            Request::Unlock(volume, passphrase) => {
                self.close_prompt(ctx);
                let label = format!("Déverrouillage de {}", volume.display_name());
                self.run(ctx, label, move |client| {
                    let path = client.unlock(&volume, passphrase)?;
                    Ok(path.map_or("Volume déverrouillé".into(), |path| {
                        format!("Déverrouillé et monté sur {}", path.display())
                    }))
                });
            }
            Request::Mount(volume) => {
                let label = format!("Montage de {}", volume.display_name());
                self.run(ctx, label, move |client| {
                    let path = client.mount(&volume, false)?;
                    Ok(format!(
                        "{} monté sur {}",
                        volume.display_name(),
                        path.display()
                    ))
                });
            }
            Request::Unmount(volume) => {
                let label = format!("Démontage de {}", volume.display_name());
                self.run(ctx, label, move |client| {
                    client.unmount(&volume)?;
                    Ok(format!("{} démonté", volume.display_name()))
                });
            }
            Request::Lock(volume) => {
                let label = format!("Verrouillage de {}", volume.display_name());
                self.run(ctx, label, move |client| {
                    client.lock(&volume)?;
                    Ok(format!("{} verrouillé", volume.display_name()))
                });
            }
            Request::Eject(drive) => {
                self.run(ctx, format!("Éjection de {}", drive.name), move |client| {
                    client.eject(&drive)?;
                    Ok(format!("{} peut être retiré", drive.name))
                });
            }
            Request::RefreshHealth(drive) => {
                let label = format!("Lecture de la santé de {}", drive.name);
                self.run(ctx, label, move |client| {
                    client.refresh_health(&drive)?;
                    Ok(format!("Santé de {} relue", drive.name))
                });
            }
        }
        None
    }

    /// Ferme la saisie et oublie son historique d'annulation, qui contient la phrase secrète.
    fn close_prompt(&mut self, ctx: &egui::Context) {
        self.unlock = None;
        egui::TextEdit::store_state(ctx, passphrase_id(), Default::default());
    }
}

fn passphrase_id() -> egui::Id {
    egui::Id::unique("volume_passphrase")
}

/// Affiche la vue. Renvoie un dossier quand l'utilisateur demande de l'analyser.
pub fn draw_volumes_view(ui: &mut egui::Ui, state: &mut VolumesViewState) -> Option<PathBuf> {
    let ctx = ui.ctx().clone();
    if !state.watching && state.error.is_none() {
        state.start_watching(&ctx);
    }

    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        ui.label(
            RichText::new("Volumes et santé des disques")
                .size(20.0)
                .strong()
                .color(TEXT_PRIMARY),
        );
        ui.label(
            RichText::new("Monter, déverrouiller et retirer un disque, suivi en temps réel")
                .small()
                .color(TEXT_SECONDARY),
        );
    });
    ui.add_space(10.0);
    draw_outcome(ui, state);

    if let Some(err) = state.error.clone() {
        empty_state_card(ui, Icon::Warning, "Disques inaccessibles", &err);
        ui.add_space(8.0);
        if primary_button(ui, "Réessayer").clicked() {
            state.error = None;
        }
        return None;
    }
    let Some(storage) = state.storage.take() else {
        ui.spinner();
        return None;
    };

    let mut request = None;
    if storage.drives.is_empty() && storage.other_volumes.is_empty() {
        empty_state_card(
            ui,
            Icon::Drive,
            "Aucun disque",
            "Aucun disque détecté via diskutil sur ce système.",
        );
    }
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let enabled = state.running.is_none();
            for drive in &storage.drives {
                draw_drive(ui, drive, enabled, &mut state.unlock, &mut request);
                ui.add_space(8.0);
            }
            if !storage.other_volumes.is_empty() {
                card_frame().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(RichText::new("Autres volumes").strong().color(TEXT_PRIMARY));
                    for volume in &storage.other_volumes {
                        draw_volume(ui, volume, 0, enabled, &mut state.unlock, &mut request);
                    }
                });
            }
        });
    state.storage = Some(storage);
    request.and_then(|request| state.handle(&ctx, request))
}

/// Opération en cours ou résultat de la dernière.
fn draw_outcome(ui: &mut egui::Ui, state: &VolumesViewState) {
    let (text, color) = match (&state.running, &state.outcome) {
        (Some(label), _) => (label, ACCENT),
        (None, Some(Ok(message))) => (message, OK_GREEN),
        (None, Some(Err(message))) => (message, DANGER_RED),
        (None, None) => return,
    };
    Frame::new()
        .fill(color.gamma_multiply(0.12))
        .stroke(Stroke::new(1.0, color.gamma_multiply(0.45)))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                if state.running.is_some() {
                    ui.add(egui::Spinner::new().size(14.0));
                }
                ui.colored_label(color, text);
            });
        });
    ui.add_space(10.0);
}

fn draw_drive(
    ui: &mut egui::Ui,
    drive: &Drive,
    enabled: bool,
    unlock: &mut Option<UnlockPrompt>,
    request: &mut Option<Request>,
) {
    card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            paint_icon(ui, Icon::Drive, 20.0, ACCENT);
            ui.label(
                RichText::new(&drive.name)
                    .size(15.0)
                    .strong()
                    .color(TEXT_PRIMARY),
            );
            pill_badge(ui, drive.kind.label_fr(), TEXT_SECONDARY);
            let size = if drive.media_available {
                format_bytes(drive.size)
            } else {
                "vide".into()
            };
            ui.label(RichText::new(size).color(TEXT_SECONDARY));
            if let Some(device) = &drive.device {
                ui.label(
                    RichText::new(device.display().to_string())
                        .monospace()
                        .small()
                        .color(TEXT_MUTED),
                );
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_enabled_ui(enabled, |ui| {
                    if drive.can_eject()
                        && secondary_icon_button(ui, Icon::Eject, "Éjecter").clicked()
                    {
                        *request = Some(Request::Eject(drive.clone()));
                    }
                    if drive.smart
                        && secondary_button(ui, "Relire la santé")
                            .on_hover_text("Lit les données SMART, quitte à réveiller le disque")
                            .clicked()
                    {
                        *request = Some(Request::RefreshHealth(drive.clone()));
                    }
                });
                if let Some(health) = &drive.health {
                    pill_badge(ui, health.status.label_fr(), health_color(health.status));
                }
            });
        });

        if let Some(health) = &drive.health {
            draw_health(ui, health);
        }
        for volume in &drive.volumes {
            draw_volume(ui, volume, 0, enabled, unlock, request);
        }
    });
}

fn draw_health(ui: &mut egui::Ui, health: &Health) {
    let metrics = [
        (
            "Température",
            health.temperature_celsius.map(|t| format!("{t:.0} °C")),
        ),
        ("Usure", health.wear_percent.map(|w| format!("{w} %"))),
        ("Réserve", health.spare_percent.map(|s| format!("{s} %"))),
        ("Écrit", health.bytes_written.map(format_bytes)),
        (
            "En service",
            health.power_on_hours.map(|h| format!("{h} h")),
        ),
        (
            "Arrêts brutaux",
            health.unsafe_shutdowns.map(|n| n.to_string()),
        ),
        (
            "Secteurs défectueux",
            health.bad_sectors.map(|n| n.to_string()),
        ),
    ];
    ui.add_space(4.0);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 5.0;
        for (label, value) in metrics {
            let Some(value) = value else { continue };
            ui.label(RichText::new(label).small().color(TEXT_MUTED));
            ui.label(RichText::new(value).small().strong().color(TEXT_SECONDARY));
            ui.add_space(10.0);
        }
    });
    for warning in &health.warnings {
        ui.horizontal(|ui| {
            let color = health_color(health.status);
            paint_icon(ui, Icon::Warning, 14.0, color);
            ui.label(RichText::new(warning).small().color(color));
        });
    }
}

fn draw_volume(
    ui: &mut egui::Ui,
    volume: &Volume,
    depth: u8,
    enabled: bool,
    unlock: &mut Option<UnlockPrompt>,
    request: &mut Option<Request>,
) {
    const COLUMNS: [ColSpec; 4] = [
        ColSpec::Flex(170.0),
        ColSpec::Fixed(180.0),
        ColSpec::Flex(110.0),
        ColSpec::Fixed(200.0),
    ];
    ui.add_space(6.0);
    let (row, _) = ui.allocate_exact_size(
        Vec2::new(ui.available_width(), ROW_HEIGHT),
        egui::Sense::hover(),
    );
    ui.painter()
        .hline(row.x_range(), row.min.y, Stroke::new(1.0, BORDER_SUBTLE));
    let mut inner = row;
    inner.min.x += INDENT * f32::from(depth);
    let columns = table_columns_rects(inner, &COLUMNS, 12.0);
    let mut cell = |index: usize, layout: Layout, add: &mut dyn FnMut(&mut egui::Ui)| {
        let mut child = ui.new_child(UiBuilder::new().max_rect(columns[index]).layout(layout));
        child.set_clip_rect(columns[index].intersect(ui.clip_rect()));
        add(&mut child);
    };
    let left = Layout::left_to_right(Align::Center);

    cell(0, left, &mut |ui| {
        let (icon, color) = match &volume.content {
            VolumeContent::Encrypted { unlocked: None } => (Icon::Lock, WARN_YELLOW),
            VolumeContent::Encrypted { .. } => (Icon::Lock, OK_GREEN),
            _ => (Icon::Folder, TEXT_SECONDARY),
        };
        paint_icon(ui, icon, 16.0, color);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            ui.add_space(6.0);
            ui.add(
                egui::Label::new(RichText::new(volume_title(volume)).color(TEXT_PRIMARY))
                    .truncate(),
            );
            let mut details = volume.device.display().to_string();
            if let Some(format) = &volume.format {
                details = format!("{details}  {format}");
            }
            ui.add(
                egui::Label::new(
                    RichText::new(details)
                        .monospace()
                        .size(11.0)
                        .color(TEXT_MUTED),
                )
                .truncate(),
            );
        });
    });
    cell(1, left, &mut |ui| match &volume.content {
        VolumeContent::Filesystem {
            usage: Some(usage), ..
        } => draw_usage(ui, *usage),
        _ => {
            ui.label(RichText::new(format_bytes(volume.size)).color(TEXT_SECONDARY));
        }
    });
    cell(2, left, &mut |ui| {
        let text = volume_status(volume);
        ui.add(egui::Label::new(RichText::new(&text).small().color(TEXT_SECONDARY)).truncate())
            .on_hover_text(text);
    });
    cell(3, Layout::right_to_left(Align::Center), &mut |ui| {
        ui.add_enabled_ui(enabled, |ui| draw_actions(ui, volume, request));
    });

    if let Some(prompt) = unlock
        && prompt.volume.device == volume.device
    {
        draw_unlock_prompt(ui, prompt, request);
    }
    if let VolumeContent::Encrypted {
        unlocked: Some(content),
    } = &volume.content
    {
        draw_volume(ui, content, depth + 1, enabled, unlock, request);
    }
}

fn draw_usage(ui: &mut egui::Ui, usage: Usage) {
    let color = match usage.ratio() {
        USAGE_CRITICAL.. => DANGER_RED,
        USAGE_WARNING.. => WARN_YELLOW,
        _ => ACCENT,
    };
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 4.0;
        ui.add_space(9.0);
        ui.label(
            RichText::new(format!(
                "{} sur {}",
                format_bytes(usage.used),
                format_bytes(usage.total)
            ))
            .small()
            .color(TEXT_SECONDARY),
        );
        usage_bar(ui, usage.ratio(), 170.0, 5.0, color);
    });
}

fn draw_actions(ui: &mut egui::Ui, volume: &Volume, request: &mut Option<Request>) {
    match &volume.content {
        VolumeContent::Filesystem { mount_points, .. } => {
            let Some(mount_point) = mount_points.first() else {
                if primary_button(ui, "Monter").clicked() {
                    *request = Some(Request::Mount(volume.clone()));
                }
                return;
            };
            if volume.is_critical() {
                ui.label(RichText::new("Système").small().color(TEXT_MUTED))
                    .on_hover_text("Nécessaire au système : ne peut pas être démonté ici");
            } else if secondary_button(ui, "Démonter").clicked() {
                *request = Some(Request::Unmount(volume.clone()));
            }
            if secondary_button(ui, "Analyser").clicked() {
                *request = Some(Request::Scan(mount_point.clone()));
            }
        }
        VolumeContent::Encrypted { unlocked: None } => {
            if primary_button(ui, "Déverrouiller").clicked() {
                *request = Some(Request::AskPassphrase(volume.clone()));
            }
        }
        VolumeContent::Encrypted {
            unlocked: Some(content),
        } => {
            if !content.with_contents().any(Volume::is_critical)
                && secondary_button(ui, "Verrouiller").clicked()
            {
                *request = Some(Request::Lock(volume.clone()));
            }
        }
        VolumeContent::Swap { .. } | VolumeContent::Other => {}
    }
}

fn draw_unlock_prompt(ui: &mut egui::Ui, prompt: &mut UnlockPrompt, request: &mut Option<Request>) {
    ui.horizontal(|ui| {
        ui.add_space(INDENT);
        ui.label(
            RichText::new("Phrase secrète")
                .small()
                .color(TEXT_SECONDARY),
        );
        let field = ui.add(
            egui::TextEdit::singleline(&mut *prompt.passphrase)
                .id(passphrase_id())
                .password(true)
                .desired_width(240.0),
        );
        if std::mem::take(&mut prompt.focus) {
            field.request_focus();
            field.scroll_to_me(Some(Align::Center));
        }
        let submitted = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        let clicked = primary_button(ui, "Valider").clicked();
        if (submitted || clicked) && !prompt.passphrase.is_empty() {
            let passphrase = std::mem::take(&mut prompt.passphrase);
            *request = Some(Request::Unlock(prompt.volume.clone(), passphrase));
        }
        if secondary_button(ui, "Annuler").clicked()
            || ui.input(|i| i.key_pressed(egui::Key::Escape))
        {
            *request = Some(Request::CancelUnlock);
        }
    });
}

fn volume_title(volume: &Volume) -> String {
    volume.label.clone().unwrap_or_else(|| {
        match &volume.content {
            VolumeContent::Encrypted { .. } => "Volume chiffré",
            VolumeContent::Swap { .. } => "Mémoire d'échange",
            VolumeContent::Filesystem { .. } => "Volume sans nom",
            VolumeContent::Other => "Espace sans système de fichiers",
        }
        .into()
    })
}

fn volume_status(volume: &Volume) -> String {
    match &volume.content {
        VolumeContent::Filesystem { mount_points, .. } if mount_points.is_empty() => {
            "Non monté".into()
        }
        VolumeContent::Filesystem { mount_points, .. } => mount_points
            .iter()
            .map(|path| path.display().to_string())
            .collect::<Vec<_>>()
            .join(", "),
        VolumeContent::Encrypted { unlocked: None } => "Verrouillé".into(),
        VolumeContent::Encrypted { .. } => "Déverrouillé".into(),
        VolumeContent::Swap { active: true } => "Utilisée".into(),
        VolumeContent::Swap { active: false } => "Inactive".into(),
        VolumeContent::Other => String::new(),
    }
}

fn health_color(status: HealthStatus) -> Color32 {
    match status {
        HealthStatus::Good => OK_GREEN,
        HealthStatus::Warning => WARN_YELLOW,
        HealthStatus::Failing => DANGER_RED,
    }
}
