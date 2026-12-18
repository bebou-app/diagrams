/**
 * Client-side PNG, true vector SVG, and crisp PDF export using the exact WASM geometry.
 */
import {
  buildIconSvgMarkup,
  getProviderStyle,
  iconSubLabel,
  isOfficialIcon,
  resolveNodeIconKey,
} from './icons';
import { renderDiagram } from './renderer';
import {
  SKETCH_FONT_FAMILY,
  buildClassPalette,
  computeLegendData,
  isAnchorClass,
  isMutedClass,
  pickReadableTextColor,
  semanticColor,
  type LegendData,
} from './semantics';
import {
  drawSketchRoundedRect,
  sketchEdgePaths,
  sketchHachurePaths,
  sketchLineStrokes,
  sketchRoundedRectPath,
} from './sketch';
import { THEMES, type DiagramTheme } from './themes';
import type { Camera, EdgeMarker, EdgeMeta, FrameGeometry, GraphMetadata, RenderOptions } from './types';

function escXml(s: string): string {
  return s
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;');
}

function fitSvgText(text: string, maxW: number, approxCharW: number): string {
  const maxChars = Math.max(3, Math.floor(maxW / approxCharW));
  if (text.length <= maxChars) return text;
  return `${text.slice(0, Math.max(1, maxChars - 1))}…`;
}

function downloadBlob(blob: Blob, filename: string): void {
  const url = URL.createObjectURL(blob);
  const a = document.createElement('a');
  a.href = url;
  a.download = filename;
  document.body.appendChild(a);
  a.click();
  a.remove();
  setTimeout(() => URL.revokeObjectURL(url), 1000);
}

function roundedOrthoSvgPath(pts: Array<[number, number]>, r = 10): string {
  if (pts.length < 2) return '';
  const f = (n: number) => n.toFixed(1);
  const out = [`M${f(pts[0][0])} ${f(pts[0][1])}`];
  for (let i = 1; i < pts.length - 1; i++) {
    const prev = pts[i - 1];
    const cur = pts[i];
    const next = pts[i + 1];
    const d1 = Math.hypot(cur[0] - prev[0], cur[1] - prev[1]);
    const d2 = Math.hypot(next[0] - cur[0], next[1] - cur[1]);
    const cr = Math.min(r, d1 * 0.45, d2 * 0.45);
    if (d1 < 0.5 || d2 < 0.5 || cr < 0.5) {
      out.push(`L${f(cur[0])} ${f(cur[1])}`);
      continue;
    }
    const p1x = cur[0] + ((prev[0] - cur[0]) / d1) * cr;
    const p1y = cur[1] + ((prev[1] - cur[1]) / d1) * cr;
    const p2x = cur[0] + ((next[0] - cur[0]) / d2) * cr;
    const p2y = cur[1] + ((next[1] - cur[1]) / d2) * cr;
    out.push(`L${f(p1x)} ${f(p1y)} Q${f(cur[0])} ${f(cur[1])} ${f(p2x)} ${f(p2y)}`);
  }
  const last = pts[pts.length - 1];
  out.push(`L${f(last[0])} ${f(last[1])}`);
  return out.join(' ');
}

function cubicSvgPath(pts: Array<[number, number]>): string {
  if (pts.length < 4) return '';
  const f = (n: number) => n.toFixed(1);
  const out = [`M${f(pts[0][0])} ${f(pts[0][1])}`];
  for (let i = 1; i + 2 < pts.length; i += 3) {
    out.push(
      `C${f(pts[i][0])} ${f(pts[i][1])}, ${f(pts[i + 1][0])} ${f(pts[i + 1][1])}, ${f(pts[i + 2][0])} ${f(pts[i + 2][1])}`
    );
  }
  return out.join(' ');
}

function resolveEdgeMarkers(em: EdgeMeta): [EdgeMarker, EdgeMarker] {
  if (em.startMarker !== undefined || em.endMarker !== undefined) {
    return [em.startMarker ?? 'none', em.endMarker ?? 'none'];
  }
  if (em.undirected) return ['none', 'none'];
  if (em.bidirectional) return ['arrow', 'arrow'];
  return ['none', 'arrow'];
}

function buildEdgeMarkerSvg(
  marker: EdgeMarker,
  x: number,
  y: number,
  angleRad: number,
  col: string,
  fillBg: string,
  sketchMode: boolean,
  seed: number
): string {
  if (marker === 'none') return '';
  const f = (n: number) => n.toFixed(1);
  const deg = (angleRad * 180) / Math.PI;
  if (marker === 'hollow-triangle') {
    return `<polygon points="1,0 -10.2,-5.6 -10.2,5.6" fill="${fillBg}" stroke="${col}" stroke-width="1.65" stroke-linejoin="round" transform="translate(${f(x)} ${f(y)}) rotate(${f(deg)})"/>`;
  }
  if (marker === 'filled-diamond' || marker === 'hollow-diamond') {
    const fill = marker === 'filled-diamond' ? col : fillBg;
    return `<polygon points="1,0 -5.9,-4.6 -11.9,0 -5.9,4.6" fill="${fill}" stroke="${col}" stroke-width="1.55" stroke-linejoin="round" transform="translate(${f(x)} ${f(y)}) rotate(${f(deg)})"/>`;
  }
  if (sketchMode) {
    const [a1] = sketchLineStrokes(-8.2, -4.7, 0.5, 0, seed, 1.35);
    const [a2] = sketchLineStrokes(-8.2, 4.7, 0.5, 0, seed + 17, 1.35);
    return (
      `<g transform="translate(${f(x)} ${f(y)}) rotate(${f(deg)})">` +
      `<path d="M${f(a1.x0)} ${f(a1.y0)} Q${f(a1.cx)} ${f(a1.cy)} ${f(a1.x1)} ${f(a1.y1)} M${f(a2.x0)} ${f(a2.y0)} Q${f(a2.cx)} ${f(a2.cy)} ${f(a2.x1)} ${f(a2.y1)}" fill="none" stroke="${col}" stroke-width="1.75" stroke-linecap="round"/>` +
      `</g>`
    );
  }
  return `<polygon points="1,0 -8,-4.2 -5.8,0 -8,4.2" fill="${col}" transform="translate(${f(x)} ${f(y)}) rotate(${f(deg)})"/>`;
}

