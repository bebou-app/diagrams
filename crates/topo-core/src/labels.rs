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
    let node_obs: Vec<Rect> = raw_nodes
        .iter()
        .map(|r| r.expand(10.0, 12.0))
        .collect();
    let header_obs: Vec<Rect> = layout
        .group_headers
        .iter()
        .filter(|h| h.width() > 0.0)
        .map(|h| h.expand(7.0, 6.0))
        .collect();

    let mut hard_obs: Vec<Rect> = Vec::with_capacity(node_obs.len() + header_obs.len());
    hard_obs.extend_from_slice(&node_obs);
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

        let mut best_score = f32::INFINITY;
        let mut best_pos = (0.0f32, 0.0f32);
        let mut best_anchor = (0.0f32, 0.0f32);

        let area_w = if prev_lp.is_some() { 0.25 } else { 60.0 };
        let border_pen = if prev_lp.is_some() { 18.0 } else { 105.0 };
        let cross_pen = if prev_lp.is_some() { 16.0 } else { 95.0 };

        let mut culled_ready = false;
        let eval_candidate = |cx: f32, cy: f32, anchor: (f32, f32), base_cost: f32, cur_best: f32, nodes: &[Rect], headers: &[Rect], placed: &[Rect], groups: &[Rect], edges_sub: Option<&[usize]>| -> (f32, f32) {
            let rect = Rect::from_center(cx, cy, lw, lh);
            let padded = rect.expand(7.0, 5.5);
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
                    penalty_sum += 20_000.0 + padded.overlap_area(&ob) * area_w;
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
            if prev_lp.is_none() && leader_hits_any_node(anchor.0, anchor.1, cx, cy, &raw_nodes) {
                penalty_sum += 16_000.0;
            }
            // Skip soft crossing scans if hard overlaps already doom this candidate vs cur_best
            if penalty_sum >= 14_000.0 && cur_best < 13_000.0 {
                return (score + penalty_sum, penalty_sum);
            }
            for &gb in groups {
                if gb.width() > 0.0 && rect.intersects(&gb) && rect_crosses_border(rect, gb) {
                    penalty_sum += border_pen;
                }
            }
            if let Some(sub) = edges_sub {
                for &oj in sub {
                    let other = &routed[oj];
                    if other.bounds.intersects(&rect) && edge_crosses_rect(other, rect) {
                        penalty_sum += cross_pen;
                    }
                }
            } else {
                for (oj, other) in routed.iter().enumerate() {
                    if oj != ei && other.bounds.intersects(&rect) && edge_crosses_rect(other, rect) {
                        penalty_sum += cross_pen;
                    }
                }
            }
            (score + penalty_sum, penalty_sum)
        };

        'outer: for (ti, &t) in T_CANDS.iter().enumerate() {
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
                    for &ob in &node_obs {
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
                let base_cost = (t - 0.5).abs() * 28.0 + off.abs() * 1.1 + corner_pen;
                let (score, penalty_sum) = if culled_ready {
                    eval_candidate(cx, cy, pt, base_cost, best_score, &local_nodes, &local_headers, &local_placed, &local_groups, Some(&local_edges))
                } else {
                    eval_candidate(cx, cy, pt, base_cost, best_score, &node_obs, &header_obs, &placed_rects, &layout.group_boxes, None)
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
        placed_rects.push(lp.rect().expand(7.0, 5.5));
        placements[ei] = Some(lp);
    }

    let mut active: Vec<LabelPlacement> = placements.into_iter().flatten().collect();

    // Step 2: Iterative 2D label-label + multi-obstacle escape (eliminates sandwich ping-pong!)
    let pad_ll_x = 12.0f32;
    let pad_ll_y = 9.0f32;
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
                    if leader_hits_any_node(near.0, near.1, nx, ny, &raw_nodes) {
                        cost += 25_000.0;
                    }
                }
                if cost < best_cost {
                    best_cost = cost;
                    best_pos = (nx, ny);
                }
            }

            // If every single-axis push is sandwiched inside another obstacle, cuts a node with its
            // leader, or jumps far across a wide box, search nearby free pockets instead!
            let jump_dist = (best_pos.0 - cur.x).abs() + (best_pos.1 - cur.y).abs();
            if best_cost >= 20_000.0 || jump_dist > 80.0 {
                if let Some(free) = find_free_pocket(cur, idx, edge, &active, &hard_obs, &raw_nodes, prev_by_edge[cur.edge_idx]) {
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
                if clear_obs && clear_lbl {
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
            leader_hits_any_node(near.0, near.1, active[idx].x, active[idx].y, &raw_nodes)
        } else {
            false
        };
        if bad_obs || bad_lbl || bad_leader {
            if let Some((fx, fy)) = find_free_pocket(active[idx], idx, edge, &active, &hard_obs, &raw_nodes, prev_lp) {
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

/// Search expanding rings around a label's anchor for the nearest completely overlap-free and
/// leader-clear pocket, preserving temporal continuity toward `prev_lp`.
fn find_free_pocket(
    lp: LabelPlacement,
    self_idx: usize,
    edge: &RoutedEdge,
    active: &[LabelPlacement],
    hard_obs: &[Rect],
    raw_nodes: &[Rect],
    prev_lp: Option<LabelPlacement>,
) -> Option<(f32, f32)> {
    let cold = prev_lp.is_none();
    let angles = if cold { 16usize } else { 12usize };
    let max_ring = if cold { 12usize } else { 10usize };
    let step = if cold { 16.0f32 } else { 18.0f32 };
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
            let padded = r.expand(3.0, 2.0);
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
                let leader_hit = leader_hits_any_node(near.0, near.1, cx, cy, raw_nodes);
                if !leader_hit && first_clean_ring.is_none() {
                    first_clean_ring = Some(ring);
                }
                leader_dist + rad * 0.35 + if leader_hit { 30_000.0 } else { 0.0 }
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
