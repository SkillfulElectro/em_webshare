use crate::{
    documents::{self, Documents},
    host_settings::{Appearance, HostSettings, Protocol},
    server::{self, Running},
    share::{Draft, Room},
    signal::{self, Glyph},
    widgets::{self, card, setting_row, switch, MUTED, PRIMARY},
};
use eframe::egui::{self, RichText};
use std::{
    collections::BTreeSet,
    path::PathBuf,
    sync::{mpsc, Arc},
};

type Sharing = (Running, mpsc::Receiver<anyhow::Result<()>>);

const SUPPORT_URL: &str = "https://github.com/SkillfulElectro/em_webshare#support-emwebshare";
const LICENSE_URL: &str = "https://github.com/SkillfulElectro/em_webshare/blob/HEAD/LICENSE";

fn dialog(ctx: &egui::Context, safe: egui::Rect, id: &'static str) -> egui::Modal {
    let id = egui::Id::new(id);
    let area = egui::Modal::default_area(id)
        .anchor(
            egui::Align2::CENTER_CENTER,
            safe.center() - ctx.screen_rect().center(),
        )
        .fade_in(false);
    egui::Modal::new(id).area(area).frame(card())
}

fn update_details(
    ctx: &egui::Context,
    safe: egui::Rect,
    release: &crate::updates::Release,
    opening: bool,
    notice: &mut String,
) -> bool {
    let dialog = dialog(ctx, safe, "update-details").show(ctx, |ui| {
        ui.set_width((safe.width() - 50.).clamp(1., 420.));
        if cfg!(target_os = "android") {
            ui.spacing_mut().interact_size.y = 48.;
        }
        egui::ScrollArea::vertical()
            .max_height((safe.height() - 50.).max(1.))
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.heading("Update available");
                ui.label(format!("Version {}", release.version));
                ui.weak(format!("Installed: {}", crate::updates::VERSION));
                ui.add_space(4.);
                let close = ui
                    .horizontal_wrapped(|ui| {
                        if widgets::primary(ui, "View release", true).clicked() {
                            ctx.open_url(egui::OpenUrl::new_tab(&release.url));
                        }
                        copy_button(ui, "Copy link", &release.url, notice);
                        let close = ui.button("Close");
                        if opening {
                            close.request_focus();
                        }
                        close.clicked()
                    })
                    .inner;
                ui.add(
                    egui::Label::new(RichText::new(&release.url).color(widgets::FOCUS())).wrap(),
                );
                ui.separator();
                ui.label(RichText::new("Release notes").strong());
                ui.label(
                    release
                        .notes
                        .as_deref()
                        .unwrap_or("See GitHub for the full changelog."),
                );
                close
            })
            .inner
    });
    dialog.inner || (!opening && dialog.should_close())
}

fn certificate_actions(ui: &mut egui::Ui, notice: &mut String, pem: &str) {
    ui.scope(|ui| {
        ui.spacing_mut().button_padding = egui::vec2(6., 4.);
        ui.style_mut()
            .text_styles
            .insert(egui::TextStyle::Button, egui::FontId::proportional(13.));
        ui.columns(2, |columns| {
            columns[0].with_layout(
                egui::Layout::top_down_justified(egui::Align::Center),
                |ui| {
                    if ui
                        .add(egui::Button::new("Save certificate…").wrap())
                        .clicked()
                    {
                        *notice = export_certificate(pem);
                    }
                },
            );
            columns[1].with_layout(
                egui::Layout::top_down_justified(egui::Align::Center),
                |ui| {
                    copy_button(ui, "Copy certificate", pem, notice);
                },
            );
        });
    });
    signal::disclosure(ui, "SHA-256 fingerprint", None, 30., 10., false, |ui| {
        if let Ok(fingerprint) = crate::tls::fingerprint(pem) {
            widgets::certificate_fingerprint(ui, fingerprint);
        }
    });
}

#[cfg(test)]
#[test]
fn certificate_controls_fit_narrow_screens() {
    for (width, scale) in [(180., 1.), (224., 1.5), (310., 3.)] {
        let ctx = egui::Context::default();
        widgets::apply_appearance(&ctx, false);
        ctx.set_pixels_per_point(scale);
        let pem = format!(
            "-----BEGIN CERTIFICATE-----\n{}\n-----END CERTIFICATE-----\n",
            "A".repeat(64)
        );
        let mut draft = pem.clone();
        let fingerprint = ["AB"; 32].join(":");
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(width, 220.),
                )),
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    widgets::form_scroll_area().show(ui, |ui| {
                        let right = ui.max_rect().right();
                        let fingerprint = widgets::certificate_fingerprint(ui, fingerprint.clone());
                        assert!(fingerprint.rect.right() <= right + 1.);
                        let editor = widgets::certificate_field(ui, &mut draft);
                        assert!(editor.rect.right() <= right + 1.);
                        certificate_actions(ui, &mut String::new(), &pem);
                        assert!(ui.min_rect().right() <= right + 1.);
                    });
                });
            },
        );
        assert_eq!(draft, pem);
    }
}

pub(crate) fn file_size(bytes: u64) -> String {
    const UNITS: [(&str, u64); 4] = [
        ("GiB", 1024 * 1024 * 1024),
        ("MiB", 1024 * 1024),
        ("KiB", 1024),
        ("B", 1),
    ];
    let (unit, scale) = UNITS
        .into_iter()
        .find(|(_, scale)| bytes >= *scale)
        .unwrap_or(("B", 1));
    if scale == 1 {
        format!("{bytes} {unit}")
    } else {
        format!("{:.1} {unit}", bytes as f64 / scale as f64)
    }
}

fn export_name(short: &str) -> String {
    let tail: String = short.chars().filter(|c| c.is_ascii_hexdigit()).collect();
    format!("EMWebShare-Certificate-{tail}.crt")
}

fn export_certificate(pem: &str) -> String {
    let fingerprint = match crate::tls::fingerprint(pem) {
        Ok(fingerprint) => fingerprint,
        Err(e) => return format!("Cannot export certificate: {e}"),
    };
    let short = fingerprint.rsplit(':').take(3).collect::<Vec<_>>();
    let short = short.into_iter().rev().collect::<Vec<_>>().join(":");
    let name = export_name(&short);
    crate::documents::save_certificate(name.clone(), pem.to_owned());
    format!("{name}: choose where to save it")
}

/// The system's appearance. Android reports it through its own hook because
/// winit does not on that platform; other platforms report it in the input.
fn system_prefers_light(ctx: &egui::Context) -> bool {
    #[cfg(target_os = "android")]
    {
        let _ = ctx;
        !crate::android_host::night_mode()
    }
    #[cfg(not(target_os = "android"))]
    {
        ctx.input(|input| input.raw.system_theme) == Some(egui::Theme::Light)
    }
}

