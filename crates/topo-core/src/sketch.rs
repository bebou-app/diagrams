//! Deterministic hand-drawn sketch geometry generator (exact port of `src/lib/sketch.ts`).
//!
//! Returns structured `Vec<PathCmd>` so raster (`tiny-skia`) and SVG emitters share identical
//! geometry, plus `path_cmds_to_svg_d` for crisp SVG serialization.

use std::fmt::Write as _;

/// Deterministic FNV-1a 32-bit seed hash matching `src/lib/sketch.ts::hashSeed`.
pub fn hash_seed(s: &str) -> u32 {
    let mut h: u32 = 2_166_136_261;
    for cu in s.encode_utf16() {
        h ^= cu as u32;
        h = h.wrapping_mul(16_777_619);
    }
    h
}

/// Deterministic Mulberry32 PRNG matching `src/lib/sketch.ts::makeRng`.
#[derive(Debug, Clone, Copy)]
pub struct Rng {
    state: u32,
}

impl Rng {
    pub fn new(seed: u32) -> Self {
        Self { state: seed }
    }

    #[allow(clippy::should_implement_trait)]
    pub fn next(&mut self) -> f32 {
        self.state = self.state.wrapping_add(0x6d2b_79f5);
        let mut t = (self.state ^ (self.state >> 15)).wrapping_mul(1 | self.state);
        t = (t.wrapping_add((t ^ (t >> 7)).wrapping_mul(61 | t))) ^ t;
        ((t ^ (t >> 14)) as f64 / 4_294_967_296.0) as f32
    }
}

