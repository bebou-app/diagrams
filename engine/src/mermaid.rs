//! Resilient Mermaid parser targeting `GraphIR`.
//!
//! Supports:
//! - `flowchart` / `graph` (LR, RL, TD, TB, BT), nested `subgraph ... end`, shapes,
//!   chaining, `&` fan-in/fan-out, pipe & inline edge labels, Mermaid v11 edge IDs
//!   (`e1@-->|label|`), `classDef`, `class`, `:::cls`, `style`, and `linkStyle`.
//! - `classDiagram` (UML Class diagrams): `namespace`, `class Name { ... }`,
//!   `Name : member`, `<<interface>>`/`<<abstract>>`/`<<enum>>`/`<<service>>` stereotypes,
//!   generics `~T~`, and full UML relationships (`<|--`, `--|>`, `<|..`, `..|>`, `*--`,
//!   `--*`, `o--`, `--o`, `..>`, `<..`, `-->`, `<--`, `--`, `..`) with cardinalities.
//! - `C4Component` / `C4Deployment` / `C4Container` / `C4Context` (UML Component &
//!   Deployment diagrams): `Deployment_Node`, `Node`, `System_Boundary`,
//!   `Container_Boundary`, `Boundary`, `Component`, `ComponentDb`, `ComponentQueue`,
//!   `Container`, `ContainerDb`, `System`, `Person`, `Rel`, `BiRel`.

use std::collections::HashMap;
use crate::ir::{
    ClassDef, EdgeIR, EdgeMarker, GraphIR, GroupNode, LeafNode, NodeShape, parse_bebou_pos_tag,
};

#[derive(Debug, Clone)]
struct RawNode {
    id: String,
    label: String,
    parent: Option<String>,
    icon: String,
    shape: NodeShape,
    stereotype: String,
    fields: Vec<String>,
    methods: Vec<String>,
    class: String,
    stroke: String,
    dashed: bool,
    order: usize,
}

#[derive(Debug, Clone)]
struct RawEdge {
    id: Option<String>,
    from: String,
    to: String,
    label: String,
    bidirectional: bool,
    undirected: bool,
    dashed: bool,
    start_marker: EdgeMarker,
    end_marker: EdgeMarker,
    class: String,
    stroke: String,
}

/// Detect whether `source` starts with a Mermaid diagram header.
pub fn is_mermaid_source(source: &str) -> bool {
    for raw_line in source.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with("%%") {
            continue;
        }
        let first = line.split_whitespace().next().unwrap_or("");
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
            return true;
        }
        if first == "graph" {
            let second = line.split_whitespace().nth(1).unwrap_or("");
            if matches!(second.to_ascii_uppercase().as_str(), "LR" | "RL" | "TD" | "TB" | "BT") {
                return true;
            }
        }
        return false;
    }
    false
}

pub fn parse_mermaid(source: &str) -> GraphIR {
    let mut header = "";
    for raw_line in source.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with("%%") {
            continue;
        }
        header = line.split_whitespace().next().unwrap_or("");
        break;
    }

    let mut ir = match header {
        "classDiagram" | "classDiagram-v2" => parse_class_diagram(source),
        "C4Context" | "C4Container" | "C4Component" | "C4Deployment" | "C4Dynamic" => {
            parse_c4_diagram(source)
        }
        _ => parse_flowchart(source),
    };
    let pinned_positions = extract_mermaid_pos_tags(source);
    if !pinned_positions.is_empty() {
        for leaf in &mut ir.leaves {
            if let Some(&pos) = pinned_positions.get(&leaf.id) {
                leaf.pinned_pos = Some(pos);
            }
        }
    }
    ir
}

fn extract_mermaid_pos_tags(source: &str) -> HashMap<String, (f32, f32)> {
    let mut pinned = HashMap::new();
    // Carry double-quote state across lines to match `split_logical_lines` multiline labels.
    let mut in_q = false;
    for line in source.lines() {
        let bytes = line.as_bytes();
        let mut prev_bs = false;
        let mut i = 0;
        while i < bytes.len() {
            let b = bytes[i];
            if b == b'"' && !prev_bs {
                in_q = !in_q;
                prev_bs = false;
                i += 1;
                continue;
            }
            if !in_q && b == b'%' && i + 1 < bytes.len() && bytes[i + 1] == b'%' {
                if let Some((id, pos)) = parse_bebou_pos_tag(&line[i + 2..]) {
                    pinned.insert(id, pos);
                }
                break;
            }
            prev_bs = in_q && b == b'\\' && !prev_bs;
            i += 1;
        }
    }
    pinned
}

fn clean_html_breaks(s: &str) -> String {
    s.replace("<br/>", "\n")
        .replace("<br />", "\n")
        .replace("<br>", "\n")
        .replace("<BR/>", "\n")
        .replace("<BR>", "\n")
        .replace("\\n", "\n")
}

fn unquote_mmd(s: &str) -> String {
    let t = s.trim();
    if t.len() >= 2
        && ((t.starts_with('"') && t.ends_with('"')) || (t.starts_with('\'') && t.ends_with('\'')))
    {
        clean_html_breaks(&t[1..t.len() - 1])
    } else {
        clean_html_breaks(t)
    }
}

/// Extract leading `<<stereotype>>` or `«stereotype»` from a label, returning `(stereotype, rest_label)`.
fn extract_stereotype(raw: &str) -> (String, String) {
    let t = raw.trim();
    if let Some(rest) = t.strip_prefix("<<") {
        if let Some(end) = rest.find(">>") {
            let st = rest[..end].trim().to_string();
            let after = rest[end + 2..].trim_start_matches(|c: char| c.is_whitespace() || c == '\n');
            return (st, after.to_string());
        }
    }
    if let Some(rest) = t.strip_prefix('«') {
        if let Some(end) = rest.find('»') {
            let st = rest[..end].trim().to_string();
            let after = rest[end + '»'.len_utf8()..].trim_start_matches(|c: char| c.is_whitespace() || c == '\n');
            return (st, after.to_string());
        }
    }
    (String::new(), t.to_string())
}

fn infer_shape_from_stereotype(st: &str, current: NodeShape) -> NodeShape {
    if current != NodeShape::Rectangle {
        return current;
    }
    match st.trim().to_ascii_lowercase().as_str() {
        "component" | "service" | "subsystem" => NodeShape::Component,
        "device" | "node" | "execution environment" | "executionenvironment" | "server" | "vm" | "cluster" | "host" => {
            NodeShape::Deployment
        }
        "artifact" | "manifest" | "image" | "binary" | "package-artifact" => NodeShape::Artifact,
        "database" | "db" | "storage" => NodeShape::Cylinder,
        "package" | "namespace" => NodeShape::Package,
        _ => current,
    }
}

fn parse_css_props(props: &str) -> (Option<String>, bool) {
    let mut stroke: Option<String> = None;
    let mut dashed = false;
    for part in props.split(',') {
        let p = part.trim();
        if let Some((k, v)) = p.split_once(':') {
            let key = k.trim().to_ascii_lowercase();
            let val = v.trim();
            if key == "stroke" && !val.is_empty() && val != "none" {
                stroke = Some(val.to_string());
            } else if key == "color" && stroke.is_none() && !val.is_empty() {
                stroke = Some(val.to_string());
            } else if key == "stroke-dasharray" && !val.is_empty() && val != "0" && val != "none" {
                dashed = true;
            }
        }
    }
    (stroke, dashed)
}

