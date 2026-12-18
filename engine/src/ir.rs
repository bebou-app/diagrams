//! Language-agnostic intermediate representation (IR) for Topo diagrams.
//!
//! Parsers (currently D2; DOT / Mermaid / Structurizr can target this same IR)
//! emit a `GraphIR` which feeds the force layout, obstacle-aware edge router,
//! and label repulsion solver.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeShape {
    Rectangle,
    Cylinder,
    Queue,
    Diamond,
    Circle,
    Hexagon,
    Class,
    Component,
    Deployment,
    Artifact,
    Package,
}

impl NodeShape {
    pub fn from_str(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "cylinder" | "stored_data" | "db" | "database" => Self::Cylinder,
            "queue" => Self::Queue,
            "diamond" => Self::Diamond,
            "circle" | "oval" | "interface" => Self::Circle,
            "hexagon" => Self::Hexagon,
            "class" | "sql_table" => Self::Class,
            "component" => Self::Component,
            "deployment" | "deployment_node" | "node" | "cube" | "device" => Self::Deployment,
            "artifact" | "document" | "page" => Self::Artifact,
            "package" => Self::Package,
            _ => Self::Rectangle,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Rectangle => "rectangle",
            Self::Cylinder => "cylinder",
            Self::Queue => "queue",
            Self::Diamond => "diamond",
            Self::Circle => "circle",
            Self::Hexagon => "hexagon",
            Self::Class => "class",
            Self::Component => "component",
            Self::Deployment => "deployment",
            Self::Artifact => "artifact",
            Self::Package => "package",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EdgeMarker {
    None,
    Arrow,
    HollowTriangle,
    FilledDiamond,
    HollowDiamond,
}

impl EdgeMarker {
    pub fn from_str(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "none" | "" => Self::None,
            "triangle" | "hollow-triangle" | "hollow_triangle" | "inheritance" | "realization" => {
                Self::HollowTriangle
            }
            "diamond" | "filled-diamond" | "filled_diamond" | "composition" => Self::FilledDiamond,
            "hollow-diamond" | "hollow_diamond" | "aggregation" => Self::HollowDiamond,
            _ => Self::Arrow,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Arrow => "arrow",
            Self::HollowTriangle => "hollow-triangle",
            Self::FilledDiamond => "filled-diamond",
            Self::HollowDiamond => "hollow-diamond",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClassDef {
    pub name: String,
    pub label: Option<String>,
    pub stroke: Option<String>,
}

/// Returns true when a class name denotes the special focal/entry anchor node treatment.
#[inline]
pub fn is_anchor_class(cls: &str) -> bool {
    cls.trim().eq_ignore_ascii_case("anchor")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlowAxis {
    None = 0,
    LeftToRight = 1,
    TopToBottom = 2,
}

impl FlowAxis {
    pub fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::LeftToRight,
            2 => Self::TopToBottom,
            _ => Self::None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoutingMode {
    Orthogonal = 0,
    Curved = 1,
}

impl RoutingMode {
    pub fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Curved,
            _ => Self::Orthogonal,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeCardStyle {
    Bento = 0,
    Stripe = 1,
    Icon = 2,
}

impl NodeCardStyle {
    pub fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Stripe,
            2 => Self::Icon,
            _ => Self::Bento,
        }
    }
}

#[derive(Debug, Clone)]
pub struct LeafNode {
    pub id: String,
    pub label: String,
    pub parent: Option<usize>, // index into GraphIR::groups
    pub icon: String,
    pub shape: NodeShape,
    pub stereotype: String,
    pub fields: Vec<String>,
    pub methods: Vec<String>,
    pub class: String,
    pub stroke: String,
    pub depth: usize,
    pub pinned_pos: Option<(f32, f32)>,
}

#[derive(Debug, Clone)]
pub struct GroupNode {
    pub id: String,
    pub label: String,
    pub parent: Option<usize>, // index into GraphIR::groups
    pub shape: NodeShape,
    pub stereotype: String,
    pub class: String,
    pub stroke: String,
    pub dashed: bool,
    pub depth: usize,
    pub child_leaves: Vec<usize>,
    pub child_groups: Vec<usize>,
    pub all_leaves: Vec<usize>,
    pub all_groups: Vec<usize>, // self + all descendant group indices
}

#[derive(Debug, Clone)]
pub struct EdgeIR {
    pub from: usize, // index into GraphIR::leaves
    pub to: usize,   // index into GraphIR::leaves
    pub label: String,
    pub bidirectional: bool,
    pub undirected: bool,
    pub dashed: bool,
    pub start_marker: EdgeMarker,
    pub end_marker: EdgeMarker,
    pub class: String,
    pub stroke: String,
    /// Precomputed flag for bypass/skip arcs (avoids hot-loop string allocations).
    pub is_residual: bool,
    /// Precomputed flag for explicit retry/DLQ back-edges ignored when computing flow depth.
    pub is_back_edge: bool,
}

#[derive(Debug, Clone)]
pub struct GraphIR {
    pub syntax: String,
    pub leaves: Vec<LeafNode>,
    pub groups: Vec<GroupNode>, // ordered deepest-first for bottom-up passes
    pub root_leaves: Vec<usize>,
    pub root_groups: Vec<usize>,
    pub edges: Vec<EdgeIR>,
    pub classes: Vec<ClassDef>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Copy)]
pub struct Rect {
    pub min_x: f32,
    pub min_y: f32,
    pub max_x: f32,
    pub max_y: f32,
}

impl Rect {
    pub const fn new(min_x: f32, min_y: f32, max_x: f32, max_y: f32) -> Self {
        Self { min_x, min_y, max_x, max_y }
    }

    pub fn from_center(cx: f32, cy: f32, w: f32, h: f32) -> Self {
        Self {
            min_x: cx - w * 0.5,
            min_y: cy - h * 0.5,
            max_x: cx + w * 0.5,
            max_y: cy + h * 0.5,
        }
    }

    #[inline]
    pub fn width(&self) -> f32 {
        self.max_x - self.min_x
    }

    #[inline]
    pub fn height(&self) -> f32 {
        self.max_y - self.min_y
    }

    #[inline]
    pub fn cx(&self) -> f32 {
        (self.min_x + self.max_x) * 0.5
    }

    #[inline]
    pub fn cy(&self) -> f32 {
        (self.min_y + self.max_y) * 0.5
    }

    #[inline]
    pub fn expand(&self, pad_x: f32, pad_y: f32) -> Self {
        Self {
            min_x: self.min_x - pad_x,
            min_y: self.min_y - pad_y,
            max_x: self.max_x + pad_x,
            max_y: self.max_y + pad_y,
        }
    }

    #[inline]
    pub fn translate(&self, dx: f32, dy: f32) -> Self {
        Self {
            min_x: self.min_x + dx,
            min_y: self.min_y + dy,
            max_x: self.max_x + dx,
            max_y: self.max_y + dy,
        }
    }

    #[inline]
    pub fn overlap_area(&self, other: &Self) -> f32 {
        let ox = self.max_x.min(other.max_x) - self.min_x.max(other.min_x);
        let oy = self.max_y.min(other.max_y) - self.min_y.max(other.min_y);
        if ox > 0.0 && oy > 0.0 { ox * oy } else { 0.0 }
    }

    #[inline]
    pub fn intersects(&self, other: &Self) -> bool {
        self.min_x < other.max_x
            && self.max_x > other.min_x
            && self.min_y < other.max_y
            && self.max_y > other.min_y
    }

    #[inline]
    pub fn contains_point(&self, x: f32, y: f32) -> bool {
        x >= self.min_x && x <= self.max_x && y >= self.min_y && y <= self.max_y
    }
}

#[derive(Debug, Clone, Copy)]
pub struct LayoutConfig {
    pub repulsion: f32,
    pub spring_len: f32,
    pub group_cohesion: f32,
    pub zone_gap: f32,
    pub flow_axis: FlowAxis,
    pub flow_bias: f32,
    pub edge_repulsion: f32,
    pub routing: RoutingMode,
    pub card_style: NodeCardStyle,
}

impl Default for LayoutConfig {
    fn default() -> Self {
        Self::preset_zones()
    }
}

impl LayoutConfig {
    pub fn preset_organic() -> Self {
        Self {
            repulsion: 5400.0,
            spring_len: 190.0,
            group_cohesion: 0.16,
            zone_gap: 48.0,
            flow_axis: FlowAxis::None,
            flow_bias: 0.0,
            edge_repulsion: 1.0,
            routing: RoutingMode::Curved,
            card_style: NodeCardStyle::Bento,
        }
    }

    pub fn preset_zones() -> Self {
        Self {
            repulsion: 5000.0,
            spring_len: 185.0,
            group_cohesion: 0.28,
            zone_gap: 64.0,
            flow_axis: FlowAxis::LeftToRight,
            flow_bias: 0.36,
            edge_repulsion: 1.0,
            routing: RoutingMode::Orthogonal,
            card_style: NodeCardStyle::Bento,
        }
    }

    pub fn preset_flow_lr() -> Self {
        Self {
            repulsion: 4600.0,
            spring_len: 195.0,
            group_cohesion: 0.24,
            zone_gap: 60.0,
            flow_axis: FlowAxis::LeftToRight,
            flow_bias: 0.48,
            edge_repulsion: 1.0,
            routing: RoutingMode::Orthogonal,
            card_style: NodeCardStyle::Bento,
        }
    }

    pub fn preset_pedagogic_tb() -> Self {
        Self {
            repulsion: 4200.0,
            spring_len: 174.0,
            group_cohesion: 0.26,
            zone_gap: 66.0,
            flow_axis: FlowAxis::TopToBottom,
            flow_bias: 0.62,
            edge_repulsion: 0.9,
            routing: RoutingMode::Orthogonal,
            card_style: NodeCardStyle::Bento,
        }
    }
}

/// Parse a Bebou tag position directive from comment body text (after `#` or `%%`).
///
/// Canonical form: `@bebou pos <node_id>: <x>,<y>`
/// Also accepts `@bebou:pos <node_id>: <x>,<y>`.
pub fn parse_bebou_pos_tag(comment_body: &str) -> Option<(String, (f32, f32))> {
    let trimmed = comment_body.trim();
    let after_ns = trimmed.strip_prefix("@bebou")?;
    let after_kind = if let Some(rest) = after_ns.strip_prefix(':') {
        let rest = rest.trim_start();
        let rest = rest.strip_prefix("pos")?;
        if !rest.starts_with(char::is_whitespace) {
            return None;
        }
        rest
    } else if after_ns.starts_with(char::is_whitespace) {
        let rest = after_ns.trim_start();
        let rest = rest.strip_prefix("pos")?;
        if !rest.starts_with(char::is_whitespace) {
            return None;
        }
        rest
    } else {
        return None;
    };

    let rest = after_kind.trim();
    let (id_raw, coords_raw) = rest.rsplit_once(':')?;
    let id = id_raw.trim();
    if id.is_empty() {
        return None;
    }
    let mut parts = coords_raw.split(',');
    let x_str = parts.next()?.trim();
    let y_str = parts.next()?.trim();
    if parts.next().is_some() {
        return None;
    }
    let x: f32 = x_str.parse().ok()?;
    let y: f32 = y_str.parse().ok()?;
    if !x.is_finite() || !y.is_finite() || x.abs() > 100_000.0 || y.abs() > 100_000.0 {
        return None;
    }
    Some((id.to_string(), (x, y)))
}

/// Deterministic FNV-1a 32-bit hash normalized to [0, 1).
pub fn hash01(s: &str) -> f32 {
    let mut h: u32 = 2166136261;
    for b in s.as_bytes() {
        h ^= *b as u32;
        h = h.wrapping_mul(16777619);
    }
    ((h % 10000) as f32) / 10000.0
}

/// Allocation-free deterministic integer hash normalized to [-0.5, 0.5).
#[inline]
pub fn mix_signed(a: u32, b: u32, c: u32) -> f32 {
    let mut x = a
        .wrapping_mul(0x9E37_79B1)
        ^ b.wrapping_mul(0x85EB_CA77)
        ^ c.wrapping_mul(0xC2B2_AE3D);
    x ^= x >> 15;
    x = x.wrapping_mul(0x2C1B_3C6D);
    x ^= x >> 12;
    ((x & 0xFFFF) as f32) / 65536.0 - 0.5
}
