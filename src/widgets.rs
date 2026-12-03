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
    for (widget, fill, border) in [
        (&mut visuals.widgets.noninteractive, SURFACE, LINE),
        (&mut visuals.widgets.inactive, RAISED, OUTLINE),
        (&mut visuals.widgets.hovered, HOVER, FOCUS),
        (&mut visuals.widgets.active, SELECTED, FOCUS),
        (&mut visuals.widgets.open, SELECTED, OUTLINE),
    ] {
        widget.bg_fill = fill;
        widget.weak_bg_fill = fill;
        widget.fg_stroke = egui::Stroke::new(1.5, INK);
        widget.bg_stroke = egui::Stroke::new(1., border);
        widget.corner_radius = egui::CornerRadius::same(12);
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
            widget.corner_radius = egui::CornerRadius::same(24);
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

pub fn transcript(ui: &mut egui::Ui, messages: &[Message]) {
    if messages.is_empty() {
        ui.weak("No messages yet. Start the conversation below.");
        return;
    }
    let height = (ui.clip_rect().height() * 0.42).clamp(80., 380.);
    egui::ScrollArea::vertical()
        .id_salt("conversation")
        .max_height(height)
        .auto_shrink([false, true])
        .stick_to_bottom(true)
        .show(ui, |ui| {
            for msg in messages {
                egui::Frame::new()
                    .fill(RAISED)
                    .inner_margin(9)
                    .corner_radius(9)
                    .show(ui, |ui| {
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
        });
}

pub fn composer(ui: &mut egui::Ui, username: &mut String, draft: &mut String, ready: bool) -> bool {
    ui.add(
        egui::TextEdit::singleline(username)
            .char_limit(50)
            .hint_text("Your display name (optional)"),
    );
    ui.add(
        egui::TextEdit::multiline(draft)
            .desired_rows(2)
            .desired_width(f32::INFINITY)
            .hint_text("Write a message…"),
    );
    primary(ui, "Send message", ready && !draft.trim().is_empty()).clicked()
}
