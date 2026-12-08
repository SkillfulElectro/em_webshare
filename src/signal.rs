use self::palette::{INK, LINE, MUTED, PRIMARY, RAISED, SELECTED, SURFACE};
use crate::widgets;
use eframe::egui::{
    self, Align, Align2, Color32, FontId, Pos2, Rect, RichText, Stroke, StrokeKind,
};

pub mod palette {
    use eframe::egui::Color32;

    pub const CANVAS: Color32 = Color32::from_rgb(14, 23, 21);
    pub const SURFACE: Color32 = Color32::from_rgb(23, 37, 34);
    pub const RAISED: Color32 = Color32::from_rgb(32, 52, 44);
    pub const HOVER: Color32 = Color32::from_rgb(48, 73, 64);
    pub const LINE: Color32 = Color32::from_rgb(48, 71, 63);
    pub const OUTLINE: Color32 = Color32::from_rgb(58, 88, 78);
    pub const INK: Color32 = Color32::from_rgb(241, 247, 243);
    pub const MUTED: Color32 = Color32::from_rgb(173, 191, 184);
    pub const PRIMARY: Color32 = Color32::from_rgb(188, 245, 207);
    pub const PRIMARY_HOVER: Color32 = Color32::from_rgb(207, 249, 221);
    pub const PRIMARY_PRESSED: Color32 = Color32::from_rgb(166, 232, 189);
    pub const ON_PRIMARY: Color32 = Color32::from_rgb(16, 32, 27);
    pub const SELECTED: Color32 = Color32::from_rgb(42, 73, 59);
    pub const FOCUS: Color32 = Color32::from_rgb(165, 221, 225);
    pub const WARNING: Color32 = Color32::from_rgb(241, 201, 131);
    pub const DANGER: Color32 = Color32::from_rgb(255, 172, 165);
}

pub const FIELD: Color32 = Color32::from_rgb(13, 26, 22);
pub const CHAT_FIELD: Color32 = Color32::from_rgb(14, 28, 23);
pub const COPY_TILE: Color32 = Color32::from_rgb(35, 57, 48);
pub const COPY_OUTLINE: Color32 = Color32::from_rgb(69, 97, 86);
pub const SUBTLE: Color32 = Color32::from_rgb(16, 30, 26);
#[cfg(not(target_os = "android"))]
pub const TITLE_BAR: Color32 = Color32::from_rgb(21, 34, 30);
pub const ROOM_PILL: Color32 = Color32::from_rgb(36, 63, 52);
pub const ROOM_PILL_OUTLINE: Color32 = Color32::from_rgb(62, 101, 82);
pub const WIDE: f32 = 820.;
pub const DISCOVERY_OUTLINE: Color32 = Color32::from_rgb(47, 74, 64);
const EMPHASIS: &str = "Signal Emphasis";

pub fn install_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    // Noto Sans is bundled under the SIL OFL; keep egui's symbol fallbacks.
    for (name, bytes) in bundled_fonts() {
        fonts
            .font_data
            .insert(name.into(), egui::FontData::from_static(bytes).into());
    }
    let proportional = fonts
        .families
        .entry(egui::FontFamily::Proportional)
        .or_default();
    // The default symbol fonts don't include U+2713, used on Copy buttons.
    proportional.push("Noto Sans Symbols 2".into());
    let mut emphasis = proportional.clone();
    proportional.insert(0, "Noto Sans Regular".into());
    emphasis.splice(0..0, ["Noto Sans Bold".into(), "Noto Sans Regular".into()]);
    fonts
        .families
        .insert(egui::FontFamily::Name(EMPHASIS.into()), emphasis);
    ctx.set_fonts(fonts);
}

