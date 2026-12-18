/**
 * HiDPI 120 FPS Canvas 2D renderer for Diagrams.
 *
 * Consumes flat typed-array geometry directly from the Rust/WASM engine,
 * supporting Swiss Tech / Bento / Blueprint / Paper / Dark Ops themes,
 * dynamic class colors & user overrides, UML Class / Component / Deployment
 * shapes & relationship markers, official multi-color icons, and Sketch Mode.
 */
import {
  getIconImage,
  getProviderStyle,
  iconSubLabel,
  isOfficialIcon,
  resolveNodeIconKey,
} from './icons';
import {
  SKETCH_FONT_FAMILY,
  buildClassPalette,
  isAnchorClass,
  isMutedClass,
  pickReadableTextColor,
  semanticColor,
} from './semantics';
import {
  drawSketchRoundedRect,
  getSketchEdgePath2D,
  getSketchHachurePath2D,
  sketchLineStrokes,
} from './sketch';
import { THEMES, type DiagramTheme } from './themes';
import type {
  Camera,
  EdgeMarker,
  EdgeMeta,
  FrameGeometry,
  GraphMetadata,
  NodeMeta,
  RenderOptions,
} from './types';

function fitText(ctx: CanvasRenderingContext2D, text: string, maxW: number): string {
  if (maxW <= 8) return '';
  if (ctx.measureText(text).width <= maxW) return text;
  const ell = '…';
  let lo = 0;
  let hi = text.length;
  while (lo < hi) {
    const mid = (lo + hi + 1) >> 1;
    if (ctx.measureText(text.slice(0, mid) + ell).width <= maxW) lo = mid;
    else hi = mid - 1;
  }
  return text.slice(0, lo) + ell;
}

function roundRectPath(
  ctx: CanvasRenderingContext2D,
  x: number,
  y: number,
  w: number,
  h: number,
  r: number
): void {
  const rr = Math.min(r, w * 0.5, h * 0.5);
  ctx.beginPath();
  ctx.moveTo(x + rr, y);
  ctx.arcTo(x + w, y, x + w, y + h, rr);
  ctx.arcTo(x + w, y + h, x, y + h, rr);
  ctx.arcTo(x, y + h, x, y, rr);
  ctx.arcTo(x, y, x + w, y, rr);
  ctx.closePath();
}

function extractEdgePoints(
  points: Float32Array,
  offset: number,
  count: number
): Array<[number, number]> {
  const out: Array<[number, number]> = new Array(count);
  const base = offset * 2;
  for (let i = 0; i < count; i++) {
    out[i] = [points[base + i * 2], points[base + i * 2 + 1]];
  }
  return out;
}

function resolveEdgeMarkers(em: EdgeMeta): [EdgeMarker, EdgeMarker] {
  if (em.startMarker !== undefined || em.endMarker !== undefined) {
    return [em.startMarker ?? 'none', em.endMarker ?? 'none'];
  }
  if (em.undirected) return ['none', 'none'];
  if (em.bidirectional) return ['arrow', 'arrow'];
  return ['none', 'arrow'];
}

function drawEdgeMarker(
  ctx: CanvasRenderingContext2D,
  marker: EdgeMarker,
  x: number,
  y: number,
  angle: number,
  size: number,
  color: string,
  fillBg: string,
  sketch: boolean,
  seed: number
): void {
  if (marker === 'none') return;
  ctx.save();
  ctx.translate(x, y);
  ctx.rotate(angle);

  if (marker === 'hollow-triangle') {
    const len = size * 1.25;
    const half = size * 0.68;
    ctx.fillStyle = fillBg;
    ctx.strokeStyle = color;
    ctx.lineWidth = 1.65;
    ctx.lineJoin = 'round';
    ctx.beginPath();
    ctx.moveTo(1, 0);
    ctx.lineTo(-len, -half);
    ctx.lineTo(-len, half);
    ctx.closePath();
    ctx.fill();
    ctx.stroke();
    ctx.restore();
    return;
  }

  if (marker === 'filled-diamond' || marker === 'hollow-diamond') {
    const len = size * 1.45;
    const half = size * 0.56;
    ctx.fillStyle = marker === 'filled-diamond' ? color : fillBg;
    ctx.strokeStyle = color;
    ctx.lineWidth = 1.55;
    ctx.lineJoin = 'round';
    ctx.beginPath();
    ctx.moveTo(1, 0);
    ctx.lineTo(-len * 0.5, -half);
    ctx.lineTo(-len, 0);
    ctx.lineTo(-len * 0.5, half);
    ctx.closePath();
    ctx.fill();
    ctx.stroke();
    ctx.restore();
    return;
  }

  // Standard arrow
  if (sketch) {
    ctx.strokeStyle = color;
    ctx.lineWidth = 1.75;
    ctx.lineCap = 'round';
    const [a1] = sketchLineStrokes(-size, -size * 0.58, 0.5, 0, seed, 1.35);
    const [a2] = sketchLineStrokes(-size, size * 0.58, 0.5, 0, seed + 17, 1.35);
    ctx.beginPath();
    ctx.moveTo(a1.x0, a1.y0);
    ctx.quadraticCurveTo(a1.cx, a1.cy, a1.x1, a1.y1);
    ctx.moveTo(a2.x0, a2.y0);
    ctx.quadraticCurveTo(a2.cx, a2.cy, a2.x1, a2.y1);
    ctx.stroke();
  } else {
    ctx.fillStyle = color;
    ctx.beginPath();
    ctx.moveTo(1, 0);
    ctx.lineTo(-size, -size * 0.52);
    ctx.lineTo(-size * 0.72, 0);
    ctx.lineTo(-size, size * 0.52);
    ctx.closePath();
    ctx.fill();
  }
  ctx.restore();
}

