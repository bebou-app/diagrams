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
    nested_compound: bool,
    compact_anchors: Vec<(f32, f32)>,
    node_degree: Vec<u16>,
    base_zone_gap: f32,
    label_sizes: Vec<(f32, f32)>,
    labeled_edge_meta: Vec<(usize, usize, usize, bool)>,
    labeled_pair_gaps: HashMap<(usize, usize), (f32, f32)>,
    group_inner_gaps: Vec<f32>,
    root_corridor_gap: f32,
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
            nested_compound: false,
            compact_anchors: Vec::new(),
            node_degree: Vec::new(),
            base_zone_gap: 64.0,
            label_sizes: Vec::new(),
            labeled_edge_meta: Vec::new(),
            labeled_pair_gaps: HashMap::new(),
            group_inner_gaps: Vec::new(),
            root_corridor_gap: 64.0,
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
        let has_nested = graph.groups.iter().any(|grp| !grp.child_groups.is_empty());
        let nested_compound = n > 24 && has_nested && graph.groups.len() >= 4;
        let compact_2d = nested_compound || n > 28 || max_rank > 16.0;

        let mut node_degree = vec![0u16; n];
        for e in &graph.edges {
            if e.from != e.to {
                node_degree[e.from] = node_degree[e.from].saturating_add(1);
                node_degree[e.to] = node_degree[e.to].saturating_add(1);
            }
        }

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
        }

        let empty_labels: Vec<(f32, f32)> = Vec::new();
        let (compact_seeds, group_inner_gaps, root_corridor_gap) = if nested_compound {
            compute_hierarchical_compound_seeds(
                graph,
                &w,
                &h,
                &node_degree,
                &read_rank,
                &empty_labels,
                cfg.zone_gap,
            )
        } else if compact_2d {
            (
                compute_compact_2d_seeds(graph, &read_rank, &cluster_idx_for_leaf, num_clusters, cfg.zone_gap),
                vec![(cfg.zone_gap * 0.68).max(30.0); g],
                cfg.zone_gap,
            )
        } else {
            (Vec::new(), vec![(cfg.zone_gap * 0.68).max(30.0); g], cfg.zone_gap)
        };

        for (i, leaf) in graph.leaves.iter().enumerate() {
            let prev = prev_positions.and_then(|m| m.get(&leaf.id));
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

        let labeled_edge_meta: Vec<(usize, usize, usize, bool)> = graph
            .edges
            .iter()
            .enumerate()
            .filter_map(|(ei, e)| {
                if e.from != e.to
                    && !e.label.is_empty()
                    && graph.leaves[e.from].parent.is_some()
                    && graph.leaves[e.from].parent == graph.leaves[e.to].parent
                {
                    Some((ei, e.from, e.to, e.bidirectional))
                } else {
                    None
                }
            })
            .collect();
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
            nested_compound,
            compact_anchors,
            node_degree,
            base_zone_gap: cfg.zone_gap,
            label_sizes: empty_labels,
            labeled_edge_meta,
            labeled_pair_gaps: HashMap::new(),
            group_inner_gaps,
            root_corridor_gap,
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
        let compact_seeds = if self.nested_compound {
            self.base_zone_gap = cfg.zone_gap;
            let (seeds, inner_gaps, root_gap) = compute_hierarchical_compound_seeds(
                graph,
                &self.w,
                &self.h,
                &self.node_degree,
                &self.read_rank,
                &self.label_sizes,
                cfg.zone_gap,
            );
            self.group_inner_gaps = inner_gaps;
            self.root_corridor_gap = root_gap;
            seeds
        } else if self.compact_2d {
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

    pub fn set_label_sizes(&mut self, sizes: &[(f32, f32)]) {
        self.label_sizes.clear();
        self.label_sizes.extend_from_slice(sizes);
        self.labeled_pair_gaps.clear();
        for &(ei, u, v, is_bidir) in &self.labeled_edge_meta {
            let Some(&(lw, lh)) = sizes.get(ei) else { continue };
            if lw <= 4.0 || lh <= 4.0 {
                continue;
            }
            let gap_x = (lw + if is_bidir { 48.0 } else { 38.0 }).max(88.0);
            let gap_y = (lh + if is_bidir { 44.0 } else { 36.0 }).max(62.0);
            let key = (u.min(v), u.max(v));
            let entry = self.labeled_pair_gaps.entry(key).or_insert((0.0, 0.0));
            entry.0 = entry.0.max(gap_x);
            entry.1 = entry.1.max(gap_y);
        }
    }

    pub fn set_node_sizes(&mut self, graph: &GraphIR, widths: &[f32], heights: &[f32]) {
        let n = self.w.len().min(widths.len()).min(heights.len());
        for i in 0..n {
            if widths[i].is_finite() && heights[i].is_finite() && widths[i] > 20.0 && heights[i] > 20.0 {
                self.w[i] = widths[i];
                self.h[i] = heights[i];
            }
        }
        // Re-pack nested compound layouts with exact measured card & label dimensions before physics starts
        if self.nested_compound && self.alpha > 0.99 {
            let (seeds, inner_gaps, root_gap) = compute_hierarchical_compound_seeds(
                graph,
                &self.w,
                &self.h,
                &self.node_degree,
                &self.read_rank,
                &self.label_sizes,
                self.base_zone_gap,
            );
            self.group_inner_gaps = inner_gaps;
            self.root_corridor_gap = root_gap;
            self.compact_anchors = seeds.iter().map(|&(_, anchor)| anchor).collect();
            for i in 0..n {
                if !self.pinned[i] {
                    self.x[i] = seeds[i].0.0;
                    self.y[i] = seeds[i].0.1;
                }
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
            let compact_seeds = if self.nested_compound {
                self.base_zone_gap = cfg.zone_gap;
                let (seeds, inner_gaps, root_gap) = compute_hierarchical_compound_seeds(
                    graph,
                    &self.w,
                    &self.h,
                    &self.node_degree,
                    &self.read_rank,
                    &self.label_sizes,
                    cfg.zone_gap,
                );
                self.group_inner_gaps = inner_gaps;
                self.root_corridor_gap = root_gap;
                seeds
            } else {
                compute_compact_2d_seeds(
                    graph,
                    &self.read_rank,
                    &cluster_idx_for_leaf,
                    num_clusters,
                    cfg.zone_gap,
                )
            };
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
        let (pad_x, pad_top, pad_bottom) = if self.nested_compound {
            if grp.depth == 0 {
                (40.0f32, 80.0f32, 38.0f32)
            } else {
                (30.0f32, 74.0f32, 32.0f32)
            }
        } else if grp.shape == NodeShape::Deployment {
            (28.0f32, 54.0f32, 26.0f32)
        } else {
            (28.0f32, 44.0f32, 26.0f32)
        };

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
        // (including `«STEREOTYPE» ` prefix) so UML & large macro headers never truncate or get crossed!
        let title_chars = if !grp.stereotype.is_empty() {
            grp.stereotype.chars().count() + 3 + grp.label.chars().count()
        } else {
            grp.label.chars().count()
        };
        let title_w = if self.nested_compound && grp.depth == 0 {
            (title_chars as f32) * 10.6 + 52.0
        } else if !grp.stereotype.is_empty() {
            (title_chars as f32) * 8.1 + 42.0
        } else if self.nested_compound {
            (title_chars as f32) * 8.6 + 44.0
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
        } else if self.nested_compound && grp.depth == 0 {
            // Depth-0 macro domain headers scale up to ~16px bold on large compound canvases
            Rect::new(
                min_x + 8.0,
                min_y - 12.0,
                (min_x + 16.0 + title_w).min(max_x - 4.0),
                min_y + 34.0,
            )
        } else if self.nested_compound {
            // Depth-1+ subgroup header leaves a generous clear routing lane above child cards
            Rect::new(
                min_x + 4.0,
                min_y - 10.0,
                (min_x + 12.0 + title_w).min(max_x - 4.0),
                min_y + 25.0,
            )
        } else {
            Rect::new(
                min_x + 8.0,
                min_y - 10.0,
                (min_x + 12.0 + title_w).min(max_x - 4.0),
                min_y + 21.5,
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
        let rep = cfg.repulsion * 38.0 * if self.nested_compound { 0.35 } else { 1.0 };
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
            let mut ideal = cfg.spring_len * if same_group { 0.84 } else { 1.36 } + label_bonus;
            if self.nested_compound && same_group {
                let (pgx, pgy) = if !self.labeled_pair_gaps.is_empty() {
                    self.labeled_pair_gaps
                        .get(&(u.min(v), u.max(v)))
                        .copied()
                        .unwrap_or((64.0, 58.0))
                } else {
                    (64.0, 58.0)
                };
                let is_horiz = dx.abs() * (self.h[u] + self.h[v]).max(1.0)
                    >= dy.abs() * (self.w[u] + self.w[v]).max(1.0);
                let floor = if is_horiz {
                    (self.w[u] + self.w[v]) * 0.5 + pgx.max(64.0)
                } else {
                    (self.h[u] + self.h[v]) * 0.5 + pgy.max(58.0)
                };
                ideal = ideal.max(floor);
            }
            let stiffness = if e.is_residual {
                0.026
            } else if same_group {
                0.165
            } else {
                0.092
            } * if self.nested_compound { 0.32 } else { 1.0 };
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
            if self.nested_compound {
                // Keep hierarchically packed compound ecosystems crisp and balanced with wide
                // traffic-proportional corridors while letting local springs & dragging breathe.
                let (ax, ay) = self.compact_anchors[i];
                self.fx[i] += (ax - self.x[i]) * 0.16;
                self.fy[i] += (ay - self.y[i]) * 0.16;
                continue;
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
        let root_gap = if self.nested_compound {
            self.root_corridor_gap.max(cfg.zone_gap)
        } else {
            cfg.zone_gap
        };
        for _ in 0..2 {
            for gi in 0..graph.groups.len() {
                if !graph.groups[gi].child_groups.is_empty() {
                    let inner_gap = if self.nested_compound {
                        self.group_inner_gaps
                            .get(gi)
                            .copied()
                            .unwrap_or(cfg.zone_gap)
                            .max(cfg.zone_gap)
                    } else {
                        (cfg.zone_gap * 0.68).max(30.0)
                    };
                    self.resolve_sibling_groups(
                        graph,
                        &graph.groups[gi].child_leaves,
                        &graph.groups[gi].child_groups,
                        inner_gap,
                    );
                }
                self.recompute_single_group(graph, gi);
            }
            self.resolve_sibling_groups(graph, &graph.root_leaves, &graph.root_groups, root_gap);
        }

        // Final leaf overlap guard + clean root-group breathing room so root leaves never kiss group borders
        self.resolve_leaf_overlaps(2);
        self.recompute_group_boxes(graph);
        self.resolve_sibling_groups(graph, &graph.root_leaves, &graph.root_groups, root_gap * 0.72);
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
        let (pad_x, pad_y, hub_bonus_x, hub_bonus_y) = if self.nested_compound {
            (64.0f32, 56.0f32, 24.0f32, 18.0f32)
        } else if n >= 14 && self.group_boxes.len() >= 4 {
            (84.0f32, 56.0f32, 24.0f32, 18.0f32)
        } else {
            (42.0f32, 34.0f32, 0.0f32, 0.0f32)
        };
        let extra_pair_x = if self.nested_compound {
            self.labeled_pair_gaps
                .values()
                .map(|&(gx, _)| gx)
                .fold(pad_x, f32::max)
                - pad_x
        } else {
            0.0
        };
        let max_half_w = self.w.iter().copied().fold(0.0f32, f32::max) * 0.5 + hub_bonus_x + extra_pair_x;

        for _ in 0..passes {
            self.sweep_order.sort_by(|&a, &b| {
                self.x[a].partial_cmp(&self.x[b]).unwrap_or(Ordering::Equal)
            });
            for a_pos in 0..n {
                let i = self.sweep_order[a_pos];
                let hi_x = if self.node_degree.get(i).copied().unwrap_or(0) >= 5 { hub_bonus_x } else { 0.0 };
                let hi_y = if self.node_degree.get(i).copied().unwrap_or(0) >= 5 { hub_bonus_y } else { 0.0 };
                let reach = self.w[i] * 0.5 + max_half_w + pad_x + hi_x;
                for b_pos in (a_pos + 1)..n {
                    let j = self.sweep_order[b_pos];
                    let dx = self.x[j] - self.x[i];
                    if dx > reach {
                        break;
                    }
                    let hj_x = if self.node_degree.get(j).copied().unwrap_or(0) >= 5 { hub_bonus_x } else { 0.0 };
                    let hj_y = if self.node_degree.get(j).copied().unwrap_or(0) >= 5 { hub_bonus_y } else { 0.0 };
                    let (pair_px, pair_py) = if self.nested_compound && !self.labeled_pair_gaps.is_empty() {
                        if let Some(&(gx, gy)) = self.labeled_pair_gaps.get(&(i.min(j), i.max(j))) {
                            (gx.max(pad_x), gy.max(pad_y))
                        } else {
                            (pad_x, pad_y)
                        }
                    } else {
                        (pad_x, pad_y)
                    };
                    let min_x = (self.w[i] + self.w[j]) * 0.5 + pair_px + hi_x.max(hj_x);
                    let min_y = (self.h[i] + self.h[j]) * 0.5 + pair_py + hi_y.max(hj_y);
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
        if n < 2 || graph.edges.len() > 160 {
            return;
        }
        let active: Vec<(usize, usize)> = graph
            .edges
            .iter()
            .filter(|e| {
                e.from != e.to
                    && (self.nested_compound || (!e.is_residual && !e.is_back_edge))
            })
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
        let max_passes = if self.nested_compound { 6 } else { 4 };
        for _ in 0..max_passes {
            let mut improved = false;

            // 1. Sibling leaf swaps (same parent & similar reading rank; unrestricted rank in nested_compound free flow)
            for i in 0..n {
                if self.pinned[i] {
                    continue;
                }
                for j in (i + 1)..n {
                    let rank_ok = self.nested_compound
                        || (self.read_rank[i] - self.read_rank[j]).abs() <= 1.8;
                    if self.pinned[j]
                        || graph.leaves[i].parent != graph.leaves[j].parent
                        || !rank_ok
                    {
                        continue;
                    }
                    self.x.swap(i, j);
                    self.y.swap(i, j);
                    let (nc, nw) = eval_crossing_cost(graph, &self.x, &self.y, &active);
                    if nc < cur_c || (nc == cur_c && nw < cur_w - 8.0) {
                        cur_c = nc;
                        cur_w = nw;
                        if self.compact_2d && i < self.compact_anchors.len() && j < self.compact_anchors.len() {
                            self.compact_anchors.swap(i, j);
                        }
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
                        let max_group_rank_diff = if self.nested_compound {
                            999.0
                        } else if cfg.flow_axis != FlowAxis::None && cfg.flow_bias > 0.0 {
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
                        if self.nested_compound {
                            // Never center-swap wildly unequal-sized compound groups (causes bounding-box collisions & void explosion)
                            let mut ax0 = f32::INFINITY;
                            let mut ax1 = f32::NEG_INFINITY;
                            let mut ay0 = f32::INFINITY;
                            let mut ay1 = f32::NEG_INFINITY;
                            for &l in la {
                                ax0 = ax0.min(self.x[l] - self.w[l] * 0.5);
                                ax1 = ax1.max(self.x[l] + self.w[l] * 0.5);
                                ay0 = ay0.min(self.y[l] - self.h[l] * 0.5);
                                ay1 = ay1.max(self.y[l] + self.h[l] * 0.5);
                            }
                            let mut bx0 = f32::INFINITY;
                            let mut bx1 = f32::NEG_INFINITY;
                            let mut by0 = f32::INFINITY;
                            let mut by1 = f32::NEG_INFINITY;
                            for &l in lb {
                                bx0 = bx0.min(self.x[l] - self.w[l] * 0.5);
                                bx1 = bx1.max(self.x[l] + self.w[l] * 0.5);
                                by0 = by0.min(self.y[l] - self.h[l] * 0.5);
                                by1 = by1.max(self.y[l] + self.h[l] * 0.5);
                            }
                            let wa = (ax1 - ax0).max(1.0);
                            let ha = (ay1 - ay0).max(1.0);
                            let wb = (bx1 - bx0).max(1.0);
                            let hb = (by1 - by0).max(1.0);
                            if (wa / wb).max(wb / wa) > 1.35 || (ha / hb).max(hb / ha) > 1.35 {
                                continue;
                            }
                        }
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
                            if self.compact_2d && !self.compact_anchors.is_empty() {
                                for &l in la {
                                    self.compact_anchors[l].0 += dx;
                                    self.compact_anchors[l].1 += dy;
                                }
                                for &l in lb {
                                    self.compact_anchors[l].0 -= dx;
                                    self.compact_anchors[l].1 -= dy;
                                }
                            }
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

/// Count non-endpoint leaf boxes sitting directly inside the narrow direct sight corridor between
/// connected node centers `(u, v)` (captures obstacle boxes parked in front of straight/L wires).
fn count_sight_occlusions(
    xs: &[f32],
    ys: &[f32],
    w: &[f32],
    h: &[f32],
    active: &[(usize, usize)],
) -> usize {
    let n = xs.len();
    let mut occ = 0usize;
    for &(u, v) in active {
        if u == v || u >= n || v >= n {
            continue;
        }
        let ux0 = xs[u] - w[u] * 0.5;
        let ux1 = xs[u] + w[u] * 0.5;
        let uy0 = ys[u] - h[u] * 0.5;
        let uy1 = ys[u] + h[u] * 0.5;
        let vx0 = xs[v] - w[v] * 0.5;
        let vx1 = xs[v] + w[v] * 0.5;
        let vy0 = ys[v] - h[v] * 0.5;
        let vy1 = ys[v] + h[v] * 0.5;

        let x_ov = ux1.min(vx1) - ux0.max(vx0);
        let y_ov = uy1.min(vy1) - uy0.max(vy0);
        if x_ov > 4.0 {
            let mx = (ux1.min(vx1) + ux0.max(vx0)) * 0.5;
            let lo_y = uy1.min(vy1);
            let hi_y = uy0.max(vy0);
            if lo_y < hi_y {
                for k in 0..n {
                    if k == u || k == v {
                        continue;
                    }
                    let kx0 = xs[k] - w[k] * 0.5 - 6.0;
                    let kx1 = xs[k] + w[k] * 0.5 + 6.0;
                    let ky0 = ys[k] - h[k] * 0.5;
                    let ky1 = ys[k] + h[k] * 0.5;
                    if mx >= kx0 && mx <= kx1 && ky1 > lo_y && ky0 < hi_y {
                        occ += 1;
                    }
                }
            }
        } else if y_ov > 4.0 {
            let my = (uy1.min(vy1) + uy0.max(vy0)) * 0.5;
            let lo_x = ux1.min(vx1);
            let hi_x = ux0.max(vx0);
            if lo_x < hi_x {
                for k in 0..n {
                    if k == u || k == v {
                        continue;
                    }
                    let kx0 = xs[k] - w[k] * 0.5;
                    let kx1 = xs[k] + w[k] * 0.5;
                    let ky0 = ys[k] - h[k] * 0.5 - 6.0;
                    let ky1 = ys[k] + h[k] * 0.5 + 6.0;
                    if my >= ky0 && my <= ky1 && kx1 > lo_x && kx0 < hi_x {
                        occ += 1;
                    }
                }
            }
        }
    }
    occ
}

/// Bottom-up hierarchical compound packer for large nested graphs (`n > 24`, nested subgroups).
/// Packs every leaf-only subgroup into a crisp card grid with label-aware gutters and hub breathing,
/// packs nested compound groups with traffic-proportional inner corridors and affinity ordering, then
/// solves an optimal 2D macro layout for root domains with strong Gestalt inter-cluster separation.
/// Returns `(seeds_and_anchors, group_inner_gaps, root_corridor_gap)`.
fn compute_hierarchical_compound_seeds(
    graph: &GraphIR,
    w: &[f32],
    h: &[f32],
    node_degree: &[u16],
    read_rank: &[f32],
    label_sizes: &[(f32, f32)],
    zone_gap: f32,
) -> (Vec<((f32, f32), (f32, f32))>, Vec<f32>, f32) {
    let n = graph.leaves.len();
    let g = graph.groups.len();

    // Helper: map each leaf to its ancestor group chain (root-first)
    let mut leaf_ancestors: Vec<Vec<usize>> = vec![Vec::new(); n];
    for i in 0..n {
        let mut chain = Vec::new();
        let mut cur = graph.leaves[i].parent;
        while let Some(pg) = cur {
            chain.push(pg);
            cur = graph.groups[pg].parent;
        }
        chain.reverse();
        leaf_ancestors[i] = chain;
    }

    // Count cross-sibling traffic inside each group `gi` and between root groups
    let mut group_internal_cross = vec![0usize; g];
    let mut root_traffic: HashMap<(usize, usize), usize> = HashMap::new();
    let mut child_pair_traffic: HashMap<(Option<usize>, usize, usize), usize> = HashMap::new();

    for e in &graph.edges {
        if e.from == e.to {
            continue;
        }
        let au = &leaf_ancestors[e.from];
        let av = &leaf_ancestors[e.to];
        let mut lca_depth = 0usize;
        while lca_depth < au.len() && lca_depth < av.len() && au[lca_depth] == av[lca_depth] {
            lca_depth += 1;
        }
        if lca_depth == 0 {
            if let (Some(&ru), Some(&rv)) = (au.first(), av.first()) {
                if ru != rv {
                    let key = (ru.min(rv), ru.max(rv));
                    *root_traffic.entry(key).or_insert(0) += 1;
                }
            }
        } else {
            let lca_g = au[lca_depth - 1];
            let cu = au.get(lca_depth).copied();
            let cv = av.get(lca_depth).copied();
            if cu != cv {
                group_internal_cross[lca_g] += 1;
                if let (Some(a), Some(b)) = (cu, cv) {
                    let key = (Some(lca_g), a.min(b), a.max(b));
                    *child_pair_traffic.entry(key).or_insert(0) += 1;
                }
            }
        }
    }

    let mut group_inner_gaps = vec![(zone_gap * 1.15).max(82.0); g];
    for gi in 0..g {
        let t = group_internal_cross[gi] as f32;
        group_inner_gaps[gi] = zone_gap.max(82.0 + (t * 7.2).min(116.0));
    }

    // Per-group local leaf positions relative to group center (0, 0), and packed (width, height)
    let mut grp_leaf_offsets: Vec<Vec<(usize, f32, f32)>> = vec![Vec::new(); g];
    let mut grp_dims: Vec<(f32, f32)> = vec![(0.0, 0.0); g];
    struct CompoundMeta {
        dims: Vec<(f32, f32)>,
        aff: Vec<Vec<usize>>,
        block_offs: Vec<Vec<(usize, f32, f32)>>,
        target_rows: usize,
        gap: f32,
        inner_w: f32,
        inner_h: f32,
        y_shift: f32,
    }
    let mut compound_meta: Vec<Option<CompoundMeta>> = (0..g).map(|_| None).collect();

    // Helper: pack a slice of leaves into a balanced card grid -> (w, h, [(leaf_idx, lx, ly)])
    let pack_leaf_block = |leaves: &[usize], max_cols: usize| -> (f32, f32, Vec<(usize, f32, f32)>) {
        let k = leaves.len();
        if k == 0 {
            return (0.0, 0.0, Vec::new());
        }
        // Order connected internal chain neighbors adjacently, breaking ties by rank & degree
        let mut ordered = Vec::with_capacity(k);
        let mut used = vec![false; k];
        let mut order_seed: Vec<usize> = (0..k).collect();
        order_seed.sort_by(|&a, &b| {
            read_rank[leaves[a]]
                .partial_cmp(&read_rank[leaves[b]])
                .unwrap_or(Ordering::Equal)
                .then_with(|| node_degree[leaves[b]].cmp(&node_degree[leaves[a]]))
                .then_with(|| graph.leaves[leaves[a]].id.cmp(&graph.leaves[leaves[b]].id))
        });
        for start in order_seed {
            if used[start] {
                continue;
            }
            let mut cur = start;
            loop {
                used[cur] = true;
                ordered.push(leaves[cur]);
                let u = leaves[cur];
                let next = graph
                    .edges
                    .iter()
                    .find_map(|e| {
                        let cand = if e.from == u {
                            Some(e.to)
                        } else if e.to == u {
                            Some(e.from)
                        } else {
                            None
                        }?;
                        leaves.iter().position(|&x| x == cand).filter(|&pos| !used[pos])
                    });
                match next {
                    Some(np) => cur = np,
                    None => break,
                }
            }
        }

        let avg_deg: f32 = ordered.iter().map(|&li| node_degree[li] as f32).sum::<f32>() / k as f32;
        let mut max_lbl_w = 0.0f32;
        let mut max_lbl_h = 0.0f32;
        let mut has_labeled_internal = false;
        for (ei, e) in graph.edges.iter().enumerate() {
            if !e.label.is_empty()
                && e.from != e.to
                && leaves.contains(&e.from)
                && leaves.contains(&e.to)
            {
                has_labeled_internal = true;
                let (lw, lh) = label_sizes
                    .get(ei)
                    .copied()
                    .filter(|&(a, b)| a > 4.0 && b > 4.0)
                    .unwrap_or_else(|| crate::labels::default_label_dims(&e.label));
                max_lbl_w = max_lbl_w.max(lw);
                max_lbl_h = max_lbl_h.max(lh);
            }
        }
        let cols = if k <= 2 {
            k
        } else if k == 3 && avg_deg >= 4.0 {
            // High-degree 3-hub clusters fan out cleanly in a single wide row
            3
        } else {
            ((k as f32) * 0.92).sqrt().round().clamp(1.0, max_cols as f32) as usize
        };
        let rows = k.div_ceil(cols);

        // Label-aware intra-group gutters so pills sit inline on straight wires without dotted leaders.
        let max_deg = ordered.iter().map(|&li| node_degree[li]).max().unwrap_or(0);
        let is_hub_block = max_deg >= 5 || avg_deg >= 4.0;
        let gx = if has_labeled_internal {
            let base = (max_lbl_w + 42.0).clamp(110.0, 156.0);
            if is_hub_block { base.max(122.0) } else { base }
        } else if is_hub_block {
            96.0
        } else {
            66.0
        };
        let gy = if has_labeled_internal {
            let base = (max_lbl_h + 62.0).clamp(84.0, 108.0);
            if is_hub_block { base.max(92.0) } else { base }
        } else if is_hub_block {
            74.0
        } else {
            54.0
        };

        let mut col_w = vec![0.0f32; cols];
        let mut row_h = vec![0.0f32; rows];
        for (idx, &li) in ordered.iter().enumerate() {
            let r = idx / cols;
            let c = idx % cols;
            let hb_x = if node_degree[li] >= 5 { 22.0 } else { 0.0 };
            let hb_y = if node_degree[li] >= 5 { 18.0 } else { 0.0 };
            col_w[c] = col_w[c].max(w[li] + hb_x);
            row_h[r] = row_h[r].max(h[li] + hb_y);
        }

        let total_w: f32 = col_w.iter().sum::<f32>() + gx * (cols.saturating_sub(1) as f32);
        let total_h: f32 = row_h.iter().sum::<f32>() + gy * (rows.saturating_sub(1) as f32);

        let mut col_cx = vec![0.0f32; cols];
        let mut acc_x = -total_w * 0.5;
        for c in 0..cols {
            col_cx[c] = acc_x + col_w[c] * 0.5;
            acc_x += col_w[c] + gx;
        }
        let mut row_cy = vec![0.0f32; rows];
        let mut acc_y = -total_h * 0.5;
        for r in 0..rows {
            row_cy[r] = acc_y + row_h[r] * 0.5;
            acc_y += row_h[r] + gy;
        }

        let mut offs = Vec::with_capacity(k);
        for (idx, &li) in ordered.iter().enumerate() {
            let r = idx / cols;
            let c = idx % cols;
            offs.push((li, col_cx[c], row_cy[r]));
        }
        (total_w, total_h, offs)
    };

    // Pack every group bottom-up (groups are ordered deepest-first in GraphIR)
    for gi in 0..g {
        let grp = &graph.groups[gi];
        let has_hub = grp.all_leaves.iter().any(|&li| node_degree[li] >= 5);
        let (pad_x, pad_top, pad_bottom) = if grp.depth == 0 {
            if has_hub {
                (44.0f32, 66.0f32, 42.0f32)
            } else {
                (40.0f32, 64.0f32, 38.0f32)
            }
        } else if has_hub {
            (36.0f32, 58.0f32, 38.0f32)
        } else {
            (30.0f32, 54.0f32, 32.0f32)
        };

        let (inner_w, inner_h, mut offs) = if grp.child_groups.is_empty() {
            pack_leaf_block(&grp.child_leaves, 3)
        } else {
            // Compound group: pack each child_group + direct child_leaves block into balanced 2D shelves
            struct ChildBlock {
                tag: Option<usize>, // Some(cg) for child group, None for direct leaves
                w: f32,
                h: f32,
                deg: usize,
                offs: Vec<(usize, f32, f32)>,
            }
            let mut blocks: Vec<ChildBlock> = Vec::new();
            for &cg in &grp.child_groups {
                let (bw, bh) = grp_dims[cg];
                if bw <= 0.0 {
                    continue;
                }
                let deg: usize = graph.groups[cg]
                    .all_leaves
                    .iter()
                    .map(|&l| node_degree[l] as usize)
                    .sum();
                blocks.push(ChildBlock {
                    tag: Some(cg),
                    w: bw,
                    h: bh,
                    deg,
                    offs: grp_leaf_offsets[cg].clone(),
                });
            }
            if !grp.child_leaves.is_empty() {
                let (lw, lh, loffs) = pack_leaf_block(&grp.child_leaves, 2);
                let deg: usize = grp.child_leaves.iter().map(|&l| node_degree[l] as usize).sum();
                blocks.push(ChildBlock {
                    tag: None,
                    w: lw,
                    h: lh,
                    deg,
                    offs: loffs,
                });
            }

            let gap = group_inner_gaps[gi];
            let b_cnt = blocks.len();
            if b_cnt == 1 {
                let b = blocks.pop().unwrap();
                (b.w, b.h, b.offs)
            } else {
                // Sort highest-traffic hub block to the middle/bottom-center so callers surround it
                blocks.sort_by(|a, b| b.deg.cmp(&a.deg));
                let target_rows = if b_cnt <= 2 {
                    let side_w = blocks[0].w + blocks[1].w + gap;
                    let side_h = blocks[0].h.max(blocks[1].h);
                    let stack_w = blocks[0].w.max(blocks[1].w);
                    let stack_h = blocks[0].h + blocks[1].h + gap;
                    let side_ar = (side_w / side_h.max(1.0) - 1.25).abs();
                    let stack_ar = (stack_w / stack_h.max(1.0) - 1.25).abs();
                    if stack_ar < side_ar { 2 } else { 1 }
                } else if b_cnt >= 5 {
                    3
                } else {
                    2
                };

                // Build pairwise affinity matrix between these child blocks
                let mut b_aff = vec![vec![0usize; b_cnt]; b_cnt];
                for i in 0..b_cnt {
                    for j in (i + 1)..b_cnt {
                        let w_edge = match (blocks[i].tag, blocks[j].tag) {
                            (Some(ga), Some(gb)) => child_pair_traffic
                                .get(&(Some(gi), ga.min(gb), ga.max(gb)))
                                .copied()
                                .unwrap_or(0),
                            _ => {
                                // Count direct edges between leaf sets
                                let mut c = 0usize;
                                for e in &graph.edges {
                                    let in_i = blocks[i].offs.iter().any(|&(l, _, _)| l == e.from || l == e.to);
                                    let in_j = blocks[j].offs.iter().any(|&(l, _, _)| l == e.from || l == e.to);
                                    if in_i && in_j {
                                        c += 1;
                                    }
                                }
                                c
                            }
                        };
                        b_aff[i][j] = w_edge;
                        b_aff[j][i] = w_edge;
                    }
                }

                let dims: Vec<(f32, f32)> = blocks.iter().map(|b| (b.w, b.h)).collect();
                let (positions, tw, th) = solve_affinity_shelf_layout(
                    &dims,
                    &b_aff,
                    None,
                    target_rows,
                    gap,
                    gap,
                    1.18,
                    None,
                );
                let block_offs: Vec<Vec<(usize, f32, f32)>> =
                    blocks.iter().map(|b| b.offs.clone()).collect();
                let mut combined = Vec::new();
                for (bi, b) in blocks.into_iter().enumerate() {
                    let (bx, by) = positions[bi];
                    for (li, lx, ly) in b.offs {
                        combined.push((li, bx + lx, by + ly));
                    }
                }
                compound_meta[gi] = Some(CompoundMeta {
                    dims,
                    aff: b_aff,
                    block_offs,
                    target_rows,
                    gap,
                    inner_w: tw,
                    inner_h: th,
                    y_shift: (pad_top - pad_bottom) * 0.5,
                });
                (tw, th, combined)
            }
        };

        let title_chars = if !grp.stereotype.is_empty() {
            grp.stereotype.chars().count() + 3 + grp.label.chars().count()
        } else {
            grp.label.chars().count()
        };
        let title_w = if grp.depth == 0 {
            (title_chars as f32) * 10.6 + 52.0
        } else {
            (title_chars as f32) * 8.6 + 44.0
        };
        let total_w = (inner_w + pad_x * 2.0).max(title_w);
        let total_h = inner_h + pad_top + pad_bottom;
        // Shift leaf offsets slightly down by `(pad_top - pad_bottom) * 0.5` so group bbox is centered at (0, 0)
        let y_shift = (pad_top - pad_bottom) * 0.5;
        for (_, _, ly) in &mut offs {
            *ly += y_shift;
        }
        grp_dims[gi] = (total_w, total_h);
        grp_leaf_offsets[gi] = offs;
    }

    // Macro placement of all root groups (and any root leaves)
    struct RootBlock {
        rg: Option<usize>,
        w: f32,
        h: f32,
        offs: Vec<(usize, f32, f32)>,
    }
    let mut roots: Vec<RootBlock> = Vec::new();
    for &rg in &graph.root_groups {
        let (rw, rh) = grp_dims[rg];
        if rw > 0.0 {
            roots.push(RootBlock {
                rg: Some(rg),
                w: rw,
                h: rh,
                offs: grp_leaf_offsets[rg].clone(),
            });
        }
    }
    if !graph.root_leaves.is_empty() {
        let (lw, lh, loffs) = pack_leaf_block(&graph.root_leaves, 2);
        roots.push(RootBlock {
            rg: None,
            w: lw + 24.0,
            h: lh + 24.0,
            offs: loffs,
        });
    }

    let r_cnt = roots.len().max(1);
    let mut r_aff = vec![vec![0usize; r_cnt]; r_cnt];
    for i in 0..roots.len() {
        for j in (i + 1)..roots.len() {
            let t = match (roots[i].rg, roots[j].rg) {
                (Some(ga), Some(gb)) => root_traffic
                    .get(&(ga.min(gb), ga.max(gb)))
                    .copied()
                    .unwrap_or(0),
                _ => 1,
            };
            r_aff[i][j] = t;
            r_aff[j][i] = t;
        }
    }

    // Strong Gestalt inter-cluster highway separation (~1.4-1.7x intra-group gutters).
    let busiest_seam = r_aff
        .iter()
        .flat_map(|row| row.iter())
        .copied()
        .max()
        .unwrap_or(0) as f32;
    let seam_gap = (126.0 + busiest_seam * 11.5).clamp(138.0, 212.0);
    let macro_gap_x = zone_gap.max(seam_gap + 14.0);
    let macro_gap_y = zone_gap.max(seam_gap - 4.0);
    let root_corridor_gap = macro_gap_x.min(macro_gap_y);

    let r_dims: Vec<(f32, f32)> = roots.iter().map(|r| (r.w, r.h)).collect();
    let best_rows = if r_cnt <= 2 {
        1
    } else if r_cnt <= 6 {
        2
    } else {
        3
    };
    let (r_pos, _, _) = solve_affinity_shelf_layout(
        &r_dims,
        &r_aff,
        None,
        best_rows,
        macro_gap_x,
        macro_gap_y,
        1.55,
        None,
    );

    let mut out = vec![((0.0f32, 0.0f32), (0.0f32, 0.0f32)); n];
    for (ri, rb) in roots.into_iter().enumerate() {
        let (rx, ry) = r_pos[ri];
        for (li, lx, ly) in rb.offs {
            let px = rx + lx;
            let py = ry + ly;
            out[li] = ((px, py), (px, py));
        }
    }

    // Top-down external-aware compound child re-orientation:
    // Now that macro root domains are positioned, re-orient each compound group's child blocks
    // within its exact reserved box so child subgroups face the external domains they connect to!
    for gi in (0..g).rev() {
        let Some(meta) = &compound_meta[gi] else { continue };
        let b_cnt = meta.dims.len();
        if b_cnt < 2 || b_cnt > 6 {
            continue;
        }
        let all_leaves = &graph.groups[gi].all_leaves;
        if all_leaves.is_empty() {
            continue;
        }
        let mut min_x = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        for &li in all_leaves {
            let (px, py) = out[li].0;
            min_x = min_x.min(px - w[li] * 0.5);
            max_x = max_x.max(px + w[li] * 0.5);
            min_y = min_y.min(py - h[li] * 0.5);
            max_y = max_y.max(py + h[li] * 0.5);
        }
        let gcx = (min_x + max_x) * 0.5;
        let gcy = (min_y + max_y) * 0.5;

        let mut in_group = vec![false; n];
        for &li in all_leaves {
            in_group[li] = true;
        }
        let mut leaf_block = vec![usize::MAX; n];
        for (bi, offs) in meta.block_offs.iter().enumerate() {
            for &(li, _, _) in offs {
                leaf_block[li] = bi;
            }
        }
        let mut ext_pulls: Vec<Vec<(f32, f32)>> = vec![Vec::new(); b_cnt];
        for e in &graph.edges {
            if e.from == e.to {
                continue;
            }
            if in_group[e.from] && !in_group[e.to] {
                let bi = leaf_block[e.from];
                if bi < b_cnt {
                    let (ex, ey) = out[e.to].0;
                    ext_pulls[bi].push((ex - gcx, ey - gcy));
                }
            } else if in_group[e.to] && !in_group[e.from] {
                let bi = leaf_block[e.to];
                if bi < b_cnt {
                    let (ex, ey) = out[e.from].0;
                    ext_pulls[bi].push((ex - gcx, ey - gcy));
                }
            }
        }
        if ext_pulls.iter().all(|v| v.is_empty()) {
            continue;
        }
        let (new_pos, nw, nh) = solve_affinity_shelf_layout(
            &meta.dims,
            &meta.aff,
            Some(&ext_pulls),
            meta.target_rows,
            meta.gap,
            meta.gap,
            1.18,
            Some((meta.inner_w + 4.0, meta.inner_h + 4.0)),
        );
        if nw > 0.0 && nw <= meta.inner_w + 4.5 && nh <= meta.inner_h + 4.5 {
            // Re-center inside the group's inner content area (preserving y_shift already folded into gcy!)
            let _ = meta.y_shift;
            for (bi, offs) in meta.block_offs.iter().enumerate() {
                let (bx, by) = new_pos[bi];
                for &(li, lx, ly) in offs {
                    let px = gcx + bx + lx;
                    let py = gcy + by + ly;
                    out[li] = ((px, py), (px, py));
                }
            }
        }
    }

    // Within-group mirror & barycenter/crossing-minimizing grid-slot pass:
    // Include ALL non-self edges (compound graphs render every edge orthogonally — never ignore
    // cycle-breaker back_edges/residuals!) so mirror & swap passes untangle every real wire!
    let mut active_edges: Vec<(usize, usize)> = graph
        .edges
        .iter()
        .filter(|e| e.from != e.to)
        .map(|e| (e.from, e.to))
        .collect();
    if active_edges.len() >= 2 {
        let mut xs: Vec<f32> = out.iter().map(|p| p.0.0).collect();
        let mut ys: Vec<f32> = out.iter().map(|p| p.0.1).collect();
        for _ in 0..5 {
            let mut improved = false;
            // Whole-group horizontal & vertical mirror probes (for both compound & leaf groups;
            // preserves exact bounding boxes with zero overlap!)
            for grp in &graph.groups {
                let leaves = &grp.all_leaves;
                if leaves.len() < 2 {
                    continue;
                }
                let mut min_x = f32::INFINITY;
                let mut max_x = f32::NEG_INFINITY;
                let mut min_y = f32::INFINITY;
                let mut max_y = f32::NEG_INFINITY;
                for &u in leaves {
                    min_x = min_x.min(xs[u] - w[u] * 0.5);
                    max_x = max_x.max(xs[u] + w[u] * 0.5);
                    min_y = min_y.min(ys[u] - h[u] * 0.5);
                    max_y = max_y.max(ys[u] + h[u] * 0.5);
                }
                let cx = (min_x + max_x) * 0.5;
                let cy = (min_y + max_y) * 0.5;
                // Horizontal flip
                let (c0, w0) = eval_crossing_cost(graph, &xs, &ys, &active_edges);
                let o0 = count_sight_occlusions(&xs, &ys, w, h, &active_edges);
                for &u in leaves {
                    xs[u] = 2.0 * cx - xs[u];
                }
                let (c1, w1) = eval_crossing_cost(graph, &xs, &ys, &active_edges);
                let o1 = count_sight_occlusions(&xs, &ys, w, h, &active_edges);
                if (c1, o1) < (c0, o0) || ((c1, o1) == (c0, o0) && w1 < w0 - 2.0) {
                    improved = true;
                } else {
                    for &u in leaves {
                        xs[u] = 2.0 * cx - xs[u];
                    }
                }
                // Vertical flip
                let (c0, w0) = eval_crossing_cost(graph, &xs, &ys, &active_edges);
                let o0 = count_sight_occlusions(&xs, &ys, w, h, &active_edges);
                for &u in leaves {
                    ys[u] = 2.0 * cy - ys[u];
                }
                let (c1, w1) = eval_crossing_cost(graph, &xs, &ys, &active_edges);
                let o1 = count_sight_occlusions(&xs, &ys, w, h, &active_edges);
                if (c1, o1) < (c0, o0) || ((c1, o1) == (c0, o0) && w1 < w0 - 2.0) {
                    improved = true;
                } else {
                    for &u in leaves {
                        ys[u] = 2.0 * cy - ys[u];
                    }
                }
            }
            for grp in &graph.groups {
                let leaves = &grp.child_leaves;
                if leaves.len() < 2 {
                    continue;
                }
                for a_i in 0..leaves.len() {
                    let u = leaves[a_i];
                    for b_i in (a_i + 1)..leaves.len() {
                        let v = leaves[b_i];
                        let (c0, w0) = eval_crossing_cost(graph, &xs, &ys, &active_edges);
                        let o0 = count_sight_occlusions(&xs, &ys, w, h, &active_edges);
                        xs.swap(u, v);
                        ys.swap(u, v);
                        let (c1, w1) = eval_crossing_cost(graph, &xs, &ys, &active_edges);
                        let o1 = count_sight_occlusions(&xs, &ys, w, h, &active_edges);
                        if (c1, o1) < (c0, o0) || ((c1, o1) == (c0, o0) && w1 < w0 - 2.0) {
                            improved = true;
                        } else {
                            xs.swap(u, v);
                            ys.swap(u, v);
                        }
                    }
                }
            }
            if !improved {
                break;
            }
        }
        // Post-swap Blocker Escape pass: relocate low-degree obstacle leaves (`deg <= 3`) sitting
        // directly across another edge's sight corridor to a clear peripheral slot beside their group
        // if it strictly improves `(crossings, sight_occlusions)` without overlapping siblings/roots.
        if n >= 12 {
            let mut cur_c = eval_crossing_cost(graph, &xs, &ys, &active_edges).0;
            let mut cur_o = count_sight_occlusions(&xs, &ys, w, h, &active_edges);
            let root_of_leaf = |li: usize| -> Option<usize> {
                let mut cur = graph.leaves[li].parent;
                let mut last = cur;
                while let Some(pg) = cur {
                    last = Some(pg);
                    cur = graph.groups[pg].parent;
                }
                last
            };
            let bounds_of_leaves = |leaves: &[usize], cxs: &[f32], cys: &[f32]| -> Rect {
                let mut x0 = f32::INFINITY;
                let mut y0 = f32::INFINITY;
                let mut x1 = f32::NEG_INFINITY;
                let mut y1 = f32::NEG_INFINITY;
                for &li in leaves {
                    x0 = x0.min(cxs[li] - w[li] * 0.5);
                    y0 = y0.min(cys[li] - h[li] * 0.5);
                    x1 = x1.max(cxs[li] + w[li] * 0.5);
                    y1 = y1.max(cys[li] + h[li] * 0.5);
                }
                Rect::new(x0, y0, x1, y1)
            };
            if cur_o > 0 {
                let min_gx = 52.0f32;
                let min_gy = 44.0f32;
                for li in 0..n {
                    if node_degree[li] > 3 {
                        continue;
                    }
                    let Some(pg) = graph.leaves[li].parent else { continue };
                    let my_root = root_of_leaf(li);
                    let orig_x = xs[li];
                    let orig_y = ys[li];
                    let mut best_cand: Option<(usize, usize, f32, f32)> = None;
                    let step_x = w[li] + 104.0;
                    let step_y = h[li] + 76.0;
                    let shifts = [
                        (step_x, 0.0),
                        (-step_x, 0.0),
                        (0.0, step_y),
                        (0.0, -step_y),
                    ];
                    for (dx, dy) in shifts {
                        let nx = orig_x + dx;
                        let ny = orig_y + dy;
                        let mut blocked = false;
                        for k in 0..n {
                            if k == li {
                                continue;
                            }
                            let req_x = (w[li] + w[k]) * 0.5 + min_gx;
                            let req_y = (h[li] + h[k]) * 0.5 + min_gy;
                            if (nx - xs[k]).abs() < req_x && (ny - ys[k]).abs() < req_y {
                                blocked = true;
                                break;
                            }
                        }
                        if blocked {
                            continue;
                        }
                        // Ensure shifted leaf doesn't intrude into any sibling child_group bbox.
                        let lr = Rect::from_center(nx, ny, w[li] + 24.0, h[li] + 24.0);
                        for &cg in &graph.groups[pg].child_groups {
                            let cb = bounds_of_leaves(&graph.groups[cg].all_leaves, &xs, &ys);
                            if cb.width() > 0.0 && lr.intersects(&cb.expand(24.0, 24.0)) {
                                blocked = true;
                                break;
                            }
                        }
                        if blocked {
                            continue;
                        }
                        xs[li] = nx;
                        ys[li] = ny;
                        // Ensure parent root bbox stays clear of other root groups & aspect stays <= 2.15.
                        if let Some(mr) = my_root {
                            let mb = bounds_of_leaves(&graph.groups[mr].all_leaves, &xs, &ys).expand(46.0, 64.0);
                            for &or in &graph.root_groups {
                                if or == mr {
                                    continue;
                                }
                                let ob = bounds_of_leaves(&graph.groups[or].all_leaves, &xs, &ys).expand(46.0, 64.0);
                                if mb.intersects(&ob) {
                                    blocked = true;
                                    break;
                                }
                            }
                        }
                        if !blocked {
                            let all_b = bounds_of_leaves(&(0..n).collect::<Vec<_>>(), &xs, &ys);
                            let ar = all_b.width().max(1.0) / all_b.height().max(1.0);
                            let ar_sym = ar.max(1.0 / ar.max(0.01));
                            if ar_sym <= 2.15 {
                                let nc = eval_crossing_cost(graph, &xs, &ys, &active_edges).0;
                                let no = count_sight_occlusions(&xs, &ys, w, h, &active_edges);
                                if (nc, no) < (cur_c, cur_o) {
                                    let better = best_cand.map_or(true, |(bc, bo, _, _)| (nc, no) < (bc, bo));
                                    if better {
                                        best_cand = Some((nc, no, nx, ny));
                                    }
                                }
                            }
                        }
                        xs[li] = orig_x;
                        ys[li] = orig_y;
                    }
                    if let Some((bc, bo, bx, by)) = best_cand {
                        xs[li] = bx;
                        ys[li] = by;
                        cur_c = bc;
                        cur_o = bo;
                    }
                }
            }
        }
        // Cold post-pack lane-alignment pass: shift unblocked leaf nodes onto shared X or Y axes
        // with their strongest connected partner (turns 2-bend Z-jogs into 0-bend straight lines
        // and 4-bend detours into 1-2 bend L-shapes) strictly inside their parent group bounds
        // without introducing overlaps or crossings.
        if n >= 12 {
            let mut adj: Vec<Vec<usize>> = vec![Vec::new(); n];
            for &(u, v) in &active_edges {
                adj[u].push(v);
                adj[v].push(u);
            }
            // Compute each group's initial inner box so shifted leaves never blow up group borders.
            let mut grp_bounds: Vec<Rect> = vec![Rect::new(0.0, 0.0, 0.0, 0.0); g];
            for gi in 0..g {
                let mut gx0 = f32::INFINITY;
                let mut gy0 = f32::INFINITY;
                let mut gx1 = f32::NEG_INFINITY;
                let mut gy1 = f32::NEG_INFINITY;
                for &li in &graph.groups[gi].all_leaves {
                    gx0 = gx0.min(xs[li] - w[li] * 0.5);
                    gy0 = gy0.min(ys[li] - h[li] * 0.5);
                    gx1 = gx1.max(xs[li] + w[li] * 0.5);
                    gy1 = gy1.max(ys[li] + h[li] * 0.5);
                }
                if gx0.is_finite() {
                    grp_bounds[gi] = Rect::new(gx0 - 18.0, gy0 - 12.0, gx1 + 18.0, gy1 + 12.0);
                }
            }
            let min_gap_x = 42.0f32;
            let min_gap_y = 32.0f32;
            let is_clear = |li: usize, nx: f32, ny: f32, cur_xs: &[f32], cur_ys: &[f32]| -> bool {
                if let Some(pg) = graph.leaves[li].parent {
                    let gb = grp_bounds[pg];
                    if nx - w[li] * 0.5 < gb.min_x
                        || nx + w[li] * 0.5 > gb.max_x
                        || ny - h[li] * 0.5 < gb.min_y
                        || ny + h[li] * 0.5 > gb.max_y
                    {
                        return false;
                    }
                }
                for k in 0..n {
                    if k == li {
                        continue;
                    }
                    let req_x = (w[li] + w[k]) * 0.5 + min_gap_x;
                    let req_y = (h[li] + h[k]) * 0.5 + min_gap_y;
                    if (nx - cur_xs[k]).abs() < req_x && (ny - cur_ys[k]).abs() < req_y {
                        return false;
                    }
                }
                true
            };
            let (mut base_c, _) = eval_crossing_cost(graph, &xs, &ys, &active_edges);
            // Process lower-degree leaves first so hubs act as stable alignment anchors.
            let mut align_order: Vec<usize> = (0..n).collect();
            align_order.sort_by_key(|&i| (node_degree[i], i));
            for _ in 0..2 {
                let mut any_aligned = false;
                for &li in &align_order {
                    if adj[li].is_empty() {
                        continue;
                    }
                    // Score candidate X and Y snaps from neighbors within lane-snap reach (<= 72 px).
                    let mut best_dx = 0.0f32;
                    let mut best_dy = 0.0f32;
                    let mut best_gain = 0usize;
                    let orig_x = xs[li];
                    let orig_y = ys[li];

                    for &nb in &adj[li] {
                        let dx = xs[nb] - orig_x;
                        if dx.abs() >= 4.0 && dx.abs() <= 72.0 {
                            let tx = xs[nb];
                            if is_clear(li, tx, orig_y, &xs, &ys) {
                                xs[li] = tx;
                                let (nc, _) = eval_crossing_cost(graph, &xs, &ys, &active_edges);
                                xs[li] = orig_x;
                                if nc <= base_c {
                                    let gain = adj[li].iter().filter(|&&p| (xs[p] - tx).abs() < 3.0).count();
                                    if gain > best_gain {
                                        best_gain = gain;
                                        best_dx = dx;
                                        best_dy = 0.0;
                                    }
                                }
                            }
                        }
                        let dy = ys[nb] - orig_y;
                        if dy.abs() >= 4.0 && dy.abs() <= 56.0 {
                            let ty = ys[nb];
                            if is_clear(li, orig_x, ty, &xs, &ys) {
                                ys[li] = ty;
                                let (nc, _) = eval_crossing_cost(graph, &xs, &ys, &active_edges);
                                ys[li] = orig_y;
                                if nc <= base_c {
                                    let gain = adj[li].iter().filter(|&&p| (ys[p] - ty).abs() < 3.0).count();
                                    if gain > best_gain {
                                        best_gain = gain;
                                        best_dx = 0.0;
                                        best_dy = dy;
                                    }
                                }
                            }
                        }
                    }
                    if best_gain > 0 {
                        xs[li] += best_dx;
                        ys[li] += best_dy;
                        let (nc, _) = eval_crossing_cost(graph, &xs, &ys, &active_edges);
                        base_c = nc;
                        any_aligned = true;
                    }
                }
                if !any_aligned {
                    break;
                }
            }
        }

        for i in 0..n {
            out[i] = ((xs[i], ys[i]), (xs[i], ys[i]));
        }
    }
    active_edges.clear();

    (out, group_inner_gaps, root_corridor_gap)
}

/// Arrange `k` unequal-sized rectangular blocks into `num_rows` balanced horizontal shelves,
/// optimizing block order via exact permutation search (`k <= 6`) or greedy+2-opt (`k > 6`)
/// to minimize weighted inter-block wire distance, aspect-ratio deviation, and row-width dead voids.
#[allow(clippy::too_many_arguments)]
fn solve_affinity_shelf_layout(
    dims: &[(f32, f32)],
    aff: &[Vec<usize>],
    ext_pulls: Option<&[Vec<(f32, f32)>]>,
    num_rows: usize,
    gap_x: f32,
    gap_y: f32,
    target_aspect: f32,
    max_dims: Option<(f32, f32)>,
) -> (Vec<(f32, f32)>, f32, f32) {
    let k = dims.len();
    if k == 0 {
        return (Vec::new(), 0.0, 0.0);
    }
    if k == 1 {
        return (vec![(0.0, 0.0)], dims[0].0, dims[0].1);
    }
    let nr = num_rows.clamp(1, k);

    let eval_order = |order: &[usize], split: &[usize]| -> (f32, Vec<(f32, f32)>, f32, f32) {
        let mut row_w = vec![0.0f32; split.len()];
        let mut row_h = vec![0.0f32; split.len()];
        let mut cursor = 0usize;
        for (ri, &cnt) in split.iter().enumerate() {
            for c in 0..cnt {
                let bi = order[cursor + c];
                row_w[ri] += dims[bi].0 + if c > 0 { gap_x } else { 0.0 };
                row_h[ri] = row_h[ri].max(dims[bi].1);
            }
            cursor += cnt;
        }
        let total_w = row_w.iter().copied().fold(0.0f32, f32::max);
        let total_h: f32 = row_h.iter().sum::<f32>() + gap_y * (split.len().saturating_sub(1) as f32);
        if let Some((mw, mh)) = max_dims {
            if total_w > mw || total_h > mh {
                return (f32::INFINITY, Vec::new(), total_w, total_h);
            }
        }

        let mut pos = vec![(0.0f32, 0.0f32); k];
        let mut cur_y = -total_h * 0.5;
        cursor = 0;
        for (ri, &cnt) in split.iter().enumerate() {
            // Center each row horizontally so narrow rows never leave lopsided corners
            let mut cur_x = -row_w[ri] * 0.5;
            let cy = cur_y + row_h[ri] * 0.5;
            for c in 0..cnt {
                let bi = order[cursor + c];
                pos[bi] = (cur_x + dims[bi].0 * 0.5, cy);
                cur_x += dims[bi].0 + gap_x;
            }
            cur_y += row_h[ri] + gap_y;
            cursor += cnt;
        }

        let mut wire_cost = 0.0f32;
        let mut active_pairs: Vec<(usize, usize, f32)> = Vec::new();
        for i in 0..k {
            for j in (i + 1)..k {
                let w_e = aff[i][j] as f32;
                if w_e > 0.0 {
                    let dist = (pos[i].0 - pos[j].0).abs() + (pos[i].1 - pos[j].1).abs();
                    wire_cost += w_e * dist;
                    active_pairs.push((i, j, w_e));
                }
            }
        }
        // External directional pull & external-vs-external crossing penalty (for top-down pass!)
        let mut ext_cost = 0.0f32;
        if let Some(pulls) = ext_pulls {
            let mut ext_segs: Vec<(usize, f32, f32)> = Vec::new();
            for bi in 0..k {
                for &(tx, ty) in &pulls[bi] {
                    ext_cost += ((pos[bi].0 - tx).abs() + (pos[bi].1 - ty).abs()) * 1.25;
                    ext_segs.push((bi, tx, ty));
                }
            }
            for ai in 0..ext_segs.len() {
                let (b1, tx1, ty1) = ext_segs[ai];
                for &(b2, tx2, ty2) in &ext_segs[(ai + 1)..] {
                    if b1 == b2 {
                        continue;
                    }
                    if strict_segments_cross(
                        pos[b1].0, pos[b1].1, tx1, ty1,
                        pos[b2].0, pos[b2].1, tx2, ty2,
                    ) {
                        ext_cost += 340.0;
                    }
                }
            }
        }
        // Penalize macro crossings between block-to-block affinity edges!
        let mut cross_pen = 0.0f32;
        for ai in 0..active_pairs.len() {
            let (u1, v1, w1) = active_pairs[ai];
            for &(u2, v2, w2) in &active_pairs[(ai + 1)..] {
                if u1 == u2 || u1 == v2 || v1 == u2 || v1 == v2 {
                    continue;
                }
                if strict_segments_cross(
                    pos[u1].0, pos[u1].1, pos[v1].0, pos[v1].1,
                    pos[u2].0, pos[u2].1, pos[v2].0, pos[v2].1,
                ) {
                    cross_pen += (w1.min(w2)) * 420.0;
                }
            }
        }
        let aspect = total_w / total_h.max(1.0);
        let aspect_pen = (aspect - target_aspect).abs() * 2600.0;
        let min_rw = row_w.iter().copied().fold(f32::INFINITY, f32::min);
        let void_pen = (total_w - min_rw).max(0.0) * 9.5;
        // Penalize pairing very tall and very short blocks in the same row (eliminates dead voids!)
        let mut h_void = 0.0f32;
        let mut c2 = 0usize;
        for (ri, &cnt) in split.iter().enumerate() {
            for c in 0..cnt {
                let bi = order[c2 + c];
                h_void += (row_h[ri] - dims[bi].1).max(0.0) * (dims[bi].0 / total_w.max(1.0));
            }
            c2 += cnt;
        }
        let area_pen = (total_w * total_h).sqrt() * 2.2;
        (wire_cost + ext_cost + cross_pen + aspect_pen + void_pen + h_void * 7.5 + area_pen, pos, total_w, total_h)
    };

    // Candidate row-count splits: for k in 4..=6 explore BOTH 2-row and 3-row balanced shelves
    // so compound groups never leave a 500x400px empty corner!
    let mut splits: Vec<Vec<usize>> = Vec::new();
    if nr == 1 {
        splits.push(vec![k]);
    } else if k <= 6 {
        let lo = (k / 2).max(1);
        let hi = k - lo;
        splits.push(vec![lo, hi]);
        if lo != hi {
            splits.push(vec![hi, lo]);
        }
        if k >= 5 && lo > 1 {
            splits.push(vec![lo - 1, hi + 1]);
            splits.push(vec![hi + 1, lo - 1]);
        }
        if k == 5 {
            splits.push(vec![2, 2, 1]);
            splits.push(vec![2, 1, 2]);
            splits.push(vec![1, 2, 2]);
        } else if k == 6 {
            splits.push(vec![2, 2, 2]);
        }
    } else {
        let base = k / nr;
        let rem = k % nr;
        let mut s = vec![base; nr];
        for i in 0..rem {
            s[i] += 1;
        }
        splits.push(s);
    }

    let mut best_cost = f32::INFINITY;
    let mut best_res = (vec![(0.0f32, 0.0f32); k], 0.0f32, 0.0f32);

    if k <= 6 {
        // Exact permutation search (<= 720 permutations -> < 0.1 ms)
        let mut perm: Vec<usize> = (0..k).collect();
        fn next_perm(a: &mut [usize]) -> bool {
            let n = a.len();
            if n < 2 {
                return false;
            }
            let mut i = n - 2;
            while a[i] >= a[i + 1] {
                if i == 0 {
                    return false;
                }
                i -= 1;
            }
            let mut j = n - 1;
            while a[j] <= a[i] {
                j -= 1;
            }
            a.swap(i, j);
            a[i + 1..].reverse();
            true
        }
        loop {
            for split in &splits {
                let (c, pos, tw, th) = eval_order(&perm, split);
                if c < best_cost {
                    best_cost = c;
                    best_res = (pos, tw, th);
                }
            }
            if !next_perm(&mut perm) {
                break;
            }
        }
    } else {
        // 2-opt swap hill climbing for k > 6
        let mut order: Vec<usize> = (0..k).collect();
        for split in &splits {
            let (mut cur_c, mut cur_pos, mut cur_tw, mut cur_th) = eval_order(&order, split);
            for _ in 0..8 {
                let mut improved = false;
                for i in 0..k {
                    for j in (i + 1)..k {
                        order.swap(i, j);
                        let (nc, npos, ntw, nth) = eval_order(&order, split);
                        if nc + 1e-3 < cur_c {
                            cur_c = nc;
                            cur_pos = npos;
                            cur_tw = ntw;
                            cur_th = nth;
                            improved = true;
                        } else {
                            order.swap(i, j);
                        }
                    }
                }
                if !improved {
                    break;
                }
            }
            if cur_c < best_cost {
                best_cost = cur_c;
                best_res = (cur_pos, cur_tw, cur_th);
            }
        }
    }
    best_res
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
