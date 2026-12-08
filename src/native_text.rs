//! Read-only UI text. Keep egui's editor and its platform IME integration separate
//! from shaping: a visual glyph order is not a valid selection or clipboard order.

use cosmic_text::{
    fontdb, Attrs, Buffer, Ellipsize, EllipsizeHeightLimit, FontSystem, Metrics, PhysicalGlyph,
    Shaping, SwashCache, Weight, Wrap,
};
use eframe::egui::{self, Color32, FontId, Galley, Painter, Pos2, Rect, Vec2};
use parking_lot::Mutex;
use std::sync::Arc;

/// Leave ordinary Signal typography on egui's existing path.
pub(crate) fn needs_shaping(text: &str) -> bool {
    text.chars().any(|c| {
        !matches!(c, '\u{0}'..='\u{024f}' | '\u{0370}'..='\u{052f}' | '\u{1e00}'..='\u{1eff}'
            | '\u{2010}'..='\u{2027}' | '\u{2030}'..='\u{205e}' | '✓')
    })
}

struct Engine {
    fonts: FontSystem,
    raster: SwashCache,
}

impl Default for Engine {
    fn default() -> Self {
        let mut db = fontdb::Database::new();
        #[cfg(target_os = "android")]
        for dir in [
            "/system/fonts",
            "/product/fonts",
            "/system_ext/fonts",
            "/vendor/fonts",
        ] {
            db.load_fonts_dir(dir);
        }
        #[cfg(not(target_os = "android"))]
        db.load_system_fonts();
        for (_, bytes) in crate::signal::bundled_fonts() {
            db.load_font_data(bytes);
        }
        db.set_sans_serif_family("Noto Sans");
        Self {
            fonts: FontSystem::new_with_locale_and_db(
                std::env::var("LC_ALL")
                    .or_else(|_| std::env::var("LC_CTYPE"))
                    .or_else(|_| std::env::var("LANG"))
                    .map(|locale| {
                        locale
                            .split('.')
                            .next()
                            .unwrap_or("en-US")
                            .replace('_', "-")
                    })
                    .unwrap_or_else(|_| "en-US".into()),
                db,
            ),
            raster: SwashCache::new(),
        }
    }
}

struct Line {
    y: f32,
    height: f32,
    width: f32,
    rtl: bool,
    glyphs: Vec<PhysicalGlyph>,
}

pub(crate) struct Shaped {
    engine: Arc<Mutex<Engine>>,
    lines: Vec<Line>,
    size_px: Vec2,
    scale: f32,
}

#[derive(Clone, Copy, Hash)]
struct LayoutKey<'a> {
    text: &'a str,
    size: u32,
    scale: u32,
    width: u32,
    bold: bool,
    rows: Option<usize>,
}

#[derive(Default)]
struct TextLayout(Option<Arc<Mutex<Engine>>>);

impl egui::cache::ComputerMut<LayoutKey<'_>, Arc<Shaped>> for TextLayout {
    fn compute(&mut self, key: LayoutKey<'_>) -> Arc<Shaped> {
        let engine = self
            .0
            .get_or_insert_with(|| Arc::new(Mutex::new(Engine::default())));
        let scale = f32::from_bits(key.scale);
        let size = f32::from_bits(key.size) * scale;
        let width = f32::from_bits(key.width);
        let mut buffer = Buffer::new_empty(Metrics::new(size, (size * 1.45).ceil()));
        buffer.set_size(Some(width), None);
        buffer.set_wrap(if key.rows == Some(1) {
            Wrap::None
        } else {
            Wrap::WordOrGlyph
        });
        if let Some(rows) = key.rows {
            buffer.set_ellipsize(Ellipsize::End(EllipsizeHeightLimit::Lines(rows)));
        }
        let attrs = Attrs::new().weight(if key.bold {
            Weight::BOLD
        } else {
            Weight::NORMAL
        });
        buffer.set_text(key.text, &attrs, Shaping::Advanced, None);
        buffer.shape_until_scroll(&mut engine.lock().fonts, false);
        let mut size_px = Vec2::ZERO;
        let lines = buffer
            .layout_runs()
            .take(key.rows.unwrap_or(usize::MAX))
            .map(|run| {
                size_px.x = size_px.x.max(run.line_w.min(width));
                size_px.y = run.line_top + run.line_height;
                // Cosmic positions RTL rows at the right edge of the wrap box.
                // Paint relative to the actual row width, then align inside our block.
                let x0 = if run.rtl { width - run.line_w } else { 0. };
                Line {
                    y: run.line_top,
                    height: run.line_height,
                    width: run.line_w.min(width),
                    rtl: run.rtl,
                    glyphs: run
                        .glyphs
                        .iter()
                        .map(|glyph| glyph.physical((-x0, run.line_y - run.line_top), 1.))
                        .collect(),
                }
            })
            .collect();
        Arc::new(Shaped {
            engine: engine.clone(),
            lines,
            size_px,
            scale,
        })
    }
}

