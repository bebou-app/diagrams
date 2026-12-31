//! Obstacle-aware edge router for 90° Orthogonal Step and Smooth Curved modes.
//!
//! Guarantees:
//! - Sorted port distribution along node faces (zero stacked stubs)
//! - Direction-preserving collinear simplification (zero 180° foldback through own nodes)
//! - Corridor-filtered Hanan-grid bend-penalized A* with exact stub preservation,
//!   header avoidance, and safe cluster-based parallel bus nudging
//! - Canonical-normal opposing curved separation, outward-clamped cubic handles,
//!   and smooth C1 spline fallback over obstacle-free A* when dense clusters block single arches

use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashMap};
use crate::ir::{FlowAxis, GraphIR, LayoutConfig, Rect, RoutingMode};
use crate::layout::LayoutState;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Right = 0,
    Left = 1,
    Bottom = 2,
    Top = 3,
}

impl Side {
    #[inline]
    pub fn normal(self) -> (f32, f32) {
        match self {
            Side::Right => (1.0, 0.0),
            Side::Left => (-1.0, 0.0),
            Side::Bottom => (0.0, 1.0),
            Side::Top => (0.0, -1.0),
        }
    }

    #[inline]
    pub fn is_horizontal(self) -> bool {
        matches!(self, Side::Left | Side::Right)
    }
}

#[derive(Debug, Clone)]
pub struct RoutedEdge {
    pub edge_idx: usize,
    pub s_side: Side,
    pub t_side: Side,
    /// True = 90° orthogonal rounded polyline; False = smooth cubic spline chain
    pub is_ortho: bool,
    /// Render control points:
    /// - Ortho: corner vertices `[p0, p1, ..., pn]`
    /// - Curved: cubic chain `[p0, c1, c2, p3, ...]` (length = 1 + 3*k)
    pub control_pts: Vec<(f32, f32)>,
    /// Arc-length sampled polyline (used for label search & geometric invariant tests)
    pub samples: Vec<(f32, f32)>,
    pub cum_len: Vec<f32>,
    pub total_len: f32,
    pub bounds: Rect,
    pub start_angle: f32,
    pub end_angle: f32,
}

impl RoutedEdge {
    /// Sample point and unit tangent at normalized arc-length `t in [0, 1]`.
    pub fn sample_at(&self, t: f32) -> ((f32, f32), (f32, f32)) {
        if self.samples.len() < 2 || self.total_len <= 1e-4 {
            let p = self.samples.first().copied().unwrap_or((0.0, 0.0));
            return (p, (1.0, 0.0));
        }
        let target = t.clamp(0.0, 1.0) * self.total_len;
        let idx = match self
            .cum_len
            .binary_search_by(|v| v.partial_cmp(&target).unwrap_or(Ordering::Equal))
        {
            Ok(i) => i.min(self.samples.len() - 2),
            Err(i) => i.saturating_sub(1).min(self.samples.len() - 2),
        };
        let l0 = self.cum_len[idx];
        let l1 = self.cum_len[idx + 1];
        let seg_len = (l1 - l0).max(1e-4);
        let frac = ((target - l0) / seg_len).clamp(0.0, 1.0);
        let a = self.samples[idx];
        let b = self.samples[idx + 1];
        let px = a.0 + (b.0 - a.0) * frac;
        let py = a.1 + (b.1 - a.1) * frac;
        let dx = b.0 - a.0;
        let dy = b.1 - a.1;
        let d = (dx * dx + dy * dy).sqrt().max(1e-4);
        ((px, py), (dx / d, dy / d))
    }

    /// Find closest sample point on this edge to `(x, y)` (for short, truthful label leaders).
    pub fn nearest_point(&self, x: f32, y: f32) -> (f32, f32) {
        let mut best = self.samples.first().copied().unwrap_or((x, y));
        let mut best_d2 = f32::INFINITY;
        for w in self.samples.windows(2) {
            let ax = w[0].0;
            let ay = w[0].1;
            let abx = w[1].0 - ax;
            let aby = w[1].1 - ay;
            let len2 = abx * abx + aby * aby;
            let t = if len2 > 1e-5 {
                (((x - ax) * abx + (y - ay) * aby) / len2).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let px = ax + abx * t;
            let py = ay + aby * t;
            let d2 = (x - px) * (x - px) + (y - py) * (y - py);
            if d2 < best_d2 {
                best_d2 = d2;
                best = (px, py);
            }
        }
        best
    }
}

#[derive(Debug, Clone, Default)]
pub struct RoutingMemory {
    edge_count: usize,
    node_count: usize,
    sides: Vec<Option<(Side, Side)>>,
    order: Vec<usize>,
    ortho_pts: Vec<Vec<(f32, f32)>>,
    ortho_used_fast: Vec<Option<bool>>,
    curve_off: Vec<Option<(f32, bool)>>,
    curve_sign: Vec<f32>,
    face_orders: Vec<[Vec<usize>; 4]>,
}

impl RoutingMemory {
    pub fn clear(&mut self) {
        self.edge_count = 0;
        self.node_count = 0;
        self.sides.clear();
        self.order.clear();
        self.ortho_pts.clear();
        self.ortho_used_fast.clear();
        self.curve_off.clear();
        self.curve_sign.clear();
        self.face_orders.clear();
    }

    fn ensure_dims(&mut self, n: usize, m: usize) {
        if self.edge_count != m || self.node_count != n {
            self.clear();
            self.edge_count = m;
            self.node_count = n;
            self.sides.resize(m, None);
            self.order = (0..m).collect();
            self.ortho_pts.resize(m, Vec::new());
            self.ortho_used_fast.resize(m, None);
            self.curve_off.resize(m, None);
            self.curve_sign.resize(m, 0.0);
            self.face_orders = vec![[Vec::new(), Vec::new(), Vec::new(), Vec::new()]; n];
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct SegRecord {
    ei: usize,
    ax: f32,
    ay: f32,
    bx: f32,
    by: f32,
    horiz: bool,
}

/// Shared hard stub guard: ensures every bent orthogonal edge (`pts.len() >= 3`) exits and enters
/// its ports cleanly along the exact face normal for at least `min_stub` px before bending.
#[inline]
fn ortho_stubs_ok(pts: &[(f32, f32)], s_side: Side, t_side: Side, min_stub: f32) -> bool {
    if pts.len() < 3 {
        return true;
    }
    let (snx, sny) = s_side.normal();
    let (tnx, tny) = t_side.normal();
    let d0x = pts[1].0 - pts[0].0;
    let d0y = pts[1].1 - pts[0].1;
    if d0x * snx + d0y * sny < min_stub || (d0x * sny - d0y * snx).abs() > 0.75 {
        return false;
    }
    let last = pts.len() - 1;
    let dnx = pts[last - 1].0 - pts[last].0;
    let dny = pts[last - 1].1 - pts[last].1;
    dnx * tnx + dny * tny >= min_stub && (dnx * tny - dny * tnx).abs() <= 0.75
}

/// Total orthogonal segment length running parallel within `< thresh` px of any group border stroke.
fn ortho_path_border_hug_len(pts: &[(f32, f32)], group_boxes: &[Rect], thresh: f32) -> f32 {
    if pts.len() < 2 || group_boxes.is_empty() {
        return 0.0;
    }
    let mut hug = 0.0f32;
    for w in pts.windows(2) {
        let (ax, ay) = w[0];
        let (bx, by) = w[1];
        let horiz = (ay - by).abs() < 1.5;
        let vert = (ax - bx).abs() < 1.5;
        if !horiz && !vert {
            continue;
        }
        for gb in group_boxes {
            if gb.width() <= 0.0 || gb.height() <= 0.0 {
                continue;
            }
            if horiz {
                let d = (ay - gb.min_y).abs().min((ay - gb.max_y).abs());
                if d < thresh {
                    let ov = ax.max(bx).min(gb.max_x) - ax.min(bx).max(gb.min_x);
                    if ov > 0.0 {
                        hug += ov;
                    }
                }
            } else {
                let d = (ax - gb.min_x).abs().min((ax - gb.max_x).abs());
                if d < thresh {
                    let ov = ay.max(by).min(gb.max_y) - ay.min(by).max(gb.min_y);
                    if ov > 0.0 {
                        hug += ov;
                    }
                }
            }
        }
    }
    hug
}

/// Count excess digon crossings (`Σ max(0, hits[oei] - 1)`) induced by `pts` against `used`.
fn count_digon_excess_for_path(pts: &[(f32, f32)], used: &[SegRecord]) -> usize {
    if pts.len() < 2 || used.is_empty() {
        return 0;
    }
    let mut hits: Vec<(usize, usize)> = Vec::new();
    for w in pts.windows(2) {
        let ax = w[0].0;
        let ay = w[0].1;
        let bx = w[1].0;
        let by = w[1].1;
        let horiz = (ay - by).abs() < 1.5;
        if horiz {
            let (x0, x1) = (ax.min(bx), ax.max(bx));
            for s in used {
                if s.horiz {
                    continue;
                }
                let (sy0, sy1) = (s.ay.min(s.by), s.ay.max(s.by));
                if s.ax > x0 + 3.0 && s.ax < x1 - 3.0 && ay > sy0 + 3.0 && ay < sy1 - 3.0 {
                    if let Some(entry) = hits.iter_mut().find(|(id, _)| *id == s.ei) {
                        entry.1 += 1;
                    } else {
                        hits.push((s.ei, 1));
                    }
                }
            }
        } else {
            let (y0, y1) = (ay.min(by), ay.max(by));
            for s in used {
                if !s.horiz {
                    continue;
                }
                let (sx0, sx1) = (s.ax.min(s.bx), s.ax.max(s.bx));
                if s.ay > y0 + 3.0 && s.ay < y1 - 3.0 && ax > sx0 + 3.0 && ax < sx1 - 3.0 {
                    if let Some(entry) = hits.iter_mut().find(|(id, _)| *id == s.ei) {
                        entry.1 += 1;
                    } else {
                        hits.push((s.ei, 1));
                    }
                }
            }
        }
    }
    hits.iter().map(|&(_, c)| c.saturating_sub(1)).sum()
}

/// Push edge indices crossed by segment `(ax, ay)-(bx, by)` into `out`.
fn collect_seg_crossed_edges(ax: f32, ay: f32, bx: f32, by: f32, used: &[SegRecord], out: &mut Vec<usize>) {
    out.clear();
    let horiz = (ay - by).abs() < 1.5;
    if horiz {
        let (x0, x1) = (ax.min(bx), ax.max(bx));
        for s in used {
            if s.horiz {
                continue;
            }
            let (sy0, sy1) = (s.ay.min(s.by), s.ay.max(s.by));
            if s.ax > x0 + 3.0 && s.ax < x1 - 3.0 && ay > sy0 + 3.0 && ay < sy1 - 3.0 {
                out.push(s.ei);
            }
        }
    } else {
        let (y0, y1) = (ay.min(by), ay.max(by));
        for s in used {
            if !s.horiz {
                continue;
            }
            let (sx0, sx1) = (s.ax.min(s.bx), s.ax.max(s.bx));
            if s.ay > y0 + 3.0 && s.ay < y1 - 3.0 && ax > sx0 + 3.0 && ax < sx1 - 3.0 {
                out.push(s.ei);
            }
        }
    }
}

/// Count `(double_crossing_pairs, total_crossings)` across all orthogonal edges.
fn count_ortho_digons_and_crossings(routed: &[RoutedEdge]) -> (usize, usize) {
    let mut digons = 0usize;
    let mut total = 0usize;
    for i in 0..routed.len() {
        if !routed[i].is_ortho || routed[i].control_pts.len() < 2 {
            continue;
        }
        for j in (i + 1)..routed.len() {
            if !routed[j].is_ortho || routed[j].control_pts.len() < 2 {
                continue;
            }
            let c = count_pair_ortho_crossings(&routed[i].control_pts, &routed[j].control_pts);
            total += c;
            if c >= 2 {
                digons += 1;
            }
        }
    }
    (digons, total)
}

fn count_pair_ortho_crossings(a_pts: &[(f32, f32)], b_pts: &[(f32, f32)]) -> usize {
    let mut c = 0usize;
    for wa in a_pts.windows(2) {
        let a_h = (wa[0].1 - wa[1].1).abs() < 1.5;
        let (ax0, ax1) = (wa[0].0.min(wa[1].0), wa[0].0.max(wa[1].0));
        let (ay0, ay1) = (wa[0].1.min(wa[1].1), wa[0].1.max(wa[1].1));
        for wb in b_pts.windows(2) {
            let b_h = (wb[0].1 - wb[1].1).abs() < 1.5;
            if a_h == b_h {
                continue;
            }
            if a_h {
                let (by0, by1) = (wb[0].1.min(wb[1].1), wb[0].1.max(wb[1].1));
                let bx = wb[0].0;
                if bx > ax0 + 3.0 && bx < ax1 - 3.0 && wa[0].1 > by0 + 3.0 && wa[0].1 < by1 - 3.0 {
                    c += 1;
                }
            } else {
                let (bx0, bx1) = (wb[0].0.min(wb[1].0), wb[0].0.max(wb[1].0));
                let by = wb[0].1;
                if wa[0].0 > bx0 + 3.0 && wa[0].0 < bx1 - 3.0 && by > ay0 + 3.0 && by < ay1 - 3.0 {
                    c += 1;
                }
            }
        }
    }
    c
}

pub fn route_all_edges(
    graph: &GraphIR,
    layout: &LayoutState,
    cfg: &LayoutConfig,
    mem: &mut RoutingMemory,
) -> Vec<RoutedEdge> {
    let m = graph.edges.len();
    if m == 0 {
        mem.clear();
        return Vec::new();
    }

    let n = graph.leaves.len();
    mem.ensure_dims(n, m);

    let node_rects: Vec<Rect> = (0..n).map(|i| layout.node_rect(i)).collect();
    let is_cold = mem.ortho_used_fast.iter().all(|x| x.is_none());
    let node_pad = if is_cold && cfg.routing == RoutingMode::Orthogonal { 14.0 } else { 11.0 };
    let fast_tight_pad = if is_cold && cfg.routing == RoutingMode::Orthogonal { 12.5 } else { 8.5 };
    let fast_loose_pad = if is_cold && cfg.routing == RoutingMode::Orthogonal { 16.0 } else { 13.5 };
    let astar_tight_pad = if is_cold && cfg.routing == RoutingMode::Orthogonal { 8.5 } else { 2.0 };
    let padded_nodes: Vec<Rect> = node_rects.iter().map(|r| r.expand(node_pad, node_pad)).collect();
    let fast_nodes_tight: Vec<Rect> = node_rects.iter().map(|r| r.expand(fast_tight_pad, fast_tight_pad)).collect();
    let fast_nodes_loose: Vec<Rect> = node_rects.iter().map(|r| r.expand(fast_loose_pad, fast_loose_pad)).collect();
    let astar_tight_nodes: Vec<Rect> = node_rects.iter().map(|r| r.expand(astar_tight_pad, astar_tight_pad)).collect();
    let header_tight: Vec<Rect> = layout.group_headers.clone();
    let header_loose: Vec<Rect> = layout
        .group_headers
        .iter()
        .map(|h| if h.width() > 0.0 { h.expand(6.0, 10.0) } else { *h })
        .collect();

    let mut g_min_x = f32::INFINITY;
    let mut g_max_x = f32::NEG_INFINITY;
    let mut g_min_y = f32::INFINITY;
    let mut g_max_y = f32::NEG_INFINITY;
    for r in &node_rects {
        g_min_x = g_min_x.min(r.min_x);
        g_max_x = g_max_x.max(r.max_x);
        g_min_y = g_min_y.min(r.min_y);
        g_max_y = g_max_y.max(r.max_y);
    }
    for gb in &layout.group_boxes {
        if gb.width() > 0.0 {
            g_min_x = g_min_x.min(gb.min_x);
            g_max_x = g_max_x.max(gb.max_x);
            g_min_y = g_min_y.min(gb.min_y);
            g_max_y = g_max_y.max(gb.max_y);
        }
    }
    let global_bounds = Rect::new(g_min_x, g_min_y, g_max_x, g_max_y);

    // First count pair multiplicity so opposing/parallel edges share canonical opposite faces
    let mut pair_counts: HashMap<(usize, usize), usize> = HashMap::new();
    let mut pair_idx = vec![0usize; m];
    for (ei, e) in graph.edges.iter().enumerate() {
        let key = (e.from.min(e.to), e.from.max(e.to));
        let cnt = pair_counts.entry(key).or_insert(0);
        pair_idx[ei] = *cnt;
        *cnt += 1;
    }

    // 1. Choose clean exit/entry sides with continuous clearance scoring, hub congestion
    //    balancing on large graphs or high-degree hubs (>= 8 incident edges), and temporal hysteresis
    let is_cold_sides = mem.sides.iter().all(|s| s.is_none());
    let mut node_deg = vec![0usize; n];
    for e in &graph.edges {
        node_deg[e.from] += 1;
        if e.to != e.from {
            node_deg[e.to] += 1;
        }
    }
    let max_node_deg = node_deg.iter().copied().max().unwrap_or(0);
    let balance_hubs =
        is_cold_sides && cfg.routing == RoutingMode::Orthogonal && (n > 20 || max_node_deg >= 8);
    let mut face_load = vec![[0usize; 4]; n];
    let mut edge_sides: Vec<(Side, Side, bool)> = Vec::with_capacity(m);
    let mut residual_rank = vec![0usize; m];
    let mut left_res_cnt = 0usize;
    let mut right_res_cnt = 0usize;

    for (ei, e) in graph.edges.iter().enumerate() {
        let key = (e.from.min(e.to), e.from.max(e.to));
        let multi = pair_counts[&key];
        let prev_edge_sides = mem.sides[ei];
        let (s_side, t_side) = if multi > 1 && !e.is_residual && e.from != e.to {
            let canonical_prev = if e.from == key.0 {
                prev_edge_sides
            } else {
                prev_edge_sides.map(|(ps, pt)| (pt, ps))
            };
            let (ca, cb) = choose_sides(
                key.0,
                key.1,
                false,
                cfg.flow_axis,
                &node_rects,
                &layout.group_headers,
                global_bounds,
                canonical_prev,
                if balance_hubs { Some((face_load[key.0], face_load[key.1])) } else { None },
            );
            if e.from == key.0 { (ca, cb) } else { (cb, ca) }
        } else {
            choose_sides(
                e.from,
                e.to,
                e.is_residual,
                cfg.flow_axis,
                &node_rects,
                &layout.group_headers,
                global_bounds,
                prev_edge_sides,
                if balance_hubs { Some((face_load[e.from], face_load[e.to])) } else { None },
            )
        };
        if balance_hubs {
            face_load[e.from][s_side as usize] += 1;
            face_load[e.to][t_side as usize] += 1;
        }
        mem.sides[ei] = Some((s_side, t_side));
        if e.is_residual {
            if matches!(s_side, Side::Left | Side::Top) {
                residual_rank[ei] = left_res_cnt;
                left_res_cnt += 1;
            } else {
                residual_rank[ei] = right_res_cnt;
                right_res_cnt += 1;
            }
        }
        edge_sides.push((s_side, t_side, e.is_residual));
    }

    // 2. Spread ports cleanly along each node face, sorted by polar ray angle to partner
    //    (prevents steeper close rays from crossing shallower distant rays on the same face!)
    //    with slot hysteresis. For parallel/opposing multi-edges between the same node pair,
    //    tie-break along the canonical arch normal so port order matches curve arch order.
    let mut face_slots: Vec<[Vec<(usize, bool, f32)>; 4]> =
        vec![[Vec::new(), Vec::new(), Vec::new(), Vec::new()]; n];
    for (ei, e) in graph.edges.iter().enumerate() {
        let (ss, ts, _) = edge_sides[ei];
        let su = node_rects[e.from];
        let tv = node_rects[e.to];
        let key = (e.from.min(e.to), e.from.max(e.to));
        let multi = pair_counts[&key];
        let (s_tie, t_tie) = if multi > 1 && e.from != e.to {
            let pidx = pair_idx[ei];
            let lane = pidx as f32 - (multi - 1) as f32 * 0.5;
            let (ca, cb) = if e.from < e.to {
                ((su.cx(), su.cy()), (tv.cx(), tv.cy()))
            } else {
                ((tv.cx(), tv.cy()), (su.cx(), su.cy()))
            };
            let cdx = cb.0 - ca.0;
            let cdy = cb.1 - ca.1;
            let d = (cdx * cdx + cdy * cdy).sqrt().max(1.0);
            let nx = -cdy / d;
            let ny = cdx / d;
            let s_off = lane * if ss.is_horizontal() { ny } else { nx } * 18.0;
            let t_off = lane * if ts.is_horizontal() { ny } else { nx } * 18.0;
            (s_off, t_off)
        } else {
            (0.0, 0.0)
        };
        let s_key = face_port_sort_key(su, tv, ss) + s_tie;
        let t_key = face_port_sort_key(tv, su, ts) + t_tie;
        face_slots[e.from][ss as usize].push((ei, true, s_key));
        face_slots[e.to][ts as usize].push((ei, false, t_key));
    }

    let mut start_ports = vec![(0.0f32, 0.0f32); m];
    let mut end_ports = vec![(0.0f32, 0.0f32); m];
    let mut start_stub_len = vec![22.0f32; m];
    let mut end_stub_len = vec![22.0f32; m];

    for ni in 0..n {
        let r = node_rects[ni];
        for side_i in 0..4 {
            let slots = &mut face_slots[ni][side_i];
            if slots.is_empty() {
                mem.face_orders[ni][side_i].clear();
                continue;
            }
            stabilize_face_slots(slots, &mem.face_orders[ni][side_i], 14.0);
            mem.face_orders[ni][side_i].clear();
            for &(ei, _, _) in slots.iter() {
                mem.face_orders[ni][side_i].push(ei);
            }

            let count = slots.len();
            let span = if count <= 1 {
                0.0
            } else if is_cold && cfg.routing == RoutingMode::Orthogonal {
                if count == 2 {
                    0.42
                } else if count == 3 {
                    0.68
                } else {
                    0.80
                }
            } else if count >= 5 {
                0.80
            } else {
                0.68f32.min(0.28 * (count - 1) as f32)
            };
            // Direction-aware concentric PCB stub nesting for Orthogonal mode; compact stubs for Curved fallback.
            let neg_cnt = slots.iter().take_while(|&&(_, _, key)| key < 0.0).count();
            let pos_cnt = count.saturating_sub(neg_cnt);
            let max_depth = neg_cnt.saturating_sub(1).max(pos_cnt.saturating_sub(1));
            let stub_step = if max_depth == 0 {
                0.0
            } else if is_cold && cfg.routing == RoutingMode::Orthogonal {
                (30.0 / max_depth as f32).min(10.0)
            } else {
                (18.0 / max_depth as f32).min(4.5)
            };
            let max_center_dist = (count.saturating_sub(1) as f32) * 0.5;
            for (rank, &(ei, is_src, _)) in slots.iter().enumerate() {
                let frac = if count == 1 {
                    0.0
                } else {
                    -span * 0.5 + span * (rank as f32 / (count - 1) as f32)
                };
                let stub = if cfg.routing == RoutingMode::Orthogonal {
                    let depth = if rank < neg_cnt {
                        rank
                    } else {
                        count - 1 - rank
                    };
                    let base = if is_cold { 22.0 } else { 18.0 };
                    base + depth as f32 * stub_step
                } else {
                    let center_dist = (rank as f32 - max_center_dist).abs();
                    14.0 + (max_center_dist - center_dist).min(2.0) * 3.0
                };
                let pt = match side_i {
                    0 => (r.max_x, r.cy() + frac * r.height()), // Right
                    1 => (r.min_x, r.cy() + frac * r.height()), // Left
                    2 => (r.cx() + frac * r.width(), r.max_y),  // Bottom
                    _ => (r.cx() + frac * r.width(), r.min_y),  // Top
                };
                if is_src {
                    start_ports[ei] = pt;
                    start_stub_len[ei] = stub;
                } else {
                    end_ports[ei] = pt;
                    end_stub_len[ei] = stub;
                }
            }
        }
    }

    // 3. Route short edges first, long cross-zone edges second (with hysteresis so equal-length edges never swap)
    let has_nested_groups = graph.groups.iter().any(|g| !g.child_groups.is_empty());
    let rich_compound = has_nested_groups && n > 24;
    let chord_lens: Vec<f32> = (0..m)
        .map(|ei| dist2(start_ports[ei], end_ports[ei]).sqrt())
        .collect();
    let mut order: Vec<usize> = (0..m).collect();
    stabilize_index_order(&mut order, &chord_lens, &mem.order, 24.0);
    mem.order = order.clone();

    let mut routed: Vec<Option<RoutedEdge>> = vec![None; m];
    let mut used_segs: Vec<SegRecord> = Vec::with_capacity(m * 4);
    let free_face_cap = if balance_hubs { 4usize } else { 6usize };

    for ei in order {
        let e = &graph.edges[ei];
        let (s_side, t_side, residual) = edge_sides[ei];
        let sp = start_ports[ei];
        let tp = end_ports[ei];
        let key = (e.from.min(e.to), e.from.max(e.to));
        let multi = pair_counts[&key];
        let pidx = pair_idx[ei];

        let re = match cfg.routing {
            RoutingMode::Orthogonal => {
                let fast_nodes = match mem.ortho_used_fast[ei] {
                    Some(true) => &fast_nodes_tight,
                    Some(false) => &fast_nodes_loose,
                    None => &padded_nodes,
                };
                let header_checks = match mem.ortho_used_fast[ei] {
                    Some(true) => &header_tight,
                    Some(false) => &header_loose,
                    None => &layout.group_headers,
                };
                let foreign_groups: Vec<Rect> = if (is_cold || rich_compound) && n > 24 && !graph.groups.is_empty() {
                    graph
                        .groups
                        .iter()
                        .enumerate()
                        .filter(|&(gi, grp)| {
                            layout.group_boxes[gi].width() > 0.0
                                && !grp.all_leaves.contains(&e.from)
                                && !grp.all_leaves.contains(&e.to)
                        })
                        .map(|(gi, _)| layout.group_boxes[gi])
                        .collect()
                } else {
                    Vec::new()
                };
                let cw = if is_cold && rich_compound {
                    1100.0
                } else if is_cold {
                    900.0
                } else {
                    165.0
                };
                let (re, used_fast) = route_orthogonal_edge(
                    ei,
                    e.from,
                    e.to,
                    sp,
                    tp,
                    s_side,
                    t_side,
                    start_stub_len[ei],
                    end_stub_len[ei],
                    residual,
                    residual_rank[ei],
                    &node_rects,
                    &padded_nodes,
                    fast_nodes,
                    &astar_tight_nodes,
                    &layout.group_boxes,
                    &foreign_groups,
                    &layout.group_headers,
                    header_checks,
                    global_bounds,
                    &mut used_segs,
                    &mem.ortho_pts[ei],
                    cw,
                    is_cold && rich_compound,
                );
                mem.ortho_pts[ei] = re.control_pts.clone();
                mem.ortho_used_fast[ei] = Some(used_fast);
                re
            }
            RoutingMode::Curved => {
                let arch_nodes = match mem.curve_off[ei] {
                    Some((_, true)) => &fast_nodes_tight,
                    Some((_, false)) => &fast_nodes_loose,
                    None => &padded_nodes,
                };
                let (re, chosen_off, used_arch, astar_pts) = route_curved_edge(
                    ei,
                    e.from,
                    e.to,
                    sp,
                    tp,
                    s_side,
                    t_side,
                    start_stub_len[ei],
                    end_stub_len[ei],
                    residual,
                    residual_rank[ei],
                    pidx,
                    multi,
                    &node_rects,
                    &padded_nodes,
                    arch_nodes,
                    &fast_nodes_loose,
                    &astar_tight_nodes,
                    &layout.group_boxes,
                    &layout.group_headers,
                    global_bounds,
                    &mut used_segs,
                    &routed,
                    &graph.edges,
                    mem.curve_off[ei],
                    mem.curve_sign[ei],
                    &mem.ortho_pts[ei],
                );
                mem.curve_off[ei] = Some((chosen_off, used_arch));
                if used_arch && chosen_off.abs() > 6.0 {
                    mem.curve_sign[ei] = chosen_off.signum();
                } else if !used_arch && !re.samples.is_empty() {
                    let (ca, cb) = if e.from < e.to { (sp, tp) } else { (tp, sp) };
                    let cdx = cb.0 - ca.0;
                    let cdy = cb.1 - ca.1;
                    let (mid, _) = re.sample_at(0.5);
                    let cross = (mid.0 - ca.0) * cdy - (mid.1 - ca.1) * cdx;
                    // Sign along canonical normal (-cdy, cdx) is dot((mid - ca), (-cdy, cdx)) = -cross
                    if cross.abs() > 1e-2 {
                        mem.curve_sign[ei] = if -cross >= 0.0 { 1.0 } else { -1.0 };
                    }
                }
                if let Some(pts) = astar_pts {
                    mem.ortho_pts[ei] = pts;
                } else if used_arch && !re.samples.is_empty() {
                    // Seed an orthogonal corridor guide at the current arch apex so falling back to A*
                    // stays on the same side of intermediate obstacles instead of flipping 180px across!
                    let (mid, _) = re.sample_at(0.5);
                    mem.ortho_pts[ei] = if (tp.0 - sp.0).abs() >= (tp.1 - sp.1).abs() {
                        vec![sp, (sp.0, mid.1), (tp.0, mid.1), tp]
                    } else {
                        vec![sp, (mid.0, sp.1), (mid.0, tp.1), tp]
                    };
                } else {
                    mem.ortho_pts[ei].clear();
                }
                re
            }
        };
        routed[ei] = Some(re);
    }

    let mut out: Vec<RoutedEdge> = routed.into_iter().map(|r| r.unwrap()).collect();

    // 3b. Cold multi-face L-shape & U-turn re-siding pass:
    //     Upgrades 2+ bend Z-steps and 4–6 bend U-hooks to clean 0/1/2-bend routes on alternative
    //     unblocked faces (respecting the `<= 4` ports/face hub cap) without adding crossings!
    if is_cold && cfg.routing == RoutingMode::Orthogonal && m <= 100 && balance_hubs && cfg.flow_axis != FlowAxis::TopToBottom {
        let is_compound = !graph.groups.is_empty();
        let reside_face_cap = if balance_hubs { 4usize } else { usize::MAX };
        // Rebuild exact live face loads from current `edge_sides`.
        let mut live_loads = vec![[0usize; 4]; n];
        for (ei, e) in graph.edges.iter().enumerate() {
            let (ss, ts, _) = edge_sides[ei];
            live_loads[e.from][ss as usize] += 1;
            live_loads[e.to][ts as usize] += 1;
        }
        let pick_free_port = |node: usize, side: Side, skip_ei: usize, out_slice: &[RoutedEdge], sides_slice: &[(Side, Side, bool)]| -> (f32, f32) {
            let r = node_rects[node];
            let mut occupied: Vec<f32> = Vec::new();
            for (oei, oe) in graph.edges.iter().enumerate() {
                if oei == skip_ei {
                    continue;
                }
                let (oss, ots, _) = sides_slice[oei];
                if oe.from == node && oss == side {
                    if let Some(p) = out_slice[oei].control_pts.first() {
                        occupied.push(if side.is_horizontal() { p.1 } else { p.0 });
                    }
                }
                if oe.to == node && ots == side {
                    if let Some(p) = out_slice[oei].control_pts.last() {
                        occupied.push(if side.is_horizontal() { p.1 } else { p.0 });
                    }
                }
            }
            let (lo, hi, center) = if side.is_horizontal() {
                (r.min_y + 0.16 * r.height(), r.max_y - 0.16 * r.height(), r.cy())
            } else {
                (r.min_x + 0.16 * r.width(), r.max_x - 0.16 * r.width(), r.cx())
            };
            let coord = if occupied.is_empty() {
                center
            } else {
                let mut best_c = center;
                let mut best_min_d = -1.0f32;
                for step in 0..=10 {
                    let frac = step as f32 / 10.0;
                    let c = lo + (hi - lo) * frac;
                    let md = occupied
                        .iter()
                        .map(|&o| (c - o).abs())
                        .fold(f32::INFINITY, f32::min);
                    if md > best_min_d + 0.5 || ((md - best_min_d).abs() <= 0.5 && (c - center).abs() < (best_c - center).abs()) {
                        best_min_d = md;
                        best_c = c;
                    }
                }
                if best_min_d < 14.0 {
                    return (f32::NAN, f32::NAN);
                }
                best_c
            };
            match side {
                Side::Right => (r.max_x, coord),
                Side::Left => (r.min_x, coord),
                Side::Bottom => (coord, r.max_y),
                Side::Top => (coord, r.min_y),
            }
        };

        let mut cand_edges: Vec<(usize, usize, usize)> = (0..m)
            .filter_map(|ei| {
                if !out[ei].is_ortho || graph.edges[ei].is_residual {
                    return None;
                }
                let b = out[ei].control_pts.len().saturating_sub(2);
                let u = crate::cognitive::count_ortho_u_turns(&out[ei].control_pts);
                if b >= 2 || u >= 1 {
                    Some((u, b, ei))
                } else {
                    None
                }
            })
            .collect();
        // Process worst U-turns and highest-bend edges first.
        cand_edges.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)).then_with(|| a.2.cmp(&b.2)));

        let all_sides = [Side::Right, Side::Left, Side::Bottom, Side::Top];
        let hdr_check = &layout.group_headers;
        let collin_tol_reside = if rich_compound { 14.0 } else { 10.0 };
        for _ in 0..3 {
            let mut any_resided = false;
            for &(_, _, ei) in &cand_edges {
                let e = &graph.edges[ei];
                let (cur_s, cur_t, residual) = edge_sides[ei];
                if residual || e.from == e.to {
                    continue;
                }
                let cur_pts = &out[ei].control_pts;
                let cur_bends = cur_pts.len().saturating_sub(2);
                if cur_bends <= 1 {
                    continue;
                }
                let cur_uturns = crate::cognitive::count_ortho_u_turns(cur_pts);
                let cur_cross = count_ortho_trial_crossings(ei, cur_pts, &out);
                let cur_len = out[ei].total_len;

                let mut best: Option<(usize, usize, usize, f32, Side, Side, (f32, f32), (f32, f32), Vec<(f32, f32)>)> = None;

                for &ss in &all_sides {
                    let u_load_after = live_loads[e.from][ss as usize] + usize::from(ss != cur_s);
                    if u_load_after > reside_face_cap && ss != cur_s {
                        continue;
                    }
                    let sp_c = if ss == cur_s {
                        start_ports[ei]
                    } else {
                        pick_free_port(e.from, ss, ei, &out, &edge_sides)
                    };
                    if !sp_c.0.is_finite() {
                        continue;
                    }
                    let (snx, sny) = ss.normal();
                    for &ts in &all_sides {
                        if ss == cur_s && ts == cur_t {
                            continue;
                        }
                        if ss == ts && cur_uturns == 0 {
                            continue;
                        }
                        let v_load_after = live_loads[e.to][ts as usize] + usize::from(ts != cur_t);
                        if v_load_after > reside_face_cap && ts != cur_t {
                            continue;
                        }
                        let tp_c = if ts == cur_t {
                            end_ports[ei]
                        } else {
                            pick_free_port(e.to, ts, ei, &out, &edge_sides)
                        };
                        if !tp_c.0.is_finite() {
                            continue;
                        }
                        let (tnx, tny) = ts.normal();

                        // 1. Test direct 0-bend straight & 1-bend L-shape candidates first (fast O(1)!).
                        let mut direct_cands: Vec<Vec<(f32, f32)>> = Vec::with_capacity(5);
                        if (sp_c.0 - tp_c.0).abs() < 1.5 || (sp_c.1 - tp_c.1).abs() < 1.5 {
                            direct_cands.push(vec![sp_c, tp_c]);
                        }
                        direct_cands.push(vec![sp_c, (tp_c.0, sp_c.1), tp_c]);
                        direct_cands.push(vec![sp_c, (sp_c.0, tp_c.1), tp_c]);
                        // Also test clean 2-bend Z-shapes ONLY when currently >= 3 bends or has a U-turn.
                        if cur_bends >= 3 || cur_uturns >= 1 {
                            let s_st = (sp_c.0 + snx * 22.0, sp_c.1 + sny * 22.0);
                            let t_st = (tp_c.0 + tnx * 22.0, tp_c.1 + tny * 22.0);
                            let mx = (s_st.0 + t_st.0) * 0.5;
                            let my = (s_st.1 + t_st.1) * 0.5;
                            direct_cands.push(vec![sp_c, s_st, (mx, s_st.1), (mx, t_st.1), t_st, tp_c]);
                            direct_cands.push(vec![sp_c, s_st, (s_st.0, my), (t_st.0, my), t_st, tp_c]);
                        }

                        for raw in direct_cands {
                            let pts = simplify_ortho(raw);
                            if pts.len() < 2 || !has_no_hairpin(&pts) {
                                continue;
                            }
                            let b_cnt = pts.len().saturating_sub(2);
                            let u_cnt = crate::cognitive::count_ortho_u_turns(&pts);
                            if u_cnt > cur_uturns {
                                continue;
                            }
                            if b_cnt > cur_bends || (b_cnt == cur_bends && u_cnt >= cur_uturns) {
                                continue;
                            }
                            // Strictly verify port departure & arrival normals & >= 22 px stubs match (ss, ts).
                            if !ortho_stubs_ok(&pts, ss, ts, 22.0) {
                                continue;
                            }
                            if pts.len() == 2 {
                                let d0x = pts[1].0 - pts[0].0;
                                let d0y = pts[1].1 - pts[0].1;
                                if d0x * snx + d0y * sny < 8.0 || (d0x * sny - d0y * snx).abs() > 1.0 {
                                    continue;
                                }
                                if -d0x * tnx - d0y * tny < 8.0 {
                                    continue;
                                }
                            }
                            if !ortho_path_clear(&pts, e.from, e.to, ss, ts, &node_rects, &fast_nodes_tight)
                                || path_hits_any_rect(&pts, hdr_check)
                                || ortho_trial_has_immovable_collinear_overlap(ei, &pts, &out, collin_tol_reside, true)
                            {
                                continue;
                            }
                            let t_cross = count_ortho_trial_crossings(ei, &pts, &out);
                            let t_len: f32 = pts
                                .windows(2)
                                .map(|w| (w[1].0 - w[0].0).abs() + (w[1].1 - w[0].1).abs())
                                .sum();
                            if t_cross > cur_cross || t_len > cur_len + 120.0 {
                                continue;
                            }
                            // Only accept 2->1 L-shape if it does NOT introduce extra crossings or U-turns.
                            let score_key = (b_cnt * 2 + u_cnt * 3, u_cnt, t_cross);
                            let better = best.as_ref().map_or(true, |&(bb, bu, bc, bl, _, _, _, _, _)| {
                                let best_key = (bb * 2 + bu * 3, bu, bc);
                                score_key < best_key || (score_key == best_key && t_len < bl)
                            });
                            if better {
                                best = Some((b_cnt, u_cnt, t_cross, t_len, ss, ts, sp_c, tp_c, pts));
                            }
                        }
                    }
                }

                // For stubborn >=4-bend or U-turn edges with no direct L/Z upgrade, try A* on
                // the top 4 perpendicular/forward unblocked alternate face pairs!
                if best.is_none() && (cur_bends >= 4 || cur_uturns >= 1) && m <= 90 {
                    let mut alt_pairs: Vec<(f32, Side, Side)> = Vec::new();
                    let ru = node_rects[e.from];
                    let rv = node_rects[e.to];
                    let dx = rv.cx() - ru.cx();
                    let dy = rv.cy() - ru.cy();
                    for &ss in &all_sides {
                        if live_loads[e.from][ss as usize] + usize::from(ss != cur_s) > reside_face_cap && ss != cur_s {
                            continue;
                        }
                        let (snx, sny) = ss.normal();
                        for &ts in &all_sides {
                            if (ss == cur_s && ts == cur_t)
                                || ss == ts
                                || (live_loads[e.to][ts as usize] + usize::from(ts != cur_t) > reside_face_cap && ts != cur_t)
                            {
                                continue;
                            }
                            let (tnx, tny) = ts.normal();
                            let align_score = dx * snx + dy * sny - (dx * tnx + dy * tny);
                            alt_pairs.push((align_score, ss, ts));
                        }
                    }
                    alt_pairs.sort_by(|a, b| b.0.total_cmp(&a.0));
                    let mut other_segs: Vec<SegRecord> = Vec::with_capacity(m * 4);
                    for (oei, r) in out.iter().enumerate() {
                        if oei != ei {
                            record_segments(oei, &r.control_pts, &mut other_segs);
                        }
                    }
                    let foreign_groups: Vec<Rect> = if !graph.groups.is_empty() {
                        graph
                            .groups
                            .iter()
                            .enumerate()
                            .filter(|&(gi, grp)| {
                                layout.group_boxes[gi].width() > 0.0
                                    && !grp.all_leaves.contains(&e.from)
                                    && !grp.all_leaves.contains(&e.to)
                            })
                            .map(|(gi, _)| layout.group_boxes[gi])
                            .collect()
                    } else {
                        Vec::new()
                    };
                    for &(_, ss, ts) in alt_pairs.iter().take(6) {
                        let sp_c = if ss == cur_s { start_ports[ei] } else { pick_free_port(e.from, ss, ei, &out, &edge_sides) };
                        let tp_c = if ts == cur_t { end_ports[ei] } else { pick_free_port(e.to, ts, ei, &out, &edge_sides) };
                        if !sp_c.0.is_finite() || !tp_c.0.is_finite() {
                            continue;
                        }
                        let (cand, _) = route_orthogonal_edge(
                            ei,
                            e.from,
                            e.to,
                            sp_c,
                            tp_c,
                            ss,
                            ts,
                            22.0,
                            22.0,
                            false,
                            0,
                            &node_rects,
                            &padded_nodes,
                            &padded_nodes,
                            &astar_tight_nodes,
                            &layout.group_boxes,
                            &foreign_groups,
                            &layout.group_headers,
                            &layout.group_headers,
                            global_bounds,
                            &mut other_segs.clone(),
                            &[],
                            if cur_uturns >= 2 || cur_bends >= 5 { 800.0 } else if is_compound { 1050.0 } else { 900.0 },
                            true,
                        );
                        let b_cnt = cand.control_pts.len().saturating_sub(2);
                        let u_cnt = crate::cognitive::count_ortho_u_turns(&cand.control_pts);
                        let t_cross = count_ortho_trial_crossings(ei, &cand.control_pts, &out);
                        let coil_win = (cur_uturns >= 3 && u_cnt + 2 <= cur_uturns && t_cross <= cur_cross + 1)
                            || (cur_bends >= 6 && b_cnt + 2 <= cur_bends && u_cnt <= cur_uturns && t_cross <= cur_cross + 1);
                        if (t_cross <= cur_cross
                            && u_cnt <= cur_uturns
                            && (b_cnt * 2 + u_cnt * 3 < cur_bends * 2 + cur_uturns * 3)
                            || coil_win)
                            && ortho_path_clear(&cand.control_pts, e.from, e.to, ss, ts, &node_rects, &node_rects)
                            && !path_hits_any_rect(&cand.control_pts, hdr_check)
                            && !ortho_trial_has_immovable_collinear_overlap(ei, &cand.control_pts, &out, collin_tol_reside, true)
                        {
                            let score_key = (b_cnt * 2 + u_cnt * 3, u_cnt, t_cross);
                            let better = best.as_ref().map_or(true, |&(bb, bu, bc, bl, _, _, _, _, _)| {
                                let best_key = (bb * 2 + bu * 3, bu, bc);
                                score_key < best_key || (score_key == best_key && cand.total_len < bl)
                            });
                            if better {
                                best = Some((b_cnt, u_cnt, t_cross, cand.total_len, ss, ts, sp_c, tp_c, cand.control_pts));
                            }
                        }
                    }
                }

                if let Some((_, _, _, _, ns, nt, nsp, ntp, npts)) = best {
                    live_loads[e.from][cur_s as usize] -= 1;
                    live_loads[e.to][cur_t as usize] -= 1;
                    live_loads[e.from][ns as usize] += 1;
                    live_loads[e.to][nt as usize] += 1;
                    edge_sides[ei] = (ns, nt, false);
                    mem.sides[ei] = Some((ns, nt));
                    start_ports[ei] = nsp;
                    end_ports[ei] = ntp;
                    mem.ortho_pts[ei] = npts.clone();
                    out[ei] = finalize_ortho(ei, ns, nt, npts);
                    any_resided = true;
                }
            }
            if !any_resided {
                break;
            }
        }
    }

