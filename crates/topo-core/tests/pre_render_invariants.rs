//! Comprehensive pre-render invariant test suite over all 18 fixtures in `tests/fixtures/`.
//!
//! Strictly validates structural, geometric, crossing, port/marker, flow/compactness,
//! `Scene` business rules, `@bebou` tag propagation, sketch determinism, UML rules,
//! and interactive mutation invariants BEFORE touching raster pixels or SVG strings.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use topo_core::bebou_tags::DiagramSyntax;
use topo_core::engine::{DiagramEngine, ExportSceneOptions, LoadOptions};
use topo_core::fonts::FontRegistry;
use topo_core::ir::{EdgeMarker, NodeCardStyle, Rect, RoutingMode};
use topo_core::router::segment_intersects_rect;
use topo_core::scene::{Scene, SceneLegendGlyph, TextRun};
use topo_core::semantics::{
    ClassEntryKind, contrast_ratio, perceptual_color_distance,
};
use topo_core::themes::{ThemeId, get_theme};

// ---------------------------------------------------------------------------
// Minimal zero-dependency JSON parser for `tests/fixtures/manifest.json`
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
enum JsonVal {
    Null,
    #[allow(dead_code)]
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<JsonVal>),
    Obj(HashMap<String, JsonVal>),
}

struct JsonParser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> JsonParser<'a> {
    fn new(src: &'a str) -> Self {
        Self {
            bytes: src.as_bytes(),
            pos: 0,
        }
    }

    fn skip_ws(&mut self) {
        while self.pos < self.bytes.len() {
            match self.bytes[self.pos] {
                b' ' | b'\t' | b'\r' | b'\n' => self.pos += 1,
                _ => break,
            }
        }
    }

    fn peek(&mut self) -> Option<u8> {
        self.skip_ws();
        self.bytes.get(self.pos).copied()
    }

    fn expect(&mut self, ch: u8) -> Result<(), String> {
        self.skip_ws();
        match self.bytes.get(self.pos) {
            Some(&b) if b == ch => {
                self.pos += 1;
                Ok(())
            }
            other => Err(format!(
                "expected '{}' at byte {}, got {:?}",
                ch as char, self.pos, other
            )),
        }
    }

    fn parse_val(&mut self) -> Result<JsonVal, String> {
        match self.peek() {
            Some(b'{') => self.parse_obj(),
            Some(b'[') => self.parse_arr(),
            Some(b'"') => self.parse_str().map(JsonVal::Str),
            Some(b't') => {
                if self.bytes[self.pos..].starts_with(b"true") {
                    self.pos += 4;
                    Ok(JsonVal::Bool(true))
                } else {
                    Err(format!("invalid literal at byte {}", self.pos))
                }
            }
            Some(b'f') => {
                if self.bytes[self.pos..].starts_with(b"false") {
                    self.pos += 5;
                    Ok(JsonVal::Bool(false))
                } else {
                    Err(format!("invalid literal at byte {}", self.pos))
                }
            }
            Some(b'n') => {
                if self.bytes[self.pos..].starts_with(b"null") {
                    self.pos += 4;
                    Ok(JsonVal::Null)
                } else {
                    Err(format!("invalid literal at byte {}", self.pos))
                }
            }
            Some(b) if b == b'-' || b.is_ascii_digit() => self.parse_num(),
            other => Err(format!("unexpected byte {:?} at {}", other, self.pos)),
        }
    }

    fn parse_obj(&mut self) -> Result<JsonVal, String> {
        self.expect(b'{')?;
        let mut map = HashMap::new();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(JsonVal::Obj(map));
        }
        loop {
            let key = self.parse_str()?;
            self.expect(b':')?;
            let val = self.parse_val()?;
            map.insert(key, val);
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b'}') => {
                    self.pos += 1;
                    break;
                }
                other => {
                    return Err(format!(
                        "expected ',' or '}}' in object at {}, got {:?}",
                        self.pos, other
                    ));
                }
            }
        }
        Ok(JsonVal::Obj(map))
    }

    fn parse_arr(&mut self) -> Result<JsonVal, String> {
        self.expect(b'[')?;
        let mut arr = Vec::new();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Ok(JsonVal::Arr(arr));
        }
        loop {
            arr.push(self.parse_val()?);
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b']') => {
                    self.pos += 1;
                    break;
                }
                other => {
                    return Err(format!(
                        "expected ',' or ']' in array at {}, got {:?}",
                        self.pos, other
                    ));
                }
            }
        }
        Ok(JsonVal::Arr(arr))
    }

    fn parse_str(&mut self) -> Result<String, String> {
        self.expect(b'"')?;
        let mut out = String::new();
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            self.pos += 1;
            if b == b'"' {
                return Ok(out);
            }
            if b == b'\\' {
                let esc = *self
                    .bytes
                    .get(self.pos)
                    .ok_or_else(|| "unterminated escape".to_string())?;
                self.pos += 1;
                match esc {
                    b'"' => out.push('"'),
                    b'\\' => out.push('\\'),
                    b'/' => out.push('/'),
                    b'b' => out.push('\x08'),
                    b'f' => out.push('\x0c'),
                    b'n' => out.push('\n'),
                    b'r' => out.push('\r'),
                    b't' => out.push('\t'),
                    b'u' => {
                        if self.pos + 4 > self.bytes.len() {
                            return Err("short unicode escape".to_string());
                        }
                        let hex = std::str::from_utf8(&self.bytes[self.pos..self.pos + 4])
                            .map_err(|e| e.to_string())?;
                        let code = u32::from_str_radix(hex, 16).map_err(|e| e.to_string())?;
                        self.pos += 4;
                        let ch = char::from_u32(code).unwrap_or('\u{FFFD}');
                        out.push(ch);
                    }
                    other => return Err(format!("unknown escape \\{}", other as char)),
                }
            } else {
                // Handle UTF-8 multi-byte sequence cleanly
                self.pos -= 1;
                let rest = std::str::from_utf8(&self.bytes[self.pos..]).map_err(|e| e.to_string())?;
                let ch = rest.chars().next().ok_or_else(|| "eof in string".to_string())?;
                out.push(ch);
                self.pos += ch.len_utf8();
            }
        }
        Err("unterminated string".to_string())
    }

    fn parse_num(&mut self) -> Result<JsonVal, String> {
        let start = self.pos;
        if self.bytes.get(self.pos) == Some(&b'-') {
            self.pos += 1;
        }
        while let Some(&b) = self.bytes.get(self.pos) {
            if b.is_ascii_digit() || matches!(b, b'.' | b'e' | b'E' | b'+' | b'-') {
                self.pos += 1;
            } else {
                break;
            }
        }
        let s = std::str::from_utf8(&self.bytes[start..self.pos]).map_err(|e| e.to_string())?;
        let n: f64 = s.parse().map_err(|e| format!("bad number {s:?}: {e}"))?;
        Ok(JsonVal::Num(n))
    }
}

#[derive(Debug, Clone)]
struct ManifestEntry {
    file: String,
    syntax: String,
    preset: u8,
    routing: u8,
    expected_min_nodes: usize,
    expected_min_edges: usize,
    expected_min_groups: usize,
    expected_classes: Vec<String>,
}

