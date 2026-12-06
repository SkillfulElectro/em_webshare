use crate::{
    peer::Peer,
    share::{Entry, History, Message, Shared},
    widgets,
};
use eframe::egui;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    future::Future,
    io::ErrorKind,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use tokio::{runtime::Runtime, sync::oneshot};

enum Event {
    Offered(SavedRoom),
    Connected(Peer, Vec<Entry>, crate::session::Session, SavedRoom),
    Files(Vec<Entry>),
    Sent(String),
    Received,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
struct SavedRoom {
    address: String,
    ca: String,
}

fn load_rooms(path: &Path) -> anyhow::Result<Vec<SavedRoom>> {
    match fs::read(path) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e.into()),
    }
}

fn save_rooms(path: &Path, rooms: &[SavedRoom]) -> anyhow::Result<()> {
    let dir = path.parent().expect("room store has a parent directory");
    let mut file = tempfile::NamedTempFile::new_in(dir)?;
    serde_json::to_writer(&mut file, rooms)?;
    file.persist(path)?;
    Ok(())
}

#[derive(Default)]
pub struct Connection {
    offered: Option<SavedRoom>,
    ui_id: Option<uuid::Uuid>,
    address: String,
    password: String,
    ca: String,
    needs_ca: bool,
    allow_plaintext: bool,
    peer: Option<Peer>,
    foreground: Option<crate::session::Session>,
    files: Vec<Entry>,
    remote_page: usize,
    local_page: usize,
    pending: Option<oneshot::Receiver<anyhow::Result<Event>>>,
    pending_history: Option<oneshot::Receiver<anyhow::Result<History>>>,
    notice: String,
    messages: Vec<Message>,
    draft: String,
    username: String,
    cursor: u64,
    last_poll: Option<Instant>,
}

pub struct Connections {
    sessions: Vec<Connection>,
    active: usize,
    saved: Vec<SavedRoom>,
    saved_path: PathBuf,
    saved_notice: String,
    /// Rooms that announced themselves on this network.
    discovery: Option<crate::discovery::Discovery>,
}

impl Connections {
    pub fn new(dir: &Path, rt: &Runtime, ctx: egui::Context) -> Self {
        let saved_path = dir.join("saved-rooms.json");
        let (saved, saved_notice) = match load_rooms(&saved_path) {
            Ok(rooms) => (rooms, String::new()),
            Err(e) => (Vec::new(), format!("Could not load saved rooms: {e}")),
        };
        Self {
            sessions: vec![Connection::default()],
            active: 0,
            saved,
            saved_path,
            saved_notice,
            discovery: crate::discovery::Discovery::listen(rt, move || ctx.request_repaint()).ok(),
        }
    }

    fn update_saved(&mut self, rooms: Vec<SavedRoom>) {
        match save_rooms(&self.saved_path, &rooms) {
            Ok(()) => {
                self.saved = rooms;
                self.saved_notice.clear();
            }
            Err(e) => self.saved_notice = format!("Could not save rooms: {e}"),
        }
    }

    pub fn take_notices(&mut self) -> Vec<String> {
        let mut notices = Vec::new();
        if !self.saved_notice.is_empty() {
            notices.push(std::mem::take(&mut self.saved_notice));
        }
        for session in &mut self.sessions {
            if !session.notice.is_empty() {
                notices.push(std::mem::take(&mut session.notice));
            }
        }
        notices
    }

    pub fn poll(&mut self) {
        let mut saved = None;
        for session in &mut self.sessions {
            if let Some(joined) = session.poll() {
                let rooms = saved.get_or_insert_with(|| self.saved.clone());
                if let Some(previous) = rooms
                    .iter_mut()
                    .find(|entry| entry.address == joined.address)
                {
                    *previous = joined;
                } else {
                    rooms.push(joined);
                }
            }
        }
        if let Some(saved) = saved.filter(|saved| *saved != self.saved) {
            self.update_saved(saved);
        }
    }

