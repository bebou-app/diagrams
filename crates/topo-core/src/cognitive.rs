//! Deterministic quantitative Cognitive Load Index (CLI) analyzer for orthogonal
//! and curved compound architecture diagrams.
//!
//! Computes 8 orthogonal `[0.0, 1.0]` sub-scores grounded in Sweller (1988, 2011),
//! Cowan (2001), Purchase (1997, 2002), Ware et al. (2002), Huang et al. (2008, 2014),
//! Bouma (1970) / Pelli & Tillman (2008), Palmer (1992), and Tufte (1983), combined
//! into `cli_score` in `[0.0, 100.0]` (lower = easier to read).
//!
//! Operates purely on existing geometry (`&GraphIR`, `&LayoutState`, `&[RoutedEdge]`,
//! `&[LabelPlacement]`, `&Rect`) with zero rasterization.

use std::collections::HashMap;

use serde::Serialize;

use crate::ir::{GraphIR, Rect};
use crate::labels::LabelPlacement;
use crate::layout::LayoutState;
use crate::router::RoutedEdge;

/// Cosine of 15 degrees: threshold for treating two segments as parallel.
const PARALLEL_COS: f32 = 0.9659258;
/// Sine of 15 degrees: threshold for treating a segment as parallel to an axis-aligned border.
const PARALLEL_SIN: f32 = 0.25881904;

/// Severe parallel crowding threshold (center-to-center gap in px).
pub const CROWD_SEVERE_PX: f32 = 18.0;
/// Marginal parallel crowding threshold (center-to-center gap in px).
pub const CROWD_MARGINAL_PX: f32 = 26.0;
/// Edge-to-non-endpoint-node clearance threshold (px).
pub const NEAR_NODE_PX: f32 = 16.0;
/// Edge-to-group-border parallel hugging threshold (px).
pub const BORDER_HUG_PX: f32 = 10.0;
/// Interior ortho segment micro-jog length threshold (px).
pub const MICRO_JOG_PX: f32 = 24.0;
/// Shared-endpoint port neighborhood radius excluded from parallel edge crowding (px).
pub const PORT_MASK_PX: f32 = 20.0;

