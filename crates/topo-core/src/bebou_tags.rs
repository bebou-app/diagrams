//! Full `@bebou` diagram-as-code tag parser, validator, resolver, and line-preserving synchronizer
//! (exact port of `src/lib/bebouTags.ts`).

use std::collections::{BTreeMap, HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::ir::GraphIR;
use crate::semantics::normalize_class_key;
use crate::themes::{ForceParams, ThemeId, get_force_preset};

const MAX_COORD_ABS: f64 = 100_000.0;
const PALETTE_SWATCH_COUNT: usize = 15;
const FLOAT_EPS: f32 = 1e-4;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum DiagramSyntax {
    #[default]
    D2,
    Mermaid,
}

impl DiagramSyntax {
    pub fn as_str(self) -> &'static str {
        match self {
            DiagramSyntax::D2 => "d2",
            DiagramSyntax::Mermaid => "mermaid",
        }
    }

    fn comment_prefix(self) -> &'static str {
        match self {
            DiagramSyntax::D2 => "#",
            DiagramSyntax::Mermaid => "%%",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PinnedNodePosition {
    pub id: String,
    pub x: f32,
    pub y: f32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScalarBebouConfig {
    pub theme: ThemeId,
    pub routing: u8,
    pub card: u8,
    pub sketch: bool,
    pub grid: bool,
    pub labels: bool,
    pub legend: bool,
    pub animate: bool,
    pub preset: u8,
}

pub const DEFAULT_BEBOU_CONFIG: ScalarBebouConfig = ScalarBebouConfig {
    theme: ThemeId::Swiss,
    routing: 0,
    card: 0,
    sketch: false,
    grid: true,
    labels: true,
    legend: true,
    animate: true,
    preset: 1,
};

impl Default for ScalarBebouConfig {
    fn default() -> Self {
        DEFAULT_BEBOU_CONFIG.clone()
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParsedBebouConfig {
    pub theme: Option<ThemeId>,
    pub routing: Option<u8>,
    pub card: Option<u8>,
    pub sketch: Option<bool>,
    pub grid: Option<bool>,
    pub labels: Option<bool>,
    pub legend: Option<bool>,
    pub animate: Option<bool>,
    pub preset: Option<u8>,
    pub flow: Option<u8>,
    pub repulsion: Option<f32>,
    pub spring_len: Option<f32>,
    pub group_cohesion: Option<f32>,
    pub zone_gap: Option<f32>,
    pub flow_bias: Option<f32>,
    pub edge_repulsion: Option<f32>,
    pub colors: BTreeMap<String, String>,
}

pub fn empty_parsed_bebou_config() -> ParsedBebouConfig {
    ParsedBebouConfig::default()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BebouDiagramConfig {
    pub theme: ThemeId,
    pub routing: u8,
    pub card: u8,
    pub sketch: bool,
    pub grid: bool,
    pub labels: bool,
    pub legend: bool,
    pub animate: bool,
    pub preset: u8,
    pub forces: ForceParams,
    pub class_overrides: HashMap<String, String>,
}

impl Default for BebouDiagramConfig {
    fn default() -> Self {
        let preset = DEFAULT_BEBOU_CONFIG.preset;
        Self {
            theme: DEFAULT_BEBOU_CONFIG.theme,
            routing: DEFAULT_BEBOU_CONFIG.routing,
            card: DEFAULT_BEBOU_CONFIG.card,
            sketch: DEFAULT_BEBOU_CONFIG.sketch,
            grid: DEFAULT_BEBOU_CONFIG.grid,
            labels: DEFAULT_BEBOU_CONFIG.labels,
            legend: DEFAULT_BEBOU_CONFIG.legend,
            animate: DEFAULT_BEBOU_CONFIG.animate,
            preset,
            forces: get_force_preset(preset).params,
            class_overrides: HashMap::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedConfigResult {
    pub config: BebouDiagramConfig,
    pub layout_changed: bool,
    pub reseed_recommended: bool,
    pub routing_changed: bool,
    pub card_style_changed: bool,
    pub sketch_changed: bool,
}

fn routing_name(r: u8) -> &'static str {
    if r == 1 { "curved" } else { "step" }
}

fn card_name(c: u8) -> &'static str {
    match c {
        1 => "stripe",
        2 => "icon",
        _ => "bento",
    }
}

fn preset_name(p: u8) -> &'static str {
    match p {
        0 => "organic",
        2 => "flow",
        3 => "stack",
        _ => "clustered",
    }
}

fn flow_name(f: u8) -> &'static str {
    match f {
        1 => "lr",
        2 => "tb",
        _ => "free",
    }
}

fn round_coord(v: f32) -> i64 {
    let r = (v as f64).round() as i64;
    if r == 0 { 0 } else { r }
}

fn format_float(v: f32, decimals: usize) -> String {
    let factor = 10f64.powi(decimals as i32);
    let rounded = ((v as f64) * factor).round() / factor;
    if rounded == 0.0 {
        return "0".to_string();
    }
    let s = format!("{rounded:.decimals$}");
    let trimmed = s.trim_end_matches('0').trim_end_matches('.');
    if trimmed == "-0" || trimmed.is_empty() {
        "0".to_string()
    } else {
        trimmed.to_string()
    }
}

fn is_strict_float(s: &str) -> bool {
    let bytes = s.as_bytes();
    if bytes.is_empty() {
        return false;
    }
    let mut i = 0;
    if bytes[i] == b'+' || bytes[i] == b'-' {
        i += 1;
    }
    if i >= bytes.len() {
        return false;
    }
    let mut digits = 0;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        digits += 1;
        i += 1;
    }
    if i < bytes.len() && bytes[i] == b'.' {
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            digits += 1;
            i += 1;
        }
    }
    if digits == 0 {
        return false;
    }
    if i < bytes.len() && (bytes[i] == b'e' || bytes[i] == b'E') {
        i += 1;
        if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
            i += 1;
        }
        let mut exp_digits = 0;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            exp_digits += 1;
            i += 1;
        }
        if exp_digits == 0 {
            return false;
        }
    }
    i == bytes.len()
}

fn parse_finite_float(raw: &str) -> Option<f64> {
    let t = raw.trim();
    if !is_strict_float(t) {
        return None;
    }
    let n = t.parse::<f64>().ok()?;
    if n.is_finite() { Some(n) } else { None }
}

fn parse_bool_value(raw: &str) -> Option<bool> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "on" | "true" | "yes" | "1" => Some(true),
        "off" | "false" | "no" | "0" => Some(false),
        _ => None,
    }
}

/// Detect whether diagram source is Mermaid or D2 (mirrors `mermaid::is_mermaid_source`).
pub fn detect_diagram_syntax(source: &str) -> DiagramSyntax {
    for raw_line in split_lines(source) {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with("%%") {
            continue;
        }
        let mut tokens = line.split_whitespace();
        let first = tokens.next().unwrap_or("");
        if matches!(
            first,
            "flowchart"
                | "classDiagram"
                | "classDiagram-v2"
                | "C4Context"
                | "C4Container"
                | "C4Component"
                | "C4Deployment"
                | "C4Dynamic"
        ) {
            return DiagramSyntax::Mermaid;
        }
        if first == "graph" {
            let second = tokens.next().unwrap_or("").to_ascii_uppercase();
            if matches!(second.as_str(), "LR" | "RL" | "TD" | "TB" | "BT") {
                return DiagramSyntax::Mermaid;
            }
        }
        return DiagramSyntax::D2;
    }
    DiagramSyntax::D2
}

fn split_lines(s: &str) -> Vec<&str> {
    if s.is_empty() {
        return Vec::new();
    }
    s.split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .collect()
}

fn strip_bebou_namespace(comment_body: &str) -> Option<&str> {
    let trimmed = comment_body.trim();
    let after = trimmed.strip_prefix("@bebou")?;
    if let Some(rest) = after.strip_prefix(':') {
        return Some(rest.trim_start());
    }
    if after.starts_with(char::is_whitespace) {
        return Some(after.trim_start());
    }
    None
}

/// Parse a Bebou position tag from comment body text (after `#` or `%%`).
pub fn parse_bebou_pos_tag(comment_body: &str) -> Option<PinnedNodePosition> {
    let rest = strip_bebou_namespace(comment_body)?;
    let rest = rest.strip_prefix("pos")?;
    if !rest.starts_with(char::is_whitespace) {
        return None;
    }
    let rest = rest.trim();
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
    let x = parse_finite_float(x_str)?;
    let y = parse_finite_float(y_str)?;
    if x.abs() > MAX_COORD_ABS || y.abs() > MAX_COORD_ABS {
        return None;
    }
    Some(PinnedNodePosition {
        id: id.to_string(),
        x: x as f32,
        y: y as f32,
    })
}

pub fn normalize_bebou_color_value(raw: &str) -> Option<String> {
    let t = raw.trim();
    if t.is_empty() {
        return None;
    }
    let lower = t.to_ascii_lowercase();
    if let Some(idx_str) = lower.strip_prefix("palette:") {
        let idx_str = idx_str.trim();
        if idx_str.is_empty() || !idx_str.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let idx = idx_str.parse::<usize>().ok()?;
        if idx < PALETTE_SWATCH_COUNT {
            return Some(format!("palette:{idx}"));
        }
        return None;
    }
    if let Some(hex) = t.strip_prefix('#') {
        if hex.len() == 3 && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            let b = hex.as_bytes();
            return Some(
                format!(
                    "#{}{}{}{}{}{}",
                    b[0] as char,
                    b[0] as char,
                    b[1] as char,
                    b[1] as char,
                    b[2] as char,
                    b[2] as char
                )
                .to_ascii_uppercase(),
            );
        }
        if hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Some(format!("#{}", hex.to_ascii_uppercase()));
        }
    }
    None
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TagScope {
    Pos,
    Config,
}

