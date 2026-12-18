//! Clean, resilient D2 parser emitting `GraphIR`.
//!
//! Handles real-world D2 syntax cleanly:
//! - Nested containers (`aws: AWS { eks: EKS { api: API { icon: k8s/pod } } }`)
//! - Dotted container headers (`aws.vpc { ... }`) without leaking stack frames
//! - Dotted node properties (`aws.alb.shape: cylinder`, `aws.alb.style.stroke-dash: 4`)
//! - Nested `style: { stroke-dash: 4 }` blocks on both nodes and edges
//! - Chained edges (`a -> b -> c: Label`)
//! - Arrows `->`, `<-`, `<->`, `--` without colliding with arrows inside node labels (`step: Input -> Output`)
//! - Relative dotted paths inside containers (`alb -> eks.api` inside `aws {`)
//! - Apostrophes in unquoted labels (`User's DB { shape: cylinder }`) and backslash escapes (`\"`)
//! - Semicolon-separated inline blocks & trailing `}` on non-empty lines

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

#[derive(Debug, Clone)]
enum BlockFrame {
    /// Opened a container pushing `seg_count` path segments onto `path_stack`.
    Container(usize),
    /// Opened a `style: { ... }` block on node `node_id`.
    NodeStyle(String),
    /// Opened `{ ... }` on edge(s) `indices`.
    Edge(Vec<usize>),
    /// Opened `style: { ... }` inside an edge block.
    EdgeStyle(Vec<usize>),
    /// Inside top-level `classes: { ... }`.
    ClassesRoot,
    /// Inside `classes: { <name>: { ... } }`.
    ClassEntry(String),
    /// Inside `classes: { <name>: { style: { ... } } }`.
    ClassStyle(String),
    /// Ignored directive block (`vars`, etc.).
    Ignored,
}

#[derive(Debug, Clone)]
enum Token {
    Stmt(String),
    OpenBrace,
    CloseBrace,
}

/// Brace-, quote-, escape-, apostrophe-, and comment-aware tokenizer.
/// Splits input into clean statement chunks plus explicit `{` and `}` tokens,
/// while collecting `@bebou pos` coordinate tags from comments.
fn tokenize(source: &str) -> (Vec<Token>, HashMap<String, (f32, f32)>) {
    let mut tokens = Vec::new();
    let mut pinned_positions = HashMap::new();
    let mut cur = String::new();
    let chars: Vec<char> = source.chars().collect();
    let n = chars.len();
    let mut i = 0;
    let mut in_double = false;
    let mut in_single = false;

    let flush = |buf: &mut String, out: &mut Vec<Token>| {
        let t = buf.trim();
        if !t.is_empty() {
            out.push(Token::Stmt(t.to_string()));
        }
        buf.clear();
    };

    while i < n {
        let ch = chars[i];

        if in_double {
            cur.push(ch);
            if ch == '\\' && i + 1 < n {
                i += 1;
                cur.push(chars[i]);
            } else if ch == '"' {
                in_double = false;
            }
            i += 1;
            continue;
        }
        if in_single {
            cur.push(ch);
            if ch == '\\' && i + 1 < n {
                i += 1;
                cur.push(chars[i]);
            } else if ch == '\'' {
                in_single = false;
            }
            i += 1;
            continue;
        }

        match ch {
            '"' => {
                in_double = true;
                cur.push(ch);
                i += 1;
            }
            '\'' => {
                // Only open single-quoted string at token boundary, never mid-word apostrophe (`User's`)
                let prev_is_word = i > 0 && chars[i - 1].is_alphanumeric();
                if !prev_is_word {
                    in_single = true;
                }
                cur.push(ch);
                i += 1;
            }
            '#' => {
                // Collect comment until newline and extract any `@bebou pos` directive
                i += 1;
                let mut comment = String::new();
                while i < n && chars[i] != '\n' {
                    if chars[i] != '\r' {
                        comment.push(chars[i]);
                    }
                    i += 1;
                }
                if let Some((id, pos)) = parse_bebou_pos_tag(&comment) {
                    let key = if id.contains('"') || id.contains('\'') {
                        parse_ident_segments(&id)
                            .map(|segs| segs.join("."))
                            .unwrap_or(id)
                    } else {
                        id
                    };
                    pinned_positions.insert(key, pos);
                }
            }
            '\n' | '\r' | ';' => {
                flush(&mut cur, &mut tokens);
                i += 1;
            }
            '{' => {
                flush(&mut cur, &mut tokens);
                tokens.push(Token::OpenBrace);
                i += 1;
            }
            '}' => {
                flush(&mut cur, &mut tokens);
                tokens.push(Token::CloseBrace);
                i += 1;
            }
            _ => {
                cur.push(ch);
                i += 1;
            }
        }
    }
    flush(&mut cur, &mut tokens);
    (tokens, pinned_positions)
}

