//! Stateful pure-Rust diagram engine combining parsing, force layout, routing, labels,
//! `@bebou` tag configuration, typography, pre-render `Scene` building, SVG/PDF export,
//! and cached `tiny-skia` rasterization (zero `wasm_bindgen` dependencies).

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use tiny_skia::Pixmap;

use crate::bebou_tags::{
    BebouDiagramConfig, DEFAULT_BEBOU_CONFIG, DiagramSyntax, ParsedBebouConfig,
    PinnedNodePosition, detect_diagram_syntax, empty_parsed_bebou_config,
    find_stale_bebou_pos_tags, parse_bebou_config, parsed_config_from_live,
    resolve_config_from_tags,
};
use crate::camera::{
    Camera, FitCameraOptions, HitTarget, compute_fit_camera, hit_test, screen_to_world, zoom_at,
};
use crate::cognitive::{CognitiveLoadReport, analyze_cognitive_load};
use crate::fonts::FontRegistry;
use crate::ir::{EdgeIR, EdgeMarker, FlowAxis, GraphIR, LayoutConfig, LeafNode, NodeCardStyle, NodeShape, Rect, RoutingMode};
use crate::labels::{LabelPlacement, solve_labels};
use crate::layout::LayoutState;
use crate::parse_source;
use crate::pdf::build_pdf_bytes;
use crate::render::{RenderCache, encode_jpeg, encode_png, render_scene};
use crate::router::{RoutedEdge, RoutingMemory, route_all_edges};
use crate::scene::{Scene, SceneBuildOptions, SceneMode, build_scene, measure_label_sizes, measure_node_sizes_with_opts};
use crate::semantics::{LegendData, ResolvedClassPalette, build_class_palette, compute_legend_data};
use crate::svg::scene_to_svg;
use crate::themes::{ThemeId, get_force_preset, get_theme};

#[derive(Debug, Clone, Default)]
pub struct LoadOptions {
    pub preserve_positions: bool,
    pub theme_override: Option<ThemeId>,
    pub reset_to_defaults: bool,
    pub settle_ticks: Option<u32>,
}

#[derive(Debug, Clone)]
pub struct RenderOptions {
    pub theme_id: ThemeId,
    pub card_style: NodeCardStyle,
    pub show_grid: bool,
    pub show_labels: bool,
    pub show_legend: bool,
    pub animate_edges: bool,
    pub sketch_mode: bool,
    pub class_overrides: HashMap<String, String>,
    pub hover_node: Option<usize>,
    pub hover_group: Option<usize>,
    pub minimal_cards: bool,
    pub collapse_labels: bool,
    pub focus: Option<String>,
}

