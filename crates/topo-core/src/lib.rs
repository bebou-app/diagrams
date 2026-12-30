//! Pure-Rust core engine for Bebou Diagrams.
//!
//! Includes D2/Mermaid parsers, compound force-directed layout, obstacle-aware
//! edge routing, label repulsion, themes, semantic colors, official & custom icons,
//! deterministic sketch geometry, `@bebou` tag synchronization, and camera math.

pub mod bebou_tags;
pub mod camera;
pub mod cognitive;
pub mod d2;
pub mod engine;
pub mod fonts;
pub mod icons;
pub mod ir;
pub mod labels;
pub mod layout;
pub mod mermaid;
pub mod official_icons;
pub mod pdf;
pub mod quadtree;
pub mod render;
pub mod router;
pub mod scene;
pub mod semantics;
pub mod sketch;
pub mod svg;
pub mod themes;

#[cfg(test)]
mod tests;

use std::collections::HashMap;

use crate::d2::parse_d2;
use crate::ir::{FlowAxis, GraphIR, LayoutConfig, NodeCardStyle, RoutingMode};
use crate::labels::{LabelPlacement, solve_labels};
use crate::layout::LayoutState;
use crate::mermaid::{is_mermaid_source, parse_mermaid};
use crate::router::{RoutedEdge, RoutingMemory, route_all_edges};

/// Auto-detect D2 or Mermaid source and emit a unified `GraphIR`.
pub fn parse_source(source: &str) -> GraphIR {
    if is_mermaid_source(source) {
        parse_mermaid(source)
    } else {
        parse_d2(source)
    }
}

/// Pure-Rust stateful layout, routing, and label repulsion engine.
pub struct TopoEngine {
    graph: GraphIR,
    cfg: LayoutConfig,
    layout: LayoutState,
    routed: Vec<RoutedEdge>,
    routing_mem: RoutingMemory,
    labels: Vec<LabelPlacement>,
    label_order: Vec<usize>,
    custom_label_sizes: Vec<(f32, f32)>,
    node_buf: Vec<f32>,      // [x, y, w, h, pinned_f32] * N
    group_buf: Vec<f32>,     // [min_x, min_y, max_x, max_y, depth] * G
    edge_meta_buf: Vec<f32>, // [kind(0=ortho,1=cubic), pt_offset, pt_count, start_angle, end_angle, total_len] * E
    edge_pts_buf: Vec<f32>,  // [x, y, x, y, ...]
    label_buf: Vec<f32>,     // [edge_idx, x, y, w, h, anchor_x, anchor_y] * L
    bounds_buf: [f32; 4],    // [min_x, min_y, max_x, max_y]
    dragging: bool,
    saved_group_pins: Vec<(usize, bool)>,
    routing_dirty: bool,
}

impl Default for TopoEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl TopoEngine {
    pub fn new() -> Self {
        Self {
            graph: parse_d2(""),
            cfg: LayoutConfig::default(),
            layout: LayoutState::empty(),
            routed: Vec::new(),
            routing_mem: RoutingMemory::default(),
            labels: Vec::new(),
            label_order: Vec::new(),
            custom_label_sizes: Vec::new(),
            node_buf: Vec::new(),
            group_buf: Vec::new(),
            edge_meta_buf: Vec::new(),
            edge_pts_buf: Vec::new(),
            label_buf: Vec::new(),
            bounds_buf: [-200.0, -150.0, 200.0, 150.0],
            dragging: false,
            saved_group_pins: Vec::new(),
            routing_dirty: true,
        }
    }

