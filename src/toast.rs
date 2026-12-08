use eframe::egui;
use std::time::{Duration, Instant};

const LIFETIME: Duration = Duration::from_millis(2600);
const COPY_FEEDBACK: Duration = Duration::from_millis(1200);
const MAX_CHARS: usize = 240;
const DISMISS_WIDTH: f32 = 48.;
const CARD_ID: &str = "toast-card";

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
    copy_status: Option<bool>,
}

impl Live {
    fn sticky(&self) -> bool {
        match self.copy_status {
            Some(copied) => !copied,
            None => self.toast.tone.sticky(),
        }
    }
}

/// Compact in-app toasts. Tap the message to copy it or the close button to dismiss.
#[derive(Default)]
pub struct Toasts {
    queue: Vec<Toast>,
    live: Option<Live>,
}

impl Toasts {
    pub fn push(&mut self, text: impl Into<String>, tone: Tone) {
        let text: String = text.into();
        let text = text.trim().to_owned();
        if text.is_empty() {
            return;
        }
        let toast = Toast { text, tone };
        // Repeating the same message restarts the timer instead of stacking.
        if let Some(live) = self.live.as_mut().filter(|live| live.toast == toast) {
            live.deadline = Instant::now() + LIFETIME;
            live.copy_status = None;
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

    /// Paint a card without taking up layout space. Only the card is interactive.
    pub fn show(&mut self, ctx: &egui::Context, screen: egui::Rect, content_bottom: f32) {
        let available =
            egui::Rect::from_min_max(screen.min, egui::pos2(screen.right(), content_bottom))
                .intersect(screen)
                .shrink(8.);
        // Leave the editor usable when the keyboard leaves a very short viewport.
        if available.height() < 112. || available.width() < 112. {
            if let Some(live) = &mut self.live {
                live.hovered = false;
            }
            return;
        }
        let now = Instant::now();
        if self.live.as_ref().is_some_and(|live| {
            (!live.hovered || live.copy_status == Some(true))
                && !live.sticky()
                && now >= live.deadline
        }) {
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
                copy_status: None,
            });
        }

        let live = self.live.as_mut().unwrap();
        let displayed = match live.copy_status {
            Some(false) => "Could not copy. Tap to retry.".into(),
            _ => abbreviated(&live.toast.text),
        };
        let text_inset = 32.;
        let chrome = text_inset + 12. + DISMISS_WIDTH;
        let text = crate::native_text::layout(
            ctx,
            &displayed,
            egui::FontId::proportional(14.5),
            crate::widgets::INK(),
            (available.width() - chrome).min(390.),
            Some(3),
        );
        let size = egui::vec2(
            text.size().x + chrome,
            (text.size().y + 24.).max(DISMISS_WIDTH),
        );
        let card = egui::Rect::from_min_size(
            egui::pos2(
                available.center().x - size.x / 2.,
                available.bottom() - size.y,
            ),
            size,
        );
        let (copy, close) = egui::Area::new(egui::Id::new(CARD_ID))
            .order(egui::Order::Foreground)
            .movable(false)
            .sense(egui::Sense::hover())
            .fixed_pos(card.min)
            .default_size(size)
            // Also clip egui's own background hit region. Don't let its saved
            // size reposition the new card when the text or viewport changes.
            .constrain_to(card.intersect(available))
            .constrain(false)
            .fade_in(false)
            .show(ctx, |ui| {
                // Clip both paint and hit testing to the new card, even if
                // egui is still using the previous toast's size this frame.
                let card = egui::Rect::from_min_size(ui.max_rect().min, size);
                ui.set_clip_rect(card.intersect(available));
                ui.set_min_size(size);
                let tone = match live.copy_status {
                    Some(true) => Tone::Success,
                    Some(false) => Tone::Error,
                    None => live.toast.tone,
                };
                let copy_label = match live.copy_status {
                    Some(true) => "Dismiss clipboard confirmation".into(),
                    Some(false) => displayed.clone(),
                    None => format!("Copy notice: {displayed}"),
                };
                Self::paint_card(
                    ui,
                    card,
                    text,
                    text_inset,
                    tone,
                    (copy_label, live.copy_status == Some(true)),
                )
            })
            .inner;

        let hovering = copy.has_focus()
            || close.has_focus()
            || (!cfg!(target_os = "android") && (copy.hovered() || close.hovered()));
        if live.hovered && !hovering && live.copy_status != Some(true) {
            live.deadline = now + LIFETIME;
        }
        live.hovered = hovering;
        if close.clicked() || (copy.clicked() && live.copy_status == Some(true)) {
            self.live = None;
            ctx.request_repaint();
        } else if copy.clicked() {
            match crate::widgets::copy_text(ctx, &live.toast.text) {
                Ok(()) => {
                    live.copy_status = Some(true);
                    live.deadline = now + COPY_FEEDBACK;
                }
                Err(error) => {
                    eprintln!("Could not copy notice: {error}");
                    live.copy_status = Some(false);
                    live.deadline = now + LIFETIME;
                }
            }
            ctx.request_repaint();
        } else if (!hovering || live.copy_status == Some(true)) && !live.sticky() {
            ctx.request_repaint_after(live.deadline.saturating_duration_since(now));
        }
    }