interface LegendRowItem {
  kind: 'line' | 'color' | 'anchor';
  lineKind?: 'solid' | 'dashed' | 'bidir';
  color: string;
  label: string;
  width: number;
}

function layoutLegendRows(
  legend: LegendData,
  theme: DiagramTheme,
  maxWidth: number
): { rows: LegendRowItem[][]; totalH: number } {
  const usableW = Math.max(140, maxWidth - 28);
  const all: LegendRowItem[] = [];
  for (const l of legend.lines) {
    const label = fitSvgText(l.label, usableW - 44, 6.4);
    all.push({
      kind: 'line',
      lineKind: l.kind,
      color: theme.edgeColor,
      label,
      width: Math.min(usableW, 30 + label.length * 6.5 + 16),
    });
  }
  for (const c of legend.colors) {
    const label = fitSvgText(c.label, usableW - 34, 6.4);
    all.push({
      kind: c.kind === 'anchor' ? 'anchor' : 'color',
      color: c.color,
      label,
      width: Math.min(usableW, 18 + label.length * 6.5 + 16),
    });
  }

  const rows: LegendRowItem[][] = [];
  let cur: LegendRowItem[] = [];
  let curW = 0;
  for (const item of all) {
    if (cur.length > 0 && curW + item.width > usableW) {
      rows.push(cur);
      cur = [item];
      curW = item.width;
    } else {
      cur.push(item);
      curW += item.width;
    }
  }
  if (cur.length > 0) rows.push(cur);

  const totalH = rows.length * 22 + 18;
  return { rows, totalH };
}

function buildLegendSvgMarkup(
  legend: LegendData,
  theme: DiagramTheme,
  minX: number,
  legendY: number,
  w: number,
  sketchMode: boolean
): { markup: string; height: number } {
  const { rows, totalH } = layoutLegendRows(legend, theme, w - 32);
  const f = (n: number) => n.toFixed(1);
  const bx = minX + 16;
  const bw = Math.max(200, w - 32);
  const fontFam = sketchMode
    ? SKETCH_FONT_FAMILY
    : '-apple-system,BlinkMacSystemFont,system-ui,sans-serif';
  const out: string[] = [];

  out.push(
    `<g class="topo-legend">` +
      `<rect x="${f(bx)}" y="${f(legendY)}" width="${f(bw)}" height="${f(totalH)}" rx="10" fill="${theme.hudBg}"${sketchMode ? '' : ` stroke="${theme.hudBorder}" stroke-width="1"`}/>`
  );
  if (sketchMode) {
    const [p1, p2] = sketchRoundedRectPath(bx, legendY, bw, totalH, 10, 'legend:box', 1.35);
    out.push(`<path d="${p1}" fill="none" stroke="${theme.hudBorder}" stroke-width="1"/>`);
    out.push(`<path d="${p2}" fill="none" stroke="${theme.hudBorder}" stroke-width="1" opacity="0.5"/>`);
  }

  rows.forEach((row, ri) => {
    let cx = bx + 14;
    const cy = legendY + 19 + ri * 22;
    for (const item of row) {
      if (item.kind === 'line') {
        const dash = item.lineKind === 'dashed' ? ' stroke-dasharray="4 3"' : '';
        out.push(
          `<line x1="${f(cx)}" y1="${f(cy)}" x2="${f(cx + 22)}" y2="${f(cy)}" stroke="${item.color}" stroke-width="1.6" stroke-linecap="round"${dash}/>`
        );
        out.push(
          `<polygon points="1,0 -5,-3 -3.5,0 -5,3" fill="${item.color}" transform="translate(${f(cx + 22)} ${f(cy)})"/>`
        );
        if (item.lineKind === 'bidir') {
          out.push(
            `<polygon points="1,0 -5,-3 -3.5,0 -5,3" fill="${item.color}" transform="translate(${f(cx)} ${f(cy)}) rotate(180)"/>`
          );
        }
        out.push(
          `<text x="${f(cx + 29)}" y="${f(cy + 3.5)}" font-family="${escXml(fontFam)}" font-size="10.5" font-weight="500" fill="${theme.hudText}">${escXml(item.label)}</text>`
        );
      } else if (item.kind === 'anchor') {
        const swatchStroke = theme.dark ? '#60A5FA' : item.color;
        out.push(
          `<rect x="${f(cx)}" y="${f(cy - 5)}" width="12" height="10" rx="2.5" fill="${item.color}" stroke="${swatchStroke}" stroke-width="1.2"/>`
        );
        out.push(
          `<text x="${f(cx + 17)}" y="${f(cy + 3.5)}" font-family="${escXml(fontFam)}" font-size="10.5" font-weight="500" fill="${theme.hudText}">${escXml(item.label)}</text>`
        );
      } else {
        out.push(`<circle cx="${f(cx + 5)}" cy="${f(cy)}" r="4.5" fill="${item.color}"/>`);
        out.push(
          `<text x="${f(cx + 15)}" y="${f(cy + 3.5)}" font-family="${escXml(fontFam)}" font-size="10.5" font-weight="500" fill="${theme.hudText}">${escXml(item.label)}</text>`
        );
      }
      cx += item.width;
    }
  });

  out.push('</g>');
  return { markup: out.join('\n'), height: totalH };
}

