/**
 * Canvas-agnostic headless layout, camera, URL encoding, and SVG rendering helpers
 * shared between the interactive Studio (`TopoApp.tsx`), embed controller, and Node CLI.
 */
import {
  DEFAULT_BEBOU_CONFIG,
  detectDiagramSyntax,
  emptyParsedBebouConfig,
  parseBebouConfig,
  resolveConfigFromTags,
  type BebouDiagramConfig,
} from './bebouTags';
import { buildSvgString, type RenderDataUrlOptions } from './export';
import { iconSubLabel } from './icons';
import { SKETCH_FONT_FAMILY, buildClassPalette } from './semantics';
import { FORCE_PRESETS, THEMES } from './themes';
import type {
  Camera,
  FrameGeometry,
  GraphMetadata,
  NodeCardStyle,
  RenderOptions,
  RoutingMode,
  ThemeId,
} from './types';
import { TopoEngineClient, type TopoEngineCreateOptions } from './wasm';

export type Bounds = [number, number, number, number];

export interface DiagramsStateSnapshot {
  theme: ThemeId;
  routing: RoutingMode;
  cardStyle: NodeCardStyle;
  sketchMode: boolean;
  showGrid: boolean;
  showEdgeLabels: boolean;
  showLegend: boolean;
  animateEdges: boolean;
  nodeCount: number;
  edgeCount: number;
}

export interface DiagramsController {
  ready: true;
  load: (
    source: string,
    opts?: { preservePositions?: boolean; settleTicks?: number }
  ) => Promise<GraphMetadata>;
  setCamera: (cam: Partial<Camera>) => void;
  fitView: (padding?: number) => void;
  getCamera: () => Camera;
  getBounds: () => Bounds | null;
  setElapsed: (sec: number | null) => void;
  renderFrame: (sec?: number) => void;
  exportSVG: () => string;
  exportPNGDataUrl: (opts?: RenderDataUrlOptions) => string;
  getState: () => DiagramsStateSnapshot;
}

declare global {
  interface Window {
    __diagrams?: DiagramsController;
  }
}

export interface ParsedDiagramUrlParams {
  embed: boolean;
  source: string | null;
  theme: ThemeId | null;
}

export function parseDiagramUrlParams(search: string, hash: string): ParsedDiagramUrlParams {
  const qs = new URLSearchParams(search.startsWith('?') ? search.slice(1) : search);
  const embedRaw = (qs.get('embed') ?? '').trim().toLowerCase();
  const embed = embedRaw === '1' || embedRaw === 'true';

  const themeRaw = (qs.get('theme') ?? '').trim().toLowerCase();
  const theme = isValidThemeId(themeRaw) ? themeRaw : null;

  let rawD2: string | null = null;
  const hashBody = hash.startsWith('#') ? hash.slice(1) : hash;
  const hashMatch = /(?:^|&)d2=([^&]*)/.exec(hashBody);
  if (hashMatch && hashMatch[1] !== undefined) {
    rawD2 = hashMatch[1];
  } else {
    const searchMatch = /(?:^|[?&])d2=([^&]*)/.exec(search);
    if (searchMatch && searchMatch[1] !== undefined) {
      rawD2 = searchMatch[1];
    }
  }

  const decoded = rawD2 !== null ? decodeDiagramParam(rawD2) : null;
  const source = decoded !== null && decoded.trim().length > 0 ? decoded : null;

  return { embed, source, theme };
}

export interface FitCameraOptions {
  padding?: number;
  padTop?: number;
  padBottom?: number;
  padSide?: number;
  minZoom?: number;
  maxZoom?: number;
}

const VALID_THEME_IDS: ReadonlySet<string> = new Set<ThemeId>([
  'swiss',
  'bento',
  'blueprint',
  'paper',
  'darkops',
]);

export function isValidThemeId(value: string | null | undefined): value is ThemeId {
  return typeof value === 'string' && VALID_THEME_IDS.has(value);
}

/**
 * Fallback character width estimator used when no Canvas 2D context is available (e.g. headless Node).
 */