function traceOrthoPath(ctx: CanvasRenderingContext2D, pts: Array<[number, number]>): void {
  ctx.beginPath();
  ctx.moveTo(pts[0][0], pts[0][1]);
  for (let i = 1; i < pts.length - 1; i++) {
    const prev = pts[i - 1];
    const cur = pts[i];
    const next = pts[i + 1];
    const d1 = Math.hypot(cur[0] - prev[0], cur[1] - prev[1]);
    const d2 = Math.hypot(next[0] - cur[0], next[1] - cur[1]);
    const r = Math.min(10, d1 * 0.45, d2 * 0.45);
    ctx.arcTo(cur[0], cur[1], next[0], next[1], r);
  }
  const last = pts[pts.length - 1];
  ctx.lineTo(last[0], last[1]);
}

function traceCubicPath(ctx: CanvasRenderingContext2D, pts: Array<[number, number]>): void {
  ctx.beginPath();
  ctx.moveTo(pts[0][0], pts[0][1]);
  for (let i = 1; i + 2 < pts.length; i += 3) {
    ctx.bezierCurveTo(
      pts[i][0],
      pts[i][1],
      pts[i + 1][0],
      pts[i + 1][1],
      pts[i + 2][0],
      pts[i + 2][1]
    );
  }
}

export function renderDiagram(
  ctx: CanvasRenderingContext2D,
  width: number,
  height: number,
  cam: Camera,
  meta: GraphMetadata,
  geom: FrameGeometry,
  opts: RenderOptions
): void {
  const theme = THEMES[opts.themeId];
  const classColors =
    opts.classColors ?? buildClassPalette(meta, theme, opts.classOverrides).colorByKey;
  ctx.save();

  // Active theme background
  ctx.fillStyle = theme.canvasBg;
  ctx.fillRect(0, 0, width, height);

  // Crisp screen-space grid from the active theme
  if (opts.showGrid) {
    const step = 28 * cam.zoom;
    if (step > 8) {
      const ox = (((width * 0.5 - cam.x * cam.zoom) % step) + step) % step;
      const oy = (((height * 0.5 - cam.y * cam.zoom) % step) + step) % step;
      if (theme.gridType === 'lines') {
        ctx.strokeStyle = theme.gridColor;
        ctx.lineWidth = 0.75;
        ctx.beginPath();
        for (let x = ox; x < width; x += step) {
          ctx.moveTo(x, 0);
          ctx.lineTo(x, height);
        }
        for (let y = oy; y < height; y += step) {
          ctx.moveTo(0, y);
          ctx.lineTo(width, y);
        }
        ctx.stroke();
      } else {
        ctx.fillStyle = theme.gridColor;
        for (let x = ox; x < width; x += step) {
          for (let y = oy; y < height; y += step) {
            ctx.fillRect(x - 0.85, y - 0.85, 1.7, 1.7);
          }
        }
      }
    }
  }

  // Camera transform
  ctx.translate(width * 0.5, height * 0.5);
  ctx.scale(cam.zoom, cam.zoom);
  ctx.translate(-cam.x, -cam.y);

  // 1. Groups (outer-to-inner so nested clusters stack cleanly)
  const groupIndices = meta.groups
    .map((_, i) => i)
    .sort((a, b) => meta.groups[a].depth - meta.groups[b].depth);
  for (const gi of groupIndices) {
    const gm = meta.groups[gi];
    const base = gi * 5;
    const minX = geom.groups[base];
    const minY = geom.groups[base + 1];
    const maxX = geom.groups[base + 2];
    const maxY = geom.groups[base + 3];
    const bw = maxX - minX;
    const bh = maxY - minY;
    if (bw <= 0 || bh <= 0) continue;

    const isDeployment = gm.shape === 'deployment';
    const radius = isDeployment ? 4 : theme.groupRadius;

    ctx.save();
    if (isMutedClass(gm.cls)) ctx.globalAlpha *= 0.65;

    const isHovered = opts.hoverGroup === gi;
    const resolvedSemantic = semanticColor(gm.cls, '', theme, classColors, gm.stroke);
    const hasSemantic = resolvedSemantic !== '';
    const stroke = isHovered ? theme.accentColor : hasSemantic ? resolvedSemantic : theme.groupStroke;

    // Subtle UML 3D bevel top & right faces for Deployment Node containers
    if (isDeployment) {
      const d = 7;
      ctx.beginPath();
      ctx.moveTo(minX, minY);
      ctx.lineTo(minX + d, minY - d);
      ctx.lineTo(maxX + d, minY - d);
      ctx.lineTo(maxX + d, maxY - d);
      ctx.lineTo(maxX, maxY);
      ctx.lineTo(maxX, minY);
      ctx.closePath();
      ctx.fillStyle = theme.dark ? 'rgba(148, 163, 184, 0.14)' : 'rgba(15, 23, 42, 0.06)';
      ctx.fill();
      ctx.strokeStyle = stroke;
      ctx.lineWidth = 1.1;
      ctx.stroke();
      ctx.beginPath();
      ctx.moveTo(maxX, minY);
      ctx.lineTo(maxX + d, minY - d);
      ctx.stroke();
    }

    roundRectPath(ctx, minX, minY, bw, bh, radius);
    ctx.fillStyle = gm.depth > 0 ? theme.groupFillNested : theme.groupFill;
    ctx.fill();

    if (opts.sketchMode) {
      const hach = getSketchHachurePath2D(minX, minY, bw, bh, `grp-hach:${gm.id}`, 13, 42);
      if (hach) {
        ctx.save();
        ctx.strokeStyle = theme.dark ? 'rgba(148, 163, 184, 0.22)' : 'rgba(100, 116, 139, 0.16)';
        ctx.lineWidth = 0.75;
        ctx.stroke(hach);
        ctx.restore();
      }
    }

    ctx.strokeStyle = stroke;
    ctx.lineWidth = isHovered ? 1.85 : hasSemantic ? 1.5 : 1.2;

    const dash = gm.dashed ? [5, 4] : isDeployment ? [] : theme.groupDash;
    if (dash.length) ctx.setLineDash(dash);

    if (opts.sketchMode) {
      drawSketchRoundedRect(ctx, minX, minY, bw, bh, radius, `grp:${gm.id}`, 1.65);
    } else {
      ctx.stroke();
    }
    ctx.setLineDash([]);

    // Group title bar
    const titleFont = opts.sketchMode
      ? `600 11.5px ${SKETCH_FONT_FAMILY}`
      : '600 11px -apple-system, BlinkMacSystemFont, "SF Pro Text", system-ui, sans-serif';
    ctx.font = titleFont;
    const rawTitle = gm.stereotype
      ? `«${gm.stereotype}» ${gm.label}`
      : gm.label;
    const title = rawTitle.toUpperCase();
    const tw = ctx.measureText(title).width;
    const onBorder = theme.groupHeaderBg !== 'transparent' && !isDeployment;
    if (onBorder) {
      ctx.fillStyle = theme.groupHeaderBg;
      ctx.fillRect(minX + 12, minY - 9, tw + 14, 18);
    }
    ctx.fillStyle = hasSemantic ? resolvedSemantic : theme.groupTitle;
    ctx.textBaseline = 'middle';
    ctx.textAlign = 'left';
    ctx.fillText(title, minX + 18, onBorder ? minY : minY + 19);
    ctx.restore();
  }

  // 2. Edges + calm world-space moving-dash directional flow animation
  for (let ei = 0; ei < meta.edges.length; ei++) {
    const em: EdgeMeta = meta.edges[ei];
    const mb = ei * 6;
    const isOrtho = geom.edgesMeta[mb] < 0.5;
    const ptOff = geom.edgesMeta[mb + 1] | 0;
    const ptCount = geom.edgesMeta[mb + 2] | 0;
    const startAngle = geom.edgesMeta[mb + 3];
    const endAngle = geom.edgesMeta[mb + 4];
    if (ptCount < 2) continue;

    const pts = extractEdgePoints(geom.edgesPoints, ptOff, ptCount);
    const resolvedSemantic = semanticColor(em.cls, '', theme, classColors, em.stroke);
    const hasSemantic = resolvedSemantic !== '';
    const color = hasSemantic ? resolvedSemantic : theme.edgeColor;
    const baseWidth = hasSemantic ? theme.edgeWidth + 0.3 : theme.edgeWidth;
    const baseAlpha = isMutedClass(em.cls) ? 0.65 : 1;
    const [startMarker, endMarker] = resolveEdgeMarkers(em);

    ctx.save();
    ctx.globalAlpha *= baseAlpha;
    ctx.strokeStyle = color;
    ctx.lineWidth = baseWidth;
    ctx.lineCap = 'round';
    ctx.lineJoin = 'round';

    if (em.dashed) {
      ctx.setLineDash([7, 5]);
      if (opts.animateEdges) {
        ctx.lineDashOffset = -(opts.elapsedSec * 22);
      }
    }

    let sketchP1: Path2D | null = null;
    if (opts.sketchMode) {
      const [p1, p2] = getSketchEdgePath2D(isOrtho, pts, `edge:${ei}:${em.from}:${em.to}`, 1.55);
      sketchP1 = p1;
      if (p1) ctx.stroke(p1);
      if (p2) {
        ctx.globalAlpha = baseAlpha * 0.48;
        ctx.stroke(p2);
        ctx.globalAlpha = baseAlpha;
      }
    } else {
      if (isOrtho) traceOrthoPath(ctx, pts);
      else traceCubicPath(ctx, pts);
      ctx.stroke();
    }
    ctx.setLineDash([]);

    // Calm world-space moving-dash overlay on solid directed edges
    if (opts.animateEdges && !em.dashed && !em.undirected && endMarker === 'arrow') {
      ctx.save();
      ctx.strokeStyle = '#FFFFFF';
      ctx.lineWidth = Math.max(1.2, theme.edgeWidth - 0.2);
      ctx.globalAlpha = baseAlpha * (theme.dark ? 0.52 : 0.65);
      ctx.setLineDash([12, 20]);
      ctx.lineDashOffset = -(opts.elapsedSec * 24);
      if (sketchP1) {
        ctx.stroke(sketchP1);
      } else {
        if (isOrtho) traceOrthoPath(ctx, pts);
        else traceCubicPath(ctx, pts);
        ctx.stroke();
      }
      ctx.restore();
    }

    if (endMarker !== 'none') {
      const endPt = pts[pts.length - 1];
      drawEdgeMarker(
        ctx,
        endMarker,
        endPt[0],
        endPt[1],
        endAngle,
        8.2,
        color,
        theme.canvasBg,
        opts.sketchMode,
        ei * 13 + 7
      );
    }
    if (startMarker !== 'none') {
      drawEdgeMarker(
        ctx,
        startMarker,
        pts[0][0],
        pts[0][1],
        startAngle,
        8.2,
        color,
        theme.canvasBg,
        opts.sketchMode,
        ei * 13 + 3
      );
    }
    ctx.restore();
  }

  // 3. Nodes
  for (let ni = 0; ni < meta.nodes.length; ni++) {
    const nm = meta.nodes[ni];
    const nb = ni * 5;
    const x = geom.nodes[nb];
    const y = geom.nodes[nb + 1];
    const w = geom.nodes[nb + 2];
    const h = geom.nodes[nb + 3];
    const pinned = geom.nodes[nb + 4] > 0.5;
    drawNode(ctx, nm, x, y, w, h, pinned, opts.hoverNode === ni, theme, classColors, opts);
  }

  // 4. Edge Labels (WASM-repulsed positions — zero overlaps!)
  if (opts.showLabels) {
    const labelCount = Math.floor(geom.labels.length / 7);
    ctx.save();
    ctx.font = opts.sketchMode
      ? `600 10.5px ${SKETCH_FONT_FAMILY}`
      : '500 10.5px ui-monospace, "SF Mono", Menlo, monospace';
    ctx.textAlign = 'center';
    ctx.textBaseline = 'middle';

    for (let li = 0; li < labelCount; li++) {
      const lb = li * 7;
      const ei = geom.labels[lb] | 0;
      const lx = geom.labels[lb + 1];
      const ly = geom.labels[lb + 2];
      const lw = geom.labels[lb + 3];
      const lh = geom.labels[lb + 4];
      const ax = geom.labels[lb + 5];
      const ay = geom.labels[lb + 6];
      const em = meta.edges[ei];
      if (!em || !em.label) continue;

      const resolvedSemantic = semanticColor(em.cls, '', theme, classColors, em.stroke);
      const hasSemantic = resolvedSemantic !== '';
      const col = hasSemantic ? resolvedSemantic : theme.labelText;
      const borderCol = hasSemantic ? col : theme.labelBorder;

      ctx.save();
      if (isMutedClass(em.cls)) ctx.globalAlpha *= 0.65;

      // Delicate leader tick if repulsion nudged the pill away from the curve
      const offsetDist = Math.hypot(lx - ax, ly - ay);
      if (offsetDist > 22) {
        ctx.save();
        ctx.strokeStyle = borderCol;
        ctx.lineWidth = 0.9;
        ctx.setLineDash([2, 2]);
        ctx.beginPath();
        ctx.moveTo(ax, ay);
        ctx.lineTo(lx, ly);
        ctx.stroke();
        ctx.restore();
      }

      const px = lx - lw * 0.5;
      const py = ly - lh * 0.5;
      roundRectPath(ctx, px, py, lw, lh, 6);
      ctx.fillStyle = theme.labelBg;
      ctx.fill();
      if (opts.sketchMode) {
        const pillHach = getSketchHachurePath2D(px, py, lw, lh, `lbl-hach:${ei}`, 7, 42);
        if (pillHach) {
          ctx.save();
          ctx.strokeStyle = borderCol;
          ctx.lineWidth = 0.65;
          ctx.globalAlpha *= 0.14;
          ctx.stroke(pillHach);
          ctx.restore();
        }
      }
      ctx.strokeStyle = borderCol;
      ctx.lineWidth = 1;
      if (opts.sketchMode) {
        drawSketchRoundedRect(ctx, px, py, lw, lh, 6, `lbl:${ei}`, 1.15);
      } else {
        ctx.stroke();
      }
      ctx.fillStyle = col;
      const lines = em.label.split('\n');
      const lineH = 14;
      const startY = ly - ((lines.length - 1) * lineH) * 0.5;
      for (let k = 0; k < lines.length; k++) {
        ctx.fillText(lines[k], lx, startY + k * lineH + 0.5);
      }
      ctx.restore();
    }
    ctx.restore();
  }

  ctx.restore();
}