function drawLegendOnCanvas(
  ctx: CanvasRenderingContext2D,
  legend: LegendData,
  theme: DiagramTheme,
  minX: number,
  legendY: number,
  w: number,
  sketchMode: boolean
): void {
  const { rows, totalH } = layoutLegendRows(legend, theme, w - 32);
  const bx = minX + 16;
  const bw = Math.max(200, w - 32);

  ctx.save();
  ctx.beginPath();
  ctx.roundRect(bx, legendY, bw, totalH, 10);
  ctx.fillStyle = theme.hudBg;
  ctx.fill();
  ctx.strokeStyle = theme.hudBorder;
  ctx.lineWidth = 1;
  if (sketchMode) {
    drawSketchRoundedRect(ctx, bx, legendY, bw, totalH, 10, 'legend:box', 1.35);
  } else {
    ctx.stroke();
  }

  ctx.font = sketchMode
    ? `500 10.5px ${SKETCH_FONT_FAMILY}`
    : '500 10.5px -apple-system, BlinkMacSystemFont, "SF Pro Text", system-ui, sans-serif';
  ctx.textAlign = 'left';
  ctx.textBaseline = 'middle';

  rows.forEach((row, ri) => {
    let cx = bx + 14;
    const cy = legendY + 19 + ri * 22;
    for (const item of row) {
      if (item.kind === 'line') {
        ctx.save();
        ctx.strokeStyle = item.color;
        ctx.lineWidth = 1.6;
        ctx.lineCap = 'round';
        if (item.lineKind === 'dashed') ctx.setLineDash([4, 3]);
        ctx.beginPath();
        ctx.moveTo(cx, cy);
        ctx.lineTo(cx + 22, cy);
        ctx.stroke();
        ctx.setLineDash([]);
        ctx.fillStyle = item.color;
        ctx.beginPath();
        ctx.moveTo(cx + 23, cy);
        ctx.lineTo(cx + 17, cy - 3);
        ctx.lineTo(cx + 17, cy + 3);
        ctx.closePath();
        ctx.fill();
        if (item.lineKind === 'bidir') {
          ctx.beginPath();
          ctx.moveTo(cx - 1, cy);
          ctx.lineTo(cx + 5, cy - 3);
          ctx.lineTo(cx + 5, cy + 3);
          ctx.closePath();
          ctx.fill();
        }
        ctx.restore();
        ctx.fillStyle = theme.hudText;
        ctx.fillText(item.label, cx + 29, cy);
      } else if (item.kind === 'anchor') {
        ctx.fillStyle = item.color;
        ctx.strokeStyle = theme.dark ? '#60A5FA' : item.color;
        ctx.lineWidth = 1.2;
        ctx.beginPath();
        ctx.roundRect(cx, cy - 5, 12, 10, 2.5);
        ctx.fill();
        ctx.stroke();
        ctx.fillStyle = theme.hudText;
        ctx.fillText(item.label, cx + 17, cy);
      } else {
        ctx.fillStyle = item.color;
        ctx.beginPath();
        ctx.arc(cx + 5, cy, 4.5, 0, Math.PI * 2);
        ctx.fill();
        ctx.fillStyle = theme.hudText;
        ctx.fillText(item.label, cx + 15, cy);
      }
      cx += item.width;
    }
  });
  ctx.restore();
}

