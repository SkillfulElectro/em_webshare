use crate::{
    documents::{self, Documents},
    host_settings::{HostSettings, Protocol},
    server::{self, Running},
    share::{Draft, Room},
    widgets::{self, card, switch, FOCUS, INK, MUTED, ON_PRIMARY, PRIMARY},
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
            settings,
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
                    egui::TextEdit::singleline(&mut self.port).desired_width(64.),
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
                ui.colored_label(widgets::MUTED, "Room password");
                widgets::text_field(
                    ui,
                    "host-password",
                    egui::TextEdit::singleline(&mut self.password)
                        .password(true)
                        .hint_text("Optional")
                        .desired_width(144.),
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
        // The four choices share one row so the selector always fits.
        ui.columns(Protocol::ALL.len(), |columns| {
            for (column, (protocol, label)) in columns
                .iter_mut()
                .zip(Protocol::ALL.into_iter().zip(Protocol::LABELS))
            {
                let available = protocol.available(self.settings.https);
                let selected = self.settings.protocol == protocol;
                let text = RichText::new(label).color(if selected {
                    ON_PRIMARY
                } else if available {
                    INK
                } else {
                    MUTED
                });
                let response = column
                    .scope(|ui| {
                        ui.set_min_width(ui.available_width());
                        if selected {
                            let visuals = &mut ui.visuals_mut().widgets;
                            visuals.inactive.weak_bg_fill = PRIMARY;
                            visuals.hovered.weak_bg_fill = INK;
                            visuals.active.weak_bg_fill = MUTED;
                        }
                        ui.add_enabled(available, egui::Button::new(text).corner_radius(10))
                    })
                    .inner;
                let clicked = response.clicked();
                if !available {
                    response.on_disabled_hover_text("This version requires HTTPS");
                } else if protocol == Protocol::Http3 {
                    response.on_hover_text(
                        "Require HTTP/3 over UDP; HTTP/2 and HTTP/1.1 still serve over TCP",
                    );
                } else if protocol == Protocol::Auto {
                    response
                        .on_hover_text("HTTP/3 when UDP is available, plus HTTP/2 and HTTP/1.1");
                }
                if clicked {
                    self.settings.protocol = protocol;
                }
            }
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
            ui.weak("Files you add or receive will appear here.");
            return;
        }
        const PAGE_SIZE: usize = 32;
        let pages = files.len().div_ceil(PAGE_SIZE);
        self.page = self.page.min(pages - 1);
        ui.horizontal_wrapped(|ui| {
            switch(ui, &mut self.settings.compact, "Compact view");
            if pages > 1 {
                if ui
                    .add_enabled(self.page > 0, egui::Button::new("Previous"))
                    .clicked()
                {
                    self.page -= 1;
                }
                ui.label(format!("{} / {pages}", self.page + 1));
                if ui
                    .add_enabled(self.page + 1 < pages, egui::Button::new("Next"))
                    .clicked()
                {
                    self.page += 1;
                }
            }
        });
        for f in files.iter().skip(self.page * PAGE_SIZE).take(PAGE_SIZE) {
            let frame = if self.settings.compact {
                egui::Frame::NONE
            } else {
                egui::Frame::new()
                    .fill(widgets::RAISED)
                    .inner_margin(10)
                    .corner_radius(12)
            };
            frame.show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.strong(&f.name);
                    let size = if f.size >= 1024 * 1024 * 1024 {
                        format!("{:.1} GiB", f.size as f64 / 1073741824.)
                    } else if f.size >= 1024 * 1024 {
                        format!("{:.1} MiB", f.size as f64 / 1048576.)
                    } else if f.size >= 1024 {
                        format!("{:.1} KiB", f.size as f64 / 1024.)
                    } else {
                        format!("{} B", f.size)
                    };
                    ui.colored_label(widgets::MUTED, size);
                    if ui.button("Save as…").clicked() {
                        if let Some(source) = self.docs.room.file(&f.name) {
                            documents::pick(
                                self.docs.clone(),
                                documents::Selection::Save(f.name.clone(), source),
                            );
                        }
                    }
                    if ui
                        .button(RichText::new("Remove").color(widgets::DANGER))
                        .clicked()
                    {
                        self.docs.room.remove(&f.name);
                    }
                });
            });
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
                    widgets::bubble(ui, msg);
                }
            });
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
        let narrow = safe.width() < 560.;
        let current_tab = self.tab;
        let navigation = |ui: &mut egui::Ui, tab: &mut usize| {
            // Files, Chat, Connect, Updates: the order people reach for most.
            let items = [
                ("Files", *tab == 0),
                ("Chat", *tab == 1),
                ("Connect", *tab == 3),
                ("Updates", *tab == 2),
            ];
            if let Some(index) =
                widgets::segmented(ui, "tabs", &items, if narrow { 46. } else { 38. })
            {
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
                    egui::TopBottomPanel::bottom("navigation")
                        .exact_height(if narrow { 60. } else { 48. })
                        .show_inside(ui, |ui| {
                            ui.add_space(5.);
                            navigation(ui, &mut self.tab);
                        });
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
                                card().show(ui, |ui| {
                                    ui.set_min_width(ui.available_width());
                                    self.composer(ui)
                                });
                            });
                        let _ = composer;
                    }
                    egui::CentralPanel::default().show_inside(ui, |ui| {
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
                                    ui.add_space(12.);
                                    ui.horizontal(|ui| {
                                        ui.image((self.logo.id(), egui::vec2(48., 48.)));
                                        ui.vertical(|ui| {
                                            ui.label(
                                                RichText::new("Local workspace")
                                                    .small()
                                                    .color(FOCUS),
                                            );
                                            ui.heading(
                                                RichText::new("EMWebShare")
                                                    .strong()
                                                    .size(if narrow { 24. } else { 30. }),
                                            );
                                        });
                                    });
                                    if current_tab == 0 {
                                        card().show(ui, |ui| {
                                            ui.set_min_width(ui.available_width());
                                            self.sponsors.show(ui, &self.runtime);
                                        });
                                        card().show(ui, |ui| {
                                            ui.set_min_width(ui.available_width());
                                            widgets::section(ui, "This device", "Host a room");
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
                                            self.peer.show(ui, &self.runtime, &self.docs.room);
                                        });
                                    } else {
                                        card().show(ui, |ui| {
                                            widgets::section(ui, "Preferences", "Release channel");
                                            ui.monospace(format!(
                                                "Installed  v{}",
                                                crate::updates::VERSION
                                            ));
                                            let auto = switch(
                                                ui,
                                                &mut self.updates.prefs.automatic,
                                                "Check on startup",
                                            )
                                            .changed();
                                            let channel = switch(
                                                ui,
                                                &mut self.updates.prefs.previews,
                                                "Include prereleases",
                                            )
                                            .changed();
                                            if auto || channel {
                                                if let Err(e) = self.updates.save() {
                                                    self.notice = e.to_string();
                                                }
                                            }
                                            if channel
                                                || ui
                                                    .add_enabled(
                                                        !self.updates.checking()
                                                            && option_env!("EMWS_REPOSITORY")
                                                                .is_some(),
                                                        egui::Button::new("Check now"),
                                                    )
                                                    .clicked()
                                            {
                                                self.updates.check(&self.runtime);
                                            }
                                            ui.label(&self.updates.status);
                                            if let Some(url) = self.updates.release_url() {
                                                ui.hyperlink_to(
                                                    "View release and downloads",
                                                    url.clone(),
                                                );
                                                if ui.button("Copy release link").clicked() {
                                                    self.notice = copy_text(ui, &url);
                                                }
                                            }
                                        });
                                    }
                                });
                        }
                    });
                });
            });
        if current_tab != self.tab {
            if let Some(id) = ctx.memory(|memory| memory.focused()) {
                ctx.memory_mut(|memory| memory.surrender_focus(id));
            }
            ctx.request_repaint();
        }
        // Toasts float above the page in their own layer, above the tab bar.
        if !self.toasts.is_empty() {
            let area = safe;
            egui::Area::new(egui::Id::new("toasts"))
                .order(egui::Order::Foreground)
                .fixed_pos(egui::pos2(area.left(), area.top()))
                .show(ctx, |ui| {
                    ui.set_clip_rect(area);
                    let bottom = area.bottom() - if narrow { 62. } else { 56. };
                    self.toasts.show(ctx, ui, bottom);
                });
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
                current_tab == self.tab && ctx.memory(|memory| memory.has_focus(field.id))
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
            || self.sponsors.busy()
            || self.updates.checking()
            || self.tab == 1 && self.docs.room.chat_version() != self.cursor
            || !self.toasts.is_empty();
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
