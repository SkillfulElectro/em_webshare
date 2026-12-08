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
const POLICY: &str = "https://github.com/SkillfulElectro/em_webshare/blob/main/SPONSOR_POLICY.md";
#[cfg(test)]
const TEST_ART: &[u8] = include_bytes!("../branding/sponsor.png");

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
    pub fn new(ctx: &egui::Context, rt: &Runtime) -> Self {
        Self {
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
        }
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
        use crate::{signal, signal::Glyph, widgets as theme};
        self.update(ui.ctx(), rt);
        let title = self.current.map_or_else(
            || "Sponsor us".to_owned(),
            |index| self.campaigns[index].title.clone(),
        );
        let message = self.current.map_or_else(
            || "Read the sponsor policy".to_owned(),
            |index| self.campaigns[index].message.clone(),
        );
        let destination = self
            .current
            .map(|index| self.campaigns[index].destination_url.clone())
            .unwrap_or_else(|| POLICY.into());
        let texture = self.artwork.texture.as_ref().map(egui::TextureHandle::id);

        let width = ui.available_width();
        let narrow = width < 380.;
        // Keep a generous touch target around the smaller painted tile.
        let control = if cfg!(target_os = "android") {
            44.
        } else {
            32.
        };
        let stacked = width < 245.;
        let pad = if narrow { 12. } else { 14. };
        let gap = if narrow { 1. } else { 9. };
        let height = if stacked {
            2. * (control + gap) + 2. * pad
        } else if narrow {
            69.
        } else {
            74.
        };
        let (rect, _) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
        let inner = rect.shrink(pad);
        let art_size = egui::Vec2::splat(40.);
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
        painter.rect_filled(
            rect,
            20.,
            if narrow {
                crate::signal::SUBTLE()
            } else {
                theme::SURFACE()
            },
        );
        if let Some(background) = background {
            let uv = cover_uv(background.size_vec2(), rect.size());
            // Keep the image visible around the link and controls, then dim
            // the copy area separately so even bright artwork is readable.
            painter.add(
                egui::epaint::RectShape::filled(rect, 20., egui::Color32::from_white_alpha(92))
                    .with_texture(background.id(), uv),
            );
            painter.rect_filled(
                egui::Rect::from_min_max(
                    egui::pos2(text_left - 4., inner.top()),
                    egui::pos2(link_rect.right(), inner.bottom()),
                ),
                8.,
                crate::widgets::SURFACE().gamma_multiply(0.75),
            );
        }
        painter.rect_stroke(
            rect,
            20.,
            (1., crate::widgets::LINE()),
            egui::StrokeKind::Inside,
        );
        if visit.hovered() {
            let hover = if background.is_some() {
                crate::widgets::RAISED().gamma_multiply(0.35)
            } else {
                crate::widgets::RAISED()
            };
            painter.rect_filled(link_rect.shrink(2.), 8., hover);
        }
        visit.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Link, true, &title));
        crate::widgets::focus_ring(ui, &visit, 8.);
        painter.rect_filled(art_rect, 10., theme::SELECTED());
        if let Some(texture) = texture {
            painter.add(
                egui::epaint::RectShape::filled(art_rect, 10., egui::Color32::WHITE).with_texture(
                    texture,
                    egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
                ),
            );
        } else {
            Glyph::Heart.paint(&painter, art_rect.center(), 21., theme::PRIMARY());
        }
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

        let painter = painter.with_clip_rect(link_rect);
        let text_width = (link_rect.right() - text_left).max(1.);
        let subtitle = if self.feed.is_some() {
            "Refreshing…"
        } else if self.status.is_empty() && !message.is_empty() {
            &message
        } else if self.status.is_empty() {
            "Visit sponsor"
        } else {
            self.status
        };
        let title_pos = egui::pos2(text_left, inner.center().y - 9.);
        let title_font = signal::emphasis(14.);
        crate::native_text::single_line(
            &painter,
            title_pos,
            egui::Align2::LEFT_CENTER,
            &title,
            title_font,
            theme::INK(),
            text_width,
        );
        let label_pos = egui::pos2(text_left, inner.center().y + 11.);
        let bounds = crate::native_text::single_line(
            &painter,
            label_pos,
            egui::Align2::LEFT_CENTER,
            subtitle,
            egui::FontId::proportional(12.),
            theme::FOCUS(),
            (text_width - 16.).max(1.),
        );
        Glyph::External.paint(
            &painter,
            egui::pos2(bounds.right() + 9., label_pos.y),
            12.,
            theme::FOCUS(),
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
        assert!(image(TEST_ART).is_ok());
        let mut header = TEST_ART[..24].to_vec();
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

    #[test]
    fn campaign_text_fits_the_space_reserved_beside_controls() {
        let ctx = egui::Context::default();
        crate::signal::install_fonts(&ctx);
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            let painter = ctx.layer_painter(egui::LayerId::background());
            for (text, font) in [
                ("A rather long campaign title", crate::signal::emphasis(14.)),
                (
                    "Ask about a placement on Telegram.",
                    egui::FontId::proportional(12.),
                ),
            ] {
                for width in [1., 80., 140., 420.] {
                    let fitted = crate::widgets::elide_with_font(&painter, text, &font, width);
                    let measured = painter
                        .layout_no_wrap(fitted, font.clone(), egui::Color32::WHITE)
                        .size()
                        .x;
                    assert!(measured <= width, "campaign text overflowed {width}pt");
                }
            }
        });
    }
}
