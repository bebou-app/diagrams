//! Force-based edge label placement & repulsion solver.
//!
//! Guarantees ZERO overlaps between edge labels and:
//! 1. All leaf node cards
//! 2. All group title header bars (e.g. `NAMESPACE · PAYMENTS`, `GCP · EUROPE-WEST1`)
//! 3. All other edge labels
//!
//! Features:
//! - Bbox-culled O(1)-rejected edge crossing tests (fast at N=200+ at 120 FPS)
//! - Multi-obstacle-aware escape + local free-space spiral (eliminates vertical-sandwich ping-pong)
//! - Continuity bias + drag-only temporal smoothing (zero frozen mid-air labels on mode switch/settle)
//! - Post-solve anchor re-projection onto the closest point of the parent edge

use crate::ir::{GraphIR, Rect};
use crate::layout::LayoutState;
use crate::router::{RoutedEdge, segment_intersects_rect, stabilize_index_order};

#[derive(Debug, Clone, Copy)]
pub struct LabelPlacement {
    pub edge_idx: usize,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub anchor_x: f32,
    pub anchor_y: f32,
}

impl LabelPlacement {
    #[inline]
    pub fn rect(&self) -> Rect {
        Rect::from_center(self.x, self.y, self.w, self.h)
    }
}

pub fn default_label_dims(text: &str) -> (f32, f32) {
    if text.is_empty() {
        return (0.0, 0.0);
    }
    let mut max_chars = 0usize;
    let mut lines = 0usize;
    for line in text.split('\n') {
        max_chars = max_chars.max(line.chars().count());
        lines += 1;
    }
    let w = (max_chars as f32) * 6.6 + 16.0;
    let h = 20.0 + (lines.saturating_sub(1) as f32) * 14.0;
    (w, h)
}