pub struct Dashboard {
    sponsors: crate::sponsor::Sponsors,
    peer: crate::peer_ui::Connections,
    page: usize,
    settings: HostSettings,
    confirm_rotation: bool,
    updates: crate::updates::Updates,
    docs: Arc<Documents>,
    notices: mpsc::Receiver<String>,
    dir: PathBuf,
    runtime: tokio::runtime::Runtime,
    starting: Option<mpsc::Receiver<anyhow::Result<Sharing>>>,
    running: Option<Sharing>,
    port: String,
    password: String,
    message: String,
    settings_dirty: bool,
    storage_pending: Option<mpsc::Receiver<PathBuf>>,
    storage_applied: String,
    tab: usize,
    update_open: bool,
    update_trigger: Option<egui::Id>,
    tab_since: f64,
    tab_seen: usize,
    notice: String,
    toasts: crate::toast::Toasts,
    history: Vec<std::sync::Arc<crate::share::Message>>,
    outgoing: BTreeSet<u64>,
    cursor: u64,
    #[cfg(target_os = "android")]
    touch_input: crate::touch_input::TouchInput,
    #[cfg(target_os = "android")]
    safe_bottom: Option<f32>,
}

impl Dashboard {
    pub fn new(cc: &eframe::CreationContext<'_>, dir: PathBuf) -> anyhow::Result<Self> {
        let (tx, notices) = mpsc::channel();
        let room = Room::new(&dir.join("sessions"))?;
        room.set_private_root(dir.clone());
        let (settings, mut notice) = match HostSettings::load(&dir) {
            Ok(settings) => (settings, String::new()),
            Err(e) => (
                HostSettings::default(),
                format!("Could not read host settings: {e}"),
            ),
        };
        let mut storage_applied = String::new();
        if !settings.storage_folder.is_empty() {
            match room.set_storage(std::path::Path::new(&settings.storage_folder)) {
                Ok(()) => storage_applied = settings.storage_folder.clone(),
                Err(e) => notice = format!("Could not use temporary storage folder: {e:#}"),
            }
        }
        widgets::apply_appearance(
            &cc.egui_ctx,
            settings
                .appearance
                .is_light(system_prefers_light(&cc.egui_ctx)),
        );
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()?;
        let mut room_changes = room.changes();
        let ctx = cc.egui_ctx.clone();
        runtime.spawn(async move {
            while room_changes.changed().await.is_ok() {
                ctx.request_repaint();
            }
        });
        let mut updates = crate::updates::Updates::new(&dir);
        if updates.prefs.automatic {
            updates.check(&cc.egui_ctx, &runtime);
        }
        let sponsors = crate::sponsor::Sponsors::new(&cc.egui_ctx, &runtime);
        #[cfg(target_os = "android")]
        {
            crate::android_host::set_repaint(Some((cc.egui_ctx.clone(), runtime.handle().clone())));
            crate::android_host::set_notice_sender(Some(tx.clone()));
        }
        Ok(Self {
            sponsors,
            peer: crate::peer_ui::Connections::new(&dir, &runtime, cc.egui_ctx.clone()),
            page: 0,
            confirm_rotation: false,
            updates,
            docs: Arc::new(Documents {
                room,
                notices: tx,
                #[cfg(not(target_os = "android"))]
                repaint: cc.egui_ctx.clone(),
            }),
            notices,
            dir,
            runtime,
            starting: None,
            running: None,
            port: settings.port.to_string(),
            password: String::new(),
            message: String::new(),
            settings_dirty: false,
            storage_pending: None,
            storage_applied,
            tab: 0,
            update_open: false,
            update_trigger: None,
            tab_since: f64::NEG_INFINITY,
            tab_seen: 0,
            settings,
            notice,
            toasts: crate::toast::Toasts::default(),
            history: vec![],
            outgoing: BTreeSet::new(),
            cursor: 0,
            #[cfg(target_os = "android")]
            touch_input: Default::default(),
            #[cfg(target_os = "android")]
            safe_bottom: None,
        })
    }

