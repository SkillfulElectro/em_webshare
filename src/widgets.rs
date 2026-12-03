use crate::share::Message;
use eframe::egui::{self, Color32, RichText};

include!(concat!(env!("OUT_DIR"), "/palette.rs"));

pub fn theme(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = CANVAS;
    visuals.window_fill = SURFACE;
    visuals.extreme_bg_color = CANVAS;
    visuals.faint_bg_color = RAISED;
    visuals.code_bg_color = RAISED;
    visuals.hyperlink_color = FOCUS;
    visuals.warn_fg_color = WARNING;
    visuals.error_fg_color = DANGER;
    visuals.selection.bg_fill = SELECTED;
    visuals.selection.stroke = egui::Stroke::new(2.0_f32, FOCUS);
    // Text fields and buttons use a small radius so inputs look like fields,
    // not pills, and tall scripts are not clipped.
    for (widget, fill, border, radius) in [
        (&mut visuals.widgets.noninteractive, SURFACE, LINE, 6),
        (&mut visuals.widgets.inactive, RAISED, OUTLINE, 6),
        (&mut visuals.widgets.hovered, HOVER, FOCUS, 6),
        (&mut visuals.widgets.active, SELECTED, FOCUS, 6),
        (&mut visuals.widgets.open, SELECTED, OUTLINE, 6),
    ] {
        widget.bg_fill = fill;
        widget.weak_bg_fill = fill;
        widget.fg_stroke = egui::Stroke::new(1.5_f32, INK);
        widget.bg_stroke = egui::Stroke::new(1.0_f32, border);
        widget.corner_radius = egui::CornerRadius::same(radius);
    }
    ctx.set_visuals(visuals);
    ctx.style_mut(|style| {
        style.spacing.interact_size = egui::vec2(48., 38.);
        style.spacing.item_spacing = egui::vec2(8., 8.);
        style.spacing.button_padding = egui::vec2(12., 7.);
        for (role, size) in [
            (egui::TextStyle::Body, 15.),
            (egui::TextStyle::Button, 15.),
            (egui::TextStyle::Small, 13.),
        ] {
            style
                .text_styles
                .insert(role, egui::FontId::proportional(size));
        }
        // Scroll bars stay visible so it is clear where a screen can scroll.
        style.spacing.scroll = egui::style::ScrollStyle::solid();
    });
}

pub fn card() -> egui::Frame {
    egui::Frame::new()
        .fill(SURFACE)
        .inner_margin(16)
        .corner_radius(16)
        .stroke(egui::Stroke::new(1.0_f32, LINE))
}

pub fn primary(ui: &mut egui::Ui, label: &str, enabled: bool) -> egui::Response {
    ui.scope(|ui| {
        let visuals = &mut ui.visuals_mut().widgets;
        for (widget, fill) in [
            (&mut visuals.inactive, PRIMARY),
            (&mut visuals.hovered, INK),
            (&mut visuals.active, MUTED),
        ] {
            widget.weak_bg_fill = fill;
            widget.bg_fill = fill;
            widget.corner_radius = egui::CornerRadius::same(10);
        }
        ui.add_enabled(
            enabled,
            egui::Button::new(RichText::new(label).strong().color(ON_PRIMARY)),
        )
    })
    .inner
}

pub fn section(ui: &mut egui::Ui, eyebrow: &str, title: &str) {
    ui.label(RichText::new(eyebrow).small().strong().color(FOCUS));
    ui.heading(RichText::new(title).color(INK));
}

/// A square button showing a painted symbol instead of text. `label` is read
/// aloud to accessibility services and shown on hover.
pub fn icon_button(ui: &mut egui::Ui, icon: Icon, label: &str, enabled: bool) -> egui::Response {
    icon_button_on(ui, icon, label, enabled, None)
}

/// `fill` overrides the tile colour, so a primary action can stand out.
fn icon_button_on(
    ui: &mut egui::Ui,
    icon: Icon,
    label: &str,
    enabled: bool,
    fill: Option<Color32>,
) -> egui::Response {
    let enabled = enabled && ui.is_enabled();
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(40., 40.),
        if enabled {
            egui::Sense::click()
        } else {
            egui::Sense::hover()
        },
    );
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, label));
    let (tile, color) = match (enabled, fill) {
        (true, Some(fill)) => (fill, ON_PRIMARY),
        (true, None) => {
            let visuals = ui.style().interact(&response);
            (visuals.weak_bg_fill, visuals.text_color())
        }
        (false, _) => (
            ui.visuals().widgets.noninteractive.bg_fill,
            ui.visuals().widgets.noninteractive.text_color(),
        ),
    };
    ui.painter().rect_filled(rect, 8., tile);
    if enabled && response.hovered() {
        ui.painter().rect_stroke(
            rect,
            8.,
            egui::Stroke::new(1.0_f32, FOCUS),
            egui::StrokeKind::Inside,
        );
    }
    paint_icon(ui.painter(), rect, icon, color);
    if enabled {
        response.on_hover_text(label)
    } else {
        response.on_disabled_hover_text(label)
    }
}

