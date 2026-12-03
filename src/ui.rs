use crate::{
    documents::{self, Documents},
    server::{self, Running},
    share::{Draft, Room},
};
use eframe::egui::{self, Color32, RichText};
use std::{
    path::PathBuf,
    sync::{mpsc, Arc},
    time::Duration,
};

const MINT: Color32 = Color32::from_rgb(99, 227, 191);
const CYAN: Color32 = Color32::from_rgb(87, 213, 248);

fn card() -> egui::Frame {
    egui::Frame::new()
        .fill(Color32::from_rgb(18, 28, 38))
        .inner_margin(14)
        .corner_radius(12)
        .stroke(egui::Stroke::new(1., Color32::from_rgb(44, 71, 86)))
}

pub struct Dashboard {
    peer: crate::peer_ui::Connections,
    page: usize,
    compact: bool,
    updates: crate::updates::Updates,
    docs: Arc<Documents>,
    notices: mpsc::Receiver<String>,
    dir: PathBuf,
    runtime: tokio::runtime::Runtime,
    starting: Option<mpsc::Receiver<anyhow::Result<Running>>>,
    running: Option<Running>,
    port: String,
    password: String,
    https: bool,
    message: String,
    username: String,
    tab: usize,
    notice: String,
    history: Vec<crate::share::Message>,
    cursor: u64,
}

impl Dashboard {
    pub fn new(cc: &eframe::CreationContext<'_>, dir: PathBuf) -> anyhow::Result<Self> {
        let mut visuals = egui::Visuals::dark();
        visuals.panel_fill = Color32::from_rgb(9, 15, 23);
        visuals.hyperlink_color = CYAN;
        visuals.widgets.inactive.bg_fill = Color32::from_rgb(31, 50, 63);
        visuals.widgets.hovered.bg_fill = Color32::from_rgb(40, 79, 88);
        visuals.selection.bg_fill = Color32::from_rgb(30, 95, 83);
        cc.egui_ctx.set_visuals(visuals);
        let (tx, notices) = mpsc::channel();
        let room = Room::new(&dir.join("sessions"))?;
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()?;
        let mut updates = crate::updates::Updates::new(&dir);
        if updates.prefs.automatic {
            updates.check(&runtime);
        }
        Ok(Self {
            peer: Default::default(),
            page: 0,
            compact: false,
            updates,
            docs: Arc::new(Documents { room, notices: tx }),
            notices,
            dir,
            runtime,
            starting: None,
            running: None,
            port: "8000".into(),
            password: String::new(),
            https: true,
            message: String::new(),
            username: String::new(),
            tab: 0,
            notice: String::new(),
            history: vec![],
            cursor: 0,
        })
    }

    fn connection(&mut self, ui: &mut egui::Ui) {
        if let Some(server) = &self.running {
            ui.label(RichText::new("ON AIR").color(MINT).strong());
            ui.horizontal_wrapped(|ui| {
                ui.monospace(&server.url);
                if ui.button("Copy address").clicked() {
                    ui.ctx().copy_text(server.url.clone());
                }
            });
            if server.url.starts_with("https://") {
                ui.collapsing("Host certificate", |ui| {
                    ui.label("CA fingerprint (SHA-256)");
                    ui.monospace(&server.ca_fingerprint);
                    if ui.button("Copy public CA certificate").clicked() {
                        ui.ctx().copy_text(server.public_ca.to_string());
                    }
                });
            }
            if ui.button("Stop sharing").clicked() {
                server.handle.shutdown();
            }
            return;
        }
        if self.starting.is_some() {
            ui.spinner();
            return;
        }
        ui.horizontal_wrapped(|ui| {
            ui.label("Port");
            ui.add(egui::TextEdit::singleline(&mut self.port).desired_width(54.));
            ui.checkbox(&mut self.https, "HTTPS");
            ui.add(
                egui::TextEdit::singleline(&mut self.password)
                    .password(true)
                    .hint_text("Optional password")
                    .desired_width(145.),
            );
        });
        if ui
            .add(
                egui::Button::new(
                    RichText::new("Start sharing")
                        .color(Color32::BLACK)
                        .strong(),
                )
                .fill(MINT),
            )
            .clicked()
        {
            let Ok(port) = self.port.parse() else {
                self.notice = "Enter a port from 0 to 65535".into();
                return;
            };
            let (tx, rx) = mpsc::channel();
            self.starting = Some(rx);
            let job = server::start(
                self.docs.room.clone(),
                self.dir.clone(),
                port,
                self.https,
                self.password.clone(),
            );
            self.runtime.spawn(async move {
                let _ = tx.send(job.await);
            });
        }
    }

