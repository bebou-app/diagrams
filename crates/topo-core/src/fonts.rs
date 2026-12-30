//! Pure-Rust typography engine backed by `cosmic-text` + `wuff` (WOFF2 decompression).
//!
//! Strictly loads ONLY explicitly registered `.woff2`/TTF/OTF font bytes (never scans system
//! fonts) so text metrics, line breaks, and glyph placement are 100% deterministic across CLI,
//! tests, and `wasm32-unknown-unknown`.

use cosmic_text::{
    Attrs, Buffer, Command as GlyphCommand, Family, FontSystem, Metrics, Shaping, SwashCache,
    SwashContent, Weight, fontdb,
};
use rustc_hash::FxHashMap;
use serde::{Deserialize, Serialize};
use tiny_skia::{Color, FillRule, Mask, PathBuilder, Pixmap, Rect, Transform};

use crate::themes::Rgba;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum FontFamilyKind {
    #[default]
    Ui,
    Mono,
    Sketch,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum TextAlign {
    #[default]
    Left,
    Center,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum TextBaseline {
    Alphabetic,
    Top,
    #[default]
    Middle,
    Bottom,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct FontStyle {
    pub family: FontFamilyKind,
    pub weight: u16,
    pub size_px: f32,
}

impl FontStyle {
    pub const fn new(family: FontFamilyKind, weight: u16, size_px: f32) -> Self {
        Self {
            family,
            weight,
            size_px,
        }
    }

    pub const fn ui(weight: u16, size_px: f32) -> Self {
        Self::new(FontFamilyKind::Ui, weight, size_px)
    }

    pub const fn mono(weight: u16, size_px: f32) -> Self {
        Self::new(FontFamilyKind::Mono, weight, size_px)
    }

    pub const fn sketch(weight: u16, size_px: f32) -> Self {
        Self::new(FontFamilyKind::Sketch, weight, size_px)
    }
}

#[inline]
pub fn rgba_to_skia(c: Rgba) -> Color {
    Color::from_rgba8(c.r, c.g, c.b, c.a)
}

/// Pure-Rust font registry holding an isolated `cosmic_text::FontSystem` and `SwashCache`.
pub struct FontRegistry {
    font_system: FontSystem,
    swash_cache: SwashCache,
    ui_family: Option<(String, Vec<u16>)>,
    mono_family: Option<(String, Vec<u16>)>,
    sketch_family: Option<(String, Vec<u16>)>,
    loaded_faces: usize,
    measure_cache: FxHashMap<(FontFamilyKind, u16, u32, String), f32>,
}

impl Default for FontRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl FontRegistry {
    /// Creates an empty font registry with zero system font scanning.
    pub fn new() -> Self {
        let db = fontdb::Database::new();
        let font_system = FontSystem::new_with_locale_and_db("en-US".to_string(), db);
        Self {
            font_system,
            swash_cache: SwashCache::new(),
            ui_family: None,
            mono_family: None,
            sketch_family: None,
            loaded_faces: 0,
            measure_cache: FxHashMap::default(),
        }
    }

    /// Creates a registry preloaded with the 5 bundled `.woff2` fonts embedded via `include_bytes!`.
    #[cfg(feature = "bundled-fonts")]
    pub fn with_bundled_fonts() -> Self {
        let mut reg = Self::new();
        const FONTS: &[&[u8]] = &[
            include_bytes!("../../../assets/fonts/Inter-500.woff2"),
            include_bytes!("../../../assets/fonts/Inter-600.woff2"),
            include_bytes!("../../../assets/fonts/Inter-700.woff2"),
            include_bytes!("../../../assets/fonts/JetBrainsMono-Medium.woff2"),
            include_bytes!("../../../assets/fonts/Virgil.woff2"),
        ];
        for bytes in FONTS {
            if let Err(err) = reg.register_woff2(bytes) {
                panic!("failed to load bundled font: {err}");
            }
        }
        reg
    }

    /// Loads the 5 canonical `.woff2` fonts from a directory on disk (native/test helper).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn from_font_dir(dir: impl AsRef<std::path::Path>) -> Result<Self, String> {
        let dir = dir.as_ref();
        let names = [
            "Inter-500.woff2",
            "Inter-600.woff2",
            "Inter-700.woff2",
            "JetBrainsMono-Medium.woff2",
            "Virgil.woff2",
        ];
        let mut reg = Self::new();
        for name in names {
            let path = dir.join(name);
            let bytes = std::fs::read(&path)
                .map_err(|e| format!("failed to read {}: {e}", path.display()))?;
            reg.register_woff2(&bytes)
                .map_err(|e| format!("failed to register {name}: {e}"))?;
        }
        Ok(reg)
    }

    /// Decompresses a `.woff2` byte slice and registers its font face(s).
    pub fn register_woff2(&mut self, bytes: &[u8]) -> Result<(), String> {
        let decompressed = wuff::decompress_woff2(bytes)
            .map_err(|e| format!("wuff::decompress_woff2 failed: {e:?}"))?;
        self.register_font_data(decompressed);
        Ok(())
    }

    /// Registers raw TTF/OTF/TTC font bytes.
    pub fn register_font_data(&mut self, bytes: Vec<u8>) {
        self.font_system.db_mut().load_font_data(bytes);
        self.refresh_family_names();
        self.measure_cache.clear();
    }

    pub fn loaded_face_count(&self) -> usize {
        self.loaded_faces
    }

    fn refresh_family_names(&mut self) {
        let db = self.font_system.db();
        self.loaded_faces = db.faces().count();
        self.ui_family = find_family_by_hint(db, &["Inter", "SF Pro Text", "Helvetica"]);
        self.mono_family = find_family_by_hint(db, &["JetBrains Mono", "SF Mono", "Menlo"]);
        self.sketch_family =
            find_family_by_hint(db, &["Virgil", "Shantell Sans", "ShantellSans", "Chalkboard"]);
    }

    /// Returns discovered `(family_name, available_weights)` for each slot.
    pub fn discovered_families(
        &self,
    ) -> (
        Option<(&str, &[u16])>,
        Option<(&str, &[u16])>,
        Option<(&str, &[u16])>,
    ) {
        (
            self.ui_family.as_ref().map(|(n, w)| (n.as_str(), w.as_slice())),
            self.mono_family.as_ref().map(|(n, w)| (n.as_str(), w.as_slice())),
            self.sketch_family.as_ref().map(|(n, w)| (n.as_str(), w.as_slice())),
        )
    }

    /// Lists all loaded `(family_name, weight)` entries in the isolated `fontdb`.
    pub fn loaded_face_descriptors(&self) -> Vec<(String, u16)> {
        self.font_system
            .db()
            .faces()
            .map(|f| {
                let name = f
                    .families
                    .first()
                    .map(|(n, _)| n.clone())
                    .unwrap_or_default();
                (name, f.weight.0)
            })
            .collect()
    }

    /// Measures single-line advance width in logical px using `cosmic-text` (or a deterministic
    /// fallback heuristic when zero fonts have been registered yet).
    pub fn measure_text(&mut self, text: &str, style: FontStyle) -> f32 {
        if text.is_empty() || style.size_px <= 0.0 {
            return 0.0;
        }
        if self.loaded_faces == 0 {
            return estimate_text_width_fallback(text, style);
        }
        let size_key = (style.size_px * 100.0).round() as u32;
        let cache_key = (style.family, style.weight, size_key, text.to_string());
        if let Some(&w) = self.measure_cache.get(&cache_key) {
            return w;
        }
        let width = self.shape_single_line(text, style).width;
        if self.measure_cache.len() > 8192 {
            self.measure_cache.clear();
        }
        self.measure_cache.insert(cache_key, width);
        width
    }

    /// Truncates `text` with `…` on char boundaries so its measured width fits within `max_w`.
    /// Returns `(fitted, measured_w, truncated)`.
    pub fn fit_text(&mut self, text: &str, max_w: f32, style: FontStyle) -> (String, f32, bool) {
        if max_w <= 8.0 || text.is_empty() {
            return (String::new(), 0.0, !text.is_empty());
        }
        let full_w = self.measure_text(text, style);
        if full_w <= max_w {
            return (text.to_string(), full_w, false);
        }
        const ELL: &str = "…";
        let ell_w = self.measure_text(ELL, style);
        if ell_w > max_w {
            return (String::new(), 0.0, true);
        }
        let chars: Vec<char> = text.chars().collect();
        let mut lo = 0usize;
        let mut hi = chars.len();
        let mut best_str = ELL.to_string();
        let mut best_w = ell_w;
        while lo < hi {
            let mid = (lo + hi + 1) / 2;
            let mut candidate: String = chars[..mid].iter().collect();
            candidate.push('…');
            let w = self.measure_text(&candidate, style);
            if w <= max_w {
                lo = mid;
                best_str = candidate;
                best_w = w;
            } else {
                hi = mid - 1;
            }
        }
        (best_str, best_w, true)
    }

    /// Draws a single line of text onto `pixmap` in pixel coordinates with optional rectangular clip.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_text_to_pixmap(
        &mut self,
        pixmap: &mut Pixmap,
        text: &str,
        x: f32,
        y: f32,
        style: FontStyle,
        color: Color,
        align: TextAlign,
        baseline: TextBaseline,
        clip: Option<Rect>,
    ) {
        if let Some(clip_rect) = clip {
            let mut mask = Mask::new(pixmap.width(), pixmap.height());
            if let Some(m) = mask.as_mut() {
                let path = PathBuilder::from_rect(clip_rect);
                m.fill_path(&path, FillRule::Winding, true, Transform::identity());
                self.draw_text_transformed(
                    pixmap,
                    text,
                    x,
                    y,
                    style,
                    color,
                    align,
                    baseline,
                    Transform::identity(),
                    Some(m),
                );
                return;
            }
        }
        self.draw_text_transformed(
            pixmap,
            text,
            x,
            y,
            style,
            color,
            align,
            baseline,
            Transform::identity(),
            None,
        );
    }

    /// Draws a single line of text with an arbitrary `tiny_skia::Transform` and optional `Mask`.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_text_transformed(
        &mut self,
        pixmap: &mut Pixmap,
        text: &str,
        x: f32,
        y: f32,
        style: FontStyle,
        color: Color,
        align: TextAlign,
        baseline: TextBaseline,
        transform: Transform,
        clip_mask: Option<&Mask>,
    ) {
        if text.is_empty() || style.size_px <= 0.0 || color.alpha() <= 0.0 || self.loaded_faces == 0
        {
            return;
        }
        let shaped = self.shape_single_line(text, style);
        let lx = align_origin_x(x, shaped.width, align);
        let ly = baseline_origin_y(y, shaped.ascent, shaped.descent, baseline);

        let mut pb = PathBuilder::new();
        let mut bitmaps = Vec::new();
        for g in &shaped.glyphs {
            let gx = lx + g.x;
            let gy = ly + g.y;
            if let Some(commands) = self
                .swash_cache
                .get_outline_commands(&mut self.font_system, g.cache_key)
            {
                for cmd in commands {
                    match *cmd {
                        GlyphCommand::MoveTo(p) => pb.move_to(gx + p.x, gy - p.y),
                        GlyphCommand::LineTo(p) => pb.line_to(gx + p.x, gy - p.y),
                        GlyphCommand::QuadTo(c, p) => {
                            pb.quad_to(gx + c.x, gy - c.y, gx + p.x, gy - p.y);
                        }
                        GlyphCommand::CurveTo(c1, c2, p) => {
                            pb.cubic_to(
                                gx + c1.x,
                                gy - c1.y,
                                gx + c2.x,
                                gy - c2.y,
                                gx + p.x,
                                gy - p.y,
                            );
                        }
                        GlyphCommand::Close => pb.close(),
                    }
                }
            } else if let Some(img) = self
                .swash_cache
                .get_image(&mut self.font_system, g.cache_key)
            {
                if img.placement.width > 0 && img.placement.height > 0 {
                    bitmaps.push((
                        gx + img.placement.left as f32,
                        gy - img.placement.top as f32,
                        img.placement.width,
                        img.placement.height,
                        img.content,
                        img.data.clone(),
                    ));
                }
            }
        }

        if let Some(path) = pb.finish() {
            let mut paint = tiny_skia::Paint::default();
            paint.set_color(color);
            paint.anti_alias = true;
            pixmap.fill_path(&path, &paint, FillRule::Winding, transform, clip_mask);
        }

        if !bitmaps.is_empty() {
            let base_r = (color.red().clamp(0.0, 1.0) * 255.0).round() as u32;
            let base_g = (color.green().clamp(0.0, 1.0) * 255.0).round() as u32;
            let base_b = (color.blue().clamp(0.0, 1.0) * 255.0).round() as u32;
            let base_a = color.alpha().clamp(0.0, 1.0);
            for (bx, by, bw, bh, content, data) in bitmaps {
                let Some(mut pm) = Pixmap::new(bw, bh) else {
                    continue;
                };
                let dst = pm.data_mut();
                match content {
                    SwashContent::Color => {
                        for (src_px, dst_px) in data.chunks_exact(4).zip(dst.chunks_exact_mut(4)) {
                            let a = src_px[3] as u32;
                            dst_px[0] = ((src_px[0] as u32 * a + 127) / 255) as u8;
                            dst_px[1] = ((src_px[1] as u32 * a + 127) / 255) as u8;
                            dst_px[2] = ((src_px[2] as u32 * a + 127) / 255) as u8;
                            dst_px[3] = a as u8;
                        }
                    }
                    SwashContent::Mask => {
                        for (&cov, dst_px) in data.iter().zip(dst.chunks_exact_mut(4)) {
                            let a = (cov as f32 * base_a).round().clamp(0.0, 255.0) as u32;
                            dst_px[0] = ((base_r * a + 127) / 255) as u8;
                            dst_px[1] = ((base_g * a + 127) / 255) as u8;
                            dst_px[2] = ((base_b * a + 127) / 255) as u8;
                            dst_px[3] = a as u8;
                        }
                    }
                    SwashContent::SubpixelMask => {
                        for (src_px, dst_px) in data.chunks_exact(4).zip(dst.chunks_exact_mut(4)) {
                            let cov =
                                (src_px[0] as u32 + src_px[1] as u32 + src_px[2] as u32) / 3;
                            let a = (cov as f32 * base_a).round().clamp(0.0, 255.0) as u32;
                            dst_px[0] = ((base_r * a + 127) / 255) as u8;
                            dst_px[1] = ((base_g * a + 127) / 255) as u8;
                            dst_px[2] = ((base_b * a + 127) / 255) as u8;
                            dst_px[3] = a as u8;
                        }
                    }
                }
                let paint = tiny_skia::PixmapPaint {
                    opacity: 1.0,
                    blend_mode: tiny_skia::BlendMode::SourceOver,
                    quality: tiny_skia::FilterQuality::Bilinear,
                };
                pixmap.draw_pixmap(
                    0,
                    0,
                    pm.as_ref(),
                    &paint,
                    transform.pre_translate(bx, by),
                    clip_mask,
                );
            }
        }
    }

    fn shape_single_line(&mut self, text: &str, style: FontStyle) -> ShapedLine {
        let font_size = style.size_px.max(1.0);
        let line_height = (font_size * 1.25).max(1.0);
        let metrics = Metrics::new(font_size, line_height);
        let (family, weight) = match style.family {
            FontFamilyKind::Ui => match self.ui_family.as_ref() {
                Some((n, ws)) => (Family::Name(n.as_str()), closest_weight(ws, style.weight)),
                None => (Family::SansSerif, style.weight),
            },
            FontFamilyKind::Mono => match self.mono_family.as_ref().or(self.ui_family.as_ref()) {
                Some((n, ws)) => (Family::Name(n.as_str()), closest_weight(ws, style.weight)),
                None => (Family::Monospace, style.weight),
            },
            FontFamilyKind::Sketch => match self.sketch_family.as_ref().or(self.ui_family.as_ref()) {
                Some((n, ws)) => (Family::Name(n.as_str()), closest_weight(ws, style.weight)),
                None => (Family::Cursive, style.weight),
            },
        };
        let attrs = Attrs::new().family(family).weight(Weight(weight));
        let mut buffer = Buffer::new(&mut self.font_system, metrics);
        buffer.set_size(&mut self.font_system, Some(100_000.0), Some(line_height * 2.0));
        buffer.set_text(&mut self.font_system, text, attrs, Shaping::Advanced);
        buffer.shape_until_scroll(&mut self.font_system, false);

        let mut glyphs = Vec::new();
        let mut width = 0.0f32;
        let mut ascent = font_size * 0.8;
        let mut descent = font_size * 0.2;
        let mut got_metrics = false;

        if let Some(run) = buffer.layout_runs().next() {
            width = run.line_w.max(0.0);
            for g in run.glyphs.iter() {
                if !got_metrics {
                    if let Some(font) = self.font_system.get_font(g.font_id) {
                        let m = font.as_swash().metrics(&[]);
                        if m.units_per_em > 0 {
                            let scale = font_size / m.units_per_em as f32;
                            ascent = m.ascent * scale;
                            descent = m.descent.abs() * scale;
                            got_metrics = true;
                        }
                    }
                }
                let phys = g.physical((0.0, 0.0), 1.0);
                glyphs.push(ShapedGlyph {
                    cache_key: phys.cache_key,
                    x: g.x + g.x_offset * font_size,
                    y: g.y - g.y_offset * font_size,
                });
            }
        }

        ShapedLine {
            glyphs,
            width,
            ascent,
            descent,
        }
    }
}