#[derive(Clone, Copy)]
struct RasterKey<'a> {
    textures: &'a Arc<egui::mutex::RwLock<egui::epaint::textures::TextureManager>>,
    layout: &'a Shaped,
    row: usize,
    color: Color32,
}

impl std::hash::Hash for RasterKey<'_> {
    fn hash<H: std::hash::Hasher>(&self, hasher: &mut H) {
        // Different layouts with identical glyph positions can reuse a texture.
        for glyph in &self.layout.lines[self.row].glyphs {
            glyph.cache_key.hash(hasher);
            glyph.x.hash(hasher);
            glyph.y.hash(hasher);
        }
        self.layout.lines[self.row].width.to_bits().hash(hasher);
        self.layout.lines[self.row].height.to_bits().hash(hasher);
        self.color.hash(hasher);
    }
}

// Textures are only kept while painted, not for every line of chat history.
type RowCache = egui::cache::FrameCache<egui::TextureHandle, TextRaster>;
type LayoutCache = egui::cache::FrameCache<Arc<Shaped>, TextLayout>;

#[derive(Default)]
struct TextRaster;

const PAD: i32 = 3;

impl egui::cache::ComputerMut<RasterKey<'_>, egui::TextureHandle> for TextRaster {
    fn compute(&mut self, key: RasterKey<'_>) -> egui::TextureHandle {
        let Engine { fonts, raster } = &mut *key.layout.engine.lock();
        let line = &key.layout.lines[key.row];
        let width = (line.width.ceil() as i32 + 2 * PAD).max(1) as usize;
        let height = (line.height.ceil() as i32 + 2 * PAD).max(1) as usize;
        let mut image = egui::ColorImage::new([width, height], Color32::TRANSPARENT);
        let [r, g, b, a] = key.color.to_srgba_unmultiplied();
        let color = cosmic_text::Color::rgba(r, g, b, a);
        if raster.image_cache.len() > 2048 {
            raster.image_cache.clear();
        }
        for glyph in &line.glyphs {
            raster.with_pixels(fonts, glyph.cache_key, color, |x, y, pixel| {
                let x = (x + glyph.x + PAD) as usize;
                let y = (y + glyph.y + PAD) as usize;
                if x < width && y < height && pixel.a() != 0 {
                    let dst = &mut image.pixels[y * width + x];
                    let src =
                        Color32::from_rgba_unmultiplied(pixel.r(), pixel.g(), pixel.b(), pixel.a());
                    *dst = src + dst.gamma_multiply(1. - f32::from(pixel.a()) / 255.);
                }
            });
        }
        let id = key.textures.write().alloc(
            "shaped text".into(),
            image.into(),
            egui::TextureOptions::LINEAR,
        );
        egui::TextureHandle::new(key.textures.clone(), id)
    }
}

pub(crate) enum Text {
    Galley(Arc<Galley>),
    Shaped(Arc<Shaped>, Color32),
}