fn upsert_class_def(classes: &mut Vec<ClassDef>, name: &str, stroke: Option<String>, label: Option<String>) {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return;
    }
    if let Some(existing) = classes.iter_mut().find(|c| c.name.eq_ignore_ascii_case(trimmed)) {
        if stroke.is_some() {
            existing.stroke = stroke;
        }
        if label.is_some() {
            existing.label = label;
        }
        return;
    }
    classes.push(ClassDef {
        name: trimmed.to_string(),
        label,
        stroke,
    });
}

fn ensure_node<'a>(
    raw_nodes: &'a mut HashMap<String, RawNode>,
    order: &mut usize,
    id: &str,
    parent: Option<&str>,
) -> &'a mut RawNode {
    if !raw_nodes.contains_key(id) {
        let rn = RawNode {
            id: id.to_string(),
            label: id.to_string(),
            parent: parent.map(ToString::to_string),
            icon: String::new(),
            shape: NodeShape::Rectangle,
            stereotype: String::new(),
            fields: Vec::new(),
            methods: Vec::new(),
            class: String::new(),
            stroke: String::new(),
            dashed: false,
            order: *order,
        };
        *order += 1;
        raw_nodes.insert(id.to_string(), rn);
    } else if let Some(p) = parent {
        if let Some(existing) = raw_nodes.get_mut(id) {
            if existing.parent.is_none() && existing.id != p {
                existing.parent = Some(p.to_string());
            }
        }
    }
    raw_nodes.get_mut(id).unwrap()
}

/// Split Mermaid source into logical lines while keeping newlines inside `"..."` intact.
fn split_logical_lines(source: &str) -> Vec<String> {
    let mut lines = Vec::new();
    let mut cur = String::new();
    let mut in_q = false;
    let mut prev_bs = false;

    for ch in source.chars() {
        if ch == '\r' {
            continue;
        }
        if ch == '"' && !prev_bs {
            in_q = !in_q;
            cur.push(ch);
            prev_bs = false;
            continue;
        }
        if ch == '\n' {
            if in_q {
                cur.push_str("\\n");
            } else {
                lines.push(std::mem::take(&mut cur));
            }
            prev_bs = false;
            continue;
        }
        prev_bs = ch == '\\' && !prev_bs;
        cur.push(ch);
    }
    if !cur.is_empty() {
        lines.push(cur);
    }
    lines
}

/// Strip `%%` comments outside quotes.
fn strip_mmd_comment(line: &str) -> &str {
    let bytes = line.as_bytes();
    let mut in_q = false;
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'"' {
            in_q = !in_q;
        } else if !in_q && i + 1 < bytes.len() && bytes[i] == b'%' && bytes[i + 1] == b'%' {
            return line[..i].trim();
        }
        i += 1;
    }
    line.trim()
}

/// Split statements on `;` outside quotes and brackets.
fn split_statements(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_q = false;
    let mut depth_sq = 0i32;
    let mut depth_paren = 0i32;
    let mut depth_brace = 0i32;

    for ch in line.chars() {
        match ch {
            '"' => {
                in_q = !in_q;
                cur.push(ch);
            }
            '[' if !in_q => {
                depth_sq += 1;
                cur.push(ch);
            }
            ']' if !in_q => {
                depth_sq = (depth_sq - 1).max(0);
                cur.push(ch);
            }
            '(' if !in_q => {
                depth_paren += 1;
                cur.push(ch);
            }
            ')' if !in_q => {
                depth_paren = (depth_paren - 1).max(0);
                cur.push(ch);
            }
            '{' if !in_q => {
                depth_brace += 1;
                cur.push(ch);
            }
            '}' if !in_q => {
                depth_brace = (depth_brace - 1).max(0);
                cur.push(ch);
            }
            ';' if !in_q && depth_sq == 0 && depth_paren == 0 && depth_brace == 0 => {
                let t = cur.trim();
                if !t.is_empty() {
                    out.push(t.to_string());
                }
                cur.clear();
            }
            _ => cur.push(ch),
        }
    }
    let t = cur.trim();
    if !t.is_empty() {
        out.push(t.to_string());
    }
    out
}

/// Parse a flowchart node token like `api["«component»\nOrder API"]:::service` or `db[(Postgres)]`.
fn parse_flowchart_node_spec(
    raw: &str,
    raw_nodes: &mut HashMap<String, RawNode>,
    order: &mut usize,
    parent: Option<&str>,
) -> Option<String> {
    let mut s = raw.trim();
    if s.is_empty() {
        return None;
    }

    // Peel off trailing `:::className`
    let mut inline_class = String::new();
    if let Some(pos) = find_outside_quotes_and_brackets(s, ":::") {
        inline_class = s[pos + 3..].trim().to_string();
        s = s[..pos].trim();
    }
    if s.is_empty() {
        return None;
    }

    // Find start of shape bracket `[`, `(`, `{`, `>`
    let shape_start = s.find(|c| matches!(c, '[' | '(' | '{' | '>'));
    let (id_raw, shape, label_opt) = if let Some(idx) = shape_start {
        let id_part = s[..idx].trim();
        let rest = s[idx..].trim();
        let (sh, inner) = parse_shape_brackets(rest);
        (id_part, sh, Some(inner))
    } else {
        (s, NodeShape::Rectangle, None)
    };

    if id_raw.is_empty() {
        return None;
    }

    let node = ensure_node(raw_nodes, order, id_raw, parent);
    if let Some(raw_lbl) = label_opt {
        let unq = unquote_mmd(&raw_lbl);
        let (st, clean_lbl) = extract_stereotype(&unq);
        if !st.is_empty() {
            node.stereotype = st.clone();
            node.shape = infer_shape_from_stereotype(&st, shape);
        } else if shape != NodeShape::Rectangle {
            node.shape = shape;
        }
        if !clean_lbl.is_empty() {
            node.label = clean_lbl;
        }
    }
    if !inline_class.is_empty() {
        node.class = inline_class;
    }
    Some(id_raw.to_string())
}

fn parse_shape_brackets(rest: &str) -> (NodeShape, String) {
    let pairs: &[(&str, &str, NodeShape)] = &[
        ("(((", ")))", NodeShape::Circle),
        ("((", "))", NodeShape::Circle),
        ("([", "])", NodeShape::Rectangle),
        ("[(", ")]", NodeShape::Cylinder),
        ("[[", "]]", NodeShape::Component),
        ("{{", "}}", NodeShape::Hexagon),
        ("[/", "/]", NodeShape::Queue),
        ("[\\", "\\]", NodeShape::Queue),
        ("[/", "\\]", NodeShape::Queue),
        ("[\\", "/]", NodeShape::Queue),
        ("[", "]", NodeShape::Rectangle),
        ("(", ")", NodeShape::Rectangle),
        ("{", "}", NodeShape::Diamond),
        (">", "]", NodeShape::Artifact),
    ];
    for &(open, close, sh) in pairs {
        if rest.starts_with(open) && rest.ends_with(close) && rest.len() >= open.len() + close.len() {
            return (sh, rest[open.len()..rest.len() - close.len()].to_string());
        }
    }
    (NodeShape::Rectangle, rest.to_string())
}