    fn paint_card(
        ui: &mut egui::Ui,
        card: egui::Rect,
        text: crate::native_text::Text,
        text_inset: f32,
        tone: Tone,
        (copy_label, copied): (String, bool),
    ) -> (egui::Response, egui::Response) {
        let divider = card.right() - DISMISS_WIDTH;
        let copy_rect = egui::Rect::from_min_max(card.min, egui::pos2(divider, card.bottom()));
        let close_rect = card.with_min_x(divider);
        let copy = ui.interact(copy_rect, ui.id().with("copy"), egui::Sense::click());
        let close = ui.interact(close_rect, ui.id().with("close"), egui::Sense::click());
        copy.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &copy_label));
        close.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "Dismiss notice")
        });
        if copy.hovered() && !copied {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Copy);
        }

        let accent = match tone {
            Tone::Info => crate::widgets::FOCUS(),
            Tone::Success => crate::widgets::PRIMARY(),
            Tone::Warning => crate::widgets::WARNING(),
            Tone::Error => crate::widgets::DANGER(),
        };
        let painter = ui.painter();
        painter.rect_filled(card, 8., crate::widgets::SURFACE());
        painter.rect_stroke(
            card,
            8.,
            (1., crate::widgets::OUTLINE()),
            egui::StrokeKind::Inside,
        );
        let leading = egui::pos2(card.left() + 18., card.center().y);
        if copied {
            crate::signal::Glyph::Check.paint(painter, leading, 19., accent);
        } else {
            painter.circle_filled(leading, 5., accent);
        }
        text.paint(
            &ui.painter_at(copy_rect),
            egui::pos2(
                card.left() + text_inset,
                card.center().y - text.size().y / 2.,
            ),
        );
        crate::widgets::focus_ring(ui, &copy, 6.);
        crate::widgets::focus_ring(ui, &close, 6.);
        let center = close_rect.center();
        for diagonal in [egui::vec2(6., 6.), egui::vec2(6., -6.)] {
            painter.line_segment(
                [center - diagonal, center + diagonal],
                (1.8, crate::widgets::MUTED()),
            );
        }

        (copy, close)
    }
}