struct ShapedGlyph {
    cache_key: cosmic_text::CacheKey,
    x: f32,
    y: f32,
}

struct ShapedLine {
    glyphs: Vec<ShapedGlyph>,
    width: f32,
    ascent: f32,
    descent: f32,
}

fn closest_weight(available: &[u16], target: u16) -> u16 {
    available
        .iter()
        .copied()
        .min_by_key(|&w| w.abs_diff(target))
        .unwrap_or(target)
}

fn find_family_by_hint(db: &fontdb::Database, hints: &[&str]) -> Option<(String, Vec<u16>)> {
    let collect_weights = |target_name: &str| -> Vec<u16> {
        let mut ws: Vec<u16> = db
            .faces()
            .filter(|f| {
                f.families
                    .iter()
                    .any(|(n, _)| n.eq_ignore_ascii_case(target_name))
            })
            .map(|f| f.weight.0)
            .collect();
        ws.sort_unstable();
        ws.dedup();
        ws
    };
    for &hint in hints {
        for face in db.faces() {
            for (name, _) in &face.families {
                if name.eq_ignore_ascii_case(hint) {
                    let ws = collect_weights(name);
                    return Some((name.clone(), ws));
                }
            }
        }
    }
    for &hint in hints {
        let lower = hint.to_ascii_lowercase();
        for face in db.faces() {
            for (name, _) in &face.families {
                if name.to_ascii_lowercase().contains(&lower) {
                    let ws = collect_weights(name);
                    return Some((name.clone(), ws));
                }
            }
        }
    }
    None
}