fn find_outside_quotes_and_brackets(s: &str, needle: &str) -> Option<usize> {
    let bytes = s.as_bytes();
    let nb = needle.as_bytes();
    let mut in_q = false;
    let mut d_sq = 0i32;
    let mut d_p = 0i32;
    let mut d_b = 0i32;
    let mut i = 0;
    while i + nb.len() <= bytes.len() {
        let c = bytes[i];
        if c == b'"' {
            in_q = !in_q;
            i += 1;
            continue;
        }
        if !in_q {
            if d_sq == 0 && d_p == 0 && d_b == 0 && &bytes[i..i + nb.len()] == nb {
                return Some(i);
            }
            match c {
                b'[' => d_sq += 1,
                b']' => d_sq = (d_sq - 1).max(0),
                b'(' => d_p += 1,
                b')' => d_p = (d_p - 1).max(0),
                b'{' => d_b += 1,
                b'}' => d_b = (d_b - 1).max(0),
                _ => {}
            }
        }
        i += 1;
    }
    None
}

#[derive(Debug, Clone)]
struct FlowArrowMatch {
    start: usize,
    end: usize,
    edge_id: Option<String>,
    label: String,
    dashed: bool,
    bidirectional: bool,
    undirected: bool,
    start_marker: EdgeMarker,
    end_marker: EdgeMarker,
}

/// Find the next Mermaid flowchart edge operator starting from `from`.
fn find_flowchart_arrow(s: &str, from: usize) -> Option<FlowArrowMatch> {
    let bytes = s.as_bytes();
    let n = bytes.len();
    let mut in_q = false;
    let mut d_sq = 0i32;
    let mut d_p = 0i32;
    let mut d_b = 0i32;

    // Scan from 0 to track nesting accurately, only matching at i >= from
    let mut i = 0;
    while i < n {
        let c = bytes[i];
        if c == b'"' {
            in_q = !in_q;
            i += 1;
            continue;
        }
        if !in_q {
            if i >= from && d_sq == 0 && d_p == 0 && d_b == 0 {
                // Optional Mermaid v11 edge ID prefix: `e1@-->`
                let mut arrow_start = i;
                let mut edge_id: Option<String> = None;
                let mut probe = i;
                if bytes[probe].is_ascii_alphanumeric() || bytes[probe] == b'_' {
                    let prev_ok = i == 0 || bytes[i - 1].is_ascii_whitespace();
                    if prev_ok {
                        let mut k = probe;
                        while k < n && (bytes[k].is_ascii_alphanumeric() || bytes[k] == b'_' || bytes[k] == b'-') {
                            k += 1;
                        }
                        if k > probe && k < n && bytes[k] == b'@' {
                            edge_id = Some(s[probe..k].to_string());
                            probe = k + 1;
                            arrow_start = i;
                        }
                    }
                }

                if let Some(m) = match_flow_arrow_at(s, probe, arrow_start, edge_id) {
                    return Some(m);
                }
            }
            match c {
                b'[' => d_sq += 1,
                b']' => d_sq = (d_sq - 1).max(0),
                b'(' => d_p += 1,
                b')' => d_p = (d_p - 1).max(0),
                b'{' => d_b += 1,
                b'}' => d_b = (d_b - 1).max(0),
                _ => {}
            }
        }
        i += 1;
    }
    None
}

fn match_flow_arrow_at(
    s: &str,
    probe: usize,
    match_start: usize,
    edge_id: Option<String>,
) -> Option<FlowArrowMatch> {
    let tail = &s[probe..];
    // Inline labeled arrows: `-- text -->`, `-. text .->`, `== text ==>`
    if let Some(after_dash) = tail.strip_prefix("-- ") {
        if let Some(end_idx) = after_dash.find(" -->") {
            let lbl = after_dash[..end_idx].trim();
            if !lbl.contains("-->") && !lbl.is_empty() {
                return Some(FlowArrowMatch {
                    start: match_start,
                    end: probe + 3 + end_idx + 4,
                    edge_id,
                    label: unquote_mmd(lbl),
                    dashed: false,
                    bidirectional: false,
                    undirected: false,
                    start_marker: EdgeMarker::None,
                    end_marker: EdgeMarker::Arrow,
                });
            }
        }
        if let Some(end_idx) = after_dash.find(" ---") {
            let lbl = after_dash[..end_idx].trim();
            if !lbl.is_empty() {
                return Some(FlowArrowMatch {
                    start: match_start,
                    end: probe + 3 + end_idx + 4,
                    edge_id,
                    label: unquote_mmd(lbl),
                    dashed: false,
                    bidirectional: false,
                    undirected: true,
                    start_marker: EdgeMarker::None,
                    end_marker: EdgeMarker::None,
                });
            }
        }
    }
    if let Some(after_dot) = tail.strip_prefix("-. ") {
        if let Some(end_idx) = after_dot.find(" .->") {
            let lbl = after_dot[..end_idx].trim();
            if !lbl.is_empty() {
                return Some(FlowArrowMatch {
                    start: match_start,
                    end: probe + 3 + end_idx + 4,
                    edge_id,
                    label: unquote_mmd(lbl),
                    dashed: true,
                    bidirectional: false,
                    undirected: false,
                    start_marker: EdgeMarker::None,
                    end_marker: EdgeMarker::Arrow,
                });
            }
        }
    }
    if let Some(after_eq) = tail.strip_prefix("== ") {
        if let Some(end_idx) = after_eq.find(" ==>") {
            let lbl = after_eq[..end_idx].trim();
            if !lbl.is_empty() {
                return Some(FlowArrowMatch {
                    start: match_start,
                    end: probe + 3 + end_idx + 4,
                    edge_id,
                    label: unquote_mmd(lbl),
                    dashed: false,
                    bidirectional: false,
                    undirected: false,
                    start_marker: EdgeMarker::None,
                    end_marker: EdgeMarker::Arrow,
                });
            }
        }
    }

    // Standard operators ordered longest-first
    let ops: &[(&str, bool, bool, bool, EdgeMarker, EdgeMarker)] = &[
        ("<-.->", true, true, false, EdgeMarker::Arrow, EdgeMarker::Arrow),
        ("<==>", false, true, false, EdgeMarker::Arrow, EdgeMarker::Arrow),
        ("<-->", false, true, false, EdgeMarker::Arrow, EdgeMarker::Arrow),
        ("-..->", true, false, false, EdgeMarker::None, EdgeMarker::Arrow),
        ("-.->", true, false, false, EdgeMarker::None, EdgeMarker::Arrow),
        ("o--o", false, true, false, EdgeMarker::HollowDiamond, EdgeMarker::HollowDiamond),
        ("x--x", false, true, false, EdgeMarker::Arrow, EdgeMarker::Arrow),
        ("---->", false, false, false, EdgeMarker::None, EdgeMarker::Arrow),
        ("--->", false, false, false, EdgeMarker::None, EdgeMarker::Arrow),
        ("-->", false, false, false, EdgeMarker::None, EdgeMarker::Arrow),
        ("==>", false, false, false, EdgeMarker::None, EdgeMarker::Arrow),
        ("--o", false, false, false, EdgeMarker::None, EdgeMarker::HollowDiamond),
        ("--x", false, false, false, EdgeMarker::None, EdgeMarker::Arrow),
        ("-.-", true, false, true, EdgeMarker::None, EdgeMarker::None),
        ("---", false, false, true, EdgeMarker::None, EdgeMarker::None),
        ("===", false, false, true, EdgeMarker::None, EdgeMarker::None),
    ];

    for &(op, dashed, bidir, undir, sm, em) in ops {
        if tail.starts_with(op) {
            let mut end = probe + op.len();
            let mut label = String::new();
            // Optional pipe label `|label|` right after arrow
            let after = &s[end..];
            let ws_len = after.len() - after.trim_start().len();
            if let Some(pipe_rest) = after[ws_len..].strip_prefix('|') {
                if let Some(close_pipe) = pipe_rest.find('|') {
                    label = unquote_mmd(&pipe_rest[..close_pipe]);
                    end += ws_len + 1 + close_pipe + 1;
                }
            }
            return Some(FlowArrowMatch {
                start: match_start,
                end,
                edge_id,
                label,
                dashed,
                bidirectional: bidir,
                undirected: undir,
                start_marker: sm,
                end_marker: em,
            });
        }
    }
    None
}

