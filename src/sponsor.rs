//! Reviewed campaign data; no dependency on a running room, peer credentials or VPN.
use crate::widgets::{icon_button, Icon};
use anyhow::{ensure, Result};
use eframe::egui;
use reqwest::{Client, Url};
use serde::Deserialize;
use std::{
    io::Cursor,
    sync::mpsc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{runtime::Runtime, task::JoinHandle};

const FEED: &str =
    "https://raw.githubusercontent.com/SkillfulElectro/em_webshare/main/sponsors.json";
const MEDIA: &str =
    "https://raw.githubusercontent.com/SkillfulElectro/em_webshare/main/sponsor-media/";
const POLICY: &str = "https://github.com/SkillfulElectro/em_webshare/blob/main/SPONSOR_POLICY.md";
const CONTACT: &str = "https://t.me/mronoob";
const ART: &[u8] = include_bytes!("../branding/sponsor.png");

#[derive(Deserialize)]
struct Feed {
    sponsors: Vec<Campaign>,
}

#[derive(Deserialize)]
struct Campaign {
    id: String,
    title: String,
    destination_url: String,
    #[serde(default)]
    message: String,
    enabled: Option<bool>,
    starts_at: Option<u64>,
    ends_at: Option<u64>,
    icon_url: Option<String>,
    audio_url: Option<String>,
}

fn selected(campaigns: &[Campaign], now: u64) -> Option<usize> {
    let active = campaigns.iter().enumerate().filter(|(_, c)| c.active(now));
    let count = active.clone().count();
    if count == 0 {
        return None;
    }
    active
        .into_iter()
        .nth(((now / 30) % count as u64) as usize)
        .map(|(i, _)| i)
}

fn media_url(value: &str, ext: &str) -> bool {
    value.strip_prefix(MEDIA).is_some_and(|file| {
        (1..=128).contains(&file.len())
            && file.strip_suffix(ext).is_some_and(|name| {
                !name.is_empty()
                    && name
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
            })
    })
}

impl Campaign {
    fn valid(&self) -> bool {
        let text = |s: &str, max| s.len() <= max && !s.chars().any(char::is_control);
        !self.id.is_empty()
            && self.id.len() <= 64
            && self
                .id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
            && !self.title.trim().is_empty()
            && text(&self.title, 96)
            && text(&self.message, 256)
            && self.destination_url.starts_with("https://")
            && text(&self.destination_url, 2048)
            && Url::parse(&self.destination_url).is_ok_and(|u| {
                u.host().is_some() && u.username().is_empty() && u.password().is_none()
            })
            && self.starts_at.zip(self.ends_at).is_none_or(|(a, b)| a <= b)
    }

    fn active(&self, now: u64) -> bool {
        self.enabled != Some(false)
            && self.starts_at.is_none_or(|t| t <= now)
            && self.ends_at.is_none_or(|t| now <= t)
    }
}

async fn bytes(url: &str, limit: usize) -> Result<Vec<u8>> {
    let client = Client::builder()
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(12))
        .build()?;
    let mut response = client.get(url).send().await?;
    ensure!(response.status().is_success(), "Download unavailable");
    let mut buf = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        ensure!(chunk.len() <= limit - buf.len(), "Download is too large");
        buf.extend_from_slice(&chunk);
    }
    Ok(buf)
}

async fn fetch_feed() -> Result<Vec<Campaign>> {
    let feed: Feed = serde_json::from_slice(&bytes(FEED, 128 * 1024).await?)?;
    ensure!(feed.sponsors.len() <= 32, "Too many campaigns");
    Ok(feed.sponsors.into_iter().filter(Campaign::valid).collect())
}

fn image(data: &[u8]) -> Result<egui::ColorImage> {
    ensure!(
        data.len() >= 24 && data.starts_with(b"\x89PNG\r\n\x1a\n") && &data[12..16] == b"IHDR",
        "Expected PNG"
    );
    let w = u32::from_be_bytes(data[16..20].try_into()?);
    let h = u32::from_be_bytes(data[20..24].try_into()?);
    ensure!(
        (1..=1024).contains(&w) && (1..=512).contains(&h),
        "Artwork exceeds size limit"
    );
    let icon = eframe::icon_data::from_png_bytes(data)?;
    Ok(egui::ColorImage::from_rgba_unmultiplied(
        [icon.width as usize, icon.height as usize],
        &icon.rgba,
    ))
}

struct Load<T> {
    result: tokio::sync::oneshot::Receiver<Result<T>>,
    task: JoinHandle<()>,
}
impl<T: Send + 'static> Load<T> {
    fn start(
        rt: &Runtime,
        f: impl std::future::Future<Output = Result<T>> + Send + 'static,
    ) -> Self {
        let (tx, result) = tokio::sync::oneshot::channel();
        let task = rt.spawn(async move {
            let _ = tx.send(f.await);
        });
        Self { result, task }
    }
    fn poll(slot: &mut Option<Self>) -> Option<Result<T>> {
        use tokio::sync::oneshot::error::TryRecvError;
        let result = match slot.as_mut()?.result.try_recv() {
            Ok(value) => value,
            Err(TryRecvError::Empty) => return None,
            Err(error) => Err(error.into()),
        };
        *slot = None;
        Some(result)
    }
}
impl<T> Drop for Load<T> {
    fn drop(&mut self) {
        self.task.abort();
    }
}

