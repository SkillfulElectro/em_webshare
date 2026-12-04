use crate::{
    peer::{History, Peer},
    share::{Entry, Message, Shared},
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
    Connected(Peer, Vec<Entry>, crate::session::Session, SavedRoom),
    Files(Vec<Entry>),
    History(History),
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
    pub fn new(dir: &Path) -> Self {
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
            discovery: crate::discovery::Discovery::listen().ok(),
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
        ui.horizontal_wrapped(|ui| {
            for (index, session) in self.sessions.iter().enumerate() {
                let label = if !session.address.is_empty() {
                    session.address.as_str()
                } else {
                    "New host"
                };
                ui.selectable_value(&mut self.active, index, format!("Room {}", index + 1))
                    .on_hover_text(label);
            }
            if ui.button("+ Connection").clicked() {
                self.active = self.sessions.len();
                self.sessions.push(Connection::default());
            }
        });
        if self.sessions.len() > 1
            && self.sessions[self.active].pending.is_none()
            && ui.button("Close this connection").clicked()
        {
            self.sessions.remove(self.active);
            self.active = self.active.min(self.sessions.len() - 1);
        }
        // Draw the form before changing-length discovery/saved lists, so they
        // cannot move a focused field while the user is entering text.
        let session = &mut self.sessions[self.active];
        let id = *session.ui_id.get_or_insert_with(uuid::Uuid::new_v4);
        ui.push_id(id, |ui| session.show(ui, rt, room));
        if !self.saved_notice.is_empty() {
            ui.label(&self.saved_notice);
        }
        if self.sessions[self.active].peer.is_none()
            && self.sessions[self.active].pending.is_none()
            && !self.saved.is_empty()
        {
            let mut open = None;
            let mut forget = None;
            ui.collapsing("Saved rooms", |ui| {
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
            if let Some(index) = forget {
                let mut rooms = self.saved.clone();
                rooms.remove(index);
                self.update_saved(rooms);
            }
            if let Some(saved) = open {
                self.active = self.sessions.len();
                self.sessions.push(Connection {
                    address: saved.address,
                    ca: saved.ca,
                    ..Connection::default()
                });
                ui.ctx().request_repaint();
            }
        }
        // A beacon supplies only the address, including the advertised scheme.
        // Each selection starts a separate draft with no credentials or trust.
        if self.sessions[self.active].peer.is_none() {
            let hosts = self
                .discovery
                .as_ref()
                .map(|d| d.hosts())
                .unwrap_or_default();
            if !hosts.is_empty() {
                ui.label("Nearby hosts");
                let mut chosen = None;
                for host in hosts {
                    ui.horizontal_wrapped(|ui| {
                        let label = format!(
                            "{} · {} · {}{}",
                            host.name,
                            host.address,
                            if host.https { "HTTPS" } else { "HTTP" },
                            if host.quic { " · HTTP/3" } else { "" }
                        );
                        if ui
                            .add_enabled(
                                self.sessions[self.active].pending.is_none(),
                                egui::Button::new(label),
                            )
                            .on_hover_text("Start a new connection profile for this host")
                            .clicked()
                        {
                            chosen = Some(host.address.clone());
                        }
                    });
                }
                if let Some(address) = chosen {
                    self.active = self.sessions.len();
                    self.sessions.push(Connection {
                        address,
                        ..Connection::default()
                    });
                    ui.ctx().request_repaint();
                }
            }
        }
    }

    /// Returns the next repaint deadline needed by the visible peer UI. A
    /// pending request shows a spinner, so it animates; an idle connection only
    /// needs its three-second history check.
    pub fn repaint_after(&self, visible: bool) -> Option<Duration> {
        if !visible {
            return None;
        }
        let session = self.sessions.get(self.active)?;
        if session.peer.is_none() {
            return self.discovery.as_ref().map(|_| Duration::from_secs(1));
        }
        let elapsed = session.last_poll.map_or(Duration::ZERO, |t| t.elapsed());
        Some(Duration::from_secs(3).saturating_sub(elapsed))
    }

    pub fn busy(&self) -> bool {
        self.sessions
            .iter()
            .any(|session| session.pending.is_some())
    }
}

impl Connection {
    fn run(
        &mut self,
        rt: &Runtime,
        work: impl Future<Output = anyhow::Result<Event>> + Send + 'static,
    ) {
        let (tx, rx) = oneshot::channel();
        self.pending = Some(rx);
        rt.spawn(async move {
            let _ = tx.send(work.await);
        });
    }

    fn poll(&mut self) -> Option<SavedRoom> {
        let rx = self.pending.as_mut()?;
        let result = match rx.try_recv() {
            Ok(r) => r,
            Err(oneshot::error::TryRecvError::Empty) => return None,
            Err(e) => Err(e.into()),
        };
        self.pending = None;
        match result {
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
            Ok(Event::History(history)) => {
                self.cursor = history.total;
                self.messages.extend(history.messages);
                self.messages
                    .drain(..self.messages.len().saturating_sub(500));
            }
            Ok(Event::Sent(sent)) => {
                if self.draft == sent {
                    self.draft.clear();
                }
                self.notice = "Sent".into();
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

    pub fn show(&mut self, ui: &mut egui::Ui, rt: &Runtime, room: &Shared) {
        crate::widgets::section(
            ui,
            "Peers",
            if self.peer.is_some() {
                "Connected host"
            } else {
                "Join a room"
            },
        );
        if !self.notice.is_empty() {
            ui.label(&self.notice);
        }
        if self.pending.is_some() {
            crate::widgets::spinner(ui, 22.);
        }
        let Some(peer) = self.peer.clone() else {
            ui.label("Enter the address shown on the other device.");
            if widgets::text_field(
                ui,
                "peer-address",
                egui::TextEdit::singleline(&mut self.address)
                    .hint_text("https://192.168.1.10:8000"),
                false,
            )
            .changed()
            {
                self.allow_plaintext = false;
            }
            widgets::text_field(
                ui,
                "peer-password",
                egui::TextEdit::singleline(&mut self.password)
                    .password(true)
                    .hint_text("Host password (if set)"),
                true,
            );
            egui::CollapsingHeader::new("Host certificate")
                .open(std::mem::take(&mut self.needs_ca).then_some(true))
                .show(ui, |ui| {
                    #[cfg(target_os = "android")]
                    if ui.button("Paste certificate").clicked() {
                        match crate::android_host::paste_text() {
                            Ok(Some(text)) => self.ca = text,
                            Ok(None) => self.notice = "No text on the clipboard".into(),
                            Err(e) => self.notice = format!("Clipboard: {e}"),
                        }
                    }
                    widgets::text_field(
                        ui,
                        "peer-ca",
                        egui::TextEdit::multiline(&mut self.ca)
                            .hint_text("Public CA certificate (PEM)"),
                        false,
                    );
                });
            // The approval is needed for any address that is not HTTPS,
            // including a bare host and port, which means plain HTTP.
            if self.address.trim().starts_with("https://") {
                self.allow_plaintext = false;
            } else {
                crate::widgets::switch(ui, &mut self.allow_plaintext, "Allow plain HTTP");
            }
            if crate::widgets::primary(ui, "Connect", self.pending.is_none()).clicked() {
                let (address, password, ca) =
                    (self.address.clone(), self.password.clone(), self.ca.clone());
                let allow_plaintext = self.allow_plaintext;
                self.run(rt, async move {
                    let foreground = crate::session::Session::new(false)?;
                    let peer = Peer::connect(&address, &password, &ca, allow_plaintext).await?;
                    let files = peer.files().await?;
                    let saved = SavedRoom {
                        address: peer.address().into(),
                        ca,
                    };
                    Ok(Event::Connected(peer, files, foreground, saved))
                });
            }
            return;
        };
        ui.monospace(&self.address);
        ui.weak(format!("Transfers use {}", peer.transport()));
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
            ui.collapsing("Files on host", |ui| {
                if ui.button("Refresh list").clicked() {
                    let p = peer.clone();
                    self.run(rt, async move { Ok(Event::Files(p.files().await?)) });
                }
                if let Some(name) = select_file(ui, &self.files, &mut self.remote_page) {
                    let (p, room) = (peer.clone(), room.clone());
                    self.run(rt, async move {
                        p.download(room, &name).await?;
                        Ok(Event::Received)
                    });
                }
            });
            ui.collapsing("Send from Shared files", |ui| {
                if let Some(name) = select_file(ui, &room.snapshot(), &mut self.local_page) {
                    let (p, room) = (peer.clone(), room.clone());
                    self.run(rt, async move {
                        p.upload(room, &name).await?;
                        Ok(Event::Files(p.files().await?))
                    });
                }
            });
        });
        ui.separator();
        widgets::section(ui, "Peers", "Host chat");
        let composer = 132.;
        let height = (ui.available_height() - composer).max(120.);
        let messages = &self.messages;
        egui::ScrollArea::vertical()
            .id_salt("host-conversation")
            .max_height(height)
            .auto_shrink([false, true])
            .stick_to_bottom(true)
            .show(ui, |ui| {
                if messages.is_empty() {
                    ui.weak("No messages yet. Start the conversation below.");
                }
                for msg in messages {
                    widgets::bubble(ui, msg);
                }
            });
        if widgets::composer(
            ui,
            &mut self.username,
            &mut self.draft,
            self.pending.is_none(),
        ) {
            let (p, name, msg) = (peer.clone(), self.username.clone(), self.draft.clone());
            self.run(rt, async move {
                p.post(&name, &msg).await?;
                Ok(Event::Sent(msg))
            });
        }
        if self.pending.is_none()
            && self
                .last_poll
                .is_none_or(|t| t.elapsed() >= Duration::from_secs(3))
        {
            self.last_poll = Some(Instant::now());
            let cursor = self.cursor;
            self.run(rt, async move {
                Ok(Event::History(peer.history(cursor).await?))
            });
        }
    }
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

fn select_file(ui: &mut egui::Ui, files: &[Entry], page: &mut usize) -> Option<String> {
    const PAGE_SIZE: usize = 32;
    if files.is_empty() {
        *page = 0;
        ui.weak("No shared files");
        return None;
    }
    let pages = files.len().div_ceil(PAGE_SIZE);
    *page = (*page).min(pages - 1);
    if pages > 1 {
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(*page > 0, egui::Button::new("Previous"))
                .clicked()
            {
                *page -= 1;
            }
            ui.label(format!("{} / {pages}", *page + 1));
            if ui
                .add_enabled(*page + 1 < pages, egui::Button::new("Next"))
                .clicked()
            {
                *page += 1;
            }
        });
    }
    let start = *page * PAGE_SIZE;
    let mut selected = None;
    for file in &files[start..(start + PAGE_SIZE).min(files.len())] {
        if ui.button(file.name.as_str()).clicked() {
            selected = Some(file.name.clone());
        }
    }
    selected
}