fn parse_flowchart(source: &str) -> GraphIR {
    let mut raw_nodes: HashMap<String, RawNode> = HashMap::new();
    let mut raw_edges: Vec<RawEdge> = Vec::new();
    let mut class_defs: Vec<ClassDef> = Vec::new();
    let mut warnings: Vec<String> = Vec::new();
    let mut order: usize = 0;

    let mut group_stack: Vec<String> = Vec::new();
    let mut deferred_classes: Vec<(Vec<String>, String)> = Vec::new();
    let mut deferred_styles: Vec<(String, Option<String>, bool)> = Vec::new();
    let mut deferred_link_styles: Vec<(Vec<usize>, Option<String>, bool)> = Vec::new();
    let mut auto_sg_idx: usize = 0;

    for raw_line in split_logical_lines(source) {
        let stripped = strip_mmd_comment(&raw_line);
        if stripped.is_empty() {
            continue;
        }
        for stmt in split_statements(stripped) {
            let line = stmt.trim();
            if line.is_empty() {
                continue;
            }
            let first = line.split_whitespace().next().unwrap_or("");

            // Header or direction inside subgraph
            if matches!(first, "flowchart" | "graph" | "direction") {
                continue;
            }

            // `subgraph id [Title]` or `subgraph "Title"` or `subgraph Title`
            if first == "subgraph" {
                let rest = line["subgraph".len()..].trim();
                let (sg_id, sg_raw_title) = parse_subgraph_header(rest, &mut auto_sg_idx);
                let parent = group_stack.last().map(String::as_str);
                let (st, clean_title) = extract_stereotype(&unquote_mmd(&sg_raw_title));
                let node = ensure_node(&mut raw_nodes, &mut order, &sg_id, parent);
                if !clean_title.is_empty() {
                    node.label = clean_title;
                }
                if !st.is_empty() {
                    node.stereotype = st.clone();
                    node.shape = infer_shape_from_stereotype(&st, node.shape);
                }
                group_stack.push(sg_id);
                continue;
            }

            if line == "end" {
                group_stack.pop();
                continue;
            }

            // `classDef name stroke:#...,fill:#...`
            if first == "classDef" {
                let rest = line["classDef".len()..].trim();
                if let Some((cname, props)) = rest.split_once(char::is_whitespace) {
                    let (stroke, _) = parse_css_props(props.trim());
                    upsert_class_def(&mut class_defs, cname.trim(), stroke, None);
                }
                continue;
            }

            // `class a,b,e1 className`
            if first == "class" {
                let rest = line["class".len()..].trim();
                let mut parts = rest.split_whitespace();
                if let (Some(targets_str), Some(cname)) = (parts.next(), parts.next()) {
                    let targets: Vec<String> = targets_str
                        .split(',')
                        .map(|t| t.trim().to_string())
                        .filter(|t| !t.is_empty())
                        .collect();
                    deferred_classes.push((targets, cname.trim().to_string()));
                }
                continue;
            }

            // `style id stroke:#...,stroke-dasharray: 5 5`
            if first == "style" {
                let rest = line["style".len()..].trim();
                if let Some((target, props)) = rest.split_once(char::is_whitespace) {
                    let (stroke, dashed) = parse_css_props(props.trim());
                    deferred_styles.push((target.trim().to_string(), stroke, dashed));
                }
                continue;
            }

            // `linkStyle 0,1 stroke:#...`
            if first == "linkStyle" {
                let rest = line["linkStyle".len()..].trim();
                if let Some((idxs_str, props)) = rest.split_once(char::is_whitespace) {
                    let (stroke, dashed) = parse_css_props(props.trim());
                    let idxs: Vec<usize> = idxs_str
                        .split(',')
                        .filter_map(|s| s.trim().parse::<usize>().ok())
                        .collect();
                    if !idxs.is_empty() {
                        deferred_link_styles.push((idxs, stroke, dashed));
                    }
                }
                continue;
            }

            // Edge statement (supports chains `A --> B --> C` and `&` fan-out `A & B --> C`)
            let parent = group_stack.last().map(String::as_str);
            let mut arrows = Vec::new();
            let mut scan = 0;
            while let Some(m) = find_flowchart_arrow(line, scan) {
                scan = m.end;
                arrows.push(m);
            }

            if !arrows.is_empty() {
                let mut groups_of_nodes: Vec<Vec<String>> = Vec::with_capacity(arrows.len() + 1);
                let mut seg_start = 0;
                for m in &arrows {
                    let seg = line[seg_start..m.start].trim();
                    let ids = parse_amp_node_group(seg, &mut raw_nodes, &mut order, parent);
                    groups_of_nodes.push(ids);
                    seg_start = m.end;
                }
                let last_seg = line[seg_start..].trim();
                groups_of_nodes.push(parse_amp_node_group(last_seg, &mut raw_nodes, &mut order, parent));

                for (idx, m) in arrows.iter().enumerate() {
                    for from in &groups_of_nodes[idx] {
                        for to in &groups_of_nodes[idx + 1] {
                            raw_edges.push(RawEdge {
                                id: m.edge_id.clone(),
                                from: from.clone(),
                                to: to.clone(),
                                label: m.label.clone(),
                                bidirectional: m.bidirectional,
                                undirected: m.undirected,
                                dashed: m.dashed,
                                start_marker: m.start_marker,
                                end_marker: m.end_marker,
                                class: String::new(),
                                stroke: String::new(),
                            });
                        }
                    }
                }
                continue;
            }

            // Standalone node declaration
            if parse_flowchart_node_spec(line, &mut raw_nodes, &mut order, parent).is_none() {
                warnings.push(format!("Skipped Mermaid statement '{}'", line));
            }
        }
    }

    // Apply deferred `class`, `style`, and `linkStyle`
    for (targets, cname) in deferred_classes {
        for t in targets {
            let mut matched_edge = false;
            for e in &mut raw_edges {
                if e.id.as_deref() == Some(t.as_str()) {
                    e.class = cname.clone();
                    matched_edge = true;
                }
            }
            if !matched_edge {
                if let Some(node) = raw_nodes.get_mut(&t) {
                    node.class = cname.clone();
                }
            }
        }
    }
    for (target, stroke, dashed) in deferred_styles {
        if let Some(node) = raw_nodes.get_mut(&target) {
            if let Some(st) = stroke {
                node.stroke = st;
            }
            if dashed {
                node.dashed = true;
            }
        }
    }
    for (idxs, stroke, dashed) in deferred_link_styles {
        for idx in idxs {
            if let Some(e) = raw_edges.get_mut(idx) {
                if let Some(ref st) = stroke {
                    e.stroke = st.clone();
                }
                if dashed {
                    e.dashed = true;
                }
            }
        }
    }

    finalize_mermaid_ir(raw_nodes, raw_edges, class_defs, warnings)
}