fn abbreviated(text: &str) -> String {
    use unicode_segmentation::UnicodeSegmentation as _;

    let Some((cutoff, _)) = text.char_indices().nth(MAX_CHARS) else {
        return text.to_owned();
    };
    let end = text
        .grapheme_indices(true)
        .take_while(|(start, _)| *start <= cutoff)
        .last()
        .map_or(0, |(start, _)| start);
    format!("{}…", &text[..end])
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
        assert_eq!(toasts.queue[1].text.chars().count(), 1000);
        assert_eq!(
            abbreviated(&toasts.queue[1].text).chars().count(),
            MAX_CHARS + 1
        );
    }

    fn frame(
        ctx: &egui::Context,
        toasts: &mut Toasts,
        height: f32,
        events: Vec<egui::Event>,
    ) -> (egui::Rect, bool, Vec<egui::output::OutputCommand>) {
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(320., height));
        let mut content = egui::Rect::NOTHING;
        let mut clicked = false;
        let output = ctx.run(
            egui::RawInput {
                screen_rect: Some(screen),
                events,
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE)
                    .show(ctx, |ui| {
                        content = ui.available_rect_before_wrap();
                        let rect =
                            egui::Rect::from_min_size(egui::pos2(12., 160.), egui::vec2(160., 48.));
                        clicked |= ui.put(rect, egui::Button::new("Page action")).clicked();
                    });
                toasts.show(ctx, screen, content.bottom());
            },
        );
        (content, clicked, output.platform_output.commands)
    }

    #[test]
    fn a_toast_appears_and_expires_without_moving_the_page() {
        let ctx = egui::Context::default();
        let mut toasts = Toasts::default();
        let empty = frame(&ctx, &mut toasts, 600., vec![]).0;
        assert_eq!(empty.bottom(), 600.);
        toasts.push("Long notice text ".repeat(12), Tone::Success);
        assert_eq!(frame(&ctx, &mut toasts, 600., vec![]).0, empty);
        toasts.live.as_mut().unwrap().deadline = Instant::now() - Duration::from_secs(1);
        assert_eq!(frame(&ctx, &mut toasts, 600., vec![]).0, empty);
        assert!(toasts.live.is_none());
    }

    #[test]
    fn a_sticky_toast_leaves_the_page_action_tappable_and_can_be_dismissed() {
        let ctx = egui::Context::default();
        let mut toasts = Toasts::default();
        toasts.push("Could not start sharing", Tone::Error);
        frame(&ctx, &mut toasts, 600., vec![]);
        frame(&ctx, &mut toasts, 600., vec![]);
        toasts.live.as_mut().unwrap().deadline = Instant::now() - Duration::from_secs(1);
        let (clicked, _) = click(&ctx, &mut toasts, egui::pos2(90., 184.));
        assert!(clicked);
        assert!(toasts.live.is_some(), "an error must not expire on its own");

        let card = ctx.memory(|m| m.area_rect(egui::Id::new(CARD_ID))).unwrap();
        let pos = egui::pos2(card.right() - DISMISS_WIDTH / 2., card.center().y);
        let (clicked, _) = click(&ctx, &mut toasts, pos);
        assert!(!clicked);
        assert!(
            toasts.live.is_none(),
            "the dismiss button clears the notice"
        );
    }

    #[cfg(not(target_os = "android"))]
    #[test]
    fn tapping_the_toast_copies_the_message_and_temporarily_marks_it() {
        let ctx = egui::Context::default();
        let mut toasts = Toasts::default();
        let message = "Could not start sharing";
        toasts.push(message, Tone::Error);
        frame(&ctx, &mut toasts, 600., vec![]);
        frame(&ctx, &mut toasts, 600., vec![]);
        let card = ctx.memory(|m| m.area_rect(egui::Id::new(CARD_ID))).unwrap();
        let (_, commands) = click(&ctx, &mut toasts, card.center());
        assert!(commands
            .iter()
            .any(|c| matches!(c, egui::output::OutputCommand::CopyText(text) if text == message)));
        let live = toasts.live.as_mut().unwrap();
        assert_eq!(live.toast.text, message);
        assert_eq!(live.copy_status, Some(true));
        live.deadline = Instant::now() - Duration::from_secs(1);
        frame(&ctx, &mut toasts, 600., vec![]);
        assert!(toasts.live.is_none());
    }

    fn click(
        ctx: &egui::Context,
        toasts: &mut Toasts,
        pos: egui::Pos2,
    ) -> (bool, Vec<egui::output::OutputCommand>) {
        let [press, release] = [true, false].map(|pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
        frame(
            ctx,
            toasts,
            600.,
            vec![egui::Event::PointerMoved(pos), press],
        );
        let (_, clicked, commands) = frame(ctx, toasts, 600., vec![release]);
        (clicked, commands)
    }

    #[test]
    fn a_short_viewport_gives_the_page_room_without_losing_the_notice() {
        let ctx = egui::Context::default();
        let mut toasts = Toasts::default();
        toasts.push("Could not start sharing", Tone::Error);
        assert_eq!(frame(&ctx, &mut toasts, 100., vec![]).0.bottom(), 100.);
        assert!(toasts.live.is_none());
        assert_eq!(frame(&ctx, &mut toasts, 600., vec![]).0.bottom(), 600.);
        assert!(toasts.live.is_some());
        assert_eq!(frame(&ctx, &mut toasts, 100., vec![]).0.bottom(), 100.);
        assert!(toasts.live.is_some());
    }
}
