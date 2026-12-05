use crate::{
    documents::{self, Documents},
    host_settings::{HostSettings, Protocol},
    server::{self, Running},
    share::{Draft, Room},
    widgets::{self, card, switch, FOCUS, MUTED, PRIMARY},
};
use eframe::egui::{self, RichText};
use std::{
    path::PathBuf,
    sync::{mpsc, Arc},
    time::Duration,
};

/// One frame at 60 frames per second, used only while something animates.
const FRAME: Duration = Duration::from_millis(16);
/// The conversation is checked for new messages a few times per second.
const CHAT_POLL: Duration = Duration::from_millis(400);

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

/// A device-friendly filename for an exported certificate.
fn export_name(short: &str) -> String {
    let tail: String = short.chars().filter(|c| c.is_ascii_hexdigit()).collect();
    format!("EMWebShare-Certificate-{tail}.crt")
}

/// Saves a public certificate to a place the user chooses, so it can be
/// installed as a trusted CA on another device. Desktop opens the ordinary save
/// dialog and Android the system create-document picker, so there is nothing to
/// move out of the app's files afterwards.
fn export_certificate(pem: &str) -> String {
    let fingerprint = match crate::tls::fingerprint(pem) {
        Ok(fingerprint) => fingerprint,
        Err(e) => return format!("Cannot export certificate: {e}"),
    };
    // The last three groups pin the file apart without a long name.
    let short = fingerprint.rsplit(':').take(3).collect::<Vec<_>>();
    let short = short.into_iter().rev().collect::<Vec<_>>().join(":");
    let name = export_name(&short);
    crate::documents::save_certificate(name.clone(), pem.to_owned());
    format!("{name}: choose where to save it")
}

