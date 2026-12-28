//! Shaped UI labels and chat drafts. Visual glyph order is separate from the
//! logical UTF-8 used by editing and the clipboard.

use ab_glyph::{Font as _, FontRef};
use cosmic_text::{
    fontdb, Attrs, Buffer, Ellipsize, EllipsizeHeightLimit, Family, FontSystem, Metrics,
    PhysicalGlyph, Shaping, SwashCache, Weight, Wrap,
};
use eframe::egui::emath::GuiRounding as _;
use eframe::egui::{self, Color32, FontId, Galley, Painter, Pos2, Rect, Vec2};
use parking_lot::Mutex;
use std::collections::HashSet;
use std::sync::Arc;
use unicode_properties::{EmojiStatus, UnicodeEmoji as _};
use unicode_segmentation::UnicodeSegmentation as _;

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
    emoji_family: Option<&'static str>,
    #[cfg(target_os = "android")]
    emoji_bitmaps:
        std::collections::HashMap<(Arc<str>, u32), Option<crate::android_host::EmojiBitmap>>,
}

fn engine(ctx: &egui::Context) -> Arc<Mutex<Engine>> {
    let id = egui::Id::new("native-text-engine");
    ctx.data_mut(|data| {
        data.get_temp_mut_or_insert_with(id, || Arc::new(Mutex::new(Engine::default())))
            .clone()
    })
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
            db.load_font_source(fontdb::Source::Binary(Arc::new(bytes)));
        }
        db.set_sans_serif_family("Noto Sans");
        let emoji_family = ["Noto Color Emoji", "Segoe UI Emoji", "Apple Color Emoji"]
            .into_iter()
            .find(|family| {
                db.faces()
                    .any(|face| face.families.iter().any(|(name, _)| name == family))
            });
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
            emoji_family,
            #[cfg(target_os = "android")]
            emoji_bitmaps: Default::default(),
        }
    }
}

fn emoji_presentation(cluster: &str) -> bool {
    !cluster.contains('\u{fe0e}')
        && cluster.chars().next().is_some_and(|base| {
            base.is_emoji_char()
                && (cluster.contains(['\u{fe0f}', '\u{20e3}', '\u{200d}'])
                    || matches!(
                        base.emoji_status(),
                        EmojiStatus::EmojiPresentation
                            | EmojiStatus::EmojiPresentationAndEmojiComponent
                            | EmojiStatus::EmojiPresentationAndModifierBase
                            | EmojiStatus::EmojiPresentationAndModifierAndEmojiComponent
                    ))
        })
}

fn emoji_spans(text: &str) -> impl Iterator<Item = (&str, bool)> {
    let mut mode = None;
    let starts = text
        .grapheme_indices(true)
        .filter_map(move |(start, cluster)| {
            let presentation = emoji_presentation(cluster);
            (mode.replace(presentation) != Some(presentation)).then_some((start, presentation))
        });
    let mut starts = starts.peekable();
    std::iter::from_fn(move || {
        let (start, presentation) = starts.next()?;
        let end = starts.peek().map_or(text.len(), |&(next, _)| next);
        Some((&text[start..end], presentation))
    })
}

struct Line {
    y: f32,
    height: f32,
    width: f32,
    rtl: bool,
    glyphs: Vec<PhysicalGlyph>,
    #[cfg(target_os = "android")]
    emoji: Vec<PlatformEmoji>,
}

#[cfg(target_os = "android")]
#[derive(Hash)]
struct PlatformEmoji {
    glyph: usize,
    cluster: Arc<str>,
    first: bool,
}

#[cfg(target_os = "android")]
#[derive(Default)]
struct ParagraphEmoji {
    line: Option<usize>,
    clusters: Vec<(usize, Arc<str>, bool)>,
}

#[cfg(target_os = "android")]
impl ParagraphEmoji {
    fn visible(&mut self, run: &cosmic_text::LayoutRun<'_>) -> Vec<PlatformEmoji> {
        if self.line != Some(run.line_i) {
            self.line = Some(run.line_i);
            self.clusters.clear();
            self.clusters.extend(
                run.text
                    .grapheme_indices(true)
                    .filter(|(_, text)| emoji_presentation(text))
                    .map(|(start, text)| (start, Arc::<str>::from(text), false)),
            );
        }
        if self.clusters.is_empty() {
            return Vec::new();
        }
        run.glyphs
            .iter()
            .enumerate()
            .filter_map(|(index, glyph)| {
                let slot = self
                    .clusters
                    .partition_point(|(start, _, _)| *start <= glyph.start)
                    .checked_sub(1)?;
                let (start, text, painted) = &mut self.clusters[slot];
                if glyph.start >= *start + text.len() || glyph.start == glyph.end {
                    return None;
                }
                Some(PlatformEmoji {
                    glyph: index,
                    cluster: text.clone(),
                    first: !std::mem::replace(painted, true),
                })
            })
            .collect()
    }
}

