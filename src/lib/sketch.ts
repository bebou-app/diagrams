/**
 * Deterministic hand-drawn Excalidraw-grade sketch geometry generator for both Canvas 2D and SVG export.
 *
 * Uses FNV-1a seeded PRNG per element id so sketch strokes stay rock-solid with zero
 * boiling/jitter at 120 FPS while remaining authentic across live drags and SVG exports.
 */

const MAX_PATH2D_CACHE = 2000;
const path2DCache = new Map<string, Path2D>();

const q = (v: number): number => Math.round(v * 2);

/** Bounded Path2D cache keyed by seed and quantized geometry for 120 FPS Canvas Sketch Mode. */
export function getCachedPath2D(key: string, buildFn: () => string): Path2D | null {
  if (typeof Path2D === 'undefined') return null;
  const hit = path2DCache.get(key);
  if (hit) return hit;
  const d = buildFn();
  if (!d) return null;
  if (path2DCache.size >= MAX_PATH2D_CACHE) {
    path2DCache.clear();
  }
  const path = new Path2D(d);
  path2DCache.set(key, path);
  return path;
}

export function hashSeed(s: string): number {
  let h = 2166136261 >>> 0;
  for (let i = 0; i < s.length; i++) {
    h ^= s.charCodeAt(i);
    h = Math.imul(h, 16777619) >>> 0;
  }
  return h >>> 0;
}

