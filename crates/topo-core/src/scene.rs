//! Inspectable, deterministic pre-render DisplayList IR (`Scene`).
//!
//! Built once from `GraphIR`, `LayoutState`, `RoutedEdge`, `LabelPlacement`, `DiagramTheme`,
//! and `FontRegistry` BEFORE touching SVG strings or raster pixels. Both `svg.rs` and `render.rs`
//! consume `&Scene` directly, guaranteeing pixel/vector parity and enabling pre-render invariant
//! verification (`measured_w <= max_w + 1.0`, legend wrapping, UML bevels, opacity, sketch passes).

use std::collections::HashMap;

use serde::Serialize;

use crate::camera::Camera;
use crate::fonts::{FontFamilyKind, FontRegistry, FontStyle, TextAlign, TextBaseline};
use crate::icons::{
    get_provider_style, icon_sub_label, is_official_icon, resolve_node_icon_key,
};
use crate::ir::{EdgeMarker, GraphIR, NodeCardStyle, NodeShape, Rect};
use crate::labels::LabelPlacement;
use crate::layout::LayoutState;
use crate::router::RoutedEdge;
use crate::semantics::{
    LegendData, LegendLineKind, ResolvedClassPalette, build_class_palette, compute_legend_data,
    is_anchor_class, is_muted_class, pick_readable_text_color, semantic_color,
};
use crate::sketch::{
    PathCmd, sketch_edge_passes, sketch_hachure_segments, sketch_rounded_rect_passes,
};
use crate::themes::{DiagramTheme, GridType, Rgba, ThemeId, get_theme, parse_color_rgba};

/// Serializable mirror helper for `crate::ir::Rect`.
mod serde_rect {
    use super::Rect;
    use serde::Serializer;
    use serde::ser::SerializeStruct;

    pub fn serialize<S: Serializer>(r: &Rect, s: S) -> Result<S::Ok, S::Error> {
        let mut st = s.serialize_struct("Rect", 4)?;
        st.serialize_field("minX", &r.min_x)?;
        st.serialize_field("minY", &r.min_y)?;
        st.serialize_field("maxX", &r.max_x)?;
        st.serialize_field("maxY", &r.max_y)?;
        st.end()
    }
}

mod serde_opt_rect {
    use super::Rect;
    use serde::{Serialize, Serializer};

    #[derive(Serialize)]
    struct RectProxy {
        #[serde(rename = "minX")]
        min_x: f32,
        #[serde(rename = "minY")]
        min_y: f32,
        #[serde(rename = "maxX")]
        max_x: f32,
        #[serde(rename = "maxY")]
        max_y: f32,
    }

    pub fn serialize<S: Serializer>(opt: &Option<Rect>, s: S) -> Result<S::Ok, S::Error> {
        match opt {
            Some(r) => RectProxy {
                min_x: r.min_x,
                min_y: r.min_y,
                max_x: r.max_x,
                max_y: r.max_y,
            }
            .serialize(s),
            None => s.serialize_none(),
        }
    }
}

mod serde_card_style {
    use super::NodeCardStyle;
    use serde::Serializer;

    pub fn serialize<S: Serializer>(style: &NodeCardStyle, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_u8(*style as u8)
    }
}

mod serde_edge_marker {
    use super::EdgeMarker;
    use serde::Serializer;

    pub fn serialize<S: Serializer>(m: &EdgeMarker, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(m.as_str())
    }
}

fn path_cmd_to_proxy(cmd: &PathCmd) -> PathCmdProxy {
    match *cmd {
        PathCmd::MoveTo(x, y) => PathCmdProxy::MoveTo(x, y),
        PathCmd::LineTo(x, y) => PathCmdProxy::LineTo(x, y),
        PathCmd::QuadTo(cx, cy, x, y) => PathCmdProxy::QuadTo(cx, cy, x, y),
        PathCmd::CubicTo(c1x, c1y, c2x, c2y, x, y) => PathCmdProxy::CubicTo(c1x, c1y, c2x, c2y, x, y),
        PathCmd::Close => PathCmdProxy::Close,
    }
}

#[derive(Serialize)]
enum PathCmdProxy {
    MoveTo(f32, f32),
    LineTo(f32, f32),
    QuadTo(f32, f32, f32, f32),
    CubicTo(f32, f32, f32, f32, f32, f32),
    Close,
}

mod serde_path_cmds {
    use super::{PathCmd, PathCmdProxy, path_cmd_to_proxy};
    use serde::{Serialize, Serializer};

    pub fn serialize<S: Serializer>(cmds: &[PathCmd], s: S) -> Result<S::Ok, S::Error> {
        let proxies: Vec<PathCmdProxy> = cmds.iter().map(path_cmd_to_proxy).collect();
        proxies.serialize(s)
    }
}

mod serde_opt_sketch_passes {
    use super::{PathCmd, PathCmdProxy, path_cmd_to_proxy};
    use serde::{Serialize, Serializer};