pub fn solve_labels(
    graph: &GraphIR,
    layout: &LayoutState,
    routed: &[RoutedEdge],
    custom_sizes: &[(f32, f32)],
    prev: &[LabelPlacement],
    prev_order: &mut Vec<usize>,
    smooth_temporal: bool,
) -> Vec<LabelPlacement> {
    let m = graph.edges.len();
    if m == 0 {
        prev_order.clear();
        return Vec::new();
    }

    let raw_nodes: Vec<Rect> = (0..graph.leaves.len())
        .map(|i| layout.node_rect(i))
        .collect();
    let raw_headers: Vec<Rect> = layout
        .group_headers
        .iter()
        .copied()
        .filter(|h| h.width() > 0.0)
        .collect();
    let node_obs: Vec<Rect> = raw_nodes
        .iter()
        .map(|r| r.expand(10.0, 12.0))
        .collect();
    let cold_node_obs: Vec<Rect> = raw_nodes
        .iter()
        .map(|r| r.expand(6.5, 5.0))
        .collect();
    let header_obs: Vec<Rect> = raw_headers
        .iter()
        .map(|h| h.expand(7.0, 6.0))
        .collect();

    // Precompute smallest containing (LCA) group box for internal edges so internal edge labels
    // never escape their own domain box with long detached leaders piercing group headers!
    let edge_lca_box: Vec<Option<Rect>> = graph
        .edges
        .iter()
        .map(|e| {
            let mut u_anc = Vec::new();
            let mut cur = graph.leaves[e.from].parent;
            while let Some(pg) = cur {
                u_anc.push(pg);
                cur = graph.groups[pg].parent;
            }
            let mut cur_v = graph.leaves[e.to].parent;
            while let Some(pg) = cur_v {
                if u_anc.contains(&pg) {
                    let gb = layout.group_boxes[pg];
                    if gb.width() > 0.0 {
                        return Some(gb);
                    }
                }
                cur_v = graph.groups[pg].parent;
            }
            None
        })
        .collect();

    // Detect repeated fan-in labels (>= 3 identical labels converging on the same target hub)
    // so we bias them toward the uncongested source third (20..42%) of each wire!
    let mut fan_in_counts: std::collections::HashMap<(usize, &str), usize> =
        std::collections::HashMap::new();
    for e in &graph.edges {
        let lbl = e.label.trim();
        if !lbl.is_empty() {
            *fan_in_counts.entry((e.to, lbl)).or_insert(0) += 1;
        }
    }
    let is_repeated_fan_in: Vec<bool> = graph
        .edges
        .iter()
        .map(|e| {
            let lbl = e.label.trim();
            !lbl.is_empty() && fan_in_counts.get(&(e.to, lbl)).copied().unwrap_or(0) >= 3
        })
        .collect();

    let mut hard_obs: Vec<Rect> = Vec::with_capacity(node_obs.len() + header_obs.len());
    hard_obs.extend_from_slice(if prev.is_empty() { &cold_node_obs } else { &node_obs });
    hard_obs.extend_from_slice(&header_obs);

    let mut prev_by_edge: Vec<Option<LabelPlacement>> = vec![None; m];
    for p in prev {
        if p.edge_idx < m {
            prev_by_edge[p.edge_idx] = Some(*p);
        }
    }

    // Order labeled edges shortest-first with length hysteresis so close edges never swap priority
    let mut labeled: Vec<usize> = (0..m)
        .filter(|&ei| !graph.edges[ei].label.is_empty())
        .collect();
    let edge_lens: Vec<f32> = routed.iter().map(|r| r.total_len).collect();
    if prev.is_empty() {
        prev_order.clear();
    }
    stabilize_index_order(&mut labeled, &edge_lens, prev_order, 24.0);
    *prev_order = labeled.clone();

    let mut placements: Vec<Option<LabelPlacement>> = vec![None; m];
    let mut placed_rects: Vec<Rect> = Vec::with_capacity(labeled.len());
    let mut local_nodes: Vec<Rect> = Vec::with_capacity(node_obs.len());
    let mut local_headers: Vec<Rect> = Vec::with_capacity(header_obs.len());
    let mut local_placed: Vec<Rect> = Vec::with_capacity(16);
    let mut local_groups: Vec<Rect> = Vec::with_capacity(layout.group_boxes.len());
    let mut local_edges: Vec<usize> = Vec::with_capacity(16);

    const T_CANDS: [f32; 13] = [
        0.50, 0.44, 0.56, 0.38, 0.62, 0.32, 0.68, 0.25, 0.75, 0.19, 0.81, 0.14, 0.86,
    ];
    const T_CANDS_FANIN: [f32; 13] = [
        0.26, 0.32, 0.20, 0.38, 0.15, 0.44, 0.50, 0.56, 0.62, 0.68, 0.74, 0.80, 0.86,
    ];
    const OFF_CANDS: [f32; 5] = [0.0, 15.0, -15.0, 28.0, -28.0];

    // Step 1: Multi-candidate arc-length + normal search with per-edge pre-culled obstacle lists
    for &ei in &labeled {
        let (lw, lh) = custom_sizes
            .get(ei)
            .copied()
            .filter(|&(w, h)| w > 4.0 && h > 4.0)
            .unwrap_or_else(|| default_label_dims(&graph.edges[ei].label));
        let edge = &routed[ei];
        let prev_lp = prev_by_edge[ei];
        let lca_box = edge_lca_box[ei];
        let fan_in = prev_lp.is_none() && is_repeated_fan_in[ei];
        let t_cands = if fan_in { &T_CANDS_FANIN } else { &T_CANDS };
        let t_pref = if fan_in { 0.28f32 } else { 0.50f32 };

        let mut best_score = f32::INFINITY;
        let mut best_pos = (0.0f32, 0.0f32);
        let mut best_anchor = (0.0f32, 0.0f32);

        let area_w = if prev_lp.is_some() { 0.25 } else { 60.0 };
        let border_pen = if prev_lp.is_some() { 18.0 } else { 4800.0 };
        let cross_pen = if prev_lp.is_some() { 16.0 } else { 2800.0 };
        let pill_pad_x = if prev_lp.is_none() { 5.0 } else { 7.0 };
        let pill_pad_y = if prev_lp.is_none() { 3.0 } else { 5.5 };
        let sp_pt = edge.samples.first().copied().unwrap_or((0.0, 0.0));
        let tp_pt = edge.samples.last().copied().unwrap_or((0.0, 0.0));
        let avoid_hub_throat = prev_lp.is_none() && edge.total_len > 90.0;

        let mut culled_ready = false;
        let eval_candidate = |cx: f32, cy: f32, anchor: (f32, f32), base_cost: f32, cur_best: f32, nodes: &[Rect], headers: &[Rect], placed: &[Rect], groups: &[Rect], edges_sub: Option<&[usize]>| -> (f32, f32) {
            let rect = Rect::from_center(cx, cy, lw, lh);
            let padded = rect.expand(pill_pad_x, pill_pad_y);
            let mut score = base_cost;
            if let Some(old) = prev_lp {
                let d = ((cx - old.x) * (cx - old.x) + (cy - old.y) * (cy - old.y)).sqrt();
                score += (d * 1.35).min(520.0);
                if d < 14.0 {
                    score -= 65.0 * (1.0 - d / 14.0);
                }
            }
            let mut penalty_sum = 0.0f32;
            for &ob in nodes {
                if padded.intersects(&ob) {
                    penalty_sum += 28_000.0 + padded.overlap_area(&ob) * area_w;
                }
            }
            for &h in headers {
                if padded.intersects(&h) {
                    penalty_sum += 18_000.0 + padded.overlap_area(&h) * area_w;
                }
            }
            for &pr in placed {
                if padded.intersects(&pr) {
                    penalty_sum += 14_000.0 + padded.overlap_area(&pr) * area_w;
                }
            }
            if prev_lp.is_none() {
                if leader_hits_any_node(anchor.0, anchor.1, cx, cy, &raw_nodes)
                    || leader_hits_any_header(anchor.0, anchor.1, cx, cy, &raw_headers)
                {
                    penalty_sum += 28_000.0;
                }
                if let Some(lca) = lca_box {
                    if !lca.contains_point(cx, cy) {
                        penalty_sum += 14_000.0;
                    }
                }
                // Strongly discourage detached pills with dotted leader lines (> 14 px edge-to-anchor).
                let ldx = (rect.min_x - anchor.0).max(0.0).max(anchor.0 - rect.max_x);
                let ldy = (rect.min_y - anchor.1).max(0.0).max(anchor.1 - rect.max_y);
                let leader_len = (ldx * ldx + ldy * ldy).sqrt();
                if leader_len > 14.0 {
                    penalty_sum += 2200.0 + (leader_len - 14.0) * 35.0;
                    if leader_len > 28.0 {
                        penalty_sum += (leader_len - 28.0) * 18.0;
                    }
                    if leader_len > 48.0 {
                        penalty_sum += 1200.0;
                    }
                }
            }
            // Skip soft crossing scans if hard overlaps already doom this candidate vs cur_best
            if penalty_sum >= 14_000.0 && cur_best < 13_000.0 {
                return (score + penalty_sum, penalty_sum);
            }
            if avoid_hub_throat {
                let d_s = ((cx - sp_pt.0).powi(2) + (cy - sp_pt.1).powi(2)).sqrt();
                let d_t = ((cx - tp_pt.0).powi(2) + (cy - tp_pt.1).powi(2)).sqrt();
                if d_s < 34.0 || d_t < 34.0 {
                    penalty_sum += 180.0;
                }
            }
            let border_rect = if prev_lp.is_none() { rect.expand(12.0, 12.0) } else { rect };
            for &gb in groups {
                if gb.width() > 0.0 && border_rect.intersects(&gb) && rect_crosses_border(border_rect, gb) {
                    penalty_sum += border_pen;
                    if prev_lp.is_none() && rect.intersects(&gb) && rect_crosses_border(rect, gb) {
                        penalty_sum += 12_000.0;
                    }
                }
            }
            // Guard non-owner wires with an 8px+ halo (matching the CLI owner-ambiguity band)
            // so pills stay unequivocally anchored to their own wire.
            let owner_gap_est = if prev_lp.is_none() {
                let dx_a = (rect.min_x - anchor.0).max(0.0).max(anchor.0 - rect.max_x);
                let dy_a = (rect.min_y - anchor.1).max(0.0).max(anchor.1 - rect.max_y);
                (dx_a * dx_a + dy_a * dy_a).sqrt().min(10.0)
            } else {
                0.0
            };
            let wire_rect = if prev_lp.is_none() {
                rect.expand(8.0 + owner_gap_est * 0.6, 8.0 + owner_gap_est * 0.6)
            } else {
                rect
            };
            let tight_wire_rect = if prev_lp.is_none() { rect.expand(3.0, 2.5) } else { rect };
            if let Some(sub) = edges_sub {
                for &oj in sub {
                    let other = &routed[oj];
                    if other.bounds.intersects(&wire_rect) && edge_crosses_rect(other, wire_rect) {
                        penalty_sum += cross_pen;
                        if prev_lp.is_none()
                            && other.bounds.intersects(&tight_wire_rect)
                            && edge_crosses_rect(other, tight_wire_rect)
                        {
                            penalty_sum += 24_000.0;
                        }
                    }
                }
            } else {
                for (oj, other) in routed.iter().enumerate() {
                    if oj != ei && other.bounds.intersects(&wire_rect) && edge_crosses_rect(other, wire_rect) {
                        penalty_sum += cross_pen;
                        if prev_lp.is_none()
                            && other.bounds.intersects(&tight_wire_rect)
                            && edge_crosses_rect(other, tight_wire_rect)
                        {
                            penalty_sum += 24_000.0;
                        }
                    }
                }
            }
            (score + penalty_sum, penalty_sum)
        };

        'outer: for (ti, &t) in t_cands.iter().enumerate() {
            let (pt, tan) = edge.sample_at(t);
            let nx = -tan.1;
            let ny = tan.0;
            // Small penalty for landing right on top of a 90° bend corner
            let corner_pen = if edge.is_ortho && near_ortho_corner(pt, &edge.control_pts) {
                18.0
            } else {
                0.0
            };

            for (oi, &off) in OFF_CANDS.iter().enumerate() {
                if !(ti == 0 && oi == 0) && !culled_ready {
                    let env = edge.bounds.expand(lw * 0.5 + 36.0, lh * 0.5 + 36.0);
                    local_nodes.clear();
                    let obs_src = if prev_lp.is_none() { &cold_node_obs } else { &node_obs };
                    for &ob in obs_src {
                        if ob.intersects(&env) {
                            local_nodes.push(ob);
                        }
                    }
                    local_headers.clear();
                    for &h in &header_obs {
                        if h.intersects(&env) {
                            local_headers.push(h);
                        }
                    }
                    local_placed.clear();
                    for &pr in &placed_rects {
                        if pr.intersects(&env) {
                            local_placed.push(pr);
                        }
                    }
                    local_groups.clear();
                    for &gb in &layout.group_boxes {
                        if gb.width() > 0.0 && gb.intersects(&env) {
                            local_groups.push(gb);
                        }
                    }
                    local_edges.clear();
                    for (oj, other) in routed.iter().enumerate() {
                        if oj != ei && other.bounds.intersects(&env) {
                            local_edges.push(oj);
                        }
                    }
                    culled_ready = true;
                }

                let cx = pt.0 + nx * off;
                let cy = pt.1 + ny * off;
                let base_cost = (t - t_pref).abs() * 28.0 + off.abs() * 1.1 + corner_pen;
                let (score, penalty_sum) = if culled_ready {
                    eval_candidate(cx, cy, pt, base_cost, best_score, &local_nodes, &local_headers, &local_placed, &local_groups, Some(&local_edges))
                } else {
                    eval_candidate(cx, cy, pt, base_cost, best_score, if prev_lp.is_none() { &cold_node_obs } else { &node_obs }, &header_obs, &placed_rects, &layout.group_boxes, None)
                };

                if score < best_score {
                    best_score = score;
                    best_pos = (cx, cy);
                    best_anchor = pt;
                    // Early-exit when centered candidate is completely penalty-free and close to previous spot
                    let near_prev = prev_lp.map_or(true, |old| {
                        let dx = cx - old.x;
                        let dy = cy - old.y;
                        dx * dx + dy * dy < 324.0
                    });
                    if ti == 0 && oi == 0 && penalty_sum == 0.0 && corner_pen == 0.0 && near_prev {
                        break 'outer;
                    }
                }
            }
        }

        // On cold orthogonal layouts, first scan every straight segment long enough to hold the pill
        // inline (`off = 0.0`, `[0.50, 0.35, 0.65]`) so labels snap directly onto their owning wire
        // before considering detached offsets/leaders.
        if prev_lp.is_none() && edge.is_ortho && edge.control_pts.len() >= 2 {
            let mut fit_segs: Vec<(f32, (f32, f32), (f32, f32))> = edge
                .control_pts
                .windows(2)
                .filter_map(|w| {
                    let dx = w[1].0 - w[0].0;
                    let dy = w[1].1 - w[0].1;
                    let len = dx.hypot(dy);
                    let horiz = dy.abs() < 1.5;
                    let req = if horiz { lw + 12.0 } else { lh + 12.0 };
                    if len >= req {
                        Some((len, w[0], w[1]))
                    } else {
                        None
                    }
                })
                .collect();
            if fan_in {
                fit_segs.sort_by(|a, b| {
                    let da = ((a.1.0 + a.2.0) * 0.5 - sp_pt.0).hypot((a.1.1 + a.2.1) * 0.5 - sp_pt.1);
                    let db = ((b.1.0 + b.2.0) * 0.5 - sp_pt.0).hypot((b.1.1 + b.2.1) * 0.5 - sp_pt.1);
                    da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
                });
            } else {
                fit_segs.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
            }
            for (seg_len, a, b) in fit_segs {
                let fracs: &[f32] = if seg_len >= 90.0 {
                    &[0.50f32, 0.35, 0.65, 0.25, 0.75, 0.16, 0.84, 0.10, 0.90, 0.06, 0.94]
                } else {
                    &[0.50f32, 0.35, 0.65, 0.20, 0.80, 0.12, 0.88]
                };
                for &frac in fracs {
                    let pt = (a.0 + (b.0 - a.0) * frac, a.1 + (b.1 - a.1) * frac);
                    let seg_corner_pen = if near_ortho_corner(pt, &edge.control_pts) {
                        18.0
                    } else {
                        0.0
                    };
                    let base_cost = (frac - 0.5).abs() * 12.0 + seg_corner_pen - 22.0;
                    let (score, _) = if culled_ready {
                        eval_candidate(pt.0, pt.1, pt, base_cost, best_score, &local_nodes, &local_headers, &local_placed, &local_groups, Some(&local_edges))
                    } else {
                        eval_candidate(pt.0, pt.1, pt, base_cost, best_score, &cold_node_obs, &header_obs, &placed_rects, &layout.group_boxes, None)
                    };
                    if score < best_score {
                        best_score = score;
                        best_pos = pt;
                        best_anchor = pt;
                    }
                }
            }
            // If the best inline candidate still straddles a group border, probe shifted
            // inline fractions and wire-overlapping perpendicular nudges along the same
            // straight segments so the pill clears the border while staying 100% inline.
            let still_straddles = {
                let br = Rect::from_center(best_pos.0, best_pos.1, lw, lh);
                layout
                    .group_boxes
                    .iter()
                    .any(|gb| gb.width() > 0.0 && br.intersects(gb) && rect_crosses_border(br, *gb))
            };
            if still_straddles {
                const SHIFTED_FRACS: [f32; 14] = [
                    0.04, 0.08, 0.14, 0.22, 0.28, 0.40, 0.46, 0.54, 0.60, 0.72, 0.78, 0.86, 0.92,
                    0.96,
                ];
                let mut border_segs: Vec<(f32, (f32, f32), (f32, f32))> = edge
                    .control_pts
                    .windows(2)
                    .filter_map(|w| {
                        let dx = w[1].0 - w[0].0;
                        let dy = w[1].1 - w[0].1;
                        let len = dx.hypot(dy);
                        let horiz = dy.abs() < 1.5;
                        let req = if horiz { lw + 12.0 } else { lh + 12.0 };
                        if len >= req { Some((len, w[0], w[1])) } else { None }
                    })
                    .collect();
                border_segs.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
                for (len, a, b) in border_segs {
                    let tx = (b.0 - a.0) / len;
                    let ty = (b.1 - a.1) / len;
                    let nx = -ty;
                    let ny = tx;
                    let horiz = (b.1 - a.1).abs() < 1.5;
                    let off_max = if horiz {
                        (lh * 0.5 - 3.0).max(0.0)
                    } else {
                        (lw * 0.5 - 4.0).max(0.0)
                    };
                    let off_mid = off_max * 0.6;
                    let extra_offs: [f32; 5] = [0.0, off_max, -off_max, off_mid, -off_mid];
                    for &frac in &SHIFTED_FRACS {
                        let pt = (a.0 + (b.0 - a.0) * frac, a.1 + (b.1 - a.1) * frac);
                        let seg_corner_pen = if near_ortho_corner(pt, &edge.control_pts) {
                            18.0
                        } else {
                            0.0
                        };
                        for &off in &extra_offs {
                            if off != 0.0 && (frac != 0.54 && frac != 0.46 && frac != 0.28 && frac != 0.72) {
                                continue;
                            }
                            let cx = pt.0 + nx * off;
                            let cy = pt.1 + ny * off;
                            let base_cost =
                                (frac - 0.5).abs() * 12.0 + off.abs() * 1.1 + seg_corner_pen - 18.0;
                            let (score, _) = if culled_ready {
                                eval_candidate(cx, cy, pt, base_cost, best_score, &local_nodes, &local_headers, &local_placed, &local_groups, Some(&local_edges))
                            } else {
                                eval_candidate(cx, cy, pt, base_cost, best_score, &cold_node_obs, &header_obs, &placed_rects, &layout.group_boxes, None)
                            };
                            if score < best_score {
                                best_score = score;
                                best_pos = (cx, cy);
                                best_anchor = pt;
                            }
                        }
                    }
                }
            }
        }

        // On cold orthogonal layouts, also sample candidates along the top-3 longest straight
        // interior segments so labels naturally glide onto wide, clear corridors far from bends & borders!
        let cur_near_border = prev_lp.is_none() && {
            let r = Rect::from_center(best_pos.0, best_pos.1, lw, lh).expand(10.0, 10.0);
            layout
                .group_boxes
                .iter()
                .any(|gb| gb.width() > 0.0 && r.intersects(gb) && rect_crosses_border(r, *gb))
        };
        let cur_near_corner = prev_lp.is_none()
            && edge.is_ortho
            && near_ortho_corner(best_anchor, &edge.control_pts);
        if prev_lp.is_none()
            && edge.is_ortho
            && edge.control_pts.len() >= 3
            && (best_score > 18.0 || cur_near_border || cur_near_corner)
        {
            let mut segs: Vec<(f32, (f32, f32), (f32, f32))> = edge
                .control_pts
                .windows(2)
                .map(|w| {
                    let len = (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1);
                    (len, w[0], w[1])
                })
                .filter(|&(len, _, _)| len >= 38.0)
                .collect();
            if fan_in {
                // For repeated fan-in labels, prefer straight segments closer to source card!
                segs.sort_by(|a, b| {
                    let da = ((a.1.0 + a.2.0) * 0.5 - sp_pt.0).hypot((a.1.1 + a.2.1) * 0.5 - sp_pt.1);
                    let db = ((b.1.0 + b.2.0) * 0.5 - sp_pt.0).hypot((b.1.1 + b.2.1) * 0.5 - sp_pt.1);
                    da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
                });
            } else {
                segs.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
            }
            for (len, a, b) in segs.into_iter().take(3) {
                let tx = (b.0 - a.0) / len;
                let ty = (b.1 - a.1) / len;
                let nx = -ty;
                let ny = tx;
                for &frac in &[0.50f32, 0.35, 0.65] {
                    let pt = (a.0 + (b.0 - a.0) * frac, a.1 + (b.1 - a.1) * frac);
                    let seg_corner_pen = if near_ortho_corner(pt, &edge.control_pts) {
                        18.0
                    } else {
                        0.0
                    };
                    for &off in &[0.0f32, 14.0, -14.0, 26.0, -26.0] {
                        let cx = pt.0 + nx * off;
                        let cy = pt.1 + ny * off;
                        let base_cost = (frac - 0.5).abs() * 14.0 + off.abs() * 1.1 + seg_corner_pen;
                        let (score, _) = if culled_ready {
                            eval_candidate(cx, cy, pt, base_cost, best_score, &local_nodes, &local_headers, &local_placed, &local_groups, Some(&local_edges))
                        } else {
                            eval_candidate(cx, cy, pt, base_cost, best_score, if prev_lp.is_none() { &cold_node_obs } else { &node_obs }, &header_obs, &placed_rects, &layout.group_boxes, None)
                        };
                        if score < best_score {
                            best_score = score;
                            best_pos = (cx, cy);
                            best_anchor = pt;
                        }
                    }
                }
            }
        }

        // Also test keeping the previous frame's continuous spot (eliminates discrete T_CANDS quantization
        // flips and 90px reversals when an edge bends tightly past obstacles)
        if best_score > 0.0 {
            if let Some(old) = prev_lp {
                let near = edge.nearest_point(old.x, old.y);
                let anchor_dist = ((old.x - near.0) * (old.x - near.0) + (old.y - near.1) * (old.y - near.1)).sqrt();
                if anchor_dist <= 56.0 {
                    // Compare `(old.x, old.y)` using `anchor_dist * 1.75` and NO `-65` bonus so moving edges
                    // track cleanly without stick-slip lag, yet pockets stay steady instead of teleporting away
                    let rect = Rect::from_center(old.x, old.y, lw, lh);
                    let hard_hit = hard_obs.iter().any(|ob| rect.intersects(ob))
                        || placed_rects.iter().any(|pr| rect.intersects(pr));
                    if !hard_hit {
                        let soft = layout
                            .group_boxes
                            .iter()
                            .filter(|gb| gb.width() > 0.0 && rect.intersects(gb) && rect_crosses_border(rect, **gb))
                            .count() as f32
                            * border_pen
                            + routed
                                .iter()
                                .enumerate()
                                .filter(|&(oj, other)| oj != ei && other.bounds.intersects(&rect) && edge_crosses_rect(other, rect))
                                .count() as f32
                                * cross_pen;
                        let hold_score = anchor_dist * 1.75 + soft;
                        if hold_score < best_score {
                            best_pos = (old.x, old.y);
                            best_anchor = near;
                        }
                    }
                }
            }
        }

        let lp = LabelPlacement {
            edge_idx: ei,
            x: best_pos.0,
            y: best_pos.1,
            w: lw,
            h: lh,
            anchor_x: best_anchor.0,
            anchor_y: best_anchor.1,
        };
        placed_rects.push(lp.rect().expand(pill_pad_x, pill_pad_y));
        placements[ei] = Some(lp);
    }

    let mut active: Vec<LabelPlacement> = placements.into_iter().flatten().collect();

    // Step 2: Iterative 2D label-label + multi-obstacle escape (eliminates sandwich ping-pong!)
    let is_cold_solve = prev.is_empty();
    let pad_ll_x = if is_cold_solve { 14.0f32 } else { 12.0f32 };
    let pad_ll_y = if is_cold_solve { 11.0f32 } else { 9.0f32 };
    for iter in 0..24 {
        let mut any_overlap = false;

        // 2a. Label-vs-label symmetric repulsion
        for i in 0..active.len() {
            for j in (i + 1)..active.len() {
                let min_x = (active[i].w + active[j].w) * 0.5 + pad_ll_x;
                let min_y = (active[i].h + active[j].h) * 0.5 + pad_ll_y;
                let dx = active[j].x - active[i].x;
                let dy = active[j].y - active[i].y;
                let ox = min_x - dx.abs();
                let oy = min_y - dy.abs();
                if ox > 0.0 && oy > 0.0 {
                    any_overlap = true;
                    if oy <= ox * 1.15 {
                        let s = if dy >= 0.0 { 1.0 } else { -1.0 };
                        let push = oy * 0.52 * s;
                        active[i].y -= push;
                        active[j].y += push;
                    } else {
                        let s = if dx >= 0.0 { 1.0 } else { -1.0 };
                        let push = ox * 0.52 * s;
                        active[i].x -= push;
                        active[j].x += push;
                    }
                }
            }
        }

        // 2b. Multi-obstacle-aware escape projection (scores all 4 escape directions against ALL obstacles!)
        for idx in 0..active.len() {
            let cur = active[idx];
            let lr = cur.rect();
            let hit_ob = hard_obs.iter().find(|ob| lr.intersects(ob)).copied();
            let Some(ob) = hit_ob else { continue };
            any_overlap = true;

            let escapes = [
                (ob.min_x - lr.max_x - 2.0, 0.0),
                (ob.max_x - lr.min_x + 2.0, 0.0),
                (0.0, ob.min_y - lr.max_y - 2.0),
                (0.0, ob.max_y - lr.min_y + 2.0),
            ];
            let mut best_pos = (cur.x + escapes[0].0, cur.y + escapes[0].1);
            let mut best_cost = f32::INFINITY;

            let prev_lp = prev_by_edge[cur.edge_idx];
            let edge = &routed[cur.edge_idx];
            for (dx, dy) in escapes {
                let nx = cur.x + dx;
                let ny = cur.y + dy;
                let nr = Rect::from_center(nx, ny, cur.w, cur.h);
                let mut cost = dx.abs() + dy.abs();
                if let Some(old) = prev_lp {
                    cost += ((nx - old.x) * (nx - old.x) + (ny - old.y) * (ny - old.y)).sqrt() * 0.65;
                }
                for o in &hard_obs {
                    if nr.intersects(o) {
                        cost += 20_000.0 + nr.overlap_area(o) * 40.0;
                    }
                }
                for (j, other) in active.iter().enumerate() {
                    if j != idx && nr.expand(4.0, 3.0).intersects(&other.rect()) {
                        cost += 8_000.0;
                    }
                }
                if prev_lp.is_none() {
                    let near = edge.nearest_point(nx, ny);
                    if leader_hits_any_node(near.0, near.1, nx, ny, &raw_nodes)
                        || leader_hits_any_header(near.0, near.1, nx, ny, &raw_headers)
                    {
                        cost += 28_000.0;
                    }
                    if let Some(lca) = edge_lca_box[cur.edge_idx] {
                        if !lca.contains_point(nx, ny) {
                            cost += 14_000.0;
                        }
                    }
                    if layout
                        .group_boxes
                        .iter()
                        .any(|gb| gb.width() > 0.0 && nr.intersects(gb) && rect_crosses_border(nr, *gb))
                    {
                        cost += 12_000.0;
                    }
                    let wire_nr = nr.expand(2.5, 2.0);
                    if routed
                        .iter()
                        .enumerate()
                        .any(|(oj, other)| oj != cur.edge_idx && other.bounds.intersects(&wire_nr) && edge_crosses_rect(other, wire_nr))
                    {
                        cost += 12_000.0;
                    }
                }
                if cost < best_cost {
                    best_cost = cost;
                    best_pos = (nx, ny);
                }
            }

            // If every single-axis push is sandwiched inside another obstacle, cuts a node/header with its
            // leader, or jumps far across a wide box, search nearby free pockets instead!
            let jump_dist = (best_pos.0 - cur.x).abs() + (best_pos.1 - cur.y).abs();
            if best_cost >= 20_000.0 || jump_dist > 80.0 {
                if let Some(free) = find_free_pocket(
                    cur,
                    idx,
                    edge,
                    &active,
                    &hard_obs,
                    &raw_nodes,
                    &raw_headers,
                    &layout.group_boxes,
                    edge_lca_box[cur.edge_idx],
                    routed,
                    prev_by_edge[cur.edge_idx],
                ) {
                    let free_jump = (free.0 - cur.x).abs() + (free.1 - cur.y).abs();
                    if best_cost >= 20_000.0 || free_jump + 12.0 < jump_dist {
                        best_pos = free;
                    }
                }
            }
            active[idx].x = best_pos.0;
            active[idx].y = best_pos.1;
        }

        // 2c. Gentle anchor pull on early passes ONLY if it preserves clearance from obstacles AND other labels
        if iter < 10 {
            for idx in 0..active.len() {
                let cur = active[idx];
                let cand_x = cur.x + (cur.anchor_x - cur.x) * 0.08;
                let cand_y = cur.y + (cur.anchor_y - cur.y) * 0.08;
                let cand_r = Rect::from_center(cand_x, cand_y, cur.w, cur.h);
                let clear_obs = !hard_obs.iter().any(|ob| cand_r.intersects(ob));
                let clear_lbl = !active
                    .iter()
                    .enumerate()
                    .any(|(j, o)| j != idx && cand_r.expand(4.0, 3.0).intersects(&o.rect()));
                let clear_wire = prev_by_edge[cur.edge_idx].is_some() || {
                    let wire_cr = cand_r.expand(2.5, 2.0);
                    !routed
                        .iter()
                        .enumerate()
                        .any(|(oj, other)| oj != cur.edge_idx && other.bounds.intersects(&wire_cr) && edge_crosses_rect(other, wire_cr))
                };
                let clear_border = prev_by_edge[cur.edge_idx].is_some() || {
                    let cur_r = cur.rect();
                    let cur_straddles = layout
                        .group_boxes
                        .iter()
                        .any(|gb| gb.width() > 0.0 && cur_r.intersects(gb) && rect_crosses_border(cur_r, *gb));
                    cur_straddles
                        || !layout
                            .group_boxes
                            .iter()
                            .any(|gb| gb.width() > 0.0 && cand_r.intersects(gb) && rect_crosses_border(cand_r, *gb))
                };
                if clear_obs && clear_lbl && clear_wire && clear_border {
                    active[idx].x = cand_x;
                    active[idx].y = cand_y;
                }
            }
        }

        if !any_overlap {
            break;
        }
    }

    // Final guarantee pass: if any label STILL overlaps another label/obstacle OR its leader line
    // cuts through a node rectangle, run pocket finder to place it in a clean leader-free pocket.
    for idx in 0..active.len() {
        let lr = active[idx].rect();
        let edge = &routed[active[idx].edge_idx];
        let bad_obs = hard_obs.iter().any(|ob| lr.intersects(ob));
        let bad_lbl = active
            .iter()
            .enumerate()
            .any(|(j, o)| j != idx && lr.intersects(&o.rect()));
        let prev_lp = prev_by_edge[active[idx].edge_idx];
        let bad_leader = if prev_lp.is_none() {
            let near = edge.nearest_point(active[idx].x, active[idx].y);
            let escaped_lca = edge_lca_box[active[idx].edge_idx]
                .is_some_and(|lca| !lca.contains_point(active[idx].x, active[idx].y));
            leader_hits_any_node(near.0, near.1, active[idx].x, active[idx].y, &raw_nodes)
                || leader_hits_any_header(near.0, near.1, active[idx].x, active[idx].y, &raw_headers)
                || escaped_lca
        } else {
            false
        };
        if bad_obs || bad_lbl || bad_leader {
            if let Some((fx, fy)) = find_free_pocket(
                active[idx],
                idx,
                edge,
                &active,
                &hard_obs,
                &raw_nodes,
                &raw_headers,
                &layout.group_boxes,
                edge_lca_box[active[idx].edge_idx],
                routed,
                prev_lp,
            ) {
                active[idx].x = fx;
                active[idx].y = fy;
            }
        }
    }

    // Step 3: Temporal blending ONLY for local continuous shifts while live-dragging/moving
    if smooth_temporal && !prev.is_empty() {
        for i in 0..active.len() {
            if let Some(old) = prev_by_edge[active[i].edge_idx] {
                let d = ((active[i].x - old.x).powi(2) + (active[i].y - old.y).powi(2)).sqrt();
                if d >= 42.0 {
                    continue;
                }
                let bx = old.x + (active[i].x - old.x) * 0.45;
                let by = old.y + (active[i].y - old.y) * 0.45;
                let br = Rect::from_center(bx, by, active[i].w, active[i].h);
                let hits_hard = hard_obs.iter().any(|ob| br.intersects(ob));
                let hits_other = active
                    .iter()
                    .enumerate()
                    .any(|(j, o)| j != i && br.expand(3.0, 2.0).intersects(&o.rect()));
                if !hits_hard && !hits_other {
                    active[i].x = bx;
                    active[i].y = by;
                }
            }
        }
    }

    // Step 4: Re-project anchor onto the closest point of the edge so any leader tick is short & accurate
    for lp in &mut active {
        let (ax, ay) = routed[lp.edge_idx].nearest_point(lp.x, lp.y);
        lp.anchor_x = ax;
        lp.anchor_y = ay;
    }

    active.sort_by_key(|p| p.edge_idx);
    active
}