    fn connection(&mut self, ui: &mut egui::Ui, wide: bool) {
        let form_top = ui.cursor().top();
        ui.spacing_mut().item_spacing.y = if wide { 11. } else { 4. };
        let (label, color) = if self.running.is_some() {
            ("Sharing", PRIMARY())
        } else if self.starting.is_some() {
            ("Starting…", widgets::FOCUS())
        } else {
            ("Not sharing", MUTED())
        };
        signal::host_header(ui, label, color, wide);
        if let Some((server, _)) = &self.running {
            ui.label(
                RichText::new(format!(
                    "{} · {}",
                    if self.settings.https { "HTTPS" } else { "HTTP" },
                    server.serving_label()
                ))
                .color(PRIMARY())
                .strong(),
            );
            for url in &server.urls {
                ui.push_id(url, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.add(egui::Label::new(RichText::new(url).monospace()).wrap());
                        copy_button(ui, "Copy address", url, &mut self.notice);
                    })
                });
            }
            if server.urls.iter().all(|url| url.contains("://127.0.0.1:")) {
                ui.weak(
                    "No LAN address found. Connect to Wi-Fi or Ethernet, then restart sharing.",
                );
            }
            if self.settings.https {
                signal::disclosure(
                    ui,
                    "Host certificate",
                    Some(Glyph::Shield),
                    30.,
                    10.,
                    false,
                    |ui| certificate_actions(ui, &mut self.notice, &server.public_ca),
                );
            }
            if ui
                .button(RichText::new("Stop sharing").color(widgets::DANGER()))
                .clicked()
            {
                server.shutdown();
            }
            return;
        }
        if self.starting.is_some() {
            widgets::spinner(ui, 22.);
            return;
        }
        let side_by_side = ui.available_width() >= 235.;
        let port_width = if side_by_side {
            82.
        } else {
            ui.available_width()
        };
        let height = ui.spacing().interact_size.y;
        ui.spacing_mut().interact_size.y = if wide { 41. } else { 38. };
        let mut port_and_password = |ui: &mut egui::Ui| {
            ui.vertical(|ui| {
                // TextEdit's desired width excludes its margin. Bound the
                // column so the complete field is 82 points in the split row.
                ui.set_width(port_width);
                ui.spacing_mut().item_spacing.y = 6.;
                let label = ui.label(
                    RichText::new("Port")
                        .size(if wide { 12.5 } else { 12. })
                        .color(MUTED()),
                );
                if widgets::text_field(
                    ui,
                    "host-port",
                    egui::TextEdit::singleline(&mut self.port).desired_width(port_width),
                    false,
                )
                .labelled_by(label.id)
                .changed()
                {
                    if let Ok(port) = self.port.parse() {
                        self.settings_dirty |= self.settings.port != port;
                        self.settings.port = port;
                    }
                }
            });
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 6.;
                let label = ui.label(
                    RichText::new("Password · optional")
                        .size(if wide { 12.5 } else { 12. })
                        .color(MUTED()),
                );
                widgets::text_field(
                    ui,
                    "host-password",
                    egui::TextEdit::singleline(&mut self.password)
                        .password(true)
                        .hint_text(RichText::new("Set room password").size(12.5).color(MUTED()))
                        .desired_width(ui.available_width()),
                    true,
                )
                .labelled_by(label.id);
            });
        };
        if side_by_side {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = if wide { 15. } else { 12. };
                port_and_password(ui);
            });
        } else {
            port_and_password(ui);
        }
        ui.spacing_mut().interact_size.y = height;
        if wide || ui.available_width() < 278. {
            if wide {
                ui.add_space(5.);
            }
            self.host_https(ui, false);
            signal::rule(ui);
            signal::row(ui, 22., |ui| {
                ui.label(RichText::new("HTTP version").size(13.));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    self.host_protocol(ui, false);
                });
            });
        } else {
            ui.horizontal(|ui| {
                ui.spacing_mut().interact_size.y = 28.;
                self.host_https(ui, true);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    self.host_protocol(ui, true);
                });
            });
        }
        self.settings_dirty |= switch(
            ui,
            &mut self.settings.advertise,
            "Advertise room on LAN",
        )
        .on_hover_text("Send UDP discovery beacons while sharing. When off, people can still join by address.")
        .changed();
        signal::disclosure(
            ui,
            "Temporary storage",
            Some(Glyph::Folder),
            30.,
            10.,
            false,
            |ui| {
                let title = if self.storage_applied.is_empty() {
                    "Default".to_owned()
                } else {
                    std::path::Path::new(&self.storage_applied)
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_else(|| self.storage_applied.clone())
                };
                let path = self.docs.room.storage_path();
                let path = path.to_string_lossy();
                egui::Frame::new()
                    .fill(widgets::RAISED())
                    .inner_margin(egui::Margin::symmetric(12, 10))
                    .corner_radius(10)
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.add(egui::Label::new(RichText::new(&title).strong()).truncate())
                            .on_hover_text(&title);
                        ui.add(
                            egui::Label::new(
                                RichText::new(path.as_ref()).small().color(widgets::MUTED()),
                            )
                            .wrap(),
                        )
                        .on_hover_text(path.as_ref());
                    });
                ui.add_space(4.);
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .add_enabled(self.storage_pending.is_none(), egui::Button::new("Choose…"))
                        .clicked()
                    {
                        let (tx, rx) = mpsc::channel();
                        self.storage_pending = Some(rx);
                        #[cfg(target_os = "android")]
                        if let Err(error) = crate::android_host::pick_storage(tx) {
                            self.storage_pending = None;
                            self.notice = format!("Could not choose temporary storage: {error:#}");
                        }
                        #[cfg(not(target_os = "android"))]
                        {
                            let ctx = ui.ctx().clone();
                            documents::spawn_dialog(move || {
                                if let Some(path) = rfd::FileDialog::new().pick_folder() {
                                    let _ = tx.send(path);
                                }
                                ctx.request_repaint();
                            });
                        }
                    }
                    if ui
                        .add_enabled(self.storage_pending.is_none(), egui::Button::new("Reset"))
                        .clicked()
                    {
                        self.settings.storage_folder.clear();
                        self.apply_storage();
                    }
                });
            },
        );
        if self.settings.https {
            if wide {
                signal::rule(ui);
            }
            let label = if wide {
                "Host certificate"
            } else {
                "Certificate settings"
            };
            signal::disclosure(
                ui,
                label,
                (!wide).then_some(Glyph::Shield),
                26.,
                10.,
                false,
                |ui| self.manage_certificate(ui),
            );
        }
        if wide {
            let gap = form_top + 366. - ui.cursor().top();
            if gap > 0. {
                ui.add_space(gap);
            }
        }
        self.start_button(ui);
    }

    fn host_https(&mut self, ui: &mut egui::Ui, compact: bool) {
        if widgets::host_https(ui, &mut self.settings.https, compact).changed() {
            self.settings_dirty = true;
            // HTTP/2 and HTTP/3 need TLS, so turning HTTPS off must not leave a
            // version selected that a browser cannot use on a plain room.
            let fallback = self.settings.protocol.sanitized(self.settings.https);
            if fallback != self.settings.protocol {
                self.settings.protocol = fallback;
                self.notice =
                    "HTTP/2 and HTTP/3 need HTTPS, so the room now uses HTTP/1.1 over TCP".into();
            }
        }
    }

    fn host_protocol(&mut self, ui: &mut egui::Ui, compact: bool) {
        let selected = Protocol::LABELS[Protocol::ALL
            .iter()
            .position(|protocol| *protocol == self.settings.protocol)
            .unwrap_or(0)];
        ui.scope(|ui| {
            ui.spacing_mut().interact_size.y = if compact { 28. } else { 22. };
            ui.spacing_mut().button_padding = egui::vec2(2., 2.);
            ui.spacing_mut().icon_width = 14.;
            ui.spacing_mut().icon_spacing = if compact { 4. } else { 19. };
            let visuals = ui.visuals_mut();
            visuals.widgets.inactive.weak_bg_fill = egui::Color32::TRANSPARENT;
            visuals.widgets.inactive.bg_stroke = egui::Stroke::NONE;
            let label = if compact {
                format!("HTTP version: {selected}")
            } else {
                selected.into()
            };
            egui::ComboBox::from_id_salt("http-version")
                .selected_text(
                    RichText::new(label)
                        .size(if compact { 11. } else { 13. })
                        .color(MUTED()),
                )
                .width(if compact { 145. } else { 0. })
                .icon(|ui, rect, _, open, position| {
                    let center = rect.center();
                    let direction = if open && matches!(position, egui::AboveOrBelow::Above) {
                        -1.
                    } else {
                        1.
                    };
                    ui.painter().add(egui::Shape::line(
                        vec![
                            center + egui::vec2(-4., -2. * direction),
                            center + egui::vec2(0., 2. * direction),
                            center + egui::vec2(4., -2. * direction),
                        ],
                        (1.7, MUTED()),
                    ));
                })
                .show_ui(ui, |ui| {
                    for (protocol, label) in Protocol::ALL.into_iter().zip(Protocol::LABELS) {
                        let available = protocol.available(self.settings.https);
                        let response = ui
                            .add_enabled_ui(available, |ui| {
                                ui.selectable_value(&mut self.settings.protocol, protocol, label)
                            })
                            .inner;
                        self.settings_dirty |= response.changed();
                        if !available {
                            response.on_disabled_hover_text("This version requires HTTPS");
                        } else if protocol == Protocol::Http3 {
                            response.on_hover_text("Require HTTP/3 over UDP, with TCP fallback");
                        } else if protocol == Protocol::Auto {
                            response.on_hover_text("Use every transport supported by this room");
                        }
                    }
                });
        });
    }

    fn start_button(&mut self, ui: &mut egui::Ui) {
        if signal::action(
            ui,
            "Start sharing",
            Glyph::Arrow,
            ui.available_width(),
            45.,
            signal::ActionStyle::Primary,
            true,
        )
        .clicked()
        {
            if !self.apply_storage() {
                return;
            }
            let Ok(port) = self.port.parse() else {
                self.notice = "Enter a port from 0 to 65535".into();
                return;
            };
            let (tx, rx) = mpsc::channel();
            self.starting = Some(rx);
            self.confirm_rotation = false;
            let job = server::start(
                self.docs.room.clone(),
                self.dir.clone(),
                port,
                self.settings.https,
                self.password.clone(),
                self.settings.protocol,
                self.settings.advertise,
            );
            let ctx = ui.ctx().clone();
            ctx.request_repaint();
            self.runtime.spawn(async move {
                match job.await {
                    Ok((server, task)) => {
                        let (finished, receiver) = mpsc::channel();
                        if tx.send(Ok((server, receiver))).is_err() {
                            task.abort();
                            return;
                        }
                        ctx.request_repaint();
                        let result = match task.await {
                            Ok(result) => result.map_err(Into::into),
                            Err(error) => Err(error.into()),
                        };
                        let _ = finished.send(result);
                    }
                    Err(error) => {
                        let _ = tx.send(Err(error));
                    }
                }
                ctx.request_repaint();
            });
        }
    }

    fn apply_storage(&mut self) -> bool {
        if self.storage_applied == self.settings.storage_folder {
            return true;
        }
        let parent = if self.settings.storage_folder.is_empty() {
            self.dir.join("sessions")
        } else {
            PathBuf::from(&self.settings.storage_folder)
        };
        let result = if self.settings.storage_folder.is_empty() {
            self.docs.room.reset_storage(&parent)
        } else {
            self.docs.room.set_storage(&parent)
        };
        match result {
            Ok(()) => {
                self.storage_applied = self.settings.storage_folder.clone();
                self.settings_dirty = true;
                true
            }
            Err(e) => {
                self.settings.storage_folder = self.storage_applied.clone();
                self.notice = format!("Could not use temporary storage folder: {e:#}");
                false
            }
        }
    }

    fn manage_certificate(&mut self, ui: &mut egui::Ui) {
        let (authorities, active) = match crate::tls::list_cas(&self.dir) {
            Ok(list) => list,
            Err(e) => {
                ui.label(format!("Cannot read host certificates: {e}"));
                return;
            }
        };
        if !authorities.is_empty() {
            let mut select = None;
            let mut remove = None;
            for (index, ca) in authorities.iter().enumerate() {
                let fingerprint = ca.fingerprint().unwrap_or_else(|_| "unreadable".into());
                let short = fingerprint.rsplit(':').take(3).collect::<Vec<_>>();
                let short = short.into_iter().rev().collect::<Vec<_>>().join(":");
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .selectable_label(index == active, format!("Certificate {}", index + 1))
                        .clicked()
                    {
                        select = Some(index);
                    }
                    ui.monospace(format!("…{short}"));
                });
                ui.push_id(&fingerprint, |ui| {
                    certificate_actions(ui, &mut self.notice, &ca.certificate);
                });
                if authorities.len() > 1
                    && widgets::glyph_button(ui, Glyph::Trash, "Remove certificate", true, true)
                        .clicked()
                {
                    remove = Some(index);
                }
                ui.separator();
            }
            if let Some(index) = select {
                self.notice = match crate::tls::select_ca(&self.dir, index) {
                    Ok(()) => "Certificate selected".into(),
                    Err(e) => format!("Could not select certificate: {e}"),
                };
            }
            if let Some(index) = remove {
                self.notice = match crate::tls::remove_ca(&self.dir, index) {
                    Ok(()) => "Certificate removed".into(),
                    Err(e) => format!("Could not remove certificate: {e}"),
                };
            }
        }
        let generate = if self.confirm_rotation {
            ui.label("Create a new certificate?");
            ui.horizontal_wrapped(|ui| {
                if ui.button("Keep current").clicked() {
                    self.confirm_rotation = false;
                }
                ui.button(RichText::new("Create certificate").color(widgets::DANGER()))
                    .clicked()
            })
            .inner
        } else {
            let label = if authorities.is_empty() {
                "Create certificate"
            } else {
                "Add a new certificate…"
            };
            // The first click asks for confirmation; the buttons above act.
            let asked = ui.button(label).clicked();
            self.confirm_rotation |= asked;
            false
        };
        if generate {
            self.confirm_rotation = false;
            match crate::tls::generate_ca(&self.dir, true) {
                Ok(pem) => {
                    self.notice = match crate::tls::fingerprint(&pem) {
                        Ok(_) => "Certificate ready and selected".into(),
                        Err(e) => format!("The new certificate is unreadable: {e}"),
                    }
                }
                Err(e) => self.notice = format!("Could not create certificate: {e}"),
            }
        }
    }

    fn files(&mut self, ui: &mut egui::Ui, wide: bool) {
        let files = self.docs.room.snapshot();
        if wide {
            // The heading-to-action gap is slightly tighter than the rest of
            // the card's vertical rhythm.
            ui.spacing_mut().item_spacing.y = 9.;
        }
        let uploads = self.docs.room.uploads();
        if !uploads.is_empty() {
            signal::section(
                ui,
                "Incoming transfers",
                if wide { 18. } else { 16. },
                |ui| {
                    ui.label(
                        RichText::new(format!("{} ACTIVE", uploads.len()))
                            .size(11.)
                            .color(MUTED()),
                    );
                },
            );
            for upload in &uploads {
                if widgets::transfer_row(
                    ui,
                    "Incoming",
                    &upload.filename,
                    upload.loaded,
                    upload.total,
                    upload.speed,
                    "Cancel incoming transfer",
                ) {
                    self.docs.room.cancel_upload(&upload.id);
                }
            }
            ui.add_space(6.);
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(100));
        }
        signal::section(ui, "Shared files", if wide { 24. } else { 22. }, |ui| {
            let count = files.len();
            let noun = if count == 1 { "ITEM" } else { "ITEMS" };
            ui.label(
                RichText::new(format!("{count} {noun}"))
                    .size(11.)
                    .color(MUTED()),
            );
        });
        if wide {
            ui.spacing_mut().item_spacing.y = 12.;
        }
        ui.horizontal(|ui| {
            let height = if wide { 38. } else { 44. };
            ui.spacing_mut().item_spacing.x = if wide { 10. } else { 12. };
            let half = (ui.available_width() - ui.spacing().item_spacing.x) / 2.;
            if signal::action(
                ui,
                "Add files",
                Glyph::Plus,
                if wide { 113. } else { half },
                height,
                signal::ActionStyle::Secondary,
                true,
            )
            .clicked()
            {
                documents::pick(self.docs.clone(), documents::Selection::Files);
            }
            if signal::action(
                ui,
                "Add folder",
                Glyph::Folder,
                if wide { 124. } else { half },
                height,
                signal::ActionStyle::Secondary,
                true,
            )
            .on_hover_text("Share files in this folder and its subfolders")
            .clicked()
            {
                documents::pick(self.docs.clone(), documents::Selection::Folder);
            }
        });
        if wide {
            ui.add_space(8.);
            signal::rule(ui);
        }
        if files.is_empty() {
            signal::empty_files(ui, wide);
            return;
        }
        const PAGE_SIZE: usize = 32;
        let pages = files.len().div_ceil(PAGE_SIZE);
        self.page = self.page.min(pages - 1);
        ui.horizontal_wrapped(|ui| {
            self.settings_dirty |= switch(ui, &mut self.settings.compact, "Compact view").changed();
            if pages > 1 {
                widgets::pager(ui, &mut self.page, pages);
            }
        });
        for f in files.iter().skip(self.page * PAGE_SIZE).take(PAGE_SIZE) {
            let frame = if self.settings.compact {
                egui::Frame::NONE.inner_margin(egui::Margin::symmetric(0, 4))
            } else {
                egui::Frame::new()
                    .fill(widgets::RAISED())
                    .stroke(egui::Stroke::new(1.0_f32, widgets::LINE()))
                    .inner_margin(10)
                    .corner_radius(10)
            };
            let (save, remove) = frame
                .show(ui, |ui| {
                    let width = ui.available_width();
                    let info = |ui: &mut egui::Ui, width: f32| {
                        ui.allocate_ui_with_layout(
                            egui::vec2(width, 0.),
                            egui::Layout::left_to_right(egui::Align::Center),
                            |ui| {
                                if !self.settings.compact {
                                    widgets::file_badge(ui, &f.name);
                                }
                                ui.vertical(|ui| {
                                    ui.set_max_width(ui.available_width());
                                    if crate::native_text::needs_shaping(&f.name) {
                                        crate::native_text::label(
                                            ui,
                                            &f.name,
                                            signal::emphasis(13.),
                                            widgets::INK(),
                                        );
                                    } else {
                                        ui.add(
                                            egui::Label::new(RichText::new(&f.name).strong())
                                                .wrap(),
                                        );
                                    }
                                    ui.colored_label(widgets::MUTED(), file_size(f.size));
                                });
                            },
                        );
                    };
                    let actions = |ui: &mut egui::Ui| {
                        let save = ui.button("Save as…").clicked();
                        let remove = widgets::glyph_button(
                            ui,
                            Glyph::Trash,
                            "Remove shared file",
                            true,
                            true,
                        )
                        .clicked();
                        (save, remove)
                    };
                    if width >= 360. {
                        ui.horizontal(|ui| {
                            info(ui, width - 200.);
                            actions(ui)
                        })
                        .inner
                    } else {
                        info(ui, width);
                        ui.horizontal_wrapped(actions).inner
                    }
                })
                .inner;
            if save {
                if let Some(source) = self.docs.room.file(&f.name) {
                    documents::pick(
                        self.docs.clone(),
                        documents::Selection::Save(f.name.clone(), source),
                    );
                }
            }
            if remove {
                self.docs.room.remove(&f.name);
            }
        }
    }

    fn about_identity(ui: &mut egui::Ui, wide: bool) {
        card()
            .inner_margin(if wide {
                egui::Margin::same(23)
            } else {
                egui::Margin {
                    top: 17,
                    bottom: 16,
                    ..egui::Margin::same(15)
                }
            })
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.set_min_height(if wide { 118. } else { 107. });
                signal::row(ui, 54., |ui| {
                    ui.spacing_mut().item_spacing.x = if wide { 16. } else { 15. };
                    signal::project_logo(ui, 54.);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 4.;
                        signal::heading(ui, "EMWebShare", if wide { 27. } else { 24. });
                        ui.label(
                            RichText::new("Local file sharing and chat")
                                .size(if wide { 13. } else { 12. })
                                .color(MUTED()),
                        );
                    });
                });
                ui.add_space(if wide { 11. } else { 8. });
                signal::rule(ui);
                if wide {
                    ui.add_space(5.);
                }
                signal::row(ui, 20., |ui| {
                    ui.label(RichText::new("Installed version").size(13.).color(MUTED()));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(
                            RichText::new(crate::updates::VERSION).font(signal::emphasis(13.)),
                        );
                    });
                });
            });
    }

    fn project_links(ui: &mut egui::Ui, wide: bool) {
        let source = crate::source_url();
        if !wide {
            let spacing = ui.spacing().item_spacing.y;
            ui.spacing_mut().item_spacing.y = 10.;
            signal::heading(ui, "Project links", 22.);
            ui.spacing_mut().item_spacing.y = spacing;
        }
        card()
            .inner_margin(if wide {
                egui::Margin {
                    top: 21,
                    bottom: 11,
                    ..egui::Margin::same(23)
                }
            } else {
                egui::Margin::symmetric(13, 5)
            })
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 0.;
                if wide {
                    signal::heading(ui, "Project links", 23.);
                    ui.add_space(13.);
                    signal::rule(ui);
                    ui.add_space(4.);
                }
                for (index, (icon, label, url)) in [
                    (Glyph::Globe, "Project website", crate::PROJECT_URL),
                    (Glyph::File, "Source code", source.as_str()),
                    (Glyph::Heart, "Support the project", SUPPORT_URL),
                    (Glyph::File, "License", LICENSE_URL),
                ]
                .into_iter()
                .enumerate()
                {
                    if index != 0 {
                        signal::rule(ui);
                    }
                    if signal::link_row(ui, icon, label, if wide { 51. } else { 43. }).clicked() {
                        ui.ctx().open_url(egui::OpenUrl::new_tab(url));
                    }
                }
            });
    }

    fn update_controls(&mut self, ui: &mut egui::Ui, wide: bool) {
        let spacing = ui.spacing().item_spacing.y;
        if !wide {
            ui.spacing_mut().item_spacing.y = 8.;
        }
        signal::heading(ui, "Updates", if wide { 23. } else { 22. });
        ui.spacing_mut().item_spacing.y = spacing;
        let check = card()
            .inner_margin(egui::Margin {
                bottom: if wide { 19 } else { 16 },
                ..egui::Margin::same(if wide { 23 } else { 15 })
            })
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                signal::row(ui, 46., |ui| {
                    if self.updates.checking() {
                        widgets::spinner(ui, 22.);
                    } else {
                        signal::glyph(ui, Glyph::Shield, 23., PRIMARY());
                    }
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 5.;
                        let status = self.updates.status.as_str();
                        let title = if status.is_empty() {
                            "Check for a newer version"
                        } else {
                            status
                        };
                        let status_label = ui.add(
                            egui::Label::new(RichText::new(title).font(signal::emphasis(15.)))
                                .wrap(),
                        );
                        if let Some(details) = &self.updates.error_details {
                            status_label.on_hover_text(details);
                        }
                        if status == "You’re up to date" {
                            ui.label(
                                RichText::new("No newer version available")
                                    .size(12.)
                                    .color(MUTED()),
                            );
                        }
                    });
                });
                if wide {
                    ui.add_space(3.);
                }
                signal::rule(ui);
                if wide {
                    ui.add_space(8.);
                }
                signal::action(
                    ui,
                    "Check for updates",
                    Glyph::Arrow,
                    ui.available_width(),
                    48.,
                    signal::ActionStyle::Primary,
                    !self.updates.checking() && option_env!("EMWS_REPOSITORY").is_some(),
                )
                .clicked()
            })
            .inner;
        if self.updates.available.is_some() {
            let details = ui.button("Update details…");
            if details.clicked() {
                self.updates.take_prompt();
                self.update_open = true;
                self.update_trigger = Some(details.id);
            }
        }
        if check {
            self.updates.check(ui.ctx(), &self.runtime);
        }
    }

    fn appearance_choice(&mut self, ui: &mut egui::Ui) {
        signal::heading(ui, "Appearance", 18.);
        ui.add_space(2.);
        let mut changed = false;
        let (track, _) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), 48.), egui::Sense::hover());
        ui.painter().rect(
            track,
            24,
            widgets::RAISED(),
            egui::Stroke::new(1.0_f32, widgets::LINE()),
            egui::StrokeKind::Inside,
        );
        let inner = track.shrink(4.);
        let cell_width = inner.width() / Appearance::ALL.len() as f32;
        for (index, choice) in Appearance::ALL.into_iter().enumerate() {
            let cell = egui::Rect::from_min_size(
                egui::pos2(inner.left() + cell_width * index as f32, inner.top()),
                egui::vec2(cell_width, inner.height()),
            );
            let selected = self.settings.appearance == choice;
            let response = ui.interact(
                cell,
                ui.id().with(("appearance", index)),
                egui::Sense::click(),
            );
            if selected {
                ui.painter().rect_filled(cell, 20, widgets::PRIMARY());
            } else if response.hovered() {
                ui.painter().rect_filled(cell, 20, widgets::HOVER());
            }
            ui.painter().text(
                cell.center(),
                egui::Align2::CENTER_CENTER,
                choice.label(),
                egui::FontId::proportional(14.),
                if selected {
                    widgets::ON_PRIMARY()
                } else {
                    widgets::INK()
                },
            );
            response.widget_info(|| {
                egui::WidgetInfo::selected(
                    egui::WidgetType::SelectableLabel,
                    true,
                    selected,
                    choice.label(),
                )
            });
            if response.clicked() && !selected {
                self.settings.appearance = choice;
                changed = true;
            }
        }
        self.settings_dirty |= changed;
    }

    fn update_preferences(&mut self, ui: &mut egui::Ui) {
        let (auto, channel) =
            signal::disclosure(ui, "Update preferences", None, 24., 10., false, |ui| {
                let auto = setting_row(
                    ui,
                    &mut self.updates.prefs.automatic,
                    "Check automatically on startup",
                )
                .changed();
                let channel = setting_row(
                    ui,
                    &mut self.updates.prefs.previews,
                    "Include prerelease versions",
                )
                .changed();
                (auto, channel)
            })
            .unwrap_or_default();
        if auto || channel {
            if let Err(e) = self.updates.save() {
                self.notice = e.to_string();
            }
        }
        if channel {
            self.updates.check(ui.ctx(), &self.runtime);
        }
    }

    fn chat(&mut self, ui: &mut egui::Ui, wide: bool) {
        let (cursor, new) = self.docs.room.history(self.cursor);
        self.cursor = cursor;
        if !new.is_empty() {
            self.history.extend(new);
            let expired = self.history.len().saturating_sub(500);
            if expired != 0 {
                self.history.drain(..expired);
                let first = self.history[0].id;
                self.outgoing.retain(|id| *id >= first);
            }
        }
        if wide {
            signal::row(ui, 54., |ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let width = ui.available_width().min(256.);
                    ui.allocate_ui_with_layout(
                        egui::vec2(width, 54.),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            ui.set_width(width);
                            self.settings_dirty |=
                                widgets::display_name(ui, &mut self.settings.username);
                        },
                    );
                });
            });
            ui.add_space(8.);
        } else {
            ui.spacing_mut().item_spacing.y = 8.;
            self.settings_dirty |= widgets::display_name(ui, &mut self.settings.username);
        }
        let history = |ui: &mut egui::Ui| {
            let height = ui.available_height().max(0.);
            widgets::conversation(ui, &self.history, &self.outgoing, height, height >= 280.)
        };
        if wide {
            card()
                .fill(signal::SUBTLE())
                .inner_margin(egui::Margin::symmetric(23, 9))
                .show(ui, |ui| {
                    ui.set_min_size(ui.available_size());
                    ui.add_space(2.);
                    history(ui)
                });
        } else {
            history(ui);
        }
    }

    fn composer(&mut self, ui: &mut egui::Ui, height: f32) {
        if widgets::composer(ui, &mut self.message, true, height) {
            match self.docs.room.post_local(Draft {
                username: self.settings.username.clone(),
                message: self.message.clone(),
            }) {
                Ok(id) => {
                    self.outgoing.insert(id);
                    self.message.clear();
                    ui.ctx().request_repaint();
                }
                Err(e) => self.notice = e.to_string(),
            }
        }
    }

    fn files_workspace(&mut self, ui: &mut egui::Ui) {
        if ui.available_width() >= signal::WIDE {
            signal::split(ui, 724. / 1184., |column, ui| {
                if column == 0 {
                    card().inner_margin(19).show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.set_min_height(420.);
                        self.files(ui, true);
                    });
                    ui.add_space(5.);
                    self.sponsors.show(ui, &self.runtime);
                } else {
                    card().inner_margin(18).show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.set_min_height(422.);
                        self.connection(ui, true);
                    });
                }
            });
        } else {
            // Keep the room address and hosting controls above a potentially long list.
            card()
                .inner_margin(egui::Margin {
                    bottom: 6,
                    ..egui::Margin::same(15)
                })
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    self.connection(ui, false);
                });
            ui.add_space(11.);
            self.files(ui, false);
            ui.add_space(8.);
            self.sponsors.show(ui, &self.runtime);
        }
    }

    fn about_workspace(&mut self, ui: &mut egui::Ui) {
        if ui.available_width() >= signal::WIDE {
            signal::split(ui, 564. / 1184., |column, ui| {
                if column == 0 {
                    Self::about_identity(ui, true);
                    ui.add_space(20.);
                    self.update_controls(ui, true);
                    ui.add_space(12.);
                    self.appearance_choice(ui);
                    ui.add_space(8.);
                    self.update_preferences(ui);
                } else {
                    Self::project_links(ui, true);
                }
            });
        } else {
            Self::about_identity(ui, false);
            ui.add_space(14.);
            self.update_controls(ui, false);
            ui.add_space(10.);
            Self::project_links(ui, false);
            ui.add_space(8.);
            self.appearance_choice(ui);
            ui.add_space(8.);
            self.update_preferences(ui);
        }
    }

    fn page(&mut self, ui: &mut egui::Ui, tab: usize, narrow: bool) {
        // Fade paint only; widgets and artwork start in place.
        let now = ui.input(|input| input.time);
        if tab != self.tab_seen {
            self.tab_seen = tab;
            self.tab_since = now;
        }
        if crate::motion::enabled() {
            let eased = crate::motion::ease(now - self.tab_since);
            if eased < 1. {
                ui.multiply_opacity(0.86 + 0.14 * eased);
                ui.ctx().request_repaint_after(crate::motion::FRAME);
            }
        }
        ui.spacing_mut().item_spacing = egui::vec2(12., 12.);
        if narrow {
            ui.spacing_mut().interact_size.y = 48.;
            ui.spacing_mut().button_padding = egui::vec2(10., 6.);
        }
        if tab == 1 {
            self.chat(ui, !narrow);
            return;
        }
        widgets::form_scroll_area()
            .id_salt(("page", tab))
            .show(ui, |ui| match tab {
                0 => self.files_workspace(ui),
                2 => self.peer.show(ui, &self.runtime, &self.docs.room),
                3 => self.about_workspace(ui),
                _ => (),
            });
    }
}