struct Playback {
    // Disconnecting this sender stops the output thread even if the UI is destroyed.
    _stop: mpsc::Sender<()>,
    result: mpsc::Receiver<Result<()>>,
}
impl Playback {
    fn start(mp3: Vec<u8>) -> Result<Self> {
        let (stop, stopped) = mpsc::channel();
        let (done, result) = mpsc::channel();
        std::thread::Builder::new()
            .name("sponsor-audio".into())
            .spawn(move || {
                let play = || -> Result<()> {
                    use rodio::Source;
                    let (_stream, handle) = rodio::OutputStream::try_default()?;
                    let sink = rodio::Sink::try_new(&handle)?;
                    if stopped.try_recv() == Err(mpsc::TryRecvError::Disconnected) {
                        return Ok(());
                    }
                    sink.set_volume(0.5);
                    sink.append(
                        rodio::Decoder::new_mp3(Cursor::new(mp3))?
                            .take_duration(Duration::from_secs(30)),
                    );
                    while !sink.empty()
                        && stopped.recv_timeout(Duration::from_millis(40))
                            == Err(mpsc::RecvTimeoutError::Timeout)
                    {}
                    Ok(())
                };
                let _ = done.send(play());
            })?;
        Ok(Self {
            _stop: stop,
            result,
        })
    }
}

pub struct Sponsors {
    fallback: egui::TextureHandle,
    campaigns: Vec<Campaign>,
    current: Option<usize>,
    feed: Option<Load<Vec<Campaign>>>,
    artwork: Option<Load<egui::ColorImage>>,
    texture: Option<egui::TextureHandle>,
    audio: Option<Load<Vec<u8>>>,
    playing: Option<Playback>,
    /// Sound preference, off by default. When on, a sponsor clip plays if the
    /// current campaign has one; otherwise the card simply stays silent.
    sound: bool,
    /// Set once the current clip finished or failed, so it is not fetched again
    /// on every frame.
    audio_done: bool,
    status: &'static str,
}

impl Sponsors {
    pub fn new(ctx: &egui::Context, rt: &Runtime) -> Result<Self> {
        Ok(Self {
            fallback: ctx.load_texture("sponsor-default", image(ART)?, Default::default()),
            campaigns: vec![],
            current: None,
            feed: Some(Load::start(rt, fetch_feed())),
            artwork: None,
            texture: None,
            audio: None,
            playing: None,
            sound: false,
            audio_done: false,
            status: "",
        })
    }

    /// Pauses the current clip; it restarts once the page is visible again.
    pub fn pause(&mut self) {
        self.stop();
    }

    /// Stops any clip without changing the sound preference.
    fn stop(&mut self) {
        self.audio = None;
        self.playing = None;
    }

    /// True while the feed, artwork or audio is loading, or a clip is playing.
    pub fn busy(&self) -> bool {
        self.feed.is_some()
            || self.artwork.is_some()
            || self.audio.is_some()
            || self.playing.is_some()
    }

    fn update(&mut self, ctx: &egui::Context, rt: &Runtime) {
        if let Some(result) = Load::poll(&mut self.feed) {
            self.stop();
            self.current = None;
            self.artwork = None;
            self.texture = None;
            self.status = if result.is_err() {
                "Sponsor list unavailable."
            } else {
                ""
            };
            self.campaigns = result.unwrap_or_default();
        }
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let current = selected(&self.campaigns, now);
        if current != self.current {
            self.stop();
            self.audio_done = false;
            self.texture = None;
            self.status = "";
            self.current = current;
            self.artwork = current
                .and_then(|i| self.campaigns[i].icon_url.clone())
                .filter(|url| media_url(url, ".png"))
                .map(|url| Load::start(rt, async move { image(&bytes(&url, 1024 * 1024).await?) }));
        }
        // Honour the sound preference for the current campaign: start a clip when
        // one is available, and never keep playing when sound is off.
        let audio_url = self
            .current
            .and_then(|i| self.campaigns.get(i))
            .and_then(|c| c.audio_url.clone())
            .filter(|url| media_url(url, ".mp3"));
        if !self.sound {
            self.stop();
        } else if !self.audio_done && self.playing.is_none() && self.audio.is_none() {
            if let Some(url) = audio_url {
                self.audio = Some(Load::start(rt, async move {
                    bytes(&url, 2 * 1024 * 1024).await
                }));
            }
        }
        if let Some(result) = Load::poll(&mut self.artwork) {
            self.texture = result
                .ok()
                .map(|im| ctx.load_texture("sponsor-art", im, Default::default()));
        }
        if let Some(result) = Load::poll(&mut self.audio) {
            match result.and_then(Playback::start) {
                Ok(player) => self.playing = Some(player),
                Err(_) => {
                    // Do not retry a clip that cannot be fetched or decoded.
                    self.audio_done = true;
                    self.status = "Sponsor audio unavailable.";
                }
            }
        }
        if let Some(result) = self.playing.as_ref().and_then(|p| p.result.try_recv().ok()) {
            self.playing = None;
            // The clip is over; it is not looped or downloaded again.
            self.audio_done = true;
            if result.is_err() {
                self.status = "Sponsor audio unavailable.";
            }
        }
    }