    // 3c. Cognitive-guided cold orthogonal rip-up-and-reroute for bottleneck edges.
    //     Ranks edges by `cognitive::route_cognitive_penalty` (crossings + <18px crowding + border
    //     hugging + near-node + bends + micro-jogs) and accepts replacements ONLY when they strictly
    //     lower cognitive penalty without introducing node/header hits or collinear overlaps.
    if is_cold && cfg.routing == RoutingMode::Orthogonal && m <= 90 {
        let rr_passes = if rich_compound { 4 } else { 2 };
        let rr_cross_w = if rich_compound { 1100.0 } else { 950.0 };
        let collin_tol = if rich_compound { 15.0 } else { 11.0 };
        let is_compound = !graph.groups.is_empty();
        for _ in 0..rr_passes {
            let mut any_improved = false;
            let mut scores: Vec<(f32, usize)> = (0..m)
                .map(|ei| {
                    let p = ortho_edge_cog_penalty(
                        ei,
                        &out[ei].control_pts,
                        &out,
                        &graph.edges,
                        &node_rects,
                        &layout.group_boxes,
                        is_compound,
                    );
                    (p, ei)
                })
                .filter(|&(p, _)| p > 250.0)
                .collect();
            scores.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
            for (_, ei) in scores.into_iter().take(if rich_compound { 44 } else { 20 }) {
                let cur_pen = ortho_edge_cog_penalty(
                    ei,
                    &out[ei].control_pts,
                    &out,
                    &graph.edges,
                    &node_rects,
                    &layout.group_boxes,
                    is_compound,
                );
                let cur_cross = count_ortho_trial_crossings(ei, &out[ei].control_pts, &out);
                let cur_bends = out[ei].control_pts.len().saturating_sub(2);
                let cur_uturns = crate::cognitive::count_ortho_u_turns(&out[ei].control_pts);
                if cur_pen <= 250.0 && cur_cross == 0 && (!rich_compound || (cur_uturns == 0 && cur_bends <= 3)) {
                    continue;
                }
                let mut other_segs: Vec<SegRecord> = Vec::with_capacity(m * 4);
                for (oei, r) in out.iter().enumerate() {
                    if oei != ei {
                        record_segments(oei, &r.control_pts, &mut other_segs);
                    }
                }
                let e = &graph.edges[ei];
                let (s_side, t_side, residual) = edge_sides[ei];
                let foreign_groups: Vec<Rect> = if !graph.groups.is_empty() {
                    graph
                        .groups
                        .iter()
                        .enumerate()
                        .filter(|&(gi, grp)| {
                            layout.group_boxes[gi].width() > 0.0
                                && !grp.all_leaves.contains(&e.from)
                                && !grp.all_leaves.contains(&e.to)
                        })
                        .map(|(gi, _)| layout.group_boxes[gi])
                        .collect()
                } else {
                    Vec::new()
                };
                let (cand, used_fast) = route_orthogonal_edge(
                    ei,
                    e.from,
                    e.to,
                    start_ports[ei],
                    end_ports[ei],
                    s_side,
                    t_side,
                    start_stub_len[ei],
                    end_stub_len[ei],
                    residual,
                    residual_rank[ei],
                    &node_rects,
                    &padded_nodes,
                    &padded_nodes,
                    &astar_tight_nodes,
                    &layout.group_boxes,
                    &foreign_groups,
                    &layout.group_headers,
                    &layout.group_headers,
                    global_bounds,
                    &mut other_segs,
                    &[],
                    rr_cross_w,
                    true,
                );
                let new_cross = count_ortho_trial_crossings(ei, &cand.control_pts, &out);
                let new_pen = ortho_edge_cog_penalty(
                    ei,
                    &cand.control_pts,
                    &out,
                    &graph.edges,
                    &node_rects,
                    &layout.group_boxes,
                    is_compound,
                );
                let new_bends = cand.control_pts.len().saturating_sub(2);
                let new_uturns = crate::cognitive::count_ortho_u_turns(&cand.control_pts);
                let saved = cur_cross.saturating_sub(new_cross);
                let better = new_pen + 40.0 < cur_pen && new_cross <= cur_cross;
                let uturn_ok = !rich_compound
                    || new_uturns <= cur_uturns
                    || (saved >= 2 && new_uturns <= cur_uturns + 1);
                let bend_ok = !rich_compound || new_bends <= cur_bends + saved.min(2);
                let len_ok = !rich_compound
                    || cand.total_len <= out[ei].total_len * 1.45 + (saved as f32) * 160.0 + 120.0;
                if better
                    && uturn_ok
                    && bend_ok
                    && len_ok
                    && ortho_path_clear(&cand.control_pts, e.from, e.to, s_side, t_side, &node_rects, &node_rects)
                    && !path_hits_any_rect(&cand.control_pts, &layout.group_headers)
                    && !ortho_trial_has_immovable_collinear_overlap(ei, &cand.control_pts, &out, collin_tol, rich_compound)
                {
                    mem.ortho_pts[ei] = cand.control_pts.clone();
                    mem.ortho_used_fast[ei] = Some(used_fast);
                    out[ei] = cand;
                    any_improved = true;
                }
            }
            if !any_improved {
                break;
            }
        }
        // Final crossing-hotspot rip-up pass: strictly reduce worst crossings (`cross >= 3`) while keeping
        // zero collinear overlaps and bounded bends/length (fixes highway shortcuts like 11x crossers!).
        let hot_cross_w = 1400.0;
        let mut hot: Vec<(usize, usize)> = (0..m)
            .map(|ei| (count_ortho_trial_crossings(ei, &out[ei].control_pts, &out), ei))
            .filter(|&(c, _)| c >= 3)
            .collect();
        hot.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        for (_, ei) in hot.into_iter().take(if rich_compound { 18 } else { 12 }) {
            let cur_cross = count_ortho_trial_crossings(ei, &out[ei].control_pts, &out);
            if cur_cross < 3 {
                continue;
            }
            let mut other_segs: Vec<SegRecord> = Vec::with_capacity(m * 4);
            for (oei, r) in out.iter().enumerate() {
                if oei != ei {
                    record_segments(oei, &r.control_pts, &mut other_segs);
                }
            }
            let e = &graph.edges[ei];
            let (s_side, t_side, residual) = edge_sides[ei];
            let foreign_groups: Vec<Rect> = if !graph.groups.is_empty() {
                graph
                    .groups
                    .iter()
                    .enumerate()
                    .filter(|&(gi, grp)| {
                        layout.group_boxes[gi].width() > 0.0
                            && !grp.all_leaves.contains(&e.from)
                            && !grp.all_leaves.contains(&e.to)
                    })
                    .map(|(gi, _)| layout.group_boxes[gi])
                    .collect()
            } else {
                Vec::new()
            };
            let (cand, used_fast) = route_orthogonal_edge(
                ei,
                e.from,
                e.to,
                start_ports[ei],
                end_ports[ei],
                s_side,
                t_side,
                start_stub_len[ei],
                end_stub_len[ei],
                residual,
                residual_rank[ei],
                &node_rects,
                &padded_nodes,
                &padded_nodes,
                &astar_tight_nodes,
                &layout.group_boxes,
                &foreign_groups,
                &layout.group_headers,
                &layout.group_headers,
                global_bounds,
                &mut other_segs,
                &[],
                hot_cross_w,
                true,
            );
            let new_cross = count_ortho_trial_crossings(ei, &cand.control_pts, &out);
            let saved = cur_cross.saturating_sub(new_cross);
            let cur_bends = out[ei].control_pts.len().saturating_sub(2);
            let new_bends = cand.control_pts.len().saturating_sub(2);
            let cur_uturns = crate::cognitive::count_ortho_u_turns(&out[ei].control_pts);
            let new_uturns = crate::cognitive::count_ortho_u_turns(&cand.control_pts);
            let uturn_hot_ok = !rich_compound || new_uturns <= cur_uturns + usize::from(saved >= 2);
            let bend_hot_ok = if rich_compound {
                new_bends <= cur_bends + saved + 1
            } else {
                new_bends <= cur_bends + saved * 2 + 2
            };
            let hot_collin_tol = if rich_compound { 8.0 } else { 4.5 };
            if new_cross < cur_cross
                && uturn_hot_ok
                && bend_hot_ok
                && cand.total_len <= out[ei].total_len * 1.55 + (saved as f32) * 180.0 + 160.0
                && ortho_path_clear(&cand.control_pts, e.from, e.to, s_side, t_side, &node_rects, &node_rects)
                && !path_hits_any_rect(&cand.control_pts, &layout.group_headers)
                && !ortho_trial_has_immovable_collinear_overlap(ei, &cand.control_pts, &out, hot_collin_tol, true)
            {
                mem.ortho_pts[ei] = cand.control_pts.clone();
                mem.ortho_used_fast[ei] = Some(used_fast);
                out[ei] = cand;
            }
        }
    }

    // 3c. Cold orthogonal dogleg/bend collapse pass: replaces obstacle-free 3-segment U-turns &
    //     stepped staircases with shorter direct L-corners without introducing crossings, header hits,
    //     or port-direction reversals! Runs before bus nudging so step 4 fans any parallel tracks cleanly.
    if is_cold && cfg.routing == RoutingMode::Orthogonal && m <= 100 {
        collapse_ortho_doglegs(
            &mut out,
            &graph.edges,
            &edge_sides,
            &node_rects,
            &padded_nodes,
            &layout.group_headers,
            &mut mem.ortho_pts,
            if rich_compound { 15.0 } else { 11.0 },
            false,
        );
    }

    // 3d. Cold post-route perimeter port re-ordering, digon breaker, foreign-group avoidance &
    //     adjacent-swap pass, followed by direct facing-side upgrade & port sliding.
    if is_cold && cfg.routing == RoutingMode::Orthogonal && m >= 4 && m <= 100 {
        untangle_node_ports_and_digons(
            &mut out,
            &graph.edges,
            &graph.groups,
            &mut edge_sides,
            &mut start_ports,
            &mut end_ports,
            &node_rects,
            &padded_nodes,
            &astar_tight_nodes,
            &layout.group_boxes,
            &layout.group_headers,
            global_bounds,
            &mut mem.ortho_pts,
            &mut mem.sides,
            free_face_cap,
            rich_compound,
            cfg.flow_axis != FlowAxis::TopToBottom
                && (rich_compound || balance_hubs || cfg.flow_axis == FlowAxis::None),
        );
    }
    if is_cold && cfg.routing == RoutingMode::Orthogonal && m >= 1 && m <= 100 {
        upgrade_direct_facing_and_slide_ports(
            &mut out,
            &graph.edges,
            &mut edge_sides,
            &mut start_ports,
            &mut end_ports,
            &node_rects,
            &padded_nodes,
            &layout.group_boxes,
            &layout.group_headers,
            &mut mem.ortho_pts,
            &mut mem.sides,
            free_face_cap,
            10.0,
            cfg.flow_axis == FlowAxis::TopToBottom,
        );
    }

    // 4. Smooth cluster-based parallel bus nudging for Orthogonal mode (zero boundary snap!)
    if cfg.routing == RoutingMode::Orthogonal {
        nudge_parallel_ortho_clusters(
            &mut out,
            &graph.edges,
            &edge_sides,
            &node_rects,
            &padded_nodes,
            &layout.group_headers,
            is_cold,
        );
    }

    // 4a. Push cold orthogonal edges off group border strokes (`< 12 px` for `>= 20 px`).
    if is_cold && cfg.routing == RoutingMode::Orthogonal && m <= 100 && !layout.group_boxes.is_empty() {
        push_border_hugging_ortho_edges(
            &mut out,
            &graph.edges,
            &graph.groups,
            &mut edge_sides,
            &mut start_ports,
            &mut end_ports,
            &node_rects,
            &padded_nodes,
            &astar_tight_nodes,
            &layout.group_boxes,
            &layout.group_headers,
            global_bounds,
            &mut mem.ortho_pts,
            if rich_compound { 15.0 } else { 18.0 },
        );
    }

    // 4b. Post-nudge cold dogleg/micro-jog cleanup strictly preserving wide lane separation between ALL pairs.
    if is_cold && cfg.routing == RoutingMode::Orthogonal && m <= 100 {
        collapse_ortho_doglegs(
            &mut out,
            &graph.edges,
            &edge_sides,
            &node_rects,
            &padded_nodes,
            &layout.group_headers,
            &mut mem.ortho_pts,
            if rich_compound { 15.0 } else { 11.0 },
            true,
        );
        // Second relaxed-clearance pass (8.5px node pad) strictly collapses remaining U-hooks & >= 2-bend staircases.
        if rich_compound {
            collapse_ortho_doglegs(
                &mut out,
                &graph.edges,
                &edge_sides,
                &node_rects,
                &fast_nodes_tight,
                &layout.group_headers,
                &mut mem.ortho_pts,
                15.0,
                true,
            );
        }
        smooth_ortho_micro_jogs(
            &mut out,
            &graph.edges,
            &edge_sides,
            &node_rects,
            &padded_nodes,
            &layout.group_boxes,
            &layout.group_headers,
            &mut mem.ortho_pts,
            if rich_compound { 15.0 } else { 11.0 },
        );
        unweave_ortho_digons(
            &mut out,
            &graph.edges,
            &edge_sides,
            &node_rects,
            &padded_nodes,
            &layout.group_boxes,
            &layout.group_headers,
            &mut mem.ortho_pts,
            if rich_compound { 15.0 } else { 11.0 },
        );
        concentric_l_turn_swap_pass(
            &mut out,
            &graph.edges,
            &edge_sides,
            &mut start_ports,
            &mut end_ports,
            &node_rects,
            &padded_nodes,
            &layout.group_headers,
            &mut mem.ortho_pts,
            12.0,
        );
        upgrade_direct_facing_and_slide_ports(
            &mut out,
            &graph.edges,
            &mut edge_sides,
            &mut start_ports,
            &mut end_ports,
            &node_rects,
            &padded_nodes,
            &layout.group_boxes,
            &layout.group_headers,
            &mut mem.ortho_pts,
            &mut mem.sides,
            free_face_cap,
            15.0,
            cfg.flow_axis == FlowAxis::TopToBottom,
        );
    }