impl eframe::App for Dashboard {
    fn clear_color(&self, _: &egui::Visuals) -> [f32; 4] {
        widgets::CANVAS().to_normalized_gamma_f32()
    }

    #[cfg(target_os = "android")]
    fn raw_input_hook(&mut self, _: &egui::Context, input: &mut egui::RawInput) {
        self.touch_input.prepare(&mut input.events);
    }

    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        #[cfg(target_os = "android")]
        {
            let duration = if crate::motion::enabled() {
                crate::motion::SECONDS as f32
            } else {
                0.
            };
            if ctx.style().animation_time != duration {
                ctx.style_mut(|style| style.animation_time = duration);
            }
        }
        #[cfg(target_os = "android")]
        if self.touch_input.needs_cleanup() {
            ctx.request_repaint();
        }
        #[cfg(target_os = "android")]
        let _ = widgets::take_keyboard_field(ctx);
        widgets::adapt_density(ctx);
        widgets::apply_appearance(
            ctx,
            self.settings.appearance.is_light(system_prefers_light(ctx)),
        );
        self.updates.poll();
        if let Some(rx) = &self.storage_pending {
            match rx.try_recv() {
                Ok(path) => {
                    self.settings.storage_folder = path.to_string_lossy().into_owned();
                    self.storage_pending = None;
                    self.apply_storage();
                }
                Err(mpsc::TryRecvError::Disconnected) => self.storage_pending = None,
                Err(mpsc::TryRecvError::Empty) => (),
            }
        }
        self.peer.poll();
        let startup = self.starting.as_ref().and_then(|rx| match rx.try_recv() {
            Ok(result) => Some(result),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => Some(Err(anyhow::anyhow!(
                "Sharing stopped before startup completed"
            ))),
        });
        if let Some(result) = startup {
            self.starting = None;
            match result {
                Ok(s) => {
                    self.running = Some(s);
                    self.history.clear();
                    self.outgoing.clear();
                    self.cursor = 0;
                    self.page = 0;
                    self.notice.clear();
                }
                Err(e) => self.notice = e.to_string(),
            }
        }
        let stopped = self
            .running
            .as_ref()
            .and_then(|(_, finished)| match finished.try_recv() {
                Ok(result) => Some(result),
                Err(mpsc::TryRecvError::Empty) => None,
                Err(error) => Some(Err(error.into())),
            });
        if let Some(result) = stopped {
            self.running = None;
            self.notice = match result {
                Ok(()) => "Sharing stopped".into(),
                Err(e) => format!("Sharing stopped: {e}"),
            };
        }
        let safe = safe_rect(ctx);
        #[cfg(target_os = "android")]
        {
            widgets::set_keyboard_viewport_shrinking(
                ctx,
                self.safe_bottom
                    .replace(safe.bottom())
                    .is_some_and(|bottom| safe.bottom() < bottom),
            );
        }
        let narrow = safe.width() < signal::WIDE + 72.;
        let previous_tab = self.tab;
        let update_was_open = self.update_open;
        let clearance = match (self.tab, narrow) {
            (1, true) => widgets::BOTTOM_NAV_CLEARANCE + 1.,
            (1, false) => widgets::BOTTOM_NAV_CLEARANCE + 5.,
            _ => widgets::BOTTOM_NAV_CLEARANCE - 10.,
        };
        let content_bottom = (safe.bottom() - clearance).max(safe.top());
        let update_available = self.updates.available.is_some();
        let nav_items = |tab: usize| {
            use widgets::NavIcon;
            [
                (NavIcon::Files, tab == 0, false),
                (NavIcon::Chat, tab == 1, false),
                (NavIcon::Connect, tab == 2, false),
                (NavIcon::About, tab == 3, update_available),
            ]
        };
        #[cfg(not(target_os = "android"))]
        egui::TopBottomPanel::top("title-bar")
            .exact_height(42.)
            .frame(egui::Frame::NONE)
            .show(ctx, widgets::title_bar);
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(ctx.style().visuals.panel_fill))
            .show(ctx, |outer| {
                let mut workspace = safe.intersect(outer.max_rect());
                workspace.max.y = content_bottom.max(workspace.top());
                let inset = if narrow { 24. } else { 36. };
                let top = if narrow && self.tab == 1 {
                    21.
                } else if narrow {
                    29.
                } else if self.tab == 2 {
                    28.
                } else if self.tab == 1 {
                    30.
                } else {
                    32.
                };
                workspace.min += egui::vec2(inset, top);
                workspace.max.x -= inset;
                if !workspace.is_positive() {
                    return;
                }
                let current_tab = self.tab;
                outer.scope_builder(egui::UiBuilder::new().max_rect(workspace), |ui| {
                    ui.set_clip_rect(workspace);
                    if current_tab == 1 {
                        let height = if narrow { 66. } else { 62. };
                        egui::TopBottomPanel::bottom("chat-composer")
                            .exact_height(height + 10.)
                            .show_separator_line(false)
                            .frame(egui::Frame::NONE.inner_margin(egui::Margin {
                                top: 10,
                                ..egui::Margin::ZERO
                            }))
                            .show_inside(ui, |ui| {
                                ui.spacing_mut().item_spacing.x = 11.;
                                self.composer(ui, height);
                            });
                    }
                    egui::CentralPanel::default()
                        .frame(egui::Frame::NONE)
                        .show_inside(ui, |ui| self.page(ui, current_tab, narrow));
                });
            });
        #[cfg(not(target_os = "android"))]
        if !ctx.input(|input| input.viewport().maximized.unwrap_or(false)) {
            ctx.layer_painter(egui::LayerId::new(
                egui::Order::Foreground,
                egui::Id::new("signal-window-outline"),
            ))
            .rect_stroke(safe, 12, (1., widgets::LINE()), egui::StrokeKind::Inside);
        }
        if !self.update_open {
            if let Some(index) = widgets::bottom_nav(ctx, safe, &nav_items(self.tab)) {
                self.tab = index;
            }
        }
        if previous_tab != self.tab {
            #[cfg(target_os = "android")]
            widgets::dismiss_clipboard_menu(ctx);
            if let Some(id) = ctx.memory(|memory| memory.focused()) {
                ctx.memory_mut(|memory| memory.surrender_focus(id));
            }
            ctx.request_repaint();
        }
        if !self.update_open && self.updates.take_prompt() {
            self.update_open = true;
        }
        #[cfg(target_os = "android")]
        {
            widgets::retain_keyboard_on_pointer_down(
                ctx,
                crate::android_host::active_keyboard_field(),
            );
            // Runs after layout: by now a press has already moved focus to the
            // field under the finger, so this only drops focus on a tap away.
            widgets::release_focus_on_outside_press(ctx);
            // Android hid the keyboard itself (Back or the keyboard's close
            // button): the field is no longer being edited.
            if crate::android_host::take_ime_closed() {
                widgets::dismiss_clipboard_menu(ctx);
                let _ = widgets::take_keyboard_field(ctx);
                if let Some(id) = ctx.memory(|memory| memory.focused()) {
                    ctx.memory_mut(|memory| memory.surrender_focus(id));
                }
            }
            // The tap opened the keyboard and the layout shifted. egui can take
            // that shift for a click elsewhere and drop focus, which strands the
            // Android editor: the keyboard is up but typing goes nowhere. Keep
            // the field that was last handed over unless something really ended
            // the edit (a tap away, Back, or another field taking focus).
            if !self.update_open
                && !crate::android_host::ime_closed()
                && !ctx.input(|input| input.pointer.any_pressed())
            {
                let last = widgets::take_keyboard_field(ctx);
                if ctx.memory(|memory| memory.focused()).is_none() {
                    if let Some((field, _)) = last {
                        ctx.memory_mut(|memory| memory.request_focus(field.id));
                    }
                }
                widgets::restore_keyboard_field(ctx, last);
            }
            let field = widgets::take_keyboard_field(ctx).filter(|(field, _)| {
                !self.update_open
                    && previous_tab == self.tab
                    && ctx.memory(|memory| memory.has_focus(field.id))
            });
            crate::android_host::keyboard_field(
                field.map(|(field, _)| field),
                field.is_some_and(|(_, reopen)| reopen),
            );
            let copies = ctx.output_mut(|output| {
                // The Java input connection controls IME visibility on Android.
                output.ime = None;
                let mut copies = Vec::new();
                output.commands.retain(|command| {
                    if let egui::output::OutputCommand::CopyText(text) = command {
                        copies.push(text.clone());
                        false
                    } else {
                        true
                    }
                });
                copies
            });
            for text in copies {
                if let Err(error) = widgets::copy_text(ctx, &text) {
                    self.notice = format!("Could not copy to clipboard: {error}");
                }
            }
        }
        if std::mem::take(&mut self.settings_dirty) {
            if let Err(e) = self.settings.save(&self.dir) {
                self.notice = format!("Could not save host settings: {e}");
            }
        }
        let notices = self
            .peer
            .take_notices()
            .into_iter()
            .chain(self.notices.try_iter())
            .chain(std::iter::once(std::mem::take(&mut self.notice)));
        for text in notices {
            let tone = crate::toast::tone_of(&text);
            self.toasts.push(text, tone);
        }
        let notice_bottom = if self.tab == 1 {
            content_bottom - if narrow { 76. } else { 72. }
        } else {
            content_bottom
        };
        self.toasts.show(ctx, safe, notice_bottom);
        if self.update_open {
            let release = self.updates.available.as_ref();
            if release.is_none_or(|release| {
                update_details(ctx, safe, release, !update_was_open, &mut self.notice)
            }) {
                self.update_open = false;
                if let Some(trigger) = self.update_trigger.take() {
                    ctx.memory_mut(|memory| memory.request_focus(trigger));
                }
                ctx.request_repaint();
            }
        }
        if self.tab != 0 {
            self.sponsors.pause();
        }
        if let Some(deadline) = self.peer.repaint_after(self.tab == 2) {
            ctx.request_repaint_after(deadline);
        }
    }
}