pub(crate) struct Shaped {
    engine: Arc<Mutex<Engine>>,
    lines: Vec<Line>,
    size_px: Vec2,
    scale: f32,
    pub(crate) editor_rows: Vec<EditorRow>,
}

/// Visual hit targets carry byte offsets into the unchanged draft.
pub(crate) struct EditorRow {
    pub(crate) top: f32,
    pub(crate) height: f32,
    pub(crate) cells: Vec<EditorCell>,
    pub(crate) empty_offset: usize,
}

pub(crate) struct EditorCell {
    pub(crate) left: f32,
    pub(crate) right: f32,
    pub(crate) before: usize,
    pub(crate) after: usize,
}

impl EditorRow {
    fn new(
        run: &cosmic_text::LayoutRun<'_>,
        offset: usize,
        scale: f32,
        boundaries: &[usize],
    ) -> Self {
        let mut cells: Vec<EditorCell> = Vec::new();
        for glyph in run.glyphs {
            if glyph.start == glyph.end {
                continue;
            }
            // A font can emit separate shaping clusters for pieces of one
            // grapheme. Find boundaries in the original paragraph, not inside
            // each glyph, so clicking never splits accents or emoji sequences.
            let start = boundaries.partition_point(|&byte| byte <= glyph.start) - 1;
            let end = boundaries.partition_point(|&byte| byte < glyph.end);
            let count = end - start;
            let width = glyph.w / count as f32;
            for (column, pair) in boundaries[start..=end].windows(2).enumerate() {
                let start = offset + pair[0];
                let end = offset + pair[1];
                let (before, after, column) = if glyph.level.is_rtl() {
                    (end, start, count - column - 1)
                } else {
                    (start, end, column)
                };
                let x = glyph.x + width * column as f32;
                let left = x / scale;
                let right = (x + width) / scale;
                if let Some(last) = cells
                    .last_mut()
                    .filter(|last| last.before == before && last.after == after)
                {
                    last.left = last.left.min(left);
                    last.right = last.right.max(right);
                } else {
                    cells.push(EditorCell {
                        left,
                        right,
                        before,
                        after,
                    });
                }
            }
        }
        cells.sort_by(|a, b| a.left.total_cmp(&b.left));
        Self {
            top: run.line_top / scale,
            height: run.line_height / scale,
            cells,
            empty_offset: offset,
        }
    }
}

#[derive(Clone, Copy)]
struct LayoutKey<'a> {
    engine: &'a Arc<Mutex<Engine>>,
    text: &'a str,
    size: u32,
    scale: u32,
    width: u32,
    bold: bool,
    rows: Option<usize>,
    editor: bool,
}

impl std::hash::Hash for LayoutKey<'_> {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        (
            self.text,
            self.size,
            self.scale,
            self.width,
            self.bold,
            self.rows,
            self.editor,
        )
            .hash(state);
    }
}

#[derive(Default)]
struct TextLayout;