    out
}

fn two_ortho_collinear(p1: &[(f32, f32)], p2: &[(f32, f32)], tol: f32) -> bool {
    for wa in p1.windows(2) {
        let ah = (wa[0].1 - wa[1].1).abs() < 1.5;
        let (ax0, ax1) = (wa[0].0.min(wa[1].0), wa[0].0.max(wa[1].0));
        let (ay0, ay1) = (wa[0].1.min(wa[1].1), wa[0].1.max(wa[1].1));
        for wb in p2.windows(2) {
            let bh = (wb[0].1 - wb[1].1).abs() < 1.5;
            if ah != bh {
                continue;
            }
            if ah {
                if (wa[0].1 - wb[0].1).abs() < tol
                    && ax0 < wb[0].0.max(wb[1].0) - 4.0
                    && ax1 > wb[0].0.min(wb[1].0) + 4.0
                {
                    return true;
                }
            } else if (wa[0].0 - wb[0].0).abs() < tol
                && ay0 < wb[0].1.max(wb[1].1) - 4.0
                && ay1 > wb[0].1.min(wb[1].1) + 4.0
            {
                return true;
            }
        }
    }
    false
}

fn collin_excl_pair(
    skip_a: usize,
    skip_b: usize,
    trial: &[(f32, f32)],
    out_slice: &[RoutedEdge],
    tol: f32,
) -> bool {
    for (oei, r) in out_slice.iter().enumerate() {
        if oei == skip_a || oei == skip_b || !r.is_ortho || r.control_pts.len() < 2 {
            continue;
        }
        if two_ortho_collinear(trial, &r.control_pts, tol) {
            return true;
        }
    }
    false
}

/// Post-nudge cold concentric L-turn & direct-port swap pass: untangles crossing pairs sharing
/// `(node, side)` even after lane nudging separates their parallel tracks, strictly enforcing
/// `padded_nodes` (`14 px`) clearance, `>= 22 px` stubs, and wide collinear separation.
#[allow(clippy::too_many_arguments)]
fn concentric_l_turn_swap_pass(
    out: &mut [RoutedEdge],
    edges: &[crate::ir::EdgeIR],
    edge_sides: &[(Side, Side, bool)],
    start_ports: &mut [(f32, f32)],
    end_ports: &mut [(f32, f32)],
    node_rects: &[Rect],
    padded_nodes: &[Rect],
    group_headers: &[Rect],
    mem_pts: &mut [Vec<(f32, f32)>],
    collin_tol: f32,
) {
    let n = node_rects.len();
    for _ in 0..2 {
        let mut any_swapped = false;
        for ni in 0..n {
            for side_i in 0..4u8 {
                let side = match side_i {
                    0 => Side::Right,
                    1 => Side::Left,
                    2 => Side::Bottom,
                    _ => Side::Top,
                };
                let mut inc: Vec<(usize, bool)> = Vec::new();
                for (ei, e) in edges.iter().enumerate() {
                    if !out[ei].is_ortho || e.from == e.to || out[ei].control_pts.len() < 3 {
                        continue;
                    }
                    let (ss, ts, _) = edge_sides[ei];
                    if e.from == ni && ss == side {
                        inc.push((ei, true));
                    } else if e.to == ni && ts == side {
                        inc.push((ei, false));
                    }
                }
                if inc.len() < 2 {
                    continue;
                }
                for ai in 0..inc.len() {
                    for bi in (ai + 1)..inc.len() {
                        let (a, a_src) = inc[ai];
                        let (b, b_src) = inc[bi];
                        if count_pair_ortho_crossings(&out[a].control_pts, &out[b].control_pts) < 1 {
                            continue;
                        }
                        let pa = if a_src { start_ports[a] } else { end_ports[a] };
                        let pb = if b_src { start_ports[b] } else { end_ports[b] };
                        if (pa.0 - pb.0).abs() + (pa.1 - pb.1).abs() < 4.0 {
                            continue;
                        }
                        let (cur_dig, cur_tot) = count_ortho_digons_and_crossings(out);
                        let (ass, ats, _) = edge_sides[a];
                        let (bss, bts, _) = edge_sides[b];
                        let ea = &edges[a];
                        let eb = &edges[b];
                        let horiz_face = side.is_horizontal();
                        let mut swapped_pair = false;

                        // 1. Concentric L-turn swap (swaps both ports and penultimate parallel track coords).
                        if out[a].control_pts.len() >= 4 && out[b].control_pts.len() >= 4 {
                            let mut ca = out[a].control_pts.clone();
                            let mut cb = out[b].control_pts.clone();
                            let la = ca.len();
                            let lb = cb.len();
                            let (a_i0, a_i1, a_i2) = if a_src { (0, 1, 2) } else { (la - 1, la - 2, la - 3) };
                            let (b_i0, b_i1, b_i2) = if b_src { (0, 1, 2) } else { (lb - 1, lb - 2, lb - 3) };
                            if horiz_face {
                                let ta_track = ca[a_i1].0;
                                let tb_track = cb[b_i1].0;
                                ca[a_i0] = pb;
                                ca[a_i1] = (tb_track, pb.1);
                                ca[a_i2].0 = tb_track;
                                cb[b_i0] = pa;
                                cb[b_i1] = (ta_track, pa.1);
                                cb[b_i2].0 = ta_track;
                            } else {
                                let ta_track = ca[a_i1].1;
                                let tb_track = cb[b_i1].1;
                                ca[a_i0] = pb;
                                ca[a_i1] = (pb.0, tb_track);
                                ca[a_i2].1 = tb_track;
                                cb[b_i0] = pa;
                                cb[b_i1] = (pa.0, ta_track);
                                cb[b_i2].1 = ta_track;
                            }
                            let ca = simplify_ortho(ca);
                            let cb = simplify_ortho(cb);
                            if has_no_hairpin(&ca)
                                && has_no_hairpin(&cb)
                                && (ca.len() < 3 || ortho_stubs_ok(&ca, ass, ats, 22.0))
                                && (cb.len() < 3 || ortho_stubs_ok(&cb, bss, bts, 22.0))
                                && ortho_path_clear(&ca, ea.from, ea.to, ass, ats, node_rects, padded_nodes)
                                && ortho_path_clear(&cb, eb.from, eb.to, bss, bts, node_rects, padded_nodes)
                                && !path_hits_any_rect(&ca, group_headers)
                                && !path_hits_any_rect(&cb, group_headers)
                                && !collin_excl_pair(a, b, &ca, out, collin_tol)
                                && !collin_excl_pair(a, b, &cb, out, collin_tol)
                                && !two_ortho_collinear(&ca, &cb, collin_tol)
                            {
                                let old_a = std::mem::replace(&mut out[a], finalize_ortho(a, ass, ats, ca));
                                let old_b = std::mem::replace(&mut out[b], finalize_ortho(b, bss, bts, cb));
                                let (ndig, ntot) = count_ortho_digons_and_crossings(out);
                                if (ndig, ntot) < (cur_dig, cur_tot) {
                                    if a_src { start_ports[a] = pb; } else { end_ports[a] = pb; }
                                    if b_src { start_ports[b] = pa; } else { end_ports[b] = pa; }
                                    mem_pts[a] = out[a].control_pts.clone();
                                    mem_pts[b] = out[b].control_pts.clone();
                                    any_swapped = true;
                                    swapped_pair = true;
                                } else {
                                    out[a] = old_a;
                                    out[b] = old_b;
                                }
                            }
                        }

                        // 2. Direct port swap fallback.
                        if !swapped_pair {
                            let mut ta = out[a].control_pts.clone();
                            let la = ta.len();
                            if a_src {
                                ta[0] = pb;
                                if horiz_face { ta[1].1 = pb.1; } else { ta[1].0 = pb.0; }
                            } else {
                                ta[la - 1] = pb;
                                if horiz_face { ta[la - 2].1 = pb.1; } else { ta[la - 2].0 = pb.0; }
                            }
                            let mut tb = out[b].control_pts.clone();
                            let lb = tb.len();
                            if b_src {
                                tb[0] = pa;
                                if horiz_face { tb[1].1 = pa.1; } else { tb[1].0 = pa.0; }
                            } else {
                                tb[lb - 1] = pa;
                                if horiz_face { tb[lb - 2].1 = pa.1; } else { tb[lb - 2].0 = pa.0; }
                            }
                            let ta = simplify_ortho(ta);
                            let tb = simplify_ortho(tb);
                            if has_no_hairpin(&ta)
                                && has_no_hairpin(&tb)
                                && (ta.len() < 3 || ortho_stubs_ok(&ta, ass, ats, 22.0))
                                && (tb.len() < 3 || ortho_stubs_ok(&tb, bss, bts, 22.0))
                                && ortho_path_clear(&ta, ea.from, ea.to, ass, ats, node_rects, padded_nodes)
                                && ortho_path_clear(&tb, eb.from, eb.to, bss, bts, node_rects, padded_nodes)
                                && !path_hits_any_rect(&ta, group_headers)
                                && !path_hits_any_rect(&tb, group_headers)
                                && !collin_excl_pair(a, b, &ta, out, collin_tol)
                                && !collin_excl_pair(a, b, &tb, out, collin_tol)
                                && !two_ortho_collinear(&ta, &tb, collin_tol)
                            {
                                let old_a = std::mem::replace(&mut out[a], finalize_ortho(a, ass, ats, ta));
                                let old_b = std::mem::replace(&mut out[b], finalize_ortho(b, bss, bts, tb));
                                let (ndig, ntot) = count_ortho_digons_and_crossings(out);
                                if (ndig, ntot) < (cur_dig, cur_tot) {
                                    if a_src { start_ports[a] = pb; } else { end_ports[a] = pb; }
                                    if b_src { start_ports[b] = pa; } else { end_ports[b] = pa; }
                                    mem_pts[a] = out[a].control_pts.clone();
                                    mem_pts[b] = out[b].control_pts.clone();
                                    any_swapped = true;
                                } else {
                                    out[a] = old_a;
                                    out[b] = old_b;
                                }
                            }
                        }
                    }
                }
            }
        }
        if !any_swapped {
            break;
        }
    }
}

/// Post-nudge cold pass pushing any orthogonal segment running parallel within `< 12 px` of a
/// group border stroke (`>= 20 px` total) onto a clean `±20 px` offset lane via shift, port slide,
/// or re-route while keeping crossings non-increasing, stubs `>= 22 px`, and zero collinear overlaps.
#[allow(clippy::too_many_arguments)]
fn push_border_hugging_ortho_edges(
    out: &mut [RoutedEdge],
    edges: &[crate::ir::EdgeIR],
    groups: &[crate::ir::GroupNode],
    edge_sides: &mut [(Side, Side, bool)],
    start_ports: &mut [(f32, f32)],
    end_ports: &mut [(f32, f32)],
    node_rects: &[Rect],
    padded_nodes: &[Rect],
    astar_tight_nodes: &[Rect],
    group_boxes: &[Rect],
    group_headers: &[Rect],
    global_bounds: Rect,
    mem_pts: &mut [Vec<(f32, f32)>],
    collin_tol: f32,
) {
    let m = edges.len();
    let port_pitch_ok = |node: usize, side: Side, pt: (f32, f32), skip_ei: usize, out_slice: &[RoutedEdge], sides_slice: &[(Side, Side, bool)]| -> bool {
        let coord = if side.is_horizontal() { pt.1 } else { pt.0 };
        for (oei, oe) in edges.iter().enumerate() {
            if oei == skip_ei || !out_slice[oei].is_ortho {
                continue;
            }
            let (oss, ots, _) = sides_slice[oei];
            if oe.from == node && oss == side {
                if let Some(p) = out_slice[oei].control_pts.first() {
                    if (coord - if side.is_horizontal() { p.1 } else { p.0 }).abs() < 14.0 {
                        return false;
                    }
                }
            }
            if oe.to == node && ots == side {
                if let Some(p) = out_slice[oei].control_pts.last() {
                    if (coord - if side.is_horizontal() { p.1 } else { p.0 }).abs() < 14.0 {
                        return false;
                    }
                }
            }
        }
        true
    };

    for ei in 0..m {
        if !out[ei].is_ortho || edges[ei].is_residual || edges[ei].from == edges[ei].to {
            continue;
        }
        let cur_hug = ortho_path_border_hug_len(&out[ei].control_pts, group_boxes, 12.0);
        if cur_hug < 20.0 {
            continue;
        }
        let e = &edges[ei];
        let (ss, ts, res) = edge_sides[ei];
        let cur_cross = count_ortho_trial_crossings(ei, &out[ei].control_pts, out);
        let pts = out[ei].control_pts.clone();
        let last_idx = pts.len() - 1;
        let mut applied = false;

        // 1. Try shifting/sliding any offending segment `si` off the hugged border by `±20 px`.
        for si in 0..last_idx {
            let a = pts[si];
            let b = pts[si + 1];
            let horiz = (a.1 - b.1).abs() < 1.5;
            let vert = (a.0 - b.0).abs() < 1.5;
            if !horiz && !vert {
                continue;
            }
            let mut target_bdr: Option<f32> = None;
            for gb in group_boxes {
                if gb.width() <= 0.0 || gb.height() <= 0.0 {
                    continue;
                }
                if horiz {
                    let ov = a.0.max(b.0).min(gb.max_x) - a.0.min(b.0).max(gb.min_x);
                    if ov >= 16.0 {
                        if (a.1 - gb.min_y).abs() < 12.0 {
                            target_bdr = Some(gb.min_y);
                        } else if (a.1 - gb.max_y).abs() < 12.0 {
                            target_bdr = Some(gb.max_y);
                        }
                    }
                } else {
                    let ov = a.1.max(b.1).min(gb.max_y) - a.1.min(b.1).max(gb.min_y);
                    if ov >= 16.0 {
                        if (a.0 - gb.min_x).abs() < 12.0 {
                            target_bdr = Some(gb.min_x);
                        } else if (a.0 - gb.max_x).abs() < 12.0 {
                            target_bdr = Some(gb.max_x);
                        }
                    }
                }
                if target_bdr.is_some() {
                    break;
                }
            }
            let Some(bc) = target_bdr else { continue };
            let mut best_shift: Option<((usize, i32, usize), (f32, f32), (f32, f32), Vec<(f32, f32)>)> = None;
            for offset in [
                -22.0f32, 22.0, -18.0, 18.0, -28.0, 28.0, -34.0, 34.0, -15.0, 15.0, -40.0, 40.0,
                -46.0, 46.0, -52.0, 52.0, -60.0, 60.0,
            ] {
                let new_c = bc + offset;
                let mut trial = pts.clone();
                let mut new_sp = start_ports[ei];
                let mut new_tp = end_ports[ei];
                if horiz {
                    trial[si].1 = new_c;
                    trial[si + 1].1 = new_c;
                } else {
                    trial[si].0 = new_c;
                    trial[si + 1].0 = new_c;
                }
                // Check port bounds if shifting first or last segment (slides endpoint along its face!).
                if si == 0 {
                    let ru = node_rects[e.from];
                    let ok = if horiz {
                        ss.is_horizontal() && new_c >= ru.min_y + 0.14 * ru.height() && new_c <= ru.max_y - 0.14 * ru.height()
                    } else {
                        !ss.is_horizontal() && new_c >= ru.min_x + 0.14 * ru.width() && new_c <= ru.max_x - 0.14 * ru.width()
                    };
                    if !ok || !port_pitch_ok(e.from, ss, trial[0], ei, out, edge_sides) {
                        continue;
                    }
                    new_sp = trial[0];
                }
                if si + 1 == last_idx {
                    let rv = node_rects[e.to];
                    let ok = if horiz {
                        ts.is_horizontal() && new_c >= rv.min_y + 0.14 * rv.height() && new_c <= rv.max_y - 0.14 * rv.height()
                    } else {
                        !ts.is_horizontal() && new_c >= rv.min_x + 0.14 * rv.width() && new_c <= rv.max_x - 0.14 * rv.width()
                    };
                    if !ok || !port_pitch_ok(e.to, ts, trial[last_idx], ei, out, edge_sides) {
                        continue;
                    }
                    new_tp = trial[last_idx];
                }
                let trial = simplify_ortho(trial);
                if !has_no_hairpin(&trial)
                    || (trial.len() >= 3 && !ortho_stubs_ok(&trial, ss, ts, 22.0))
                    || !ortho_path_clear(&trial, e.from, e.to, ss, ts, node_rects, padded_nodes)
                    || path_hits_any_rect(&trial, group_headers)
                    || ortho_trial_has_immovable_collinear_overlap(ei, &trial, out, collin_tol, true)
                {
                    continue;
                }
                let new_hug = ortho_path_border_hug_len(&trial, group_boxes, 12.0);
                let new_cross = count_ortho_trial_crossings(ei, &trial, out);
                if new_hug + 8.0 < cur_hug && new_cross <= cur_cross {
                    let key = (new_cross, (new_hug * 10.0) as i32, trial.len());
                    if best_shift.as_ref().map_or(true, |(bk, _, _, _)| key < *bk) {
                        best_shift = Some((key, new_sp, new_tp, trial));
                    }
                }
            }
            if let Some((_, new_sp, new_tp, trial)) = best_shift {
                out[ei] = finalize_ortho(ei, ss, ts, trial.clone());
                start_ports[ei] = new_sp;
                end_ports[ei] = new_tp;
                mem_pts[ei] = trial;
                applied = true;
                break;
            }
        }

        // 2. Fallback: re-route via A* with strong border_hug_cost when a direct shift is blocked.
        if !applied {
            let mut other_segs: Vec<SegRecord> = Vec::with_capacity(m * 4);
            for (oei, r) in out.iter().enumerate() {
                if oei != ei {
                    record_segments(oei, &r.control_pts, &mut other_segs);
                }
            }
            let foreign_groups: Vec<Rect> = groups
                .iter()
                .enumerate()
                .filter(|&(gi, grp)| {
                    group_boxes[gi].width() > 0.0
                        && !grp.all_leaves.contains(&e.from)
                        && !grp.all_leaves.contains(&e.to)
                })
                .map(|(gi, _)| group_boxes[gi])
                .collect();
            let (cand, _) = route_orthogonal_edge(
                ei,
                e.from,
                e.to,
                start_ports[ei],
                end_ports[ei],
                ss,
                ts,
                22.0,
                22.0,
                res,
                0,
                node_rects,
                padded_nodes,
                padded_nodes,
                astar_tight_nodes,
                group_boxes,
                &foreign_groups,
                group_headers,
                group_headers,
                global_bounds,
                &mut other_segs,
                &[],
                1250.0,
                true,
            );
            let new_hug = ortho_path_border_hug_len(&cand.control_pts, group_boxes, 12.0);
            let new_cross = count_ortho_trial_crossings(ei, &cand.control_pts, out);
            if new_hug + 8.0 < cur_hug
                && new_cross <= cur_cross
                && cand.control_pts.len() <= out[ei].control_pts.len() + 2
                && has_no_hairpin(&cand.control_pts)
                && (cand.control_pts.len() < 3 || ortho_stubs_ok(&cand.control_pts, ss, ts, 22.0))
                && ortho_path_clear(&cand.control_pts, e.from, e.to, ss, ts, node_rects, padded_nodes)
                && !path_hits_any_rect(&cand.control_pts, group_headers)
                && !ortho_trial_has_immovable_collinear_overlap(ei, &cand.control_pts, out, collin_tol, true)
            {
                mem_pts[ei] = cand.control_pts.clone();
                out[ei] = cand;
            }
        }
    }
}

/// Strictly monotonic pass eliminating remaining `< 22 px` interior micro-jogs by sliding
/// one adjacent perpendicular interior segment outward so both flanking legs reach `>= 22 px`.
#[allow(clippy::too_many_arguments)]
fn smooth_ortho_micro_jogs(
    out: &mut [RoutedEdge],
    edges: &[crate::ir::EdgeIR],
    edge_sides: &[(Side, Side, bool)],
    node_rects: &[Rect],
    padded_nodes: &[Rect],
    group_boxes: &[Rect],
    group_headers: &[Rect],
    mem_pts: &mut [Vec<(f32, f32)>],
    collin_tol: f32,
) {
    let count_micro_jogs = |pts: &[(f32, f32)]| -> usize {
        if pts.len() < 4 {
            return 0;
        }
        pts[1..(pts.len() - 1)]
            .windows(2)
            .filter(|w| (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1) < 22.0)
            .count()
    };
    let hdr_guard: Vec<Rect> = group_headers
        .iter()
        .map(|h| if h.width() > 0.0 { h.expand(1.5, 1.5) } else { *h })
        .collect();
    for ei in 0..out.len() {
        if !out[ei].is_ortho || out[ei].control_pts.len() < 5 {
            continue;
        }
        let e = &edges[ei];
        let (ss, ts, _) = edge_sides[ei];
        let cur_jogs = count_micro_jogs(&out[ei].control_pts);
        if cur_jogs == 0 {
            continue;
        }
        let cur_cross = count_ortho_trial_crossings(ei, &out[ei].control_pts, out);
        let cur_hug = ortho_path_border_hug_len(&out[ei].control_pts, group_boxes, 12.0);
        let pts = out[ei].control_pts.clone();
        let last_seg = pts.len() - 2;
        let mut best: Option<(usize, usize, Vec<(f32, f32)>)> = None;

        for si in 1..last_seg {
            let a = pts[si];
            let b = pts[si + 1];
            let seg_len = (b.0 - a.0).hypot(b.1 - a.1);
            if seg_len >= 22.0 {
                continue;
            }
            let horiz = (a.1 - b.1).abs() < 1.5;
            // Try sliding the preceding interior segment (`si - 1`) or following interior segment (`si + 1`).
            for adj_si in [si - 1, si + 1] {
                if adj_si == 0 || adj_si >= last_seg {
                    continue;
                }
                let pa = pts[adj_si];
                let pb = pts[adj_si + 1];
                let base_c = if horiz { pa.1 } else { pa.0 };
                let away_dir = if adj_si < si {
                    if horiz { (a.1 - b.1).signum() } else { (a.0 - b.0).signum() }
                } else {
                    if horiz { (b.1 - a.1).signum() } else { (b.0 - a.0).signum() }
                };
                // Also try both directions so stair-steps widen the short leg cleanly.
                let fixed_c = if adj_si < si {
                    if horiz { b.1 } else { b.0 }
                } else {
                    if horiz { a.1 } else { a.0 }
                };
                let dir_from_fixed = (base_c - fixed_c).signum();
                let dir = if dir_from_fixed != 0.0 { dir_from_fixed } else { away_dir };
                if dir == 0.0 {
                    continue;
                }
                for target_len in [23.0f32, 26.0, 30.0] {
                    let new_c = fixed_c + dir * target_len;
                    let _ = pb;
                    let mut trial = pts.clone();
                    if horiz {
                        // `si` is horizontal so `adj_si` is vertical: shift x!
                        let f_x = if adj_si < si { b.0 } else { a.0 };
                        let cur_x = pa.0;
                        let dx = (cur_x - f_x).signum();
                        if dx == 0.0 {
                            continue;
                        }
                        let nx = f_x + dx * target_len;
                        trial[adj_si].0 = nx;
                        trial[adj_si + 1].0 = nx;
                    } else {
                        // `si` is vertical so `adj_si` is horizontal: shift y!
                        trial[adj_si].1 = new_c;
                        trial[adj_si + 1].1 = new_c;
                    }
                    let trial = simplify_ortho(trial);
                    if trial.len() > pts.len()
                        || !has_no_hairpin(&trial)
                        || (trial.len() >= 3 && !ortho_stubs_ok(&trial, ss, ts, 22.0))
                        || !ortho_path_clear(&trial, e.from, e.to, ss, ts, node_rects, padded_nodes)
                        || path_hits_any_rect(&trial, &hdr_guard)
                        || ortho_trial_has_immovable_collinear_overlap(ei, &trial, out, collin_tol, true)
                    {
                        continue;
                    }
                    let n_jogs = count_micro_jogs(&trial);
                    let n_cross = count_ortho_trial_crossings(ei, &trial, out);
                    let n_hug = ortho_path_border_hug_len(&trial, group_boxes, 12.0);
                    if n_jogs < cur_jogs && n_cross <= cur_cross && n_hug <= cur_hug + 1.0 {
                        let key = (n_jogs, n_cross);
                        if best.as_ref().map_or(true, |(bj, bc, _)| key < (*bj, *bc)) {
                            best = Some((n_jogs, n_cross, trial));
                        }
                    }
                }
            }
        }
        if let Some((_, _, trial)) = best {
            mem_pts[ei] = trial.clone();
            out[ei] = finalize_ortho(ei, ss, ts, trial);
        }
    }
}

/// Strictly monotonic post-nudge interlocking L-corner digon breaker.
/// Handles both:
/// 1. Sliding one movable interior segment strictly past the partner's opposite-parallel segment.
/// 2. Jointly swapping a pair of facing parallel interior segments inside a shared corridor.
#[allow(clippy::too_many_arguments)]
fn unweave_ortho_digons(
    out: &mut [RoutedEdge],
    edges: &[crate::ir::EdgeIR],
    edge_sides: &[(Side, Side, bool)],
    node_rects: &[Rect],
    padded_nodes: &[Rect],
    group_boxes: &[Rect],
    group_headers: &[Rect],
    mem_pts: &mut [Vec<(f32, f32)>],
    collin_tol: f32,
) {
    let m = out.len();
    let hdr_guard: Vec<Rect> = group_headers
        .iter()
        .map(|h| if h.width() > 0.0 { h.expand(1.5, 1.5) } else { *h })
        .collect();
    for _pass in 0..3 {
        let mut pairs: Vec<(usize, usize)> = Vec::new();
        for i in 0..m {
            if !out[i].is_ortho || edges[i].is_residual || edges[i].from == edges[i].to {
                continue;
            }
            for j in (i + 1)..m {
                if !out[j].is_ortho || edges[j].is_residual || edges[j].from == edges[j].to {
                    continue;
                }
                if count_pair_ortho_crossings(&out[i].control_pts, &out[j].control_pts) >= 2 {
                    pairs.push((i, j));
                }
            }
        }
        if pairs.is_empty() {
            break;
        }
        let mut fixed_any = false;
        for (a, b) in pairs {
            if count_pair_ortho_crossings(&out[a].control_pts, &out[b].control_pts) < 2 {
                continue;
            }
            let (cur_dig, cur_tot) = count_ortho_digons_and_crossings(out);
            let mut applied = false;

            // Strategy 1: slide one movable interior segment of `target` just past a parallel segment of `other`.
            for (target, other) in [(a, b), (b, a)] {
                if applied || out[target].control_pts.len() < 4 {
                    continue;
                }
                let et = &edges[target];
                let (tss, tts, _) = edge_sides[target];
                let t_pts = out[target].control_pts.clone();
                let o_pts = out[other].control_pts.clone();
                let old_hug = ortho_path_border_hug_len(&t_pts, group_boxes, 12.0);
                let last_t = t_pts.len() - 2;
                let mut best: Option<((usize, usize, usize), Vec<(f32, f32)>)> = None;

                for si in 1..last_t {
                    let p0 = t_pts[si];
                    let p1 = t_pts[si + 1];
                    let horiz = (p0.1 - p1.1).abs() < 1.5;
                    let vert = (p0.0 - p1.0).abs() < 1.5;
                    if !horiz && !vert {
                        continue;
                    }
                    let cur_c = if horiz { p0.1 } else { p0.0 };
                    for ow in o_pts.windows(2) {
                        let o_horiz = (ow[0].1 - ow[1].1).abs() < 1.5;
                        let o_vert = (ow[0].0 - ow[1].0).abs() < 1.5;
                        if o_horiz != horiz || o_vert != vert {
                            continue;
                        }
                        let oc = if horiz { ow[0].1 } else { ow[0].0 };
                        // Candidate targets: just past `oc` on the opposite side of `cur_c`.
                        let side_sign = if cur_c >= oc { -1.0f32 } else { 1.0f32 };
                        for gap in [18.0f32, 22.0, 26.0, 32.0] {
                            let nc = oc + side_sign * gap;
                            let mut trial = t_pts.clone();
                            if horiz {
                                trial[si].1 = nc;
                                trial[si + 1].1 = nc;
                            } else {
                                trial[si].0 = nc;
                                trial[si + 1].0 = nc;
                            }
                            let trial = simplify_ortho(trial);
                            if trial.len() > t_pts.len()
                                || !has_no_hairpin(&trial)
                                || (trial.len() >= 3 && !ortho_stubs_ok(&trial, tss, tts, 22.0))
                                || !ortho_path_clear(&trial, et.from, et.to, tss, tts, node_rects, padded_nodes)
                                || path_hits_any_rect(&trial, &hdr_guard)
                                || ortho_trial_has_immovable_collinear_overlap(target, &trial, out, collin_tol, true)
                            {
                                continue;
                            }
                            let n_hug = ortho_path_border_hug_len(&trial, group_boxes, 12.0);
                            if n_hug > old_hug + 1.0 {
                                continue;
                            }
                            let old_e = std::mem::replace(&mut out[target], finalize_ortho(target, tss, tts, trial.clone()));
                            let (ndig, ntot) = count_ortho_digons_and_crossings(out);
                            out[target] = old_e;
                            if ndig < cur_dig && ntot <= cur_tot {
                                let key = (ndig, ntot, trial.len());
                                if best.as_ref().map_or(true, |(bk, _)| key < *bk) {
                                    best = Some((key, trial));
                                }
                            }
                        }
                    }
                }
                if let Some((_, trial)) = best {
                    mem_pts[target] = trial.clone();
                    out[target] = finalize_ortho(target, tss, tts, trial);
                    applied = true;
                    fixed_any = true;
                }
            }

            // Strategy 2: jointly swap two facing parallel interior segments `(si_a, si_b)`
            // within the corridor spanned by `[min(ca, cb), max(ca, cb)]`.
            if !applied && out[a].control_pts.len() >= 4 && out[b].control_pts.len() >= 4 {
                let ea = &edges[a];
                let eb = &edges[b];
                let (ass, ats, _) = edge_sides[a];
                let (bss, bts, _) = edge_sides[b];
                let a_pts = out[a].control_pts.clone();
                let b_pts = out[b].control_pts.clone();
                let old_hug = ortho_path_border_hug_len(&a_pts, group_boxes, 12.0)
                    + ortho_path_border_hug_len(&b_pts, group_boxes, 12.0);
                let last_a = a_pts.len() - 2;
                let last_b = b_pts.len() - 2;
                let mut best_pair: Option<((usize, usize), Vec<(f32, f32)>, Vec<(f32, f32)>)> = None;

                for ia in 1..last_a {
                    let pa0 = a_pts[ia];
                    let pa1 = a_pts[ia + 1];
                    let ah = (pa0.1 - pa1.1).abs() < 1.5;
                    let av = (pa0.0 - pa1.0).abs() < 1.5;
                    if !ah && !av {
                        continue;
                    }
                    let ca = if ah { pa0.1 } else { pa0.0 };
                    for ib in 1..last_b {
                        let pb0 = b_pts[ib];
                        let pb1 = b_pts[ib + 1];
                        let bh = (pb0.1 - pb1.1).abs() < 1.5;
                        let bv = (pb0.0 - pb1.0).abs() < 1.5;
                        if ah != bh || av != bv {
                            continue;
                        }
                        let cb = if ah { pb0.1 } else { pb0.0 };
                        let span = (ca - cb).abs();
                        if span < 30.0 || span > 260.0 {
                            continue;
                        }
                        let lo = ca.min(cb);
                        let hi = ca.max(cb);
                        let mid = (lo + hi) * 0.5;
                        let sa_new_sign = if ca > cb { -1.0f32 } else { 1.0f32 };
                        for half_sep in [10.0f32, 12.0, 14.0, 18.0] {
                            let nca = mid + sa_new_sign * half_sep;
                            let ncb = mid - sa_new_sign * half_sep;
                            if nca < lo - 4.0 || nca > hi + 4.0 || ncb < lo - 4.0 || ncb > hi + 4.0 {
                                continue;
                            }
                            let mut ta = a_pts.clone();
                            let mut tb = b_pts.clone();
                            if ah {
                                ta[ia].1 = nca;
                                ta[ia + 1].1 = nca;
                                tb[ib].1 = ncb;
                                tb[ib + 1].1 = ncb;
                            } else {
                                ta[ia].0 = nca;
                                ta[ia + 1].0 = nca;
                                tb[ib].0 = ncb;
                                tb[ib + 1].0 = ncb;
                            }
                            let ta = simplify_ortho(ta);
                            let tb = simplify_ortho(tb);
                            if ta.len() > a_pts.len()
                                || tb.len() > b_pts.len()
                                || !has_no_hairpin(&ta)
                                || !has_no_hairpin(&tb)
                                || (ta.len() >= 3 && !ortho_stubs_ok(&ta, ass, ats, 22.0))
                                || (tb.len() >= 3 && !ortho_stubs_ok(&tb, bss, bts, 22.0))
                                || !ortho_path_clear(&ta, ea.from, ea.to, ass, ats, node_rects, padded_nodes)
                                || !ortho_path_clear(&tb, eb.from, eb.to, bss, bts, node_rects, padded_nodes)
                                || path_hits_any_rect(&ta, &hdr_guard)
                                || path_hits_any_rect(&tb, &hdr_guard)
                                || collin_excl_pair(a, b, &ta, out, collin_tol)
                                || collin_excl_pair(a, b, &tb, out, collin_tol)
                                || two_ortho_collinear(&ta, &tb, collin_tol)
                            {
                                continue;
                            }
                            let n_hug = ortho_path_border_hug_len(&ta, group_boxes, 12.0)
                                + ortho_path_border_hug_len(&tb, group_boxes, 12.0);
                            if n_hug > old_hug + 1.0 {
                                continue;
                            }
                            let old_a = std::mem::replace(&mut out[a], finalize_ortho(a, ass, ats, ta.clone()));
                            let old_b = std::mem::replace(&mut out[b], finalize_ortho(b, bss, bts, tb.clone()));
                            let (ndig, ntot) = count_ortho_digons_and_crossings(out);
                            out[a] = old_a;
                            out[b] = old_b;
                            if ndig < cur_dig && ntot <= cur_tot {
                                let key = (ndig, ntot);
                                if best_pair.as_ref().map_or(true, |(bk, _, _)| key < *bk) {
                                    best_pair = Some((key, ta, tb));
                                }
                            }
                        }
                    }
                }
                if let Some((_, ta, tb)) = best_pair {
                    mem_pts[a] = ta.clone();
                    mem_pts[b] = tb.clone();
                    out[a] = finalize_ortho(a, ass, ats, ta);
                    out[b] = finalize_ortho(b, bss, bts, tb);
                    fixed_any = true;
                }
            }
        }
        if !fixed_any {
            break;
        }
    }
}

/// Fast cold orthogonal optimizer applied to ALL edges (no truncation):
/// - Sub-pass A: Direct 0-bend facing-side straight-line upgrade (eliminates tiny Z-steps &
///   stacked-card U-wraps whenever overlapping facing sides have a clear corridor).
/// - Sub-pass B: Single-port slide bend reduction (slides an uncrowded endpoint along its own face
///   within [16%, 84%] to align with the next/prev trunk coordinate, saving 1–2 bends).
#[allow(clippy::too_many_arguments)]
fn upgrade_direct_facing_and_slide_ports(
    out: &mut [RoutedEdge],
    edges: &[crate::ir::EdgeIR],
    edge_sides: &mut [(Side, Side, bool)],
    start_ports: &mut [(f32, f32)],
    end_ports: &mut [(f32, f32)],
    node_rects: &[Rect],
    padded_nodes: &[Rect],
    group_boxes: &[Rect],
    group_headers: &[Rect],
    mem_pts: &mut [Vec<(f32, f32)>],
    mem_sides: &mut [Option<(Side, Side)>],
    face_cap: usize,
    collin_tol: f32,
    preserve_vertical: bool,
) {
    let n = node_rects.len();
    let m = edges.len();
    let port_pitch_ok = |node: usize, side: Side, pt: (f32, f32), skip_ei: usize, out_slice: &[RoutedEdge], sides_slice: &[(Side, Side, bool)]| -> bool {
        let coord = if side.is_horizontal() { pt.1 } else { pt.0 };
        for (oei, oe) in edges.iter().enumerate() {
            if oei == skip_ei || !out_slice[oei].is_ortho {
                continue;
            }
            let (oss, ots, _) = sides_slice[oei];
            if oe.from == node && oss == side {
                if let Some(p) = out_slice[oei].control_pts.first() {
                    let oc = if side.is_horizontal() { p.1 } else { p.0 };
                    if (coord - oc).abs() < 15.0 {
                        return false;
                    }
                }
            }
            if oe.to == node && ots == side {
                if let Some(p) = out_slice[oei].control_pts.last() {
                    let oc = if side.is_horizontal() { p.1 } else { p.0 };
                    if (coord - oc).abs() < 15.0 {
                        return false;
                    }
                }
            }
        }
        true
    };
    let count_face_load = |node: usize, side: Side, skip_ei: usize, sides_slice: &[(Side, Side, bool)]| -> usize {
        let mut cnt = 0usize;
        for (oei, oe) in edges.iter().enumerate() {
            if oei == skip_ei {
                continue;
            }
            let (oss, ots, _) = sides_slice[oei];
            if (oe.from == node && oss == side) || (oe.to == node && ots == side) {
                cnt += 1;
            }
        }
        cnt
    };

    // Sub-pass A: Direct 0-bend straight facing-side upgrade.
    for ei in 0..m {
        let e = &edges[ei];
        if !out[ei].is_ortho || e.is_residual || e.from == e.to || out[ei].control_pts.len() < 3 {
            continue;
        }
        let ru = node_rects[e.from];
        let rv = node_rects[e.to];
        let (cur_s, cur_t, residual) = edge_sides[ei];
        let cur_cross = count_ortho_trial_crossings(ei, &out[ei].control_pts, out);
        let mut upgraded = false;

        // Vertical facing (Bottom -> Top or Top -> Bottom)
        if ru.max_y < rv.min_y - 6.0 || rv.max_y < ru.min_y - 6.0 {
            let (ss, ts, sy, ty) = if ru.max_y < rv.min_y - 6.0 {
                (Side::Bottom, Side::Top, ru.max_y, rv.min_y)
            } else {
                (Side::Top, Side::Bottom, ru.min_y, rv.max_y)
            };
            let min_w = ru.width().min(rv.width()).max(1.0);
            let x_lo = ru.min_x.max(rv.min_x) + 0.16 * min_w;
            let x_hi = ru.max_x.min(rv.max_x) - 0.16 * min_w;
            let s_ok = ss == cur_s || count_face_load(e.from, ss, ei, edge_sides) < face_cap;
            let t_ok = ts == cur_t || count_face_load(e.to, ts, ei, edge_sides) < face_cap;
            if x_lo <= x_hi && s_ok && t_ok {
                let mid = (x_lo + x_hi) * 0.5;
                let span = (x_hi - x_lo) * 0.5;
                let cands = [mid, mid - span * 0.45, mid + span * 0.45, x_lo, x_hi];
                for x in cands {
                    let sp = (x, sy);
                    let tp = (x, ty);
                    let trial = vec![sp, tp];
                    if !port_pitch_ok(e.from, ss, sp, ei, out, edge_sides)
                        || !port_pitch_ok(e.to, ts, tp, ei, out, edge_sides)
                        || !ortho_path_clear(&trial, e.from, e.to, ss, ts, node_rects, padded_nodes)
                        || path_hits_any_rect(&trial, group_headers)
                        || ortho_trial_has_immovable_collinear_overlap(ei, &trial, out, collin_tol, true)
                    {
                        continue;
                    }
                    if count_ortho_trial_crossings(ei, &trial, out) <= cur_cross
                        && (ortho_path_border_hug_len(&trial, group_boxes, 12.0) < 20.0
                            || ortho_path_border_hug_len(&out[ei].control_pts, group_boxes, 12.0) >= 20.0)
                    {
                        out[ei] = finalize_ortho(ei, ss, ts, trial.clone());
                        edge_sides[ei] = (ss, ts, residual);
                        start_ports[ei] = sp;
                        end_ports[ei] = tp;
                        mem_pts[ei] = trial;
                        mem_sides[ei] = Some((ss, ts));
                        upgraded = true;
                        break;
                    }
                }
            }
        }
        if upgraded {
            continue;
        }
        // Horizontal facing (Right -> Left or Left -> Right)
        if (!preserve_vertical || (cur_s.is_horizontal() && cur_t.is_horizontal()))
            && (ru.max_x < rv.min_x - 6.0 || rv.max_x < ru.min_x - 6.0)
        {
            let (ss, ts, sx, tx) = if ru.max_x < rv.min_x - 6.0 {
                (Side::Right, Side::Left, ru.max_x, rv.min_x)
            } else {
                (Side::Left, Side::Right, ru.min_x, rv.max_x)
            };
            let min_h = ru.height().min(rv.height()).max(1.0);
            let y_lo = ru.min_y.max(rv.min_y) + 0.16 * min_h;
            let y_hi = ru.max_y.min(rv.max_y) - 0.16 * min_h;
            let s_ok = ss == cur_s || count_face_load(e.from, ss, ei, edge_sides) < face_cap;
            let t_ok = ts == cur_t || count_face_load(e.to, ts, ei, edge_sides) < face_cap;
            if y_lo <= y_hi && s_ok && t_ok {
                let mid = (y_lo + y_hi) * 0.5;
                let span = (y_hi - y_lo) * 0.5;
                let cands = [mid, mid - span * 0.45, mid + span * 0.45, y_lo, y_hi];
                for y in cands {
                    let sp = (sx, y);
                    let tp = (tx, y);
                    let trial = vec![sp, tp];
                    if !port_pitch_ok(e.from, ss, sp, ei, out, edge_sides)
                        || !port_pitch_ok(e.to, ts, tp, ei, out, edge_sides)
                        || !ortho_path_clear(&trial, e.from, e.to, ss, ts, node_rects, padded_nodes)
                        || path_hits_any_rect(&trial, group_headers)
                        || ortho_trial_has_immovable_collinear_overlap(ei, &trial, out, collin_tol, true)
                    {
                        continue;
                    }
                    if count_ortho_trial_crossings(ei, &trial, out) <= cur_cross
                        && (ortho_path_border_hug_len(&trial, group_boxes, 12.0) < 20.0
                            || ortho_path_border_hug_len(&out[ei].control_pts, group_boxes, 12.0) >= 20.0)
                    {
                        out[ei] = finalize_ortho(ei, ss, ts, trial.clone());
                        edge_sides[ei] = (ss, ts, residual);
                        start_ports[ei] = sp;
                        end_ports[ei] = tp;
                        mem_pts[ei] = trial;
                        mem_sides[ei] = Some((ss, ts));
                        break;
                    }
                }
            }
        }
    }

    // Sub-pass B: Single-port slide bend reduction (collapses 3-segment Z-jogs into 1-bend L-shapes!).
    for ei in 0..m {
        let e = &edges[ei];
        if !out[ei].is_ortho || e.is_residual || e.from == e.to || out[ei].control_pts.len() < 4 {
            continue;
        }
        let ru = node_rects[e.from];
        let rv = node_rects[e.to];
        let (ss, ts, _) = edge_sides[ei];
        let pts = out[ei].control_pts.clone();
        let cur_bends = pts.len().saturating_sub(2);
        let cur_cross = count_ortho_trial_crossings(ei, &pts, out);
        let s_load = count_face_load(e.from, ss, ei, edge_sides) + 1;
        let t_load = count_face_load(e.to, ts, ei, edge_sides) + 1;

        let mut best: Option<(usize, usize, Vec<(f32, f32)>, (f32, f32), (f32, f32))> = None;

        // Try sliding source port to match pts[2]
        if s_load <= 2 {
            let (lo, hi) = if ss.is_horizontal() {
                (ru.min_y + 0.16 * ru.height(), ru.max_y - 0.16 * ru.height())
            } else {
                (ru.min_x + 0.16 * ru.width(), ru.max_x - 0.16 * ru.width())
            };
            let target_c = if ss.is_horizontal() { pts[2].1 } else { pts[2].0 };
            if target_c >= lo && target_c <= hi {
                let sp_new = match ss {
                    Side::Right => (ru.max_x, target_c),
                    Side::Left => (ru.min_x, target_c),
                    Side::Bottom => (target_c, ru.max_y),
                    Side::Top => (target_c, ru.min_y),
                };
                if port_pitch_ok(e.from, ss, sp_new, ei, out, edge_sides) {
                    let mut raw = Vec::with_capacity(pts.len() - 1);
                    raw.push(sp_new);
                    raw.extend_from_slice(&pts[2..]);
                    let trial = simplify_ortho(raw);
                    let nb = trial.len().saturating_sub(2);
                    if nb < cur_bends
                        && has_no_hairpin(&trial)
                        && (trial.len() < 3 || ortho_stubs_ok(&trial, ss, ts, 22.0))
                        && ortho_path_clear(&trial, e.from, e.to, ss, ts, node_rects, padded_nodes)
                        && !path_hits_any_rect(&trial, group_headers)
                        && !ortho_trial_has_immovable_collinear_overlap(ei, &trial, out, 6.0, true)
                    {
                        let nc = count_ortho_trial_crossings(ei, &trial, out);
                        if nc <= cur_cross {
                            best = Some((nb, nc, trial, sp_new, end_ports[ei]));
                        }
                    }
                }
            }
        }

        // Try sliding target port to match pts[len-3]
        if t_load <= 2 {
            let idx = pts.len() - 3;
            let (lo, hi) = if ts.is_horizontal() {
                (rv.min_y + 0.16 * rv.height(), rv.max_y - 0.16 * rv.height())
            } else {
                (rv.min_x + 0.16 * rv.width(), rv.max_x - 0.16 * rv.width())
            };
            let target_c = if ts.is_horizontal() { pts[idx].1 } else { pts[idx].0 };
            if target_c >= lo && target_c <= hi {
                let tp_new = match ts {
                    Side::Right => (rv.max_x, target_c),
                    Side::Left => (rv.min_x, target_c),
                    Side::Bottom => (target_c, rv.max_y),
                    Side::Top => (target_c, rv.min_y),
                };
                if port_pitch_ok(e.to, ts, tp_new, ei, out, edge_sides) {
                    let mut raw = Vec::with_capacity(pts.len() - 1);
                    raw.extend_from_slice(&pts[..=idx]);
                    raw.push(tp_new);
                    let trial = simplify_ortho(raw);
                    let nb = trial.len().saturating_sub(2);
                    if nb < cur_bends
                        && has_no_hairpin(&trial)
                        && (trial.len() < 3 || ortho_stubs_ok(&trial, ss, ts, 22.0))
                        && ortho_path_clear(&trial, e.from, e.to, ss, ts, node_rects, padded_nodes)
                        && !path_hits_any_rect(&trial, group_headers)
                        && !ortho_trial_has_immovable_collinear_overlap(ei, &trial, out, 6.0, true)
                    {
                        let nc = count_ortho_trial_crossings(ei, &trial, out);
                        if nc <= cur_cross && best.as_ref().map_or(true, |(bb, bc, _, _, _)| (nb, nc) < (*bb, *bc)) {
                            best = Some((nb, nc, trial, start_ports[ei], tp_new));
                        }
                    }
                }
            }
        }

        if let Some((_, _, trial, nsp, ntp)) = best {
            out[ei] = finalize_ortho(ei, ss, ts, trial.clone());
            start_ports[ei] = nsp;
            end_ports[ei] = ntp;
            mem_pts[ei] = trial;
            continue;
        }

        // Sub-pass B2: Direct 1-bend L-shape perpendicular-face upgrade (e.g. Bottom->Left or
        // Right->Top) eliminates 2-bend Z-jogs like `trainer -> worker` cleanly!
        if cur_bends >= 2 && !preserve_vertical {
            let mut best_l: Option<(usize, f32, Side, Side, (f32, f32), (f32, f32), Vec<(f32, f32)>)> = None;
            let (cur_s, cur_t, residual) = edge_sides[ei];
            let s_opts = [
                (Side::Bottom, (ru.cx(), ru.max_y)),
                (Side::Top, (ru.cx(), ru.min_y)),
                (Side::Right, (ru.max_x, ru.cy())),
                (Side::Left, (ru.min_x, ru.cy())),
            ];
            let t_opts = [
                (Side::Bottom, (rv.cx(), rv.max_y)),
                (Side::Top, (rv.cx(), rv.min_y)),
                (Side::Right, (rv.max_x, rv.cy())),
                (Side::Left, (rv.min_x, rv.cy())),
            ];
            for &(ns, nsp) in &s_opts {
                let ns_ok = ns == cur_s || count_face_load(e.from, ns, ei, edge_sides) < face_cap;
                if !ns_ok || !port_pitch_ok(e.from, ns, nsp, ei, out, edge_sides) {
                    continue;
                }
                for &(nt, ntp) in &t_opts {
                    if ns.is_horizontal() == nt.is_horizontal() {
                        continue;
                    }
                    let nt_ok = nt == cur_t || count_face_load(e.to, nt, ei, edge_sides) < face_cap;
                    if !nt_ok || !port_pitch_ok(e.to, nt, ntp, ei, out, edge_sides) {
                        continue;
                    }
                    // Unique L-corner determined by exit/entry normals.
                    let corner = if ns.is_horizontal() {
                        (ntp.0, nsp.1)
                    } else {
                        (nsp.0, ntp.1)
                    };
                    let trial = vec![nsp, corner, ntp];
                    if !has_no_hairpin(&trial)
                        || !ortho_stubs_ok(&trial, ns, nt, 22.0)
                        || !ortho_path_clear(&trial, e.from, e.to, ns, nt, node_rects, padded_nodes)
                        || path_hits_any_rect(&trial, group_headers)
                        || ortho_trial_has_immovable_collinear_overlap(ei, &trial, out, collin_tol, true)
                    {
                        continue;
                    }
                    let nc = count_ortho_trial_crossings(ei, &trial, out);
                    let len = (corner.0 - nsp.0).abs()
                        + (corner.1 - nsp.1).abs()
                        + (ntp.0 - corner.0).abs()
                        + (ntp.1 - corner.1).abs();
                    if nc <= cur_cross
                        && (ortho_path_border_hug_len(&trial, group_boxes, 12.0) < 20.0
                            || ortho_path_border_hug_len(&out[ei].control_pts, group_boxes, 12.0) >= 20.0)
                        && best_l.as_ref().map_or(true, |(bc, bl, _, _, _, _, _)| (nc, len) < (*bc, *bl))
                    {
                        best_l = Some((nc, len, ns, nt, nsp, ntp, trial));
                    }
                }
            }
            if let Some((_, _, ns, nt, nsp, ntp, trial)) = best_l {
                out[ei] = finalize_ortho(ei, ns, nt, trial.clone());
                edge_sides[ei] = (ns, nt, residual);
                start_ports[ei] = nsp;
                end_ports[ei] = ntp;
                mem_pts[ei] = trial;
                mem_sides[ei] = Some((ns, nt));
            }
        }
    }
    let _ = n;
}

/// Generate up to 3 open candidate anchor positions along a node face avoiding already-placed ports.
fn collect_face_anchor_candidates(
    node: usize,
    side: Side,
    skip_ei: usize,
    node_rects: &[Rect],
    edges: &[crate::ir::EdgeIR],
    routed: &[Option<RoutedEdge>],
    edge_sides: &[(Side, Side, bool)],
    max_cands: usize,
) -> Vec<(f32, f32)> {
    let r = node_rects[node];
    let mut occupied: Vec<f32> = Vec::new();
    for (oei, oe) in edges.iter().enumerate() {
        if oei == skip_ei {
            continue;
        }
        let Some(ref ro) = routed[oei] else { continue };
        let (oss, ots, _) = edge_sides[oei];
        if oe.from == node && oss == side {
            if let Some(p) = ro.control_pts.first() {
                occupied.push(if side.is_horizontal() { p.1 } else { p.0 });
            }
        }
        if oe.to == node && ots == side {
            if let Some(p) = ro.control_pts.last() {
                occupied.push(if side.is_horizontal() { p.1 } else { p.0 });
            }
        }
    }
    let (lo, hi, center) = if side.is_horizontal() {
        (r.min_y + 0.16 * r.height(), r.max_y - 0.16 * r.height(), r.cy())
    } else {
        (r.min_x + 0.16 * r.width(), r.max_x - 0.16 * r.width(), r.cx())
    };
    let span = (hi - lo).max(0.0);
    let raw_coords = [center, center - 0.28 * span, center + 0.28 * span, lo, hi];
    let mut chosen: Vec<f32> = Vec::with_capacity(max_cands);
    for c in raw_coords {
        if chosen.len() >= max_cands {
            break;
        }
        let ok_occ = occupied.iter().all(|&o| (c - o).abs() >= 15.5);
        let ok_self = chosen.iter().all(|&o| (c - o).abs() >= 12.0);
        if ok_occ && ok_self {
            chosen.push(c);
        }
    }
    if chosen.is_empty() {
        // Pick the single coordinate maximizing distance to occupied ports (fallback if tight).
        let mut best_c = center;
        let mut best_d = -1.0f32;
        for step in 0..=8 {
            let c = lo + span * (step as f32 / 8.0);
            let md = occupied.iter().map(|&o| (c - o).abs()).fold(f32::INFINITY, f32::min);
            if md > best_d {
                best_d = md;
                best_c = c;
            }
        }
        if best_d >= 11.0 {
            chosen.push(best_c);
        }
    }
    chosen
        .into_iter()
        .map(|coord| match side {
            Side::Right => (r.max_x, coord),
            Side::Left => (r.min_x, coord),
            Side::Bottom => (coord, r.max_y),
            Side::Top => (coord, r.min_y),
        })
        .collect()
}

/// Free-Anchor Multi-Source / Multi-Sink Orthogonal Router:
/// Simultaneously chooses `(s_side, s_port, path, t_port, t_side)` across all open faces to
/// minimize crossings, digons (`+3000`), bends, U-turns (`+240`), and face congestion, enforcing
/// `>= 22 px` port stubs on every bent edge.
#[allow(clippy::too_many_arguments)]
fn route_orthogonal_edge_free_anchors(
    ei: usize,
    u: usize,
    v: usize,
    pref_s: Side,
    pref_t: Side,
    node_rects: &[Rect],
    padded_nodes: &[Rect],
    astar_tight_nodes: &[Rect],
    group_boxes: &[Rect],
    foreign_groups: &[Rect],
    group_headers: &[Rect],
    global_bounds: Rect,
    used_segs: &mut Vec<SegRecord>,
    routed: &[Option<RoutedEdge>],
    edges: &[crate::ir::EdgeIR],
    edge_sides: &[(Side, Side, bool)],
    live_loads: &[[usize; 4]],
    face_cap: usize,
    cross_weight: f32,
    avoid_edges: &[(usize, f32)],
) -> Option<(RoutedEdge, bool, Side, Side, (f32, f32), (f32, f32))> {
    let all_sides = [Side::Right, Side::Left, Side::Bottom, Side::Top];
    let mut s_sides: Vec<Side> = all_sides
        .iter()
        .copied()
        .filter(|&s| live_loads[u][s as usize] < face_cap)
        .collect();
    if s_sides.is_empty() {
        let min_l = all_sides.iter().map(|&s| live_loads[u][s as usize]).min().unwrap_or(0);
        s_sides = all_sides.iter().copied().filter(|&s| live_loads[u][s as usize] == min_l).collect();
    }
    let mut t_sides: Vec<Side> = all_sides
        .iter()
        .copied()
        .filter(|&s| live_loads[v][s as usize] < face_cap)
        .collect();
    if t_sides.is_empty() {
        let min_l = all_sides.iter().map(|&s| live_loads[v][s as usize]).min().unwrap_or(0);
        t_sides = all_sides.iter().copied().filter(|&s| live_loads[v][s as usize] == min_l).collect();
    }

    let mut s_cands: Vec<(Side, (f32, f32), (f32, f32))> = Vec::with_capacity(12);
    for &ss in &s_sides {
        let (nx, ny) = ss.normal();
        for sp in collect_face_anchor_candidates(u, ss, ei, node_rects, edges, routed, edge_sides, 3) {
            let st = (sp.0 + nx * 22.0, sp.1 + ny * 22.0);
            s_cands.push((ss, sp, st));
        }
    }
    let mut t_cands: Vec<(Side, (f32, f32), (f32, f32))> = Vec::with_capacity(12);
    for &ts in &t_sides {
        let (nx, ny) = ts.normal();
        for tp in collect_face_anchor_candidates(v, ts, ei, node_rects, edges, routed, edge_sides, 3) {
            let st = (tp.0 + nx * 22.0, tp.1 + ny * 22.0);
            t_cands.push((ts, tp, st));
        }
    }
    if s_cands.is_empty() || t_cands.is_empty() {
        return None;
    }

    let ru = node_rects[u];
    let rv = node_rects[v];
    let dx_uv = rv.cx() - ru.cx();
    let dy_uv = rv.cy() - ru.cy();
    let align_pen = |side: Side, is_src: bool| -> f32 {
        let (nx, ny) = side.normal();
        let d = (dx_uv * nx + dy_uv * ny) * if is_src { 1.0 } else { -1.0 };
        if d < -20.0 { 38.0 } else if d < 0.0 { 14.0 } else { 0.0 }
    };

    // Phase A: Fast 0-bend straight & 1-bend L-shape scan across ALL (s_cand, t_cand) pairs.
    let mut best_fast: Option<(f32, usize, Side, Side, (f32, f32), (f32, f32), Vec<(f32, f32)>)> = None;
    for &(ss, sp, _) in &s_cands {
        let s_pen = live_loads[u][ss as usize] as f32 * 55.0
            + align_pen(ss, true)
            + if ss == pref_s { -12.0 } else { 0.0 };
        for &(ts, tp, _) in &t_cands {
            let t_pen = live_loads[v][ts as usize] as f32 * 55.0
                + align_pen(ts, false)
                + if ts == pref_t { -12.0 } else { 0.0 };
            let mut raw_list: [Option<Vec<(f32, f32)>>; 3] = [None, None, None];
            if (sp.0 - tp.0).abs() < 1.5 || (sp.1 - tp.1).abs() < 1.5 {
                let (snx, sny) = ss.normal();
                let (tnx, tny) = ts.normal();
                let dx = tp.0 - sp.0;
                let dy = tp.1 - sp.1;
                if dx * snx + dy * sny > 2.0 && -dx * tnx - dy * tny > 2.0 {
                    raw_list[0] = Some(vec![sp, tp]);
                }
            }
            raw_list[1] = Some(vec![sp, (tp.0, sp.1), tp]);
            raw_list[2] = Some(vec![sp, (sp.0, tp.1), tp]);
            for raw in raw_list.into_iter().flatten() {
                let pts = simplify_ortho(raw);
                if pts.len() < 2 || !has_no_hairpin(&pts) {
                    continue;
                }
                if pts.len() >= 3 && !ortho_stubs_ok(&pts, ss, ts, 22.0) {
                    continue;
                }
                if !ortho_path_clear(&pts, u, v, ss, ts, node_rects, padded_nodes)
                    || path_hits_any_rect(&pts, group_headers)
                {
                    continue;
                }
                let mut x_cnt = 0usize;
                let mut extra_partner = 0.0f32;
                let mut tmp_hits = Vec::new();
                for w in pts.windows(2) {
                    collect_seg_crossed_edges(w[0].0, w[0].1, w[1].0, w[1].1, used_segs, &mut tmp_hits);
                    x_cnt += tmp_hits.len();
                    for &(pe, ppen) in avoid_edges {
                        if tmp_hits.contains(&pe) {
                            extra_partner += ppen;
                        }
                    }
                }
                let collin_pen = if pts
                    .windows(2)
                    .any(|w| seg_overlaps_used_tol(w[0].0, w[0].1, w[1].0, w[1].1, used_segs, 2.5))
                {
                    450.0
                } else {
                    0.0
                };
                let cost = score_ortho_path(&pts, group_headers, used_segs, &[], cross_weight, node_rects.len() > 24)
                    + s_pen
                    + t_pen
                    + extra_partner
                    + collin_pen;
                if best_fast.as_ref().map_or(true, |(bc, _, _, _, _, _, _)| cost < *bc) {
                    best_fast = Some((cost, x_cnt, ss, ts, sp, tp, pts));
                }
            }
        }
    }

    // Immediate commit if a clean 0-crossing 0/1-bend direct wire exists across any open face pair.
    if let Some((_, 0, ss, ts, sp, tp, pts)) = best_fast.clone() {
        record_segments(ei, &pts, used_segs);
        return Some((finalize_ortho(ei, ss, ts, pts), true, ss, ts, sp, tp));
    }

    // Phase B: Single-wave Multi-Source / Multi-Sink Hanan A* over all candidate anchors.
    let hard_hdr = node_rects.len() > 24;
    let astar_res = astar_ortho_free_anchors(
        &s_cands,
        &t_cands,
        pref_s,
        pref_t,
        u,
        v,
        node_rects,
        padded_nodes,
        group_boxes,
        foreign_groups,
        group_headers,
        global_bounds,
        used_segs,
        live_loads,
        hard_hdr,
        cross_weight,
        avoid_edges,
    )
    .or_else(|| {
        astar_ortho_free_anchors(
            &s_cands,
            &t_cands,
            pref_s,
            pref_t,
            u,
            v,
            node_rects,
            astar_tight_nodes,
            group_boxes,
            foreign_groups,
            group_headers,
            global_bounds,
            used_segs,
            live_loads,
            false,
            cross_weight,
            avoid_edges,
        )
    });

    if let Some((ss, ts, sp, tp, pts)) = astar_res {
        if pts.len() < 3 || ortho_stubs_ok(&pts, ss, ts, 22.0) {
            if let Some((f_cost, f_cross, fs, ft, fsp, ftp, fpts)) = best_fast {
                let mut a_cost = score_ortho_path(&pts, group_headers, used_segs, &[], cross_weight, node_rects.len() > 24)
                    + live_loads[u][ss as usize] as f32 * 55.0
                    + live_loads[v][ts as usize] as f32 * 55.0
                    + align_pen(ss, true)
                    + align_pen(ts, false);
                let mut a_cross = 0usize;
                let mut tmp_hits = Vec::new();
                for w in pts.windows(2) {
                    collect_seg_crossed_edges(w[0].0, w[0].1, w[1].0, w[1].1, used_segs, &mut tmp_hits);
                    a_cross += tmp_hits.len();
                    for &(pe, ppen) in avoid_edges {
                        if tmp_hits.contains(&pe) {
                            a_cost += ppen;
                        }
                    }
                }
                let a_collin = pts
                    .windows(2)
                    .any(|w| seg_overlaps_used_tol(w[0].0, w[0].1, w[1].0, w[1].1, used_segs, 2.5));
                if (f_cross == 0 && (a_cross > 0 || a_collin)) || f_cost <= a_cost {
                    record_segments(ei, &fpts, used_segs);
                    return Some((finalize_ortho(ei, fs, ft, fpts), true, fs, ft, fsp, ftp));
                }
            }
            record_segments(ei, &pts, used_segs);
            return Some((finalize_ortho(ei, ss, ts, pts), false, ss, ts, sp, tp));
        }
    }

    if let Some((_, _, ss, ts, sp, tp, pts)) = best_fast {
        record_segments(ei, &pts, used_segs);
        return Some((finalize_ortho(ei, ss, ts, pts), true, ss, ts, sp, tp));
    }

    None
}

#[allow(clippy::too_many_arguments)]
fn astar_ortho_free_anchors(
    s_cands: &[(Side, (f32, f32), (f32, f32))],
    t_cands: &[(Side, (f32, f32), (f32, f32))],
    pref_s: Side,
    pref_t: Side,
    u: usize,
    v: usize,
    node_rects: &[Rect],
    obstacles: &[Rect],
    group_boxes: &[Rect],
    foreign_groups: &[Rect],
    group_headers: &[Rect],
    global_bounds: Rect,
    used_segs: &[SegRecord],
    live_loads: &[[usize; 4]],
    hard_block_headers: bool,
    cross_weight: f32,
    avoid_edges: &[(usize, f32)],
) -> Option<(Side, Side, (f32, f32), (f32, f32), Vec<(f32, f32)>)> {
    let ru = node_rects[u];
    let rv = node_rects[v];
    let span_box = Rect::new(
        ru.min_x.min(rv.min_x),
        ru.min_y.min(rv.min_y),
        ru.max_x.max(rv.max_x),
        ru.max_y.max(rv.max_y),
    );
    let (mut xs, mut ys) = build_local_hanan_axes(
        (ru.cx(), ru.cy()),
        (rv.cx(), rv.cy()),
        node_rects,
        group_boxes,
        foreign_groups,
        group_headers,
        global_bounds,
        true,
    );
    for &(_, _, st) in s_cands.iter().chain(t_cands.iter()) {
        xs.push(st.0);
        ys.push(st.1);
    }
    if !avoid_edges.is_empty() {
        let bypass_box = span_box.expand(240.0, 180.0);
        for seg in used_segs {
            if avoid_edges.iter().any(|&(ae, _)| ae == seg.ei) {
                if seg.horiz {
                    ys.push(seg.ay - 16.0);
                    ys.push(seg.ay + 16.0);
                } else {
                    xs.push(seg.ax - 16.0);
                    xs.push(seg.ax + 16.0);
                }
            }
        }
        for r in node_rects {
            if r.intersects(&bypass_box) {
                ys.push(r.min_y - 34.0);
                ys.push(r.max_y + 34.0);
            }
        }
    }
    xs.push(global_bounds.min_x - 26.0);
    xs.push(global_bounds.max_x + 26.0);
    ys.push(global_bounds.min_y - 26.0);
    ys.push(global_bounds.max_y + 26.0);
    xs.sort_by(|a, b| a.total_cmp(b));
    xs.dedup_by(|a, b| (*a - *b).abs() < 2.0);
    ys.sort_by(|a, b| a.total_cmp(b));
    ys.dedup_by(|a, b| (*a - *b).abs() < 2.0);
    let nx = xs.len();
    let ny = ys.len();
    if nx < 2 || ny < 2 {
        return None;
    }

    let grid_bounds = Rect::new(xs[0], ys[0], xs[nx - 1], ys[ny - 1]);
    let u_box = ru.expand(-0.5, -0.5);
    let v_box = rv.expand(-0.5, -0.5);
    let local_obs: Vec<Rect> = obstacles
        .iter()
        .enumerate()
        .filter(|&(k, r)| k != u && k != v && r.intersects(&grid_bounds))
        .map(|(_, &r)| r)
        .collect();
    let eb = grid_bounds.expand(26.0, 26.0);
    let local_used: Vec<SegRecord> = used_segs
        .iter()
        .filter(|s| {
            let sx0 = s.ax.min(s.bx);
            let sx1 = s.ax.max(s.bx);
            let sy0 = s.ay.min(s.by);
            let sy1 = s.ay.max(s.by);
            sx1 >= eb.min_x && sx0 <= eb.max_x && sy1 >= eb.min_y && sy0 <= eb.max_y
        })
        .map(|s| SegRecord {
            ei: s.ei,
            ax: s.ax,
            ay: s.ay,
            bx: s.bx,
            by: s.by,
            horiz: s.horiz,
        })
        .collect();

    // Map target stub grid cells -> best target candidate index.
    let mut goal_map: HashMap<(usize, usize), Vec<usize>> = HashMap::new();
    let mut t_coords: Vec<(f32, f32)> = Vec::with_capacity(t_cands.len());
    for (ti_c, &(ts, tp, st)) in t_cands.iter().enumerate() {
        let gi = nearest_idx(&xs, st.0);
        let gj = nearest_idx(&ys, st.1);
        let gx = xs[gi];
        let gy = ys[gj];
        // Stub line from tp to (gx, gy) must be clear and outside obstacles.
        if local_obs.iter().any(|ob| ob.contains_point(gx, gy) || segment_intersects_rect(tp.0, tp.1, gx, gy, *ob)) {
            continue;
        }
        let _ = ts;
        goal_map.entry((gi, gj)).or_default().push(ti_c);
        t_coords.push((gx, gy));
    }
    if goal_map.is_empty() {
        return None;
    }

    let min_h_to_goals = |x: f32, y: f32| -> f32 {
        t_coords
            .iter()
            .map(|&(gx, gy)| (x - gx).abs() + (y - gy).abs())
            .fold(f32::INFINITY, f32::min)
    };

    #[derive(Clone, Copy)]
    struct HeapItem {
        f: f32,
        g: f32,
        state: usize,
    }
    impl PartialEq for HeapItem {
        fn eq(&self, other: &Self) -> bool { self.f == other.f }
    }
    impl Eq for HeapItem {}
    impl PartialOrd for HeapItem {
        fn partial_cmp(&self, other: &Self) -> Option<Ordering> { Some(self.cmp(other)) }
    }
    impl Ord for HeapItem {
        fn cmp(&self, other: &Self) -> Ordering {
            other.f.partial_cmp(&self.f).unwrap_or(Ordering::Equal)
        }
    }

    let total_states = nx * ny * 3;
    let mut g_score = vec![f32::INFINITY; total_states];
    let mut parent = vec![u32::MAX; total_states];
    let mut start_cand_of = vec![u8::MAX; total_states];
    let mut crossed_ei = vec![u32::MAX; total_states];
    let mut open = BinaryHeap::new();

    let dx_uv = rv.cx() - ru.cx();
    let dy_uv = rv.cy() - ru.cy();
    let is_large_graph = node_rects.len() > 24;
    let bend_base = if is_large_graph { 165.0 } else { 110.0 };
    let h_weight = if span_box.width() + span_box.height() > 900.0 { 1.08 } else { 1.02 };

    let mut seeded = 0usize;
    for (si_c, &(ss, sp, st)) in s_cands.iter().enumerate() {
        let si = nearest_idx(&xs, st.0);
        let sj = nearest_idx(&ys, st.1);
        let sx = xs[si];
        let sy = ys[sj];
        if local_obs.iter().any(|ob| ob.contains_point(sx, sy) || segment_intersects_rect(sp.0, sp.1, sx, sy, *ob)) {
            continue;
        }
        let (snx, sny) = ss.normal();
        let align = dx_uv * snx + dy_uv * sny;
        let align_pen = if align < -20.0 { 38.0 } else if align < 0.0 { 14.0 } else { 0.0 };
        let g0 = live_loads[u][ss as usize] as f32 * 55.0
            + align_pen
            + if ss == pref_s { -12.0 } else { 0.0 };
        let state = (sj * nx + si) * 3 + 2;
        if g0 < g_score[state] {
            g_score[state] = g0;
            start_cand_of[state] = si_c as u8;
            let h = min_h_to_goals(sx, sy) * h_weight;
            open.push(HeapItem { f: g0 + h, g: g0, state });
            seeded += 1;
        }
    }
    if seeded == 0 {
        return None;
    }

    let mut best_goal: Option<(f32, usize, usize)> = None; // (total_cost, goal_state, target_cand_idx)
    let mut tmp_hits: Vec<usize> = Vec::with_capacity(8);
    let mut pops = 0usize;
    let max_pops = 26_000usize;
    let dirs = [(1isize, 0isize, 0usize), (-1, 0, 0), (0, 1, 1), (0, -1, 1)];

    while let Some(item) = open.pop() {
        if let Some((bc, _, _)) = best_goal {
            if item.f >= bc {
                break;
            }
        }
        pops += 1;
        if pops > max_pops {
            break;
        }
        if item.g > g_score[item.state] + 1e-4 {
            continue;
        }
        let cell = item.state / 3;
        let dir = item.state % 3;
        let i = cell % nx;
        let j = cell / nx;
        let ax = xs[i];
        let ay = ys[j];
        let sc_idx = start_cand_of[item.state] as usize;
        if sc_idx >= s_cands.len() {
            continue;
        }
        let (s_side, _, _) = s_cands[sc_idx];
        let (snx, sny) = s_side.normal();
        let s_dir = usize::from(!s_side.is_horizontal());

        // Evaluate landing on any target stub at `(i, j)`.
        if let Some(t_idxs) = goal_map.get(&(i, j)) {
            let p_state = parent[item.state];
            let (pdx, pdy) = if p_state != u32::MAX {
                let pc = p_state as usize / 3;
                let ddx = ax - xs[pc % nx];
                let ddy = ay - ys[pc / nx];
                (
                    if ddx.abs() < 1e-4 { 0.0 } else { ddx.signum() },
                    if ddy.abs() < 1e-4 { 0.0 } else { ddy.signum() },
                )
            } else {
                (snx, sny)
            };
            for &ti_c in t_idxs {
                let (ts, _, _) = t_cands[ti_c];
                let (tnx, tny) = ts.normal();
                let t_dir = usize::from(!ts.is_horizontal());
                let cur_dir = if dir == 2 { s_dir } else { dir };
                let arr_pen = if cur_dir != t_dir { 125.0 } else { 0.0 };
                let align_t = -(dx_uv * tnx + dy_uv * tny);
                let align_t_pen = if align_t < -20.0 { 38.0 } else if align_t < 0.0 { 14.0 } else { 0.0 };
                // Ensure we arrive moving inward (`-tnx, -tny`) or orthogonally, not backward out of v.
                if pdx * (-tnx) + pdy * (-tny) < -0.5 {
                    continue;
                }
                let tot = item.g
                    + arr_pen
                    + live_loads[v][ts as usize] as f32 * 55.0
                    + align_t_pen
                    + if ts == pref_t { -12.0 } else { 0.0 };
                if best_goal.map_or(true, |(bc, _, _)| tot < bc) {
                    best_goal = Some((tot, item.state, ti_c));
                }
            }
        }

        let prev_step_dir = if parent[item.state] != u32::MAX {
            let pc = parent[item.state] as usize / 3;
            let ddx = ax - xs[pc % nx];
            let ddy = ay - ys[pc / nx];
            (
                if ddx.abs() < 1e-4 { 0.0 } else { ddx.signum() },
                if ddy.abs() < 1e-4 { 0.0 } else { ddy.signum() },
            )
        } else {
            (snx, sny)
        };

        for (di, dj, ndir) in dirs {
            let ni_s = i as isize + di;
            let nj_s = j as isize + dj;
            if ni_s < 0 || nj_s < 0 || ni_s >= nx as isize || nj_s >= ny as isize {
                continue;
            }
            let ni = ni_s as usize;
            let nj = nj_s as usize;
            // Disallow reversing straight back along the source stub.
            if dir == 2 && (di as f32) * snx + (dj as f32) * sny < -0.5 {
                continue;
            }
            // Disallow 180° step reversal.
            if dir != 2 && (di as f32) * prev_step_dir.0 + (dj as f32) * prev_step_dir.1 < -0.5 {
                continue;
            }
            let bx = xs[ni];
            let by = ys[nj];
            if segment_intersects_rect(ax, ay, bx, by, u_box)
                || segment_intersects_rect(ax, ay, bx, by, v_box)
                || local_obs.iter().any(|ob| segment_intersects_rect(ax, ay, bx, by, *ob))
            {
                continue;
            }
            let hits_hdr = group_headers
                .iter()
                .any(|h| h.width() > 0.0 && segment_intersects_rect(ax, ay, bx, by, *h));
            if hard_block_headers && hits_hdr {
                continue;
            }
            let seg_len = (bx - ax).abs() + (by - ay).abs();
            let prev_dir = if dir == 2 { s_dir } else { dir };
            let mut turn_cost = if prev_dir != ndir { bend_base } else { 0.0 };
            // U-turn (+240) when consecutive 90° turns rotate the same way.
            if prev_dir != ndir && is_large_graph {
                let c_next = prev_step_dir.0 * (dj as f32) - prev_step_dir.1 * (di as f32);
                if c_next.abs() > 0.5 {
                    let cur_sign = if c_next > 0.0 { 1i8 } else { -1i8 };
                    let mut p = parent[item.state];
                    let mut child_dx = prev_step_dir.0;
                    let mut child_dy = prev_step_dir.1;
                    let mut steps = 0u8;
                    while p != u32::MAX && steps < 10 {
                        let pp = parent[p as usize];
                        let pc = p as usize / 3;
                        let px = xs[pc % nx];
                        let py = ys[pc / nx];
                        let (pdx, pdy) = if pp != u32::MAX {
                            let ppc = pp as usize / 3;
                            let ddx = px - xs[ppc % nx];
                            let ddy = py - ys[ppc / nx];
                            (
                                if ddx.abs() < 1e-4 { 0.0 } else { ddx.signum() },
                                if ddy.abs() < 1e-4 { 0.0 } else { ddy.signum() },
                            )
                        } else {
                            (snx, sny)
                        };
                        let c_prev = pdx * child_dy - pdy * child_dx;
                        if c_prev.abs() > 0.5 {
                            if (if c_prev > 0.0 { 1i8 } else { -1i8 }) == cur_sign {
                                turn_cost += 240.0;
                            }
                            break;
                        }
                        child_dx = pdx;
                        child_dy = pdy;
                        p = pp;
                        steps += 1;
                    }
                }
            }

            let header_cost = if hits_hdr { if is_large_graph { 6000.0 } else { 2400.0 } } else { 0.0 };
            let foreign_cost = if !foreign_groups.is_empty()
                && foreign_groups.iter().any(|fg| segment_intersects_rect(ax, ay, bx, by, *fg))
            {
                900.0 + seg_len * 2.2
            } else {
                0.0
            };
            // Avoid hugging group borders in parallel (< 12 px) in free-anchor A* (Palmer common region).
            let border_hug_cost = if seg_len > 8.0 && !group_boxes.is_empty() {
                let horiz = ndir == 0;
                let mid_x = (ax + bx) * 0.5;
                let mid_y = (ay + by) * 0.5;
                let hugs = group_boxes.iter().any(|gb| {
                    if gb.width() <= 0.0 {
                        return false;
                    }
                    if horiz {
                        mid_x > gb.min_x + 4.0
                            && mid_x < gb.max_x - 4.0
                            && ((mid_y - gb.min_y).abs() < 12.0 || (mid_y - gb.max_y).abs() < 12.0)
                    } else {
                        mid_y > gb.min_y + 4.0
                            && mid_y < gb.max_y - 4.0
                            && ((mid_x - gb.min_x).abs() < 12.0 || (mid_x - gb.max_x).abs() < 12.0)
                    }
                });
                if hugs {
                    seg_len * 2.4 + 28.0
                } else {
                    0.0
                }
            } else {
                0.0
            };
            let shared_cost = seg_parallel_proximity_pen(ax, ay, bx, by, &local_used, is_large_graph);
            collect_seg_crossed_edges(ax, ay, bx, by, &local_used, &mut tmp_hits);
            let mut cross_cost = (tmp_hits.len() as f32) * cross_weight;
            // Digon killer: walk back up to 16 parent vertices for already-crossed edges -> +3000.
            let mut first_hit = u32::MAX;
            for &hei in &tmp_hits {
                if first_hit == u32::MAX {
                    first_hit = hei as u32;
                }
                for &(ae, pen) in avoid_edges {
                    if hei == ae {
                        cross_cost += pen;
                    }
                }
                let mut cur_s = item.state;
                let mut back = 0u8;
                while cur_s != usize::MAX && back < 16 {
                    if crossed_ei[cur_s] == hei as u32 {
                        cross_cost += 3000.0;
                        break;
                    }
                    let ps = parent[cur_s];
                    if ps == u32::MAX {
                        break;
                    }
                    cur_s = ps as usize;
                    back += 1;
                }
            }

            let next_state = (nj * nx + ni) * 3 + ndir;
            let cand_g = item.g + seg_len + turn_cost + header_cost + foreign_cost + border_hug_cost + shared_cost + cross_cost;
            if cand_g < g_score[next_state] {
                g_score[next_state] = cand_g;
                parent[next_state] = item.state as u32;
                start_cand_of[next_state] = sc_idx as u8;
                crossed_ei[next_state] = first_hit;
                let h = min_h_to_goals(bx, by) * h_weight;
                open.push(HeapItem { f: cand_g + h, g: cand_g, state: next_state });
            }
        }
    }

    let (_, goal_state, ti_c) = best_goal?;
    let sc_idx = start_cand_of[goal_state] as usize;
    let (ss, sp, _) = s_cands.get(sc_idx).copied()?;
    let (ts, tp, _) = t_cands.get(ti_c).copied()?;
    let mut rev_pts = Vec::new();
    let mut cur = goal_state;
    let mut guard = 0usize;
    while guard < 512 {
        let cell = cur / 3;
        rev_pts.push((xs[cell % nx], ys[cell / nx]));
        let p = parent[cur];
        if p == u32::MAX {
            break;
        }
        cur = p as usize;
        guard += 1;
    }
    rev_pts.reverse();
    let mut raw = Vec::with_capacity(rev_pts.len() + 2);
    raw.push(sp);
    raw.extend(rev_pts);
    raw.push(tp);
    let pts = simplify_ortho(raw);
    if pts.len() < 2 || !has_no_hairpin(&pts) {
        return None;
    }
    if !ortho_path_clear(&pts, u, v, ss, ts, node_rects, node_rects) {
        return None;
    }
    Some((ss, ts, sp, tp, pts))
}

/// Post-route cold optimizer eliminating digons (double-crossings), same-face trunk-order
/// inversions, and adjacent-corner inversions (e.g. `Top <-> Right`) while strictly keeping
/// `0` collinear overlaps and `>= 22 px` port stubs.
#[allow(clippy::too_many_arguments)]
fn untangle_node_ports_and_digons(
    out: &mut [RoutedEdge],
    edges: &[crate::ir::EdgeIR],
    groups: &[crate::ir::GroupNode],
    edge_sides: &mut [(Side, Side, bool)],
    start_ports: &mut [(f32, f32)],
    end_ports: &mut [(f32, f32)],
    node_rects: &[Rect],
    padded_nodes: &[Rect],
    astar_tight_nodes: &[Rect],
    group_boxes: &[Rect],
    group_headers: &[Rect],
    global_bounds: Rect,
    mem_pts: &mut [Vec<(f32, f32)>],
    mem_sides: &mut [Option<(Side, Side)>],
    face_cap: usize,
    rich_compound: bool,
    allow_free_anchor_opt: bool,
) {
    let n = node_rects.len();
    let m = edges.len();
    let collin_tol = if rich_compound { 10.0 } else { 6.0 };
    let build_foreign = |e: &crate::ir::EdgeIR| -> Vec<Rect> {
        if !groups.is_empty() {
            groups
                .iter()
                .enumerate()
                .filter(|&(gi, grp)| {
                    group_boxes[gi].width() > 0.0
                        && !grp.all_leaves.contains(&e.from)
                        && !grp.all_leaves.contains(&e.to)
                })
                .map(|(gi, _)| group_boxes[gi])
                .collect()
        } else {
            Vec::new()
        }
    };
    let count_foreign_hits = |pts: &[(f32, f32)], e: &crate::ir::EdgeIR| -> usize {
        if groups.is_empty() {
            return 0;
        }
        let mut hits = 0usize;
        for (gi, grp) in groups.iter().enumerate() {
            if grp.all_leaves.contains(&e.from) || grp.all_leaves.contains(&e.to) {
                continue;
            }
            let gb = group_boxes[gi];
            if gb.width() <= 12.0 || gb.height() <= 12.0 {
                continue;
            }
            let inner = gb.expand(-4.0, -4.0);
            if pts.windows(2).any(|w| segment_intersects_rect(w[0].0, w[0].1, w[1].0, w[1].1, inner)) {
                hits += 1;
            }
        }
        hits
    };
    let port_pitch_ok = |node: usize, side: Side, pt: (f32, f32), skip_ei: usize, out_slice: &[RoutedEdge], sides_slice: &[(Side, Side, bool)]| -> bool {
        let coord = if side.is_horizontal() { pt.1 } else { pt.0 };
        for (oei, oe) in edges.iter().enumerate() {
            if oei == skip_ei || !out_slice[oei].is_ortho {
                continue;
            }
            let (oss, ots, _) = sides_slice[oei];
            if oe.from == node && oss == side {
                if let Some(p) = out_slice[oei].control_pts.first() {
                    let oc = if side.is_horizontal() { p.1 } else { p.0 };
                    if (coord - oc).abs() < 14.0 {
                        return false;
                    }
                }
            }
            if oe.to == node && ots == side {
                if let Some(p) = out_slice[oei].control_pts.last() {
                    let oc = if side.is_horizontal() { p.1 } else { p.0 };
                    if (coord - oc).abs() < 14.0 {
                        return false;
                    }
                }
            }
        }
        true
    };

    // Pass 1a: Digon breaker — re-route the higher-crossing edge of any pair crossing >= 2 times
    // with a strong `+4500` partner-avoidance penalty using the free-anchor router.
    for _ in 0..3 {
        let mut digon_pairs: Vec<(usize, usize)> = Vec::new();
        for i in 0..m {
            if !out[i].is_ortho || edges[i].is_residual || edges[i].from == edges[i].to {
                continue;
            }
            for j in (i + 1)..m {
                if !out[j].is_ortho || edges[j].is_residual || edges[j].from == edges[j].to {
                    continue;
                }
                if count_pair_ortho_crossings(&out[i].control_pts, &out[j].control_pts) >= 2 {
                    digon_pairs.push((i, j));
                }
            }
        }
        if digon_pairs.is_empty() {
            break;
        }
        let mut fixed_any = false;
        for (a, b) in digon_pairs.into_iter().take(16) {
            if count_pair_ortho_crossings(&out[a].control_pts, &out[b].control_pts) < 2 {
                continue;
            }
            let (cur_dig, cur_tot) = count_ortho_digons_and_crossings(out);
            let ca = count_ortho_trial_crossings(a, &out[a].control_pts, out);
            let cb = count_ortho_trial_crossings(b, &out[b].control_pts, out);
            let tries = if ca >= cb { [(a, b), (b, a)] } else { [(b, a), (a, b)] };
            for (target, partner) in tries {
                let e = &edges[target];
                let (cur_s, cur_t, residual) = edge_sides[target];
                let mut other_segs: Vec<SegRecord> = Vec::with_capacity(m * 4);
                let mut routed_opt: Vec<Option<RoutedEdge>> = Vec::with_capacity(m);
                let mut live_loads = vec![[0usize; 4]; n];
                for oei in 0..m {
                    if oei == target {
                        routed_opt.push(None);
                    } else {
                        record_segments(oei, &out[oei].control_pts, &mut other_segs);
                        let (oss, ots, _) = edge_sides[oei];
                        live_loads[edges[oei].from][oss as usize] += 1;
                        live_loads[edges[oei].to][ots as usize] += 1;
                        routed_opt.push(Some(out[oei].clone()));
                    }
                }
                let foreign_groups = build_foreign(e);
                let avoid_list: Vec<(usize, f32)> = (0..m)
                    .filter(|&oei| {
                        oei != target
                            && out[oei].is_ortho
                            && !edges[oei].is_residual
                            && edges[oei].from != edges[oei].to
                            && count_pair_ortho_crossings(&out[target].control_pts, &out[oei].control_pts) >= 2
                    })
                    .map(|oei| (oei, 4500.0))
                    .collect();
                let _ = partner;
                if let Some((cand, _, ns, nt, nsp, ntp)) = route_orthogonal_edge_free_anchors(
                    target,
                    e.from,
                    e.to,
                    cur_s,
                    cur_t,
                    node_rects,
                    padded_nodes,
                    astar_tight_nodes,
                    group_boxes,
                    &foreign_groups,
                    group_headers,
                    global_bounds,
                    &mut other_segs,
                    &routed_opt,
                    edges,
                    edge_sides,
                    &live_loads,
                    face_cap,
                    1250.0,
                    &avoid_list,
                ) {
                    if (cand.control_pts.len() < 3 || ortho_stubs_ok(&cand.control_pts, ns, nt, 22.0))
                        && port_pitch_ok(e.from, ns, nsp, target, out, edge_sides)
                        && port_pitch_ok(e.to, nt, ntp, target, out, edge_sides)
                        && ortho_path_clear(&cand.control_pts, e.from, e.to, ns, nt, node_rects, &node_rects)
                        && !path_hits_any_rect(&cand.control_pts, group_headers)
                        && !ortho_trial_has_immovable_collinear_overlap(target, &cand.control_pts, out, 4.5, false)
                    {
                        let old = std::mem::replace(&mut out[target], cand);
                        let (ndig, ntot) = count_ortho_digons_and_crossings(out);
                        if (ndig, ntot) < (cur_dig, cur_tot) || (ndig < cur_dig && ntot <= cur_tot + 1) {
                            edge_sides[target] = (ns, nt, residual);
                            start_ports[target] = nsp;
                            end_ports[target] = ntp;
                            mem_pts[target] = out[target].control_pts.clone();
                            mem_sides[target] = Some((ns, nt));
                            fixed_any = true;
                            break;
                        } else {
                            out[target] = old;
                        }
                    }
                }
            }
        }
        if !fixed_any {
            break;
        }
    }

    // Pass 1b: Monotonic Free-Anchor bend/crossing/U-turn optimizer over the COMPLETE live routed graph.
    if allow_free_anchor_opt {
        for _ in 0..2 {
            let mut candidates: Vec<(usize, usize, usize, usize)> = (0..m)
                .filter_map(|ei| {
                    if !out[ei].is_ortho || edges[ei].is_residual || edges[ei].from == edges[ei].to {
                        return None;
                    }
                    let cc = count_ortho_trial_crossings(ei, &out[ei].control_pts, out);
                    let cu = crate::cognitive::count_ortho_u_turns(&out[ei].control_pts);
                    let cb = out[ei].control_pts.len().saturating_sub(2);
                    let cf = count_foreign_hits(&out[ei].control_pts, &edges[ei]);
                    if cf >= 1 || cc >= 2 || cu >= 1 || cb >= 3 {
                        Some((cf * 3 + cc, cu, cb, ei))
                    } else {
                        None
                    }
                })
                .collect();
            candidates.sort_by(|a, b| {
                b.0.cmp(&a.0)
                    .then_with(|| b.1.cmp(&a.1))
                    .then_with(|| b.2.cmp(&a.2))
                    .then_with(|| a.3.cmp(&b.3))
            });
            let mut any_opt = false;
            for (_, _, _, ei) in candidates.into_iter().take(36) {
                let e = &edges[ei];
                let (cur_s, cur_t, residual) = edge_sides[ei];
                let (cur_dig, _) = count_ortho_digons_and_crossings(out);
                let cur_cross = count_ortho_trial_crossings(ei, &out[ei].control_pts, out);
                let cur_uturns = crate::cognitive::count_ortho_u_turns(&out[ei].control_pts);
                let cur_bends = out[ei].control_pts.len().saturating_sub(2);
                let cur_foreign = count_foreign_hits(&out[ei].control_pts, e);

                let mut other_segs: Vec<SegRecord> = Vec::with_capacity(m * 4);
                let mut routed_opt: Vec<Option<RoutedEdge>> = Vec::with_capacity(m);
                let mut live_loads = vec![[0usize; 4]; n];
                for oei in 0..m {
                    if oei == ei {
                        routed_opt.push(None);
                    } else {
                        record_segments(oei, &out[oei].control_pts, &mut other_segs);
                        let (oss, ots, _) = edge_sides[oei];
                        live_loads[edges[oei].from][oss as usize] += 1;
                        live_loads[edges[oei].to][ots as usize] += 1;
                        routed_opt.push(Some(out[oei].clone()));
                    }
                }
                let foreign_groups = build_foreign(e);
                if let Some((cand, _, ns, nt, nsp, ntp)) = route_orthogonal_edge_free_anchors(
                    ei,
                    e.from,
                    e.to,
                    cur_s,
                    cur_t,
                    node_rects,
                    padded_nodes,
                    astar_tight_nodes,
                    group_boxes,
                    &foreign_groups,
                    group_headers,
                    global_bounds,
                    &mut other_segs,
                    &routed_opt,
                    edges,
                    edge_sides,
                    &live_loads,
                    face_cap,
                    1250.0,
                    &[],
                ) {
                    if (cand.control_pts.len() >= 3 && !ortho_stubs_ok(&cand.control_pts, ns, nt, 22.0))
                        || !port_pitch_ok(e.from, ns, nsp, ei, out, edge_sides)
                        || !port_pitch_ok(e.to, nt, ntp, ei, out, edge_sides)
                        || !ortho_path_clear(&cand.control_pts, e.from, e.to, ns, nt, node_rects, &node_rects)
                        || path_hits_any_rect(&cand.control_pts, group_headers)
                        || ortho_trial_has_immovable_collinear_overlap(ei, &cand.control_pts, out, collin_tol, rich_compound)
                    {
                        continue;
                    }
                    let new_cross = count_ortho_trial_crossings(ei, &cand.control_pts, out);
                    let new_uturns = crate::cognitive::count_ortho_u_turns(&cand.control_pts);
                    let new_bends = cand.control_pts.len().saturating_sub(2);
                    let new_foreign = count_foreign_hits(&cand.control_pts, e);
                    if new_cross > cur_cross || new_foreign > cur_foreign {
                        continue;
                    }
                    let old = std::mem::replace(&mut out[ei], cand);
                    let (ndig, _) = count_ortho_digons_and_crossings(out);
                    let strictly_better = ndig < cur_dig
                        || (ndig == cur_dig
                            && (new_foreign < cur_foreign
                                || (new_foreign == cur_foreign
                                    && (new_cross < cur_cross
                                        || (new_cross == cur_cross
                                            && (new_uturns < cur_uturns
                                                || (new_uturns == cur_uturns && new_bends < cur_bends)))))));
                    if ndig <= cur_dig && strictly_better {
                        edge_sides[ei] = (ns, nt, residual);
                        start_ports[ei] = nsp;
                        end_ports[ei] = ntp;
                        mem_pts[ei] = out[ei].control_pts.clone();
                        mem_sides[ei] = Some((ns, nt));
                        any_opt = true;
                    } else {
                        out[ei] = old;
                    }
                }
            }
            if !any_opt {
                break;
            }
        }
    }

    // Pass 2: Same-face trunk-order port re-sort so wires exiting the same face never cross right at the border.
    for ni in 0..n {
        let r = node_rects[ni];
        for side_i in 0..4u8 {
            let side = match side_i {
                0 => Side::Right,
                1 => Side::Left,
                2 => Side::Bottom,
                _ => Side::Top,
            };
            let mut inc: Vec<(usize, bool, f32)> = Vec::new();
            let mut immovable_coords: Vec<f32> = Vec::new();
            for (ei, e) in edges.iter().enumerate() {
                if !out[ei].is_ortho || e.from == e.to {
                    continue;
                }
                let (ss, ts, _) = edge_sides[ei];
                if out[ei].control_pts.len() < 3 {
                    if e.from == ni && ss == side {
                        if let Some(p) = out[ei].control_pts.first() {
                            immovable_coords.push(if side.is_horizontal() { p.1 } else { p.0 });
                        }
                    }
                    if e.to == ni && ts == side {
                        if let Some(p) = out[ei].control_pts.last() {
                            immovable_coords.push(if side.is_horizontal() { p.1 } else { p.0 });
                        }
                    }
                    continue;
                }
                if e.from == ni && ss == side {
                    let far = if out[ei].control_pts.len() >= 4 { out[ei].control_pts[2] } else { out[ei].control_pts[1] };
                    let key = if side.is_horizontal() { far.1 } else { far.0 };
                    inc.push((ei, true, key));
                } else if e.to == ni && ts == side {
                    let l = out[ei].control_pts.len();
                    let far = if l >= 4 { out[ei].control_pts[l - 3] } else { out[ei].control_pts[l - 2] };
                    let key = if side.is_horizontal() { far.1 } else { far.0 };
                    inc.push((ei, false, key));
                }
            }
            if inc.len() < 2 {
                continue;
            }
            let cur_cross: usize = inc.iter().map(|&(ei, _, _)| count_ortho_trial_crossings(ei, &out[ei].control_pts, out)).sum();
            inc.sort_by(|a, b| a.2.total_cmp(&b.2).then_with(|| a.0.cmp(&b.0)));
            let cnt = inc.len();
            let span = if cnt == 2 { 0.42 } else if cnt == 3 { 0.68 } else { 0.80 };
            let mut backups: Vec<(usize, bool, Vec<(f32, f32)>, (f32, f32))> = Vec::with_capacity(cnt);
            let mut all_ok = true;
            for (rank, &(ei, is_src, _)) in inc.iter().enumerate() {
                let frac = -span * 0.5 + span * (rank as f32 / (cnt - 1) as f32);
                let new_pt = match side {
                    Side::Right => (r.max_x, r.cy() + frac * r.height()),
                    Side::Left => (r.min_x, r.cy() + frac * r.height()),
                    Side::Bottom => (r.cx() + frac * r.width(), r.max_y),
                    Side::Top => (r.cx() + frac * r.width(), r.min_y),
                };
                let new_c = if side.is_horizontal() { new_pt.1 } else { new_pt.0 };
                if immovable_coords.iter().any(|&ic| (new_c - ic).abs() < 14.0) {
                    all_ok = false;
                    break;
                }
                let old_pts = out[ei].control_pts.clone();
                let old_pt = if is_src { start_ports[ei] } else { end_ports[ei] };
                let mut trial = old_pts.clone();
                let l = trial.len();
                if is_src {
                    trial[0] = new_pt;
                    if side.is_horizontal() {
                        trial[1].1 = new_pt.1;
                    } else {
                        trial[1].0 = new_pt.0;
                    }
                } else {
                    trial[l - 1] = new_pt;
                    if side.is_horizontal() {
                        trial[l - 2].1 = new_pt.1;
                    } else {
                        trial[l - 2].0 = new_pt.0;
                    }
                }
                let trial = simplify_ortho(trial);
                let e = &edges[ei];
                let (ss, ts, _) = edge_sides[ei];
                if !has_no_hairpin(&trial)
                    || (trial.len() >= 3 && !ortho_stubs_ok(&trial, ss, ts, 22.0))
                    || !ortho_path_clear(&trial, e.from, e.to, ss, ts, node_rects, padded_nodes)
                    || path_hits_any_rect(&trial, group_headers)
                    || ortho_trial_has_immovable_collinear_overlap(ei, &trial, out, collin_tol, false)
                {
                    all_ok = false;
                    break;
                }
                backups.push((ei, is_src, old_pts, old_pt));
                out[ei] = finalize_ortho(ei, ss, ts, trial);
                if is_src {
                    start_ports[ei] = new_pt;
                } else {
                    end_ports[ei] = new_pt;
                }
            }
            if all_ok {
                let new_cross: usize = inc.iter().map(|&(ei, _, _)| count_ortho_trial_crossings(ei, &out[ei].control_pts, out)).sum();
                if new_cross < cur_cross {
                    for &(ei, _, _) in &inc {
                        mem_pts[ei] = out[ei].control_pts.clone();
                    }
                    continue;
                }
            }
            // Restore if rejected.
            for (ei, is_src, old_pts, old_pt) in backups {
                let (ss, ts, _) = edge_sides[ei];
                out[ei] = finalize_ortho(ei, ss, ts, old_pts);
                if is_src {
                    start_ports[ei] = old_pt;
                } else {
                    end_ports[ei] = old_pt;
                }
            }
        }
    }

    // Pass 2b: Foreign-group same-face port swap — when edge `ei` still pierces a foreign group,
    // try swapping its anchor coordinate on either endpoint face with a sibling edge `ej` on the
    // same `(node, side)` and re-routing `ei` around the foreign group without adding crossings.
    if !groups.is_empty() {
        for _ in 0..2 {
            let mut swapped_any = false;
            let offending: Vec<usize> = (0..m)
                .filter(|&ei| {
                    out[ei].is_ortho
                        && !edges[ei].is_residual
                        && edges[ei].from != edges[ei].to
                        && count_foreign_hits(&out[ei].control_pts, &edges[ei]) > 0
                })
                .collect();
            for ei in offending {
                let cur_fi = count_foreign_hits(&out[ei].control_pts, &edges[ei]);
                if cur_fi == 0 {
                    continue;
                }
                let e_i = &edges[ei];
                let (ei_ss, ei_ts, ei_res) = edge_sides[ei];
                let endpoints = [(e_i.from, ei_ss, true), (e_i.to, ei_ts, false)];
                let mut solved = false;
                for (ni, side, ei_is_src) in endpoints {
                    if solved {
                        break;
                    }
                    let pi_old = if ei_is_src { start_ports[ei] } else { end_ports[ei] };
                    let siblings: Vec<(usize, bool)> = (0..m)
                        .filter_map(|ej| {
                            if ej == ei || !out[ej].is_ortho || edges[ej].from == edges[ej].to || out[ej].control_pts.len() < 3 {
                                return None;
                            }
                            let (ej_ss, ej_ts, _) = edge_sides[ej];
                            if edges[ej].from == ni && ej_ss == side {
                                Some((ej, true))
                            } else if edges[ej].to == ni && ej_ts == side {
                                Some((ej, false))
                            } else {
                                None
                            }
                        })
                        .collect();
                    for (ej, ej_is_src) in siblings {
                        let e_j = &edges[ej];
                        let (ej_ss, ej_ts, _) = edge_sides[ej];
                        let pj_old = if ej_is_src { start_ports[ej] } else { end_ports[ej] };
                        let (cur_dig, cur_tot) = count_ortho_digons_and_crossings(out);
                        let cur_fj = count_foreign_hits(&out[ej].control_pts, e_j);

                        // Shift sibling `ej` onto `ei`'s old anchor coordinate.
                        let old_ej_pts = out[ej].control_pts.clone();
                        let mut trial_j = old_ej_pts.clone();
                        let lj = trial_j.len();
                        if ej_is_src {
                            trial_j[0] = pi_old;
                            if side.is_horizontal() { trial_j[1].1 = pi_old.1; } else { trial_j[1].0 = pi_old.0; }
                        } else {
                            trial_j[lj - 1] = pi_old;
                            if side.is_horizontal() { trial_j[lj - 2].1 = pi_old.1; } else { trial_j[lj - 2].0 = pi_old.0; }
                        }
                        let trial_j = simplify_ortho(trial_j);
                        if !has_no_hairpin(&trial_j)
                            || (trial_j.len() >= 3 && !ortho_stubs_ok(&trial_j, ej_ss, ej_ts, 22.0))
                            || !ortho_path_clear(&trial_j, e_j.from, e_j.to, ej_ss, ej_ts, node_rects, padded_nodes)
                            || path_hits_any_rect(&trial_j, group_headers)
                        {
                            continue;
                        }
                        if ortho_trial_has_immovable_collinear_overlap(ej, &trial_j, out, collin_tol, false) {
                            continue;
                        }
                        let old_ej = std::mem::replace(
                            &mut out[ej],
                            finalize_ortho(ej, ej_ss, ej_ts, trial_j.clone()),
                        );

                        // Build obstacles excluding `ei` (with `ej` already parked at `pi_old`).
                        let mut other_segs: Vec<SegRecord> = Vec::with_capacity(m * 4);
                        for (oei, r) in out.iter().enumerate() {
                            if oei != ei {
                                record_segments(oei, &r.control_pts, &mut other_segs);
                            }
                        }
                        let sp_i = if ei_is_src { pj_old } else { start_ports[ei] };
                        let tp_i = if ei_is_src { end_ports[ei] } else { pj_old };
                        let foreign_groups = build_foreign(e_i);
                        let (cand_i, _) = route_orthogonal_edge(
                            ei,
                            e_i.from,
                            e_i.to,
                            sp_i,
                            tp_i,
                            ei_ss,
                            ei_ts,
                            22.0,
                            22.0,
                            ei_res,
                            0,
                            node_rects,
                            padded_nodes,
                            padded_nodes,
                            astar_tight_nodes,
                            group_boxes,
                            &foreign_groups,
                            group_headers,
                            group_headers,
                            global_bounds,
                            &mut other_segs,
                            &[],
                            1250.0,
                            true,
                        );
                        let valid_i = (cand_i.control_pts.len() < 3 || ortho_stubs_ok(&cand_i.control_pts, ei_ss, ei_ts, 22.0))
                            && ortho_path_clear(&cand_i.control_pts, e_i.from, e_i.to, ei_ss, ei_ts, node_rects, padded_nodes)
                            && !path_hits_any_rect(&cand_i.control_pts, group_headers)
                            && !ortho_trial_has_immovable_collinear_overlap(ei, &cand_i.control_pts, out, collin_tol, false);
                        if valid_i {
                            let new_fi = count_foreign_hits(&cand_i.control_pts, e_i);
                            let new_fj = count_foreign_hits(&out[ej].control_pts, e_j);
                            let old_i = std::mem::replace(&mut out[ei], cand_i);
                            let (ndig, ntot) = count_ortho_digons_and_crossings(out);
                            if (new_fi + new_fj, ndig, ntot) < (cur_fi + cur_fj, cur_dig, cur_tot)
                                && ntot <= cur_tot
                            {
                                start_ports[ei] = sp_i;
                                end_ports[ei] = tp_i;
                                if ej_is_src { start_ports[ej] = pi_old; } else { end_ports[ej] = pi_old; }
                                mem_pts[ei] = out[ei].control_pts.clone();
                                mem_pts[ej] = out[ej].control_pts.clone();
                                mem_sides[ei] = Some((ei_ss, ei_ts));
                                swapped_any = true;
                                solved = true;
                                break;
                            } else {
                                out[ei] = old_i;
                            }
                        }
                        out[ej] = old_ej;
                    }
                }
            }
            if !swapped_any {
                break;
            }
        }
    }

    // Pass 2c: Pairwise same-face port swap — untangles crossing pairs sharing `(node, side)`
    // even when full-face uniform re-sorting in Pass 2 was blocked by one adjacent obstacle/stub.
    for _ in 0..2 {
        let mut any_swapped = false;
        for ni in 0..n {
            for side_i in 0..4u8 {
                let side = match side_i {
                    0 => Side::Right,
                    1 => Side::Left,
                    2 => Side::Bottom,
                    _ => Side::Top,
                };
                let mut inc: Vec<(usize, bool)> = Vec::new();
                for (ei, e) in edges.iter().enumerate() {
                    if !out[ei].is_ortho || e.from == e.to || out[ei].control_pts.len() < 3 {
                        continue;
                    }
                    let (ss, ts, _) = edge_sides[ei];
                    if e.from == ni && ss == side {
                        inc.push((ei, true));
                    } else if e.to == ni && ts == side {
                        inc.push((ei, false));
                    }
                }
                if inc.len() < 2 {
                    continue;
                }
                for ai in 0..inc.len() {
                    for bi in (ai + 1)..inc.len() {
                        let (a, a_src) = inc[ai];
                        let (b, b_src) = inc[bi];
                        let pa = if a_src { start_ports[a] } else { end_ports[a] };
                        let pb = if b_src { start_ports[b] } else { end_ports[b] };
                        if (pa.0 - pb.0).abs() + (pa.1 - pb.1).abs() < 4.0 {
                            continue;
                        }
                        let (cur_dig, cur_tot) = count_ortho_digons_and_crossings(out);
                        let mut ta = out[a].control_pts.clone();
                        let la = ta.len();
                        if a_src {
                            ta[0] = pb;
                            if side.is_horizontal() { ta[1].1 = pb.1; } else { ta[1].0 = pb.0; }
                        } else {
                            ta[la - 1] = pb;
                            if side.is_horizontal() { ta[la - 2].1 = pb.1; } else { ta[la - 2].0 = pb.0; }
                        }
                        let mut tb = out[b].control_pts.clone();
                        let lb = tb.len();
                        if b_src {
                            tb[0] = pa;
                            if side.is_horizontal() { tb[1].1 = pa.1; } else { tb[1].0 = pa.0; }
                        } else {
                            tb[lb - 1] = pa;
                            if side.is_horizontal() { tb[lb - 2].1 = pa.1; } else { tb[lb - 2].0 = pa.0; }
                        }
                        let ta = simplify_ortho(ta);
                        let tb = simplify_ortho(tb);
                        let (ass, ats, _) = edge_sides[a];
                        let (bss, bts, _) = edge_sides[b];
                        let ea = &edges[a];
                        let eb = &edges[b];
                        if !has_no_hairpin(&ta)
                            || !has_no_hairpin(&tb)
                            || (ta.len() >= 3 && !ortho_stubs_ok(&ta, ass, ats, 22.0))
                            || (tb.len() >= 3 && !ortho_stubs_ok(&tb, bss, bts, 22.0))
                            || !ortho_path_clear(&ta, ea.from, ea.to, ass, ats, node_rects, astar_tight_nodes)
                            || !ortho_path_clear(&tb, eb.from, eb.to, bss, bts, node_rects, astar_tight_nodes)
                            || path_hits_any_rect(&ta, group_headers)
                            || path_hits_any_rect(&tb, group_headers)
                            || collin_excl_pair(a, b, &ta, out, 4.0)
                            || collin_excl_pair(a, b, &tb, out, 4.0)
                            || two_ortho_collinear(&ta, &tb, 4.0)
                        {
                            continue;
                        }
                        let old_a = std::mem::replace(&mut out[a], finalize_ortho(a, ass, ats, ta.clone()));
                        let old_b = std::mem::replace(&mut out[b], finalize_ortho(b, bss, bts, tb.clone()));
                        let (ndig, ntot) = count_ortho_digons_and_crossings(out);
                        if (ndig, ntot) < (cur_dig, cur_tot) {
                            if a_src { start_ports[a] = pb; } else { end_ports[a] = pb; }
                            if b_src { start_ports[b] = pa; } else { end_ports[b] = pa; }
                            mem_pts[a] = out[a].control_pts.clone();
                            mem_pts[b] = out[b].control_pts.clone();
                            any_swapped = true;
                        } else {
                            out[a] = old_a;
                            out[b] = old_b;
                            // Concentric L-turn swap: when a crossing pair shares `(node, side)`
                            // with >= 4 pts each, also swap their penultimate parallel track coord
                            // so both bends nest concentrically instead of crossing.
                            if count_pair_ortho_crossings(&out[a].control_pts, &out[b].control_pts) >= 1
                                && out[a].control_pts.len() >= 4
                                && out[b].control_pts.len() >= 4
                            {
                                let mut ca = out[a].control_pts.clone();
                                let mut cb = out[b].control_pts.clone();
                                let la2 = ca.len();
                                let lb2 = cb.len();
                                let horiz_face = side.is_horizontal();
                                let (a_i0, a_i1, a_i2) = if a_src { (0, 1, 2) } else { (la2 - 1, la2 - 2, la2 - 3) };
                                let (b_i0, b_i1, b_i2) = if b_src { (0, 1, 2) } else { (lb2 - 1, lb2 - 2, lb2 - 3) };
                                if horiz_face {
                                    let ta_track = ca[a_i1].0;
                                    let tb_track = cb[b_i1].0;
                                    ca[a_i0] = pb;
                                    ca[a_i1] = (tb_track, pb.1);
                                    ca[a_i2].0 = tb_track;
                                    cb[b_i0] = pa;
                                    cb[b_i1] = (ta_track, pa.1);
                                    cb[b_i2].0 = ta_track;
                                } else {
                                    let ta_track = ca[a_i1].1;
                                    let tb_track = cb[b_i1].1;
                                    ca[a_i0] = pb;
                                    ca[a_i1] = (pb.0, tb_track);
                                    ca[a_i2].1 = tb_track;
                                    cb[b_i0] = pa;
                                    cb[b_i1] = (pa.0, ta_track);
                                    cb[b_i2].1 = ta_track;
                                }
                                let ca = simplify_ortho(ca);
                                let cb = simplify_ortho(cb);
                                if has_no_hairpin(&ca)
                                    && has_no_hairpin(&cb)
                                    && (ca.len() < 3 || ortho_stubs_ok(&ca, ass, ats, 22.0))
                                    && (cb.len() < 3 || ortho_stubs_ok(&cb, bss, bts, 22.0))
                                    && ortho_path_clear(&ca, ea.from, ea.to, ass, ats, node_rects, astar_tight_nodes)
                                    && ortho_path_clear(&cb, eb.from, eb.to, bss, bts, node_rects, astar_tight_nodes)
                                    && !path_hits_any_rect(&ca, group_headers)
                                    && !path_hits_any_rect(&cb, group_headers)
                                    && !collin_excl_pair(a, b, &ca, out, 4.0)
                                    && !collin_excl_pair(a, b, &cb, out, 4.0)
                                    && !two_ortho_collinear(&ca, &cb, 4.0)
                                {
                                    let old_a2 = std::mem::replace(&mut out[a], finalize_ortho(a, ass, ats, ca));
                                    let old_b2 = std::mem::replace(&mut out[b], finalize_ortho(b, bss, bts, cb));
                                    let (ndig2, ntot2) = count_ortho_digons_and_crossings(out);
                                    if (ndig2, ntot2) < (cur_dig, cur_tot) {
                                        if a_src { start_ports[a] = pb; } else { end_ports[a] = pb; }
                                        if b_src { start_ports[b] = pa; } else { end_ports[b] = pa; }
                                        mem_pts[a] = out[a].control_pts.clone();
                                        mem_pts[b] = out[b].control_pts.clone();
                                        any_swapped = true;
                                    } else {
                                        out[a] = old_a2;
                                        out[b] = old_b2;
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        if !any_swapped {
            break;
        }
    }

    // Pass 2d: Cross-corner & re-routed pairwise perimeter port swap — swaps `(side, port)`
    // between two incident edges on a shared node (keeping BOTH face loads identical so hubs at
    // `face_cap` stay balanced!) and re-routes both edges monotonically via A*. Resolves corner
    // crossings (e.g. a directly-above edge forced onto `Left` crossing two leftmost edges landing
    // on `Top`) as well as same-face crossing pairs (`16:9 x 9:16`) that simple stub shifts miss.
    let sides_adjacent_or_same = |a: Side, b: Side| -> bool {
        if a == b {
            return true;
        }
        matches!(
            (a, b),
            (Side::Top, Side::Left)
                | (Side::Left, Side::Top)
                | (Side::Top, Side::Right)
                | (Side::Right, Side::Top)
                | (Side::Bottom, Side::Left)
                | (Side::Left, Side::Bottom)
                | (Side::Bottom, Side::Right)
                | (Side::Right, Side::Bottom)
        )
    };
    let cw_perim_pos = |r: Rect, side: Side, pt: (f32, f32)| -> f32 {
        let rw = r.width().max(1.0);
        let rh = r.height().max(1.0);
        match side {
            Side::Top => (pt.0 - r.min_x).clamp(0.0, rw),
            Side::Right => rw + (pt.1 - r.min_y).clamp(0.0, rh),
            Side::Bottom => rw + rh + (r.max_x - pt.0).clamp(0.0, rw),
            Side::Left => 2.0 * rw + rh + (r.max_y - pt.1).clamp(0.0, rh),
        }
    };
    let cw_bearing = |own: Rect, other: Rect| -> f32 {
        let base = (-own.height() * 0.5).atan2(-own.width() * 0.5);
        let ang = (other.cy() - own.cy()).atan2(other.cx() - own.cx());
        let mut cw = ang - base;
        while cw < 0.0 {
            cw += std::f32::consts::TAU;
        }
        while cw >= std::f32::consts::TAU {
            cw -= std::f32::consts::TAU;
        }
        cw
    };

    for _ in 0..3 {
        let mut any_swapped = false;
        for ni in 0..n {
            let r_own = node_rects[ni];
            let perim = 2.0 * (r_own.width().max(1.0) + r_own.height().max(1.0));
            let mut inc: Vec<(usize, bool, Side, (f32, f32))> = Vec::new();
            for (ei, e) in edges.iter().enumerate() {
                if !out[ei].is_ortho || e.is_residual || e.from == e.to || out[ei].control_pts.len() < 2 {
                    continue;
                }
                let (ss, ts, _) = edge_sides[ei];
                if e.from == ni {
                    inc.push((ei, true, ss, start_ports[ei]));
                } else if e.to == ni {
                    inc.push((ei, false, ts, end_ports[ei]));
                }
            }
            if inc.len() < 2 {
                continue;
            }
            for ai in 0..inc.len() {
                for bi in (ai + 1)..inc.len() {
                    let (a, a_src, side_a, port_a) = inc[ai];
                    let (b, b_src, side_b, port_b) = inc[bi];
                    if side_a != side_b && (!allow_free_anchor_opt || !sides_adjacent_or_same(side_a, side_b)) {
                        continue;
                    }
                    if side_a == side_b && (port_a.0 - port_b.0).abs() + (port_a.1 - port_b.1).abs() < 4.0 {
                        continue;
                    }
                    let pair_cross = count_pair_ortho_crossings(&out[a].control_pts, &out[b].control_pts);
                    let mut should_try = pair_cross >= 1;
                    if !should_try {
                        let ca = count_ortho_trial_crossings(a, &out[a].control_pts, out);
                        let cb = count_ortho_trial_crossings(b, &out[b].control_pts, out);
                        if ca >= 1 || cb >= 1 {
                            let ea_other = if a_src { edges[a].to } else { edges[a].from };
                            let eb_other = if b_src { edges[b].to } else { edges[b].from };
                            let pa_pos = cw_perim_pos(r_own, side_a, port_a);
                            let pb_pos = cw_perim_pos(r_own, side_b, port_b);
                            let ba = cw_bearing(r_own, node_rects[ea_other]);
                            let bb = cw_bearing(r_own, node_rects[eb_other]);
                            // Order along the shorter perimeter arc vs clockwise bearing delta.
                            let (p_first, b_first, p_second, b_second) = if pa_pos < pb_pos {
                                if pb_pos - pa_pos <= perim * 0.5 {
                                    (pa_pos, ba, pb_pos, bb)
                                } else {
                                    (pb_pos, bb, pa_pos, ba)
                                }
                            } else if pa_pos - pb_pos <= perim * 0.5 {
                                (pb_pos, bb, pa_pos, ba)
                            } else {
                                (pa_pos, ba, pb_pos, bb)
                            };
                            let _ = (p_first, p_second);
                            let mut cw_delta = b_second - b_first;
                            if cw_delta < -std::f32::consts::PI {
                                cw_delta += std::f32::consts::TAU;
                            } else if cw_delta > std::f32::consts::PI {
                                cw_delta -= std::f32::consts::TAU;
                            }
                            if cw_delta < -0.05 {
                                should_try = true;
                            }
                        }
                    }
                    if !should_try {
                        continue;
                    }

                    let ea = &edges[a];
                    let eb = &edges[b];
                    let (ea_ss, ea_ts, ea_res) = edge_sides[a];
                    let (eb_ss, eb_ts, eb_res) = edge_sides[b];
                    let (cur_dig, cur_tot) = count_ortho_digons_and_crossings(out);
                    let cur_for = count_foreign_hits(&out[a].control_pts, ea) + count_foreign_hits(&out[b].control_pts, eb);
                    let cur_uturns = crate::cognitive::count_ortho_u_turns(&out[a].control_pts)
                        + crate::cognitive::count_ortho_u_turns(&out[b].control_pts);
                    let cur_bends = out[a].control_pts.len().saturating_sub(2)
                        + out[b].control_pts.len().saturating_sub(2);
                    let cur_len = out[a].total_len + out[b].total_len;

                    let mut other_segs: Vec<SegRecord> = Vec::with_capacity(m * 4);
                    for (oei, r) in out.iter().enumerate() {
                        if oei != a && oei != b {
                            record_segments(oei, &r.control_pts, &mut other_segs);
                        }
                    }

                    let (new_a_ss, new_a_ts, new_a_sp, new_a_tp) = if a_src {
                        (side_b, ea_ts, port_b, end_ports[a])
                    } else {
                        (ea_ss, side_b, start_ports[a], port_b)
                    };
                    let (new_b_ss, new_b_ts, new_b_sp, new_b_tp) = if b_src {
                        (side_a, eb_ts, port_a, end_ports[b])
                    } else {
                        (eb_ss, side_a, start_ports[b], port_a)
                    };
                    let foreign_a = build_foreign(ea);
                    let foreign_b = build_foreign(eb);

                    let variants: Vec<(bool, f32, f32)> = if pair_cross >= 1 && side_a == side_b {
                        vec![
                            (true, 22.0, 22.0),
                            (false, 22.0, 22.0),
                            (true, 22.0, 40.0),
                            (false, 22.0, 40.0),
                            (true, 40.0, 22.0),
                            (false, 40.0, 22.0),
                        ]
                    } else if pair_cross >= 1 {
                        vec![(true, 22.0, 22.0), (false, 22.0, 22.0)]
                    } else {
                        vec![(true, 22.0, 22.0)]
                    };

                    let mut best_pair: Option<((usize, usize, usize, usize, usize, i32), RoutedEdge, RoutedEdge)> = None;
                    for (first_is_a, stub_a, stub_b) in variants {
                        let (a_s_len, a_t_len) = if a_src { (stub_a, 22.0) } else { (22.0, stub_a) };
                        let (b_s_len, b_t_len) = if b_src { (stub_b, 22.0) } else { (22.0, stub_b) };
                        let mut segs_var = other_segs.clone();
                        let (cand_a, cand_b) = if first_is_a {
                            let (ca, _) = route_orthogonal_edge(
                                a, ea.from, ea.to, new_a_sp, new_a_tp, new_a_ss, new_a_ts,
                                a_s_len, a_t_len, ea_res, 0, node_rects, padded_nodes, padded_nodes,
                                astar_tight_nodes, group_boxes, &foreign_a, group_headers, group_headers,
                                global_bounds, &mut segs_var, &[], 1250.0, true,
                            );
                            let (cb, _) = route_orthogonal_edge(
                                b, eb.from, eb.to, new_b_sp, new_b_tp, new_b_ss, new_b_ts,
                                b_s_len, b_t_len, eb_res, 0, node_rects, padded_nodes, padded_nodes,
                                astar_tight_nodes, group_boxes, &foreign_b, group_headers, group_headers,
                                global_bounds, &mut segs_var, &[], 1250.0, true,
                            );
                            (ca, cb)
                        } else {
                            let (cb, _) = route_orthogonal_edge(
                                b, eb.from, eb.to, new_b_sp, new_b_tp, new_b_ss, new_b_ts,
                                b_s_len, b_t_len, eb_res, 0, node_rects, padded_nodes, padded_nodes,
                                astar_tight_nodes, group_boxes, &foreign_b, group_headers, group_headers,
                                global_bounds, &mut segs_var, &[], 1250.0, true,
                            );
                            let (ca, _) = route_orthogonal_edge(
                                a, ea.from, ea.to, new_a_sp, new_a_tp, new_a_ss, new_a_ts,
                                a_s_len, a_t_len, ea_res, 0, node_rects, padded_nodes, padded_nodes,
                                astar_tight_nodes, group_boxes, &foreign_a, group_headers, group_headers,
                                global_bounds, &mut segs_var, &[], 1250.0, true,
                            );
                            (ca, cb)
                        };
                        if !has_no_hairpin(&cand_a.control_pts)
                            || (cand_a.control_pts.len() >= 3 && !ortho_stubs_ok(&cand_a.control_pts, new_a_ss, new_a_ts, 22.0))
                            || !ortho_path_clear(&cand_a.control_pts, ea.from, ea.to, new_a_ss, new_a_ts, node_rects, astar_tight_nodes)
                            || path_hits_any_rect(&cand_a.control_pts, group_headers)
                            || collin_excl_pair(a, b, &cand_a.control_pts, out, 4.0)
                            || !has_no_hairpin(&cand_b.control_pts)
                            || (cand_b.control_pts.len() >= 3 && !ortho_stubs_ok(&cand_b.control_pts, new_b_ss, new_b_ts, 22.0))
                            || !ortho_path_clear(&cand_b.control_pts, eb.from, eb.to, new_b_ss, new_b_ts, node_rects, astar_tight_nodes)
                            || path_hits_any_rect(&cand_b.control_pts, group_headers)
                            || collin_excl_pair(a, b, &cand_b.control_pts, out, 4.0)
                            || two_ortho_collinear(&cand_a.control_pts, &cand_b.control_pts, 4.0)
                        {
                            continue;
                        }
                        let new_for = count_foreign_hits(&cand_a.control_pts, ea) + count_foreign_hits(&cand_b.control_pts, eb);
                        let new_uturns = crate::cognitive::count_ortho_u_turns(&cand_a.control_pts)
                            + crate::cognitive::count_ortho_u_turns(&cand_b.control_pts);
                        let new_bends = cand_a.control_pts.len().saturating_sub(2)
                            + cand_b.control_pts.len().saturating_sub(2);
                        let new_len = cand_a.total_len + cand_b.total_len;
                        let old_a = std::mem::replace(&mut out[a], cand_a);
                        let old_b = std::mem::replace(&mut out[b], cand_b);
                        let (ndig, ntot) = count_ortho_digons_and_crossings(out);
                        let ca_saved = std::mem::replace(&mut out[a], old_a);
                        let cb_saved = std::mem::replace(&mut out[b], old_b);
                        let non_worse = ndig <= cur_dig && ntot <= cur_tot && new_for <= cur_for;
                        let strictly_better = (ndig, ntot, new_for, new_uturns, new_bends)
                            < (cur_dig, cur_tot, cur_for, cur_uturns, cur_bends)
                            || ((ndig, ntot, new_for, new_uturns, new_bends)
                                == (cur_dig, cur_tot, cur_for, cur_uturns, cur_bends)
                                && new_len + 24.0 < cur_len);
                        if non_worse && strictly_better {
                            let key = (ndig, ntot, new_for, new_uturns, new_bends, new_len as i32);
                            if best_pair.as_ref().map_or(true, |(bk, _, _)| key < *bk) {
                                best_pair = Some((key, ca_saved, cb_saved));
                            }
                        }
                    }

                    if let Some((_, cand_a, cand_b)) = best_pair {
                        out[a] = cand_a;
                        out[b] = cand_b;
                        edge_sides[a] = (new_a_ss, new_a_ts, ea_res);
                        edge_sides[b] = (new_b_ss, new_b_ts, eb_res);
                        start_ports[a] = new_a_sp;
                        end_ports[a] = new_a_tp;
                        start_ports[b] = new_b_sp;
                        end_ports[b] = new_b_tp;
                        mem_pts[a] = out[a].control_pts.clone();
                        mem_pts[b] = out[b].control_pts.clone();
                        mem_sides[a] = Some((new_a_ss, new_a_ts));
                        mem_sides[b] = Some((new_b_ss, new_b_ts));
                        inc[ai].2 = side_b;
                        inc[ai].3 = port_b;
                        inc[bi].2 = side_a;
                        inc[bi].3 = port_a;
                        any_swapped = true;
                    }
                }
            }
        }
        if !any_swapped {
            break;
        }
    }

    // Pass 1a (post-Pass-2d): Re-run the digon breaker targeting edges sorted by digon-pair
    // participation degree descending so any shared edge bridging multiple digons breaks cleanly
    // after perimeter swaps expose new escape corridors.
    for _ in 0..2 {
        let mut digon_pairs: Vec<(usize, usize)> = Vec::new();
        let mut digon_deg = vec![0usize; m];
        for i in 0..m {
            if !out[i].is_ortho || edges[i].is_residual || edges[i].from == edges[i].to {
                continue;
            }
            for j in (i + 1)..m {
                if !out[j].is_ortho || edges[j].is_residual || edges[j].from == edges[j].to {
                    continue;
                }
                if count_pair_ortho_crossings(&out[i].control_pts, &out[j].control_pts) >= 2 {
                    digon_pairs.push((i, j));
                    digon_deg[i] += 1;
                    digon_deg[j] += 1;
                }
            }
        }
        if digon_pairs.is_empty() {
            break;
        }
        digon_pairs.sort_by(|&(a1, b1), &(a2, b2)| {
            digon_deg[a2].max(digon_deg[b2]).cmp(&digon_deg[a1].max(digon_deg[b1]))
                .then_with(|| (digon_deg[a2] + digon_deg[b2]).cmp(&(digon_deg[a1] + digon_deg[b1])))
                .then_with(|| a1.cmp(&a2))
                .then_with(|| b1.cmp(&b2))
        });
        let mut fixed_any = false;
        for (a, b) in digon_pairs.into_iter().take(16) {
            if count_pair_ortho_crossings(&out[a].control_pts, &out[b].control_pts) < 2 {
                continue;
            }
            let (cur_dig, cur_tot) = count_ortho_digons_and_crossings(out);
            let ca = count_ortho_trial_crossings(a, &out[a].control_pts, out);
            let cb = count_ortho_trial_crossings(b, &out[b].control_pts, out);
            let tries = if digon_deg[a] > digon_deg[b]
                || (digon_deg[a] == digon_deg[b] && ca >= cb)
            {
                [(a, b), (b, a)]
            } else {
                [(b, a), (a, b)]
            };
            for (target, partner) in tries {
                let e = &edges[target];
                let (cur_s, cur_t, residual) = edge_sides[target];
                let mut other_segs: Vec<SegRecord> = Vec::with_capacity(m * 4);
                let mut routed_opt: Vec<Option<RoutedEdge>> = Vec::with_capacity(m);
                let mut live_loads = vec![[0usize; 4]; n];
                for oei in 0..m {
                    if oei == target {
                        routed_opt.push(None);
                    } else {
                        record_segments(oei, &out[oei].control_pts, &mut other_segs);
                        let (oss, ots, _) = edge_sides[oei];
                        live_loads[edges[oei].from][oss as usize] += 1;
                        live_loads[edges[oei].to][ots as usize] += 1;
                        routed_opt.push(Some(out[oei].clone()));
                    }
                }
                let foreign_groups = build_foreign(e);
                let avoid_list: Vec<(usize, f32)> = (0..m)
                    .filter(|&oei| {
                        oei != target
                            && out[oei].is_ortho
                            && !edges[oei].is_residual
                            && edges[oei].from != edges[oei].to
                            && count_pair_ortho_crossings(&out[target].control_pts, &out[oei].control_pts) >= 2
                    })
                    .map(|oei| (oei, 4500.0))
                    .collect();
                let _ = partner;
                if let Some((cand, _, ns, nt, nsp, ntp)) = route_orthogonal_edge_free_anchors(
                    target,
                    e.from,
                    e.to,
                    cur_s,
                    cur_t,
                    node_rects,
                    padded_nodes,
                    astar_tight_nodes,
                    group_boxes,
                    &foreign_groups,
                    group_headers,
                    global_bounds,
                    &mut other_segs,
                    &routed_opt,
                    edges,
                    edge_sides,
                    &live_loads,
                    face_cap,
                    1250.0,
                    &avoid_list,
                ) {
                    if (cand.control_pts.len() < 3 || ortho_stubs_ok(&cand.control_pts, ns, nt, 22.0))
                        && port_pitch_ok(e.from, ns, nsp, target, out, edge_sides)
                        && port_pitch_ok(e.to, nt, ntp, target, out, edge_sides)
                        && ortho_path_clear(&cand.control_pts, e.from, e.to, ns, nt, node_rects, padded_nodes)
                        && !path_hits_any_rect(&cand.control_pts, group_headers)
                        && !ortho_trial_has_immovable_collinear_overlap(target, &cand.control_pts, out, 3.5, false)
                    {
                        let old = std::mem::replace(&mut out[target], cand);
                        let (ndig, ntot) = count_ortho_digons_and_crossings(out);
                        if (ndig, ntot) < (cur_dig, cur_tot) || (ndig < cur_dig && ntot <= cur_tot + 1) {
                            edge_sides[target] = (ns, nt, residual);
                            start_ports[target] = nsp;
                            end_ports[target] = ntp;
                            mem_pts[target] = out[target].control_pts.clone();
                            mem_sides[target] = Some((ns, nt));
                            fixed_any = true;
                            break;
                        } else {
                            out[target] = old;
                        }
                    }
                }
            }
        }
        if !fixed_any {
            break;
        }
    }
}

/// Stabilize index order with a hysteresis band around previous ordering so tied/close keys never flip.
pub fn stabilize_index_order(
    items: &mut Vec<usize>,
    keys: &[f32],
    prev_order: &[usize],
    hysteresis: f32,
) {
    if items.len() <= 1 {
        return;
    }
    items.sort_by(|&a, &b| {
        keys[a]
            .partial_cmp(&keys[b])
            .unwrap_or(Ordering::Equal)
            .then_with(|| a.cmp(&b))
    });
    if prev_order.is_empty() {
        return;
    }
    let mut cont: Vec<(usize, usize)> = Vec::with_capacity(items.len());
    let mut newcomers: Vec<usize> = Vec::with_capacity(items.len());
    for &id in items.iter() {
        if let Some(pos) = prev_order.iter().position(|&x| x == id) {
            cont.push((pos, id));
        } else {
            newcomers.push(id);
        }
    }
    if cont.is_empty() {
        return;
    }
    cont.sort_unstable_by_key(|&(pos, _)| pos);
    let mut cont_ids: Vec<usize> = cont.into_iter().map(|(_, id)| id).collect();
    let mut swapped = true;
    while swapped {
        swapped = false;
        for i in 0..(cont_ids.len() - 1) {
            if keys[cont_ids[i]] > keys[cont_ids[i + 1]] + hysteresis {
                cont_ids.swap(i, i + 1);
                swapped = true;
            }
        }
    }
    let mut merged = Vec::with_capacity(items.len());
    let mut ni = 0usize;
    for cid in cont_ids {
        while ni < newcomers.len() && keys[newcomers[ni]] < keys[cid] {
            merged.push(newcomers[ni]);
            ni += 1;
        }
        merged.push(cid);
    }
    while ni < newcomers.len() {
        merged.push(newcomers[ni]);
        ni += 1;
    }
    *items = merged;
}

fn face_port_sort_key(own: Rect, partner: Rect, side: Side) -> f32 {
    let dx = partner.cx() - own.cx();
    let dy = partner.cy() - own.cy();
    let angle = match side {
        Side::Right => dy.atan2(dx),
        Side::Left => dy.atan2(-dx),
        Side::Bottom => dx.atan2(dy),
        Side::Top => dx.atan2(-dy),
    };
    // Scale radians by 140 so 0.10 rad ≈ 14 units matching stabilize_face_slots hysteresis
    angle * 140.0
}

fn stabilize_face_slots(
    slots: &mut Vec<(usize, bool, f32)>,
    prev_order: &[usize],
    hysteresis: f32,
) {
    if slots.len() <= 1 {
        return;
    }
    slots.sort_by(|a, b| {
        a.2.partial_cmp(&b.2)
            .unwrap_or(Ordering::Equal)
            .then_with(|| a.0.cmp(&b.0))
    });
    if prev_order.is_empty() {
        return;
    }
    let mut cont: Vec<(usize, (usize, bool, f32))> = Vec::with_capacity(slots.len());
    let mut newcomers: Vec<(usize, bool, f32)> = Vec::with_capacity(slots.len());
    for &slot in slots.iter() {
        if let Some(pos) = prev_order.iter().position(|&x| x == slot.0) {
            cont.push((pos, slot));
        } else {
            newcomers.push(slot);
        }
    }
    if cont.is_empty() {
        return;
    }
    cont.sort_unstable_by_key(|&(pos, _)| pos);
    let mut cont_slots: Vec<(usize, bool, f32)> = cont.into_iter().map(|(_, s)| s).collect();
    let mut swapped = true;
    while swapped {
        swapped = false;
        for i in 0..(cont_slots.len() - 1) {
            if cont_slots[i].2 > cont_slots[i + 1].2 + hysteresis {
                cont_slots.swap(i, i + 1);
                swapped = true;
            }
        }
    }
    let mut merged = Vec::with_capacity(slots.len());
    let mut ni = 0usize;
    for c in cont_slots {
        while ni < newcomers.len() && newcomers[ni].2 < c.2 {
            merged.push(newcomers[ni]);
            ni += 1;
        }
        merged.push(c);
    }
    while ni < newcomers.len() {
        merged.push(newcomers[ni]);
        ni += 1;
    }
    *slots = merged;
}

#[allow(clippy::too_many_arguments)]
fn choose_sides(
    u: usize,
    v: usize,
    residual: bool,
    flow_axis: FlowAxis,
    node_rects: &[Rect],
    group_headers: &[Rect],
    global_bounds: Rect,
    prev_sides: Option<(Side, Side)>,
    face_loads: Option<([usize; 4], [usize; 4])>,
) -> (Side, Side) {
    let ru = node_rects[u];
    let rv = node_rects[v];
    if residual {
        if flow_axis == FlowAxis::LeftToRight {
            let mid_y = (ru.cy() + rv.cy()) * 0.5;
            let use_top = match prev_sides.map(|(ps, _)| ps == Side::Top) {
                Some(true) => mid_y < global_bounds.cy() + 28.0,
                Some(false) => mid_y < global_bounds.cy() - 28.0,
                None => mid_y < global_bounds.cy(),
            };
            let out_side = if use_top { Side::Top } else { Side::Bottom };
            return (out_side, out_side);
        }
        let mid_x = (ru.cx() + rv.cx()) * 0.5;
        let use_left = match prev_sides.map(|(ps, _)| ps == Side::Left) {
            Some(true) => mid_x < global_bounds.cx() + 28.0,
            Some(false) => mid_x < global_bounds.cx() - 28.0,
            None => mid_x < global_bounds.cx(),
        };
        let out_side = if use_left { Side::Left } else { Side::Right };
        return (out_side, out_side);
    }

    const ALL_SIDES: [Side; 4] = [Side::Right, Side::Left, Side::Bottom, Side::Top];
    let dx = rv.cx() - ru.cx();
    let dy = rv.cy() - ru.cy();
    let horiz_gap = dx.abs() - (ru.width() + rv.width()) * 0.5;
    let vert_gap = dy.abs() - (ru.height() + rv.height()) * 0.5;

    let mut u_block = [None::<f32>; 4];
    let mut v_block = [None::<f32>; 4];
    let mut get_u_block = |s: Side| -> f32 {
        let i = s as usize;
        if let Some(v) = u_block[i] {
            v
        } else {
            let val = face_block_penalty(u, v, s, node_rects, group_headers);
            u_block[i] = Some(val);
            val
        }
    };
    let mut get_v_block = |s: Side| -> f32 {
        let i = s as usize;
        if let Some(val) = v_block[i] {
            val
        } else {
            let val = face_block_penalty(v, u, s, node_rects, group_headers);
            v_block[i] = Some(val);
            val
        }
    };

    let side_geom_cost = |r_own: Rect, r_other: Rect, side: Side, is_src: bool| -> f32 {
        let (nx, ny) = side.normal();
        let (vx, vy) = if is_src { (dx, dy) } else { (-dx, -dy) };
        let forward = vx * nx + vy * ny;
        let own_span = if side.is_horizontal() {
            (r_own.width() + r_other.width()) * 0.5
        } else {
            (r_own.height() + r_other.height()) * 0.5
        };
        let own_gap = forward - own_span;
        let other_gap = if side.is_horizontal() { vert_gap } else { horiz_gap };

        let mut cost = 0.0f32;
        if own_gap < -4.0 {
            cost += 165.0 + (-4.0 - own_gap) * 1.4;
        }
        cost += (other_gap - own_gap).max(0.0) * 1.15;

        match flow_axis {
            FlowAxis::LeftToRight => {
                let want = if is_src { Side::Right } else { Side::Left };
                if side == want && dx > 1.0 {
                    let gap_f = ((horiz_gap + 6.0) / 24.0).clamp(0.0, 1.0);
                    let slope_f = ((2.1 - dy.abs() / dx) / 0.45).clamp(0.0, 1.0);
                    cost -= 34.0 * gap_f * slope_f;
                }
            }
            FlowAxis::TopToBottom => {
                let want = if is_src { Side::Bottom } else { Side::Top };
                if side == want && dy > 1.0 {
                    let gap_f = ((vert_gap + 2.0) / 14.0).clamp(0.0, 1.0);
                    let slope_f = ((5.0 - dx.abs() / dy) / 1.0).clamp(0.0, 1.0);
                    cost -= 72.0 * gap_f * slope_f;
                }
            }
            FlowAxis::None => {}
        }
        cost
    };

    // Fast-path when previous faces are still unblocked and clearly forward-aligned
    if let Some((ps, pt)) = prev_sides {
        let gs = side_geom_cost(ru, rv, ps, true);
        let gt = side_geom_cost(rv, ru, pt, false);
        if gs < 12.0 && gt < 12.0 && get_u_block(ps) == 0.0 && get_v_block(pt) == 0.0 {
            return (ps, pt);
        }
    }

    let mut best_cost = f32::INFINITY;
    let mut best_pair = (Side::Right, Side::Left);
    let cap_hard = if face_loads.is_some() { 4usize } else { usize::MAX };
    let face_cap = |r: Rect, s: Side| -> usize {
        let span = if s.is_horizontal() { r.height() } else { r.width() };
        (((span * 0.85) / 16.5).floor().max(2.0) as usize).min(cap_hard)
    };
    for ss in ALL_SIDES {
        let mut s_base = side_geom_cost(ru, rv, ss, true);
        if let Some((u_loads, _)) = face_loads {
            let load = u_loads[ss as usize];
            let cap = face_cap(ru, ss);
            if load >= 4 {
                s_base += 4000.0 + ((load - 4) as f32) * 2000.0;
            } else if load >= cap {
                s_base += 52.0 + ((load - cap) as f32) * 42.0;
            }
        }
        if let Some((ps, _)) = prev_sides {
            if ss == ps {
                s_base -= 58.0;
            }
        }
        // Only evaluate probe obstacle check if this side's base score can beat best_cost
        if s_base - 70.0 >= best_cost {
            continue;
        }
        let sc = s_base + get_u_block(ss);
        if sc - 70.0 >= best_cost {
            continue;
        }
        for ts in ALL_SIDES {
            let mut base = sc + side_geom_cost(rv, ru, ts, false);
            if let Some((_, v_loads)) = face_loads {
                let load = v_loads[ts as usize];
                let cap = face_cap(rv, ts);
                if load >= 4 {
                    base += 4000.0 + ((load - 4) as f32) * 2000.0;
                } else if load >= cap {
                    base += 52.0 + ((load - cap) as f32) * 42.0;
                }
            }
            let opposite = matches!(
                (ss, ts),
                (Side::Right, Side::Left)
                    | (Side::Left, Side::Right)
                    | (Side::Bottom, Side::Top)
                    | (Side::Top, Side::Bottom)
            );
            let perpendicular = ss.is_horizontal() != ts.is_horizontal();
            // On large free-layout compound graphs, slightly prefer an orthogonal 1-bend L-pair when
            // both horizontal and vertical gaps are open (saves 1 bend per edge vs Z-steps!).
            if face_loads.is_some()
                && flow_axis == FlowAxis::None
                && perpendicular
                && horiz_gap > 14.0
                && vert_gap > 14.0
            {
                base -= 22.0;
            } else if opposite {
                base -= 12.0;
            }
            if let Some((_, pt)) = prev_sides {
                if ts == pt {
                    base -= 58.0;
                }
            }
            if base >= best_cost {
                continue;
            }
            let cost = base + get_v_block(ts);
            if cost < best_cost {
                best_cost = cost;
                best_pair = (ss, ts);
            }
        }
    }
    best_pair
}

#[inline]
fn segment_dist_to_axis_rect(ax: f32, ay: f32, bx: f32, by: f32, r: Rect) -> f32 {
    let x0 = ax.min(bx);
    let x1 = ax.max(bx);
    let y0 = ay.min(by);
    let y1 = ay.max(by);
    let dx = if x1 < r.min_x {
        r.min_x - x1
    } else if x0 > r.max_x {
        x0 - r.max_x
    } else {
        0.0
    };
    let dy = if y1 < r.min_y {
        r.min_y - y1
    } else if y0 > r.max_y {
        y0 - r.max_y
    } else {
        0.0
    };
    (dx * dx + dy * dy).sqrt()
}

fn face_block_penalty(
    node: usize,
    partner: usize,
    side: Side,
    node_rects: &[Rect],
    group_headers: &[Rect],
) -> f32 {
    let r = node_rects[node];
    let p = node_rects[partner];
    let (nx, ny) = side.normal();
    let probe_len = 56.0f32.min(dist2((r.cx(), r.cy()), (p.cx(), p.cy())).sqrt() * 0.48);
    let sx = match side {
        Side::Right => r.max_x,
        Side::Left => r.min_x,
        _ => r.cx(),
    };
    let sy = match side {
        Side::Bottom => r.max_y,
        Side::Top => r.min_y,
        _ => r.cy(),
    };
    let ex = sx + nx * probe_len;
    let ey = sy + ny * probe_len;

    let mut pen = 0.0f32;
    for (k, ob) in node_rects.iter().enumerate() {
        if k == node || k == partner {
            continue;
        }
        if ob.max_x < r.min_x - 65.0
            || ob.min_x > r.max_x + 65.0
            || ob.max_y < r.min_y - 65.0
            || ob.min_y > r.max_y + 65.0
        {
            continue;
        }
        let d = segment_dist_to_axis_rect(sx, sy, ex, ey, *ob);
        if d < 14.0 {
            let t = (14.0 - d) / 14.0;
            pen += t * t * 220.0;
        }
    }
    for h in group_headers {
        if h.width() > 0.0 {
            if h.max_x < r.min_x - 65.0
                || h.min_x > r.max_x + 65.0
                || h.max_y < r.min_y - 65.0
                || h.min_y > r.max_y + 65.0
            {
                continue;
            }
            let d = segment_dist_to_axis_rect(sx, sy, ex, ey, *h);
            if d < 8.0 {
                let t = (8.0 - d) / 8.0;
                pen += t * 92.0;
            }
        }
    }
    pen
}

/// Build corridor-filtered Hanan axes for edge `(u -> v)` while pinning exact `s_stub`/`t_stub` coords.
/// Keeps A* O(k^2) even when total graph N = 200+!
#[allow(clippy::too_many_arguments)]
fn build_local_hanan_axes(
    s_stub: (f32, f32),
    t_stub: (f32, f32),
    node_rects: &[Rect],
    group_boxes: &[Rect],
    foreign_groups: &[Rect],
    group_headers: &[Rect],
    global_bounds: Rect,
    rich_corridors: bool,
) -> (Vec<f32>, Vec<f32>) {
    let direct_box = Rect::new(
        s_stub.0.min(t_stub.0),
        s_stub.1.min(t_stub.1),
        s_stub.0.max(t_stub.0),
        s_stub.1.max(t_stub.1),
    );
    let mut corridor = direct_box.expand(220.0, 180.0);
    // Expand corridor to enclose any foreign domain box blocking the direct path so A* sees clean bypass highways!
    let mut extra_xs = Vec::new();
    let mut extra_ys = Vec::new();
    for fg in foreign_groups {
        if fg.width() > 0.0 && fg.intersects(&direct_box) {
            corridor = Rect::new(
                corridor.min_x.min(fg.min_x - 48.0),
                corridor.min_y.min(fg.min_y - 48.0),
                corridor.max_x.max(fg.max_x + 48.0),
                corridor.max_y.max(fg.max_y + 48.0),
            );
            extra_xs.push(fg.min_x - 24.0);
            extra_xs.push(fg.max_x + 24.0);
            extra_ys.push(fg.min_y - 26.0);
            extra_ys.push(fg.max_y + 26.0);
        }
    }
    let filter = node_rects.len() > 36;
    let mut xs = Vec::with_capacity(64 + extra_xs.len());
    let mut ys = Vec::with_capacity(64 + extra_ys.len());
    xs.extend(extra_xs);
    ys.extend(extra_ys);

    let lane = 20.0;
    for r in node_rects {
        if !filter || r.intersects(&corridor) {
            xs.push(r.min_x - lane);
            xs.push(r.max_x + lane);
            ys.push(r.min_y - lane);
            ys.push(r.max_y + lane);
        }
    }
    let grp_mx = if filter { 24.0 } else { 20.0 };
    let grp_my = if filter { 26.0 } else { 22.0 };
    for gb in group_boxes {
        if gb.width() > 0.0 && (!filter || gb.intersects(&corridor)) {
            xs.push(gb.min_x - grp_mx);
            xs.push(gb.max_x + grp_mx);
            ys.push(gb.min_y - grp_my);
            ys.push(gb.max_y + grp_my);
        }
    }
    // Emit multi-lane inter-group corridor axes (center ± 20 / ± 40 px) so parallel wires distribute wide!
    if rich_corridors && group_boxes.len() >= 2 {
        let emit_corridor = |lo: f32, hi: f32, out: &mut Vec<f32>| {
            let gap = hi - lo;
            if gap < 28.0 || gap > 340.0 {
                return;
            }
            let mid = (lo + hi) * 0.5;
            out.push(mid);
            let margin = 18.0;
            for step in [20.0f32, 40.0] {
                if mid - step >= lo + margin {
                    out.push(mid - step);
                }
                if mid + step <= hi - margin {
                    out.push(mid + step);
                }
            }
        };
        for i in 0..group_boxes.len() {
            let a = group_boxes[i];
            if a.width() <= 0.0 || (filter && !a.intersects(&corridor)) {
                continue;
            }
            for b in &group_boxes[(i + 1)..] {
                if b.width() <= 0.0 || (filter && !b.intersects(&corridor)) {
                    continue;
                }
                if a.max_x < b.min_x {
                    emit_corridor(a.max_x, b.min_x, &mut xs);
                } else if b.max_x < a.min_x {
                    emit_corridor(b.max_x, a.min_x, &mut xs);
                }
                if a.max_y < b.min_y {
                    emit_corridor(a.max_y, b.min_y, &mut ys);
                } else if b.max_y < a.min_y {
                    emit_corridor(b.max_y, a.min_y, &mut ys);
                }
            }
        }
    }
    // Add multi-lane offsets around each group header so busy corridors above headers fan cleanly!
    for h in group_headers {
        if h.width() > 0.0 && (!filter || h.intersects(&corridor)) {
            xs.push(h.min_x - 10.0);
            xs.push(h.max_x + 12.0);
            ys.push(h.min_y - 10.0);
            ys.push(h.min_y - 28.0);
            ys.push(h.max_y + 6.0);
        }
    }
    // Outer perimeter bypass rails (two spaced lanes on large graphs to prevent perimeter bundling!)
    let perim = if filter { 36.0 } else { 46.0 };
    xs.push(global_bounds.min_x - perim);
    xs.push(global_bounds.max_x + perim);
    ys.push(global_bounds.min_y - perim);
    ys.push(global_bounds.max_y + perim);
    if filter {
        let perim2 = perim + 22.0;
        xs.push(global_bounds.min_x - perim2);
        xs.push(global_bounds.max_x + perim2);
        ys.push(global_bounds.min_y - perim2);
        ys.push(global_bounds.max_y + perim2);
    }
    xs.push((s_stub.0 + t_stub.0) * 0.5);
    ys.push((s_stub.1 + t_stub.1) * 0.5);

    let x_pins = [s_stub.0, t_stub.0];
    let y_pins = [s_stub.1, t_stub.1];
    let dedup_tol = if filter { 4.5 } else { 1.2 };
    (dedup_keep_pins(xs, &x_pins, dedup_tol), dedup_keep_pins(ys, &y_pins, dedup_tol))
}

/// Deduplicate sorted coordinate axis while NEVER coalescing pinned stub coordinates away!
fn dedup_keep_pins(mut vals: Vec<f32>, pins: &[f32], tol: f32) -> Vec<f32> {
    vals.sort_by(|a, b| a.partial_cmp(b).unwrap_or(Ordering::Equal));
    let mut out: Vec<f32> = Vec::with_capacity(vals.len() + pins.len());
    for v in vals {
        if pins.iter().any(|&p| (v - p).abs() < tol) {
            continue;
        }
        if out.last().map_or(true, |&prev| (v - prev).abs() > tol) {
            out.push(v);
        }
    }
    for &p in pins {
        if !out.iter().any(|&prev| (prev - p).abs() < 0.05) {
            out.push(p);
        }
    }
    out.sort_by(|a, b| a.partial_cmp(b).unwrap_or(Ordering::Equal));
    out
}

#[allow(clippy::too_many_arguments)]
fn route_orthogonal_edge(
    ei: usize,
    u: usize,
    v: usize,
    sp: (f32, f32),
    tp: (f32, f32),
    s_side: Side,
    t_side: Side,
    s_stub_len: f32,
    t_stub_len: f32,
    residual: bool,
    res_rank: usize,
    node_rects: &[Rect],
    padded_nodes: &[Rect],
    fast_nodes: &[Rect],
    astar_tight_nodes: &[Rect],
    group_boxes: &[Rect],
    foreign_groups: &[Rect],
    group_headers: &[Rect],
    header_check_rects: &[Rect],
    global_bounds: Rect,
    used_segs: &mut Vec<SegRecord>,
    prev_pts: &[(f32, f32)],
    cross_weight: f32,
    prefer_astar_on_cross: bool,
) -> (RoutedEdge, bool) {
    let (snx, sny) = s_side.normal();
    let (tnx, tny) = t_side.normal();
    let s_stub = safe_stub(sp, (snx, sny), s_stub_len, u, v, node_rects, padded_nodes, group_headers);
    let t_stub = safe_stub(tp, (tnx, tny), t_stub_len, v, u, node_rects, padded_nodes, group_headers);

    // 1. Staggered outward loop for residual skip arcs (checks both nodes & group headers!)
    if residual {
        let stagger = 48.0 + (res_rank as f32) * 18.0;
        let raw = match s_side {
            Side::Left => {
                let out_x = node_rects[u].min_x.min(node_rects[v].min_x) - stagger;
                vec![sp, (out_x, sp.1), (out_x, tp.1), tp]
            }
            Side::Right => {
                let out_x = node_rects[u].max_x.max(node_rects[v].max_x) + stagger;
                vec![sp, (out_x, sp.1), (out_x, tp.1), tp]
            }
            Side::Top => {
                let out_y = node_rects[u].min_y.min(node_rects[v].min_y) - stagger;
                vec![sp, (sp.0, out_y), (tp.0, out_y), tp]
            }
            Side::Bottom => {
                let out_y = node_rects[u].max_y.max(node_rects[v].max_y) + stagger;
                vec![sp, (sp.0, out_y), (tp.0, out_y), tp]
            }
        };
        let pts = simplify_ortho(raw);
        if has_no_hairpin(&pts)
            && ortho_path_clear(&pts, u, v, s_side, t_side, node_rects, padded_nodes)
            && !path_hits_any_rect(&pts, group_headers)
        {
            record_segments(ei, &pts, used_segs);
            return (finalize_ortho(ei, s_side, t_side, pts), true);
        }
    }

    // 2. Try fast 0-bend straight, 1-bend L-shape, and 2-bend direct orthogonal candidates
    let mid_x = (s_stub.0 + t_stub.0) * 0.5;
    let mid_y = (s_stub.1 + t_stub.1) * 0.5;
    let mut candidates: Vec<Vec<(f32, f32)>> = Vec::with_capacity(7);
    if node_rects.len() > 20 {
        if (sp.0 - tp.0).abs() < 1.5 || (sp.1 - tp.1).abs() < 1.5 {
            let dx = tp.0 - sp.0;
            let dy = tp.1 - sp.1;
            if dx * snx + dy * sny > 2.0 && -dx * tnx - dy * tny > 2.0 {
                candidates.push(vec![sp, tp]);
            }
        }
        for corner in [(tp.0, sp.1), (sp.0, tp.1)] {
            let d0x = corner.0 - sp.0;
            let d0y = corner.1 - sp.1;
            let d1x = corner.0 - tp.0;
            let d1y = corner.1 - tp.1;
            if d0x * snx + d0y * sny >= 22.0
                && (d0x * sny - d0y * snx).abs() < 1.0
                && d1x * tnx + d1y * tny >= 22.0
                && (d1x * tny - d1y * tnx).abs() < 1.0
            {
                candidates.push(vec![sp, corner, tp]);
            }
        }
    }
    candidates.push(vec![sp, s_stub, (t_stub.0, s_stub.1), t_stub, tp]);
    candidates.push(vec![sp, s_stub, (s_stub.0, t_stub.1), t_stub, tp]);
    candidates.push(vec![sp, s_stub, (mid_x, s_stub.1), (mid_x, t_stub.1), t_stub, tp]);
    candidates.push(vec![sp, s_stub, (s_stub.0, mid_y), (t_stub.0, mid_y), t_stub, tp]);

    let mut best_fast: Option<(f32, bool, usize, Vec<(f32, f32)>)> = None;
    for raw in candidates {
        let pts = simplify_ortho(raw);
        if !has_no_hairpin(&pts) {
            continue;
        }
        if !ortho_path_clear(&pts, u, v, s_side, t_side, node_rects, fast_nodes) {
            continue;
        }
        let header_hit = path_hits_any_rect(&pts, header_check_rects);
        let fast_crosses: usize = pts
            .windows(2)
            .map(|w| seg_crosses_used(w[0].0, w[0].1, w[1].0, w[1].1, used_segs))
            .sum();
        let cost = score_ortho_path(
            &pts,
            group_headers,
            used_segs,
            prev_pts,
            cross_weight,
            node_rects.len() > 24 && cross_weight >= 1000.0,
        );
        let better = match &best_fast {
            None => true,
            Some((bc, bhit, _, _)) => (!header_hit && *bhit) || (header_hit == *bhit && cost < *bc),
        };
        if better {
            best_fast = Some((cost, header_hit, fast_crosses, pts));
        }
    }

    if let Some((_, false, fast_crosses, ref pts)) = best_fast {
        let fast_bends = pts.len().saturating_sub(2);
        if !prefer_astar_on_cross || (fast_crosses == 0 && fast_bends <= 1) {
            let pts = pts.clone();
            record_segments(ei, &pts, used_segs);
            return (finalize_ortho(ei, s_side, t_side, pts), true);
        }
        if fast_crosses == 0 && crate::cognitive::count_ortho_u_turns(pts) == 0 && fast_bends <= 2 {
            let pts = pts.clone();
            record_segments(ei, &pts, used_segs);
            return (finalize_ortho(ei, s_side, t_side, pts), true);
        }
    }

    // 3. Full obstacle-avoiding Hanan-grid A* with HARD header exclusion on large cold graphs!
    let hard_hdr = prev_pts.is_empty() && node_rects.len() > 24;
    if let Some(pts) = astar_ortho(
        sp,
        s_stub,
        t_stub,
        tp,
        s_side,
        t_side,
        u,
        v,
        node_rects,
        padded_nodes,
        group_boxes,
        foreign_groups,
        group_headers,
        global_bounds,
        used_segs,
        prev_pts,
        false,
        hard_hdr,
        cross_weight,
    ) {
        if let Some((_, false, fast_crosses, fpts)) = best_fast {
            let astar_crosses: usize = pts
                .windows(2)
                .map(|w| seg_crosses_used(w[0].0, w[0].1, w[1].0, w[1].1, used_segs))
                .sum();
            let fast_bends = fpts.len().saturating_sub(2);
            let astar_bends = pts.len().saturating_sub(2);
            let fast_len: f32 = fpts
                .windows(2)
                .map(|w| (w[1].0 - w[0].0).abs() + (w[1].1 - w[0].1).abs())
                .sum();
            let astar_len: f32 = pts
                .windows(2)
                .map(|w| (w[1].0 - w[0].0).abs() + (w[1].1 - w[0].1).abs())
                .sum();
            let saved = fast_crosses.saturating_sub(astar_crosses);
            let bend_budget = if cross_weight >= 1000.0 && node_rects.len() > 24 {
                saved
            } else {
                saved * 2
            };
            let astar_worth_it = astar_crosses < fast_crosses
                && astar_bends <= fast_bends + bend_budget
                && astar_len <= fast_len * 1.45 + (saved as f32) * 140.0;
            if !astar_worth_it {
                record_segments(ei, &fpts, used_segs);
                return (finalize_ortho(ei, s_side, t_side, fpts), true);
            }
        }
        record_segments(ei, &pts, used_segs);
        return (finalize_ortho(ei, s_side, t_side, pts), false);
    }

    if let Some((_, false, _, fpts)) = best_fast {
        record_segments(ei, &fpts, used_segs);
        return (finalize_ortho(ei, s_side, t_side, fpts), true);
    }

    // Retry A* with lightly padded boxes (`2px`) keeping hard header exclusion first
    if let Some(pts) = astar_ortho(
        sp,
        s_stub,
        t_stub,
        tp,
        s_side,
        t_side,
        u,
        v,
        node_rects,
        astar_tight_nodes,
        group_boxes,
        foreign_groups,
        group_headers,
        global_bounds,
        used_segs,
        prev_pts,
        false,
        hard_hdr,
        cross_weight,
    ) {
        record_segments(ei, &pts, used_segs);
        return (finalize_ortho(ei, s_side, t_side, pts), false);
    }

    // Soft-header A* retry on padded/tight boxes before giving up to header-clipping fast candidate
    if hard_hdr {
        if let Some(pts) = astar_ortho(
            sp,
            s_stub,
            t_stub,
            tp,
            s_side,
            t_side,
            u,
            v,
            node_rects,
            astar_tight_nodes,
            group_boxes,
            &[],
            group_headers,
            global_bounds,
            used_segs,
            prev_pts,
            false,
            false,
            cross_weight,
        ) {
            record_segments(ei, &pts, used_segs);
            return (finalize_ortho(ei, s_side, t_side, pts), false);
        }
    }

    // Keep fast header-clipping candidate if it avoided all nodes
    if let Some((_, _, _, pts)) = best_fast {
        record_segments(ei, &pts, used_segs);
        return (finalize_ortho(ei, s_side, t_side, pts), true);
    }

    // Final A* retry with exact unpadded card bounds (`0px`) & buried-stub exit before outer perimeter
    if let Some(pts) = astar_ortho(
        sp,
        s_stub,
        t_stub,
        tp,
        s_side,
        t_side,
        u,
        v,
        node_rects,
        node_rects,
        group_boxes,
        &[],
        group_headers,
        global_bounds,
        used_segs,
        prev_pts,
        true,
        false,
        cross_weight.min(45.0),
    ) {
        record_segments(ei, &pts, used_segs);
        return (finalize_ortho(ei, s_side, t_side, pts), false);
    }

    // Tight staggered outer-perimeter bypass fallback: pick side with fewest obstacle/header hits
    // instead of dumping every fallback edge onto the same top_y rail!
    let lane_off = 26.0 + ((ei % 6) as f32) * 11.0;
    let perim_cands = [
        vec![sp, s_stub, (s_stub.0, global_bounds.min_y - lane_off), (t_stub.0, global_bounds.min_y - lane_off), t_stub, tp],
        vec![sp, s_stub, (s_stub.0, global_bounds.max_y + lane_off), (t_stub.0, global_bounds.max_y + lane_off), t_stub, tp],
        vec![sp, s_stub, (global_bounds.min_x - lane_off, s_stub.1), (global_bounds.min_x - lane_off, t_stub.1), t_stub, tp],
        vec![sp, s_stub, (global_bounds.max_x + lane_off, s_stub.1), (global_bounds.max_x + lane_off, t_stub.1), t_stub, tp],
    ];
    let mut best_perim = simplify_ortho(perim_cands[0].clone());
    let mut best_perim_score = usize::MAX;
    for raw in perim_cands {
        let pts = simplify_ortho(raw);
        let mut hits = 0usize;
        for w in pts.windows(2) {
            for (k, nr) in node_rects.iter().enumerate() {
                if k != u && k != v && segment_intersects_rect(w[0].0, w[0].1, w[1].0, w[1].1, *nr) {
                    hits += 10;
                }
            }
            for h in group_headers {
                if h.width() > 0.0 && segment_intersects_rect(w[0].0, w[0].1, w[1].0, w[1].1, *h) {
                    hits += 3;
                }
            }
        }
        if hits < best_perim_score {
            best_perim_score = hits;
            best_perim = pts;
        }
    }
    record_segments(ei, &best_perim, used_segs);
    (finalize_ortho(ei, s_side, t_side, best_perim), false)
}

#[allow(clippy::too_many_arguments)]
fn astar_ortho(
    sp: (f32, f32),
    s_stub: (f32, f32),
    t_stub: (f32, f32),
    tp: (f32, f32),
    s_side: Side,
    t_side: Side,
    u: usize,
    v: usize,
    node_rects: &[Rect],
    obstacles: &[Rect],
    group_boxes: &[Rect],
    foreign_groups: &[Rect],
    group_headers: &[Rect],
    global_bounds: Rect,
    used_segs: &[SegRecord],
    prev_pts: &[(f32, f32)],
    allow_enclosing_stub_escape: bool,
    hard_block_headers: bool,
    cross_weight: f32,
) -> Option<Vec<(f32, f32)>> {
    let (xs, ys) = build_local_hanan_axes(
        s_stub,
        t_stub,
        node_rects,
        group_boxes,
        foreign_groups,
        group_headers,
        global_bounds,
        prev_pts.len() < 2,
    );
    let nx = xs.len();
    let ny = ys.len();
    let si = nearest_idx(&xs, s_stub.0);
    let sj = nearest_idx(&ys, s_stub.1);
    let ti = nearest_idx(&xs, t_stub.0);
    let tj = nearest_idx(&ys, t_stub.1);

    // State: ((j * nx + i) * 3 + dir), dir: 0=Horz, 1=Vert, 2=Start
    let total_states = nx * ny * 3;
    let mut g_score = vec![f32::INFINITY; total_states];
    let mut parent = vec![u32::MAX; total_states];
    // Reject stubs inside obstacles before touching segments when no buried-stub escape is requested
    let (snx, sny) = s_side.normal();
    let (tnx, tny) = t_side.normal();
    let s_dir = usize::from(!s_side.is_horizontal());
    let t_dir = usize::from(!t_side.is_horizontal());
    let u_box = node_rects[u].expand(-0.5, -0.5);
    let v_box = node_rects[v].expand(-0.5, -0.5);
    let grid_bounds = Rect::new(xs[0], ys[0], xs[nx - 1], ys[ny - 1]);

    let local_obs: Vec<Rect> = obstacles
        .iter()
        .enumerate()
        .filter(|&(k, r)| k != u && k != v && r.intersects(&grid_bounds))
        .map(|(_, &r)| r)
        .collect();

    // Fast reject if start or goal stub already falls strictly inside an obstacle box
    // (unless final fallback explicitly permits stepping straight out of a dragged-over stub)
    let sx = xs[si];
    let sy = ys[sj];
    let tx = xs[ti];
    let ty = ys[tj];
    if !allow_enclosing_stub_escape
        && local_obs
            .iter()
            .any(|ob| ob.contains_point(sx, sy) || ob.contains_point(tx, ty))
    {
        return None;
    }

    #[derive(Clone, Copy)]
    struct HeapItem {
        f: f32,
        g: f32,
        state: usize,
    }
    impl PartialEq for HeapItem {
        fn eq(&self, other: &Self) -> bool { self.f == other.f }
    }
    impl Eq for HeapItem {}
    impl PartialOrd for HeapItem {
        fn partial_cmp(&self, other: &Self) -> Option<Ordering> { Some(self.cmp(other)) }
    }
    impl Ord for HeapItem {
        fn cmp(&self, other: &Self) -> Ordering {
            other.f.partial_cmp(&self.f).unwrap_or(Ordering::Equal)
        }
    }

    let start_state = (sj * nx + si) * 3 + 2;
    g_score[start_state] = 0.0;
    let mut open = BinaryHeap::new();
    open.push(HeapItem {
        f: (xs[si] - xs[ti]).abs() + (ys[sj] - ys[tj]).abs(),
        g: 0.0,
        state: start_state,
    });

    let has_prev = prev_pts.len() >= 2;
    let prev_bounds = if has_prev {
        points_bounds(prev_pts).expand(26.0, 26.0)
    } else {
        Rect::new(0.0, 0.0, 0.0, 0.0)
    };

    let eb = grid_bounds.expand(26.0, 26.0);
    let local_used: Vec<SegRecord> = used_segs
        .iter()
        .copied()
        .filter(|s| {
            s.ax.max(s.bx) >= eb.min_x
                && s.ax.min(s.bx) <= eb.max_x
                && s.ay.max(s.by) >= eb.min_y
                && s.ay.min(s.by) <= eb.max_y
        })
        .collect();

    let mut goal_state: Option<usize> = None;
    let mut expansions = 0usize;
    let large_grid = node_rects.len() > 28 && nx * ny > 1400;
    let max_expansions = if allow_enclosing_stub_escape {
        if !has_prev && large_grid { 8000 } else { 2000 }
    } else if !has_prev && large_grid {
        14_000
    } else {
        2600
    };
    let h_weight = if allow_enclosing_stub_escape {
        1.65
    } else if large_grid {
        if cross_weight >= 500.0 { 1.08 } else { 1.15 }
    } else {
        1.0
    };
    let is_large_graph = node_rects.len() > 28;

    while let Some(HeapItem { f: _, g, state }) = open.pop() {
        if g > g_score[state] + 1e-4 {
            continue;
        }
        let cell = state / 3;
        let dir = state % 3;
        let i = cell % nx;
        let j = cell / nx;

        if i == ti && j == tj {
            goal_state = Some(state);
            break;
        }
        expansions += 1;
        if expansions > max_expansions {
            break;
        }

        let ax = xs[i];
        let ay = ys[j];
        let prev_step_dir = if parent[state] != u32::MAX {
            let pcell = parent[state] as usize / 3;
            let dx = ax - xs[pcell % nx];
            let dy = ay - ys[pcell / nx];
            (
                if dx.abs() < 1e-4 { 0.0 } else if dx > 0.0 { 1.0 } else { -1.0 },
                if dy.abs() < 1e-4 { 0.0 } else if dy > 0.0 { 1.0 } else { -1.0 },
            )
        } else {
            (snx, sny)
        };
        let neighbors: [(isize, isize, usize); 4] = [(-1, 0, 0), (1, 0, 0), (0, -1, 1), (0, 1, 1)];

        for (di, dj, ndir) in neighbors {
            // Prevent 180° hairpin reversals along stub or previous grid step
            if (di as f32) * prev_step_dir.0 + (dj as f32) * prev_step_dir.1 < -0.5 {
                continue;
            }
            if dir == 2 && (di as f32) * snx + (dj as f32) * sny < -0.5 {
                continue;
            }
            let ni_s = i as isize + di;
            let nj_s = j as isize + dj;
            if ni_s < 0 || nj_s < 0 || ni_s >= nx as isize || nj_s >= ny as isize {
                continue;
            }
            let ni = ni_s as usize;
            let nj = nj_s as usize;
            // Forbid arriving at t_stub moving along +t_side.normal() (always a 180° hairpin over t_stub->tp!)
            if ni == ti && nj == tj && (di as f32) * tnx + (dj as f32) * tny > 0.5 {
                continue;
            }
            let bx = xs[ni];
            let by = ys[nj];

            let allow_u_exit = allow_enclosing_stub_escape && u_box.contains_point(tx, ty) && u_box.contains_point(bx, by);
            let allow_v_exit = allow_enclosing_stub_escape && v_box.contains_point(sx, sy) && v_box.contains_point(ax, ay);
            if (!allow_u_exit && segment_intersects_rect(ax, ay, bx, by, u_box))
                || (!allow_v_exit && segment_intersects_rect(ax, ay, bx, by, v_box))
            {
                continue;
            }
            let mut blocked = false;
            for ob in &local_obs {
                if allow_enclosing_stub_escape
                    && ((ob.contains_point(sx, sy) && ob.contains_point(ax, ay))
                        || (ob.contains_point(tx, ty) && ob.contains_point(bx, by)))
                {
                    continue;
                }
                if segment_intersects_rect(ax, ay, bx, by, *ob) {
                    blocked = true;
                    break;
                }
            }
            if blocked {
                continue;
            }

            let seg_len = (bx - ax).abs() + (by - ay).abs();
            let prev_dir = if dir == 2 { s_dir } else { dir };
            let bend_base = if large_grid && !has_prev {
                178.0
            } else if !has_prev && is_large_graph {
                145.0
            } else {
                72.0
            };
            let mut turn_cost = if prev_dir != ndir { bend_base } else { 0.0 };
            // Explicit +240 U-turn penalty whenever consecutive 90° turns rotate the same way
            // (forming a 180° U-hook/reversal instead of an S/Z step!).
            if prev_dir != ndir && !has_prev && is_large_graph {
                let mut cur_sign = 0i8;
                let ndx = di as f32;
                let ndy = dj as f32;
                let c_next = prev_step_dir.0 * ndy - prev_step_dir.1 * ndx;
                if c_next.abs() > 0.5 {
                    cur_sign = if c_next > 0.0 { 1 } else { -1 };
                }
                if cur_sign != 0 {
                    // Walk back along parent chain to find the previous orthogonal 90° turn direction.
                    let mut p = parent[state];
                    let mut child_dx = prev_step_dir.0;
                    let mut child_dy = prev_step_dir.1;
                    let mut steps = 0u8;
                    while p != u32::MAX && steps < 12 {
                        let pp = parent[p as usize];
                        let pcell = p as usize / 3;
                        let px = xs[pcell % nx];
                        let py = ys[pcell / nx];
                        let (prev_dx, prev_dy) = if pp != u32::MAX {
                            let ppcell = pp as usize / 3;
                            let ddx = px - xs[ppcell % nx];
                            let ddy = py - ys[ppcell / nx];
                            (
                                if ddx.abs() < 1e-4 { 0.0 } else if ddx > 0.0 { 1.0 } else { -1.0 },
                                if ddy.abs() < 1e-4 { 0.0 } else if ddy > 0.0 { 1.0 } else { -1.0 },
                            )
                        } else {
                            (snx, sny)
                        };
                        let c_prev = prev_dx * child_dy - prev_dy * child_dx;
                        if c_prev.abs() > 0.5 {
                            let prev_sign = if c_prev > 0.0 { 1i8 } else { -1i8 };
                            if prev_sign == cur_sign {
                                turn_cost += 240.0;
                            }
                            break;
                        }
                        child_dx = prev_dx;
                        child_dy = prev_dy;
                        p = pp;
                        steps += 1;
                    }
                }
            }
            if ni == ti && nj == tj && ndir != t_dir {
                turn_cost += if !has_prev && is_large_graph { 125.0 } else { 45.0 };
                // Check if the final arrival turn into `-t_side.normal()` forms a U-turn.
                if !has_prev && is_large_graph {
                    let arr_dx = di as f32;
                    let arr_dy = dj as f32;
                    let in_dx = -tnx;
                    let in_dy = -tny;
                    let c_arr = arr_dx * in_dy - arr_dy * in_dx;
                    let c_prev = prev_step_dir.0 * arr_dy - prev_step_dir.1 * arr_dx;
                    if c_arr * c_prev > 0.5 {
                        turn_cost += 240.0;
                    }
                }
            }
            let hits_hdr = group_headers
                .iter()
                .any(|h| h.width() > 0.0 && segment_intersects_rect(ax, ay, bx, by, *h));
            if hard_block_headers && hits_hdr {
                continue;
            }
            let header_cost = if hits_hdr {
                if node_rects.len() > 24 { 6000.0 } else { 2400.0 }
            } else {
                0.0
            };
            let foreign_cost = if !foreign_groups.is_empty()
                && foreign_groups
                    .iter()
                    .any(|fg| segment_intersects_rect(ax, ay, bx, by, *fg))
            {
                if !has_prev {
                    900.0 + seg_len * 2.2
                } else {
                    18.0 + seg_len * 0.42
                }
            } else {
                0.0
            };
            // Avoid hugging group borders in parallel (< 12 px) during cold routing (Palmer common region).
            let border_hug_cost = if !allow_enclosing_stub_escape
                && !has_prev
                && seg_len > 8.0
                && !group_boxes.is_empty()
            {
                let horiz = ndir == 0;
                let mid_x = (ax + bx) * 0.5;
                let mid_y = (ay + by) * 0.5;
                let hugs = group_boxes.iter().any(|gb| {
                    if gb.width() <= 0.0 {
                        return false;
                    }
                    if horiz {
                        mid_x > gb.min_x + 4.0
                            && mid_x < gb.max_x - 4.0
                            && ((mid_y - gb.min_y).abs() < 12.0 || (mid_y - gb.max_y).abs() < 12.0)
                    } else {
                        mid_y > gb.min_y + 4.0
                            && mid_y < gb.max_y - 4.0
                            && ((mid_x - gb.min_x).abs() < 12.0 || (mid_x - gb.max_x).abs() < 12.0)
                    }
                });
                if hugs { seg_len * 2.4 + 28.0 } else { 0.0 }
            } else {
                0.0
            };
            let shared_cost = if !has_prev {
                seg_parallel_proximity_pen(ax, ay, bx, by, &local_used, is_large_graph)
            } else if seg_overlaps_used_tol(ax, ay, bx, by, &local_used, if is_large_graph { 10.0 } else { 6.0 }) {
                if is_large_graph { 155.0 } else { 95.0 }
            } else {
                0.0
            };
            let cross_cost = (seg_crosses_used(ax, ay, bx, by, &local_used) as f32) * cross_weight;

            let dev_cost = if has_prev
                && !(prev_bounds.contains_point((ax + bx) * 0.5, (ay + by) * 0.5)
                    && seg_near_polyline_same_dir(ax, ay, bx, by, ndir == 0, prev_pts, 26.0))
            {
                seg_len * 0.42 + if prev_dir != ndir { 18.0 } else { 0.0 }
            } else {
                0.0
            };

            let next_state = (nj * nx + ni) * 3 + ndir;
            let cand_g = g + seg_len + turn_cost + header_cost + foreign_cost + border_hug_cost + shared_cost + cross_cost + dev_cost;
            if cand_g < g_score[next_state] {
                g_score[next_state] = cand_g;
                parent[next_state] = state as u32;
                let h = ((bx - xs[ti]).abs() + (by - ys[tj]).abs()) * h_weight;
                open.push(HeapItem {
                    f: cand_g + h,
                    g: cand_g,
                    state: next_state,
                });
            }
        }
    }

    let mut cur = goal_state?;
    let mut rev_pts = Vec::new();
    while cur != start_state {
        let cell = cur / 3;
        rev_pts.push((xs[cell % nx], ys[cell / nx]));
        let p = parent[cur];
        if p == u32::MAX {
            break;
        }
        cur = p as usize;
    }
    rev_pts.push((xs[si], ys[sj]));
    rev_pts.reverse();

    let mut full = Vec::with_capacity(rev_pts.len() + 2);
    full.push(sp);
    full.extend(rev_pts);
    full.push(tp);
    let simplified = simplify_ortho(full);
    if has_no_hairpin(&simplified) {
        Some(simplified)
    } else {
        None
    }
}

#[allow(clippy::too_many_arguments)]
fn route_curved_edge(
    ei: usize,
    u: usize,
    v: usize,
    sp: (f32, f32),
    tp: (f32, f32),
    s_side: Side,
    t_side: Side,
    s_stub_len: f32,
    t_stub_len: f32,
    residual: bool,
    res_rank: usize,
    pidx: usize,
    multi: usize,
    node_rects: &[Rect],
    padded_nodes: &[Rect],
    arch_nodes: &[Rect],
    arch_nodes_loose: &[Rect],
    astar_tight_nodes: &[Rect],
    group_boxes: &[Rect],
    group_headers: &[Rect],
    global_bounds: Rect,
    used_segs: &mut Vec<SegRecord>,
    already_routed: &[Option<RoutedEdge>],
    all_edges: &[crate::ir::EdgeIR],
    prev_curve: Option<(f32, bool)>,
    prev_sign: f32,
    prev_ortho_pts: &[(f32, f32)],
) -> (RoutedEdge, f32, bool, Option<Vec<(f32, f32)>>) {
    // Canonical chord normal based on (min(u, v), max(u, v)) so opposing A->B and B->A
    // ALWAYS separate onto OPPOSITE sides instead of cancelling!
    let (ca, cb) = if u < v { (sp, tp) } else { (tp, sp) };
    let cdx = cb.0 - ca.0;
    let cdy = cb.1 - ca.1;
    let dist = (cdx * cdx + cdy * cdy).sqrt().max(1.0);
    let nx = -cdy / dist;
    let ny = cdx / dist;

    // 1. Staggered outward residual skip arcs (checks both nodes & headers!)
    if residual {
        let stagger = 58.0 + (res_rank as f32) * 20.0;
        let pts = match s_side {
            Side::Left => {
                let out_x = node_rects[u].min_x.min(node_rects[v].min_x) - stagger;
                vec![sp, (out_x, sp.1), (out_x, tp.1), tp]
            }
            Side::Right => {
                let out_x = node_rects[u].max_x.max(node_rects[v].max_x) + stagger;
                vec![sp, (out_x, sp.1), (out_x, tp.1), tp]
            }
            Side::Top => {
                let out_y = node_rects[u].min_y.min(node_rects[v].min_y) - stagger;
                vec![sp, (sp.0, out_y), (tp.0, out_y), tp]
            }
            Side::Bottom => {
                let out_y = node_rects[u].max_y.max(node_rects[v].max_y) + stagger;
                vec![sp, (sp.0, out_y), (tp.0, out_y), tp]
            }
        };
        if cubic_clear(&pts, u, v, s_side, t_side, node_rects, padded_nodes) == 0.0
            && cubic_header_penalty(&pts, group_headers) == 0.0
        {
            return (finalize_cubic(ei, s_side, t_side, pts), 0.0, true, None);
        }
    }

    // 2. Test candidate single-arch cubic Béziers with outward-clamped handles & hysteresis
    let (snx, sny) = s_side.normal();
    let (tnx, tny) = t_side.normal();
    let handle_base = (dist * 0.34).clamp(32.0, 125.0);
    let handle = match (s_side, t_side) {
        (Side::Bottom, Side::Top) | (Side::Top, Side::Bottom) => {
            ((tp.1 - sp.1).abs() * 0.68).clamp(24.0, handle_base)
        }
        (Side::Right, Side::Left) | (Side::Left, Side::Right) => {
            ((tp.0 - sp.0).abs() * 0.68).clamp(24.0, handle_base)
        }
        _ => handle_base,
    };

    let multi_bias = if multi > 1 {
        let lane = pidx as f32 - (multi - 1) as f32 * 0.5;
        let step = if multi == 2 { 88.0 } else { 62.0 };
        lane * step
    } else {
        0.0
    };

    let mut offsets = Vec::with_capacity(18);
    offsets.push(multi_bias);
    if let Some((po, true)) = prev_curve {
        if (po - multi_bias).abs() > 2.0 {
            offsets.push(po);
        }
        if po.abs() > 20.0 {
            let relax = po - po.signum() * 18.0;
            if (relax - multi_bias).abs() > 4.0 {
                offsets.push(relax);
            }
        }
    }
    for step in [34.0, 68.0, 108.0, 152.0, 200.0, 256.0] {
        offsets.push(multi_bias + step);
        offsets.push(multi_bias - step);
    }

    let mut best: Option<(f32, f32, f32, f32, Vec<(f32, f32)>)> = None;
    for off in offsets {
        let c1 = clamp_handle_outward(
            sp,
            (snx, sny),
            (sp.0 + snx * handle + nx * off, sp.1 + sny * handle + ny * off),
            18.0,
        );
        let c2 = clamp_handle_outward(
            tp,
            (tnx, tny),
            (tp.0 + tnx * handle + nx * off, tp.1 + tny * handle + ny * off),
            18.0,
        );
        let pts = vec![sp, c1, c2, tp];
        // Require wider clearance when relaxing back toward multi_bias so arches don't ping-pong into moving nodes
        let check_nodes = match prev_curve {
            Some((po, true)) if (off - multi_bias).abs() + 2.0 < (po - multi_bias).abs() => arch_nodes_loose,
            _ => arch_nodes,
        };
        let node_pen = cubic_clear(&pts, u, v, s_side, t_side, node_rects, check_nodes);
        let hdr_pen = cubic_header_penalty(&pts, group_headers);
        let cross_pen = if prev_curve.is_none() && node_pen == 0.0 && hdr_pen == 0.0 {
            count_cubic_crossings(&pts, u, v, already_routed, all_edges) as f32 * 165.0
        } else {
            0.0
        };
        let sign_flip = if prev_sign != 0.0 && off.abs() > 8.0 && prev_sign * off < 0.0 {
            240.0
        } else {
            0.0
        };
        let cont_pen = if let Some((po, true)) = prev_curve {
            (off - po).abs() * 1.12 + sign_flip
        } else {
            sign_flip
        };
        let cost = node_pen * 100_000.0
            + hdr_pen * 3500.0
            + cross_pen
            + (off - multi_bias).abs() * 1.3
            + cont_pen;
        if best.as_ref().map_or(true, |(bc, _, _, _, _)| cost < *bc) {
            best = Some((cost, off, node_pen, hdr_pen, pts));
        }
    }

    if let Some((_, best_off, node_pen, hdr_pen, pts)) = &best {
        let block_opposite_extreme_arch = matches!(prev_curve, Some((_, false)))
            && prev_sign != 0.0
            && best_off.abs() > 75.0
            && prev_sign * *best_off < 0.0;
        if *node_pen == 0.0 && *hdr_pen == 0.0 && !block_opposite_extreme_arch {
            return (finalize_cubic(ei, s_side, t_side, pts.clone()), *best_off, true, None);
        }
    }

    // 3. Obstacle-free Hanan A* -> smoothed C1 cubic spline fallback (with corridor continuity!)
    let s_stub = safe_stub(sp, (snx, sny), s_stub_len, u, v, node_rects, padded_nodes, group_headers);
    let t_stub = safe_stub(tp, (tnx, tny), t_stub_len, v, u, node_rects, padded_nodes, group_headers);
    let curved_cw = if prev_ortho_pts.is_empty() { 520.0 } else { 165.0 };
    if let Some(ortho_pts) = astar_ortho(
        sp,
        s_stub,
        t_stub,
        tp,
        s_side,
        t_side,
        u,
        v,
        node_rects,
        padded_nodes,
        group_boxes,
        &[],
        group_headers,
        global_bounds,
        used_segs,
        prev_ortho_pts,
        false,
        false,
        curved_cw,
    )
    .or_else(|| {
        astar_ortho(
            sp,
            s_stub,
            t_stub,
            tp,
            s_side,
            t_side,
            u,
            v,
            node_rects,
            astar_tight_nodes,
            group_boxes,
            &[],
            group_headers,
            global_bounds,
            used_segs,
            prev_ortho_pts,
            false,
            false,
            curved_cw,
        )
    })
    .or_else(|| {
        astar_ortho(
            sp,
            s_stub,
            t_stub,
            tp,
            s_side,
            t_side,
            u,
            v,
            node_rects,
            node_rects,
            group_boxes,
            &[],
            group_headers,
            global_bounds,
            used_segs,
            prev_ortho_pts,
            true,
            false,
            curved_cw,
        )
    }) {
        record_segments(ei, &ortho_pts, used_segs);
        let spline = polyline_to_smooth_cubics(&ortho_pts, u, v, node_rects, group_headers);
        return (finalize_cubic(ei, s_side, t_side, spline), multi_bias, false, Some(ortho_pts));
    }

    // Preserve best deflected candidate instead of reverting to an un-deflected colliding curve
    if let Some((_, best_off, _, _, pts)) = best {
        return (finalize_cubic(ei, s_side, t_side, pts), best_off, true, None);
    }

    let c1 = (sp.0 + snx * handle, sp.1 + sny * handle);
    let c2 = (tp.0 + tnx * handle, tp.1 + tny * handle);
    (finalize_cubic(ei, s_side, t_side, vec![sp, c1, c2, tp]), multi_bias, true, None)
}

/// Ensure cubic control handle stays strictly in front of its port face (prevents looping back into node!).
#[inline]
fn clamp_handle_outward(
    port: (f32, f32),
    normal: (f32, f32),
    ctrl: (f32, f32),
    min_forward: f32,
) -> (f32, f32) {
    let vx = ctrl.0 - port.0;
    let vy = ctrl.1 - port.1;
    let proj = vx * normal.0 + vy * normal.1;
    if proj < min_forward {
        let boost = min_forward - proj;
        (ctrl.0 + normal.0 * boost, ctrl.1 + normal.1 * boost)
    } else {
        ctrl
    }
}

/// Convert an obstacle-free orthogonal polyline into smooth C1 cubic Bézier segments,
/// clamping each corner's rounding radius to actual nearby node and group-header clearance
/// so rounded corners NEVER clip endpoint, obstacle, or group-header corners.
fn polyline_to_smooth_cubics(
    pts: &[(f32, f32)],
    u: usize,
    v: usize,
    node_rects: &[Rect],
    group_headers: &[Rect],
) -> Vec<(f32, f32)> {
    if pts.len() <= 2 {
        let a = pts[0];
        let b = *pts.last().unwrap_or(&a);
        return vec![
            a,
            (a.0 + (b.0 - a.0) / 3.0, a.1 + (b.1 - a.1) / 3.0),
            (a.0 + (b.0 - a.0) * 2.0 / 3.0, a.1 + (b.1 - a.1) * 2.0 / 3.0),
            b,
        ];
    }

    let mut anchors = Vec::with_capacity(pts.len() * 3);
    anchors.push(pts[0]);
    for i in 1..(pts.len() - 1) {
        let prev = pts[i - 1];
        let cur = pts[i];
        let next = pts[i + 1];
        let d1 = dist2(prev, cur).sqrt().max(1.0);
        let d2 = dist2(cur, next).sqrt().max(1.0);
        // Bound corner radius by proximity to any node box or group header
        let mut r = 20.0f32.min(d1 * 0.40).min(d2 * 0.40);
        for (k, nr) in node_rects.iter().enumerate() {
            let clearance = dist_point_to_rect(cur.0, cur.1, *nr);
            let limit = if k == u || k == v {
                (clearance * 0.85).max(3.0)
            } else {
                (clearance * 1.35).max(4.0)
            };
            r = r.min(limit);
        }
        for gh in group_headers {
            if gh.width() > 0.0 {
                let clearance = dist_point_to_rect(cur.0, cur.1, *gh);
                r = r.min((clearance * 1.15).max(2.0));
            }
        }
        let p_in = (cur.0 + (prev.0 - cur.0) / d1 * r, cur.1 + (prev.1 - cur.1) / d1 * r);
        let p_out = (cur.0 + (next.0 - cur.0) / d2 * r, cur.1 + (next.1 - cur.1) / d2 * r);
        anchors.push(p_in);
        anchors.push(cur);
        anchors.push(p_out);
    }
    anchors.push(*pts.last().unwrap());

    let mut out = vec![anchors[0]];
    let mut idx = 0;
    while idx + 1 < anchors.len() {
        if idx % 3 == 1 && idx + 2 < anchors.len() {
            let p0 = anchors[idx];
            let q = anchors[idx + 1];
            let p2 = anchors[idx + 2];
            let c1 = (p0.0 + (q.0 - p0.0) * (2.0 / 3.0), p0.1 + (q.1 - p0.1) * (2.0 / 3.0));
            let c2 = (p2.0 + (q.0 - p2.0) * (2.0 / 3.0), p2.1 + (q.1 - p2.1) * (2.0 / 3.0));
            out.push(c1);
            out.push(c2);
            out.push(p2);
            idx += 2;
        } else {
            let a = anchors[idx];
            let b = anchors[idx + 1];
            out.push((a.0 + (b.0 - a.0) / 3.0, a.1 + (b.1 - a.1) / 3.0));
            out.push((a.0 + (b.0 - a.0) * 2.0 / 3.0, a.1 + (b.1 - a.1) * 2.0 / 3.0));
            out.push(b);
            idx += 1;
        }
    }
    out
}

fn cubic_clear(
    pts: &[(f32, f32)],
    u: usize,
    v: usize,
    s_side: Side,
    t_side: Side,
    node_rects: &[Rect],
    padded_nodes: &[Rect],
) -> f32 {
    let mut pen = 0.0f32;
    let u_in = node_rects[u].expand(-1.5, -1.5);
    let v_in = node_rects[v].expand(-1.5, -1.5);
    let (snx, sny) = s_side.normal();
    let (tnx, tny) = t_side.normal();
    let steps = 28;
    let mut prev = (pts[0].0 + snx * 2.0, pts[0].1 + sny * 2.0);
    for s in 1..=steps {
        let t = s as f32 / steps as f32;
        let cur = if s == steps {
            (pts[3].0 + tnx * 2.0, pts[3].1 + tny * 2.0)
        } else {
            eval_cubic(pts[0], pts[1], pts[2], pts[3], t)
        };
        if segment_intersects_rect(prev.0, prev.1, cur.0, cur.1, u_in)
            || segment_intersects_rect(prev.0, prev.1, cur.0, cur.1, v_in)
        {
            pen += 1.0;
        }
        for (k, ob) in padded_nodes.iter().enumerate() {
            if k == u || k == v {
                continue;
            }
            if segment_intersects_rect(prev.0, prev.1, cur.0, cur.1, *ob) {
                pen += 1.0;
            }
        }
        prev = cur;
    }
    pen
}

fn count_cubic_crossings(
    pts: &[(f32, f32)],
    u: usize,
    v: usize,
    already_routed: &[Option<RoutedEdge>],
    all_edges: &[crate::ir::EdgeIR],
) -> usize {
    const STEPS: usize = 10;
    let mut samp = [(0.0f32, 0.0f32); STEPS + 1];
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for s in 0..=STEPS {
        let p = eval_cubic(pts[0], pts[1], pts[2], pts[3], s as f32 / STEPS as f32);
        samp[s] = p;
        min_x = min_x.min(p.0);
        min_y = min_y.min(p.1);
        max_x = max_x.max(p.0);
        max_y = max_y.max(p.1);
    }
    let cand_box = Rect::new(min_x, min_y, max_x, max_y);
    let mut crosses = 0usize;
    for opt in already_routed {
        let Some(other) = opt else { continue };
        let oe = &all_edges[other.edge_idx];
        if oe.from == u || oe.from == v || oe.to == u || oe.to == v {
            continue;
        }
        if !cand_box.intersects(&other.bounds) {
            continue;
        }
        let mut hit = false;
        for wa in samp.windows(2) {
            for wb in other.samples.windows(2) {
                if segments_properly_cross(wa[0], wa[1], wb[0], wb[1]) {
                    hit = true;
                    break;
                }
            }
            if hit {
                break;
            }
        }
        if hit {
            crosses += 1;
        }
    }
    crosses
}

#[inline]
fn segments_properly_cross(a1: (f32, f32), a2: (f32, f32), b1: (f32, f32), b2: (f32, f32)) -> bool {
    if a1.0.max(a2.0) <= b1.0.min(b2.0) || b1.0.max(b2.0) <= a1.0.min(a2.0) {
        return false;
    }
    if a1.1.max(a2.1) <= b1.1.min(b2.1) || b1.1.max(b2.1) <= a1.1.min(a2.1) {
        return false;
    }
    let ax = a2.0 - a1.0;
    let ay = a2.1 - a1.1;
    let bx = b2.0 - b1.0;
    let by = b2.1 - b1.1;
    let denom = ax * by - ay * bx;
    if denom.abs() < 1e-4 {
        return false;
    }
    let qpx = b1.0 - a1.0;
    let qpy = b1.1 - a1.1;
    let t = (qpx * by - qpy * bx) / denom;
    let u = (qpx * ay - qpy * ax) / denom;
    t > 0.03 && t < 0.97 && u > 0.03 && u < 0.97
}

fn cubic_header_penalty(pts: &[(f32, f32)], headers: &[Rect]) -> f32 {
    let mut pen = 0.0f32;
    let steps = 28;
    let mut prev = pts[0];
    for s in 1..=steps {
        let cur = eval_cubic(pts[0], pts[1], pts[2], pts[3], s as f32 / steps as f32);
        for h in headers {
            if h.width() > 0.0 {
                let padded = h.expand(1.5, 1.5);
                if segment_intersects_rect(prev.0, prev.1, cur.0, cur.1, padded) {
                    pen += 1.0;
                }
            }
        }
        prev = cur;
    }
    pen
}

#[allow(clippy::too_many_arguments)]
fn safe_stub(
    p: (f32, f32),
    normal: (f32, f32),
    desired: f32,
    own: usize,
    partner: usize,
    node_rects: &[Rect],
    padded_nodes: &[Rect],
    group_headers: &[Rect],
) -> (f32, f32) {
    let hdr_pad = if node_rects.len() > 24 { 3.0 } else { 0.0 };
    let mut len = desired;
    for _ in 0..5 {
        let cand = (p.0 + normal.0 * len, p.1 + normal.1 * len);
        let hits_node = padded_nodes.iter().enumerate().any(|(k, ob)| {
            k != own && k != partner && segment_intersects_rect(p.0, p.1, cand.0, cand.1, *ob)
        });
        let hits_hdr = group_headers.iter().any(|h| {
            h.width() > 0.0 && segment_intersects_rect(p.0, p.1, cand.0, cand.1, h.expand(hdr_pad, hdr_pad))
        });
        if !hits_node && !hits_hdr {
            return cand;
        }
        if len <= 22.0 {
            break;
        }
        len = (len * 0.65).max(22.0);
    }
    // Check `>= 22 px` against actual unpadded node_rects + group headers before ever shrinking below 22 px!
    if desired >= 22.0 {
        let cand = (p.0 + normal.0 * 22.0, p.1 + normal.1 * 22.0);
        let hits_node = node_rects.iter().enumerate().any(|(k, ob)| {
            k != own && k != partner && segment_intersects_rect(p.0, p.1, cand.0, cand.1, *ob)
        });
        let hits_hdr = group_headers.iter().any(|h| {
            h.width() > 0.0 && segment_intersects_rect(p.0, p.1, cand.0, cand.1, h.expand(hdr_pad, hdr_pad))
        });
        if !hits_node && !hits_hdr {
            return cand;
        }
    }
    // Check against actual unpadded node_rects + group headers if tight
    let mut len2 = 10.0f32;
    for _ in 0..4 {
        let cand = (p.0 + normal.0 * len2, p.1 + normal.1 * len2);
        let hits_node = node_rects.iter().enumerate().any(|(k, ob)| {
            k != own && k != partner && segment_intersects_rect(p.0, p.1, cand.0, cand.1, *ob)
        });
        let hits_hdr = group_headers.iter().any(|h| {
            h.width() > 0.0 && segment_intersects_rect(p.0, p.1, cand.0, cand.1, h.expand(hdr_pad, hdr_pad))
        });
        if !hits_node && !hits_hdr {
            return cand;
        }
        len2 *= 0.6;
    }
    // Final fallback ignoring headers only if no header-free stub exists
    let mut len3 = 10.0f32;
    for _ in 0..4 {
        let cand = (p.0 + normal.0 * len3, p.1 + normal.1 * len3);
        let hits = node_rects.iter().enumerate().any(|(k, ob)| {
            k != own && k != partner && segment_intersects_rect(p.0, p.1, cand.0, cand.1, *ob)
        });
        if !hits {
            return cand;
        }
        len3 *= 0.6;
    }
    (p.0 + normal.0 * 3.0, p.1 + normal.1 * 3.0)
}

fn ortho_path_clear(
    pts: &[(f32, f32)],
    u: usize,
    v: usize,
    s_side: Side,
    t_side: Side,
    node_rects: &[Rect],
    padded_nodes: &[Rect],
) -> bool {
    if pts.len() < 2 {
        return false;
    }
    // Verify departure and arrival directions strictly exit/enter their port faces (no zero/backward stubs!)
    let (snx, sny) = s_side.normal();
    let (tnx, tny) = t_side.normal();
    let d0x = pts[1].0 - pts[0].0;
    let d0y = pts[1].1 - pts[0].1;
    if d0x * snx + d0y * sny < 1.0 {
        return false;
    }
    let last = pts.len() - 1;
    let dnx = pts[last - 1].0 - pts[last].0;
    let dny = pts[last - 1].1 - pts[last].1;
    if dnx * tnx + dny * tny < 1.0 {
        return false;
    }

    let u_in = node_rects[u].expand(-1.5, -1.5);
    let v_in = node_rects[v].expand(-1.5, -1.5);

    for seg_idx in 0..last {
        let mut a = pts[seg_idx];
        let mut b = pts[seg_idx + 1];
        if seg_idx == 0 {
            a = (a.0 + snx * 2.5, a.1 + sny * 2.5);
        }
        if seg_idx + 1 == last {
            b = (b.0 + tnx * 2.5, b.1 + tny * 2.5);
        }
        if segment_intersects_rect(a.0, a.1, b.0, b.1, u_in)
            || segment_intersects_rect(a.0, a.1, b.0, b.1, v_in)
        {
            return false;
        }
        for (k, ob) in padded_nodes.iter().enumerate() {
            if k == u || k == v {
                continue;
            }
            if segment_intersects_rect(a.0, a.1, b.0, b.1, *ob) {
                return false;
            }
        }
    }
    true
}

fn path_hits_any_rect(pts: &[(f32, f32)], rects: &[Rect]) -> bool {
    for w in pts.windows(2) {
        for r in rects {
            if r.width() > 0.0 && segment_intersects_rect(w[0].0, w[0].1, w[1].0, w[1].1, *r) {
                return true;
            }
        }
    }
    false
}

fn has_no_hairpin(pts: &[(f32, f32)]) -> bool {
    if pts.len() < 3 {
        return true;
    }
    for w in pts.windows(3) {
        let abx = w[1].0 - w[0].0;
        let aby = w[1].1 - w[0].1;
        let bcx = w[2].0 - w[1].0;
        let bcy = w[2].1 - w[1].1;
        if abx * bcx + aby * bcy < -0.5 {
            return false;
        }
    }
    true
}

fn seg_near_polyline_same_dir(
    ax: f32,
    ay: f32,
    bx: f32,
    by: f32,
    horiz: bool,
    poly: &[(f32, f32)],
    tol: f32,
) -> bool {
    let (lo, hi) = if horiz {
        (ax.min(bx), ax.max(bx))
    } else {
        (ay.min(by), ay.max(by))
    };
    let fixed = if horiz { ay } else { ax };
    for w in poly.windows(2) {
        let p_horiz = (w[1].1 - w[0].1).abs() < 1.5;
        let p_vert = (w[1].0 - w[0].0).abs() < 1.5;
        if (horiz && !p_horiz) || (!horiz && !p_vert) {
            continue;
        }
        let (p_fixed, p_lo, p_hi) = if horiz {
            (w[0].1, w[0].0.min(w[1].0), w[0].0.max(w[1].0))
        } else {
            (w[0].0, w[0].1.min(w[1].1), w[0].1.max(w[1].1))
        };
        if (fixed - p_fixed).abs() <= tol && lo <= p_hi + tol && hi >= p_lo - tol {
            return true;
        }
    }
    false
}

fn sample_polyline_t(pts: &[(f32, f32)]) -> [(f32, f32); 3] {
    if pts.is_empty() {
        return [(0.0, 0.0); 3];
    }
    if pts.len() == 1 {
        return [pts[0], pts[0], pts[0]];
    }
    let mut total = 0.0f32;
    for w in pts.windows(2) {
        total += dist2(w[0], w[1]).sqrt();
    }
    if total <= 1e-4 {
        return [pts[0], pts[0], pts[0]];
    }
    let mut out = [pts[0]; 3];
    let targets = [total * 0.25, total * 0.50, total * 0.75];
    let mut ti = 0usize;
    let mut acc = 0.0f32;
    for w in pts.windows(2) {
        let sl = dist2(w[0], w[1]).sqrt();
        let next_acc = acc + sl;
        while ti < 3 && targets[ti] <= next_acc + 1e-4 {
            let f = if sl > 1e-4 { ((targets[ti] - acc) / sl).clamp(0.0, 1.0) } else { 0.0 };
            out[ti] = (w[0].0 + (w[1].0 - w[0].0) * f, w[0].1 + (w[1].1 - w[0].1) * f);
            ti += 1;
        }
        acc = next_acc;
        if ti >= 3 {
            break;
        }
    }
    while ti < 3 {
        out[ti] = pts[pts.len() - 1];
        ti += 1;
    }
    out
}

fn polyline_deviation(a: &[(f32, f32)], b: &[(f32, f32)]) -> f32 {
    if a.len() < 2 || b.len() < 2 {
        return 0.0;
    }
    let pa = sample_polyline_t(a);
    let pb = sample_polyline_t(b);
    let mut sum = 0.0f32;
    for k in 0..3 {
        sum += dist2(pa[k], pb[k]).sqrt();
    }
    sum / 3.0
}

fn score_ortho_path(
    pts: &[(f32, f32)],
    headers: &[Rect],
    used_segs: &[SegRecord],
    prev_pts: &[(f32, f32)],
    cross_weight: f32,
    aggressive_bends: bool,
) -> f32 {
    let mut len = 0.0f32;
    let mut penalty = 0.0f32;
    let bends = pts.len().saturating_sub(2) as f32;
    for w in pts.windows(2) {
        len += (w[1].0 - w[0].0).abs() + (w[1].1 - w[0].1).abs();
        for h in headers {
            if h.width() > 0.0 && segment_intersects_rect(w[0].0, w[0].1, w[1].0, w[1].1, *h) {
                penalty += 2400.0;
            }
        }
        if prev_pts.is_empty() {
            penalty += seg_parallel_proximity_pen(
                w[0].0,
                w[0].1,
                w[1].0,
                w[1].1,
                used_segs,
                cross_weight >= 700.0,
            );
        } else if seg_overlaps_used_tol(w[0].0, w[0].1, w[1].0, w[1].1, used_segs, 6.0) {
            penalty += 95.0;
        }
        penalty += (seg_crosses_used(w[0].0, w[0].1, w[1].0, w[1].1, used_segs) as f32) * cross_weight;
    }
    if prev_pts.is_empty() {
        let digon_excess = count_digon_excess_for_path(pts, used_segs);
        penalty += (digon_excess as f32) * 3000.0;
    }
    if prev_pts.len() >= 2 {
        let dev = polyline_deviation(pts, prev_pts);
        let bend_diff = if pts.len() != prev_pts.len() { 38.0 } else { 0.0 };
        penalty += (dev * 2.4).min(380.0) + bend_diff;
        len + bends * 72.0 + penalty
    } else if aggressive_bends {
        let b_cnt = pts.len().saturating_sub(2);
        let u_turns = crate::cognitive::count_ortho_u_turns(pts) as f32;
        let super_b = crate::cognitive::superlinear_bend_term(b_cnt);
        len + bends * 165.0 + super_b * 85.0 + u_turns * 240.0 + penalty
    } else {
        len + bends * 68.0 + penalty
    }
}

fn seg_crosses_used(ax: f32, ay: f32, bx: f32, by: f32, used: &[SegRecord]) -> usize {
    let horiz = (ay - by).abs() < 1.5;
    let mut count = 0usize;
    if horiz {
        let (x0, x1) = (ax.min(bx), ax.max(bx));
        for s in used {
            if s.horiz {
                continue;
            }
            let (sy0, sy1) = (s.ay.min(s.by), s.ay.max(s.by));
            if s.ax > x0 + 3.0 && s.ax < x1 - 3.0 && ay > sy0 + 3.0 && ay < sy1 - 3.0 {
                count += 1;
            }
        }
    } else {
        let (y0, y1) = (ay.min(by), ay.max(by));
        for s in used {
            if !s.horiz {
                continue;
            }
            let (sx0, sx1) = (s.ax.min(s.bx), s.ax.max(s.bx));
            if s.ay > y0 + 3.0 && s.ay < y1 - 3.0 && ax > sx0 + 3.0 && ax < sx1 - 3.0 {
                count += 1;
            }
        }
    }
    count
}

fn seg_overlaps_used_tol(ax: f32, ay: f32, bx: f32, by: f32, used: &[SegRecord], tol: f32) -> bool {
    let horiz = (ay - by).abs() < 1.5;
    for s in used {
        if s.horiz != horiz {
            continue;
        }
        if horiz {
            if (ay - s.ay).abs() < tol
                && ax.min(bx) < s.ax.max(s.bx) - 4.0
                && ax.max(bx) > s.ax.min(s.bx) + 4.0
            {
                return true;
            }
        } else if (ax - s.ax).abs() < tol
            && ay.min(by) < s.ay.max(s.by) - 4.0
            && ay.max(by) > s.ay.min(s.by) + 4.0
        {
            return true;
        }
    }
    false
}

/// Three-tier parallel proximity cost calibrated to Bouma/ELK spacing & Purchase (1997):
/// - True collinear overlap (`< 4 px`): heavy penalty (`760 + 2.0/px`) so wires never fuse onto one track.
/// - Severe crowding (`4..18 px`): strictly exceeds 2 orthogonal bends (`184`) while below 1 crossing.
/// - Marginal crowding (`18..26 px`): soft nudge toward >= 26 px tracks.
fn seg_parallel_proximity_pen(
    ax: f32,
    ay: f32,
    bx: f32,
    by: f32,
    used: &[SegRecord],
    is_large: bool,
) -> f32 {
    let horiz = (ay - by).abs() < 1.5;
    let mut max_ov_4 = 0.0f32;
    let mut max_ov_18 = 0.0f32;
    let mut has_marginal_26 = false;
    let (alo, ahi) = if horiz { (ax.min(bx), ax.max(bx)) } else { (ay.min(by), ay.max(by)) };
    for s in used {
        if s.horiz != horiz {
            continue;
        }
        let (gap, slo, shi) = if horiz {
            ((ay - s.ay).abs(), s.ax.min(s.bx), s.ax.max(s.bx))
        } else {
            ((ax - s.ax).abs(), s.ay.min(s.by), s.ay.max(s.by))
        };
        if gap >= 26.0 {
            continue;
        }
        let ov = ahi.min(shi) - alo.max(slo);
        if ov <= 4.0 {
            continue;
        }
        if gap < 4.0 {
            if ov > max_ov_4 {
                max_ov_4 = ov;
            }
        } else if gap < 18.0 {
            if ov > max_ov_18 {
                max_ov_18 = ov;
            }
        } else {
            has_marginal_26 = true;
        }
    }
    if max_ov_4 > 0.0 {
        if is_large {
            950.0 + 2.4 * max_ov_4
        } else {
            420.0 + 0.8 * max_ov_4
        }
    } else if max_ov_18 > 0.0 {
        if is_large {
            360.0 + 0.85 * max_ov_18
        } else {
            195.0 + 0.35 * max_ov_18
        }
    } else if has_marginal_26 {
        if is_large { 95.0 } else { 55.0 }
    } else {
        0.0
    }
}

/// Fast per-edge cognitive penalty for cold rip-up-and-reroute ordering and acceptance checks.
fn ortho_edge_cog_penalty(
    ei: usize,
    pts: &[(f32, f32)],
    routed: &[RoutedEdge],
    edges: &[crate::ir::EdgeIR],
    node_rects: &[Rect],
    group_boxes: &[Rect],
    is_compound: bool,
) -> f32 {
    if pts.len() < 2 {
        return 0.0;
    }
    let e = &edges[ei];
    let bends = pts.len().saturating_sub(2);
    let mut len = 0.0f32;
    let mut micro_jogs = 0usize;
    let mut close_18 = 0.0f32;
    let mut marg_26 = 0.0f32;
    let mut near_node = 0.0f32;
    let mut border_hug = 0.0f32;
    let cross_cnt = count_ortho_trial_crossings(ei, pts, routed);

    let last_seg = pts.len() - 2;
    let mut arc = 0.0f32;
    for (si, wa) in pts.windows(2).enumerate() {
        let a_h = (wa[0].1 - wa[1].1).abs() < 1.5;
        let slen = (wa[1].0 - wa[0].0).abs() + (wa[1].1 - wa[0].1).abs();
        len += slen;
        if pts.len() >= 4 && si >= 1 && si <= last_seg.saturating_sub(1) && slen > 0.1 && slen < 24.0 {
            micro_jogs += 1;
        }
        let (alo, ahi, afix) = if a_h {
            (wa[0].0.min(wa[1].0), wa[0].0.max(wa[1].0), wa[0].1)
        } else {
            (wa[0].1.min(wa[1].1), wa[0].1.max(wa[1].1), wa[0].0)
        };
        for (oei, other) in routed.iter().enumerate() {
            if oei == ei || !other.is_ortho {
                continue;
            }
            for wb in other.control_pts.windows(2) {
                let b_h = (wb[0].1 - wb[1].1).abs() < 1.5;
                if a_h != b_h {
                    continue;
                }
                let (blo, bhi, bfix) = if b_h {
                    (wb[0].0.min(wb[1].0), wb[0].0.max(wb[1].0), wb[0].1)
                } else {
                    (wb[0].1.min(wb[1].1), wb[0].1.max(wb[1].1), wb[0].0)
                };
                let gap = (afix - bfix).abs();
                if gap >= 26.0 {
                    continue;
                }
                let ov = ahi.min(bhi) - alo.max(blo);
                if ov < 8.0 {
                    continue;
                }
                if gap < 18.0 {
                    close_18 += ov;
                } else {
                    marg_26 += ov;
                }
            }
        }
        let mid_x = (wa[0].0 + wa[1].0) * 0.5;
        let mid_y = (wa[0].1 + wa[1].1) * 0.5;
        if si >= 1 && si < last_seg && slen > 1.0 {
            if node_rects.iter().enumerate().any(|(k, r)| {
                k != e.from
                    && k != e.to
                    && mid_x >= r.min_x - 16.0
                    && mid_x <= r.max_x + 16.0
                    && mid_y >= r.min_y - 16.0
                    && mid_y <= r.max_y + 16.0
            }) {
                near_node += slen;
            }
        }
        if slen > 1.0 {
            let hugs = group_boxes.iter().any(|gb| {
                if gb.width() <= 0.0 {
                    return false;
                }
                if a_h {
                    mid_x >= gb.min_x
                        && mid_x <= gb.max_x
                        && ((afix - gb.min_y).abs() < 10.0 || (afix - gb.max_y).abs() < 10.0)
                } else {
                    mid_y >= gb.min_y
                        && mid_y <= gb.max_y
                        && ((afix - gb.min_x).abs() < 10.0 || (afix - gb.max_x).abs() < 10.0)
                }
            });
            if hugs {
                border_hug += slen;
            }
        }
        let _ = arc;
        arc += slen;
    }

    let u_turns = crate::cognitive::count_ortho_u_turns(pts);
    // Digon (double-crossing with same partner edge) penalty.
    let mut digon_excess = 0usize;
    for (oei, other) in routed.iter().enumerate() {
        if oei == ei || !other.is_ortho || other.control_pts.len() < 2 {
            continue;
        }
        let pc = count_pair_ortho_crossings(pts, &other.control_pts);
        if pc >= 2 {
            digon_excess += pc - 1;
        }
    }
    let digon_pen = (digon_excess as f32) * 3000.0;
    if node_rects.len() <= 24 {
        let cross_w = if is_compound { 900.0 } else { 650.0 };
        len * 0.5
            + cross_cnt as f32 * cross_w
            + digon_pen
            + bends as f32 * 90.0
            + close_18 * 8.0
            + marg_26 * 2.0
            + near_node * 3.0
            + border_hug * 4.0
            + micro_jogs as f32 * 55.0
    } else {
        crate::cognitive::route_cognitive_penalty(
            len * 0.5 + digon_pen,
            cross_cnt,
            bends,
            u_turns,
            close_18,
            marg_26,
            near_node,
            border_hug,
            micro_jogs,
            is_compound,
        )
    }
}

fn record_segments(ei: usize, pts: &[(f32, f32)], used: &mut Vec<SegRecord>) {
    for w in pts.windows(2) {
        if dist2(w[0], w[1]) < 4.0 {
            continue;
        }
        used.push(SegRecord {
            ei,
            ax: w[0].0,
            ay: w[0].1,
            bx: w[1].0,
            by: w[1].1,
            horiz: (w[0].1 - w[1].1).abs() < 1.5,
        });
    }
}

/// Post-route orthogonal dogleg/staircase collapse: replaces 3-segment U-turns & stepped detours
/// with shorter 1-corner L-replacements whenever doing so stays obstacle/header-free, preserves
/// exact port normal departure/arrival directions, and never increases edge crossings.
#[allow(clippy::too_many_arguments)]
fn collapse_ortho_doglegs(
    routed: &mut [RoutedEdge],
    edges: &[crate::ir::EdgeIR],
    edge_sides: &[(Side, Side, bool)],
    node_rects: &[Rect],
    padded_nodes: &[Rect],
    group_headers: &[Rect],
    mem_pts: &mut [Vec<(f32, f32)>],
    collinear_tol: f32,
    check_all_pairs: bool,
) {
    let hdr_guard: Vec<Rect> = group_headers
        .iter()
        .map(|h| if h.width() > 0.0 { h.expand(1.5, 1.5) } else { *h })
        .collect();
    for ei in 0..routed.len() {
        if !routed[ei].is_ortho || routed[ei].control_pts.len() < 4 {
            continue;
        }
        let e = &edges[ei];
        let (s_side, t_side, _) = edge_sides[ei];
        let (snx, sny) = s_side.normal();
        let (tnx, tny) = t_side.normal();
        let mut pts = routed[ei].control_pts.clone();
        let mut changed = false;

        for _ in 0..6 {
            let mut improved_pass = false;
            if pts.len() < 4 {
                break;
            }
            let cur_cross = count_ortho_trial_crossings(ei, &pts, routed);
            let cur_uturns = crate::cognitive::count_ortho_u_turns(&pts);
            let cur_len: f32 = pts
                .windows(2)
                .map(|w| (w[1].0 - w[0].0).abs() + (w[1].1 - w[0].1).abs())
                .sum();
            let mut i = 0usize;
            while i + 3 < pts.len() {
                let mut best_cand: Option<(usize, usize, usize, f32, Vec<(f32, f32)>)> = None;
                for span in [6usize, 5usize, 4usize, 3usize] {
                    if i + span >= pts.len() {
                        continue;
                    }
                    let p_start = pts[i];
                    let p_end = pts[i + span];
                    // Try direct straight replacement (when collinear) and both 1-corner L-shapes.
                    let mut corner_opts: [Option<(f32, f32)>; 3] = [
                        None,
                        Some((p_end.0, p_start.1)),
                        Some((p_start.0, p_end.1)),
                    ];
                    if (p_start.0 - p_end.0).abs() > 1.5 && (p_start.1 - p_end.1).abs() > 1.5 {
                        corner_opts[0] = None;
                    }
                    for opt_corner in corner_opts {
                        let mut raw = Vec::with_capacity(pts.len() - 1);
                        raw.extend_from_slice(&pts[..=i]);
                        if let Some(c) = opt_corner {
                            raw.push(c);
                        } else if (p_start.0 - p_end.0).abs() > 1.5 && (p_start.1 - p_end.1).abs() > 1.5 {
                            continue;
                        }
                        raw.extend_from_slice(&pts[(i + span)..]);
                        let trial = simplify_ortho(raw);
                        if trial.len() >= pts.len() || trial.len() < 2 || !has_no_hairpin(&trial) {
                            continue;
                        }
                        // Strictly preserve exact orthogonal port departure & arrival normals
                        // and keep first/last bends clear of arrowheads (>= 22 px stub when bent).
                        if trial.len() >= 3 {
                            if !ortho_stubs_ok(&trial, s_side, t_side, 22.0) {
                                continue;
                            }
                        } else {
                            let d0x = trial[1].0 - trial[0].0;
                            let d0y = trial[1].1 - trial[0].1;
                            if d0x * snx + d0y * sny < 2.0 || (d0x * sny - d0y * snx).abs() > 0.5 {
                                continue;
                            }
                            let last = trial.len() - 1;
                            let dnx = trial[last - 1].0 - trial[last].0;
                            let dny = trial[last - 1].1 - trial[last].1;
                            if dnx * tnx + dny * tny < 2.0 || (dnx * tny - dny * tnx).abs() > 0.5 {
                                continue;
                            }
                        }
                        let t_len: f32 = trial
                            .windows(2)
                            .map(|w| (w[1].0 - w[0].0).abs() + (w[1].1 - w[0].1).abs())
                            .sum();
                        if t_len > cur_len + 48.0 {
                            continue;
                        }
                        if !ortho_path_clear(&trial, e.from, e.to, s_side, t_side, node_rects, padded_nodes)
                            || path_hits_any_rect(&trial, &hdr_guard)
                            || ortho_trial_has_immovable_collinear_overlap(ei, &trial, routed, collinear_tol, check_all_pairs)
                        {
                            continue;
                        }
                        let t_cross = count_ortho_trial_crossings(ei, &trial, routed);
                        let t_uturns = crate::cognitive::count_ortho_u_turns(&trial);
                        let strictly_better = t_cross <= cur_cross
                            && (trial.len() < pts.len() || t_uturns < cur_uturns);
                        if strictly_better
                            && best_cand.as_ref().map_or(true, |(bc, bn, bu, bl, _)| {
                                t_cross < *bc
                                    || (t_cross == *bc && trial.len() < *bn)
                                    || (t_cross == *bc && trial.len() == *bn && t_uturns < *bu)
                                    || (t_cross == *bc
                                        && trial.len() == *bn
                                        && t_uturns == *bu
                                        && t_len < *bl)
                            })
                        {
                            best_cand = Some((t_cross, trial.len(), t_uturns, t_len, trial));
                        }
                    }
                }
                if let Some((_, _, _, _, trial)) = best_cand {
                    pts = trial;
                    improved_pass = true;
                    changed = true;
                    break;
                }
                i += 1;
            }
            if !improved_pass {
                break;
            }
        }
        if changed {
            mem_pts[ei] = pts.clone();
            routed[ei] = finalize_ortho(ei, s_side, t_side, pts);
        }
    }
}

/// Smooth cluster-based bus nudging: groups nearby overlapping segments across edges
/// (including fixed port-attached segments as immovable anchors!), sorts multi-wire tracks by
/// turn direction to avoid lane-swap crossings at corridor bends, fans movable interior
/// segments toward `8–11px` spacing, and falls back to directional escape offsets when blocked.
fn nudge_parallel_ortho_clusters(
    routed: &mut [RoutedEdge],
    edges: &[crate::ir::EdgeIR],
    edge_sides: &[(Side, Side, bool)],
    node_rects: &[Rect],
    padded_nodes: &[Rect],
    group_headers: &[Rect],
    wide_lanes: bool,
) {
    #[derive(Clone, Copy)]
    struct SegEntry {
        ei: usize,
        si: usize,
        horiz: bool,
        movable: bool,
        turn_dir: i8,
        coord: f32,
        span_lo: f32,
        span_hi: f32,
    }

    let tight_pad = if wide_lanes { 10.5 } else { 3.5 };
    let tight_nodes: Vec<Rect> = node_rects.iter().map(|r| r.expand(tight_pad, tight_pad)).collect();
    let very_tight_pad = if wide_lanes { 6.0 } else { 1.5 };
    let very_tight_nodes: Vec<Rect> = node_rects.iter().map(|r| r.expand(very_tight_pad, very_tight_pad)).collect();
    let hdr_guard: Vec<Rect> = group_headers
        .iter()
        .map(|h| if h.width() > 0.0 { h.expand(2.0, 2.0) } else { *h })
        .collect();
    let mut dirty_edges = vec![false; routed.len()];
    let large_graph = wide_lanes && node_rects.len() > 28;
    let lane_step = if large_graph {
        22.0f32
    } else if wide_lanes {
        18.0f32
    } else {
        8.0f32
    };
    let min_sep = if large_graph {
        18.0f32
    } else if wide_lanes {
        15.0f32
    } else {
        6.5f32
    };
    let max_passes = if large_graph {
        5usize
    } else if wide_lanes {
        3usize
    } else {
        1usize
    };

    for pass in 0..max_passes {
        let mut segs: Vec<SegEntry> = Vec::new();
        for (ei, r) in routed.iter().enumerate() {
            let len = r.control_pts.len();
            if len < 2 {
                continue;
            }
            for si in 0..(len - 1) {
                let a = r.control_pts[si];
                let b = r.control_pts[si + 1];
                let movable = len >= 4 && si >= 1 && si <= len - 3;
                if (a.1 - b.1).abs() < 1.0 && (a.0 - b.0).abs() > 3.0 {
                    let td = if movable {
                        let p_dy = r.control_pts[si - 1].1 - a.1;
                        let n_dy = r.control_pts[si + 2].1 - b.1;
                        let s = p_dy.signum() + n_dy.signum();
                        if s < -0.5 { -1 } else if s > 0.5 { 1 } else { 0 }
                    } else {
                        0
                    };
                    segs.push(SegEntry {
                        ei,
                        si,
                        horiz: true,
                        movable,
                        turn_dir: td,
                        coord: (a.1 + b.1) * 0.5,
                        span_lo: a.0.min(b.0),
                        span_hi: a.0.max(b.0),
                    });
                } else if (a.0 - b.0).abs() < 1.0 && (a.1 - b.1).abs() > 3.0 {
                    let td = if movable {
                        let p_dx = r.control_pts[si - 1].0 - a.0;
                        let n_dx = r.control_pts[si + 2].0 - b.0;
                        let s = p_dx.signum() + n_dx.signum();
                        if s < -0.5 { -1 } else if s > 0.5 { 1 } else { 0 }
                    } else {
                        0
                    };
                    segs.push(SegEntry {
                        ei,
                        si,
                        horiz: false,
                        movable,
                        turn_dir: td,
                        coord: (a.0 + b.0) * 0.5,
                        span_lo: a.1.min(b.1),
                        span_hi: a.1.max(b.1),
                    });
                }
            }
        }

        let mut visited = vec![false; segs.len()];
        let mut any_moved = false;

        for i in 0..segs.len() {
            if visited[i] {
                continue;
            }
            visited[i] = true;
            let mut cluster = vec![i];
            // Transitive BFS clustering so chains of overlapping near-coincident lanes fan together
            let mut head = 0usize;
            while head < cluster.len() {
                let cur = segs[cluster[head]];
                head += 1;
                for j in 0..segs.len() {
                    if visited[j] || segs[j].horiz != cur.horiz || segs[j].ei == cur.ei {
                        continue;
                    }
                    if (segs[j].coord - cur.coord).abs() < lane_step
                        && segs[j].span_lo < cur.span_hi - 1.5
                        && segs[j].span_hi > cur.span_lo + 1.5
                    {
                        visited[j] = true;
                        cluster.push(j);
                    }
                }
            }
            if cluster.len() < 2 || !cluster.iter().any(|&idx| segs[idx].movable) {
                continue;
            }

            cluster.sort_by(|&a, &b| {
                if wide_lanes && segs[a].turn_dir != segs[b].turn_dir {
                    return segs[a].turn_dir.cmp(&segs[b].turn_dir);
                }
                let ca = segs[a].coord;
                let cb = segs[b].coord;
                if (ca - cb).abs() > 1.0 {
                    ca.partial_cmp(&cb).unwrap_or(Ordering::Equal)
                } else {
                    segs[a].ei.cmp(&segs[b].ei)
                }
            });

            // Pass 0: smooth symmetric fan around cluster mean (fans movable tracks even beside immovable anchors!)
            if pass == 0 && cluster.iter().any(|&idx| segs[idx].movable) {
                let k = cluster.len() as f32;
                let mean_coord: f32 = cluster.iter().map(|&idx| segs[idx].coord).sum::<f32>() / k;

                for (rank, &idx) in cluster.iter().enumerate() {
                    let seg = segs[idx];
                    if !seg.movable {
                        continue;
                    }
                    let target_coord = mean_coord + (rank as f32 - (k - 1.0) * 0.5) * lane_step;
                    let raw_shift = target_coord - seg.coord;
                    if raw_shift.abs() < 0.25 {
                        continue;
                    }
                    let max_span_overlap = cluster
                        .iter()
                        .filter(|&&other| other != idx)
                        .map(|&other| {
                            let o = segs[other];
                            (seg.span_hi.min(o.span_hi) - seg.span_lo.max(o.span_lo)).max(0.0)
                        })
                        .fold(0.0f32, f32::max);
                    let span_ramp = if wide_lanes {
                        (max_span_overlap / 6.0).clamp(0.0, 1.0)
                    } else {
                        (max_span_overlap / 10.0).clamp(0.0, 1.0)
                    };
                    let max_coord_prox = cluster
                        .iter()
                        .filter(|&&other| other != idx)
                        .map(|&other| {
                            ((lane_step - (seg.coord - segs[other].coord).abs()) / lane_step)
                                .clamp(0.0, 1.0)
                        })
                        .fold(0.0f32, f32::max);
                    let offset = if wide_lanes {
                        raw_shift * span_ramp
                    } else {
                        raw_shift * span_ramp * max_coord_prox
                    };
                    if offset.abs() < 0.25 {
                        continue;
                    }
                    let cand_coord = seg.coord + offset;
                    let creates_overlap = wide_lanes
                        && segs.iter().enumerate().any(|(oi, o)| {
                            oi != idx
                                && o.ei != seg.ei
                                && o.horiz == seg.horiz
                                && (o.coord - cand_coord).abs() < 5.0
                                && o.span_lo < seg.span_hi - 2.0
                                && o.span_hi > seg.span_lo + 2.0
                        });
                    if creates_overlap {
                        continue;
                    }
                    let (dx, dy) = if seg.horiz { (0.0, offset) } else { (offset, 0.0) };
                    let cur_pts = &routed[seg.ei].control_pts;
                    let cur_cross = count_ortho_trial_crossings(seg.ei, cur_pts, routed);
                    let mut trial = cur_pts.clone();
                    trial[seg.si].0 += dx;
                    trial[seg.si].1 += dy;
                    trial[seg.si + 1].0 += dx;
                    trial[seg.si + 1].1 += dy;

                    let e = &edges[seg.ei];
                    let (s_side, t_side, _) = edge_sides[seg.ei];
                    if has_no_hairpin(&trial)
                        && (!wide_lanes || ortho_stubs_ok(&trial, s_side, t_side, 22.0))
                        && ortho_path_clear(&trial, e.from, e.to, s_side, t_side, node_rects, padded_nodes)
                        && !path_hits_any_rect(&trial, &hdr_guard)
                        && count_ortho_trial_crossings(seg.ei, &trial, routed) <= cur_cross
                    {
                        routed[seg.ei].control_pts = trial;
                        segs[idx].coord += offset;
                        dirty_edges[seg.ei] = true;
                        any_moved = true;
                    }
                }
            }

            // Hard separation guard: if any movable segment in the cluster is STILL within
            // `min_sep` of an overlapping neighbor, search wide directional escape offsets!
            for &idx in &cluster {
                let seg = segs[idx];
                if !seg.movable {
                    continue;
                }
                let min_neighbor_dist = segs
                    .iter()
                    .enumerate()
                    .filter(|&(oi, o)| {
                        oi != idx
                            && o.ei != seg.ei
                            && o.horiz == seg.horiz
                            && o.span_lo < seg.span_hi - 1.5
                            && o.span_hi > seg.span_lo + 1.5
                    })
                    .map(|(_, o)| (o.coord - seg.coord).abs())
                    .fold(f32::INFINITY, f32::min);
                if min_neighbor_dist >= min_sep {
                    continue;
                }
                let ramp = if wide_lanes {
                    1.0
                } else {
                    ((min_sep - min_neighbor_dist) / (min_sep - 2.0)).clamp(0.0, 1.0)
                };
                if ramp < 0.05 {
                    continue;
                }
                let e = &edges[seg.ei];
                let (s_side, t_side, _) = edge_sides[seg.ei];
                let pref_sign = if seg.turn_dir != 0 {
                    seg.turn_dir as f32
                } else if seg.ei % 2 == 0 {
                    1.0
                } else {
                    -1.0
                };
                let need = (min_sep - min_neighbor_dist).max(lane_step * 0.6);
                let offsets = [
                    lane_step * pref_sign * ramp,
                    -lane_step * pref_sign * ramp,
                    need * pref_sign * ramp,
                    -need * pref_sign * ramp,
                    (lane_step * 1.4) * pref_sign * ramp,
                    -(lane_step * 1.4) * pref_sign * ramp,
                    (lane_step * 1.9) * pref_sign * ramp,
                    -(lane_step * 1.9) * pref_sign * ramp,
                    (lane_step * 2.5) * pref_sign * ramp,
                    -(lane_step * 2.5) * pref_sign * ramp,
                    min_sep * pref_sign * ramp,
                    -min_sep * pref_sign * ramp,
                ];
                let last_resort_offsets = [
                    12.0 * pref_sign,
                    -12.0 * pref_sign,
                    9.5 * pref_sign,
                    -9.5 * pref_sign,
                    7.5 * pref_sign,
                    -7.5 * pref_sign,
                ];
                let cur_cross = count_ortho_trial_crossings(seg.ei, &routed[seg.ei].control_pts, routed);
                let max_tier: u8 = if min_neighbor_dist < 12.5 { 2 } else { 1 };
                let mut best_trial: Option<(usize, f32, Vec<(f32, f32)>)> = None;
                for obs_tier in 0..=max_tier {
                    let obs = match obs_tier {
                        0 => padded_nodes,
                        1 => &tight_nodes,
                        _ => &very_tight_nodes,
                    };
                    let hdrs = if obs_tier == 2 { group_headers } else { &hdr_guard };
                    let req_sep = if !wide_lanes {
                        if obs_tier == 2 { 3.5f32 } else { min_sep * ramp.max(0.5) }
                    } else if obs_tier == 2 {
                        9.0f32.min(min_sep)
                    } else {
                        min_sep * ramp.max(0.75)
                    };
                    let cand_iter = offsets
                        .iter()
                        .copied()
                        .chain(if obs_tier == 2 { last_resort_offsets.as_slice() } else { &[] }.iter().copied());
                    for offset in cand_iter {
                        if offset.abs() < 0.3 {
                            continue;
                        }
                        let cand_coord = seg.coord + offset;
                        let collides_other = segs.iter().enumerate().any(|(oi, o)| {
                            oi != idx
                                && o.ei != seg.ei
                                && o.horiz == seg.horiz
                                && (o.coord - cand_coord).abs() < req_sep.min(offset.abs() * 0.95)
                                && o.span_lo < seg.span_hi - 1.5
                                && o.span_hi > seg.span_lo + 1.5
                        });
                        if collides_other {
                            continue;
                        }
                        let (dx, dy) = if seg.horiz { (0.0, offset) } else { (offset, 0.0) };
                        let mut trial = routed[seg.ei].control_pts.clone();
                        trial[seg.si].0 += dx;
                        trial[seg.si].1 += dy;
                        trial[seg.si + 1].0 += dx;
                        trial[seg.si + 1].1 += dy;
                        if has_no_hairpin(&trial)
                            && (!wide_lanes || ortho_stubs_ok(&trial, s_side, t_side, 22.0))
                            && ortho_path_clear(&trial, e.from, e.to, s_side, t_side, node_rects, obs)
                            && !path_hits_any_rect(&trial, hdrs)
                        {
                            let cross_cnt = count_ortho_trial_crossings(seg.ei, &trial, routed);
                            if (cross_cnt <= cur_cross || (wide_lanes && min_neighbor_dist < 4.5))
                                && best_trial.as_ref().map_or(true, |(bc, _, _)| cross_cnt < *bc)
                            {
                                best_trial = Some((cross_cnt, offset, trial));
                                if cross_cnt == 0 {
                                    break;
                                }
                            }
                        }
                    }
                    if best_trial.is_some() {
                        break;
                    }
                }
                if let Some((_, offset, trial)) = best_trial {
                    routed[seg.ei].control_pts = trial;
                    segs[idx].coord += offset;
                    dirty_edges[seg.ei] = true;
                    any_moved = true;
                }
            }
        }

        if !any_moved {
            break;
        }
    }

    // Cold-only final collinear-overlap & severe-crowding breaker: eliminates residual `< 4.5 px`
    // fused wires first, then widens remaining long `< 18 px` parallel runs without adding crossings.
    if wide_lanes {
        let breaker_offsets = [
            -22.0f32, 22.0, -28.0, 28.0, -18.0, 18.0, -36.0, 36.0, -44.0, 44.0, -56.0, 56.0,
            -68.0, 68.0, -82.0, 82.0, -98.0, 98.0, -14.0, 14.0, -11.0, 11.0, -8.5, 8.5, -6.5, 6.5,
            -5.0, 5.0,
        ];
        for _ in 0..4 {
            let mut moved = false;
            for ei in 0..routed.len() {
                let len = routed[ei].control_pts.len();
                if len < 4 {
                    continue;
                }
                for si in 1..=(len - 3) {
                    let a = routed[ei].control_pts[si];
                    let b = routed[ei].control_pts[si + 1];
                    let horiz = (a.1 - b.1).abs() < 1.0;
                    let vert = (a.0 - b.0).abs() < 1.0;
                    if !horiz && !vert {
                        continue;
                    }
                    let (coord, lo, hi) = if horiz {
                        ((a.1 + b.1) * 0.5, a.0.min(b.0), a.0.max(b.0))
                    } else {
                        ((a.0 + b.0) * 0.5, a.1.min(b.1), a.1.max(b.1))
                    };
                    if hi - lo < 4.0 {
                        continue;
                    }
                    let has_collin = |cand_c: f32, req_gap: f32, r_slice: &[RoutedEdge]| -> bool {
                        r_slice.iter().enumerate().any(|(oei, other)| {
                            if oei == ei || !other.is_ortho {
                                return false;
                            }
                            other.control_pts.windows(2).any(|wb| {
                                let oh = (wb[0].1 - wb[1].1).abs() < 1.0;
                                let ov = (wb[0].0 - wb[1].0).abs() < 1.0;
                                if horiz != oh || (!horiz && !ov) {
                                    return false;
                                }
                                let (oc, olo, ohi) = if horiz {
                                    ((wb[0].1 + wb[1].1) * 0.5, wb[0].0.min(wb[1].0), wb[0].0.max(wb[1].0))
                                } else {
                                    ((wb[0].0 + wb[1].0) * 0.5, wb[0].1.min(wb[1].1), wb[0].1.max(wb[1].1))
                                };
                                (oc - cand_c).abs() < req_gap && olo < hi - 2.0 && ohi > lo + 2.0
                            })
                        })
                    };
                    let severe_fused = has_collin(coord, 4.5, routed);
                    let close_18 = !severe_fused && has_collin(coord, 18.0, routed);
                    if !severe_fused && !close_18 {
                        continue;
                    }
                    let e = &edges[ei];
                    let (s_side, t_side, _) = edge_sides[ei];
                    let cur_cross = count_ortho_trial_crossings(ei, &routed[ei].control_pts, routed);
                    let mut best: Option<(usize, f32, Vec<(f32, f32)>)> = None;
                    let req_tiers: &[f32] = if severe_fused {
                        &[18.0, 11.0, 4.2]
                    } else {
                        &[18.0]
                    };
                    'tier: for (obs_tier, &req_g) in req_tiers.iter().enumerate() {
                        let obs = match obs_tier {
                            0 => padded_nodes,
                            1 => &tight_nodes,
                            _ => &very_tight_nodes,
                        };
                        let hdrs = if obs_tier == 2 { group_headers } else { &hdr_guard };
                        for off in breaker_offsets {
                            let cc = coord + off;
                            if has_collin(cc, req_g, routed) {
                                continue;
                            }
                            let (dx, dy) = if horiz { (0.0, off) } else { (off, 0.0) };
                            let mut trial = routed[ei].control_pts.clone();
                            trial[si].0 += dx;
                            trial[si].1 += dy;
                            trial[si + 1].0 += dx;
                            trial[si + 1].1 += dy;
                            if has_no_hairpin(&trial)
                                && ortho_stubs_ok(&trial, s_side, t_side, 22.0)
                                && ortho_path_clear(&trial, e.from, e.to, s_side, t_side, node_rects, obs)
                                && !path_hits_any_rect(&trial, hdrs)
                            {
                                let xc = count_ortho_trial_crossings(ei, &trial, routed);
                                if close_18 && xc > cur_cross {
                                    continue;
                                }
                                let score_key = (xc, off.abs());
                                if best.as_ref().map_or(true, |(bx, bo, _)| score_key < (*bx, bo.abs())) {
                                    best = Some((xc, off, trial));
                                }
                            }
                        }
                        if best.is_some() {
                            break 'tier;
                        }
                    }
                    if let Some((_, _, trial)) = best {
                        routed[ei].control_pts = trial;
                        dirty_edges[ei] = true;
                        moved = true;
                    }
                }
            }
            if !moved {
                break;
            }
        }

        // Last-resort PCB stub-jog escape for cold immovable port-attached segments (`si == 0` or `len-2`)
        // that still fuse collinearly (`gap < 4.0 px`, `ov >= 6.0 px`) with another wire beyond their 18px stub.
        for ei in 0..routed.len() {
            let len = routed[ei].control_pts.len();
            if len < 2 {
                continue;
            }
            for &si in &[0usize, len - 2] {
                if si >= len - 1 || (si == len - 2 && len == 2) {
                    continue;
                }
                let a = routed[ei].control_pts[si];
                let b = routed[ei].control_pts[si + 1];
                let horiz = (a.1 - b.1).abs() < 1.0;
                let vert = (a.0 - b.0).abs() < 1.0;
                if !horiz && !vert {
                    continue;
                }
                let slen = (b.0 - a.0).abs() + (b.1 - a.1).abs();
                if slen < 56.0 {
                    continue;
                }
                let (coord, lo, hi) = if horiz {
                    ((a.1 + b.1) * 0.5, a.0.min(b.0), a.0.max(b.0))
                } else {
                    ((a.0 + b.0) * 0.5, a.1.min(b.1), a.1.max(b.1))
                };
                let is_fused = |c: f32, r_slice: &[RoutedEdge], gap: f32| -> bool {
                    r_slice.iter().enumerate().any(|(oei, other)| {
                        if oei == ei || !other.is_ortho {
                            return false;
                        }
                        other.control_pts.windows(2).any(|wb| {
                            let oh = (wb[0].1 - wb[1].1).abs() < 1.0;
                            let ov = (wb[0].0 - wb[1].0).abs() < 1.0;
                            if horiz != oh || (!horiz && !ov) {
                                return false;
                            }
                            let (oc, olo, ohi) = if horiz {
                                ((wb[0].1 + wb[1].1) * 0.5, wb[0].0.min(wb[1].0), wb[0].0.max(wb[1].0))
                            } else {
                                ((wb[0].0 + wb[1].0) * 0.5, wb[0].1.min(wb[1].1), wb[0].1.max(wb[1].1))
                            };
                            (oc - c).abs() < gap && olo < hi - 6.0 && ohi > lo + 6.0
                        })
                    })
                };
                if !is_fused(coord, routed, 4.0) {
                    continue;
                }
                let e = &edges[ei];
                let (s_side, t_side, _) = edge_sides[ei];
                let (dir_x, dir_y) = if horiz {
                    ((b.0 - a.0).signum(), 0.0)
                } else {
                    (0.0, (b.1 - a.1).signum())
                };
                let mut chosen: Option<Vec<(f32, f32)>> = None;
                'jog: for obs_tier in 0..=2u8 {
                    let obs = match obs_tier {
                        0 => padded_nodes,
                        1 => &tight_nodes,
                        _ => &very_tight_nodes,
                    };
                    let hdrs = if obs_tier == 2 { group_headers } else { &hdr_guard };
                    for stub in [22.0f32, 32.0, 44.0] {
                        if stub * 2.0 + 4.0 >= slen {
                            continue;
                        }
                        for off in [-18.0f32, 18.0, -24.0, 24.0, -12.0, 12.0, -32.0, 32.0] {
                            if is_fused(coord + off, routed, 10.0f32.min(off.abs() * 0.9)) {
                                continue;
                            }
                            let (dx, dy) = if horiz { (0.0, off) } else { (off, 0.0) };
                            let mut trial = Vec::with_capacity(len + 4);
                            if si == 0 && len >= 3 {
                                let s1 = (a.0 + dir_x * stub, a.1 + dir_y * stub);
                                let e1 = (b.0 - dir_x * stub, b.1 - dir_y * stub);
                                trial.push(a);
                                trial.push(s1);
                                trial.push((s1.0 + dx, s1.1 + dy));
                                trial.push((e1.0 + dx, e1.1 + dy));
                                trial.push(e1);
                                trial.extend_from_slice(&routed[ei].control_pts[1..]);
                            } else if si == len - 2 && len >= 3 {
                                let s1 = (a.0 + dir_x * stub, a.1 + dir_y * stub);
                                let e1 = (b.0 - dir_x * stub, b.1 - dir_y * stub);
                                trial.extend_from_slice(&routed[ei].control_pts[..=si]);
                                trial.push(s1);
                                trial.push((s1.0 + dx, s1.1 + dy));
                                trial.push((e1.0 + dx, e1.1 + dy));
                                trial.push(e1);
                                trial.push(b);
                            } else {
                                continue;
                            }
                            let trial = simplify_ortho(trial);
                            if has_no_hairpin(&trial)
                                && ortho_stubs_ok(&trial, s_side, t_side, 22.0)
                                && ortho_path_clear(&trial, e.from, e.to, s_side, t_side, node_rects, obs)
                                && !path_hits_any_rect(&trial, hdrs)
                                && !ortho_trial_has_immovable_collinear_overlap(ei, &trial, routed, 4.5, true)
                            {
                                chosen = Some(trial);
                                break 'jog;
                            }
                        }
                    }
                }
                if let Some(trial) = chosen {
                    routed[ei].control_pts = trial;
                    dirty_edges[ei] = true;
                    break;
                }
            }
        }
    }

    for (ei, dirty) in dirty_edges.into_iter().enumerate() {
        if dirty {
            let r = &mut routed[ei];
            let (samples, cum_len, total_len, bounds) = sample_polyline(&r.control_pts);
            let np = r.control_pts.len();
            if np >= 2 {
                r.start_angle = (r.control_pts[0].1 - r.control_pts[1].1)
                    .atan2(r.control_pts[0].0 - r.control_pts[1].0);
                r.end_angle = (r.control_pts[np - 1].1 - r.control_pts[np - 2].1)
                    .atan2(r.control_pts[np - 1].0 - r.control_pts[np - 2].0);
            }
            r.samples = samples;
            r.cum_len = cum_len;
            r.total_len = total_len;
            r.bounds = bounds;
        }
    }
}

/// Rejects collinear overlaps that post-route bus nudging cannot separate:
/// - If a trial segment is immovable (port-attached, or `trial.len() < 4`), reject overlap `< 6.5px`
///   against ANY segment of another edge.
/// - If a trial segment is movable (`1 <= si <= trial.len() - 3`), only reject exact overlap `< tol`
///   against immovable port-attached segments of another edge (step 4 cleanly fans movable tracks!).
fn ortho_trial_has_immovable_collinear_overlap(
    ei: usize,
    trial: &[(f32, f32)],
    routed: &[RoutedEdge],
    movable_tol: f32,
    check_all_pairs: bool,
) -> bool {
    let t_len = trial.len();
    for (si, wa) in trial.windows(2).enumerate() {
        let a_h = (wa[0].1 - wa[1].1).abs() < 1.5;
        let a_v = (wa[0].0 - wa[1].0).abs() < 1.5;
        if !a_h && !a_v {
            continue;
        }
        let a_movable = t_len >= 4 && si >= 1 && si <= t_len - 3;
        for (oei, other) in routed.iter().enumerate() {
            if oei == ei || !other.is_ortho {
                continue;
            }
            let o_len = other.control_pts.len();
            for (osi, wb) in other.control_pts.windows(2).enumerate() {
                let b_movable = o_len >= 4 && osi >= 1 && osi <= o_len - 3;
                let tol = if !a_movable && !b_movable {
                    15.0
                } else if !a_movable {
                    11.0
                } else if !b_movable {
                    movable_tol
                } else if check_all_pairs {
                    movable_tol
                } else {
                    continue;
                };
                if a_h {
                    if (wb[0].1 - wb[1].1).abs() < 1.5
                        && (wa[0].1 - wb[0].1).abs() < tol
                        && wa[0].0.min(wa[1].0) < wb[0].0.max(wb[1].0) - 4.0
                        && wa[0].0.max(wa[1].0) > wb[0].0.min(wb[1].0) + 4.0
                    {
                        return true;
                    }
                } else if (wb[0].0 - wb[1].0).abs() < 1.5
                    && (wa[0].0 - wb[0].0).abs() < tol
                    && wa[0].1.min(wa[1].1) < wb[0].1.max(wb[1].1) - 4.0
                    && wa[0].1.max(wa[1].1) > wb[0].1.min(wb[1].1) + 4.0
                {
                    return true;
                }
            }
        }
    }
    false
}

fn count_ortho_trial_crossings(ei: usize, trial: &[(f32, f32)], routed: &[RoutedEdge]) -> usize {
    let mut count = 0usize;
    for (oei, other) in routed.iter().enumerate() {
        if oei == ei || !other.is_ortho {
            continue;
        }
        for wa in trial.windows(2) {
            let a_h = (wa[0].1 - wa[1].1).abs() < 1.5;
            for wb in other.control_pts.windows(2) {
                let b_h = (wb[0].1 - wb[1].1).abs() < 1.5;
                if a_h == b_h {
                    continue;
                }
                if a_h {
                    let (x0, x1) = (wa[0].0.min(wa[1].0), wa[0].0.max(wa[1].0));
                    let (y0, y1) = (wb[0].1.min(wb[1].1), wb[0].1.max(wb[1].1));
                    if wb[0].0 > x0 + 3.0 && wb[0].0 < x1 - 3.0 && wa[0].1 > y0 + 3.0 && wa[0].1 < y1 - 3.0 {
                        count += 1;
                    }
                } else {
                    let (y0, y1) = (wa[0].1.min(wa[1].1), wa[0].1.max(wa[1].1));
                    let (x0, x1) = (wb[0].0.min(wb[1].0), wb[0].0.max(wb[1].0));
                    if wa[0].0 > x0 + 3.0 && wa[0].0 < x1 - 3.0 && wb[0].1 > y0 + 3.0 && wb[0].1 < y1 - 3.0 {
                        count += 1;
                    }
                }
            }
        }
    }
    count
}

/// Collapse ONLY same-direction collinear points (never erases a 180° reversal!) and strip zero-length dups.
fn simplify_ortho(raw: Vec<(f32, f32)>) -> Vec<(f32, f32)> {
    let mut dedup: Vec<(f32, f32)> = Vec::with_capacity(raw.len());
    for p in raw {
        if dedup.last().map_or(true, |&prev| dist2(prev, p) > 0.25) {
            dedup.push(p);
        }
    }
    let mut out: Vec<(f32, f32)> = Vec::with_capacity(dedup.len());
    for p in dedup {
        while out.len() >= 2 {
            let a = out[out.len() - 2];
            let b = out[out.len() - 1];
            let abx = b.0 - a.0;
            let aby = b.1 - a.1;
            let bpx = p.0 - b.0;
            let bpy = p.1 - b.1;
            let col_x = abx.abs() < 0.5 && bpx.abs() < 0.5 && aby * bpy >= 0.0;
            let col_y = aby.abs() < 0.5 && bpy.abs() < 0.5 && abx * bpx >= 0.0;
            if col_x || col_y {
                out.pop();
            } else {
                break;
            }
        }
        if out.last().map_or(true, |&prev| dist2(prev, p) > 0.25) {
            out.push(p);
        }
    }
    out
}

fn finalize_ortho(ei: usize, s_side: Side, t_side: Side, pts: Vec<(f32, f32)>) -> RoutedEdge {
    let (samples, cum_len, total_len, bounds) = sample_polyline(&pts);
    let n = pts.len();
    let end_angle = if n >= 2 {
        (pts[n - 1].1 - pts[n - 2].1).atan2(pts[n - 1].0 - pts[n - 2].0)
    } else {
        0.0
    };
    let start_angle = if n >= 2 {
        (pts[0].1 - pts[1].1).atan2(pts[0].0 - pts[1].0)
    } else {
        0.0
    };
    RoutedEdge {
        edge_idx: ei,
        s_side,
        t_side,
        is_ortho: true,
        control_pts: pts,
        samples,
        cum_len,
        total_len,
        bounds,
        start_angle,
        end_angle,
    }
}

fn finalize_cubic(ei: usize, s_side: Side, t_side: Side, pts: Vec<(f32, f32)>) -> RoutedEdge {
    let mut samples = Vec::new();
    let segs = (pts.len().saturating_sub(1)) / 3;
    for s in 0..segs {
        let p0 = pts[s * 3];
        let c1 = pts[s * 3 + 1];
        let c2 = pts[s * 3 + 2];
        let p3 = pts[s * 3 + 3];
        let approx_len =
            dist2(p0, c1).sqrt() + dist2(c1, c2).sqrt() + dist2(c2, p3).sqrt();
        let sub = ((approx_len / 18.0).ceil() as usize).clamp(6, 28);
        let start_k = usize::from(s > 0);
        for k in start_k..=sub {
            samples.push(eval_cubic(p0, c1, c2, p3, k as f32 / sub as f32));
        }
    }
    let (cum_len, total_len) = cumulative_lengths(&samples);
    let bounds = points_bounds(&samples);
    let n = samples.len();
    let end_angle = if n >= 2 {
        (samples[n - 1].1 - samples[n - 2].1).atan2(samples[n - 1].0 - samples[n - 2].0)
    } else {
        0.0
    };
    let start_angle = if n >= 2 {
        (samples[0].1 - samples[1].1).atan2(samples[0].0 - samples[1].0)
    } else {
        0.0
    };
    RoutedEdge {
        edge_idx: ei,
        s_side,
        t_side,
        is_ortho: false,
        control_pts: pts,
        samples,
        cum_len,
        total_len,
        bounds,
        start_angle,
        end_angle,
    }
}

fn sample_polyline(pts: &[(f32, f32)]) -> (Vec<(f32, f32)>, Vec<f32>, f32, Rect) {
    let mut samples = Vec::with_capacity(pts.len() * 4);
    for (i, w) in pts.windows(2).enumerate() {
        let d = dist2(w[0], w[1]).sqrt();
        let steps = ((d / 18.0).ceil() as usize).clamp(1, 24);
        let start = usize::from(i > 0);
        for k in start..=steps {
            let t = k as f32 / steps as f32;
            samples.push((w[0].0 + (w[1].0 - w[0].0) * t, w[0].1 + (w[1].1 - w[0].1) * t));
        }
    }
    if samples.is_empty() && !pts.is_empty() {
        samples.push(pts[0]);
    }
    let (cum_len, total_len) = cumulative_lengths(&samples);
    let bounds = points_bounds(&samples);
    (samples, cum_len, total_len, bounds)
}

fn points_bounds(pts: &[(f32, f32)]) -> Rect {
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for &(x, y) in pts {
        min_x = min_x.min(x);
        min_y = min_y.min(y);
        max_x = max_x.max(x);
        max_y = max_y.max(y);
    }
    if min_x.is_finite() {
        Rect::new(min_x, min_y, max_x, max_y)
    } else {
        Rect::new(0.0, 0.0, 0.0, 0.0)
    }
}

fn cumulative_lengths(pts: &[(f32, f32)]) -> (Vec<f32>, f32) {
    let mut cum = Vec::with_capacity(pts.len());
    let mut total = 0.0f32;
    for (i, &p) in pts.iter().enumerate() {
        if i > 0 {
            total += dist2(pts[i - 1], p).sqrt();
        }
        cum.push(total);
    }
    (cum, total)
}

#[inline]
pub fn eval_cubic(
    p0: (f32, f32),
    c1: (f32, f32),
    c2: (f32, f32),
    p3: (f32, f32),
    t: f32,
) -> (f32, f32) {
    let u = 1.0 - t;
    let uu = u * u;
    let tt = t * t;
    let b0 = uu * u;
    let b1 = 3.0 * uu * t;
    let b2 = 3.0 * u * tt;
    let b3 = tt * t;
    (
        b0 * p0.0 + b1 * c1.0 + b2 * c2.0 + b3 * p3.0,
        b0 * p0.1 + b1 * c1.1 + b2 * c2.1 + b3 * p3.1,
    )
}

#[inline]
fn dist2(a: (f32, f32), b: (f32, f32)) -> f32 {
    let dx = b.0 - a.0;
    let dy = b.1 - a.1;
    dx * dx + dy * dy
}

#[inline]
fn dist_point_to_rect(x: f32, y: f32, r: Rect) -> f32 {
    let dx = (r.min_x - x).max(0.0).max(x - r.max_x);
    let dy = (r.min_y - y).max(0.0).max(y - r.max_y);
    (dx * dx + dy * dy).sqrt()
}

fn nearest_idx(sorted: &[f32], val: f32) -> usize {
    match sorted.binary_search_by(|v| v.partial_cmp(&val).unwrap_or(Ordering::Equal)) {
        Ok(i) => i,
        Err(i) => {
            if i == 0 {
                0
            } else if i >= sorted.len() {
                sorted.len() - 1
            } else if (sorted[i] - val).abs() < (val - sorted[i - 1]).abs() {
                i
            } else {
                i - 1
            }
        }
    }
}

/// Liang-Barsky exact segment-vs-AABB intersection check.
pub fn segment_intersects_rect(ax: f32, ay: f32, bx: f32, by: f32, r: Rect) -> bool {
    let dx = bx - ax;
    let dy = by - ay;
    let mut t0 = 0.0f32;
    let mut t1 = 1.0f32;
    let checks = [
        (-dx, ax - r.min_x),
        (dx, r.max_x - ax),
        (-dy, ay - r.min_y),
        (dy, r.max_y - ay),
    ];
    for (p, q) in checks {
        if p.abs() < 1e-6 {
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