#[inline]
fn align_origin_x(x: f32, width: f32, align: TextAlign) -> f32 {
    match align {
        TextAlign::Left => x,
        TextAlign::Center => x - width * 0.5,
        TextAlign::Right => x - width,
    }
}

#[inline]
fn baseline_origin_y(y: f32, ascent: f32, descent: f32, baseline: TextBaseline) -> f32 {
    match baseline {
        TextBaseline::Alphabetic => y,
        TextBaseline::Top => y + ascent,
        TextBaseline::Middle => y + (ascent - descent) * 0.5,
        TextBaseline::Bottom => y - descent,
    }
}

fn estimate_text_width_fallback(text: &str, style: FontStyle) -> f32 {
    let ratio = match style.family {
        FontFamilyKind::Mono => 0.61,
        FontFamilyKind::Sketch => 0.61,
        FontFamilyKind::Ui => {
            if style.weight >= 600 {
                0.58
            } else {
                0.54
            }
        }
    };
    text.chars().count() as f32 * style.size_px * ratio
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn test_fonts() -> FontRegistry {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/fonts");
        FontRegistry::from_font_dir(dir).expect("load bundled woff2 fonts from disk")
    }

    #[test]
    fn font_registry_measures_fits_unicode_and_draws_pixels() {
        let mut reg = test_fonts();
        assert_eq!(reg.loaded_face_count(), 5);

        let ui = FontStyle::ui(600, 12.5);
        let mono = FontStyle::mono(500, 10.5);
        let sketch = FontStyle::sketch(600, 12.0);

        let w_ui = reg.measure_text("API Gateway", ui);
        let w_mono = reg.measure_text("SQL :5432", mono);
        let w_sketch = reg.measure_text("Paper Sketch", sketch);
        assert!(w_ui > 30.0 && w_ui < 200.0, "unexpected ui width {w_ui}");
        assert!(w_mono > 30.0 && w_mono < 150.0, "unexpected mono width {w_mono}");
        assert!(w_sketch > 30.0 && w_sketch < 200.0, "unexpected sketch width {w_sketch}");

        // Unicode truncation must never panic on multi-byte boundaries.
        let (fitted, fw, truncated) = reg.fit_text("«Interface» Réseau · 東京 → Edge", 72.0, ui);
        assert!(truncated);
        assert!(fitted.ends_with('…'));
        assert!(fw <= 72.5, "fitted width {fw} exceeded max_w 72.0");

        let mut pm = Pixmap::new(200, 60).unwrap();
        pm.fill(Color::WHITE);
        reg.draw_text_to_pixmap(
            &mut pm,
            "Hello Topo",
            100.0,
            30.0,
            ui,
            Color::from_rgba8(24, 24, 27, 255),
            TextAlign::Center,
            TextBaseline::Middle,
            None,
        );
        let dark_pixels = pm
            .data()
            .chunks_exact(4)
            .filter(|p| p[0] < 200 || p[1] < 200 || p[2] < 200)
            .count();
        assert!(dark_pixels > 40, "expected rendered glyph pixels, got {dark_pixels}");
    }

    fn count_ink_pixels(reg: &mut FontRegistry, text: &str, style: FontStyle) -> usize {
        let mut pm = Pixmap::new(64, 48).unwrap();
        pm.fill(Color::WHITE);
        reg.draw_text_to_pixmap(
            &mut pm,
            text,
            32.0,
            24.0,
            style,
            Color::from_rgba8(24, 24, 27, 255),
            TextAlign::Center,
            TextBaseline::Middle,
            None,
        );
        pm.data()
            .chunks_exact(4)
            .filter(|p| p[0] < 220 || p[1] < 220 || p[2] < 220)
            .count()
    }

    #[test]
    fn sketch_font_renders_distinct_pixels_from_ui_font() {
        let mut reg = test_fonts();
        eprintln!("loaded faces: {:?}", reg.loaded_face_descriptors());
        eprintln!("discovered families: {:?}", reg.discovered_families());

        let mut pm_ui = Pixmap::new(220, 60).unwrap();
        pm_ui.fill(Color::WHITE);
        reg.draw_text_to_pixmap(
            &mut pm_ui,
            "Hello World",
            110.0,
            30.0,
            FontStyle::ui(600, 14.0),
            Color::from_rgba8(24, 24, 27, 255),
            TextAlign::Center,
            TextBaseline::Middle,
            None,
        );

        let mut pm_sketch = Pixmap::new(220, 60).unwrap();
        pm_sketch.fill(Color::WHITE);
        reg.draw_text_to_pixmap(
            &mut pm_sketch,
            "Hello World",
            110.0,
            30.0,
            FontStyle::sketch(600, 14.0),
            Color::from_rgba8(24, 24, 27, 255),
            TextAlign::Center,
            TextBaseline::Middle,
            None,
        );

        let diff_px = pm_ui
            .data()
            .chunks_exact(4)
            .zip(pm_sketch.data().chunks_exact(4))
            .filter(|(a, b)| a != b)
            .count();
        eprintln!("Sketch vs UI pixel diff for 'Hello World': {diff_px}");
        assert!(
            diff_px > 100,
            "Sketch font must render distinct glyphs from UI font (got {diff_px} differing pixels)"
        );
    }

    #[test]
    fn bundled_fonts_render_all_diagram_symbols_with_ink() {
        let mut reg = test_fonts();
        let symbols = ["→", "←", "↔", "✓", "«", "»", "×", "·", "…"];
        let styles = [
            ("ui", FontStyle::ui(600, 16.0)),
            ("mono", FontStyle::mono(500, 16.0)),
            ("sketch", FontStyle::sketch(600, 16.0)),
        ];
        for (slot, style) in styles {
            for sym in symbols {
                let ink = count_ink_pixels(&mut reg, sym, style);
                assert!(
                    ink > 0,
                    "symbol {sym:?} (U+{:04X}) produced 0 ink pixels in slot {slot}",
                    sym.chars().next().unwrap() as u32
                );
            }
        }
    }
}