impl Default for RenderOptions {
    fn default() -> Self {
        Self {
            theme_id: DEFAULT_BEBOU_CONFIG.theme,
            card_style: NodeCardStyle::from_u8(DEFAULT_BEBOU_CONFIG.card),
            show_grid: DEFAULT_BEBOU_CONFIG.grid,
            show_labels: DEFAULT_BEBOU_CONFIG.labels,
            show_legend: DEFAULT_BEBOU_CONFIG.legend,
            animate_edges: DEFAULT_BEBOU_CONFIG.animate,
            sketch_mode: DEFAULT_BEBOU_CONFIG.sketch,
            class_overrides: HashMap::new(),
            hover_node: None,
            hover_group: None,
            minimal_cards: false,
            collapse_labels: false,
            focus: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoadResult {
    pub syntax: DiagramSyntax,
    pub node_count: usize,
    pub edge_count: usize,
    pub group_count: usize,
    pub bounds: [f32; 4],
    pub config: BebouDiagramConfig,
    pub stale_pins: Vec<PinnedNodePosition>,
    pub palette: ResolvedClassPalette,
    pub legend: LegendData,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct ExportSceneOptions {
    pub width: Option<f32>,
    pub height: Option<f32>,
    pub camera: Option<Camera>,
    pub animate_edges: bool,
    pub elapsed_sec: f32,
}

#[derive(Debug, Clone, Copy)]
pub struct ExportPngOptions {
    pub scale: f32,
    pub width: Option<f32>,
    pub height: Option<f32>,
    pub camera: Option<Camera>,
    pub animate_edges: bool,
    pub elapsed_sec: f32,
}

impl Default for ExportPngOptions {
    fn default() -> Self {
        Self {
            scale: 2.0,
            width: None,
            height: None,
            camera: None,
            animate_edges: false,
            elapsed_sec: 0.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PointerAction {
    None,
    HoverChanged,
    DragNode(usize),
    DragGroup(usize),
    Pan,
}

#[derive(Debug, Clone, Copy)]
enum DragMode {
    None,
    Pan { last_sx: f32, last_sy: f32 },
    Node { idx: usize, moved: bool, start_sx: f32, start_sy: f32, offset_x: f32, offset_y: f32 },
    Group { idx: usize, moved: bool, last_wx: f32, last_wy: f32 },
}

/// Collapse any compound `GraphIR` into a clean C4/executive macro graph:
/// each depth-0 root group becomes one summary node and all inter-group edges are
/// aggregated into weighted links (`×K top_label` or `K links`).
pub fn collapse_to_macro(graph: &GraphIR) -> GraphIR {
    if graph.root_groups.is_empty() {
        return graph.clone();
    }

    let most_frequent = |counts: HashMap<String, usize>| -> Option<String> {
        counts
            .into_iter()
            .max_by(|(ka, va), (kb, vb)| va.cmp(vb).then_with(|| kb.cmp(ka)))
            .map(|(k, _)| k)
    };

    let mut leaves: Vec<LeafNode> = Vec::with_capacity(graph.root_groups.len() + graph.root_leaves.len());
    let mut leaf_to_macro = vec![0usize; graph.leaves.len()];

    for &gi in &graph.root_groups {
        let gm = &graph.groups[gi];
        let macro_idx = leaves.len();

        let mut icon_counts: HashMap<String, usize> = HashMap::new();
        let mut class_counts: HashMap<String, usize> = HashMap::new();
        for &li in &gm.all_leaves {
            leaf_to_macro[li] = macro_idx;
            let lm = &graph.leaves[li];
            if !lm.icon.trim().is_empty() {
                *icon_counts.entry(lm.icon.clone()).or_default() += 1;
            }
            if !lm.class.trim().is_empty() && !lm.class.trim().eq_ignore_ascii_case("anchor") {
                *class_counts.entry(lm.class.clone()).or_default() += 1;
            }
        }

        let n = gm.all_leaves.len();
        let m = gm.all_groups.len().saturating_sub(1);
        let summary_sub = if m > 0 {
            format!(
                "{n} {} · {m} {}",
                if n == 1 { "node" } else { "nodes" },
                if m == 1 { "group" } else { "groups" }
            )
        } else {
            format!("{n} {}", if n == 1 { "node" } else { "nodes" })
        };

        let inherited_icon = most_frequent(icon_counts).unwrap_or_default();
        let inherited_class = if !gm.class.trim().is_empty() {
            gm.class.clone()
        } else {
            most_frequent(class_counts).unwrap_or_default()
        };
        let shape = match gm.shape {
            NodeShape::Deployment | NodeShape::Component => gm.shape,
            _ => NodeShape::Rectangle,
        };

        leaves.push(LeafNode {
            id: gm.id.clone(),
            label: gm.label.clone(),
            parent: None,
            icon: inherited_icon,
            shape,
            stereotype: summary_sub,
            fields: Vec::new(),
            methods: Vec::new(),
            class: inherited_class,
            stroke: gm.stroke.clone(),
            depth: 0,
            pinned_pos: None,
        });
    }

    for &li in &graph.root_leaves {
        let macro_idx = leaves.len();
        leaf_to_macro[li] = macro_idx;
        let mut leaf = graph.leaves[li].clone();
        leaf.parent = None;
        leaf.depth = 0;
        leaf.pinned_pos = None;
        leaves.push(leaf);
    }

    struct EdgeAgg {
        count: usize,
        dashed_count: usize,
        label_counts: HashMap<String, usize>,
        class_counts: HashMap<String, usize>,
        stroke: String,
    }

    let mut aggs: HashMap<(usize, usize), EdgeAgg> = HashMap::new();
    let mut order: Vec<(usize, usize)> = Vec::new();
    for em in &graph.edges {
        if em.from >= leaf_to_macro.len() || em.to >= leaf_to_macro.len() {
            continue;
        }
        let fm = leaf_to_macro[em.from];
        let tm = leaf_to_macro[em.to];
        if fm == tm {
            continue;
        }
        let key = (fm, tm);
        let entry = aggs.entry(key).or_insert_with(|| {
            order.push(key);
            EdgeAgg {
                count: 0,
                dashed_count: 0,
                label_counts: HashMap::new(),
                class_counts: HashMap::new(),
                stroke: String::new(),
            }
        });
        entry.count += 1;
        if em.dashed {
            entry.dashed_count += 1;
        }
        let trimmed_lbl = em.label.trim();
        if !trimmed_lbl.is_empty() {
            *entry.label_counts.entry(trimmed_lbl.to_string()).or_default() += 1;
        }
        let trimmed_cls = em.class.trim();
        if !trimmed_cls.is_empty() {
            *entry.class_counts.entry(trimmed_cls.to_string()).or_default() += 1;
        }
        if entry.stroke.is_empty() && !em.stroke.trim().is_empty() {
            entry.stroke = em.stroke.clone();
        }
    }

    let mut edges: Vec<EdgeIR> = Vec::with_capacity(order.len());
    for (fm, tm) in order {
        let agg = aggs.remove(&(fm, tm)).unwrap();
        let top_label = most_frequent(agg.label_counts);
        let label = match (agg.count, top_label) {
            (1, Some(lbl)) => lbl,
            (1, None) => String::new(),
            (k, Some(lbl)) => format!("×{k} {lbl}"),
            (k, None) => format!("{k} links"),
        };
        let class = most_frequent(agg.class_counts).unwrap_or_default();
        let dashed = agg.dashed_count * 2 > agg.count;
        edges.push(EdgeIR {
            from: fm,
            to: tm,
            label,
            bidirectional: false,
            undirected: false,
            dashed,
            start_marker: EdgeMarker::None,
            end_marker: EdgeMarker::Arrow,
            class,
            stroke: agg.stroke,
            is_residual: false,
            is_back_edge: false,
        });
    }

    let root_leaves: Vec<usize> = (0..leaves.len()).collect();
    GraphIR {
        syntax: graph.syntax.clone(),
        leaves,
        groups: Vec::new(),
        root_leaves,
        root_groups: Vec::new(),
        edges,
        classes: graph.classes.clone(),
        warnings: graph.warnings.clone(),
    }
}

/// Complete pure-Rust interactive & headless diagram engine.
pub struct DiagramEngine {
    graph: GraphIR,
    cfg: LayoutConfig,
    layout: LayoutState,
    routed: Vec<RoutedEdge>,
    routing_mem: RoutingMemory,
    labels: Vec<LabelPlacement>,
    label_order: Vec<usize>,
    custom_label_sizes: Vec<(f32, f32)>,
    bounds: [f32; 4],
    bebou_config: BebouDiagramConfig,
    prev_applied_tags: ParsedBebouConfig,
    render_opts: RenderOptions,
    camera: Camera,
    fonts: FontRegistry,
    cache: RenderCache,
    framebuffer: Option<Pixmap>,
    css_w: f32,
    css_h: f32,
    dpr: f32,
    drag: DragMode,
    saved_group_pins: Vec<(usize, bool)>,
    routing_dirty: bool,
}

impl Default for DiagramEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl DiagramEngine {
    pub fn new() -> Self {
        #[cfg(feature = "bundled-fonts")]
        let fonts = FontRegistry::with_bundled_fonts();
        #[cfg(not(feature = "bundled-fonts"))]
        let fonts = FontRegistry::new();
        Self::with_fonts(fonts)
    }

    pub fn with_fonts(fonts: FontRegistry) -> Self {
        Self {
            graph: parse_source(""),
            cfg: LayoutConfig::default(),
            layout: LayoutState::empty(),
            routed: Vec::new(),
            routing_mem: RoutingMemory::default(),
            labels: Vec::new(),
            label_order: Vec::new(),
            custom_label_sizes: Vec::new(),
            bounds: [-200.0, -150.0, 200.0, 150.0],
            bebou_config: BebouDiagramConfig::default(),
            prev_applied_tags: empty_parsed_bebou_config(),
            render_opts: RenderOptions::default(),
            camera: Camera::default(),
            fonts,
            cache: RenderCache::new(),
            framebuffer: None,
            css_w: 1280.0,
            css_h: 720.0,
            dpr: 1.0,
            drag: DragMode::None,
            saved_group_pins: Vec::new(),
            routing_dirty: true,
        }
    }

    pub fn register_woff2(&mut self, bytes: &[u8]) -> Result<(), String> {
        self.fonts.register_woff2(bytes)?;
        self.cache.clear();
        Ok(())
    }

    pub fn fonts_mut(&mut self) -> &mut FontRegistry {
        &mut self.fonts
    }

    pub fn cache_mut(&mut self) -> &mut RenderCache {
        &mut self.cache
    }

    pub fn load_source(&mut self, source: &str, opts: LoadOptions) -> LoadResult {
        self.load_source_inner(source, opts, false)
    }

    pub fn load_macro_source(&mut self, source: &str, opts: LoadOptions) -> LoadResult {
        self.load_source_inner(source, opts, true)
    }

    fn load_source_inner(&mut self, source: &str, opts: LoadOptions, macro_detail: bool) -> LoadResult {
        let syntax = detect_diagram_syntax(source);
        let parsed = parse_bebou_config(source, syntax);

        let base_cfg = if opts.reset_to_defaults {
            let mut d = BebouDiagramConfig::default();
            if let Some(t) = opts.theme_override {
                if parsed.theme.is_none() {
                    d.theme = t;
                }
            }
            d
        } else {
            let mut c = self.bebou_config.clone();
            if let Some(t) = opts.theme_override {
                if parsed.theme.is_none() {
                    c.theme = t;
                }
            }
            c
        };
        let prev_tags = if opts.reset_to_defaults {
            empty_parsed_bebou_config()
        } else {
            self.prev_applied_tags.clone()
        };

        let resolved = resolve_config_from_tags(&base_cfg, &prev_tags, &parsed);
        let cfg = resolved.config;
        self.bebou_config = cfg.clone();
        self.prev_applied_tags = parsed;

        self.apply_bebou_config_internal(&cfg);

        let preserve = opts.preserve_positions && !resolved.reseed_recommended;
        let prev_map = if preserve && !self.graph.leaves.is_empty() {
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

        self.drag = DragMode::None;
        self.saved_group_pins.clear();
        let parsed_graph = parse_source(source);
        self.graph = if macro_detail {
            collapse_to_macro(&parsed_graph)
        } else {
            parsed_graph
        };
        let reused_count = prev_map.as_ref().map_or(0, |m| {
            self.graph
                .leaves
                .iter()
                .filter(|l| m.contains_key(&l.id))
                .count()
        });

        // Measure exact node & label sizes via FontRegistry BEFORE force layout so spacing & gutters are exact.
        self.layout = LayoutState::from_graph(&self.graph, &self.cfg, prev_map.as_ref());
        let (lw, lh) = measure_label_sizes(&self.graph, &mut self.fonts, cfg.sketch);
        self.custom_label_sizes = lw.into_iter().zip(lh).collect();
        self.layout.set_label_sizes(&self.custom_label_sizes);
        let (nw, nh) = measure_node_sizes_with_opts(
            &self.graph,
            &mut self.fonts,
            self.cfg.card_style,
            cfg.sketch,
            self.render_opts.minimal_cards,
        );
        self.layout.set_node_sizes(&self.graph, &nw, &nh);

        self.routing_mem.clear();
        self.labels.clear();
        self.label_order.clear();

        if preserve && reused_count > 0 {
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

        if let Some(ticks) = opts.settle_ticks {
            let mut rem = ticks;
            while rem > 0 {
                let batch = rem.min(10);
                let changed = self.tick(batch);
                rem -= batch;
                if !changed || (self.layout.alpha < 0.005 && self.layout.last_rms < 0.08) {
                    break;
                }
            }
        }

        self.routing_dirty = true;
        self.refresh_routes_and_bounds(false);
        self.cache.clear();

        let leaf_ids: Vec<&str> = self.graph.leaves.iter().map(|l| l.id.as_str()).collect();
        let stale_pins = find_stale_bebou_pos_tags(source, leaf_ids, syntax);
        let theme = get_theme(self.render_opts.theme_id);
        let palette = build_class_palette(&self.graph, theme, Some(&self.render_opts.class_overrides));
        let legend = compute_legend_data(&self.graph, theme, Some(&self.render_opts.class_overrides));

        LoadResult {
            syntax,
            node_count: self.graph.leaves.len(),
            edge_count: self.graph.edges.len(),
            group_count: self.graph.groups.len(),
            bounds: self.bounds,
            config: self.bebou_config.clone(),
            stale_pins,
            palette,
            legend,
            warnings: self.graph.warnings.clone(),
        }
    }

    fn apply_bebou_config_internal(&mut self, cfg: &BebouDiagramConfig) {
        self.cfg.repulsion = cfg.forces.repulsion.clamp(800.0, 12_000.0);
        self.cfg.spring_len = cfg.forces.spring_len.clamp(85.0, 340.0);
        self.cfg.group_cohesion = cfg.forces.group_cohesion.clamp(0.02, 0.7);
        self.cfg.zone_gap = cfg.forces.zone_gap.clamp(16.0, 140.0);
        self.cfg.flow_axis = FlowAxis::from_u8(cfg.forces.flow_axis);
        self.cfg.flow_bias = cfg.forces.flow_bias.clamp(0.0, 1.0);
        self.cfg.edge_repulsion = cfg.forces.edge_repulsion.clamp(0.0, 2.5);
        self.cfg.routing = RoutingMode::from_u8(cfg.routing);
        self.cfg.card_style = NodeCardStyle::from_u8(cfg.card);

        self.render_opts.theme_id = cfg.theme;
        self.render_opts.card_style = self.cfg.card_style;
        self.render_opts.show_grid = cfg.grid;
        self.render_opts.show_labels = cfg.labels;
        self.render_opts.show_legend = cfg.legend;
        self.render_opts.animate_edges = cfg.animate;
        self.render_opts.sketch_mode = cfg.sketch;
        self.render_opts.class_overrides = cfg.class_overrides.clone();
    }

    pub fn tick(&mut self, steps: u32) -> bool {
        let dragging = !matches!(self.drag, DragMode::None | DragMode::Pan { .. });
        let mut moved = false;
        if !dragging {
            for _ in 0..steps.min(10) {
                if self.layout.step(&self.graph, &self.cfg, false) {
                    moved = true;
                }
            }
        }
        if moved || self.routing_dirty {
            let smooth = dragging || self.layout.alpha > 0.025;
            self.refresh_routes_and_bounds(smooth);
            return true;
        }
        false
    }

    pub fn set_preset(&mut self, preset_id: u8) {
        self.drag = DragMode::None;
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
        self.bebou_config.preset = preset_id.min(3);
        self.bebou_config.forces = get_force_preset(self.bebou_config.preset).params;
        self.prev_applied_tags = parsed_config_from_live(&self.bebou_config);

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
        self.refresh_routes_and_bounds(false);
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
            self.cfg.repulsion = repulsion.clamp(800.0, 12_000.0);
            self.bebou_config.forces.repulsion = self.cfg.repulsion;
        }
        if spring_len.is_finite() {
            self.cfg.spring_len = spring_len.clamp(85.0, 340.0);
            self.bebou_config.forces.spring_len = self.cfg.spring_len;
        }
        if group_cohesion.is_finite() {
            self.cfg.group_cohesion = group_cohesion.clamp(0.02, 0.7);
            self.bebou_config.forces.group_cohesion = self.cfg.group_cohesion;
        }
        if zone_gap.is_finite() {
            self.cfg.zone_gap = zone_gap.clamp(16.0, 140.0);
            self.bebou_config.forces.zone_gap = self.cfg.zone_gap;
        }
        let next_axis = FlowAxis::from_u8(flow_axis);
        let axis_changed = self.cfg.flow_axis != next_axis;
        self.cfg.flow_axis = next_axis;
        self.bebou_config.forces.flow_axis = next_axis as u8;
        if flow_bias.is_finite() {
            self.cfg.flow_bias = flow_bias.clamp(0.0, 1.0);
            self.bebou_config.forces.flow_bias = self.cfg.flow_bias;
        }
        if edge_repulsion.is_finite() {
            self.cfg.edge_repulsion = edge_repulsion.clamp(0.0, 2.5);
            self.bebou_config.forces.edge_repulsion = self.cfg.edge_repulsion;
        }
        if axis_changed {
            if self.cfg.flow_axis != FlowAxis::None && self.cfg.flow_bias < 0.08 {
                self.cfg.flow_bias = 0.36;
                self.bebou_config.forces.flow_bias = 0.36;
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
            self.refresh_routes_and_bounds(false);
        } else {
            self.layout.reheat(0.7);
            self.routing_dirty = true;
        }
    }

    pub fn set_routing_mode(&mut self, mode: RoutingMode) {
        self.cfg.routing = mode;
        self.bebou_config.routing = mode as u8;
        self.routing_mem.clear();
        self.labels.clear();
        self.label_order.clear();
        self.routing_dirty = true;
        self.refresh_routes_and_bounds(false);
    }

    pub fn set_card_style(&mut self, style: NodeCardStyle) {
        self.cfg.card_style = style;
        self.render_opts.card_style = style;
        self.bebou_config.card = style as u8;
        let (nw, nh) = measure_node_sizes_with_opts(
            &self.graph,
            &mut self.fonts,
            style,
            self.render_opts.sketch_mode,
            self.render_opts.minimal_cards,
        );
        self.layout.set_node_sizes(&self.graph, &nw, &nh);
        self.layout.resolve_leaf_overlaps(2);
        self.routing_mem.clear();
        self.labels.clear();
        self.label_order.clear();
        self.routing_dirty = true;
        self.refresh_routes_and_bounds(false);
    }

    pub fn set_render_options(&mut self, opts: RenderOptions) {
        let sketch_changed = self.render_opts.sketch_mode != opts.sketch_mode;
        let card_changed = self.render_opts.card_style != opts.card_style;
        let minimal_changed = self.render_opts.minimal_cards != opts.minimal_cards;
        self.render_opts = opts.clone();
        self.bebou_config.theme = opts.theme_id;
        self.bebou_config.card = opts.card_style as u8;
        self.bebou_config.grid = opts.show_grid;
        self.bebou_config.labels = opts.show_labels;
        self.bebou_config.legend = opts.show_legend;
        self.bebou_config.animate = opts.animate_edges;
        self.bebou_config.sketch = opts.sketch_mode;
        self.bebou_config.class_overrides = opts.class_overrides;
        if sketch_changed || card_changed || minimal_changed {
            self.cfg.card_style = opts.card_style;
            let (nw, nh) = measure_node_sizes_with_opts(
                &self.graph,
                &mut self.fonts,
                opts.card_style,
                opts.sketch_mode,
                opts.minimal_cards,
            );
            self.layout.set_node_sizes(&self.graph, &nw, &nh);
            let (lw, lh) = measure_label_sizes(&self.graph, &mut self.fonts, opts.sketch_mode);
            self.custom_label_sizes = lw.into_iter().zip(lh).collect();
            self.layout.resolve_leaf_overlaps(2);
            self.routing_mem.clear();
            self.labels.clear();
            self.label_order.clear();
            self.routing_dirty = true;
            self.refresh_routes_and_bounds(false);
        }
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
        self.refresh_routes_and_bounds(false);
    }

    pub fn reheat(&mut self, level: f32) {
        self.layout.reheat(level);
    }

    pub fn unpin_all(&mut self) {
        self.layout.pinned.fill(false);
        self.layout.reheat(0.65);
        self.routing_dirty = true;
    }

    pub fn set_viewport(&mut self, css_w: f32, css_h: f32, dpr: f32) {
        self.css_w = css_w.max(1.0);
        self.css_h = css_h.max(1.0);
        self.dpr = dpr.clamp(0.5, 4.0);
        let pw = (self.css_w * self.dpr).round().max(1.0) as u32;
        let ph = (self.css_h * self.dpr).round().max(1.0) as u32;
        let needs_alloc = self
            .framebuffer
            .as_ref()
            .is_none_or(|pm| pm.width() != pw || pm.height() != ph);
        if needs_alloc {
            self.framebuffer = Pixmap::new(pw, ph);
        }
    }

    pub fn fit_view(&mut self, opts: &FitCameraOptions) -> Camera {
        self.camera = compute_fit_camera(self.bounds, self.css_w, self.css_h, opts);
        self.camera
    }

    pub fn set_camera(&mut self, cam: Camera) {
        self.camera = cam;
    }

    pub fn camera(&self) -> Camera {
        self.camera
    }

    pub fn bounds(&self) -> [f32; 4] {
        self.bounds
    }

    pub fn pan_by(&mut self, dx_screen: f32, dy_screen: f32) {
        self.camera.x -= dx_screen / self.camera.zoom;
        self.camera.y -= dy_screen / self.camera.zoom;
    }

    pub fn zoom_at(&mut self, sx: f32, sy: f32, factor: f32) {
        zoom_at(
            &mut self.camera,
            self.css_w,
            self.css_h,
            sx,
            sy,
            factor,
            0.15,
            2.6,
        );
    }

    fn flat_hit_buffers(&self) -> (Vec<f32>, Vec<f32>) {
        let mut nodes_buf = Vec::with_capacity(self.layout.x.len() * 5);
        for i in 0..self.layout.x.len() {
            nodes_buf.push(self.layout.x[i]);
            nodes_buf.push(self.layout.y[i]);
            nodes_buf.push(self.layout.w[i]);
            nodes_buf.push(self.layout.h[i]);
            nodes_buf.push(if self.layout.pinned[i] { 1.0 } else { 0.0 });
        }
        let mut groups_buf = Vec::with_capacity(self.layout.group_boxes.len() * 5);
        for (gi, gb) in self.layout.group_boxes.iter().enumerate() {
            groups_buf.push(gb.min_x);
            groups_buf.push(gb.min_y);
            groups_buf.push(gb.max_x);
            groups_buf.push(gb.max_y);
            groups_buf.push(self.graph.groups[gi].depth as f32);
        }
        (nodes_buf, groups_buf)
    }

    pub fn pointer_down(&mut self, sx: f32, sy: f32) -> PointerAction {
        let (wx, wy) = screen_to_world(&self.camera, self.css_w, self.css_h, sx, sy);
        let (nb, gb) = self.flat_hit_buffers();
        match hit_test(&nb, &gb, wx, wy) {
            Some(HitTarget::Node(idx)) => {
                self.layout.pinned[idx] = true;
                self.layout.vx[idx] = 0.0;
                self.layout.vy[idx] = 0.0;
                self.drag = DragMode::Node {
                    idx,
                    moved: false,
                    start_sx: sx,
                    start_sy: sy,
                    offset_x: self.layout.x[idx] - wx,
                    offset_y: self.layout.y[idx] - wy,
                };
                PointerAction::DragNode(idx)
            }
            Some(HitTarget::Group(idx)) => {
                self.saved_group_pins.clear();
                for &li in &self.graph.groups[idx].all_leaves {
                    self.saved_group_pins.push((li, self.layout.pinned[li]));
                    self.layout.pinned[li] = true;
                    self.layout.vx[li] = 0.0;
                    self.layout.vy[li] = 0.0;
                }
                self.drag = DragMode::Group {
                    idx,
                    moved: false,
                    last_wx: wx,
                    last_wy: wy,
                };
                PointerAction::DragGroup(idx)
            }
            None => {
                self.drag = DragMode::Pan {
                    last_sx: sx,
                    last_sy: sy,
                };
                PointerAction::Pan
            }
        }
    }

    pub fn pointer_move(&mut self, sx: f32, sy: f32) -> PointerAction {
        let (wx, wy) = screen_to_world(&self.camera, self.css_w, self.css_h, sx, sy);
        match self.drag {
            DragMode::Pan { last_sx, last_sy } => {
                self.pan_by(sx - last_sx, sy - last_sy);
                self.drag = DragMode::Pan {
                    last_sx: sx,
                    last_sy: sy,
                };
                PointerAction::Pan
            }
            DragMode::Node {
                idx,
                mut moved,
                start_sx,
                start_sy,
                offset_x,
                offset_y,
            } => {
                if (sx - start_sx).hypot(sy - start_sy) > 3.0 {
                    moved = true;
                }
                if idx < self.layout.x.len() {
                    self.layout.x[idx] = wx + offset_x;
                    self.layout.y[idx] = wy + offset_y;
                    self.layout.vx[idx] = 0.0;
                    self.layout.vy[idx] = 0.0;
                    self.layout.recompute_group_boxes(&self.graph);
                    self.routing_dirty = true;
                }
                self.drag = DragMode::Node {
                    idx,
                    moved,
                    start_sx,
                    start_sy,
                    offset_x,
                    offset_y,
                };
                PointerAction::DragNode(idx)
            }
            DragMode::Group {
                idx,
                mut moved,
                last_wx,
                last_wy,
            } => {
                let dx = wx - last_wx;
                let dy = wy - last_wy;
                if dx.hypot(dy) > 0.5 {
                    moved = true;
                }
                if idx < self.graph.groups.len() {
                    for &li in &self.graph.groups[idx].all_leaves {
                        self.layout.x[li] += dx;
                        self.layout.y[li] += dy;
                        self.layout.vx[li] = 0.0;
                        self.layout.vy[li] = 0.0;
                    }
                    self.layout.recompute_group_boxes(&self.graph);
                    self.routing_dirty = true;
                }
                self.drag = DragMode::Group {
                    idx,
                    moved,
                    last_wx: wx,
                    last_wy: wy,
                };
                PointerAction::DragGroup(idx)
            }
            DragMode::None => {
                let (nb, gb) = self.flat_hit_buffers();
                let (hn, hg) = match hit_test(&nb, &gb, wx, wy) {
                    Some(HitTarget::Node(i)) => (Some(i), None),
                    Some(HitTarget::Group(i)) => (None, Some(i)),
                    None => (None, None),
                };
                if hn != self.render_opts.hover_node || hg != self.render_opts.hover_group {
                    self.render_opts.hover_node = hn;
                    self.render_opts.hover_group = hg;
                    PointerAction::HoverChanged
                } else {
                    PointerAction::None
                }
            }
        }
    }

    pub fn pointer_up(&mut self) -> PointerAction {
        let prev = self.drag;
        self.drag = DragMode::None;
        match prev {
            DragMode::Node { idx, moved, .. } => {
                if idx < self.layout.pinned.len() && !moved {
                    self.layout.pinned[idx] = !self.layout.pinned[idx];
                }
                self.layout.vx.fill(0.0);
                self.layout.vy.fill(0.0);
                self.layout.reheat(0.55);
                self.routing_dirty = true;
                self.refresh_routes_and_bounds(false);
                PointerAction::DragNode(idx)
            }
            DragMode::Group { idx, .. } => {
                for (li, was_pinned) in self.saved_group_pins.drain(..) {
                    if li < self.layout.pinned.len() {
                        self.layout.pinned[li] = was_pinned;
                    }
                }
                self.layout.vx.fill(0.0);
                self.layout.vy.fill(0.0);
                self.layout.reheat(0.55);
                self.routing_dirty = true;
                self.refresh_routes_and_bounds(false);
                PointerAction::DragGroup(idx)
            }
            DragMode::Pan { .. } => PointerAction::Pan,
            DragMode::None => PointerAction::None,
        }
    }

    pub fn double_click(&mut self, sx: f32, sy: f32) -> bool {
        let (wx, wy) = screen_to_world(&self.camera, self.css_w, self.css_h, sx, sy);
        let (nb, gb) = self.flat_hit_buffers();
        if let Some(HitTarget::Node(idx)) = hit_test(&nb, &gb, wx, wy) {
            if idx < self.layout.pinned.len() {
                self.layout.pinned[idx] = !self.layout.pinned[idx];
                self.layout.reheat(0.35);
                return self.layout.pinned[idx];
            }
        }
        false
    }

    pub fn build_viewport_scene(&mut self, elapsed_sec: f32) -> Scene {
        build_scene(
            &self.graph,
            &self.layout,
            &self.routed,
            &self.labels,
            &mut self.fonts,
            &SceneBuildOptions {
                mode: SceneMode::Viewport {
                    width: self.css_w,
                    height: self.css_h,
                    camera: self.camera,
                },
                theme_id: self.render_opts.theme_id,
                card_style: self.render_opts.card_style,
                show_grid: self.render_opts.show_grid,
                show_labels: self.render_opts.show_labels,
                show_legend: false,
                sketch_mode: self.render_opts.sketch_mode,
                animate_edges: self.render_opts.animate_edges,
                elapsed_sec,
                class_overrides: Some(&self.render_opts.class_overrides),
                hover_node: self.render_opts.hover_node,
                hover_group: self.render_opts.hover_group,
                minimal_cards: self.render_opts.minimal_cards,
                collapse_labels: self.render_opts.collapse_labels,
                focus: self.render_opts.focus.as_deref(),
                bounds: self.bounds,
            },
        )
    }

    pub fn build_export_scene(&mut self, opts: ExportSceneOptions) -> Scene {
        let mode = match (opts.width, opts.height) {
            (Some(w), Some(h)) => SceneMode::ExportFixed {
                width: w,
                height: h,
                camera: opts.camera,
            },
            _ => SceneMode::ExportBounds,
        };
        build_scene(
            &self.graph,
            &self.layout,
            &self.routed,
            &self.labels,
            &mut self.fonts,
            &SceneBuildOptions {
                mode,
                theme_id: self.render_opts.theme_id,
                card_style: self.render_opts.card_style,
                show_grid: self.render_opts.show_grid,
                show_labels: self.render_opts.show_labels,
                show_legend: self.render_opts.show_legend,
                sketch_mode: self.render_opts.sketch_mode,
                animate_edges: opts.animate_edges,
                elapsed_sec: opts.elapsed_sec,
                class_overrides: Some(&self.render_opts.class_overrides),
                hover_node: None,
                hover_group: None,
                minimal_cards: self.render_opts.minimal_cards,
                collapse_labels: self.render_opts.collapse_labels,
                focus: self.render_opts.focus.as_deref(),
                bounds: self.bounds,
            },
        )
    }

    pub fn render_viewport(&mut self, elapsed_sec: f32) -> bool {
        if self.framebuffer.is_none() {
            self.set_viewport(self.css_w, self.css_h, self.dpr);
        }
        let scene = self.build_viewport_scene(elapsed_sec);
        let Some(mut fb) = self.framebuffer.take() else {
            return false;
        };
        render_scene(&scene, &mut fb, self.dpr, &mut self.fonts, &mut self.cache);
        self.framebuffer = Some(fb);
        true
    }

    pub fn framebuffer(&self) -> Option<&Pixmap> {
        self.framebuffer.as_ref()
    }

    pub fn export_svg(&mut self) -> String {
        let scene = self.build_export_scene(ExportSceneOptions::default());
        scene_to_svg(&scene)
    }

    pub fn export_png(&mut self, opts: ExportPngOptions) -> Result<Vec<u8>, String> {
        let scale = opts.scale.clamp(0.5, 4.0);
        let scene = self.build_export_scene(ExportSceneOptions {
            width: opts.width,
            height: opts.height,
            camera: opts.camera,
            animate_edges: opts.animate_edges,
            elapsed_sec: opts.elapsed_sec,
        });
        let pw = (scene.width * scale).ceil().max(1.0) as u32;
        let ph = (scene.height * scale).ceil().max(1.0) as u32;
        let mut pm = Pixmap::new(pw, ph)
            .ok_or_else(|| format!("failed to allocate {pw}x{ph} export pixmap"))?;
        render_scene(&scene, &mut pm, scale, &mut self.fonts, &mut self.cache);
        encode_png(&pm)
    }

    pub fn export_pdf(&mut self, scale: f32) -> Result<Vec<u8>, String> {
        let scale = scale.clamp(1.0, 4.0);
        let scene = self.build_export_scene(ExportSceneOptions::default());
        let pw = (scene.width * scale).ceil().max(1.0) as u32;
        let ph = (scene.height * scale).ceil().max(1.0) as u32;
        let mut pm = Pixmap::new(pw, ph)
            .ok_or_else(|| format!("failed to allocate {pw}x{ph} PDF pixmap"))?;
        render_scene(&scene, &mut pm, scale, &mut self.fonts, &mut self.cache);
        let jpeg = encode_jpeg(&pm, 95)?;
        Ok(build_pdf_bytes(&jpeg, pw, ph, scene.width, scene.height))
    }

    pub fn config(&self) -> &BebouDiagramConfig {
        &self.bebou_config
    }

    pub fn render_options(&self) -> &RenderOptions {
        &self.render_opts
    }

    pub fn inspect(&self) -> (&GraphIR, &LayoutState, &[RoutedEdge], &[LabelPlacement]) {
        (&self.graph, &self.layout, &self.routed, &self.labels)
    }

    pub fn cognitive_load(&self) -> CognitiveLoadReport {
        let bounds = Rect::new(
            self.bounds[0],
            self.bounds[1],
            self.bounds[2],
            self.bounds[3],
        );
        analyze_cognitive_load(&self.graph, &self.layout, &self.routed, &self.labels, &bounds)
    }

    fn refresh_routes_and_bounds(&mut self, smooth_labels: bool) {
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
        self.recompute_bounds();
    }

    fn recompute_bounds(&mut self) {
        let mut min_x = f32::INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut max_y = f32::NEG_INFINITY;

        for i in 0..self.layout.x.len() {
            let x = self.layout.x[i];
            let y = self.layout.y[i];
            let hw = self.layout.w[i] * 0.5;
            let hh = self.layout.h[i] * 0.5;
            min_x = min_x.min(x - hw);
            max_x = max_x.max(x + hw);
            min_y = min_y.min(y - hh);
            max_y = max_y.max(y + hh);
        }
        for gb in &self.layout.group_boxes {
            if gb.width() > 0.0 {
                min_x = min_x.min(gb.min_x);
                min_y = min_y.min(gb.min_y);
                max_x = max_x.max(gb.max_x);
                max_y = max_y.max(gb.max_y);
            }
        }
        for r in &self.routed {
            if r.bounds.width() >= 0.0 && r.bounds.min_x.is_finite() {
                min_x = min_x.min(r.bounds.min_x);
                min_y = min_y.min(r.bounds.min_y);
                max_x = max_x.max(r.bounds.max_x);
                max_y = max_y.max(r.bounds.max_y);
            }
        }
        for lp in &self.labels {
            let r = lp.rect();
            min_x = min_x.min(r.min_x);
            min_y = min_y.min(r.min_y);
            max_x = max_x.max(r.max_x);
            max_y = max_y.max(r.max_y);
        }

        self.bounds = if min_x.is_finite() {
            [min_x - 48.0, min_y - 48.0, max_x + 48.0, max_y + 48.0]
        } else {
            [-200.0, -150.0, 200.0, 150.0]
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use std::time::Instant;

    fn test_engine() -> DiagramEngine {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/fonts");
        let fonts = FontRegistry::from_font_dir(dir).expect("load bundled woff2 fonts");
        DiagramEngine::with_fonts(fonts)
    }

    fn read_fixture(name: &str) -> String {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures")
            .join(name);
        std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("failed to read fixture {}: {e}", path.display()))
    }

    #[test]
    fn scene_text_runs_fit_and_svg_parses_in_resvg() {
        let mut engine = test_engine();
        let src = read_fixture("01_multi_cloud.d2");
        let res = engine.load_source(&src, LoadOptions::default());
        assert!(res.node_count >= 13 && res.edge_count >= 13 && res.group_count >= 4);

        let scene = engine.build_export_scene(ExportSceneOptions::default());
        // Every single text run must satisfy measured_w <= max_w + 1.0.
        for g in &scene.groups {
            assert!(
                g.title_run.measured_w <= g.title_run.max_w + 1.0,
                "group {} title overflow: {} > {}",
                g.id, g.title_run.measured_w, g.title_run.max_w
            );
        }
        for n in &scene.nodes {
            for tr in &n.text_runs {
                assert!(
                    tr.measured_w <= tr.max_w + 1.0,
                    "node {} text {:?} overflow: {} > {}",
                    n.id, tr.text, tr.measured_w, tr.max_w
                );
            }
        }
        for l in &scene.labels {
            for tr in &l.text_runs {
                assert!(
                    tr.measured_w <= tr.max_w + 1.0,
                    "label {} text {:?} overflow: {} > {}",
                    l.edge_idx, tr.text, tr.measured_w, tr.max_w
                );
            }
        }
        if let Some(leg) = &scene.legend {
            for item in &leg.items {
                assert!(
                    item.text_run.measured_w <= item.text_run.max_w + 1.0,
                    "legend text {:?} overflow: {} > {}",
                    item.text_run.text, item.text_run.measured_w, item.text_run.max_w
                );
            }
        }

        let svg = scene_to_svg(&scene);
        let opt = resvg::usvg::Options::default();
        resvg::usvg::Tree::from_str(&svg, &opt)
            .expect("emitted SVG for 01_multi_cloud.d2 must parse cleanly in resvg::usvg");
    }

    #[test]
    fn uml_class_deployment_and_sketch_fixtures_render_cleanly() {
        for name in ["06_uml_class.mmd", "08_uml_deployment.mmd", "17_sketch_paper.d2", "14_minimal_narrow.d2"] {
            let mut engine = test_engine();
            let src = read_fixture(name);
            engine.load_source(&src, LoadOptions::default());
            let scene = engine.build_export_scene(ExportSceneOptions::default());

            if name == "06_uml_class.mmd" {
                assert!(scene.nodes.iter().any(|n| n.is_class_card && !n.dividers.is_empty()));
            }
            if name == "08_uml_deployment.mmd" {
                assert!(
                    scene.groups.iter().any(|g| g.is_deployment && g.bevel_depth > 0.0)
                        || scene.nodes.iter().any(|n| n.is_deployment && n.bevel_depth > 0.0)
                );
            }
            if name == "17_sketch_paper.d2" {
                assert!(scene.sketch_mode);
                assert_eq!(scene.theme_id, ThemeId::Paper);
                assert!(scene.nodes.iter().all(|n| n.sketch_passes.is_some()));
                assert!(scene.groups.iter().all(|g| g.sketch_passes.is_some()));
            }
            if name == "14_minimal_narrow.d2" {
                assert!(scene.width >= 340.0, "narrow diagram width was {}", scene.width);
            }

            let svg = scene_to_svg(&scene);
            let opt = resvg::usvg::Options::default();
            resvg::usvg::Tree::from_str(&svg, &opt)
                .unwrap_or_else(|e| panic!("resvg failed to parse SVG for {name}: {e}"));
        }
    }

    #[test]
    fn render_opaque_alpha_determinism_animation_delta_and_perf() {
        let mut engine = test_engine();
        let src = read_fixture("01_multi_cloud.d2");
        engine.load_source(&src, LoadOptions::default());
        engine.set_viewport(1600.0, 900.0, 1.0);
        engine.fit_view(&FitCameraOptions::default());

        // First render (cold cache).
        assert!(engine.render_viewport(0.0));
        let frame0 = engine.framebuffer().unwrap().data().to_vec();
        assert_eq!(frame0.len(), 1600 * 900 * 4);
        assert!(
            frame0.chunks_exact(4).all(|px| px[3] == 255),
            "all pixels must be fully opaque (alpha == 255)"
        );

        // Determinism: same elapsed_sec produces byte-identical output.
        assert!(engine.render_viewport(0.0));
        let frame0_b = engine.framebuffer().unwrap().data().to_vec();
        assert_eq!(frame0, frame0_b, "render must be byte-deterministic");

        // Animation delta: advancing elapsed_sec produces visible pixel changes + fast cached frame.
        let t_scene = Instant::now();
        let scene1 = engine.build_viewport_scene(0.5);
        let scene_ms = t_scene.elapsed().as_secs_f64() * 1000.0;
        let t_render = Instant::now();
        let mut fb = engine.framebuffer.take().unwrap();
        render_scene(&scene1, &mut fb, engine.dpr, &mut engine.fonts, &mut engine.cache);
        let render_ms = t_render.elapsed().as_secs_f64() * 1000.0;
        engine.framebuffer = Some(fb);
        let frame1 = engine.framebuffer().unwrap().data().to_vec();
        assert_ne!(frame0, frame1, "animated edges must change pixels when elapsed_sec advances");
        eprintln!(
            "01_multi_cloud.d2 1600x900 animated cached frame: total {:.2} ms (build_scene {:.2} ms + render_scene {:.2} ms)",
            scene_ms + render_ms,
            scene_ms,
            render_ms
        );

        // Cold full render timing (clear cache).
        engine.cache.clear();
        let t_cold = Instant::now();
        let mut fb_cold = engine.framebuffer.take().unwrap();
        render_scene(&scene1, &mut fb_cold, engine.dpr, &mut engine.fonts, &mut engine.cache);
        let cold_ms = t_cold.elapsed().as_secs_f64() * 1000.0;
        engine.framebuffer = Some(fb_cold);
        eprintln!("01_multi_cloud.d2 1600x900 cold render_scene: {cold_ms:.2} ms");

        // PNG & PDF exports produce valid signatures.
        let png = engine.export_png(ExportPngOptions::default()).unwrap();
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
        let pdf = engine.export_pdf(2.0).unwrap();
        assert!(pdf.starts_with(b"%PDF-1.4\n"));
        assert!(pdf.ends_with(b"%%EOF"));
    }
}