function estimateTextWidth(text: string, font: string): number {
  const pxMatch = /(\d+(?:\.\d+)?)px/.exec(font);
  const px = pxMatch ? Number.parseFloat(pxMatch[1]) : 12;
  const isMono = /monospace|mono|menlo/i.test(font);
  const isBold = /\b[67]00\b/.test(font);
  const isSketch = font.includes('Virgil') || font.includes('Chalkboard');
  const ratio = isMono ? 0.61 : isBold ? 0.58 : 0.54;
  return text.length * px * ratio * (isSketch ? 1.05 : 1);
}

function measureTextWidth(
  ctx: CanvasRenderingContext2D | null | undefined,
  text: string,
  font: string
): number {
  if (ctx) {
    ctx.font = font;
    return ctx.measureText(text).width;
  }
  return estimateTextWidth(text, font);
}

export function syncLabelSizesToEngine(
  engine: TopoEngineClient,
  meta: GraphMetadata,
  sketch: boolean,
  ctx?: CanvasRenderingContext2D | null
): void {
  if (!meta.edges.length) return;
  const font = sketch
    ? `600 10.5px ${SKETCH_FONT_FAMILY}`
    : '500 10.5px ui-monospace, "SF Mono", Menlo, monospace';
  ctx?.save();
  if (ctx) ctx.font = font;
  const widths = new Float32Array(meta.edges.length);
  const heights = new Float32Array(meta.edges.length);
  for (let i = 0; i < meta.edges.length; i++) {
    const lbl = meta.edges[i].label;
    if (lbl) {
      const lines = lbl.split('\n');
      let maxW = 0;
      for (const line of lines) {
        maxW = Math.max(maxW, ctx ? ctx.measureText(line).width : estimateTextWidth(line, font));
      }
      widths[i] = Math.ceil(maxW + 16);
      heights[i] = 20 + Math.max(0, lines.length - 1) * 14;
    }
  }
  ctx?.restore();
  engine.setLabelSizes(widths, heights);
}

export function syncNodeSizesToEngine(
  engine: TopoEngineClient,
  meta: GraphMetadata,
  style: NodeCardStyle,
  sketch: boolean,
  ctx?: CanvasRenderingContext2D | null
): void {
  if (!meta.nodes.length) return;
  ctx?.save();
  const widths = new Float32Array(meta.nodes.length);
  const heights = new Float32Array(meta.nodes.length);
  const titleFont =
    style === 2
      ? sketch
        ? `600 12px ${SKETCH_FONT_FAMILY}`
        : '600 12px -apple-system, BlinkMacSystemFont, "SF Pro Text", system-ui, sans-serif'
      : sketch
        ? `600 12.5px ${SKETCH_FONT_FAMILY}`
        : '600 12.5px -apple-system, BlinkMacSystemFont, "SF Pro Text", system-ui, sans-serif';
  const subFont = sketch
    ? `500 10px ${SKETCH_FONT_FAMILY}`
    : '500 10px ui-monospace, "SF Mono", monospace';
  const classHeaderFont = sketch
    ? `700 12.5px ${SKETCH_FONT_FAMILY}`
    : '700 12.5px -apple-system, BlinkMacSystemFont, "SF Pro Text", system-ui, sans-serif';
  const classMemberFont = sketch
    ? `500 10.5px ${SKETCH_FONT_FAMILY}`
    : '500 10.5px ui-monospace, "SF Mono", Menlo, monospace';

  for (let i = 0; i < meta.nodes.length; i++) {
    const nm = meta.nodes[i];
    const fields = nm.fields ?? [];
    const methods = nm.methods ?? [];
    if (nm.shape === 'class' || fields.length > 0 || methods.length > 0) {
      let maxW = measureTextWidth(ctx, nm.label, classHeaderFont);
      if (nm.stereotype) {
        maxW = Math.max(maxW, measureTextWidth(ctx, `«${nm.stereotype}»`, classMemberFont));
      }
      for (const f of fields) maxW = Math.max(maxW, measureTextWidth(ctx, f, classMemberFont));
      for (const m of methods) maxW = Math.max(maxW, measureTextWidth(ctx, m, classMemberFont));
      const headerH = nm.stereotype ? 44 : 32;
      const fieldsH = fields.length > 0 ? fields.length * 16 + 12 : 0;
      const methodsH = methods.length > 0 ? methods.length * 16 + 12 : 0;
      widths[i] = Math.max(168, Math.min(340, Math.ceil(maxW + 26)));
      heights[i] = Math.max(54, headerH + fieldsH + methodsH);
      continue;
    }
    const lines = nm.label.split('\n');
    const extraH = Math.max(0, lines.length - 1) * 15;
    let maxLineW = 0;
    for (const line of lines) {
      maxLineW = Math.max(maxLineW, measureTextWidth(ctx, line, titleFont));
    }
    if (style === 2) {
      widths[i] = Math.max(112, Math.min(280, Math.ceil(maxLineW + 24)));
      heights[i] = 82 + extraH;
    } else {
      const subW = measureTextWidth(ctx, iconSubLabel(nm.icon, nm.shape, nm.stereotype), subFont);
      const textStartPad = style === 1 ? 49 : 54;
      const minW = style === 1 ? 144 : 152;
      widths[i] = Math.max(minW, Math.min(300, Math.ceil(textStartPad + Math.max(maxLineW, subW) + 14)));
      heights[i] = (style === 1 ? 48 : 54) + extraH;
    }
  }
  ctx?.restore();
  engine.setNodeSizes(widths, heights);
}

