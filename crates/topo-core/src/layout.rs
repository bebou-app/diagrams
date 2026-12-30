//! Compound force-directed layout solver with:
//! - Unified softened electrical repulsion (exact pairwise <= 48, Barnes-Hut > 48)
//! - Zero-allocation hot loop with 1D sweep-and-prune AABB collision
//! - Edge-node corridor repulsion (opens clean edge lanes before routing runs)
//! - Tarjan SCC + longest-path DAG topological flow gravity (handles cycles & arbitrary depths)
//! - True geometric-mean group cohesion (zero upward phantom drift from asymmetric header padding)
//! - Strictly bottom-up recursive sibling group PBD with live bbox translation & final leaf separation
//! - 120 Hz fixed-timestep integration (`FIXED_DT = 1/120`) safe on 60 Hz & 120 Hz displays

use std::cmp::Ordering;
use std::collections::{HashMap, VecDeque};
use crate::ir::{FlowAxis, GraphIR, LayoutConfig, LeafNode, NodeCardStyle, NodeShape, Rect, hash01, is_anchor_class, mix_signed};
use crate::quadtree::{QuadTree, SOFTENING_SQ};

pub const FIXED_DT: f32 = 1.0 / 120.0;

#[derive(Debug, Clone, Copy)]
enum SiblingRef {
    Leaf(usize),
    Group(usize),
}

#[derive(Debug, Clone)]
pub struct LayoutState {
    pub x: Vec<f32>,
    pub y: Vec<f32>,
    pub vx: Vec<f32>,
    pub vy: Vec<f32>,
    pub w: Vec<f32>,
    pub h: Vec<f32>,
    pub pinned: Vec<bool>,
    pub flow_depth: Vec<u16>,
    pub is_entry: Vec<bool>,
    pub read_rank: Vec<f32>,
    max_rank: f32,
    compact_2d: bool,
    compact_anchors: Vec<(f32, f32)>,
    pub group_boxes: Vec<Rect>,
    pub group_headers: Vec<Rect>,
    /// True geometric mean (cx, cy) of each group's leaves (without asymmetric title padding)
    group_means: Vec<(f32, f32)>,
    pub alpha: f32,
    pub last_rms: f32,
    // Reusable scratch buffers (zero heap allocations in steady-state stepping)
    fx: Vec<f32>,
    fy: Vec<f32>,
    prev_x: Vec<f32>,
    prev_y: Vec<f32>,
    masses: Vec<f32>,
    sweep_order: Vec<usize>,
    sibs_scratch: Vec<SiblingRef>,
    quadtree: QuadTree,
}

impl LayoutState {
    pub fn empty() -> Self {
        Self {
            x: Vec::new(),
            y: Vec::new(),
            vx: Vec::new(),
            vy: Vec::new(),
            w: Vec::new(),
            h: Vec::new(),
            pinned: Vec::new(),
            flow_depth: Vec::new(),
            is_entry: Vec::new(),
            read_rank: Vec::new(),
            max_rank: 1.0,
            compact_2d: false,
            compact_anchors: Vec::new(),
            group_boxes: Vec::new(),
            group_headers: Vec::new(),
            group_means: Vec::new(),
            alpha: 0.0,
            last_rms: 0.0,
            fx: Vec::new(),
            fy: Vec::new(),
            prev_x: Vec::new(),
            prev_y: Vec::new(),
            masses: Vec::new(),
            sweep_order: Vec::new(),
            sibs_scratch: Vec::new(),
            quadtree: QuadTree::new(),
        }
    }

    pub fn from_graph(
        graph: &GraphIR,
        cfg: &LayoutConfig,
        prev_positions: Option<&HashMap<String, (f32, f32, bool, f32, f32)>>,
    ) -> Self {
        let n = graph.leaves.len();
        let g = graph.groups.len();
        let flow_depth = compute_flow_depths_scc(graph);
        let (is_entry, read_rank, max_rank) = compute_entry_and_ranks(graph, &flow_depth);
        let (cluster_idx_for_leaf, cluster_rank_for_leaf, num_clusters) =
            ordered_cluster_indices(graph, &read_rank, &is_entry);
        let compact_2d = n > 28 || max_rank > 16.0;
        let compact_seeds = if compact_2d {
            compute_compact_2d_seeds(graph, &read_rank, &cluster_idx_for_leaf, num_clusters, cfg.zone_gap)
        } else {
            Vec::new()
        };

        let mut x = vec![0.0f32; n];
        let mut y = vec![0.0f32; n];
        let mut w = vec![0.0f32; n];
        let mut h = vec![0.0f32; n];
        let mut pinned = vec![false; n];

        for (i, leaf) in graph.leaves.iter().enumerate() {
            let (nw, nh) = default_leaf_dims(leaf, cfg.card_style);
            w[i] = nw;
            h[i] = nh;

            let prev = prev_positions.and_then(|m| m.get(&leaf.id));
            if let Some(&(_, _, _, pw, ph)) = prev {
                if pw > 20.0 && ph > 20.0 {
                    w[i] = pw;
                    h[i] = ph;
                }
            }

            if let Some((px, py)) = leaf.pinned_pos {
                x[i] = px;
                y[i] = py;
                pinned[i] = true;
                continue;
            }

            if let Some(&(px, py, _ppin, _, _)) = prev {
                x[i] = px;
                y[i] = py;
                pinned[i] = false;
                continue;
            }

            let (sx, sy) = if compact_2d {
                compact_seeds[i].0
            } else {
                seed_position(
                    leaf,
                    read_rank[i],
                    cluster_rank_for_leaf[i],
                    max_rank,
                    is_entry[i],
                    cluster_idx_for_leaf[i],
                    num_clusters,
                    cfg.flow_axis,
                )
            };
            x[i] = sx;
            y[i] = sy;
        }

        let compact_anchors: Vec<(f32, f32)> = if compact_2d {
            compact_seeds.into_iter().map(|(_, anchor)| anchor).collect()
        } else {
            Vec::new()
        };

        let mut st = Self {
            x,
            y,
            vx: vec![0.0; n],
            vy: vec![0.0; n],
            w,
            h,
            pinned,
            flow_depth,
            is_entry,
            read_rank,
            max_rank,
            compact_2d,
            compact_anchors,
            group_boxes: vec![Rect::new(0.0, 0.0, 0.0, 0.0); g],
            group_headers: vec![Rect::new(0.0, 0.0, 0.0, 0.0); g],
            group_means: vec![(0.0, 0.0); g],
            alpha: 1.0,
            last_rms: 0.0,
            fx: vec![0.0; n],
            fy: vec![0.0; n],
            prev_x: vec![0.0; n],
            prev_y: vec![0.0; n],
            masses: vec![1.0; n],
            sweep_order: (0..n).collect(),
            sibs_scratch: Vec::with_capacity(32),
            quadtree: QuadTree::new(),
        };
        st.recompute_group_boxes(graph);
        st
    }

    /// Re-seed unpinned nodes for a new preset while preserving user pins and measured node sizes.
    pub fn reseed_unpinned(&mut self, graph: &GraphIR, cfg: &LayoutConfig) {
        let n = graph.leaves.len();
        if n == 0 {
            return;
        }
        let (cluster_idx_for_leaf, cluster_rank_for_leaf, num_clusters) =
            ordered_cluster_indices(graph, &self.read_rank, &self.is_entry);
        let compact_seeds = if self.compact_2d {
            compute_compact_2d_seeds(graph, &self.read_rank, &cluster_idx_for_leaf, num_clusters, cfg.zone_gap)
        } else {
            Vec::new()
        };
        if self.compact_2d {
            self.compact_anchors = compact_seeds.iter().map(|&(_, anchor)| anchor).collect();
        }
        for (i, leaf) in graph.leaves.iter().enumerate() {
            if self.pinned[i] {
                continue;
            }
            let (sx, sy) = if self.compact_2d {
                compact_seeds[i].0
            } else {
                seed_position(
                    leaf,
                    self.read_rank[i],
                    cluster_rank_for_leaf[i],
                    self.max_rank,
                    self.is_entry[i],
                    cluster_idx_for_leaf[i],
                    num_clusters,
                    cfg.flow_axis,
                )
            };
            self.x[i] = sx;
            self.y[i] = sy;
            self.vx[i] = 0.0;
            self.vy[i] = 0.0;
        }
        self.recompute_group_boxes(graph);
        self.alpha = 1.0;
    }

