use eframe::egui::{self, Color32};
use std::time::{Duration, Instant};

/// How long a toast stays on screen when it is not tapped.
const LIFETIME: Duration = Duration::from_millis(3200);
/// Extra time while the pointer rests on a toast, so it can be read.
const HOVER_GRACE: Duration = Duration::from_millis(2400);
/// How long the slide in or out takes, in seconds.
const SLIDE: f64 = 0.22;
/// Longest a single toast may be.
const MAX_CHARS: usize = 240;

/// The tone of a toast. It picks the accent color; errors stay until dismissed.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tone {
    Info,
    Success,
    Warning,
    Error,
}

impl Tone {
    fn accent(self) -> Color32 {
        match self {
            Self::Info => crate::FOCUS,
            Self::Success => crate::PRIMARY,
            Self::Warning => crate::WARNING,
            Self::Error => crate::DANGER,
        }
    }

    fn sticky(self) -> bool {
        matches!(self, Tone::Error)
    }
}

/// One queued message.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Toast {
    pub text: String,
    pub tone: Tone,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    In,
    Hold,
    Out,
}

struct Live {
    toast: Toast,
    /// When the pointer last left the toast, or when it appeared.
    seen: Instant,
    phase: Phase,
    /// 0 is hidden, 1 is fully shown.
    alpha: f32,
}

/// Toasts float above the page, one at a time, newest last.
///
/// They work like system notifications: a short message slides in near the
/// bottom of the screen, stays a few seconds and leaves. Tapping one closes
/// it. Errors stay until they are tapped.
#[derive(Default)]
pub struct Toasts {
    queue: Vec<Toast>,
    live: Option<Live>,
}

impl Toasts {
    pub fn push(&mut self, text: impl Into<String>, tone: Tone) {
        let text: String = text.into();
        let mut text = text.trim().to_owned();
        if text.is_empty() {
            return;
        }
        if text.chars().count() > MAX_CHARS {
            let cut: String = text.chars().take(MAX_CHARS).collect();
            text = format!("{cut}…");
        }
        let toast = Toast { text, tone };
        // Repeating the same message restarts the timer instead of stacking.
        if let Some(live) = self.live.as_mut().filter(|live| live.toast == toast) {
            live.seen = Instant::now();
            live.phase = Phase::In;
            return;
        }
        if self.queue.last() == Some(&toast) {
            return;
        }
        // Keep the queue short: only the newest messages matter.
        if self.queue.len() >= 3 {
            self.queue.remove(0);
        }
        self.queue.push(toast);
    }

    pub fn info(&mut self, text: impl Into<String>) {
        self.push(text, Tone::Info);
    }

    pub fn success(&mut self, text: impl Into<String>) {
        self.push(text, Tone::Success);
    }

    pub fn warning(&mut self, text: impl Into<String>) {
        self.push(text, Tone::Warning);
    }

    pub fn error(&mut self, text: impl Into<String>) {
        self.push(text, Tone::Error);
    }

    pub fn is_empty(&self) -> bool {
        self.queue.is_empty() && self.live.is_none()
    }

