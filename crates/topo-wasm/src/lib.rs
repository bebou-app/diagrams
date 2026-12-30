//! WebAssembly bindings exposing `DiagramEngine` as `TopoWasmStudio`.
//!
//! Fonts are NOT bundled into the `.wasm` binary; the web host fetches
//! `/fonts/*.woff2` in parallel and calls [`TopoWasmStudio::register_font_bytes`].
//! All JSON payloads use camelCase keys to match the TypeScript UI directly.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use wasm_bindgen::prelude::*;

use topo_core::bebou_tags::{
    BebouDiagramConfig, DiagramSyntax, PinnedNodePosition, detect_diagram_syntax,
    find_stale_bebou_pos_tags, parse_bebou_config, rebind_bebou_pos_tag, remove_bebou_pos_tags,
    strip_bebou_pos_tags, sync_bebou_config_tags, sync_live_bebou_pos_tags,
};
use topo_core::camera::{Camera, FitCameraOptions};
use topo_core::engine::{
    DiagramEngine, ExportPngOptions, LoadOptions, PointerAction, RenderOptions,
};
use topo_core::ir::{GraphIR, NodeCardStyle, RoutingMode};
use topo_core::semantics::{
    LegendData, ResolvedClassPalette, ThemeSwatch, build_class_palette, compute_legend_data,
    get_theme_swatches,
};
use topo_core::themes::{DiagramTheme, FORCE_PRESETS, ForcePreset, THEME_LIST, ThemeId, get_theme};

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct LoadOptionsInput {
    preserve_positions: bool,
    settle_ticks: Option<u32>,
    theme_override: Option<String>,
    reset_to_defaults: bool,
    preset: Option<u8>,
    routing: Option<u8>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct RenderOptionsInput {
    theme_id: Option<String>,
    card_style: Option<u8>,
    show_grid: Option<bool>,
    show_labels: Option<bool>,
    show_legend: Option<bool>,
    animate_edges: Option<bool>,
    sketch_mode: Option<bool>,
    class_overrides: Option<HashMap<String, String>>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct ExportPngOptionsInput {
    scale: Option<f32>,
    animate_edges: Option<bool>,
    elapsed_sec: Option<f32>,
    width: Option<f32>,
    height: Option<f32>,
    camera: Option<Camera>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct NodeMetaJson<'a> {
    id: &'a str,
    label: &'a str,
    icon: &'a str,
    shape: &'static str,
    stereotype: &'a str,
    fields: &'a [String],
    methods: &'a [String],
    cls: &'a str,
    stroke: &'a str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct GroupMetaJson<'a> {
    id: &'a str,
    label: &'a str,
    shape: &'static str,
    stereotype: &'a str,
    cls: &'a str,
    stroke: &'a str,
    dashed: bool,
    depth: usize,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct EdgeMetaJson<'a> {
    from: usize,
    to: usize,
    label: &'a str,
    bidirectional: bool,
    undirected: bool,
    dashed: bool,
    start_marker: &'static str,
    end_marker: &'static str,
    cls: &'a str,
    stroke: &'a str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ClassDefMetaJson<'a> {
    name: &'a str,
    label: &'a str,
    stroke: &'a str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct GraphMetadataJson<'a> {
    syntax: &'a str,
    nodes: Vec<NodeMetaJson<'a>>,
    groups: Vec<GroupMetaJson<'a>>,
    edges: Vec<EdgeMetaJson<'a>>,
    classes: Vec<ClassDefMetaJson<'a>>,
    warnings: &'a [String],
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct LoadResponse<'a> {
    metadata: GraphMetadataJson<'a>,
    config: &'a BebouDiagramConfig,
    stale_pins: Vec<PinnedNodePosition>,
    palette: ResolvedClassPalette,
    legend: LegendData,
    pinned_count: usize,
    pinned_ids: Vec<String>,
    bounds: [f32; 4],
    camera: Camera,
    syntax: DiagramSyntax,
    warnings: &'a [String],
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PointerMoveResponse {
    cursor: &'static str,
    dirty: bool,
    hover_node: Option<usize>,
    hover_group: Option<usize>,
    dragging: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PointerUpResponse {
    dirty: bool,
    pins_changed: bool,
    pinned_count: usize,
    pinned_ids: Vec<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct DoubleClickResponse {
    toggled: bool,
    pinned_count: usize,
    pinned_ids: Vec<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ThemeWithSwatches {
    #[serde(flatten)]
    theme: DiagramTheme,
    swatches: &'static [ThemeSwatch; 15],
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ThemesAndPresetsResponse {
    themes: Vec<ThemeWithSwatches>,
    presets: &'static [ForcePreset; 4],
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PaletteAndLegendResponse {
    palette: ResolvedClassPalette,
    legend: LegendData,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct StateSnapshotResponse {
    theme: ThemeId,
    routing: u8,
    card_style: u8,
    sketch_mode: bool,
    show_grid: bool,
    show_edge_labels: bool,
    show_legend: bool,
    animate_edges: bool,
    node_count: usize,
    edge_count: usize,
    group_count: usize,
    pinned_count: usize,
    pinned_ids: Vec<String>,
}

#[derive(Clone, Copy)]
enum ActiveDrag {
    None,
    Pan,
    Node {
        idx: usize,
        was_pinned: bool,
        moved: bool,
        start_sx: f32,
        start_sy: f32,
        last_sx: f32,
        last_sy: f32,
    },
    Group {
        moved: bool,
        last_sx: f32,
        last_sy: f32,
    },
}

#[wasm_bindgen]
pub struct TopoWasmStudio {
    engine: DiagramEngine,
    drag: ActiveDrag,
    pins_before_drag: Vec<PinnedNodePosition>,
}

impl Default for TopoWasmStudio {
    fn default() -> Self {
        Self::new()
    }
}

#[wasm_bindgen]
impl TopoWasmStudio {
    #[wasm_bindgen(constructor)]
    pub fn new() -> Self {
        Self {
            engine: DiagramEngine::new(),
            drag: ActiveDrag::None,
            pins_before_drag: Vec::new(),
        }
    }

    pub fn register_font_bytes(&mut self, bytes: &[u8]) -> bool {
        self.engine.register_woff2(bytes).is_ok()
    }

    pub fn load_source(&mut self, source: &str, opts_json: &str) -> String {
        let input: LoadOptionsInput = if opts_json.trim().is_empty() {
            LoadOptionsInput::default()
        } else {
            serde_json::from_str(opts_json).unwrap_or_default()
        };

        let syntax = detect_diagram_syntax(source);
        let parsed = parse_bebou_config(source, syntax);

        let load_opts = LoadOptions {
            preserve_positions: input.preserve_positions,
            theme_override: input.theme_override.as_deref().and_then(ThemeId::from_str_id),
            reset_to_defaults: input.reset_to_defaults,
            settle_ticks: input.settle_ticks,
        };

        self.drag = ActiveDrag::None;
        self.pins_before_drag.clear();

        let _ = self.engine.load_source(source, load_opts);

        // Apply caller-supplied preset/routing fallback when source tags do not specify them.
        if let Some(preset) = input.preset {
            if parsed.preset.is_none() {
                let p = preset.min(3);
                if self.engine.config().preset != p || input.reset_to_defaults {
                    self.engine.set_preset(p);
                }
            }
        }
        if let Some(routing) = input.routing {
            if parsed.routing.is_none() {
                self.engine.set_routing_mode(RoutingMode::from_u8(routing));
            }
        }

        let (graph, layout, _, _) = self.engine.inspect();
        let metadata = build_metadata_json(graph);
        let leaf_ids: Vec<&str> = graph.leaves.iter().map(|l| l.id.as_str()).collect();
        let stale_pins = find_stale_bebou_pos_tags(source, leaf_ids, syntax);
        let render_opts = self.engine.render_options();
        let theme = get_theme(render_opts.theme_id);
        let palette = build_class_palette(graph, theme, Some(&render_opts.class_overrides));
        let legend = compute_legend_data(graph, theme, Some(&render_opts.class_overrides));
        let pinned_ids = collect_pinned_ids(graph, &layout.pinned);
        let pinned_count = pinned_ids.len();

        let resp = LoadResponse {
            metadata,
            config: self.engine.config(),
            stale_pins,
            palette,
            legend,
            pinned_count,
            pinned_ids,
            bounds: self.engine.bounds(),
            camera: self.engine.camera(),
            syntax,
            warnings: &graph.warnings,
        };
        serde_json::to_string(&resp).unwrap_or_else(|_| "{}".to_string())
    }

    pub fn tick(&mut self, steps: u32) -> bool {
        self.engine.tick(steps)
    }

    pub fn alpha(&self) -> f32 {
        self.engine.inspect().1.alpha
    }

    pub fn last_rms(&self) -> f32 {
        self.engine.inspect().1.last_rms
    }

    pub fn set_preset(&mut self, preset_id: u8) {
        self.engine.set_preset(preset_id);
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
        self.engine.set_forces(
            repulsion,
            spring_len,
            group_cohesion,
            zone_gap,
            flow_axis,
            flow_bias,
            edge_repulsion,
        );
    }

    pub fn set_routing_mode(&mut self, mode: u8) {
        self.engine.set_routing_mode(RoutingMode::from_u8(mode));
    }

    pub fn set_card_style(&mut self, style: u8) {
        self.engine.set_card_style(NodeCardStyle::from_u8(style));
    }

    pub fn set_render_options(&mut self, opts_json: &str) {
        if opts_json.trim().is_empty() {
            return;
        }
        let Ok(input) = serde_json::from_str::<RenderOptionsInput>(opts_json) else {
            return;
        };
        let mut next: RenderOptions = self.engine.render_options().clone();
        if let Some(theme_id) = input.theme_id.as_deref().and_then(ThemeId::from_str_id) {
            next.theme_id = theme_id;
        }
        if let Some(style) = input.card_style {
            next.card_style = NodeCardStyle::from_u8(style);
        }
        if let Some(v) = input.show_grid {
            next.show_grid = v;
        }
        if let Some(v) = input.show_labels {
            next.show_labels = v;
        }
        if let Some(v) = input.show_legend {
            next.show_legend = v;
        }
        if let Some(v) = input.animate_edges {
            next.animate_edges = v;
        }
        if let Some(v) = input.sketch_mode {
            next.sketch_mode = v;
        }
        if let Some(overrides) = input.class_overrides {
            next.class_overrides = overrides;
        }
        self.engine.set_render_options(next);
    }

    pub fn scramble(&mut self, seed: u32) {
        self.engine.scramble(seed);
    }

    pub fn reheat(&mut self, level: f32) {
        self.engine.reheat(level);
    }

    pub fn unpin_all(&mut self) {
        self.engine.unpin_all();
    }

    pub fn set_viewport(&mut self, css_w: f32, css_h: f32, dpr: f32) {
        self.engine.set_viewport(css_w, css_h, dpr);
    }

    pub fn fit_view(&mut self, pad_top: f32, pad_bottom: f32, pad_side: f32) {
        let opts = FitCameraOptions {
            padding: None,
            pad_top: Some(pad_top),
            pad_bottom: Some(pad_bottom),
            pad_side: Some(pad_side),
            min_zoom: None,
            max_zoom: None,
        };
        let _ = self.engine.fit_view(&opts);
    }

    pub fn set_camera(&mut self, x: f32, y: f32, zoom: f32) {
        if x.is_finite() && y.is_finite() && zoom.is_finite() {
            self.engine.set_camera(Camera {
                x,
                y,
                zoom: zoom.clamp(0.15, 2.6),
            });
        }
    }

    pub fn get_camera_json(&self) -> String {
        serde_json::to_string(&self.engine.camera()).unwrap_or_else(|_| "{}".to_string())
    }

    pub fn get_bounds_json(&self) -> String {
        serde_json::to_string(&self.engine.bounds()).unwrap_or_else(|_| "[]".to_string())
    }

    pub fn pan_by(&mut self, dx_css: f32, dy_css: f32) {
        self.engine.pan_by(dx_css, dy_css);
    }

    pub fn zoom_at(&mut self, sx_css: f32, sy_css: f32, factor: f32) {
        self.engine.zoom_at(sx_css, sy_css, factor);
    }

    pub fn pointer_down(&mut self, sx: f32, sy: f32) -> bool {
        let pinned_snapshot = self.snapshot_pinned_positions();
        let was_pinned_vec = self.engine.inspect().1.pinned.clone();
        let action = self.engine.pointer_down(sx, sy);
        match action {
            PointerAction::DragNode(idx) => {
                let was_pinned = was_pinned_vec.get(idx).copied().unwrap_or(false);
                self.pins_before_drag = pinned_snapshot;
                self.drag = ActiveDrag::Node {
                    idx,
                    was_pinned,
                    moved: false,
                    start_sx: sx,
                    start_sy: sy,
                    last_sx: sx,
                    last_sy: sy,
                };
                true
            }
            PointerAction::DragGroup(_) => {
                self.pins_before_drag = pinned_snapshot;
                self.drag = ActiveDrag::Group {
                    moved: false,
                    last_sx: sx,
                    last_sy: sy,
                };
                true
            }
            PointerAction::Pan => {
                self.pins_before_drag.clear();
                self.drag = ActiveDrag::Pan;
                false
            }
            PointerAction::None | PointerAction::HoverChanged => {
                self.pins_before_drag.clear();
                self.drag = ActiveDrag::None;
                false
            }
        }
    }

    pub fn pointer_move(&mut self, sx: f32, sy: f32) -> String {
        let action = self.engine.pointer_move(sx, sy);
        let (dirty, dragging, cursor) = match &mut self.drag {
            ActiveDrag::Node {
                moved,
                start_sx,
                start_sy,
                last_sx,
                last_sy,
                ..
            } => {
                if (sx - *start_sx).hypot(sy - *start_sy) > 0.5 || (sx - *last_sx).hypot(sy - *last_sy) > 0.0 {
                    *moved = true;
                }
                *last_sx = sx;
                *last_sy = sy;
                (true, true, "grabbing")
            }
            ActiveDrag::Group {
                moved,
                last_sx,
                last_sy,
            } => {
                if (sx - *last_sx).hypot(sy - *last_sy) > 0.5 {
                    *moved = true;
                }
                *last_sx = sx;
                *last_sy = sy;
                (true, true, "grabbing")
            }
            ActiveDrag::Pan => (true, true, "grabbing"),
            ActiveDrag::None => {
                let ro = self.engine.render_options();
                let hovering = ro.hover_node.is_some() || ro.hover_group.is_some();
                let c = if hovering { "pointer" } else { "grab" };
                (action == PointerAction::HoverChanged, false, c)
            }
        };
        let ro = self.engine.render_options();
        let resp = PointerMoveResponse {
            cursor,
            dirty,
            hover_node: ro.hover_node,
            hover_group: ro.hover_group,
            dragging,
        };
        serde_json::to_string(&resp).unwrap_or_else(|_| "{}".to_string())
    }

    pub fn pointer_up(&mut self, shift_key: bool) -> String {
        let prev_drag = self.drag;
        let pins_before = std::mem::take(&mut self.pins_before_drag);
        self.drag = ActiveDrag::None;

        let _ = self.engine.pointer_up();

        let dirty = !matches!(prev_drag, ActiveDrag::None);
        if let ActiveDrag::Node {
            idx,
            was_pinned,
            last_sx,
            last_sy,
            ..
        } = prev_drag
        {
            // Match UI contract: shift-release pins at drop point; already-pinned nodes stay pinned.
            let keep_pinned = was_pinned || shift_key;
            let actual_pinned = self
                .engine
                .inspect()
                .1
                .pinned
                .get(idx)
                .copied()
                .unwrap_or(false);
            if actual_pinned != keep_pinned {
                let _ = self.engine.double_click(last_sx, last_sy);
            }
        }

        let pins_after = self.snapshot_pinned_positions();
        let pins_changed = pinned_positions_changed(&pins_before, &pins_after);
        let pinned_ids = pins_after.into_iter().map(|p| p.id).collect::<Vec<_>>();
        let pinned_count = pinned_ids.len();

        let resp = PointerUpResponse {
            dirty,
            pins_changed,
            pinned_count,
            pinned_ids,
        };
        serde_json::to_string(&resp).unwrap_or_else(|_| "{}".to_string())
    }

    pub fn double_click(&mut self, sx: f32, sy: f32) -> String {
        let before = self.engine.inspect().1.pinned.clone();
        let _ = self.engine.double_click(sx, sy);
        let (graph, layout, _, _) = self.engine.inspect();
        let toggled = before != layout.pinned;
        let pinned_ids = collect_pinned_ids(graph, &layout.pinned);
        let pinned_count = pinned_ids.len();
        let resp = DoubleClickResponse {
            toggled,
            pinned_count,
            pinned_ids,
        };
        serde_json::to_string(&resp).unwrap_or_else(|_| "{}".to_string())
    }

    pub fn render_frame(&mut self, elapsed_sec: f32) -> bool {
        self.engine.render_viewport(elapsed_sec)
    }

    /// Pointer to the `tiny-skia` RGBA8 framebuffer (premultiplied; opaque `alpha == 255` invariant
    /// guarantees byte-identical straight RGBA8 for direct `ImageData` blitting).
    pub fn framebuffer_ptr(&self) -> *const u8 {
        self.engine
            .framebuffer()
            .map_or(std::ptr::null(), |pm| pm.data().as_ptr())
    }

    pub fn framebuffer_len(&self) -> usize {
        self.engine.framebuffer().map_or(0, |pm| pm.data().len())
    }

    pub fn framebuffer_width(&self) -> u32 {
        self.engine.framebuffer().map_or(0, |pm| pm.width())
    }

    pub fn framebuffer_height(&self) -> u32 {
        self.engine.framebuffer().map_or(0, |pm| pm.height())
    }

    pub fn export_svg(&mut self) -> String {
        self.engine.export_svg()
    }

    pub fn export_png(&mut self, opts_json: &str) -> Result<Vec<u8>, JsValue> {
        let input: ExportPngOptionsInput = if opts_json.trim().is_empty() {
            ExportPngOptionsInput::default()
        } else {
            serde_json::from_str(opts_json)
                .map_err(|e| JsValue::from_str(&format!("invalid export_png options: {e}")))?
        };
        let opts = ExportPngOptions {
            scale: input.scale.unwrap_or(2.0),
            width: input.width,
            height: input.height,
            camera: input.camera,
            animate_edges: input.animate_edges.unwrap_or(false),
            elapsed_sec: input.elapsed_sec.unwrap_or(0.0),
        };
        self.engine.export_png(opts).map_err(|e| JsValue::from_str(&e))
    }

    pub fn export_pdf(&mut self, scale: f32) -> Result<Vec<u8>, JsValue> {
        self.engine.export_pdf(scale).map_err(|e| JsValue::from_str(&e))
    }

    pub fn sync_config_tags(&self, source: &str) -> String {
        let syntax = detect_diagram_syntax(source);
        sync_bebou_config_tags(source, self.engine.config(), syntax)
    }

    pub fn sync_pos_tags(&self, source: &str) -> String {
        let syntax = detect_diagram_syntax(source);
        let pinned = self.snapshot_pinned_positions();
        let (graph, _, _, _) = self.engine.inspect();
        let leaf_ids: Vec<&str> = graph.leaves.iter().map(|l| l.id.as_str()).collect();
        sync_live_bebou_pos_tags(source, &pinned, leaf_ids, syntax)
    }

    pub fn rebind_stale_pin(&self, source: &str, stale_id: &str, target_id: &str) -> String {
        let syntax = detect_diagram_syntax(source);
        rebind_bebou_pos_tag(source, stale_id, target_id, syntax)
    }

    pub fn remove_stale_pins(&self, source: &str, ids_json: &str) -> String {
        let syntax = detect_diagram_syntax(source);
        let ids: Vec<String> = serde_json::from_str(ids_json).unwrap_or_default();
        remove_bebou_pos_tags(source, ids.iter().map(String::as_str), syntax)
    }

    pub fn strip_pos_tags(&self, source: &str) -> String {
        let syntax = detect_diagram_syntax(source);
        strip_bebou_pos_tags(source, syntax)
    }

    pub fn find_stale_pins_json(&self, source: &str) -> String {
        let syntax = detect_diagram_syntax(source);
        let (graph, _, _, _) = self.engine.inspect();
        let leaf_ids: Vec<&str> = graph.leaves.iter().map(|l| l.id.as_str()).collect();
        let stale = find_stale_bebou_pos_tags(source, leaf_ids, syntax);
        serde_json::to_string(&stale).unwrap_or_else(|_| "[]".to_string())
    }

    pub fn themes_and_presets_json(&self) -> String {
        let themes = THEME_LIST
            .iter()
            .copied()
            .map(|theme| ThemeWithSwatches {
                swatches: get_theme_swatches(theme.id),
                theme,
            })
            .collect();
        let resp = ThemesAndPresetsResponse {
            themes,
            presets: &FORCE_PRESETS,
        };
        serde_json::to_string(&resp).unwrap_or_else(|_| "{}".to_string())
    }

    pub fn palette_and_legend_json(&self) -> String {
        let (graph, _, _, _) = self.engine.inspect();
        let render_opts = self.engine.render_options();
        let theme = get_theme(render_opts.theme_id);
        let palette = build_class_palette(graph, theme, Some(&render_opts.class_overrides));
        let legend = compute_legend_data(graph, theme, Some(&render_opts.class_overrides));
        let resp = PaletteAndLegendResponse { palette, legend };
        serde_json::to_string(&resp).unwrap_or_else(|_| "{}".to_string())
    }

    pub fn state_json(&self) -> String {
        let (graph, layout, _, _) = self.engine.inspect();
        let cfg = self.engine.config();
        let ro = self.engine.render_options();
        let pinned_ids = collect_pinned_ids(graph, &layout.pinned);
        let pinned_count = pinned_ids.len();
        let resp = StateSnapshotResponse {
            theme: ro.theme_id,
            routing: cfg.routing,
            card_style: ro.card_style as u8,
            sketch_mode: ro.sketch_mode,
            show_grid: ro.show_grid,
            show_edge_labels: ro.show_labels,
            show_legend: ro.show_legend,
            animate_edges: ro.animate_edges,
            node_count: graph.leaves.len(),
            edge_count: graph.edges.len(),
            group_count: graph.groups.len(),
            pinned_count,
            pinned_ids,
        };
        serde_json::to_string(&resp).unwrap_or_else(|_| "{}".to_string())
    }
}

impl TopoWasmStudio {
    fn snapshot_pinned_positions(&self) -> Vec<PinnedNodePosition> {
        let (graph, layout, _, _) = self.engine.inspect();
        let mut out = Vec::new();
        for (i, leaf) in graph.leaves.iter().enumerate() {
            if layout.pinned.get(i).copied().unwrap_or(false) {
                let x = layout.x.get(i).copied().unwrap_or(0.0);
                let y = layout.y.get(i).copied().unwrap_or(0.0);
                if x.is_finite() && y.is_finite() {
                    out.push(PinnedNodePosition {
                        id: leaf.id.clone(),
                        x,
                        y,
                    });
                }
            }
        }
        out
    }
}

fn collect_pinned_ids(graph: &GraphIR, pinned: &[bool]) -> Vec<String> {
    let mut ids = Vec::new();
    for (i, leaf) in graph.leaves.iter().enumerate() {
        if pinned.get(i).copied().unwrap_or(false) {
            ids.push(leaf.id.clone());
        }
    }
    ids
}

fn pinned_positions_changed(a: &[PinnedNodePosition], b: &[PinnedNodePosition]) -> bool {
    if a.len() != b.len() {
        return true;
    }
    a.iter().zip(b.iter()).any(|(p, q)| {
        p.id != q.id || (p.x - q.x).abs() > 0.01 || (p.y - q.y).abs() > 0.01
    })
}

fn build_metadata_json(graph: &GraphIR) -> GraphMetadataJson<'_> {
    GraphMetadataJson {
        syntax: &graph.syntax,
        nodes: graph
            .leaves
            .iter()
            .map(|n| NodeMetaJson {
                id: &n.id,
                label: &n.label,
                icon: &n.icon,
                shape: n.shape.as_str(),
                stereotype: &n.stereotype,
                fields: &n.fields,
                methods: &n.methods,
                cls: &n.class,
                stroke: &n.stroke,
            })
            .collect(),
        groups: graph
            .groups
            .iter()
            .map(|g| GroupMetaJson {
                id: &g.id,
                label: &g.label,
                shape: g.shape.as_str(),
                stereotype: &g.stereotype,
                cls: &g.class,
                stroke: &g.stroke,
                dashed: g.dashed,
                depth: g.depth,
            })
            .collect(),
        edges: graph
            .edges
            .iter()
            .map(|e| EdgeMetaJson {
                from: e.from,
                to: e.to,
                label: &e.label,
                bidirectional: e.bidirectional,
                undirected: e.undirected,
                dashed: e.dashed,
                start_marker: e.start_marker.as_str(),
                end_marker: e.end_marker.as_str(),
                cls: &e.class,
                stroke: &e.stroke,
            })
            .collect(),
        classes: graph
            .classes
            .iter()
            .map(|c| ClassDefMetaJson {
                name: &c.name,
                label: c.label.as_deref().unwrap_or(""),
                stroke: c.stroke.as_deref().unwrap_or(""),
            })
            .collect(),
        warnings: &graph.warnings,
    }
}
