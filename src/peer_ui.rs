use crate::{
    peer::{History, Peer},
    share::{Entry, Message, Shared},
    widgets,
};
use eframe::egui;
use std::{
    future::Future,
    time::{Duration, Instant},
};
use tokio::{runtime::Runtime, sync::oneshot};

enum Event {
    Connected(Peer, Vec<Entry>, crate::session::Session),
    Files(Vec<Entry>),
    History(History),
    Sent(String),
    Received,
}

#[derive(Default)]
pub struct Connection {
    address: String,
    password: String,
    ca: String,
    ca_fingerprint: String,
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
    /// Rooms that announced themselves on this network.
    discovery: Option<crate::discovery::Discovery>,
}

impl Default for Connections {
    fn default() -> Self {
        Self {
            sessions: vec![Connection::default()],
            active: 0,
            discovery: crate::discovery::Discovery::listen().ok(),
        }
    }
}

impl Connections {
    pub fn show(&mut self, ui: &mut egui::Ui, rt: &Runtime, room: &Shared) {
        for session in &mut self.sessions {
            session.poll();
        }
        ui.horizontal_wrapped(|ui| {
            for (index, session) in self.sessions.iter().enumerate() {
                let label = if session.peer.is_some() {
                    session.address.as_str()
                } else {
                    "New host"
                };
                ui.selectable_value(&mut self.active, index, format!("{} · {label}", index + 1));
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
        // Nearby rooms come from beacons on the local network. Picking one
        // fills the address and the matching HTTPS approval; the room password,
        // if any, is still typed. Transfers use HTTP/3 automatically when the
        // host offers it, which the beacon shows.
        if self.sessions[self.active].peer.is_none() {
            let hosts = self
                .discovery
                .as_ref()
                .map(|d| d.hosts())
                .unwrap_or_default();
            if !hosts.is_empty() {
                ui.label("Nearby hosts");
                let mut chosen: Option<crate::discovery::Host> = None;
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
                            .on_hover_text("Use this host's address")
                            .clicked()
                        {
                            chosen = Some(host);
                        }
                    });
                }
                if let Some(host) = chosen {
                    let session = &mut self.sessions[self.active];
                    session.address = host.address;
                    // A plain room still needs the explicit approval, and a
                    // nearby host counts as that choice.
                    session.allow_plaintext = !host.https;
                }
            }
        }
        ui.push_id(self.active, |ui| {
            self.sessions[self.active].show(ui, rt, room)
        });
    }

    /// Returns the next repaint deadline needed by the visible peer UI. A
    /// pending request shows a spinner, so it animates; an idle connection only
    /// needs its three-second history check.
    pub const FRAME: Duration = Duration::from_millis(16);

    pub fn repaint_after(&self, visible: bool) -> Option<Duration> {
        if !visible {
            return None;
        }
        let session = self.sessions.get(self.active)?;
        if session.pending.is_some() {
            return Some(Self::FRAME);
        }
        session.peer.as_ref()?;
        let elapsed = session.last_poll.map_or(Duration::ZERO, |t| t.elapsed());
        Some(Duration::from_secs(3).saturating_sub(elapsed))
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

    fn poll(&mut self) {
        let Some(rx) = self.pending.as_mut() else {
            return;
        };
        let result = match rx.try_recv() {
            Ok(r) => r,
            Err(oneshot::error::TryRecvError::Empty) => return,
            Err(e) => Err(e.into()),
        };
        self.pending = None;
        match result {
            Ok(Event::Connected(peer, files, foreground)) => {
                self.peer = Some(peer);
                self.foreground = Some(foreground);
                self.files = files;
                self.notice = "Connected".into();
                self.password.clear();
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
            Err(e) => self.notice = format!("{e:#}"),
        }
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
            ui.add(
                egui::TextEdit::singleline(&mut self.address)
                    .hint_text("https://192.168.1.10:8000"),
            );
            ui.add(
                egui::TextEdit::singleline(&mut self.password)
                    .password(true)
                    .hint_text("Host password (if set)"),
            );
            ui.collapsing("Trust a private HTTPS certificate", |ui| {
                ui.label(
                    "Paste the host’s public CA certificate after verifying it with the host.",
                );
                if ui.text_edit_multiline(&mut self.ca).changed() {
                    self.ca_fingerprint =
                        crate::tls::fingerprint(&self.ca).unwrap_or_else(|e| e.to_string());
                }
                if !self.ca.trim().is_empty() {
                    ui.label("Compare this SHA-256 fingerprint with the host screen:");
                    ui.monospace(&self.ca_fingerprint);
                }
            });
            // The approval is needed for any address that is not HTTPS,
            // including a bare host and port, which means plain HTTP.
            if self.address.trim().starts_with("https://") {
                self.allow_plaintext = false;
            } else {
                crate::widgets::switch(
                    ui,
                    &mut self.allow_plaintext,
                    "Allow unencrypted HTTP for this connection",
                );
            }
            if crate::widgets::primary(ui, "Connect", self.pending.is_none()).clicked() {
                let (address, password, ca) =
                    (self.address.clone(), self.password.clone(), self.ca.clone());
                let allow_plaintext = self.allow_plaintext;
                self.run(rt, async move {
                    let foreground = crate::session::Session::new(false)?;
                    let peer = Peer::connect(&address, &password, &ca, allow_plaintext).await?;
                    let files = peer.files().await?;
                    Ok(Event::Connected(peer, files, foreground))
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
            *self = Self::default();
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
