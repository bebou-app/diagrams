//! High-speed `tiny-skia` + `resvg` + `FontRegistry` rasterizer consuming `&Scene`.
//!
//! Features:
//! - Opaque background fill invariant (`alpha == 255` everywhere so premultiplied == straight RGBA)
//! - Cached `resvg` icon `Pixmap`s keyed by `(icon_key, glyph_rgba_u32, px_size)`
//! - Split static-layer caching (`underlay` + `overlay`) so 120 FPS animated dash frames only
//!   re-stroke moving dash overlays while preserving exact z-order
//! - Fast 2-pass soft node drop shadows (no slow full-screen Gaussian blur)
//! - PNG and JPEG encoders backed by `image`

use std::hash::{Hash, Hasher};

use image::ExtendedColorType;
use image::ImageEncoder;
use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::PngEncoder;
use rustc_hash::{FxHashMap, FxHasher};
use tiny_skia::{
    BlendMode, FillRule, FilterQuality, LineCap, LineJoin, Mask, Paint, Path, PathBuilder,
    Pixmap, PixmapPaint, Rect as SkiaRect, Stroke, StrokeDash, Transform,
};

use crate::fonts::{FontRegistry, rgba_to_skia};
use crate::icons::get_icon_full_svg;
use crate::ir::{EdgeMarker, Rect};
use crate::scene::{
    Scene, SceneEdge, SceneGroup, SceneLegend, SceneLegendGlyph, SceneMarker, SceneNode, TextRun,
};
use crate::semantics::LegendLineKind;
use crate::sketch::{PathCmd, sketch_line_strokes};
use crate::themes::{GridType, Rgba};

const KAPPA: f32 = 0.552_284_8;

#[derive(Default)]
pub struct RenderCache {
    icons: FxHashMap<(String, u32, u32), Pixmap>,
    cached_static_key: u64,
    cached_size: (u32, u32),
    cached_underlay: Option<Pixmap>,
    cached_overlay: Option<Pixmap>,
}

impl RenderCache {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn clear(&mut self) {
        self.icons.clear();
        self.cached_static_key = 0;
        self.cached_size = (0, 0);
        self.cached_underlay = None;
        self.cached_overlay = None;
    }

    pub fn cached_icon_count(&self) -> usize {
        self.icons.len()
    }

    fn get_or_rasterize_icon(&mut self, key: &str, glyph_color: Rgba, px_size: u32) -> Option<&Pixmap> {
        let clamped_px = px_size.clamp(4, 256);
        let col_u32 = u32::from_be_bytes([glyph_color.r, glyph_color.g, glyph_color.b, glyph_color.a]);
        let cache_key = (key.to_string(), col_u32, clamped_px);
        if !self.icons.contains_key(&cache_key) {
            if self.icons.len() > 256 {
                self.icons.clear();
            }
            let hex = format!("#{:02X}{:02X}{:02X}", glyph_color.r, glyph_color.g, glyph_color.b);
            let svg = get_icon_full_svg(key, &hex);
            let opt = resvg::usvg::Options::default();
            let tree = resvg::usvg::Tree::from_str(&svg, &opt).ok()?;
            let svg_size = tree.size();
            if svg_size.width() <= 0.0 || svg_size.height() <= 0.0 {
                return None;
            }
            let mut pm = Pixmap::new(clamped_px, clamped_px)?;
            let scale = (clamped_px as f32 / svg_size.width())
                .min(clamped_px as f32 / svg_size.height());
            let dx = (clamped_px as f32 - svg_size.width() * scale) * 0.5;
            let dy = (clamped_px as f32 - svg_size.height() * scale) * 0.5;
            let xf = Transform::from_scale(scale, scale).post_translate(dx, dy);
            resvg::render(&tree, xf, &mut pm.as_mut());
            self.icons.insert(cache_key.clone(), pm);
        }
        self.icons.get(&cache_key)
    }
}

#[inline]
fn opaque_rgba(c: Rgba) -> Rgba {
    Rgba::new(c.r, c.g, c.b, 255)
}

#[inline]
fn apply_opacity(c: Rgba, opacity: f32) -> Rgba {
    Rgba::new(
        c.r,
        c.g,
        c.b,
        (c.a as f32 * opacity.clamp(0.0, 1.0)).round().clamp(0.0, 255.0) as u8,
    )
}

#[inline]
fn solid_paint(c: Rgba, opacity: f32) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color(rgba_to_skia(apply_opacity(c, opacity)));
    p.anti_alias = true;
    p
}

fn path_from_cmds(cmds: &[PathCmd]) -> Option<Path> {
    if cmds.is_empty() {
        return None;
    }
    let mut pb = PathBuilder::new();
    for cmd in cmds {
        match *cmd {
            PathCmd::MoveTo(x, y) => pb.move_to(x, y),
            PathCmd::LineTo(x, y) => pb.line_to(x, y),
            PathCmd::QuadTo(cx, cy, x, y) => pb.quad_to(cx, cy, x, y),
            PathCmd::CubicTo(c1x, c1y, c2x, c2y, x, y) => pb.cubic_to(c1x, c1y, c2x, c2y, x, y),
            PathCmd::Close => pb.close(),
        }
    }
    pb.finish()
}