fn unquote(s: &str) -> String {
    let t = s.trim();
    if t.len() >= 2
        && ((t.starts_with('"') && t.ends_with('"')) || (t.starts_with('\'') && t.ends_with('\'')))
    {
        let inner = &t[1..t.len() - 1];
        let mut out = String::with_capacity(inner.len());
        let mut chars = inner.chars();
        while let Some(c) = chars.next() {
            if c == '\\' {
                match chars.next() {
                    Some('n') => out.push('\n'),
                    Some('t') => out.push('\t'),
                    Some(other) => out.push(other),
                    None => {}
                }
            } else {
                out.push(c);
            }
        }
        out
    } else {
        t.to_string()
    }
}

/// Find first top-level `:` outside quotes.
fn find_colon(s: &str) -> Option<usize> {
    let mut in_d = false;
    let mut in_s = false;
    let mut escape = false;
    let mut prev_word = false;
    for (i, ch) in s.char_indices() {
        if escape {
            escape = false;
            prev_word = ch.is_alphanumeric();
            continue;
        }
        if (in_d || in_s) && ch == '\\' {
            escape = true;
            continue;
        }
        match ch {
            '"' if !in_s => in_d = !in_d,
            '\'' if !in_d && (in_s || !prev_word) => in_s = !in_s,
            ':' if !in_d && !in_s => return Some(i),
            _ => {}
        }
        prev_word = ch.is_alphanumeric();
    }
    None
}

/// Find next arrow operator (`<->`, `->`, `<-`, `--`) outside quotes, starting from byte `from`.
fn find_arrow_from(s: &str, from: usize) -> Option<(usize, usize, &'static str)> {
    let bytes = s.as_bytes();
    let n = bytes.len();
    let mut in_d = false;
    let mut in_s = false;
    let mut i = from;
    while i < n {
        let c = bytes[i];
        if (in_d || in_s) && c == b'\\' && i + 1 < n {
            i += 2;
            continue;
        }
        if c == b'"' && !in_s {
            in_d = !in_d;
            i += 1;
            continue;
        }
        if c == b'\'' && !in_d {
            let prev_word = i > 0 && bytes[i - 1].is_ascii_alphanumeric();
            if in_s || !prev_word {
                in_s = !in_s;
            }
            i += 1;
            continue;
        }
        if !in_d && !in_s {
            if i + 3 <= n && &bytes[i..i + 3] == b"<->" {
                return Some((i, i + 3, "<->"));
            }
            if i + 2 <= n {
                let two = &bytes[i..i + 2];
                if two == b"->" {
                    return Some((i, i + 2, "->"));
                }
                if two == b"<-" {
                    return Some((i, i + 2, "<-"));
                }
                if two == b"--" {
                    let prev_ok = i > 0 && bytes[i - 1].is_ascii_whitespace();
                    let next_ok = i + 2 < n && bytes[i + 2].is_ascii_whitespace();
                    if prev_ok && next_ok {
                        return Some((i, i + 2, "--"));
                    }
                }
            }
        }
        i += 1;
    }
    None
}

/// Parse an identifier path into unquoted segments, supporting quoted segments (`"API Gateway".sub`).
fn parse_ident_segments(s: &str) -> Option<Vec<String>> {
    let t = s.trim();
    if t.is_empty() {
        return None;
    }
    let mut segs = Vec::new();
    let mut cur = String::new();
    let mut in_d = false;
    let mut in_s = false;
    let mut escape = false;
    let mut saw_quote = false;

    for ch in t.chars() {
        if escape {
            cur.push(ch);
            escape = false;
            continue;
        }
        if (in_d || in_s) && ch == '\\' {
            escape = true;
            continue;
        }
        if ch == '"' && !in_s {
            in_d = !in_d;
            saw_quote = true;
            continue;
        }
        if ch == '\'' && !in_d && (in_s || cur.is_empty()) {
            in_s = !in_s;
            saw_quote = true;
            continue;
        }
        if ch == '.' && !in_d && !in_s {
            let seg = cur.trim();
            if seg.is_empty() {
                return None;
            }
            segs.push(seg.to_string());
            cur.clear();
            saw_quote = false;
            continue;
        }
        if !in_d && !in_s && !saw_quote && !(ch.is_alphanumeric() || ch == '_' || ch == '-') {
            return None;
        }
        cur.push(ch);
    }
    if in_d || in_s {
        return None;
    }
    let last = cur.trim();
    if last.is_empty() {
        return None;
    }
    segs.push(last.to_string());
    Some(segs)
}

