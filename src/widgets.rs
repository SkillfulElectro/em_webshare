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
    visuals.selection.stroke = egui::Stroke::new(2., FOCUS);
    // Text fields were fully round, which clipped tall scripts and made short
    // inputs look like pills. A gentler radius keeps the text comfortable.
    for (widget, fill, border, radius) in [
        (&mut visuals.widgets.noninteractive, SURFACE, LINE, 12),
        (&mut visuals.widgets.inactive, RAISED, OUTLINE, 8),
        (&mut visuals.widgets.hovered, HOVER, FOCUS, 8),
        (&mut visuals.widgets.active, SELECTED, FOCUS, 8),
        (&mut visuals.widgets.open, SELECTED, OUTLINE, 8),
    ] {
        widget.bg_fill = fill;
        widget.weak_bg_fill = fill;
        widget.fg_stroke = egui::Stroke::new(1.5, INK);
        widget.bg_stroke = egui::Stroke::new(1., border);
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
        // Scrollbars stay functional but are not drawn.
        style.spacing.scroll = egui::style::ScrollStyle::solid();
        style.spacing.scroll.bar_width = 0.;
        style.spacing.scroll.handle_min_size = 0.;
    });
}

pub fn card() -> egui::Frame {
    egui::Frame::new()
        .fill(SURFACE)
        .inner_margin(16)
        .corner_radius(16)
        .stroke(egui::Stroke::new(1., LINE))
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
    let (rect, response) = ui.allocate_exact_size(egui::vec2(40., 40.), egui::Sense::click());
    let response = if enabled {
        response
    } else {
        // Disabled buttons still report their label, but never react.
        let hovered = response.hovered();
        response.add_enabled_new(false, |r| {
            r.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, false, label))
        })
    };
    if !enabled {
        return response.on_hover_text(label);
    }
    let visuals = ui.style().interact(&response);
    ui.painter()
        .rect_filled(rect, 8., fill.unwrap_or(visuals.weak_bg_fill));
    if response.hovered() {
        ui.painter().rect_filled(
            rect,
            8.,
            fill.map(|_| HOVER).unwrap_or(visuals.weak_bg_fill),
        );
        ui.painter().rect_stroke(
            rect,
            8.,
            egui::Stroke::new(1., FOCUS),
            egui::StrokeKind::Inside,
        );
    }
    let color = if fill.is_some() {
        ON_PRIMARY
    } else {
        visuals.text_color()
    };
    let center = rect.center();
    let stroke = egui::Stroke::new(2., color);
    let painter = ui.painter();
    match icon {
        Icon::Speaker(on) => {
            // Speaker cone, with sound waves when on and a cross when off.
            let body = vec![
                center + egui::vec2(-9., -3.),
                center + egui::vec2(-4., -3.),
                center + egui::vec2(2., -9.),
                center + egui::vec2(2., 9.),
                center + egui::vec2(-4., 3.),
                center + egui::vec2(-9., 3.),
            ];
            painter.add(egui::Shape::convex_polygon(body, color, egui::Stroke::NONE));
            if on {
                for radius in [5., 9.] {
                    painter.add(egui::Shape::arc(
                        center + egui::vec2(2., 0.),
                        radius,
                        -0.9..=0.9,
                        stroke,
                        Color32::TRANSPARENT,
                    ));
                }
            } else {
                painter.add(egui::Shape::line(
                    center + egui::vec2(6., -5.),
                    center + egui::vec2(14., 5.),
                    stroke,
                ));
                painter.add(egui::Shape::line(
                    center + egui::vec2(14., -5.),
                    center + egui::vec2(6., 5.),
                    stroke,
                ));
            }
        }
        Icon::Refresh => {
            painter.add(egui::Shape::arc(
                center,
                8.5,
                -0.4..=5.2,
                stroke,
                Color32::TRANSPARENT,
            ));
            // Arrow head at the open end of the arc.
            let tip = center + egui::vec2(8.5 * 5.2f32.cos(), 8.5 * 5.2f32.sin());
            painter.add(egui::Shape::line(tip, tip + egui::vec2(-1., -7.), stroke));
            painter.add(egui::Shape::line(tip, tip + egui::vec2(6., 1.5), stroke));
        }
        Icon::Send => {
            // A paper plane pointing right.
            let points = vec![
                center + egui::vec2(-10., -8.),
                center + egui::vec2(10., 0.),
                center + egui::vec2(-10., 8.),
                center + egui::vec2(-6., 0.),
            ];
            painter.add(egui::Shape::convex_polygon(
                points,
                color,
                egui::Stroke::NONE,
            ));
        }
    }
    response.on_hover_text(label)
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
    let size = egui::vec2(text.size().x + 48., (text.size().y + 8.).max(48.));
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
        egui::Rect::from_center_size(egui::pos2(rect.left() + 19., mid), egui::vec2(38., 22.));
    let visuals = ui.style().interact(&response);
    ui.painter()
        .rect_filled(track, 11., if *on { PRIMARY } else { OUTLINE });
    if response.has_focus() || response.hovered() {
        ui.painter().rect_stroke(
            track.expand(2.),
            13.,
            egui::Stroke::new(2., FOCUS),
            egui::StrokeKind::Outside,
        );
    }
    let t = ui.ctx().animate_bool(response.id, *on);
    ui.painter().circle_filled(
        egui::pos2(track.left() + 11. + 16. * t, mid),
        8.,
        if *on { ON_PRIMARY } else { CANVAS },
    );
    let pos = egui::pos2(track.right() + 10., mid - text.size().y / 2.);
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