export function buildSvgString(
  meta: GraphMetadata,
  geom: FrameGeometry,
  bounds: [number, number, number, number],
  opts: RenderOptions
): string {
  const theme = THEMES[opts.themeId];
  const palette = buildClassPalette(meta, theme, opts.classOverrides);
  const classColors = opts.classColors ?? palette.colorByKey;

  const [minX, minY, maxX, maxY] = bounds;
  const baseW = Math.max(200, maxX - minX);
  const w = Math.max(baseW, 340);
  const exportMinX = minX - (w - baseW) * 0.5;
  const legend = opts.showLegend ? computeLegendData(meta, theme, opts.classOverrides) : null;
  const legendLayout = legend && !legend.isEmpty ? layoutLegendRows(legend, theme, w - 32) : null;
  const extraH = legendLayout ? legendLayout.totalH + 18 : 0;
  const h = Math.max(150, maxY - minY) + extraH;
  const f = (n: number) => n.toFixed(1);
  const out: string[] = [];

  const uiFont = opts.sketchMode
    ? SKETCH_FONT_FAMILY
    : '-apple-system,BlinkMacSystemFont,system-ui,sans-serif';
  const monoFont = opts.sketchMode ? SKETCH_FONT_FAMILY : 'ui-monospace,monospace';
  const bg = theme.canvasBg;

  const customAnchor = classColors['anchor'];
  const anchorFill = customAnchor || theme.anchorFill;
  const anchorStroke = customAnchor || theme.anchorStroke;
  const anchorText =
    customAnchor && customAnchor.toUpperCase() !== theme.anchorFill.toUpperCase()
      ? pickReadableTextColor(customAnchor)
      : theme.anchorText;
  const anchorSub =
    customAnchor && customAnchor.toUpperCase() !== theme.anchorFill.toUpperCase()
      ? anchorText === '#FFFFFF'
        ? 'rgba(255,255,255,0.72)'
        : 'rgba(24,24,27,0.68)'
      : theme.anchorSub;

  out.push(
    `<svg xmlns="http://www.w3.org/2000/svg" width="${Math.ceil(w)}" height="${Math.ceil(h)}" viewBox="${f(exportMinX)} ${f(minY)} ${f(w)} ${f(h)}">`
  );
  out.push(`<rect x="${f(exportMinX)}" y="${f(minY)}" width="${f(w)}" height="${f(h)}" fill="${bg}"/>`);

  // Clean SVG grid pattern matching active theme (dots or lines) across normal & Sketch exports
  if (opts.showGrid) {
    const gridCell =
      theme.gridType === 'lines'
        ? `<path d="M 28 0 L 0 0 0 28" fill="none" stroke="${theme.gridColor}" stroke-width="0.75"/>`
        : `<circle cx="14" cy="14" r="0.9" fill="${theme.gridColor}"/>`;
    out.push(
      `<defs><pattern id="topo-grid" width="28" height="28" patternUnits="userSpaceOnUse">${gridCell}</pattern></defs>`
    );
    out.push(
      `<rect x="${f(exportMinX)}" y="${f(minY)}" width="${f(w)}" height="${f(h)}" fill="url(#topo-grid)"/>`
    );
  }

  // Groups (outer-to-inner)
  const groupIndices = meta.groups
    .map((_, i) => i)
    .sort((a, b) => meta.groups[a].depth - meta.groups[b].depth);
  for (const gi of groupIndices) {
    const gm = meta.groups[gi];
    const b = gi * 5;
    const gx = geom.groups[b];
    const gy = geom.groups[b + 1];
    const gw = geom.groups[b + 2] - gx;
    const gh = geom.groups[b + 3] - gy;
    if (gw <= 0 || gh <= 0) continue;
    const isDeployment = gm.shape === 'deployment';
    const radius = isDeployment ? 4 : theme.groupRadius;
    const fill = gm.depth > 0 ? theme.groupFillNested : theme.groupFill;
    const resolvedSemantic = semanticColor(gm.cls, '', theme, classColors, gm.stroke);
    const stroke = resolvedSemantic || theme.groupStroke;
    const dash = (gm.dashed ? [5, 4] : isDeployment ? [] : theme.groupDash).join(' ');
    const dashAttr = dash ? ` stroke-dasharray="${dash}"` : '';
    const grpOp = isMutedClass(gm.cls) ? ' opacity="0.65"' : '';

    out.push(`<g${grpOp}>`);
    if (isDeployment) {
      const d = 7;
      const bevelFill = theme.dark ? 'rgba(148,163,184,0.14)' : 'rgba(15,23,42,0.06)';
      out.push(
        `<path d="M${f(gx)} ${f(gy)} L${f(gx + d)} ${f(gy - d)} L${f(gx + gw + d)} ${f(gy - d)} L${f(gx + gw + d)} ${f(gy + gh - d)} L${f(gx + gw)} ${f(gy + gh)} L${f(gx + gw)} ${f(gy)} Z M${f(gx + gw)} ${f(gy)} L${f(gx + gw + d)} ${f(gy - d)}" fill="${bevelFill}" stroke="${stroke}" stroke-width="1.1"/>`
      );
    }
    out.push(
      `<rect x="${f(gx)}" y="${f(gy)}" width="${f(gw)}" height="${f(gh)}" rx="${radius}" fill="${fill}"${opts.sketchMode ? '' : ` stroke="${stroke}" stroke-width="1.2"${dashAttr}`}/>`
    );
    if (opts.sketchMode) {
      const hach = sketchHachurePaths(gx, gy, gw, gh, `grp-hach:${gm.id}`, 13, 42);
      if (hach) {
        const grpHachCol = theme.dark ? '#94A3B8' : '#64748B';
        const grpHachOp = theme.dark ? '0.22' : '0.16';
        out.push(
          `<path d="${hach}" fill="none" stroke="${grpHachCol}" stroke-width="0.75" opacity="${grpHachOp}"/>`
        );
      }
      const [p1, p2] = sketchRoundedRectPath(gx, gy, gw, gh, radius, `grp:${gm.id}`, 1.65);
      out.push(`<path d="${p1}" fill="none" stroke="${stroke}" stroke-width="1.25"${dashAttr}/>`);
      out.push(`<path d="${p2}" fill="none" stroke="${stroke}" stroke-width="1.25" opacity="0.54"${dashAttr}/>`);
    }

    const title = (gm.stereotype ? `«${gm.stereotype}» ${gm.label}` : gm.label).toUpperCase();
    const onBorder = theme.groupHeaderBg !== 'transparent' && !isDeployment;
    if (onBorder) {
      const tw = title.length * 7.2 + 16;
      out.push(
        `<rect x="${f(gx + 12)}" y="${f(gy - 9)}" width="${f(tw)}" height="18" fill="${theme.groupHeaderBg}"/>`
      );
    }
    out.push(
      `<text x="${f(gx + 18)}" y="${f(onBorder ? gy + 4 : gy + 22)}" font-family="${escXml(uiFont)}" font-size="${opts.sketchMode ? '11.5' : '11'}" font-weight="600" fill="${resolvedSemantic || theme.groupTitle}">${escXml(title)}</text>`
    );
    out.push('</g>');
  }

  // Edges
  for (let ei = 0; ei < meta.edges.length; ei++) {
    const em = meta.edges[ei];
    const mb = ei * 6;
    const isOrtho = geom.edgesMeta[mb] < 0.5;
    const ptOff = geom.edgesMeta[mb + 1] | 0;
    const ptCount = geom.edgesMeta[mb + 2] | 0;
    const startAngle = geom.edgesMeta[mb + 3];
    const endAngle = geom.edgesMeta[mb + 4];
    if (ptCount < 2) continue;

    const pts: Array<[number, number]> = [];
    for (let i = 0; i < ptCount; i++) {
      pts.push([geom.edgesPoints[(ptOff + i) * 2], geom.edgesPoints[(ptOff + i) * 2 + 1]]);
    }
    const resolvedSemantic = semanticColor(em.cls, '', theme, classColors, em.stroke);
    const hasSemantic = resolvedSemantic !== '';
    const col = hasSemantic ? resolvedSemantic : theme.edgeColor;
    const dashAttr = em.dashed ? ` stroke-dasharray="7 5"` : '';
    const strokeW = hasSemantic ? theme.edgeWidth + 0.3 : theme.edgeWidth;
    const edgeOp = isMutedClass(em.cls) ? ' opacity="0.65"' : '';
    const [startMarker, endMarker] = resolveEdgeMarkers(em);

    out.push(`<g${edgeOp}>`);
    if (opts.sketchMode) {
      const [p1, p2] = sketchEdgePaths(isOrtho, pts, `edge:${ei}:${em.from}:${em.to}`, 1.55);
      out.push(
        `<path d="${p1}" fill="none" stroke="${col}" stroke-width="${strokeW}" stroke-linecap="round"${dashAttr}/>`
      );
      out.push(
        `<path d="${p2}" fill="none" stroke="${col}" stroke-width="${strokeW}" stroke-linecap="round" opacity="0.48"${dashAttr}/>`
      );
    } else {
      const d = isOrtho ? roundedOrthoSvgPath(pts, 10) : cubicSvgPath(pts);
      out.push(
        `<path d="${d}" fill="none" stroke="${col}" stroke-width="${strokeW}" stroke-linecap="round" stroke-linejoin="round"${dashAttr}/>`
      );
    }

    if (endMarker !== 'none') {
      const ep = pts[pts.length - 1];
      out.push(
        buildEdgeMarkerSvg(endMarker, ep[0], ep[1], endAngle, col, theme.canvasBg, opts.sketchMode, ei * 13 + 7)
      );
    }
    if (startMarker !== 'none') {
      out.push(
        buildEdgeMarkerSvg(startMarker, pts[0][0], pts[0][1], startAngle, col, theme.canvasBg, opts.sketchMode, ei * 13 + 3)
      );
    }
    out.push('</g>');
  }

  // Nodes
  for (let ni = 0; ni < meta.nodes.length; ni++) {
    const nm = meta.nodes[ni];
    const nb = ni * 5;
    const cx = geom.nodes[nb];
    const cy = geom.nodes[nb + 1];
    const nw = geom.nodes[nb + 2];
    const nh = geom.nodes[nb + 3];
    const x = cx - nw * 0.5;
    const y = cy - nh * 0.5;
    const isAnchor = isAnchorClass(nm.cls);
    const resolvedStroke = semanticColor(nm.cls, '', theme, classColors, nm.stroke);
    const stroke = resolvedStroke || (isAnchor ? anchorStroke : theme.nodeStroke);
    const fill = isAnchor ? anchorFill : theme.nodeFill;
    const nodeOp = isMutedClass(nm.cls) ? ' opacity="0.65"' : '';

    // UML Class 3-compartment SVG node
    if (nm.shape === 'class' || (nm.fields && nm.fields.length > 0) || (nm.methods && nm.methods.length > 0)) {
      const fields = nm.fields ?? [];
      const methods = nm.methods ?? [];
      const hasStereo = Boolean(nm.stereotype && nm.stereotype.trim());
      const headerH = hasStereo ? 44 : 32;
      const dividerCol = theme.dark ? 'rgba(148,163,184,0.25)' : 'rgba(15,23,42,0.14)';
      const headTint = theme.dark ? 'rgba(148,163,184,0.08)' : 'rgba(15,23,42,0.035)';
      const maxTextW = Math.max(40, nw - 20);

      out.push(`<g${nodeOp}>`);
      out.push(
        `<rect x="${f(x)}" y="${f(y)}" width="${f(nw)}" height="${f(nh)}" rx="8" fill="${fill}"${opts.sketchMode ? '' : ` stroke="${stroke}" stroke-width="${resolvedStroke ? 1.55 : theme.nodeStrokeWidth}"`}/>`
      );
      out.push(`<rect x="${f(x + 1)}" y="${f(y + 1)}" width="${f(nw - 2)}" height="${f(headerH - 1)}" rx="7" fill="${headTint}"/>`);
      if (opts.sketchMode) {
        const [p1, p2] = sketchRoundedRectPath(x, y, nw, nh, 8, `node:${nm.id}`, 1.6);
        out.push(`<path d="${p1}" fill="none" stroke="${stroke}" stroke-width="${theme.nodeStrokeWidth}"/>`);
        out.push(`<path d="${p2}" fill="none" stroke="${stroke}" stroke-width="${theme.nodeStrokeWidth}" opacity="0.54"/>`);
      }
      if (hasStereo) {
        out.push(
          `<text x="${f(cx)}" y="${f(y + 16)}" text-anchor="middle" font-family="${escXml(monoFont)}" font-size="10" fill="${resolvedStroke || (isAnchor ? anchorSub : theme.nodeSub)}">${escXml(fitSvgText(`«${nm.stereotype}»`, maxTextW, 6.2))}</text>`
        );
        out.push(
          `<text x="${f(cx)}" y="${f(y + 34)}" text-anchor="middle" font-family="${escXml(uiFont)}" font-size="12.5" font-weight="700" fill="${isAnchor ? anchorText : theme.nodeText}">${escXml(fitSvgText(nm.label, maxTextW, 7.1))}</text>`
        );
      } else {
        out.push(
          `<text x="${f(cx)}" y="${f(y + headerH * 0.5 + 4)}" text-anchor="middle" font-family="${escXml(uiFont)}" font-size="12.5" font-weight="700" fill="${isAnchor ? anchorText : theme.nodeText}">${escXml(fitSvgText(nm.label, maxTextW, 7.1))}</text>`
        );
      }

      let curY = y + headerH;
      const emitComp = (items: string[]) => {
        out.push(`<line x1="${f(x + 1)}" y1="${f(curY)}" x2="${f(x + nw - 1)}" y2="${f(curY)}" stroke="${dividerCol}" stroke-width="1"/>`);
        let ly = curY + 16;
        for (const item of items) {
          out.push(
            `<text x="${f(x + 10)}" y="${f(ly)}" font-family="${escXml(monoFont)}" font-size="10.5" fill="${isAnchor ? anchorText : theme.nodeText}">${escXml(fitSvgText(item, maxTextW, 6.3))}</text>`
          );
          ly += 16;
        }
        curY += items.length * 16 + 12;
      };
      if (fields.length > 0) emitComp(fields);
      if (methods.length > 0) emitComp(methods);
      out.push('</g>');
      continue;
    }

    const effIcon = resolveNodeIconKey(nm.icon, nm.shape, nm.stereotype);
    const prov = getProviderStyle(effIcon);
    const official = isOfficialIcon(effIcon);
    const glyphCol = isAnchor ? (theme.dark ? prov.fg : anchorText) : resolvedStroke || prov.fg;
    const anchorHatchCol = theme.dark ? '#0F172A' : '#FFFFFF';
    const lines = nm.label.split('\n');
    const subLabel = iconSubLabel(nm.icon, nm.shape, nm.stereotype);

    out.push(`<g${nodeOp}>`);
    if (opts.cardStyle === 2) {
      const box = 46;
      const bx = cx - box * 0.5;
      const by = y + 2;
      const boxFill = official && isAnchor ? '#FFFFFF' : fill;
      out.push(
        `<rect x="${f(bx)}" y="${f(by)}" width="${box}" height="${box}" rx="12" fill="${boxFill}"${opts.sketchMode ? '' : ` stroke="${stroke}" stroke-width="${theme.nodeStrokeWidth}"`}/>`
      );
      if (opts.sketchMode) {
        if (isAnchor && !official) {
          const h1 = sketchHachurePaths(bx, by, box, box, `anchor-h1:${nm.id}`, 9, 42);
          const h2 = sketchHachurePaths(bx, by, box, box, `anchor-h2:${nm.id}`, 9, -42);
          if (h1) out.push(`<path d="${h1}" fill="none" stroke="${anchorHatchCol}" stroke-width="0.7" opacity="0.14"/>`);
          if (h2) out.push(`<path d="${h2}" fill="none" stroke="${anchorHatchCol}" stroke-width="0.7" opacity="0.14"/>`);
        } else if (!isAnchor) {
          const ch = sketchHachurePaths(bx, by, box, box, `node-hach:${nm.id}`, 11, 42);
          if (ch) out.push(`<path d="${ch}" fill="none" stroke="#64748B" stroke-width="0.65" opacity="0.08"/>`);
        }
        const [p1, p2] = sketchRoundedRectPath(bx, by, box, box, 12, `node:${nm.id}`, 1.55);
        out.push(`<path d="${p1}" fill="none" stroke="${stroke}" stroke-width="${theme.nodeStrokeWidth}"/>`);
        out.push(`<path d="${p2}" fill="none" stroke="${stroke}" stroke-width="${theme.nodeStrokeWidth}" opacity="0.54"/>`);
      }
      if (official && theme.dark && !isAnchor) {
        out.push(
          `<rect x="${f(bx + 5)}" y="${f(by + 5)}" width="${box - 10}" height="${box - 10}" rx="8" fill="#F8FAFC"/>`
        );
      }
      const pad = official ? 7 : 10;
      out.push(buildIconSvgMarkup(effIcon, glyphCol, bx + pad, by + pad, box - pad * 2));
      const maxTextW = Math.max(40, nw - 12);
      for (let k = 0; k < lines.length; k++) {
        out.push(
          `<text x="${f(cx)}" y="${f(by + box + 18 + k * 15)}" text-anchor="middle" font-family="${escXml(uiFont)}" font-size="12" font-weight="600" fill="${theme.nodeText}">${escXml(fitSvgText(lines[k], maxTextW, 6.8))}</text>`
        );
      }
      out.push(
        `<text x="${f(cx)}" y="${f(by + box + 17 + lines.length * 15)}" text-anchor="middle" font-family="${escXml(monoFont)}" font-size="9.5" fill="${resolvedStroke || prov.fg}">${escXml(nm.stereotype ? `«${nm.stereotype}»` : prov.tag)}</text>`
      );
      out.push('</g>');
      continue;
    }

    const isDeployment = nm.shape === 'deployment';
    const r = isDeployment ? 4 : opts.cardStyle === 1 ? 6 : 12;
    if (isDeployment) {
      const d = 6;
      const bevelFill = theme.dark ? 'rgba(148,163,184,0.16)' : 'rgba(15,23,42,0.08)';
      out.push(
        `<path d="M${f(x)} ${f(y)} L${f(x + d)} ${f(y - d)} L${f(x + nw + d)} ${f(y - d)} L${f(x + nw + d)} ${f(y + nh - d)} L${f(x + nw)} ${f(y + nh)} L${f(x + nw)} ${f(y)} Z" fill="${bevelFill}" stroke="${stroke}" stroke-width="1.1"/>`
      );
    }
    out.push(
      `<rect x="${f(x)}" y="${f(y)}" width="${f(nw)}" height="${f(nh)}" rx="${r}" fill="${fill}"${opts.sketchMode ? '' : ` stroke="${stroke}" stroke-width="${resolvedStroke ? 1.55 : theme.nodeStrokeWidth}"`}/>`
    );
    if (opts.sketchMode) {
      if (isAnchor) {
        const h1 = sketchHachurePaths(x, y, nw, nh, `anchor-h1:${nm.id}`, 9, 42);
        const h2 = sketchHachurePaths(x, y, nw, nh, `anchor-h2:${nm.id}`, 9, -42);
        if (h1) out.push(`<path d="${h1}" fill="none" stroke="${anchorHatchCol}" stroke-width="0.7" opacity="0.14"/>`);
        if (h2) out.push(`<path d="${h2}" fill="none" stroke="${anchorHatchCol}" stroke-width="0.7" opacity="0.14"/>`);
      } else {
        const ch = sketchHachurePaths(x, y, nw, nh, `node-hach:${nm.id}`, 11, 42);
        if (ch) out.push(`<path d="${ch}" fill="none" stroke="#64748B" stroke-width="0.65" opacity="0.08"/>`);
      }
      const [p1, p2] = sketchRoundedRectPath(x, y, nw, nh, r, `node:${nm.id}`, 1.65);
      out.push(`<path d="${p1}" fill="none" stroke="${stroke}" stroke-width="${theme.nodeStrokeWidth}"/>`);
      out.push(`<path d="${p2}" fill="none" stroke="${stroke}" stroke-width="${theme.nodeStrokeWidth}" opacity="0.54"/>`);
    }
    if (opts.cardStyle === 1) {
      out.push(`<rect x="${f(x)}" y="${f(y)}" width="4" height="${f(nh)}" rx="2" fill="${resolvedStroke || prov.fg}"/>`);
    }

    const well = opts.cardStyle === 1 ? 28 : 34;
    const wx = x + (opts.cardStyle === 1 ? 11 : 10);
    const wy = y + (nh - well) * 0.5;
    if (official) {
      const wellFill = isAnchor || theme.dark ? '#FFFFFF' : '#F8FAFC';
      const wellStroke = isAnchor || theme.dark ? 'rgba(255,255,255,0.22)' : 'rgba(15,23,42,0.08)';
      out.push(
        `<rect x="${f(wx)}" y="${f(wy)}" width="${well}" height="${well}" rx="${opts.cardStyle === 1 ? 6 : 8}" fill="${wellFill}" stroke="${wellStroke}" stroke-width="0.8"/>`
      );
    } else if (opts.cardStyle === 0) {
      out.push(
        `<rect x="${f(wx)}" y="${f(wy)}" width="${well}" height="${well}" rx="8" fill="${isAnchor ? 'rgba(255,255,255,0.14)' : prov.bg}"/>`
      );
    }
    const pad = official ? (opts.cardStyle === 1 ? 2.5 : 4) : opts.cardStyle === 1 ? 3 : 6;
    out.push(buildIconSvgMarkup(effIcon, glyphCol, wx + pad, wy + pad, well - pad * 2));

    const tx = wx + well + 10;
    const maxTextW = Math.max(24, x + nw - tx - 10);
    if (lines.length === 1) {
      if (subLabel) {
        out.push(
          `<text x="${f(tx)}" y="${f(cy - 2)}" font-family="${escXml(uiFont)}" font-size="12.5" font-weight="600" fill="${isAnchor ? anchorText : theme.nodeText}">${escXml(fitSvgText(lines[0], maxTextW, 7.1))}</text>`
        );
        out.push(
          `<text x="${f(tx)}" y="${f(cy + 14)}" font-family="${escXml(monoFont)}" font-size="10" fill="${isAnchor ? anchorSub : theme.nodeSub}">${escXml(fitSvgText(subLabel, maxTextW, 6.1))}</text>`
        );
      } else {
        out.push(
          `<text x="${f(tx)}" y="${f(cy + 4)}" font-family="${escXml(uiFont)}" font-size="12.5" font-weight="600" fill="${isAnchor ? anchorText : theme.nodeText}">${escXml(fitSvgText(lines[0], maxTextW, 7.1))}</text>`
        );
      }
    } else {
      const lineH = 15;
      const subExtra = subLabel ? 14 : 0;
      const topY = cy - ((lines.length * lineH + subExtra) * 0.5) + 11.5;
      for (let k = 0; k < lines.length; k++) {
        out.push(
          `<text x="${f(tx)}" y="${f(topY + k * lineH)}" font-family="${escXml(uiFont)}" font-size="12.5" font-weight="600" fill="${isAnchor ? anchorText : theme.nodeText}">${escXml(fitSvgText(lines[k], maxTextW, 7.1))}</text>`
        );
      }
      if (subLabel) {
        out.push(
          `<text x="${f(tx)}" y="${f(topY + lines.length * lineH + 2)}" font-family="${escXml(monoFont)}" font-size="10" fill="${isAnchor ? anchorSub : theme.nodeSub}">${escXml(fitSvgText(subLabel, maxTextW, 6.1))}</text>`
        );
      }
    }
    out.push('</g>');
  }

  // Labels
  if (opts.showLabels) {
    const labelCount = Math.floor(geom.labels.length / 7);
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
      const lblOp = isMutedClass(em.cls) ? ' opacity="0.65"' : '';

      out.push(`<g${lblOp}>`);
      if (Math.hypot(lx - ax, ly - ay) > 22) {
        out.push(
          `<line x1="${f(ax)}" y1="${f(ay)}" x2="${f(lx)}" y2="${f(ly)}" stroke="${borderCol}" stroke-width="0.9" stroke-dasharray="2 2"/>`
        );
      }
      const px = lx - lw * 0.5;
      const py = ly - lh * 0.5;
      out.push(
        `<rect x="${f(px)}" y="${f(py)}" width="${f(lw)}" height="${f(lh)}" rx="6" fill="${theme.labelBg}"${opts.sketchMode ? '' : ` stroke="${borderCol}" stroke-width="1"`}/>`
      );
      if (opts.sketchMode) {
        const pillHach = sketchHachurePaths(px, py, lw, lh, `lbl-hach:${ei}`, 7, 42);
        if (pillHach) {
          out.push(`<path d="${pillHach}" fill="none" stroke="${borderCol}" stroke-width="0.65" opacity="0.14"/>`);
        }
        const [p1, p2] = sketchRoundedRectPath(px, py, lw, lh, 6, `lbl:${ei}`, 1.15);
        out.push(`<path d="${p1}" fill="none" stroke="${borderCol}" stroke-width="1"/>`);
        out.push(`<path d="${p2}" fill="none" stroke="${borderCol}" stroke-width="1" opacity="0.54"/>`);
      }
      const lines = em.label.split('\n');
      const lineH = 14;
      const startY = ly - ((lines.length - 1) * lineH) * 0.5;
      for (let k = 0; k < lines.length; k++) {
        out.push(
          `<text x="${f(lx)}" y="${f(startY + k * lineH + 3.5)}" text-anchor="middle" font-family="${escXml(monoFont)}" font-size="10.5" fill="${col}">${escXml(lines[k])}</text>`
        );
      }
      out.push('</g>');
    }
  }

  // Dynamic Legend footer block (when enabled & non-empty)
  if (legend && legendLayout) {
    const legendY = minY + Math.max(150, maxY - minY) + 4;
    const { markup } = buildLegendSvgMarkup(legend, theme, exportMinX, legendY, w, opts.sketchMode);
    out.push(markup);
  }

  out.push('</svg>');
  return out.join('\n');
}

