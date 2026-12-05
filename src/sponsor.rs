//! Reviewed campaign data; no dependency on a running room, peer credentials or VPN.
use crate::widgets::{icon_button_at, Icon};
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

fn elide(painter: &egui::Painter, text: &str, size: f32, width: f32) -> String {
    crate::widgets::elide_text(painter, text, size, width)
}

/// The exact height one line of `size` occupies, measured with the real font.
/// Rows derived from it can never overlap, whatever the platform's fallback
/// font reports as its line height.
fn line_height(painter: &egui::Painter, size: f32) -> f32 {
    painter
        .layout_no_wrap(
            "Agjy".to_owned(),
            egui::FontId::proportional(size),
            egui::Color32::WHITE,
        )
        .size()
        .y
}

/// Wraps `text` into at most `rows` lines that fit `width`, ending with an
/// ellipsis when words are left over. Measuring with the real font keeps the
/// result exact on every platform, so a fixed-height row never clips it.
fn wrap_lines(
    painter: &egui::Painter,
    text: &str,
    size: f32,
    width: f32,
    rows: usize,
) -> Vec<String> {
    let rows = rows.max(1);
    let font = egui::FontId::proportional(size);
    let measure = |s: &str| {
        painter
            .layout_no_wrap(s.to_owned(), font.clone(), egui::Color32::WHITE)
            .size()
            .x
    };
    let mut lines: Vec<String> = Vec::new();
    let mut current = String::new();
    for word in text.split_whitespace() {
        let candidate = if current.is_empty() {
            word.to_owned()
        } else {
            format!("{current} {word}")
        };
        if current.is_empty() || measure(&candidate) <= width {
            current = candidate;
        } else {
            lines.push(std::mem::take(&mut current));
            current = word.to_owned();
        }
    }
    if !current.is_empty() {
        lines.push(current);
    }
    if lines.len() <= rows {
        return lines
            .iter()
            .map(|line| elide(painter, line, size, width))
            .collect();
    }
    // Everything after the last visible row is summarised by the ellipsis.
    let mut kept: Vec<String> = lines
        .drain(..rows - 1)
        .map(|line| elide(painter, &line, size, width))
        .collect();
    kept.push(elide(painter, &lines.join(" "), size, width));
    kept
}

/// Type scales the sponsor card may use, largest first.
fn type_scales(narrow: bool) -> [(f32, f32, f32); 3] {
    if narrow {
        [(13., 11.5, 10.), (12., 11., 9.5), (11.5, 10.5, 9.)]
    } else {
        [(15., 13., 10.5), (14., 12., 10.), (13., 11.5, 10.)]
    }
}

