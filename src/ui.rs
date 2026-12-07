use crate::{
    documents::{self, Documents},
    host_settings::{HostSettings, Protocol},
    server::{self, Running},
    share::{Draft, Room},
    widgets::{self, card, panel, setting_row, switch, MUTED, PRIMARY},
};
use eframe::egui::{self, RichText};
use std::{
    path::PathBuf,
    sync::{mpsc, Arc},
};

type Sharing = (Running, mpsc::Receiver<anyhow::Result<()>>);

const SUPPORT_URL: &str = "https://github.com/SkillfulElectro/em_webshare#support-emwebshare";
const LICENSE_URL: &str = "https://github.com/SkillfulElectro/em_webshare#license";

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
                        if ui.button("Copy link").clicked() {
                            *notice = copy_text(ui, &release.url);
                        }
                        let close = ui.button("Close");
                        if opening {
                            close.request_focus();
                        }
                        close.clicked()
                    })
                    .inner;
                ui.add(egui::Label::new(RichText::new(&release.url).color(widgets::FOCUS)).wrap());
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
    ui.collapsing("SHA-256 fingerprint", |ui| {
        if let Ok(fingerprint) = crate::tls::fingerprint(pem) {
            ui.label(RichText::new(fingerprint).monospace());
        }
    });
    ui.horizontal_wrapped(|ui| {
        if ui.button("Save certificate…").clicked() {
            *notice = export_certificate(pem);
        }
        if ui.button("Copy public CA certificate").clicked() {
            *notice = copy_text(ui, pem);
        }
    });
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
    tab: usize,
    update_open: bool,
    update_trigger: Option<egui::Id>,
    tab_since: f64,
    tab_seen: usize,
    notice: String,
    toasts: crate::toast::Toasts,
    history: Vec<crate::share::Message>,
    cursor: u64,
    #[cfg(target_os = "android")]
    touch_input: crate::touch_input::TouchInput,
    #[cfg(target_os = "android")]
    safe_bottom: Option<f32>,
}