fn load_manifest() -> Vec<ManifestEntry> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/manifest.json");
    let raw = std::fs::read_to_string(&path).expect("read manifest.json");
    let val = JsonParser::new(&raw).parse_val().expect("parse manifest.json");
    let JsonVal::Arr(items) = val else {
        panic!("manifest.json root must be an array");
    };
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let JsonVal::Obj(m) = item else {
            panic!("manifest item must be object");
        };
        let get_str = |k: &str| match m.get(k) {
            Some(JsonVal::Str(s)) => s.clone(),
            _ => panic!("missing string field {k}"),
        };
        let get_num = |k: &str| match m.get(k) {
            Some(JsonVal::Num(n)) => *n,
            _ => panic!("missing num field {k}"),
        };
        let get_str_arr = |k: &str| match m.get(k) {
            Some(JsonVal::Arr(vs)) => vs
                .iter()
                .map(|v| match v {
                    JsonVal::Str(s) => s.clone(),
                    _ => panic!("expected string in {k}"),
                })
                .collect::<Vec<_>>(),
            _ => panic!("missing array field {k}"),
        };
        out.push(ManifestEntry {
            file: get_str("file"),
            syntax: get_str("syntax"),
            preset: get_num("preset") as u8,
            routing: get_num("routing") as u8,
            expected_min_nodes: get_num("expected_min_nodes") as usize,
            expected_min_edges: get_num("expected_min_edges") as usize,
            expected_min_groups: get_num("expected_min_groups") as usize,
            expected_classes: get_str_arr("expected_classes"),
        });
    }
    assert_eq!(out.len(), 19, "expected all 19 fixtures in manifest.json");
    out
}

fn read_fixture(file: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(file);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read fixture {file}: {e}"))
}

fn make_engine() -> DiagramEngine {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/fonts");
    let fonts = FontRegistry::from_font_dir(dir).expect("load fonts from assets/fonts");
    DiagramEngine::with_fonts(fonts)
}

fn settle_engine(eng: &mut DiagramEngine) {
    for _ in 0..240 {
        if !eng.tick(4) {
            break;
        }
        let (_, layout, _, _) = eng.inspect();
        if layout.alpha < 0.002 && layout.last_rms < 0.04 {
            break;
        }
    }
}

fn load_fixture_engine(entry: &ManifestEntry) -> (DiagramEngine, String) {
    let src = read_fixture(&entry.file);
    let mut eng = make_engine();
    eng.load_source(&src, LoadOptions::default());
    eng.set_preset(entry.preset);
    eng.set_routing_mode(RoutingMode::from_u8(entry.routing));
    settle_engine(&mut eng);
    (eng, src)
}

// ---------------------------------------------------------------------------
// Exact segment-segment intersection & crossing / collinear analysis
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SegHit {
    None,
    Proper,
    CollinearOverlap,
}

#[inline]
fn cross2(ax: f64, ay: f64, bx: f64, by: f64) -> f64 {
    ax * by - ay * bx
}

#[inline]
fn pts_close(a: (f32, f32), b: (f32, f32), eps: f64) -> bool {
    let dx = a.0 as f64 - b.0 as f64;
    let dy = a.1 as f64 - b.1 as f64;
    dx * dx + dy * dy <= eps * eps
}

fn classify_segment_intersection(
    a1: (f32, f32),
    a2: (f32, f32),
    b1: (f32, f32),
    b2: (f32, f32),
) -> SegHit {
    let ax = a2.0 as f64 - a1.0 as f64;
    let ay = a2.1 as f64 - a1.1 as f64;
    let bx = b2.0 as f64 - b1.0 as f64;
    let by = b2.1 as f64 - b1.1 as f64;
    let alen = ax.hypot(ay);
    let blen = bx.hypot(by);
    if alen < 1e-4 || blen < 1e-4 {
        return SegHit::None;
    }

    // Fast AABB reject with small tolerance
    let eps_box = 0.5;
    if a1.0.max(a2.0) as f64 + eps_box < b1.0.min(b2.0) as f64
        || b1.0.max(b2.0) as f64 + eps_box < a1.0.min(a2.0) as f64
        || a1.1.max(a2.1) as f64 + eps_box < b1.1.min(b2.1) as f64
        || b1.1.max(b2.1) as f64 + eps_box < a1.1.min(a2.1) as f64
    {
        return SegHit::None;
    }

    let rxs = cross2(ax, ay, bx, by);
    let qpx = b1.0 as f64 - a1.0 as f64;
    let qpy = b1.1 as f64 - a1.1 as f64;
    let qpxr = cross2(qpx, qpy, ax, ay);

    let par_tol = 1e-4 * alen * blen;
    let col_tol = 0.5 * alen; // within 0.5px perpendicular distance => collinear

    if rxs.abs() <= par_tol {
        if qpxr.abs() <= col_tol {
            // Project onto dominant axis of segment A
            let (s1, s2, t1, t2) = if ax.abs() >= ay.abs() {
                (
                    (a1.0 as f64).min(a2.0 as f64),
                    (a1.0 as f64).max(a2.0 as f64),
                    (b1.0 as f64).min(b2.0 as f64),
                    (b1.0 as f64).max(b2.0 as f64),
                )
            } else {
                (
                    (a1.1 as f64).min(a2.1 as f64),
                    (a1.1 as f64).max(a2.1 as f64),
                    (b1.1 as f64).min(b2.1 as f64),
                    (b1.1 as f64).max(b2.1 as f64),
                )
            };
            let overlap = s2.min(t2) - s1.max(t1);
            if overlap > 2.0 {
                return SegHit::CollinearOverlap;
            }
        }
        return SegHit::None;
    }

    let t = cross2(qpx, qpy, bx, by) / rxs;
    let u = qpxr / rxs;
    let interior_eps_t = (1.5 / alen).min(0.08);
    let interior_eps_u = (1.5 / blen).min(0.08);

    if t > interior_eps_t
        && t < 1.0 - interior_eps_t
        && u > interior_eps_u
        && u < 1.0 - interior_eps_u
    {
        // Ignore touching at shared endpoint within 2px
        if pts_close(a1, b1, 2.0)
            || pts_close(a1, b2, 2.0)
            || pts_close(a2, b1, 2.0)
            || pts_close(a2, b2, 2.0)
        {
            return SegHit::None;
        }
        return SegHit::Proper;
    }
    SegHit::None
}

#[derive(Debug, Default)]
struct FixtureMetrics {
    file: String,
    preset: u8,
    routing: u8,
    nodes: usize,
    edges: usize,
    #[allow(dead_code)]
    groups: usize,
    crossings: usize,
    collinear_overlaps: usize,
    total_bends: usize,
    span_w: f32,
    span_h: f32,
    frame_rms: f32,
}

fn count_edge_bends(is_ortho: bool, pts: &[(f32, f32)]) -> usize {
    if !is_ortho {
        return 0;
    }
    pts.len().saturating_sub(2)
}

