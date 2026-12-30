//! Theme tokens, force presets, and color parsing helpers (exact port of `src/lib/themes.ts`).

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ThemeId {
    #[default]
    Swiss,
    Bento,
    Blueprint,
    Paper,
    Darkops,
}

impl ThemeId {
    pub const ALL: [ThemeId; 5] = [
        ThemeId::Swiss,
        ThemeId::Bento,
        ThemeId::Blueprint,
        ThemeId::Paper,
        ThemeId::Darkops,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            ThemeId::Swiss => "swiss",
            ThemeId::Bento => "bento",
            ThemeId::Blueprint => "blueprint",
            ThemeId::Paper => "paper",
            ThemeId::Darkops => "darkops",
        }
    }

    pub fn from_str_id(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "swiss" => Some(ThemeId::Swiss),
            "bento" => Some(ThemeId::Bento),
            "blueprint" => Some(ThemeId::Blueprint),
            "paper" => Some(ThemeId::Paper),
            "darkops" => Some(ThemeId::Darkops),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GridType {
    Dots,
    Lines,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Rgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Rgba {
    pub const fn new(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }

    pub fn alpha_f32(self) -> f32 {
        self.a as f32 / 255.0
    }

    pub fn to_hex(self) -> String {
        format!("#{:02X}{:02X}{:02X}", self.r, self.g, self.b)
    }

    pub fn to_css(self) -> String {
        if self.a == 255 {
            self.to_hex()
        } else {
            format!(
                "rgba({}, {}, {}, {:.3})",
                self.r,
                self.g,
                self.b,
                self.a as f32 / 255.0
            )
        }
    }
}

/// Parse `#RGB`, `#RRGGBB`, `#RRGGBBAA`, `rgb(r, g, b)`, `rgba(r, g, b, a)`, or `transparent`.
pub fn parse_color_rgba(input: &str) -> Option<Rgba> {
    let s = input.trim();
    if s.eq_ignore_ascii_case("transparent") {
        return Some(Rgba::new(0, 0, 0, 0));
    }
    if let Some(hex) = s.strip_prefix('#') {
        return match hex.len() {
            3 => {
                let r = u8::from_str_radix(&hex[0..1], 16).ok()?;
                let g = u8::from_str_radix(&hex[1..2], 16).ok()?;
                let b = u8::from_str_radix(&hex[2..3], 16).ok()?;
                Some(Rgba::rgb(r * 17, g * 17, b * 17))
            }
            6 => {
                let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
                let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
                let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
                Some(Rgba::rgb(r, g, b))
            }
            8 => {
                let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
                let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
                let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
                let a = u8::from_str_radix(&hex[6..8], 16).ok()?;
                Some(Rgba::new(r, g, b, a))
            }
            _ => None,
        };
    }
    let lower = s.to_ascii_lowercase();
    if let Some(inner) = lower
        .strip_prefix("rgba(")
        .and_then(|t| t.strip_suffix(')'))
    {
        let parts: Vec<&str> = inner.split(',').map(str::trim).collect();
        if parts.len() != 4 {
            return None;
        }
        let r = parts[0].parse::<f32>().ok()?.round().clamp(0.0, 255.0) as u8;
        let g = parts[1].parse::<f32>().ok()?.round().clamp(0.0, 255.0) as u8;
        let b = parts[2].parse::<f32>().ok()?.round().clamp(0.0, 255.0) as u8;
        let a = (parts[3].parse::<f32>().ok()?.clamp(0.0, 1.0) * 255.0).round() as u8;
        return Some(Rgba::new(r, g, b, a));
    }
    if let Some(inner) = lower
        .strip_prefix("rgb(")
        .and_then(|t| t.strip_suffix(')'))
    {
        let parts: Vec<&str> = inner.split(',').map(str::trim).collect();
        if parts.len() != 3 {
            return None;
        }
        let r = parts[0].parse::<f32>().ok()?.round().clamp(0.0, 255.0) as u8;
        let g = parts[1].parse::<f32>().ok()?.round().clamp(0.0, 255.0) as u8;
        let b = parts[2].parse::<f32>().ok()?.round().clamp(0.0, 255.0) as u8;
        return Some(Rgba::rgb(r, g, b));
    }
    None
}

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiagramTheme {
    pub id: ThemeId,
    pub name: &'static str,
    pub dark: bool,
    pub canvas_bg: &'static str,
    pub grid_color: &'static str,
    pub grid_type: GridType,
    pub group_fill: &'static str,
    pub group_fill_nested: &'static str,
    pub group_stroke: &'static str,
    pub group_dash: &'static [f32],
    pub group_radius: f32,
    pub group_header_bg: &'static str,
    pub group_title: &'static str,
    pub node_fill: &'static str,
    pub node_stroke: &'static str,
    pub node_stroke_width: f32,
    pub node_shadow: &'static str,
    pub node_text: &'static str,
    pub node_sub: &'static str,
    pub anchor_fill: &'static str,
    pub anchor_stroke: &'static str,
    pub anchor_text: &'static str,
    pub anchor_sub: &'static str,
    pub edge_color: &'static str,
    pub edge_width: f32,
    pub label_bg: &'static str,
    pub label_border: &'static str,
    pub label_text: &'static str,
    pub ok_color: &'static str,
    pub warn_color: &'static str,
    pub danger_color: &'static str,
    pub net_color: &'static str,
    pub data_color: &'static str,
    pub auth_color: &'static str,
    pub event_color: &'static str,
    pub accent_color: &'static str,
    pub hud_bg: &'static str,
    pub hud_border: &'static str,
    pub hud_text: &'static str,
}

pub const THEME_SWISS: DiagramTheme = DiagramTheme {
    id: ThemeId::Swiss,
    name: "Swiss Tech",
    dark: false,
    canvas_bg: "#FFFFFF",
    grid_color: "#E8E8EE",
    grid_type: GridType::Dots,
    group_fill: "rgba(247, 247, 250, 0.88)",
    group_fill_nested: "rgba(239, 240, 246, 0.72)",
    group_stroke: "#C6C6D0",
    group_dash: &[5.0, 4.0],
    group_radius: 12.0,
    group_header_bg: "#FFFFFF",
    group_title: "#18181B",
    node_fill: "#FFFFFF",
    node_stroke: "#18181B",
    node_stroke_width: 1.3,
    node_shadow: "rgba(24, 24, 27, 0.04)",
    node_text: "#09090B",
    node_sub: "#71717A",
    anchor_fill: "#18181B",
    anchor_stroke: "#18181B",
    anchor_text: "#FAFAFA",
    anchor_sub: "#A1A1AA",
    edge_color: "#52525B",
    edge_width: 1.45,
    label_bg: "#F4F4F6",
    label_border: "#D4D4DC",
    label_text: "#18181B",
    ok_color: "#15803D",
    warn_color: "#DC2626",
    danger_color: "#BE123C",
    net_color: "#2563EB",
    data_color: "#0D9488",
    auth_color: "#7C3AED",
    event_color: "#D97706",
    accent_color: "#2563EB",
    hud_bg: "rgba(255, 255, 255, 0.92)",
    hud_border: "#D4D4DC",
    hud_text: "#3F3F46",
};

pub const THEME_BENTO: DiagramTheme = DiagramTheme {
    id: ThemeId::Bento,
    name: "Bento Clean",
    dark: false,
    canvas_bg: "#F5F5F7",
    grid_color: "#DCDCE2",
    grid_type: GridType::Dots,
    group_fill: "rgba(235, 235, 240, 0.78)",
    group_fill_nested: "rgba(255, 255, 255, 0.65)",
    group_stroke: "#CFCFD8",
    group_dash: &[],
    group_radius: 16.0,
    group_header_bg: "transparent",
    group_title: "#52525B",
    node_fill: "#FFFFFF",
    node_stroke: "#E4E4EA",
    node_stroke_width: 1.25,
    node_shadow: "rgba(24, 24, 27, 0.09)",
    node_text: "#1D1D1F",
    node_sub: "#6E6E73",
    anchor_fill: "#1D1D1F",
    anchor_stroke: "#1D1D1F",
    anchor_text: "#FFFFFF",
    anchor_sub: "#A1A1AA",
    edge_color: "#71717A",
    edge_width: 1.5,
    label_bg: "#FFFFFF",
    label_border: "#E4E4E7",
    label_text: "#3F3F46",
    ok_color: "#15803D",
    warn_color: "#DC2626",
    danger_color: "#BE123C",
    net_color: "#2563EB",
    data_color: "#0D9488",
    auth_color: "#7C3AED",
    event_color: "#D97706",
    accent_color: "#2563EB",
    hud_bg: "rgba(255, 255, 255, 0.90)",
    hud_border: "#E2E2E8",
    hud_text: "#52525B",
};

pub const THEME_BLUEPRINT: DiagramTheme = DiagramTheme {
    id: ThemeId::Blueprint,
    name: "Blueprint",
    dark: false,
    canvas_bg: "#EDF4FC",
    grid_color: "#D6E6F8",
    grid_type: GridType::Lines,
    group_fill: "rgba(219, 234, 254, 0.45)",
    group_fill_nested: "rgba(191, 219, 254, 0.35)",
    group_stroke: "#2563EB",
    group_dash: &[6.0, 3.0],
    group_radius: 6.0,
    group_header_bg: "#EDF4FC",
    group_title: "#1E3A8A",
    node_fill: "#FFFFFF",
    node_stroke: "#1E40AF",
    node_stroke_width: 1.35,
    node_shadow: "rgba(30, 64, 175, 0.06)",
    node_text: "#0F172A",
    node_sub: "#3B66A8",
    anchor_fill: "#1E3A8A",
    anchor_stroke: "#1E3A8A",
    anchor_text: "#F8FAFC",
    anchor_sub: "#93C5FD",
    edge_color: "#476A99",
    edge_width: 1.5,
    label_bg: "#EDF4FC",
    label_border: "#93C5FD",
    label_text: "#1E3A8A",
    ok_color: "#15803D",
    warn_color: "#DC2626",
    danger_color: "#B91C1C",
    net_color: "#1D4ED8",
    data_color: "#0D9488",
    auth_color: "#7C3AED",
    event_color: "#D97706",
    accent_color: "#2563EB",
    hud_bg: "rgba(237, 244, 252, 0.92)",
    hud_border: "#93C5FD",
    hud_text: "#1E3A8A",
};

pub const THEME_PAPER: DiagramTheme = DiagramTheme {
    id: ThemeId::Paper,
    name: "Paper",
    dark: false,
    canvas_bg: "#FAF6EE",
    grid_color: "#E5DEC9",
    grid_type: GridType::Dots,
    group_fill: "rgba(240, 234, 218, 0.55)",
    group_fill_nested: "rgba(255, 253, 248, 0.72)",
    group_stroke: "#C2B8A3",
    group_dash: &[],
    group_radius: 12.0,
    group_header_bg: "transparent",
    group_title: "#57534E",
    node_fill: "#FFFDF8",
    node_stroke: "#B8AD98",
    node_stroke_width: 1.25,
    node_shadow: "rgba(28, 25, 23, 0.04)",
    node_text: "#1C1917",
    node_sub: "#78716C",
    anchor_fill: "#292524",
    anchor_stroke: "#292524",
    anchor_text: "#FAFAF9",
    anchor_sub: "#A8A29E",
    edge_color: "#78716C",
    edge_width: 1.4,
    label_bg: "#FFFDF8",
    label_border: "#D6CEBC",
    label_text: "#44403C",
    ok_color: "#15803D",
    warn_color: "#DC2626",
    danger_color: "#B91C1C",
    net_color: "#2563EB",
    data_color: "#0D9488",
    auth_color: "#7C3AED",
    event_color: "#D97706",
    accent_color: "#3B5998",
    hud_bg: "rgba(250, 246, 238, 0.92)",
    hud_border: "#D6CEBC",
    hud_text: "#57534E",
};

pub const THEME_DARKOPS: DiagramTheme = DiagramTheme {
    id: ThemeId::Darkops,
    name: "Dark Ops",
    dark: true,
    canvas_bg: "#0E1117",
    grid_color: "#1E2430",
    grid_type: GridType::Dots,
    group_fill: "rgba(24, 29, 40, 0.80)",
    group_fill_nested: "rgba(32, 39, 54, 0.70)",
    group_stroke: "#323C50",
    group_dash: &[4.0, 4.0],
    group_radius: 14.0,
    group_header_bg: "transparent",
    group_title: "#94A3B8",
    node_fill: "#161B26",
    node_stroke: "#2D374B",
    node_stroke_width: 1.25,
    node_shadow: "rgba(0, 0, 0, 0.35)",
    node_text: "#F1F5F9",
    node_sub: "#94A3B8",
    anchor_fill: "#E2E8F0",
    anchor_stroke: "#E2E8F0",
    anchor_text: "#0F172A",
    anchor_sub: "#475569",
    edge_color: "#64748B",
    edge_width: 1.5,
    label_bg: "#161B26",
    label_border: "#2D374B",
    label_text: "#CBD5E1",
    ok_color: "#34D399",
    warn_color: "#FB923C",
    danger_color: "#F87171",
    net_color: "#60A5FA",
    data_color: "#2DD4BF",
    auth_color: "#A78BFA",
    event_color: "#FBBF24",
    accent_color: "#60A5FA",
    hud_bg: "rgba(22, 27, 38, 0.90)",
    hud_border: "#2D374B",
    hud_text: "#94A3B8",
};

pub const THEME_LIST: [DiagramTheme; 5] = [
    THEME_SWISS,
    THEME_BENTO,
    THEME_BLUEPRINT,
    THEME_PAPER,
    THEME_DARKOPS,
];

pub fn get_theme(id: ThemeId) -> &'static DiagramTheme {
    match id {
        ThemeId::Swiss => &THEME_SWISS,
        ThemeId::Bento => &THEME_BENTO,
        ThemeId::Blueprint => &THEME_BLUEPRINT,
        ThemeId::Paper => &THEME_PAPER,
        ThemeId::Darkops => &THEME_DARKOPS,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForceParams {
    pub repulsion: f32,
    pub spring_len: f32,
    pub group_cohesion: f32,
    pub zone_gap: f32,
    pub flow_axis: u8,
    pub flow_bias: f32,
    pub edge_repulsion: f32,
}

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ForcePreset {
    pub id: u8,
    pub name: &'static str,
    pub desc: &'static str,
    pub recommended_routing: u8,
    pub params: ForceParams,
}

pub const FORCE_PRESETS: [ForcePreset; 4] = [
    ForcePreset {
        id: 0,
        name: "Organic",
        desc: "Balanced repulsion and springs for free-form meshes and cycles",
        recommended_routing: 1,
        params: ForceParams {
            repulsion: 5400.0,
            spring_len: 190.0,
            group_cohesion: 0.16,
            zone_gap: 48.0,
            flow_axis: 0,
            flow_bias: 0.0,
            edge_repulsion: 1.0,
        },
    },
    ForcePreset {
        id: 1,
        name: "Clustered",
        desc: "Tighter group cohesion with wider gaps between clusters",
        recommended_routing: 0,
        params: ForceParams {
            repulsion: 5000.0,
            spring_len: 185.0,
            group_cohesion: 0.28,
            zone_gap: 64.0,
            flow_axis: 1,
            flow_bias: 0.36,
            edge_repulsion: 1.0,
        },
    },
    ForcePreset {
        id: 2,
        name: "Flow (L → R)",
        desc: "Force layout with left-to-right pull from entry points",
        recommended_routing: 0,
        params: ForceParams {
            repulsion: 4600.0,
            spring_len: 195.0,
            group_cohesion: 0.24,
            zone_gap: 60.0,
            flow_axis: 1,
            flow_bias: 0.48,
            edge_repulsion: 1.0,
        },
    },
    ForcePreset {
        id: 3,
        name: "Stack (T → B)",
        desc: "Force layout with top-to-bottom pull for layered stages",
        recommended_routing: 0,
        params: ForceParams {
            repulsion: 4200.0,
            spring_len: 174.0,
            group_cohesion: 0.26,
            zone_gap: 66.0,
            flow_axis: 2,
            flow_bias: 0.62,
            edge_repulsion: 0.9,
        },
    },
];

pub fn get_force_preset(id: u8) -> &'static ForcePreset {
    match id {
        0 => &FORCE_PRESETS[0],
        1 => &FORCE_PRESETS[1],
        2 => &FORCE_PRESETS[2],
        3 => &FORCE_PRESETS[3],
        _ => &FORCE_PRESETS[1],
    }
}
