use crate::{
    peer::{Peer, TransferControl},
    share::{Entry, History, Message, Shared},
    signal::{self, Glyph},
    widgets,
};
use eframe::egui;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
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
    Sent(String, Option<u64>),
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

struct Transfer {
    direction: &'static str,
    name: String,
    control: TransferControl,
    result: oneshot::Receiver<anyhow::Result<Option<Vec<Entry>>>>,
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
    transfers: Vec<Transfer>,
    notice: String,
    messages: Vec<std::sync::Arc<Message>>,
    outgoing: BTreeSet<u64>,
    draft: String,
    username: String,
    cursor: u64,
    last_poll: Option<Instant>,
}

impl Connection {
    fn cancel_transfers(&mut self) {
        for transfer in self.transfers.drain(..) {
            transfer.control.cancel();
        }
    }
}

pub struct Connections {
    sessions: Vec<Connection>,
    active: usize,
    reveal_active: bool,
    saved: Vec<SavedRoom>,
    saved_path: PathBuf,
    saved_notice: String,
    /// Rooms that announced themselves on this network.
    discovery: Option<crate::discovery::Discovery>,
}

impl Connections {
    pub fn new(dir: &Path, rt: &Runtime, ctx: egui::Context) -> Self {
        let saved_path = dir.join("saved-rooms.json");
        let (saved, mut saved_notice) = match load_rooms(&saved_path) {
            Ok(rooms) => (rooms, String::new()),
            Err(e) => (Vec::new(), format!("Could not load saved rooms: {e}")),
        };
        let discovery = match crate::discovery::Discovery::listen(rt, move || ctx.request_repaint())
        {
            Ok(discovery) => Some(discovery),
            Err(error) => {
                saved_notice = format!("Nearby discovery could not listen on UDP 37771: {error}. You can still join by address.");
                None
            }
        };
        Self {
            sessions: vec![Connection::default()],
            active: 0,
            reveal_active: false,
            saved,
            saved_path,
            saved_notice,
            discovery,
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
        if ui.available_width() >= signal::WIDE {
            signal::split(ui, 452. / 1184., |column, ui| {
                if column == 0 {
                    self.room_controls(ui, rt, room, true);
                } else {
                    self.show_nearby(ui, true);
                    ui.add_space(12.);
                    self.show_saved(ui, true);
                }
            });
        } else {
            self.room_controls(ui, rt, room, false);
            ui.add_space(10.);
            self.show_saved(ui, false);
            ui.add_space(15.);
            self.show_nearby(ui, false);
        }
    }

    fn room_controls(&mut self, ui: &mut egui::Ui, rt: &Runtime, room: &Shared, wide: bool) {
        let width = ui.available_width();
        let reveal_active = std::mem::take(&mut self.reveal_active);
        let mut close = None;
        let switcher = egui::Frame::new()
            .fill(widgets::SWITCHER())
            .stroke(egui::Stroke::new(1.0_f32, widgets::LINE()))
            .inner_margin(egui::Margin::same(4))
            .corner_radius(14)
            .show(ui, |ui| {
                egui::ScrollArea::horizontal()
                    .id_salt("connection-tabs")
                    .auto_shrink([false, true])
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                    .show(ui, |ui| {
                        // The mobile tap-height default is 48pt, but the switcher
                        // uses a 40pt row inside its 50pt frame on both platforms.
                        signal::row(ui, 40., |ui| {
                            ui.spacing_mut().item_spacing.x = 6.;
                            let room_height = 40.;
                            let button_width = if self.sessions.len() == 1 {
                                (width - if wide { 30. } else { 18. }) / 2.
                            } else {
                                117.
                            };
                            for (index, session) in self.sessions.iter_mut().enumerate() {
                                let label = if !session.address.is_empty() {
                                    session.address.as_str()
                                } else {
                                    "New host"
                                };
                                let selected = self.active == index;
                                let size = egui::vec2(button_width, room_height);
                                let id = *session.ui_id.get_or_insert_with(uuid::Uuid::new_v4);
                                let (response, closed) = connection_tab(
                                    ui,
                                    id,
                                    size,
                                    index,
                                    selected,
                                    session.pending.is_none(),
                                );
                                let response = response.on_hover_text(label);
                                if closed {
                                    close = Some(index);
                                }
                                if selected && reveal_active {
                                    response.scroll_to_me(None);
                                }
                                if response.clicked() {
                                    self.active = index;
                                }
                            }
                            let add_width = if self.sessions.len() == 1 {
                                ui.available_width().max(button_width)
                            } else {
                                128.
                            };
                            if add_connection(ui, egui::vec2(add_width, room_height)).clicked() {
                                self.active = self.sessions.len();
                                self.sessions.push(Connection::default());
                                self.reveal_active = true;
                                ui.ctx().request_repaint();
                            }
                        });
                    });
            });
        if let Some(index) = close {
            self.sessions[index].cancel_transfers();
            if self.sessions.len() == 1 {
                self.sessions[index] = Connection::default();
            } else {
                self.sessions.remove(index);
                self.active = self.active.saturating_sub(usize::from(index < self.active));
                self.active = self.active.min(self.sessions.len() - 1);
            }
            self.reveal_active = true;
            ui.ctx().request_repaint();
        }
        if reveal_active {
            // The entry the user tapped can sit below the form on a phone.
            switcher.response.scroll_to_me(Some(egui::Align::Min));
        }
        // Keep saved-room actions after the connection form so their changing
        // height never moves the focused field during a network poll.
        let session = &mut self.sessions[self.active];
        let id = *session.ui_id.get_or_insert_with(uuid::Uuid::new_v4);
        ui.add_space(if wide { 12. } else { 6. });
        let margin = if wide {
            egui::Margin::same(23)
        } else {
            egui::Margin {
                top: 13,
                bottom: 10,
                ..egui::Margin::same(15)
            }
        };
        widgets::card().inner_margin(margin).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.push_id(id, |ui| session.show(ui, rt, room, &self.saved, wide));
        });
    }

    fn show_saved(&mut self, ui: &mut egui::Ui, wide: bool) {
        let spacing = ui.spacing().item_spacing.y;
        if !wide {
            ui.spacing_mut().item_spacing.y = 9.;
        }
        signal::row(ui, if wide { 32. } else { 24. }, |ui| {
            signal::heading(ui, "Saved rooms", if wide { 21. } else { 20. });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add_space(5.);
                ui.label(
                    egui::RichText::new(format!("{} SAVED", self.saved.len()))
                        .font(signal::emphasis(10.))
                        .extra_letter_spacing(0.8)
                        .color(widgets::MUTED()),
                );
            });
        });
        ui.spacing_mut().item_spacing.y = spacing;
        if wide {
            ui.add_space(8.);
        }
        if self.saved.is_empty() {
            widgets::empty_state(ui, "No saved rooms yet", "Rooms you join will appear here.");
        } else {
            let mut open = None;
            let mut forget = None;
            for (index, saved) in self.saved.iter().enumerate() {
                let label = crate::peer::parse_address(&saved.address)
                    .ok()
                    .and_then(|url| url.host_str().map(str::to_owned))
                    .unwrap_or_else(|| saved.address.clone());
                ui.push_id(&saved.address, |ui| {
                    let response = room_row(ui, Glyph::Folder, &label, &saved.address, wide);
                    if response.clicked() {
                        open = Some(saved.clone());
                    }
                    response.context_menu(|ui| {
                        if ui.button("Forget room").clicked() {
                            forget = Some(index);
                            ui.close_menu();
                        }
                    });
                });
            }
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
                self.reveal_active = true;
                ui.ctx().request_repaint();
            }
        }
    }

    fn show_nearby(&mut self, ui: &mut egui::Ui, wide: bool) {
        let hosts = self.discovery.as_ref().and_then(|d| d.hosts());
        let mut chosen = None;
        let spacing = ui.spacing().item_spacing.y;
        if !wide {
            ui.spacing_mut().item_spacing.y = 9.;
        }
        signal::row(ui, if wide { 43. } else { 32. }, |ui| {
            signal::heading(ui, "Nearby rooms", if wide { 23. } else { 20. });
            ui.with_layout(
                egui::Layout::right_to_left(egui::Align::Center),
                |ui| match hosts.as_deref() {
                    Some([]) => widgets::status_pill(ui, "Scanning…", widgets::PRIMARY(), 11., 91.),
                    Some(hosts) => widgets::status_pill(
                        ui,
                        format!("{} found", hosts.len()),
                        widgets::PRIMARY(),
                        11.,
                        91.,
                    ),
                    None => widgets::status_pill(ui, "Unavailable", widgets::MUTED(), 11., 91.),
                },
            );
        });
        ui.spacing_mut().item_spacing.y = spacing;
        if let Some(hosts) = hosts.as_ref().filter(|hosts| !hosts.is_empty()) {
            for host in hosts.iter() {
                ui.push_id(&host.address, |ui| {
                    let detail = if host.quic {
                        format!("{} · HTTP/3", host.address)
                    } else {
                        host.address.clone()
                    };
                    if room_row(ui, Glyph::Wifi, &host.name, &detail, wide).clicked() {
                        chosen = Some(host.address.clone());
                    }
                });
            }
        } else {
            widgets::card()
                .fill(signal::SUBTLE())
                .stroke((1., signal::DISCOVERY_OUTLINE()))
                .corner_radius(14)
                .inner_margin(if wide {
                    egui::Margin::symmetric(23, 17)
                } else {
                    egui::Margin::symmetric(14, 16)
                })
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    signal::row(ui, if wide { 192. } else { 45. }, |ui| {
                        ui.spacing_mut().item_spacing.x = if wide { 20. } else { 13. };
                        signal::glyph(
                            ui,
                            Glyph::Wifi,
                            if wide { 42. } else { 25. },
                            widgets::FOCUS(),
                        );
                        ui.vertical(|ui| {
                            let (title, hint) = if hosts.is_some() {
                                (
                                    "No rooms nearby yet",
                                    "Rooms on your local network will appear here.",
                                )
                            } else {
                                (
                                    "Discovery unavailable",
                                    "You can still join using a room address.",
                                )
                            };
                            ui.spacing_mut().item_spacing.y = 5.;
                            signal::heading(ui, title, if wide { 17. } else { 13. });
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(hint)
                                        .size(if wide { 13. } else { 11. })
                                        .color(widgets::MUTED()),
                                )
                                .wrap(),
                            );
                        });
                    });
                });
        }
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
            self.reveal_active = true;
            ui.ctx().request_repaint();
        }
    }

    pub fn cancel_transfers(&mut self) {
        for session in &mut self.sessions {
            session.cancel_transfers();
        }
    }

    pub fn repaint_after(&self, visible: bool) -> Option<Duration> {
        if !visible {
            return None;
        }
        let session = self.sessions.get(self.active)?;
        if !session.transfers.is_empty() {
            return Some(Duration::from_millis(100));
        }
        session
            .peer
            .is_some()
            .then(|| session)
            .filter(|session| session.pending_history.is_none())
            .map(|session| match session.last_poll {
                Some(last) => Duration::from_secs(3).saturating_sub(last.elapsed()),
                None => Duration::ZERO,
            })
    }
}