    pub fn show(&mut self, ui: &mut egui::Ui, rt: &Runtime, room: &Shared) {
        egui::Frame::new()
            .fill(widgets::CANVAS)
            .stroke(egui::Stroke::new(1.0_f32, widgets::LINE))
            .inner_margin(egui::Margin::same(5))
            .corner_radius(12)
            .show(ui, |ui| {
                egui::ScrollArea::horizontal()
                    .id_salt("connection-tabs")
                    .auto_shrink([false, true])
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.;
                            let room_height = ui.spacing().interact_size.y;
                            for (index, session) in self.sessions.iter().enumerate() {
                                let label = if !session.address.is_empty() {
                                    session.address.as_str()
                                } else {
                                    "New host"
                                };
                                let selected = self.active == index;
                                let title = egui::RichText::new(format!("Room {}", index + 1))
                                    .color(if selected {
                                        widgets::PRIMARY
                                    } else {
                                        widgets::INK
                                    });
                                if ui
                                    .add(
                                        egui::Button::new(title)
                                            .selected(selected)
                                            .min_size(egui::vec2(84., room_height))
                                            .corner_radius(9),
                                    )
                                    .on_hover_text(label)
                                    .clicked()
                                {
                                    self.active = index;
                                }
                            }
                            if ui
                                .add(egui::Button::new("+ Connection").corner_radius(9))
                                .clicked()
                            {
                                self.active = self.sessions.len();
                                self.sessions.push(Connection::default());
                            }
                        });
                    });
            });
        // Keep saved-room actions after the connection form so their changing
        // height never moves the focused field during a network poll.
        let session = &mut self.sessions[self.active];
        let id = *session.ui_id.get_or_insert_with(uuid::Uuid::new_v4);
        widgets::panel(ui, |ui| {
            ui.push_id(id, |ui| session.show(ui, rt, room, &self.saved));
        });
        if self.sessions[self.active].peer.is_none() && self.sessions[self.active].pending.is_none()
        {
            let mut open = None;
            let mut forget = None;
            widgets::panel(ui, |ui| {
                ui.collapsing("Saved rooms", |ui| {
                    if self.saved.is_empty() {
                        ui.weak("Rooms you join will appear here.");
                    }
                    for (index, saved) in self.saved.iter().enumerate() {
                        ui.horizontal_wrapped(|ui| {
                            if ui.button(&saved.address).clicked() {
                                open = Some(saved.clone());
                            }
                            if ui.button("Forget").clicked() {
                                forget = Some(index);
                            }
                        });
                    }
                });
            });
            if let Some(index) = forget {
                let mut rooms = self.saved.clone();
                rooms.remove(index);
                self.update_saved(rooms);
            }
            if let Some(saved) = open {
                self.active = self
                    .sessions
                    .iter()
                    .position(|session| session.address == saved.address)
                    .unwrap_or_else(|| {
                        self.sessions.push(Connection {
                            address: saved.address,
                            ca: saved.ca,
                            ..Connection::default()
                        });
                        self.sessions.len() - 1
                    });
                ui.ctx().request_repaint();
            }
        }
        if self.sessions.len() > 1
            && self.sessions[self.active].pending.is_none()
            && ui.button("Close this connection").clicked()
        {
            self.sessions.remove(self.active);
            self.active = self.active.min(self.sessions.len() - 1);
        }
    }

    pub fn show_nearby(&mut self, ui: &mut egui::Ui) {
        let hosts = self.discovery.as_ref().and_then(|d| d.hosts());
        let mut chosen = None;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.;
            ui.spacing_mut().interact_size.y = 40.;
            ui.label(egui::RichText::new("Nearby").strong());
            let Some(hosts) = hosts else {
                ui.weak("Discovery unavailable");
                return;
            };
            if hosts.is_empty() {
                ui.weak("No rooms found");
                return;
            }
            egui::ScrollArea::horizontal()
                .id_salt("nearby-peer-list")
                .max_height(40.)
                .auto_shrink([false, true])
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        for host in hosts.iter() {
                            ui.push_id(&host.address, |ui| {
                                let label = if host.quic {
                                    format!("{} · HTTP/3", host.name)
                                } else {
                                    host.name.clone()
                                };
                                if ui.button(label).on_hover_text(&host.address).clicked() {
                                    chosen = Some(host.address.clone());
                                }
                            });
                        }
                    });
                });
        });
        if let Some(address) = chosen {
            // Beacons supply an address, not credentials or permission to connect.
            self.active = self
                .sessions
                .iter()
                .position(|session| session.address == address)
                .unwrap_or_else(|| {
                    self.sessions.push(Connection {
                        address,
                        ..Connection::default()
                    });
                    self.sessions.len() - 1
                });
        }
    }

    pub fn repaint_after(&self, visible: bool) -> Option<Duration> {
        if !visible {
            return None;
        }
        self.sessions
            .get(self.active)
            .filter(|session| session.peer.is_some())
            .filter(|session| session.pending_history.is_none())
            .map(|session| match session.last_poll {
                Some(last) => Duration::from_secs(3).saturating_sub(last.elapsed()),
                None => Duration::ZERO,
            })
    }
}