    pub fn update_card_style(&mut self, graph: &GraphIR, style: NodeCardStyle) {
        for (i, leaf) in graph.leaves.iter().enumerate() {
            let (nw, nh) = default_leaf_dims(leaf, style);
            self.w[i] = nw;
            self.h[i] = nh;
        }
        self.recompute_group_boxes(graph);
        self.reheat(0.55);
    }

    pub fn set_node_sizes(&mut self, graph: &GraphIR, widths: &[f32], heights: &[f32]) {
        let n = self.w.len().min(widths.len()).min(heights.len());
        for i in 0..n {
            if widths[i].is_finite() && heights[i].is_finite() && widths[i] > 20.0 && heights[i] > 20.0 {
                self.w[i] = widths[i];
                self.h[i] = heights[i];
            }
        }
        self.recompute_group_boxes(graph);
    }

    pub fn reheat(&mut self, level: f32) {
        if level.is_finite() {
            self.alpha = self.alpha.max(level).min(1.0);
        }
    }

    pub fn scramble(&mut self, graph: &GraphIR, cfg: &LayoutConfig, seed: u32) {
        let mut s = seed.wrapping_add(12345);
        let mut next_f = || -> f32 {
            s = s.wrapping_mul(1664525).wrapping_add(1013904223);
            ((s >> 8) as f32) / 16777216.0 - 0.5
        };
        let (cluster_idx_for_leaf, cluster_rank_for_leaf, num_clusters) =
            ordered_cluster_indices(graph, &self.read_rank, &self.is_entry);
        if self.compact_2d {
            let compact_seeds = compute_compact_2d_seeds(
                graph,
                &self.read_rank,
                &cluster_idx_for_leaf,
                num_clusters,
                cfg.zone_gap,
            );
            self.compact_anchors = compact_seeds.iter().map(|&(_, anchor)| anchor).collect();
            for i in 0..self.x.len() {
                if !self.pinned[i] {
                    let (sx, sy) = compact_seeds[i].0;
                    self.x[i] = sx + next_f() * 70.0;
                    self.y[i] = sy + next_f() * 55.0;
                    self.vx[i] = 0.0;
                    self.vy[i] = 0.0;
                }
            }
            self.recompute_group_boxes(graph);
            self.alpha = 1.0;
            return;
        }

        let mut cluster_offsets: Vec<f32> = (0..num_clusters)
            .map(|c| {
                let sign = if c % 2 == 1 { -1.0 } else { 1.0 };
                let flip = if (seed & 1) == 1 { -1.0 } else { 1.0 };
                let band = if c == 0 {
                    -55.0 * flip
                } else {
                    sign * flip * (95.0 + ((c.saturating_sub(1) / 2) as f32) * 55.0)
                };
                band + next_f() * 90.0
            })
            .collect();
        if num_clusters >= 4 && cfg.flow_axis == FlowAxis::LeftToRight {
            // Keep final downstream cluster near y=0 centerline so it lands right of upstream clusters
            if let Some(last) = cluster_offsets.last_mut() {
                *last = next_f() * 65.0;
            }
        }

        let half = self.max_rank.max(1.0) * 0.5;
        for i in 0..self.x.len() {
            if !self.pinned[i] {
                let ci = cluster_idx_for_leaf[i];
                let blended = self.read_rank[i] * 0.65 + cluster_rank_for_leaf[i] * 0.35;
                let entry_lead = if self.is_entry[i] { 55.0 } else { 0.0 };
                let c_off = cluster_offsets[ci];
                match cfg.flow_axis {
                    FlowAxis::TopToBottom => {
                        self.x[i] = c_off * 1.4 + next_f() * 110.0;
                        self.y[i] = (blended - half) * 140.0 + next_f() * 65.0 - entry_lead * 0.6;
                    }
                    FlowAxis::LeftToRight | FlowAxis::None => {
                        self.x[i] = (blended - half) * 245.0 + next_f() * 70.0 - entry_lead;
                        self.y[i] = c_off + next_f() * 95.0;
                    }
                }
                self.vx[i] = 0.0;
                self.vy[i] = 0.0;
            }
        }
        self.recompute_group_boxes(graph);
        self.alpha = 1.0;
    }

    #[inline]
    pub fn node_rect(&self, i: usize) -> Rect {
        Rect::from_center(self.x[i], self.y[i], self.w[i], self.h[i])
    }

    fn recompute_single_group(&mut self, graph: &GraphIR, gi: usize) {
        let grp = &graph.groups[gi];
        let pad_x = 28.0f32;
        let pad_top = 44.0f32;
        let pad_bottom = 26.0f32;

        let mut min_x = f32::INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut max_y = f32::NEG_INFINITY;

        for &li in &grp.child_leaves {
            let r = self.node_rect(li);
            min_x = min_x.min(r.min_x);
            min_y = min_y.min(r.min_y);
            max_x = max_x.max(r.max_x);
            max_y = max_y.max(r.max_y);
        }
        for &cg in &grp.child_groups {
            let r = self.group_boxes[cg];
            if r.width() > 0.0 {
                min_x = min_x.min(r.min_x);
                min_y = min_y.min(r.min_y);
                max_x = max_x.max(r.max_x);
                max_y = max_y.max(r.max_y);
            }
        }

        if !min_x.is_finite() {
            self.group_boxes[gi] = Rect::new(0.0, 0.0, 0.0, 0.0);
            self.group_headers[gi] = Rect::new(0.0, 0.0, 0.0, 0.0);
            self.group_means[gi] = (0.0, 0.0);
            return;
        }

        // True symmetric center of descendants (prevents upward drift from asymmetric pad_top/pad_bottom!)
        let mut sum_x = 0.0f32;
        let mut sum_y = 0.0f32;
        for &li in &grp.all_leaves {
            sum_x += self.x[li];
            sum_y += self.y[li];
        }
        let cnt = grp.all_leaves.len().max(1) as f32;
        self.group_means[gi] = (sum_x / cnt, sum_y / cnt);

        min_x -= pad_x;
        max_x += pad_x;
        min_y -= pad_top;
        max_y += pad_bottom;

        // Size group width & header hit-box against the FULL rendered uppercase title
        // (including `«STEREOTYPE» ` prefix) so UML headers never truncate or get crossed by edges!
        let title_w = if !grp.stereotype.is_empty() {
            let title_chars = grp.stereotype.chars().count() + 3 + grp.label.chars().count();
            (title_chars as f32) * 8.1 + 42.0
        } else {
            (grp.label.chars().count() as f32) * 7.6 + 38.0
        };
        if max_x - min_x < title_w {
            let extra = (title_w - (max_x - min_x)) * 0.5;
            min_x -= extra;
            max_x += extra;
        }

        self.group_boxes[gi] = Rect::new(min_x, min_y, max_x, max_y);
        self.group_headers[gi] = if grp.shape == NodeShape::Deployment {
            // Deployment nodes render their title inside the top band at `min_y + 19.0`
            Rect::new(
                min_x + 10.0,
                min_y + 6.0,
                (min_x + 12.0 + title_w).min(max_x - 4.0),
                min_y + 30.0,
            )
        } else {
            Rect::new(
                min_x + 8.0,
                min_y - 10.0,
                (min_x + 12.0 + title_w).min(max_x - 4.0),
                min_y + 26.0,
            )
        };
    }

    /// Recompute nested group bounding boxes bottom-up (groups are deepest-first).
    pub fn recompute_group_boxes(&mut self, graph: &GraphIR) {
        for gi in 0..graph.groups.len() {
            self.recompute_single_group(graph, gi);
        }
    }