pub fn make_rng(seed: u32) -> Rng {
    Rng::new(seed)
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PathCmd {
    MoveTo(f32, f32),
    LineTo(f32, f32),
    QuadTo(f32, f32, f32, f32),
    CubicTo(f32, f32, f32, f32, f32, f32),
    Close,
}

/// Serialize path commands into an SVG `d` string with 1-decimal precision.
pub fn path_cmds_to_svg_d(cmds: &[PathCmd]) -> String {
    let mut out = String::with_capacity(cmds.len() * 18);
    for (i, cmd) in cmds.iter().enumerate() {
        if i > 0 {
            out.push(' ');
        }
        match *cmd {
            PathCmd::MoveTo(x, y) => {
                let _ = write!(out, "M{x:.1} {y:.1}");
            }
            PathCmd::LineTo(x, y) => {
                let _ = write!(out, "L{x:.1} {y:.1}");
            }
            PathCmd::QuadTo(cx, cy, x, y) => {
                let _ = write!(out, "Q{cx:.1} {cy:.1} {x:.1} {y:.1}");
            }
            PathCmd::CubicTo(c1x, c1y, c2x, c2y, x, y) => {
                let _ = write!(out, "C{c1x:.1} {c1y:.1}, {c2x:.1} {c2y:.1}, {x:.1} {y:.1}");
            }
            PathCmd::Close => out.push('Z'),
        }
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SketchSegment {
    pub x0: f32,
    pub y0: f32,
    pub cx: f32,
    pub cy: f32,
    pub x1: f32,
    pub y1: f32,
}

/// Generate two double-pass organic quadratic strokes for a straight segment.
pub fn sketch_line_strokes(
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    seed: u32,
    roughness: f32,
) -> [SketchSegment; 2] {
    let mut rng = make_rng(seed);
    let dx = x1 - x0;
    let dy = y1 - y0;
    let mut len = dx.hypot(dy);
    if len == 0.0 {
        len = 1.0;
    }
    let nx = -dy / len;
    let ny = dx / len;
    let max_bow = (len * 0.028).min(4.0) * roughness;
    let jit = (len * 0.018).min(1.8) * roughness;

    let mut make_pass = |amp: f32| -> SketchSegment {
        let x0_j = (rng.next() - 0.5) * 2.0 * jit * amp;
        let y0_j = (rng.next() - 0.5) * 2.0 * jit * amp;
        let bow = (rng.next() - 0.5) * 2.0 * max_bow * amp;
        let mid_frac = 0.44 + rng.next() * 0.12;
        let x1_j = (rng.next() - 0.5) * 2.0 * jit * amp;
        let y1_j = (rng.next() - 0.5) * 2.0 * jit * amp;
        SketchSegment {
            x0: x0 + x0_j,
            y0: y0 + y0_j,
            cx: x0 + dx * mid_frac + nx * bow,
            cy: y0 + dy * mid_frac + ny * bow,
            x1: x1 + x1_j,
            y1: y1 + y1_j,
        }
    };

    let p1 = make_pass(1.0);
    let p2 = make_pass(0.75);
    [p1, p2]
}

fn clip_line_to_rect(
    ox: f32,
    oy: f32,
    ux: f32,
    uy: f32,
    rx: f32,
    ry: f32,
    rw: f32,
    rh: f32,
) -> Option<[f32; 4]> {
    let mut t_min = -1e9f32;
    let mut t_max = 1e9f32;

    if ux.abs() < 1e-8 {
        if ox < rx || ox > rx + rw {
            return None;
        }
    } else {
        let t1 = (rx - ox) / ux;
        let t2 = (rx + rw - ox) / ux;
        t_min = t_min.max(t1.min(t2));
        t_max = t_max.min(t1.max(t2));
    }

    if uy.abs() < 1e-8 {
        if oy < ry || oy > ry + rh {
            return None;
        }
    } else {
        let t1 = (ry - oy) / uy;
        let t2 = (ry + rh - oy) / uy;
        t_min = t_min.max(t1.min(t2));
        t_max = t_max.min(t1.max(t2));
    }

    if t_max - t_min < 2.0 {
        return None;
    }
    Some([ox + ux * t_min, oy + uy * t_min, ox + ux * t_max, oy + uy * t_max])
}

/// Generate clipped deterministic diagonal pen hachure commands inside `[x, y, w, h]`.
pub fn sketch_hachure_segments(
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    seed_str: &str,
    spacing: f32,
    angle_deg: f32,
) -> Vec<PathCmd> {
    if w <= 4.0 || h <= 4.0 || spacing <= 1.0 {
        return Vec::new();
    }
    let pad = 2.0;
    let rx = x + pad;
    let ry = y + pad;
    let rw = (w - pad * 2.0).max(2.0);
    let rh = (h - pad * 2.0).max(2.0);

    let rad = angle_deg.to_radians();
    let ux = rad.cos();
    let uy = rad.sin();
    let nx = -uy;
    let ny = ux;

    let cx = rx + rw * 0.5;
    let cy = ry + rh * 0.5;
    let half_diag = rw.hypot(rh) * 0.55;
    let mut rng = make_rng(hash_seed(seed_str));
    let mut cmds = Vec::new();

    let mut d = -half_diag;
    while d <= half_diag {
        let jitter_spacing = (rng.next() - 0.5) * (spacing * 0.22).min(2.2);
        let ox = cx + nx * (d + jitter_spacing);
        let oy = cy + ny * (d + jitter_spacing);
        if let Some([x0, y0, x1, y1]) = clip_line_to_rect(ox, oy, ux, uy, rx, ry, rw, rh) {
            let len = (x1 - x0).hypot(y1 - y0);
            let bow = (rng.next() - 0.5) * (len * 0.025).min(2.4);
            let mx = (x0 + x1) * 0.5 + nx * bow;
            let my = (y0 + y1) * 0.5 + ny * bow;
            cmds.push(PathCmd::MoveTo(x0, y0));
            cmds.push(PathCmd::QuadTo(mx, my, x1, y1));
        }
        d += spacing;
    }

    cmds
}

pub fn sketch_hachure_paths(
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    seed_str: &str,
    spacing: f32,
    angle_deg: f32,
) -> String {
    path_cmds_to_svg_d(&sketch_hachure_segments(x, y, w, h, seed_str, spacing, angle_deg))
}

/// Build deterministic double-pass commands for a sketched rounded rectangle with corner overshoot.
pub fn sketch_rounded_rect_passes(
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    r: f32,
    seed_str: &str,
    roughness: f32,
) -> [Vec<PathCmd>; 2] {
    let rr = r.min(w * 0.45).min(h * 0.45);
    let mut rng = make_rng(hash_seed(seed_str));
    let jit = 1.3 * roughness;
    let overshoot = if roughness >= 1.2 { 2.0 } else { 0.0 };

    let mut build_pass = |amp: f32, with_overshoot: bool| -> Vec<PathCmd> {
        let j = |rng: &mut Rng| (rng.next() - 0.5) * 2.0 * jit * amp;
        let bow = |rng: &mut Rng, len: f32| {
            (rng.next() - 0.5) * (len * 0.022).min(3.2) * roughness * amp
        };

        let tlx = x + rr + j(&mut rng);
        let tly = y + j(&mut rng);
        let trx = x + w - rr + j(&mut rng);
        let try_ = y + j(&mut rng);
        let rtx = x + w + j(&mut rng);
        let rty = y + rr + j(&mut rng);
        let rbx = x + w + j(&mut rng);
        let rby = y + h - rr + j(&mut rng);
        let brx = x + w - rr + j(&mut rng);
        let bry = y + h + j(&mut rng);
        let blx = x + rr + j(&mut rng);
        let bly = y + h + j(&mut rng);
        let lbx = x + j(&mut rng);
        let lby = y + h - rr + j(&mut rng);
        let ltx = x + j(&mut rng);
        let lty = y + rr + j(&mut rng);

        let ov = if with_overshoot { overshoot } else { 0.0 };
        let top_bow = bow(&mut rng, w);
        let c_tr_x = x + w + j(&mut rng);
        let c_tr_y = y + j(&mut rng);
        let right_bow = bow(&mut rng, h);
        let c_br_x = x + w + j(&mut rng);
        let c_br_y = y + h + j(&mut rng);
        let bot_bow = bow(&mut rng, w);
        let c_bl_x = x + j(&mut rng);
        let c_bl_y = y + h + j(&mut rng);
        let left_bow = bow(&mut rng, h);
        let c_tl_x = x + j(&mut rng);
        let c_tl_y = y + j(&mut rng);
        vec![
            PathCmd::MoveTo(tlx - ov * 0.6, tly),
            PathCmd::QuadTo((tlx + trx) * 0.5, y + top_bow, trx + ov, try_),
            PathCmd::MoveTo(trx, try_),
            PathCmd::QuadTo(c_tr_x, c_tr_y, rtx, rty),
            PathCmd::QuadTo(x + w + right_bow, (rty + rby) * 0.5, rbx, rby + ov),
            PathCmd::MoveTo(rbx, rby),
            PathCmd::QuadTo(c_br_x, c_br_y, brx, bry),
            PathCmd::QuadTo((brx + blx) * 0.5, y + h + bot_bow, blx - ov, bly),
            PathCmd::MoveTo(blx, bly),
            PathCmd::QuadTo(c_bl_x, c_bl_y, lbx, lby),
            PathCmd::QuadTo(x + left_bow, (lby + lty) * 0.5, ltx, lty - ov),
            PathCmd::MoveTo(ltx, lty),
            PathCmd::QuadTo(c_tl_x, c_tl_y, tlx, tly),
        ]
    };

    let p1 = build_pass(1.0, true);
    let p2 = build_pass(0.72, false);
    [p1, p2]
}

pub fn sketch_rounded_rect_path(
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    r: f32,
    seed_str: &str,
    roughness: f32,
) -> [String; 2] {
    let [p1, p2] = sketch_rounded_rect_passes(x, y, w, h, r, seed_str, roughness);
    [path_cmds_to_svg_d(&p1), path_cmds_to_svg_d(&p2)]
}

/// Build deterministic double-pass commands along an orthogonal or curved edge's points.
pub fn sketch_edge_passes(
    is_ortho: bool,
    pts: &[(f32, f32)],
    seed_str: &str,
    roughness: f32,
) -> [Vec<PathCmd>; 2] {
    let seed = hash_seed(seed_str);
    if is_ortho {
        let mut pass1 = Vec::new();
        let mut pass2 = Vec::new();
        if pts.len() >= 2 {
            for i in 0..(pts.len() - 1) {
                let [a, b] = sketch_line_strokes(
                    pts[i].0,
                    pts[i].1,
                    pts[i + 1].0,
                    pts[i + 1].1,
                    seed.wrapping_add((i as u32).wrapping_mul(31)),
                    roughness,
                );
                pass1.push(PathCmd::MoveTo(a.x0, a.y0));
                pass1.push(PathCmd::QuadTo(a.cx, a.cy, a.x1, a.y1));
                pass2.push(PathCmd::MoveTo(b.x0, b.y0));
                pass2.push(PathCmd::QuadTo(b.cx, b.cy, b.x1, b.y1));
            }
        }
        return [pass1, pass2];
    }

    let mut rng = make_rng(seed);
    let mut make_cubic_pass = |amp: f32| -> Vec<PathCmd> {
        if pts.len() < 4 {
            return Vec::new();
        }
        let mut j = || (rng.next() - 0.5) * 3.4 * roughness * amp;
        let mx = pts[0].0 + j() * 0.35;
        let my = pts[0].1 + j() * 0.35;
        let mut cmds = vec![PathCmd::MoveTo(mx, my)];
        let mut i = 1;
        while i + 2 < pts.len() {
            let c1 = pts[i];
            let c2 = pts[i + 1];
            let p3 = pts[i + 2];
            let end_scale = if i + 3 >= pts.len() { 0.3 } else { 0.65 };
            let c1x = c1.0 + j();
            let c1y = c1.1 + j();
            let c2x = c2.0 + j();
            let c2y = c2.1 + j();
            let p3x = p3.0 + j() * end_scale;
            let p3y = p3.1 + j() * end_scale;
            cmds.push(PathCmd::CubicTo(c1x, c1y, c2x, c2y, p3x, p3y));
            i += 3;
        }
        cmds
    };

    let p1 = make_cubic_pass(1.0);
    let p2 = make_cubic_pass(0.68);
    [p1, p2]
}

pub fn sketch_edge_paths(
    is_ortho: bool,
    pts: &[(f32, f32)],
    seed_str: &str,
    roughness: f32,
) -> [String; 2] {
    let [p1, p2] = sketch_edge_passes(is_ortho, pts, seed_str, roughness);
    [path_cmds_to_svg_d(&p1), path_cmds_to_svg_d(&p2)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sketch_outputs_are_deterministic_per_seed() {
        let a = sketch_rounded_rect_path(10.0, 20.0, 160.0, 54.0, 12.0, "node:api", 1.65);
        let b = sketch_rounded_rect_path(10.0, 20.0, 160.0, 54.0, 12.0, "node:api", 1.65);
        assert_eq!(a, b);
        assert!(a[0].starts_with('M'));

        let pts = [(0.0, 0.0), (50.0, 0.0), (50.0, 80.0)];
        let e1 = sketch_edge_paths(true, &pts, "edge:0", 1.55);
        let e2 = sketch_edge_paths(true, &pts, "edge:0", 1.55);
        assert_eq!(e1, e2);

        let cpts = [(0.0, 0.0), (20.0, -30.0), (80.0, 30.0), (100.0, 0.0)];
        let c1 = sketch_edge_passes(false, &cpts, "edge:cubic", 1.55);
        let c2 = sketch_edge_passes(false, &cpts, "edge:cubic", 1.55);
        assert_eq!(c1, c2);
        assert!(matches!(c1[0][1], PathCmd::CubicTo(..)));

        let h1 = sketch_hachure_paths(0.0, 0.0, 160.0, 54.0, "hach:api", 10.0, 42.0);
        let h2 = sketch_hachure_paths(0.0, 0.0, 160.0, 54.0, "hach:api", 10.0, 42.0);
        assert_eq!(h1, h2);
        assert!(h1.contains('M'));
    }
}