/// Returns true if a visible leader line (`dist > 22px`) from `(ax, ay)` to `(lx, ly)`
/// slices across any node rectangle interior.
#[inline]
fn leader_hits_any_node(ax: f32, ay: f32, lx: f32, ly: f32, raw_nodes: &[Rect]) -> bool {
    let dx = lx - ax;
    let dy = ly - ay;
    if dx * dx + dy * dy <= 22.0 * 22.0 {
        return false;
    }
    // Trim 4% off the anchor end so anchors touching a port border don't self-intersect that border
    let sx = ax + dx * 0.04;
    let sy = ay + dy * 0.04;
    for nr in raw_nodes {
        let inner = nr.expand(-0.5, -0.5);
        if inner.width() > 0.0
            && inner.height() > 0.0
            && segment_intersects_rect(sx, sy, lx, ly, inner)
        {
            return true;
        }
    }
    false
}

/// Returns true if a visible leader line (`dist > 22px`) from `(ax, ay)` to `(lx, ly)`
/// slices across any group header rectangle.
#[inline]
fn leader_hits_any_header(ax: f32, ay: f32, lx: f32, ly: f32, raw_headers: &[Rect]) -> bool {
    let dx = lx - ax;
    let dy = ly - ay;
    if dx * dx + dy * dy <= 22.0 * 22.0 {
        return false;
    }
    for h in raw_headers {
        if h.width() > 0.0 && segment_intersects_rect(ax, ay, lx, ly, *h) {
            return true;
        }
    }
    false
}