impl Connection {
    fn run(
        &mut self,
        ctx: &egui::Context,
        rt: &Runtime,
        work: impl Future<Output = anyhow::Result<Event>> + Send + 'static,
    ) {
        let (tx, rx) = oneshot::channel();
        self.pending = Some(rx);
        let ctx = ctx.clone();
        ctx.request_repaint();
        rt.spawn(async move {
            if tx.send(work.await).is_ok() {
                ctx.request_repaint();
            }
        });
    }

    fn poll(&mut self) -> Option<SavedRoom> {
        if let Some(rx) = self.pending_history.as_mut() {
            match rx.try_recv() {
                Ok(Ok(history)) => {
                    self.pending_history = None;
                    if history.total < self.cursor {
                        // A restarted host answers the old offset with an empty page.
                        self.messages.clear();
                        self.cursor = 0;
                        self.last_poll = None;
                    } else {
                        self.cursor = history.total;
                        self.messages.extend(history.messages);
                        self.messages
                            .drain(..self.messages.len().saturating_sub(500));
                    }
                }
                Ok(Err(error)) => {
                    self.pending_history = None;
                    self.notice = format!("{error:#}");
                }
                Err(oneshot::error::TryRecvError::Closed) => self.pending_history = None,
                Err(oneshot::error::TryRecvError::Empty) => (),
            }
        }
        let rx = self.pending.as_mut()?;
        let result = match rx.try_recv() {
            Ok(r) => r,
            Err(oneshot::error::TryRecvError::Empty) => return None,
            Err(e) => Err(e.into()),
        };
        self.pending = None;
        match result {
            Ok(Event::Offered(offered)) => {
                self.notice.clear();
                self.offered = Some(offered);
            }
            Ok(Event::Connected(peer, files, foreground, saved)) => {
                self.peer = Some(peer);
                self.foreground = Some(foreground);
                self.files = files;
                self.notice = "Connected".into();
                self.password.clear();
                self.address.clone_from(&saved.address);
                self.ca.clone_from(&saved.ca);
                return Some(saved);
            }
            Ok(Event::Files(files)) => self.files = files,
            Ok(Event::Sent(sent)) => {
                if self.draft == sent {
                    self.draft.clear();
                }
                self.last_poll = None;
            }
            Ok(Event::Received) => self.notice = "Received in Shared files".into(),
            Err(e) => {
                self.needs_ca = e.is::<crate::peer::UnknownIssuer>();
                self.notice = format!("{e:#}");
            }
        }
        None
    }

    fn show(&mut self, ui: &mut egui::Ui, rt: &Runtime, room: &Shared, saved: &[SavedRoom]) {
        ui.heading(if self.peer.is_some() {
            "Connected room"
        } else {
            "Join a room"
        });
        if self.pending.is_some() {
            crate::widgets::spinner(ui, 22.);
        }
        let Some(peer) = self.peer.clone() else {
            ui.add_enabled_ui(self.pending.is_none(), |ui| self.join_form(ui, rt, saved));
            return;
        };
        self.show_connected(ui, rt, room, peer);
    }