fn parse_amp_node_group(
    seg: &str,
    raw_nodes: &mut HashMap<String, RawNode>,
    order: &mut usize,
    parent: Option<&str>,
) -> Vec<String> {
    let mut parts = Vec::new();
    let mut cur = String::new();
    let mut in_q = false;
    let mut d_sq = 0i32;
    let mut d_p = 0i32;
    let mut d_b = 0i32;
    for ch in seg.chars() {
        match ch {
            '"' => {
                in_q = !in_q;
                cur.push(ch);
            }
            '[' if !in_q => { d_sq += 1; cur.push(ch); }
            ']' if !in_q => { d_sq = (d_sq - 1).max(0); cur.push(ch); }
            '(' if !in_q => { d_p += 1; cur.push(ch); }
            ')' if !in_q => { d_p = (d_p - 1).max(0); cur.push(ch); }
            '{' if !in_q => { d_b += 1; cur.push(ch); }
            '}' if !in_q => { d_b = (d_b - 1).max(0); cur.push(ch); }
            '&' if !in_q && d_sq == 0 && d_p == 0 && d_b == 0 => {
                if let Some(id) = parse_flowchart_node_spec(&cur, raw_nodes, order, parent) {
                    parts.push(id);
                }
                cur.clear();
            }
            _ => cur.push(ch),
        }
    }
    if let Some(id) = parse_flowchart_node_spec(&cur, raw_nodes, order, parent) {
        parts.push(id);
    }
    parts
}

fn parse_subgraph_header(rest: &str, auto_idx: &mut usize) -> (String, String) {
    let r = rest.trim();
    if r.is_empty() {
        *auto_idx += 1;
        let id = format!("subgraph_{}", *auto_idx);
        return (id.clone(), id);
    }
    // `id [Title]`
    if let Some(bi) = r.find('[') {
        if r.ends_with(']') {
            let id = r[..bi].trim();
            let title = r[bi + 1..r.len() - 1].trim();
            if !id.is_empty() {
                return (id.to_string(), title.to_string());
            }
        }
    }
    // Quoted title only: `"AWS · us-east-1"`
    if r.starts_with('"') && r.ends_with('"') && r.len() >= 2 {
        *auto_idx += 1;
        return (format!("subgraph_{}", *auto_idx), r.to_string());
    }
    // `id "Title"` or single identifier
    if let Some((first, tail)) = r.split_once(char::is_whitespace) {
        let t = tail.trim();
        if t.starts_with('"') && t.ends_with('"') {
            return (first.to_string(), t.to_string());
        }
    }
    (r.to_string(), r.to_string())
}

// ============================================================================
// Mermaid `classDiagram` (UML Class Diagrams)
// ============================================================================

fn format_generics(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut open = false;
    for ch in s.chars() {
        if ch == '~' {
            out.push(if open { '>' } else { '<' });
            open = !open;
        } else {
            out.push(ch);
        }
    }
    out
}

fn strip_class_inline_suffix(raw: &str) -> (&str, Option<String>) {
    if let Some(idx) = raw.find(":::") {
        (raw[..idx].trim(), Some(raw[idx + 3..].trim().to_string()))
    } else {
        (raw.trim(), None)
    }
}

fn ensure_uml_class<'a>(
    raw_nodes: &'a mut HashMap<String, RawNode>,
    order: &mut usize,
    id: &str,
    parent: Option<&str>,
) -> &'a mut RawNode {
    let node = ensure_node(raw_nodes, order, id, parent);
    node.shape = NodeShape::Class;
    node
}

fn add_uml_member(node: &mut RawNode, member_raw: &str) {
    let m = format_generics(member_raw.trim());
    if m.is_empty() {
        return;
    }
    // Stereotype annotation inside class block: `<<interface>>`
    if (m.starts_with("<<") && m.ends_with(">>")) || (m.starts_with('«') && m.ends_with('»')) {
        let st = m.trim_matches(|c| matches!(c, '<' | '>' | '«' | '»')).trim().to_string();
        if !st.is_empty() {
            node.stereotype = st;
        }
        return;
    }
    if m.contains('(') {
        node.methods.push(m);
    } else {
        node.fields.push(m);
    }
}