impl Dashboard {
    pub fn new(cc: &eframe::CreationContext<'_>, dir: PathBuf) -> anyhow::Result<Self> {
        widgets::theme(&cc.egui_ctx);
        let (tx, notices) = mpsc::channel();
        let room = Room::new(&dir.join("sessions"))?;
        let (settings, notice) = match HostSettings::load(&dir) {
            Ok(settings) => (settings, String::new()),
            Err(e) => (
                HostSettings::default(),
                format!("Could not read host settings: {e}"),
            ),
        };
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
        let sponsors = crate::sponsor::Sponsors::new(&cc.egui_ctx, &runtime)?;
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
            tab: 0,
            update_open: false,
            update_trigger: None,
            tab_since: f64::NEG_INFINITY,
            tab_seen: 0,
            settings,
            notice,
            toasts: crate::toast::Toasts::default(),
            history: vec![],
            cursor: 0,
            #[cfg(target_os = "android")]
            touch_input: Default::default(),
            #[cfg(target_os = "android")]
            safe_bottom: None,
        })
    }

    fn connection(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.heading("Host a room");
            let (label, color) = if self.running.is_some() {
                ("Sharing", PRIMARY)
            } else if self.starting.is_some() {
                ("Starting…", widgets::FOCUS)
            } else {
                ("Not sharing", MUTED)
            };
            widgets::status(ui, label, color);
        });
        if let Some((server, _)) = &self.running {
            ui.label(
                RichText::new(format!(
                    "{} · {}",
                    if self.settings.https { "HTTPS" } else { "HTTP" },
                    server.serving_label()
                ))
                .color(PRIMARY)
                .strong(),
            );
            for url in &server.urls {
                ui.push_id(url, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.add(egui::Label::new(RichText::new(url).monospace()).wrap());
                        if ui.button("Copy address").clicked() {
                            self.notice = copy_text(ui, url);
                        }
                    })
                });
            }
            if server.urls.iter().all(|url| url.contains("://127.0.0.1:")) {
                ui.weak(
                    "No LAN address found. Connect to Wi-Fi or Ethernet, then restart sharing.",
                );
            }
            if self.settings.https {
                ui.collapsing("Host certificate", |ui| {
                    certificate_actions(ui, &mut self.notice, &server.public_ca);
                });
            }
            if ui
                .button(RichText::new("Stop sharing").color(widgets::DANGER))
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
        let side_by_side = ui.available_width() >= 290.;
        let port_width = if side_by_side { 72. } else { f32::INFINITY };
        let mut port_and_password = |ui: &mut egui::Ui| {
            ui.vertical(|ui| {
                let label = ui.colored_label(widgets::MUTED, "Port");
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
                let label = ui.colored_label(widgets::MUTED, "Room password · optional");
                widgets::text_field(
                    ui,
                    "host-password",
                    egui::TextEdit::singleline(&mut self.password)
                        .password(true)
                        .desired_width(ui.available_width()),
                    true,
                )
                .labelled_by(label.id);
            });
        };
        if side_by_side {
            ui.horizontal_top(port_and_password);
        } else {
            port_and_password(ui);
        }
        if setting_row(ui, &mut self.settings.https, "Use HTTPS").changed() {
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
        ui.colored_label(widgets::MUTED, "HTTP version");
        let selected = Protocol::LABELS[Protocol::ALL
            .iter()
            .position(|protocol| *protocol == self.settings.protocol)
            .unwrap_or(0)];
        ui.scope(|ui| {
            widgets::field_corners(ui);
            egui::ComboBox::from_id_salt("http-version")
                .selected_text(selected)
                .width(ui.available_width())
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
        if self.settings.https {
            ui.collapsing("Host certificate", |ui| self.manage_certificate(ui));
        }
        if widgets::primary(ui, "Start sharing", true).clicked() {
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
                certificate_actions(ui, &mut self.notice, &ca.certificate);
                if authorities.len() > 1
                    && ui
                        .button(RichText::new("Remove").color(widgets::DANGER))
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
                ui.button(RichText::new("Create certificate").color(widgets::DANGER))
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

    fn files(&mut self, ui: &mut egui::Ui) {
        let files = self.docs.room.snapshot();
        ui.horizontal_wrapped(|ui| {
            ui.heading("Shared files");
            let count = files.len();
            let noun = if count == 1 { "file" } else { "files" };
            widgets::status(ui, format!("{count} {noun}"), MUTED);
        });
        ui.horizontal_wrapped(|ui| {
            if widgets::primary(ui, "Add files…", true).clicked() {
                documents::pick(self.docs.clone(), documents::Selection::Files);
            }
            if ui
                .button("Add folder…")
                .on_hover_text("Share files in this folder and its subfolders")
                .clicked()
            {
                documents::pick(self.docs.clone(), documents::Selection::Folder);
            }
        });
        if files.is_empty() {
            widgets::empty_state(
                ui,
                "No files shared yet.",
                "Add files or a folder to make them available in the room.",
            );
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
                    .fill(widgets::RAISED)
                    .stroke(egui::Stroke::new(1.0_f32, widgets::LINE))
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
                                    ui.add(
                                        egui::Label::new(RichText::new(&f.name).strong()).wrap(),
                                    );
                                    ui.colored_label(widgets::MUTED, file_size(f.size));
                                });
                            },
                        );
                    };
                    let actions = |ui: &mut egui::Ui| {
                        let save = ui.button("Save as…").clicked();
                        let remove = ui
                            .button(RichText::new("Remove").color(widgets::DANGER))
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

    fn about(&mut self, ui: &mut egui::Ui) {
        ui.heading("About EMWebShare");
        widgets::status(
            ui,
            format!("Installed version v{}", crate::updates::VERSION),
            widgets::FOCUS,
        );
        ui.weak("Share files and chat over a local network.");
        let source = crate::source_url();
        for links in [
            [
                ("Star on GitHub", crate::PROJECT_URL),
                ("Donate or sponsor", SUPPORT_URL),
            ],
            [("Source code", source.as_str()), ("License", LICENSE_URL)],
        ] {
            ui.columns(2, |columns| {
                for (column, (label, url)) in columns.iter_mut().zip(links) {
                    if column.add(egui::Button::new(label).wrap()).clicked() {
                        column.ctx().open_url(egui::OpenUrl::new_tab(url));
                    }
                }
            });
        }
    }

    fn update_controls(&mut self, ui: &mut egui::Ui) {
        ui.heading("Updates");
        let check = ui.add_enabled(
            !self.updates.checking() && option_env!("EMWS_REPOSITORY").is_some(),
            egui::Button::new("Check for updates"),
        );
        if !self.updates.status.is_empty() {
            ui.horizontal(|ui| {
                if self.updates.checking() {
                    widgets::spinner(ui, 22.);
                }
                ui.add(egui::Label::new(&self.updates.status).wrap());
            });
        }
        if self.updates.available.is_some() {
            let details = ui.button("Update details…");
            if details.clicked() {
                self.updates.take_prompt();
                self.update_open = true;
                self.update_trigger = Some(details.id);
            }
        }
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
        if auto || channel {
            if let Err(e) = self.updates.save() {
                self.notice = e.to_string();
            }
        }
        if channel || check.clicked() {
            self.updates.check(ui.ctx(), &self.runtime);
        }
    }

    fn chat(&mut self, ui: &mut egui::Ui) {
        let (cursor, new) = self.docs.room.history(self.cursor);
        self.cursor = cursor;
        self.history.extend(new);
        let expired = self.history.len().saturating_sub(500);
        self.history.drain(..expired);
        self.settings_dirty |= widgets::display_name(ui, &mut self.settings.username);
        ui.separator();
        let height = ui.available_height().max(0.);
        if widgets::conversation(ui, &self.history, height) {
            self.notice = "Message copied".into();
        }
    }

    fn composer(&mut self, ui: &mut egui::Ui, height: f32) {
        if widgets::composer(ui, &mut self.message, true, height) {
            match self.docs.room.post(Draft {
                username: self.settings.username.clone(),
                message: self.message.clone(),
            }) {
                Ok(()) => {
                    self.message.clear();
                    ui.ctx().request_repaint();
                }
                Err(e) => self.notice = e.to_string(),
            }
        }
    }

    fn files_workspace(&mut self, ui: &mut egui::Ui) {
        self.sponsors.show(ui, &self.runtime);
        if ui.available_width() >= 840. {
            ui.columns(2, |columns| {
                panel(&mut columns[0], |ui| self.files(ui));
                panel(&mut columns[1], |ui| self.connection(ui));
            });
        } else {
            // Keep the room address and hosting controls above a potentially long list.
            panel(ui, |ui| self.connection(ui));
            panel(ui, |ui| self.files(ui));
        }
    }

    fn about_workspace(&mut self, ui: &mut egui::Ui) {
        if ui.available_width() >= 840. {
            ui.columns(2, |columns| {
                panel(&mut columns[0], |ui| self.about(ui));
                panel(&mut columns[1], |ui| self.update_controls(ui));
            });
        } else {
            panel(ui, |ui| self.about(ui));
            panel(ui, |ui| self.update_controls(ui));
        }
    }

    fn page(&mut self, ui: &mut egui::Ui, tab: usize, narrow: bool, bottom_padding: f32) {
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
        ui.spacing_mut().item_spacing = egui::vec2(12., 10.);
        if narrow {
            ui.spacing_mut().interact_size.y = 48.;
            ui.spacing_mut().button_padding = egui::vec2(10., 6.);
        }
        if tab == 1 {
            panel(ui, |ui| {
                ui.set_min_height(ui.available_height());
                self.chat(ui);
            });
            return;
        }
        widgets::form_scroll_area()
            .id_salt(("page", tab))
            .show(ui, |ui| {
                match tab {
                    0 => self.files_workspace(ui),
                    2 => self.peer.show(ui, &self.runtime, &self.docs.room),
                    3 => self.about_workspace(ui),
                    _ => (),
                }
                ui.add_space(bottom_padding);
            });
    }
}

impl eframe::App for Dashboard {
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
        self.updates.poll();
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
        let narrow = safe.width() < 600.;
        let previous_tab = self.tab;
        let update_was_open = self.update_open;
        let mut content_bottom = safe.bottom();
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
            .exact_height(38.)
            .frame(egui::Frame::NONE)
            .show(ctx, widgets::title_bar);
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(ctx.style().visuals.panel_fill))
            .show(ctx, |outer| {
                let safe = safe.intersect(outer.max_rect());
                outer.scope_builder(egui::UiBuilder::new().max_rect(safe), |ui| {
                    ui.set_clip_rect(safe);
                    if !narrow {
                        egui::SidePanel::left("navigation")
                            .exact_width(152.)
                            .frame(
                                egui::Frame::NONE
                                    .fill(widgets::SURFACE)
                                    .inner_margin(egui::Margin::symmetric(8, 0)),
                            )
                            .show_inside(ui, |ui| {
                                ui.add_space(8.);
                                ui.vertical(|ui| {
                                    ui.spacing_mut().item_spacing.y = 4.;
                                    let width = ui.available_width();
                                    for (index, (icon, selected, badge)) in
                                        nav_items(self.tab).into_iter().enumerate()
                                    {
                                        if widgets::nav_item(ui, icon, selected, badge, width) {
                                            self.tab = index;
                                        }
                                    }
                                });
                            });
                    }
                    let current_tab = self.tab;
                    let clearance = if narrow {
                        widgets::BOTTOM_NAV_CLEARANCE
                    } else {
                        0.
                    };
                    let pinned_controls = matches!(current_tab, 1 | 2);
                    // Keep the composer and discovery controls clear of the overlay.
                    // Scroll-only pages instead extend behind it, with space at the
                    // end of the list to scroll the last item above the tabs.
                    let mut workspace = ui.available_rect_before_wrap();
                    if pinned_controls {
                        workspace.max.y = (workspace.bottom() - clearance).max(workspace.top());
                    }
                    let mut workspace_ui = ui.new_child(egui::UiBuilder::new().max_rect(workspace));
                    egui::CentralPanel::default()
                        .frame(egui::Frame::NONE)
                        .show_inside(&mut workspace_ui, |ui| {
                            if current_tab == 2 {
                                egui::TopBottomPanel::bottom("nearby-peers")
                                    .exact_height(42.)
                                    .show_separator_line(!narrow)
                                    .frame(
                                        egui::Frame::NONE
                                            .fill(if narrow {
                                                egui::Color32::TRANSPARENT
                                            } else {
                                                widgets::SURFACE
                                            })
                                            .inner_margin(egui::Margin::symmetric(12, 0)),
                                    )
                                    .show_inside(ui, |ui| self.peer.show_nearby(ui));
                            }
                            if current_tab == 1 {
                                let height = (ui.available_height() * 0.26).clamp(52., 76.);
                                egui::TopBottomPanel::bottom("chat-composer")
                                    .exact_height(height + 16.)
                                    .show_separator_line(!narrow)
                                    .frame(
                                        egui::Frame::NONE
                                            .fill(if narrow {
                                                egui::Color32::TRANSPARENT
                                            } else {
                                                widgets::SURFACE
                                            })
                                            .inner_margin(egui::Margin::symmetric(14, 8)),
                                    )
                                    .show_inside(ui, |ui| {
                                        self.composer(ui, height);
                                    });
                            }
                            egui::CentralPanel::default()
                                .frame(egui::Frame::NONE.inner_margin(if narrow { 12 } else { 22 }))
                                .show_inside(ui, |ui| {
                                    let bottom_padding =
                                        if pinned_controls { 0. } else { clearance };
                                    content_bottom = ui.max_rect().bottom() - bottom_padding;
                                    self.page(ui, current_tab, narrow, bottom_padding);
                                });
                        });
                });
            });
        if narrow && !self.update_open {
            if let Some(index) = widgets::bottom_nav(ctx, safe, &nav_items(self.tab)) {
                self.tab = index;
            }
        }
        if previous_tab != self.tab {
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
                let _ = crate::android_host::copy_text(&text, true);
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
        self.toasts.show(ctx, safe, content_bottom);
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

fn safe_rect(ctx: &egui::Context) -> egui::Rect {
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

fn copy_text(_ui: &egui::Ui, text: &str) -> String {
    #[cfg(target_os = "android")]
    {
        crate::android_host::copy_text(text, true)
            .map(|_| String::new())
            .unwrap_or_else(|e| format!("Clipboard: {e}"))
    }
    #[cfg(not(target_os = "android"))]
    {
        _ui.ctx().copy_text(text.to_owned());
        "Copied to clipboard".into()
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
        self.running = None;
    }
}