    fn join_form(&mut self, ui: &mut egui::Ui, rt: &Runtime, saved: &[SavedRoom]) {
        let rhythm = ui.spacing().item_spacing.y;
        ui.spacing_mut().item_spacing.y = 7.;
        let address_label = ui.colored_label(widgets::MUTED, "Room address");
        if widgets::text_field(
            ui,
            "peer-address",
            egui::TextEdit::singleline(&mut self.address)
                .hint_text("https://192.168.1.10:8000")
                .desired_width(ui.available_width()),
            false,
        )
        .labelled_by(address_label.id)
        .changed()
        {
            self.allow_plaintext = false;
            self.offered = None;
        }
        let password_label = ui.colored_label(widgets::MUTED, "Room password · optional");
        widgets::text_field(
            ui,
            "peer-password",
            egui::TextEdit::singleline(&mut self.password)
                .password(true)
                .desired_width(ui.available_width()),
            true,
        )
        .labelled_by(password_label.id);
        ui.spacing_mut().item_spacing.y = rhythm;
        egui::CollapsingHeader::new("Host certificate")
            .open(std::mem::take(&mut self.needs_ca).then_some(true))
            .show(ui, |ui| {
                if widgets::multiline_field(
                    ui,
                    "peer-ca",
                    egui::TextEdit::multiline(&mut self.ca)
                        .hint_text("Public CA certificate (PEM)"),
                )
                .changed()
                {
                    self.offered = None;
                }
            });
        // The approval is needed for any address that is not HTTPS,
        // including a bare host and port, which means plain HTTP.
        let origin = crate::peer::parse_address(&self.address).ok();
        if origin
            .as_ref()
            .is_some_and(|origin| origin.scheme() == "https")
        {
            self.allow_plaintext = false;
        } else {
            widgets::setting_row(ui, &mut self.allow_plaintext, "Allow plain HTTP");
        }
        let mut approved = false;
        if let Some(offered) = &self.offered {
            ui.label(format!("Trust this host for {}?", offered.address));
            ui.weak("Match this fingerprint with the one shown on the host before trusting it.");
            if let Ok(fingerprint) = crate::tls::fingerprint(&offered.ca) {
                ui.label(egui::RichText::new(fingerprint).monospace());
            }
            ui.horizontal_wrapped(|ui| {
                approved = crate::widgets::primary(ui, "Trust and connect", true).clicked();
                if ui.button("Cancel").clicked() {
                    self.offered = None;
                }
            });
        }
        if approved
            || (self.offered.is_none() && crate::widgets::primary(ui, "Connect", true).clicked())
        {
            let address = self.address.clone();
            let password = self.password.clone();
            let ca = if approved {
                self.ca = self
                    .offered
                    .take()
                    .expect("approved a displayed certificate")
                    .ca;
                self.ca.clone()
            } else if self.ca.trim().is_empty() {
                saved
                    .iter()
                    .find(|entry| {
                        origin.as_ref().is_some_and(|origin| {
                            entry.address == origin.as_str().trim_end_matches('/')
                        })
                    })
                    .map_or_else(String::new, |entry| entry.ca.clone())
            } else {
                self.ca.clone()
            };
            let allow_plaintext = self.allow_plaintext;
            self.run(ui.ctx(), rt, async move {
                let peer = match Peer::connect(&address, &password, &ca, allow_plaintext).await {
                    Err(error) if ca.is_empty() && error.is::<crate::peer::UnknownIssuer>() => {
                        let origin = crate::peer::parse_address(&address)?;
                        return Ok(Event::Offered(SavedRoom {
                            address: origin.as_str().trim_end_matches('/').into(),
                            ca: crate::peer::offered_ca(&origin).await?,
                        }));
                    }
                    result => result?,
                };
                let foreground = crate::session::Session::new(false)?;
                let files = peer.files().await?;
                let saved = SavedRoom {
                    address: peer.address().into(),
                    ca,
                };
                Ok(Event::Connected(peer, files, foreground, saved))
            });
        }
    }