fn parse_class_relation(line: &str) -> Option<(String, String, String, String, bool, bool, EdgeMarker, EdgeMarker, &'static str)> {
    // Split optional `: label` outside quotes
    let mut colon_pos = None;
    let mut in_q = false;
    for (i, ch) in line.char_indices() {
        if ch == '"' {
            in_q = !in_q;
        } else if !in_q && ch == ':' {
            // Avoid `:::` class suffix
            if line[i..].starts_with(":::") {
                continue;
            }
            colon_pos = Some(i);
            break;
        }
    }
    let (expr, raw_label) = match colon_pos {
        Some(ci) => (line[..ci].trim(), line[ci + 1..].trim()),
        None => (line.trim(), ""),
    };

    // Match UML relationship operators (longest first)
    // (op, dashed, reverse_dir, start_marker, end_marker, undirected, default_class)
    let ops: &[(&str, bool, bool, EdgeMarker, EdgeMarker, bool, &'static str)] = &[
        ("<|..", true, true, EdgeMarker::None, EdgeMarker::HollowTriangle, false, "realization"),
        ("..|>", true, false, EdgeMarker::None, EdgeMarker::HollowTriangle, false, "realization"),
        ("<|--", false, true, EdgeMarker::None, EdgeMarker::HollowTriangle, false, "inheritance"),
        ("--|>", false, false, EdgeMarker::None, EdgeMarker::HollowTriangle, false, "inheritance"),
        ("<..", true, true, EdgeMarker::None, EdgeMarker::Arrow, false, "dependency"),
        ("..>", true, false, EdgeMarker::None, EdgeMarker::Arrow, false, "dependency"),
        ("<--", false, true, EdgeMarker::None, EdgeMarker::Arrow, false, "association"),
        ("-->", false, false, EdgeMarker::None, EdgeMarker::Arrow, false, "association"),
        ("*--", false, false, EdgeMarker::FilledDiamond, EdgeMarker::None, false, "composition"),
        ("--*", false, true, EdgeMarker::FilledDiamond, EdgeMarker::None, false, "composition"),
        ("o--", false, false, EdgeMarker::HollowDiamond, EdgeMarker::None, false, "aggregation"),
        ("--o", false, true, EdgeMarker::HollowDiamond, EdgeMarker::None, false, "aggregation"),
        ("..", true, false, EdgeMarker::None, EdgeMarker::None, true, "dependency"),
        ("--", false, false, EdgeMarker::None, EdgeMarker::None, true, "association"),
    ];

    for &(op, dashed, reverse, sm, em, undir, default_cls) in ops {
        if let Some(pos) = find_outside_quotes_and_brackets(expr, op) {
            let lhs = expr[..pos].trim();
            let rhs = expr[pos + op.len()..].trim();
            if lhs.is_empty() || rhs.is_empty() {
                continue;
            }
            let (left_id, left_card) = split_endpoint_and_card(lhs, true);
            let (right_id, right_card) = split_endpoint_and_card(rhs, false);
            if left_id.is_empty() || right_id.is_empty() {
                continue;
            }
            let (from, to, from_card, to_card) = if reverse {
                (right_id, left_id, right_card, left_card)
            } else {
                (left_id, right_id, left_card, right_card)
            };
            let mut label = raw_label.trim().to_string();
            let card_str = match (from_card.is_empty(), to_card.is_empty()) {
                (false, false) => format!("{} → {}", from_card, to_card),
                (false, true) => from_card,
                (true, false) => to_card,
                (true, true) => String::new(),
            };
            if !card_str.is_empty() {
                if label.is_empty() {
                    label = card_str;
                } else {
                    label = format!("{} ({})", label, card_str);
                }
            }
            return Some((from, to, label, default_cls.to_string(), dashed, undir, sm, em, default_cls));
        }
    }
    None
}

fn split_endpoint_and_card(s: &str, card_on_right: bool) -> (String, String) {
    let t = s.trim();
    if card_on_right {
        // `Customer "1"`
        if t.ends_with('"') {
            if let Some(q_start) = t[..t.len() - 1].rfind('"') {
                let id = t[..q_start].trim();
                let card = t[q_start + 1..t.len() - 1].trim();
                return (id.to_string(), card.to_string());
            }
        }
    } else {
        // `"0..*" Order`
        if let Some(rest) = t.strip_prefix('"') {
            if let Some(q_end) = rest.find('"') {
                let card = rest[..q_end].trim();
                let id = rest[q_end + 1..].trim();
                return (id.to_string(), card.to_string());
            }
        }
    }
    (t.to_string(), String::new())
}

fn parse_class_diagram(source: &str) -> GraphIR {
    let mut raw_nodes: HashMap<String, RawNode> = HashMap::new();
    let mut raw_edges: Vec<RawEdge> = Vec::new();
    let mut class_defs: Vec<ClassDef> = Vec::new();
    let mut warnings: Vec<String> = Vec::new();
    let mut order: usize = 0;

    let mut cur_namespace: Option<String> = None;
    let mut cur_class: Option<String> = None;
    let mut deferred_classes: Vec<(Vec<String>, String)> = Vec::new();

    for raw_line in source.lines() {
        let line = strip_mmd_comment(raw_line);
        if line.is_empty() {
            continue;
        }
        let first = line.split_whitespace().next().unwrap_or("");
        if matches!(first, "classDiagram" | "classDiagram-v2" | "direction") {
            continue;
        }

        if line == "}" {
            if cur_class.is_some() {
                cur_class = None;
            } else if cur_namespace.is_some() {
                cur_namespace = None;
            }
            continue;
        }

        // Inside `class Foo { ... }`
        if let Some(ref cid) = cur_class {
            let trimmed = line.trim_end_matches('}').trim();
            if !trimmed.is_empty() {
                if let Some(node) = raw_nodes.get_mut(cid) {
                    add_uml_member(node, trimmed);
                }
            }
            if line.ends_with('}') {
                cur_class = None;
            }
            continue;
        }

        // `namespace Domain {`
        if first == "namespace" {
            let rest = line["namespace".len()..].trim().trim_end_matches('{').trim();
            let ns_name = unquote_mmd(rest);
            if !ns_name.is_empty() {
                let node = ensure_node(&mut raw_nodes, &mut order, &ns_name, None);
                node.shape = NodeShape::Package;
                node.stereotype = "namespace".to_string();
                cur_namespace = Some(ns_name);
            }
            continue;
        }

        // `classDef name stroke:#...`
        if first == "classDef" {
            let rest = line["classDef".len()..].trim();
            if let Some((cname, props)) = rest.split_once(char::is_whitespace) {
                let (stroke, _) = parse_css_props(props.trim());
                upsert_class_def(&mut class_defs, cname.trim(), stroke, None);
            }
            continue;
        }

        // `cssClass "A,B" myClass`
        if first == "cssClass" {
            let rest = line["cssClass".len()..].trim();
            if let Some(r) = rest.strip_prefix('"') {
                if let Some(endq) = r.find('"') {
                    let targets: Vec<String> = r[..endq]
                        .split(',')
                        .map(|t| t.trim().to_string())
                        .filter(|t| !t.is_empty())
                        .collect();
                    let cname = r[endq + 1..].trim().to_string();
                    if !cname.is_empty() {
                        deferred_classes.push((targets, cname));
                    }
                }
            }
            continue;
        }

        // Standalone stereotype annotation: `<<interface>> PaymentGateway`
        if line.starts_with("<<") {
            if let Some(end) = line.find(">>") {
                let st = line[2..end].trim().to_string();
                let target = line[end + 2..].trim();
                if !target.is_empty() {
                    let node = ensure_uml_class(&mut raw_nodes, &mut order, target, cur_namespace.as_deref());
                    node.stereotype = st;
                }
            }
            continue;
        }

        // `class Order {` or `class Order["Order Entity"]:::anchor {` or `class a,b cls`
        if first == "class" {
            let rest = line["class".len()..].trim();
            let opens_brace = rest.ends_with('{');
            let body = rest.trim_end_matches('{').trim();
            // Check if this is `class a,b className` (no brace, two tokens, no brackets)
            if !opens_brace && !body.contains('[') && !body.contains(":::") {
                let toks: Vec<&str> = body.split_whitespace().collect();
                if toks.len() == 2 && (toks[0].contains(',') || raw_nodes.contains_key(toks[0])) {
                    let targets: Vec<String> = toks[0]
                        .split(',')
                        .map(|t| t.trim().to_string())
                        .filter(|t| !t.is_empty())
                        .collect();
                    deferred_classes.push((targets, toks[1].to_string()));
                    continue;
                }
            }
            let (before_cls, inline_cls) = strip_class_inline_suffix(body);
            let (cid, display) = if let Some(bi) = before_cls.find('[') {
                if before_cls.ends_with(']') {
                    (
                        before_cls[..bi].trim(),
                        Some(unquote_mmd(&before_cls[bi + 1..before_cls.len() - 1])),
                    )
                } else {
                    (before_cls, None)
                }
            } else {
                (before_cls, None)
            };
            let clean_id = format_generics(cid);
            if !clean_id.is_empty() {
                let node = ensure_uml_class(&mut raw_nodes, &mut order, &clean_id, cur_namespace.as_deref());
                if let Some(d) = display {
                    node.label = d;
                }
                if let Some(ic) = inline_cls {
                    node.class = ic;
                }
                if opens_brace {
                    cur_class = Some(clean_id);
                }
            }
            continue;
        }

        // UML Relationship line (`Order *-- LineItem : contains`)
        if let Some((from_raw, to_raw, label, rel_cls, dashed, undir, sm, em, _)) = parse_class_relation(line) {
            let (from_id_s, from_cls) = strip_class_inline_suffix(&from_raw);
            let (to_id_s, to_cls) = strip_class_inline_suffix(&to_raw);
            let from_id = format_generics(from_id_s);
            let to_id = format_generics(to_id_s);
            {
                let nf = ensure_uml_class(&mut raw_nodes, &mut order, &from_id, cur_namespace.as_deref());
                if let Some(c) = from_cls { nf.class = c; }
            }
            {
                let nt = ensure_uml_class(&mut raw_nodes, &mut order, &to_id, cur_namespace.as_deref());
                if let Some(c) = to_cls { nt.class = c; }
            }
            raw_edges.push(RawEdge {
                id: None,
                from: from_id,
                to: to_id,
                label,
                bidirectional: false,
                undirected: undir,
                dashed,
                start_marker: sm,
                end_marker: em,
                class: rel_cls,
                stroke: String::new(),
            });
            continue;
        }

        // Member line `Order : +UUID id`
        if let Some((lhs, rhs)) = line.split_once(':') {
            let cid = format_generics(lhs.trim());
            if !cid.is_empty() && !cid.contains(' ') {
                let node = ensure_uml_class(&mut raw_nodes, &mut order, &cid, cur_namespace.as_deref());
                add_uml_member(node, rhs);
                continue;
            }
        }

        warnings.push(format!("Skipped Mermaid classDiagram line '{}'", line));
    }

    for (targets, cname) in deferred_classes {
        for t in targets {
            if let Some(node) = raw_nodes.get_mut(&t) {
                node.class = cname.clone();
            }
        }
    }

    finalize_mermaid_ir(raw_nodes, raw_edges, class_defs, warnings)
}

// ============================================================================
// Mermaid C4 (`C4Component`, `C4Deployment`, `C4Container`, `C4Context`)
// ============================================================================

fn parse_call_args(args_str: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_q = false;
    for ch in args_str.chars() {
        match ch {
            '"' => {
                in_q = !in_q;
                cur.push(ch);
            }
            ',' if !in_q => {
                out.push(unquote_mmd(&cur));
                cur.clear();
            }
            _ => cur.push(ch),
        }
    }
    if !cur.trim().is_empty() {
        out.push(unquote_mmd(&cur));
    }
    out
}

fn parse_c4_diagram(source: &str) -> GraphIR {
    let mut raw_nodes: HashMap<String, RawNode> = HashMap::new();
    let mut raw_edges: Vec<RawEdge> = Vec::new();
    let class_defs: Vec<ClassDef> = Vec::new();
    let mut warnings: Vec<String> = Vec::new();
    let mut order: usize = 0;
    let mut group_stack: Vec<String> = Vec::new();

    for raw_line in source.lines() {
        let line = strip_mmd_comment(raw_line);
        if line.is_empty() {
            continue;
        }
        let first = line.split_whitespace().next().unwrap_or("");
        if matches!(
            first,
            "C4Context" | "C4Container" | "C4Component" | "C4Deployment" | "C4Dynamic" | "title" | "UpdateLayoutConfig"
        ) {
            continue;
        }
        if line == "}" {
            group_stack.pop();
            continue;
        }

        let opens_block = line.ends_with('{');
        let call = line.trim_end_matches('{').trim();
        let Some(lp) = call.find('(') else {
            continue;
        };
        let Some(rp) = call.rfind(')') else {
            continue;
        };
        let fname = call[..lp].trim();
        let args = parse_call_args(&call[lp + 1..rp]);
        let parent = group_stack.last().map(String::as_str);

        match fname {
            "Deployment_Node" | "Node" | "Node_L" | "Node_R" => {
                if let Some(id) = args.first() {
                    let node = ensure_node(&mut raw_nodes, &mut order, id, parent);
                    node.label = args.get(1).cloned().filter(|s| !s.is_empty()).unwrap_or_else(|| id.clone());
                    node.shape = NodeShape::Deployment;
                    node.stereotype = args
                        .get(2)
                        .cloned()
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| "node".to_string());
                    if opens_block {
                        group_stack.push(id.clone());
                    }
                }
            }
            "System_Boundary" | "Container_Boundary" | "Enterprise_Boundary" | "Boundary" => {
                if let Some(id) = args.first() {
                    let node = ensure_node(&mut raw_nodes, &mut order, id, parent);
                    node.label = args.get(1).cloned().filter(|s| !s.is_empty()).unwrap_or_else(|| id.clone());
                    node.shape = NodeShape::Package;
                    if let Some(st) = args.get(2).filter(|s| !s.is_empty()) {
                        node.stereotype = st.clone();
                    }
                    if opens_block {
                        group_stack.push(id.clone());
                    }
                }
            }
            "Component" | "Component_Ext" | "Container" | "Container_Ext" | "System" | "System_Ext" | "Person" | "Person_Ext" => {
                if let Some(id) = args.first() {
                    let node = ensure_node(&mut raw_nodes, &mut order, id, parent);
                    node.label = args.get(1).cloned().filter(|s| !s.is_empty()).unwrap_or_else(|| id.clone());
                    node.shape = if fname.starts_with("Component") {
                        NodeShape::Component
                    } else if fname.starts_with("Container") {
                        NodeShape::Artifact
                    } else {
                        NodeShape::Rectangle
                    };
                    node.stereotype = args
                        .get(2)
                        .cloned()
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| {
                            if fname.starts_with("Component") {
                                "component".to_string()
                            } else if fname.starts_with("Container") {
                                "artifact".to_string()
                            } else {
                                String::new()
                            }
                        });
                    if fname.starts_with("Person") {
                        node.class = "anchor".to_string();
                    }
                }
            }
            "ComponentDb" | "ComponentDb_Ext" | "ContainerDb" | "ContainerDb_Ext" | "SystemDb" => {
                if let Some(id) = args.first() {
                    let node = ensure_node(&mut raw_nodes, &mut order, id, parent);
                    node.label = args.get(1).cloned().filter(|s| !s.is_empty()).unwrap_or_else(|| id.clone());
                    node.shape = NodeShape::Cylinder;
                    node.stereotype = args.get(2).cloned().unwrap_or_default();
                }
            }
            "ComponentQueue" | "ContainerQueue" | "SystemQueue" => {
                if let Some(id) = args.first() {
                    let node = ensure_node(&mut raw_nodes, &mut order, id, parent);
                    node.label = args.get(1).cloned().filter(|s| !s.is_empty()).unwrap_or_else(|| id.clone());
                    node.shape = NodeShape::Queue;
                    node.stereotype = args.get(2).cloned().unwrap_or_default();
                }
            }
            "Rel" | "Rel_D" | "Rel_U" | "Rel_L" | "Rel_R" | "BiRel" => {
                if args.len() >= 2 {
                    let from = args[0].clone();
                    let to = args[1].clone();
                    ensure_node(&mut raw_nodes, &mut order, &from, None);
                    ensure_node(&mut raw_nodes, &mut order, &to, None);
                    let lbl = args.get(2).cloned().unwrap_or_default();
                    let tech = args.get(3).cloned().unwrap_or_default();
                    let full_lbl = if !lbl.is_empty() && !tech.is_empty() {
                        format!("{} ({})", lbl, tech)
                    } else if !lbl.is_empty() {
                        lbl
                    } else {
                        tech.clone()
                    };
                    let bidir = fname == "BiRel";
                    raw_edges.push(RawEdge {
                        id: None,
                        from,
                        to,
                        label: full_lbl,
                        bidirectional: bidir,
                        undirected: false,
                        dashed: false,
                        start_marker: if bidir { EdgeMarker::Arrow } else { EdgeMarker::None },
                        end_marker: EdgeMarker::Arrow,
                        class: tech,
                        stroke: String::new(),
                    });
                }
            }
            _ => {
                warnings.push(format!("Skipped C4 directive '{}'", fname));
            }
        }
    }

    finalize_mermaid_ir(raw_nodes, raw_edges, class_defs, warnings)
}