    pub fn show(&mut self, ui: &mut egui::Ui, rt: &Runtime) {
        self.update(ui.ctx(), rt);
        let title = self.current.map_or_else(
            || "Sponsor EMWebShare".to_owned(),
            |index| self.campaigns[index].title.clone(),
        );
        let message = self.current.map_or_else(
            || "Support local file sharing and chat. Ask about a placement on Telegram.".to_owned(),
            |index| self.campaigns[index].message.clone(),
        );
        let destination = self
            .current
            .map(|index| self.campaigns[index].destination_url.clone())
            .unwrap_or_else(|| CONTACT.into());
        let audio_url = self
            .current
            .and_then(|index| self.campaigns[index].audio_url.clone())
            .filter(|url| media_url(url, ".mp3"));
        let texture = self.texture.as_ref().unwrap_or(&self.fallback);

        // Reserve final geometry before drawing. Campaign and artwork changes
        // cannot resize this card or move the sharing controls below it.
        let (rect, response) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), 72.), egui::Sense::hover());
        ui.painter().rect(
            rect,
            10.,
            crate::widgets::RAISED,
            (1., crate::widgets::LINE),
            egui::StrokeKind::Inside,
        );

        let mut visit = response;
        ui.scope_builder(egui::UiBuilder::new().max_rect(rect.shrink(10.)), |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.;
                ui.add(
                    egui::Image::new((texture.id(), egui::vec2(72., 40.)))
                        .fit_to_exact_size(egui::vec2(72., 40.)),
                );
                let width = (ui.available_width() - 82.).max(48.);
                ui.allocate_ui_with_layout(
                    egui::vec2(width, 52.),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ui.spacing_mut().item_spacing.y = 1.;
                        ui.add(egui::Label::new(title).truncate());
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(message)
                                    .small()
                                    .color(crate::widgets::MUTED),
                            )
                            .truncate(),
                        );
                        ui.colored_label(
                            crate::widgets::FOCUS,
                            egui::RichText::new("SPONSOR · TAP TO VISIT").small(),
                        );
                    },
                );
                let link_rect = egui::Rect::from_min_max(
                    rect.min,
                    egui::pos2(ui.cursor().right(), rect.bottom()),
                );
                visit = ui.interact(
                    link_rect,
                    ui.id().with("sponsor-link"),
                    egui::Sense::click(),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if icon_button(ui, Icon::Refresh, "Refresh sponsors", true).clicked() {
                        self.stop();
                        self.feed = Some(Load::start(rt, fetch_feed()));
                    }
                    let on = self.sound;
                    if icon_button(
                        ui,
                        Icon::Speaker(on),
                        if on {
                            "Turn sound off"
                        } else {
                            "Turn sound on"
                        },
                        true,
                    )
                    .clicked()
                    {
                        self.sound = !self.sound;
                        self.audio_done = false;
                        if !self.sound {
                            self.stop();
                        } else if audio_url.is_some() {
                            self.playing = None;
                        }
                    }
                });
            });
        });
        if visit.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if visit.clicked() {
            ui.ctx().open_url(egui::OpenUrl::new_tab(destination));
        }
        visit.on_hover_text("Visit sponsor");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_feed_and_schedule_transitions() {
        let empty: Feed = serde_json::from_str(r#"{"sponsors":[]}"#).unwrap();
        assert_eq!(selected(&empty.sponsors, 10), None);
        let feed: Feed = serde_json::from_str(r#"{"sponsors":[
            {"id":"off","enabled":false,"title":"Off","destination_url":"https://example.org"},
            {"id":"one","title":"One","destination_url":"https://example.org","starts_at":10,"ends_at":61},
            {"id":"two","title":"Two","destination_url":"https://example.org","starts_at":10,"ends_at":70}
        ]}"#).unwrap();
        assert!(feed.sponsors.iter().all(Campaign::valid));
        for (now, index) in [
            (9, None),
            (10, Some(1)),
            (30, Some(2)),
            (61, Some(1)),
            (62, Some(2)),
            (71, None),
        ] {
            assert_eq!(selected(&feed.sponsors, now), index);
        }
    }

    #[test]
    fn only_approved_assets_and_bounded_artwork() {
        assert!(media_url(&format!("{MEDIA}voice-01.mp3"), ".mp3"));
        for file in ["../voice.mp3", "a.mp3?x=1", "voice.png", "folder/x.mp3"] {
            assert!(!media_url(&format!("{MEDIA}{file}"), ".mp3"));
        }
        assert!(image(ART).is_ok());
        let mut header = ART[..24].to_owned();
        header[16..20].copy_from_slice(&1025_u32.to_be_bytes());
        assert!(image(&header).is_err());
    }
}