pub struct Dashboard {
    logo: egui::TextureHandle,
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
    starting: Option<mpsc::Receiver<anyhow::Result<Running>>>,
    running: Option<Running>,
    port: String,
    password: String,
    message: String,
    username: String,
    tab: usize,
    /// When the visible page last changed, for the short fade-in.
    tab_since: f64,
    /// The page that `tab_since` refers to.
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
        let icon = crate::icon();
        let image = egui::ColorImage::from_rgba_unmultiplied(
            [icon.width as usize, icon.height as usize],
            &icon.rgba,
        );
        let logo = cc
            .egui_ctx
            .load_texture("emwebshare-logo", image, Default::default());
        let (tx, notices) = mpsc::channel();
        let room = Room::new(&dir.join("sessions"))?;
        let (settings, notice) = match HostSettings::load(&dir) {
            Ok(settings) => (settings, String::new()),
            Err(e) => (
                HostSettings::default(),
                format!("Could not read host settings: {e}"),
            ),
        };
        let username = settings.username.clone();
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()?;
        let mut updates = crate::updates::Updates::new(&dir);
        if updates.prefs.automatic {
            updates.check(&runtime);
        }
        let sponsors = crate::sponsor::Sponsors::new(&cc.egui_ctx, &runtime)?;
        #[cfg(target_os = "android")]
        crate::android_host::set_repaint(Some((cc.egui_ctx.clone(), runtime.handle().clone())));
        Ok(Self {
            logo,
            sponsors,
            peer: crate::peer_ui::Connections::new(&dir),
            page: 0,
            confirm_rotation: false,
            updates,
            docs: Arc::new(Documents { room, notices: tx }),
            notices,
            dir,
            runtime,
            starting: None,
            running: None,
            port: settings.port.to_string(),
            password: String::new(),
            message: String::new(),
            username: username,
            tab: 0,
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
        if let Some(server) = &self.running {
            ui.label(
                RichText::new(format!(
                    "Sharing • {} • {}",
                    if self.settings.https { "HTTPS" } else { "HTTP" },
                    server.serving_label()
                ))
                .color(PRIMARY)
                .strong(),
            );
            for url in &server.urls {
                ui.push_id(url, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.monospace(url);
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
        ui.horizontal_wrapped(|ui| {
            ui.vertical(|ui| {
                ui.colored_label(widgets::MUTED, "Port");
                if widgets::text_field(
                    ui,
                    "host-port",
                    egui::TextEdit::singleline(&mut self.port).desired_width(88.),
                    false,
                )
                .changed()
                {
                    if let Ok(port) = self.port.parse() {
                        self.settings.port = port;
                    }
                }
            });
            ui.vertical(|ui| {
                ui.set_min_width((ui.available_width() - 110.).clamp(160., 320.));
                ui.colored_label(widgets::MUTED, "Room password · optional");
                widgets::text_field(
                    ui,
                    "host-password",
                    egui::TextEdit::singleline(&mut self.password)
                        .password(true)
                        .hint_text("Leave empty for an open room")
                        .desired_width(ui.available_width()),
                    true,
                );
            });
        });
        if switch(ui, &mut self.settings.https, "Use HTTPS").changed() {
            // HTTP/2 and HTTP/3 need TLS, so turning HTTPS off must not leave a
            // version selected that a browser cannot use on a plain room.
            let fallback = self.settings.protocol.sanitized(self.settings.https);
            if fallback != self.settings.protocol {
                self.settings.protocol = fallback;
                self.notice =
                    "HTTP/2 and HTTP/3 need HTTPS, so the room now uses HTTP/1.1 over TCP".into();
            }
        }
        ui.colored_label(widgets::MUTED, "HTTP versions");
        let selected = Protocol::LABELS[Protocol::ALL
            .iter()
            .position(|protocol| *protocol == self.settings.protocol)
            .unwrap_or(0)];
        egui::ComboBox::from_id_salt("http-version")
            .selected_text(selected)
            .width(ui.available_width().min(300.))
            .show_ui(ui, |ui| {
                for (protocol, label) in Protocol::ALL.into_iter().zip(Protocol::LABELS) {
                    let available = protocol.available(self.settings.https);
                    let response = ui
                        .add_enabled_ui(available, |ui| {
                            ui.selectable_value(&mut self.settings.protocol, protocol, label)
                        })
                        .inner;
                    if !available {
                        response.on_disabled_hover_text("This version requires HTTPS");
                    } else if protocol == Protocol::Http3 {
                        response.on_hover_text("Require HTTP/3 over UDP, with TCP fallback");
                    } else if protocol == Protocol::Auto {
                        response.on_hover_text("Use every transport supported by this room");
                    }
                }
            });
        ui.weak(match self.settings.protocol {
            Protocol::Auto => "Automatic · HTTP/3, HTTP/2 and HTTP/1.1 as available",
            Protocol::Http1 => "HTTP/1.1 over TCP",
            Protocol::Http2 => "HTTP/2 over TCP · requires HTTPS",
            Protocol::Http3 => "HTTP/3 over UDP · requires HTTPS",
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
            self.runtime.spawn(async move {
                let _ = tx.send(job.await);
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
        widgets::section(ui, "Library", "Shared files");
        ui.colored_label(widgets::MUTED, format!("{} shared", files.len()));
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
        ui.add_space(8.);
        if files.is_empty() {
            widgets::empty_state(
                ui,
                "Your library is empty",
                "Add files or a folder. Files received from peers also appear here.",
            );
            return;
        }
        const PAGE_SIZE: usize = 32;
        let pages = files.len().div_ceil(PAGE_SIZE);
        self.page = self.page.min(pages - 1);
        ui.horizontal_wrapped(|ui| {
            switch(ui, &mut self.settings.compact, "Compact view");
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
                    .inner_margin(12)
                    .corner_radius(12)
            };
            frame.show(ui, |ui| {
                let mut save = false;
                let mut remove = false;
                ui.horizontal_wrapped(|ui| {
                    if !self.settings.compact {
                        widgets::file_badge(ui, &f.name);
                    }
                    ui.vertical(|ui| {
                        ui.set_max_width((ui.available_width() - 12.).max(120.));
                        ui.add(egui::Label::new(RichText::new(&f.name).strong()).wrap());
                        ui.colored_label(widgets::MUTED, file_size(f.size));
                    });
                    // Actions share the row when there is room and move below
                    // the filename on a phone instead of clipping it.
                    save = ui.button("Save as…").clicked();
                    remove = ui
                        .button(RichText::new("Remove").color(widgets::DANGER))
                        .clicked();
                });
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
            });
        }
    }

    fn updates(&mut self, ui: &mut egui::Ui) {
        widgets::section(ui, "Preferences", "Updates");
        ui.colored_label(
            MUTED,
            format!("Installed version  v{}", crate::updates::VERSION),
        );
        ui.add_space(8.);
        // Status, release notice, and actions keep their slots while a check is
        // in flight. Nothing below them jumps when the asynchronous result lands.
        ui.horizontal(|ui| {
            ui.allocate_ui(egui::vec2(24., 24.), |ui| {
                if self.updates.checking() {
                    widgets::spinner(ui, 22.);
                }
            });
            ui.add(egui::Label::new(&self.updates.status).truncate());
        });
        // One fixed slot for the release notice. Text is measured and elided
        // inside it, so a notice can neither be clipped nor move the controls
        // below it.
        let (notice_rect, _) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), 24.), egui::Sense::hover());
        if self.updates.available.is_some() {
            let text = "A newer version is ready. Download it from the release page.";
            let galley = ui.painter().layout_no_wrap(
                crate::widgets::elide_text(ui.painter(), text, 15., notice_rect.width()),
                egui::FontId::proportional(15.),
                PRIMARY,
            );
            let y = notice_rect.center().y - galley.size().y / 2.;
            ui.painter()
                .galley(egui::pos2(notice_rect.left(), y), galley, PRIMARY);
        }
        let release_url = self.updates.release_url();
        ui.horizontal(|ui| {
            ui.set_min_height(38.);
            if let Some(url) = release_url {
                ui.hyperlink_to("View release and downloads", url.clone());
                if ui.button("Copy release link").clicked() {
                    self.notice = copy_text(ui, &url);
                }
            }
        });
        ui.separator();
        ui.label(RichText::new("Update preferences").strong());
        let auto = switch(
            ui,
            &mut self.updates.prefs.automatic,
            "Check automatically on startup",
        )
        .changed();
        let channel = switch(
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
        ui.add_space(4.);
        if channel
            || ui
                .add_enabled(
                    !self.updates.checking() && option_env!("EMWS_REPOSITORY").is_some(),
                    egui::Button::new("Check for updates"),
                )
                .clicked()
        {
            self.updates.check(&self.runtime);
        }
    }

    fn chat(&mut self, ui: &mut egui::Ui) {
        let (cursor, new) = self.docs.room.history(self.cursor);
        self.cursor = cursor;
        self.history.extend(new);
        let expired = self.history.len().saturating_sub(500);
        self.history.drain(..expired);
        widgets::section(ui, "Conversation", "Room chat");
        // The conversation fills the card; the composer lives in the panel
        // below it, the way modern messengers are laid out.
        let height = (ui.available_height() - 8.).max(120.);
        // The messages are borrowed rather than cloned on every frame.
        let history = &self.history;
        let mut copied = false;
        egui::ScrollArea::vertical()
            .id_salt("conversation")
            .max_height(height)
            .auto_shrink([false, true])
            .stick_to_bottom(true)
            .show(ui, |ui| {
                if history.is_empty() {
                    ui.weak("No messages yet. Start the conversation below.");
                }
                for msg in history {
                    copied |= widgets::bubble(ui, msg);
                }
            });
        if copied {
            self.notice = "Message copied".into();
        }
    }

    fn composer(&mut self, ui: &mut egui::Ui) {
        if widgets::composer(ui, &mut self.username, &mut self.message, true) {
            match self.docs.room.post(Draft {
                username: self.username.clone(),
                message: self.message.clone(),
            }) {
                Ok(()) => self.message.clear(),
                Err(e) => self.notice = e.to_string(),
            }
        }
    }
}

impl eframe::App for Dashboard {
    #[cfg(target_os = "android")]
    fn raw_input_hook(&mut self, _: &egui::Context, input: &mut egui::RawInput) {
        self.touch_input.prepare(&mut input.events);
    }

    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        #[cfg(target_os = "android")]
        if self.touch_input.needs_cleanup() {
            ctx.request_repaint();
        }
        #[cfg(target_os = "android")]
        let _ = widgets::take_keyboard_field(ctx);
        let before = self.settings.clone();
        self.updates.poll();
        self.peer.poll();
        for text in self.peer.take_notices() {
            self.toasts.push(text.clone(), crate::toast::tone_of(&text));
        }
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
        if self.running.as_ref().is_some_and(|s| s.task.is_finished()) {
            if let Some(s) = self.running.take() {
                self.notice = match self.runtime.block_on(s.task) {
                    Ok(Ok(())) => "Sharing stopped".into(),
                    Ok(Err(e)) => e.to_string(),
                    Err(e) => e.to_string(),
                };
            }
        }
        for msg in self.notices.try_iter() {
            self.notice = msg;
        }
        // Notices are staged in `notice` and shown as toasts.
        if !self.notice.is_empty() {
            let text = std::mem::take(&mut self.notice);
            let tone = crate::toast::tone_of(&text);
            self.toasts.push(text, tone);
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
        let mut content_bottom = safe.bottom();
        let navigation = |ui: &mut egui::Ui, tab: &mut usize, vertical: bool| {
            // Files, Chat, Connect, Updates: one order on every screen.
            let items = [
                ("Files", *tab == 0),
                ("Chat", *tab == 1),
                ("Connect", *tab == 3),
                ("Updates", *tab == 2),
            ];
            let clicked = if vertical {
                let mut clicked = None;
                let width = ui.available_width();
                for (index, (label, selected)) in items.iter().enumerate() {
                    if widgets::nav_item(ui, *label, *selected, width) {
                        clicked = Some(index);
                    }
                    ui.add_space(2.);
                }
                clicked
            } else {
                widgets::segmented(ui, "tabs", &items, 46.)
            };
            if let Some(index) = clicked {
                *tab = [0, 1, 3, 2][index];
            }
        };
        #[cfg(not(target_os = "android"))]
        egui::TopBottomPanel::top("title-bar")
            .exact_height(38.)
            .frame(egui::Frame::NONE)
            .show(ctx, |ui| widgets::title_bar(ui, "EMWebShare"));
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(ctx.style().visuals.panel_fill))
            .show(ctx, |outer| {
                outer.scope_builder(egui::UiBuilder::new().max_rect(safe), |ui| {
                    ui.set_clip_rect(safe);
                    if !narrow {
                        egui::SidePanel::left("navigation")
                            .exact_width(164.)
                            .frame(
                                egui::Frame::NONE
                                    .fill(widgets::SURFACE)
                                    .inner_margin(egui::Margin::symmetric(10, 0)),
                            )
                            .show_inside(ui, |ui| {
                                ui.add_space(18.);
                                ui.horizontal(|ui| {
                                    ui.image((self.logo.id(), egui::vec2(36., 36.)));
                                    ui.label(RichText::new("EMWebShare").strong().size(18.));
                                });
                                ui.add_space(24.);
                                ui.vertical(|ui| navigation(ui, &mut self.tab, true));
                                ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
                                    ui.add_space(18.);
                                    ui.colored_label(MUTED, "Private, local sharing");
                                });
                            });
                    }
                    egui::CentralPanel::default()
                        .frame(egui::Frame::NONE)
                        .show_inside(ui, |ui| {
                            if narrow {
                                egui::TopBottomPanel::bottom("navigation")
                                    .exact_height(58.)
                                    .frame(egui::Frame::NONE.fill(widgets::SURFACE))
                                    .show_inside(ui, |ui| {
                                        ui.add_space(6.);
                                        navigation(ui, &mut self.tab, false);
                                    });
                            }
                            // Read the selection *after* the navigation is laid
                            // out, so a tap renders its page in this same frame
                            // instead of one repaint later.
                            let current_tab = self.tab;
                            if current_tab == 3 {
                                egui::TopBottomPanel::bottom("nearby-peers")
                                    .exact_height(42.)
                                    .show_inside(ui, |ui| self.peer.show_nearby(ui));
                            }
                            // On the chat tab the composer is pinned above the tab bar,
                            // so it stays in reach while the conversation scrolls.
                            if current_tab == 1 {
                                let composer = egui::TopBottomPanel::bottom("chat-composer")
                                    .frame(egui::Frame::NONE.fill(ctx.style().visuals.panel_fill))
                                    .show_inside(ui, |ui| {
                                        ui.set_min_width(ui.available_width());
                                        egui::Frame::new()
                                            .fill(widgets::SURFACE)
                                            .inner_margin(egui::Margin::symmetric(14, 10))
                                            .show(ui, |ui| {
                                                ui.set_min_width(ui.available_width());
                                                self.composer(ui);
                                            });
                                    });
                                let _ = composer;
                            }
                            egui::CentralPanel::default().show_inside(ui, |ui| {
                                content_bottom = ui.max_rect().bottom();
                                // Page-change fade: paint opacity only. The
                                // new page is dimmed on its very first frame
                                // and nothing is moved, resized or slid in.
                                let now = ctx.input(|i| i.time);
                                if current_tab != self.tab_seen {
                                    self.tab_seen = current_tab;
                                    self.tab_since = now;
                                }
                                let fade = if cfg!(test) {
                                    1.0
                                } else {
                                    let age = now - self.tab_since;
                                    if age >= 0.13 {
                                        // Exactly 1.0, so the frame loop stops
                                        // instead of chasing a rounding error.
                                        1.0
                                    } else {
                                        let t = (age as f32 / 0.13).clamp(0., 1.);
                                        let eased = 1. - (1. - t) * (1. - t);
                                        // Legible immediately; the fade only
                                        // softens the change.
                                        0.86 + 0.14 * eased
                                    }
                                };
                                if fade < 1.0 {
                                    ctx.request_repaint_after(FRAME);
                                }
                                ui.multiply_opacity(fade);
                                if narrow {
                                    ui.spacing_mut().interact_size.y = 48.;
                                    ui.spacing_mut().button_padding = egui::vec2(10., 6.);
                                }
                                if current_tab == 1 {
                                    // The chat tab does not scroll as a page: the card
                                    // fills the area and the conversation scrolls inside it.
                                    card().show(ui, |ui| {
                                        ui.set_min_width(ui.available_width());
                                        ui.set_min_height(ui.available_height());
                                        self.chat(ui);
                                    });
                                } else {
                                    widgets::form_scroll_area()
                                        .id_salt(("page", current_tab))
                                        .show(ui, |ui| {
                                            ui.spacing_mut().item_spacing = egui::vec2(10., 9.);
                                            ui.add_space(if narrow { 10. } else { 18. });
                                            if narrow {
                                                ui.horizontal(|ui| {
                                                    ui.image((
                                                        self.logo.id(),
                                                        egui::vec2(32., 32.),
                                                    ));
                                                    ui.vertical(|ui| {
                                                        ui.spacing_mut().item_spacing.y = 0.;
                                                        ui.label(
                                                            RichText::new("LOCAL WORKSPACE")
                                                                .small()
                                                                .color(FOCUS),
                                                        );
                                                        ui.label(
                                                            RichText::new("EMWebShare")
                                                                .strong()
                                                                .size(21.),
                                                        );
                                                    });
                                                });
                                            }
                                            ui.add_space(8.);
                                            if current_tab == 0 {
                                                // The sponsor draws its own card, so
                                                // it is not nested inside another.
                                                self.sponsors.show(ui, &self.runtime);
                                                card().show(ui, |ui| {
                                                    ui.set_min_width(ui.available_width());
                                                    widgets::section(
                                                        ui,
                                                        "This device",
                                                        "Host a room",
                                                    );
                                                    self.connection(ui);
                                                });
                                            }
                                            if self.updates.available.is_some()
                                                && current_tab != 2
                                                && ui.button(&*self.updates.status).clicked()
                                            {
                                                self.tab = 2;
                                            }
                                            if current_tab == 0 {
                                                card().show(ui, |ui| {
                                                    ui.set_min_width(ui.available_width());
                                                    self.files(ui);
                                                });
                                            } else if current_tab == 3 {
                                                card().show(ui, |ui| {
                                                    ui.set_min_width(ui.available_width());
                                                    self.peer.show(
                                                        ui,
                                                        &self.runtime,
                                                        &self.docs.room,
                                                    );
                                                });
                                            } else {
                                                card().show(ui, |ui| {
                                                    ui.set_min_width(ui.available_width());
                                                    self.updates(ui);
                                                });
                                            }
                                        });
                                }
                            });
                        });
                });
            });
        if previous_tab != self.tab {
            if let Some(id) = ctx.memory(|memory| memory.focused()) {
                ctx.memory_mut(|memory| memory.surrender_focus(id));
            }
            ctx.request_repaint();
        }
        // Toasts float in their own compact layer. The overlay only occupies
        // the notice card, so the page underneath stays touchable.
        if !self.toasts.is_empty() {
            // `content_bottom` is already the bottom of the page area: the tab
            // bar, chat composer and nearby panel are laid out above it. Only a
            // small inset is needed, so a notice never covers a control.
            let bottom = content_bottom - 8.;
            self.toasts.show(ctx, safe, bottom);
        }
        #[cfg(target_os = "android")]
        {
            // Runs after layout: by now a press has already moved focus to the
            // field under the finger, so this only drops focus on a tap away.
            widgets::release_focus_on_outside_press(ctx);
            // Android hid the keyboard itself (Back or the keyboard's close
            // button): the field is no longer being edited.
            if crate::android_host::take_ime_closed() {
                if let Some(id) = ctx.memory(|memory| memory.focused()) {
                    ctx.memory_mut(|memory| memory.surrender_focus(id));
                }
            }
            // The tap opened the keyboard and the layout shifted. egui can take
            // that shift for a click elsewhere and drop focus, which strands the
            // Android editor: the keyboard is up but typing goes nowhere. Keep
            // the field that was last handed over unless something really ended
            // the edit (a tap away, Back, or another field taking focus).
            if !crate::android_host::ime_closed() && !ctx.input(|input| input.pointer.any_pressed())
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
                previous_tab == self.tab && ctx.memory(|memory| memory.has_focus(field.id))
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
                let _ = crate::android_host::copy_text(&text);
            }
        }
        self.settings.username = self.username.clone();
        if before != self.settings {
            if let Err(e) = self.settings.save(&self.dir) {
                self.notice = format!("Could not save host settings: {e}");
            }
        }
        // Leaving the page or unfocusing pauses the clip; the sound preference stays.
        if self.tab != 0 || !ctx.input(|i| i.focused) {
            self.sponsors.pause();
        }
        // Repaint only when something is changing. Input and the text cursor
        // request their own frames, so an idle screen stays still instead of
        // redrawing continuously.
        let animating = self.starting.is_some()
            || self.peer.busy()
            || self.running.as_ref().is_some_and(|s| s.task.is_finished())
            || self.sponsors.loading()
            || self.updates.checking()
            || self.tab == 1 && self.docs.room.chat_version() != self.cursor;
        let deadline = if animating {
            Some(FRAME)
        } else if self.tab == 1 {
            Some(CHAT_POLL)
        } else {
            self.peer.repaint_after(self.tab == 3)
        };
        if let Some(deadline) = deadline {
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
        crate::android_host::copy_text(text)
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
            crate::android_host::keyboard_field(None, false);
        }
        if let Some(server) = &self.running {
            server.shutdown();
        }
    }
}