/// Draws one of the symbols in `Icon` inside `rect` using plain line segments.
fn paint_icon(painter: &egui::Painter, rect: egui::Rect, icon: Icon, color: Color32) {
    let c = rect.center();
    // Icon shapes are drawn on a 40-point grid and scale to the button.
    let k = rect.width() / 40.;
    let v = |x: f32, y: f32| c + egui::vec2(x * k, y * k);
    match icon {
        Icon::Speaker(on) => {
            // A speaker cabinet with a rounded back and either two sound waves
            // or a clean diagonal stroke, all on the same optical size.
            let body = vec![
                v(-15., -5.),
                v(-9., -5.),
                v(-3., -11.),
                v(-3., 11.),
                v(-9., 5.),
                v(-15., 5.),
            ];
            painter.add(egui::Shape::convex_polygon(body, color, egui::Stroke::NONE));
            // Rounded back edge so the cone looks like one solid shape.
            painter.rect_filled(
                egui::Rect::from_min_max(v(-15., -5.), v(-11., 5.)),
                2. * k,
                color,
            );
            let wave = egui::Stroke::new(2.4 * k, color);
            if on {
                for (radius, span, steps) in [(6.5, 0.86, 14), (11.5, 0.72, 18)] {
                    let points = (0..=steps)
                        .map(|i| {
                            let a = -span + 2. * span * i as f32 / steps as f32;
                            c + k * egui::vec2(1. + radius * a.cos(), radius * a.sin())
                        })
                        .collect::<Vec<egui::Pos2>>();
                    painter.add(egui::Shape::line(points, wave));
                }
            } else {
                // Two short strokes read better than one long slash at small sizes.
                painter.add(egui::Shape::line(vec![v(3., 7.), v(8., -2.)], wave));
                painter.add(egui::Shape::line(vec![v(8., -2.), v(13., -10.)], wave));
            }
        }
        Icon::Refresh => {
            // Circular arrow: an almost complete ring whose ends carry a
            // solid triangular head, the standard reload glyph.
            let r = 9.5 * k;
            let (from, to) = (-0.9f32, 4.2f32);
            let ring = (0..=40)
                .map(|i| {
                    let a = from + (to - from) * i as f32 / 40.;
                    c + r * egui::vec2(a.cos(), a.sin())
                })
                .collect::<Vec<egui::Pos2>>();
            painter.add(egui::Shape::line(ring, egui::Stroke::new(2.6 * k, color)));
            let dir = egui::vec2(-(to).sin(), to.cos());
            let out = egui::vec2(to.cos(), to.sin());
            let tip = c + r * out;
            let head = vec![
                tip + dir * 5.5 * k,
                tip + out * 5.5 * k,
                tip - out * 5.5 * k,
            ];
            painter.add(egui::Shape::convex_polygon(head, color, egui::Stroke::NONE));
        }
        Icon::Send => {
            // An upward arrow in a circle, the familiar messenger send mark.
            painter.circle_stroke(c, 11. * k, egui::Stroke::new(2.0_f32 * k, color));
            let stroke = egui::Stroke::new(2.2_f32 * k, color);
            painter.add(egui::Shape::line(vec![v(0., 6.), v(0., -6.)], stroke));
            painter.add(egui::Shape::line(
                vec![v(-5., -1.), v(0., -6.), v(5., -1.)],
                stroke,
            ));
        }
    }
}

/// A spinner that draws the current phase without asking for an immediate
/// repaint. The caller decides how often it should be redrawn.
pub fn spinner(ui: &mut egui::Ui, size: f32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let time = ui.input(|input| input.time);
    let start = time * std::f64::consts::TAU;
    let end = start + 240f64.to_radians() * time.sin();
    let points = (0..20)
        .map(|i| {
            let angle = start + (end - start) * i as f64 / 19.0;
            rect.center()
                + (rect.height() / 2.0 - 2.0) * egui::vec2(angle.cos() as f32, angle.sin() as f32)
        })
        .collect();
    ui.painter().add(egui::Shape::line(
        points,
        egui::Stroke::new(3.0_f32, ui.visuals().strong_text_color()),
    ));
}

#[derive(Clone, Default)]
struct Knob {
    value: f32,
    target: Option<bool>,
    since: Option<f64>,
}