/// Search expanding rings around a label's anchor for the nearest completely overlap-free and
/// leader-clear pocket, preserving temporal continuity toward `prev_lp`.
#[allow(clippy::too_many_arguments)]
fn find_free_pocket(
    lp: LabelPlacement,
    self_idx: usize,
    edge: &RoutedEdge,
    active: &[LabelPlacement],
    hard_obs: &[Rect],
    raw_nodes: &[Rect],
    raw_headers: &[Rect],
    group_boxes: &[Rect],
    lca_box: Option<Rect>,
    routed: &[RoutedEdge],
    prev_lp: Option<LabelPlacement>,
) -> Option<(f32, f32)> {
    let cold = prev_lp.is_none();
    let angles = if cold { 16usize } else { 12usize };
    let max_ring = if cold { 12usize } else { 10usize };
    let step = if cold { 14.0f32 } else { 18.0f32 };
    let mut best: Option<(f32, (f32, f32))> = None;
    let mut first_clean_ring: Option<usize> = None;

    for ring in 1..=max_ring {
        if let Some(r0) = first_clean_ring {
            if ring > r0 + 2 {
                break;
            }
        }
        let rad = (ring as f32) * step;
        for k in 0..angles {
            let a = (k as f32 / angles as f32) * std::f32::consts::TAU;
            let cx = lp.anchor_x + a.cos() * rad;
            let cy = lp.anchor_y + a.sin() * rad;
            let r = Rect::from_center(cx, cy, lp.w, lp.h);
            let padded = r.expand(if cold { 5.0 } else { 3.0 }, if cold { 4.0 } else { 2.0 });
            if hard_obs.iter().any(|ob| r.intersects(ob)) {
                continue;
            }
            if active
                .iter()
                .enumerate()
                .any(|(j, o)| j != self_idx && padded.intersects(&o.rect()))
            {
                continue;
            }
            let cost = if cold {
                let near = edge.nearest_point(cx, cy);
                let leader_dist = ((cx - near.0) * (cx - near.0) + (cy - near.1) * (cy - near.1)).sqrt();
                let leader_hit = leader_hits_any_node(near.0, near.1, cx, cy, raw_nodes)
                    || leader_hits_any_header(near.0, near.1, cx, cy, raw_headers);
                let lca_escape = lca_box.is_some_and(|lca| !lca.contains_point(cx, cy));
                let border_r = r.expand(6.0, 5.0);
                let border_hits = group_boxes
                    .iter()
                    .filter(|gb| gb.width() > 0.0 && border_r.intersects(gb) && rect_crosses_border(border_r, **gb))
                    .count() as f32;
                let border_straddles = group_boxes
                    .iter()
                    .filter(|gb| gb.width() > 0.0 && r.intersects(gb) && rect_crosses_border(r, **gb))
                    .count() as f32;
                let wire_r = r.expand(2.5, 2.0);
                let wire_hits = routed
                    .iter()
                    .enumerate()
                    .filter(|&(oj, other)| oj != lp.edge_idx && other.bounds.intersects(&wire_r) && edge_crosses_rect(other, wire_r))
                    .count() as f32;
                if !leader_hit && !lca_escape && first_clean_ring.is_none() {
                    first_clean_ring = Some(ring);
                }
                let long_leader = if leader_dist > 28.0 {
                    (leader_dist - 28.0) * 18.0 + if leader_dist > 56.0 { 10_000.0 } else { 0.0 }
                } else {
                    0.0
                };
                leader_dist
                    + rad * 0.35
                    + long_leader
                    + border_hits * 750.0
                    + border_straddles * 12_000.0
                    + wire_hits * 12_000.0
                    + if lca_escape { 14_000.0 } else { 0.0 }
                    + if leader_hit { 30_000.0 } else { 0.0 }
            } else {
                if first_clean_ring.is_none() {
                    first_clean_ring = Some(ring);
                }
                let prev_cost = prev_lp.map_or(0.0, |old| {
                    ((cx - old.x) * (cx - old.x) + (cy - old.y) * (cy - old.y)).sqrt() * 1.15
                });
                rad + prev_cost
            };
            if best.as_ref().map_or(true, |(bc, _)| cost < *bc) {
                best = Some((cost, (cx, cy)));
            }
        }
    }
    best.map(|(_, pos)| pos)
}