fn compute_crossing_stats(eng: &DiagramEngine) -> (usize, usize, usize) {
    let (graph, _, routed, _) = eng.inspect();
    let mut proper_crossings = 0usize;
    let mut collinear_overlaps = 0usize;
    let mut total_bends = 0usize;

    for r in routed {
        total_bends += count_edge_bends(r.is_ortho, &r.control_pts);
    }

    for i in 0..routed.len() {
        let ra = &routed[i];
        let ea = &graph.edges[ra.edge_idx];
        let segs_a: &[(f32, f32)] = if ra.is_ortho {
            &ra.control_pts
        } else {
            &ra.samples
        };
        for j in (i + 1)..routed.len() {
            let rb = &routed[j];
            let eb = &graph.edges[rb.edge_idx];
            let segs_b: &[(f32, f32)] = if rb.is_ortho {
                &rb.control_pts
            } else {
                &rb.samples
            };
            let share_endpoint = ea.from == eb.from
                || ea.from == eb.to
                || ea.to == eb.from
                || ea.to == eb.to;

            let mut pair_crossed = false;
            let mut pair_collinear = false;

            for (sa_idx, wa) in segs_a.windows(2).enumerate() {
                for (sb_idx, wb) in segs_b.windows(2).enumerate() {
                    // Ignore touching stubs right at a shared endpoint
                    if share_endpoint {
                        let a_start = sa_idx == 0;
                        let a_end = sa_idx + 2 == segs_a.len();
                        let b_start = sb_idx == 0;
                        let b_end = sb_idx + 2 == segs_b.len();
                        if (a_start && b_start && pts_close(wa[0], wb[0], 3.0))
                            || (a_start && b_end && pts_close(wa[0], wb[1], 3.0))
                            || (a_end && b_start && pts_close(wa[1], wb[0], 3.0))
                            || (a_end && b_end && pts_close(wa[1], wb[1], 3.0))
                        {
                            continue;
                        }
                    }
                    match classify_segment_intersection(wa[0], wa[1], wb[0], wb[1]) {
                        SegHit::Proper => {
                            pair_crossed = true;
                        }
                        SegHit::CollinearOverlap => {
                            pair_collinear = true;
                        }
                        SegHit::None => {}
                    }
                }
            }
            if pair_crossed {
                proper_crossings += 1;
            }
            if pair_collinear {
                collinear_overlaps += 1;
            }
        }
    }

    (proper_crossings, collinear_overlaps, total_bends)
}

fn dist_to_rect_border(px: f32, py: f32, r: Rect) -> f32 {
    let dx = if px < r.min_x {
        r.min_x - px
    } else if px > r.max_x {
        px - r.max_x
    } else {
        0.0
    };
    let dy = if py < r.min_y {
        r.min_y - py
    } else if py > r.max_y {
        py - r.max_y
    } else {
        0.0
    };
    if dx > 0.0 || dy > 0.0 {
        return dx.hypot(dy);
    }
    // Inside rect: distance to closest border
    (px - r.min_x)
        .min(r.max_x - px)
        .min(py - r.min_y)
        .min(r.max_y - py)
}

fn angle_diff(a: f32, b: f32) -> f32 {
    let mut d = (a - b) % std::f32::consts::TAU;
    if d > std::f32::consts::PI {
        d -= std::f32::consts::TAU;
    } else if d < -std::f32::consts::PI {
        d += std::f32::consts::TAU;
    }
    d.abs()
}

fn collect_all_text_runs(scene: &Scene) -> Vec<(&'static str, &TextRun)> {
    let mut runs = Vec::new();
    for g in &scene.groups {
        runs.push(("group", &g.title_run));
    }
    for n in &scene.nodes {
        for tr in &n.text_runs {
            runs.push(("node", tr));
        }
    }
    for l in &scene.labels {
        for tr in &l.text_runs {
            runs.push(("label", tr));
        }
    }
    if let Some(leg) = &scene.legend {
        for item in &leg.items {
            runs.push(("legend", &item.text_run));
        }
    }
    runs
}