export function makeRng(seed: number): () => number {
  let a = seed >>> 0;
  return () => {
    a = (a + 0x6d2b79f5) | 0;
    let t = Math.imul(a ^ (a >>> 15), 1 | a);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

export interface SketchSegment {
  x0: number;
  y0: number;
  cx: number;
  cy: number;
  x1: number;
  y1: number;
}

/** Generate two double-pass organic quadratic strokes for a straight segment. */
export function sketchLineStrokes(
  x0: number,
  y0: number,
  x1: number,
  y1: number,
  seed: number,
  roughness = 1.65
): [SketchSegment, SketchSegment] {
  const rng = makeRng(seed);
  const dx = x1 - x0;
  const dy = y1 - y0;
  const len = Math.hypot(dx, dy) || 1;
  const nx = -dy / len;
  const ny = dx / len;
  const maxBow = Math.min(4.0, len * 0.028) * roughness;
  const jit = Math.min(1.8, len * 0.018) * roughness;

  const makePass = (amp: number): SketchSegment => {
    const j = () => (rng() - 0.5) * 2 * jit * amp;
    const bow = (rng() - 0.5) * 2 * maxBow * amp;
    const midFrac = 0.44 + rng() * 0.12;
    return {
      x0: x0 + j(),
      y0: y0 + j(),
      cx: x0 + dx * midFrac + nx * bow,
      cy: y0 + dy * midFrac + ny * bow,
      x1: x1 + j(),
      y1: y1 + j(),
    };
  };

  return [makePass(1.0), makePass(0.75)];
}

/** Clip an infinite line passing through `(ox, oy)` with unit direction `(ux, uy)` against `[rx, rx+rw] x [ry, ry+rh]`. */
function clipLineToRect(
  ox: number,
  oy: number,
  ux: number,
  uy: number,
  rx: number,
  ry: number,
  rw: number,
  rh: number
): [number, number, number, number] | null {
  let tMin = -1e9;
  let tMax = 1e9;

  if (Math.abs(ux) < 1e-8) {
    if (ox < rx || ox > rx + rw) return null;
  } else {
    const t1 = (rx - ox) / ux;
    const t2 = (rx + rw - ox) / ux;
    tMin = Math.max(tMin, Math.min(t1, t2));
    tMax = Math.min(tMax, Math.max(t1, t2));
  }

  if (Math.abs(uy) < 1e-8) {
    if (oy < ry || oy > ry + rh) return null;
  } else {
    const t1 = (ry - oy) / uy;
    const t2 = (ry + rh - oy) / uy;
    tMin = Math.max(tMin, Math.min(t1, t2));
    tMax = Math.min(tMax, Math.max(t1, t2));
  }

  if (tMax - tMin < 2) return null;
  return [ox + ux * tMin, oy + uy * tMin, ox + ux * tMax, oy + uy * tMax];
}

/**
 * Generate clipped deterministic diagonal pen hachure SVG `d` strings inside `[x, y, w, h]`.
 * Returns a single combined SVG path string for crisp, fast Canvas `Path2D` & SVG rendering.
 */
export function sketchHachurePaths(
  x: number,
  y: number,
  w: number,
  h: number,
  seedStr: string,
  spacing = 10,
  angleDeg = 42
): string {
  if (w <= 4 || h <= 4 || spacing <= 1) return '';
  const pad = 2;
  const rx = x + pad;
  const ry = y + pad;
  const rw = Math.max(2, w - pad * 2);
  const rh = Math.max(2, h - pad * 2);

  const rad = (angleDeg * Math.PI) / 180;
  const ux = Math.cos(rad);
  const uy = Math.sin(rad);
  // Normal perpendicular to stroke direction
  const nx = -uy;
  const ny = ux;

  const cx = rx + rw * 0.5;
  const cy = ry + rh * 0.5;
  const halfDiag = Math.hypot(rw, rh) * 0.55;
  const rng = makeRng(hashSeed(seedStr));
  const f = (n: number) => n.toFixed(1);
  const parts: string[] = [];

  for (let d = -halfDiag; d <= halfDiag; d += spacing) {
    const jitterSpacing = (rng() - 0.5) * Math.min(2.2, spacing * 0.22);
    const ox = cx + nx * (d + jitterSpacing);
    const oy = cy + ny * (d + jitterSpacing);
    const seg = clipLineToRect(ox, oy, ux, uy, rx, ry, rw, rh);
    if (!seg) continue;
    const [x0, y0, x1, y1] = seg;
    const len = Math.hypot(x1 - x0, y1 - y0);
    const bow = (rng() - 0.5) * Math.min(2.4, len * 0.025);
    const mx = (x0 + x1) * 0.5 + nx * bow;
    const my = (y0 + y1) * 0.5 + ny * bow;
    parts.push(`M${f(x0)} ${f(y0)} Q${f(mx)} ${f(my)} ${f(x1)} ${f(y1)}`);
  }

  return parts.join(' ');
}

/** Build deterministic SVG `d` strings for a sketched rounded rectangle (2 expressive passes + slight corner overshoot). */
export function sketchRoundedRectPath(
  x: number,
  y: number,
  w: number,
  h: number,
  r: number,
  seedStr: string,
  roughness = 1.65
): [string, string] {
  const rr = Math.min(r, w * 0.45, h * 0.45);
  const seed = hashSeed(seedStr);
  const rng = makeRng(seed);
  const jit = 1.3 * roughness;
  const overshoot = roughness >= 1.2 ? 2.0 : 0;

  const buildPass = (amp: number, withOvershoot: boolean): string => {
    const j = () => (rng() - 0.5) * 2 * jit * amp;
    const bow = (len: number) => (rng() - 0.5) * Math.min(3.2, len * 0.022) * roughness * amp;

    const tlx = x + rr + j(), tly = y + j();
    const trx = x + w - rr + j(), try_ = y + j();
    const rtx = x + w + j(), rty = y + rr + j();
    const rbx = x + w + j(), rby = y + h - rr + j();
    const brx = x + w - rr + j(), bry = y + h + j();
    const blx = x + rr + j(), bly = y + h + j();
    const lbx = x + j(), lby = y + h - rr + j();
    const ltx = x + j(), lty = y + rr + j();

    const f = (n: number) => n.toFixed(1);
    const cmds = [
      `M${f(tlx - (withOvershoot ? overshoot * 0.6 : 0))} ${f(tly)}`,
      `Q${f((tlx + trx) / 2)} ${f(y + bow(w))} ${f(trx + (withOvershoot ? overshoot : 0))} ${f(try_)}`,
      `M${f(trx)} ${f(try_)}`,
      `Q${f(x + w + j())} ${f(y + j())} ${f(rtx)} ${f(rty)}`,
      `Q${f(x + w + bow(h))} ${f((rty + rby) / 2)} ${f(rbx)} ${f(rby + (withOvershoot ? overshoot : 0))}`,
      `M${f(rbx)} ${f(rby)}`,
      `Q${f(x + w + j())} ${f(y + h + j())} ${f(brx)} ${f(bry)}`,
      `Q${f((brx + blx) / 2)} ${f(y + h + bow(w))} ${f(blx - (withOvershoot ? overshoot : 0))} ${f(bly)}`,
      `M${f(blx)} ${f(bly)}`,
      `Q${f(x + j())} ${f(y + h + j())} ${f(lbx)} ${f(lby)}`,
      `Q${f(x + bow(h))} ${f((lby + lty) / 2)} ${f(ltx)} ${f(lty - (withOvershoot ? overshoot : 0))}`,
      `M${f(ltx)} ${f(lty)}`,
      `Q${f(x + j())} ${f(y + j())} ${f(tlx)} ${f(tly)}`,
    ];
    return cmds.join(' ');
  };

  return [buildPass(1.0, true), buildPass(0.72, false)];
}

export function getSketchHachurePath2D(
  x: number,
  y: number,
  w: number,
  h: number,
  seedStr: string,
  spacing = 10,
  angleDeg = 42
): Path2D | null {
  const key = `hach:${seedStr}:${q(x)}:${q(y)}:${q(w)}:${q(h)}:${q(spacing)}:${q(angleDeg)}`;
  return getCachedPath2D(key, () => sketchHachurePaths(x, y, w, h, seedStr, spacing, angleDeg));
}

export function getSketchRoundedRectPath2D(
  x: number,
  y: number,
  w: number,
  h: number,
  r: number,
  seedStr: string,
  roughness = 1.65
): [Path2D | null, Path2D | null] {
  const baseKey = `rr:${seedStr}:${q(x)}:${q(y)}:${q(w)}:${q(h)}:${q(r)}:${q(roughness)}`;
  const k1 = `${baseKey}:1`;
  const k2 = `${baseKey}:2`;
  const hit1 = path2DCache.get(k1);
  const hit2 = path2DCache.get(k2);
  if (hit1 && hit2) return [hit1, hit2];
  const [d1, d2] = sketchRoundedRectPath(x, y, w, h, r, seedStr, roughness);
  return [getCachedPath2D(k1, () => d1), getCachedPath2D(k2, () => d2)];
}

/** Draw a sketched rounded rectangle onto Canvas 2D using cached `Path2D` (same path as SVG). */
export function drawSketchRoundedRect(
  ctx: CanvasRenderingContext2D,
  x: number,
  y: number,
  w: number,
  h: number,
  r: number,
  seedStr: string,
  roughness = 1.65
): void {
  const [p1, p2] = getSketchRoundedRectPath2D(x, y, w, h, r, seedStr, roughness);
  if (p1) ctx.stroke(p1);
  if (p2) {
    const prevAlpha = ctx.globalAlpha;
    ctx.globalAlpha = prevAlpha * 0.56;
    ctx.stroke(p2);
    ctx.globalAlpha = prevAlpha;
  }
}

export function getSketchEdgePath2D(
  isOrtho: boolean,
  pts: Array<[number, number]>,
  seedStr: string,
  roughness = 1.55
): [Path2D | null, Path2D | null] {
  let ptKey = '';
  for (let i = 0; i < pts.length; i++) {
    ptKey += `${i > 0 ? ';' : ''}${q(pts[i][0])},${q(pts[i][1])}`;
  }
  const baseKey = `edge:${seedStr}:${isOrtho ? 1 : 0}:${q(roughness)}:${ptKey}`;
  const k1 = `${baseKey}:1`;
  const k2 = `${baseKey}:2`;
  const hit1 = path2DCache.get(k1);
  const hit2 = path2DCache.get(k2);
  if (hit1 && hit2) return [hit1, hit2];
  const [d1, d2] = sketchEdgePaths(isOrtho, pts, seedStr, roughness);
  return [getCachedPath2D(k1, () => d1), getCachedPath2D(k2, () => d2)];
}

/** Build deterministic sketch SVG path(s) along an orthogonal or curved edge's points. */
export function sketchEdgePaths(
  isOrtho: boolean,
  pts: Array<[number, number]>,
  seedStr: string,
  roughness = 1.55
): [string, string] {
  const seed = hashSeed(seedStr);
  const f = (n: number) => n.toFixed(1);

  if (isOrtho) {
    const pass1: string[] = [];
    const pass2: string[] = [];
    for (let i = 0; i < pts.length - 1; i++) {
      const [a, b] = sketchLineStrokes(
        pts[i][0],
        pts[i][1],
        pts[i + 1][0],
        pts[i + 1][1],
        seed + i * 31,
        roughness
      );
      pass1.push(`M${f(a.x0)} ${f(a.y0)} Q${f(a.cx)} ${f(a.cy)} ${f(a.x1)} ${f(a.y1)}`);
      pass2.push(`M${f(b.x0)} ${f(b.y0)} Q${f(b.cx)} ${f(b.cy)} ${f(b.x1)} ${f(b.y1)}`);
    }
    return [pass1.join(' '), pass2.join(' ')];
  }

  // Cubic Bézier chain: perturb control points deterministically across two passes
  const rng = makeRng(seed);
  const makeCubicPass = (amp: number): string => {
    if (pts.length < 4) return '';
    const j = () => (rng() - 0.5) * 3.4 * roughness * amp;
    const cmds = [`M${f(pts[0][0] + j() * 0.35)} ${f(pts[0][1] + j() * 0.35)}`];
    for (let i = 1; i + 2 < pts.length; i += 3) {
      const c1 = pts[i];
      const c2 = pts[i + 1];
      const p3 = pts[i + 2];
      const endScale = i + 3 >= pts.length ? 0.3 : 0.65;
      cmds.push(
        `C${f(c1[0] + j())} ${f(c1[1] + j())}, ${f(c2[0] + j())} ${f(c2[1] + j())}, ${f(p3[0] + j() * endScale)} ${f(p3[1] + j() * endScale)}`
      );
    }
    return cmds.join(' ');
  };

  return [makeCubicPass(1.0), makeCubicPass(0.68)];
}