export function exportDiagramSVG(
  filename: string,
  meta: GraphMetadata,
  geom: FrameGeometry,
  bounds: [number, number, number, number],
  opts: RenderOptions
): void {
  const svg = buildSvgString(meta, geom, bounds, opts);
  downloadBlob(new Blob([svg], { type: 'image/svg+xml;charset=utf-8' }), filename);
}

export interface OffscreenRenderOptions {
  animateEdges?: boolean;
  elapsedSec?: number;
  width?: number;
  height?: number;
  camera?: Camera;
}

export function renderOffscreenCanvas(
  meta: GraphMetadata,
  geom: FrameGeometry,
  bounds: [number, number, number, number],
  opts: RenderOptions,
  scale: number,
  extra?: OffscreenRenderOptions
): { canvas: HTMLCanvasElement; w: number; h: number } {
  const theme = THEMES[opts.themeId];
  const animateEdges = extra?.animateEdges ?? false;
  const elapsedSec = extra?.elapsedSec ?? 0;

  if (extra?.width && extra?.height) {
    const w = Math.max(1, Math.round(extra.width));
    const h = Math.max(1, Math.round(extra.height));
    const legend = opts.showLegend ? computeLegendData(meta, theme, opts.classOverrides) : null;
    const legendLayout = legend && !legend.isEmpty ? layoutLegendRows(legend, theme, w - 32) : null;
    const [minX, minY, maxX, maxY] = bounds;
    const cam: Camera = extra.camera ?? {
      x: (minX + maxX) * 0.5,
      y: (minY + maxY) * 0.5,
      zoom: 1,
    };

    const canvas = document.createElement('canvas');
    canvas.width = Math.ceil(w * scale);
    canvas.height = Math.ceil(h * scale);
    const ctx = canvas.getContext('2d')!;
    ctx.scale(scale, scale);
    renderDiagram(ctx, w, h, cam, meta, geom, {
      ...opts,
      animateEdges,
      elapsedSec,
      hoverNode: -1,
      hoverGroup: -1,
    });

    if (legend && legendLayout) {
      drawLegendOnCanvas(ctx, legend, theme, 0, 12, w, opts.sketchMode);
    }

    return { canvas, w, h };
  }

  const [minX, minY, maxX, maxY] = bounds;
  const baseW = Math.max(200, maxX - minX);
  const w = Math.max(baseW, 340);
  const exportMinX = minX - (w - baseW) * 0.5;
  const baseH = Math.max(150, maxY - minY);
  const legend = opts.showLegend ? computeLegendData(meta, theme, opts.classOverrides) : null;
  const legendLayout = legend && !legend.isEmpty ? layoutLegendRows(legend, theme, w - 32) : null;
  const extraH = legendLayout ? legendLayout.totalH + 18 : 0;
  const h = baseH + extraH;

  const canvas = document.createElement('canvas');
  canvas.width = Math.ceil(w * scale);
  canvas.height = Math.ceil(h * scale);
  const ctx = canvas.getContext('2d')!;
  ctx.scale(scale, scale);
  renderDiagram(
    ctx,
    w,
    h,
    { x: exportMinX + w * 0.5, y: minY + h * 0.5, zoom: 1 },
    meta,
    geom,
    { ...opts, animateEdges, elapsedSec, hoverNode: -1, hoverGroup: -1 }
  );

  if (legend && legendLayout) {
    ctx.save();
    ctx.translate(-exportMinX, -minY);
    drawLegendOnCanvas(ctx, legend, theme, exportMinX, minY + baseH + 4, w, opts.sketchMode);
    ctx.restore();
  }

  return { canvas, w, h };
}

