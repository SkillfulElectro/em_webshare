use eframe::egui;
use std::time::{Duration, Instant};

const LIFETIME: Duration = Duration::from_millis(2600);
const MAX_CHARS: usize = 240;
const DISMISS_WIDTH: f32 = 48.;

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

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Toast {
    pub text: String,
    pub tone: Tone,
}

struct Live {
    toast: Toast,
    deadline: Instant,
    hovered: bool,
}

/// Compact in-app notices; tap the message to copy or the close button to dismiss.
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
            live.deadline = Instant::now() + LIFETIME;
            return;
        }
        if self.queue.last() == Some(&toast) {
            return;
        }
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

    pub fn error(&mut self, text: impl Into<String>) {
        self.push(text, Tone::Error);
    }

    pub fn is_empty(&self) -> bool {
        self.queue.is_empty() && self.live.is_none()
    }

    /// Only the card owns a layer, leaving the rest of the page interactive.
    pub fn show(&mut self, ctx: &egui::Context, screen: egui::Rect, bottom: f32) -> bool {
        if self.live.is_none() {
            let Some(toast) = self.queue.first().cloned() else {
                return false;
            };
            self.queue.remove(0);
            self.live = Some(Live {
                toast,
                deadline: Instant::now() + LIFETIME,
                hovered: false,
            });
        }

        let live = self.live.as_ref().unwrap();
        let chrome_width = 44. + DISMISS_WIDTH;
        let max_text = (screen.width() - chrome_width - 16.).clamp(1., 390.);
        let galley = ctx.fonts(|fonts| {
            let mut job = egui::text::LayoutJob::simple(
                live.toast.text.clone(),
                egui::FontId::proportional(14.5),
                crate::widgets::INK,
                max_text,
            );
            job.wrap.max_rows = 3;
            fonts.layout_job(job)
        });
        let size = egui::vec2(
            galley.size().x + chrome_width,
            (galley.size().y + 24.).max(DISMISS_WIDTH),
        );
        let pos = egui::pos2(
            (screen.center().x - size.x / 2.).max(screen.left() + 8.),
            (bottom - size.y - 12.).max(screen.top() + 8.),
        );
        let rect = egui::Rect::from_min_size(pos, size);

        let mut close_clicked = false;
        let mut copy_clicked = false;
        let mut hovering = false;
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
                    egui::pos2(card.right() - DISMISS_WIDTH, card.bottom()),
                );
                let close_rect =
                    egui::Rect::from_min_max(egui::pos2(copy_rect.right(), card.top()), card.max);
                let copy = ui.interact(copy_rect, ui.id().with("copy"), egui::Sense::click());
                let close = ui.interact(close_rect, ui.id().with("close"), egui::Sense::click());
                copy.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &live.toast.text)
                });
                close.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "Dismiss notice")
                });
                close_clicked = close.clicked();
                copy_clicked = copy.clicked();
                hovering = copy.has_focus()
                    || close.has_focus()
                    || (!cfg!(target_os = "android") && (copy.hovered() || close.hovered()));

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
                painter.galley(
                    egui::pos2(card.left() + 32., card.center().y - galley.size().y / 2.),
                    galley,
                    crate::widgets::INK,
                );
                crate::widgets::focus_ring(ui, &copy, 8.);
                crate::widgets::focus_ring(ui, &close, 8.);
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

        let live = self.live.as_mut().unwrap();
        let now = Instant::now();
        if live.hovered && !hovering {
            live.deadline = now + LIFETIME;
        }
        live.hovered = hovering;
        let expired = !hovering && !live.toast.tone.sticky() && now >= live.deadline;
        if copy_clicked {
            copy(ctx, &live.toast.text);
        }
        if close_clicked || copy_clicked || expired {
            self.live = None;
            ctx.request_repaint();
        } else if !hovering && !live.toast.tone.sticky() {
            ctx.request_repaint_after(live.deadline.saturating_duration_since(now));
        }
        !self.is_empty()
    }
}

fn copy(_ctx: &egui::Context, text: &str) {
    #[cfg(target_os = "android")]
    {
        let _ = crate::android_host::copy_text(text);
    }
    #[cfg(not(target_os = "android"))]
    {
        _ctx.copy_text(text.to_owned());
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
        if let Some(live) = toasts.live.as_mut() {
            live.deadline = Instant::now() - Duration::from_secs(1);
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