    pub fn load_d2(&mut self, source: &str, preserve_positions: bool) -> String {
        let prev_map = if preserve_positions && !self.graph.leaves.is_empty() {
            let mut m = HashMap::with_capacity(self.graph.leaves.len());
            for (i, leaf) in self.graph.leaves.iter().enumerate() {
                if i < self.layout.x.len() {
                    m.insert(
                        leaf.id.clone(),
                        (
                            self.layout.x[i],
                            self.layout.y[i],
                            self.layout.pinned[i],
                            self.layout.w[i],
                            self.layout.h[i],
                        ),
                    );
                }
            }
            Some(m)
        } else {
            None
        };

        self.dragging = false;
        self.saved_group_pins.clear();
        self.graph = parse_source(source);
        self.custom_label_sizes = vec![(0.0, 0.0); self.graph.edges.len()];
        let reused_count = prev_map.as_ref().map_or(0, |m| {
            self.graph
                .leaves
                .iter()
                .filter(|l| m.contains_key(&l.id))
                .count()
        });
        self.layout = LayoutState::from_graph(&self.graph, &self.cfg, prev_map.as_ref());
        self.routing_mem.clear();
        self.labels.clear();
        self.label_order.clear();

        if preserve_positions && reused_count > 0 {
            for _ in 0..120 {
                self.layout.step(&self.graph, &self.cfg, false);
            }
            for v in &mut self.layout.vx {
                *v *= 0.2;
            }
            for v in &mut self.layout.vy {
                *v *= 0.2;
            }
            self.layout.alpha = 0.04;
        } else {
            for _ in 0..110 {
                self.layout.step(&self.graph, &self.cfg, false);
            }
            self.layout.untangle_crossings(&self.graph, &self.cfg);
            for _ in 0..110 {
                self.layout.step(&self.graph, &self.cfg, false);
            }
            self.layout.untangle_crossings(&self.graph, &self.cfg);
            for _ in 0..200 {
                self.layout.step(&self.graph, &self.cfg, false);
            }
            self.layout.vx.fill(0.0);
            self.layout.vy.fill(0.0);
            self.layout.alpha = 0.0;
        }
        self.routing_dirty = true;
        self.refresh_routes_and_buffers(false);
        self.metadata_json()
    }