/**
 * Compute a camera centered on `bounds` that fits cleanly inside `(viewportWidth, viewportHeight)`.
 */
export function computeFitCamera(
  bounds: Bounds,
  viewportWidth: number,
  viewportHeight: number,
  opts?: FitCameraOptions
): Camera {
  const [minX, minY, maxX, maxY] = bounds;
  const bw = Math.max(120, maxX - minX);
  const bh = Math.max(100, maxY - minY);
  const basePad = opts?.padding;
  const padTop = opts?.padTop ?? basePad ?? 28;
  const padBottom = opts?.padBottom ?? basePad ?? 56;
  const padSide = opts?.padSide ?? basePad ?? 36;
  const minZoom = opts?.minZoom ?? 0.15;
  const maxZoom = opts?.maxZoom ?? 1.22;

  const availW = Math.max(80, viewportWidth - padSide * 2);
  const availH = Math.max(80, viewportHeight - padTop - padBottom);
  const zoom = Math.max(minZoom, Math.min(maxZoom, Math.min(availW / bw, availH / bh)));
  return {
    x: (minX + maxX) * 0.5,
    y: (minY + maxY) * 0.5 - ((padTop - padBottom) * 0.5) / zoom,
    zoom,
  };
}

/**
 * Encode diagram source text into a compact UTF-8 base64url string suitable for `#d2=` / `?d2=` URLs.
 */
export function encodeDiagramParam(source: string): string {
  const bytes = new TextEncoder().encode(source);
  let binary = '';
  const chunkSize = 0x8000;
  for (let i = 0; i < bytes.length; i += chunkSize) {
    const chunk = bytes.subarray(i, Math.min(i + chunkSize, bytes.length));
    binary += String.fromCharCode(...chunk);
  }
  return btoa(binary).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
}

/**
 * Decode a UTF-8 base64url string from `#d2=` / `?d2=` back into diagram source text.
 * Returns `null` if the input is malformed.
 */
export function decodeDiagramParam(param: string): string | null {
  if (typeof param !== 'string') return null;
  let cleaned = param.trim();
  if (!cleaned) return '';
  // Guard against URI-escaped base64url characters if passed raw from a hash/query fragment
  if (cleaned.includes('%')) {
    try {
      cleaned = decodeURIComponent(cleaned);
    } catch {
      return null;
    }
  }
  if (!/^[A-Za-z0-9\-_]+={0,2}$/.test(cleaned)) return null;
  const base64 = cleaned.replace(/-/g, '+').replace(/_/g, '/');
  const padLen = (4 - (base64.length % 4)) % 4;
  if (padLen === 3) return null;
  try {
    const binary = atob(base64 + '='.repeat(padLen));
    const bytes = new Uint8Array(binary.length);
    for (let i = 0; i < binary.length; i++) {
      bytes[i] = binary.charCodeAt(i);
    }
    return new TextDecoder('utf-8', { fatal: true }).decode(bytes);
  } catch {
    return null;
  }
}