fn connection_tab(
    ui: &mut egui::Ui,
    id: uuid::Uuid,
    size: egui::Vec2,
    index: usize,
    selected: bool,
    can_close: bool,
) -> (egui::Response, bool) {
    let (_, rect) = ui.allocate_space(size);
    let label = format!("Room {}", index + 1);
    let mut tab = rect;
    tab.max.x -= 38.;
    let close_rect = egui::Rect::from_min_max(egui::pos2(tab.right(), rect.top()), rect.max);
    let close = ui.interact(
        close_rect,
        ui.make_persistent_id((id, "close-room")),
        if can_close {
            egui::Sense::click()
        } else {
            egui::Sense::hover()
        },
    );
    let close_label = format!("Close {label}");
    close.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, can_close, &close_label)
    });
    let close = if can_close {
        close
            .on_hover_text(&close_label)
            .on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        close.on_hover_text("Wait for the current room operation to finish")
    };
    let response = ui.interact(
        tab,
        ui.make_persistent_id((id, "select-room")),
        egui::Sense::click(),
    );
    let painter = ui.painter().with_clip_rect(rect);
    let color = if selected {
        widgets::PRIMARY()
    } else {
        widgets::INK()
    };
    if selected || response.hovered() || close.hovered() {
        painter.rect(
            rect,
            10,
            if selected {
                widgets::ROOM_PILL()
            } else {
                widgets::RAISED()
            },
            (1., widgets::ROOM_PILL_OUTLINE()),
            egui::StrokeKind::Inside,
        );
    }
    if selected {
        painter.circle_filled(rect.left_center() + egui::vec2(18., 1.), 3., color);
    }
    painter.text(
        rect.left_center() + egui::vec2(if selected { 29. } else { 14. }, 0.),
        egui::Align2::LEFT_CENTER,
        &label,
        signal::emphasis(14.),
        color,
    );
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, selected, &label)
    });
    widgets::focus_ring(ui, &response, 10.);
    let tile = egui::Rect::from_center_size(close.rect.center(), egui::Vec2::splat(26.));
    if close.hovered() && can_close {
        painter.rect_filled(tile, 7, widgets::HOVER());
    }
    Glyph::Close.paint(
        &painter,
        tile.center(),
        17.,
        if can_close { color } else { widgets::MUTED() },
    );
    widgets::focus_ring(ui, &close, 8.);
    (
        response.on_hover_cursor(egui::CursorIcon::PointingHand),
        close.clicked(),
    )
}