function drawAnchorCrossHatch(
  ctx: CanvasRenderingContext2D,
  x: number,
  y: number,
  w: number,
  h: number,
  seedId: string,
  theme: DiagramTheme
): void {
  const h1 = getSketchHachurePath2D(x, y, w, h, `anchor-h1:${seedId}`, 9, 42);
  const h2 = getSketchHachurePath2D(x, y, w, h, `anchor-h2:${seedId}`, 9, -42);
  ctx.save();
  ctx.strokeStyle = theme.dark ? 'rgba(15, 23, 42, 0.14)' : 'rgba(255, 255, 255, 0.14)';
  ctx.lineWidth = 0.7;
  if (h1) ctx.stroke(h1);
  if (h2) ctx.stroke(h2);
  ctx.restore();
}

function drawCardHachure(
  ctx: CanvasRenderingContext2D,
  x: number,
  y: number,
  w: number,
  h: number,
  seedId: string
): void {
  const hach = getSketchHachurePath2D(x, y, w, h, `node-hach:${seedId}`, 11, 42);
  if (!hach) return;
  ctx.save();
  ctx.strokeStyle = 'rgba(100, 116, 139, 0.08)';
  ctx.lineWidth = 0.65;
  ctx.stroke(hach);
  ctx.restore();
}

