//! Semantic class colors, 5×15 curated theme swatches, OKLab perceptual distance,
//! WCAG contrast calibration, and legend computation (exact port of `src/lib/semantics.ts`).

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::ir::{ClassDef, GraphIR};
use crate::themes::{DiagramTheme, ThemeId};

pub const SKETCH_FONT_FAMILY: &str =
    "\"Virgil\", \"Chalkboard SE\", \"Noteworthy\", \"Bradley Hand\", cursive, system-ui";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ThemeSwatch {
    pub name: &'static str,
    pub hex: &'static str,
}

const SWATCHES_SWISS: [ThemeSwatch; 15] = [
    ThemeSwatch { name: "Ink", hex: "#18181B" },
    ThemeSwatch { name: "Slate", hex: "#475569" },
    ThemeSwatch { name: "Stone", hex: "#57534E" },
    ThemeSwatch { name: "Cobalt", hex: "#2563EB" },
    ThemeSwatch { name: "Cerulean", hex: "#0369A1" },
    ThemeSwatch { name: "Indigo", hex: "#4338CA" },
    ThemeSwatch { name: "Teal", hex: "#0F766E" },
    ThemeSwatch { name: "Emerald", hex: "#15803D" },
    ThemeSwatch { name: "Olive", hex: "#4D7C0F" },
    ThemeSwatch { name: "Amber", hex: "#B45309" },
    ThemeSwatch { name: "Terracotta", hex: "#9A3412" },
    ThemeSwatch { name: "Crimson", hex: "#DC2626" },
    ThemeSwatch { name: "Violet", hex: "#7C3AED" },
    ThemeSwatch { name: "Plum", hex: "#A21CAF" },
    ThemeSwatch { name: "Rose", hex: "#BE185D" },
];

const SWATCHES_BENTO: [ThemeSwatch; 15] = [
    ThemeSwatch { name: "Graphite", hex: "#1D1D1F" },
    ThemeSwatch { name: "Titanium", hex: "#48484A" },
    ThemeSwatch { name: "Steel", hex: "#636366" },
    ThemeSwatch { name: "Blue", hex: "#0066CC" },
    ThemeSwatch { name: "Sky", hex: "#0369A1" },
    ThemeSwatch { name: "Indigo", hex: "#4F46E5" },
    ThemeSwatch { name: "Teal", hex: "#0D7A71" },
    ThemeSwatch { name: "Green", hex: "#1F8536" },
    ThemeSwatch { name: "Sage", hex: "#557A1F" },
    ThemeSwatch { name: "Amber", hex: "#B25E00" },
    ThemeSwatch { name: "Rust", hex: "#B84418" },
    ThemeSwatch { name: "Red", hex: "#D72638" },
    ThemeSwatch { name: "Purple", hex: "#7A3FE6" },
    ThemeSwatch { name: "Orchid", hex: "#A8249E" },
    ThemeSwatch { name: "Pink", hex: "#C72162" },
];

const SWATCHES_BLUEPRINT: [ThemeSwatch; 15] = [
    ThemeSwatch { name: "Navy Ink", hex: "#0F172A" },
    ThemeSwatch { name: "Steel", hex: "#334155" },
    ThemeSwatch { name: "Graphite", hex: "#475569" },
    ThemeSwatch { name: "Blueprint", hex: "#1D4ED8" },
    ThemeSwatch { name: "Cyan Ink", hex: "#0369A1" },
    ThemeSwatch { name: "Deep Indigo", hex: "#3730A3" },
    ThemeSwatch { name: "Teal", hex: "#0F766E" },
    ThemeSwatch { name: "Forest", hex: "#166534" },
    ThemeSwatch { name: "Pine", hex: "#3F6212" },
    ThemeSwatch { name: "Ochre", hex: "#A16207" },
    ThemeSwatch { name: "Copper", hex: "#9A3412" },
    ThemeSwatch { name: "Vermilion", hex: "#B91C1C" },
    ThemeSwatch { name: "Violet", hex: "#6D28D9" },
    ThemeSwatch { name: "Magenta", hex: "#86198F" },
    ThemeSwatch { name: "Burgundy", hex: "#9D174D" },
];

const SWATCHES_PAPER: [ThemeSwatch; 15] = [
    ThemeSwatch { name: "Charcoal", hex: "#292524" },
    ThemeSwatch { name: "Sepia Gray", hex: "#57534E" },
    ThemeSwatch { name: "Umber", hex: "#7C4A2D" },
    ThemeSwatch { name: "Prussian", hex: "#2B5B84" },
    ThemeSwatch { name: "Aegean", hex: "#1E6B7B" },
    ThemeSwatch { name: "Indigo Ink", hex: "#3E4A89" },
    ThemeSwatch { name: "Pine Teal", hex: "#0F766E" },
    ThemeSwatch { name: "Botanical", hex: "#2D7A32" },
    ThemeSwatch { name: "Moss", hex: "#5C6F1E" },
    ThemeSwatch { name: "Ochre Gold", hex: "#A35D0A" },
    ThemeSwatch { name: "Sienna", hex: "#B84A27" },
    ThemeSwatch { name: "Carmine", hex: "#B8292F" },
    ThemeSwatch { name: "Iris", hex: "#6B3FA0" },
    ThemeSwatch { name: "Mulberry", hex: "#8E2E7A" },
    ThemeSwatch { name: "Berry", hex: "#A82854" },
];