enum ConfigAction {
    Theme(ThemeId),
    Routing(u8),
    Card(u8),
    Sketch(bool),
    Grid(bool),
    Labels(bool),
    Legend(bool),
    Animate(bool),
    Preset(u8),
    Flow(u8),
    Repulsion(f32),
    SpringLen(f32),
    GroupCohesion(f32),
    ZoneGap(f32),
    FlowBias(f32),
    EdgeRepulsion(f32),
    Color(String, String),
}

impl ConfigAction {
    fn apply(self, cfg: &mut ParsedBebouConfig) {
        match self {
            ConfigAction::Theme(v) => cfg.theme = Some(v),
            ConfigAction::Routing(v) => cfg.routing = Some(v),
            ConfigAction::Card(v) => cfg.card = Some(v),
            ConfigAction::Sketch(v) => cfg.sketch = Some(v),
            ConfigAction::Grid(v) => cfg.grid = Some(v),
            ConfigAction::Labels(v) => cfg.labels = Some(v),
            ConfigAction::Legend(v) => cfg.legend = Some(v),
            ConfigAction::Animate(v) => cfg.animate = Some(v),
            ConfigAction::Preset(v) => cfg.preset = Some(v),
            ConfigAction::Flow(v) => cfg.flow = Some(v),
            ConfigAction::Repulsion(v) => cfg.repulsion = Some(v),
            ConfigAction::SpringLen(v) => cfg.spring_len = Some(v),
            ConfigAction::GroupCohesion(v) => cfg.group_cohesion = Some(v),
            ConfigAction::ZoneGap(v) => cfg.zone_gap = Some(v),
            ConfigAction::FlowBias(v) => cfg.flow_bias = Some(v),
            ConfigAction::EdgeRepulsion(v) => cfg.edge_repulsion = Some(v),
            ConfigAction::Color(k, v) => {
                cfg.colors.insert(k, v);
            }
        }
    }
}

struct ParsedManagedTag {
    scope: TagScope,
    key: String,
    action: Option<ConfigAction>,
    pos: Option<PinnedNodePosition>,
}

fn parse_managed_bebou_tag(comment_body: &str) -> Option<ParsedManagedTag> {
    let body = strip_bebou_namespace(comment_body)?;
    if body.is_empty() {
        return None;
    }

    if let Some(pos) = parse_bebou_pos_tag(comment_body) {
        return Some(ParsedManagedTag {
            scope: TagScope::Pos,
            key: format!("pos:{}", pos.id),
            action: None,
            pos: Some(pos),
        });
    }

    // `@bebou color <class>: <palette:0..14 | #RRGGBB>` (supports colons inside class names).
    if body.len() > 5
        && body[..5].eq_ignore_ascii_case("color")
        && body[5..].starts_with(char::is_whitespace)
    {
        let rest = body[5..].trim();
        let last_colon = rest.rfind(':')?;
        if last_colon == 0 {
            return None;
        }
        let mut split_idx = None;
        let mut color_val = normalize_bebou_color_value(&rest[last_colon + 1..]);
        if color_val.is_some() {
            split_idx = Some(last_colon);
        } else if let Some(prev_colon) = rest[..last_colon].rfind(':') {
            if prev_colon > 0 {
                let candidate = normalize_bebou_color_value(&rest[prev_colon + 1..]);
                if candidate.is_some() {
                    color_val = candidate;
                    split_idx = Some(prev_colon);
                }
            }
        }
        let split_idx = split_idx?;
        let color_val = color_val?;
        let raw_cls = rest[..split_idx].trim();
        let cls_key = normalize_class_key(raw_cls);
        if cls_key.is_empty() || cls_key.contains('\r') || cls_key.contains('\n') {
            return None;
        }
        return Some(ParsedManagedTag {
            scope: TagScope::Config,
            key: format!("color:{cls_key}"),
            action: Some(ConfigAction::Color(cls_key, color_val)),
            pos: None,
        });
    }

    let (raw_key, raw_val) = body.split_once(':')?;
    let key = raw_key.trim().to_ascii_lowercase();
    let val = raw_val.trim();
    if key.is_empty() || val.is_empty() {
        return None;
    }

    let (canon_key, action) = match key.as_str() {
        "theme" => ("theme", ConfigAction::Theme(ThemeId::from_str_id(val)?)),
        "routing" => {
            let mode = match val.to_ascii_lowercase().as_str() {
                "step" | "ortho" | "orthogonal" => 0,
                "curved" | "curve" => 1,
                _ => return None,
            };
            ("routing", ConfigAction::Routing(mode))
        }
        "card" | "card-style" => {
            let style = match val.to_ascii_lowercase().as_str() {
                "bento" => 0,
                "stripe" => 1,
                "icon" => 2,
                _ => return None,
            };
            ("card", ConfigAction::Card(style))
        }
        "sketch" => ("sketch", ConfigAction::Sketch(parse_bool_value(val)?)),
        "grid" => ("grid", ConfigAction::Grid(parse_bool_value(val)?)),
        "labels" => ("labels", ConfigAction::Labels(parse_bool_value(val)?)),
        "legend" => ("legend", ConfigAction::Legend(parse_bool_value(val)?)),
        "animate" => ("animate", ConfigAction::Animate(parse_bool_value(val)?)),
        "preset" => {
            let p = match val.to_ascii_lowercase().as_str() {
                "organic" => 0,
                "clustered" | "zones" => 1,
                "flow" | "flow-lr" | "lr" => 2,
                "stack" | "pedagogic" | "flow-tb" | "tb" => 3,
                _ => return None,
            };
            ("preset", ConfigAction::Preset(p))
        }
        "flow" | "flow-axis" => {
            let axis = match val.to_ascii_lowercase().as_str() {
                "free" | "none" => 0,
                "lr" | "left-to-right" => 1,
                "tb" | "top-to-bottom" => 2,
                _ => return None,
            };
            ("flow", ConfigAction::Flow(axis))
        }
        "repulsion" => {
            let n = parse_finite_float(val)?.clamp(800.0, 12_000.0) as f32;
            ("repulsion", ConfigAction::Repulsion(n))
        }
        "edge-length" | "spring-len" => {
            let n = parse_finite_float(val)?.clamp(85.0, 340.0) as f32;
            ("edge-length", ConfigAction::SpringLen(n))
        }
        "group-tightness" | "group-cohesion" => {
            let n = parse_finite_float(val)?.clamp(0.02, 0.7) as f32;
            ("group-tightness", ConfigAction::GroupCohesion(n))
        }
        "group-gap" | "zone-gap" => {
            let n = parse_finite_float(val)?.clamp(16.0, 140.0) as f32;
            ("group-gap", ConfigAction::ZoneGap(n))
        }
        "flow-gravity" | "flow-bias" => {
            let n = parse_finite_float(val)?.clamp(0.0, 1.0) as f32;
            ("flow-gravity", ConfigAction::FlowBias(n))
        }
        "edge-clearance" | "edge-repulsion" => {
            let n = parse_finite_float(val)?.clamp(0.0, 2.5) as f32;
            ("edge-clearance", ConfigAction::EdgeRepulsion(n))
        }
        _ => return None,
    };

    Some(ParsedManagedTag {
        scope: TagScope::Config,
        key: canon_key.to_string(),
        action: Some(action),
        pos: None,
    })
}

pub fn format_bebou_pos_tag(id: &str, x: f32, y: f32, syntax: DiagramSyntax) -> Option<String> {
    let clean_id = id.trim();
    if clean_id.is_empty() || clean_id.contains('\r') || clean_id.contains('\n') {
        return None;
    }
    if !x.is_finite() || !y.is_finite() {
        return None;
    }
    if (x as f64).abs() > MAX_COORD_ABS || (y as f64).abs() > MAX_COORD_ABS {
        return None;
    }
    Some(format!(
        "{} @bebou pos {clean_id}: {},{}",
        syntax.comment_prefix(),
        round_coord(x),
        round_coord(y)
    ))
}

/// Extract pinned node positions from graph metadata + flat `nodes = [x, y, w, h, pinned]*N`.
pub fn collect_pinned_positions(graph: &GraphIR, nodes_buf: &[f32]) -> Vec<PinnedNodePosition> {
    let mut out = Vec::new();
    let count = graph.leaves.len().min(nodes_buf.len() / 5);
    for i in 0..count {
        let b = i * 5;
        if nodes_buf[b + 4] > 0.5 {
            let x = nodes_buf[b];
            let y = nodes_buf[b + 1];
            if x.is_finite() && y.is_finite() {
                out.push(PinnedNodePosition {
                    id: graph.leaves[i].id.clone(),
                    x,
                    y,
                });
            }
        }
    }
    out
}

#[derive(Default)]
struct QuoteState {
    in_double: bool,
    in_single: bool,
}