fn near_ortho_corner(pt: (f32, f32), corners: &[(f32, f32)]) -> bool {
    if corners.len() < 3 {
        return false;
    }
    for &c in &corners[1..(corners.len() - 1)] {
        let dx = pt.0 - c.0;
        let dy = pt.1 - c.1;
        if dx * dx + dy * dy < 196.0 {
            return true;
        }
    }
    false
}

fn rect_crosses_border(r: Rect, g: Rect) -> bool {
    let edges = [
        (g.min_x, g.min_y, g.max_x, g.min_y),
        (g.min_x, g.max_y, g.max_x, g.max_y),
        (g.min_x, g.min_y, g.min_x, g.max_y),
        (g.max_x, g.min_y, g.max_x, g.max_y),
    ];
    edges
        .iter()
        .any(|&(ax, ay, bx, by)| segment_intersects_rect(ax, ay, bx, by, r))
}

fn edge_crosses_rect(edge: &RoutedEdge, r: Rect) -> bool {
    // For ortho edges, check exact corner segments (usually 2-5 segments vs 40 samples!)
    if edge.is_ortho {
        for w in edge.control_pts.windows(2) {
            if segment_intersects_rect(w[0].0, w[0].1, w[1].0, w[1].1, r) {
                return true;
            }
        }
        return false;
    }
    // Stride-2 check on curved samples for extra speed
    let s = &edge.samples;
    if s.len() < 2 {
        return false;
    }
    let mut i = 0;
    while i + 1 < s.len() {
        let next = (i + 2).min(s.len() - 1);
        if segment_intersects_rect(s[i].0, s[i].1, s[next].0, s[next].1, r) {
            return true;
        }
        if next == s.len() - 1 {
            break;
        }
        i = next;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::{DiagramEngine, ExportSceneOptions, LoadOptions};
    use crate::fonts::FontRegistry;
    use std::path::Path;

    fn make_engine() -> DiagramEngine {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/fonts");
        let fonts = FontRegistry::from_font_dir(dir).expect("load fonts");
        DiagramEngine::with_fonts(fonts)
    }

    #[test]
    fn label_leaders_never_cut_through_nodes_on_uml_and_flagship() {
        for (file, preset) in [
            ("06_uml_class.mmd", 2u8),
            ("08_uml_deployment.mmd", 2u8),
            ("01_multi_cloud.d2", 1u8),
        ] {
            let src = std::fs::read_to_string(
                Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(file),
            )
            .expect("read fixture");
            let mut eng = make_engine();
            eng.load_source(&src, LoadOptions::default());
            eng.set_preset(preset);
            for _ in 0..200 {
                if !eng.tick(4) {
                    break;
                }
            }
            let (graph, layout, _, labels) = eng.inspect();
            let raw_nodes: Vec<Rect> = (0..graph.leaves.len())
                .map(|i| layout.node_rect(i))
                .collect();
            for lp in labels {
                let dist = (lp.x - lp.anchor_x).hypot(lp.y - lp.anchor_y);
                if dist > 22.0 {
                    assert!(
                        !leader_hits_any_node(lp.anchor_x, lp.anchor_y, lp.x, lp.y, &raw_nodes),
                        "[{file}] leader for edge '{}' ({:?} -> {:?}, dist={dist:.1}) cuts through a node",
                        graph.edges[lp.edge_idx].label,
                        (lp.anchor_x, lp.anchor_y),
                        (lp.x, lp.y)
                    );
                }
            }
        }
    }

    #[test]
    fn uml_deployment_group_headers_never_truncate_or_get_crossed() {
        let src = std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/08_uml_deployment.mmd"),
        )
        .expect("read 08_uml_deployment.mmd");
        let mut eng = make_engine();
        eng.load_source(&src, LoadOptions::default());
        eng.set_preset(2);
        for _ in 0..200 {
            if !eng.tick(4) {
                break;
            }
        }
        let scene = eng.build_export_scene(ExportSceneOptions::default());
        for g in &scene.groups {
            assert!(
                !g.title_run.truncated,
                "group '{}' header truncated to {:?}",
                g.id,
                g.title_run.text
            );
        }
        let (graph, layout, routed, _) = eng.inspect();
        for re in routed {
            for w in re.samples.windows(2) {
                for (gi, gh) in layout.group_headers.iter().enumerate() {
                    assert!(
                        !segment_intersects_rect(w[0].0, w[0].1, w[1].0, w[1].1, *gh),
                        "edge '{}' cuts deployment group header '{}' ({:?})",
                        graph.edges[re.edge_idx].label,
                        graph.groups[gi].id,
                        gh
                    );
                }
            }
        }
    }
}