    /// Execute one fixed-timestep physics step (`dt = FIXED_DT = 1/120`).
    /// Returns true if the layout moved meaningfully.
    pub fn step(&mut self, graph: &GraphIR, cfg: &LayoutConfig, dragging: bool) -> bool {
        let n = self.x.len();
        if n == 0 {
            self.alpha = 0.0;
            self.last_rms = 0.0;
            return false;
        }
        if self.alpha < 0.002 && !dragging {
            self.alpha = 0.0;
            self.last_rms = 0.0;
            return false;
        }

        self.prev_x.copy_from_slice(&self.x);
        self.prev_y.copy_from_slice(&self.y);
        self.fx.fill(0.0);
        self.fy.fill(0.0);

        // 1. Unified softened electrical repulsion (`dx * rep / (r^2 + SOFT)^1.5`)
        //    Exact physical calibration matching pairwise (N <= 48) and Barnes-Hut (N > 48).
        let rep = cfg.repulsion * 38.0;
        if n <= 48 {
            for i in 0..n {
                let pi = graph.leaves[i].parent;
                for j in (i + 1)..n {
                    let mut dx = self.x[j] - self.x[i];
                    let mut dy = self.y[j] - self.y[i];
                    let mut r2 = dx * dx + dy * dy;
                    if r2 < 4.0 {
                        dx = mix_signed(i as u32, j as u32, 1) * 16.0;
                        dy = mix_signed(i as u32, j as u32, 2) * 16.0;
                        r2 = dx * dx + dy * dy;
                    }
                    let dist2 = r2 + SOFTENING_SQ;
                    let dist = dist2.sqrt();
                    let cross_mul = if pi != graph.leaves[j].parent { 1.38 } else { 0.88 };
                    let f = (rep * cross_mul) / (dist2 * dist);
                    let fx = dx * f;
                    let fy = dy * f;
                    self.fx[i] -= fx;
                    self.fy[i] -= fy;
                    self.fx[j] += fx;
                    self.fy[j] += fy;
                }
            }
        } else {
            self.masses.fill(1.0);
            self.quadtree.build(&self.x, &self.y, &self.masses);
            for i in 0..n {
                let mut rfx = 0.0;
                let mut rfy = 0.0;
                self.quadtree.accumulate_repulsion(
                    i as i32,
                    self.x[i],
                    self.y[i],
                    rep * 1.12,
                    0.72,
                    &mut rfx,
                    &mut rfy,
                );
                self.fx[i] += rfx;
                self.fy[i] += rfy;
            }
        }

        // 2. Adaptive edge springs + soft flow gravity (attenuated across groups to avoid stretching boxes!)
        for e in &graph.edges {
            let u = e.from;
            let v = e.to;
            let dx = self.x[v] - self.x[u];
            let dy = self.y[v] - self.y[u];
            let dist = (dx * dx + dy * dy).sqrt().max(1.0);
            let same_group = graph.leaves[u].parent.is_some()
                && graph.leaves[u].parent == graph.leaves[v].parent;

            let label_bonus = if e.label.is_empty() {
                0.0
            } else {
                (e.label.chars().count() as f32 * 3.4).min(76.0)
            };
            let ideal = cfg.spring_len * if same_group { 0.84 } else { 1.36 } + label_bonus;
            let stiffness = if e.is_residual {
                0.026
            } else if same_group {
                0.165
            } else {
                0.092
            };
            let force = (dist - ideal) * stiffness;
            let ux = dx / dist;
            let uy = dy / dist;
            self.fx[u] += ux * force;
            self.fy[u] += uy * force;
            self.fx[v] -= ux * force;
            self.fy[v] -= uy * force;

            // Directional flow gravity (attenuated on large/deep 2D-wrapped graphs so long chains
            // stay in compact 2D serpentines instead of unrolling into 10,000px horizontal ribbons!)
            if !e.is_residual && !e.is_back_edge && !self.compact_2d {
                let diff = self.flow_depth[v] as i32 - self.flow_depth[u] as i32;
                let rank_diff = self.read_rank[v] - self.read_rank[u];
                if cfg.flow_bias > 0.0 && cfg.flow_axis != FlowAxis::None && (diff > 0 || rank_diff > 0.25) {
                    let span_steps = if diff > 0 { diff.min(2) as f32 } else { 0.85 };
                    let group_scale = if same_group { 1.0 } else { 0.85 };
                    match cfg.flow_axis {
                        FlowAxis::LeftToRight => {
                            let base_gap = if same_group { 210.0 } else { 300.0 };
                            let target = (base_gap + label_bonus * 0.45) * span_steps;
                            let push = (target - dx) * cfg.flow_bias * 0.24 * group_scale;
                            self.fx[u] -= push;
                            self.fx[v] += push;
                            if !same_group && self.is_entry[u] && graph.leaves[u].parent.is_none() {
                                let align = (self.y[v] - self.y[u]) * cfg.flow_bias * 0.14;
                                self.fy[u] += align;
                                self.fy[v] -= align * 0.15;
                            }
                        }
                        FlowAxis::TopToBottom => {
                            let base_gap = if same_group { 114.0 } else { 155.0 };
                            let target = base_gap * span_steps;
                            let push = (target - dy) * cfg.flow_bias * 0.26 * group_scale;
                            self.fy[u] -= push;
                            self.fy[v] += push;
                            if same_group {
                                let align = (self.x[v] - self.x[u]) * cfg.flow_bias * 0.18;
                                self.fx[u] += align;
                                self.fx[v] -= align;
                            } else if self.is_entry[u] && graph.leaves[u].parent.is_none() {
                                let align = (self.x[v] - self.x[u]) * cfg.flow_bias * 0.16;
                                self.fx[u] += align;
                                self.fx[v] -= align * 0.15;
                            }
                        }
                        FlowAxis::None => {}
                    }
                } else if cfg.flow_axis == FlowAxis::None && rank_diff > 0.25 {
                    // Subtle natural left-to-right reading orientation even in Free/Organic mode
                    let target = (165.0 + label_bonus * 0.35) * rank_diff.clamp(0.6, 1.5);
                    if dx < target {
                        let push = (target - dx) * 0.12 * 0.22;
                        self.fx[u] -= push;
                        self.fx[v] += push;
                    }
                }
            }
        }

        // 3. Edge-node corridor repulsion (with sweep-bbox pruning so N=200 stays fast)
        if cfg.edge_repulsion > 0.01 {
            let er_strength = 44.0 * cfg.edge_repulsion;
            // Maintain sorted x order once for fast candidate pruning on large graphs
            self.sweep_order.sort_by(|&a, &b| {
                self.x[a].partial_cmp(&self.x[b]).unwrap_or(Ordering::Equal)
            });

            for (ei, e) in graph.edges.iter().enumerate() {
                if e.is_residual {
                    continue;
                }
                let u = e.from;
                let v = e.to;
                let ax = self.x[u];
                let ay = self.y[u];
                let bx = self.x[v];
                let by = self.y[v];
                let abx = bx - ax;
                let aby = by - ay;
                let len2 = abx * abx + aby * aby;
                if len2 < 100.0 {
                    continue;
                }
                let seg_min_x = ax.min(bx) - 140.0;
                let seg_max_x = ax.max(bx) + 140.0;
                let seg_min_y = ay.min(by) - 96.0;
                let seg_max_y = ay.max(by) + 96.0;

                // Binary search start index in x-sorted sweep_order
                let start_idx = self
                    .sweep_order
                    .partition_point(|&idx| self.x[idx] < seg_min_x);
                for &k in &self.sweep_order[start_idx..] {
                    if self.x[k] > seg_max_x {
                        break;
                    }
                    if k == u || k == v {
                        continue;
                    }
                    let py = self.y[k];
                    if py < seg_min_y || py > seg_max_y {
                        continue;
                    }
                    let px = self.x[k];
                    let t = (((px - ax) * abx + (py - ay) * aby) / len2).clamp(0.12, 0.88);
                    let cx = ax + abx * t;
                    let cy = ay + aby * t;
                    let dx = px - cx;
                    let dy = py - cy;
                    let dist = (dx * dx + dy * dy).sqrt();
                    let clearance = (self.w[k] * 0.42).max(self.h[k] * 0.72) + 28.0;
                    if dist < clearance {
                        let (nx, ny) = if dist > 0.5 {
                            (dx / dist, dy / dist)
                        } else {
                            let inv = 1.0 / len2.sqrt();
                            let sign = if mix_signed(ei as u32, k as u32, 7) >= 0.0 { 1.0 } else { -1.0 };
                            (-aby * inv * sign, abx * inv * sign)
                        };
                        let push = (1.0 - dist / clearance) * er_strength;
                        self.fx[k] += nx * push;
                        self.fy[k] += ny * push;
                        self.fx[u] -= nx * push * 0.22;
                        self.fy[u] -= ny * push * 0.22;
                        self.fx[v] -= nx * push * 0.22;
                        self.fy[v] -= ny * push * 0.22;
                    }
                }
            }
        }

        // 4. Symmetric geometric-mean group cohesion (no upward phantom drift!) + parent nesting cohesion
        for gi in 0..graph.groups.len() {
            let mut sx = 0.0f32;
            let mut sy = 0.0f32;
            let leaves = &graph.groups[gi].all_leaves;
            for &li in leaves {
                sx += self.x[li];
                sy += self.y[li];
            }
            let cnt = leaves.len().max(1) as f32;
            self.group_means[gi] = (sx / cnt, sy / cnt);
        }
        for i in 0..n {
            if let Some(pg) = graph.leaves[i].parent {
                let (mx, my) = self.group_means[pg];
                self.fx[i] += (mx - self.x[i]) * cfg.group_cohesion * 0.42;
                self.fy[i] += (my - self.y[i]) * cfg.group_cohesion * 0.42;
                // Gentle ancestor cohesion so nested sub-clusters (e.g. aws.eks) stay near parent (aws)
                if let Some(grand) = graph.groups[pg].parent {
                    let (gx, gy) = self.group_means[grand];
                    self.fx[i] += (gx - self.x[i]) * cfg.group_cohesion * 0.14;
                    self.fy[i] += (gy - self.y[i]) * cfg.group_cohesion * 0.14;
                }
            }
            if self.compact_2d {
                // Keep large/deep clustered graphs in a balanced 2D aspect ratio via gentle
                // cluster-grid anchoring + isotropic centering (never pancakes into 1 row!)
                let (ax, ay) = self.compact_anchors[i];
                self.fx[i] += (ax - self.x[i]) * 0.022 - self.x[i] * 0.008;
                self.fy[i] += (ay - self.y[i]) * 0.022 - self.y[i] * 0.008;
                continue;
            }
            let norm = (self.read_rank[i] / self.max_rank.max(1.0)) - 0.5;
            let entry_mul = if self.is_entry[i] { 1.6 } else { 1.0 };
            let entry_bias = if self.is_entry[i] { 1.0 } else { 0.0 };
            match cfg.flow_axis {
                FlowAxis::LeftToRight if cfg.flow_bias > 0.0 => {
                    let target_x = norm * (self.max_rank * 185.0).clamp(360.0, 1140.0) - entry_bias * 60.0;
                    self.fx[i] += (target_x - self.x[i]) * cfg.flow_bias * 0.068 * entry_mul;
                    self.fy[i] += -self.y[i] * 0.018;
                }
                FlowAxis::TopToBottom if cfg.flow_bias > 0.0 => {
                    let target_y = norm * (self.max_rank * 125.0).clamp(280.0, 820.0) - entry_bias * 40.0;
                    self.fx[i] += -self.x[i] * 0.018;
                    self.fy[i] += (target_y - self.y[i]) * cfg.flow_bias * 0.072 * entry_mul;
                }
                FlowAxis::None => {
                    let target_x = norm * (self.max_rank * 195.0).clamp(300.0, 820.0) - entry_bias * 55.0;
                    self.fx[i] += (target_x - self.x[i]) * 0.022 * entry_mul;
                    self.fy[i] += -self.y[i] * 0.028;
                }
                _ => {
                    self.fx[i] += -self.x[i] * 0.016;
                    self.fy[i] += -self.y[i] * 0.016;
                }
            }
        }

        // 5. Symplectic integration scaled for 120 Hz fixed step (matching 60 Hz settling speed smoothly!)
        let damping = 0.872; // 0.872^2 ≈ 0.76 per 1/60s
        let step_scale = 0.5 * (self.alpha * 1.45).min(1.0);
        for i in 0..n {
            if self.pinned[i] {
                self.vx[i] = 0.0;
                self.vy[i] = 0.0;
                continue;
            }
            self.vx[i] = (self.vx[i] + self.fx[i] * 0.14 * step_scale) * damping;
            self.vy[i] = (self.vy[i] + self.fy[i] * 0.14 * step_scale) * damping;
            let spd = (self.vx[i] * self.vx[i] + self.vy[i] * self.vy[i]).sqrt();
            if spd > 14.0 {
                let s = 14.0 / spd;
                self.vx[i] *= s;
                self.vy[i] *= s;
            }
            self.x[i] += self.vx[i];
            self.y[i] += self.vy[i];
        }

        // 6. Sweep-and-prune PBD leaf-vs-leaf AABB separation
        self.resolve_leaf_overlaps(2);

        // 7. Strictly BOTTOM-UP recursive sibling group separation (inner groups first, then root!)
        //    Translates group boxes live during shifts so subsequent pairs never read stale bounds.
        for _ in 0..2 {
            for gi in 0..graph.groups.len() {
                if !graph.groups[gi].child_groups.is_empty() {
                    let inner_gap = (cfg.zone_gap * 0.68).max(30.0);
                    self.resolve_sibling_groups(
                        graph,
                        &graph.groups[gi].child_leaves,
                        &graph.groups[gi].child_groups,
                        inner_gap,
                    );
                }
                self.recompute_single_group(graph, gi);
            }
            self.resolve_sibling_groups(graph, &graph.root_leaves, &graph.root_groups, cfg.zone_gap);
        }

        // Final leaf overlap guard + clean root-group breathing room so root leaves never kiss group borders
        self.resolve_leaf_overlaps(2);
        self.recompute_group_boxes(graph);
        self.resolve_sibling_groups(graph, &graph.root_leaves, &graph.root_groups, cfg.zone_gap * 0.65);
        self.resolve_leaf_overlaps(1);
        self.recompute_group_boxes(graph);

        // Compute true net frame RMS displacement (including PBD pushes) + damp velocity on pushed axes
        let mut disp_sq_sum = 0.0f32;
        let mut max_disp = 0.0f32;
        let mut free_count = 0usize;
        for i in 0..n {
            if self.pinned[i] {
                continue;
            }
            let ddx = self.x[i] - self.prev_x[i];
            let ddy = self.y[i] - self.prev_y[i];
            // Damp velocity gently toward true post-PBD displacement to avoid micro-oscillation
            self.vx[i] = self.vx[i] * 0.6 + ddx * 0.4;
            self.vy[i] = self.vy[i] * 0.6 + ddy * 0.4;
            let d2 = ddx * ddx + ddy * ddy;
            disp_sq_sum += d2;
            max_disp = max_disp.max(d2.sqrt());
            free_count += 1;
        }
        self.last_rms = if free_count > 0 {
            (disp_sq_sum / free_count as f32).sqrt()
        } else {
            0.0
        };

        if dragging {
            // Decay gently toward floor while holding stationary so we stop burning CPU when still
            self.alpha = (self.alpha * 0.985).max(0.015);
            max_disp > 0.04
        } else {
            self.alpha *= 0.983; // 0.983^2 ≈ 0.966 per 1/60s
            max_disp > 0.02 || self.alpha > 0.01
        }
    }