impl Text {
    pub(crate) fn size(&self) -> Vec2 {
        match self {
            Self::Galley(galley) => galley.size(),
            Self::Shaped(layout, _) => layout.size_px / layout.scale,
        }
    }

    pub(crate) fn paint(&self, painter: &Painter, pos: Pos2) {
        match self {
            Self::Galley(galley) => painter.galley(pos, galley.clone(), Color32::WHITE),
            Self::Shaped(layout, color) => {
                let ctx = painter.ctx();
                let scale = layout.scale;
                let pos = painter.round_pos_to_pixels(pos);
                let textures = ctx.tex_manager();
                for (row, line) in layout.lines.iter().enumerate() {
                    if line.glyphs.is_empty() {
                        continue;
                    }
                    let x = if line.rtl {
                        layout.size_px.x - line.width
                    } else {
                        0.
                    };
                    let min = pos + egui::vec2(x.round() - PAD as f32, line.y - PAD as f32) / scale;
                    let size = egui::vec2(
                        line.width.ceil() + 2. * PAD as f32,
                        line.height.ceil() + 2. * PAD as f32,
                    ) / scale;
                    let rect = Rect::from_min_size(min, size);
                    if !painter.clip_rect().intersects(rect) {
                        continue;
                    }
                    let key = RasterKey {
                        textures: &textures,
                        layout,
                        row,
                        color: *color,
                    };
                    let texture =
                        ctx.memory_mut(|memory| memory.caches.cache::<RowCache>().get(key));
                    painter.image(
                        texture.id(),
                        rect,
                        Rect::from_min_max(Pos2::ZERO, egui::pos2(1., 1.)),
                        Color32::WHITE,
                    );
                }
            }
        }
    }
}

pub(crate) fn layout(
    ctx: &egui::Context,
    text: &str,
    font: FontId,
    color: Color32,
    width: f32,
    rows: Option<usize>,
) -> Text {
    if needs_shaping(text) && ctx.input(|input| input.max_texture_side) > 16 {
        let scale = ctx.pixels_per_point();
        let max_width = ctx.input(|input| input.max_texture_side) as f32 - 2. * PAD as f32;
        let width = (width * scale).round().clamp(1., max_width);
        let key = LayoutKey {
            text,
            size: font.size.to_bits(),
            scale: scale.to_bits(),
            width: width.to_bits(),
            bold: matches!(font.family, egui::FontFamily::Name(_)),
            rows,
        };
        let shaped = ctx.memory_mut(|memory| memory.caches.cache::<LayoutCache>().get(key));
        return Text::Shaped(shaped, color);
    }
    let mut job = egui::text::LayoutJob::simple(text.to_owned(), font, color, width);
    job.wrap.max_rows = rows.unwrap_or(usize::MAX);
    Text::Galley(ctx.fonts(|fonts| fonts.layout_job(job)))
}

pub(crate) fn label(ui: &mut egui::Ui, text: &str, font: FontId, color: Color32) -> egui::Response {
    let block = layout(ui.ctx(), text, font, color, ui.available_width(), None);
    show(ui, text, &block)
}

pub(crate) fn show(ui: &mut egui::Ui, text: &str, block: &Text) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(block.size(), egui::Sense::hover());
    block.paint(ui.painter(), rect.min);
    response
        .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Label, ui.is_enabled(), text));
    response
}

pub(crate) fn single_line(
    painter: &Painter,
    pos: Pos2,
    align: egui::Align2,
    text: &str,
    font: FontId,
    color: Color32,
    width: f32,
) -> Rect {
    if !needs_shaping(text) {
        let fitted = crate::widgets::elide_with_font(painter, text, &font, width);
        return painter.text(pos, align, fitted, font, color);
    }
    let text = text.lines().next().unwrap_or_default();
    let block = layout(painter.ctx(), text, font, color, width, Some(1));
    let rect = align.anchor_size(pos, block.size());
    block.paint(painter, rect.min);
    rect
}