const SWATCHES_DARKOPS: [ThemeSwatch; 15] = [
    ThemeSwatch { name: "Silver", hex: "#E2E8F0" },
    ThemeSwatch { name: "Slate", hex: "#94A3B8" },
    ThemeSwatch { name: "Sand", hex: "#D6D3D1" },
    ThemeSwatch { name: "Sky Blue", hex: "#60A5FA" },
    ThemeSwatch { name: "Cyan", hex: "#22D3EE" },
    ThemeSwatch { name: "Indigo", hex: "#818CF8" },
    ThemeSwatch { name: "Teal", hex: "#2DD4BF" },
    ThemeSwatch { name: "Emerald", hex: "#4ADE80" },
    ThemeSwatch { name: "Lime", hex: "#A3E635" },
    ThemeSwatch { name: "Amber", hex: "#FBBF24" },
    ThemeSwatch { name: "Orange", hex: "#FB923C" },
    ThemeSwatch { name: "Coral", hex: "#F87171" },
    ThemeSwatch { name: "Violet", hex: "#A78BFA" },
    ThemeSwatch { name: "Fuchsia", hex: "#E879F9" },
    ThemeSwatch { name: "Rose", hex: "#F472B6" },
];

pub fn get_theme_swatches(theme_id: ThemeId) -> &'static [ThemeSwatch; 15] {
    match theme_id {
        ThemeId::Swiss => &SWATCHES_SWISS,
        ThemeId::Bento => &SWATCHES_BENTO,
        ThemeId::Blueprint => &SWATCHES_BLUEPRINT,
        ThemeId::Paper => &SWATCHES_PAPER,
        ThemeId::Darkops => &SWATCHES_DARKOPS,
    }
}

pub const AUTO_SLOT_ORDER: [usize; 12] = [3, 6, 12, 9, 7, 11, 14, 5, 4, 10, 1, 13];

struct SlotHint {
    slot: usize,
    tokens: &'static [&'static str],
}

const SOFT_SLOT_HINTS: &[SlotHint] = &[
    SlotHint {
        slot: 0,
        tokens: &[
            "net", "network", "http", "https", "rpc", "grpc", "api", "rest", "tcp", "traffic",
            "tensor", "forward", "association", "trigger", "internal",
        ],
    },
    SlotHint {
        slot: 1,
        tokens: &[
            "data", "storage", "db", "sql", "memory", "kv", "cache", "stream", "artifact",
            "composition", "cross",
        ],
    },
    SlotHint {
        slot: 2,
        tokens: &[
            "auth", "security", "iam", "secret", "oidc", "sso", "jwt", "residual", "skip",
            "inheritance", "extends",
        ],
    },
    SlotHint {
        slot: 3,
        tokens: &[
            "event", "async", "queue", "telemetry", "audit", "trace", "traces", "rollout",
            "aggregation", "amqp",
        ],
    },
    SlotHint {
        slot: 4,
        tokens: &[
            "ok", "good", "safe", "secure", "trusted", "verified", "allow", "realization",
            "implements", "pass",
        ],
    },
    SlotHint {
        slot: 5,
        tokens: &[
            "warn", "warning", "caution", "untrusted", "mask", "danger", "alert", "error",
            "critical", "bad",
        ],
    },
    SlotHint {
        slot: 6,
        tokens: &["dependency", "uses", "external", "dmz", "fraud"],
    },
];

pub const KNOWN_ACRONYMS: &[(&str, &str)] = &[
    ("api", "API"),
    ("rpc", "RPC"),
    ("grpc", "gRPC"),
    ("sql", "SQL"),
    ("db", "DB"),
    ("tls", "TLS"),
    ("mtls", "mTLS"),
    ("http", "HTTP"),
    ("https", "HTTPS"),
    ("cdn", "CDN"),
    ("dns", "DNS"),
    ("iam", "IAM"),
    ("sso", "SSO"),
    ("oidc", "OIDC"),
    ("jwt", "JWT"),
    ("vpn", "VPN"),
    ("dlq", "DLQ"),
    ("kv", "KV"),
    ("ml", "ML"),
    ("ai", "AI"),
    ("etl", "ETL"),
    ("cdc", "CDC"),
    ("tcp", "TCP"),
    ("udp", "UDP"),
    ("ip", "IP"),
    ("k8s", "K8s"),
    ("ci", "CI"),
    ("cd", "CD"),
    ("uml", "UML"),
    ("rest", "REST"),
    ("amqp", "AMQP"),
    ("oci", "OCI"),
    ("dmz", "DMZ"),
    ("sms", "SMS"),
    ("tx", "TX"),
    ("slo", "SLO"),
    ("sla", "SLA"),
    ("sre", "SRE"),
    ("json", "JSON"),
    ("xml", "XML"),
    ("url", "URL"),
    ("uri", "URI"),
    ("waf", "WAF"),
    ("vpc", "VPC"),
    ("elb", "ELB"),
    ("alb", "ALB"),
    ("nlb", "NLB"),
    ("sqs", "SQS"),
    ("sns", "SNS"),
    ("id", "ID"),
    ("ui", "UI"),
    ("ux", "UX"),
    ("os", "OS"),
    ("vm", "VM"),
    ("gpu", "GPU"),
    ("cpu", "CPU"),
    ("llm", "LLM"),
];