    pub fn resolve_leaf_overlaps(&mut self, passes: usize) {
        let n = self.x.len();
        if n < 2 {
            return;
        }
        let pad_x = 42.0f32;
        let pad_y = 34.0f32;
        let max_half_w = self.w.iter().copied().fold(0.0f32, f32::max) * 0.5;

        for _ in 0..passes {
            self.sweep_order.sort_by(|&a, &b| {
                self.x[a].partial_cmp(&self.x[b]).unwrap_or(Ordering::Equal)
            });
            for a_pos in 0..n {
                let i = self.sweep_order[a_pos];
                let reach = self.w[i] * 0.5 + max_half_w + pad_x;
                for b_pos in (a_pos + 1)..n {
                    let j = self.sweep_order[b_pos];
                    let dx = self.x[j] - self.x[i];
                    if dx > reach {
                        break;
                    }
                    let min_x = (self.w[i] + self.w[j]) * 0.5 + pad_x;
                    let min_y = (self.h[i] + self.h[j]) * 0.5 + pad_y;
                    let dy = self.y[j] - self.y[i];
                    let ox = min_x - dx.abs();
                    let oy = min_y - dy.abs();
                    if ox > 0.0 && oy > 0.0 {
                        let k = 0.5;
                        if ox < oy {
                            let s = if dx >= 0.0 { 1.0 } else { -1.0 };
                            let shift = ox * k * s;
                            match (self.pinned[i], self.pinned[j]) {
                                (false, false) => {
                                    self.x[i] -= shift;
                                    self.x[j] += shift;
                                }
                                (true, false) => self.x[j] += shift * 2.0,
                                (false, true) => self.x[i] -= shift * 2.0,
                                (true, true) => {}
                            }
                        } else {
                            let s = if dy >= 0.0 { 1.0 } else { -1.0 };
                            let shift = oy * k * s;
                            match (self.pinned[i], self.pinned[j]) {
                                (false, false) => {
                                    self.y[i] -= shift;
                                    self.y[j] += shift;
                                }
                                (true, false) => self.y[j] += shift * 2.0,
                                (false, true) => self.y[i] -= shift * 2.0,
                                (true, true) => {}
                            }
                        }
                    }
                }
            }
        }
    }