fn find_comment_start(line: &str, syntax: DiagramSyntax, state: &mut QuoteState) -> Option<usize> {
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if state.in_double {
            if b == b'\\' && i + 1 < bytes.len() {
                let next_ch = line[i + 1..].chars().next().unwrap();
                i += 1 + next_ch.len_utf8();
                continue;
            }
            if b == b'"' {
                state.in_double = false;
            }
            let ch = line[i..].chars().next().unwrap();
            i += ch.len_utf8();
            continue;
        }
        if state.in_single {
            if b == b'\\' && i + 1 < bytes.len() {
                let next_ch = line[i + 1..].chars().next().unwrap();
                i += 1 + next_ch.len_utf8();
                continue;
            }
            if b == b'\'' {
                state.in_single = false;
            }
            let ch = line[i..].chars().next().unwrap();
            i += ch.len_utf8();
            continue;
        }
        if b == b'"' {
            state.in_double = true;
            i += 1;
            continue;
        }
        if syntax == DiagramSyntax::D2 && b == b'\'' {
            let prev_is_word = i > 0
                && line[..i]
                    .chars()
                    .next_back()
                    .is_some_and(|c| c.is_alphanumeric());
            if !prev_is_word {
                state.in_single = true;
            }
            i += 1;
            continue;
        }
        if syntax == DiagramSyntax::D2 && b == b'#' {
            return Some(i);
        }
        if syntax == DiagramSyntax::Mermaid && b == b'%' && i + 1 < bytes.len() && bytes[i + 1] == b'%' {
            return Some(i);
        }
        let ch = line[i..].chars().next().unwrap();
        i += ch.len_utf8();
    }
    None
}

fn normalize_d2_tag_id(raw_id: &str) -> String {
    if !raw_id.contains('"') && !raw_id.contains('\'') {
        return raw_id.to_string();
    }
    let mut segs: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut in_double = false;
    let mut in_single = false;
    let mut escape = false;
    let mut saw_quote = false;
    for ch in raw_id.chars() {
        if escape {
            cur.push(ch);
            escape = false;
            continue;
        }
        if (in_double || in_single) && ch == '\\' {
            escape = true;
            continue;
        }
        if ch == '"' && !in_single {
            in_double = !in_double;
            saw_quote = true;
            continue;
        }
        if ch == '\'' && !in_double && (in_single || cur.is_empty()) {
            in_single = !in_single;
            saw_quote = true;
            continue;
        }
        if ch == '.' && !in_double && !in_single {
            let seg = cur.trim();
            if seg.is_empty() {
                return raw_id.to_string();
            }
            segs.push(seg.to_string());
            cur.clear();
            saw_quote = false;
            continue;
        }
        if !in_double
            && !in_single
            && !saw_quote
            && !(ch.is_alphanumeric() || ch == '_' || ch == '-')
        {
            return raw_id.to_string();
        }
        cur.push(ch);
    }
    if in_double || in_single {
        return raw_id.to_string();
    }
    let last = cur.trim();
    if last.is_empty() {
        return raw_id.to_string();
    }
    segs.push(last.to_string());
    segs.join(".")
}

pub fn parse_bebou_config(source: &str, syntax: DiagramSyntax) -> ParsedBebouConfig {
    let mut cfg = empty_parsed_bebou_config();
    let prefix_len = syntax.comment_prefix().len();
    let mut quote_state = QuoteState::default();

    for line in split_lines(source) {
        if let Some(comment_start) = find_comment_start(line, syntax, &mut quote_state) {
            if let Some(tag) = parse_managed_bebou_tag(&line[comment_start + prefix_len..]) {
                if tag.scope == TagScope::Config {
                    if let Some(action) = tag.action {
                        action.apply(&mut cfg);
                    }
                }
            }
        }
    }
    cfg
}

fn build_desired_config_tag_map(
    config: &BebouDiagramConfig,
    syntax: DiagramSyntax,
) -> Vec<(String, String)> {
    let p = syntax.comment_prefix();
    let mut out = Vec::new();
    let mut add = |key: String, body: String| out.push((key, format!("{p} @bebou {body}")));

    if config.theme != DEFAULT_BEBOU_CONFIG.theme {
        add("theme".into(), format!("theme: {}", config.theme.as_str()));
    }
    if config.routing != DEFAULT_BEBOU_CONFIG.routing {
        add("routing".into(), format!("routing: {}", routing_name(config.routing)));
    }
    if config.card != DEFAULT_BEBOU_CONFIG.card {
        add("card".into(), format!("card: {}", card_name(config.card)));
    }
    if config.sketch != DEFAULT_BEBOU_CONFIG.sketch {
        add(
            "sketch".into(),
            format!("sketch: {}", if config.sketch { "on" } else { "off" }),
        );
    }
    if config.grid != DEFAULT_BEBOU_CONFIG.grid {
        add(
            "grid".into(),
            format!("grid: {}", if config.grid { "on" } else { "off" }),
        );
    }
    if config.labels != DEFAULT_BEBOU_CONFIG.labels {
        add(
            "labels".into(),
            format!("labels: {}", if config.labels { "on" } else { "off" }),
        );
    }
    if config.legend != DEFAULT_BEBOU_CONFIG.legend {
        add(
            "legend".into(),
            format!("legend: {}", if config.legend { "on" } else { "off" }),
        );
    }
    if config.animate != DEFAULT_BEBOU_CONFIG.animate {
        add(
            "animate".into(),
            format!("animate: {}", if config.animate { "on" } else { "off" }),
        );
    }
    if config.preset != DEFAULT_BEBOU_CONFIG.preset {
        add("preset".into(), format!("preset: {}", preset_name(config.preset)));
    }

    let preset_base = get_force_preset(config.preset).params;
    let f = &config.forces;
    if f.flow_axis != preset_base.flow_axis {
        add("flow".into(), format!("flow: {}", flow_name(f.flow_axis)));
    }
    if f.repulsion.is_finite() && (f.repulsion - preset_base.repulsion).abs() > 0.5 {
        add(
            "repulsion".into(),
            format!("repulsion: {}", f.repulsion.clamp(800.0, 12_000.0).round() as i64),
        );
    }
    if f.spring_len.is_finite() && (f.spring_len - preset_base.spring_len).abs() > 0.5 {
        add(
            "edge-length".into(),
            format!("edge-length: {}", f.spring_len.clamp(85.0, 340.0).round() as i64),
        );
    }
    if f.group_cohesion.is_finite() && (f.group_cohesion - preset_base.group_cohesion).abs() > FLOAT_EPS {
        add(
            "group-tightness".into(),
            format!(
                "group-tightness: {}",
                format_float(f.group_cohesion.clamp(0.02, 0.7), 2)
            ),
        );
    }
    if f.zone_gap.is_finite() && (f.zone_gap - preset_base.zone_gap).abs() > 0.5 {
        add(
            "group-gap".into(),
            format!("group-gap: {}", f.zone_gap.clamp(16.0, 140.0).round() as i64),
        );
    }
    if f.flow_bias.is_finite() && (f.flow_bias - preset_base.flow_bias).abs() > FLOAT_EPS {
        add(
            "flow-gravity".into(),
            format!("flow-gravity: {}", format_float(f.flow_bias.clamp(0.0, 1.0), 2)),
        );
    }
    if f.edge_repulsion.is_finite()
        && (f.edge_repulsion - preset_base.edge_repulsion).abs() > FLOAT_EPS
    {
        add(
            "edge-clearance".into(),
            format!(
                "edge-clearance: {}",
                format_float(f.edge_repulsion.clamp(0.0, 2.5), 2)
            ),
        );
    }

    let mut sorted_keys: Vec<&String> = config.class_overrides.keys().collect();
    sorted_keys.sort();
    for raw_key in sorted_keys {
        let cls_key = normalize_class_key(raw_key);
        if cls_key.is_empty() || cls_key.contains('\r') || cls_key.contains('\n') {
            continue;
        }
        if let Some(color_val) = normalize_bebou_color_value(&config.class_overrides[raw_key]) {
            add(format!("color:{cls_key}"), format!("color {cls_key}: {color_val}"));
        }
    }

    out
}

struct ScannedLineInfo {
    comment_start: Option<usize>,
    is_full_line: bool,
    is_any_bebou_tag: bool,
    managed_scope: Option<TagScope>,
    managed_key: Option<String>,
}

struct OutMeta {
    is_full_line: bool,
    is_any_bebou_tag: bool,
    scope: Option<TagScope>,
}