fn lookup_acronym(lower: &str) -> Option<&'static str> {
    KNOWN_ACRONYMS
        .iter()
        .find(|(k, _)| *k == lower)
        .map(|(_, v)| *v)
}

pub fn normalize_class_key(cls: &str) -> String {
    cls.trim().to_lowercase()
}

pub fn is_anchor_class(cls: &str) -> bool {
    normalize_class_key(cls) == "anchor"
}

pub fn is_muted_class(cls: &str) -> bool {
    normalize_class_key(cls) == "muted"
}

pub fn resolve_override_color(raw_override: &str, theme: &DiagramTheme) -> Option<String> {
    let trimmed = raw_override.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(rest) = trimmed.strip_prefix("palette:") {
        let idx = rest.parse::<usize>().ok()?;
        let swatches = get_theme_swatches(theme.id);
        return swatches.get(idx).map(|s| s.hex.to_string());
    }
    Some(normalize_hex_color(trimmed).unwrap_or_else(|| trimmed.to_string()))
}

/// Format a raw class identifier from D2 / Mermaid code into a clean legend label.
pub fn format_class_label(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let normalized: String = trimmed
        .chars()
        .map(|c| if c == '_' || c == '-' { ' ' } else { c })
        .collect();
    let mut out = Vec::new();
    for raw_tok in normalized.split_whitespace() {
        let raw_lower = raw_tok.to_lowercase();
        if let Some(acr) = lookup_acronym(&raw_lower) {
            out.push(acr.to_string());
            continue;
        }
        // Split camelCase boundaries: ([a-z0-9])([A-Z])
        let chars: Vec<char> = raw_tok.chars().collect();
        let mut start = 0;
        let mut parts = Vec::new();
        for i in 1..chars.len() {
            let prev = chars[i - 1];
            let cur = chars[i];
            if (prev.is_ascii_lowercase() || prev.is_ascii_digit()) && cur.is_ascii_uppercase() {
                parts.push(chars[start..i].iter().collect::<String>());
                start = i;
            }
        }
        parts.push(chars[start..].iter().collect::<String>());

        for tok in parts {
            if tok.is_empty() {
                continue;
            }
            let lower = tok.to_lowercase();
            if let Some(acr) = lookup_acronym(&lower) {
                out.push(acr.to_string());
            } else if tok.chars().any(|c| c.is_ascii_uppercase()) {
                out.push(tok);
            } else {
                let mut chs = tok.chars();
                if let Some(first) = chs.next() {
                    let mut s = first.to_uppercase().to_string();
                    s.push_str(chs.as_str());
                    out.push(s);
                }
            }
        }
    }
    out.join(" ")
}

pub fn parse_hex_rgb(hex: &str) -> Option<[u8; 3]> {
    let clean = hex.trim().strip_prefix('#').unwrap_or(hex.trim());
    if clean.len() == 3 && clean.bytes().all(|b| b.is_ascii_hexdigit()) {
        let r = u8::from_str_radix(&clean[0..1], 16).ok()?;
        let g = u8::from_str_radix(&clean[1..2], 16).ok()?;
        let b = u8::from_str_radix(&clean[2..3], 16).ok()?;
        return Some([r * 17, g * 17, b * 17]);
    }
    if clean.len() == 6 && clean.bytes().all(|b| b.is_ascii_hexdigit()) {
        let r = u8::from_str_radix(&clean[0..2], 16).ok()?;
        let g = u8::from_str_radix(&clean[2..4], 16).ok()?;
        let b = u8::from_str_radix(&clean[4..6], 16).ok()?;
        return Some([r, g, b]);
    }
    None
}

pub fn normalize_hex_color(color: &str) -> Option<String> {
    let [r, g, b] = parse_hex_rgb(color)?;
    Some(format!("#{r:02X}{g:02X}{b:02X}"))
}

