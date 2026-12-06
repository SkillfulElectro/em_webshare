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
    background_url: Option<String>,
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

fn next_change(campaigns: &[Campaign], now: u64) -> Option<u64> {
    let scheduled = campaigns
        .iter()
        .filter(|c| c.enabled != Some(false))
        .flat_map(|c| [c.starts_at, c.ends_at.and_then(|end| end.checked_add(1))])
        .flatten()
        .filter(|&time| time > now)
        .min();
    let rotation = (campaigns.iter().filter(|c| c.active(now)).count() > 1)
        .then(|| now.saturating_add(30 - now % 30));
    scheduled.into_iter().chain(rotation).min()
}

fn elide(painter: &egui::Painter, text: &str, size: f32, width: f32) -> String {
    crate::widgets::elide_text(painter, text, size, width)
}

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
    let mut kept: Vec<String> = lines
        .drain(..rows - 1)
        .map(|line| elide(painter, &line, size, width))
        .collect();
    kept.push(elide(painter, &lines.join(" "), size, width));
    kept
}

fn type_scales(narrow: bool) -> [(f32, f32, f32); 3] {
    if narrow {
        [(13., 11.5, 10.), (12., 11., 9.5), (11.5, 10.5, 9.)]
    } else {
        [(15., 13., 10.5), (14., 12., 10.), (13., 11.5, 10.)]
    }
}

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

/// Center crop to fill the card without stretching the artwork.
fn cover_uv(size: egui::Vec2, target: egui::Vec2) -> egui::Rect {
    let scale = (target.x / size.x).max(target.y / size.y);
    let fitted = size * scale;
    let span = egui::vec2(target.x / fitted.x, target.y / fitted.y);
    egui::Rect::from_center_size(egui::pos2(0.5, 0.5), span)
}