    /// Draw the current toast above `bottom`, horizontally centered in `ui`.
    ///
    /// Returns `true` while something is on screen or queued, so the caller
    /// keeps repainting.
    pub fn show(&mut self, ui: &mut egui::Ui, bottom: f32) -> bool {
        if self.live.is_none() {
            let Some(toast) = self.queue.first().cloned() else {
                return false;
            };
            self.queue.remove(0);
            self.live = Some(Live {
                toast,
                seen: Instant::now(),
                phase: Phase::In,
                alpha: 0.,
            });
        }

        let screen = ui.clip_rect();
        let live = self.live.as_mut().unwrap();
        let font = egui::FontId::proportional(14.5);
        let max_text = (screen.width() - 64.).clamp(160., 420.);
        let galley = ui.painter().layout_job(egui::text::LayoutJob {
            wrap_width: max_text,
            ..egui::text::LayoutJob::simple(live.toast.text.clone(), font, Color32::WHITE)
        });
        let padding = egui::vec2(18., 12.);
        let height = galley.size().y + padding.y * 2.;
        let width = (galley.size().x + padding.x * 2. + 22.).min(max_text + padding.x * 2. + 22.);
        let rest = egui::Rect::from_min_size(
            egui::pos2(screen.center().x - width / 2., bottom - height - 14.),
            egui::vec2(width, height),
        );
        let hovering = ui.rect_contains_pointer(rest);
        if hovering && live.phase == Phase::Hold {
            live.seen = Instant::now();
        }

        let target = if live.phase == Phase::Out { 0. } else { 1. };
        let step = (ui.input(|i| i.stable_dt) as f64 / SLIDE).min(1.) as f32;
        live.alpha += (target - live.alpha) * step.min(1.);
        if live.alpha > 0.995 {
            live.alpha = 1.;
        }
        let rect = egui::Rect::from_min_size(
            rest.min + egui::vec2(0., (1. - live.alpha) * 32.),
            rest.size(),
        );
        let alpha = live.alpha;
        let fade = |color: Color32| {
            let [r, g, b, _] = color.to_array();
            Color32::from_rgba_unmultiplied(r, g, b, (alpha * 255.) as u8)
        };

        let painter = ui.painter_at(screen);
        // A soft shadow separates the toast from the page behind it.
        let shadow = egui::Rect::from_min_size(
            rect.min + egui::vec2(0., 5.),
            rect.size() + egui::vec2(0., 6.),
        );
        painter.rect_filled(shadow, 16., Color32::from_black_alpha((alpha * 70.) as u8));
        painter.rect_filled(rect, 16., fade(crate::RAISED));
        painter.rect_stroke(
            rect,
            16.,
            egui::Stroke::new(1., fade(crate::LINE)),
            egui::StrokeKind::Inside,
        );
        let bar = egui::Rect::from_min_size(
            rect.min + egui::vec2(0., 12.),
            egui::vec2(4., rect.height() - 24.),
        );
        painter.rect_filled(bar, 2., fade(live.toast.accent()));
        let text = egui::Rect::from_min_max(rect.min + padding, rect.max - padding);
        painter.galley(text.min, galley.clone(), fade(Color32::WHITE));

        // A close affordance, so every toast can be dismissed by tap.
        let close = egui::Rect::from_center_size(
            egui::pos2(rect.right() - 19., rect.center().y),
            egui::vec2(26., 26.),
        );
        let response = ui.interact(close, ui.id().with("toast-close"), egui::Sense::click());
        let cross = fade(crate::MUTED);
        let c = close.center();
        painter.line_segment(
            [c - egui::vec2(4., 4.), c + egui::vec2(4., 4.)],
            egui::Stroke::new(1.6, cross),
        );
        painter.line_segment(
            [c + egui::vec2(-4., 4.), c + egui::vec2(4., -4.)],
            egui::Stroke::new(1.6, cross),
        );

        let expired = !live.toast.tone.sticky()
            && live.seen.elapsed()
                > LIFETIME
                    + if hovering {
                        HOVER_GRACE
                    } else {
                        Duration::ZERO
                    };
        if live.phase == Phase::In && live.alpha >= 1. {
            live.phase = Phase::Hold;
        }
        if live.phase == Phase::Hold && (expired || response.clicked()) {
            live.phase = Phase::Out;
        }
        if live.phase == Phase::Out && live.alpha <= 0.01 {
            self.live = None;
        }
        !self.is_empty()
    }
}

/// Guess the tone from the wording, so existing notices keep their meaning.
pub fn tone_of(text: &str) -> Tone {
    let lower = text.trim().to_ascii_lowercase();
    let failure = [
        "could not",
        "failed",
        "error",
        "unable",
        "invalid",
        "refused",
        "not found",
        "wrong",
        "denied",
        "untrusted",
        "expired",
    ];
    if failure.iter().any(|word| lower.contains(word)) || lower.starts_with("no ") {
        Tone::Error
    } else if lower.contains("restart")
        || lower.contains("needs ")
        || lower.contains("so the room")
        || lower.contains("instead")
    {
        Tone::Warning
    } else if lower.starts_with("connected")
        || lower.starts_with("sent")
        || lower.starts_with("copied")
        || lower.starts_with("sharing")
        || lower.starts_with("removed")
        || lower.starts_with("saved")
        || lower.starts_with("received")
    {
        Tone::Success
    } else {
        Tone::Info
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notices_are_classified_by_wording() {
        assert_eq!(tone_of("Connected"), Tone::Success);
        assert_eq!(tone_of("Copied to clipboard"), Tone::Success);
        assert_eq!(tone_of("Could not save rooms: denied"), Tone::Error);
        assert_eq!(tone_of("Enter a port from 0 to 65535"), Tone::Info);
        assert_eq!(
            tone_of("HTTP/2 and HTTP/3 need HTTPS, so the room now uses HTTP/1.1"),
            Tone::Warning
        );
    }

    #[test]
    fn empty_and_repeated_messages_do_not_stack() {
        let mut toasts = Toasts::default();
        toasts.info("   ");
        assert!(toasts.is_empty());
        toasts.info("Sharing stopped");
        toasts.info("Sharing stopped");
        assert_eq!(toasts.queue.len(), 1);
        let long: String = "x".repeat(1000);
        toasts.error(long);
        assert!(toasts.queue[1].text.chars().count() <= MAX_CHARS + 1);
    }

    #[test]
    fn a_toast_appears_and_expires() {
        let ctx = egui::Context::default();
        let mut toasts = Toasts::default();
        toasts.success("Sent");
        let mut frame = |seconds| {
            let mut live = false;
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(400., 700.),
                    )),
                    time: Some(seconds),
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        live = toasts.show(ui, 600.);
                    });
                },
            );
            live
        };
        assert!(frame(0.));
        assert!(frame(4.));
        assert!(frame(8.));
        assert!(!frame(9.));
        assert!(toasts.is_empty());
    }

    #[test]
    fn errors_stay_until_tapped() {
        let ctx = egui::Context::default();
        let mut toasts = Toasts::default();
        toasts.error("Could not start sharing");
        let mut shown = false;
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                shown = toasts.show(ui, 600.);
            });
        });
        assert!(shown);
        for second in 1..12 {
            let _ = ctx.run(
                egui::RawInput {
                    time: Some(second as f64),
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        shown = toasts.show(ui, 600.);
                    });
                },
            );
        }
        assert!(shown, "an error must not expire on its own");
    }
}