fn check_geometry_invariants(
    tag: &str,
    eng: &DiagramEngine,
    is_large: bool,
    preset: u8,
) -> (FixtureMetrics, Vec<String>) {
    let (graph, layout, routed, labels) = eng.inspect();
    let n = graph.leaves.len();
    let mut issues = Vec::new();

    // Span / compactness
    let mut min_x = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for i in 0..n {
        let r = layout.node_rect(i);
        min_x = min_x.min(r.min_x);
        max_x = max_x.max(r.max_x);
        min_y = min_y.min(r.min_y);
        max_y = max_y.max(r.max_y);
    }
    let span_w = if n > 0 { max_x - min_x } else { 0.0 };
    let span_h = if n > 0 { max_y - min_y } else { 0.0 };

    if !is_large && (span_w >= 2400.0 || span_h >= 1800.0) {
        issues.push(format!("compactness exceeded: span={span_w:.0}x{span_h:.0}"));
    }
    if is_large && (span_w >= 5500.0 || span_h >= 4500.0) {
        issues.push(format!("large graph span exploded: {span_w:.0}x{span_h:.0}"));
    }
    if layout.last_rms >= 0.08 {
        issues.push(format!("not settled: frame_rms={:.4} >= 0.08", layout.last_rms));
    }

    // Node-node overlaps
    for i in 0..n {
        let ri = layout.node_rect(i);
        for j in (i + 1)..n {
            let rj = layout.node_rect(j);
            if ri.intersects(&rj) {
                issues.push(format!(
                    "node overlap: {} vs {} (area={:.1})",
                    graph.leaves[i].id,
                    graph.leaves[j].id,
                    ri.overlap_area(&rj)
                ));
            }
        }
    }

    // Root-group overlaps & root-group-vs-root-leaf overlaps
    for (ai, &ga) in graph.root_groups.iter().enumerate() {
        for &gb in &graph.root_groups[(ai + 1)..] {
            if layout.group_boxes[ga].intersects(&layout.group_boxes[gb]) {
                issues.push(format!(
                    "root group overlap: {} vs {} (area={:.1})",
                    graph.groups[ga].id,
                    graph.groups[gb].id,
                    layout.group_boxes[ga].overlap_area(&layout.group_boxes[gb])
                ));
            }
        }
        for &rl in &graph.root_leaves {
            if layout.group_boxes[ga].intersects(&layout.node_rect(rl)) {
                issues.push(format!(
                    "root group {} overlaps root leaf {}",
                    graph.groups[ga].id, graph.leaves[rl].id
                ));
            }
        }
    }

    // Nested sibling-group vs leaf and nested sibling-group vs sibling-group overlaps
    for grp in &graph.groups {
        for (ai, &ga) in grp.child_groups.iter().enumerate() {
            for &gb in &grp.child_groups[(ai + 1)..] {
                if layout.group_boxes[ga].intersects(&layout.group_boxes[gb]) {
                    issues.push(format!(
                        "nested sibling group overlap: {} vs {} (area={:.1})",
                        graph.groups[ga].id,
                        graph.groups[gb].id,
                        layout.group_boxes[ga].overlap_area(&layout.group_boxes[gb])
                    ));
                }
            }
            for &cl in &grp.child_leaves {
                if layout.group_boxes[ga].intersects(&layout.node_rect(cl)) {
                    issues.push(format!(
                        "nested group {} overlaps sibling leaf {}",
                        graph.groups[ga].id, graph.leaves[cl].id
                    ));
                }
            }
        }
    }

    // Edge-through-node, foldback, port-border, and group-header invariants
    let mut header_hits = Vec::new();
    for re in routed {
        let e = &graph.edges[re.edge_idx];
        let u_rect = layout.node_rect(e.from);
        let v_rect = layout.node_rect(e.to);
        let u_in = u_rect.expand(-4.0, -4.0);
        let v_in = v_rect.expand(-4.0, -4.0);

        if let (Some(&sp), Some(&tp)) = (re.samples.first(), re.samples.last()) {
            let sd = dist_to_rect_border(sp.0, sp.1, u_rect);
            let td = dist_to_rect_border(tp.0, tp.1, v_rect);
            if sd > 2.5 {
                issues.push(format!(
                    "edge {} ({}->{}) start port off border by {sd:.2}px",
                    re.edge_idx, graph.leaves[e.from].id, graph.leaves[e.to].id
                ));
            }
            if td > 2.5 {
                issues.push(format!(
                    "edge {} ({}->{}) end port off border by {td:.2}px",
                    re.edge_idx, graph.leaves[e.from].id, graph.leaves[e.to].id
                ));
            }
        }

        let seg_count = re.samples.len().saturating_sub(1);
        for (si, w) in re.samples.windows(2).enumerate() {
            if si > 0 && si + 1 < seg_count {
                if segment_intersects_rect(w[0].0, w[0].1, w[1].0, w[1].1, u_in) {
                    issues.push(format!(
                        "edge {} ({}->{}) folds back through source interior",
                        re.edge_idx, graph.leaves[e.from].id, graph.leaves[e.to].id
                    ));
                }
                if segment_intersects_rect(w[0].0, w[0].1, w[1].0, w[1].1, v_in) {
                    issues.push(format!(
                        "edge {} ({}->{}) folds back through target interior",
                        re.edge_idx, graph.leaves[e.from].id, graph.leaves[e.to].id
                    ));
                }
            }
            for k in 0..n {
                if k == e.from || k == e.to {
                    continue;
                }
                if segment_intersects_rect(w[0].0, w[0].1, w[1].0, w[1].1, layout.node_rect(k)) {
                    issues.push(format!(
                        "edge {} ({}->{}) cuts through node {}",
                        re.edge_idx,
                        graph.leaves[e.from].id,
                        graph.leaves[e.to].id,
                        graph.leaves[k].id
                    ));
                    break;
                }
            }
            for (gi, gh) in layout.group_headers.iter().enumerate() {
                if gh.width() > 0.0
                    && segment_intersects_rect(w[0].0, w[0].1, w[1].0, w[1].1, *gh)
                {
                    header_hits.push(format!(
                        "edge {} ({}->{}) cuts group header '{}'",
                        re.edge_idx,
                        graph.leaves[e.from].id,
                        graph.leaves[e.to].id,
                        graph.groups[gi].id
                    ));
                }
            }
        }
    }
    header_hits.sort();
    header_hits.dedup();
    issues.extend(header_hits);

    // Label overlaps
    for (i, lp) in labels.iter().enumerate() {
        let lr = lp.rect();
        for k in 0..n {
            if lr.intersects(&layout.node_rect(k)) {
                issues.push(format!(
                    "label '{}' overlaps node '{}'",
                    graph.edges[lp.edge_idx].label, graph.leaves[k].id
                ));
            }
        }
        for (gi, gh) in layout.group_headers.iter().enumerate() {
            if gh.width() > 0.0 && lr.intersects(gh) {
                issues.push(format!(
                    "label '{}' overlaps group header '{}'",
                    graph.edges[lp.edge_idx].label, graph.groups[gi].id
                ));
            }
        }
        for j in (i + 1)..labels.len() {
            if lr.intersects(&labels[j].rect()) {
                issues.push(format!(
                    "label '{}' overlaps label '{}'",
                    graph.edges[lp.edge_idx].label, graph.edges[labels[j].edge_idx].label
                ));
            }
        }
    }

    // Flow direction check (skip graphs with explicit pins that may override flow)
    let has_pins = graph.leaves.iter().any(|l| l.pinned_pos.is_some());
    if !has_pins && (preset == 2 || preset == 3) {
        let mut forward = 0usize;
        let mut backward = 0usize;
        let mut sum_delta = 0.0f32;
        for e in &graph.edges {
            if e.is_residual || e.is_back_edge || e.bidirectional || e.undirected {
                continue;
            }
            let delta = if preset == 2 {
                layout.x[e.to] - layout.x[e.from]
            } else {
                layout.y[e.to] - layout.y[e.from]
            };
            if delta > -10.0 {
                forward += 1;
            } else {
                backward += 1;
            }
            sum_delta += delta;
        }
        let total = forward + backward;
        // On a closed Eulerian cycle (e.g. 17_sketch_paper.d2), sum(delta) is algebraically 0.0
        // regardless of layout orientation; treat that as inverted only when forward <= backward.
        let inverted = sum_delta < -1e-2 || (sum_delta.abs() <= 1e-2 && forward <= backward);
        if total > 0 && inverted {
            issues.push(format!(
                "flow direction inverted for preset {preset}: forward={forward}, backward={backward}, sum_delta={sum_delta:.1}"
            ));
        }
    }

    let (crossings, collinear_overlaps, total_bends) = compute_crossing_stats(eng);
    let metrics = FixtureMetrics {
        file: tag.to_string(),
        preset,
        routing: if routed.first().is_some_and(|r| !r.is_ortho) {
            1
        } else {
            0
        },
        nodes: n,
        edges: graph.edges.len(),
        groups: graph.groups.len(),
        crossings,
        collinear_overlaps,
        total_bends,
        span_w,
        span_h,
        frame_rms: layout.last_rms,
    };
    (metrics, issues)
}

fn check_scene_marker_alignment(eng: &DiagramEngine, scene: &Scene) -> Vec<String> {
    let (_, _, routed, _) = eng.inspect();
    let mut issues = Vec::new();
    for se in &scene.edges {
        let Some(re) = routed.iter().find(|r| r.edge_idx == se.idx) else {
            issues.push(format!("scene edge {} missing routed edge", se.idx));
            continue;
        };
        if let Some(&sp) = re.samples.first() {
            let d = (se.start_marker.x - sp.0).hypot(se.start_marker.y - sp.1);
            if d > 2.5 {
                issues.push(format!("edge {} start marker tip off by {d:.2}px", se.idx));
            }
            if se.start_marker.kind != EdgeMarker::None {
                let (_, t0) = re.sample_at(0.0);
                // Start marker points outward from node? Or opposite start tangent?
                let tan_angle = t0.1.atan2(t0.0);
                let opp_angle = (-t0.1).atan2(-t0.0);
                let err = angle_diff(se.start_marker.angle_rad, tan_angle)
                    .min(angle_diff(se.start_marker.angle_rad, opp_angle));
                if err > 0.25 {
                    issues.push(format!(
                        "edge {} start marker angle mismatch: marker={:.2} rad, tang={:.2}/{:.2} rad",
                        se.idx, se.start_marker.angle_rad, tan_angle, opp_angle
                    ));
                }
            }
        }
        if let Some(&tp) = re.samples.last() {
            let d = (se.end_marker.x - tp.0).hypot(se.end_marker.y - tp.1);
            if d > 2.5 {
                issues.push(format!("edge {} end marker tip off by {d:.2}px", se.idx));
            }
            if se.end_marker.kind != EdgeMarker::None {
                let (_, t1) = re.sample_at(1.0);
                let tan_angle = t1.1.atan2(t1.0);
                let err = angle_diff(se.end_marker.angle_rad, tan_angle);
                if err > 0.25 {
                    issues.push(format!(
                        "edge {} end marker angle mismatch: marker={:.2} rad, tang={:.2} rad",
                        se.idx, se.end_marker.angle_rad, tan_angle
                    ));
                }
            }
        }
    }
    issues
}