impl egui::cache::ComputerMut<LayoutKey<'_>, Arc<Shaped>> for TextLayout {
    fn compute(&mut self, key: LayoutKey<'_>) -> Arc<Shaped> {
        let engine = key.engine;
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
        {
            let mut engine = engine.lock();
            if key.editor {
                use cosmic_text::AttrsList;
                buffer.set_text(key.text, &attrs, Shaping::Advanced, None);
                if let Some(family) = engine.emoji_family {
                    let emoji = attrs.clone().family(Family::Name(family));
                    for line in &mut buffer.lines {
                        let mut list = AttrsList::new(&attrs);
                        let mut start = 0;
                        for (text, is_emoji) in emoji_spans(line.text()) {
                            let end = start + text.len();
                            if is_emoji {
                                list.add_span(start..end, &emoji);
                            }
                            start = end;
                        }
                        line.set_attrs_list(list);
                    }
                }
            } else if let Some(family) = engine
                .emoji_family
                .filter(|_| key.text.graphemes(true).any(emoji_presentation))
            {
                // A regular text font may also provide a monochrome glyph (e.g. 😀).
                // Prefer the system emoji font for the whole grapheme, including ZWJ.
                let emoji = attrs
                    .clone()
                    .family(Family::Name(family))
                    .weight(Weight::NORMAL);
                buffer.set_rich_text(
                    emoji_spans(key.text).map(|(text, is_emoji)| {
                        (
                            text,
                            if is_emoji {
                                emoji.clone()
                            } else {
                                attrs.clone()
                            },
                        )
                    }),
                    &attrs,
                    Shaping::Advanced,
                    None,
                );
            } else {
                buffer.set_text(key.text, &attrs, Shaping::Advanced, None);
            }
            buffer.shape_until_scroll(&mut engine.fonts, false);
        }
        let mut size_px = Vec2::ZERO;
        let mut editor_rows = Vec::new();
        let mut line_starts = Vec::new();
        let mut boundaries = Vec::new();
        let mut boundary_line = None;
        if key.editor {
            let mut offset = 0;
            for line in &buffer.lines {
                line_starts.push(offset);
                offset += line.text().len() + line.ending().as_str().len();
            }
        }
        #[cfg(target_os = "android")]
        let mut emoji = ParagraphEmoji::default();
        let lines = buffer
            .layout_runs()
            .take(key.rows.unwrap_or(usize::MAX))
            .map(|run| {
                size_px.x = size_px.x.max(run.line_w.min(width));
                size_px.y = run.line_top + run.line_height;
                // Cosmic positions RTL rows at the right edge of the wrap box.
                // Paint relative to the actual row width, then align inside our block.
                let x0 = if run.rtl { width - run.line_w } else { 0. };
                if key.editor {
                    if boundary_line != Some(run.line_i) {
                        boundary_line = Some(run.line_i);
                        boundaries.clear();
                        boundaries.extend(run.text.grapheme_indices(true).map(|(byte, _)| byte));
                        boundaries.push(run.text.len());
                    }
                    editor_rows.push(EditorRow::new(
                        &run,
                        line_starts[run.line_i],
                        scale,
                        &boundaries,
                    ));
                }
                Line {
                    y: run.line_top,
                    height: run.line_height,
                    width: run.line_w.min(width),
                    rtl: run.rtl,
                    #[cfg(target_os = "android")]
                    emoji: emoji.visible(&run),
                    glyphs: run
                        .glyphs
                        .iter()
                        .map(|glyph| glyph.physical((-x0, run.line_y - run.line_top), 1.))
                        .collect(),
                }
            })
            .collect();
        if key.editor {
            size_px.x = width;
        }
        Arc::new(Shaped {
            engine: engine.clone(),
            lines,
            size_px,
            scale,
            editor_rows,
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
        #[cfg(target_os = "android")]
        self.layout.lines[self.row].emoji.hash(hasher);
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
        let Engine {
            fonts,
            raster,
            #[cfg(target_os = "android")]
            emoji_bitmaps,
            ..
        } = &mut *key.layout.engine.lock();
        let line = &key.layout.lines[key.row];
        let width = (line.width.ceil() as i32 + 2 * PAD).max(1) as usize;
        let height = (line.height.ceil() as i32 + 2 * PAD).max(1) as usize;
        let mut image = egui::ColorImage::new([width, height], Color32::TRANSPARENT);
        let [r, g, b, a] = key.color.to_srgba_unmultiplied();
        let color = cosmic_text::Color::rgb(r, g, b);
        if raster.image_cache.len() > 2048 {
            raster.image_cache.clear();
        }
        #[cfg(target_os = "android")]
        let mut emoji = line.emoji.iter().peekable();
        for (_index, glyph) in line.glyphs.iter().enumerate() {
            let blend = |x, y, pixel: cosmic_text::Color| {
                let x = (x + glyph.x + PAD) as usize;
                let y = (y + glyph.y + PAD) as usize;
                // Swash supplies coverage or a color bitmap; apply the label alpha to both.
                let alpha = ((u16::from(pixel.a()) * u16::from(a) + 127) / 255) as u8;
                if x < width && y < height && alpha != 0 {
                    let dst = &mut image.pixels[y * width + x];
                    let src =
                        Color32::from_rgba_unmultiplied(pixel.r(), pixel.g(), pixel.b(), alpha);
                    *dst = dst.blend(src);
                }
            };
            #[cfg(target_os = "android")]
            let mut blend = blend;
            #[cfg(target_os = "android")]
            if let Some(entry) = emoji.next_if(|entry| entry.glyph == _index) {
                let size = glyph.cache_key.font_size_bits;
                let bitmap_key = (entry.cluster.clone(), size);
                if emoji_bitmaps.len() >= 128 && !emoji_bitmaps.contains_key(&bitmap_key) {
                    emoji_bitmaps.clear();
                }
                let bitmap = emoji_bitmaps.entry(bitmap_key).or_insert_with(|| {
                    crate::android_host::rasterize_emoji(&entry.cluster, f32::from_bits(size))
                });
                if let Some(bitmap) = bitmap {
                    if entry.first {
                        for (y, row) in bitmap.pixels.chunks_exact(bitmap.width).enumerate() {
                            for (x, pixel) in row.iter().enumerate() {
                                let [a, r, g, b] = pixel.to_be_bytes();
                                blend(
                                    bitmap.left + x as i32,
                                    bitmap.top + y as i32,
                                    cosmic_text::Color::rgba(r, g, b, a),
                                );
                            }
                        }
                    }
                    continue;
                }
            }
            raster.with_pixels(fonts, glyph.cache_key, color, blend);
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
        if !painter.is_visible() {
            return;
        }
        match self {
            Self::Galley(galley) => painter.galley(pos, galley.clone(), Color32::WHITE),
            Self::Shaped(layout, color) => {
                let ctx = painter.ctx();
                let scale = layout.scale;
                let pos = pos.round_to_pixels(scale);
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
        return Text::Shaped(shaped(ctx, text, &font, width, rows, false), color);
    }
    let mut job = egui::text::LayoutJob::simple(text.to_owned(), font, color, width);
    job.wrap.max_rows = rows.unwrap_or(usize::MAX);
    Text::Galley(ctx.fonts(|fonts| fonts.layout_job(job)))
}

pub(crate) fn shaped(
    ctx: &egui::Context,
    text: &str,
    font: &FontId,
    width: f32,
    rows: Option<usize>,
    editor: bool,
) -> Arc<Shaped> {
    let engine = engine(ctx);
    let scale = ctx.pixels_per_point();
    let max_width = (ctx.input(|input| input.max_texture_side) as f32 - 2. * PAD as f32).max(1.);
    let width = (width * scale).round().clamp(1., max_width);
    let key = LayoutKey {
        engine: &engine,
        text,
        size: font.size.to_bits(),
        scale: scale.to_bits(),
        width: width.to_bits(),
        bold: matches!(font.family, egui::FontFamily::Name(_)),
        rows,
        editor,
    };
    ctx.memory_mut(|memory| memory.caches.cache::<LayoutCache>().get(key))
}

#[derive(Clone, Default)]
struct EditorFonts {
    searched: HashSet<char>,
    installed: HashSet<fontdb::ID>,
    bytes: usize,
}

/// Give egui's existing editor outline glyphs for scripts its fonts lack.
/// This preserves its IME and selection behavior; bidi layout and color glyphs
/// are still handled only by the display path and the browser's editor.
pub(crate) fn add_editor_fallbacks(ctx: &egui::Context, text: &str, font: &FontId) {
    use egui::epaint::text::{FontInsert, FontPriority, InsertFontFamily};

    if !needs_shaping(text) {
        return;
    }
    const MAX_BYTES: usize = 32 * 1024 * 1024;
    let id = egui::Id::new("native-editor-fonts");
    let mut state = ctx
        .data_mut(|data| data.remove_temp::<EditorFonts>(id))
        .unwrap_or_default();
    // A system font collection can be tens of MB. Keep the editor's resource
    // usage bounded even when a large, multi-script string is pasted.
    if state.searched.len() > 4096 {
        state.searched.clear();
    }
    let candidates = ctx.fonts(|fonts| {
        let mut unique = HashSet::new();
        text.chars()
            .filter(|ch| !ch.is_whitespace() && !ch.is_control() && !state.searched.contains(ch))
            .filter(|ch| unique.insert(*ch))
            .filter(|ch| !fonts.has_glyph(font, *ch))
            .take(64)
            .collect::<Vec<_>>()
    });
    if !candidates.is_empty() && state.bytes < MAX_BYTES {
        let engine = engine(ctx);
        let mut engine = engine.lock();
        let mut buffer = Buffer::new_empty(Metrics::new(font.size, font.size * 1.45));
        let mut new_fonts = Vec::new();
        for ch in candidates {
            state.searched.insert(ch);
            buffer.set_text(
                ch.encode_utf8(&mut [0; 4]),
                &Attrs::new(),
                Shaping::Advanced,
                None,
            );
            buffer.shape_until_scroll(&mut engine.fonts, false);
            let Some(glyph) = buffer
                .layout_runs()
                .next()
                .and_then(|line| line.glyphs.first())
            else {
                continue;
            };
            if glyph.glyph_id == 0 || state.installed.contains(&glyph.font_id) {
                continue;
            }
            let data = engine
                .fonts
                .db()
                .with_face_data(glyph.font_id, |bytes, index| {
                    if bytes.len() > MAX_BYTES - state.bytes {
                        return None;
                    }
                    let face = FontRef::try_from_slice_and_index(bytes, index).ok()?;
                    face.outline(face.glyph_id(ch))?;
                    Some(egui::FontData {
                        index,
                        ..egui::FontData::from_owned(bytes.to_vec())
                    })
                })
                .flatten();
            if let Some(data) = data {
                state.bytes += data.font.len();
                state.installed.insert(glyph.font_id);
                new_fonts.push(FontInsert {
                    name: format!("System text {:?}", glyph.font_id),
                    data,
                    families: vec![InsertFontFamily {
                        family: egui::FontFamily::Proportional,
                        priority: FontPriority::Lowest,
                    }],
                });
            }
        }
        drop(engine);
        for font in new_fonts {
            ctx.add_font(font);
            ctx.request_repaint();
        }
    }
    ctx.data_mut(|data| data.insert_temp(id, state));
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_emoji_without_splitting_sequences_or_changing_text() {
        let text = "سلام 123 👩🏽‍💻🇮🇷 1️⃣ © ©️ ☀︎";
        assert_eq!(
            emoji_spans(text).collect::<Vec<_>>(),
            vec![
                ("سلام 123 ", false),
                ("👩🏽‍💻🇮🇷", true),
                (" ", false),
                ("1️⃣", true),
                (" © ", false),
                ("©️", true),
                (" ☀︎", false),
            ]
        );
    }

    #[test]
    fn shapes_and_paints_multilingual_text_with_system_fonts() {
        if !std::env::var("EMWS_TEST_SYSTEM_FONTS").is_ok_and(|value| value == "true") {
            return;
        }
        let ctx = egui::Context::default();
        crate::signal::install_fonts(&ctx);
        let font = FontId::proportional(16.);
        let text =
            "سلام دنیا 123\nمرحبا بالعالم (test)\n你好 日本語 한국어\nTiếng Việt नमस्ते தமிழ்\n😀 👩🏽‍💻 🇮🇷";
        let render = || {
            ctx.run(egui::RawInput::default(), |ctx| {
                let block = layout(ctx, text, font.clone(), Color32::WHITE, 360., None);
                let Text::Shaped(shaped, _) = &block else {
                    panic!("expected shaped text")
                };
                assert_eq!(shaped.lines.len(), 5);
                assert!(shaped.lines[0].rtl && shaped.lines[1].rtl && !shaped.lines[2].rtl);
                // Persian's logical beginning is drawn to the right of its next glyphs.
                let first = &shaped.lines[0].glyphs;
                assert!(first[0].x > first[1].x);
                for line in &shaped.lines {
                    assert!(!line.glyphs.is_empty());
                    assert!(line.glyphs.iter().all(|g| g.cache_key.glyph_id != 0));
                }
                block.paint(
                    &ctx.layer_painter(egui::LayerId::background()),
                    egui::pos2(6., 6.),
                );
            })
        };
        let output = render();
        let rows = output
            .textures_delta
            .set
            .iter()
            .filter_map(|(_, delta)| match &delta.image {
                egui::ImageData::Color(image) => Some(image),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(rows.len(), 5);
        assert!(rows.iter().all(|row| row.pixels.iter().any(|p| p.a() != 0)));
        assert!(
            rows[4]
                .pixels
                .iter()
                .any(|p| p.a() == 255 && p.r() > p.b().saturating_add(32)),
            "emoji should have color"
        );
        assert!(
            render().textures_delta.set.is_empty(),
            "a repaint should reuse the row textures"
        );
    }
}
