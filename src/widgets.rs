use crate::share::Message;
use eframe::egui::{self, Color32, RichText};

pub const GREEN: Color32 = Color32::from_rgb(100, 245, 149);
pub const CYAN: Color32 = Color32::from_rgb(96, 219, 245);
pub const SURFACE: Color32 = Color32::from_rgb(17, 30, 30);
const EDGE: Color32 = Color32::from_rgb(46, 78, 70);

pub fn theme(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = Color32::from_rgb(9, 17, 18);
    visuals.extreme_bg_color = Color32::from_rgb(10, 22, 23);
    visuals.hyperlink_color = CYAN;
    visuals.selection.bg_fill = Color32::from_rgb(35, 92, 74);
    for (widget, color) in [
        (&mut visuals.widgets.inactive, Color32::from_rgb(31, 52, 50)),
        (&mut visuals.widgets.hovered, Color32::from_rgb(44, 79, 72)),
        (&mut visuals.widgets.active, Color32::from_rgb(50, 90, 80)),
    ] {
        widget.bg_fill = color;
        widget.weak_bg_fill = color;
        widget.corner_radius = egui::CornerRadius::same(8);
    }
    ctx.set_visuals(visuals);
}

pub fn card() -> egui::Frame {
    egui::Frame::new()
        .fill(SURFACE)
        .inner_margin(12)
        .corner_radius(12)
        .stroke(egui::Stroke::new(1., EDGE))
}

pub fn switch(ui: &mut egui::Ui, on: &mut bool, label: &str) -> egui::Response {
    let text = egui::WidgetText::from(label).into_galley(
        ui,
        Some(egui::TextWrapMode::Wrap),
        (ui.available_width() - 48.).max(1.),
        egui::TextStyle::Button,
    );
    let size = egui::vec2(text.size().x + 48., (text.size().y + 8.).max(44.));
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
        .rect_filled(track, 11., if *on { GREEN } else { Color32::from_gray(78) });
    if response.has_focus() || response.hovered() {
        ui.painter().rect_stroke(
            track.expand(2.),
            13.,
            visuals.fg_stroke,
            egui::StrokeKind::Outside,
        );
    }
    let t = ui.ctx().animate_bool(response.id, *on);
    ui.painter().circle_filled(
        egui::pos2(track.left() + 11. + 16. * t, mid),
        8.,
        if *on { SURFACE } else { Color32::WHITE },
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
                    .fill(SURFACE)
                    .inner_margin(9)
                    .corner_radius(9)
                    .show(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            let name = if msg.username.trim().is_empty() {
                                "Anonymous"
                            } else {
                                &msg.username
                            };
                            ui.label(RichText::new(name).strong().color(GREEN));
                            ui.weak(&msg.time);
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
    ui.add_enabled(
        ready && !draft.trim().is_empty(),
        egui::Button::new("Send message"),
    )
    .clicked()
}