fn check_scene_business_rules(
    entry: &ManifestEntry,
    class_defs: &[topo_core::ir::ClassDef],
    scene: &Scene,
) -> Vec<String> {
    let mut issues = Vec::new();
    let theme = get_theme(scene.theme_id);

    // Every TextRun must fit within max_w + 1.5
    for (kind, tr) in collect_all_text_runs(scene) {
        if tr.measured_w > tr.max_w + 1.5 {
            issues.push(format!(
                "{kind} text overflow {:?}: measured={:.2} > max={:.2}",
                tr.text, tr.measured_w, tr.max_w
            ));
        }
    }

    // Palette WCAG contrast: >= 4.0 for auto-assigned classes; explicit author-specified
    // classDef / D2 `classes` strokes are preserved verbatim with a >= 2.5 sanity floor.
    let explicit_strokes: HashMap<String, String> = class_defs
        .iter()
        .filter_map(|cd| {
            cd.stroke
                .as_ref()
                .map(|s| (cd.name.trim().to_ascii_lowercase(), s.trim().to_ascii_uppercase()))
        })
        .collect();
    for pe in &scene.palette.entries {
        let cr = contrast_ratio(&pe.color, theme.label_bg);
        if let Some(exp_stroke) = explicit_strokes.get(&pe.raw_name.trim().to_ascii_lowercase()) {
            if pe.color.to_ascii_uppercase() != *exp_stroke && !pe.is_custom {
                issues.push(format!(
                    "explicit classDef '{}' stroke {} was not preserved verbatim (got {})",
                    pe.raw_name, exp_stroke, pe.color
                ));
            }
            if cr < 2.5 {
                issues.push(format!(
                    "explicit classDef '{}' color {} contrast vs label_bg {} is {:.2} < 2.5 sanity floor",
                    pe.raw_name, pe.color, theme.label_bg, cr
                ));
            }
        } else if cr < 4.0 {
            issues.push(format!(
                "auto palette class '{}' color {} contrast vs label_bg {} is {:.2} < 4.0",
                pe.raw_name, pe.color, theme.label_bg, cr
            ));
        }
    }

    // Legend completeness & containment inside legend.rect
    if let Some(leg) = &scene.legend {
        let tol = 2.0;
        for item in &leg.items {
            let tr = &item.text_run;
            if tr.x < leg.rect.min_x - tol
                || tr.x + tr.measured_w > leg.rect.max_x + tol
                || tr.y < leg.rect.min_y - tol
                || tr.y > leg.rect.max_y + tol
            {
                issues.push(format!(
                    "legend item {:?} outside legend rect {:?} (x={:.1}, w={:.1}, y={:.1})",
                    tr.text, leg.rect, tr.x, tr.measured_w, tr.y
                ));
            }
            match item.glyph {
                SceneLegendGlyph::Line { x, y, len, .. } => {
                    if x < leg.rect.min_x - tol
                        || x + len > leg.rect.max_x + tol
                        || y < leg.rect.min_y - tol
                        || y > leg.rect.max_y + tol
                    {
                        issues.push(format!(
                            "legend line glyph {:?} outside legend rect",
                            tr.text
                        ));
                    }
                }
                SceneLegendGlyph::ColorDot { cx, cy, r, .. } => {
                    if cx - r < leg.rect.min_x - tol
                        || cx + r > leg.rect.max_x + tol
                        || cy - r < leg.rect.min_y - tol
                        || cy + r > leg.rect.max_y + tol
                    {
                        issues.push(format!(
                            "legend dot glyph {:?} outside legend rect",
                            tr.text
                        ));
                    }
                }
                SceneLegendGlyph::AnchorSwatch { rect, .. } => {
                    if rect.min_x < leg.rect.min_x - tol
                        || rect.max_x > leg.rect.max_x + tol
                        || rect.min_y < leg.rect.min_y - tol
                        || rect.max_y > leg.rect.max_y + tol
                    {
                        issues.push(format!(
                            "legend anchor swatch {:?} outside legend rect",
                            tr.text
                        ));
                    }
                }
            }
        }
        // Verify every palette entry appears in legend items
        let legend_texts: HashSet<String> = leg
            .items
            .iter()
            .map(|it| it.text_run.text.to_lowercase())
            .collect();
        for pe in &scene.palette.entries {
            let lbl = pe.label.to_lowercase();
            let raw = pe.raw_name.to_lowercase();
            let present = legend_texts
                .iter()
                .any(|t| t == &lbl || t == &raw || t.contains(&lbl) || t.starts_with(&lbl[..lbl.len().min(6)]));
            if !present {
                issues.push(format!(
                    "palette entry '{}' (label='{}') missing from legend items {:?}",
                    pe.raw_name, pe.label, legend_texts
                ));
            }
        }
    } else if !entry.expected_classes.is_empty() {
        // ExportBounds always requests legend on unless fixture explicitly turns it off
        // (note: check legend only when show_legend is enabled — we force legend on in the scene test)
        issues.push("legend missing despite non-empty palette and show_legend=true".to_string());
    }

    issues
}