fn relative_luminance(rgb: [u8; 3]) -> f64 {
    let lin = |c: u8| {
        let s = c as f64 / 255.0;
        if s <= 0.03928 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * lin(rgb[0]) + 0.7152 * lin(rgb[1]) + 0.0722 * lin(rgb[2])
}

pub fn contrast_ratio(hex_a: &str, hex_b: &str) -> f64 {
    let (Some(a), Some(b)) = (parse_hex_rgb(hex_a), parse_hex_rgb(hex_b)) else {
        return 1.0;
    };
    let la = relative_luminance(a);
    let lb = relative_luminance(b);
    let lighter = la.max(lb);
    let darker = la.min(lb);
    (lighter + 0.05) / (darker + 0.05)
}

pub fn pick_readable_text_color(bg_hex: &str) -> &'static str {
    let white_cr = contrast_ratio("#FFFFFF", bg_hex);
    let dark_cr = contrast_ratio("#18181B", bg_hex);
    if white_cr >= dark_cr {
        "#FFFFFF"
    } else {
        "#18181B"
    }
}

fn hsl_to_hex(h: f64, s: f64, l: f64) -> String {
    let hh = ((h % 360.0) + 360.0) % 360.0;
    let ss = s.clamp(0.0, 1.0);
    let ll = l.clamp(0.0, 1.0);
    let c = (1.0 - (2.0 * ll - 1.0).abs()) * ss;
    let x = c * (1.0 - (((hh / 60.0) % 2.0) - 1.0).abs());
    let m = ll - c / 2.0;
    let (r, g, b) = if hh < 60.0 {
        (c, x, 0.0)
    } else if hh < 120.0 {
        (x, c, 0.0)
    } else if hh < 180.0 {
        (0.0, c, x)
    } else if hh < 240.0 {
        (0.0, x, c)
    } else if hh < 300.0 {
        (x, 0.0, c)
    } else {
        (c, 0.0, x)
    };
    let to_u8 = |v: f64| ((v + m) * 255.0).round().clamp(0.0, 255.0) as u8;
    format!("#{:02X}{:02X}{:02X}", to_u8(r), to_u8(g), to_u8(b))
}

pub fn rgb_to_oklab(rgb: [u8; 3]) -> [f64; 3] {
    let to_lin = |c: u8| {
        let s = c as f64 / 255.0;
        if s <= 0.04045 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    };
    let r = to_lin(rgb[0]);
    let g = to_lin(rgb[1]);
    let b = to_lin(rgb[2]);
    let l = (0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b).cbrt();
    let m = (0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b).cbrt();
    let s = (0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b).cbrt();
    [
        0.2104542553 * l + 0.7936177850 * m - 0.0040720468 * s,
        1.9779984951 * l - 2.4285922050 * m + 0.4505937099 * s,
        0.0259040371 * l + 0.7827717662 * m - 0.8086757660 * s,
    ]
}

/// Perceptual color distance in OKLab space scaled to [0, 100].
pub fn perceptual_color_distance(hex_a: &str, hex_b: &str) -> f64 {
    let (Some(a), Some(b)) = (parse_hex_rgb(hex_a), parse_hex_rgb(hex_b)) else {
        return 0.0;
    };
    let la = rgb_to_oklab(a);
    let lb = rgb_to_oklab(b);
    let dl = la[0] - lb[0];
    let da = la[1] - lb[1];
    let db = la[2] - lb[2];
    (dl * dl + da * da + db * db).sqrt() * 100.0
}

fn generate_overflow_color(
    overflow_idx: usize,
    theme: &DiagramTheme,
    used_hexes: &HashSet<String>,
) -> String {
    let min_ratio = if theme.dark { 5.2 } else { 4.5 };
    let existing: Vec<&String> = used_hexes.iter().collect();
    let sat_bands: [f64; 4] = if theme.dark {
        [0.82, 0.56, 0.38, 0.92]
    } else {
        [0.76, 0.46, 0.28, 0.90]
    };
    let light_bands: [f64; 4] = if theme.dark {
        [0.68, 0.78, 0.84, 0.58]
    } else {
        [0.38, 0.26, 0.45, 0.20]
    };

    let mut best_hex = String::new();
    let mut best_min_dist = -1.0f64;

    let hue_offset = ((overflow_idx * 7) % 5) as f64;
    for h_step in 0..72 {
        let hue = ((h_step * 5) as f64 + hue_offset) % 360.0;
        for b in 0..sat_bands.len() {
            let mut light = light_bands[b];
            let mut hex = hsl_to_hex(hue, sat_bands[b], light);
            for _ in 0..14 {
                let cr_label = contrast_ratio(&hex, theme.label_bg);
                let cr_canvas = contrast_ratio(&hex, theme.canvas_bg);
                if cr_label >= min_ratio && cr_canvas >= min_ratio - 0.3 {
                    break;
                }
                light = if theme.dark {
                    (light + 0.025).min(0.88)
                } else {
                    (light - 0.025).max(0.16)
                };
                hex = hsl_to_hex(hue, sat_bands[b], light);
            }
            if used_hexes.contains(&hex) {
                continue;
            }
            if contrast_ratio(&hex, theme.label_bg) < min_ratio - 0.15 {
                continue;
            }
            let mut min_dist = f64::INFINITY;
            for prev in &existing {
                let d = perceptual_color_distance(&hex, prev);
                if d < min_dist {
                    min_dist = d;
                }
            }
            if min_dist > best_min_dist {
                best_min_dist = min_dist;
                best_hex = hex;
            }
        }
    }

    if !best_hex.is_empty() {
        return best_hex;
    }
    const GOLDEN_ANGLE: f64 = 137.507_764_050_037_85;
    hsl_to_hex(
        (overflow_idx as f64 * GOLDEN_ANGLE) % 360.0,
        0.7,
        if theme.dark { 0.72 } else { 0.34 },
    )
}