fn add_connection(ui: &mut egui::Ui, size: egui::Vec2) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    let painter = ui.painter().with_clip_rect(rect);
    if response.hovered() {
        painter.rect_filled(rect, 10, widgets::RAISED());
    }
    let label = "Connection";
    let font = egui::FontId::proportional(13.);
    let galley = painter.layout_no_wrap(label.into(), font, widgets::MUTED());
    let text_left = rect.center().x + (25. - galley.size().x) / 2.;
    Glyph::Plus.paint(
        &painter,
        egui::pos2(text_left - 15., rect.center().y),
        20.,
        widgets::MUTED(),
    );
    let text_top = rect.center().y - galley.size().y / 2.;
    painter.galley(egui::pos2(text_left, text_top), galley, widgets::MUTED());
    response
        .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "+ Connection"));
    widgets::focus_ring(ui, &response, 10.);
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn room_row(
    ui: &mut egui::Ui,
    glyph: Glyph,
    title: &str,
    detail: &str,
    wide: bool,
) -> egui::Response {
    let height = if wide { 75. } else { 60. };
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), height),
        egui::Sense::click(),
    );
    let painter = ui.painter().with_clip_rect(rect);
    painter.rect(
        rect,
        if wide { 20 } else { 17 },
        if response.hovered() {
            widgets::RAISED()
        } else {
            widgets::SURFACE()
        },
        (1., widgets::LINE()),
        egui::StrokeKind::Inside,
    );
    let tile = egui::Rect::from_center_size(
        rect.left_center() + egui::vec2(if wide { 39. } else { 32. }, 0.),
        egui::Vec2::splat(40.),
    );
    painter.rect_filled(tile, 10, widgets::SELECTED());
    glyph.paint(&painter, tile.center(), 20., widgets::PRIMARY());
    Glyph::Chevron.paint(
        &painter,
        rect.right_center() - egui::vec2(if wide { 31. } else { 24. }, 0.),
        18.,
        widgets::MUTED(),
    );
    let text_inset = if wide { 75. } else { 65. };
    for (text, font, y, color) in [
        (title, signal::emphasis(14.), -9., widgets::INK()),
        (
            detail,
            egui::FontId::proportional(11.),
            11.,
            widgets::MUTED(),
        ),
    ] {
        crate::native_text::single_line(
            &painter,
            rect.left_center() + egui::vec2(text_inset, y),
            egui::Align2::LEFT_CENTER,
            text,
            font,
            color,
            (rect.width() - text_inset - 48.).max(1.),
        );
    }
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, title));
    widgets::focus_ring(ui, &response, if wide { 20. } else { 17. });
    response
        .on_hover_text(detail)
        .on_hover_cursor(egui::CursorIcon::PointingHand)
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

    fn start_transfer(
        &mut self,
        ctx: &egui::Context,
        rt: &Runtime,
        direction: &'static str,
        name: String,
        control: TransferControl,
        work: impl Future<Output = anyhow::Result<Option<Vec<Entry>>>> + Send + 'static,
    ) {
        let (tx, rx) = oneshot::channel();
        self.transfers.push(Transfer {
            direction,
            name,
            control,
            result: rx,
        });
        let ctx = ctx.clone();
        ctx.request_repaint();
        rt.spawn(async move {
            let result = work.await;
            if tx.send(result).is_ok() {
                ctx.request_repaint();
            }
        });
    }

    fn poll(&mut self) -> Option<SavedRoom> {
        let mut index = 0;
        while index < self.transfers.len() {
            let result = match self.transfers[index].result.try_recv() {
                Ok(result) => result,
                Err(oneshot::error::TryRecvError::Empty) => {
                    index += 1;
                    continue;
                }
                Err(oneshot::error::TryRecvError::Closed) => {
                    Err(anyhow::anyhow!("Transfer stopped unexpectedly"))
                }
            };
            let transfer = self.transfers.remove(index);
            match result {
                Ok(Some(files)) => self.files = files,
                Ok(None) => self.notice = "Received in Shared files".into(),
                Err(error) if !transfer.control.cancelled() => {
                    self.notice = format!("{error:#}");
                }
                Err(_) => (),
            }
        }
        if let Some(rx) = self.pending_history.as_mut() {
            match rx.try_recv() {
                Ok(Ok(history)) => {
                    self.pending_history = None;
                    if history.total < self.cursor {
                        // A restarted host answers the old offset with an empty page.
                        self.messages.clear();
                        self.outgoing.clear();
                        self.cursor = 0;
                        self.last_poll = None;
                    } else {
                        self.cursor = history.total;
                        self.messages.extend(history.messages);
                        self.messages
                            .drain(..self.messages.len().saturating_sub(500));
                        if let Some(first) = self.messages.first() {
                            self.outgoing.retain(|id| *id >= first.id);
                        }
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
            Ok(Event::Sent(sent, id)) => {
                self.outgoing.extend(id);
                if self.draft == sent {
                    self.draft.clear();
                }
                self.last_poll = None;
            }
            Err(e) => {
                self.needs_ca = e.is::<crate::peer::UnknownIssuer>();
                self.notice = format!("{e:#}");
            }
        }
        None
    }

    fn show(
        &mut self,
        ui: &mut egui::Ui,
        rt: &Runtime,
        room: &Shared,
        saved: &[SavedRoom],
        wide: bool,
    ) {
        signal::heading(
            ui,
            if self.peer.is_some() {
                "Connected room"
            } else {
                "Join a room"
            },
            if wide { 24. } else { 22. },
        );
        if self.pending.is_some() {
            crate::widgets::spinner(ui, 22.);
        }
        let Some(peer) = self.peer.clone() else {
            ui.add_enabled_ui(self.pending.is_none(), |ui| {
                self.join_form(ui, rt, saved, wide)
            });
            return;
        };
        self.show_connected(ui, rt, room, peer);
    }

    fn join_form(&mut self, ui: &mut egui::Ui, rt: &Runtime, saved: &[SavedRoom], wide: bool) {
        let rhythm = ui.spacing().item_spacing.y;
        let input_height = ui.spacing().interact_size.y;
        ui.add_space(if wide { 16. } else { 4. });
        ui.spacing_mut().item_spacing.y = 7.;
        ui.spacing_mut().interact_size.y = 44.;
        let address_label = ui.label(
            egui::RichText::new("Room address")
                .size(if wide { 13. } else { 12. })
                .color(widgets::MUTED()),
        );
        if widgets::text_field(
            ui,
            "peer-address",
            egui::TextEdit::singleline(&mut self.address)
                .font(egui::FontId::proportional(14.))
                .hint_text(
                    egui::RichText::new("https://192.168.1.10:8000")
                        .size(14.)
                        .color(widgets::MUTED()),
                )
                .desired_width(ui.available_width()),
            false,
        )
        .labelled_by(address_label.id)
        .changed()
        {
            self.allow_plaintext = false;
            self.offered = None;
        }
        ui.add_space(if wide { 17. } else { 4. });
        let password_label = ui.label(
            egui::RichText::new("Password · optional")
                .size(if wide { 13. } else { 12. })
                .color(widgets::MUTED()),
        );
        widgets::text_field(
            ui,
            "peer-password",
            egui::TextEdit::singleline(&mut self.password)
                .font(egui::FontId::proportional(14.))
                .password(true)
                .hint_text(
                    egui::RichText::new("Enter room password")
                        .size(14.)
                        .color(widgets::MUTED()),
                )
                .desired_width(ui.available_width()),
            true,
        )
        .labelled_by(password_label.id);
        ui.spacing_mut().interact_size.y = input_height;
        if wide {
            ui.add_space(10.);
        }
        let needs_ca = std::mem::take(&mut self.needs_ca);
        signal::disclosure(
            ui,
            "Host certificate",
            Some(Glyph::Shield),
            31.,
            if wide { 34. } else { 14. },
            needs_ca,
            |ui| {
                if widgets::certificate_field(ui, &mut self.ca).changed() {
                    self.offered = None;
                }
            },
        );
        ui.spacing_mut().item_spacing.y = rhythm;
        if wide {
            ui.add_space(25.);
        }
        // The approval is needed for any address that is not HTTPS,
        // including a bare host and port, which means plain HTTP.
        let origin = crate::peer::parse_address(&self.address).ok();
        if origin
            .as_ref()
            .is_some_and(|origin| origin.scheme() == "https")
        {
            self.allow_plaintext = false;
        } else if !self.address.trim().is_empty() {
            widgets::setting_row(ui, &mut self.allow_plaintext, "Allow plain HTTP");
        }
        let mut approved = false;
        if let Some(offered) = &self.offered {
            ui.label(format!("Trust this host for {}?", offered.address));
            ui.weak("Match this fingerprint with the one shown on the host before trusting it.");
            if let Ok(fingerprint) = crate::tls::fingerprint(&offered.ca) {
                widgets::certificate_fingerprint(ui, fingerprint);
            }
            ui.horizontal_wrapped(|ui| {
                approved = crate::widgets::primary(ui, "Trust and connect", true).clicked();
                if ui.button("Cancel").clicked() {
                    self.offered = None;
                }
            });
        }
        if approved
            || (self.offered.is_none()
                && signal::action(
                    ui,
                    "Connect",
                    Glyph::Arrow,
                    ui.available_width(),
                    48.,
                    signal::ActionStyle::CenteredPrimary,
                    true,
                )
                .clicked())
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
        widgets::status_pill(
            ui,
            format!("Connected · {}", peer.transport()),
            widgets::PRIMARY(),
            12.,
            91.,
        );
        if !self.transfers.is_empty() {
            ui.add_space(4.);
            let mut cancel = None;
            for (index, transfer) in self.transfers.iter().enumerate() {
                if widgets::transfer_row(
                    ui,
                    transfer.direction,
                    &transfer.name,
                    transfer.control.loaded(),
                    transfer.control.total(),
                    transfer.control.speed(),
                    "Cancel transfer",
                ) {
                    cancel = Some(index);
                }
            }
            if let Some(index) = cancel {
                let transfer = self.transfers.remove(index);
                transfer.control.cancel();
            }
            ui.ctx().request_repaint_after(Duration::from_millis(100));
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
                    let total = self
                        .files
                        .iter()
                        .find(|file| file.name == name)
                        .map_or(0, |file| file.size);
                    let control = TransferControl::new(total);
                    let task_control = control.clone();
                    let (p, room) = (peer.clone(), room.clone());
                    let generation = room.generation();
                    let task_name = name.clone();
                    self.start_transfer(ui.ctx(), rt, "Download", name, control, async move {
                        p.download_with(room, generation, &task_name, Some(task_control))
                            .await?;
                        Ok(None)
                    });
                }
            });
            ui.collapsing("Send local files", |ui| {
                if let Some(name) = select_file(ui, &room.snapshot(), &mut self.local_page, "Send")
                {
                    if let Some((source, size)) = room.file_with_size(&name) {
                        let control = TransferControl::new(size);
                        let task_control = control.clone();
                        let p = peer.clone();
                        let task_name = name.clone();
                        self.start_transfer(ui.ctx(), rt, "Upload", name, control, async move {
                            p.upload_with((source, size), &task_name, Some(task_control))
                                .await?;
                            let files = p.files().await?;
                            Ok(Some(files))
                        });
                    } else {
                        self.notice = "Local file was removed".into();
                    }
                }
            });
        });
        ui.separator();
        widgets::display_name(ui, &mut self.username);
        // This page already has kinetic outer scrolling. A bounded message
        // viewport avoids an unbounded nested scroller burying the composer.
        widgets::conversation(ui, &self.messages, &self.outgoing, 240., false);
        if widgets::composer(ui, &mut self.draft, self.pending.is_none(), 72.) {
            let (p, name, msg) = (peer.clone(), self.username.clone(), self.draft.clone());
            self.run(ui.ctx(), rt, async move {
                let id = p.post(&name, &msg).await?;
                Ok(Event::Sent(msg, id))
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
            sent_at: None,
            message: "Old room".into(),
        }
        .into()],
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
            .fill(widgets::RAISED())
            .stroke(egui::Stroke::new(1.0_f32, widgets::LINE()))
            .corner_radius(10)
            .inner_margin(10)
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    widgets::file_badge(ui, &file.name);
                    ui.vertical(|ui| {
                        ui.set_max_width((ui.available_width() - 104.).max(72.));
                        if crate::native_text::needs_shaping(&file.name) {
                            crate::native_text::label(
                                ui,
                                &file.name,
                                signal::emphasis(13.),
                                widgets::INK(),
                            );
                        } else {
                            ui.add(
                                egui::Label::new(egui::RichText::new(&file.name).strong()).wrap(),
                            );
                        }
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