#[test]
fn all_18_fixtures_pre_render_invariants_and_metrics() {
    let manifest = load_manifest();
    let mut rows = Vec::new();
    let mut failures = Vec::new();

    for entry in &manifest {
        let (mut eng, _src) = load_fixture_engine(entry);
        let (graph, _, _, _) = eng.inspect();

        // 1. Structural parity with manifest
        let expected_syntax = match entry.syntax.as_str() {
            "mermaid" => "mermaid",
            _ => "d2",
        };
        if graph.syntax != expected_syntax {
            failures.push(format!(
                "[{}] syntax mismatch: got {}, expected {}",
                entry.file, graph.syntax, expected_syntax
            ));
        }
        if graph.leaves.len() < entry.expected_min_nodes {
            failures.push(format!(
                "[{}] nodes {} < min {}",
                entry.file,
                graph.leaves.len(),
                entry.expected_min_nodes
            ));
        }
        if graph.edges.len() < entry.expected_min_edges {
            failures.push(format!(
                "[{}] edges {} < min {}",
                entry.file,
                graph.edges.len(),
                entry.expected_min_edges
            ));
        }
        if graph.groups.len() < entry.expected_min_groups {
            failures.push(format!(
                "[{}] groups {} < min {}",
                entry.file,
                graph.groups.len(),
                entry.expected_min_groups
            ));
        }

        let mut seen_classes: HashSet<String> = HashSet::new();
        for l in &graph.leaves {
            if !l.class.is_empty() {
                seen_classes.insert(l.class.to_lowercase());
            }
        }
        for g in &graph.groups {
            if !g.class.is_empty() {
                seen_classes.insert(g.class.to_lowercase());
            }
        }
        for e in &graph.edges {
            if !e.class.is_empty() {
                seen_classes.insert(e.class.to_lowercase());
            }
        }
        for c in &graph.classes {
            seen_classes.insert(c.name.to_lowercase());
        }
        for exp in &entry.expected_classes {
            if !seen_classes.contains(&exp.to_lowercase()) {
                failures.push(format!(
                    "[{}] missing expected class '{}' (found: {:?})",
                    entry.file, exp, seen_classes
                ));
            }
        }

        // 2-8. Geometric, crossing, port, flow, compactness invariants
        let is_large = entry.file == "13_large_mesh_60.d2"
            || entry.file == "19_ecosystem_scale_stress.d2";
        let (metrics, geo_issues) =
            check_geometry_invariants(&entry.file, &eng, is_large, entry.preset);
        for msg in geo_issues {
            failures.push(format!("[{}] {msg}", entry.file));
        }

        // Explicit zero-collinear invariant
        if metrics.collinear_overlaps > 0 {
            let details = find_collinear_details(&eng);
            failures.push(format!(
                "[{}] collinear overlapping edge segments: {} ({details})",
                entry.file, metrics.collinear_overlaps
            ));
        }

        // Explicit crossing ceilings for clean/planar fixtures
        let max_crossings = match entry.file.as_str() {
            "14_minimal_narrow.d2" => 0,
            "15_unicode_multiline_pins.d2" => 0,
            "05_mermaid_cicd.mmd" => 0,
            "06_uml_class.mmd" => 0,
            "08_uml_deployment.mmd" => 0,
            "18_icon_card_blueprint.d2" => 0,
            "01_multi_cloud.d2" => 2,
            "02_security_zero_trust.d2" => 2,
            "07_uml_component.mmd" => 2,
            "09_agent_workflow.d2" => 2,
            "11_deep_nesting.d2" => 1,
            "12_parallel_opposing.d2" => 1,
            "17_sketch_paper.d2" => 1,
            // Curved mode (r=1) trades 1 crossing for wider corridors; Orthogonal improved 24.3 -> 17.1 Airy, 21.3% -> 0.0% <18%, collin == 0 across all 19 fixtures.
            "03_k8s_mesh.d2" => 7,
            "04_transformer_ml.d2" => 8,
            "10_high_classes_24.d2" => 10,
            "16_crossing_stress.d2" => 12,
            "13_large_mesh_60.d2" => 40,
            "19_ecosystem_scale_stress.d2" => 50,
            _ => 8,
        };
        if entry.file == "19_ecosystem_scale_stress.d2" {
            let aspect = metrics.span_w.max(metrics.span_h)
                / metrics.span_w.min(metrics.span_h).max(1.0);
            if metrics.span_w >= 4200.0 || metrics.span_h >= 3000.0 || aspect > 2.2 {
                failures.push(format!(
                    "[{}] compound scale/aspect regression: {:.0}x{:.0} (aspect {:.2}:1 > 2.2)",
                    entry.file, metrics.span_w, metrics.span_h, aspect
                ));
            }
        }
        if metrics.crossings > max_crossings {
            failures.push(format!(
                "[{}] crossings {} exceeded ceiling {}",
                entry.file, metrics.crossings, max_crossings
            ));
        }

        // 9. Pre-render Scene checks (force legend ON for completeness check)
        let mut opts = eng.render_options().clone();
        opts.show_legend = true;
        eng.set_render_options(opts);
        let scene = eng.build_export_scene(ExportSceneOptions::default());

        for msg in check_scene_marker_alignment(&eng, &scene) {
            failures.push(format!("[{}] {msg}", entry.file));
        }
        let class_defs = &eng.inspect().0.classes;
        for msg in check_scene_business_rules(entry, class_defs, &scene) {
            failures.push(format!("[{}] {msg}", entry.file));
        }

        if entry.file == "14_minimal_narrow.d2" && scene.width < 340.0 {
            failures.push(format!(
                "[14_minimal_narrow.d2] export width {:.1} < 340.0",
                scene.width
            ));
        }

        rows.push(metrics);
    }

    println!("\n=== Pre-Render Fixture Crossing & Geometry Baseline ===");
    println!(
        "{:<30} {:>3} {:>3} {:>5} {:>5} {:>5} {:>6} {:>6} {:>11} {:>7}",
        "fixture", "p", "r", "nodes", "edges", "cross", "collin", "bends", "span_WxH", "rms"
    );
    println!("{}", "-".repeat(96));
    for r in &rows {
        println!(
            "{:<30} {:>3} {:>3} {:>5} {:>5} {:>5} {:>6} {:>6} {:>5.0}x{:<5.0} {:>7.4}",
            r.file,
            r.preset,
            r.routing,
            r.nodes,
            r.edges,
            r.crossings,
            r.collinear_overlaps,
            r.total_bends,
            r.span_w,
            r.span_h,
            r.frame_rms
        );
    }
    println!();

    assert!(
        failures.is_empty(),
        "Pre-render invariant failures ({}):\n- {}",
        failures.len(),
        failures.join("\n- ")
    );
}

fn find_collinear_details(eng: &DiagramEngine) -> String {
    let (graph, _, routed, _) = eng.inspect();
    let mut hits = Vec::new();
    for i in 0..routed.len() {
        let ra = &routed[i];
        let ea = &graph.edges[ra.edge_idx];
        let segs_a: &[(f32, f32)] = if ra.is_ortho { &ra.control_pts } else { &ra.samples };
        for j in (i + 1)..routed.len() {
            let rb = &routed[j];
            let eb = &graph.edges[rb.edge_idx];
            let segs_b: &[(f32, f32)] = if rb.is_ortho { &rb.control_pts } else { &rb.samples };
            for wa in segs_a.windows(2) {
                for wb in segs_b.windows(2) {
                    if classify_segment_intersection(wa[0], wa[1], wb[0], wb[1])
                        == SegHit::CollinearOverlap
                    {
                        hits.push(format!(
                            "e{}({}->{}) vs e{}({}->{}) [{:?}-{:?}] / [{:?}-{:?}]",
                            ra.edge_idx,
                            graph.leaves[ea.from].id,
                            graph.leaves[ea.to].id,
                            rb.edge_idx,
                            graph.leaves[eb.from].id,
                            graph.leaves[eb.to].id,
                            wa[0], wa[1], wb[0], wb[1]
                        ));
                        break;
                    }
                }
            }
        }
    }
    hits.join("; ")
}

#[test]
fn untangle_crossings_does_not_degrade_clean_diagrams() {
    use topo_core::ir::LayoutConfig;
    use topo_core::layout::LayoutState;
    use topo_core::parse_source;
    use topo_core::router::{RoutingMemory, route_all_edges};

    for (file, preset) in [
        ("14_minimal_narrow.d2", 2u8),
        ("05_mermaid_cicd.mmd", 2u8),
        ("01_multi_cloud.d2", 1u8),
        ("06_uml_class.mmd", 2u8),
    ] {
        let graph = parse_source(&read_fixture(file));
        let cfg = match preset {
            0 => LayoutConfig::preset_organic(),
            1 => LayoutConfig::preset_zones(),
            2 => LayoutConfig::preset_flow_lr(),
            _ => LayoutConfig::preset_pedagogic_tb(),
        };
        let mut layout = LayoutState::from_graph(&graph, &cfg, None);
        for _ in 0..220 {
            layout.step(&graph, &cfg, false);
        }
        let mut mem = RoutingMemory::default();
        let routed_before = route_all_edges(&graph, &layout, &cfg, &mut mem);
        let before_cross = count_routed_crossings(&graph, &routed_before);

        let mut after_layout = layout.clone();
        after_layout.untangle_crossings(&graph, &cfg);
        for _ in 0..160 {
            after_layout.step(&graph, &cfg, false);
        }
        let mut mem2 = RoutingMemory::default();
        let routed_after = route_all_edges(&graph, &after_layout, &cfg, &mut mem2);
        let after_cross = count_routed_crossings(&graph, &routed_after);

        assert!(
            after_cross <= before_cross,
            "[{file}] untangle_crossings degraded crossings: {before_cross} -> {after_cross}"
        );
    }
}