    pub fn set_preset(&mut self, preset_id: u8) {
        self.dragging = false;
        self.saved_group_pins.clear();
        let routing = self.cfg.routing;
        let card = self.cfg.card_style;
        self.cfg = match preset_id {
            0 => LayoutConfig::preset_organic(),
            1 => LayoutConfig::preset_zones(),
            2 => LayoutConfig::preset_flow_lr(),
            3 => LayoutConfig::preset_pedagogic_tb(),
            _ => LayoutConfig::preset_zones(),
        };
        self.cfg.routing = routing;
        self.cfg.card_style = card;
        self.layout.reseed_unpinned(&self.graph, &self.cfg);
        self.routing_mem.clear();
        self.labels.clear();
        self.label_order.clear();
        for _ in 0..100 {
            self.layout.step(&self.graph, &self.cfg, false);
        }
        self.layout.untangle_crossings(&self.graph, &self.cfg);
        for _ in 0..100 {
            self.layout.step(&self.graph, &self.cfg, false);
        }
        self.layout.untangle_crossings(&self.graph, &self.cfg);
        for _ in 0..200 {
            self.layout.step(&self.graph, &self.cfg, false);
        }
        self.layout.vx.fill(0.0);
        self.layout.vy.fill(0.0);
        self.layout.alpha = 0.0;
        self.routing_dirty = true;
        self.refresh_routes_and_buffers(false);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn apply_layout_config(
        &mut self,
        repulsion: f32,
        spring_len: f32,
        group_cohesion: f32,
        zone_gap: f32,
        flow_axis: u8,
        flow_bias: f32,
        edge_repulsion: f32,
        routing_mode: u8,
        card_style: u8,
    ) {
        if repulsion.is_finite() {
            self.cfg.repulsion = repulsion.clamp(800.0, 12000.0);
        }
        if spring_len.is_finite() {
            self.cfg.spring_len = spring_len.clamp(85.0, 340.0);
        }
        if group_cohesion.is_finite() {
            self.cfg.group_cohesion = group_cohesion.clamp(0.02, 0.7);
        }
        if zone_gap.is_finite() {
            self.cfg.zone_gap = zone_gap.clamp(16.0, 140.0);
        }
        self.cfg.flow_axis = FlowAxis::from_u8(flow_axis);
        if flow_bias.is_finite() {
            self.cfg.flow_bias = flow_bias.clamp(0.0, 1.0);
        }
        if edge_repulsion.is_finite() {
            self.cfg.edge_repulsion = edge_repulsion.clamp(0.0, 2.5);
        }
        self.cfg.routing = RoutingMode::from_u8(routing_mode);
        self.cfg.card_style = NodeCardStyle::from_u8(card_style);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn set_forces(
        &mut self,
        repulsion: f32,
        spring_len: f32,
        group_cohesion: f32,
        zone_gap: f32,
        flow_axis: u8,
        flow_bias: f32,
        edge_repulsion: f32,
    ) {
        if repulsion.is_finite() {
            self.cfg.repulsion = repulsion.clamp(800.0, 12000.0);
        }
        if spring_len.is_finite() {
            self.cfg.spring_len = spring_len.clamp(85.0, 340.0);
        }
        if group_cohesion.is_finite() {
            self.cfg.group_cohesion = group_cohesion.clamp(0.02, 0.7);
        }
        if zone_gap.is_finite() {
            self.cfg.zone_gap = zone_gap.clamp(16.0, 140.0);
        }
        let next_axis = FlowAxis::from_u8(flow_axis);
        let axis_changed = self.cfg.flow_axis != next_axis;
        self.cfg.flow_axis = next_axis;
        if flow_bias.is_finite() {
            self.cfg.flow_bias = flow_bias.clamp(0.0, 1.0);
        }
        if edge_repulsion.is_finite() {
            self.cfg.edge_repulsion = edge_repulsion.clamp(0.0, 2.5);
        }
        if axis_changed {
            if self.cfg.flow_axis != FlowAxis::None && self.cfg.flow_bias < 0.08 {
                self.cfg.flow_bias = 0.36;
            }
            self.layout.reseed_unpinned(&self.graph, &self.cfg);
            self.routing_mem.clear();
            self.labels.clear();
            self.label_order.clear();
            for _ in 0..80 {
                self.layout.step(&self.graph, &self.cfg, false);
            }
            self.layout.untangle_crossings(&self.graph, &self.cfg);
            for _ in 0..180 {
                self.layout.step(&self.graph, &self.cfg, false);
            }
            self.layout.vx.fill(0.0);
            self.layout.vy.fill(0.0);
            self.layout.alpha = 0.0;
            self.routing_dirty = true;
            self.refresh_routes_and_buffers(false);
        } else {
            self.layout.reheat(0.7);
            self.routing_dirty = true;
        }
    }

    pub fn set_routing_mode(&mut self, mode: u8) {
        self.cfg.routing = RoutingMode::from_u8(mode);
        self.routing_mem.clear();
        self.labels.clear();
        self.label_order.clear();
        self.routing_dirty = true;
        self.refresh_routes_and_buffers(false);
    }

    pub fn set_card_style(&mut self, style: u8) {
        self.cfg.card_style = NodeCardStyle::from_u8(style);
        self.layout.update_card_style(&self.graph, self.cfg.card_style);
        self.layout.resolve_leaf_overlaps(2);
        self.routing_mem.clear();
        self.labels.clear();
        self.label_order.clear();
        self.routing_dirty = true;
        self.refresh_routes_and_buffers(false);
    }

    pub fn set_node_sizes(&mut self, widths: &[f32], heights: &[f32]) {
        let prev_alpha = self.layout.alpha;
        self.layout.set_node_sizes(&self.graph, widths, heights);
        self.layout.resolve_leaf_overlaps(2);
        if prev_alpha < 0.05 {
            self.layout.alpha = 0.12;
            for _ in 0..30 {
                self.layout.step(&self.graph, &self.cfg, false);
            }
            self.layout.vx.fill(0.0);
            self.layout.vy.fill(0.0);
            self.layout.alpha = 0.0;
        }
        self.routing_mem.clear();
        self.labels.clear();
        self.label_order.clear();
        self.routing_dirty = true;
        self.refresh_routes_and_buffers(false);
    }

    pub fn set_label_sizes(&mut self, widths: &[f32], heights: &[f32]) {
        let m = self.custom_label_sizes.len().min(widths.len()).min(heights.len());
        for i in 0..m {
            if widths[i].is_finite() && heights[i].is_finite() {
                self.custom_label_sizes[i] = (widths[i], heights[i]);
            }
        }
        self.labels.clear();
        self.label_order.clear();
        self.routing_dirty = true;
        self.refresh_routes_and_buffers(false);
    }

    pub fn scramble(&mut self, seed: u32) {
        self.layout.scramble(&self.graph, &self.cfg, seed);
        for _ in 0..70 {
            self.layout.step(&self.graph, &self.cfg, false);
        }
        self.layout.untangle_crossings(&self.graph, &self.cfg);
        for _ in 0..160 {
            self.layout.step(&self.graph, &self.cfg, false);
        }
        self.layout.vx.fill(0.0);
        self.layout.vy.fill(0.0);
        self.layout.alpha = 0.08;
        self.routing_mem.clear();
        self.labels.clear();
        self.label_order.clear();
        self.routing_dirty = true;
        self.refresh_routes_and_buffers(false);
    }

    pub fn reheat(&mut self, level: f32) {
        self.layout.reheat(level);
    }

    pub fn begin_drag_node(&mut self, idx: usize) {
        if idx < self.layout.pinned.len() {
            self.layout.pinned[idx] = true;
            self.layout.vx[idx] = 0.0;
            self.layout.vy[idx] = 0.0;
            self.dragging = true;
        }
    }

    pub fn move_node(&mut self, idx: usize, x: f32, y: f32) {
        if idx < self.layout.x.len() && x.is_finite() && y.is_finite() {
            self.layout.x[idx] = x;
            self.layout.y[idx] = y;
            self.layout.vx[idx] = 0.0;
            self.layout.vy[idx] = 0.0;
            self.layout.recompute_group_boxes(&self.graph);
            self.routing_dirty = true;
        }
    }

    pub fn end_drag_node(&mut self, idx: usize, keep_pinned: bool) {
        if idx < self.layout.pinned.len() {
            self.layout.pinned[idx] = keep_pinned;
        }
        self.dragging = false;
        self.layout.vx.fill(0.0);
        self.layout.vy.fill(0.0);
        self.layout.reheat(0.55);
        self.pack_buffers();
    }

    pub fn toggle_pin(&mut self, idx: usize) -> bool {
        if idx < self.layout.pinned.len() {
            self.layout.pinned[idx] = !self.layout.pinned[idx];
            self.layout.reheat(0.35);
            self.pack_buffers();
            return self.layout.pinned[idx];
        }
        false
    }

    pub fn unpin_all(&mut self) {
        self.layout.pinned.fill(false);
        self.layout.reheat(0.65);
        self.pack_buffers();
    }

    pub fn begin_drag_group(&mut self, gidx: usize) {
        if gidx < self.graph.groups.len() {
            self.saved_group_pins.clear();
            for &li in &self.graph.groups[gidx].all_leaves {
                self.saved_group_pins.push((li, self.layout.pinned[li]));
                self.layout.pinned[li] = true;
                self.layout.vx[li] = 0.0;
                self.layout.vy[li] = 0.0;
            }
            self.dragging = true;
        }
    }

    pub fn move_group_delta(&mut self, gidx: usize, dx: f32, dy: f32) {
        if gidx < self.graph.groups.len() && dx.is_finite() && dy.is_finite() {
            for &li in &self.graph.groups[gidx].all_leaves {
                self.layout.x[li] += dx;
                self.layout.y[li] += dy;
                self.layout.vx[li] = 0.0;
                self.layout.vy[li] = 0.0;
            }
            self.layout.recompute_group_boxes(&self.graph);
            self.routing_dirty = true;
        }
    }

    pub fn end_drag_group(&mut self, _gidx: usize) {
        for (li, was_pinned) in self.saved_group_pins.drain(..) {
            if li < self.layout.pinned.len() {
                self.layout.pinned[li] = was_pinned;
            }
        }
        self.dragging = false;
        self.layout.vx.fill(0.0);
        self.layout.vy.fill(0.0);
        self.layout.reheat(0.55);
        self.pack_buffers();
    }

    pub fn tick(&mut self, steps: u32) -> bool {
        let mut moved = false;
        if !self.dragging {
            for _ in 0..steps.min(10) {
                if self.layout.step(&self.graph, &self.cfg, false) {
                    moved = true;
                }
            }
        }
        if moved || self.routing_dirty {
            let smooth = self.dragging || self.layout.alpha > 0.025;
            self.refresh_routes_and_buffers(smooth);
            return true;
        }
        false
    }

    pub fn alpha(&self) -> f32 { self.layout.alpha }
    pub fn last_rms(&self) -> f32 { self.layout.last_rms }
    pub fn node_count(&self) -> usize { self.graph.leaves.len() }
    pub fn group_count(&self) -> usize { self.graph.groups.len() }
    pub fn edge_count(&self) -> usize { self.graph.edges.len() }

    pub fn nodes_buf(&self) -> &[f32] { &self.node_buf }
    pub fn groups_buf(&self) -> &[f32] { &self.group_buf }
    pub fn edges_meta_buf(&self) -> &[f32] { &self.edge_meta_buf }
    pub fn edges_pts_buf(&self) -> &[f32] { &self.edge_pts_buf }
    pub fn labels_buf(&self) -> &[f32] { &self.label_buf }
    pub fn bounds(&self) -> [f32; 4] { self.bounds_buf }

    pub fn nodes_ptr(&self) -> *const f32 { self.node_buf.as_ptr() }
    pub fn nodes_len(&self) -> usize { self.node_buf.len() }
    pub fn groups_ptr(&self) -> *const f32 { self.group_buf.as_ptr() }
    pub fn groups_len(&self) -> usize { self.group_buf.len() }
    pub fn edges_meta_ptr(&self) -> *const f32 { self.edge_meta_buf.as_ptr() }
    pub fn edges_meta_len(&self) -> usize { self.edge_meta_buf.len() }
    pub fn edges_points_ptr(&self) -> *const f32 { self.edge_pts_buf.as_ptr() }
    pub fn edges_points_len(&self) -> usize { self.edge_pts_buf.len() }
    pub fn labels_ptr(&self) -> *const f32 { self.label_buf.as_ptr() }
    pub fn labels_len(&self) -> usize { self.label_buf.len() }
    pub fn bounds_ptr(&self) -> *const f32 { self.bounds_buf.as_ptr() }

    pub fn inspect(&self) -> (&GraphIR, &LayoutState, &[RoutedEdge], &[LabelPlacement]) {
        (&self.graph, &self.layout, &self.routed, &self.labels)
    }

    pub fn refresh_routes_and_buffers(&mut self, smooth_labels: bool) {
        self.layout.recompute_group_boxes(&self.graph);
        self.routed = route_all_edges(&self.graph, &self.layout, &self.cfg, &mut self.routing_mem);
        let prev = std::mem::take(&mut self.labels);
        self.labels = solve_labels(
            &self.graph,
            &self.layout,
            &self.routed,
            &self.custom_label_sizes,
            &prev,
            &mut self.label_order,
            smooth_labels,
        );
        self.routing_dirty = false;
        self.pack_buffers();
    }

    fn pack_buffers(&mut self) {
        let mut min_x = f32::INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut max_y = f32::NEG_INFINITY;

        self.node_buf.clear();
        for i in 0..self.layout.x.len() {
            let x = self.layout.x[i];
            let y = self.layout.y[i];
            let w = self.layout.w[i];
            let h = self.layout.h[i];
            min_x = min_x.min(x - w * 0.5);
            max_x = max_x.max(x + w * 0.5);
            min_y = min_y.min(y - h * 0.5);
            max_y = max_y.max(y + h * 0.5);
            self.node_buf.push(x);
            self.node_buf.push(y);
            self.node_buf.push(w);
            self.node_buf.push(h);
            self.node_buf.push(if self.layout.pinned[i] { 1.0 } else { 0.0 });
        }

        self.group_buf.clear();
        for (gi, gb) in self.layout.group_boxes.iter().enumerate() {
            if gb.width() > 0.0 {
                min_x = min_x.min(gb.min_x);
                min_y = min_y.min(gb.min_y);
                max_x = max_x.max(gb.max_x);
                max_y = max_y.max(gb.max_y);
            }
            self.group_buf.push(gb.min_x);
            self.group_buf.push(gb.min_y);
            self.group_buf.push(gb.max_x);
            self.group_buf.push(gb.max_y);
            self.group_buf.push(self.graph.groups[gi].depth as f32);
        }

        self.edge_meta_buf.clear();
        self.edge_pts_buf.clear();
        for r in &self.routed {
            if r.bounds.width() >= 0.0 && r.bounds.min_x.is_finite() {
                min_x = min_x.min(r.bounds.min_x);
                min_y = min_y.min(r.bounds.min_y);
                max_x = max_x.max(r.bounds.max_x);
                max_y = max_y.max(r.bounds.max_y);
            }
            let offset = (self.edge_pts_buf.len() / 2) as f32;
            let count = r.control_pts.len() as f32;
            self.edge_meta_buf.push(if r.is_ortho { 0.0 } else { 1.0 });
            self.edge_meta_buf.push(offset);
            self.edge_meta_buf.push(count);
            self.edge_meta_buf.push(r.start_angle);
            self.edge_meta_buf.push(r.end_angle);
            self.edge_meta_buf.push(r.total_len);
            for &(x, y) in &r.control_pts {
                self.edge_pts_buf.push(x);
                self.edge_pts_buf.push(y);
            }
        }

        self.label_buf.clear();
        for lp in &self.labels {
            let r = lp.rect();
            min_x = min_x.min(r.min_x);
            min_y = min_y.min(r.min_y);
            max_x = max_x.max(r.max_x);
            max_y = max_y.max(r.max_y);
            self.label_buf.push(lp.edge_idx as f32);
            self.label_buf.push(lp.x);
            self.label_buf.push(lp.y);
            self.label_buf.push(lp.w);
            self.label_buf.push(lp.h);
            self.label_buf.push(lp.anchor_x);
            self.label_buf.push(lp.anchor_y);
        }

        self.bounds_buf = if min_x.is_finite() {
            [min_x - 48.0, min_y - 48.0, max_x + 48.0, max_y + 48.0]
        } else {
            [-200.0, -150.0, 200.0, 150.0]
        };
    }

    pub fn metadata_json(&self) -> String {
        let mut s = String::with_capacity(2048);
        s.push_str("{\"syntax\":");
        s.push_str(&json_str(&self.graph.syntax));
        s.push_str(",\"nodes\":[");
        for (i, n) in self.graph.leaves.iter().enumerate() {
            if i > 0 { s.push(','); }
            s.push_str(&format!(
                "{{\"id\":{},\"label\":{},\"icon\":{},\"shape\":{},\"stereotype\":{},\"fields\":{},\"methods\":{},\"cls\":{},\"stroke\":{}}}",
                json_str(&n.id),
                json_str(&n.label),
                json_str(&n.icon),
                json_str(n.shape.as_str()),
                json_str(&n.stereotype),
                json_str_array(&n.fields),
                json_str_array(&n.methods),
                json_str(&n.class),
                json_str(&n.stroke),
            ));
        }
        s.push_str("],\"groups\":[");
        for (i, g) in self.graph.groups.iter().enumerate() {
            if i > 0 { s.push(','); }
            s.push_str(&format!(
                "{{\"id\":{},\"label\":{},\"shape\":{},\"stereotype\":{},\"cls\":{},\"stroke\":{},\"dashed\":{},\"depth\":{}}}",
                json_str(&g.id),
                json_str(&g.label),
                json_str(g.shape.as_str()),
                json_str(&g.stereotype),
                json_str(&g.class),
                json_str(&g.stroke),
                g.dashed,
                g.depth,
            ));
        }
        s.push_str("],\"edges\":[");
        for (i, e) in self.graph.edges.iter().enumerate() {
            if i > 0 { s.push(','); }
            s.push_str(&format!(
                "{{\"from\":{},\"to\":{},\"label\":{},\"bidirectional\":{},\"undirected\":{},\"dashed\":{},\"startMarker\":{},\"endMarker\":{},\"cls\":{},\"stroke\":{}}}",
                e.from,
                e.to,
                json_str(&e.label),
                e.bidirectional,
                e.undirected,
                e.dashed,
                json_str(e.start_marker.as_str()),
                json_str(e.end_marker.as_str()),
                json_str(&e.class),
                json_str(&e.stroke),
            ));
        }
        s.push_str("],\"classes\":[");
        for (i, c) in self.graph.classes.iter().enumerate() {
            if i > 0 { s.push(','); }
            s.push_str(&format!(
                "{{\"name\":{},\"label\":{},\"stroke\":{}}}",
                json_str(&c.name),
                json_str(c.label.as_deref().unwrap_or("")),
                json_str(c.stroke.as_deref().unwrap_or("")),
            ));
        }
        s.push_str("],\"warnings\":[");
        for (i, w) in self.graph.warnings.iter().enumerate() {
            if i > 0 { s.push(','); }
            s.push_str(&json_str(w));
        }
        s.push_str("]}");
        s
    }
}

fn json_str_array(items: &[String]) -> String {
    let mut out = String::from("[");
    for (i, item) in items.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str(&json_str(item));
    }
    out.push(']');
    out
}

fn json_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod font_tests {
    use std::path::Path;

    #[test]
    fn bundled_woff2_fonts_decompress_and_load_in_cosmic_text() {
        let fonts_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/fonts");
        let expected = [
            "Inter-500.woff2",
            "Inter-600.woff2",
            "Inter-700.woff2",
            "JetBrainsMono-Medium.woff2",
            "Virgil.woff2",
        ];
        let mut db = cosmic_text::fontdb::Database::new();
        for name in expected {
            let path = fonts_dir.join(name);
            let bytes = std::fs::read(&path)
                .unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()));
            let decompressed = wuff::decompress_woff2(&bytes)
                .unwrap_or_else(|e| panic!("wuff::decompress_woff2 failed for {name}: {e:?}"));
            assert!(
                decompressed.len() > bytes.len(),
                "expected decompressed {name} ({}) > woff2 ({})",
                decompressed.len(),
                bytes.len()
            );
            db.load_font_data(decompressed);
        }
        let face_count = db.faces().count();
        assert_eq!(face_count, 5, "expected 5 loaded font faces, got {face_count}");
        let mut fs = cosmic_text::FontSystem::new_with_locale_and_db("en-US".to_string(), db);
        let families: Vec<String> = fs
            .db()
            .faces()
            .flat_map(|f| f.families.iter().map(|(n, _)| n.clone()))
            .collect();
        assert!(
            families.iter().any(|n| n.eq_ignore_ascii_case("Inter")),
            "Inter missing from loaded families: {families:?}"
        );
        assert!(
            families
                .iter()
                .any(|n| n.eq_ignore_ascii_case("JetBrains Mono")),
            "JetBrains Mono missing from loaded families: {families:?}"
        );
        assert!(
            families.iter().any(|n| n.to_lowercase().contains("virgil")
                || n.to_lowercase().contains("shantell")),
            "Virgil/ShantellSans missing from loaded families: {families:?}"
        );
        let _ = &mut fs;
    }
}