fn sync_scoped_bebou_tags(
    source: &str,
    scope: TagScope,
    desired: &[(String, String)],
    syntax: DiagramSyntax,
) -> String {
    let eol = if source.contains("\r\n") { "\r\n" } else { "\n" };
    let had_trailing_newline = source.ends_with('\n');
    let body = if let Some(b) = source.strip_suffix("\r\n") {
        b
    } else if had_trailing_newline {
        source.strip_suffix('\n').unwrap_or(source)
    } else {
        source
    };
    let lines: Vec<&str> = if body.is_empty() {
        Vec::new()
    } else {
        split_lines(body)
    };

    let desired_map: HashMap<&str, &str> = desired
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();

    let prefix_len = syntax.comment_prefix().len();
    let mut quote_state = QuoteState::default();
    let scanned: Vec<ScannedLineInfo> = lines
        .iter()
        .map(|line| {
            let Some(comment_start) = find_comment_start(line, syntax, &mut quote_state) else {
                return ScannedLineInfo {
                    comment_start: None,
                    is_full_line: false,
                    is_any_bebou_tag: false,
                    managed_scope: None,
                    managed_key: None,
                };
            };
            let comment_body = &line[comment_start + prefix_len..];
            let is_full_line = line[..comment_start].trim().is_empty();
            let is_any_bebou_tag = strip_bebou_namespace(comment_body).is_some();
            let Some(managed) = parse_managed_bebou_tag(comment_body) else {
                return ScannedLineInfo {
                    comment_start: Some(comment_start),
                    is_full_line,
                    is_any_bebou_tag,
                    managed_scope: None,
                    managed_key: None,
                };
            };
            let mut managed_key = managed.key;
            if managed.scope == TagScope::Pos && syntax == DiagramSyntax::D2 {
                if let Some(pos) = managed.pos {
                    if !desired_map.contains_key(managed_key.as_str()) {
                        managed_key = format!("pos:{}", normalize_d2_tag_id(&pos.id));
                    }
                }
            }
            ScannedLineInfo {
                comment_start: Some(comment_start),
                is_full_line,
                is_any_bebou_tag,
                managed_scope: Some(managed.scope),
                managed_key: Some(managed_key),
            }
        })
        .collect();

    let mut last_index_by_key: HashMap<&str, usize> = HashMap::new();
    for (i, info) in scanned.iter().enumerate() {
        if info.managed_scope == Some(scope) {
            if let Some(k) = info.managed_key.as_deref() {
                last_index_by_key.insert(k, i);
            }
        }
    }

    let mut out_lines: Vec<String> = Vec::new();
    let mut out_meta: Vec<OutMeta> = Vec::new();
    let mut written_keys: HashSet<String> = HashSet::new();
    let mut removed_at_start = false;
    let mut removed_at_tail = false;

    for (i, info) in scanned.iter().enumerate() {
        let managed_key = info.managed_key.as_deref();
        if info.managed_scope != Some(scope) || managed_key.is_none() {
            out_lines.push(lines[i].to_string());
            out_meta.push(OutMeta {
                is_full_line: info.is_full_line,
                is_any_bebou_tag: info.is_any_bebou_tag,
                scope: info.managed_scope,
            });
            continue;
        }
        let mk = managed_key.unwrap();
        let comment_start = info.comment_start.unwrap();
        if let Some(formatted) = desired_map.get(mk) {
            if last_index_by_key.get(mk) == Some(&i) {
                out_lines.push(format!("{}{formatted}", &lines[i][..comment_start]));
                out_meta.push(OutMeta {
                    is_full_line: info.is_full_line,
                    is_any_bebou_tag: true,
                    scope: Some(scope),
                });
                written_keys.insert(mk.to_string());
                continue;
            }
        }
        if info.is_full_line {
            if out_lines.is_empty() {
                removed_at_start = true;
            }
            let has_non_empty_after = lines[i + 1..].iter().any(|l| !l.trim().is_empty());
            if !has_non_empty_after {
                removed_at_tail = true;
            }
        } else {
            out_lines.push(lines[i][..comment_start].trim_end().to_string());
            out_meta.push(OutMeta {
                is_full_line: false,
                is_any_bebou_tag: false,
                scope: None,
            });
        }
    }

    let additions: Vec<String> = desired
        .iter()
        .filter(|(k, _)| !written_keys.contains(k.as_str()))
        .map(|(_, v)| v.clone())
        .collect();

    if !additions.is_empty() {
        let mut tail_end = out_lines.len() as isize - 1;
        while tail_end >= 0 && out_lines[tail_end as usize].trim().is_empty() {
            tail_end -= 1;
        }
        let mut tail_block_start: isize = -1;
        if tail_end >= 0
            && out_meta[tail_end as usize].is_full_line
            && out_meta[tail_end as usize].is_any_bebou_tag
        {
            tail_block_start = tail_end;
            while tail_block_start > 0
                && out_meta[(tail_block_start - 1) as usize].is_full_line
                && out_meta[(tail_block_start - 1) as usize].is_any_bebou_tag
            {
                tail_block_start -= 1;
            }
        }

        if tail_block_start >= 0 {
            if scope == TagScope::Config {
                let mut insert_at = (tail_end + 1) as usize;
                for k in (tail_block_start as usize)..=(tail_end as usize) {
                    if out_meta[k].scope == Some(TagScope::Pos) {
                        insert_at = k;
                        break;
                    }
                }
                out_lines.splice(insert_at..insert_at, additions);
            } else {
                let insert_at = (tail_end + 1) as usize;
                out_lines.splice(insert_at..insert_at, additions);
            }
        } else {
            if let Some(last) = out_lines.last() {
                if !last.trim().is_empty() {
                    out_lines.push(String::new());
                }
            }
            out_lines.extend(additions);
        }
    } else {
        if removed_at_tail && out_lines.last().is_some_and(|l| l.trim().is_empty()) {
            out_lines.pop();
        }
        if removed_at_start && out_lines.first().is_some_and(|l| l.trim().is_empty()) {
            out_lines.remove(0);
        }
    }

    if out_lines.is_empty() {
        return String::new();
    }
    let mut joined = out_lines.join(eol);
    if had_trailing_newline {
        joined.push_str(eol);
    }
    joined
}

pub fn sync_bebou_pos_tags(
    source: &str,
    pinned: &[PinnedNodePosition],
    syntax: DiagramSyntax,
) -> String {
    let mut desired: Vec<(String, String)> = Vec::new();
    let mut seen: HashMap<String, usize> = HashMap::new();
    for entry in pinned {
        if let Some(formatted) = format_bebou_pos_tag(&entry.id, entry.x, entry.y, syntax) {
            let key = format!("pos:{}", entry.id.trim());
            if let Some(&idx) = seen.get(&key) {
                desired[idx].1 = formatted;
            } else {
                seen.insert(key.clone(), desired.len());
                desired.push((key, formatted));
            }
        }
    }
    sync_scoped_bebou_tags(source, TagScope::Pos, &desired, syntax)
}

pub fn strip_bebou_pos_tags(source: &str, syntax: DiagramSyntax) -> String {
    sync_bebou_pos_tags(source, &[], syntax)
}

pub fn parse_bebou_pos_tags(source: &str, syntax: DiagramSyntax) -> Vec<PinnedNodePosition> {
    let prefix_len = syntax.comment_prefix().len();
    let mut quote_state = QuoteState::default();
    let mut order: Vec<String> = Vec::new();
    let mut by_id: HashMap<String, PinnedNodePosition> = HashMap::new();

    for line in split_lines(source) {
        if let Some(comment_start) = find_comment_start(line, syntax, &mut quote_state) {
            if let Some(pos) = parse_bebou_pos_tag(&line[comment_start + prefix_len..]) {
                let id = if syntax == DiagramSyntax::D2 {
                    normalize_d2_tag_id(&pos.id)
                } else {
                    pos.id
                };
                if !by_id.contains_key(&id) {
                    order.push(id.clone());
                }
                by_id.insert(
                    id.clone(),
                    PinnedNodePosition {
                        id,
                        x: pos.x,
                        y: pos.y,
                    },
                );
            }
        }
    }
    order
        .into_iter()
        .filter_map(|id| by_id.remove(&id))
        .collect()
}

pub fn find_stale_bebou_pos_tags<'a>(
    source: &str,
    leaf_node_ids: impl IntoIterator<Item = &'a str>,
    syntax: DiagramSyntax,
) -> Vec<PinnedNodePosition> {
    let valid_ids: HashSet<&str> = leaf_node_ids.into_iter().collect();
    parse_bebou_pos_tags(source, syntax)
        .into_iter()
        .filter(|e| !valid_ids.contains(e.id.as_str()))
        .collect()
}

pub fn rebind_bebou_pos_tag(
    source: &str,
    stale_id: &str,
    target_id: &str,
    syntax: DiagramSyntax,
) -> String {
    let clean_target = target_id.trim();
    if clean_target.is_empty() || clean_target.contains('\r') || clean_target.contains('\n') {
        return source.to_string();
    }
    let norm_stale = if syntax == DiagramSyntax::D2 {
        normalize_d2_tag_id(stale_id.trim())
    } else {
        stale_id.trim().to_string()
    };
    let norm_target = if syntax == DiagramSyntax::D2 {
        normalize_d2_tag_id(clean_target)
    } else {
        clean_target.to_string()
    };
    if norm_stale.is_empty() || norm_stale == norm_target {
        return source.to_string();
    }

    let all_pos = parse_bebou_pos_tags(source, syntax);
    let Some(stale_entry) = all_pos.iter().find(|e| e.id == norm_stale) else {
        return source.to_string();
    };
    let mut next_pinned = Vec::new();
    let mut inserted = false;
    for entry in &all_pos {
        if entry.id == norm_stale || entry.id == norm_target {
            if !inserted {
                next_pinned.push(PinnedNodePosition {
                    id: clean_target.to_string(),
                    x: stale_entry.x,
                    y: stale_entry.y,
                });
                inserted = true;
            }
            continue;
        }
        next_pinned.push(entry.clone());
    }
    sync_bebou_pos_tags(source, &next_pinned, syntax)
}

