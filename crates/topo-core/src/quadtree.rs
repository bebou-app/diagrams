//! Flat arena Barnes-Hut 2D quadtree for O(N log N) electrical repulsion.
//!
//! Uses softened Plummer-style repulsion `r / (r^2 + SOFT2)^(3/2)` matching the
//! exact pairwise path seamlessly, handles coincident bodies via deterministic
//! micro-jitter, and reuses its backing `Vec<Cell>` across frames.

use crate::ir::mix_signed;

pub const SOFTENING_SQ: f32 = 900.0;

#[derive(Debug, Clone, Copy)]
struct Cell {
    cx: f32,
    cy: f32,
    half: f32,
    mass: f32,
    com_x: f32,
    com_y: f32,
    body: i32,          // -1 = empty, >=0 = leaf index, -2 = internal node, -3 = coincident cluster
    children: [i32; 4], // NW, NE, SW, SE
}

impl Cell {
    fn new(cx: f32, cy: f32, half: f32) -> Self {
        Self {
            cx,
            cy,
            half,
            mass: 0.0,
            com_x: 0.0,
            com_y: 0.0,
            body: -1,
            children: [-1; 4],
        }
    }

    #[inline]
    fn quadrant(&self, x: f32, y: f32) -> usize {
        let east = usize::from(x >= self.cx);
        let south = usize::from(y >= self.cy);
        (south << 1) | east
    }
}

#[derive(Debug, Clone)]
pub struct QuadTree {
    cells: Vec<Cell>,
}

impl QuadTree {
    pub fn new() -> Self {
        Self {
            cells: Vec::with_capacity(256),
        }
    }

    pub fn build(&mut self, xs: &[f32], ys: &[f32], masses: &[f32]) {
        self.cells.clear();
        if xs.is_empty() {
            return;
        }
        let mut min_x = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        for i in 0..xs.len() {
            min_x = min_x.min(xs[i]);
            max_x = max_x.max(xs[i]);
            min_y = min_y.min(ys[i]);
            max_y = max_y.max(ys[i]);
        }
        let cx = (min_x + max_x) * 0.5;
        let cy = (min_y + max_y) * 0.5;
        let half = ((max_x - min_x).max(max_y - min_y) * 0.5 + 32.0).max(64.0);
        self.cells.push(Cell::new(cx, cy, half));

        for i in 0..xs.len() {
            self.insert(0, i as i32, xs[i], ys[i], masses[i], xs, ys, masses, 0);
        }

        for c in &mut self.cells {
            if c.mass > 0.0 {
                c.com_x /= c.mass;
                c.com_y /= c.mass;
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn insert(
        &mut self,
        cell_idx: usize,
        body: i32,
        x: f32,
        y: f32,
        m: f32,
        xs: &[f32],
        ys: &[f32],
        masses: &[f32],
        depth: usize,
    ) {
        self.cells[cell_idx].mass += m;
        self.cells[cell_idx].com_x += x * m;
        self.cells[cell_idx].com_y += y * m;

        let cur_body = self.cells[cell_idx].body;
        if cur_body == -1 {
            self.cells[cell_idx].body = body;
            return;
        }

        // Guard against coincident points: mark as multi-body cluster (-3) so both bodies still feel repulsion
        if depth >= 16 || cur_body == -3 {
            self.cells[cell_idx].body = -3;
            return;
        }

        if cur_body >= 0 {
            let old = cur_body as usize;
            if (xs[old] - x).abs() < 0.05 && (ys[old] - y).abs() < 0.05 {
                self.cells[cell_idx].body = -3;
                return;
            }
            self.cells[cell_idx].body = -2;
            let q = self.cells[cell_idx].quadrant(xs[old], ys[old]);
            let child = self.ensure_child(cell_idx, q);
            self.insert(child, cur_body, xs[old], ys[old], masses[old], xs, ys, masses, depth + 1);
        }

        let q = self.cells[cell_idx].quadrant(x, y);
        let child = self.ensure_child(cell_idx, q);
        self.insert(child, body, x, y, m, xs, ys, masses, depth + 1);
    }

    fn ensure_child(&mut self, parent: usize, q: usize) -> usize {
        let existing = self.cells[parent].children[q];
        if existing >= 0 {
            return existing as usize;
        }
        let p = self.cells[parent];
        let h = p.half * 0.5;
        let ox = if (q & 1) != 0 { h } else { -h };
        let oy = if (q & 2) != 0 { h } else { -h };
        let idx = self.cells.len();
        self.cells.push(Cell::new(p.cx + ox, p.cy + oy, h));
        self.cells[parent].children[q] = idx as i32;
        idx
    }

    /// Accumulate softened electrical repulsion on node `idx` at `(x, y)`.
    pub fn accumulate_repulsion(
        &self,
        idx: i32,
        x: f32,
        y: f32,
        strength: f32,
        theta: f32,
        out_fx: &mut f32,
        out_fy: &mut f32,
    ) {
        if self.cells.is_empty() {
            return;
        }
        let mut stack = [0usize; 64];
        let mut sp = 1usize;
        stack[0] = 0;

        while sp > 0 {
            sp -= 1;
            let ci = stack[sp];
            let c = self.cells[ci];
            if c.mass <= 0.0 || c.body == idx {
                continue;
            }
            let mut dx = x - c.com_x;
            let mut dy = y - c.com_y;
            let mut r2 = dx * dx + dy * dy;

            if c.body == -3 && r2 < 4.0 {
                // Deterministic symmetry-breaking impulse for coincident nodes
                dx = mix_signed(idx as u32, ci as u32, 1) * 16.0;
                dy = mix_signed(idx as u32, ci as u32, 2) * 16.0;
                r2 = dx * dx + dy * dy;
            }

            let dist2 = r2 + SOFTENING_SQ;
            let dist = dist2.sqrt();

            if c.body >= 0 || c.body == -3 || (c.half * 2.0) / dist < theta {
                let eff_mass = if c.body == -3 { (c.mass - 1.0).max(1.0) } else { c.mass };
                let f = (strength * eff_mass) / (dist2 * dist);
                *out_fx += dx * f;
                *out_fy += dy * f;
            } else {
                for ch in c.children {
                    if ch >= 0 && sp < stack.len() {
                        stack[sp] = ch as usize;
                        sp += 1;
                    }
                }
            }
        }
    }
}