    fn resolve_sibling_groups(
        &mut self,
        graph: &GraphIR,
        child_leaves: &[usize],
        child_groups: &[usize],
        gap: f32,
    ) {
        self.sibs_scratch.clear();
        for &l in child_leaves {
            self.sibs_scratch.push(SiblingRef::Leaf(l));
        }
        for &g in child_groups {
            self.sibs_scratch.push(SiblingRef::Group(g));
        }
        let len = self.sibs_scratch.len();
        if len < 2 {
            return;
        }

        for i in 0..len {
            let si = self.sibs_scratch[i];
            for j in (i + 1)..len {
                let sj = self.sibs_scratch[j];
                if matches!((si, sj), (SiblingRef::Leaf(_), SiblingRef::Leaf(_))) {
                    continue;
                }
                let ba = match si {
                    SiblingRef::Leaf(l) => self.node_rect(l),
                    SiblingRef::Group(g) => self.group_boxes[g],
                };
                let bb = match sj {
                    SiblingRef::Leaf(l) => self.node_rect(l),
                    SiblingRef::Group(g) => self.group_boxes[g],
                };
                if ba.width() <= 0.0 || bb.width() <= 0.0 {
                    continue;
                }
                let min_x = (ba.width() + bb.width()) * 0.5 + gap;
                let min_y = (ba.height() + bb.height()) * 0.5 + gap;
                let dx = bb.cx() - ba.cx();
                let dy = bb.cy() - ba.cy();
                let ox = min_x - dx.abs();
                let oy = min_y - dy.abs();
                if ox > 0.0 && oy > 0.0 {
                    let (sx, sy) = if ox < oy {
                        (ox * 0.48 * if dx >= 0.0 { 1.0 } else { -1.0 }, 0.0)
                    } else {
                        (0.0, oy * 0.48 * if dy >= 0.0 { 1.0 } else { -1.0 })
                    };

                    let pin_a = self.is_sibling_pinned(graph, si);
                    let pin_b = self.is_sibling_pinned(graph, sj);
                    match (pin_a, pin_b) {
                        (false, false) => {
                            self.shift_sibling(graph, si, -sx, -sy);
                            self.shift_sibling(graph, sj, sx, sy);
                        }
                        (true, false) => self.shift_sibling(graph, sj, sx * 2.0, sy * 2.0),
                        (false, true) => self.shift_sibling(graph, si, -sx * 2.0, -sy * 2.0),
                        (true, true) => {}
                    }
                }
            }
        }
    }

    fn is_sibling_pinned(&self, graph: &GraphIR, s: SiblingRef) -> bool {
        match s {
            SiblingRef::Leaf(l) => self.pinned[l],
            SiblingRef::Group(g) => graph.groups[g].all_leaves.iter().any(|&l| self.pinned[l]),
        }
    }

    /// Translate leaves AND cached group boxes immediately so subsequent pairs read fresh bounds!
    fn shift_sibling(&mut self, graph: &GraphIR, s: SiblingRef, dx: f32, dy: f32) {
        match s {
            SiblingRef::Leaf(l) => {
                self.x[l] += dx;
                self.y[l] += dy;
            }
            SiblingRef::Group(g) => {
                for &l in &graph.groups[g].all_leaves {
                    self.x[l] += dx;
                    self.y[l] += dy;
                }
                for &dg in &graph.groups[g].all_groups {
                    self.group_boxes[dg] = self.group_boxes[dg].translate(dx, dy);
                    self.group_headers[dg] = self.group_headers[dg].translate(dx, dy);
                }
            }
        }
    }

    /// Count straight-line crossings between non-residual active edges sharing no endpoints.
    pub fn straight_crossing_count(&self, graph: &GraphIR) -> usize {
        let active: Vec<(usize, usize)> = graph
            .edges
            .iter()
            .filter(|e| e.from != e.to && !e.is_residual && !e.is_back_edge)
            .map(|e| (e.from, e.to))
            .collect();
        eval_crossing_cost(graph, &self.x, &self.y, &active).0
    }