pub fn sync_live_bebou_pos_tags<'a>(
    source: &str,
    pinned: &[PinnedNodePosition],
    leaf_node_ids: impl IntoIterator<Item = &'a str>,
    syntax: DiagramSyntax,
) -> String {
    let stale = find_stale_bebou_pos_tags(source, leaf_node_ids, syntax);
    if stale.is_empty() {
        return sync_bebou_pos_tags(source, pinned, syntax);
    }
    let mut combined = Vec::with_capacity(pinned.len() + stale.len());
    combined.extend_from_slice(pinned);
    combined.extend(stale);
    sync_bebou_pos_tags(source, &combined, syntax)
}

pub fn remove_bebou_pos_tags<'a>(
    source: &str,
    ids_to_remove: impl IntoIterator<Item = &'a str>,
    syntax: DiagramSyntax,
) -> String {
    let mut drop_set = HashSet::new();
    for raw_id in ids_to_remove {
        let clean = raw_id.trim();
        if clean.is_empty() {
            continue;
        }
        drop_set.insert(if syntax == DiagramSyntax::D2 {
            normalize_d2_tag_id(clean)
        } else {
            clean.to_string()
        });
    }
    if drop_set.is_empty() {
        return source.to_string();
    }
    let all_pos = parse_bebou_pos_tags(source, syntax);
    let remaining: Vec<PinnedNodePosition> = all_pos
        .iter()
        .filter(|e| !drop_set.contains(&e.id))
        .cloned()
        .collect();
    if remaining.len() == all_pos.len() {
        return source.to_string();
    }
    sync_bebou_pos_tags(source, &remaining, syntax)
}

pub fn sync_bebou_config_tags(
    source: &str,
    config: &BebouDiagramConfig,
    syntax: DiagramSyntax,
) -> String {
    let desired = build_desired_config_tag_map(config, syntax);
    sync_scoped_bebou_tags(source, TagScope::Config, &desired, syntax)
}

pub fn parsed_config_from_live(config: &BebouDiagramConfig) -> ParsedBebouConfig {
    let mut out = empty_parsed_bebou_config();
    if config.theme != DEFAULT_BEBOU_CONFIG.theme {
        out.theme = Some(config.theme);
    }
    if config.routing != DEFAULT_BEBOU_CONFIG.routing {
        out.routing = Some(config.routing);
    }
    if config.card != DEFAULT_BEBOU_CONFIG.card {
        out.card = Some(config.card);
    }
    if config.sketch != DEFAULT_BEBOU_CONFIG.sketch {
        out.sketch = Some(config.sketch);
    }
    if config.grid != DEFAULT_BEBOU_CONFIG.grid {
        out.grid = Some(config.grid);
    }
    if config.labels != DEFAULT_BEBOU_CONFIG.labels {
        out.labels = Some(config.labels);
    }
    if config.legend != DEFAULT_BEBOU_CONFIG.legend {
        out.legend = Some(config.legend);
    }
    if config.animate != DEFAULT_BEBOU_CONFIG.animate {
        out.animate = Some(config.animate);
    }
    if config.preset != DEFAULT_BEBOU_CONFIG.preset {
        out.preset = Some(config.preset);
    }

    let preset_base = get_force_preset(config.preset).params;
    let f = &config.forces;
    if f.flow_axis != preset_base.flow_axis {
        out.flow = Some(f.flow_axis);
    }
    if f.repulsion.is_finite() && (f.repulsion - preset_base.repulsion).abs() > 0.5 {
        out.repulsion = Some(f.repulsion.clamp(800.0, 12_000.0).round());
    }
    if f.spring_len.is_finite() && (f.spring_len - preset_base.spring_len).abs() > 0.5 {
        out.spring_len = Some(f.spring_len.clamp(85.0, 340.0).round());
    }
    if f.group_cohesion.is_finite()
        && (f.group_cohesion - preset_base.group_cohesion).abs() > FLOAT_EPS
    {
        let c = f.group_cohesion.clamp(0.02, 0.7);
        out.group_cohesion = Some((c * 100.0).round() / 100.0);
    }
    if f.zone_gap.is_finite() && (f.zone_gap - preset_base.zone_gap).abs() > 0.5 {
        out.zone_gap = Some(f.zone_gap.clamp(16.0, 140.0).round());
    }
    if f.flow_bias.is_finite() && (f.flow_bias - preset_base.flow_bias).abs() > FLOAT_EPS {
        let c = f.flow_bias.clamp(0.0, 1.0);
        out.flow_bias = Some((c * 100.0).round() / 100.0);
    }
    if f.edge_repulsion.is_finite()
        && (f.edge_repulsion - preset_base.edge_repulsion).abs() > FLOAT_EPS
    {
        let c = f.edge_repulsion.clamp(0.0, 2.5);
        out.edge_repulsion = Some((c * 100.0).round() / 100.0);
    }

    for (raw_key, raw_val) in &config.class_overrides {
        let cls_key = normalize_class_key(raw_key);
        if cls_key.is_empty() || cls_key.contains('\r') || cls_key.contains('\n') {
            continue;
        }
        if let Some(color_val) = normalize_bebou_color_value(raw_val) {
            out.colors.insert(cls_key, color_val);
        }
    }
    out
}