pub(crate) fn bundled_fonts() -> impl Iterator<Item = (&'static str, &'static [u8])> {
    use std::sync::OnceLock;

    static REGULAR: OnceLock<Vec<u8>> = OnceLock::new();
    static BOLD: OnceLock<Vec<u8>> = OnceLock::new();
    static SYMBOLS: OnceLock<Vec<u8>> = OnceLock::new();
    [
        (
            "Noto Sans Regular",
            include_bytes!(concat!(env!("OUT_DIR"), "/NotoSans-Regular.deflate")).as_slice(),
            &REGULAR,
        ),
        (
            "Noto Sans Bold",
            include_bytes!(concat!(env!("OUT_DIR"), "/NotoSans-Bold.deflate")).as_slice(),
            &BOLD,
        ),
        (
            "Noto Sans Symbols 2",
            include_bytes!(concat!(
                env!("OUT_DIR"),
                "/NotoSansSymbols2-Regular.deflate"
            ))
            .as_slice(),
            &SYMBOLS,
        ),
    ]
    .into_iter()
    .map(|(name, bytes, inflated)| {
        let font = inflated.get_or_init(|| {
            miniz_oxide::inflate::decompress_to_vec(bytes).expect("unpack bundled typeface")
        });
        (name, font.as_slice())
    })
}

pub fn emphasis(size: f32) -> FontId {
    FontId::new(size, egui::FontFamily::Name(EMPHASIS.into()))
}

#[cfg(test)]
#[test]
fn native_type_keeps_accented_text_and_symbol_fallbacks() {
    let ctx = egui::Context::default();
    install_fonts(&ctx);
    let _ = ctx.run(egui::RawInput::default(), |ctx| {
        ctx.fonts(|fonts| {
            for font in [FontId::proportional(13.), emphasis(15.)] {
                for glyph in ['é', 'Ω', 'Ж', '…', '✓'] {
                    assert!(fonts.has_glyph(&font, glyph), "missing glyph {glyph}");
                }
            }
        });
    });
}

/// A two-stop texture lets egui round the corners and clip the gradient as one shape.
pub fn vertical_gradient(
    painter: &egui::Painter,
    rect: Rect,
    radius: impl Into<egui::CornerRadius>,
    top: Color32,
    bottom: Color32,
) {
    let key = egui::Id::new(("signal-gradient", top, bottom));
    let ctx = painter.ctx();
    let texture = ctx.data(|data| data.get_temp::<egui::TextureHandle>(key));
    let texture = texture.unwrap_or_else(|| {
        let texture = ctx.load_texture(
            "Signal gradient",
            egui::ColorImage::from_rgba_unmultiplied(
                [1, 2],
                &[
                    top.r(),
                    top.g(),
                    top.b(),
                    255,
                    bottom.r(),
                    bottom.g(),
                    bottom.b(),
                    255,
                ],
            ),
            egui::TextureOptions::LINEAR,
        );
        ctx.data_mut(|data| data.insert_temp(key, texture.clone()));
        texture
    });
    painter.add(
        egui::epaint::RectShape::filled(rect, radius, Color32::WHITE).with_texture(
            texture.id(),
            Rect::from_min_max(egui::pos2(0., 0.25), egui::pos2(1., 0.75)),
        ),
    );
}

#[derive(Clone, Copy)]
pub enum Glyph {
    Arrow,
    Chevron,
    External,
    Plus,
    Close,
    Folder,
    File,
    Wifi,
    Shield,
    Heart,
    #[cfg(not(target_os = "android"))]
    Link,
    Globe,
    Edit,
    Copy,
    Check,
}