function resolveAnchorThemeColors(
  theme: DiagramTheme,
  classColors: Record<string, string>
): { fill: string; stroke: string; text: string; sub: string } {
  const customAnchor = classColors['anchor'];
  if (!customAnchor || customAnchor.toUpperCase() === theme.anchorFill.toUpperCase()) {
    return {
      fill: theme.anchorFill,
      stroke: theme.anchorStroke,
      text: theme.anchorText,
      sub: theme.anchorSub,
    };
  }
  const text = pickReadableTextColor(customAnchor);
  return {
    fill: customAnchor,
    stroke: customAnchor,
    text,
    sub: text === '#FFFFFF' ? 'rgba(255, 255, 255, 0.72)' : 'rgba(24, 24, 27, 0.68)',
  };
}

function drawUmlClassNode(
  ctx: CanvasRenderingContext2D,
  nm: NodeMeta,
  x: number,
  y: number,
  w: number,
  h: number,
  pinned: boolean,
  hovered: boolean,
  theme: DiagramTheme,
  classColors: Record<string, string>,
  opts: RenderOptions
): void {
  const isAnchor = isAnchorClass(nm.cls);
  const anchorCols = resolveAnchorThemeColors(theme, classColors);
  const resolvedStroke = semanticColor(nm.cls, '', theme, classColors, nm.stroke);
  const stroke = hovered
    ? theme.accentColor
    : resolvedStroke || (isAnchor ? anchorCols.stroke : theme.nodeStroke);
  const radius = 8;

  if (theme.nodeShadow !== 'rgba(0, 0, 0, 0)' && !opts.sketchMode) {
    ctx.shadowColor = theme.nodeShadow;
    ctx.shadowBlur = 12;
    ctx.shadowOffsetY = 3;
  }
  roundRectPath(ctx, x, y, w, h, radius);
  ctx.fillStyle = isAnchor ? anchorCols.fill : theme.nodeFill;
  ctx.fill();
  ctx.shadowColor = 'transparent';

  if (opts.sketchMode) {
    drawCardHachure(ctx, x, y, w, h, nm.id);
  }

  // Subtle header tint band for UML Class title
  const fields = nm.fields ?? [];
  const methods = nm.methods ?? [];
  const hasStereo = Boolean(nm.stereotype && nm.stereotype.trim());
  const headerH = hasStereo ? 44 : 32;

  ctx.save();
  roundRectPath(ctx, x, y, w, h, radius);
  ctx.clip();
  ctx.fillStyle = isAnchor
    ? 'rgba(255, 255, 255, 0.06)'
    : theme.dark
      ? 'rgba(148, 163, 184, 0.08)'
      : 'rgba(15, 23, 42, 0.035)';
  ctx.fillRect(x, y, w, headerH);
  ctx.restore();

  ctx.strokeStyle = stroke;
  ctx.lineWidth = hovered ? 2 : resolvedStroke ? 1.55 : theme.nodeStrokeWidth;
  if (opts.sketchMode) {
    drawSketchRoundedRect(ctx, x, y, w, h, radius, `node:${nm.id}`, 1.6);
  } else {
    roundRectPath(ctx, x, y, w, h, radius);
    ctx.stroke();
  }

  // Header text
  const cx = x + w * 0.5;
  const maxTextW = Math.max(40, w - 20);
  const textCol = isAnchor ? anchorCols.text : theme.nodeText;
  const subCol = isAnchor ? anchorCols.sub : theme.nodeSub;

  ctx.textAlign = 'center';
  ctx.textBaseline = 'middle';
  if (hasStereo) {
    ctx.font = opts.sketchMode
      ? `500 10px ${SKETCH_FONT_FAMILY}`
      : '500 10px ui-monospace, "SF Mono", Menlo, monospace';
    ctx.fillStyle = resolvedStroke || subCol;
    ctx.fillText(fitText(ctx, `«${nm.stereotype}»`, maxTextW), cx, y + 13);

    ctx.font = opts.sketchMode
      ? `700 12.5px ${SKETCH_FONT_FAMILY}`
      : '700 12.5px -apple-system, BlinkMacSystemFont, "SF Pro Text", system-ui, sans-serif';
    ctx.fillStyle = textCol;
    ctx.fillText(fitText(ctx, nm.label, maxTextW), cx, y + 30);
  } else {
    ctx.font = opts.sketchMode
      ? `700 12.5px ${SKETCH_FONT_FAMILY}`
      : '700 12.5px -apple-system, BlinkMacSystemFont, "SF Pro Text", system-ui, sans-serif';
    ctx.fillStyle = textCol;
    ctx.fillText(fitText(ctx, nm.label, maxTextW), cx, y + headerH * 0.5);
  }

  let cursorY = y + headerH;
  const dividerCol = theme.dark ? 'rgba(148, 163, 184, 0.25)' : 'rgba(15, 23, 42, 0.14)';

  const drawCompartment = (items: string[]) => {
    ctx.beginPath();
    ctx.moveTo(x + 1, cursorY);
    ctx.lineTo(x + w - 1, cursorY);
    ctx.strokeStyle = dividerCol;
    ctx.lineWidth = 1;
    ctx.stroke();

    ctx.font = opts.sketchMode
      ? `500 10.5px ${SKETCH_FONT_FAMILY}`
      : '500 10.5px ui-monospace, "SF Mono", Menlo, monospace';
    ctx.textAlign = 'left';
    ctx.textBaseline = 'middle';
    ctx.fillStyle = isAnchor ? anchorCols.text : theme.nodeText;
    let ly = cursorY + 13;
    for (const item of items) {
      ctx.fillText(fitText(ctx, item, maxTextW), x + 10, ly);
      ly += 16;
    }
    cursorY += items.length * 16 + 12;
  };

  if (fields.length > 0) drawCompartment(fields);
  if (methods.length > 0) drawCompartment(methods);

  if (pinned) {
    ctx.fillStyle = theme.accentColor;
    ctx.beginPath();
    ctx.arc(x + w - 9, y + 9, 3.2, 0, Math.PI * 2);
    ctx.fill();
  }
}