pub fn resolve_config_from_tags(
    current: &BebouDiagramConfig,
    prev_applied: &ParsedBebouConfig,
    parsed: &ParsedBebouConfig,
) -> ResolvedConfigResult {
    macro_rules! pick_scalar {
        ($field:ident) => {
            if let Some(v) = parsed.$field {
                v
            } else if prev_applied.$field.is_some() {
                DEFAULT_BEBOU_CONFIG.$field
            } else {
                current.$field
            }
        };
    }

    let theme = pick_scalar!(theme);
    let routing = pick_scalar!(routing);
    let card = pick_scalar!(card);
    let sketch = pick_scalar!(sketch);
    let grid = pick_scalar!(grid);
    let labels = pick_scalar!(labels);
    let legend = pick_scalar!(legend);
    let animate = pick_scalar!(animate);
    let preset = pick_scalar!(preset);

    let preset_changed = preset != current.preset;
    let preset_defaults = get_force_preset(preset).params;
    let base_forces = if preset_changed {
        preset_defaults
    } else {
        current.forces
    };

    macro_rules! pick_force {
        ($fkey:ident, $pkey:ident) => {
            if let Some(v) = parsed.$pkey {
                v
            } else if !preset_changed && prev_applied.$pkey.is_some() {
                preset_defaults.$fkey
            } else {
                base_forces.$fkey
            }
        };
    }

    let mut forces = ForceParams {
        flow_axis: pick_force!(flow_axis, flow),
        repulsion: pick_force!(repulsion, repulsion),
        spring_len: pick_force!(spring_len, spring_len),
        group_cohesion: pick_force!(group_cohesion, group_cohesion),
        zone_gap: pick_force!(zone_gap, zone_gap),
        flow_bias: pick_force!(flow_bias, flow_bias),
        edge_repulsion: pick_force!(edge_repulsion, edge_repulsion),
    };

    if parsed.flow.is_some_and(|f| f != 0)
        && parsed.flow_bias.is_none()
        && forces.flow_bias < 0.08
    {
        forces.flow_bias = 0.36;
    } else if !preset_changed
        && prev_applied.flow.is_some_and(|f| f != 0)
        && prev_applied.flow_bias.is_none()
        && parsed.flow_bias.is_none()
        && !parsed.flow.is_some_and(|f| f != 0)
    {
        forces.flow_bias = preset_defaults.flow_bias;
    }

    let mut class_overrides = current.class_overrides.clone();
    for old_cls in prev_applied.colors.keys() {
        if !parsed.colors.contains_key(old_cls) {
            class_overrides.remove(old_cls);
        }
    }
    for (cls, val) in &parsed.colors {
        class_overrides.insert(cls.clone(), val.clone());
    }

    let flow_axis_changed = forces.flow_axis != current.forces.flow_axis;
    let layout_changed = preset_changed
        || flow_axis_changed
        || (forces.repulsion - current.forces.repulsion).abs() > 0.5
        || (forces.spring_len - current.forces.spring_len).abs() > 0.5
        || (forces.group_cohesion - current.forces.group_cohesion).abs() > FLOAT_EPS
        || (forces.zone_gap - current.forces.zone_gap).abs() > 0.5
        || (forces.flow_bias - current.forces.flow_bias).abs() > FLOAT_EPS
        || (forces.edge_repulsion - current.forces.edge_repulsion).abs() > FLOAT_EPS;

    ResolvedConfigResult {
        config: BebouDiagramConfig {
            theme,
            routing,
            card,
            sketch,
            grid,
            labels,
            legend,
            animate,
            preset,
            forces,
            class_overrides,
        },
        layout_changed,
        reseed_recommended: preset_changed || flow_axis_changed,
        routing_changed: routing != current.routing,
        card_style_changed: card != current.card,
        sketch_changed: sketch != current.sketch,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::d2::parse_d2;

    fn make_default_config() -> BebouDiagramConfig {
        BebouDiagramConfig::default()
    }

    fn make_preset_config(preset: u8) -> BebouDiagramConfig {
        BebouDiagramConfig {
            preset,
            forces: get_force_preset(preset).params,
            ..Default::default()
        }
    }

    #[test]
    fn parses_canonical_and_colon_pos_tags() {
        assert_eq!(
            parse_bebou_pos_tag(" @bebou pos aws.eks.api: 120,-45 "),
            Some(PinnedNodePosition {
                id: "aws.eks.api".into(),
                x: 120.0,
                y: -45.0,
            })
        );
        assert_eq!(
            parse_bebou_pos_tag("@bebou:pos API Gateway.sub: 12.5, -33.25"),
            Some(PinnedNodePosition {
                id: "API Gateway.sub".into(),
                x: 12.5,
                y: -33.25,
            })
        );
        assert_eq!(
            parse_bebou_pos_tag("@bebou pos svc:v2: 0, 0"),
            Some(PinnedNodePosition {
                id: "svc:v2".into(),
                x: 0.0,
                y: 0.0,
            })
        );
    }

    #[test]
    fn rejects_malformed_pos_tags() {
        for bad in [
            "@bebou theme: blueprint",
            "@beboupos cdn: 10,20",
            "@bebou pos cdn: NaN,20",
            "@bebou pos cdn: 0x10,20",
            "@bebou pos cdn: 0b10,20",
            "@bebou pos cdn: 10,20,30",
            "@bebou pos cdn: 250000,20",
            "@bebou pos : 10,20",
        ] {
            assert_eq!(parse_bebou_pos_tag(bad), None, "should reject {bad:?}");
        }
    }

    #[test]
    fn formats_rounded_pos_tags_without_negative_zero() {
        assert_eq!(
            format_bebou_pos_tag("aws.alb", -0.2, 44.6, DiagramSyntax::D2),
            Some("# @bebou pos aws.alb: 0,45".into())
        );
        assert_eq!(
            format_bebou_pos_tag("api", -120.4, 33.7, DiagramSyntax::Mermaid),
            Some("%% @bebou pos api: -120,34".into())
        );
        assert_eq!(format_bebou_pos_tag("bad\nid", 10.0, 20.0, DiagramSyntax::D2), None);
        assert_eq!(format_bebou_pos_tag("ok", f32::INFINITY, 20.0, DiagramSyntax::D2), None);
    }

    #[test]
    fn pos_comment_sync_round_trip() {
        let base_d2 = [
            "# Production topology",
            "# @bebou theme: swiss",
            r#"cdn: "CloudFront # @bebou pos cdn: 999,999""#,
            "aws: AWS {",
            "  alb: ALB",
            "}",
            "cdn -> aws.alb: HTTPS",
        ]
        .join("\n");

        let p1 = sync_bebou_pos_tags(
            &base_d2,
            &[PinnedNodePosition { id: "cdn".into(), x: -240.3, y: 12.6 }],
            DiagramSyntax::D2,
        );
        assert_eq!(p1, format!("{base_d2}\n\n# @bebou pos cdn: -240,13"));

        let p2 = sync_bebou_pos_tags(
            &p1,
            &[
                PinnedNodePosition { id: "cdn".into(), x: -240.3, y: 12.6 },
                PinnedNodePosition { id: "aws.alb".into(), x: 88.2, y: -44.8 },
            ],
            DiagramSyntax::D2,
        );
        assert_eq!(
            p2,
            format!("{base_d2}\n\n# @bebou pos cdn: -240,13\n# @bebou pos aws.alb: 88,-45")
        );

        let dragged = sync_bebou_pos_tags(
            &p2,
            &[
                PinnedNodePosition { id: "cdn".into(), x: -100.0, y: 64.0 },
                PinnedNodePosition { id: "aws.alb".into(), x: 88.0, y: -45.0 },
            ],
            DiagramSyntax::D2,
        );
        assert_eq!(
            dragged,
            format!("{base_d2}\n\n# @bebou pos cdn: -100,64\n# @bebou pos aws.alb: 88,-45")
        );

        let unpinned = sync_bebou_pos_tags(
            &dragged,
            &[PinnedNodePosition { id: "aws.alb".into(), x: 88.0, y: -45.0 }],
            DiagramSyntax::D2,
        );
        assert_eq!(unpinned, format!("{base_d2}\n\n# @bebou pos aws.alb: 88,-45"));

        assert_eq!(strip_bebou_pos_tags(&unpinned, DiagramSyntax::D2), base_d2);
    }

    #[test]
    fn preserves_crlf_trailing_newline_inline_and_dedup() {
        let with_inline = [
            "# @bebou pos a: 1,2",
            "a: Alpha # @bebou pos a: 10,20",
            "b: Beta # regular inline comment",
            "a -> b",
            "",
        ]
        .join("\r\n");

        let updated = sync_bebou_pos_tags(
            &with_inline,
            &[PinnedNodePosition { id: "a".into(), x: 55.0, y: -12.0 }],
            DiagramSyntax::D2,
        );
        assert_eq!(
            updated,
            ["a: Alpha # @bebou pos a: 55,-12", "b: Beta # regular inline comment", "a -> b", ""]
                .join("\r\n")
        );
        assert_eq!(
            strip_bebou_pos_tags(&updated, DiagramSyntax::D2),
            ["a: Alpha", "b: Beta # regular inline comment", "a -> b", ""].join("\r\n")
        );
    }

    #[test]
    fn mermaid_and_multiline_quoted_labels() {
        let mmd = [
            "flowchart LR",
            r#"  api["API"#,
            "%% @bebou pos db: 1,2",
            r#"Service"] --> db[(Postgres)]"#,
        ]
        .join("\n");

        let pinned = sync_bebou_pos_tags(
            &mmd,
            &[PinnedNodePosition { id: "api".into(), x: -180.0, y: 65.0 }],
            DiagramSyntax::Mermaid,
        );
        assert_eq!(pinned, format!("{mmd}\n\n%% @bebou pos api: -180,65"));
        assert_eq!(strip_bebou_pos_tags(&pinned, DiagramSyntax::Mermaid), mmd);

        let mixed = "a: Alpha\r\nb: Beta\n";
        assert_eq!(
            sync_bebou_pos_tags(
                mixed,
                &[PinnedNodePosition { id: "a".into(), x: 10.0, y: 20.0 }],
                DiagramSyntax::D2,
            ),
            "a: Alpha\r\nb: Beta\r\n\r\n# @bebou pos a: 10,20\r\n"
        );

        let multiline_d2 = [
            "a: \"Line 1",
            "# @bebou pos a: 999,999",
            "Line 3\" # @bebou pos a: 10,20",
            "b: Beta",
        ]
        .join("\n");
        let updated_d2 = sync_bebou_pos_tags(
            &multiline_d2,
            &[PinnedNodePosition { id: "a".into(), x: 50.0, y: -15.0 }],
            DiagramSyntax::D2,
        );
        assert_eq!(
            updated_d2,
            ["a: \"Line 1", "# @bebou pos a: 999,999", "Line 3\" # @bebou pos a: 50,-15", "b: Beta"]
                .join("\n")
        );
        assert_eq!(
            strip_bebou_pos_tags(&updated_d2, DiagramSyntax::D2),
            ["a: \"Line 1", "# @bebou pos a: 999,999", "Line 3\"", "b: Beta"].join("\n")
        );
    }

    #[test]
    fn collects_only_pinned_nodes_from_geometry() {
        let g = parse_d2("cdn: CDN\naws.alb: ALB\naws.rds: RDS");
        let nodes = [
            -240.0, 12.0, 152.0, 54.0, 1.0,
            10.0, 20.0, 152.0, 54.0, 0.0,
            300.0, -80.0, 152.0, 54.0, 1.0,
        ];
        assert_eq!(
            collect_pinned_positions(&g, &nodes),
            vec![
                PinnedNodePosition { id: "cdn".into(), x: -240.0, y: 12.0 },
                PinnedNodePosition { id: "aws.rds".into(), x: 300.0, y: -80.0 },
            ]
        );
    }

    #[test]
    fn detects_syntax_and_normalizes_colors() {
        assert_eq!(detect_diagram_syntax("a -> b"), DiagramSyntax::D2);
        assert_eq!(
            detect_diagram_syntax("%% leading comment\nflowchart LR\n  a --> b"),
            DiagramSyntax::Mermaid
        );
        assert_eq!(detect_diagram_syntax("graph tb\n  a --> b"), DiagramSyntax::Mermaid);
        assert_eq!(detect_diagram_syntax("classDiagram\n  class A"), DiagramSyntax::Mermaid);
        assert_eq!(
            detect_diagram_syntax("C4Deployment\n  Node(n, \"N\")"),
            DiagramSyntax::Mermaid
        );
        assert_eq!(
            detect_diagram_syntax("graph: Graph Node\ngraph -> b"),
            DiagramSyntax::D2
        );

        assert_eq!(normalize_bebou_color_value("palette:0"), Some("palette:0".into()));
        assert_eq!(normalize_bebou_color_value("PALETTE:14"), Some("palette:14".into()));
        assert_eq!(normalize_bebou_color_value("palette:15"), None);
        assert_eq!(normalize_bebou_color_value("palette:-1"), None);
        assert_eq!(normalize_bebou_color_value("#f0a"), Some("#FF00AA".into()));
        assert_eq!(normalize_bebou_color_value("#2563eb"), Some("#2563EB".into()));
        assert_eq!(normalize_bebou_color_value("red"), None);
        assert_eq!(normalize_bebou_color_value("javascript:alert(1)"), None);
    }

    #[test]
    fn parses_all_config_tags_with_clamping_and_last_wins() {
        let src = [
            "a: \"Label with # @bebou theme: darkops inside\"",
            "b: \"Multiline",
            "# @bebou sketch: on",
            "end\"",
            "# @bebou author: pierre",
            "# @bebou theme: paper",
            "# @bebou:theme: blueprint",
            "# @bebou routing: curved",
            "# @bebou card: stripe",
            "# @bebou sketch: false",
            "# @bebou grid: off",
            "# @bebou labels: 0",
            "# @bebou legend: no",
            "# @bebou animate: off",
            "# @bebou preset: pedagogic",
            "# @bebou flow: lr",
            "# @bebou repulsion: 99999",
            "# @bebou spring-len: 230",
            "# @bebou group-cohesion: 0.42",
            "# @bebou zone-gap: 90",
            "# @bebou flow-bias: 0.72",
            "# @bebou edge-repulsion: 1.4",
            "# @bebou color Network: palette:11",
            "# @bebou color auth: #7c3aed",
            "# @bebou color bad: notacolor",
            "# @bebou theme: invalid-theme",
            "# @bebou pos a: 10,20",
            "a -> b",
        ]
        .join("\n");

        let parsed = parse_bebou_config(&src, DiagramSyntax::D2);
        assert_eq!(parsed.theme, Some(ThemeId::Blueprint));
        assert_eq!(parsed.routing, Some(1));
        assert_eq!(parsed.card, Some(1));
        assert_eq!(parsed.sketch, Some(false));
        assert_eq!(parsed.grid, Some(false));
        assert_eq!(parsed.labels, Some(false));
        assert_eq!(parsed.legend, Some(false));
        assert_eq!(parsed.animate, Some(false));
        assert_eq!(parsed.preset, Some(3));
        assert_eq!(parsed.flow, Some(1));
        assert_eq!(parsed.repulsion, Some(12000.0));
        assert_eq!(parsed.spring_len, Some(230.0));
        assert_eq!(parsed.group_cohesion, Some(0.42));
        assert_eq!(parsed.zone_gap, Some(90.0));
        assert_eq!(parsed.flow_bias, Some(0.72));
        assert_eq!(parsed.edge_repulsion, Some(1.4));
        assert_eq!(parsed.colors.get("network").map(String::as_str), Some("palette:11"));
        assert_eq!(parsed.colors.get("auth").map(String::as_str), Some("#7C3AED"));
        assert_eq!(parsed.colors.len(), 2);
    }

    #[test]
    fn emits_only_non_default_config_tags_and_round_trips() {
        let base = "api: API\ndb: DB { shape: cylinder }\napi -> db: SQL { class: data }";
        assert_eq!(
            sync_bebou_config_tags(base, &make_default_config(), DiagramSyntax::D2),
            base
        );

        let stack = make_preset_config(3);
        let with_stack = sync_bebou_config_tags(base, &stack, DiagramSyntax::D2);
        assert_eq!(with_stack, format!("{base}\n\n# @bebou preset: stack"));

        let mut custom = stack.clone();
        custom.theme = ThemeId::Darkops;
        custom.routing = 1;
        custom.card = 2;
        custom.sketch = true;
        custom.grid = false;
        custom.forces.repulsion = 6400.0;
        custom.forces.edge_repulsion = 1.5;
        custom.class_overrides.insert("data".into(), "palette:6".into());
        custom.class_overrides.insert("auth".into(), "#E11D48".into());

        let with_custom = sync_bebou_config_tags(&with_stack, &custom, DiagramSyntax::D2);
        assert_eq!(
            with_custom,
            [
                base,
                "",
                "# @bebou preset: stack",
                "# @bebou theme: darkops",
                "# @bebou routing: curved",
                "# @bebou card: icon",
                "# @bebou sketch: on",
                "# @bebou grid: off",
                "# @bebou repulsion: 6400",
                "# @bebou edge-clearance: 1.5",
                "# @bebou color auth: #E11D48",
                "# @bebou color data: palette:6",
            ]
            .join("\n")
        );

        let reparsed = parse_bebou_config(&with_custom, DiagramSyntax::D2);
        let restored = resolve_config_from_tags(
            &make_default_config(),
            &empty_parsed_bebou_config(),
            &reparsed,
        );
        assert_eq!(restored.config, custom);
        assert!(restored.reseed_recommended);

        assert_eq!(
            sync_bebou_config_tags(&with_custom, &make_default_config(), DiagramSyntax::D2),
            base
        );
    }

    #[test]
    fn keeps_config_pos_and_unknown_tags_independent() {
        let base = "cdn: CDN\nalb: ALB\ncdn -> alb";
        let with_unknown = format!("{base}\n\n# @bebou author: pierre");

        let s1 = sync_bebou_pos_tags(
            &with_unknown,
            &[PinnedNodePosition { id: "cdn".into(), x: -200.0, y: 50.0 }],
            DiagramSyntax::D2,
        );
        assert_eq!(s1, format!("{base}\n\n# @bebou author: pierre\n# @bebou pos cdn: -200,50"));

        let mut cfg = make_default_config();
        cfg.theme = ThemeId::Blueprint;
        cfg.sketch = true;
        cfg.class_overrides.insert("net".into(), "palette:3".into());
        let s2 = sync_bebou_config_tags(&s1, &cfg, DiagramSyntax::D2);
        assert_eq!(
            s2,
            [
                base,
                "",
                "# @bebou author: pierre",
                "# @bebou theme: blueprint",
                "# @bebou sketch: on",
                "# @bebou color net: palette:3",
                "# @bebou pos cdn: -200,50",
            ]
            .join("\n")
        );

        let s3 = strip_bebou_pos_tags(&s2, DiagramSyntax::D2);
        assert_eq!(
            s3,
            [
                base,
                "",
                "# @bebou author: pierre",
                "# @bebou theme: blueprint",
                "# @bebou sketch: on",
                "# @bebou color net: palette:3",
            ]
            .join("\n")
        );
        assert_eq!(
            sync_bebou_config_tags(&s3, &make_default_config(), DiagramSyntax::D2),
            with_unknown
        );
    }

    #[test]
    fn resolves_live_tag_edits_and_deletions() {
        let security = make_preset_config(2);
        let r0 = resolve_config_from_tags(
            &security,
            &empty_parsed_bebou_config(),
            &empty_parsed_bebou_config(),
        );
        assert_eq!(r0.config.preset, 2);
        assert!(!r0.layout_changed);

        let tagged = parse_bebou_config(
            "# @bebou theme: paper\n# @bebou color auth: palette:12\na -> b",
            DiagramSyntax::D2,
        );
        let r1 = resolve_config_from_tags(&security, &empty_parsed_bebou_config(), &tagged);
        assert_eq!(r1.config.theme, ThemeId::Paper);
        assert_eq!(r1.config.preset, 2);
        assert_eq!(r1.config.class_overrides.get("auth").map(String::as_str), Some("palette:12"));

        let only_color = parse_bebou_config("# @bebou color auth: palette:12\na -> b", DiagramSyntax::D2);
        let r2 = resolve_config_from_tags(&r1.config, &tagged, &only_color);
        assert_eq!(r2.config.theme, ThemeId::Swiss);
        assert_eq!(r2.config.class_overrides.get("auth").map(String::as_str), Some("palette:12"));
        assert_eq!(r2.config.preset, 2);

        let organic = make_preset_config(0);
        let flow_tags = parse_bebou_config("# @bebou flow: lr\na -> b", DiagramSyntax::D2);
        let r3 = resolve_config_from_tags(&organic, &empty_parsed_bebou_config(), &flow_tags);
        assert_eq!(r3.config.forces.flow_axis, 1);
        assert_eq!(r3.config.forces.flow_bias, 0.36);
        assert!(r3.reseed_recommended);

        let r4 = resolve_config_from_tags(&r3.config, &flow_tags, &empty_parsed_bebou_config());
        assert_eq!(r4.config.forces.flow_axis, 0);
        assert_eq!(r4.config.forces.flow_bias, 0.0);
    }

    #[test]
    fn handles_colons_in_class_names_and_mermaid_round_trip() {
        let base = r#"a -> b { class: "svc:v2" }"#;
        let mut c1 = make_default_config();
        c1.class_overrides.insert("svc:v2".into(), "palette:11".into());
        c1.class_overrides.insert("tier:1:prod".into(), "#E11D48".into());
        let s1 = sync_bebou_config_tags(base, &c1, DiagramSyntax::D2);
        assert_eq!(
            s1,
            [base, "", "# @bebou color svc:v2: palette:11", "# @bebou color tier:1:prod: #E11D48"]
                .join("\n")
        );
        let p = parse_bebou_config(&s1, DiagramSyntax::D2);
        assert_eq!(p.colors.get("svc:v2").map(String::as_str), Some("palette:11"));
        assert_eq!(p.colors.get("tier:1:prod").map(String::as_str), Some("#E11D48"));

        let mut c2 = make_default_config();
        c2.theme = ThemeId::Blueprint;
        c2.class_overrides.insert("svc:v2".into(), "palette:4".into());
        c2.class_overrides.insert("tier:1:prod".into(), "#0F766E".into());
        let s2 = sync_bebou_config_tags(&s1, &c2, DiagramSyntax::D2);
        assert_eq!(
            s2,
            [
                base,
                "",
                "# @bebou color svc:v2: palette:4",
                "# @bebou color tier:1:prod: #0F766E",
                "# @bebou theme: blueprint",
            ]
            .join("\n")
        );
        assert_eq!(
            sync_bebou_config_tags(&s2, &make_default_config(), DiagramSyntax::D2),
            base
        );

        let mmd = "flowchart LR\n  api[API] --> db[(Postgres)]";
        let mut mcfg = make_preset_config(0);
        mcfg.theme = ThemeId::Paper;
        mcfg.routing = 1;
        mcfg.forces.repulsion = 6800.0;
        mcfg.class_overrides.insert("data".into(), "#0F766E".into());
        let with_cfg = sync_bebou_config_tags(mmd, &mcfg, DiagramSyntax::Mermaid);
        let with_pos = sync_bebou_pos_tags(
            &with_cfg,
            &[PinnedNodePosition { id: "api".into(), x: -120.0, y: 40.0 }],
            DiagramSyntax::Mermaid,
        );
        assert_eq!(
            with_pos,
            [
                mmd,
                "",
                "%% @bebou theme: paper",
                "%% @bebou routing: curved",
                "%% @bebou preset: organic",
                "%% @bebou repulsion: 6800",
                "%% @bebou color data: #0F766E",
                "%% @bebou pos api: -120,40",
            ]
            .join("\n")
        );
        assert_eq!(
            parse_bebou_config(&with_pos, detect_diagram_syntax(&with_pos)),
            parsed_config_from_live(&mcfg)
        );
        assert_eq!(strip_bebou_pos_tags(&with_pos, DiagramSyntax::Mermaid), with_cfg);
        assert_eq!(
            sync_bebou_config_tags(&with_cfg, &make_default_config(), DiagramSyntax::Mermaid),
            mmd
        );
    }

    #[test]
    fn stale_pos_detect_rebind_remove_and_live_sync() {
        let k8s = [
            "api: API Service",
            "redis_cache: Redis Cache",
            "db: Postgres",
            "api -> redis_cache: TCP",
            "api -> db: SQL",
            "",
            "# @bebou theme: swiss",
            "# @bebou pos api: -180,40",
            "# @bebou pos redis: 240,-120",
            "# @bebou pos legacy_worker: 310,95",
        ]
        .join("\n");

        assert_eq!(
            find_stale_bebou_pos_tags(&k8s, ["api", "redis_cache", "db"], DiagramSyntax::D2),
            vec![
                PinnedNodePosition { id: "redis".into(), x: 240.0, y: -120.0 },
                PinnedNodePosition { id: "legacy_worker".into(), x: 310.0, y: 95.0 },
            ]
        );
        assert!(find_stale_bebou_pos_tags(&k8s, ["api", "redis", "legacy_worker"], DiagramSyntax::D2).is_empty());

        let mmd = [
            "flowchart LR",
            "  api[\"API",
            "%% @bebou pos ghost: 1,2",
            "Service\"] --> cache_v2[(Redis)]",
            "",
            "%% @bebou pos api: -100,20",
            "%% @bebou pos cache_v1: 10,20",
            "%% @bebou pos cache_v1: 185,-64",
        ]
        .join("\n");
        assert_eq!(
            parse_bebou_pos_tags(&mmd, DiagramSyntax::Mermaid),
            vec![
                PinnedNodePosition { id: "api".into(), x: -100.0, y: 20.0 },
                PinnedNodePosition { id: "cache_v1".into(), x: 185.0, y: -64.0 },
            ]
        );
        assert_eq!(
            find_stale_bebou_pos_tags(&mmd, ["api", "cache_v2"], DiagramSyntax::Mermaid),
            vec![PinnedNodePosition { id: "cache_v1".into(), x: 185.0, y: -64.0 }]
        );

        let rebound = rebind_bebou_pos_tag(&k8s, "redis", "redis_cache", DiagramSyntax::D2);
        assert_eq!(
            rebound,
            [
                "api: API Service",
                "redis_cache: Redis Cache",
                "db: Postgres",
                "api -> redis_cache: TCP",
                "api -> db: SQL",
                "",
                "# @bebou theme: swiss",
                "# @bebou pos api: -180,40",
                "# @bebou pos legacy_worker: 310,95",
                "# @bebou pos redis_cache: 240,-120",
            ]
            .join("\n")
        );

        let rebound_over = rebind_bebou_pos_tag(&k8s, "redis", "api", DiagramSyntax::D2);
        assert_eq!(
            rebound_over,
            [
                "api: API Service",
                "redis_cache: Redis Cache",
                "db: Postgres",
                "api -> redis_cache: TCP",
                "api -> db: SQL",
                "",
                "# @bebou theme: swiss",
                "# @bebou pos api: 240,-120",
                "# @bebou pos legacy_worker: 310,95",
            ]
            .join("\n")
        );

        assert_eq!(rebind_bebou_pos_tag(&k8s, "missing", "redis_cache", DiagramSyntax::D2), k8s);
        assert_eq!(rebind_bebou_pos_tag(&k8s, "redis", "   ", DiagramSyntax::D2), k8s);
        assert_eq!(rebind_bebou_pos_tag(&k8s, "redis", "bad\nid", DiagramSyntax::D2), k8s);

        let drop_one = remove_bebou_pos_tags(&k8s, ["redis"], DiagramSyntax::D2);
        assert!(!drop_one.contains("redis:"));
        assert!(drop_one.contains("legacy_worker:"));

        let drop_all = remove_bebou_pos_tags(&k8s, ["redis", "legacy_worker"], DiagramSyntax::D2);
        assert_eq!(
            drop_all,
            [
                "api: API Service",
                "redis_cache: Redis Cache",
                "db: Postgres",
                "api -> redis_cache: TCP",
                "api -> db: SQL",
                "",
                "# @bebou theme: swiss",
                "# @bebou pos api: -180,40",
            ]
            .join("\n")
        );
        assert_eq!(remove_bebou_pos_tags(&k8s, ["nope"], DiagramSyntax::D2), k8s);

        let quoted = [
            "aws: AWS {",
            "  \"API Gateway\": {",
            "    cache_v2: Cache",
            "  }",
            "}",
            "",
            "# @bebou pos \"aws\".\"eks.redis\": 140,-80",
            "# @bebou pos \"API Gateway\".old_node: 20,30",
        ]
        .join("\n");
        assert_eq!(
            find_stale_bebou_pos_tags(&quoted, ["aws.API Gateway.cache_v2"], DiagramSyntax::D2),
            vec![
                PinnedNodePosition { id: "aws.eks.redis".into(), x: 140.0, y: -80.0 },
                PinnedNodePosition { id: "API Gateway.old_node".into(), x: 20.0, y: 30.0 },
            ]
        );
        let rq = rebind_bebou_pos_tag(
            &quoted,
            "\"aws\".\"eks.redis\"",
            "aws.API Gateway.cache_v2",
            DiagramSyntax::D2,
        );
        assert!(rq.contains("# @bebou pos aws.API Gateway.cache_v2: 140,-80"));
        assert!(!rq.contains("eks.redis"));
        assert!(rq.contains("# @bebou pos API Gateway.old_node: 20,30"));

        let inline_d2 = [
            "a: Alpha # @bebou pos old_a: 10,20",
            "b: Beta # regular inline comment",
            "a -> b",
        ]
        .join("\n");
        assert_eq!(
            remove_bebou_pos_tags(&inline_d2, ["old_a"], DiagramSyntax::D2),
            ["a: Alpha", "b: Beta # regular inline comment", "a -> b"].join("\n")
        );
        assert_eq!(
            rebind_bebou_pos_tag(&inline_d2, "old_a", "a", DiagramSyntax::D2),
            ["a: Alpha", "b: Beta # regular inline comment", "a -> b", "", "# @bebou pos a: 10,20"]
                .join("\n")
        );

        let crlf_d2 = [
            "api: API",
            "redis_cache: Redis",
            "api -> redis_cache",
            "",
            "# @bebou pos redis: 210,-95",
            "",
        ]
        .join("\r\n");
        assert_eq!(
            rebind_bebou_pos_tag(&crlf_d2, "redis", "redis_cache", DiagramSyntax::D2),
            [
                "api: API",
                "redis_cache: Redis",
                "api -> redis_cache",
                "",
                "# @bebou pos redis_cache: 210,-95",
                "",
            ]
            .join("\r\n")
        );
        assert_eq!(
            remove_bebou_pos_tags(&crlf_d2, ["redis"], DiagramSyntax::D2),
            ["api: API", "redis_cache: Redis", "api -> redis_cache", ""].join("\r\n")
        );

        let with_live_and_stale = [
            "api: API",
            "redis_cache: Redis",
            "db: Postgres",
            "api -> redis_cache",
            "api -> db",
            "",
            "# @bebou pos api: -180,40",
            "# @bebou pos redis: 240,-120",
        ]
        .join("\n");
        let after_drag = sync_live_bebou_pos_tags(
            &with_live_and_stale,
            &[
                PinnedNodePosition { id: "api".into(), x: -120.0, y: 55.0 },
                PinnedNodePosition { id: "db".into(), x: 300.0, y: 80.0 },
            ],
            ["api", "redis_cache", "db"],
            DiagramSyntax::D2,
        );
        assert_eq!(
            after_drag,
            [
                "api: API",
                "redis_cache: Redis",
                "db: Postgres",
                "api -> redis_cache",
                "api -> db",
                "",
                "# @bebou pos api: -120,55",
                "# @bebou pos redis: 240,-120",
                "# @bebou pos db: 300,80",
            ]
            .join("\n")
        );
    }
}