impl Glyph {
    pub fn paint(self, painter: &egui::Painter, center: Pos2, size: f32, color: Color32) {
        let scale = size / 24.;
        let point = |x: f32, y: f32| center + egui::vec2(x - 12., y - 12.) * scale;
        let stroke = Stroke::new(1.65 * scale, color);
        let line = |points: &[(f32, f32)]| {
            painter.add(egui::Shape::line(
                points.iter().map(|&(x, y)| point(x, y)).collect(),
                stroke,
            ));
        };
        let ellipse = |x: f32, y: f32, rx: f32, ry: f32| {
            painter.add(egui::Shape::ellipse_stroke(
                point(x, y),
                egui::vec2(rx, ry) * scale,
                stroke,
            ));
        };
        match self {
            Self::Check => line(&[(4., 12.), (9., 17.), (20., 6.)]),
            Self::Arrow => {
                line(&[(4., 12.), (20., 12.)]);
                line(&[(14., 6.), (20., 12.), (14., 18.)]);
            }
            Self::Chevron => line(&[(9., 5.), (16., 12.), (9., 19.)]),
            Self::External => {
                line(&[(7., 17.), (17., 7.)]);
                line(&[(8., 7.), (17., 7.), (17., 16.)]);
            }
            Self::Plus => {
                line(&[(5., 12.), (19., 12.)]);
                line(&[(12., 5.), (12., 19.)]);
            }
            Self::Close => {
                line(&[(6., 6.), (18., 18.)]);
                line(&[(18., 6.), (6., 18.)]);
            }
            Self::Folder => line(&[
                (3., 5.),
                (9., 5.),
                (12., 8.),
                (21., 8.),
                (21., 19.),
                (3., 19.),
                (3., 5.),
            ]),
            Self::File => {
                line(&[
                    (5., 3.),
                    (14., 3.),
                    (19., 8.),
                    (19., 21.),
                    (5., 21.),
                    (5., 3.),
                ]);
                line(&[(14., 3.), (14., 8.), (19., 8.)]);
                line(&[(8., 13.), (16., 13.)]);
                line(&[(8., 17.), (14., 17.)]);
            }
            Self::Wifi => {
                // Concentric arcs share the same center as the signal dot.
                for radius in [5.0, 9.0, 13.0] {
                    let arc: Vec<_> = (0..=16)
                        .map(|step| {
                            let angle = (step as f32 / 8. - 1.) * 0.84;
                            point(12. + radius * angle.sin(), 18.5 - radius * angle.cos())
                        })
                        .collect();
                    for end in [arc[0], arc[arc.len() - 1]] {
                        painter.circle_filled(end, stroke.width / 2., color);
                    }
                    painter.add(egui::Shape::line(arc, stroke));
                }
                painter.circle_filled(point(12., 18.5), 1.35 * scale, color);
            }
            Self::Shield => {
                line(&[
                    (12., 2.),
                    (20., 5.),
                    (20., 11.),
                    (18., 17.),
                    (12., 22.),
                    (6., 17.),
                    (4., 11.),
                    (4., 5.),
                    (12., 2.),
                ]);
                line(&[(8., 12.), (11., 15.), (16., 9.)]);
            }
            Self::Heart => {
                let points = (0..=48)
                    .map(|i| {
                        let t = i as f32 / 48. * std::f32::consts::TAU;
                        let y = 13. * t.cos()
                            - 5. * (2. * t).cos()
                            - 2. * (3. * t).cos()
                            - (4. * t).cos();
                        point(12. + 0.58 * 16. * t.sin().powi(3), 11. - 0.58 * y)
                    })
                    .collect();
                painter.add(egui::Shape::line(points, stroke));
            }
            #[cfg(not(target_os = "android"))]
            Self::Link => {
                line(&[
                    (10., 7.),
                    (6., 7.),
                    (3., 9.),
                    (3., 13.),
                    (6., 15.),
                    (10., 15.),
                    (15., 10.),
                ]);
                line(&[
                    (14., 17.),
                    (18., 17.),
                    (21., 15.),
                    (21., 11.),
                    (18., 9.),
                    (14., 9.),
                    (9., 14.),
                ]);
            }
            Self::Globe => {
                ellipse(12., 12., 9., 9.);
                ellipse(12., 12., 4., 9.);
                line(&[(3., 12.), (21., 12.)]);
            }
            Self::Edit => line(&[
                (4., 20.),
                (8., 19.),
                (20., 7.),
                (16., 3.),
                (4., 15.),
                (4., 20.),
            ]),
            Self::Copy => {
                line(&[(8., 8.), (19., 8.), (19., 21.), (8., 21.), (8., 8.)]);
                line(&[(16., 5.), (16., 3.), (4., 3.), (4., 16.), (6., 16.)]);
            }
        }
    }
}

pub fn split(ui: &mut egui::Ui, fraction: f32, mut body: impl FnMut(usize, &mut egui::Ui)) {
    let width = ui.available_width();
    let left_width = (width - 24.) * fraction;
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 24.;
        let widths = [left_width, width - left_width - 24.];
        let height = ui.available_height();
        for (index, width) in widths.into_iter().enumerate() {
            ui.allocate_ui_with_layout(
                egui::vec2(width, height),
                egui::Layout::top_down(Align::Min),
                |ui| {
                    ui.set_width(width);
                    ui.push_id(index, |ui| body(index, ui));
                },
            );
        }
    });
}

pub fn heading(ui: &mut egui::Ui, label: &str, size: f32) {
    ui.label(RichText::new(label).font(emphasis(size)));
}