fn get_auto_palette_for_theme(theme: &DiagramTheme) -> Vec<String> {
    let swatches = get_theme_swatches(theme.id);
    let mut chosen: Vec<String> = Vec::new();
    for idx in AUTO_SLOT_ORDER {
        if let Some(sw) = swatches.get(idx) {
            if chosen
                .iter()
                .all(|prev| perceptual_color_distance(sw.hex, prev) >= 7.5)
            {
                chosen.push(sw.hex.to_string());
            }
        }
    }
    for sw in swatches {
        if chosen.len() >= 12 {
            break;
        }
        if chosen
            .iter()
            .all(|prev| perceptual_color_distance(sw.hex, prev) >= 7.5)
        {
            chosen.push(sw.hex.to_string());
        }
    }
    chosen
}

fn preferred_slot_for_key(key: &str) -> Option<usize> {
    let parts: Vec<&str> = key
        .split(|c: char| c == '-' || c == '_' || c.is_whitespace())
        .filter(|s| !s.is_empty())
        .collect();
    for hint in SOFT_SLOT_HINTS {
        if hint.tokens.contains(&key) {
            return Some(hint.slot);
        }
        for p in &parts {
            if hint.tokens.contains(p) {
                return Some(hint.slot);
            }
        }
    }
    None
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ClassEntryKind {
    Flow,
    Anchor,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClassPaletteEntry {
    pub kind: ClassEntryKind,
    pub cls: String,
    pub raw_name: String,
    pub label: String,
    pub color: String,
    pub default_color: String,
    pub is_custom: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedClassPalette {
    pub entries: Vec<ClassPaletteEntry>,
    pub color_by_key: HashMap<String, String>,
    pub default_color_by_key: HashMap<String, String>,
    pub label_by_key: HashMap<String, String>,
}

/// Core palette builder operating over raw class slices (edges, groups, nodes) and `ClassDef`s.
pub fn build_class_palette_from_parts<'a>(
    edge_classes: impl IntoIterator<Item = &'a str>,
    group_classes: impl IntoIterator<Item = &'a str>,
    node_classes: impl IntoIterator<Item = &'a str>,
    class_defs: &[ClassDef],
    theme: &DiagramTheme,
    overrides: Option<&HashMap<String, String>>,
) -> ResolvedClassPalette {
    let mut def_by_key: HashMap<String, &ClassDef> = HashMap::new();
    for cd in class_defs {
        let k = normalize_class_key(&cd.name);
        if !k.is_empty() {
            def_by_key.insert(k, cd);
        }
    }

    let mut ordered_keys: Vec<String> = Vec::new();
    let mut raw_name_by_key: HashMap<String, String> = HashMap::new();
    let mut record = |raw: &str| {
        let k = normalize_class_key(raw);
        if k.is_empty() {
            return;
        }
        if !raw_name_by_key.contains_key(&k) {
            raw_name_by_key.insert(k.clone(), raw.trim().to_string());
            ordered_keys.push(k);
        }
    };
    for c in edge_classes {
        if !c.is_empty() {
            record(c);
        }
    }
    for c in group_classes {
        if !c.is_empty() {
            record(c);
        }
    }
    for c in node_classes {
        if !c.is_empty() {
            record(c);
        }
    }

    let base_palette = get_auto_palette_for_theme(theme);
    let mut taken_slots: HashSet<usize> = HashSet::new();
    let mut used_hexes: HashSet<String> = HashSet::new();
    let mut default_color_by_key: HashMap<String, String> = HashMap::new();
    let mut color_by_key: HashMap<String, String> = HashMap::new();
    let mut label_by_key: HashMap<String, String> = HashMap::new();

    // Pass 1: Explicit D2/Mermaid classDefs and special classes (`anchor`, `muted`).
    for key in &ordered_keys {
        let def = def_by_key.get(key).copied();
        let raw = raw_name_by_key.get(key).map(String::as_str).unwrap_or(key);
        let label = def
            .and_then(|d| d.label.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(|| format_class_label(raw));
        label_by_key.insert(key.clone(), label);

        if key == "anchor" {
            default_color_by_key.insert(key.clone(), theme.anchor_fill.to_string());
            continue;
        }
        if key == "muted" {
            default_color_by_key.insert(key.clone(), theme.node_sub.to_string());
            continue;
        }
        if let Some(stroke) = def.and_then(|d| d.stroke.as_deref()).filter(|s| !s.is_empty()) {
            let norm = normalize_hex_color(stroke).unwrap_or_else(|| stroke.to_string());
            default_color_by_key.insert(key.clone(), norm.clone());
            used_hexes.insert(norm.clone());
            if let Some(slot_idx) = base_palette
                .iter()
                .position(|c| c.eq_ignore_ascii_case(&norm))
            {
                taken_slots.insert(slot_idx);
            }
        }
    }

    // Pass 2: Soft semantic slot affinity.
    for key in &ordered_keys {
        if default_color_by_key.contains_key(key) {
            continue;
        }
        if let Some(pref) = preferred_slot_for_key(key) {
            if !taken_slots.contains(&pref) && pref < base_palette.len() {
                taken_slots.insert(pref);
                let hex = base_palette[pref].clone();
                default_color_by_key.insert(key.clone(), hex.clone());
                used_hexes.insert(hex);
            }
        }
    }

    // Pass 3: Next free base slot, then OKLab farthest-point overflow.
    let mut next_slot = 0usize;
    let mut overflow_idx = 0usize;
    for key in &ordered_keys {
        if default_color_by_key.contains_key(key) {
            continue;
        }
        while next_slot < base_palette.len() && taken_slots.contains(&next_slot) {
            next_slot += 1;
        }
        if next_slot < base_palette.len() {
            taken_slots.insert(next_slot);
            let hex = base_palette[next_slot].clone();
            default_color_by_key.insert(key.clone(), hex.clone());
            used_hexes.insert(hex);
            next_slot += 1;
        } else {
            let hex = generate_overflow_color(overflow_idx, theme, &used_hexes);
            overflow_idx += 1;
            default_color_by_key.insert(key.clone(), hex.clone());
            used_hexes.insert(hex);
        }
    }

    let mut flow_entries: Vec<ClassPaletteEntry> = Vec::new();
    let mut anchor_entry: Option<ClassPaletteEntry> = None;

    for key in &ordered_keys {
        let def_color = default_color_by_key
            .get(key)
            .cloned()
            .unwrap_or_else(|| theme.edge_color.to_string());
        let override_hex = overrides
            .and_then(|map| map.get(key))
            .and_then(|raw| resolve_override_color(raw, theme));
        let active_color = override_hex.clone().unwrap_or_else(|| def_color.clone());
        color_by_key.insert(key.clone(), active_color.clone());

        let is_custom = override_hex
            .as_deref()
            .is_some_and(|hex| !hex.eq_ignore_ascii_case(&def_color));
        let entry = ClassPaletteEntry {
            kind: if key == "anchor" {
                ClassEntryKind::Anchor
            } else {
                ClassEntryKind::Flow
            },
            cls: key.clone(),
            raw_name: raw_name_by_key
                .get(key)
                .cloned()
                .unwrap_or_else(|| key.clone()),
            label: label_by_key
                .get(key)
                .cloned()
                .unwrap_or_else(|| format_class_label(key)),
            color: active_color,
            default_color: def_color,
            is_custom,
        };
        if key == "anchor" {
            anchor_entry = Some(entry);
        } else {
            flow_entries.push(entry);
        }
    }

    let mut entries = flow_entries;
    if let Some(a) = anchor_entry {
        entries.push(a);
    }

    ResolvedClassPalette {
        entries,
        color_by_key,
        default_color_by_key,
        label_by_key,
    }
}

/// Build a deterministic, collision-free, theme-aware color palette for every class in `graph`.
pub fn build_class_palette(
    graph: &GraphIR,
    theme: &DiagramTheme,
    overrides: Option<&HashMap<String, String>>,
) -> ResolvedClassPalette {
    build_class_palette_from_parts(
        graph.edges.iter().map(|e| e.class.as_str()),
        graph.groups.iter().map(|g| g.class.as_str()),
        graph.leaves.iter().map(|n| n.class.as_str()),
        &graph.classes,
        theme,
        overrides,
    )
}

pub fn semantic_color(
    cls: &str,
    fallback: &str,
    theme: &DiagramTheme,
    class_colors: Option<&HashMap<String, String>>,
    explicit_stroke: Option<&str>,
) -> String {
    if let Some(s) = explicit_stroke.map(str::trim).filter(|s| !s.is_empty()) {
        return s.to_string();
    }
    let key = normalize_class_key(cls);
    if key.is_empty() || key == "anchor" {
        return fallback.to_string();
    }
    if let Some(c) = class_colors.and_then(|m| m.get(&key)) {
        return c.clone();
    }
    if key == "muted" {
        return theme.node_sub.to_string();
    }
    let base_palette = get_auto_palette_for_theme(theme);
    if let Some(pref) = preferred_slot_for_key(&key) {
        if pref < base_palette.len() {
            return base_palette[pref].clone();
        }
    }
    let mut h: u32 = 2_166_136_261;
    for b in key.bytes() {
        h ^= b as u32;
        h = h.wrapping_mul(16_777_619);
    }
    base_palette[(h as usize) % base_palette.len()].clone()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LegendLineKind {
    Solid,
    Dashed,
    Bidir,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LegendLineItem {
    pub kind: LegendLineKind,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LegendData {
    pub lines: Vec<LegendLineItem>,
    pub colors: Vec<ClassPaletteEntry>,
    pub is_empty: bool,
}

pub fn compute_legend_data(
    graph: &GraphIR,
    theme: &DiagramTheme,
    overrides: Option<&HashMap<String, String>>,
) -> LegendData {
    let mut lines = Vec::new();
    let has_solid = graph
        .edges
        .iter()
        .any(|e| !e.dashed && !e.bidirectional && !e.undirected);
    let has_dashed = graph.edges.iter().any(|e| e.dashed);
    let has_bidir = graph.edges.iter().any(|e| e.bidirectional);

    if has_solid {
        lines.push(LegendLineItem {
            kind: LegendLineKind::Solid,
            label: "Direct".to_string(),
        });
    }
    if has_dashed {
        lines.push(LegendLineItem {
            kind: LegendLineKind::Dashed,
            label: "Dashed".to_string(),
        });
    }
    if has_bidir {
        lines.push(LegendLineItem {
            kind: LegendLineKind::Bidir,
            label: "Bidirectional".to_string(),
        });
    }

    let palette = build_class_palette(graph, theme, overrides);
    let is_empty = lines.is_empty() && palette.entries.is_empty();
    LegendData {
        lines,
        colors: palette.entries,
        is_empty,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{EdgeIR, EdgeMarker, LeafNode, NodeShape};
    use crate::themes::{THEME_LIST, THEME_PAPER, THEME_DARKOPS, THEME_SWISS};

    fn make_graph(nodes: Vec<LeafNode>, edges: Vec<EdgeIR>, classes: Vec<ClassDef>) -> GraphIR {
        GraphIR {
            syntax: "d2".to_string(),
            root_leaves: (0..nodes.len()).collect(),
            root_groups: Vec::new(),
            leaves: nodes,
            groups: Vec::new(),
            edges,
            classes,
            warnings: Vec::new(),
        }
    }

    fn leaf(id: &str, cls: &str) -> LeafNode {
        LeafNode {
            id: id.to_string(),
            label: id.to_string(),
            parent: None,
            icon: String::new(),
            shape: NodeShape::Rectangle,
            stereotype: String::new(),
            fields: Vec::new(),
            methods: Vec::new(),
            class: cls.to_string(),
            stroke: String::new(),
            depth: 0,
            pinned_pos: None,
        }
    }

    fn edge(from: usize, to: usize, cls: &str, dashed: bool) -> EdgeIR {
        EdgeIR {
            from,
            to,
            label: String::new(),
            bidirectional: false,
            undirected: false,
            dashed,
            start_marker: EdgeMarker::None,
            end_marker: EdgeMarker::Arrow,
            class: cls.to_string(),
            stroke: String::new(),
            is_residual: false,
            is_back_edge: false,
        }
    }

    #[test]
    fn formats_dynamic_class_labels_with_acronyms() {
        assert_eq!(format_class_label("network"), "Network");
        assert_eq!(format_class_label("causal-mask"), "Causal Mask");
        assert_eq!(format_class_label("kv_memory"), "KV Memory");
        assert_eq!(format_class_label("rpc"), "RPC");
        assert_eq!(format_class_label("gRPC"), "gRPC");
        assert_eq!(format_class_label("async-event"), "Async Event");
        assert_eq!(format_class_label("billingTier2"), "Billing Tier2");
        assert_eq!(format_class_label("delivery_sms"), "Delivery SMS");
        assert_eq!(format_class_label("lock_tx"), "Lock TX");
    }

    #[test]
    fn honors_class_defs_and_overrides() {
        let g = make_graph(
            vec![leaf("a", "anchor"), leaf("b", "")],
            vec![edge(0, 1, "residual", true), edge(1, 0, "payment", false)],
            vec![ClassDef {
                name: "residual".to_string(),
                label: Some("Residual Skip".to_string()),
                stroke: Some("#7C3AED".to_string()),
            }],
        );
        let base = build_class_palette(&g, &THEME_SWISS, None);
        assert_eq!(base.label_by_key["residual"], "Residual Skip");
        assert_eq!(base.label_by_key["payment"], "Payment");
        assert_eq!(base.color_by_key["residual"], "#7C3AED");

        let mut ov = HashMap::new();
        ov.insert("payment".to_string(), "#E11D48".to_string());
        ov.insert("anchor".to_string(), "#1D4ED8".to_string());
        let overridden = build_class_palette(&g, &THEME_SWISS, Some(&ov));
        assert_eq!(overridden.color_by_key["payment"], "#E11D48");
        assert_eq!(overridden.color_by_key["anchor"], "#1D4ED8");
        let pay_entry = overridden
            .entries
            .iter()
            .find(|e| e.cls == "payment")
            .unwrap();
        assert!(pay_entry.is_custom);

        let mut slot = HashMap::new();
        slot.insert("payment".to_string(), "palette:11".to_string());
        let paper_slot = build_class_palette(&g, &THEME_PAPER, Some(&slot));
        let dark_slot = build_class_palette(&g, &THEME_DARKOPS, Some(&slot));
        assert_eq!(
            paper_slot.color_by_key["payment"],
            get_theme_swatches(ThemeId::Paper)[11].hex
        );
        assert_eq!(
            dark_slot.color_by_key["payment"],
            get_theme_swatches(ThemeId::Darkops)[11].hex
        );
    }

    #[test]
    fn swatches_are_15_unique_high_contrast_per_theme() {
        for theme in &THEME_LIST {
            let swatches = get_theme_swatches(theme.id);
            assert_eq!(swatches.len(), 15);
            let unique: HashSet<String> = swatches.iter().map(|s| s.hex.to_uppercase()).collect();
            assert_eq!(unique.len(), 15, "[{}] duplicate swatch hex", theme.id.as_str());
            for sw in swatches {
                let cr = contrast_ratio(sw.hex, theme.label_bg);
                assert!(
                    cr >= 4.0,
                    "[{}] Low contrast ({cr:.2}) for {} ({}) on {}",
                    theme.id.as_str(),
                    sw.name,
                    sw.hex,
                    theme.label_bg
                );
            }
        }
    }

    #[test]
    fn high_class_count_24_keeps_oklab_and_wcag_invariants() {
        let class_count = 24usize;
        let nodes: Vec<LeafNode> = (0..=class_count)
            .map(|i| leaf(&format!("n{i}"), if i == 0 { "anchor" } else { "" }))
            .collect();
        let edges: Vec<EdgeIR> = (0..class_count)
            .map(|i| edge(0, i + 1, &format!("flow_tier_{}", i + 1), i % 3 == 0))
            .collect();
        let g = make_graph(nodes, edges, Vec::new());

        for theme in &THEME_LIST {
            let palette = build_class_palette(&g, theme, None);
            let flow: Vec<&ClassPaletteEntry> = palette
                .entries
                .iter()
                .filter(|e| e.kind == ClassEntryKind::Flow)
                .collect();
            assert_eq!(flow.len(), class_count);

            let unique: HashSet<String> = flow.iter().map(|e| e.color.to_uppercase()).collect();
            assert_eq!(unique.len(), class_count, "[{}] duplicate colors", theme.id.as_str());

            for entry in &flow {
                let cr = contrast_ratio(&entry.color, theme.label_bg);
                assert!(
                    cr >= 4.0,
                    "[{}] Low contrast ({cr:.2}) for {} ({}) on {}",
                    theme.id.as_str(),
                    entry.cls,
                    entry.color,
                    theme.label_bg
                );
            }

            for i in 0..flow.len() {
                for j in (i + 1)..flow.len() {
                    let dist = perceptual_color_distance(&flow[i].color, &flow[j].color);
                    assert!(
                        dist >= 7.0,
                        "[{}] OKLab colors too close ({dist:.1}): {} ({}) vs {} ({})",
                        theme.id.as_str(),
                        flow[i].cls,
                        flow[i].color,
                        flow[j].cls,
                        flow[j].color
                    );
                }
            }
        }
    }

    #[test]
    fn semantic_color_and_legend_data() {
        assert_eq!(
            semantic_color("muted", "", &THEME_SWISS, None, None),
            THEME_SWISS.node_sub
        );
        assert_eq!(semantic_color("anchor", "", &THEME_SWISS, None, None), "");
        assert_eq!(
            semantic_color("anchor", THEME_SWISS.edge_color, &THEME_SWISS, None, None),
            THEME_SWISS.edge_color
        );

        let g = make_graph(
            vec![
                leaf("inputs", "anchor"),
                leaf("cross", "kv-memory"),
                leaf("mask", "causal-mask"),
            ],
            vec![edge(0, 1, "tensor", false), edge(1, 2, "residual", true)],
            Vec::new(),
        );
        let legend = compute_legend_data(&g, &THEME_SWISS, None);
        let labels: Vec<&str> = legend.colors.iter().map(|c| c.label.as_str()).collect();
        assert_eq!(
            labels,
            vec!["Tensor", "Residual", "KV Memory", "Causal Mask", "Anchor"]
        );
    }
}