/**
 * Advance the WASM force engine until layout energy settles or `maxTicks` is reached.
 */
export function settleEngineLayout(engine: TopoEngineClient, maxTicks = 240): void {
  const stepBatch = 10;
  let remaining = Math.max(0, Math.floor(maxTicks));
  while (remaining > 0) {
    const steps = Math.min(stepBatch, remaining);
    const changed = engine.tick(steps);
    remaining -= steps;
    if (!changed || (engine.alpha() < 0.005 && engine.lastRms() < 0.08)) {
      break;
    }
  }
}

export interface HeadlessLayoutOptions {
  theme?: ThemeId;
  preservePositions?: boolean;
  settleTicks?: number;
  ctx?: CanvasRenderingContext2D | null;
}

export interface HeadlessLayoutResult {
  meta: GraphMetadata;
  geom: FrameGeometry;
  bounds: Bounds;
  config: BebouDiagramConfig;
  renderOpts: RenderOptions;
}

/**
 * Load, configure via `@bebou` tags, measure, and settle a diagram on an existing WASM engine client.
 */
export function layoutDiagramHeadless(
  engine: TopoEngineClient,
  source: string,
  opts?: HeadlessLayoutOptions
): HeadlessLayoutResult {
  const syntax = detectDiagramSyntax(source);
  const parsedTags = parseBebouConfig(source, syntax);
  const baseTheme: ThemeId = opts?.theme && !parsedTags.theme ? opts.theme : DEFAULT_BEBOU_CONFIG.theme;
  const baseCfg: BebouDiagramConfig = {
    ...DEFAULT_BEBOU_CONFIG,
    theme: baseTheme,
    forces: { ...FORCE_PRESETS[DEFAULT_BEBOU_CONFIG.preset].params },
    classOverrides: {},
  };
  const resolved = resolveConfigFromTags(baseCfg, emptyParsedBebouConfig(), parsedTags);
  const config = resolved.config;

  engine.applyLayoutConfig(config.forces, config.routing, config.card);
  const effectivePreserve = Boolean(opts?.preservePositions) && !resolved.reseedRecommended;
  const meta = engine.loadD2(source, effectivePreserve);
  syncNodeSizesToEngine(engine, meta, config.card, config.sketch, opts?.ctx);
  syncLabelSizesToEngine(engine, meta, config.sketch, opts?.ctx);
  settleEngineLayout(engine, opts?.settleTicks ?? 240);

  const geom = engine.snapshot();
  const bounds = engine.bounds();
  const classColors = buildClassPalette(meta, THEMES[config.theme], config.classOverrides).colorByKey;
  const renderOpts: RenderOptions = {
    themeId: config.theme,
    cardStyle: config.card,
    showGrid: config.grid,
    showLabels: config.labels,
    showLegend: config.legend,
    animateEdges: false,
    sketchMode: config.sketch,
    hoverNode: -1,
    hoverGroup: -1,
    elapsedSec: 0,
    classOverrides: config.classOverrides,
    classColors,
  };

  return { meta, geom, bounds, config, renderOpts };
}

export interface HeadlessSvgOptions extends HeadlessLayoutOptions, TopoEngineCreateOptions {}

/**
 * One-shot headless SVG renderer (works in Node with zero browser via WASM `initSync`).
 */
export async function renderHeadlessSvg(
  source: string,
  opts?: HeadlessSvgOptions
): Promise<{ svg: string; meta: GraphMetadata; bounds: Bounds; config: BebouDiagramConfig }> {
  const engine = await TopoEngineClient.create(opts);
  try {
    const result = layoutDiagramHeadless(engine, source, opts);
    const svg = buildSvgString(result.meta, result.geom, result.bounds, result.renderOpts);
    return { svg, meta: result.meta, bounds: result.bounds, config: result.config };
  } finally {
    engine.dispose();
  }
}