pub fn row<R>(ui: &mut egui::Ui, height: f32, body: impl FnOnce(&mut egui::Ui) -> R) -> R {
    ui.allocate_ui_with_layout(
        egui::vec2(ui.available_width(), height),
        egui::Layout::left_to_right(Align::Center),
        |ui| {
            ui.set_min_height(height);
            body(ui)
        },
    )
    .inner
}

pub fn section(ui: &mut egui::Ui, label: &str, size: f32, right: impl FnOnce(&mut egui::Ui)) {
    row(ui, 32., |ui| {
        heading(ui, label, size);
        ui.with_layout(egui::Layout::right_to_left(Align::Center), right);
    });
}

pub fn glyph(ui: &mut egui::Ui, icon: Glyph, size: f32, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(egui::Vec2::splat(size), egui::Sense::hover());
    icon.paint(ui.painter(), rect.center(), size, color);
}

pub fn disclosure<R>(
    ui: &mut egui::Ui,
    label: &str,
    icon: Option<Glyph>,
    height: f32,
    chevron_inset: f32,
    force_open: bool,
    body: impl FnOnce(&mut egui::Ui) -> R,
) -> Option<R> {
    let id = ui.make_persistent_id(label);
    let mut state =
        egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, false);
    if force_open {
        state.set_open(true);
    }
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), height),
        egui::Sense::click(),
    );
    if response.clicked() {
        state.toggle(ui);
    }
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::Button,
            ui.is_enabled(),
            state.is_open(),
            label,
        )
    });
    let painter = ui.painter().with_clip_rect(rect);
    if response.hovered() {
        painter.rect_filled(rect, 8, RAISED);
    }
    let icon_inset = if icon.is_some() { 27. } else { 0. };
    let chevron_gutter = chevron_inset + 9.;
    let font = FontId::proportional(13.);
    let label_width = rect.width() - chevron_gutter - icon_inset;
    let label = widgets::elide_with_font(&painter, label, &font, label_width.max(0.));
    let galley = painter.layout_no_wrap(label, font, INK);
    let text_x = rect.left() + icon_inset;
    if let Some(icon) = icon.filter(|_| !galley.is_empty()) {
        icon.paint(
            &painter,
            egui::pos2(text_x - icon_inset + 9., rect.center().y),
            19.,
            PRIMARY,
        );
    }
    painter.galley(
        egui::pos2(text_x, rect.center().y - galley.size().y / 2.),
        galley,
        INK,
    );
    let center = rect.right_center() - egui::vec2(chevron_inset, 0.);
    let angle = state.openness(ui.ctx()) * std::f32::consts::PI;
    let rotate = egui::emath::Rot2::from_angle(angle);
    painter.add(egui::Shape::line(
        vec![
            center + rotate * egui::vec2(-4., -2.),
            center + rotate * egui::vec2(0., 2.),
            center + rotate * egui::vec2(4., -2.),
        ],
        Stroke::new(1.7_f32, MUTED),
    ));
    widgets::focus_ring(ui, &response, 8.);
    response.on_hover_cursor(egui::CursorIcon::PointingHand);
    state
        .show_body_unindented(ui, body)
        .map(|result| result.inner)
}

pub fn tile(ui: &mut egui::Ui, glyph: Glyph, size: f32) {
    let (rect, _) = ui.allocate_exact_size(egui::Vec2::splat(size), egui::Sense::hover());
    ui.painter().rect_filled(rect, (size / 4.) as u8, SELECTED);
    glyph.paint(ui.painter(), rect.center(), size * 0.55, PRIMARY);
}

pub fn project_logo(ui: &mut egui::Ui, size: f32) {
    let id = egui::Id::new("emwebshare-project-logo");
    let cached = ui.data(|data| data.get_temp::<egui::TextureHandle>(id));
    let texture = cached.unwrap_or_else(|| {
        let icon = crate::icon();
        let image = egui::ColorImage::from_rgba_unmultiplied(
            [icon.width as usize, icon.height as usize],
            &icon.rgba,
        );
        let texture = ui
            .ctx()
            .load_texture("EMWebShare logo", image, egui::TextureOptions::LINEAR);
        ui.data_mut(|data| data.insert_temp(id, texture.clone()));
        texture
    });
    ui.add(egui::Image::new((texture.id(), egui::Vec2::splat(size))));
}