fn rounded_rect_path(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<Path> {
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let rad = r.clamp(0.0, w.min(h) * 0.5);
    if rad <= 1e-4 {
        let rect = SkiaRect::from_xywh(x, y, w, h)?;
        return Some(PathBuilder::from_rect(rect));
    }
    let k = rad * KAPPA;
    let x2 = x + w;
    let y2 = y + h;
    let mut pb = PathBuilder::new();
    pb.move_to(x + rad, y);
    pb.line_to(x2 - rad, y);
    pb.cubic_to(x2 - rad + k, y, x2, y + rad - k, x2, y + rad);
    pb.line_to(x2, y2 - rad);
    pb.cubic_to(x2, y2 - rad + k, x2 - rad + k, y2, x2 - rad, y2);
    pb.line_to(x + rad, y2);
    pb.cubic_to(x + rad - k, y2, x, y2 - rad + k, x, y2 - rad);
    pb.line_to(x, y + rad);
    pb.cubic_to(x, y + rad - k, x + rad - k, y, x + rad, y);
    pb.close();
    pb.finish()
}

fn circle_path(cx: f32, cy: f32, r: f32) -> Option<Path> {
    if r <= 0.0 {
        return None;
    }
    let mut pb = PathBuilder::new();
    pb.push_circle(cx, cy, r);
    pb.finish()
}

fn make_stroke(width: f32, cap: LineCap, join: LineJoin, dash: &[f32], dash_offset: f32) -> Stroke {
    let sd = if dash.len() >= 2 {
        StrokeDash::new(dash.to_vec(), dash_offset)
    } else {
        None
    };
    Stroke {
        width: width.max(0.25),
        line_cap: cap,
        line_join: join,
        dash: sd,
        ..Stroke::default()
    }
}

fn world_transform(scene: &Scene, dpr: f32) -> Transform {
    Transform::from_translate(-scene.camera.x, -scene.camera.y)
        .post_scale(scene.camera.zoom, scene.camera.zoom)
        .post_translate(scene.width * 0.5, scene.height * 0.5)
        .post_scale(dpr, dpr)
}

fn hash_scene_static(scene: &Scene, pw: u32, ph: u32, dpr: f32) -> u64 {
    let mut h = FxHasher::default();
    pw.hash(&mut h);
    ph.hash(&mut h);
    dpr.to_bits().hash(&mut h);
    scene.width.to_bits().hash(&mut h);
    scene.height.to_bits().hash(&mut h);
    scene.camera.x.to_bits().hash(&mut h);
    scene.camera.y.to_bits().hash(&mut h);
    scene.camera.zoom.to_bits().hash(&mut h);
    scene.theme_id.as_str().hash(&mut h);
    scene.sketch_mode.hash(&mut h);
    scene.animate_edges.hash(&mut h);
    (scene.card_style as u8).hash(&mut h);
    scene.background.r.hash(&mut h);
    scene.background.g.hash(&mut h);
    scene.background.b.hash(&mut h);
    scene.grid.is_some().hash(&mut h);
    if let Some(g) = &scene.grid {
        g.step.to_bits().hash(&mut h);
        g.offset_x.to_bits().hash(&mut h);
        g.offset_y.to_bits().hash(&mut h);
        g.in_world_space.hash(&mut h);
    }
    scene.groups.len().hash(&mut h);
    for g in &scene.groups {
        g.idx.hash(&mut h);
        g.rect.min_x.to_bits().hash(&mut h);
        g.rect.min_y.to_bits().hash(&mut h);
        g.rect.max_x.to_bits().hash(&mut h);
        g.rect.max_y.to_bits().hash(&mut h);
        g.stroke.r.hash(&mut h);
        g.stroke.g.hash(&mut h);
        g.stroke.b.hash(&mut h);
        g.stroke_width.to_bits().hash(&mut h);
        g.opacity.to_bits().hash(&mut h);
        g.title_run.text.hash(&mut h);
    }
    scene.edges.len().hash(&mut h);
    for e in &scene.edges {
        e.idx.hash(&mut h);
        e.pts.len().hash(&mut h);
        for &(x, y) in &e.pts {
            x.to_bits().hash(&mut h);
            y.to_bits().hash(&mut h);
        }
        e.stroke.r.hash(&mut h);
        e.stroke.g.hash(&mut h);
        e.stroke.b.hash(&mut h);
        e.stroke_width.to_bits().hash(&mut h);
        e.opacity.to_bits().hash(&mut h);
        e.dash.len().hash(&mut h);
        e.jumps.len().hash(&mut h);
        for j in &e.jumps {
            j.x.to_bits().hash(&mut h);
            j.y.to_bits().hash(&mut h);
            j.horizontal.hash(&mut h);
        }
        e.animate_overlay.hash(&mut h);
        (e.start_marker.kind as u8).hash(&mut h);
        (e.end_marker.kind as u8).hash(&mut h);
    }
    scene.nodes.len().hash(&mut h);
    for n in &scene.nodes {
        n.idx.hash(&mut h);
        n.rect.min_x.to_bits().hash(&mut h);
        n.rect.min_y.to_bits().hash(&mut h);
        n.rect.max_x.to_bits().hash(&mut h);
        n.rect.max_y.to_bits().hash(&mut h);
        n.fill.r.hash(&mut h);
        n.fill.g.hash(&mut h);
        n.fill.b.hash(&mut h);
        n.stroke.r.hash(&mut h);
        n.stroke.g.hash(&mut h);
        n.stroke.b.hash(&mut h);
        n.stroke_width.to_bits().hash(&mut h);
        n.opacity.to_bits().hash(&mut h);
        n.pinned_dot.is_some().hash(&mut h);
        for tr in &n.text_runs {
            tr.text.hash(&mut h);
        }
        if let Some(ico) = &n.icon {
            ico.key.hash(&mut h);
            ico.glyph_color.r.hash(&mut h);
            ico.glyph_color.g.hash(&mut h);
            ico.glyph_color.b.hash(&mut h);
        }
    }
    scene.labels.len().hash(&mut h);
    for l in &scene.labels {
        l.edge_idx.hash(&mut h);
        l.rect.min_x.to_bits().hash(&mut h);
        l.rect.min_y.to_bits().hash(&mut h);
        l.stroke.r.hash(&mut h);
        l.stroke.g.hash(&mut h);
        l.stroke.b.hash(&mut h);
        l.opacity.to_bits().hash(&mut h);
        for tr in &l.text_runs {
            tr.text.hash(&mut h);
        }
    }
    scene.legend.is_some().hash(&mut h);
    if let Some(leg) = &scene.legend {
        leg.rect.min_x.to_bits().hash(&mut h);
        leg.rect.min_y.to_bits().hash(&mut h);
        leg.rect.max_x.to_bits().hash(&mut h);
        leg.rect.max_y.to_bits().hash(&mut h);
        leg.items.len().hash(&mut h);
        for it in &leg.items {
            it.text_run.text.hash(&mut h);
        }
    }
    h.finish()
}

fn draw_grid(scene: &Scene, pixmap: &mut Pixmap, dpr: f32) {
    let Some(grid) = &scene.grid else {
        return;
    };
    let paint = solid_paint(grid.color, 1.0);
    if grid.in_world_space {
        let xf = world_transform(scene, dpr);
        let min_x = scene.export_min_x;
        let min_y = scene.export_min_y;
        let max_x = min_x + scene.width;
        let max_y = min_y + scene.height;
        let step = grid.step.max(4.0);
        let start_x = (min_x / step).floor() * step;
        let start_y = (min_y / step).floor() * step;
        match grid.grid_type {
            GridType::Lines => {
                let mut pb = PathBuilder::new();
                let mut x = start_x;
                while x <= max_x {
                    pb.move_to(x, min_y);
                    pb.line_to(x, max_y);
                    x += step;
                }
                let mut y = start_y;
                while y <= max_y {
                    pb.move_to(min_x, y);
                    pb.line_to(max_x, y);
                    y += step;
                }
                if let Some(path) = pb.finish() {
                    let stroke = make_stroke(0.75, LineCap::Butt, LineJoin::Miter, &[], 0.0);
                    pixmap.stroke_path(&path, &paint, &stroke, xf, None);
                }
            }
            GridType::Dots => {
                let mut x = start_x + step * 0.5;
                while x <= max_x {
                    let mut y = start_y + step * 0.5;
                    while y <= max_y {
                        if let Some(r) = SkiaRect::from_xywh(x - 0.9, y - 0.9, 1.8, 1.8) {
                            pixmap.fill_rect(r, &paint, xf, None);
                        }
                        y += step;
                    }
                    x += step;
                }
            }
        }
        return;
    }

    let step = grid.step;
    if step <= 8.0 {
        return;
    }
    let xf = Transform::from_scale(dpr, dpr);
    match grid.grid_type {
        GridType::Lines => {
            let mut pb = PathBuilder::new();
            let mut x = grid.offset_x;
            while x < scene.width {
                pb.move_to(x, 0.0);
                pb.line_to(x, scene.height);
                x += step;
            }
            let mut y = grid.offset_y;
            while y < scene.height {
                pb.move_to(0.0, y);
                pb.line_to(scene.width, y);
                y += step;
            }
            if let Some(path) = pb.finish() {
                let stroke = make_stroke(0.75, LineCap::Butt, LineJoin::Miter, &[], 0.0);
                pixmap.stroke_path(&path, &paint, &stroke, xf, None);
            }
        }
        GridType::Dots => {
            let mut x = grid.offset_x;
            while x < scene.width {
                let mut y = grid.offset_y;
                while y < scene.height {
                    if let Some(r) = SkiaRect::from_xywh(x - 0.85, y - 0.85, 1.7, 1.7) {
                        pixmap.fill_rect(r, &paint, xf, None);
                    }
                    y += step;
                }
                x += step;
            }
        }
    }
}

fn draw_group(g: &SceneGroup, pixmap: &mut Pixmap, xf: Transform, fonts: &mut FontRegistry) {
    let gx = g.rect.min_x;
    let gy = g.rect.min_y;
    let gw = g.rect.width();
    let gh = g.rect.height();

    if g.is_deployment && g.bevel_depth > 0.0 {
        let d = g.bevel_depth;
        let mut pb = PathBuilder::new();
        pb.move_to(gx, gy);
        pb.line_to(gx + d, gy - d);
        pb.line_to(gx + gw + d, gy - d);
        pb.line_to(gx + gw + d, gy + gh - d);
        pb.line_to(gx + gw, gy + gh);
        pb.line_to(gx + gw, gy);
        pb.close();
        if let Some(path) = pb.finish() {
            if let Some(bf) = g.bevel_fill {
                pixmap.fill_path(&path, &solid_paint(bf, g.opacity), FillRule::Winding, xf, None);
            }
            let st = make_stroke(1.1, LineCap::Round, LineJoin::Round, &[], 0.0);
            pixmap.stroke_path(&path, &solid_paint(g.stroke, g.opacity), &st, xf, None);
        }
        let mut line = PathBuilder::new();
        line.move_to(gx + gw, gy);
        line.line_to(gx + gw + d, gy - d);
        if let Some(lp) = line.finish() {
            let st = make_stroke(1.1, LineCap::Round, LineJoin::Round, &[], 0.0);
            pixmap.stroke_path(&lp, &solid_paint(g.stroke, g.opacity), &st, xf, None);
        }
    }

    if let Some(rr) = rounded_rect_path(gx, gy, gw, gh, g.radius) {
        pixmap.fill_path(&rr, &solid_paint(g.fill, g.opacity), FillRule::Winding, xf, None);
        if !g.hachure_cmds.is_empty() {
            if let Some(hp) = path_from_cmds(&g.hachure_cmds) {
                let hc = g.hachure_color.unwrap_or(Rgba::new(100, 116, 139, 41));
                let st = make_stroke(g.hachure_width, LineCap::Round, LineJoin::Round, &[], 0.0);
                pixmap.stroke_path(&hp, &solid_paint(hc, g.opacity), &st, xf, None);
            }
        }
        if let Some([p1, p2]) = &g.sketch_passes {
            let st = make_stroke(1.25, LineCap::Round, LineJoin::Round, &g.dash, 0.0);
            if let Some(path1) = path_from_cmds(p1) {
                pixmap.stroke_path(&path1, &solid_paint(g.stroke, g.opacity), &st, xf, None);
            }
            if let Some(path2) = path_from_cmds(p2) {
                pixmap.stroke_path(
                    &path2,
                    &solid_paint(g.stroke, g.opacity * 0.54),
                    &st,
                    xf,
                    None,
                );
            }
        } else {
            let st = make_stroke(g.stroke_width, LineCap::Round, LineJoin::Round, &g.dash, 0.0);
            pixmap.stroke_path(&rr, &solid_paint(g.stroke, g.opacity), &st, xf, None);
        }
    }

    if let (Some(tr), Some(tc)) = (g.title_bg_rect, g.title_bg_color) {
        if let Some(r) = SkiaRect::from_ltrb(tr.min_x, tr.min_y, tr.max_x, tr.max_y) {
            pixmap.fill_rect(r, &solid_paint(tc, g.opacity), xf, None);
        }
    }
    draw_text_run(fonts, pixmap, &g.title_run, xf, g.opacity, None);
}

fn draw_edge_base(e: &SceneEdge, pixmap: &mut Pixmap, xf: Transform, dash_offset: f32) {
    let st = make_stroke(
        e.stroke_width,
        LineCap::Round,
        LineJoin::Round,
        &e.dash,
        dash_offset,
    );
    if let Some([p1, p2]) = &e.sketch_passes {
        if let Some(path1) = path_from_cmds(p1) {
            pixmap.stroke_path(&path1, &solid_paint(e.stroke, e.opacity), &st, xf, None);
        }
        if let Some(path2) = path_from_cmds(p2) {
            pixmap.stroke_path(
                &path2,
                &solid_paint(e.stroke, e.opacity * 0.48),
                &st,
                xf,
                None,
            );
        }
    } else if let Some(path) = path_from_cmds(&e.path_cmds) {
        pixmap.stroke_path(&path, &solid_paint(e.stroke, e.opacity), &st, xf, None);
    }
}

fn draw_edge_jumps(e: &SceneEdge, background: Rgba, pixmap: &mut Pixmap, xf: Transform) {
    if e.jumps.is_empty() {
        return;
    }
    let gap_stroke = make_stroke(e.stroke_width + 4.5, LineCap::Butt, LineJoin::Miter, &[], 0.0);
    let halo_stroke = make_stroke(e.stroke_width + 3.0, LineCap::Round, LineJoin::Round, &[], 0.0);
    let arc_stroke = make_stroke(e.stroke_width, LineCap::Round, LineJoin::Round, &[], 0.0);
    let bg_paint = solid_paint(background, 1.0);
    let fg_paint = solid_paint(e.stroke, e.opacity);

    for j in &e.jumps {
        let r = j.radius;
        let k = r * KAPPA;
        let mut gap = PathBuilder::new();
        let mut arc = PathBuilder::new();
        if j.horizontal {
            gap.move_to(j.x - r, j.y);
            gap.line_to(j.x + r, j.y);
            arc.move_to(j.x - r, j.y);
            arc.cubic_to(j.x - r, j.y - k, j.x - k, j.y - r, j.x, j.y - r);
            arc.cubic_to(j.x + k, j.y - r, j.x + r, j.y - k, j.x + r, j.y);
        } else {
            gap.move_to(j.x, j.y - r);
            gap.line_to(j.x, j.y + r);
            arc.move_to(j.x, j.y - r);
            arc.cubic_to(j.x + k, j.y - r, j.x + r, j.y - k, j.x + r, j.y);
            arc.cubic_to(j.x + r, j.y + k, j.x + k, j.y + r, j.x, j.y + r);
        }
        if let Some(gp) = gap.finish() {
            pixmap.stroke_path(&gp, &bg_paint, &gap_stroke, xf, None);
        }
        if let Some(ap) = arc.finish() {
            pixmap.stroke_path(&ap, &bg_paint, &halo_stroke, xf, None);
            pixmap.stroke_path(&ap, &fg_paint, &arc_stroke, xf, None);
        }
    }
}

fn draw_edge_overlay(e: &SceneEdge, pixmap: &mut Pixmap, xf: Transform) {
    if !e.animate_overlay {
        return;
    }
    let st = make_stroke(
        e.overlay_width,
        LineCap::Round,
        LineJoin::Round,
        &[12.0, 20.0],
        e.overlay_dash_offset,
    );
    let paint = solid_paint(e.overlay_color, e.overlay_alpha);
    if let Some([p1, _]) = &e.sketch_passes {
        if let Some(path1) = path_from_cmds(p1) {
            pixmap.stroke_path(&path1, &paint, &st, xf, None);
        }
    } else if let Some(path) = path_from_cmds(&e.path_cmds) {
        pixmap.stroke_path(&path, &paint, &st, xf, None);
    }
}

fn draw_marker(m: &SceneMarker, opacity: f32, sketch_mode: bool, pixmap: &mut Pixmap, xf: Transform) {
    if m.kind == EdgeMarker::None {
        return;
    }
    let mxf = Transform::from_rotate(m.angle_rad.to_degrees())
        .post_translate(m.x, m.y)
        .post_concat(xf);

    match m.kind {
        EdgeMarker::None => {}
        EdgeMarker::HollowTriangle => {
            let len = m.size * 1.25;
            let half = m.size * 0.68;
            let mut pb = PathBuilder::new();
            pb.move_to(1.0, 0.0);
            pb.line_to(-len, -half);
            pb.line_to(-len, half);
            pb.close();
            if let Some(p) = pb.finish() {
                pixmap.fill_path(&p, &solid_paint(m.fill_bg, opacity), FillRule::Winding, mxf, None);
                let st = make_stroke(1.65, LineCap::Round, LineJoin::Round, &[], 0.0);
                pixmap.stroke_path(&p, &solid_paint(m.color, opacity), &st, mxf, None);
            }
        }
        EdgeMarker::FilledDiamond | EdgeMarker::HollowDiamond => {
            let len = m.size * 1.45;
            let half = m.size * 0.56;
            let mut pb = PathBuilder::new();
            pb.move_to(1.0, 0.0);
            pb.line_to(-len * 0.5, -half);
            pb.line_to(-len, 0.0);
            pb.line_to(-len * 0.5, half);
            pb.close();
            if let Some(p) = pb.finish() {
                let fill_c = if m.kind == EdgeMarker::FilledDiamond {
                    m.color
                } else {
                    m.fill_bg
                };
                pixmap.fill_path(&p, &solid_paint(fill_c, opacity), FillRule::Winding, mxf, None);
                let st = make_stroke(1.55, LineCap::Round, LineJoin::Round, &[], 0.0);
                pixmap.stroke_path(&p, &solid_paint(m.color, opacity), &st, mxf, None);
            }
        }
        EdgeMarker::Arrow => {
            if sketch_mode {
                let [a1, _] =
                    sketch_line_strokes(-m.size, -m.size * 0.58, 0.5, 0.0, m.sketch_seed, 1.35);
                let [a2, _] = sketch_line_strokes(
                    -m.size,
                    m.size * 0.58,
                    0.5,
                    0.0,
                    m.sketch_seed.wrapping_add(17),
                    1.35,
                );
                let mut pb = PathBuilder::new();
                pb.move_to(a1.x0, a1.y0);
                pb.quad_to(a1.cx, a1.cy, a1.x1, a1.y1);
                pb.move_to(a2.x0, a2.y0);
                pb.quad_to(a2.cx, a2.cy, a2.x1, a2.y1);
                if let Some(p) = pb.finish() {
                    let st = make_stroke(1.75, LineCap::Round, LineJoin::Round, &[], 0.0);
                    pixmap.stroke_path(&p, &solid_paint(m.color, opacity), &st, mxf, None);
                }
            } else {
                let mut pb = PathBuilder::new();
                pb.move_to(1.0, 0.0);
                pb.line_to(-m.size, -m.size * 0.52);
                pb.line_to(-m.size * 0.72, 0.0);
                pb.line_to(-m.size, m.size * 0.52);
                pb.close();
                if let Some(p) = pb.finish() {
                    pixmap.fill_path(&p, &solid_paint(m.color, opacity), FillRule::Winding, mxf, None);
                }
            }
        }
    }
}

fn draw_soft_shadow(rect: Rect, radius: f32, shadow: Rgba, opacity: f32, pixmap: &mut Pixmap, xf: Transform) {
    if shadow.a == 0 {
        return;
    }
    let x = rect.min_x;
    let y = rect.min_y;
    let w = rect.width();
    let h = rect.height();
    // Fast 2-pass soft shadow (no slow full-screen Gaussian blur).
    if let Some(outer) = rounded_rect_path(x - 2.5, y + 1.5, w + 5.0, h + 5.0, radius + 2.5) {
        pixmap.fill_path(
            &outer,
            &solid_paint(shadow, opacity * 0.38),
            FillRule::Winding,
            xf,
            None,
        );
    }
    if let Some(inner) = rounded_rect_path(x - 0.5, y + 2.0, w + 1.0, h + 1.0, radius + 0.5) {
        pixmap.fill_path(
            &inner,
            &solid_paint(shadow, opacity * 0.65),
            FillRule::Winding,
            xf,
            None,
        );
    }
}

fn draw_node(
    n: &SceneNode,
    pixmap: &mut Pixmap,
    xf: Transform,
    zoom: f32,
    dpr: f32,
    fonts: &mut FontRegistry,
    cache: &mut RenderCache,
) {
    let x = n.rect.min_x;
    let y = n.rect.min_y;
    let w = n.rect.width();
    let h = n.rect.height();

    if n.is_deployment && n.bevel_depth > 0.0 {
        let d = n.bevel_depth;
        let mut pb = PathBuilder::new();
        pb.move_to(x, y);
        pb.line_to(x + d, y - d);
        pb.line_to(x + w + d, y - d);
        pb.line_to(x + w + d, y + h - d);
        pb.line_to(x + w, y + h);
        pb.line_to(x + w, y);
        pb.close();
        if let Some(p) = pb.finish() {
            if let Some(bf) = n.bevel_fill {
                pixmap.fill_path(&p, &solid_paint(bf, n.opacity), FillRule::Winding, xf, None);
            }
            let st = make_stroke(1.1, LineCap::Round, LineJoin::Round, &[], 0.0);
            pixmap.stroke_path(&p, &solid_paint(n.stroke, n.opacity), &st, xf, None);
        }
    }

    draw_soft_shadow(n.rect, n.radius, n.shadow, n.opacity, pixmap, xf);

    if let Some(rr) = rounded_rect_path(x, y, w, h, n.radius) {
        pixmap.fill_path(&rr, &solid_paint(n.fill, n.opacity), FillRule::Winding, xf, None);

        // Clipped interior header tint or left stripe.
        if n.header_rect.is_some() || n.stripe_rect.is_some() {
            let mut mask = Mask::new(pixmap.width(), pixmap.height());
            if let Some(m) = mask.as_mut() {
                m.fill_path(&rr, FillRule::Winding, true, xf);
                if let (Some(hr), Some(ht)) = (n.header_rect, n.header_tint) {
                    if let Some(r) = SkiaRect::from_ltrb(hr.min_x, hr.min_y, hr.max_x, hr.max_y) {
                        pixmap.fill_rect(r, &solid_paint(ht, n.opacity), xf, Some(m));
                    }
                }
                if let (Some(sr), Some(sc)) = (n.stripe_rect, n.stripe_color) {
                    if let Some(r) = SkiaRect::from_ltrb(sr.min_x, sr.min_y, sr.max_x, sr.max_y) {
                        pixmap.fill_rect(r, &solid_paint(sc, n.opacity), xf, Some(m));
                    }
                }
            }
        }

        if !n.hachure_cmds.is_empty() {
            if let Some(hp) = path_from_cmds(&n.hachure_cmds) {
                let hc = n.hachure_color.unwrap_or(Rgba::new(100, 116, 139, 20));
                let st = make_stroke(n.hachure_width, LineCap::Round, LineJoin::Round, &[], 0.0);
                pixmap.stroke_path(&hp, &solid_paint(hc, n.opacity), &st, xf, None);
            }
        }

        if let Some([p1, p2]) = &n.sketch_passes {
            let st = make_stroke(n.stroke_width, LineCap::Round, LineJoin::Round, &[], 0.0);
            if let Some(path1) = path_from_cmds(p1) {
                pixmap.stroke_path(&path1, &solid_paint(n.stroke, n.opacity), &st, xf, None);
            }
            if let Some(path2) = path_from_cmds(p2) {
                pixmap.stroke_path(
                    &path2,
                    &solid_paint(n.stroke, n.opacity * 0.54),
                    &st,
                    xf,
                    None,
                );
            }
        } else {
            let st = make_stroke(n.stroke_width, LineCap::Round, LineJoin::Round, &[], 0.0);
            pixmap.stroke_path(&rr, &solid_paint(n.stroke, n.opacity), &st, xf, None);
        }
    }

    for &(x0, x1, dy, dc) in &n.dividers {
        let mut pb = PathBuilder::new();
        pb.move_to(x0, dy);
        pb.line_to(x1, dy);
        if let Some(lp) = pb.finish() {
            let st = make_stroke(1.0, LineCap::Butt, LineJoin::Miter, &[], 0.0);
            pixmap.stroke_path(&lp, &solid_paint(dc, n.opacity), &st, xf, None);
        }
    }

    if let Some(ico) = &n.icon {
        if let (Some(wr), Some(wf)) = (ico.well_rect, ico.well_fill) {
            if let Some(wpath) = rounded_rect_path(wr.min_x, wr.min_y, wr.width(), wr.height(), ico.well_radius) {
                pixmap.fill_path(&wpath, &solid_paint(wf, n.opacity), FillRule::Winding, xf, None);
                if let Some(ws) = ico.well_stroke {
                    let st = make_stroke(ico.well_stroke_width, LineCap::Round, LineJoin::Round, &[], 0.0);
                    pixmap.stroke_path(&wpath, &solid_paint(ws, n.opacity), &st, xf, None);
                }
            }
        }
        let iw = ico.icon_rect.width();
        let ih = ico.icon_rect.height();
        let px_size = (iw.max(ih) * zoom * dpr).ceil().max(8.0) as u32;
        if let Some(icon_pm) = cache.get_or_rasterize_icon(&ico.key, ico.glyph_color, px_size) {
            let sx = iw / icon_pm.width() as f32;
            let sy = ih / icon_pm.height() as f32;
            let icon_xf = Transform::from_scale(sx, sy)
                .post_translate(ico.icon_rect.min_x, ico.icon_rect.min_y)
                .post_concat(xf);
            let paint = PixmapPaint {
                opacity: n.opacity,
                blend_mode: BlendMode::SourceOver,
                quality: FilterQuality::Bilinear,
            };
            pixmap.draw_pixmap(0, 0, icon_pm.as_ref(), &paint, icon_xf, None);
        }
    }

    for run in &n.text_runs {
        draw_text_run(fonts, pixmap, run, xf, n.opacity, None);
    }

    if let Some((px, py, pr, pc)) = n.pinned_dot {
        if let Some(cp) = circle_path(px, py, pr) {
            pixmap.fill_path(&cp, &solid_paint(pc, n.opacity), FillRule::Winding, xf, None);
        }
    }
}

fn draw_legend(leg: &SceneLegend, pixmap: &mut Pixmap, xf: Transform, fonts: &mut FontRegistry) {
    let bx = leg.rect.min_x;
    let by = leg.rect.min_y;
    let bw = leg.rect.width();
    let bh = leg.rect.height();
    if let Some(rr) = rounded_rect_path(bx, by, bw, bh, 10.0) {
        pixmap.fill_path(&rr, &solid_paint(leg.fill, 1.0), FillRule::Winding, xf, None);
        if let Some([p1, p2]) = &leg.sketch_passes {
            let st = make_stroke(1.0, LineCap::Round, LineJoin::Round, &[], 0.0);
            if let Some(path1) = path_from_cmds(p1) {
                pixmap.stroke_path(&path1, &solid_paint(leg.border, 1.0), &st, xf, None);
            }
            if let Some(path2) = path_from_cmds(p2) {
                pixmap.stroke_path(&path2, &solid_paint(leg.border, 0.5), &st, xf, None);
            }
        } else {
            let st = make_stroke(1.0, LineCap::Round, LineJoin::Round, &[], 0.0);
            pixmap.stroke_path(&rr, &solid_paint(leg.border, 1.0), &st, xf, None);
        }
    }
    for item in &leg.items {
        match &item.glyph {
            SceneLegendGlyph::Line {
                line_kind,
                x,
                y,
                len,
                color,
            } => {
                let dash: &[f32] = if *line_kind == LegendLineKind::Dashed {
                    &[4.0, 3.0]
                } else {
                    &[]
                };
                let mut pb = PathBuilder::new();
                pb.move_to(*x, *y);
                pb.line_to(x + len, *y);
                if let Some(lp) = pb.finish() {
                    let st = make_stroke(1.6, LineCap::Round, LineJoin::Round, dash, 0.0);
                    pixmap.stroke_path(&lp, &solid_paint(*color, 1.0), &st, xf, None);
                }
                let mut arr = PathBuilder::new();
                arr.move_to(x + len + 1.0, *y);
                arr.line_to(x + len - 5.0, *y - 3.0);
                arr.line_to(x + len - 3.5, *y);
                arr.line_to(x + len - 5.0, *y + 3.0);
                arr.close();
                if let Some(ap) = arr.finish() {
                    pixmap.fill_path(&ap, &solid_paint(*color, 1.0), FillRule::Winding, xf, None);
                }
                if *line_kind == LegendLineKind::Bidir {
                    let mut barr = PathBuilder::new();
                    barr.move_to(*x - 1.0, *y);
                    barr.line_to(*x + 5.0, *y - 3.0);
                    barr.line_to(*x + 3.5, *y);
                    barr.line_to(*x + 5.0, *y + 3.0);
                    barr.close();
                    if let Some(bp) = barr.finish() {
                        pixmap.fill_path(&bp, &solid_paint(*color, 1.0), FillRule::Winding, xf, None);
                    }
                }
            }
            SceneLegendGlyph::ColorDot { cx, cy, r, color } => {
                if let Some(cp) = circle_path(*cx, *cy, *r) {
                    pixmap.fill_path(&cp, &solid_paint(*color, 1.0), FillRule::Winding, xf, None);
                }
            }
            SceneLegendGlyph::AnchorSwatch { rect, fill, stroke } => {
                if let Some(rp) =
                    rounded_rect_path(rect.min_x, rect.min_y, rect.width(), rect.height(), 2.5)
                {
                    pixmap.fill_path(&rp, &solid_paint(*fill, 1.0), FillRule::Winding, xf, None);
                    let st = make_stroke(1.2, LineCap::Round, LineJoin::Round, &[], 0.0);
                    pixmap.stroke_path(&rp, &solid_paint(*stroke, 1.0), &st, xf, None);
                }
            }
        }
        draw_text_run(fonts, pixmap, &item.text_run, xf, 1.0, None);
    }
}

fn draw_text_run(
    fonts: &mut FontRegistry,
    pixmap: &mut Pixmap,
    run: &TextRun,
    xf: Transform,
    opacity: f32,
    clip: Option<&Mask>,
) {
    if run.text.is_empty() {
        return;
    }
    let color = rgba_to_skia(apply_opacity(run.color, opacity));
    fonts.draw_text_transformed(
        pixmap,
        &run.text,
        run.x,
        run.y,
        run.style,
        color,
        run.align,
        run.baseline,
        xf,
        clip,
    );
}

fn render_overlay_layer(
    scene: &Scene,
    pixmap: &mut Pixmap,
    dpr: f32,
    xf: Transform,
    fonts: &mut FontRegistry,
    cache: &mut RenderCache,
) {
    for n in &scene.nodes {
        draw_node(n, pixmap, xf, scene.camera.zoom, dpr, fonts, cache);
    }
    for l in &scene.labels {
        if let Some(((ax, ay), (lx, ly))) = l.leader_line {
            let mut pb = PathBuilder::new();
            pb.move_to(ax, ay);
            pb.line_to(lx, ly);
            if let Some(lp) = pb.finish() {
                let st = make_stroke(0.9, LineCap::Butt, LineJoin::Miter, &[2.0, 2.0], 0.0);
                pixmap.stroke_path(&lp, &solid_paint(l.stroke, l.opacity), &st, xf, None);
            }
        }
        if let Some(rr) = rounded_rect_path(l.rect.min_x, l.rect.min_y, l.rect.width(), l.rect.height(), 6.0) {
            pixmap.fill_path(&rr, &solid_paint(l.fill, l.opacity), FillRule::Winding, xf, None);
            if !l.hachure_cmds.is_empty() {
                if let Some(hp) = path_from_cmds(&l.hachure_cmds) {
                    let hc = l.hachure_color.unwrap_or(l.stroke);
                    let st = make_stroke(0.65, LineCap::Round, LineJoin::Round, &[], 0.0);
                    pixmap.stroke_path(&hp, &solid_paint(hc, l.opacity), &st, xf, None);
                }
            }
            if let Some([p1, p2]) = &l.sketch_passes {
                let st = make_stroke(1.0, LineCap::Round, LineJoin::Round, &[], 0.0);
                if let Some(path1) = path_from_cmds(p1) {
                    pixmap.stroke_path(&path1, &solid_paint(l.stroke, l.opacity), &st, xf, None);
                }
                if let Some(path2) = path_from_cmds(p2) {
                    pixmap.stroke_path(
                        &path2,
                        &solid_paint(l.stroke, l.opacity * 0.54),
                        &st,
                        xf,
                        None,
                    );
                }
            } else {
                let st = make_stroke(1.0, LineCap::Round, LineJoin::Round, &[], 0.0);
                pixmap.stroke_path(&rr, &solid_paint(l.stroke, l.opacity), &st, xf, None);
            }
        }
        for run in &l.text_runs {
            draw_text_run(fonts, pixmap, run, xf, l.opacity, None);
        }
    }
    if let Some(leg) = &scene.legend {
        let leg_xf = if leg.in_world_space {
            xf
        } else {
            Transform::from_scale(dpr, dpr)
        };
        draw_legend(leg, pixmap, leg_xf, fonts);
    }
}

/// Rasterize `&Scene` into `pixmap` using `dpr`, `FontRegistry`, and `RenderCache`.
///
/// Guarantees every pixel in `pixmap` is fully opaque (`alpha == 255`), so premultiplied and
/// straight RGBA layouts are identical.
pub fn render_scene(
    scene: &Scene,
    pixmap: &mut Pixmap,
    dpr: f32,
    fonts: &mut FontRegistry,
    cache: &mut RenderCache,
) {
    let pw = pixmap.width();
    let ph = pixmap.height();
    let xf = world_transform(scene, dpr);
    let has_anim = scene.animate_edges
        && scene
            .edges
            .iter()
            .any(|e| e.animate_overlay || !e.dash.is_empty());

    let key = hash_scene_static(scene, pw, ph, dpr);
    let cache_valid = cache.cached_static_key == key
        && cache.cached_size == (pw, ph)
        && cache.cached_underlay.is_some()
        && (!has_anim || cache.cached_overlay.is_some());

    if !cache_valid {
        let Some(mut underlay) = Pixmap::new(pw, ph) else {
            return;
        };
        // Invariant: opaque background fill so every pixel has alpha == 255.
        underlay.fill(rgba_to_skia(opaque_rgba(scene.background)));
        draw_grid(scene, &mut underlay, dpr);
        for g in &scene.groups {
            draw_group(g, &mut underlay, xf, fonts);
        }

        if has_anim {
            // Static base strokes + markers for non-dashed edges only; animated dashes + markers
            // are drawn per frame between underlay and overlay to preserve exact z-order.
            for e in &scene.edges {
                if e.dash.is_empty() {
                    draw_edge_base(e, &mut underlay, xf, 0.0);
                    if !e.animate_overlay {
                        draw_marker(&e.end_marker, e.opacity, scene.sketch_mode, &mut underlay, xf);
                        draw_marker(&e.start_marker, e.opacity, scene.sketch_mode, &mut underlay, xf);
                    }
                }
            }
            let Some(mut overlay) = Pixmap::new(pw, ph) else {
                return;
            };
            render_overlay_layer(scene, &mut overlay, dpr, xf, fonts, cache);
            cache.cached_underlay = Some(underlay);
            cache.cached_overlay = Some(overlay);
        } else {
            for e in &scene.edges {
                draw_edge_base(e, &mut underlay, xf, 0.0);
            }
            for e in &scene.edges {
                draw_edge_jumps(e, scene.background, &mut underlay, xf);
            }
            for e in &scene.edges {
                draw_marker(&e.end_marker, e.opacity, scene.sketch_mode, &mut underlay, xf);
                draw_marker(&e.start_marker, e.opacity, scene.sketch_mode, &mut underlay, xf);
            }
            render_overlay_layer(scene, &mut underlay, dpr, xf, fonts, cache);
            cache.cached_underlay = Some(underlay);
            cache.cached_overlay = None;
        }
        cache.cached_static_key = key;
        cache.cached_size = (pw, ph);
    }

    if let Some(underlay) = &cache.cached_underlay {
        pixmap.data_mut().copy_from_slice(underlay.data());
    }

    if has_anim {
        for e in &scene.edges {
            if !e.dash.is_empty() {
                draw_edge_base(e, pixmap, xf, e.dash_offset);
            } else if e.animate_overlay {
                draw_edge_overlay(e, pixmap, xf);
            }
        }
        for e in &scene.edges {
            draw_edge_jumps(e, scene.background, pixmap, xf);
            if !e.dash.is_empty() || e.animate_overlay {
                draw_marker(&e.end_marker, e.opacity, scene.sketch_mode, pixmap, xf);
                draw_marker(&e.start_marker, e.opacity, scene.sketch_mode, pixmap, xf);
            }
        }
        if let Some(overlay) = &cache.cached_overlay {
            blit_premultiplied_source_over(pixmap.data_mut(), overlay.data());
        }
    }
}

/// Fast premultiplied `SourceOver` composite skipping transparent pixels (`src_a == 0`)
/// and copying opaque pixels (`src_a == 255`) verbatim.
#[inline]
fn blit_premultiplied_source_over(dst: &mut [u8], src: &[u8]) {
    for (d, s) in dst.chunks_exact_mut(4).zip(src.chunks_exact(4)) {
        let sa = s[3];
        if sa == 0 {
            continue;
        }
        if sa == 255 {
            d.copy_from_slice(s);
            continue;
        }
        let inv = 255u32 - sa as u32;
        d[0] = (s[0] as u32 + (d[0] as u32 * inv + 127) / 255).min(255) as u8;
        d[1] = (s[1] as u32 + (d[1] as u32 * inv + 127) / 255).min(255) as u8;
        d[2] = (s[2] as u32 + (d[2] as u32 * inv + 127) / 255).min(255) as u8;
        d[3] = 255;
    }
}

/// Encode an opaque `tiny_skia::Pixmap` to PNG bytes.
pub fn encode_png(pixmap: &Pixmap) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let encoder = PngEncoder::new(&mut out);
    encoder
        .write_image(
            pixmap.data(),
            pixmap.width(),
            pixmap.height(),
            ExtendedColorType::Rgba8,
        )
        .map_err(|e| format!("PNG encode failed: {e}"))?;
    Ok(out)
}

/// Encode an opaque `tiny_skia::Pixmap` to RGB JPEG bytes.
pub fn encode_jpeg(pixmap: &Pixmap, quality: u8) -> Result<Vec<u8>, String> {
    let w = pixmap.width();
    let h = pixmap.height();
    let src = pixmap.data();
    let mut rgb = Vec::with_capacity((w as usize) * (h as usize) * 3);
    for px in src.chunks_exact(4) {
        rgb.push(px[0]);
        rgb.push(px[1]);
        rgb.push(px[2]);
    }
    let mut out = Vec::new();
    let encoder = JpegEncoder::new_with_quality(&mut out, quality.clamp(1, 100));
    encoder
        .write_image(&rgb, w, h, ExtendedColorType::Rgb8)
        .map_err(|e| format!("JPEG encode failed: {e}"))?;
    Ok(out)
}