fn finalize_mermaid_ir(
    raw_nodes: HashMap<String, RawNode>,
    raw_edges: Vec<RawEdge>,
    classes: Vec<ClassDef>,
    mut warnings: Vec<String>,
) -> GraphIR {
    let mut children_map: HashMap<String, Vec<String>> = HashMap::new();
    let mut ordered_ids: Vec<String> = raw_nodes.keys().cloned().collect();
    ordered_ids.sort_by_key(|id| raw_nodes[id].order);

    for id in &ordered_ids {
        if let Some(ref p) = raw_nodes[id].parent {
            children_map.entry(p.clone()).or_default().push(id.clone());
        }
    }

    let depth_of = |id: &str| -> usize {
        let mut d = 0;
        let mut cur = raw_nodes.get(id);
        while let Some(n) = cur {
            if let Some(ref p) = n.parent {
                d += 1;
                cur = raw_nodes.get(p);
                if d > 32 {
                    break;
                }
            } else {
                break;
            }
        }
        d
    };

    let mut group_ids: Vec<String> = Vec::new();
    let mut leaf_ids: Vec<String> = Vec::new();
    for id in &ordered_ids {
        if children_map.get(id).map_or(false, |v| !v.is_empty()) {
            group_ids.push(id.clone());
        } else {
            leaf_ids.push(id.clone());
        }
    }

    group_ids.sort_by(|a, b| {
        depth_of(b)
            .cmp(&depth_of(a))
            .then_with(|| raw_nodes[a].order.cmp(&raw_nodes[b].order))
    });

    let group_idx_map: HashMap<String, usize> = group_ids
        .iter()
        .enumerate()
        .map(|(i, id)| (id.clone(), i))
        .collect();
    let leaf_idx_map: HashMap<String, usize> = leaf_ids
        .iter()
        .enumerate()
        .map(|(i, id)| (id.clone(), i))
        .collect();

    let mut groups: Vec<GroupNode> = group_ids
        .iter()
        .enumerate()
        .map(|(gi, id)| {
            let rn = &raw_nodes[id];
            GroupNode {
                id: rn.id.clone(),
                label: rn.label.clone(),
                parent: rn.parent.as_ref().and_then(|p| group_idx_map.get(p).copied()),
                shape: rn.shape,
                stereotype: rn.stereotype.clone(),
                class: rn.class.clone(),
                stroke: rn.stroke.clone(),
                dashed: rn.dashed,
                depth: depth_of(id),
                child_leaves: Vec::new(),
                child_groups: Vec::new(),
                all_leaves: Vec::new(),
                all_groups: vec![gi],
            }
        })
        .collect();

    let mut root_leaves: Vec<usize> = Vec::new();
    let mut root_groups: Vec<usize> = Vec::new();

    let leaves: Vec<LeafNode> = leaf_ids
        .iter()
        .enumerate()
        .map(|(li, id)| {
            let rn = &raw_nodes[id];
            let parent = rn.parent.as_ref().and_then(|p| group_idx_map.get(p).copied());
            if let Some(pg) = parent {
                groups[pg].child_leaves.push(li);
            } else {
                root_leaves.push(li);
            }
            LeafNode {
                id: rn.id.clone(),
                label: rn.label.clone(),
                parent,
                icon: rn.icon.clone(),
                shape: rn.shape,
                stereotype: rn.stereotype.clone(),
                fields: rn.fields.clone(),
                methods: rn.methods.clone(),
                class: rn.class.clone(),
                stroke: rn.stroke.clone(),
                depth: depth_of(id),
                pinned_pos: None,
            }
        })
        .collect();

    for gi in 0..groups.len() {
        if let Some(pg) = groups[gi].parent {
            groups[pg].child_groups.push(gi);
        } else {
            root_groups.push(gi);
        }
    }

    for gi in 0..groups.len() {
        let mut all_l = groups[gi].child_leaves.clone();
        let mut all_g = vec![gi];
        let child_gs = groups[gi].child_groups.clone();
        for cg in child_gs {
            all_l.extend_from_slice(&groups[cg].all_leaves);
            all_g.extend_from_slice(&groups[cg].all_groups);
        }
        groups[gi].all_leaves = all_l;
        groups[gi].all_groups = all_g;
    }

    let resolve_endpoint = |id: &str| -> Option<usize> {
        if let Some(&li) = leaf_idx_map.get(id) {
            Some(li)
        } else if let Some(&gi) = group_idx_map.get(id) {
            groups[gi].all_leaves.first().copied()
        } else {
            None
        }
    };

    let mut edges = Vec::with_capacity(raw_edges.len());
    for e in raw_edges {
        let Some(from) = resolve_endpoint(&e.from) else { continue };
        let Some(to) = resolve_endpoint(&e.to) else { continue };
        if from == to {
            warnings.push(format!("Ignored self-edge '{} -> {}'", e.from, e.to));
            continue;
        }
        let lower = e.label.to_ascii_lowercase();
        let is_residual = e.dashed && (lower.contains("residual") || lower.contains("skip"));
        let is_back_edge = e.dashed && (lower.contains("retry") || lower.contains("dlq"));
        edges.push(EdgeIR {
            from,
            to,
            label: e.label,
            bidirectional: e.bidirectional,
            undirected: e.undirected,
            dashed: e.dashed,
            start_marker: e.start_marker,
            end_marker: e.end_marker,
            class: e.class,
            stroke: e.stroke,
            is_residual,
            is_back_edge,
        });
    }

    GraphIR {
        syntax: "mermaid".to_string(),
        leaves,
        groups,
        root_leaves,
        root_groups,
        edges,
        classes,
        warnings,
    }
}