pub fn rule(ui: &mut egui::Ui) {
    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 1.), egui::Sense::hover());
    ui.painter()
        .hline(rect.x_range(), rect.center().y, Stroke::new(1.0_f32, LINE));
}

pub enum ActionStyle {
    Primary,
    CenteredPrimary,
    Secondary,
}

pub fn action(
    ui: &mut egui::Ui,
    label: &str,
    icon: Glyph,
    width: f32,
    height: f32,
    style: ActionStyle,
    enabled: bool,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(width.min(ui.available_width()), height),
        if enabled && ui.is_enabled() {
            egui::Sense::click()
        } else {
            egui::Sense::hover()
        },
    );
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled && ui.is_enabled(), label)
    });
    let prominent = !matches!(style, ActionStyle::Secondary);
    let (fill, text, outline) = if prominent {
        (
            if response.is_pointer_button_down_on() {
                widgets::PRIMARY_PRESSED
            } else if response.hovered() {
                widgets::PRIMARY_HOVER
            } else {
                PRIMARY
            },
            widgets::ON_PRIMARY,
            Stroke::NONE,
        )
    } else {
        (
            if response.hovered() { SELECTED } else { RAISED },
            INK,
            Stroke::new(1.0_f32, widgets::OUTLINE),
        )
    };
    let painter = ui.painter().with_clip_rect(rect);
    let opacity = if enabled && ui.is_enabled() { 1. } else { 0.55 };
    painter.rect(
        rect,
        if prominent { 14 } else { 10 },
        fill.gamma_multiply(opacity),
        outline,
        StrokeKind::Inside,
    );
    let icon_x = if prominent {
        rect.right() - 29.
    } else {
        rect.left() + 19.
    };
    let (text_x, align, label_width) = match style {
        ActionStyle::CenteredPrimary => {
            (rect.center().x, Align2::CENTER_CENTER, rect.width() - 92.)
        }
        ActionStyle::Primary => (rect.left() + 18., Align2::LEFT_CENTER, rect.width() - 64.),
        ActionStyle::Secondary => (rect.left() + 40., Align2::LEFT_CENTER, rect.width() - 48.),
    };
    icon.paint(
        &painter,
        egui::pos2(icon_x, rect.center().y),
        20.,
        if prominent { text } else { PRIMARY },
    );
    let font = if prominent {
        emphasis(15.)
    } else {
        FontId::proportional(14.)
    };
    painter.text(
        egui::pos2(text_x, rect.center().y),
        align,
        widgets::elide_with_font(&painter, label, &font, label_width.max(0.)),
        font,
        text,
    );
    widgets::focus_ring(ui, &response, 10.);
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

pub fn link_row(ui: &mut egui::Ui, icon: Glyph, label: &str, height: f32) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), height),
        egui::Sense::click(),
    );
    let painter = ui.painter().with_clip_rect(rect);
    if response.hovered() {
        painter.rect_filled(rect, 9, RAISED);
    }
    icon.paint(
        &painter,
        egui::pos2(rect.left() + 11., rect.center().y),
        20.,
        PRIMARY,
    );
    painter.text(
        egui::pos2(rect.left() + 32., rect.center().y),
        Align2::LEFT_CENTER,
        widgets::elide_text(&painter, label, 14., (rect.width() - 64.).max(0.)),
        FontId::proportional(14.),
        INK,
    );
    Glyph::External.paint(
        &painter,
        egui::pos2(rect.right() - 12., rect.center().y),
        16.,
        MUTED,
    );
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Link, true, label));
    widgets::focus_ring(ui, &response, 9.);
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