pub(crate) fn safe_rect(ctx: &egui::Context) -> egui::Rect {
    let screen = ctx.screen_rect();
    #[cfg(target_os = "android")]
    {
        let [left, top, right, bottom] = crate::android_host::safe_insets();
        let scale = ctx.pixels_per_point();
        let rect = egui::Rect::from_min_max(
            screen.min + egui::vec2(left as f32, top as f32) / scale,
            screen.max - egui::vec2(right as f32, bottom as f32) / scale,
        );
        if rect.is_positive() {
            return rect;
        }
    }
    screen
}

fn copy_button(ui: &mut egui::Ui, label: &str, text: &str, notice: &mut String) {
    let id = ui.make_persistent_id(("copy-feedback", label));
    let now = ui.input(|input| input.time);
    let copied = ui
        .data(|data| data.get_temp::<f64>(id))
        .is_some_and(|until| now < until);
    let button = if copied {
        format!("✓ {label}")
    } else {
        label.into()
    };
    if ui.add(egui::Button::new(button).wrap()).clicked() {
        match widgets::copy_text(ui.ctx(), text) {
            Ok(()) => {
                ui.data_mut(|data| data.insert_temp(id, now + 1.2));
                ui.ctx().request_repaint();
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(1200));
            }
            Err(error) => *notice = format!("Could not copy to clipboard: {error}"),
        }
    }
}

impl Drop for Dashboard {
    fn drop(&mut self) {
        #[cfg(target_os = "android")]
        {
            crate::android_host::set_repaint(None);
            crate::android_host::set_notice_sender(None);
            crate::android_host::keyboard_field(None, false);
        }
        self.peer.cancel_transfers();
        self.running = None;
    }
}