struct Load<T> {
    result: tokio::sync::oneshot::Receiver<Result<T>>,
    task: JoinHandle<()>,
}
impl<T: Send + 'static> Load<T> {
    fn start(
        ctx: &egui::Context,
        rt: &Runtime,
        f: impl std::future::Future<Output = Result<T>> + Send + 'static,
    ) -> Self {
        let (tx, result) = tokio::sync::oneshot::channel();
        let ctx = ctx.clone();
        let task = rt.spawn(async move {
            if tx.send(f.await).is_ok() {
                ctx.request_repaint();
            }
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

#[derive(Default)]
struct Artwork {
    pending: Option<Load<egui::ColorImage>>,
    texture: Option<egui::TextureHandle>,
}

impl Artwork {
    fn select(&mut self, ctx: &egui::Context, rt: &Runtime, url: Option<&str>) {
        self.texture = None;
        self.pending = url.filter(|url| media_url(url, ".png")).map(|url| {
            let url = url.to_owned();
            Load::start(
                ctx,
                rt,
                async move { image(&bytes(&url, 1024 * 1024).await?) },
            )
        });
    }

    fn update(&mut self, ctx: &egui::Context, name: &str) {
        if let Some(Ok(image)) = Load::poll(&mut self.pending) {
            self.texture = Some(ctx.load_texture(name, image, Default::default()));
        }
    }
}

struct Playback {
    // Disconnecting this sender stops the output thread even if the UI is destroyed.
    _stop: mpsc::Sender<()>,
    result: mpsc::Receiver<Result<()>>,
}
impl Playback {
    fn start(ctx: egui::Context, mp3: Vec<u8>) -> Result<Self> {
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
                if done.send(play()).is_ok() {
                    ctx.request_repaint();
                }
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
    artwork: Artwork,
    background: Artwork,
    audio: Option<Load<Vec<u8>>>,
    playing: Option<Playback>,
    sound: bool,
    audio_done: bool,
    status: &'static str,
}

impl Sponsors {
    pub fn new(ctx: &egui::Context, rt: &Runtime) -> Result<Self> {
        Ok(Self {
            fallback: ctx.load_texture("sponsor-default", image(ART)?, Default::default()),
            campaigns: vec![],
            current: None,
            feed: Some(Load::start(ctx, rt, fetch_feed())),
            artwork: Artwork::default(),
            background: Artwork::default(),
            audio: None,
            playing: None,
            sound: false,
            audio_done: false,
            status: "",
        })
    }

    pub fn pause(&mut self) {
        self.stop();
    }

    fn stop(&mut self) {
        self.audio = None;
        self.playing = None;
    }

    fn update(&mut self, ctx: &egui::Context, rt: &Runtime) {
        if let Some(result) = Load::poll(&mut self.feed) {
            match result {
                Ok(campaigns) => {
                    self.stop();
                    self.current = None;
                    self.artwork = Artwork::default();
                    self.background = Artwork::default();
                    self.campaigns = campaigns;
                    self.status = "";
                }
                Err(_) => self.status = "Sponsor list unavailable.",
            }
        }
        let elapsed = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        let now = elapsed.as_secs();
        if let Some(next) = next_change(&self.campaigns, now) {
            let delay = Duration::from_secs(next).saturating_sub(elapsed);
            ctx.request_repaint_after(delay.min(Duration::from_secs(24 * 60 * 60)));
        }
        let current = selected(&self.campaigns, now);
        if current != self.current {
            self.stop();
            self.audio_done = false;
            self.status = "";
            self.current = current;
            let campaign = current.map(|i| &self.campaigns[i]);
            self.artwork
                .select(ctx, rt, campaign.and_then(|c| c.icon_url.as_deref()));
            self.background
                .select(ctx, rt, campaign.and_then(|c| c.background_url.as_deref()));
        }
        let audio_url = self
            .current
            .and_then(|i| self.campaigns.get(i))
            .and_then(|c| c.audio_url.clone())
            .filter(|url| media_url(url, ".mp3"));
        if !self.sound || !ctx.input(|input| input.focused) {
            self.stop();
        } else if self.feed.is_none()
            && !self.audio_done
            && self.playing.is_none()
            && self.audio.is_none()
        {
            if let Some(url) = audio_url {
                self.audio = Some(Load::start(ctx, rt, async move {
                    bytes(&url, 2 * 1024 * 1024).await
                }));
            }
        }
        self.artwork.update(ctx, "sponsor-art");
        self.background.update(ctx, "sponsor-background");
        if let Some(result) = Load::poll(&mut self.audio) {
            match result.and_then(|mp3| Playback::start(ctx.clone(), mp3)) {
                Ok(player) => self.playing = Some(player),
                Err(_) => {
                    self.audio_done = true;
                    self.status = "Sponsor audio unavailable.";
                }
            }
        }
        if let Some(result) = self.playing.as_ref().and_then(|p| p.result.try_recv().ok()) {
            self.playing = None;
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
            || "Contact us on Telegram.".to_owned(),
            |index| self.campaigns[index].message.clone(),
        );
        let destination = self
            .current
            .map(|index| self.campaigns[index].destination_url.clone())
            .unwrap_or_else(|| CONTACT.into());
        let texture = self.artwork.texture.as_ref().unwrap_or(&self.fallback).id();

        let width = ui.available_width();
        let narrow = width < 380.;
        // Keep a generous touch target around the smaller painted tile.
        let control = if cfg!(target_os = "android") {
            44.
        } else {
            32.
        };
        let stacked = width < 300.;
        let pad = 8.;
        let gap = 4.;
        let height = if stacked {
            2. * (control + pad) + gap
        } else if narrow {
            92.
        } else {
            76.
        };
        let (rect, _) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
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
        let refresh_rect = egui::Rect::from_min_size(
            egui::pos2(
                inner.right() - control,
                if stacked {
                    inner.bottom() - control
                } else {
                    inner.center().y - control / 2.
                },
            ),
            egui::vec2(control, control),
        );
        let step = control + gap;
        let sound_rect = refresh_rect.translate(if stacked {
            egui::vec2(0., -step)
        } else {
            egui::vec2(-step, 0.)
        });
        let link_rect =
            egui::Rect::from_min_max(rect.min, egui::pos2(sound_rect.left() - 4., rect.bottom()));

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
            self.feed.is_none(),
        );
        let refresh = icon_button_at(
            ui,
            refresh_rect,
            "sponsor-refresh",
            "Refresh sponsors",
            self.feed.is_none(),
        );

        let painter = ui.painter().clone();
        let text_left = art_rect.right() + if narrow { 8. } else { 12. };
        let background = self
            .background
            .texture
            .as_ref()
            .filter(|_| rect.is_positive());
        painter.rect_filled(rect, 12., crate::widgets::SURFACE);
        if let Some(background) = background {
            let uv = cover_uv(background.size_vec2(), rect.size());
            // Keep the image visible around the link and controls, then dim
            // the copy area separately so even bright artwork is readable.
            painter.add(
                egui::epaint::RectShape::filled(rect, 12., egui::Color32::from_white_alpha(92))
                    .with_texture(background.id(), uv),
            );
            painter.rect_filled(
                egui::Rect::from_min_max(
                    egui::pos2(text_left - 4., inner.top()),
                    egui::pos2(link_rect.right(), inner.bottom()),
                ),
                8.,
                crate::widgets::SURFACE.gamma_multiply(0.75),
            );
        }
        painter.rect_stroke(
            rect,
            12.,
            (1., crate::widgets::LINE),
            egui::StrokeKind::Inside,
        );
        if visit.hovered() {
            let hover = if background.is_some() {
                crate::widgets::RAISED.gamma_multiply(0.35)
            } else {
                crate::widgets::RAISED
            };
            painter.rect_filled(link_rect.shrink(2.), 8., hover);
        }
        visit.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Link, true, &title));
        crate::widgets::focus_ring(ui, &visit, 8.);
        painter.rect_filled(art_rect, 6., crate::widgets::CANVAS);
        painter.add(
            egui::epaint::RectShape::filled(art_rect, 6., egui::Color32::WHITE).with_texture(
                texture,
                egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
            ),
        );
        let ready = self.feed.is_none();
        let inset = (control - 28.) / 2.;
        crate::widgets::paint_icon_button(
            ui,
            sound_rect.shrink(inset),
            &sound,
            Icon::Speaker(on),
            ready,
        );
        crate::widgets::paint_icon_button(
            ui,
            refresh_rect.shrink(inset),
            &refresh,
            Icon::Refresh,
            ready,
        );

        let text_width = (sound_rect.left() - 8. - text_left).max(24.);
        let message_rows = if narrow { 2 } else { 1 };
        let (body_size, small_size, eyebrow_size, total) =
            fit_scale(narrow, message_rows, inner.height(), |size| {
                line_height(&painter, size)
            });
        let body_row = line_height(&painter, body_size) + 2.;
        let small_row = line_height(&painter, small_size) + 2.;
        let label = if self.feed.is_some() {
            "REFRESHING…"
        } else if self.status.is_empty() {
            "VISIT ↗"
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
            }
            ui.ctx().request_repaint();
        }
        if refresh.clicked() {
            self.stop();
            self.feed = Some(Load::start(ui.ctx(), rt, fetch_feed()));
            ui.ctx().request_repaint();
        }
        if visit.clicked() {
            ui.ctx().open_url(egui::OpenUrl::new_tab(destination));
        }
        visit.on_hover_text(format!("{title}\n{message}"));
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
        for (now, next) in [
            (9, Some(10)),
            (10, Some(30)),
            (60, Some(62)),
            (62, Some(71)),
            (71, None),
        ] {
            assert_eq!(next_change(&feed.sponsors, now), next);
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

    #[test]
    fn sponsor_background_crops_to_fill_without_stretching() {
        let image = egui::vec2(400., 200.);
        let uv = cover_uv(image, egui::vec2(320., 80.));
        assert_eq!(uv.min, egui::pos2(0., 0.25));
        assert_eq!(uv.max, egui::pos2(1., 0.75));
        let uv = cover_uv(image, egui::vec2(100., 100.));
        assert_eq!(uv.min, egui::pos2(0.25, 0.));
        assert_eq!(uv.max, egui::pos2(0.75, 1.));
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