    fn files(&mut self, ui: &mut egui::Ui) {
        let files = self.docs.room.snapshot();
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("SHARED LIBRARY").small().color(CYAN).strong());
            ui.weak(format!("{} files", files.len()));
        });
        ui.horizontal_wrapped(|ui| {
            if ui.button("Add files…").clicked() {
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
            ui.checkbox(&mut self.compact, "Compact view");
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
            let frame = if self.compact {
                egui::Frame::NONE
            } else {
                card()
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
                    ui.weak(size);
                    if ui.small_button("Save as…").clicked() {
                        documents::pick(
                            self.docs.clone(),
                            documents::Selection::Save(f.name.clone()),
                        );
                    }
                    if ui.small_button("Remove").clicked() {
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
        ui.add(egui::TextEdit::singleline(&mut self.username).hint_text("Display name"));
        ui.add(
            egui::TextEdit::multiline(&mut self.message)
                .desired_rows(2)
                .hint_text("Write a message…"),
        );
        if ui.button("Send message").clicked() {
            match self.docs.room.post(Draft {
                username: self.username.clone(),
                message: self.message.clone(),
            }) {
                Ok(()) => self.message.clear(),
                Err(e) => self.notice = e.to_string(),
            }
        }
        for msg in self.history.iter().rev() {
            ui.separator();
            ui.label(
                RichText::new(format!(
                    "{}   {}",
                    if msg.username.is_empty() {
                        "Anon"
                    } else {
                        &msg.username
                    },
                    msg.time
                ))
                .color(MINT),
            );
            ui.label(&msg.message);
        }
    }
}

impl eframe::App for Dashboard {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.updates.poll();
        if let Some(result) = self.starting.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.starting = None;
            match result {
                Ok(s) => {
                    self.running = Some(s);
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
        egui::CentralPanel::default().show(ctx, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                ui.spacing_mut().item_spacing = egui::vec2(10., 9.);
                ui.add_space(12.);
                ui.label(
                    RichText::new("LOCAL NETWORK  /  TRANSFER STUDIO")
                        .color(CYAN)
                        .small()
                        .strong(),
                );
                ui.heading(RichText::new("EMWebShare").size(34.).color(MINT));
                card().show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.label(RichText::new("CONNECTION").small().color(CYAN).strong());
                    self.connection(ui);
                });
                if !self.notice.is_empty() {
                    ui.label(&self.notice);
                }
                ui.horizontal_wrapped(|ui| {
                    ui.selectable_value(&mut self.tab, 0, "Shared files");
                    ui.selectable_value(&mut self.tab, 1, "Room chat");
                    ui.selectable_value(&mut self.tab, 3, "Connect");
                    ui.selectable_value(&mut self.tab, 2, "Updates");
                });
                ui.separator();
                if self.updates.available.is_some()
                    && self.tab != 2
                    && ui.button(&*self.updates.status).clicked()
                {
                    self.tab = 2;
                }
                if self.tab == 0 {
                    self.files(ui);
                } else if self.tab == 1 {
                    self.chat(ui);
                } else if self.tab == 3 {
                    self.peer.show(ui, &self.runtime, &self.docs.room);
                } else {
                    card().show(ui, |ui| {
                        ui.label(RichText::new("RELEASE CHANNEL").color(CYAN).strong());
                        ui.monospace(format!("Installed  v{}", crate::updates::VERSION));
                        let auto = ui
                            .checkbox(&mut self.updates.prefs.automatic, "Check on startup")
                            .changed();
                        let channel = ui
                            .checkbox(&mut self.updates.prefs.previews, "Include prereleases")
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
                                        && option_env!("EMWS_REPOSITORY").is_some(),
                                    egui::Button::new("Check now"),
                                )
                                .clicked()
                        {
                            self.updates.check(&self.runtime);
                        }
                        ui.label(&self.updates.status);
                        if let Some(url) = self.updates.release_url() {
                            ui.hyperlink_to("View release and downloads", url.clone());
                            if ui.small_button("Copy release link").clicked() {
                                ui.ctx().copy_text(url);
                            }
                        }
                    });
                }
            });
        });
        ctx.request_repaint_after(Duration::from_millis(400));
    }
}

impl Drop for Dashboard {
    fn drop(&mut self) {
        if let Some(server) = &self.running {
            server.handle.shutdown();
        }
    }
}