fn is_node_prop_name(k: &str) -> bool {
    matches!(k, "icon" | "shape" | "class" | "label" | "tooltip" | "near" | "stereotype")
}

fn is_style_prop_name(k: &str) -> bool {
    matches!(
        k,
        "stroke-dash" | "stroke" | "fill" | "opacity" | "stroke-width" | "animated" | "font-size" | "bold" | "italic"
    )
}

fn is_top_directive(k: &str) -> bool {
    matches!(k, "direction" | "vars")
}

fn apply_node_prop(node: &mut RawNode, key: &str, val: &str) {
    let v = unquote(val);
    match key {
        "icon" => node.icon = v,
        "shape" => node.shape = NodeShape::from_str(&v),
        "class" => node.class = v.trim().to_string(),
        "label" => node.label = v,
        "stereotype" => node.stereotype = v.trim().trim_matches(|c| c == '«' || c == '»' || c == '<' || c == '>').trim().to_string(),
        "style.stroke" | "stroke" => node.stroke = v.trim().to_string(),
        "style.stroke-dash" | "stroke-dash" => node.dashed = v.parse::<f32>().unwrap_or(0.0) > 0.0,
        _ => {}
    }
}

fn apply_edge_prop(edge: &mut RawEdge, key: &str, val: &str) {
    let v = unquote(val);
    match key {
        "class" => edge.class = v.trim().to_string(),
        "label" => edge.label = v,
        "style.stroke" | "stroke" => edge.stroke = v.trim().to_string(),
        "style.stroke-dash" | "stroke-dash" => edge.dashed = v.parse::<f32>().unwrap_or(0.0) > 0.0,
        "source-arrowhead" | "source-arrowhead.shape" | "start-marker" => {
            edge.start_marker = EdgeMarker::from_str(&v);
        }
        "target-arrowhead" | "target-arrowhead.shape" | "end-marker" => {
            edge.end_marker = EdgeMarker::from_str(&v);
        }
        "marker" => match v.trim().to_ascii_lowercase().as_str() {
            "inheritance" | "extends" => {
                edge.end_marker = EdgeMarker::HollowTriangle;
            }
            "realization" | "implements" => {
                edge.dashed = true;
                edge.end_marker = EdgeMarker::HollowTriangle;
            }
            "composition" => {
                edge.start_marker = EdgeMarker::FilledDiamond;
                edge.end_marker = EdgeMarker::None;
            }
            "aggregation" => {
                edge.start_marker = EdgeMarker::HollowDiamond;
                edge.end_marker = EdgeMarker::None;
            }
            "dependency" => {
                edge.dashed = true;
                edge.end_marker = EdgeMarker::Arrow;
            }
            _ => {}
        },
        _ => {}
    }
}

fn upsert_class_def<'a>(classes: &'a mut Vec<ClassDef>, name: &str) -> &'a mut ClassDef {
    let trimmed = name.trim();
    if let Some(pos) = classes
        .iter()
        .position(|c| c.name.eq_ignore_ascii_case(trimmed))
    {
        return &mut classes[pos];
    }
    classes.push(ClassDef {
        name: trimmed.to_string(),
        label: None,
        stroke: None,
    });
    classes.last_mut().unwrap()
}

fn apply_class_prop(classes: &mut Vec<ClassDef>, class_name: &str, key: &str, val: &str) {
    let v = unquote(val);
    let trimmed = v.trim();
    if trimmed.is_empty() {
        return;
    }
    let def = upsert_class_def(classes, class_name);
    match key {
        "label" => def.label = Some(trimmed.to_string()),
        "style.stroke" | "stroke" | "color" => def.stroke = Some(trimmed.to_string()),
        _ => {}
    }
}