/// Composite Cognitive Load Index weights (sum = 100.0).
pub const CLI_WEIGHTS: [f32; 8] = [
    22.0, // edge_crowding
    20.0, // crossings
    14.0, // clearance
    12.0, // bends
    12.0, // labels
    8.0,  // ports
    7.0,  // density
    5.0,  // sprawl
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum CognitiveLoadBand {
    /// `cli_score < 20.0`
    Airy,
    /// `20.0 <= cli_score < 35.0`
    Clean,
    /// `35.0 <= cli_score < 55.0`
    Moderate,
    /// `cli_score >= 55.0`
    Overloaded,
}

impl CognitiveLoadBand {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Airy => "Airy",
            Self::Clean => "Clean",
            Self::Moderate => "Moderate",
            Self::Overloaded => "Overloaded",
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EdgeBottleneck {
    pub edge_idx: usize,
    pub from_id: String,
    pub to_id: String,
    pub label: String,
    pub crossings: usize,
    pub bends: usize,
    pub u_turn_count: usize,
    pub close_parallel_len_18: f32,
    pub border_hug_len: f32,
    pub near_node_len: f32,
    pub micro_jogs: usize,
    pub penalty: f32,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CognitiveLoadReport {
    pub node_count: usize,
    pub edge_count: usize,
    pub group_count: usize,
    /// Composite Cognitive Load Index in `[0.0, 100.0]` (lower = easier to read).
    pub cli_score: f32,
    pub band: CognitiveLoadBand,

    // 8 orthogonal normalized sub-scores in `[0.0, 1.0]`.
    pub edge_crowding: f32,
    pub crossings: f32,
    pub clearance: f32,
    pub bends: f32,
    pub labels: f32,
    pub ports: f32,
    pub density: f32,
    pub sprawl: f32,

    // Raw physical diagnostics.
    pub min_parallel_gap_px: Option<f32>,
    pub p10_parallel_gap_px: Option<f32>,
    pub close_parallel_frac_18: f32,
    pub close_parallel_frac_26: f32,
    pub close_parallel_pairs: usize,
    pub edge_node_near_frac: f32,
    pub edge_border_hug_frac: f32,
    pub raw_crossings: usize,
    pub collinear_overlaps: usize,
    pub weighted_crossings: f32,
    pub crossing_ratio: f32,
    pub crossings_per_edge: f32,
    pub max_crossings_on_edge: usize,
    pub total_bends: usize,
    pub bends_per_edge: f32,
    pub max_bends_on_edge: usize,
    pub u_turn_count: usize,
    pub superlinear_bend_penalty: f32,
    pub mean_detour_ratio: f32,
    pub micro_jog_count: usize,
    pub min_port_pitch_px: Option<f32>,
    pub max_ports_on_face: usize,
    pub crowded_face_count: usize,
    pub label_count: usize,
    pub mean_owner_ambiguity: f32,
    pub ambiguous_label_count: usize,
    pub long_leader_count: usize,
    pub max_leader_len_px: f32,
    pub border_straddle_count: usize,
    pub min_pill_gap_px: Option<f32>,
    pub occupied_ratio: f32,
    pub whitespace_ratio: f32,
    pub worst_quadrant_skew: f32,
    pub aspect_ratio: f32,
    pub area_expansion: f32,
    pub top_bottleneck_edges: Vec<EdgeBottleneck>,
}

/// Count consecutive pairs of orthogonal 90° turns rotating in the same direction
/// (forming a 180° U-hook/reversal rather than an S/Z step bend).
#[inline]
pub fn count_ortho_u_turns(pts: &[(f32, f32)]) -> usize {
    if pts.len() < 4 {
        return 0;
    }
    // Extract non-degenerate segment direction vectors first so duplicate/micro points don't hide turns.
    let mut dirs: Vec<(f32, f32)> = Vec::with_capacity(pts.len() - 1);
    for w in pts.windows(2) {
        let dx = w[1].0 - w[0].0;
        let dy = w[1].1 - w[0].1;
        if dx.abs() + dy.abs() <= 1e-3 {
            continue;
        }
        let dir = if dx.abs() >= dy.abs() {
            (dx.signum(), 0.0)
        } else {
            (0.0, dy.signum())
        };
        if dirs.last().copied() != Some(dir) {
            dirs.push(dir);
        }
    }
    let mut u_turns = 0usize;
    for w in dirs.windows(3) {
        let c1 = w[0].0 * w[1].1 - w[0].1 * w[1].0;
        let c2 = w[1].0 * w[2].1 - w[1].1 * w[2].0;
        if c1 * c2 > 0.5 {
            u_turns += 1;
        }
    }
    u_turns
}

/// Non-linear excess bend penalty per edge: `max(0, bends - 2)^1.6`.
#[inline]
pub fn superlinear_bend_term(bends: usize) -> f32 {
    let excess = bends.saturating_sub(2) as f32;
    if excess <= 0.0 {
        0.0
    } else {
        excess.powf(1.6)
    }
}

/// Integer-scale relative penalties matching the spec for A* / rip-up-and-reroute loops.
#[inline]
pub fn route_cognitive_penalty(
    length_px: f32,
    crossings: usize,
    bends: usize,
    u_turns: usize,
    close_parallel_len_18: f32,
    marginal_parallel_len_26: f32,
    near_node_len: f32,
    border_hug_len: f32,
    micro_jogs: usize,
    is_compound: bool,
) -> f32 {
    let cross_w = if is_compound { 1250.0 } else { 650.0 };
    length_px
        + crossings as f32 * cross_w
        + bends as f32 * 135.0
        + superlinear_bend_term(bends) * 95.0
        + u_turns as f32 * 220.0
        + close_parallel_len_18 * 8.0
        + marginal_parallel_len_26 * 2.0
        + near_node_len * 3.0
        + border_hug_len * 4.0
        + micro_jogs as f32 * 55.0
}

#[inline]
pub fn cli_band(score: f32) -> CognitiveLoadBand {
    if score < 20.0 {
        CognitiveLoadBand::Airy
    } else if score < 35.0 {
        CognitiveLoadBand::Clean
    } else if score < 55.0 {
        CognitiveLoadBand::Moderate
    } else {
        CognitiveLoadBand::Overloaded
    }
}

#[inline]
fn clamp01(x: f32) -> f32 {
    if x.is_finite() {
        x.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

#[derive(Clone, Copy)]
struct Seg {
    ax: f32,
    ay: f32,
    bx: f32,
    by: f32,
    dx: f32,
    dy: f32,
    tx: f32,
    ty: f32,
    len: f32,
    cum_start: f32,
    min_x: f32,
    min_y: f32,
    max_x: f32,
    max_y: f32,
}

struct EdgeGeom {
    edge_idx: usize,
    from: usize,
    to: usize,
    segs: Vec<Seg>,
    total_len: f32,
    aabb: Rect,
    sp: (f32, f32),
    tp: (f32, f32),
}

fn extract_edge_geom(graph: &GraphIR, r: &RoutedEdge) -> EdgeGeom {
    let pts = if r.is_ortho {
        &r.control_pts
    } else {
        &r.samples
    };
    let mut segs = Vec::with_capacity(pts.len().saturating_sub(1));
    let mut cum = 0.0f32;
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;

    for w in pts.windows(2) {
        let (ax, ay) = w[0];
        let (bx, by) = w[1];
        let dx = bx - ax;
        let dy = by - ay;
        let len = (dx * dx + dy * dy).sqrt();
        if len <= 1e-4 {
            continue;
        }
        let smin_x = ax.min(bx);
        let smin_y = ay.min(by);
        let smax_x = ax.max(bx);
        let smax_y = ay.max(by);
        min_x = min_x.min(smin_x);
        min_y = min_y.min(smin_y);
        max_x = max_x.max(smax_x);
        max_y = max_y.max(smax_y);
        segs.push(Seg {
            ax,
            ay,
            bx,
            by,
            dx,
            dy,
            tx: dx / len,
            ty: dy / len,
            len,
            cum_start: cum,
            min_x: smin_x,
            min_y: smin_y,
            max_x: smax_x,
            max_y: smax_y,
        });
        cum += len;
    }

    let sp = pts.first().copied().unwrap_or((0.0, 0.0));
    let tp = pts.last().copied().unwrap_or(sp);
    let aabb = if min_x.is_finite() {
        Rect::new(min_x, min_y, max_x, max_y)
    } else {
        Rect::new(sp.0, sp.1, tp.0, tp.1)
    };
    let (from, to) = graph
        .edges
        .get(r.edge_idx)
        .map(|e| (e.from, e.to))
        .unwrap_or((0, 0));

    EdgeGeom {
        edge_idx: r.edge_idx,
        from,
        to,
        segs,
        total_len: cum,
        aabb,
        sp,
        tp,
    }
}

#[inline]
fn aabbs_overlap_pad(a: &Rect, b: &Rect, pad: f32) -> bool {
    a.min_x - pad <= b.max_x
        && a.max_x + pad >= b.min_x
        && a.min_y - pad <= b.max_y
        && a.max_y + pad >= b.min_y
}

#[inline]
fn segs_overlap_pad(a: &Seg, b: &Seg, pad: f32) -> bool {
    a.min_x - pad <= b.max_x
        && a.max_x + pad >= b.min_x
        && a.min_y - pad <= b.max_y
        && a.max_y + pad >= b.min_y
}

#[inline]
fn dist_point_to_rect(px: f32, py: f32, r: &Rect) -> f32 {
    let dx = (r.min_x - px).max(0.0).max(px - r.max_x);
    let dy = (r.min_y - py).max(0.0).max(py - r.max_y);
    (dx * dx + dy * dy).sqrt()
}

#[inline]
fn point_to_seg_dist(px: f32, py: f32, s: &Seg) -> f32 {
    let len2 = s.len * s.len;
    let t = if len2 > 1e-6 {
        (((px - s.ax) * s.dx + (py - s.ay) * s.dy) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let cx = s.ax + s.dx * t;
    let cy = s.ay + s.dy * t;
    ((px - cx) * (px - cx) + (py - cy) * (py - cy)).sqrt()
}

fn seg_intersects_rect(s: &Seg, r: &Rect) -> bool {
    // Liang-Barsky slab intersection test.
    let mut t0 = 0.0f32;
    let mut t1 = 1.0f32;
    let checks = [
        (-s.dx, s.ax - r.min_x),
        (s.dx, r.max_x - s.ax),
        (-s.dy, s.ay - r.min_y),
        (s.dy, r.max_y - s.ay),
    ];
    for (p, q) in checks {
        if p.abs() <= 1e-6 {
            if q < 0.0 {
                return false;
            }
        } else {
            let t = q / p;
            if p < 0.0 {
                if t > t1 {
                    return false;
                }
                if t > t0 {
                    t0 = t;
                }
            } else {
                if t < t0 {
                    return false;
                }
                if t < t1 {
                    t1 = t;
                }
            }
        }
    }
    t0 <= t1
}

fn dist_seg_to_seg(a: &Seg, b: &Seg) -> f32 {
    let denom = a.dx * b.dy - a.dy * b.dx;
    if denom.abs() > 1e-5 {
        let rx = b.ax - a.ax;
        let ry = b.ay - a.ay;
        let t = (rx * b.dy - ry * b.dx) / denom;
        let u = (rx * a.dy - ry * a.dx) / denom;
        if (0.0..=1.0).contains(&t) && (0.0..=1.0).contains(&u) {
            return 0.0;
        }
    }
    let d1 = point_to_seg_dist(a.ax, a.ay, b);
    let d2 = point_to_seg_dist(a.bx, a.by, b);
    let d3 = point_to_seg_dist(b.ax, b.ay, a);
    let d4 = point_to_seg_dist(b.bx, b.by, a);
    d1.min(d2).min(d3).min(d4)
}

fn dist_rect_to_seg(r: &Rect, s: &Seg) -> f32 {
    if seg_intersects_rect(s, r) {
        return 0.0;
    }
    let corners = [
        (r.min_x, r.min_y),
        (r.max_x, r.min_y),
        (r.max_x, r.max_y),
        (r.min_x, r.max_y),
    ];
    let mut best = f32::INFINITY;
    for i in 0..4 {
        let (ax, ay) = corners[i];
        let (bx, by) = corners[(i + 1) & 3];
        let dx = bx - ax;
        let dy = by - ay;
        let len = (dx * dx + dy * dy).sqrt().max(1e-6);
        let edge = Seg {
            ax,
            ay,
            bx,
            by,
            dx,
            dy,
            tx: dx / len,
            ty: dy / len,
            len,
            cum_start: 0.0,
            min_x: ax.min(bx),
            min_y: ay.min(by),
            max_x: ax.max(bx),
            max_y: ay.max(by),
        };
        best = best.min(dist_seg_to_seg(&edge, s));
    }
    best
}

fn dist_rect_to_edge(r: &Rect, eg: &EdgeGeom) -> f32 {
    let mut best = f32::INFINITY;
    for s in &eg.segs {
        // Fast AABB lower bound cull.
        let dx = (r.min_x - s.max_x).max(0.0).max(s.min_x - r.max_x);
        let dy = (r.min_y - s.max_y).max(0.0).max(s.min_y - r.max_y);
        if dx * dx + dy * dy >= best * best {
            continue;
        }
        let d = dist_rect_to_seg(r, s);
        if d <= 0.0 {
            return 0.0;
        }
        if d < best {
            best = d;
        }
    }
    best
}

fn rect_crosses_box_border(r: &Rect, b: &Rect) -> bool {
    if b.width() <= 0.0 || b.height() <= 0.0 {
        return false;
    }
    let crosses_h = |y: f32| r.min_y <= y && r.max_y >= y && r.max_x >= b.min_x && r.min_x <= b.max_x;
    let crosses_v = |x: f32| r.min_x <= x && r.max_x >= x && r.max_y >= b.min_y && r.min_y <= b.max_y;
    crosses_h(b.min_y) || crosses_h(b.max_y) || crosses_v(b.min_x) || crosses_v(b.max_x)
}

#[inline]
fn rect_gap(a: &Rect, b: &Rect) -> f32 {
    let dx = (a.min_x - b.max_x).max(0.0).max(b.min_x - a.max_x);
    let dy = (a.min_y - b.max_y).max(0.0).max(b.min_y - a.max_y);
    (dx * dx + dy * dy).sqrt()
}

/// Merge 1D intervals `[lo, hi]` and return their total covered length.
fn merged_length(intervals: &mut Vec<(f32, f32)>) -> f32 {
    if intervals.is_empty() {
        return 0.0;
    }
    intervals.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)));
    let mut total = 0.0f32;
    let (mut cur_lo, mut cur_hi) = intervals[0];
    for &(lo, hi) in &intervals[1..] {
        if lo <= cur_hi {
            if hi > cur_hi {
                cur_hi = hi;
            }
        } else {
            total += (cur_hi - cur_lo).max(0.0);
            cur_lo = lo;
            cur_hi = hi;
        }
    }
    total + (cur_hi - cur_lo).max(0.0)
}

/// Compute parallel longitudinal overlap interval on `sa`, perpendicular gap at overlap midpoint,
/// and overlap midpoint in world coordinates.
/// Returns `Some((gap, ov_len, a_t0, a_t1, mid_x, mid_y))` when parallel within ±15° and overlapping.
fn parallel_overlap(sa: &Seg, sb: &Seg) -> Option<(f32, f32, f32, f32, f32, f32)> {
    let dot = sa.tx * sb.tx + sa.ty * sb.ty;
    if dot.abs() < PARALLEL_COS {
        return None;
    }
    let ux = sa.tx;
    let uy = sa.ty;
    let nx = -uy;
    let ny = ux;

    // Coordinates along sa's tangent frame anchored at sa.a.
    let q0_u = (sb.ax - sa.ax) * ux + (sb.ay - sa.ay) * uy;
    let q1_u = (sb.bx - sa.ax) * ux + (sb.by - sa.ay) * uy;
    let q_lo = q0_u.min(q1_u);
    let q_hi = q0_u.max(q1_u);

    let ov_lo = 0.0f32.max(q_lo);
    let ov_hi = sa.len.min(q_hi);
    let ov = ov_hi - ov_lo;
    if ov <= 0.0 {
        return None;
    }

    let mid_u = 0.5 * (ov_lo + ov_hi);
    // Interpolate corresponding point on sb at mid_u.
    let q_span = q1_u - q0_u;
    let frac = if q_span.abs() > 1e-5 {
        ((mid_u - q0_u) / q_span).clamp(0.0, 1.0)
    } else {
        0.5
    };
    let qm_x = sb.ax + sb.dx * frac;
    let qm_y = sb.ay + sb.dy * frac;
    let perp = ((qm_x - sa.ax) * nx + (qm_y - sa.ay) * ny).abs();

    let pm_x = sa.ax + ux * mid_u;
    let pm_y = sa.ay + uy * mid_u;
    let mid_x = 0.5 * (pm_x + qm_x);
    let mid_y = 0.5 * (pm_y + qm_y);

    Some((perp, ov, ov_lo, ov_hi, mid_x, mid_y))
}

/// Analyze extraneous cognitive load over settled diagram geometry.
pub fn analyze_cognitive_load(
    graph: &GraphIR,
    layout: &LayoutState,
    routed: &[RoutedEdge],
    labels: &[LabelPlacement],
    bounds: &Rect,
) -> CognitiveLoadReport {
    let n_count = graph.leaves.len();
    let e_count = graph.edges.len();
    let g_count = graph.groups.len();
    let is_compound = g_count > 0;

    let leaf_rects: Vec<Rect> = (0..n_count)
        .map(|i| {
            if i < layout.x.len() {
                layout.node_rect(i)
            } else {
                Rect::new(0.0, 0.0, 0.0, 0.0)
            }
        })
        .collect();

    let group_boxes: Vec<Rect> = layout
        .group_boxes
        .iter()
        .copied()
        .filter(|b| b.width() > 0.0 && b.height() > 0.0)
        .collect();

    let geoms: Vec<EdgeGeom> = routed
        .iter()
        .map(|r| extract_edge_geom(graph, r))
        .collect();

    // Map edge_idx -> position inside `geoms` / `routed` for O(1) owner lookup.
    let mut edge_pos: HashMap<usize, usize> = HashMap::with_capacity(geoms.len());
    for (pos, g) in geoms.iter().enumerate() {
        edge_pos.insert(g.edge_idx, pos);
    }

    let total_wire_len: f32 = geoms.iter().map(|g| g.total_len).sum::<f32>().max(1.0);

    // Per-segment coverage intervals for exact non-double-counted crowding fractions.
    let mut severe_cov: Vec<Vec<Vec<(f32, f32)>>> = geoms
        .iter()
        .map(|g| vec![Vec::new(); g.segs.len()])
        .collect();
    let mut any26_cov: Vec<Vec<Vec<(f32, f32)>>> = geoms
        .iter()
        .map(|g| vec![Vec::new(); g.segs.len()])
        .collect();

    let mut gap_samples: Vec<(f32, f32)> = Vec::new();
    let mut close_parallel_pairs = 0usize;
    let mut edge_close_len_18 = vec![0.0f32; geoms.len()];
    let mut edge_cross_count = vec![0usize; geoms.len()];
    let mut raw_crossings = 0usize;
    let mut collinear_overlaps = 0usize;
    let mut weighted_crossings = 0.0f32;

    for i in 0..geoms.len() {
        let gi = &geoms[i];
        for j in (i + 1)..geoms.len() {
            let gj = &geoms[j];
            if !aabbs_overlap_pad(&gi.aabb, &gj.aabb, CROWD_MARGINAL_PX) {
                continue;
            }

            // Collect shared endpoints (for port-neighborhood masking & crossing tolerance).
            let mut shared_nodes: [Option<usize>; 2] = [None, None];
            let mut sn_len = 0usize;
            for v in [gi.from, gi.to] {
                if v == gj.from || v == gj.to {
                    if sn_len == 0 || shared_nodes[0] != Some(v) {
                        if sn_len < 2 {
                            shared_nodes[sn_len] = Some(v);
                            sn_len += 1;
                        }
                    }
                }
            }
            let mut shared_pts: Vec<(f32, f32)> = Vec::with_capacity(2);
            if gi.from == gj.from || gi.from == gj.to {
                shared_pts.push(gi.sp);
            }
            if gi.to == gj.from || gi.to == gj.to {
                shared_pts.push(gi.tp);
            }

            let mut pair_close_ov_18 = 0.0f32;

            for (si, sa) in gi.segs.iter().enumerate() {
                for (sj, sb) in gj.segs.iter().enumerate() {
                    if !segs_overlap_pad(sa, sb, CROWD_MARGINAL_PX) {
                        continue;
                    }

                    // 1. Proper interior crossing check (Huang et al. 2008 / 2014 angle weighting).
                    let denom = sa.dx * sb.dy - sa.dy * sb.dx;
                    let sin_t = (sa.tx * sb.ty - sa.ty * sb.tx).abs();
                    if denom.abs() > 1e-4 && sin_t > 1e-3 {
                        let rx = sb.ax - sa.ax;
                        let ry = sb.ay - sa.ay;
                        let t = (rx * sb.dy - ry * sb.dx) / denom;
                        let u = (rx * sa.dy - ry * sa.dx) / denom;
                        if t > 1e-4 && t < 1.0 - 1e-4 && u > 1e-4 && u < 1.0 - 1e-4 {
                            let ix = sa.ax + sa.dx * t;
                            let iy = sa.ay + sa.dy * t;
                            let near_shared_pt = shared_pts
                                .iter()
                                .any(|&(px, py)| (ix - px).hypot(iy - py) <= 4.0);
                            if !near_shared_pt {
                                raw_crossings += 1;
                                edge_cross_count[i] += 1;
                                edge_cross_count[j] += 1;
                                weighted_crossings += 1.0 + 1.5 * (1.0 - sin_t).powi(2);
                            }
                        }
                    }

                    // 2. Parallel overlap checks (collinear overlaps & crowding).
                    if let Some((gap, ov, a_lo, a_hi, mid_x, mid_y)) = parallel_overlap(sa, sb) {
                        // Collinear overlap (< 2 px gap, >= 6 px overlap).
                        if gap < 2.0 && ov >= 6.0 {
                            collinear_overlaps += 1;
                            weighted_crossings += 3.0;
                        }

                        if ov < 8.0 {
                            continue;
                        }

                        // Mask off shared-endpoint port neighborhood to avoid double-counting with `ports`.
                        let in_port_mask = shared_nodes[..sn_len].iter().any(|opt_v| {
                            opt_v.is_some_and(|v| {
                                v < leaf_rects.len()
                                    && dist_point_to_rect(mid_x, mid_y, &leaf_rects[v])
                                        <= PORT_MASK_PX
                            })
                        });
                        if in_port_mask {
                            continue;
                        }

                        if gap < CROWD_MARGINAL_PX {
                            // Project overlap back onto sb's tangent interval for accurate coverage.
                            let p0_v = (sa.ax - sb.ax) * sb.tx + (sa.ay - sb.ay) * sb.ty;
                            let p1_v = (sa.bx - sb.ax) * sb.tx + (sa.by - sb.ay) * sb.ty;
                            let b_lo = 0.0f32.max(p0_v.min(p1_v));
                            let b_hi = sb.len.min(p0_v.max(p1_v));

                            gap_samples.push((gap, ov));
                            any26_cov[i][si].push((a_lo, a_hi));
                            any26_cov[j][sj].push((b_lo, b_hi));
                            if gap < CROWD_SEVERE_PX {
                                severe_cov[i][si].push((a_lo, a_hi));
                                severe_cov[j][sj].push((b_lo, b_hi));
                                pair_close_ov_18 += ov;
                                edge_close_len_18[i] += ov;
                                edge_close_len_18[j] += ov;
                            }
                        }
                    }
                }
            }

            if pair_close_ov_18 >= 16.0 {
                close_parallel_pairs += 1;
            }
        }
    }

    // Aggregate exact non-overlapping crowding lengths.
    let mut severe_covered_len = 0.0f32;
    let mut any26_covered_len = 0.0f32;
    for i in 0..geoms.len() {
        for si in 0..geoms[i].segs.len() {
            let slen = geoms[i].segs[si].len;
            severe_covered_len += merged_length(&mut severe_cov[i][si]).min(slen);
            any26_covered_len += merged_length(&mut any26_cov[i][si]).min(slen);
        }
    }
    let marginal_covered_len = (any26_covered_len - severe_covered_len).max(0.0);

    let (min_parallel_gap_px, p10_parallel_gap_px) = if gap_samples.is_empty() {
        (None, None)
    } else {
        gap_samples.sort_by(|a, b| a.0.total_cmp(&b.0));
        let min_g = gap_samples[0].0;
        let total_ov: f32 = gap_samples.iter().map(|&(_, ov)| ov).sum();
        let target = total_ov * 0.10;
        let mut acc = 0.0f32;
        let mut p10 = min_g;
        for &(g, ov) in &gap_samples {
            acc += ov;
            if acc >= target {
                p10 = g;
                break;
            }
        }
        (Some(min_g), Some(p10))
    };

    let close_parallel_frac_18 = clamp01(severe_covered_len / total_wire_len);
    let marginal_crowded_frac = clamp01(marginal_covered_len / total_wire_len);
    let close_parallel_frac_26 = clamp01(close_parallel_frac_18 + marginal_crowded_frac);
    let pair_pen = clamp01(close_parallel_pairs as f32 / (e_count.max(1) as f32 * 0.5));
    let p10_pen = p10_parallel_gap_px.map_or(0.0, |p| clamp01((22.0 - p) / 14.0));
    let edge_crowding = clamp01(
        0.45 * close_parallel_frac_18
            + 0.15 * marginal_crowded_frac
            + 0.20 * pair_pen
            + 0.20 * p10_pen,
    );

    // 2. Clearance: near non-endpoint nodes (< 16 px) + parallel group border hugging (< 10 px).
    let mut total_near_node_len = 0.0f32;
    let mut total_border_hug_len = 0.0f32;
    let mut edge_near_node_len = vec![0.0f32; geoms.len()];
    let mut edge_border_hug_len = vec![0.0f32; geoms.len()];

    for (i, eg) in geoms.iter().enumerate() {
        for s in &eg.segs {
            let steps = (s.len / 12.0).ceil().max(1.0) as usize;
            let dl = s.len / steps as f32;
            let horiz_par = s.ty.abs() <= PARALLEL_SIN;
            let vert_par = s.tx.abs() <= PARALLEL_SIN;

            for st in 0..steps {
                let frac = (st as f32 + 0.5) / steps as f32;
                let mx = s.ax + s.dx * frac;
                let my = s.ay + s.dy * frac;
                let arc = s.cum_start + frac * s.len;

                // Near non-endpoint node (skip first/last 16 px port stubs).
                if arc >= NEAR_NODE_PX && eg.total_len - arc >= NEAR_NODE_PX {
                    let near = leaf_rects.iter().enumerate().any(|(k, r)| {
                        k != eg.from && k != eg.to && dist_point_to_rect(mx, my, r) < NEAR_NODE_PX
                    });
                    if near {
                        total_near_node_len += dl;
                        edge_near_node_len[i] += dl;
                    }
                }

                // Parallel group border hug (< 10 px). Perpendicular crossings are excluded.
                let hugs_border = group_boxes.iter().any(|gb| {
                    let hugs_h = horiz_par
                        && mx >= gb.min_x
                        && mx <= gb.max_x
                        && ((my - gb.min_y).abs() < BORDER_HUG_PX
                            || (my - gb.max_y).abs() < BORDER_HUG_PX);
                    let hugs_v = vert_par
                        && my >= gb.min_y
                        && my <= gb.max_y
                        && ((mx - gb.min_x).abs() < BORDER_HUG_PX
                            || (mx - gb.max_x).abs() < BORDER_HUG_PX);
                    hugs_h || hugs_v
                });
                if hugs_border {
                    total_border_hug_len += dl;
                    edge_border_hug_len[i] += dl;
                }
            }
        }
    }

    let edge_node_near_frac = clamp01(total_near_node_len / total_wire_len);
    let edge_border_hug_frac = clamp01(total_border_hug_len / total_wire_len);
    let clearance = clamp01(0.60 * edge_node_near_frac + 0.40 * edge_border_hug_frac);

    // 3. Crossings sub-score (Purchase 2002 + Huang et al. 2008/2014 + Cowan hotspot).
    let mut deg = vec![0usize; n_count];
    for e in &graph.edges {
        if e.from != e.to {
            if e.from < n_count {
                deg[e.from] += 1;
            }
            if e.to < n_count {
                deg[e.to] += 1;
            }
        }
    }
    let total_pairs = e_count.saturating_mul(e_count.saturating_sub(1)) / 2;
    let adj_pairs: usize = deg
        .iter()
        .map(|&d| d.saturating_mul(d.saturating_sub(1)) / 2)
        .sum();
    let c_mx = total_pairs.saturating_sub(adj_pairs).max(1);
    let crossing_ratio = clamp01(raw_crossings as f32 / c_mx as f32);
    let crossings_per_edge = if e_count > 0 {
        raw_crossings as f32 * 2.0 / e_count as f32
    } else {
        0.0
    };
    let max_crossings_on_edge = edge_cross_count.iter().copied().max().unwrap_or(0);
    let density_pen = clamp01(weighted_crossings / (e_count.max(1) as f32 * 0.65));
    let ratio_pen = clamp01(crossing_ratio * 8.0);
    let hotspot_pen = clamp01(max_crossings_on_edge.saturating_sub(1) as f32 / 5.0);
    let collin_pen = clamp01(collinear_overlaps as f32 / e_count.max(1) as f32 * 4.0);
    let crossings =
        clamp01(0.45 * density_pen + 0.15 * ratio_pen + 0.25 * hotspot_pen + 0.15 * collin_pen);

    // 4. Bends & continuity sub-score.
    let mut edge_bends = vec![0usize; geoms.len()];
    let mut edge_u_turns = vec![0usize; geoms.len()];
    let mut edge_micro_jogs = vec![0usize; geoms.len()];
    let mut total_bends = 0usize;
    let mut max_bends_on_edge = 0usize;
    let mut u_turn_count = 0usize;
    let mut superlinear_sum = 0.0f32;
    let mut micro_jog_count = 0usize;
    let mut detour_sum = 0.0f32;

    for (i, r) in routed.iter().enumerate() {
        let eg = &geoms[i];
        let eb = if r.is_ortho {
            let b = r.control_pts.len().saturating_sub(2);
            edge_u_turns[i] = count_ortho_u_turns(&r.control_pts);
            // Interior ortho segments: index 1..=(control_pts.len() - 3)
            if r.control_pts.len() >= 4 {
                for si in 1..=(r.control_pts.len() - 3) {
                    let a = r.control_pts[si];
                    let c = r.control_pts[si + 1];
                    let len = (c.0 - a.0).hypot(c.1 - a.1);
                    if len > 1e-4 && len < MICRO_JOG_PX {
                        edge_micro_jogs[i] += 1;
                    }
                }
            }
            b
        } else {
            // Curved: sum sample turns > 25 deg divided by 100 deg (Ware 2002).
            let mut turn_deg_sum = 0.0f32;
            for w in eg.segs.windows(2) {
                let d = (w[0].tx * w[1].tx + w[0].ty * w[1].ty).clamp(-1.0, 1.0);
                let deg = d.acos().to_degrees();
                if deg > 25.0 {
                    turn_deg_sum += deg;
                }
            }
            (turn_deg_sum / 100.0).round() as usize
        };

        edge_bends[i] = eb;
        total_bends += eb;
        max_bends_on_edge = max_bends_on_edge.max(eb);
        u_turn_count += edge_u_turns[i];
        superlinear_sum += superlinear_bend_term(eb);
        micro_jog_count += edge_micro_jogs[i];

        let manhattan = ((eg.tp.0 - eg.sp.0).abs() + (eg.tp.1 - eg.sp.1).abs()).max(24.0);
        detour_sum += (eg.total_len / manhattan).max(1.0);
    }

    let r_cnt = routed.len();
    let bends_per_edge = if r_cnt > 0 {
        total_bends as f32 / r_cnt as f32
    } else {
        0.0
    };
    let superlinear_bend_penalty = if r_cnt > 0 {
        superlinear_sum / r_cnt as f32
    } else {
        0.0
    };
    let mean_detour_ratio = if r_cnt > 0 {
        detour_sum / r_cnt as f32
    } else {
        1.0
    };
    let avg_bend_pen = clamp01((bends_per_edge - 1.0) / 3.0);
    let super_pen = clamp01(superlinear_bend_penalty / 5.5);
    let uturn_pen = clamp01(u_turn_count as f32 / (r_cnt.max(1) as f32 * 0.75));
    let detour_pen = clamp01((mean_detour_ratio - 1.08) / 0.80);
    let jog_pen = clamp01(micro_jog_count as f32 / e_count.max(1) as f32);
    let bends = clamp01(
        0.25 * avg_bend_pen
            + 0.25 * super_pen
            + 0.20 * uturn_pen
            + 0.15 * detour_pen
            + 0.15 * jog_pen,
    );

    // 5. Hub port crowding.
    let mut face_ports: HashMap<(usize, u8), Vec<f32>> = HashMap::new();
    for (i, r) in routed.iter().enumerate() {
        let eg = &geoms[i];
        let s_coord = if r.s_side.is_horizontal() {
            eg.sp.1
        } else {
            eg.sp.0
        };
        let t_coord = if r.t_side.is_horizontal() {
            eg.tp.1
        } else {
            eg.tp.0
        };
        face_ports
            .entry((eg.from, r.s_side as u8))
            .or_default()
            .push(s_coord);
        face_ports
            .entry((eg.to, r.t_side as u8))
            .or_default()
            .push(t_coord);
    }

    let mut min_port_pitch = f32::INFINITY;
    let mut max_ports_on_face = 0usize;
    let mut crowded_face_count = 0usize;
    for coords in face_ports.values_mut() {
        max_ports_on_face = max_ports_on_face.max(coords.len());
        let mut face_min = f32::INFINITY;
        if coords.len() >= 2 {
            coords.sort_by(|a, b| a.total_cmp(b));
            for w in coords.windows(2) {
                let d = (w[1] - w[0]).abs();
                if d < face_min {
                    face_min = d;
                }
            }
            if face_min < min_port_pitch {
                min_port_pitch = face_min;
            }
        }
        if face_min < 14.0 || coords.len() > 4 {
            crowded_face_count += 1;
        }
    }
    let min_port_pitch_px = min_port_pitch.is_finite().then_some(min_port_pitch);
    let pitch_pen = min_port_pitch_px.map_or(0.0, |p| clamp01((18.0 - p) / 10.0));
    let fanout_pen = clamp01(max_ports_on_face.saturating_sub(3) as f32 / 5.0);
    let face_frac = clamp01(crowded_face_count as f32 / (n_count.max(1) as f32 * 0.4));
    let ports = clamp01(0.45 * pitch_pen + 0.30 * fanout_pen + 0.25 * face_frac);

    // 6. Label ambiguity & association cost.
    let label_count = labels.len();
    let mut amb_sum = 0.0f32;
    let mut ambiguous_label_count = 0usize;
    let mut long_leader_count = 0usize;
    let mut max_leader_len_px = 0.0f32;
    let mut border_straddle_count = 0usize;
    let mut min_pill_gap = f32::INFINITY;

    if label_count > 0 {
        let label_rects: Vec<Rect> = labels.iter().map(|lp| lp.rect()).collect();
        for (li, lp) in labels.iter().enumerate() {
            let lr = &label_rects[li];
            let owner_pos = edge_pos.get(&lp.edge_idx).copied();
            let d_owner = owner_pos
                .map(|p| dist_rect_to_edge(lr, &geoms[p]))
                .unwrap_or(0.0);

            let mut d_non_owner = f32::INFINITY;
            for (p, eg) in geoms.iter().enumerate() {
                if Some(p) == owner_pos {
                    continue;
                }
                let d = dist_rect_to_edge(lr, eg);
                if d < d_non_owner {
                    d_non_owner = d;
                    if d_non_owner <= 0.0 {
                        break;
                    }
                }
            }

            if d_non_owner.is_finite() {
                amb_sum += clamp01((d_owner + 6.0) / (d_non_owner + 6.0));
                if d_non_owner < d_owner + 8.0 {
                    ambiguous_label_count += 1;
                }
            }

            let leader_len = dist_point_to_rect(lp.anchor_x, lp.anchor_y, lr);
            if leader_len > 28.0 {
                long_leader_count += 1;
            }
            if leader_len > max_leader_len_px {
                max_leader_len_px = leader_len;
            }

            if group_boxes.iter().any(|gb| rect_crosses_box_border(lr, gb)) {
                border_straddle_count += 1;
            }

            for lj in (li + 1)..label_count {
                let g = rect_gap(lr, &label_rects[lj]);
                if g < min_pill_gap {
                    min_pill_gap = g;
                }
            }
        }
    }

    let min_pill_gap_px = min_pill_gap.is_finite().then_some(min_pill_gap);
    let mean_owner_ambiguity = if label_count > 0 {
        amb_sum / label_count as f32
    } else {
        0.0
    };
    let labels_score = if label_count == 0 {
        0.0
    } else {
        let l_cnt = label_count as f32;
        let amb_frac = ambiguous_label_count as f32 / l_cnt;
        let leader_pen = clamp01(
            long_leader_count as f32 / l_cnt
                + (max_leader_len_px - 28.0).max(0.0) / 80.0 * 0.5,
        );
        let straddle_pen = clamp01(border_straddle_count as f32 / l_cnt * 2.0);
        let pill_gap_pen = min_pill_gap_px.map_or(0.0, |g| clamp01((14.0 - g) / 14.0));
        clamp01(0.40 * amb_frac + 0.25 * leader_pen + 0.20 * straddle_pen + 0.15 * pill_gap_pen)
    };

    // 7. Local ink / visual density & 2x2 quadrant balance.
    let bw = bounds.width().max(1.0);
    let bh = bounds.height().max(1.0);
    let canvas_area = bw * bh;
    let cx = bounds.cx();
    let cy = bounds.cy();
    let quads = [
        Rect::new(bounds.min_x, bounds.min_y, cx, cy),
        Rect::new(cx, bounds.min_y, bounds.max_x, cy),
        Rect::new(bounds.min_x, cy, cx, bounds.max_y),
        Rect::new(cx, cy, bounds.max_x, bounds.max_y),
    ];

    let mut leaf_area_sum = 0.0f32;
    let mut occ_sum = 0.0f32;
    let mut q_area = [0.0f32; 4];
    for r in &leaf_rects {
        let a = r.width().max(0.0) * r.height().max(0.0);
        leaf_area_sum += a;
        occ_sum += a;
        for qi in 0..4 {
            q_area[qi] += r.overlap_area(&quads[qi]);
        }
    }
    for lp in labels {
        let r = lp.rect();
        occ_sum += r.width().max(0.0) * r.height().max(0.0);
        for qi in 0..4 {
            q_area[qi] += r.overlap_area(&quads[qi]);
        }
    }
    let occupied_area = occ_sum.min(canvas_area);
    let occupied_ratio = clamp01(occupied_area / canvas_area);
    let whitespace_ratio = 1.0 - occupied_ratio;

    let q_cap = (canvas_area * 0.25).max(1.0);
    let occ_q = [
        q_area[0] / q_cap,
        q_area[1] / q_cap,
        q_area[2] / q_cap,
        q_area[3] / q_cap,
    ];
    let mean_q = (occ_q[0] + occ_q[1] + occ_q[2] + occ_q[3]) * 0.25;
    let max_q = occ_q[0].max(occ_q[1]).max(occ_q[2]).max(occ_q[3]);
    let worst_quadrant_skew = if mean_q > 1e-4 { max_q / mean_q } else { 1.0 };

    let dens_pen = if occupied_ratio > 0.45 {
        clamp01((occupied_ratio - 0.45) / 0.30)
    } else if occupied_ratio < 0.14 {
        clamp01((0.14 - occupied_ratio) / 0.10)
    } else {
        0.0
    };
    let skew_pen = clamp01((worst_quadrant_skew - 1.35) / 1.15);
    let density = clamp01(0.55 * dens_pen + 0.45 * skew_pen);

    // 8. Compactness vs sprawl.
    let aspect_ratio = bw / bh;
    let ar_pen = if aspect_ratio > 1.90 {
        clamp01((aspect_ratio - 1.90) / 1.60)
    } else if aspect_ratio < 1.10 {
        clamp01((1.10 - aspect_ratio) / 0.70)
    } else {
        0.0
    };
    let area_expansion = canvas_area / leaf_area_sum.max(1.0);
    let exp_pen = if area_expansion > 9.0 {
        clamp01((area_expansion - 9.0) / 9.0)
    } else {
        0.0
    };
    let sprawl = clamp01(0.55 * ar_pen + 0.45 * exp_pen);

    // Composite CLI score in [0.0, 100.0].
    let cli_score = (CLI_WEIGHTS[0] * edge_crowding
        + CLI_WEIGHTS[1] * crossings
        + CLI_WEIGHTS[2] * clearance
        + CLI_WEIGHTS[3] * bends
        + CLI_WEIGHTS[4] * labels_score
        + CLI_WEIGHTS[5] * ports
        + CLI_WEIGHTS[6] * density
        + CLI_WEIGHTS[7] * sprawl)
        .clamp(0.0, 100.0);
    let band = cli_band(cli_score);

    // Rank top bottleneck edges (deterministic tie-break by edge_idx).
    let mut bottlenecks: Vec<EdgeBottleneck> = geoms
        .iter()
        .enumerate()
        .filter_map(|(i, eg)| {
            let pen = route_cognitive_penalty(
                0.0,
                edge_cross_count[i],
                edge_bends[i],
                edge_u_turns[i],
                edge_close_len_18[i],
                0.0,
                edge_near_node_len[i],
                edge_border_hug_len[i],
                edge_micro_jogs[i],
                is_compound,
            );
            if pen <= 0.0 {
                return None;
            }
            let e_meta = graph.edges.get(eg.edge_idx);
            let from_id = graph
                .leaves
                .get(eg.from)
                .map(|l| l.id.clone())
                .unwrap_or_default();
            let to_id = graph
                .leaves
                .get(eg.to)
                .map(|l| l.id.clone())
                .unwrap_or_default();
            let label = e_meta.map(|e| e.label.clone()).unwrap_or_default();
            Some(EdgeBottleneck {
                edge_idx: eg.edge_idx,
                from_id,
                to_id,
                label,
                crossings: edge_cross_count[i],
                bends: edge_bends[i],
                u_turn_count: edge_u_turns[i],
                close_parallel_len_18: edge_close_len_18[i],
                border_hug_len: edge_border_hug_len[i],
                near_node_len: edge_near_node_len[i],
                micro_jogs: edge_micro_jogs[i],
                penalty: pen,
            })
        })
        .collect();
    bottlenecks.sort_by(|a, b| {
        b.penalty
            .total_cmp(&a.penalty)
            .then_with(|| a.edge_idx.cmp(&b.edge_idx))
    });
    bottlenecks.truncate(8);

    CognitiveLoadReport {
        node_count: n_count,
        edge_count: e_count,
        group_count: g_count,
        cli_score,
        band,
        edge_crowding,
        crossings,
        clearance,
        bends,
        labels: labels_score,
        ports,
        density,
        sprawl,
        min_parallel_gap_px,
        p10_parallel_gap_px,
        close_parallel_frac_18,
        close_parallel_frac_26,
        close_parallel_pairs,
        edge_node_near_frac,
        edge_border_hug_frac,
        raw_crossings,
        collinear_overlaps,
        weighted_crossings,
        crossing_ratio,
        crossings_per_edge,
        max_crossings_on_edge,
        total_bends,
        bends_per_edge,
        max_bends_on_edge,
        u_turn_count,
        superlinear_bend_penalty,
        mean_detour_ratio,
        micro_jog_count,
        min_port_pitch_px,
        max_ports_on_face,
        crowded_face_count,
        label_count,
        mean_owner_ambiguity,
        ambiguous_label_count,
        long_leader_count,
        max_leader_len_px,
        border_straddle_count,
        min_pill_gap_px,
        occupied_ratio,
        whitespace_ratio,
        worst_quadrant_skew,
        aspect_ratio,
        area_expansion,
        top_bottleneck_edges: bottlenecks,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{EdgeIR, EdgeMarker, GroupNode, LeafNode, NodeShape};
    use crate::router::Side;

    fn make_leaf(id: &str, parent: Option<usize>) -> LeafNode {
        LeafNode {
            id: id.to_string(),
            label: id.to_string(),
            parent,
            icon: String::new(),
            shape: NodeShape::Rectangle,
            stereotype: String::new(),
            fields: Vec::new(),
            methods: Vec::new(),
            class: String::new(),
            stroke: String::new(),
            depth: if parent.is_some() { 1 } else { 0 },
            pinned_pos: None,
        }
    }

    fn make_edge(from: usize, to: usize, label: &str) -> EdgeIR {
        EdgeIR {
            from,
            to,
            label: label.to_string(),
            bidirectional: false,
            undirected: false,
            dashed: false,
            start_marker: EdgeMarker::None,
            end_marker: EdgeMarker::Arrow,
            class: String::new(),
            stroke: String::new(),
            is_residual: false,
            is_back_edge: false,
        }
    }

    fn make_graph(n: usize, edges: Vec<(usize, usize, &str)>, groups: Vec<GroupNode>) -> GraphIR {
        let leaves = (0..n).map(|i| make_leaf(&format!("n{i}"), None)).collect();
        let edges = edges
            .into_iter()
            .map(|(f, t, l)| make_edge(f, t, l))
            .collect();
        GraphIR {
            syntax: "d2".to_string(),
            leaves,
            groups,
            root_leaves: (0..n).collect(),
            root_groups: Vec::new(),
            edges,
            classes: Vec::new(),
            warnings: Vec::new(),
        }
    }

    fn make_layout(positions: &[(f32, f32, f32, f32)], group_boxes: Vec<Rect>) -> LayoutState {
        let mut st = LayoutState::empty();
        for &(x, y, w, h) in positions {
            st.x.push(x);
            st.y.push(y);
            st.w.push(w);
            st.h.push(h);
            st.pinned.push(false);
        }
        st.group_boxes = group_boxes;
        st
    }

    fn make_routed(
        edge_idx: usize,
        s_side: Side,
        t_side: Side,
        is_ortho: bool,
        pts: Vec<(f32, f32)>,
    ) -> RoutedEdge {
        let mut cum = vec![0.0f32];
        let mut total = 0.0f32;
        let mut min_x = f32::INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        for &(x, y) in &pts {
            min_x = min_x.min(x);
            min_y = min_y.min(y);
            max_x = max_x.max(x);
            max_y = max_y.max(y);
        }
        for w in pts.windows(2) {
            total += (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1);
            cum.push(total);
        }
        RoutedEdge {
            edge_idx,
            s_side,
            t_side,
            is_ortho,
            control_pts: pts.clone(),
            samples: pts,
            cum_len: cum,
            total_len: total,
            bounds: Rect::new(min_x, min_y, max_x, max_y),
            start_angle: 0.0,
            end_angle: 0.0,
        }
    }

    #[test]
    fn parallel_gap_decreases_edge_crowding_monotonically() {
        let eval_gap = |gap: f32| {
            let g = make_graph(4, vec![(0, 1, ""), (2, 3, "")], Vec::new());
            let l = make_layout(
                &[
                    (0.0, 0.0, 80.0, 48.0),
                    (300.0, 0.0, 80.0, 48.0),
                    (0.0, gap, 80.0, 48.0),
                    (300.0, gap, 80.0, 48.0),
                ],
                Vec::new(),
            );
            let r = vec![
                make_routed(0, Side::Right, Side::Left, true, vec![(40.0, 0.0), (260.0, 0.0)]),
                make_routed(1, Side::Right, Side::Left, true, vec![(40.0, gap), (260.0, gap)]),
            ];
            let bounds = Rect::new(-100.0, -100.0, 400.0, 160.0);
            analyze_cognitive_load(&g, &l, &r, &[], &bounds)
        };

        let r8 = eval_gap(8.0);
        let r16 = eval_gap(16.0);
        let r28 = eval_gap(28.0);

        assert!(
            r8.edge_crowding > r16.edge_crowding && r16.edge_crowding > r28.edge_crowding,
            "expected crowding(8)={} > crowding(16)={} > crowding(28)={}",
            r8.edge_crowding,
            r16.edge_crowding,
            r28.edge_crowding
        );
        assert_eq!(r8.close_parallel_pairs, 1);
        assert_eq!(r16.close_parallel_pairs, 1);
        assert_eq!(r28.close_parallel_pairs, 0);
        assert_eq!(r28.edge_crowding, 0.0);
        assert!((r8.min_parallel_gap_px.unwrap() - 8.0).abs() < 1e-3);
        assert!((r16.p10_parallel_gap_px.unwrap() - 16.0).abs() < 1e-3);
    }

    #[test]
    fn shared_endpoint_port_mask_prevents_double_counting() {
        let g = make_graph(3, vec![(0, 1, ""), (0, 2, "")], Vec::new());
        let l = make_layout(
            &[
                (0.0, 0.0, 80.0, 50.0),
                (200.0, -10.0, 80.0, 40.0),
                (200.0, 10.0, 80.0, 40.0),
            ],
            Vec::new(),
        );
        // Parallel run length is only 15 px, entirely within 20 px of node 0's right face (x = 40).
        let r = vec![
            make_routed(
                0,
                Side::Right,
                Side::Left,
                true,
                vec![(40.0, -5.0), (55.0, -5.0), (55.0, -30.0), (160.0, -30.0)],
            ),
            make_routed(
                1,
                Side::Right,
                Side::Left,
                true,
                vec![(40.0, 5.0), (55.0, 5.0), (55.0, 30.0), (160.0, 30.0)],
            ),
        ];
        let bounds = Rect::new(-100.0, -100.0, 300.0, 100.0);
        let rep = analyze_cognitive_load(&g, &l, &r, &[], &bounds);
        assert!(rep.ports > 0.0, "expected port crowding penalty > 0");
        assert_eq!(rep.close_parallel_pairs, 0);
        assert_eq!(rep.edge_crowding, 0.0);
        assert!((rep.min_port_pitch_px.unwrap() - 10.0).abs() < 1e-3);
    }

    #[test]
    fn acute_crossing_costs_more_than_orthogonal_crossing() {
        let eval_angle = |deg: f32, is_ortho: bool| {
            let rad = deg.to_radians();
            let half = 100.0f32;
            let g = make_graph(4, vec![(0, 1, ""), (2, 3, "")], Vec::new());
            let l = make_layout(
                &[
                    (-150.0, 0.0, 60.0, 40.0),
                    (150.0, 0.0, 60.0, 40.0),
                    (-half * rad.cos(), -half * rad.sin(), 60.0, 40.0),
                    (half * rad.cos(), half * rad.sin(), 60.0, 40.0),
                ],
                Vec::new(),
            );
            let r = vec![
                make_routed(0, Side::Right, Side::Left, is_ortho, vec![(-120.0, 0.0), (120.0, 0.0)]),
                make_routed(
                    1,
                    Side::Right,
                    Side::Left,
                    is_ortho,
                    vec![
                        (-half * rad.cos(), -half * rad.sin()),
                        (half * rad.cos(), half * rad.sin()),
                    ],
                ),
            ];
            let bounds = Rect::new(-220.0, -150.0, 220.0, 150.0);
            analyze_cognitive_load(&g, &l, &r, &[], &bounds)
        };

        let acute = eval_angle(20.0, false);
        let ortho = eval_angle(90.0, true);
        assert_eq!(acute.raw_crossings, 1);
        assert_eq!(ortho.raw_crossings, 1);
        assert!(
            acute.weighted_crossings > ortho.weighted_crossings,
            "expected acute(20)={} > ortho(90)={}",
            acute.weighted_crossings,
            ortho.weighted_crossings
        );
        assert!((ortho.weighted_crossings - 1.0).abs() < 1e-3);
        let expected_20 = 1.0 + 1.5 * (1.0 - 20.0f32.to_radians().sin()).powi(2);
        assert!((acute.weighted_crossings - expected_20).abs() < 1e-2);
    }

    #[test]
    fn border_hugging_fires_only_when_parallel_and_close() {
        let eval_y = |y: f32| {
            let g = make_graph(2, vec![(0, 1, "")], Vec::new());
            let l = make_layout(
                &[(-120.0, y, 60.0, 40.0), (220.0, y, 60.0, 40.0)],
                vec![Rect::new(0.0, 0.0, 120.0, 100.0)],
            );
            let r = vec![make_routed(
                0,
                Side::Right,
                Side::Left,
                true,
                vec![(-90.0, y), (190.0, y)],
            )];
            let bounds = Rect::new(-200.0, -80.0, 300.0, 160.0);
            analyze_cognitive_load(&g, &l, &r, &[], &bounds)
        };

        let hug = eval_y(-4.0);
        let clear = eval_y(-24.0);
        assert!(hug.edge_border_hug_frac > 0.0);
        assert_eq!(clear.edge_border_hug_frac, 0.0);
        assert!(hug.clearance > clear.clearance);

        // Perpendicular border crossing must NOT trigger border hugging.
        let g = make_graph(2, vec![(0, 1, "")], Vec::new());
        let l = make_layout(
            &[(-120.0, 50.0, 60.0, 40.0), (220.0, 50.0, 60.0, 40.0)],
            vec![Rect::new(0.0, 0.0, 120.0, 100.0)],
        );
        let r = vec![make_routed(
            0,
            Side::Right,
            Side::Left,
            true,
            vec![(-90.0, 50.0), (190.0, 50.0)],
        )];
        let perp = analyze_cognitive_load(&g, &l, &r, &[], &Rect::new(-200.0, -80.0, 300.0, 160.0));
        assert_eq!(perp.edge_border_hug_frac, 0.0);
    }

    #[test]
    fn crowded_six_ports_score_higher_than_two_spaced_ports() {
        let eval_ports = |ys: &[f32]| {
            let edges: Vec<(usize, usize, &str)> = (1..=ys.len()).map(|k| (0, k, "")).collect();
            let mut pos = vec![(0.0, 0.0, 80.0, 60.0)];
            for &y in ys {
                pos.push((220.0, y, 80.0, 40.0));
            }
            let g = make_graph(1 + ys.len(), edges, Vec::new());
            let l = make_layout(&pos, Vec::new());
            let routed: Vec<RoutedEdge> = ys
                .iter()
                .enumerate()
                .map(|(i, &y)| {
                    make_routed(i, Side::Right, Side::Left, true, vec![(40.0, y), (180.0, y)])
                })
                .collect();
            analyze_cognitive_load(&g, &l, &routed, &[], &Rect::new(-100.0, -120.0, 300.0, 120.0))
        };

        let six = eval_ports(&[-20.0, -12.0, -4.0, 4.0, 12.0, 20.0]);
        let two = eval_ports(&[-14.0, 14.0]);
        assert!(
            six.ports > two.ports,
            "expected 6-port score {} > 2-port score {}",
            six.ports,
            two.ports
        );
        assert_eq!(six.max_ports_on_face, 6);
        assert_eq!(two.max_ports_on_face, 2);
        assert_eq!(six.crowded_face_count, 1);
        assert_eq!(two.crowded_face_count, 0);
    }

    #[test]
    fn ambiguous_label_over_non_owner_wire_scores_higher_than_clear_owner() {
        let g = make_graph(4, vec![(0, 1, "auth"), (2, 3, "")], Vec::new());
        let l = make_layout(
            &[
                (0.0, 0.0, 80.0, 40.0),
                (260.0, 0.0, 80.0, 40.0),
                (0.0, 40.0, 80.0, 40.0),
                (260.0, 40.0, 80.0, 40.0),
            ],
            Vec::new(),
        );
        let r = vec![
            make_routed(0, Side::Right, Side::Left, true, vec![(40.0, 0.0), (220.0, 0.0)]),
            make_routed(1, Side::Right, Side::Left, true, vec![(40.0, 40.0), (220.0, 40.0)]),
        ];
        let bounds = Rect::new(-100.0, -80.0, 340.0, 120.0);

        let over_wrong = vec![LabelPlacement {
            edge_idx: 0,
            x: 130.0,
            y: 40.0,
            w: 44.0,
            h: 20.0,
            anchor_x: 130.0,
            anchor_y: 0.0,
        }];
        let on_owner = vec![LabelPlacement {
            edge_idx: 0,
            x: 130.0,
            y: 0.0,
            w: 44.0,
            h: 20.0,
            anchor_x: 130.0,
            anchor_y: 0.0,
        }];

        let bad = analyze_cognitive_load(&g, &l, &r, &over_wrong, &bounds);
        let good = analyze_cognitive_load(&g, &l, &r, &on_owner, &bounds);
        assert!(
            bad.labels > good.labels,
            "expected bad labels {} > good labels {}",
            bad.labels,
            good.labels
        );
        assert_eq!(bad.ambiguous_label_count, 1);
        assert_eq!(good.ambiguous_label_count, 0);
    }

    #[test]
    fn extra_dogleg_bends_and_micro_jogs_increase_bends_score() {
        let g = make_graph(2, vec![(0, 1, "")], Vec::new());
        let l = make_layout(
            &[(0.0, 0.0, 80.0, 40.0), (260.0, 0.0, 80.0, 40.0)],
            Vec::new(),
        );
        let bounds = Rect::new(-100.0, -100.0, 340.0, 100.0);

        let straight = vec![make_routed(
            0,
            Side::Right,
            Side::Left,
            true,
            vec![(40.0, 0.0), (220.0, 0.0)],
        )];
        let zigzag = vec![make_routed(
            0,
            Side::Right,
            Side::Left,
            true,
            vec![
                (40.0, 0.0),
                (90.0, 0.0),
                (90.0, 12.0),
                (105.0, 12.0),
                (105.0, -10.0),
                (120.0, -10.0),
                (120.0, 0.0),
                (220.0, 0.0),
            ],
        )];

        let r_straight = analyze_cognitive_load(&g, &l, &straight, &[], &bounds);
        let r_zigzag = analyze_cognitive_load(&g, &l, &zigzag, &[], &bounds);
        assert!(
            r_zigzag.bends > r_straight.bends,
            "expected zigzag bends {} > straight bends {}",
            r_zigzag.bends,
            r_straight.bends
        );
        assert!(r_zigzag.total_bends >= 6);
        assert!(r_zigzag.micro_jog_count >= 3);
        assert_eq!(r_straight.micro_jog_count, 0);
    }

    #[test]
    fn u_turn_scores_strictly_worse_than_z_step() {
        let g = make_graph(2, vec![(0, 1, "")], Vec::new());
        let l = make_layout(
            &[(0.0, 0.0, 80.0, 40.0), (260.0, 0.0, 80.0, 40.0)],
            Vec::new(),
        );
        let bounds = Rect::new(-100.0, -140.0, 340.0, 140.0);

        // +90° then +90° (same rotational direction = 180° U-hook reversal)
        let u_turn = vec![make_routed(
            0,
            Side::Right,
            Side::Right,
            true,
            vec![(40.0, 0.0), (140.0, 0.0), (140.0, 60.0), (40.0, 60.0)],
        )];
        // +90° then -90° (opposite rotational direction = S/Z step)
        let z_step = vec![make_routed(
            0,
            Side::Right,
            Side::Left,
            true,
            vec![(40.0, 0.0), (140.0, 0.0), (140.0, 60.0), (240.0, 60.0)],
        )];

        let r_u = analyze_cognitive_load(&g, &l, &u_turn, &[], &bounds);
        let r_z = analyze_cognitive_load(&g, &l, &z_step, &[], &bounds);
        assert_eq!(r_u.total_bends, 2);
        assert_eq!(r_z.total_bends, 2);
        assert_eq!(r_u.u_turn_count, 1);
        assert_eq!(r_z.u_turn_count, 0);
        assert!(
            r_u.bends > r_z.bends,
            "expected U-turn bends {} > Z-step bends {}",
            r_u.bends,
            r_z.bends
        );
        let p_u = route_cognitive_penalty(260.0, 0, 2, 1, 0.0, 0.0, 0.0, 0.0, 0, true);
        let p_z = route_cognitive_penalty(260.0, 0, 2, 0, 0.0, 0.0, 0.0, 0.0, 0, true);
        assert!((p_u - p_z - 220.0).abs() < 1e-3);
    }

    #[test]
    fn superlinear_concentrated_bends_score_worse_than_balanced() {
        let g = make_graph(4, vec![(0, 1, ""), (2, 3, "")], Vec::new());
        let l = make_layout(
            &[
                (0.0, 0.0, 80.0, 40.0),
                (300.0, 0.0, 80.0, 40.0),
                (0.0, 160.0, 80.0, 40.0),
                (300.0, 160.0, 80.0, 40.0),
            ],
            Vec::new(),
        );
        let bounds = Rect::new(-100.0, -100.0, 380.0, 280.0);

        // [6 bends (monotonic staircase -> 0 U-turns), 0 bends]
        let skewed = vec![
            make_routed(
                0,
                Side::Right,
                Side::Left,
                true,
                vec![
                    (40.0, 0.0),
                    (80.0, 0.0),
                    (80.0, 30.0),
                    (120.0, 30.0),
                    (120.0, 60.0),
                    (160.0, 60.0),
                    (160.0, 90.0),
                    (260.0, 90.0),
                ],
            ),
            make_routed(1, Side::Right, Side::Left, true, vec![(40.0, 160.0), (260.0, 160.0)]),
        ];
        // [3 bends (monotonic staircase -> 0 U-turns), 3 bends] — same total 6 bends, 0 U-turns
        let balanced = vec![
            make_routed(
                0,
                Side::Right,
                Side::Left,
                true,
                vec![
                    (40.0, 0.0),
                    (100.0, 0.0),
                    (100.0, 30.0),
                    (180.0, 30.0),
                    (180.0, 60.0),
                ],
            ),
            make_routed(
                1,
                Side::Right,
                Side::Left,
                true,
                vec![
                    (40.0, 160.0),
                    (100.0, 160.0),
                    (100.0, 190.0),
                    (180.0, 190.0),
                    (180.0, 220.0),
                ],
            ),
        ];

        let r_skew = analyze_cognitive_load(&g, &l, &skewed, &[], &bounds);
        let r_bal = analyze_cognitive_load(&g, &l, &balanced, &[], &bounds);
        assert_eq!(r_skew.total_bends, 6);
        assert_eq!(r_bal.total_bends, 6);
        assert_eq!(r_skew.u_turn_count, 0);
        assert_eq!(r_bal.u_turn_count, 0);
        assert!(
            r_skew.superlinear_bend_penalty > r_bal.superlinear_bend_penalty,
            "expected skewed superlinear {} > balanced {}",
            r_skew.superlinear_bend_penalty,
            r_bal.superlinear_bend_penalty
        );
        assert!(
            r_skew.bends > r_bal.bends,
            "expected skewed bends {} > balanced bends {}",
            r_skew.bends,
            r_bal.bends
        );
    }
}