    /// Minimize avoidable edge crossings via greedy swaps of unpinned sibling leaves & sibling groups
    /// of comparable flow rank, breaking ties by total weighted wire length.
    pub fn untangle_crossings(&mut self, graph: &GraphIR, cfg: &LayoutConfig) {
        let n = self.x.len();
        if n < 2 || graph.edges.len() > 100 {
            return;
        }
        let active: Vec<(usize, usize)> = graph
            .edges
            .iter()
            .filter(|e| e.from != e.to && !e.is_residual && !e.is_back_edge)
            .map(|e| (e.from, e.to))
            .collect();
        if active.len() < 2 {
            return;
        }

        let (mut cur_c, mut cur_w) = eval_crossing_cost(graph, &self.x, &self.y, &active);
        let mut group_lists: Vec<Vec<usize>> = Vec::with_capacity(1 + graph.groups.len());
        if graph.root_groups.len() >= 2 {
            group_lists.push(graph.root_groups.clone());
        }
        for grp in &graph.groups {
            if grp.child_groups.len() >= 2 {
                group_lists.push(grp.child_groups.clone());
            }
        }

        let mut any_swapped = false;
        for _ in 0..4 {
            let mut improved = false;

            // 1. Sibling leaf swaps (same parent & similar reading rank)
            for i in 0..n {
                if self.pinned[i] {
                    continue;
                }
                for j in (i + 1)..n {
                    if self.pinned[j]
                        || graph.leaves[i].parent != graph.leaves[j].parent
                        || (self.read_rank[i] - self.read_rank[j]).abs() > 1.8
                    {
                        continue;
                    }
                    self.x.swap(i, j);
                    self.y.swap(i, j);
                    let (nc, nw) = eval_crossing_cost(graph, &self.x, &self.y, &active);
                    if nc < cur_c || (nc == cur_c && nw < cur_w - 8.0) {
                        cur_c = nc;
                        cur_w = nw;
                        self.vx[i] = 0.0;
                        self.vy[i] = 0.0;
                        self.vx[j] = 0.0;
                        self.vy[j] = 0.0;
                        improved = true;
                        any_swapped = true;
                    } else {
                        self.x.swap(i, j);
                        self.y.swap(i, j);
                    }
                }
            }

            // 1b. Flow-preserving cross-axis swap for same-parent siblings of different ranks
            //     (swaps only Y in L->R or only X in T->B so topological order stays intact while
            //     eliminating crossings like `api -> pg` vs `mq -> worker` inside a shared group!)
            if !self.compact_2d && cur_c > 0 && cfg.flow_axis != FlowAxis::None {
                for i in 0..n {
                    if self.pinned[i] {
                        continue;
                    }
                    for j in (i + 1)..n {
                        if self.pinned[j]
                            || graph.leaves[i].parent != graph.leaves[j].parent
                            || (self.read_rank[i] - self.read_rank[j]).abs() <= 1.8
                        {
                            continue;
                        }
                        if cfg.flow_axis == FlowAxis::LeftToRight {
                            self.y.swap(i, j);
                        } else {
                            self.x.swap(i, j);
                        }
                        let (nc, nw) = eval_crossing_cost(graph, &self.x, &self.y, &active);
                        if nc < cur_c {
                            cur_c = nc;
                            cur_w = nw;
                            self.vx[i] = 0.0;
                            self.vy[i] = 0.0;
                            self.vx[j] = 0.0;
                            self.vy[j] = 0.0;
                            improved = true;
                            any_swapped = true;
                        } else if cfg.flow_axis == FlowAxis::LeftToRight {
                            self.y.swap(i, j);
                        } else {
                            self.x.swap(i, j);
                        }
                    }
                }
            }

            // 2. Sibling group center swaps (only if neither contains pinned leaves & ranks are close)
            for siblings in &group_lists {
                for ai in 0..siblings.len() {
                    let ga = siblings[ai];
                    let la = &graph.groups[ga].all_leaves;
                    if la.is_empty() || la.iter().any(|&l| self.pinned[l]) {
                        continue;
                    }
                    let mean_ra: f32 = la.iter().map(|&l| self.read_rank[l]).sum::<f32>() / la.len() as f32;
                    for bi in (ai + 1)..siblings.len() {
                        let gb = siblings[bi];
                        let lb = &graph.groups[gb].all_leaves;
                        if lb.is_empty() || lb.iter().any(|&l| self.pinned[l]) {
                            continue;
                        }
                        let mean_rb: f32 =
                            lb.iter().map(|&l| self.read_rank[l]).sum::<f32>() / lb.len() as f32;
                        let max_group_rank_diff =
                            if cfg.flow_axis != FlowAxis::None && cfg.flow_bias > 0.0 {
                                1.2
                            } else {
                                2.4
                            };
                        if (mean_ra - mean_rb).abs() > max_group_rank_diff {
                            continue;
                        }
                        let cxa = la.iter().map(|&l| self.x[l]).sum::<f32>() / la.len() as f32;
                        let cya = la.iter().map(|&l| self.y[l]).sum::<f32>() / la.len() as f32;
                        let cxb = lb.iter().map(|&l| self.x[l]).sum::<f32>() / lb.len() as f32;
                        let cyb = lb.iter().map(|&l| self.y[l]).sum::<f32>() / lb.len() as f32;
                        let dx = cxb - cxa;
                        let dy = cyb - cya;
                        for &l in la {
                            self.x[l] += dx;
                            self.y[l] += dy;
                        }
                        for &l in lb {
                            self.x[l] -= dx;
                            self.y[l] -= dy;
                        }
                        let (nc, nw) = eval_crossing_cost(graph, &self.x, &self.y, &active);
                        if nc < cur_c || (nc == cur_c && nw < cur_w * 0.94) {
                            cur_c = nc;
                            cur_w = nw;
                            for &l in la.iter().chain(lb.iter()) {
                                self.vx[l] = 0.0;
                                self.vy[l] = 0.0;
                            }
                            improved = true;
                            any_swapped = true;
                        } else {
                            for &l in la {
                                self.x[l] -= dx;
                                self.y[l] -= dy;
                            }
                            for &l in lb {
                                self.x[l] += dx;
                                self.y[l] += dy;
                            }
                        }
                    }
                }
            }

            if !improved {
                break;
            }
        }

        // 3. 90-degree orientation probe for 2-leaf sibling groups when crossings remain (e.g. K_{2,2}
        //    bipartite fan-out where turning a vertical pair horizontal eliminates the diagonal crossing!)
        if cur_c > 0 {
            for grp in &graph.groups {
                if grp.child_groups.is_empty() && grp.child_leaves.len() == 2 {
                    let a = grp.child_leaves[0];
                    let b = grp.child_leaves[1];
                    if self.pinned[a]
                        || self.pinned[b]
                        || (self.read_rank[a] - self.read_rank[b]).abs() > 0.5
                    {
                        continue;
                    }
                    let old_a = (self.x[a], self.y[a]);
                    let old_b = (self.x[b], self.y[b]);
                    let mx = (old_a.0 + old_b.0) * 0.5;
                    let my = (old_a.1 + old_b.1) * 0.5;
                    let dx = (old_b.0 - old_a.0).abs();
                    let dy = (old_b.1 - old_a.1).abs();
                    let (cand_a, cand_b) = if dy >= dx {
                        let half_sep = (self.w[a] + self.w[b]) * 0.25 + 32.0;
                        ((mx - half_sep, my), (mx + half_sep, my))
                    } else {
                        let half_sep = (self.h[a] + self.h[b]) * 0.25 + 24.0;
                        ((mx, my - half_sep), (mx, my + half_sep))
                    };
                    self.x[a] = cand_a.0;
                    self.y[a] = cand_a.1;
                    self.x[b] = cand_b.0;
                    self.y[b] = cand_b.1;
                    let (nc, _nw) = eval_crossing_cost(graph, &self.x, &self.y, &active);
                    if nc < cur_c {
                        cur_c = nc;
                        self.vx[a] = 0.0;
                        self.vy[a] = 0.0;
                        self.vx[b] = 0.0;
                        self.vy[b] = 0.0;
                        any_swapped = true;
                    } else {
                        self.x[a] = old_a.0;
                        self.y[a] = old_a.1;
                        self.x[b] = old_b.0;
                        self.y[b] = old_b.1;
                    }
                }
            }
        }

        if any_swapped {
            self.resolve_leaf_overlaps(2);
            self.recompute_group_boxes(graph);
        }
    }
}

#[inline]
fn orient2d(ax: f32, ay: f32, bx: f32, by: f32, cx: f32, cy: f32) -> f32 {
    (bx - ax) * (cy - ay) - (by - ay) * (cx - ax)
}

#[inline]
fn strict_segments_cross(
    ax: f32,
    ay: f32,
    bx: f32,
    by: f32,
    cx: f32,
    cy: f32,
    dx: f32,
    dy: f32,
) -> bool {
    if ax.max(bx) <= cx.min(dx) || dx.max(cx) <= ax.min(bx) {
        return false;
    }
    if ay.max(by) <= cy.min(dy) || dy.max(cy) <= ay.min(by) {
        return false;
    }
    let eps = 1e-3;
    let o1 = orient2d(ax, ay, bx, by, cx, cy);
    let o2 = orient2d(ax, ay, bx, by, dx, dy);
    if (o1 > eps && o2 > eps) || (o1 < -eps && o2 < -eps) {
        return false;
    }
    let o3 = orient2d(cx, cy, dx, dy, ax, ay);
    let o4 = orient2d(cx, cy, dx, dy, bx, by);
    ((o1 > eps && o2 < -eps) || (o1 < -eps && o2 > eps))
        && ((o3 > eps && o4 < -eps) || (o3 < -eps && o4 > eps))
}

fn eval_crossing_cost(graph: &GraphIR, x: &[f32], y: &[f32], active: &[(usize, usize)]) -> (usize, f32) {
    let mut crossings = 0usize;
    let mut wire = 0.0f32;
    for (ei, &(u1, v1)) in active.iter().enumerate() {
        let ax = x[u1];
        let ay = y[u1];
        let bx = x[v1];
        let by = y[v1];
        let same_group = graph.leaves[u1].parent.is_some()
            && graph.leaves[u1].parent == graph.leaves[v1].parent;
        let len = (bx - ax).hypot(by - ay);
        wire += len * if same_group { 1.0 } else { 1.35 };
        for &(u2, v2) in &active[(ei + 1)..] {
            if u1 == u2 || u1 == v2 || v1 == u2 || v1 == v2 {
                continue;
            }
            if strict_segments_cross(ax, ay, bx, by, x[u2], y[u2], x[v2], y[v2]) {
                crossings += 1;
            }
        }
    }
    (crossings, wire)
}