    pub fn serialize<S: Serializer>(
        opt: &Option<[Vec<PathCmd>; 2]>,
        s: S,
    ) -> Result<S::Ok, S::Error> {
        match opt {
            Some([p1, p2]) => {
                let a: Vec<PathCmdProxy> = p1.iter().map(path_cmd_to_proxy).collect();
                let b: Vec<PathCmdProxy> = p2.iter().map(path_cmd_to_proxy).collect();
                Some([a, b]).serialize(s)
            }
            None => s.serialize_none(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TextRun {
    pub text: String,
    pub x: f32,
    pub y: f32,
    pub max_w: f32,
    pub measured_w: f32,
    pub truncated: bool,
    pub style: FontStyle,
    pub color: Rgba,
    pub align: TextAlign,
    pub baseline: TextBaseline,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneGrid {
    pub grid_type: GridType,
    pub color: Rgba,
    pub step: f32,
    pub offset_x: f32,
    pub offset_y: f32,
    pub in_world_space: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneGroup {
    pub idx: usize,
    pub id: String,
    pub cls: String,
    pub depth: usize,
    #[serde(with = "serde_rect")]
    pub rect: Rect,
    pub radius: f32,
    pub is_deployment: bool,
    pub bevel_depth: f32,
    pub bevel_fill: Option<Rgba>,
    pub fill: Rgba,
    pub stroke: Rgba,
    pub stroke_width: f32,
    pub dash: Vec<f32>,
    pub opacity: f32,
    #[serde(with = "serde_path_cmds")]
    pub hachure_cmds: Vec<PathCmd>,
    pub hachure_color: Option<Rgba>,
    pub hachure_width: f32,
    #[serde(with = "serde_opt_sketch_passes")]
    pub sketch_passes: Option<[Vec<PathCmd>; 2]>,
    #[serde(with = "serde_opt_rect")]
    pub title_bg_rect: Option<Rect>,
    pub title_bg_color: Option<Rgba>,
    pub title_run: TextRun,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneMarker {
    #[serde(with = "serde_edge_marker")]
    pub kind: EdgeMarker,
    pub x: f32,
    pub y: f32,
    pub angle_rad: f32,
    pub size: f32,
    pub color: Rgba,
    pub fill_bg: Rgba,
    pub sketch_seed: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EdgeJump {
    pub x: f32,
    pub y: f32,
    pub horizontal: bool,
    pub radius: f32,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneEdge {
    pub idx: usize,
    pub from: usize,
    pub to: usize,
    pub cls: String,
    pub is_ortho: bool,
    pub pts: Vec<(f32, f32)>,
    #[serde(with = "serde_path_cmds")]
    pub path_cmds: Vec<PathCmd>,
    #[serde(with = "serde_opt_sketch_passes")]
    pub sketch_passes: Option<[Vec<PathCmd>; 2]>,
    pub jumps: Vec<EdgeJump>,
    pub stroke: Rgba,
    pub stroke_width: f32,
    pub dash: Vec<f32>,
    pub dash_offset: f32,
    pub opacity: f32,
    pub animate_overlay: bool,
    pub overlay_dash_offset: f32,
    pub overlay_color: Rgba,
    pub overlay_width: f32,
    pub overlay_alpha: f32,
    pub start_marker: SceneMarker,
    pub end_marker: SceneMarker,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneIcon {
    pub key: String,
    pub official: bool,
    #[serde(with = "serde_opt_rect")]
    pub well_rect: Option<Rect>,
    pub well_radius: f32,
    pub well_fill: Option<Rgba>,
    pub well_stroke: Option<Rgba>,
    pub well_stroke_width: f32,
    #[serde(with = "serde_rect")]
    pub icon_rect: Rect,
    pub glyph_color: Rgba,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneNode {
    pub idx: usize,
    pub id: String,
    pub cls: String,
    pub is_anchor: bool,
    pub is_class_card: bool,
    #[serde(with = "serde_card_style")]
    pub card_style: NodeCardStyle,
    #[serde(with = "serde_rect")]
    pub rect: Rect,
    pub radius: f32,
    pub is_deployment: bool,
    pub bevel_depth: f32,
    pub bevel_fill: Option<Rgba>,
    pub fill: Rgba,
    pub stroke: Rgba,
    pub stroke_width: f32,
    pub shadow: Rgba,
    pub opacity: f32,
    #[serde(with = "serde_opt_rect")]
    pub header_rect: Option<Rect>,
    pub header_tint: Option<Rgba>,
    #[serde(with = "serde_opt_rect")]
    pub stripe_rect: Option<Rect>,
    pub stripe_color: Option<Rgba>,
    pub dividers: Vec<(f32, f32, f32, Rgba)>,
    #[serde(with = "serde_path_cmds")]
    pub hachure_cmds: Vec<PathCmd>,
    pub hachure_color: Option<Rgba>,
    pub hachure_width: f32,
    #[serde(with = "serde_opt_sketch_passes")]
    pub sketch_passes: Option<[Vec<PathCmd>; 2]>,
    pub icon: Option<SceneIcon>,
    pub text_runs: Vec<TextRun>,
    pub pinned_dot: Option<(f32, f32, f32, Rgba)>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneLabel {
    pub edge_idx: usize,
    pub cls: String,
    #[serde(with = "serde_rect")]
    pub rect: Rect,
    pub anchor: (f32, f32),
    pub leader_line: Option<((f32, f32), (f32, f32))>,
    pub fill: Rgba,
    pub stroke: Rgba,
    pub opacity: f32,
    #[serde(with = "serde_path_cmds")]
    pub hachure_cmds: Vec<PathCmd>,
    pub hachure_color: Option<Rgba>,
    #[serde(with = "serde_opt_sketch_passes")]
    pub sketch_passes: Option<[Vec<PathCmd>; 2]>,
    pub text_runs: Vec<TextRun>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum SceneLegendGlyph {
    Line {
        line_kind: LegendLineKind,
        x: f32,
        y: f32,
        len: f32,
        color: Rgba,
    },
    ColorDot {
        cx: f32,
        cy: f32,
        r: f32,
        color: Rgba,
    },
    AnchorSwatch {
        #[serde(with = "serde_rect")]
        rect: Rect,
        fill: Rgba,
        stroke: Rgba,
    },
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneLegendItem {
    pub glyph: SceneLegendGlyph,
    pub text_run: TextRun,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneLegend {
    #[serde(with = "serde_rect")]
    pub rect: Rect,
    pub fill: Rgba,
    pub border: Rgba,
    pub in_world_space: bool,
    #[serde(with = "serde_opt_sketch_passes")]
    pub sketch_passes: Option<[Vec<PathCmd>; 2]>,
    pub items: Vec<SceneLegendItem>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Scene {
    pub width: f32,
    pub height: f32,
    #[serde(with = "serde_rect")]
    pub bounds: Rect,
    pub export_min_x: f32,
    pub export_min_y: f32,
    pub camera: Camera,
    pub theme_id: ThemeId,
    pub dark: bool,
    pub background: Rgba,
    pub grid: Option<SceneGrid>,
    pub groups: Vec<SceneGroup>,
    pub edges: Vec<SceneEdge>,
    pub nodes: Vec<SceneNode>,
    pub labels: Vec<SceneLabel>,
    pub legend: Option<SceneLegend>,
    pub palette: ResolvedClassPalette,
    pub sketch_mode: bool,
    pub animate_edges: bool,
    pub elapsed_sec: f32,
    #[serde(with = "serde_card_style")]
    pub card_style: NodeCardStyle,
}

#[derive(Debug, Clone, Copy)]
pub enum SceneMode {
    Viewport {
        width: f32,
        height: f32,
        camera: Camera,
    },
    ExportBounds,
    ExportFixed {
        width: f32,
        height: f32,
        camera: Option<Camera>,
    },
}

#[derive(Debug, Clone)]
pub struct SceneBuildOptions<'a> {
    pub mode: SceneMode,
    pub theme_id: ThemeId,
    pub card_style: NodeCardStyle,
    pub show_grid: bool,
    pub show_labels: bool,
    pub show_legend: bool,
    pub sketch_mode: bool,
    pub animate_edges: bool,
    pub elapsed_sec: f32,
    pub class_overrides: Option<&'a HashMap<String, String>>,
    pub hover_node: Option<usize>,
    pub hover_group: Option<usize>,
    pub minimal_cards: bool,
    pub collapse_labels: bool,
    pub focus: Option<&'a str>,
    pub bounds: [f32; 4],
}

const FOCUS_DIM_OPACITY: f32 = 0.15;
const JUMP_RADIUS: f32 = 6.0;

fn class_matches_token(cls: &str, needle_lower: &str) -> bool {
    let trimmed = cls.trim().to_ascii_lowercase();
    if trimmed.is_empty() || needle_lower.is_empty() {
        return false;
    }
    if trimmed == needle_lower {
        return true;
    }
    trimmed
        .split(|c: char| !c.is_alphanumeric() && c != '_' && c != '-')
        .any(|tok| tok == needle_lower)
}

/// 3-tier pre-attentive edge weight/opacity hierarchy:
/// - `2`: Primary / active (`delegates`, `handoff`, `deploy`, `anchor`, `critical`, `alert`, `error`)
/// - `1`: Standard (default solid edges)
/// - `0`: Context / background (`dashed`, `symlink`, `bridge`, `muted`, `residual`)
fn edge_visual_tier(cls: &str, dashed: bool) -> u8 {
    let lower = cls.trim().to_ascii_lowercase();
    let is_primary = !lower.is_empty()
        && lower
            .split(|c: char| !c.is_alphanumeric() && c != '_' && c != '-')
            .any(|tok| {
                matches!(
                    tok,
                    "delegates" | "handoff" | "deploy" | "anchor" | "critical" | "alert" | "error"
                )
            });
    if is_primary && !dashed {
        return 2;
    }
    let is_context = dashed
        || lower
            .split(|c: char| !c.is_alphanumeric() && c != '_' && c != '-')
            .any(|tok| matches!(tok, "symlink" | "bridge" | "muted" | "residual"));
    if is_context { 0 } else { 1 }
}

fn effective_sub_label(
    icon_key: &str,
    shape: &str,
    stereotype: &str,
    minimal_cards: bool,
) -> String {
    if minimal_cards && stereotype.trim().is_empty() {
        return String::new();
    }
    icon_sub_label(icon_key, shape, stereotype)
}

#[derive(Clone, Copy)]
struct OrthoSeg {
    scene_edge_pos: usize,
    x1: f32,
    y1: f32,
    x2: f32,
    y2: f32,
    priority: i32,
}

fn compute_ortho_edge_jumps(edges: &mut [SceneEdge], edge_priorities: &[i32]) {
    let mut h_segs: Vec<OrthoSeg> = Vec::new();
    let mut v_segs: Vec<OrthoSeg> = Vec::new();

    for (pos, e) in edges.iter().enumerate() {
        if !e.is_ortho || e.pts.len() < 2 {
            continue;
        }
        let prio = edge_priorities.get(pos).copied().unwrap_or(1);
        for w in e.pts.windows(2) {
            let (x1, y1) = w[0];
            let (x2, y2) = w[1];
            let dx = (x2 - x1).abs();
            let dy = (y2 - y1).abs();
            if dy < 0.75 && dx >= 18.0 {
                h_segs.push(OrthoSeg {
                    scene_edge_pos: pos,
                    x1: x1.min(x2),
                    y1: (y1 + y2) * 0.5,
                    x2: x1.max(x2),
                    y2: (y1 + y2) * 0.5,
                    priority: prio,
                });
            } else if dx < 0.75 && dy >= 18.0 {
                v_segs.push(OrthoSeg {
                    scene_edge_pos: pos,
                    x1: (x1 + x2) * 0.5,
                    y1: y1.min(y2),
                    x2: (x1 + x2) * 0.5,
                    y2: y1.max(y2),
                    priority: prio,
                });
            }
        }
    }

    let seg_margin = 9.0;
    let endpoint_margin = 12.0;
    let min_jump_sep = JUMP_RADIUS * 2.0 + 3.0;

    for h in &h_segs {
        for v in &v_segs {
            if h.scene_edge_pos == v.scene_edge_pos {
                continue;
            }
            let ix = v.x1;
            let iy = h.y1;
            // Strictly interior intersection (ignore corners, colinear touches, shared endpoints).
            if ix <= h.x1 + seg_margin || ix >= h.x2 - seg_margin {
                continue;
            }
            if iy <= v.y1 + seg_margin || iy >= v.y2 - seg_margin {
                continue;
            }

            let eh = &edges[h.scene_edge_pos];
            let ev = &edges[v.scene_edge_pos];
            let near_end = |e: &SceneEdge| {
                let s = e.pts[0];
                let t = e.pts[e.pts.len() - 1];
                (ix - s.0).hypot(iy - s.1) < endpoint_margin
                    || (ix - t.0).hypot(iy - t.1) < endpoint_margin
            };
            if near_end(eh) || near_end(ev) {
                continue;
            }

            // Higher priority (focus / primary) jumps over lower priority; ties break H over V.
            let (jumper_pos, is_horiz) = if h.priority > v.priority {
                (h.scene_edge_pos, true)
            } else if v.priority > h.priority {
                (v.scene_edge_pos, false)
            } else {
                (h.scene_edge_pos, true)
            };

            let jumps = &mut edges[jumper_pos].jumps;
            if jumps
                .iter()
                .any(|j| (j.x - ix).hypot(j.y - iy) < min_jump_sep)
            {
                continue;
            }
            jumps.push(EdgeJump {
                x: ix,
                y: iy,
                horizontal: is_horiz,
                radius: JUMP_RADIUS,
            });
        }
    }
}

#[inline]
fn col(s: &str) -> Rgba {
    parse_color_rgba(s).unwrap_or(Rgba::rgb(0, 0, 0))
}

#[inline]
fn with_alpha(c: Rgba, alpha_f32: f32) -> Rgba {
    Rgba::new(
        c.r,
        c.g,
        c.b,
        (alpha_f32.clamp(0.0, 1.0) * 255.0).round() as u8,
    )
}

fn make_text_run(
    fonts: &mut FontRegistry,
    text: &str,
    x: f32,
    y: f32,
    max_w: f32,
    style: FontStyle,
    color: Rgba,
    align: TextAlign,
    baseline: TextBaseline,
) -> TextRun {
    let safe_max = max_w.max(0.0);
    let (fitted, measured_w, truncated) = fonts.fit_text(text, safe_max, style);
    TextRun {
        text: fitted,
        x,
        y,
        max_w: safe_max,
        measured_w,
        truncated,
        style,
        color,
        align,
        baseline,
    }
}

fn make_raw_text_run(
    fonts: &mut FontRegistry,
    text: &str,
    x: f32,
    y: f32,
    max_w: f32,
    style: FontStyle,
    color: Rgba,
    align: TextAlign,
    baseline: TextBaseline,
) -> TextRun {
    let measured_w = fonts.measure_text(text, style);
    if max_w > 0.0 && measured_w > max_w {
        return make_text_run(fonts, text, x, y, max_w, style, color, align, baseline);
    }
    TextRun {
        text: text.to_string(),
        x,
        y,
        max_w: max_w.max(measured_w),
        measured_w,
        truncated: false,
        style,
        color,
        align,
        baseline,
    }
}

pub fn ortho_path_cmds(pts: &[(f32, f32)], r: f32) -> Vec<PathCmd> {
    if pts.len() < 2 {
        return Vec::new();
    }
    let mut cmds = Vec::with_capacity(pts.len() * 2);
    cmds.push(PathCmd::MoveTo(pts[0].0, pts[0].1));
    for i in 1..pts.len() - 1 {
        let prev = pts[i - 1];
        let cur = pts[i];
        let next = pts[i + 1];
        let d1 = (cur.0 - prev.0).hypot(cur.1 - prev.1);
        let d2 = (next.0 - cur.0).hypot(next.1 - cur.1);
        let cr = r.min(d1 * 0.45).min(d2 * 0.45);
        if d1 < 0.5 || d2 < 0.5 || cr < 0.5 {
            cmds.push(PathCmd::LineTo(cur.0, cur.1));
            continue;
        }
        let p1x = cur.0 + ((prev.0 - cur.0) / d1) * cr;
        let p1y = cur.1 + ((prev.1 - cur.1) / d1) * cr;
        let p2x = cur.0 + ((next.0 - cur.0) / d2) * cr;
        let p2y = cur.1 + ((next.1 - cur.1) / d2) * cr;
        cmds.push(PathCmd::LineTo(p1x, p1y));
        cmds.push(PathCmd::QuadTo(cur.0, cur.1, p2x, p2y));
    }
    let last = pts[pts.len() - 1];
    cmds.push(PathCmd::LineTo(last.0, last.1));
    cmds
}

pub fn cubic_path_cmds(pts: &[(f32, f32)]) -> Vec<PathCmd> {
    if pts.len() < 4 {
        return Vec::new();
    }
    let mut cmds = Vec::with_capacity(1 + pts.len() / 3);
    cmds.push(PathCmd::MoveTo(pts[0].0, pts[0].1));
    let mut i = 1;
    while i + 2 < pts.len() {
        cmds.push(PathCmd::CubicTo(
            pts[i].0,
            pts[i].1,
            pts[i + 1].0,
            pts[i + 1].1,
            pts[i + 2].0,
            pts[i + 2].1,
        ));
        i += 3;
    }
    cmds
}

fn resolve_anchor_colors(
    theme: &DiagramTheme,
    class_colors: &HashMap<String, String>,
) -> (Rgba, Rgba, Rgba, Rgba) {
    let Some(custom) = class_colors.get("anchor") else {
        return (
            col(theme.anchor_fill),
            col(theme.anchor_stroke),
            col(theme.anchor_text),
            col(theme.anchor_sub),
        );
    };
    if custom.eq_ignore_ascii_case(theme.anchor_fill) {
        return (
            col(theme.anchor_fill),
            col(theme.anchor_stroke),
            col(theme.anchor_text),
            col(theme.anchor_sub),
        );
    }
    let fill = col(custom);
    let text_hex = pick_readable_text_color(custom);
    let text = col(text_hex);
    let sub = if text_hex == "#FFFFFF" {
        Rgba::new(255, 255, 255, 184)
    } else {
        Rgba::new(24, 24, 27, 173)
    };
    (fill, fill, text, sub)
}

fn resolve_edge_markers(start: EdgeMarker, end: EdgeMarker, undirected: bool, bidirectional: bool) -> (EdgeMarker, EdgeMarker) {
    if start != EdgeMarker::None || end != EdgeMarker::None {
        return (start, end);
    }
    if undirected {
        (EdgeMarker::None, EdgeMarker::None)
    } else if bidirectional {
        (EdgeMarker::Arrow, EdgeMarker::Arrow)
    } else {
        (EdgeMarker::None, EdgeMarker::Arrow)
    }
}

fn layout_legend(
    legend: &LegendData,
    theme: &DiagramTheme,
    fonts: &mut FontRegistry,
    box_x: f32,
    box_y: f32,
    box_w: f32,
    sketch_mode: bool,
    in_world_space: bool,
) -> SceneLegend {
    // Scale up legend typography smoothly on large executive canvases (> 2000px wide)
    // while keeping all small/medium diagrams 100% identical to v0.2.0!
    let macro_scale = if in_world_space {
        ((box_w - 2000.0) / 1400.0).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let usable_w = (box_w - 28.0).max(140.0);
    let font_size = 10.5 + macro_scale * 4.5;
    let row_h = 22.0 + macro_scale * 10.0;
    let line_len = 22.0 + macro_scale * 8.0;
    let dot_r = 4.5 + macro_scale * 1.8;
    let swatch_w = 12.0 + macro_scale * 4.0;
    let swatch_h = 10.0 + macro_scale * 3.0;
    let font_style = if sketch_mode {
        FontStyle::sketch(500, font_size)
    } else {
        FontStyle::ui(500, font_size)
    };
    let text_color = col(theme.hud_text);
    let edge_color = col(theme.edge_color);
    let anchor_stroke = if theme.dark {
        col("#60A5FA")
    } else {
        col(theme.anchor_fill)
    };

    struct PendingItem {
        is_line: bool,
        line_kind: LegendLineKind,
        is_anchor: bool,
        color: Rgba,
        label: String,
        measured_w: f32,
        max_w: f32,
        truncated: bool,
        width: f32,
    }

    let item_gap = 16.0 + macro_scale * 10.0;
    let mut pending: Vec<PendingItem> = Vec::with_capacity(legend.lines.len() + legend.colors.len());
    for l in &legend.lines {
        let max_lw = (usable_w - (line_len + 22.0)).max(24.0);
        let (fitted, mw, truncated) = fonts.fit_text(&l.label, max_lw, font_style);
        let w = (line_len + 8.0 + mw + item_gap).min(usable_w);
        pending.push(PendingItem {
            is_line: true,
            line_kind: l.kind,
            is_anchor: false,
            color: edge_color,
            label: fitted,
            measured_w: mw,
            max_w: max_lw,
            truncated,
            width: w,
        });
    }
    for c in &legend.colors {
        let max_lw = (usable_w - 34.0).max(24.0);
        let (fitted, mw, truncated) = fonts.fit_text(&c.label, max_lw, font_style);
        let is_anchor = c.kind == crate::semantics::ClassEntryKind::Anchor;
        let glyph_w = if is_anchor { swatch_w + 6.0 } else { dot_r * 2.0 + 8.0 };
        let w = (glyph_w + mw + item_gap).min(usable_w);
        pending.push(PendingItem {
            is_line: false,
            line_kind: LegendLineKind::Solid,
            is_anchor,
            color: col(&c.color),
            label: fitted,
            measured_w: mw,
            max_w: max_lw,
            truncated,
            width: w,
        });
    }

    let mut rows: Vec<(Vec<PendingItem>, f32)> = Vec::new();
    let mut cur_row: Vec<PendingItem> = Vec::new();
    let mut cur_w = 0.0f32;
    for item in pending {
        if !cur_row.is_empty() && cur_w + item.width > usable_w {
            rows.push((cur_row, cur_w));
            cur_row = vec![item];
            cur_w = cur_row[0].width;
        } else {
            cur_w += item.width;
            cur_row.push(item);
        }
    }
    if !cur_row.is_empty() {
        rows.push((cur_row, cur_w));
    }

    let pad_y = 18.0 + macro_scale * 8.0;
    let total_h = rows.len() as f32 * row_h + pad_y;
    let mut items = Vec::new();

    for (ri, (row, rw)) in rows.into_iter().enumerate() {
        let row_vis_w = (rw - item_gap).max(0.0);
        let mut cx = if macro_scale > 0.05 {
            box_x + ((box_w - row_vis_w) * 0.5).max(14.0)
        } else {
            box_x + 14.0
        };
        let cy = box_y + pad_y * 0.5 + row_h * 0.5 + ri as f32 * row_h;
        for item in row {
            let (glyph, text_x) = if item.is_line {
                (
                    SceneLegendGlyph::Line {
                        line_kind: item.line_kind,
                        x: cx,
                        y: cy,
                        len: line_len,
                        color: item.color,
                    },
                    cx + line_len + 7.0,
                )
            } else if item.is_anchor {
                (
                    SceneLegendGlyph::AnchorSwatch {
                        rect: Rect::new(cx, cy - swatch_h * 0.5, cx + swatch_w, cy + swatch_h * 0.5),
                        fill: item.color,
                        stroke: if theme.dark { anchor_stroke } else { item.color },
                    },
                    cx + swatch_w + 5.0,
                )
            } else {
                (
                    SceneLegendGlyph::ColorDot {
                        cx: cx + dot_r,
                        cy,
                        r: dot_r,
                        color: item.color,
                    },
                    cx + dot_r * 2.0 + 6.0,
                )
            };
            items.push(SceneLegendItem {
                glyph,
                text_run: TextRun {
                    text: item.label,
                    x: text_x,
                    y: cy,
                    max_w: item.max_w,
                    measured_w: item.measured_w,
                    truncated: item.truncated,
                    style: font_style,
                    color: text_color,
                    align: TextAlign::Left,
                    baseline: TextBaseline::Middle,
                },
            });
            cx += item.width;
        }
    }

    let sketch_passes = if sketch_mode {
        Some(sketch_rounded_rect_passes(
            box_x,
            box_y,
            box_w,
            total_h,
            10.0,
            "legend:box",
            1.35,
        ))
    } else {
        None
    };

    SceneLegend {
        rect: Rect::new(box_x, box_y, box_x + box_w, box_y + total_h),
        fill: col(theme.hud_bg),
        border: col(theme.hud_border),
        in_world_space,
        sketch_passes,
        items,
    }
}

/// Build an inspectable, deterministic `Scene` DisplayList using `FontRegistry` for exact metrics.
pub fn build_scene(
    graph: &GraphIR,
    layout: &LayoutState,
    routed: &[RoutedEdge],
    labels: &[LabelPlacement],
    fonts: &mut FontRegistry,
    opts: &SceneBuildOptions<'_>,
) -> Scene {
    let theme = get_theme(opts.theme_id);
    let palette = build_class_palette(graph, theme, opts.class_overrides);
    let class_colors = &palette.color_by_key;
    let background = col(theme.canvas_bg);

    let [min_x, min_y, max_x, max_y] = opts.bounds;
    let bounds = Rect::new(min_x, min_y, max_x, max_y);
    let legend_data = if opts.show_legend {
        let ld = compute_legend_data(graph, theme, opts.class_overrides);
        if ld.is_empty { None } else { Some(ld) }
    } else {
        None
    };

    let (width, height, export_min_x, export_min_y, camera, scene_legend, grid_in_world) =
        match opts.mode {
            SceneMode::Viewport {
                width,
                height,
                camera,
            } => {
                let w = width.max(1.0);
                let h = height.max(1.0);
                (w, h, 0.0, 0.0, camera, None, false)
            }
            SceneMode::ExportBounds => {
                let base_w = (max_x - min_x).max(200.0);
                let w = base_w.max(340.0);
                let ex_min_x = min_x - (w - base_w) * 0.5;
                let base_h = (max_y - min_y).max(150.0);
                let built_legend = legend_data.as_ref().map(|ld| {
                    let bx = ex_min_x + 16.0;
                    let bw = (w - 32.0).max(200.0);
                    let ly = min_y + base_h + 4.0;
                    layout_legend(ld, theme, fonts, bx, ly, bw, opts.sketch_mode, true)
                });
                let extra_h = built_legend
                    .as_ref()
                    .map_or(0.0, |l| l.rect.height() + 18.0);
                let h = base_h + extra_h;
                let cam = Camera {
                    x: ex_min_x + w * 0.5,
                    y: min_y + h * 0.5,
                    zoom: 1.0,
                };
                (w, h, ex_min_x, min_y, cam, built_legend, true)
            }
            SceneMode::ExportFixed {
                width,
                height,
                camera,
            } => {
                let w = width.max(1.0).round();
                let h = height.max(1.0).round();
                let cam = camera.unwrap_or(Camera {
                    x: (min_x + max_x) * 0.5,
                    y: (min_y + max_y) * 0.5,
                    zoom: 1.0,
                });
                let built_legend = legend_data.as_ref().map(|ld| {
                    let bw = (w - 32.0).max(200.0);
                    layout_legend(ld, theme, fonts, 16.0, 12.0, bw, opts.sketch_mode, false)
                });
                (w, h, 0.0, 0.0, cam, built_legend, false)
            }
        };

    let grid = if opts.show_grid {
        let step = 28.0 * camera.zoom;
        if step > 8.0 || grid_in_world {
            let eff_step = if grid_in_world { 28.0 } else { step };
            let ox = if grid_in_world {
                0.0
            } else {
                (((width * 0.5 - camera.x * camera.zoom) % eff_step) + eff_step) % eff_step
            };
            let oy = if grid_in_world {
                0.0
            } else {
                (((height * 0.5 - camera.y * camera.zoom) % eff_step) + eff_step) % eff_step
            };
            Some(SceneGrid {
                grid_type: theme.grid_type,
                color: col(theme.grid_color),
                step: eff_step,
                offset_x: ox,
                offset_y: oy,
                in_world_space: grid_in_world,
            })
        } else {
            None
        }
    } else {
        None
    };

    // Optional --focus <class-or-group> filter state (case-insensitive).
    let focus_needle = opts
        .focus
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty());
    let mut focused_groups = std::collections::HashSet::<usize>::new();
    let mut focused_group_leaves = std::collections::HashSet::<usize>::new();
    let mut focused_edges = std::collections::HashSet::<usize>::new();
    let mut focused_nodes = std::collections::HashSet::<usize>::new();
    if let Some(ref needle) = focus_needle {
        for (gi, gm) in graph.groups.iter().enumerate() {
            let group_hit = class_matches_token(&gm.class, needle)
                || gm.id.to_ascii_lowercase().contains(needle.as_str())
                || gm.label.to_ascii_lowercase().contains(needle.as_str());
            if group_hit {
                focused_groups.insert(gi);
                for &dg in &gm.all_groups {
                    focused_groups.insert(dg);
                }
                for &li in &gm.all_leaves {
                    focused_group_leaves.insert(li);
                    focused_nodes.insert(li);
                }
            }
        }
        for (ni, nm) in graph.leaves.iter().enumerate() {
            if class_matches_token(&nm.class, needle) {
                focused_nodes.insert(ni);
            }
        }
        for (ei, em) in graph.edges.iter().enumerate() {
            let edge_hit = class_matches_token(&em.class, needle)
                || focused_group_leaves.contains(&em.from)
                || focused_group_leaves.contains(&em.to);
            if edge_hit {
                focused_edges.insert(ei);
                focused_nodes.insert(em.from);
                focused_nodes.insert(em.to);
            }
        }
    }

    // 1. Groups (sorted outer-to-inner by depth)
    let has_nested_groups = graph.groups.iter().any(|g| !g.child_groups.is_empty());
    let macro_group_scale = if has_nested_groups && bounds.width() > 2000.0 {
        ((bounds.width() - 2000.0) / 1400.0).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let mut group_order: Vec<usize> = (0..graph.groups.len()).collect();
    group_order.sort_by_key(|&i| graph.groups[i].depth);
    let mut groups = Vec::with_capacity(group_order.len());
    for gi in group_order {
        let Some(gb) = layout.group_boxes.get(gi).copied() else {
            continue;
        };
        if gb.width() <= 0.0 || gb.height() <= 0.0 {
            continue;
        }
        let gm = &graph.groups[gi];
        let is_deployment = gm.shape == NodeShape::Deployment;
        let radius = if is_deployment { 4.0 } else { theme.group_radius };
        let opacity = if focus_needle.is_some() {
            if focused_groups.contains(&gi) {
                1.0
            } else {
                FOCUS_DIM_OPACITY
            }
        } else if is_muted_class(&gm.class) {
            0.65
        } else {
            1.0
        };
        let is_hovered = opts.hover_group == Some(gi);
        let resolved_sem = semantic_color(
            &gm.class,
            "",
            theme,
            Some(class_colors),
            if gm.stroke.is_empty() {
                None
            } else {
                Some(gm.stroke.as_str())
            },
        );
        let has_sem = !resolved_sem.is_empty();
        let stroke = if is_hovered {
            col(theme.accent_color)
        } else if has_sem {
            col(&resolved_sem)
        } else {
            col(theme.group_stroke)
        };
        let stroke_width = if is_hovered {
            1.85
        } else if macro_group_scale > 0.05 && gm.depth == 0 {
            1.75
        } else if has_sem {
            1.5
        } else if macro_group_scale > 0.05 && gm.depth > 0 {
            1.1
        } else {
            1.2
        };
        let dash = if gm.dashed {
            vec![5.0, 4.0]
        } else if is_deployment {
            Vec::new()
        } else {
            theme.group_dash.to_vec()
        };
        let fill = if gm.depth > 0 {
            col(theme.group_fill_nested)
        } else {
            col(theme.group_fill)
        };
        let (bevel_depth, bevel_fill) = if is_deployment {
            let bf = if theme.dark {
                Rgba::new(148, 163, 184, 36)
            } else {
                Rgba::new(15, 23, 42, 15)
            };
            (7.0, Some(bf))
        } else {
            (0.0, None)
        };

        let (hachure_cmds, hachure_color, hachure_width, sketch_passes) = if opts.sketch_mode {
            let hc = if theme.dark {
                Rgba::new(148, 163, 184, 56)
            } else {
                Rgba::new(100, 116, 139, 41)
            };
            let hach = sketch_hachure_segments(
                gb.min_x,
                gb.min_y,
                gb.width(),
                gb.height(),
                &format!("grp-hach:{}", gm.id),
                13.0,
                42.0,
            );
            let passes = sketch_rounded_rect_passes(
                gb.min_x,
                gb.min_y,
                gb.width(),
                gb.height(),
                radius,
                &format!("grp:{}", gm.id),
                1.65,
            );
            (hach, Some(hc), 0.75, Some(passes))
        } else {
            (Vec::new(), None, 0.0, None)
        };

        let raw_title = if !gm.stereotype.is_empty() {
            format!("«{}» {}", gm.stereotype, gm.label)
        } else {
            gm.label.clone()
        };
        let title_upper = raw_title.to_uppercase();
        let (title_size, title_weight) = if macro_group_scale > 0.05 {
            if gm.depth == 0 {
                (11.0 + macro_group_scale * 5.0, 700u16)
            } else {
                (11.0 + macro_group_scale * 1.5, 600u16)
            }
        } else {
            (if opts.sketch_mode { 11.5 } else { 11.0 }, 600u16)
        };
        let title_style = if opts.sketch_mode {
            FontStyle::sketch(title_weight, title_size)
        } else {
            FontStyle::ui(title_weight, title_size)
        };
        let title_color = if has_sem {
            col(&resolved_sem)
        } else {
            col(theme.group_title)
        };
        let on_border = theme.group_header_bg != "transparent" && !is_deployment;
        let max_title_w = (gb.width() - 28.0).max(24.0);
        let inside_y = if macro_group_scale > 0.05 && gm.depth == 0 {
            gb.min_y + 22.0
        } else {
            gb.min_y + 19.0
        };
        let title_run = make_text_run(
            fonts,
            &title_upper,
            gb.min_x + 18.0,
            if on_border { gb.min_y } else { inside_y },
            max_title_w,
            title_style,
            title_color,
            TextAlign::Left,
            TextBaseline::Middle,
        );
        let (title_bg_rect, title_bg_color) = if on_border {
            let tw = title_run.measured_w + 14.0;
            let bg_half_h = if macro_group_scale > 0.05 && gm.depth == 0 {
                12.5
            } else {
                9.0
            };
            (
                Some(Rect::new(
                    gb.min_x + 12.0,
                    gb.min_y - bg_half_h,
                    gb.min_x + 12.0 + tw,
                    gb.min_y + bg_half_h,
                )),
                Some(col(theme.group_header_bg)),
            )
        } else {
            (None, None)
        };

        groups.push(SceneGroup {
            idx: gi,
            id: gm.id.clone(),
            cls: gm.class.clone(),
            depth: gm.depth,
            rect: gb,
            radius,
            is_deployment,
            bevel_depth,
            bevel_fill,
            fill,
            stroke,
            stroke_width,
            dash,
            opacity,
            hachure_cmds,
            hachure_color,
            hachure_width,
            sketch_passes,
            title_bg_rect,
            title_bg_color,
            title_run,
        });
    }

    // 2. Edges
    let mut edges = Vec::with_capacity(graph.edges.len());
    let mut edge_priorities = Vec::with_capacity(graph.edges.len());
    for (ei, r) in routed.iter().enumerate() {
        if r.control_pts.len() < 2 || ei >= graph.edges.len() {
            continue;
        }
        let em = &graph.edges[ei];
        let resolved_sem = semantic_color(
            &em.class,
            "",
            theme,
            Some(class_colors),
            if em.stroke.is_empty() {
                None
            } else {
                Some(em.stroke.as_str())
            },
        );
        let has_sem = !resolved_sem.is_empty();
        let stroke = if has_sem {
            col(&resolved_sem)
        } else {
            col(theme.edge_color)
        };
        let tier = edge_visual_tier(&em.class, em.dashed);
        let stroke_width = match tier {
            2 => (theme.edge_width * 1.28).max(2.0),
            0 => (theme.edge_width * 0.85).max(1.15),
            _ => theme.edge_width,
        };
        let is_focused = focus_needle.is_none() || focused_edges.contains(&ei);
        let opacity = if focus_needle.is_some() {
            if is_focused { 1.0 } else { FOCUS_DIM_OPACITY }
        } else {
            match tier {
                2 => 1.0,
                0 => {
                    if is_muted_class(&em.class) {
                        0.65
                    } else {
                        0.68
                    }
                }
                _ => 0.95,
            }
        };
        let (start_m, end_m) =
            resolve_edge_markers(em.start_marker, em.end_marker, em.undirected, em.bidirectional);
        let dash = if em.dashed {
            vec![7.0, 5.0]
        } else {
            Vec::new()
        };
        let dash_offset = if em.dashed && opts.animate_edges {
            -(opts.elapsed_sec * 22.0)
        } else {
            0.0
        };
        let path_cmds = if r.is_ortho {
            ortho_path_cmds(&r.control_pts, 10.0)
        } else {
            cubic_path_cmds(&r.control_pts)
        };
        let sketch_passes = if opts.sketch_mode {
            Some(sketch_edge_passes(
                r.is_ortho,
                &r.control_pts,
                &format!("edge:{ei}:{}:{}", em.from, em.to),
                1.55,
            ))
        } else {
            None
        };
        let animate_overlay = opts.animate_edges
            && is_focused
            && !em.dashed
            && !em.undirected
            && end_m == EdgeMarker::Arrow;
        let overlay_alpha = opacity * if theme.dark { 0.52 } else { 0.65 };

        let end_pt = r.control_pts[r.control_pts.len() - 1];
        let start_pt = r.control_pts[0];
        let jump_prio = (if focus_needle.is_some() && is_focused {
            10
        } else {
            0
        }) + tier as i32;
        edge_priorities.push(jump_prio);
        edges.push(SceneEdge {
            idx: ei,
            from: em.from,
            to: em.to,
            cls: em.class.clone(),
            is_ortho: r.is_ortho,
            pts: r.control_pts.clone(),
            path_cmds,
            sketch_passes,
            jumps: Vec::new(),
            stroke,
            stroke_width,
            dash,
            dash_offset,
            opacity,
            animate_overlay,
            overlay_dash_offset: -(opts.elapsed_sec * 24.0),
            overlay_color: Rgba::rgb(255, 255, 255),
            overlay_width: (theme.edge_width - 0.2).max(1.2),
            overlay_alpha,
            start_marker: SceneMarker {
                kind: start_m,
                x: start_pt.0,
                y: start_pt.1,
                angle_rad: r.start_angle,
                size: 8.2,
                color: stroke,
                fill_bg: background,
                sketch_seed: (ei as u32) * 13 + 3,
            },
            end_marker: SceneMarker {
                kind: end_m,
                x: end_pt.0,
                y: end_pt.1,
                angle_rad: r.end_angle,
                size: 8.2,
                color: stroke,
                fill_bg: background,
                sketch_seed: (ei as u32) * 13 + 7,
            },
        });
    }
    compute_ortho_edge_jumps(&mut edges, &edge_priorities);

    // 3. Nodes
    let (anchor_fill, anchor_stroke, anchor_text, anchor_sub) =
        resolve_anchor_colors(theme, class_colors);
    let node_shadow = col(theme.node_shadow);
    let accent = col(theme.accent_color);
    let mut nodes = Vec::with_capacity(graph.leaves.len());

    for (ni, nm) in graph.leaves.iter().enumerate() {
        if ni >= layout.x.len() {
            continue;
        }
        let cx = layout.x[ni];
        let cy = layout.y[ni];
        let w = layout.w[ni];
        let h = layout.h[ni];
        let x = cx - w * 0.5;
        let y = cy - h * 0.5;
        let rect = Rect::new(x, y, x + w, y + h);
        let pinned = layout.pinned.get(ni).copied().unwrap_or(false);
        let hovered = opts.hover_node == Some(ni);
        let is_anchor = is_anchor_class(&nm.class);
        let opacity = if focus_needle.is_some() {
            if focused_nodes.contains(&ni) {
                1.0
            } else {
                FOCUS_DIM_OPACITY
            }
        } else if is_muted_class(&nm.class) {
            0.65
        } else {
            1.0
        };
        let resolved_sem = semantic_color(
            &nm.class,
            "",
            theme,
            Some(class_colors),
            if nm.stroke.is_empty() {
                None
            } else {
                Some(nm.stroke.as_str())
            },
        );
        let has_sem = !resolved_sem.is_empty();
        let is_class_card =
            nm.shape == NodeShape::Class || !nm.fields.is_empty() || !nm.methods.is_empty();
        let pinned_dot = if pinned {
            Some((x + w - 9.0, y + 9.0, 3.2, accent))
        } else {
            None
        };

        if is_class_card {
            let radius = 8.0;
            let stroke = if hovered {
                accent
            } else if has_sem {
                col(&resolved_sem)
            } else if is_anchor {
                anchor_stroke
            } else {
                col(theme.node_stroke)
            };
            let stroke_width = if hovered {
                2.0
            } else if has_sem {
                1.55
            } else {
                theme.node_stroke_width
            };
            let fill = if is_anchor {
                anchor_fill
            } else {
                col(theme.node_fill)
            };
            let has_stereo = !nm.stereotype.trim().is_empty();
            let header_h = if has_stereo { 44.0 } else { 32.0 };
            let header_tint = if is_anchor {
                Rgba::new(255, 255, 255, 15)
            } else if theme.dark {
                Rgba::new(148, 163, 184, 20)
            } else {
                Rgba::new(15, 23, 42, 9)
            };
            let divider_col = if theme.dark {
                Rgba::new(148, 163, 184, 64)
            } else {
                Rgba::new(15, 23, 42, 36)
            };
            let (hachure_cmds, hachure_color, hachure_width, sketch_passes) = if opts.sketch_mode {
                (
                    sketch_hachure_segments(x, y, w, h, &format!("node-hach:{}", nm.id), 11.0, 42.0),
                    Some(Rgba::new(100, 116, 139, 20)),
                    0.65,
                    Some(sketch_rounded_rect_passes(
                        x,
                        y,
                        w,
                        h,
                        radius,
                        &format!("node:{}", nm.id),
                        1.6,
                    )),
                )
            } else {
                (Vec::new(), None, 0.0, None)
            };

            let max_text_w = (w - 20.0).max(24.0);
            let text_col = if is_anchor {
                anchor_text
            } else {
                col(theme.node_text)
            };
            let sub_col = if is_anchor {
                anchor_sub
            } else {
                col(theme.node_sub)
            };
            let title_style = if opts.sketch_mode {
                FontStyle::sketch(700, 12.5)
            } else {
                FontStyle::ui(700, 12.5)
            };
            let stereo_style = if opts.sketch_mode {
                FontStyle::sketch(500, 10.0)
            } else {
                FontStyle::mono(500, 10.0)
            };
            let member_style = if opts.sketch_mode {
                FontStyle::sketch(500, 10.5)
            } else {
                FontStyle::mono(500, 10.5)
            };

            let mut text_runs = Vec::new();
            if has_stereo {
                text_runs.push(make_text_run(
                    fonts,
                    &format!("«{}»", nm.stereotype),
                    cx,
                    y + 13.0,
                    max_text_w,
                    stereo_style,
                    if has_sem { col(&resolved_sem) } else { sub_col },
                    TextAlign::Center,
                    TextBaseline::Middle,
                ));
                text_runs.push(make_text_run(
                    fonts,
                    &nm.label,
                    cx,
                    y + 30.0,
                    max_text_w,
                    title_style,
                    text_col,
                    TextAlign::Center,
                    TextBaseline::Middle,
                ));
            } else {
                text_runs.push(make_text_run(
                    fonts,
                    &nm.label,
                    cx,
                    y + header_h * 0.5,
                    max_text_w,
                    title_style,
                    text_col,
                    TextAlign::Center,
                    TextBaseline::Middle,
                ));
            }

            let mut dividers = Vec::new();
            let mut cursor_y = y + header_h;
            for items in [&nm.fields, &nm.methods] {
                if items.is_empty() {
                    continue;
                }
                dividers.push((x + 1.0, x + w - 1.0, cursor_y, divider_col));
                let mut ly = cursor_y + 13.0;
                for item in items {
                    text_runs.push(make_text_run(
                        fonts,
                        item,
                        x + 10.0,
                        ly,
                        max_text_w,
                        member_style,
                        text_col,
                        TextAlign::Left,
                        TextBaseline::Middle,
                    ));
                    ly += 16.0;
                }
                cursor_y += items.len() as f32 * 16.0 + 12.0;
            }

            nodes.push(SceneNode {
                idx: ni,
                id: nm.id.clone(),
                cls: nm.class.clone(),
                is_anchor,
                is_class_card: true,
                card_style: opts.card_style,
                rect,
                radius,
                is_deployment: false,
                bevel_depth: 0.0,
                bevel_fill: None,
                fill,
                stroke,
                stroke_width,
                shadow: if opts.sketch_mode {
                    Rgba::new(0, 0, 0, 0)
                } else {
                    node_shadow
                },
                opacity,
                header_rect: Some(Rect::new(x, y, x + w, y + header_h)),
                header_tint: Some(header_tint),
                stripe_rect: None,
                stripe_color: None,
                dividers,
                hachure_cmds,
                hachure_color,
                hachure_width,
                sketch_passes,
                icon: None,
                text_runs,
                pinned_dot,
            });
            continue;
        }

        let eff_icon = resolve_node_icon_key(&nm.icon, nm.shape.as_str(), &nm.stereotype);
        let prov = get_provider_style(&eff_icon);
        let official = is_official_icon(&eff_icon);
        let glyph_col = if is_anchor {
            if theme.dark {
                col(prov.fg)
            } else {
                anchor_text
            }
        } else if has_sem {
            col(&resolved_sem)
        } else {
            col(prov.fg)
        };
        let stroke = if hovered {
            accent
        } else if has_sem {
            col(&resolved_sem)
        } else if is_anchor {
            anchor_stroke
        } else {
            col(theme.node_stroke)
        };

        if opts.card_style == NodeCardStyle::Icon {
            let box_sz = 46.0;
            let bx = cx - box_sz * 0.5;
            let by = y + 2.0;
            let card_rect = Rect::new(bx, by, bx + box_sz, by + box_sz);
            let radius = 12.0;
            let fill = if official && is_anchor {
                Rgba::rgb(255, 255, 255)
            } else if is_anchor {
                anchor_fill
            } else {
                col(theme.node_fill)
            };
            let stroke_width = if hovered {
                2.0
            } else if has_sem {
                1.6
            } else {
                theme.node_stroke_width
            };
            let (hachure_cmds, hachure_color, hachure_width, sketch_passes) = if opts.sketch_mode {
                let (hach, hc, hw) = if is_anchor && !official {
                    let mut h1 = sketch_hachure_segments(
                        bx,
                        by,
                        box_sz,
                        box_sz,
                        &format!("anchor-h1:{}", nm.id),
                        9.0,
                        42.0,
                    );
                    let h2 = sketch_hachure_segments(
                        bx,
                        by,
                        box_sz,
                        box_sz,
                        &format!("anchor-h2:{}", nm.id),
                        9.0,
                        -42.0,
                    );
                    h1.extend(h2);
                    let c = if theme.dark {
                        Rgba::new(15, 23, 42, 36)
                    } else {
                        Rgba::new(255, 255, 255, 36)
                    };
                    (h1, Some(c), 0.7)
                } else if !is_anchor {
                    (
                        sketch_hachure_segments(
                            bx,
                            by,
                            box_sz,
                            box_sz,
                            &format!("node-hach:{}", nm.id),
                            11.0,
                            42.0,
                        ),
                        Some(Rgba::new(100, 116, 139, 20)),
                        0.65,
                    )
                } else {
                    (Vec::new(), None, 0.0)
                };
                (
                    hach,
                    hc,
                    hw,
                    Some(sketch_rounded_rect_passes(
                        bx,
                        by,
                        box_sz,
                        box_sz,
                        radius,
                        &format!("node:{}", nm.id),
                        1.55,
                    )),
                )
            } else {
                (Vec::new(), None, 0.0, None)
            };

            let (well_rect, well_fill) = if official && theme.dark && !is_anchor {
                (
                    Some(Rect::new(bx + 5.0, by + 5.0, bx + box_sz - 5.0, by + box_sz - 5.0)),
                    Some(col("#F8FAFC")),
                )
            } else {
                (None, None)
            };
            let pad = if official { 7.0 } else { 10.0 };
            let icon = Some(SceneIcon {
                key: eff_icon,
                official,
                well_rect,
                well_radius: 8.0,
                well_fill,
                well_stroke: None,
                well_stroke_width: 0.0,
                icon_rect: Rect::new(
                    bx + pad,
                    by + pad,
                    bx + box_sz - pad,
                    by + box_sz - pad,
                ),
                glyph_color: glyph_col,
            });

            let title_style = if opts.sketch_mode {
                FontStyle::sketch(600, 12.0)
            } else {
                FontStyle::ui(600, 12.0)
            };
            let tag_style = if opts.sketch_mode {
                FontStyle::sketch(500, 9.5)
            } else {
                FontStyle::mono(500, 9.5)
            };
            let max_text_w = (w - 12.0).max(40.0);
            let lines: Vec<&str> = nm.label.split('\n').collect();
            let mut text_runs = Vec::with_capacity(lines.len() + 1);
            for (k, line) in lines.iter().enumerate() {
                text_runs.push(make_text_run(
                    fonts,
                    line,
                    cx,
                    by + box_sz + 6.0 + k as f32 * 15.0,
                    max_text_w,
                    title_style,
                    col(theme.node_text),
                    TextAlign::Center,
                    TextBaseline::Top,
                ));
            }
            let tag_text = if !nm.stereotype.is_empty() {
                format!("«{}»", nm.stereotype)
            } else if opts.minimal_cards {
                String::new()
            } else {
                prov.tag.to_string()
            };
            if !tag_text.is_empty() {
                text_runs.push(make_text_run(
                    fonts,
                    &tag_text,
                    cx,
                    by + box_sz + 6.0 + lines.len() as f32 * 15.0 + 1.0,
                    max_text_w,
                    tag_style,
                    if has_sem {
                        col(&resolved_sem)
                    } else {
                        col(prov.fg)
                    },
                    TextAlign::Center,
                    TextBaseline::Top,
                ));
            }

            nodes.push(SceneNode {
                idx: ni,
                id: nm.id.clone(),
                cls: nm.class.clone(),
                is_anchor,
                is_class_card: false,
                card_style: NodeCardStyle::Icon,
                rect: card_rect,
                radius,
                is_deployment: false,
                bevel_depth: 0.0,
                bevel_fill: None,
                fill,
                stroke,
                stroke_width,
                shadow: if opts.sketch_mode {
                    Rgba::new(0, 0, 0, 0)
                } else {
                    node_shadow
                },
                opacity,
                header_rect: None,
                header_tint: None,
                stripe_rect: None,
                stripe_color: None,
                dividers: Vec::new(),
                hachure_cmds,
                hachure_color,
                hachure_width,
                sketch_passes,
                icon,
                text_runs,
                pinned_dot,
            });
            continue;
        }

        // Bento (0) or Stripe (1) card
        let is_deployment = nm.shape == NodeShape::Deployment;
        let radius = if is_deployment {
            4.0
        } else if opts.card_style == NodeCardStyle::Stripe {
            6.0
        } else {
            12.0
        };
        let (bevel_depth, bevel_fill) = if is_deployment {
            let bf = if theme.dark {
                Rgba::new(148, 163, 184, 41)
            } else {
                Rgba::new(15, 23, 42, 20)
            };
            (6.0, Some(bf))
        } else {
            (0.0, None)
        };
        let stroke_width = if hovered {
            2.0
        } else if has_sem {
            1.55
        } else {
            theme.node_stroke_width
        };
        let fill = if is_anchor {
            anchor_fill
        } else {
            col(theme.node_fill)
        };

        let (hachure_cmds, hachure_color, hachure_width, sketch_passes) = if opts.sketch_mode {
            let (hach, hc, hw) = if is_anchor {
                let mut h1 = sketch_hachure_segments(
                    x,
                    y,
                    w,
                    h,
                    &format!("anchor-h1:{}", nm.id),
                    9.0,
                    42.0,
                );
                let h2 = sketch_hachure_segments(
                    x,
                    y,
                    w,
                    h,
                    &format!("anchor-h2:{}", nm.id),
                    9.0,
                    -42.0,
                );
                h1.extend(h2);
                let c = if theme.dark {
                    Rgba::new(15, 23, 42, 36)
                } else {
                    Rgba::new(255, 255, 255, 36)
                };
                (h1, Some(c), 0.7)
            } else {
                (
                    sketch_hachure_segments(x, y, w, h, &format!("node-hach:{}", nm.id), 11.0, 42.0),
                    Some(Rgba::new(100, 116, 139, 20)),
                    0.65,
                )
            };
            (
                hach,
                hc,
                hw,
                Some(sketch_rounded_rect_passes(
                    x,
                    y,
                    w,
                    h,
                    radius,
                    &format!("node:{}", nm.id),
                    1.65,
                )),
            )
        } else {
            (Vec::new(), None, 0.0, None)
        };

        let (stripe_rect, stripe_color) = if opts.card_style == NodeCardStyle::Stripe {
            (
                Some(Rect::new(x, y, x + 4.0, y + h)),
                Some(if has_sem {
                    col(&resolved_sem)
                } else {
                    col(prov.fg)
                }),
            )
        } else {
            (None, None)
        };

        let well = if opts.card_style == NodeCardStyle::Stripe {
            28.0
        } else {
            34.0
        };
        let wx = x + if opts.card_style == NodeCardStyle::Stripe {
            11.0
        } else {
            10.0
        };
        let wy = y + (h - well) * 0.5;
        let (well_rect, well_radius, well_fill, well_stroke, well_stroke_width) = if official {
            let wf = if is_anchor || theme.dark {
                Rgba::rgb(255, 255, 255)
            } else {
                col("#F8FAFC")
            };
            let ws = if is_anchor || theme.dark {
                Rgba::new(255, 255, 255, 56)
            } else {
                Rgba::new(15, 23, 42, 20)
            };
            (
                Some(Rect::new(wx, wy, wx + well, wy + well)),
                if opts.card_style == NodeCardStyle::Stripe {
                    6.0
                } else {
                    8.0
                },
                Some(wf),
                Some(ws),
                0.8,
            )
        } else if opts.card_style == NodeCardStyle::Bento {
            let wf = if is_anchor {
                Rgba::new(255, 255, 255, 36)
            } else {
                col(prov.bg)
            };
            (
                Some(Rect::new(wx, wy, wx + well, wy + well)),
                8.0,
                Some(wf),
                None,
                0.0,
            )
        } else {
            (None, 0.0, None, None, 0.0)
        };

        let pad = if official {
            if opts.card_style == NodeCardStyle::Stripe {
                2.5
            } else {
                4.0
            }
        } else if opts.card_style == NodeCardStyle::Stripe {
            3.0
        } else {
            6.0
        };
        let icon = Some(SceneIcon {
            key: eff_icon,
            official,
            well_rect,
            well_radius,
            well_fill,
            well_stroke,
            well_stroke_width,
            icon_rect: Rect::new(wx + pad, wy + pad, wx + well - pad, wy + well - pad),
            glyph_color: glyph_col,
        });

        let tx = wx + well + 10.0;
        let max_text_w = (x + w - tx - 10.0).max(24.0);
        let sub_label =
            effective_sub_label(&nm.icon, nm.shape.as_str(), &nm.stereotype, opts.minimal_cards);
        let title_style = if opts.sketch_mode {
            FontStyle::sketch(600, 12.5)
        } else {
            FontStyle::ui(600, 12.5)
        };
        let sub_style = if opts.sketch_mode {
            FontStyle::sketch(500, 10.0)
        } else {
            FontStyle::mono(500, 10.0)
        };
        let title_col = if is_anchor {
            anchor_text
        } else {
            col(theme.node_text)
        };
        let sub_col = if is_anchor {
            anchor_sub
        } else {
            col(theme.node_sub)
        };
        let lines: Vec<&str> = nm.label.split('\n').collect();
        let mut text_runs = Vec::with_capacity(lines.len() + 1);
        if lines.len() == 1 {
            if !sub_label.is_empty() {
                text_runs.push(make_text_run(
                    fonts,
                    lines[0],
                    tx,
                    cy - 6.5,
                    max_text_w,
                    title_style,
                    title_col,
                    TextAlign::Left,
                    TextBaseline::Middle,
                ));
                text_runs.push(make_text_run(
                    fonts,
                    &sub_label,
                    tx,
                    cy + 10.5,
                    max_text_w,
                    sub_style,
                    sub_col,
                    TextAlign::Left,
                    TextBaseline::Middle,
                ));
            } else {
                text_runs.push(make_text_run(
                    fonts,
                    lines[0],
                    tx,
                    cy + 0.5,
                    max_text_w,
                    title_style,
                    title_col,
                    TextAlign::Left,
                    TextBaseline::Middle,
                ));
            }
        } else {
            let line_h = 15.0;
            let sub_extra = if !sub_label.is_empty() { 14.0 } else { 0.0 };
            let top_y = cy - ((lines.len() as f32 * line_h + sub_extra) * 0.5) + 7.5;
            for (k, line) in lines.iter().enumerate() {
                text_runs.push(make_text_run(
                    fonts,
                    line,
                    tx,
                    top_y + k as f32 * line_h,
                    max_text_w,
                    title_style,
                    title_col,
                    TextAlign::Left,
                    TextBaseline::Middle,
                ));
            }
            if !sub_label.is_empty() {
                text_runs.push(make_text_run(
                    fonts,
                    &sub_label,
                    tx,
                    top_y + lines.len() as f32 * line_h + 2.0,
                    max_text_w,
                    sub_style,
                    sub_col,
                    TextAlign::Left,
                    TextBaseline::Middle,
                ));
            }
        }

        nodes.push(SceneNode {
            idx: ni,
            id: nm.id.clone(),
            cls: nm.class.clone(),
            is_anchor,
            is_class_card: false,
            card_style: opts.card_style,
            rect,
            radius,
            is_deployment,
            bevel_depth,
            bevel_fill,
            fill,
            stroke,
            stroke_width,
            shadow: if opts.sketch_mode {
                Rgba::new(0, 0, 0, 0)
            } else {
                node_shadow
            },
            opacity,
            header_rect: None,
            header_tint: None,
            stripe_rect,
            stripe_color,
            dividers: Vec::new(),
            hachure_cmds,
            hachure_color,
            hachure_width,
            sketch_passes,
            icon,
            text_runs,
            pinned_dot,
        });
    }

    // 4. Edge labels
    let mut scene_labels = Vec::new();
    if opts.show_labels {
        let label_style = if opts.sketch_mode {
            FontStyle::sketch(600, 10.5)
        } else {
            FontStyle::mono(500, 10.5)
        };

        // Optional repeated sibling fan-in consolidation (>= 3 identical labels on same target).
        let mut suppressed_labels = std::collections::HashSet::<usize>::new();
        let mut consolidated_text = HashMap::<usize, String>::new();
        if opts.collapse_labels {
            let mut groups_by_target: HashMap<(usize, String, bool), Vec<usize>> = HashMap::new();
            for (li, lp) in labels.iter().enumerate() {
                let Some(em) = graph.edges.get(lp.edge_idx) else {
                    continue;
                };
                let trimmed = em.label.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let is_ortho = routed.get(lp.edge_idx).is_some_and(|r| r.is_ortho);
                if !is_ortho {
                    continue;
                }
                let is_foc = focus_needle.is_none() || focused_edges.contains(&lp.edge_idx);
                groups_by_target
                    .entry((em.to, trimmed.to_string(), is_foc))
                    .or_default()
                    .push(li);
            }
            for ((_, text, _), idxs) in groups_by_target {
                if idxs.len() < 3 {
                    continue;
                }
                let count = idxs.len();
                let mut sum_x = 0.0f32;
                let mut sum_y = 0.0f32;
                for &li in &idxs {
                    sum_x += labels[li].x;
                    sum_y += labels[li].y;
                }
                let mx = sum_x / count as f32;
                let my = sum_y / count as f32;
                let keep = *idxs
                    .iter()
                    .min_by(|&&a, &&b| {
                        let da = (labels[a].x - mx).hypot(labels[a].y - my);
                        let db = (labels[b].x - mx).hypot(labels[b].y - my);
                        da.total_cmp(&db).then_with(|| a.cmp(&b))
                    })
                    .unwrap();
                for &li in &idxs {
                    if li != keep {
                        suppressed_labels.insert(li);
                    }
                }
                let badge = format!("{text} (×{count})");
                consolidated_text.insert(keep, badge);
            }
        }

        for (li, lp) in labels.iter().enumerate() {
            if suppressed_labels.contains(&li) {
                continue;
            }
            let Some(em) = graph.edges.get(lp.edge_idx) else {
                continue;
            };
            if em.label.is_empty() {
                continue;
            }
            let display_label = consolidated_text
                .get(&li)
                .map(|s| s.as_str())
                .unwrap_or(em.label.as_str());
            let resolved_sem = semantic_color(
                &em.class,
                "",
                theme,
                Some(class_colors),
                if em.stroke.is_empty() {
                    None
                } else {
                    Some(em.stroke.as_str())
                },
            );
            let has_sem = !resolved_sem.is_empty();
            let text_col = if has_sem {
                col(&resolved_sem)
            } else {
                col(theme.label_text)
            };
            let border_col = if has_sem {
                text_col
            } else {
                col(theme.label_border)
            };
            let opacity = if focus_needle.is_some() {
                if focused_edges.contains(&lp.edge_idx) {
                    1.0
                } else {
                    FOCUS_DIM_OPACITY
                }
            } else if is_muted_class(&em.class) {
                0.65
            } else {
                1.0
            };
            let leader_line = if (lp.x - lp.anchor_x).hypot(lp.y - lp.anchor_y) > 22.0 {
                Some(((lp.anchor_x, lp.anchor_y), (lp.x, lp.y)))
            } else {
                None
            };
            let lines: Vec<&str> = display_label.split('\n').collect();
            let eff_w = if consolidated_text.contains_key(&li) {
                let mut mw = 0.0f32;
                for line in &lines {
                    mw = mw.max(fonts.measure_text(line, label_style));
                }
                lp.w.max((mw + 16.0).ceil())
            } else {
                lp.w
            };
            let rect = Rect::from_center(lp.x, lp.y, eff_w, lp.h);
            let (hachure_cmds, hachure_color, sketch_passes) = if opts.sketch_mode {
                let hc = with_alpha(border_col, 0.14);
                (
                    sketch_hachure_segments(
                        rect.min_x,
                        rect.min_y,
                        rect.width(),
                        rect.height(),
                        &format!("lbl-hach:{}", lp.edge_idx),
                        7.0,
                        42.0,
                    ),
                    Some(hc),
                    Some(sketch_rounded_rect_passes(
                        rect.min_x,
                        rect.min_y,
                        rect.width(),
                        rect.height(),
                        6.0,
                        &format!("lbl:{}", lp.edge_idx),
                        1.15,
                    )),
                )
            } else {
                (Vec::new(), None, None)
            };

            let line_h = 14.0;
            let start_y = lp.y - ((lines.len() as f32 - 1.0) * line_h) * 0.5;
            let max_w = (eff_w - 8.0).max(16.0);
            let mut text_runs = Vec::with_capacity(lines.len());
            for (k, line) in lines.iter().enumerate() {
                text_runs.push(make_raw_text_run(
                    fonts,
                    line,
                    lp.x,
                    start_y + k as f32 * line_h + 0.5,
                    max_w,
                    label_style,
                    text_col,
                    TextAlign::Center,
                    TextBaseline::Middle,
                ));
            }

            scene_labels.push(SceneLabel {
                edge_idx: lp.edge_idx,
                cls: em.class.clone(),
                rect,
                anchor: (lp.anchor_x, lp.anchor_y),
                leader_line,
                fill: col(theme.label_bg),
                stroke: border_col,
                opacity,
                hachure_cmds,
                hachure_color,
                sketch_passes,
                text_runs,
            });
        }
    }

    Scene {
        width,
        height,
        bounds,
        export_min_x,
        export_min_y,
        camera,
        theme_id: opts.theme_id,
        dark: theme.dark,
        background,
        grid,
        groups,
        edges,
        nodes,
        labels: scene_labels,
        legend: scene_legend,
        palette,
        sketch_mode: opts.sketch_mode,
        animate_edges: opts.animate_edges,
        elapsed_sec: opts.elapsed_sec,
        card_style: opts.card_style,
    }
}

/// Measure node card dimensions using exact `FontRegistry` text metrics.
pub fn measure_node_sizes(
    graph: &GraphIR,
    fonts: &mut FontRegistry,
    style: NodeCardStyle,
    sketch: bool,
) -> (Vec<f32>, Vec<f32>) {
    measure_node_sizes_with_opts(graph, fonts, style, sketch, false)
}

/// Measure node card dimensions with optional minimal-card subtitle suppression.
pub fn measure_node_sizes_with_opts(
    graph: &GraphIR,
    fonts: &mut FontRegistry,
    style: NodeCardStyle,
    sketch: bool,
    minimal_cards: bool,
) -> (Vec<f32>, Vec<f32>) {
    let mut widths = Vec::with_capacity(graph.leaves.len());
    let mut heights = Vec::with_capacity(graph.leaves.len());

    let title_style = if style == NodeCardStyle::Icon {
        if sketch {
            FontStyle::sketch(600, 12.0)
        } else {
            FontStyle::ui(600, 12.0)
        }
    } else if sketch {
        FontStyle::sketch(600, 12.5)
    } else {
        FontStyle::ui(600, 12.5)
    };
    let sub_style = if sketch {
        FontStyle::sketch(500, 10.0)
    } else {
        FontStyle::mono(500, 10.0)
    };
    let class_header_style = if sketch {
        FontStyle::sketch(700, 12.5)
    } else {
        FontStyle::ui(700, 12.5)
    };
    let class_member_style = if sketch {
        FontStyle::sketch(500, 10.5)
    } else {
        FontStyle::mono(500, 10.5)
    };

    for nm in &graph.leaves {
        if nm.shape == NodeShape::Class || !nm.fields.is_empty() || !nm.methods.is_empty() {
            let mut max_w = fonts.measure_text(&nm.label, class_header_style);
            if !nm.stereotype.is_empty() {
                max_w = max_w.max(
                    fonts.measure_text(&format!("«{}»", nm.stereotype), class_member_style),
                );
            }
            for f in &nm.fields {
                max_w = max_w.max(fonts.measure_text(f, class_member_style));
            }
            for m in &nm.methods {
                max_w = max_w.max(fonts.measure_text(m, class_member_style));
            }
            let header_h = if !nm.stereotype.is_empty() {
                44.0
            } else {
                32.0
            };
            let fields_h = if !nm.fields.is_empty() {
                nm.fields.len() as f32 * 16.0 + 12.0
            } else {
                0.0
            };
            let methods_h = if !nm.methods.is_empty() {
                nm.methods.len() as f32 * 16.0 + 12.0
            } else {
                0.0
            };
            widths.push((max_w + 26.0).ceil().clamp(168.0, 340.0));
            heights.push((header_h + fields_h + methods_h).max(54.0));
            continue;
        }

        let lines: Vec<&str> = nm.label.split('\n').collect();
        let extra_h = lines.len().saturating_sub(1) as f32 * 15.0;
        let mut max_line_w = 0.0f32;
        for line in &lines {
            max_line_w = max_line_w.max(fonts.measure_text(line, title_style));
        }

        if style == NodeCardStyle::Icon {
            widths.push((max_line_w + 24.0).ceil().clamp(112.0, 280.0));
            let has_tag = !minimal_cards || !nm.stereotype.trim().is_empty();
            heights.push((if has_tag { 82.0 } else { 68.0 }) + extra_h);
        } else {
            let sub = effective_sub_label(&nm.icon, nm.shape.as_str(), &nm.stereotype, minimal_cards);
            let sub_w = fonts.measure_text(&sub, sub_style);
            let text_start_pad = if style == NodeCardStyle::Stripe {
                49.0
            } else {
                54.0
            };
            let min_w = if style == NodeCardStyle::Stripe {
                144.0
            } else {
                152.0
            };
            let base_h = if style == NodeCardStyle::Stripe {
                if sub.is_empty() { 44.0 } else { 48.0 }
            } else if sub.is_empty() {
                48.0
            } else {
                54.0
            };
            widths.push((text_start_pad + max_line_w.max(sub_w) + 14.0).ceil().clamp(min_w, 300.0));
            heights.push(base_h + extra_h);
        }
    }

    (widths, heights)
}

/// Measure edge label pill dimensions using exact `FontRegistry` text metrics.
pub fn measure_label_sizes(
    graph: &GraphIR,
    fonts: &mut FontRegistry,
    sketch: bool,
) -> (Vec<f32>, Vec<f32>) {
    let style = if sketch {
        FontStyle::sketch(600, 10.5)
    } else {
        FontStyle::mono(500, 10.5)
    };
    let mut widths = Vec::with_capacity(graph.edges.len());
    let mut heights = Vec::with_capacity(graph.edges.len());

    for em in &graph.edges {
        if em.label.is_empty() {
            widths.push(0.0);
            heights.push(0.0);
            continue;
        }
        let lines: Vec<&str> = em.label.split('\n').collect();
        let mut max_w = 0.0f32;
        for line in &lines {
            max_w = max_w.max(fonts.measure_text(line, style));
        }
        widths.push((max_w + 16.0).ceil());
        heights.push(20.0 + lines.len().saturating_sub(1) as f32 * 14.0);
    }

    (widths, heights)
}

/// Helper: check whether `FontFamilyKind` maps to CSS font stack for SVG export.
pub fn svg_font_family(kind: FontFamilyKind) -> &'static str {
    match kind {
        FontFamilyKind::Ui => "-apple-system,BlinkMacSystemFont,Inter,system-ui,sans-serif",
        FontFamilyKind::Mono => "JetBrains Mono,ui-monospace,SF Mono,Menlo,monospace",
        FontFamilyKind::Sketch => crate::semantics::SKETCH_FONT_FAMILY,
    }
}
