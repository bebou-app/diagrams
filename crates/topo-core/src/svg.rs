//! True vector SVG emitter consuming `&Scene` directly (100% parity with `src/lib/export.ts`).

use std::fmt::Write as _;

use crate::fonts::{TextAlign, TextBaseline};
use crate::icons::build_icon_svg_markup;
use crate::ir::EdgeMarker;
use crate::scene::{
    Scene, SceneLegendGlyph, SceneMarker, TextRun, svg_font_family,
};
use crate::semantics::LegendLineKind;
use crate::sketch::{path_cmds_to_svg_d, sketch_line_strokes};
use crate::themes::{GridType, Rgba};

fn esc_xml(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c => out.push(c),
        }
    }
    out
}

fn hex_str(c: Rgba) -> String {
    format!("#{:02X}{:02X}{:02X}", c.r, c.g, c.b)
}

fn fill_attrs(c: Rgba) -> String {
    let h = hex_str(c);
    if c.a == 255 {
        format!(r#"fill="{h}""#)
    } else if c.a == 0 {
        r#"fill="none""#.to_string()
    } else {
        format!(r#"fill="{h}" fill-opacity="{:.3}""#, c.alpha_f32())
    }
}

fn stroke_attrs(c: Rgba, width: f32) -> String {
    let h = hex_str(c);
    if c.a == 255 {
        format!(r#"stroke="{h}" stroke-width="{width:.2}""#)
    } else {
        format!(
            r#"stroke="{h}" stroke-opacity="{:.3}" stroke-width="{width:.2}""#,
            c.alpha_f32()
        )
    }
}

fn format_dash(dash: &[f32]) -> String {
    if dash.is_empty() {
        return String::new();
    }
    let vals: Vec<String> = dash.iter().map(|d| format!("{d:.1}")).collect();
    format!(r#" stroke-dasharray="{}""#, vals.join(" "))
}

fn emit_text_run(out: &mut String, run: &TextRun) {
    if run.text.is_empty() {
        return;
    }
    let anchor = match run.align {
        TextAlign::Left => "",
        TextAlign::Center => r#" text-anchor="middle""#,
        TextAlign::Right => r#" text-anchor="end""#,
    };
    let y = match run.baseline {
        TextBaseline::Alphabetic => run.y,
        TextBaseline::Top => run.y + run.style.size_px * 0.85,
        TextBaseline::Middle => run.y + run.style.size_px * 0.32,
        TextBaseline::Bottom => run.y - run.style.size_px * 0.2,
    };
    let fam = esc_xml(svg_font_family(run.style.family));
    let _ = writeln!(
        out,
        r#"<text x="{:.1}" y="{:.1}"{anchor} font-family="{fam}" font-size="{:.1}" font-weight="{}" {}>{}</text>"#,
        run.x,
        y,
        run.style.size_px,
        run.style.weight,
        fill_attrs(run.color),
        esc_xml(&run.text),
    );
}

fn emit_marker(out: &mut String, m: &SceneMarker, sketch_mode: bool) {
    if m.kind == EdgeMarker::None {
        return;
    }
    let deg = m.angle_rad.to_degrees();
    let col = hex_str(m.color);
    let bg = hex_str(m.fill_bg);
    match m.kind {
        EdgeMarker::None => {}
        EdgeMarker::HollowTriangle => {
            let _ = writeln!(
                out,
                r#"<polygon points="1,0 -10.2,-5.6 -10.2,5.6" fill="{bg}" stroke="{col}" stroke-width="1.65" stroke-linejoin="round" transform="translate({:.1} {:.1}) rotate({deg:.1})"/>"#,
                m.x, m.y
            );
        }
        EdgeMarker::FilledDiamond | EdgeMarker::HollowDiamond => {
            let fill = if m.kind == EdgeMarker::FilledDiamond {
                &col
            } else {
                &bg
            };
            let _ = writeln!(
                out,
                r#"<polygon points="1,0 -5.9,-4.6 -11.9,0 -5.9,4.6" fill="{fill}" stroke="{col}" stroke-width="1.55" stroke-linejoin="round" transform="translate({:.1} {:.1}) rotate({deg:.1})"/>"#,
                m.x, m.y
            );
        }
        EdgeMarker::Arrow => {
            if sketch_mode {
                let [a1, _] = sketch_line_strokes(-m.size, -m.size * 0.58, 0.5, 0.0, m.sketch_seed, 1.35);
                let [a2, _] = sketch_line_strokes(
                    -m.size,
                    m.size * 0.58,
                    0.5,
                    0.0,
                    m.sketch_seed.wrapping_add(17),
                    1.35,
                );
                let _ = writeln!(
                    out,
                    r#"<g transform="translate({:.1} {:.1}) rotate({deg:.1})"><path d="M{:.1} {:.1} Q{:.1} {:.1} {:.1} {:.1} M{:.1} {:.1} Q{:.1} {:.1} {:.1} {:.1}" fill="none" stroke="{col}" stroke-width="1.75" stroke-linecap="round"/></g>"#,
                    m.x, m.y,
                    a1.x0, a1.y0, a1.cx, a1.cy, a1.x1, a1.y1,
                    a2.x0, a2.y0, a2.cx, a2.cy, a2.x1, a2.y1,
                );
            } else {
                let _ = writeln!(
                    out,
                    r#"<polygon points="1,0 -8,-4.2 -5.8,0 -8,4.2" fill="{col}" transform="translate({:.1} {:.1}) rotate({deg:.1})"/>"#,
                    m.x, m.y
                );
            }
        }
    }
}

/// Emit a standalone, self-contained SVG string from a pre-built `&Scene`.
pub fn scene_to_svg(scene: &Scene) -> String {
    let mut out = String::with_capacity(16 * 1024);
    let min_x = scene.export_min_x;
    let min_y = scene.export_min_y;
    let w = scene.width;
    let h = scene.height;

    let _ = writeln!(
        out,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{}" height="{}" viewBox="{min_x:.1} {min_y:.1} {w:.1} {h:.1}">"#,
        w.ceil() as u32,
        h.ceil() as u32
    );
    let _ = writeln!(
        out,
        r#"<rect x="{min_x:.1}" y="{min_y:.1}" width="{w:.1}" height="{h:.1}" fill="{}"/>"#,
        hex_str(scene.background)
    );

    if let Some(grid) = &scene.grid {
        let cell = match grid.grid_type {
            GridType::Lines => format!(
                r#"<path d="M {:.1} 0 L 0 0 0 {:.1}" fill="none" {}/>"#,
                grid.step,
                grid.step,
                stroke_attrs(grid.color, 0.75)
            ),
            GridType::Dots => format!(
                r#"<circle cx="{:.1}" cy="{:.1}" r="0.9" {}/>"#,
                grid.step * 0.5,
                grid.step * 0.5,
                fill_attrs(grid.color)
            ),
        };
        let _ = writeln!(
            out,
            r#"<defs><pattern id="topo-grid" width="{:.1}" height="{:.1}" patternUnits="userSpaceOnUse">{cell}</pattern></defs>"#,
            grid.step, grid.step
        );
        let _ = writeln!(
            out,
            r#"<rect x="{min_x:.1}" y="{min_y:.1}" width="{w:.1}" height="{h:.1}" fill="url(#topo-grid)"/>"#
        );
    }

    // 1. Groups
    for g in &scene.groups {
        let op = if g.opacity < 0.999 {
            format!(r#" opacity="{:.2}""#, g.opacity)
        } else {
            String::new()
        };
        let _ = writeln!(out, "<g{op}>");
        let gx = g.rect.min_x;
        let gy = g.rect.min_y;
        let gw = g.rect.width();
        let gh = g.rect.height();

        if g.is_deployment && g.bevel_depth > 0.0 {
            let d = g.bevel_depth;
            let bf = g.bevel_fill.unwrap_or(Rgba::new(15, 23, 42, 15));
            let _ = writeln!(
                out,
                r#"<path d="M{gx:.1} {gy:.1} L{:.1} {:.1} L{:.1} {:.1} L{:.1} {:.1} L{:.1} {:.1} L{:.1} {gy:.1} Z M{:.1} {gy:.1} L{:.1} {:.1}" {} {}/>"#,
                gx + d, gy - d,
                gx + gw + d, gy - d,
                gx + gw + d, gy + gh - d,
                gx + gw, gy + gh,
                gx + gw,
                gx + gw,
                gx + gw + d, gy - d,
                fill_attrs(bf),
                stroke_attrs(g.stroke, 1.1),
            );
        }

        let dash_attr = format_dash(&g.dash);
        let stroke_part = if g.sketch_passes.is_some() {
            String::new()
        } else {
            format!(" {}{dash_attr}", stroke_attrs(g.stroke, g.stroke_width))
        };
        let _ = writeln!(
            out,
            r#"<rect x="{gx:.1}" y="{gy:.1}" width="{gw:.1}" height="{gh:.1}" rx="{:.1}" {}{stroke_part}/>"#,
            g.radius,
            fill_attrs(g.fill)
        );
        if !g.hachure_cmds.is_empty() {
            let hc = g.hachure_color.unwrap_or(Rgba::new(100, 116, 139, 41));
            let _ = writeln!(
                out,
                r#"<path d="{}" fill="none" {}/>"#,
                path_cmds_to_svg_d(&g.hachure_cmds),
                stroke_attrs(hc, g.hachure_width)
            );
        }
        if let Some([p1, p2]) = &g.sketch_passes {
            let _ = writeln!(
                out,
                r#"<path d="{}" fill="none" {}{dash_attr}/>"#,
                path_cmds_to_svg_d(p1),
                stroke_attrs(g.stroke, 1.25)
            );
            let _ = writeln!(
                out,
                r#"<path d="{}" fill="none" {} opacity="0.54"{dash_attr}/>"#,
                path_cmds_to_svg_d(p2),
                stroke_attrs(g.stroke, 1.25)
            );
        }
        if let (Some(tr), Some(tc)) = (g.title_bg_rect, g.title_bg_color) {
            let _ = writeln!(
                out,
                r#"<rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" {}/>"#,
                tr.min_x, tr.min_y, tr.width(), tr.height(), fill_attrs(tc)
            );
        }
        emit_text_run(&mut out, &g.title_run);
        out.push_str("</g>\n");
    }

    // 2. Edges
    for e in &scene.edges {
        let op = if e.opacity < 0.999 {
            format!(r#" opacity="{:.2}""#, e.opacity)
        } else {
            String::new()
        };
        let dash_attr = format_dash(&e.dash);
        let _ = writeln!(out, "<g{op}>");
        if let Some([p1, p2]) = &e.sketch_passes {
            let _ = writeln!(
                out,
                r#"<path d="{}" fill="none" {} stroke-linecap="round"{dash_attr}/>"#,
                path_cmds_to_svg_d(p1),
                stroke_attrs(e.stroke, e.stroke_width)
            );
            let _ = writeln!(
                out,
                r#"<path d="{}" fill="none" {} stroke-linecap="round" opacity="0.48"{dash_attr}/>"#,
                path_cmds_to_svg_d(p2),
                stroke_attrs(e.stroke, e.stroke_width)
            );
        } else if !e.path_cmds.is_empty() {
            let _ = writeln!(
                out,
                r#"<path d="{}" fill="none" {} stroke-linecap="round" stroke-linejoin="round"{dash_attr}/>"#,
                path_cmds_to_svg_d(&e.path_cmds),
                stroke_attrs(e.stroke, e.stroke_width)
            );
        }
        emit_marker(&mut out, &e.end_marker, scene.sketch_mode);
        emit_marker(&mut out, &e.start_marker, scene.sketch_mode);
        out.push_str("</g>\n");
    }

    // 2b. Line-jump hop arcs (drawn after all base edge strokes so halos cleanly bridge crossings)
    let bg_hex = hex_str(scene.background);
    for e in &scene.edges {
        if e.jumps.is_empty() {
            continue;
        }
        let gap_w = e.stroke_width + 4.5;
        let arc_stroke = if e.opacity < 0.999 {
            Rgba::new(
                e.stroke.r,
                e.stroke.g,
                e.stroke.b,
                (e.stroke.a as f32 * e.opacity.clamp(0.0, 1.0)).round() as u8,
            )
        } else {
            e.stroke
        };
        let _ = writeln!(out, r#"<g class="topo-edge-jumps">"#);
        for j in &e.jumps {
            let r = j.radius;
            if j.horizontal {
                let _ = writeln!(
                    out,
                    r#"<line x1="{:.1}" y1="{:.1}" x2="{:.1}" y2="{:.1}" stroke="{bg_hex}" stroke-width="{gap_w:.2}" stroke-linecap="butt"/>"#,
                    j.x - r, j.y, j.x + r, j.y
                );
                let _ = writeln!(
                    out,
                    r#"<path d="M{:.1} {:.1} A{r:.1} {r:.1} 0 0 1 {:.1} {:.1}" fill="none" stroke="{bg_hex}" stroke-width="{:.2}" stroke-linecap="round"/>"#,
                    j.x - r, j.y, j.x + r, j.y, e.stroke_width + 3.0
                );
                let _ = writeln!(
                    out,
                    r#"<path d="M{:.1} {:.1} A{r:.1} {r:.1} 0 0 1 {:.1} {:.1}" fill="none" {} stroke-linecap="round"/>"#,
                    j.x - r, j.y, j.x + r, j.y, stroke_attrs(arc_stroke, e.stroke_width)
                );
            } else {
                let _ = writeln!(
                    out,
                    r#"<line x1="{:.1}" y1="{:.1}" x2="{:.1}" y2="{:.1}" stroke="{bg_hex}" stroke-width="{gap_w:.2}" stroke-linecap="butt"/>"#,
                    j.x, j.y - r, j.x, j.y + r
                );
                let _ = writeln!(
                    out,
                    r#"<path d="M{:.1} {:.1} A{r:.1} {r:.1} 0 0 1 {:.1} {:.1}" fill="none" stroke="{bg_hex}" stroke-width="{:.2}" stroke-linecap="round"/>"#,
                    j.x, j.y - r, j.x, j.y + r, e.stroke_width + 3.0
                );
                let _ = writeln!(
                    out,
                    r#"<path d="M{:.1} {:.1} A{r:.1} {r:.1} 0 0 1 {:.1} {:.1}" fill="none" {} stroke-linecap="round"/>"#,
                    j.x, j.y - r, j.x, j.y + r, stroke_attrs(arc_stroke, e.stroke_width)
                );
            }
        }
        out.push_str("</g>\n");
    }

    // 3. Nodes
    for n in &scene.nodes {
        let op = if n.opacity < 0.999 {
            format!(r#" opacity="{:.2}""#, n.opacity)
        } else {
            String::new()
        };
        let nx = n.rect.min_x;
        let ny = n.rect.min_y;
        let nw = n.rect.width();
        let nh = n.rect.height();

        let _ = writeln!(out, "<g{op}>");
        if n.is_deployment && n.bevel_depth > 0.0 {
            let d = n.bevel_depth;
            let bf = n.bevel_fill.unwrap_or(Rgba::new(15, 23, 42, 20));
            let _ = writeln!(
                out,
                r#"<path d="M{nx:.1} {ny:.1} L{:.1} {:.1} L{:.1} {:.1} L{:.1} {:.1} L{:.1} {:.1} L{:.1} {ny:.1} Z" {} {}/>"#,
                nx + d, ny - d,
                nx + nw + d, ny - d,
                nx + nw + d, ny + nh - d,
                nx + nw, ny + nh,
                nx + nw,
                fill_attrs(bf),
                stroke_attrs(n.stroke, 1.1),
            );
        }

        let stroke_part = if n.sketch_passes.is_some() {
            String::new()
        } else {
            format!(" {}", stroke_attrs(n.stroke, n.stroke_width))
        };
        let _ = writeln!(
            out,
            r#"<rect x="{nx:.1}" y="{ny:.1}" width="{nw:.1}" height="{nh:.1}" rx="{:.1}" {}{stroke_part}/>"#,
            n.radius,
            fill_attrs(n.fill)
        );

        if let (Some(hr), Some(ht)) = (n.header_rect, n.header_tint) {
            let _ = writeln!(
                out,
                r#"<rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="{:.1}" {}/>"#,
                hr.min_x + 1.0,
                hr.min_y + 1.0,
                (hr.width() - 2.0).max(0.0),
                (hr.height() - 1.0).max(0.0),
                (n.radius - 1.0).max(0.0),
                fill_attrs(ht)
            );
        }

        if !n.hachure_cmds.is_empty() {
            let hc = n.hachure_color.unwrap_or(Rgba::new(100, 116, 139, 20));
            let _ = writeln!(
                out,
                r#"<path d="{}" fill="none" {}/>"#,
                path_cmds_to_svg_d(&n.hachure_cmds),
                stroke_attrs(hc, n.hachure_width)
            );
        }
        if let Some([p1, p2]) = &n.sketch_passes {
            let _ = writeln!(
                out,
                r#"<path d="{}" fill="none" {}/>"#,
                path_cmds_to_svg_d(p1),
                stroke_attrs(n.stroke, n.stroke_width)
            );
            let _ = writeln!(
                out,
                r#"<path d="{}" fill="none" {} opacity="0.54"/>"#,
                path_cmds_to_svg_d(p2),
                stroke_attrs(n.stroke, n.stroke_width)
            );
        }

        if let (Some(sr), Some(sc)) = (n.stripe_rect, n.stripe_color) {
            let _ = writeln!(
                out,
                r#"<rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="2" {}/>"#,
                sr.min_x, sr.min_y, sr.width(), sr.height(), fill_attrs(sc)
            );
        }

        for &(x0, x1, y, dc) in &n.dividers {
            let _ = writeln!(
                out,
                r#"<line x1="{x0:.1}" y1="{y:.1}" x2="{x1:.1}" y2="{y:.1}" {}/>"#,
                stroke_attrs(dc, 1.0)
            );
        }

        if let Some(icon) = &n.icon {
            if let (Some(wr), Some(wf)) = (icon.well_rect, icon.well_fill) {
                let ws = icon
                    .well_stroke
                    .map(|c| format!(" {}", stroke_attrs(c, icon.well_stroke_width)))
                    .unwrap_or_default();
                let _ = writeln!(
                    out,
                    r#"<rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="{:.1}" {}{ws}/>"#,
                    wr.min_x, wr.min_y, wr.width(), wr.height(), icon.well_radius, fill_attrs(wf)
                );
            }
            let glyph_hex = hex_str(icon.glyph_color);
            let markup = build_icon_svg_markup(
                &icon.key,
                &glyph_hex,
                icon.icon_rect.min_x,
                icon.icon_rect.min_y,
                icon.icon_rect.width(),
            );
            let _ = writeln!(out, "{markup}");
        }

        for run in &n.text_runs {
            emit_text_run(&mut out, run);
        }

        if let Some((px, py, pr, pc)) = n.pinned_dot {
            let _ = writeln!(
                out,
                r#"<circle cx="{px:.1}" cy="{py:.1}" r="{pr:.1}" {}/>"#,
                fill_attrs(pc)
            );
        }
        out.push_str("</g>\n");
    }

    // 4. Edge Labels
    for l in &scene.labels {
        let op = if l.opacity < 0.999 {
            format!(r#" opacity="{:.2}""#, l.opacity)
        } else {
            String::new()
        };
        let _ = writeln!(out, "<g{op}>");
        if let Some(((ax, ay), (lx, ly))) = l.leader_line {
            let _ = writeln!(
                out,
                r#"<line x1="{ax:.1}" y1="{ay:.1}" x2="{lx:.1}" y2="{ly:.1}" {} stroke-dasharray="2 2"/>"#,
                stroke_attrs(l.stroke, 0.9)
            );
        }
        let stroke_part = if l.sketch_passes.is_some() {
            String::new()
        } else {
            format!(" {}", stroke_attrs(l.stroke, 1.0))
        };
        let _ = writeln!(
            out,
            r#"<rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="6" {}{stroke_part}/>"#,
            l.rect.min_x,
            l.rect.min_y,
            l.rect.width(),
            l.rect.height(),
            fill_attrs(l.fill)
        );
        if !l.hachure_cmds.is_empty() {
            let hc = l.hachure_color.unwrap_or(l.stroke);
            let _ = writeln!(
                out,
                r#"<path d="{}" fill="none" {}/>"#,
                path_cmds_to_svg_d(&l.hachure_cmds),
                stroke_attrs(hc, 0.65)
            );
        }
        if let Some([p1, p2]) = &l.sketch_passes {
            let _ = writeln!(
                out,
                r#"<path d="{}" fill="none" {}/>"#,
                path_cmds_to_svg_d(p1),
                stroke_attrs(l.stroke, 1.0)
            );
            let _ = writeln!(
                out,
                r#"<path d="{}" fill="none" {} opacity="0.54"/>"#,
                path_cmds_to_svg_d(p2),
                stroke_attrs(l.stroke, 1.0)
            );
        }
        for run in &l.text_runs {
            emit_text_run(&mut out, run);
        }
        out.push_str("</g>\n");
    }

    // 5. Legend
    if let Some(leg) = &scene.legend {
        let bx = leg.rect.min_x;
        let by = leg.rect.min_y;
        let bw = leg.rect.width();
        let bh = leg.rect.height();
        out.push_str(r#"<g class="topo-legend">"#);
        let stroke_part = if leg.sketch_passes.is_some() {
            String::new()
        } else {
            format!(" {}", stroke_attrs(leg.border, 1.0))
        };
        let _ = writeln!(
            out,
            r#"<rect x="{bx:.1}" y="{by:.1}" width="{bw:.1}" height="{bh:.1}" rx="10" {}{stroke_part}/>"#,
            fill_attrs(leg.fill)
        );
        if let Some([p1, p2]) = &leg.sketch_passes {
            let _ = writeln!(
                out,
                r#"<path d="{}" fill="none" {}/>"#,
                path_cmds_to_svg_d(p1),
                stroke_attrs(leg.border, 1.0)
            );
            let _ = writeln!(
                out,
                r#"<path d="{}" fill="none" {} opacity="0.5"/>"#,
                path_cmds_to_svg_d(p2),
                stroke_attrs(leg.border, 1.0)
            );
        }
        for item in &leg.items {
            match &item.glyph {
                SceneLegendGlyph::Line {
                    line_kind,
                    x,
                    y,
                    len,
                    color,
                } => {
                    let dash = if *line_kind == LegendLineKind::Dashed {
                        r#" stroke-dasharray="4 3""#
                    } else {
                        ""
                    };
                    let col = hex_str(*color);
                    let _ = writeln!(
                        out,
                        r#"<line x1="{x:.1}" y1="{y:.1}" x2="{:.1}" y2="{y:.1}" stroke="{col}" stroke-width="1.6" stroke-linecap="round"{dash}/>"#,
                        x + len
                    );
                    let _ = writeln!(
                        out,
                        r#"<polygon points="1,0 -5,-3 -3.5,0 -5,3" fill="{col}" transform="translate({:.1} {y:.1})"/>"#,
                        x + len
                    );
                    if *line_kind == LegendLineKind::Bidir {
                        let _ = writeln!(
                            out,
                            r#"<polygon points="1,0 -5,-3 -3.5,0 -5,3" fill="{col}" transform="translate({x:.1} {y:.1}) rotate(180)"/>"#
                        );
                    }
                }
                SceneLegendGlyph::ColorDot { cx, cy, r, color } => {
                    let _ = writeln!(
                        out,
                        r#"<circle cx="{cx:.1}" cy="{cy:.1}" r="{r:.1}" {}/>"#,
                        fill_attrs(*color)
                    );
                }
                SceneLegendGlyph::AnchorSwatch { rect, fill, stroke } => {
                    let _ = writeln!(
                        out,
                        r#"<rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="2.5" {} {}/>"#,
                        rect.min_x,
                        rect.min_y,
                        rect.width(),
                        rect.height(),
                        fill_attrs(*fill),
                        stroke_attrs(*stroke, 1.2)
                    );
                }
            }
            emit_text_run(&mut out, &item.text_run);
        }
        out.push_str("</g>\n");
    }

    out.push_str("</svg>");
    out
}
