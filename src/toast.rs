use eframe::egui;
use std::time::{Duration, Instant};

/// How long a toast stays on screen when it is not tapped.
const LIFETIME: Duration = Duration::from_millis(2600);
/// Extra time while the pointer rests on a toast, so it can be read.
const HOVER_GRACE: Duration = Duration::from_millis(2400);
/// Longest a single toast may be.
const MAX_CHARS: usize = 240;

/// The tone of a toast. Errors stay until dismissed.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tone {
    Info,
    Success,
    Warning,
    Error,
}

impl Tone {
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

struct Live {
    toast: Toast,
    /// When the pointer last left the toast, or when it appeared.
    seen: Instant,
}

/// Toasts float above the page, one at a time, newest last.
///
/// A compact in-app notice appears near the bottom and disappears without
/// animation. Tapping the message copies and dismisses it; the adjacent close
/// control dismisses without copying. Errors stay until they are tapped.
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

    /// Draw the current toast near `bottom`, horizontally centered in `screen`.
    ///
    /// The overlay is positioned and sized to the card itself. It never
    /// allocates the rest of the window, so it cannot swallow touches, shift
    /// the page, or block the UI on Android.
    pub fn show(&mut self, ctx: &egui::Context, screen: egui::Rect, bottom: f32) -> bool {
        if self.live.is_none() {
            let Some(toast) = self.queue.first().cloned() else {
                return false;
            };
            self.queue.remove(0);
            self.live = Some(Live {
                toast,
                seen: Instant::now(),
            });
            // The first frame an area is shown is a sizing pass that draws
            // nothing; ask for the next frame so the notice is visible at once.
            ctx.request_repaint();
        }

        let live = self.live.as_ref().unwrap();
        let max_text = (screen.width() - 112.).clamp(120., 390.);
        let galley = ctx.fonts(|fonts| {
            fonts.layout(
                live.toast.text.clone(),
                egui::FontId::proportional(14.5),
                crate::widgets::INK,
                max_text,
            )
        });
        let size = egui::vec2(galley.size().x + 88., galley.size().y.max(22.) + 24.);
        let pos = egui::pos2(
            (screen.center().x - size.x / 2.).max(screen.left() + 8.),
            (bottom - size.y - 12.).max(screen.top() + 8.),
        );
        let rect = egui::Rect::from_min_size(pos, size);

        let mut close_clicked = false;
        let mut copy_clicked = false;
        let mut hovering = false;
        // A fixed, non-draggable area exactly the size of the notice card.
        // Nothing outside the card belongs to the layer, so touches reach the
        // page underneath, and the card never moves the layout.
        egui::Area::new(egui::Id::new("toast-card"))
            .order(egui::Order::Foreground)
            .fixed_pos(rect.min)
            .movable(false)
            .fade_in(false)
            .default_size(size)
            .constrain_to(screen)
            .show(ctx, |ui| {
                ui.set_clip_rect(screen);
                let (card, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                let copy_rect = egui::Rect::from_min_max(
                    card.min,
                    egui::pos2(card.right() - 36., card.bottom()),
                );
                let close_rect = egui::Rect::from_min_size(
                    egui::pos2(card.right() - 36., card.center().y - 18.),
                    egui::vec2(36., 36.),
                );
                let copy = ui.interact(copy_rect, ui.id().with("copy"), egui::Sense::click());
                let close = ui.interact(close_rect, ui.id().with("close"), egui::Sense::click());
                close_clicked = close.clicked();
                copy_clicked = copy.clicked();
                hovering = copy.hovered() || close.hovered();

                let accent = match live.toast.tone {
                    Tone::Info => crate::widgets::FOCUS,
                    Tone::Success => crate::widgets::PRIMARY,
                    Tone::Warning => crate::widgets::WARNING,
                    Tone::Error => crate::widgets::DANGER,
                };
                let painter = ui.painter();
                painter.rect_filled(card, 8., crate::widgets::SURFACE);
                painter.rect_stroke(
                    card,
                    8.,
                    egui::Stroke::new(1.0_f32, crate::widgets::OUTLINE),
                    egui::StrokeKind::Inside,
                );
                painter.circle_filled(card.min + egui::vec2(18., card.height() / 2.), 5., accent);
                painter.galley(card.min + egui::vec2(32., 12.), galley, crate::widgets::INK);
                let close_center = close_rect.center();
                for (from, to) in [
                    (egui::vec2(-6., -6.), egui::vec2(6., 6.)),
                    (egui::vec2(-6., 6.), egui::vec2(6., -6.)),
                ] {
                    painter.line_segment(
                        [close_center + from, close_center + to],
                        egui::Stroke::new(1.8_f32, crate::widgets::MUTED),
                    );
                }
            });

        let (sticky, text) = {
            let live = self.live.as_ref().unwrap();
            (live.toast.tone.sticky(), live.toast.text.clone())
        };
        if hovering {
            if let Some(live) = self.live.as_mut() {
                live.seen = Instant::now();
            }
        }
        let expired = !sticky
            && self.live.as_ref().is_some_and(|live| {
                live.seen.elapsed()
                    > LIFETIME
                        + if hovering {
                            HOVER_GRACE
                        } else {
                            Duration::ZERO
                        }
            });
        if close_clicked {
            self.live = None;
        } else if copy_clicked {
            copy(ctx, &text);
            self.live = None;
        } else if expired {
            self.live = None;
        } else if !sticky {
            // Wake once for expiry instead of rendering every frame.
            ctx.request_repaint_after(if hovering { HOVER_GRACE } else { LIFETIME });
        }
        !self.is_empty()
    }
}

/// Put `text` on the system clipboard on every platform.
fn copy(ctx: &egui::Context, text: &str) {
    #[cfg(target_os = "android")]
    {
        let _ = crate::android_host::copy_text(text);
    }
    #[cfg(not(target_os = "android"))]
    {
        ctx.copy_text(text.to_owned());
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
        fn frame(ctx: &egui::Context, toasts: &mut Toasts) -> bool {
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400., 700.));
            let mut live = false;
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                },
                |ctx| {
                    live = toasts.show(ctx, screen, 600.);
                },
            );
            live
        }
        assert!(frame(&ctx, &mut toasts));
        // Expiry is based on wall time, not frame count or animation progress.
        let expired = Instant::now() - LIFETIME - Duration::from_secs(1);
        if let Some(live) = toasts.live.as_mut() {
            live.seen = expired;
        }
        assert!(!frame(&ctx, &mut toasts));
        assert!(toasts.live.is_none());
    }

    #[test]
    fn errors_stay_until_tapped() {
        let ctx = egui::Context::default();
        let mut toasts = Toasts::default();
        toasts.error("Could not start sharing");
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400., 700.));
        let mut shown = false;
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ctx| {
                shown = toasts.show(ctx, screen, 600.);
            },
        );
        assert!(shown);
        for second in 1..12 {
            let _ = ctx.run(
                egui::RawInput {
                    time: Some(second as f64),
                    screen_rect: Some(screen),
                    ..Default::default()
                },
                |ctx| {
                    shown = toasts.show(ctx, screen, 600.);
                },
            );
        }
        assert!(shown, "an error must not expire on its own");
    }
}