fn is_uml_member_stmt(stmt: &str) -> bool {
    let t = stmt.trim();
    t.starts_with('+') || t.starts_with('-') || t.starts_with('#') || t.starts_with('~')
}

fn ensure_segments(
    raw_nodes: &mut HashMap<String, RawNode>,
    order_counter: &mut usize,
    segs: &[String],
    label: Option<String>,
) -> String {
    let mut prefix = String::new();
    let mut parent: Option<String> = None;
    for (idx, part) in segs.iter().enumerate() {
        if !prefix.is_empty() {
            prefix.push('.');
        }
        prefix.push_str(part);
        let is_last = idx + 1 == segs.len();
        if let Some(existing) = raw_nodes.get_mut(&prefix) {
            if is_last {
                if let Some(ref lbl) = label {
                    existing.label = lbl.clone();
                }
            }
        } else {
            let lbl = if is_last {
                label.clone().unwrap_or_else(|| part.clone())
            } else {
                part.clone()
            };
            raw_nodes.insert(
                prefix.clone(),
                RawNode {
                    id: prefix.clone(),
                    label: lbl,
                    parent: parent.clone(),
                    icon: String::new(),
                    shape: NodeShape::Rectangle,
                    stereotype: String::new(),
                    fields: Vec::new(),
                    methods: Vec::new(),
                    class: String::new(),
                    stroke: String::new(),
                    dashed: false,
                    order: *order_counter,
                },
            );
            *order_counter += 1;
        }
        parent = Some(prefix.clone());
    }
    prefix
}

/// Resolve a path relative to the current container stack (respecting `_` root escape
/// and already-declared top-level containers).
fn resolve_segs(
    raw_nodes: &HashMap<String, RawNode>,
    path_stack: &[String],
    segs: &[String],
) -> Vec<String> {
    if segs.first().map(String::as_str) == Some("_") && segs.len() > 1 {
        return segs[1..].to_vec();
    }
    if path_stack.is_empty() {
        return segs.to_vec();
    }
    // If multi-segment path starts with an existing root container not in current container, keep absolute
    if segs.len() > 1 {
        let local_first = format!("{}.{}", path_stack.join("."), segs[0]);
        if !raw_nodes.contains_key(&local_first) && raw_nodes.contains_key(&segs[0]) {
            return segs.to_vec();
        }
    }
    let mut out = path_stack.to_vec();
    out.extend_from_slice(segs);
    out
}

/// Detect dotted property targets like `aws.alb.shape` or `aws.alb.style.stroke-dash`.
fn split_dotted_property(segs: &[String]) -> Option<(&[String], String)> {
    if segs.len() >= 3 && segs[segs.len() - 2] == "style" && is_style_prop_name(&segs[segs.len() - 1]) {
        let prop = format!("style.{}", segs[segs.len() - 1]);
        return Some((&segs[..segs.len() - 2], prop));
    }
    if segs.len() >= 2 && is_node_prop_name(&segs[segs.len() - 1]) {
        return Some((&segs[..segs.len() - 1], segs[segs.len() - 1].clone()));
    }
    None
}

