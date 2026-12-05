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

/// Notices shown in a reserved status strip. Tap the message to copy it.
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

    /// Reserve the same space with or without a notice. In a short viewport
    /// (for example, with a landscape keyboard open), give editing priority.
    pub fn show(&mut self, ui: &mut egui::Ui) {
        if ui.available_height() < DISMISS_WIDTH + 64. {
            if let Some(live) = &mut self.live {
                live.hovered = false;
            }
            return;
        }
        egui::TopBottomPanel::bottom("notice-strip")
            .exact_height(DISMISS_WIDTH)
            .frame(egui::Frame::NONE.fill(crate::widgets::SURFACE))
            .show_separator_line(false)
            .show_inside(ui, |ui| self.show_strip(ui));
    }

    fn show_strip(&mut self, ui: &mut egui::Ui) {
        let now = Instant::now();
        if self
            .live
            .as_ref()
            .is_some_and(|live| !live.hovered && !live.toast.tone.sticky() && now >= live.deadline)
        {
            self.live = None;
        }
        if self.live.is_none() {
            let Some(toast) = self.queue.first().cloned() else {
                return;
            };
            self.queue.remove(0);
            self.live = Some(Live {
                toast,
                deadline: now + LIFETIME,
                hovered: false,
            });
        }

        let live = self.live.as_mut().unwrap();
        let strip = ui.max_rect();
        let divider = (strip.right() - DISMISS_WIDTH).max(strip.left());
        let copy_rect = egui::Rect::from_min_max(strip.min, egui::pos2(divider, strip.bottom()));
        let close_rect = strip.with_min_x(divider);
        let copy = ui.interact(copy_rect, ui.id().with("copy"), egui::Sense::click());
        let close = ui.interact(close_rect, ui.id().with("close"), egui::Sense::click());
        copy.widget_info(|| {
            egui::WidgetInfo::labeled(
                egui::WidgetType::Button,
                true,
                format!("Copy notice: {}", live.toast.text),
            )
        });
        close.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "Dismiss notice")
        });
        if copy.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Copy);
        }

        let text_left = strip.left() + 30.;
        let max_text = (copy_rect.right() - text_left - 8.).max(1.);
        let galley = ui.fonts(|fonts| {
            let mut job = egui::text::LayoutJob::simple(
                live.toast.text.clone(),
                egui::FontId::proportional(14.5),
                crate::widgets::INK,
                max_text,
            );
            job.wrap.max_rows = 2;
            fonts.layout_job(job)
        });
        let accent = match live.toast.tone {
            Tone::Info => crate::widgets::FOCUS,
            Tone::Success => crate::widgets::PRIMARY,
            Tone::Warning => crate::widgets::WARNING,
            Tone::Error => crate::widgets::DANGER,
        };
        let painter = ui.painter();
        painter.hline(
            strip.x_range(),
            strip.top() + 0.5,
            (1., crate::widgets::LINE),
        );
        painter.circle_filled(egui::pos2(strip.left() + 16., strip.center().y), 4., accent);
        ui.painter_at(copy_rect).galley(
            egui::pos2(text_left, copy_rect.center().y - galley.size().y / 2.),
            galley,
            crate::widgets::INK,
        );
        crate::widgets::focus_ring(ui, &copy, 6.);
        crate::widgets::focus_ring(ui, &close, 6.);
        let center = close_rect.center();
        for diagonal in [egui::vec2(6., 6.), egui::vec2(6., -6.)] {
            painter.line_segment(
                [center - diagonal, center + diagonal],
                (1.8, crate::widgets::MUTED),
            );
        }

        let hovering = copy.has_focus()
            || close.has_focus()
            || (!cfg!(target_os = "android") && (copy.hovered() || close.hovered()));
        if live.hovered && !hovering {
            live.deadline = now + LIFETIME;
        }
        live.hovered = hovering;
        if copy.clicked() {
            crate::widgets::copy_text(ui, &live.toast.text);
        }
        if close.clicked() || copy.clicked() {
            self.live = None;
            ui.ctx().request_repaint();
        } else if !hovering && !live.toast.tone.sticky() {
            ui.ctx()
                .request_repaint_after(live.deadline.saturating_duration_since(now));
        }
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
        "requires explicit approval",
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
            tone_of("Plain HTTP requires explicit approval"),
            Tone::Error
        );
        assert_eq!(
            tone_of("HTTP/2 and HTTP/3 need HTTPS, so the room now uses HTTP/1.1"),
            Tone::Warning
        );
    }

    #[test]
    fn empty_and_repeated_messages_do_not_stack() {
        let mut toasts = Toasts::default();
        toasts.push("   ", Tone::Info);
        assert!(toasts.queue.is_empty());
        toasts.push("Sharing stopped", Tone::Info);
        toasts.push("Sharing stopped", Tone::Info);
        assert_eq!(toasts.queue.len(), 1);
        let long: String = "x".repeat(1000);
        toasts.push(long, Tone::Error);
        assert!(toasts.queue[1].text.chars().count() <= MAX_CHARS + 1);
    }

    fn frame(
        ctx: &egui::Context,
        toasts: &mut Toasts,
        height: f32,
        events: Vec<egui::Event>,
    ) -> (egui::Rect, bool) {
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(320., height));
        let mut content = egui::Rect::NOTHING;
        let mut clicked = false;
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(screen),
                events,
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE)
                    .show(ctx, |ui| {
                        toasts.show(ui);
                        content = ui.available_rect_before_wrap();
                        let rect = content.with_min_y(content.bottom() - 48.);
                        clicked |= ui.put(rect, egui::Button::new("Page action")).clicked();
                    });
            },
        );
        (content, clicked)
    }

    #[test]
    fn the_strip_keeps_the_same_space_when_a_notice_appears_or_expires() {
        let ctx = egui::Context::default();
        let mut toasts = Toasts::default();
        let (empty, _) = frame(&ctx, &mut toasts, 600., vec![]);
        assert_eq!(empty.bottom(), 600. - DISMISS_WIDTH);
        toasts.push("Long notice text ".repeat(12), Tone::Success);
        assert_eq!(frame(&ctx, &mut toasts, 600., vec![]).0, empty);
        toasts.live.as_mut().unwrap().deadline = Instant::now() - Duration::from_secs(1);
        assert_eq!(frame(&ctx, &mut toasts, 600., vec![]).0, empty);
        assert!(toasts.live.is_none());
    }

    #[test]
    fn a_sticky_notice_leaves_the_page_action_tappable_and_can_be_dismissed() {
        let ctx = egui::Context::default();
        let mut toasts = Toasts::default();
        toasts.push("Could not start sharing", Tone::Error);
        let (content, _) = frame(&ctx, &mut toasts, 600., vec![]);
        toasts.live.as_mut().unwrap().deadline = Instant::now() - Duration::from_secs(1);
        let click = |pos| {
            [true, false].map(|pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            })
        };
        let pos = egui::pos2(content.center().x, content.bottom() - 24.);
        let [press, release] = click(pos);
        frame(
            &ctx,
            &mut toasts,
            600.,
            vec![egui::Event::PointerMoved(pos), press],
        );
        assert!(frame(&ctx, &mut toasts, 600., vec![release]).1);
        assert!(toasts.live.is_some(), "an error must not expire on its own");

        let pos = egui::pos2(content.right() - DISMISS_WIDTH / 2., content.bottom() + 24.);
        let [press, release] = click(pos);
        frame(
            &ctx,
            &mut toasts,
            600.,
            vec![egui::Event::PointerMoved(pos), press],
        );
        assert!(!frame(&ctx, &mut toasts, 600., vec![release]).1);
        assert!(
            toasts.live.is_none(),
            "the dismiss button clears the notice"
        );
    }

    #[test]
    fn a_short_viewport_gives_the_page_room_without_losing_the_notice() {
        let ctx = egui::Context::default();
        let mut toasts = Toasts::default();
        toasts.push("Could not start sharing", Tone::Error);
        assert_eq!(frame(&ctx, &mut toasts, 100., vec![]).0.bottom(), 100.);
        assert!(toasts.live.is_none());
        assert_eq!(frame(&ctx, &mut toasts, 600., vec![]).0.bottom(), 552.);
        assert!(toasts.live.is_some());
        assert_eq!(frame(&ctx, &mut toasts, 100., vec![]).0.bottom(), 100.);
        assert!(toasts.live.is_some());
    }
}