/// Eases the switch knob and asks for the next frame only while it moves. The
/// first frame snaps to the target, so a freshly shown switch never slides.
fn knob(ctx: &egui::Context, id: egui::Id, on: bool) -> f32 {
    let now = ctx.input(|i| i.time);
    let (value, moving) = ctx.data_mut(|data| {
        let state = data.get_temp_mut_or_default::<Knob>(id);
        let start = if state.target != Some(on) {
            state.target = Some(on);
            state.since = Some(now);
            state.value
        } else {
            state.value
        };
        let since = state.since.unwrap_or(now);
        let t = ((now - since) as f32 / 0.12).clamp(0., 1.);
        let eased = 1. - (1. - t) * (1. - t);
        let goal = if on { 1. } else { 0. };
        let from = if on { start } else { start };
        let v = from + (goal - from) * eased;
        state.value = v;
        let moving = t < 1.;
        if !moving {
            state.since = None;
            state.value = goal;
        }
        (state.value, moving)
    });
    if moving {
        ctx.request_repaint_after(std::time::Duration::from_millis(16));
    }
    value
}

#[derive(Clone, Copy)]
pub enum Icon {
    Speaker(bool),
    Refresh,
    Send,
}

pub fn switch(ui: &mut egui::Ui, on: &mut bool, label: &str) -> egui::Response {
    let text = egui::WidgetText::from(label).into_galley(
        ui,
        Some(egui::TextWrapMode::Wrap),
        (ui.available_width() - 48.).max(1.),
        egui::TextStyle::Button,
    );
    let size = egui::vec2(text.size().x + 56., (text.size().y + 12.).max(52.));
    let (rect, mut response) = ui.allocate_exact_size(size, egui::Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Checkbox, ui.is_enabled(), *on, label)
    });
    let mid = rect.center().y;
    let track =
        egui::Rect::from_center_size(egui::pos2(rect.left() + 23., mid), egui::vec2(44., 26.));
    let visuals = ui.style().interact(&response);
    ui.painter()
        .rect_filled(track, 11., if *on { PRIMARY } else { OUTLINE });
    if response.has_focus() || response.hovered() {
        ui.painter().rect_stroke(
            track.expand(2.),
            13.,
            egui::Stroke::new(2.0_f32, FOCUS),
            egui::StrokeKind::Outside,
        );
    }
    // The knob eases without egui's built-in animation, which would request
    // uncapped immediate frames; `Dashboard` schedules the frames instead.
    let t = knob(ui.ctx(), response.id, *on);
    ui.painter().circle_filled(
        egui::pos2(track.left() + 13. + 18. * t, mid),
        10.,
        if *on { ON_PRIMARY } else { CANVAS },
    );
    let pos = egui::pos2(track.right() + 12., mid - text.size().y / 2.);
    ui.painter().galley(pos, text, visuals.text_color());
    response
}

/// One chat message, drawn as a rounded bubble with the sender above the text.
pub fn bubble(ui: &mut egui::Ui, msg: &Message) {
    egui::Frame::new()
        .fill(RAISED)
        .inner_margin(9)
        .corner_radius(12)
        .show(ui, |ui| {
            ui.set_max_width((ui.available_width() - 8.).max(120.));
            ui.horizontal_wrapped(|ui| {
                let name = if msg.username.trim().is_empty() {
                    "Anonymous"
                } else {
                    &msg.username
                };
                ui.label(RichText::new(name).strong().color(PRIMARY));
                ui.colored_label(MUTED, &msg.time);
            });
            ui.add(egui::Label::new(&msg.message).wrap().selectable(true));
        });
}

/// The name field sits above the message box, and the send control is an icon.
pub fn composer(ui: &mut egui::Ui, username: &mut String, draft: &mut String, ready: bool) -> bool {
    ui.add(
        egui::TextEdit::singleline(username)
            .char_limit(50)
            .hint_text("Your display name (optional)"),
    );
    let mut send = false;
    ui.horizontal(|ui| {
        let field = ui.add_enabled(
            ready,
            egui::TextEdit::multiline(draft)
                .desired_rows(1)
                .desired_width((ui.available_width() - 48.).max(80.))
                .hint_text("Write a message…"),
        );
        // Enter sends on desktop; Shift+Enter inserts a newline.
        send = field.lost_focus()
            && ui.input(|i| i.key_pressed(egui::Key::Enter))
            && !ui.input(|i| i.modifiers.shift)
            && ready
            && !draft.trim().is_empty();
        send |= icon_button_on(
            ui,
            Icon::Send,
            "Send message",
            ready && !draft.trim().is_empty(),
            Some(PRIMARY),
        )
        .clicked();
    });
    send
}