pub fn host_header(ui: &mut egui::Ui, label: &str, color: Color32, wide: bool) {
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(width, if wide { 95. } else { 101. }),
        egui::Sense::hover(),
    );
    let margin = if wide { 18. } else { 15. };
    let banner = rect
        .expand2(egui::vec2(margin, 0.))
        .with_min_y(rect.top() - margin)
        .with_max_y(rect.bottom() - if wide { 4. } else { 11. });
    let painter = ui.painter().with_clip_rect(banner);
    vertical_gradient(
        &painter,
        banner,
        egui::CornerRadius {
            nw: 19,
            ne: 19,
            sw: 0,
            se: 0,
        },
        Color32::from_rgb(35, 65, 53),
        Color32::from_rgb(27, 51, 43),
    );
    let center = egui::pos2(
        banner.right() - if wide { 98. } else { 73. },
        banner.center().y - if wide { 5. } else { 0. },
    );
    // Keep the ring art away from the rounded upper-right corner.
    let art = painter.with_clip_rect(
        banner
            .with_max_x(banner.right() - 12.)
            .with_min_y(banner.top() + 1.),
    );
    for radius in [17., 29., 41., 53., 65.] {
        art.circle_stroke(
            center,
            radius,
            Stroke::new(1.0_f32, Color32::from_rgb(54, 87, 73)),
        );
    }
    if !wide {
        art.line_segment(
            [center - egui::vec2(66., 0.), center + egui::vec2(66., 0.)],
            Stroke::new(1.0_f32, LINE),
        );
        art.line_segment(
            [center - egui::vec2(0., 60.), center + egui::vec2(0., 60.)],
            Stroke::new(1.0_f32, LINE),
        );
        art.line_segment(
            [center, center + egui::vec2(40., -40.)],
            Stroke::new(1.3_f32, MUTED),
        );
    }
    for (offset, radius) in [
        (egui::Vec2::ZERO, 3.),
        (
            if wide {
                egui::vec2(22., -22.)
            } else {
                egui::vec2(30., -30.)
            },
            2.,
        ),
        (egui::vec2(-48., 12.), 2.),
    ] {
        if wide && offset.x < 0. {
            continue;
        }
        art.circle_filled(center + offset, radius, PRIMARY);
    }
    let icon = Rect::from_min_size(
        banner.min + egui::vec2(if wide { 14. } else { 16. }, if wide { 13. } else { 14. }),
        egui::Vec2::splat(if wide { 29. } else { 32. }),
    );
    if !wide {
        painter.rect_filled(icon, 9, SELECTED);
    }
    Glyph::Wifi.paint(&painter, icon.center(), 20., PRIMARY);
    let badge = Rect::from_min_size(
        icon.right_top() + egui::vec2(if wide { 12. } else { 8. }, if wide { 1. } else { 6. }),
        egui::vec2(if wide { 114. } else { 110. }, if wide { 29. } else { 21. }),
    );
    painter.rect(
        badge,
        if wide { 15 } else { 11 },
        SURFACE,
        Stroke::new(1.0_f32, LINE),
        StrokeKind::Inside,
    );
    painter.circle_filled(badge.left_center() + egui::vec2(11., 0.), 3., color);
    painter.text(
        badge.left_center() + egui::vec2(22., 0.),
        Align2::LEFT_CENTER,
        label,
        FontId::proportional(12.),
        color,
    );
    painter.text(
        banner.left_top() + egui::vec2(if wide { 18. } else { 16. }, if wide { 51. } else { 50. }),
        Align2::LEFT_TOP,
        "Host a room",
        emphasis(if wide { 27. } else { 24. }),
        INK,
    );
    if !wide {
        painter.text(
            banner.left_top() + egui::vec2(17., 81.),
            Align2::LEFT_TOP,
            "Share from this device",
            FontId::proportional(12.),
            MUTED,
        );
    }
}

pub fn empty_files(ui: &mut egui::Ui, wide: bool) {
    if wide {
        ui.add_space(57.);
        ui.vertical_centered(|ui| {
            tile(ui, Glyph::File, 66.);
            ui.add_space(10.);
            heading(ui, "No files shared yet", 17.);
            ui.label(
                RichText::new("Add files or a folder to get started.")
                    .size(13.)
                    .color(MUTED),
            );
        });
    } else {
        egui::Frame::new()
            .fill(SURFACE)
            .stroke(Stroke::new(1.0_f32, LINE))
            .corner_radius(19)
            .inner_margin(14)
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                row(ui, 82., |ui| {
                    tile(ui, Glyph::File, 50.);
                    ui.vertical(|ui| {
                        heading(ui, "No files shared yet", 16.);
                        ui.add(
                            egui::Label::new(
                                RichText::new("Add files or a folder to get started.")
                                    .size(12.)
                                    .color(MUTED),
                            )
                            .wrap(),
                        );
                    });
                });
            });
    }
}