pub fn parse_d2(source: &str) -> GraphIR {
    let mut raw_nodes: HashMap<String, RawNode> = HashMap::new();
    let mut raw_edges: Vec<RawEdge> = Vec::new();
    let mut class_defs: Vec<ClassDef> = Vec::new();
    let mut warnings: Vec<String> = Vec::new();
    let mut order_counter: usize = 0;

    let (tokens, pinned_positions) = tokenize(source);
    let mut path_stack: Vec<String> = Vec::new();
    let mut frame_stack: Vec<BlockFrame> = Vec::new();

    let mut ti = 0;
    while ti < tokens.len() {
        match &tokens[ti] {
            Token::OpenBrace => {
                // Stray `{` without a header
                frame_stack.push(BlockFrame::Ignored);
                ti += 1;
            }
            Token::CloseBrace => {
                match frame_stack.pop() {
                    Some(BlockFrame::Container(count)) => {
                        for _ in 0..count {
                            path_stack.pop();
                        }
                    }
                    Some(_) => {}
                    None => warnings.push("Unexpected '}'".to_string()),
                }
                ti += 1;
            }
            Token::Stmt(stmt) => {
                let opens_block = matches!(tokens.get(ti + 1), Some(Token::OpenBrace));
                ti += if opens_block { 2 } else { 1 };

                // Inside ignored block (`vars`)
                if matches!(frame_stack.last(), Some(BlockFrame::Ignored)) {
                    if opens_block {
                        frame_stack.push(BlockFrame::Ignored);
                    }
                    continue;
                }

                // Inside `classes: { ... }`
                if matches!(frame_stack.last(), Some(BlockFrame::ClassesRoot)) {
                    let first_colon = find_colon(stmt);
                    if opens_block {
                        let cname = match first_colon {
                            Some(ci) => unquote(stmt[..ci].trim()),
                            None => unquote(stmt.trim()),
                        };
                        if !cname.is_empty() {
                            upsert_class_def(&mut class_defs, &cname);
                            frame_stack.push(BlockFrame::ClassEntry(cname));
                        } else {
                            frame_stack.push(BlockFrame::Ignored);
                        }
                    } else if let Some(ci) = first_colon {
                        // Dotted form inside classes: `payment.style.stroke: "#0D9488"` or `payment.label: "Payment"`
                        let lhs = stmt[..ci].trim();
                        let rhs = stmt[ci + 1..].trim();
                        if let Some(segs) = parse_ident_segments(lhs) {
                            if segs.len() >= 2 {
                                let cname = &segs[0];
                                let prop = segs[1..].join(".");
                                apply_class_prop(&mut class_defs, cname, &prop, rhs);
                            }
                        }
                    }
                    continue;
                }

                // Inside `classes: { <name>: { ... } }` or `classes: { <name>: { style: { ... } } }`
                if let Some(BlockFrame::ClassEntry(cname) | BlockFrame::ClassStyle(cname)) =
                    frame_stack.last().cloned()
                {
                    let trimmed = stmt.trim().trim_end_matches(':').trim();
                    if opens_block && trimmed == "style" {
                        frame_stack.push(BlockFrame::ClassStyle(cname));
                        continue;
                    }
                    if let Some(cidx) = find_colon(stmt) {
                        let k = stmt[..cidx].trim();
                        let v = stmt[cidx + 1..].trim();
                        apply_class_prop(&mut class_defs, &cname, k, v);
                    }
                    if opens_block {
                        frame_stack.push(BlockFrame::Ignored);
                    }
                    continue;
                }

                // Inside a `style: { ... }` block on a node
                if let Some(BlockFrame::NodeStyle(node_id)) = frame_stack.last().cloned() {
                    if let Some(cidx) = find_colon(stmt) {
                        let k = stmt[..cidx].trim();
                        let v = stmt[cidx + 1..].trim();
                        if let Some(node) = raw_nodes.get_mut(&node_id) {
                            apply_node_prop(node, k, v);
                        }
                    }
                    if opens_block {
                        frame_stack.push(BlockFrame::Ignored);
                    }
                    continue;
                }

                // Inside an edge `{ ... }` or edge `style: { ... }` block
                if let Some(BlockFrame::Edge(eidxs) | BlockFrame::EdgeStyle(eidxs)) =
                    frame_stack.last().cloned()
                {
                    let trimmed = stmt.trim().trim_end_matches(':').trim();
                    if opens_block && trimmed == "style" {
                        frame_stack.push(BlockFrame::EdgeStyle(eidxs));
                        continue;
                    }
                    if let Some(cidx) = find_colon(stmt) {
                        let k = stmt[..cidx].trim();
                        let v = stmt[cidx + 1..].trim();
                        for ei in eidxs {
                            apply_edge_prop(&mut raw_edges[ei], k, v);
                        }
                    }
                    if opens_block {
                        frame_stack.push(BlockFrame::Ignored);
                    }
                    continue;
                }

                // Inside a `shape: class` node block: accept UML visibility members (`+field: Type`, `+method(a): R`)
                if !path_stack.is_empty() && !opens_block {
                    let cur_id = path_stack.join(".");
                    if let Some(cur) = raw_nodes.get_mut(&cur_id) {
                        if cur.shape == NodeShape::Class && is_uml_member_stmt(stmt) {
                            let member = stmt.trim().to_string();
                            if member.contains('(') {
                                cur.methods.push(member);
                            } else {
                                cur.fields.push(member);
                            }
                            continue;
                        }
                    }
                }

                // Determine whether an arrow appears BEFORE the first top-level `:` (prevents `step: Input -> Output` misparsing!)
                let first_colon = find_colon(stmt);
                let first_arrow = find_arrow_from(stmt, 0);
                let is_edge_stmt = match (first_arrow, first_colon) {
                    (Some((a_pos, _, _)), Some(c_pos)) => a_pos < c_pos,
                    (Some(_), None) => true,
                    _ => false,
                };

                if is_edge_stmt {
                    // Split off optional `: edge label` after the LAST arrow
                    let mut arrow_positions: Vec<(usize, usize, &'static str)> = Vec::new();
                    let mut scan = 0;
                    while let Some(hit) = find_arrow_from(stmt, scan) {
                        // Stop scanning if a colon came BEFORE this arrow (label contains `->` like `Logits -> Probs`)
                        if let Some(c_pos) = find_colon(&stmt[scan..]) {
                            if scan + c_pos < hit.0 {
                                break;
                            }
                        }
                        arrow_positions.push(hit);
                        scan = hit.1;
                    }

                    let last_arrow_end = arrow_positions.last().map(|x| x.1).unwrap_or(0);
                    let tail = &stmt[last_arrow_end..];
                    let (last_node_raw, edge_label) = if let Some(cidx) = find_colon(tail) {
                        (tail[..cidx].trim(), unquote(&tail[cidx + 1..]))
                    } else {
                        (tail.trim(), String::new())
                    };

                    // Extract every node segment along the chain `n0 op0 n1 op1 n2 ...`
                    let mut chain_nodes: Vec<String> = Vec::with_capacity(arrow_positions.len() + 1);
                    let mut seg_start = 0;
                    let mut valid = true;
                    for &(a_start, a_end, _) in &arrow_positions {
                        let raw_part = stmt[seg_start..a_start].trim();
                        if let Some(segs) = parse_ident_segments(raw_part) {
                            let resolved = resolve_segs(&raw_nodes, &path_stack, &segs);
                            chain_nodes.push(ensure_segments(
                                &mut raw_nodes,
                                &mut order_counter,
                                &resolved,
                                None,
                            ));
                        } else {
                            valid = false;
                            break;
                        }
                        seg_start = a_end;
                    }
                    if valid {
                        if let Some(segs) = parse_ident_segments(last_node_raw) {
                            let resolved = resolve_segs(&raw_nodes, &path_stack, &segs);
                            chain_nodes.push(ensure_segments(
                                &mut raw_nodes,
                                &mut order_counter,
                                &resolved,
                                None,
                            ));
                        } else {
                            valid = false;
                        }
                    }

                    if !valid || chain_nodes.len() < 2 {
                        warnings.push(format!("Skipped invalid edge '{}'", stmt));
                        if opens_block {
                            frame_stack.push(BlockFrame::Ignored);
                        }
                        continue;
                    }

                    let mut created = Vec::with_capacity(arrow_positions.len());
                    for (idx, &(_, _, op)) in arrow_positions.iter().enumerate() {
                        let (from, to) = if op == "<-" {
                            (chain_nodes[idx + 1].clone(), chain_nodes[idx].clone())
                        } else {
                            (chain_nodes[idx].clone(), chain_nodes[idx + 1].clone())
                        };
                        let bidirectional = op == "<->";
                        let undirected = op == "--";
                        let start_marker = if bidirectional {
                            EdgeMarker::Arrow
                        } else {
                            EdgeMarker::None
                        };
                        let end_marker = if undirected {
                            EdgeMarker::None
                        } else {
                            EdgeMarker::Arrow
                        };
                        raw_edges.push(RawEdge {
                            from,
                            to,
                            label: edge_label.clone(),
                            bidirectional,
                            undirected,
                            dashed: false,
                            start_marker,
                            end_marker,
                            class: String::new(),
                            stroke: String::new(),
                        });
                        created.push(raw_edges.len() - 1);
                    }
                    if opens_block {
                        frame_stack.push(BlockFrame::Edge(created));
                    }
                    continue;
                }

                // Inside a container: check `style: { ... }` or direct node properties (`icon: ...`, `style.stroke-dash: 4`)
                if !path_stack.is_empty() {
                    let cur_id = path_stack.join(".");
                    let head_key = stmt.trim().trim_end_matches(':').trim();
                    if opens_block && head_key == "style" {
                        frame_stack.push(BlockFrame::NodeStyle(cur_id));
                        continue;
                    }
                    if !opens_block {
                        if let Some(cidx) = first_colon {
                            let k = stmt[..cidx].trim();
                            let v = stmt[cidx + 1..].trim();
                            if is_node_prop_name(k) || k.starts_with("style.") {
                                if let Some(cur) = raw_nodes.get_mut(&cur_id) {
                                    apply_node_prop(cur, k, v);
                                }
                                continue;
                            }
                        }
                    }
                }

                // Top-level directive (`direction: right`, `classes: { ... }`, `vars: { ... }`)
                let (id_part, val_opt) = if let Some(cidx) = first_colon {
                    let k = stmt[..cidx].trim();
                    let v = unquote(&stmt[cidx + 1..]);
                    (k, if v.is_empty() { None } else { Some(v) })
                } else {
                    (stmt.as_str(), None)
                };

                if path_stack.is_empty() && id_part == "classes" {
                    if opens_block {
                        frame_stack.push(BlockFrame::ClassesRoot);
                    }
                    continue;
                }

                if path_stack.is_empty() && is_top_directive(id_part) {
                    if opens_block {
                        frame_stack.push(BlockFrame::Ignored);
                    }
                    continue;
                }

                let Some(segs) = parse_ident_segments(id_part) else {
                    warnings.push(format!("Skipped statement '{}'", stmt));
                    if opens_block {
                        frame_stack.push(BlockFrame::Ignored);
                    }
                    continue;
                };

                // Top-level dotted `classes.<name>.style.stroke: ...` or `classes.<name>.label: ...`
                if path_stack.is_empty() && !opens_block && segs.len() >= 3 && segs[0] == "classes" {
                    if let Some(val) = val_opt {
                        let cname = &segs[1];
                        let prop = segs[2..].join(".");
                        apply_class_prop(&mut class_defs, cname, &prop, &val);
                        continue;
                    }
                }

                // Dotted `*.style { ... }` block (e.g. `aws.alb.style { stroke-dash: 4 }`)
                if opens_block && segs.len() >= 2 && segs.last().map(String::as_str) == Some("style") {
                    let target_segs = resolve_segs(&raw_nodes, &path_stack, &segs[..segs.len() - 1]);
                    let target_id =
                        ensure_segments(&mut raw_nodes, &mut order_counter, &target_segs, None);
                    frame_stack.push(BlockFrame::NodeStyle(target_id));
                    continue;
                }

                // Dotted property assignment (`aws.alb.shape: cylinder`, `aws.alb.style.stroke-dash: 4`)
                if !opens_block {
                    if let Some((target_part, prop_name)) = split_dotted_property(&segs) {
                        if let Some(val) = val_opt {
                            let resolved = resolve_segs(&raw_nodes, &path_stack, target_part);
                            let target_id = ensure_segments(
                                &mut raw_nodes,
                                &mut order_counter,
                                &resolved,
                                None,
                            );
                            if let Some(node) = raw_nodes.get_mut(&target_id) {
                                apply_node_prop(node, &prop_name, &val);
                            }
                            continue;
                        }
                    }
                }

                // Regular node or container declaration
                let mut full_segs = path_stack.clone();
                full_segs.extend(segs.iter().cloned());
                ensure_segments(&mut raw_nodes, &mut order_counter, &full_segs, val_opt);

                if opens_block {
                    let pushed = segs.len();
                    for s in segs {
                        path_stack.push(s);
                    }
                    frame_stack.push(BlockFrame::Container(pushed));
                }
            }
        }
    }

    build_graph_ir(raw_nodes, raw_edges, class_defs, warnings, pinned_positions)
}

fn build_graph_ir(
    raw_nodes: HashMap<String, RawNode>,
    raw_edges: Vec<RawEdge>,
    classes: Vec<ClassDef>,
    mut warnings: Vec<String>,
    pinned_positions: HashMap<String, (f32, f32)>,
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

    // Deepest-first order for bottom-up bbox & PBD passes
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
                pinned_pos: pinned_positions.get(&rn.id).copied(),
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

    // Bottom-up accumulation of all leaf and group descendants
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
        syntax: "d2".to_string(),
        leaves,
        groups,
        root_leaves,
        root_groups,
        edges,
        classes,
        warnings,
    }
}