function drawNode(
  ctx: CanvasRenderingContext2D,
  nm: NodeMeta,
  cx: number,
  cy: number,
  w: number,
  h: number,
  pinned: boolean,
  hovered: boolean,
  theme: DiagramTheme,
  classColors: Record<string, string>,
  opts: RenderOptions
): void {
  const x = cx - w * 0.5;
  const y = cy - h * 0.5;

  ctx.save();
  if (isMutedClass(nm.cls)) ctx.globalAlpha *= 0.65;

  // UML Class 3-compartment card
  if (nm.shape === 'class' || (nm.fields && nm.fields.length > 0) || (nm.methods && nm.methods.length > 0)) {
    drawUmlClassNode(ctx, nm, x, y, w, h, pinned, hovered, theme, classColors, opts);
    ctx.restore();
    return;
  }

  const effIcon = resolveNodeIconKey(nm.icon, nm.shape, nm.stereotype);
  const prov = getProviderStyle(effIcon);
  const isAnchor = isAnchorClass(nm.cls);
  const anchorCols = resolveAnchorThemeColors(theme, classColors);
  const official = isOfficialIcon(effIcon);
  const resolvedStroke = semanticColor(nm.cls, '', theme, classColors, nm.stroke);

  if (opts.cardStyle === 2) {
    // Icon-first badge style
    const box = 46;
    const bx = cx - box * 0.5;
    const by = y + 2;
    if (theme.nodeShadow !== 'rgba(0, 0, 0, 0)' && !opts.sketchMode) {
      ctx.shadowColor = theme.nodeShadow;
      ctx.shadowBlur = 10;
      ctx.shadowOffsetY = 3;
    }
    roundRectPath(ctx, bx, by, box, box, 12);
    ctx.fillStyle = official && isAnchor ? '#FFFFFF' : isAnchor ? anchorCols.fill : theme.nodeFill;
    ctx.fill();
    ctx.shadowColor = 'transparent';

    if (opts.sketchMode) {
      if (isAnchor && !official) {
        drawAnchorCrossHatch(ctx, bx, by, box, box, nm.id, theme);
      } else if (!isAnchor) {
        drawCardHachure(ctx, bx, by, box, box, nm.id);
      }
    }

    const stroke = hovered
      ? theme.accentColor
      : resolvedStroke || (isAnchor ? anchorCols.stroke : theme.nodeStroke);
    ctx.strokeStyle = stroke;
    ctx.lineWidth = hovered ? 2 : resolvedStroke ? 1.6 : theme.nodeStrokeWidth;
    if (opts.sketchMode) {
      drawSketchRoundedRect(ctx, bx, by, box, box, 12, `node:${nm.id}`, 1.55);
    } else {
      ctx.stroke();
    }

    if (official && theme.dark && !isAnchor) {
      roundRectPath(ctx, bx + 5, by + 5, box - 10, box - 10, 8);
      ctx.fillStyle = '#F8FAFC';
      ctx.fill();
    }

    const glyphCol = isAnchor ? (theme.dark ? prov.fg : anchorCols.text) : resolvedStroke || prov.fg;
    const img = getIconImage(effIcon, glyphCol, opts.onAssetLoad);
    const pad = official ? 7 : 10;
    if (img && img.complete && img.naturalWidth > 0) {
      ctx.drawImage(img, bx + pad, by + pad, box - pad * 2, box - pad * 2);
    }

    ctx.font = opts.sketchMode
      ? `600 12px ${SKETCH_FONT_FAMILY}`
      : '600 12px -apple-system, BlinkMacSystemFont, "SF Pro Text", system-ui, sans-serif';
    ctx.textAlign = 'center';
    ctx.textBaseline = 'top';
    ctx.fillStyle = theme.nodeText;
    const lines = nm.label.split('\n');
    const maxTextW = Math.max(40, w - 12);
    for (let k = 0; k < lines.length; k++) {
      ctx.fillText(fitText(ctx, lines[k], maxTextW), cx, by + box + 6 + k * 15);
    }
    ctx.font = opts.sketchMode
      ? `500 9.5px ${SKETCH_FONT_FAMILY}`
      : '500 9.5px ui-monospace, "SF Mono", monospace';
    ctx.fillStyle = resolvedStroke || prov.fg;
    ctx.fillText(nm.stereotype ? `«${nm.stereotype}»` : prov.tag, cx, by + box + 6 + lines.length * 15 + 1);
    ctx.restore();
    return;
  }

  // Bento (0) or Stripe (1) card
  const isDeployment = nm.shape === 'deployment';
  const radius = isDeployment ? 4 : opts.cardStyle === 1 ? 6 : 12;

  const stroke = hovered
    ? theme.accentColor
    : resolvedStroke || (isAnchor ? anchorCols.stroke : theme.nodeStroke);

  // Subtle 3D top/right bevel for UML Deployment leaf nodes
  if (isDeployment) {
    const d = 6;
    ctx.beginPath();
    ctx.moveTo(x, y);
    ctx.lineTo(x + d, y - d);
    ctx.lineTo(x + w + d, y - d);
    ctx.lineTo(x + w + d, y + h - d);
    ctx.lineTo(x + w, y + h);
    ctx.lineTo(x + w, y);
    ctx.closePath();
    ctx.fillStyle = theme.dark ? 'rgba(148, 163, 184, 0.16)' : 'rgba(15, 23, 42, 0.08)';
    ctx.fill();
    ctx.strokeStyle = stroke;
    ctx.lineWidth = 1.1;
    ctx.stroke();
  }

  if (theme.nodeShadow !== 'rgba(0, 0, 0, 0)' && !opts.sketchMode) {
    ctx.shadowColor = theme.nodeShadow;
    ctx.shadowBlur = 12;
    ctx.shadowOffsetY = 3;
  }
  roundRectPath(ctx, x, y, w, h, radius);
  ctx.fillStyle = isAnchor ? anchorCols.fill : theme.nodeFill;
  ctx.fill();
  ctx.shadowColor = 'transparent';

  if (opts.sketchMode) {
    if (isAnchor) {
      drawAnchorCrossHatch(ctx, x, y, w, h, nm.id, theme);
    } else {
      drawCardHachure(ctx, x, y, w, h, nm.id);
    }
  }

  ctx.strokeStyle = stroke;
  ctx.lineWidth = hovered ? 2 : resolvedStroke ? 1.55 : theme.nodeStrokeWidth;
  if (opts.sketchMode) {
    drawSketchRoundedRect(ctx, x, y, w, h, radius, `node:${nm.id}`, 1.65);
  } else {
    ctx.stroke();
  }

  // Left vendor/class strip for Stripe style
  if (opts.cardStyle === 1) {
    ctx.save();
    roundRectPath(ctx, x, y, w, h, radius);
    ctx.clip();
    ctx.fillStyle = resolvedStroke || prov.fg;
    ctx.fillRect(x, y, 4, h);
    ctx.restore();
  }

  // Icon well
  const well = opts.cardStyle === 1 ? 28 : 34;
  const wx = x + (opts.cardStyle === 1 ? 11 : 10);
  const wy = y + (h - well) * 0.5;
  if (official) {
    roundRectPath(ctx, wx, wy, well, well, opts.cardStyle === 1 ? 6 : 8);
    ctx.fillStyle = isAnchor || theme.dark ? '#FFFFFF' : '#F8FAFC';
    ctx.fill();
    ctx.strokeStyle = isAnchor || theme.dark ? 'rgba(255,255,255,0.22)' : 'rgba(15,23,42,0.08)';
    ctx.lineWidth = 0.8;
    ctx.stroke();
  } else if (opts.cardStyle === 0) {
    roundRectPath(ctx, wx, wy, well, well, 8);
    ctx.fillStyle = isAnchor ? 'rgba(255,255,255,0.14)' : prov.bg;
    ctx.fill();
  }
  const glyphCol = isAnchor ? (theme.dark ? prov.fg : anchorCols.text) : resolvedStroke || prov.fg;
  const img = getIconImage(effIcon, glyphCol, opts.onAssetLoad);
  const pad = official ? (opts.cardStyle === 1 ? 2.5 : 4) : opts.cardStyle === 1 ? 3 : 6;
  if (img && img.complete && img.naturalWidth > 0) {
    ctx.drawImage(img, wx + pad, wy + pad, well - pad * 2, well - pad * 2);
  }

  // Title + mono subtitle (or UML stereotype)
  const tx = wx + well + 10;
  const maxTextW = Math.max(24, x + w - tx - 10);
  const subLabel = iconSubLabel(nm.icon, nm.shape, nm.stereotype);
  ctx.textAlign = 'left';
  ctx.textBaseline = 'middle';
  ctx.font = opts.sketchMode
    ? `600 12.5px ${SKETCH_FONT_FAMILY}`
    : '600 12.5px -apple-system, BlinkMacSystemFont, "SF Pro Text", system-ui, sans-serif';
  ctx.fillStyle = isAnchor ? anchorCols.text : theme.nodeText;
  const lines = nm.label.split('\n');
  if (lines.length === 1) {
    if (subLabel) {
      ctx.fillText(fitText(ctx, lines[0], maxTextW), tx, cy - 6.5);
      ctx.font = opts.sketchMode
        ? `500 10px ${SKETCH_FONT_FAMILY}`
        : '500 10px ui-monospace, "SF Mono", monospace';
      ctx.fillStyle = isAnchor ? anchorCols.sub : theme.nodeSub;
      ctx.fillText(fitText(ctx, subLabel, maxTextW), tx, cy + 10.5);
    } else {
      ctx.fillText(fitText(ctx, lines[0], maxTextW), tx, cy + 0.5);
    }
  } else {
    const lineH = 15;
    const subExtra = subLabel ? 14 : 0;
    const topY = cy - ((lines.length * lineH + subExtra) * 0.5) + 7.5;
    for (let k = 0; k < lines.length; k++) {
      ctx.fillText(fitText(ctx, lines[k], maxTextW), tx, topY + k * lineH);
    }
    if (subLabel) {
      ctx.font = opts.sketchMode
        ? `500 10px ${SKETCH_FONT_FAMILY}`
        : '500 10px ui-monospace, "SF Mono", monospace';
      ctx.fillStyle = isAnchor ? anchorCols.sub : theme.nodeSub;
      ctx.fillText(fitText(ctx, subLabel, maxTextW), tx, topY + lines.length * lineH + 2);
    }
  }

  // Subtle corner dot if user pinned this node in place
  if (pinned) {
    ctx.fillStyle = theme.accentColor;
    ctx.beginPath();
    ctx.arc(x + w - 9, y + 9, 3.2, 0, Math.PI * 2);
    ctx.fill();
  }

  ctx.restore();
}