fn count_routed_crossings(
    graph: &topo_core::ir::GraphIR,
    routed: &[topo_core::router::RoutedEdge],
) -> usize {
    let mut crossings = 0usize;
    for i in 0..routed.len() {
        let ra = &routed[i];
        let ea = &graph.edges[ra.edge_idx];
        let segs_a: &[(f32, f32)] = if ra.is_ortho { &ra.control_pts } else { &ra.samples };
        for j in (i + 1)..routed.len() {
            let rb = &routed[j];
            let eb = &graph.edges[rb.edge_idx];
            let segs_b: &[(f32, f32)] = if rb.is_ortho { &rb.control_pts } else { &rb.samples };
            let share = ea.from == eb.from
                || ea.from == eb.to
                || ea.to == eb.from
                || ea.to == eb.to;
            let mut hit = false;
            for (sa, wa) in segs_a.windows(2).enumerate() {
                for (sb, wb) in segs_b.windows(2).enumerate() {
                    if share {
                        let a_s = sa == 0;
                        let a_e = sa + 2 == segs_a.len();
                        let b_s = sb == 0;
                        let b_e = sb + 2 == segs_b.len();
                        if (a_s && b_s && pts_close(wa[0], wb[0], 3.0))
                            || (a_s && b_e && pts_close(wa[0], wb[1], 3.0))
                            || (a_e && b_s && pts_close(wa[1], wb[0], 3.0))
                            || (a_e && b_e && pts_close(wa[1], wb[1], 3.0))
                        {
                            continue;
                        }
                    }
                    if classify_segment_intersection(wa[0], wa[1], wb[0], wb[1]) == SegHit::Proper {
                        hit = true;
                        break;
                    }
                }
                if hit {
                    break;
                }
            }
            if hit {
                crossings += 1;
            }
        }
    }
    crossings
}

#[test]
fn alternate_routing_and_flagship_presets_clean() {
    let manifest = load_manifest();
    let targets = [
        "01_multi_cloud.d2",
        "02_security_zero_trust.d2",
        "03_k8s_mesh.d2",
        "04_transformer_ml.d2",
        "12_parallel_opposing.d2",
        "16_crossing_stress.d2",
    ];
    let mut failures = Vec::new();
    for name in targets {
        let entry = manifest.iter().find(|e| e.file == name).unwrap();
        let alt_routing = 1 - entry.routing;
        let src = read_fixture(name);
        let mut eng = make_engine();
        eng.load_source(&src, LoadOptions::default());
        eng.set_preset(entry.preset);
        eng.set_routing_mode(RoutingMode::from_u8(alt_routing));
        settle_engine(&mut eng);
        let (m, issues) = check_geometry_invariants(
            &format!("{name}:alt_r={alt_routing}"),
            &eng,
            false,
            entry.preset,
        );
        if m.collinear_overlaps > 0 {
            failures.push(format!(
                "[{name} r={alt_routing}] collinear overlaps: {}",
                m.collinear_overlaps
            ));
        }
        for msg in issues {
            failures.push(format!("[{name} r={alt_routing}] {msg}"));
        }
    }
    assert!(
        failures.is_empty(),
        "Alternate routing failures ({}):\n- {}",
        failures.len(),
        failures.join("\n- ")
    );
}

#[test]
fn high_classes_24_oklab_and_wcag_invariants() {
    let src = read_fixture("10_high_classes_24.d2");
    let mut eng = make_engine();
    eng.load_source(&src, LoadOptions::default());
    let scene = eng.build_export_scene(ExportSceneOptions::default());
    let flow_entries: Vec<_> = scene
        .palette
        .entries
        .iter()
        .filter(|e| e.kind == ClassEntryKind::Flow)
        .collect();
    assert!(
        flow_entries.len() >= 24,
        "expected >= 24 unique flow classes, got {}",
        flow_entries.len()
    );
    let theme = get_theme(scene.theme_id);
    for e in &flow_entries {
        let cr = contrast_ratio(&e.color, theme.label_bg);
        assert!(
            cr >= 4.0,
            "class '{}' ({}) contrast {:.2} < 4.0 vs {}",
            e.raw_name,
            e.color,
            cr,
            theme.label_bg
        );
    }
    let mut min_de = f64::INFINITY;
    let mut min_pair = ("", "");
    for i in 0..flow_entries.len() {
        for j in (i + 1)..flow_entries.len() {
            let de = perceptual_color_distance(&flow_entries[i].color, &flow_entries[j].color);
            if de < min_de {
                min_de = de;
                min_pair = (&flow_entries[i].raw_name, &flow_entries[j].raw_name);
            }
        }
    }
    assert!(
        min_de >= 7.0,
        "min pairwise OKLab delta-E {min_de:.2} < 7.0 between {} and {}",
        min_pair.0,
        min_pair.1
    );
}