/// Chooses the largest type scale whose three rows fit in `budget`, measuring
/// each candidate with `line_height`. The returned total is the exact height
/// the card will use, so the fit check and the layout cannot disagree.
fn fit_scale(
    narrow: bool,
    message_rows: usize,
    budget: f32,
    mut line_height: impl FnMut(f32) -> f32,
) -> (f32, f32, f32, f32) {
    let mut chosen = None;
    for (body, small, eyebrow) in type_scales(narrow) {
        let body_row = line_height(body) + 2.;
        let small_row = line_height(small) + 2.;
        let eyebrow_row = line_height(eyebrow) + 2.;
        let total = body_row + small_row * message_rows as f32 + eyebrow_row;
        chosen = Some((body, small, eyebrow, total));
        if total <= budget {
            break;
        }
    }
    // The scale list is never empty, but stay total anyway.
    chosen.unwrap_or((15., 13., 10.5, 0.))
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

    /// True only while data is in flight: the feed, artwork or audio. Playback
    /// is deliberately excluded so a clip cannot keep the UI repainting.
    pub fn loading(&self) -> bool {
        self.feed.is_some() || self.artwork.is_some() || self.audio.is_some()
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
        let texture = self.texture.as_ref().unwrap_or(&self.fallback).id();

        // Fixed geometry for every campaign. Text is measured and wrapped by
        // the card itself instead of a child UI, so it can never be clipped,
        // overflow its row, or push a control out of place.
        let narrow = ui.available_width() < 380.;
        let height = if narrow { 92. } else { 76. };
        let (rect, _) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), height),
            egui::Sense::hover(),
        );
        // Narrow phones keep room for text by shrinking the artwork and the
        // two controls, never by pushing text under them.
        let pad = 8.;
        let inner = rect.shrink(pad);
        let art_size = if narrow {
            egui::vec2(44., 30.)
        } else {
            egui::vec2(72., 40.)
        };
        let art_rect = egui::Rect::from_min_size(
            egui::pos2(inner.left(), inner.center().y - art_size.y / 2.),
            art_size,
        );
        let control = if narrow { 32. } else { 36. };
        let gap = 4.;
        let refresh_rect = egui::Rect::from_min_size(
            egui::pos2(inner.right() - control, inner.center().y - control / 2.),
            egui::vec2(control, control),
        );
        let sound_rect = refresh_rect.translate(egui::vec2(-(control + gap), 0.));
        let link_rect =
            egui::Rect::from_min_max(rect.min, egui::pos2(sound_rect.left() - 4., rect.bottom()));

        // Register interactions before painting so the visuals below reflect
        // this frame's hover and press state without an extra repaint.
        let visit = ui.interact(
            link_rect,
            ui.id().with("sponsor-link"),
            egui::Sense::click(),
        );
        let on = self.sound;
        let sound = icon_button_at(
            ui,
            sound_rect,
            "sponsor-sound",
            if on {
                "Turn sound off"
            } else {
                "Turn sound on"
            },
            true,
        );
        let refresh = icon_button_at(
            ui,
            refresh_rect,
            "sponsor-refresh",
            "Refresh sponsors",
            true,
        );

        let painter = ui.painter().clone();
        painter.rect(
            rect,
            10.,
            crate::widgets::SURFACE,
            (1.0_f32, crate::widgets::LINE),
            egui::StrokeKind::Inside,
        );
        // The card keeps one fill, and the link area brightens on hover. That
        // way the two icon tiles (lighter than the card) stay visible in every
        // state instead of blending into a hovered background.
        if visit.hovered() {
            painter.rect_filled(link_rect.shrink(2.), 8., crate::widgets::RAISED);
        }
        painter.image(
            texture,
            art_rect,
            egui::Rect::from_min_max(egui::pos2(0., 0.), egui::pos2(1., 1.)),
            egui::Color32::WHITE,
        );
        crate::widgets::paint_icon_button(ui, sound_rect, &sound, Icon::Speaker(on), true);
        crate::widgets::paint_icon_button(ui, refresh_rect, &refresh, Icon::Refresh, true);

        let text_left = art_rect.right() + if narrow { 8. } else { 12. };
        let text_width = (sound_rect.left() - 8. - text_left).max(24.);
        // Each block owns a fixed slot: the title on one row, the message on
        // one or two, then the call to action. Slots are reserved up front, so
        // a long campaign name shortens the title instead of moving anything.
        // Rows use the font's own measured line height plus a little air, so
        // two lines can never overlap on any platform.
        let message_rows = if narrow { 2 } else { 1 };
        // Pick the largest type scale that measurably fits the card. A platform
        // whose fallback font is taller than expected steps down instead of
        // pushing text outside the rounded background.
        let (body_size, small_size, eyebrow_size, total) =
            fit_scale(narrow, message_rows, inner.height(), |size| {
                line_height(&painter, size)
            });
        let body_row = line_height(&painter, body_size) + 2.;
        let small_row = line_height(&painter, small_size) + 2.;
        let label = if self.status.is_empty() {
            if narrow {
                "SPONSOR · VISIT"
            } else {
                "SPONSOR · TAP TO VISIT"
            }
        } else {
            self.status
        };
        let title_y = inner.center().y - total / 2.;
        let message_y = title_y + body_row;
        let eyebrow_y = message_y + small_row * message_rows as f32;
        painter.text(
            egui::pos2(text_left, title_y),
            egui::Align2::LEFT_TOP,
            elide(&painter, &title, body_size, text_width),
            egui::FontId::proportional(body_size),
            crate::widgets::INK,
        );
        for (index, line) in wrap_lines(&painter, &message, small_size, text_width, message_rows)
            .into_iter()
            .enumerate()
        {
            painter.text(
                egui::pos2(text_left, message_y + small_row * index as f32),
                egui::Align2::LEFT_TOP,
                line,
                egui::FontId::proportional(small_size),
                crate::widgets::MUTED,
            );
        }
        painter.text(
            egui::pos2(text_left, eyebrow_y),
            egui::Align2::LEFT_TOP,
            elide(&painter, label, eyebrow_size, text_width),
            egui::FontId::proportional(eyebrow_size),
            if self.status.is_empty() {
                crate::widgets::FOCUS
            } else {
                crate::widgets::WARNING
            },
        );

        if visit.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if sound.clicked() {
            self.sound = !self.sound;
            self.audio_done = false;
            if !self.sound {
                self.stop();
            } else if audio_url.is_some() {
                self.playing = None;
            }
        }
        if refresh.clicked() {
            self.stop();
            self.feed = Some(Load::start(rt, fetch_feed()));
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

    /// The chosen scale must fit the card, and a font too tall to fit steps
    /// down to the smallest scale instead of drawing outside the card.
    #[test]
    fn sponsor_scale_steps_down_to_fit_the_card() {
        // A normal font: the largest desktop scale fits comfortably.
        let normal = |size: f32| size * 1.25;
        let (body, _, _, total) = fit_scale(false, 1, 60., normal);
        assert_eq!(body, 15.);
        assert!(total <= 60., "normal total {total}");
        // A phone card uses two message lines from its own scale list.
        let (body, small, _, total) = fit_scale(true, 2, 76., normal);
        assert_eq!((body, small), (13., 11.5));
        assert!(total <= 76., "narrow total {total}");
        // A font so tall that nothing fits falls back to the smallest scale,
        // which is still the safest thing to draw.
        let (body, small, eyebrow, _) = fit_scale(true, 2, 1., |size| size * 2.5);
        assert_eq!((body, small, eyebrow), (11.5, 10.5, 9.));
    }

    /// The card has a fixed height, so every line it draws must be measured to
    /// fit. This guards against text being clipped on a narrow phone.
    #[test]
    fn campaign_text_always_fits_its_reserved_rows() {
        let ctx = egui::Context::default();
        let mut checked = false;
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(360., 720.),
                )),
                ..Default::default()
            },
            |ctx| {
                let painter = ctx.layer_painter(egui::LayerId::background());
                let title = "A rather long campaign title that could never fit on one row";
                let message =
                    "Support local file sharing and chat. Ask about a placement on Telegram.";
                for width in [80., 140., 260., 420.] {
                    for size in [11.5, 13., 15.] {
                        let font = egui::FontId::proportional(size);
                        let fitted = crate::widgets::elide_text(&painter, title, size, width);
                        let measured = painter
                            .layout_no_wrap(fitted, font, egui::Color32::WHITE)
                            .size()
                            .x;
                        assert!(measured <= width, "title overflowed {width}pt");
                    }
                    for rows in [1, 2] {
                        for size in [11.5, 13.] {
                            let lines = wrap_lines(&painter, message, size, width, rows);
                            assert!(lines.len() <= rows, "message used {} rows", lines.len());
                            let font = egui::FontId::proportional(size);
                            for line in lines {
                                let measured = painter
                                    .layout_no_wrap(line, font.clone(), egui::Color32::WHITE)
                                    .size()
                                    .x;
                                assert!(measured <= width, "message line overflowed {width}pt");
                            }
                        }
                    }
                }
                checked = true;
            },
        );
        assert!(checked);
    }
}