    fn show_connected(&mut self, ui: &mut egui::Ui, rt: &Runtime, room: &Shared, peer: Peer) {
        ui.add(egui::Label::new(egui::RichText::new(&self.address).monospace()).wrap());
        widgets::status(
            ui,
            format!("Connected · {}", peer.transport()),
            widgets::PRIMARY,
        );
        if ui
            .add_enabled(self.pending.is_none(), egui::Button::new("Disconnect"))
            .clicked()
        {
            *self = Self {
                ui_id: self.ui_id,
                address: std::mem::take(&mut self.address),
                ca: std::mem::take(&mut self.ca),
                ..Self::default()
            };
            return;
        }
        ui.add_enabled_ui(self.pending.is_none(), |ui| {
            ui.collapsing("Room files", |ui| {
                if ui.button("Refresh list").clicked() {
                    let p = peer.clone();
                    self.run(
                        ui.ctx(),
                        rt,
                        async move { Ok(Event::Files(p.files().await?)) },
                    );
                }
                if let Some(name) = select_file(ui, &self.files, &mut self.remote_page, "Download")
                {
                    let (p, room) = (peer.clone(), room.clone());
                    let generation = room.generation();
                    self.run(ui.ctx(), rt, async move {
                        p.download(room, generation, &name).await?;
                        Ok(Event::Received)
                    });
                }
            });
            ui.collapsing("Send local files", |ui| {
                if let Some(name) = select_file(ui, &room.snapshot(), &mut self.local_page, "Send")
                {
                    if let Some(source) = room.file_with_size(&name) {
                        let p = peer.clone();
                        self.run(ui.ctx(), rt, async move {
                            p.upload(source, &name).await?;
                            Ok(Event::Files(p.files().await?))
                        });
                    } else {
                        self.notice = "Local file was removed".into();
                    }
                }
            });
        });
        ui.separator();
        ui.heading("Room chat");
        widgets::display_name(ui, &mut self.username);
        // This page already has kinetic outer scrolling. A bounded message
        // viewport avoids an unbounded nested scroller burying the composer.
        if widgets::conversation(ui, &self.messages, 240.) {
            self.notice = "Message copied".into();
        }
        if widgets::composer(ui, &mut self.draft, self.pending.is_none(), 72.) {
            let (p, name, msg) = (peer.clone(), self.username.clone(), self.draft.clone());
            self.run(ui.ctx(), rt, async move {
                p.post(&name, &msg).await?;
                Ok(Event::Sent(msg))
            });
        }
        if self.pending_history.is_none()
            && self
                .last_poll
                .is_none_or(|t| t.elapsed() >= Duration::from_secs(3))
        {
            self.last_poll = Some(Instant::now());
            let cursor = self.cursor;
            let (tx, rx) = oneshot::channel();
            self.pending_history = Some(rx);
            let ctx = ui.ctx().clone();
            rt.spawn(async move {
                let _ = tx.send(peer.history(cursor).await);
                ctx.request_repaint();
            });
        }
    }
}

#[cfg(test)]
#[test]
fn restarted_host_reloads_chat_from_the_beginning() {
    let (tx, rx) = oneshot::channel();
    let mut session = Connection {
        cursor: 7,
        messages: vec![Message {
            id: 7,
            username: String::new(),
            time: String::new(),
            message: "Old room".into(),
        }],
        pending_history: Some(rx),
        last_poll: Some(Instant::now()),
        ..Connection::default()
    };
    assert!(tx
        .send(Ok(History {
            total: 2,
            messages: vec![]
        }))
        .is_ok());
    session.poll();
    assert_eq!(session.cursor, 0);
    assert!(session.messages.is_empty() && session.last_poll.is_none());
}

#[cfg(test)]
#[test]
fn saved_rooms_round_trip_and_forget() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("saved-rooms.json");
    assert!(load_rooms(&path)?.is_empty());
    let rooms = [SavedRoom {
        address: "https://192.0.2.1:8000".into(),
        ca: "public certificate".into(),
    }];
    save_rooms(&path, &rooms)?;
    assert!(load_rooms(&path)? == rooms);
    let json: serde_json::Value = serde_json::from_slice(&fs::read(&path)?)?;
    assert_eq!(json[0].as_object().unwrap().len(), 2);
    save_rooms(&path, &[])?;
    assert!(load_rooms(&path)?.is_empty());
    Ok(())
}

fn select_file(
    ui: &mut egui::Ui,
    files: &[Entry],
    page: &mut usize,
    action: &str,
) -> Option<String> {
    const PAGE_SIZE: usize = 32;
    if files.is_empty() {
        *page = 0;
        ui.weak("No shared files");
        return None;
    }
    let pages = files.len().div_ceil(PAGE_SIZE);
    *page = (*page).min(pages - 1);
    if pages > 1 {
        ui.horizontal_wrapped(|ui| widgets::pager(ui, page, pages));
    }
    let start = *page * PAGE_SIZE;
    let mut selected = None;
    for file in &files[start..(start + PAGE_SIZE).min(files.len())] {
        egui::Frame::new()
            .fill(widgets::RAISED)
            .stroke(egui::Stroke::new(1.0_f32, widgets::LINE))
            .corner_radius(10)
            .inner_margin(10)
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    widgets::file_badge(ui, &file.name);
                    ui.vertical(|ui| {
                        ui.set_max_width((ui.available_width() - 104.).max(72.));
                        ui.add(egui::Label::new(egui::RichText::new(&file.name).strong()).wrap());
                        ui.weak(crate::ui::file_size(file.size));
                    });
                    if ui.button(action).clicked() {
                        selected = Some(file.name.clone());
                    }
                });
            });
    }
    selected
}