export interface RenderDataUrlOptions extends OffscreenRenderOptions {
  scale?: number;
}

export function renderDiagramToDataUrl(
  meta: GraphMetadata,
  geom: FrameGeometry,
  bounds: [number, number, number, number],
  opts: RenderOptions,
  exportOpts?: RenderDataUrlOptions
): string {
  const scale = exportOpts?.scale ?? 2;
  const { canvas } = renderOffscreenCanvas(meta, geom, bounds, opts, scale, exportOpts);
  return canvas.toDataURL('image/png');
}

export function exportDiagramPNG(
  filename: string,
  meta: GraphMetadata,
  geom: FrameGeometry,
  bounds: [number, number, number, number],
  opts: RenderOptions,
  exportOpts?: RenderDataUrlOptions
): void {
  const scale = exportOpts?.scale ?? 2;
  const { canvas } = renderOffscreenCanvas(meta, geom, bounds, opts, scale, exportOpts);
  canvas.toBlob((blob) => {
    if (blob) downloadBlob(blob, filename);
  }, 'image/png');
}

/** Build a valid single-page PDF wrapping a crisp 3x JPEG image (zero external deps). */
export function buildPdfBytes(jpegBytes: Uint8Array, imgW: number, imgH: number, pageW: number, pageH: number): Uint8Array {
  const pw = Math.max(100, Math.ceil(pageW * 0.75));
  const ph = Math.max(100, Math.ceil(pageH * 0.75));
  const enc = new TextEncoder();
  const chunks: Uint8Array[] = [];
  const offsets: number[] = [0];
  let pos = 0;

  const pushStr = (s: string) => {
    const u = enc.encode(s);
    chunks.push(u);
    pos += u.length;
  };
  const pushObj = (id: number, body: Uint8Array) => {
    offsets[id] = pos;
    pushStr(`${id} 0 obj\n`);
    chunks.push(body);
    pos += body.length;
    pushStr('\nendobj\n');
  };

  pushStr('%PDF-1.4\n');
  pushObj(1, enc.encode('<< /Type /Catalog /Pages 2 0 R >>'));
  pushObj(2, enc.encode('<< /Type /Pages /Kids [3 0 R] /Count 1 >>'));
  pushObj(
    3,
    enc.encode(
      `<< /Type /Page /Parent 2 0 R /MediaBox [0 0 ${pw} ${ph}] /Resources << /XObject << /Im0 4 0 R >> >> /Contents 5 0 R >>`
    )
  );

  const imgHead = enc.encode(
    `<< /Type /XObject /Subtype /Image /Width ${imgW} /Height ${imgH} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /DCTDecode /Length ${jpegBytes.length} >>\nstream\n`
  );
  const imgFoot = enc.encode('\nendstream');
  const obj4 = new Uint8Array(imgHead.length + jpegBytes.length + imgFoot.length);
  obj4.set(imgHead, 0);
  obj4.set(jpegBytes, imgHead.length);
  obj4.set(imgFoot, imgHead.length + jpegBytes.length);
  pushObj(4, obj4);

  const content = `q ${pw} 0 0 ${ph} 0 0 cm /Im0 Do Q`;
  pushObj(5, enc.encode(`<< /Length ${content.length} >>\nstream\n${content}\nendstream`));

  const xrefPos = pos;
  pushStr('xref\n0 6\n0000000000 65535 f \n');
  for (let i = 1; i <= 5; i++) {
    pushStr(`${String(offsets[i]).padStart(10, '0')} 00000 n \n`);
  }
  pushStr(`trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n${xrefPos}\n%%EOF`);

  const merged = new Uint8Array(pos);
  let cursor = 0;
  for (const c of chunks) {
    merged.set(c, cursor);
    cursor += c.length;
  }
  return merged;
}

export function exportDiagramPDF(
  filename: string,
  meta: GraphMetadata,
  geom: FrameGeometry,
  bounds: [number, number, number, number],
  opts: RenderOptions
): void {
  const { canvas, w, h } = renderOffscreenCanvas(meta, geom, bounds, opts, 3);
  const dataUrl = canvas.toDataURL('image/jpeg', 0.95);
  const bin = atob(dataUrl.split(',')[1]);
  const bytes = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) bytes[i] = bin.charCodeAt(i);
  const pdf = buildPdfBytes(bytes, canvas.width, canvas.height, w, h);
  downloadBlob(new Blob([pdf.buffer as ArrayBuffer], { type: 'application/pdf' }), filename);
}