#[test]
fn uml_muted_sketch_and_bebou_tag_propagation() {
    // 06_uml_class.mmd: compartments, dividers, UML markers
    {
        let mut eng = make_engine();
        eng.load_source(&read_fixture("06_uml_class.mmd"), LoadOptions::default());
        let scene = eng.build_export_scene(ExportSceneOptions::default());
        assert!(
            scene.nodes.iter().any(|n| n.is_class_card && n.dividers.len() >= 2),
            "UML class diagram must have class cards with >= 2 compartment dividers"
        );
        let markers: Vec<EdgeMarker> = scene
            .edges
            .iter()
            .flat_map(|e| [e.start_marker.kind, e.end_marker.kind])
            .collect();
        assert!(
            markers.contains(&EdgeMarker::HollowTriangle),
            "UML class diagram missing HollowTriangle marker"
        );
        assert!(
            markers.contains(&EdgeMarker::FilledDiamond)
                || markers.contains(&EdgeMarker::HollowDiamond),
            "UML class diagram missing diamond marker"
        );
    }

    // 08_uml_deployment.mmd: 3D deployment bevels
    {
        let mut eng = make_engine();
        eng.load_source(&read_fixture("08_uml_deployment.mmd"), LoadOptions::default());
        let scene = eng.build_export_scene(ExportSceneOptions::default());
        let bevel_groups = scene
            .groups
            .iter()
            .filter(|g| g.is_deployment && g.bevel_depth > 0.0)
            .count();
        assert!(
            bevel_groups >= 6,
            "expected >= 6 beveled deployment groups, got {bevel_groups}"
        );
    }

    // muted elements have opacity == 0.65
    {
        let muted_src = r#"
        a: Active { class: anchor }
        b: Deprecated { class: muted }
        a -> b: Legacy { class: muted }
        "#;
        let mut eng = make_engine();
        eng.load_source(muted_src, LoadOptions::default());
        let scene = eng.build_export_scene(ExportSceneOptions::default());
        let b_node = scene.nodes.iter().find(|n| n.id == "b").expect("node b");
        assert!(
            (b_node.opacity - 0.65).abs() < 1e-3,
            "muted node opacity {} != 0.65",
            b_node.opacity
        );
        assert!(
            scene.edges.iter().all(|e| (e.opacity - 0.65).abs() < 1e-3),
            "muted edge opacity != 0.65"
        );
    }

    // 17_sketch_paper.d2: deterministic sketch_passes & neutral paper bg/grid
    {
        let mut eng = make_engine();
        eng.load_source(&read_fixture("17_sketch_paper.d2"), LoadOptions::default());
        assert_eq!(eng.config().theme, ThemeId::Paper);
        assert!(eng.config().sketch);
        assert_eq!(eng.config().card, NodeCardStyle::Stripe as u8);
        assert!(eng.config().legend);

        let s1 = eng.build_export_scene(ExportSceneOptions::default());
        let s2 = eng.build_export_scene(ExportSceneOptions::default());
        assert_eq!(s1.theme_id, ThemeId::Paper);
        assert!(s1.sketch_mode);
        assert!(s1.grid.is_some(), "paper sketch should preserve grid");
        let paper_theme = get_theme(ThemeId::Paper);
        assert_eq!(s1.background.to_hex(), paper_theme.canvas_bg.to_uppercase());
        assert!(s1.nodes.iter().all(|n| n.sketch_passes.is_some()));
        for (a, b) in s1.nodes.iter().zip(s2.nodes.iter()) {
            assert_eq!(
                a.sketch_passes, b.sketch_passes,
                "node {} sketch_passes must be deterministic",
                a.id
            );
        }
        for (a, b) in s1.edges.iter().zip(s2.edges.iter()) {
            assert_eq!(
                a.sketch_passes, b.sketch_passes,
                "edge {} sketch_passes must be deterministic",
                a.idx
            );
        }
    }

    // 09_agent_workflow.d2: darkops, step (ortho), legend on, all 6 agent/* icons
    {
        let mut eng = make_engine();
        let res = eng.load_source(&read_fixture("09_agent_workflow.d2"), LoadOptions::default());
        assert_eq!(res.syntax, DiagramSyntax::D2);
        assert_eq!(res.config.theme, ThemeId::Darkops);
        assert_eq!(res.config.routing, RoutingMode::Orthogonal as u8);
        assert!(res.config.legend);
        let scene = eng.build_export_scene(ExportSceneOptions::default());
        assert!(scene.legend.is_some());
        let icon_keys: HashSet<_> = scene
            .nodes
            .iter()
            .filter_map(|n| n.icon.as_ref().map(|i| i.key.as_str()))
            .collect();
        for expected in [
            "agent/bot",
            "agent/brain",
            "agent/loop",
            "agent/doc",
            "agent/check",
            "agent/git",
        ] {
            assert!(
                icon_keys.contains(expected),
                "09_agent_workflow missing icon {expected} (found {icon_keys:?})"
            );
        }
    }

    // 15_unicode_multiline_pins.d2: pinned dots, hex+palette colors, multiline \n, Unicode intact
    {
        let mut eng = make_engine();
        let res = eng.load_source(
            &read_fixture("15_unicode_multiline_pins.d2"),
            LoadOptions::default(),
        );
        assert!(
            !res.config.class_overrides.is_empty(),
            "expected custom @bebou color overrides"
        );
        let scene = eng.build_export_scene(ExportSceneOptions::default());
        let pinned_count = scene.nodes.iter().filter(|n| n.pinned_dot.is_some()).count();
        assert_eq!(pinned_count, 2, "expected 2 pinned dots");
        let all_node_text: String = scene
            .nodes
            .iter()
            .flat_map(|n| n.text_runs.iter().map(|t| t.text.as_str()))
            .collect::<Vec<_>>()
            .join(" ");
        assert!(
            all_node_text.contains("日本語") || all_node_text.contains("処理") || all_node_text.contains('«') || all_node_text.contains('→'),
            "Unicode glyphs not preserved in scene text: {all_node_text:?}"
        );
        // Multiline nodes produce > 2 text runs (title line 1 + title line 2 + sublabel)
        assert!(
            scene.nodes.iter().any(|n| n.text_runs.len() >= 3),
            "expected multiline node to emit >= 3 text runs"
        );
    }

    // 18_icon_card_blueprint.d2: blueprint, icon card style, curved routing
    {
        let mut eng = make_engine();
        let res = eng.load_source(
            &read_fixture("18_icon_card_blueprint.d2"),
            LoadOptions::default(),
        );
        assert_eq!(res.config.theme, ThemeId::Blueprint);
        assert_eq!(res.config.card, NodeCardStyle::Icon as u8);
        assert_eq!(res.config.routing, RoutingMode::Curved as u8);
        let scene = eng.build_export_scene(ExportSceneOptions::default());
        assert_eq!(scene.theme_id, ThemeId::Blueprint);
        assert_eq!(scene.card_style, NodeCardStyle::Icon);
        assert!(scene.edges.iter().all(|e| !e.is_ortho));
    }
}

#[test]
fn interactive_mutations_preserve_clean_invariants() {
    let mut eng = make_engine();
    eng.load_source(&read_fixture("01_multi_cloud.d2"), LoadOptions::default());
    eng.set_viewport(1400.0, 900.0, 1.0);
    eng.fit_view(&topo_core::camera::FitCameraOptions::default());
    settle_engine(&mut eng);

    // 1. Routing switch 0 -> 1 -> 0 after settling
    for mode in [RoutingMode::Curved, RoutingMode::Orthogonal] {
        eng.set_routing_mode(mode);
        let (_, _, routed, labels) = eng.inspect();
        for lp in labels {
            let re = &routed[lp.edge_idx];
            let p = re.nearest_point(lp.x, lp.y);
            let dist = (p.0 - lp.x).hypot(p.1 - lp.y);
            assert!(
                dist < 180.0,
                "stale/mid-air label after routing switch to {mode:?}: dist={dist:.1}"
            );
        }
        let (_, issues) = check_geometry_invariants("mutation_routing", &eng, false, 1);
        assert!(
            issues.is_empty(),
            "routing switch {mode:?} broke invariants: {issues:?}"
        );
    }

    // 2. Card style switch 0 -> 1 -> 2 -> 0
    for style in [
        NodeCardStyle::Stripe,
        NodeCardStyle::Icon,
        NodeCardStyle::Bento,
    ] {
        eng.set_card_style(style);
        settle_engine(&mut eng);
        let (_, issues) = check_geometry_invariants("mutation_card", &eng, false, 1);
        assert!(
            issues.is_empty(),
            "card style {style:?} broke invariants: {issues:?}"
        );
    }

    // 3. Toggle pin/unpin via double_click & drag node / group
    let cam = eng.camera();
    let (nx, ny) = {
        let (_, layout, _, _) = eng.inspect();
        (layout.x[0], layout.y[0])
    };
    let sx = (nx - cam.x) * cam.zoom + 700.0;
    let sy = (ny - cam.y) * cam.zoom + 450.0;

    let pinned = eng.double_click(sx, sy);
    assert!(pinned, "double_click on node 0 should pin it");
    let unpinned = eng.double_click(sx, sy);
    assert!(!unpinned, "second double_click on node 0 should unpin it");

    // Drag node 0 slightly
    eng.pointer_down(sx, sy);
    eng.pointer_move(sx + 40.0, sy + 20.0);
    eng.pointer_up();
    settle_engine(&mut eng);
    let (_, issues_after_node_drag) =
        check_geometry_invariants("mutation_drag_node", &eng, false, 1);
    assert!(
        issues_after_node_drag.is_empty(),
        "node drag broke invariants: {issues_after_node_drag:?}"
    );

    // Drag a group by clicking inside its padding (top edge near header)
    let (gx, gy) = {
        let (_, layout, _, _) = eng.inspect();
        let gb = layout.group_boxes[0];
        (gb.cx(), gb.min_y + 12.0)
    };
    let gsx = (gx - eng.camera().x) * eng.camera().zoom + 700.0;
    let gsy = (gy - eng.camera().y) * eng.camera().zoom + 450.0;
    eng.pointer_down(gsx, gsy);
    eng.pointer_move(gsx + 30.0, gsy + 25.0);
    eng.pointer_up();
    settle_engine(&mut eng);
    let (_, issues_after_grp_drag) =
        check_geometry_invariants("mutation_drag_group", &eng, false, 1);
    assert!(
        issues_after_grp_drag.is_empty(),
        "group drag broke invariants: {issues_after_grp_drag:?}"
    );
}