/// Compute balanced 2D cluster-grid & intra-cluster serpentine seed positions for large/deep
/// graphs (`n > 28 || max_rank > 16.0`), returning `(leaf_seed_pos, cluster_macro_anchor)` per leaf.
fn compute_compact_2d_seeds(
    graph: &GraphIR,
    read_rank: &[f32],
    cluster_idx_for_leaf: &[usize],
    num_clusters: usize,
    zone_gap: f32,
) -> Vec<((f32, f32), (f32, f32))> {
    let n = graph.leaves.len();
    let nc = num_clusters.max(1);
    let mut members: Vec<Vec<usize>> = vec![Vec::new(); nc];
    for i in 0..n {
        members[cluster_idx_for_leaf[i]].push(i);
    }
    for list in &mut members {
        list.sort_by(|&a, &b| {
            read_rank[a]
                .partial_cmp(&read_rank[b])
                .unwrap_or(Ordering::Equal)
                .then_with(|| graph.leaves[a].id.cmp(&graph.leaves[b].id))
        });
    }

    let cell_x = 195.0f32;
    let cell_y = 92.0f32;
    let mut max_cluster_w = 240.0f32;
    let mut max_cluster_h = 160.0f32;
    let mut cluster_dims: Vec<(usize, usize)> = Vec::with_capacity(nc);
    for list in &members {
        let k = list.len().max(1);
        let lcols = if k <= 3 {
            k
        } else {
            ((k as f32) * 0.85).sqrt().round().clamp(2.0, 6.0) as usize
        };
        let lrows = k.div_ceil(lcols);
        cluster_dims.push((lcols, lrows));
        max_cluster_w = max_cluster_w.max(lcols as f32 * cell_x + 96.0);
        max_cluster_h = max_cluster_h.max(lrows as f32 * cell_y + 112.0);
    }

    let macro_cols = (nc as f32).sqrt().ceil().max(1.0) as usize;
    let macro_rows = nc.div_ceil(macro_cols);
    let pitch_x = max_cluster_w + zone_gap + 44.0;
    let pitch_y = max_cluster_h + zone_gap + 44.0;

    let mut out = vec![((0.0f32, 0.0f32), (0.0f32, 0.0f32)); n];
    for ci in 0..nc {
        let mr = ci / macro_cols;
        let mc_raw = ci % macro_cols;
        // Serpentine macro-cluster rows so row-end -> next-row-start links stay short & adjacent
        let mc = if mr % 2 == 1 {
            macro_cols - 1 - mc_raw
        } else {
            mc_raw
        };
        let anchor_x = (mc as f32 - (macro_cols as f32 - 1.0) * 0.5) * pitch_x;
        let anchor_y = (mr as f32 - (macro_rows as f32 - 1.0) * 0.5) * pitch_y;
        let (lcols, lrows) = cluster_dims[ci];
        let list = &members[ci];
        for (local_idx, &li) in list.iter().enumerate() {
            let lr = local_idx / lcols;
            let lc_raw = local_idx % lcols;
            let lc = if lr % 2 == 1 { lcols - 1 - lc_raw } else { lc_raw };
            let lx = (lc as f32 - (lcols as f32 - 1.0) * 0.5) * cell_x;
            let ly = (lr as f32 - (lrows as f32 - 1.0) * 0.5) * cell_y;
            let h1 = hash01(&format!("{}:cx", graph.leaves[li].id)) - 0.5;
            let h2 = hash01(&format!("{}:cy", graph.leaves[li].id)) - 0.5;
            out[li] = ((anchor_x + lx + h1 * 8.0, anchor_y + ly + h2 * 6.0), (anchor_x, anchor_y));
        }
    }
    out
}

fn seed_position(
    leaf: &crate::ir::LeafNode,
    rank: f32,
    cluster_mean_rank: f32,
    max_rank: f32,
    is_entry: bool,
    cluster_idx: usize,
    num_clusters: usize,
    flow_axis: FlowAxis,
) -> (f32, f32) {
    let ci = cluster_idx as f32;
    let nc = num_clusters as f32;
    let h1 = hash01(&format!("{}:x", leaf.id)) - 0.5;
    let h2 = hash01(&format!("{}:y", leaf.id)) - 0.5;
    let blended_rank = rank * 0.65 + cluster_mean_rank * 0.35;
    let half = max_rank * 0.5;

    match flow_axis {
        FlowAxis::TopToBottom => {
            let col = (ci - (nc - 1.0) * 0.5) * 290.0;
            let lead = if is_entry { 35.0 } else { 0.0 };
            (col + h1 * 72.0, (blended_rank - half) * 145.0 - lead + h2 * 24.0)
        }
        FlowAxis::LeftToRight => {
            // Keep downstream clusters near y=0 centerline so PBD never drops them below wide upstream zones
            let lead = if is_entry { 55.0 } else { 0.0 };
            let sign = if cluster_idx % 2 == 1 { -1.0 } else { 1.0 };
            let row = if is_entry || cluster_idx + 1 == num_clusters && num_clusters >= 4 {
                if is_entry { (ci - 0.5) * 90.0 } else { 0.0 }
            } else {
                sign * (80.0 + ((cluster_idx.saturating_sub(1) / 2) as f32) * 55.0)
            };
            ((blended_rank - half) * 255.0 - lead + h1 * 32.0, row + h2 * 56.0)
        }
        FlowAxis::None => {
            let lead = if is_entry { 55.0 } else { 0.0 };
            let sign = if cluster_idx % 2 == 1 { -1.0 } else { 1.0 };
            let row = if cluster_idx == 0 {
                0.0
            } else {
                sign * (110.0 + ((cluster_idx.saturating_sub(1) / 2) as f32) * 85.0)
            };
            ((rank - half) * 230.0 - lead + h1 * 70.0, row + h2 * 85.0)
        }
    }
}

fn ordered_cluster_indices(graph: &GraphIR, read_rank: &[f32], is_entry: &[bool]) -> (Vec<usize>, Vec<f32>, usize) {
    let n = graph.leaves.len();
    let mut top_clusters: Vec<usize> = Vec::with_capacity(n);
    let mut unique_tops: Vec<usize> = Vec::new();
    for (li, leaf) in graph.leaves.iter().enumerate() {
        let top = top_cluster_key(graph, li, leaf.parent);
        if !unique_tops.contains(&top) {
            unique_tops.push(top);
        }
        top_clusters.push(top);
    }

    let mut stats: Vec<(usize, f32, f32, bool)> = unique_tops
        .iter()
        .map(|&key| {
            let mut sum = 0.0f32;
            let mut cnt = 0usize;
            let mut min_r = f32::INFINITY;
            let mut has_entry = false;
            for li in 0..n {
                if top_clusters[li] == key {
                    let r = read_rank[li];
                    sum += r;
                    cnt += 1;
                    min_r = min_r.min(r);
                    has_entry |= is_entry[li];
                }
            }
            let mean = if cnt > 0 { sum / cnt as f32 } else { 0.0 };
            (key, mean, min_r, has_entry)
        })
        .collect();

    stats.sort_by(|a, b| {
        b.3.cmp(&a.3)
            .then_with(|| a.1.partial_cmp(&b.1).unwrap_or(Ordering::Equal))
            .then_with(|| a.2.partial_cmp(&b.2).unwrap_or(Ordering::Equal))
            .then_with(|| a.0.cmp(&b.0))
    });

    let mut rank_pos = HashMap::with_capacity(stats.len());
    let mut cluster_means = HashMap::with_capacity(stats.len());
    for (idx, (key, mean, _, _)) in stats.iter().enumerate() {
        rank_pos.insert(*key, idx);
        cluster_means.insert(*key, *mean);
    }
    let mapped = top_clusters.iter().map(|k| rank_pos[k]).collect();
    let leaf_cluster_means = top_clusters.iter().map(|k| cluster_means[k]).collect();
    (mapped, leaf_cluster_means, stats.len().max(1))
}

/// Identify pure entry nodes (in_degree == 0 & out_degree > 0) and compute continuous reading ranks
/// combining SCC DAG depth with multi-source BFS distance from entry points.
fn compute_entry_and_ranks(graph: &GraphIR, flow_depth: &[u16]) -> (Vec<bool>, Vec<f32>, f32) {
    let n = graph.leaves.len();
    if n == 0 {
        return (Vec::new(), Vec::new(), 1.0);
    }
    let mut in_deg = vec![0usize; n];
    let mut out_deg = vec![0usize; n];
    let mut bfs_adj: Vec<Vec<usize>> = vec![Vec::new(); n];

    for e in &graph.edges {
        if e.from == e.to || e.undirected || e.is_back_edge || e.is_residual {
            continue;
        }
        out_deg[e.from] += 1;
        in_deg[e.to] += 1;
        bfs_adj[e.from].push(e.to);
        if e.bidirectional {
            out_deg[e.to] += 1;
            in_deg[e.from] += 1;
            bfs_adj[e.to].push(e.from);
        }
    }

    let mut is_entry: Vec<bool> = (0..n).map(|i| in_deg[i] == 0 && out_deg[i] > 0).collect();

    let mut bfs_dist = vec![u16::MAX; n];
    let mut q = VecDeque::with_capacity(n);
    for i in 0..n {
        if is_entry[i] {
            bfs_dist[i] = 0;
            q.push_back(i);
        }
    }
    // In pure cyclic graphs with no `in_deg == 0` source, prefer explicit `anchor` nodes first
    // so cyclic flows (e.g. `User Request -> Triage -> Resolution -> User Request`) orient cleanly
    // from the anchor instead of collapsing every node in the SCC to rank 0.
    if q.is_empty() {
        for i in 0..n {
            if is_anchor_class(&graph.leaves[i].class) {
                is_entry[i] = true;
                bfs_dist[i] = 0;
                q.push_back(i);
            }
        }
    }
    if q.is_empty() {
        for i in 0..n {
            if flow_depth[i] == 0 {
                bfs_dist[i] = 0;
                q.push_back(i);
            }
        }
    }
    while let Some(u) = q.pop_front() {
        let next_d = bfs_dist[u].saturating_add(1);
        for &v in &bfs_adj[u] {
            if bfs_dist[v] > next_d {
                bfs_dist[v] = next_d;
                q.push_back(v);
            }
        }
    }

    let mut read_rank = vec![0.0f32; n];
    let mut max_rank = 1.0f32;
    let all_zero_depth = flow_depth.iter().all(|&d| d == 0);
    for i in 0..n {
        if is_entry[i] {
            read_rank[i] = 0.0;
        } else {
            let b = if bfs_dist[i] == u16::MAX { flow_depth[i] } else { bfs_dist[i] };
            read_rank[i] = if all_zero_depth {
                b as f32
            } else {
                flow_depth[i] as f32 + 0.35 * (b as f32)
            };
        }
        max_rank = max_rank.max(read_rank[i]);
    }
    (is_entry, read_rank, max_rank)
}

pub fn default_leaf_dims(leaf: &LeafNode, style: NodeCardStyle) -> (f32, f32) {
    if leaf.shape == NodeShape::Class || !leaf.fields.is_empty() || !leaf.methods.is_empty() {
        let mut max_chars = leaf.label.lines().map(|l| l.chars().count()).max().unwrap_or(6);
        if !leaf.stereotype.is_empty() {
            max_chars = max_chars.max(leaf.stereotype.chars().count() + 4);
        }
        for f in &leaf.fields {
            max_chars = max_chars.max(f.chars().count());
        }
        for m in &leaf.methods {
            max_chars = max_chars.max(m.chars().count());
        }
        let w = (max_chars as f32 * 6.8 + 32.0).clamp(168.0, 320.0);
        let header_h = if leaf.stereotype.is_empty() { 32.0 } else { 44.0 };
        let fields_h = if leaf.fields.is_empty() {
            0.0
        } else {
            leaf.fields.len() as f32 * 16.0 + 12.0
        };
        let methods_h = if leaf.methods.is_empty() {
            0.0
        } else {
            leaf.methods.len() as f32 * 16.0 + 12.0
        };
        let h = (header_h + fields_h + methods_h).max(54.0);
        return (w, h);
    }
    let (w, h) = default_node_dims(&leaf.label, style);
    if !leaf.stereotype.is_empty() && style != NodeCardStyle::Icon {
        let st_w = (leaf.stereotype.chars().count() + 4) as f32 * 6.4 + 66.0;
        return (w.max(st_w).clamp(152.0, 260.0), h);
    }
    (w, h)
}

pub fn default_node_dims(label: &str, style: NodeCardStyle) -> (f32, f32) {
    let mut max_line_chars = 0usize;
    let mut lines = 0usize;
    for line in label.split('\n') {
        max_line_chars = max_line_chars.max(line.chars().count());
        lines += 1;
    }
    let chars = max_line_chars as f32;
    let extra_h = (lines.saturating_sub(1) as f32) * 15.0;
    match style {
        NodeCardStyle::Icon => ((chars * 7.0 + 28.0).clamp(112.0, 192.0), 82.0 + extra_h),
        NodeCardStyle::Stripe => ((chars * 7.2 + 60.0).clamp(144.0, 224.0), 48.0 + extra_h),
        NodeCardStyle::Bento => ((chars * 7.4 + 68.0).clamp(152.0, 234.0), 54.0 + extra_h),
    }
}

fn top_cluster_key(graph: &GraphIR, leaf_idx: usize, parent: Option<usize>) -> usize {
    let mut cur = match parent {
        Some(p) => p,
        None => return 100_000 + leaf_idx,
    };
    while let Some(p) = graph.groups[cur].parent {
        cur = p;
    }
    cur
}

/// Tarjan SCC condensation + longest-path DAG DP: handles arbitrary cycles,
/// disconnected cyclic components, diamond DAGs, and deep pipelines in O(N + E).
fn compute_flow_depths_scc(graph: &GraphIR) -> Vec<u16> {
    let n = graph.leaves.len();
    if n == 0 {
        return Vec::new();
    }
    let mut adj: Vec<Vec<usize>> = vec![Vec::new(); n];
    for e in &graph.edges {
        if e.from == e.to || e.is_back_edge {
            continue;
        }
        adj[e.from].push(e.to);
    }

    // Iterative Tarjan SCC
    let mut index = 0usize;
    let mut indices = vec![usize::MAX; n];
    let mut lowlink = vec![0usize; n];
    let mut on_stack = vec![false; n];
    let mut tarjan_stack: Vec<usize> = Vec::with_capacity(n);
    let mut comp_id = vec![0usize; n];
    let mut num_comps = 0usize;

    struct Frame {
        v: usize,
        edge_idx: usize,
    }
    let mut call_stack: Vec<Frame> = Vec::with_capacity(n);

    for start in 0..n {
        if indices[start] != usize::MAX {
            continue;
        }
        indices[start] = index;
        lowlink[start] = index;
        index += 1;
        tarjan_stack.push(start);
        on_stack[start] = true;
        call_stack.push(Frame { v: start, edge_idx: 0 });

        while let Some(top) = call_stack.last_mut() {
            let v = top.v;
            if top.edge_idx < adj[v].len() {
                let w = adj[v][top.edge_idx];
                top.edge_idx += 1;
                if indices[w] == usize::MAX {
                    indices[w] = index;
                    lowlink[w] = index;
                    index += 1;
                    tarjan_stack.push(w);
                    on_stack[w] = true;
                    call_stack.push(Frame { v: w, edge_idx: 0 });
                } else if on_stack[w] {
                    lowlink[v] = lowlink[v].min(indices[w]);
                }
            } else {
                call_stack.pop();
                if let Some(parent) = call_stack.last() {
                    lowlink[parent.v] = lowlink[parent.v].min(lowlink[v]);
                }
                if lowlink[v] == indices[v] {
                    while let Some(w) = tarjan_stack.pop() {
                        on_stack[w] = false;
                        comp_id[w] = num_comps;
                        if w == v {
                            break;
                        }
                    }
                    num_comps += 1;
                }
            }
        }
    }

    // Build condensation DAG (Tarjan emits SCCs in reverse topological order!)
    let mut dag_adj: Vec<Vec<usize>> = vec![Vec::new(); num_comps];
    for u in 0..n {
        let cu = comp_id[u];
        for &v in &adj[u] {
            let cv = comp_id[v];
            if cu != cv && !dag_adj[cu].contains(&cv) {
                dag_adj[cu].push(cv);
            }
        }
    }

    // Longest path DP over topological order (num_comps - 1 down to 0)
    let mut comp_depth = vec![0u16; num_comps];
    for c in (0..num_comps).rev() {
        let dc = comp_depth[c];
        for &next in &dag_adj[c] {
            comp_depth[next] = comp_depth[next].max(dc.saturating_add(1));
        }
    }

    (0..n).map(|i| comp_depth[comp_id[i]]).collect()
}
