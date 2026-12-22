import { normalizeClassKey } from './semantics';
import { FORCE_PRESETS } from './themes';
import type {
  DiagramSyntax,
  FlowAxis,
  ForceParams,
  FrameGeometry,
  GraphMetadata,
  NodeCardStyle,
  PresetId,
  RoutingMode,
  ThemeId,
} from './types';

export interface PinnedNodePosition {
  id: string;
  x: number;
  y: number;
}

export interface ScalarBebouConfig {
  theme: ThemeId;
  routing: RoutingMode;
  card: NodeCardStyle;
  sketch: boolean;
  grid: boolean;
  labels: boolean;
  legend: boolean;
  animate: boolean;
  preset: PresetId;
}

/** Partial diagram settings parsed from `@bebou` comment tags in source. */
export interface ParsedBebouConfig extends Partial<ScalarBebouConfig> {
  flow?: FlowAxis;
  repulsion?: number;
  springLen?: number;
  groupCohesion?: number;
  zoneGap?: number;
  flowBias?: number;
  edgeRepulsion?: number;
  colors: Record<string, string>;
}

/** Full live diagram configuration managed by the studio UI. */
export interface BebouDiagramConfig extends ScalarBebouConfig {
  forces: ForceParams;
  classOverrides: Record<string, string>;
}

export interface ResolvedConfigResult {
  config: BebouDiagramConfig;
  layoutChanged: boolean;
  reseedRecommended: boolean;
  routingChanged: boolean;
  cardStyleChanged: boolean;
  sketchChanged: boolean;
}

export const DEFAULT_BEBOU_CONFIG: ScalarBebouConfig = {
  theme: 'swiss',
  routing: 0,
  card: 0,
  sketch: false,
  grid: true,
  labels: true,
  legend: true,
  animate: true,
  preset: 1,
};

const MAX_COORD_ABS = 100_000;
const FLOAT_RE = /^[+-]?(?:\d+\.?\d*|\.\d+)(?:[eE][+-]?\d+)?$/;
const HEX_COLOR_RE = /^#(?:[0-9a-fA-F]{3}|[0-9a-fA-F]{6})$/;
const PALETTE_SWATCH_COUNT = 15;
const FLOAT_EPS = 1e-4;

const THEME_IDS: readonly ThemeId[] = ['swiss', 'bento', 'blueprint', 'paper', 'darkops'];

const ROUTING_NAMES: Record<RoutingMode, string> = { 0: 'step', 1: 'curved' };
const CARD_NAMES: Record<NodeCardStyle, string> = { 0: 'bento', 1: 'stripe', 2: 'icon' };
const PRESET_NAMES: Record<PresetId, string> = {
  0: 'organic',
  1: 'clustered',
  2: 'flow',
  3: 'stack',
};
const FLOW_NAMES: Record<FlowAxis, string> = { 0: 'free', 1: 'lr', 2: 'tb' };

function roundCoord(v: number): number {
  const r = Math.round(v);
  return r === 0 ? 0 : r;
}

function clamp(v: number, min: number, max: number): number {
  return Math.max(min, Math.min(max, v));
}

function formatFloat(v: number, decimals = 2): string {
  const n = Number(v.toFixed(decimals));
  return Object.is(n, -0) ? '0' : String(n);
}

function commentPrefix(syntax: DiagramSyntax): string {
  return syntax === 'mermaid' ? '%%' : '#';
}

/**
 * Detect whether diagram source is Mermaid or D2 (mirrors `engine/src/mermaid.rs::is_mermaid_source`).
 */
export function detectDiagramSyntax(source: string): DiagramSyntax {
  for (const rawLine of source.split(/\r?\n/)) {
    const line = rawLine.trim();
    if (!line || line.startsWith('%%')) continue;
    const tokens = line.split(/\s+/);
    const first = tokens[0] ?? '';
    if (
      first === 'flowchart' ||
      first === 'classDiagram' ||
      first === 'classDiagram-v2' ||
      first === 'C4Context' ||
      first === 'C4Container' ||
      first === 'C4Component' ||
      first === 'C4Deployment' ||
      first === 'C4Dynamic'
    ) {
      return 'mermaid';
    }
    if (first === 'graph') {
      const second = (tokens[1] ?? '').toUpperCase();
      if (
        second === 'LR' ||
        second === 'RL' ||
        second === 'TD' ||
        second === 'TB' ||
        second === 'BT'
      ) {
        return 'mermaid';
      }
    }
    return 'd2';
  }
  return 'd2';
}

export function emptyParsedBebouConfig(): ParsedBebouConfig {
  return { colors: {} };
}

/**
 * Strip the `@bebou` namespace prefix (`@bebou ...` or `@bebou:...`) from a comment body.
 * Returns null if the comment is not a `@bebou` tag.
 */
function stripBebouNamespace(commentBody: string): string | null {
  const trimmed = commentBody.trim();
  if (!trimmed.startsWith('@bebou')) return null;
  const after = trimmed.slice('@bebou'.length);
  if (after.startsWith(':')) {
    return after.slice(1).trimStart();
  }
  if (/^\s/.test(after)) {
    return after.trimStart();
  }
  return null;
}

/**
 * Parse a Bebou position tag from the comment body (after `#` or `%%`).
 * Canonical syntax: `@bebou pos <node_id>: <x>,<y>` (also accepts `@bebou:pos <node_id>: <x>,<y>`).
 */
export function parseBebouPosTag(commentBody: string): PinnedNodePosition | null {
  let rest = stripBebouNamespace(commentBody);
  if (rest === null || !rest.startsWith('pos')) return null;
  rest = rest.slice('pos'.length);
  if (!/^\s/.test(rest)) return null;
  rest = rest.trim();

  const colonIdx = rest.lastIndexOf(':');
  if (colonIdx <= 0) return null;

  const id = rest.slice(0, colonIdx).trim();
  if (!id) return null;

  const coordsRaw = rest.slice(colonIdx + 1);
  const parts = coordsRaw.split(',');
  if (parts.length !== 2) return null;

  const xStr = parts[0].trim();
  const yStr = parts[1].trim();
  if (!FLOAT_RE.test(xStr) || !FLOAT_RE.test(yStr)) return null;

  const x = Number(xStr);
  const y = Number(yStr);
  if (!Number.isFinite(x) || !Number.isFinite(y)) return null;
  if (Math.abs(x) > MAX_COORD_ABS || Math.abs(y) > MAX_COORD_ABS) return null;

  return { id, x, y };
}

function parseBoolValue(raw: string): boolean | null {
  const v = raw.trim().toLowerCase();
  if (v === 'on' || v === 'true' || v === 'yes' || v === '1') return true;
  if (v === 'off' || v === 'false' || v === 'no' || v === '0') return false;
  return null;
}

function parseFiniteFloat(raw: string): number | null {
  const t = raw.trim();
  if (!FLOAT_RE.test(t)) return null;
  const n = Number(t);
  return Number.isFinite(n) ? n : null;
}

export function normalizeBebouColorValue(raw: string): string | null {
  const t = raw.trim();
  if (!t) return null;
  const lower = t.toLowerCase();
  if (lower.startsWith('palette:')) {
    const idxStr = lower.slice('palette:'.length).trim();
    if (!/^\d+$/.test(idxStr)) return null;
    const idx = Number.parseInt(idxStr, 10);
    if (idx >= 0 && idx < PALETTE_SWATCH_COUNT) {
      return `palette:${idx}`;
    }
    return null;
  }
  if (HEX_COLOR_RE.test(t)) {
    const hex = t.slice(1);
    if (hex.length === 3) {
      return `#${hex[0]}${hex[0]}${hex[1]}${hex[1]}${hex[2]}${hex[2]}`.toUpperCase();
    }
    return `#${hex}`.toUpperCase();
  }
  return null;
}

type ParsedTagScope = 'pos' | 'config';

interface ParsedManagedTag {
  scope: ParsedTagScope;
  /** Unique dedup key: e.g. `pos:cdn`, `theme`, `repulsion`, `color:network` */
  key: string;
  /** Optional typed payload for config / pos readers */
  apply?: (cfg: ParsedBebouConfig) => void;
  pos?: PinnedNodePosition;
}

function parseManagedBebouTag(commentBody: string): ParsedManagedTag | null {
  const body = stripBebouNamespace(commentBody);
  if (body === null || !body) return null;

  // 1. `@bebou pos <node_id>: <x>,<y>`
  const pos = parseBebouPosTag(commentBody);
  if (pos) {
    return { scope: 'pos', key: `pos:${pos.id}`, pos };
  }

  // 2. `@bebou color <class>: <palette:0..14 | #RRGGBB>` (supports `:` inside class names)
  if (/^color(?=\s)/i.test(body)) {
    const rest = body.slice('color'.length).trim();
    const lastColon = rest.lastIndexOf(':');
    if (lastColon <= 0) return null;

    let splitIdx = -1;
    let colorVal = normalizeBebouColorValue(rest.slice(lastColon + 1));
    if (colorVal) {
      splitIdx = lastColon;
    } else {
      const prevColon = rest.lastIndexOf(':', lastColon - 1);
      if (prevColon > 0) {
        colorVal = normalizeBebouColorValue(rest.slice(prevColon + 1));
        if (colorVal) splitIdx = prevColon;
      }
    }
    if (splitIdx <= 0 || !colorVal) return null;

    const rawCls = rest.slice(0, splitIdx).trim();
    const clsKey = normalizeClassKey(rawCls);
    if (!clsKey || /[\r\n]/.test(clsKey)) return null;
    return {
      scope: 'config',
      key: `color:${clsKey}`,
      apply: (cfg) => {
        cfg.colors[clsKey] = colorVal;
      },
    };
  }

  // 3. Scalar config tags `@bebou <key>: <value>`
  const colonIdx = body.indexOf(':');
  if (colonIdx <= 0) return null;
  const rawKey = body.slice(0, colonIdx).trim().toLowerCase();
  const rawVal = body.slice(colonIdx + 1).trim();
  if (!rawVal) return null;

  switch (rawKey) {
    case 'theme': {
      const v = rawVal.toLowerCase() as ThemeId;
      if (!THEME_IDS.includes(v)) return null;
      return {
        scope: 'config',
        key: 'theme',
        apply: (cfg) => {
          cfg.theme = v;
        },
      };
    }
    case 'routing': {
      const v = rawVal.toLowerCase();
      let mode: RoutingMode | null = null;
      if (v === 'step' || v === 'ortho' || v === 'orthogonal') mode = 0;
      else if (v === 'curved' || v === 'curve') mode = 1;
      if (mode === null) return null;
      return {
        scope: 'config',
        key: 'routing',
        apply: (cfg) => {
          cfg.routing = mode;
        },
      };
    }
    case 'card':
    case 'card-style': {
      const v = rawVal.toLowerCase();
      let style: NodeCardStyle | null = null;
      if (v === 'bento') style = 0;
      else if (v === 'stripe') style = 1;
      else if (v === 'icon') style = 2;
      if (style === null) return null;
      return {
        scope: 'config',
        key: 'card',
        apply: (cfg) => {
          cfg.card = style;
        },
      };
    }
    case 'sketch': {
      const b = parseBoolValue(rawVal);
      if (b === null) return null;
      return {
        scope: 'config',
        key: 'sketch',
        apply: (cfg) => {
          cfg.sketch = b;
        },
      };
    }
    case 'grid': {
      const b = parseBoolValue(rawVal);
      if (b === null) return null;
      return {
        scope: 'config',
        key: 'grid',
        apply: (cfg) => {
          cfg.grid = b;
        },
      };
    }
    case 'labels': {
      const b = parseBoolValue(rawVal);
      if (b === null) return null;
      return {
        scope: 'config',
        key: 'labels',
        apply: (cfg) => {
          cfg.labels = b;
        },
      };
    }
    case 'legend': {
      const b = parseBoolValue(rawVal);
      if (b === null) return null;
      return {
        scope: 'config',
        key: 'legend',
        apply: (cfg) => {
          cfg.legend = b;
        },
      };
    }
    case 'animate': {
      const b = parseBoolValue(rawVal);
      if (b === null) return null;
      return {
        scope: 'config',
        key: 'animate',
        apply: (cfg) => {
          cfg.animate = b;
        },
      };
    }
    case 'preset': {
      const v = rawVal.toLowerCase();
      let preset: PresetId | null = null;
      if (v === 'organic') preset = 0;
      else if (v === 'clustered' || v === 'zones') preset = 1;
      else if (v === 'flow' || v === 'flow-lr' || v === 'lr') preset = 2;
      else if (v === 'stack' || v === 'pedagogic' || v === 'flow-tb' || v === 'tb') preset = 3;
      if (preset === null) return null;
      return {
        scope: 'config',
        key: 'preset',
        apply: (cfg) => {
          cfg.preset = preset;
        },
      };
    }
    case 'flow':
    case 'flow-axis': {
      const v = rawVal.toLowerCase();
      let axis: FlowAxis | null = null;
      if (v === 'free' || v === 'none') axis = 0;
      else if (v === 'lr' || v === 'left-to-right') axis = 1;
      else if (v === 'tb' || v === 'top-to-bottom') axis = 2;
      if (axis === null) return null;
      return {
        scope: 'config',
        key: 'flow',
        apply: (cfg) => {
          cfg.flow = axis;
        },
      };
    }
    case 'repulsion': {
      const n = parseFiniteFloat(rawVal);
      if (n === null) return null;
      const clamped = clamp(n, 800, 12000);
      return {
        scope: 'config',
        key: 'repulsion',
        apply: (cfg) => {
          cfg.repulsion = clamped;
        },
      };
    }
    case 'edge-length':
    case 'spring-len': {
      const n = parseFiniteFloat(rawVal);
      if (n === null) return null;
      const clamped = clamp(n, 85, 340);
      return {
        scope: 'config',
        key: 'edge-length',
        apply: (cfg) => {
          cfg.springLen = clamped;
        },
      };
    }
    case 'group-tightness':
    case 'group-cohesion': {
      const n = parseFiniteFloat(rawVal);
      if (n === null) return null;
      const clamped = clamp(n, 0.02, 0.7);
      return {
        scope: 'config',
        key: 'group-tightness',
        apply: (cfg) => {
          cfg.groupCohesion = clamped;
        },
      };
    }
    case 'group-gap':
    case 'zone-gap': {
      const n = parseFiniteFloat(rawVal);
      if (n === null) return null;
      const clamped = clamp(n, 16, 140);
      return {
        scope: 'config',
        key: 'group-gap',
        apply: (cfg) => {
          cfg.zoneGap = clamped;
        },
      };
    }
    case 'flow-gravity':
    case 'flow-bias': {
      const n = parseFiniteFloat(rawVal);
      if (n === null) return null;
      const clamped = clamp(n, 0, 1);
      return {
        scope: 'config',
        key: 'flow-gravity',
        apply: (cfg) => {
          cfg.flowBias = clamped;
        },
      };
    }
    case 'edge-clearance':
    case 'edge-repulsion': {
      const n = parseFiniteFloat(rawVal);
      if (n === null) return null;
      const clamped = clamp(n, 0, 2.5);
      return {
        scope: 'config',
        key: 'edge-clearance',
        apply: (cfg) => {
          cfg.edgeRepulsion = clamped;
        },
      };
    }
    default:
      return null;
  }
}

/** Format a single `@bebou pos` comment tag for the given diagram syntax. */
export function formatBebouPosTag(
  id: string,
  x: number,
  y: number,
  syntax: DiagramSyntax = 'd2'
): string | null {
  const cleanId = id.trim();
  if (!cleanId || /[\r\n]/.test(cleanId)) return null;
  if (!Number.isFinite(x) || !Number.isFinite(y)) return null;
  if (Math.abs(x) > MAX_COORD_ABS || Math.abs(y) > MAX_COORD_ABS) return null;
  return `${commentPrefix(syntax)} @bebou pos ${cleanId}: ${roundCoord(x)},${roundCoord(y)}`;
}

/** Extract all currently pinned nodes and their world `(x, y)` coordinates from engine geometry. */
export function collectPinnedPositions(
  meta: GraphMetadata,
  geom: FrameGeometry
): PinnedNodePosition[] {
  const out: PinnedNodePosition[] = [];
  const count = Math.min(meta.nodes.length, Math.floor(geom.nodes.length / 5));
  for (let i = 0; i < count; i++) {
    const b = i * 5;
    if (geom.nodes[b + 4] > 0.5) {
      const x = geom.nodes[b];
      const y = geom.nodes[b + 1];
      if (Number.isFinite(x) && Number.isFinite(y)) {
        out.push({ id: meta.nodes[i].id, x, y });
      }
    }
  }
  return out;
}

interface QuoteState {
  inDouble: boolean;
  inSingle: boolean;
}

/**
 * Find the start index of a comment (`#` for D2, `%%` for Mermaid) outside quoted strings,
 * updating `state` in place so multiline quoted strings carry quote state across lines.
 * Returns -1 when the line contains no comment.
 */
function findCommentStart(line: string, syntax: DiagramSyntax, state: QuoteState): number {
  for (let i = 0; i < line.length; i++) {
    const ch = line[i];
    if (state.inDouble) {
      if (ch === '\\' && i + 1 < line.length) {
        i++;
        continue;
      }
      if (ch === '"') state.inDouble = false;
      continue;
    }
    if (state.inSingle) {
      if (ch === '\\' && i + 1 < line.length) {
        i++;
        continue;
      }
      if (ch === '\'') state.inSingle = false;
      continue;
    }
    if (ch === '"') {
      state.inDouble = true;
      continue;
    }
    if (syntax === 'd2' && ch === '\'') {
      const prevIsWord = i > 0 && /[\p{L}\p{N}]/u.test(line[i - 1]);
      if (!prevIsWord) state.inSingle = true;
      continue;
    }
    if (syntax === 'd2' && ch === '#') {
      return i;
    }
    if (syntax === 'mermaid' && ch === '%' && i + 1 < line.length && line[i + 1] === '%') {
      return i;
    }
  }
  return -1;
}

function normalizeD2TagId(rawId: string): string {
  if (!rawId.includes('"') && !rawId.includes('\'')) return rawId;
  const segs: string[] = [];
  let cur = '';
  let inDouble = false;
  let inSingle = false;
  let escape = false;
  let sawQuote = false;
  for (let i = 0; i < rawId.length; i++) {
    const ch = rawId[i];
    if (escape) {
      cur += ch;
      escape = false;
      continue;
    }
    if ((inDouble || inSingle) && ch === '\\') {
      escape = true;
      continue;
    }
    if (ch === '"' && !inSingle) {
      inDouble = !inDouble;
      sawQuote = true;
      continue;
    }
    if (ch === '\'' && !inDouble && (inSingle || cur.length === 0)) {
      inSingle = !inSingle;
      sawQuote = true;
      continue;
    }
    if (ch === '.' && !inDouble && !inSingle) {
      const seg = cur.trim();
      if (!seg) return rawId;
      segs.push(seg);
      cur = '';
      sawQuote = false;
      continue;
    }
    if (!inDouble && !inSingle && !sawQuote && !/[\p{L}\p{N}_-]/u.test(ch)) {
      return rawId;
    }
    cur += ch;
  }
  if (inDouble || inSingle) return rawId;
  const last = cur.trim();
  if (!last) return rawId;
  segs.push(last);
  return segs.join('.');
}

/**
 * Parse all `@bebou` configuration tags (theme, style, preset, force params, class colors)
 * from D2 or Mermaid source comments, respecting multiline quoted strings. Last tag wins.
 */
export function parseBebouConfig(
  source: string,
  syntax: DiagramSyntax = detectDiagramSyntax(source)
): ParsedBebouConfig {
  const cfg = emptyParsedBebouConfig();
  const prefixLen = commentPrefix(syntax).length;
  const quoteState: QuoteState = { inDouble: false, inSingle: false };

  for (const line of source.split(/\r?\n/)) {
    const commentStart = findCommentStart(line, syntax, quoteState);
    if (commentStart < 0) continue;
    const tag = parseManagedBebouTag(line.slice(commentStart + prefixLen));
    if (tag && tag.scope === 'config' && tag.apply) {
      tag.apply(cfg);
    }
  }
  return cfg;
}

/**
 * Build the ordered map of non-default `@bebou` config tags (key -> formatted tag line)
 * relative to canonical defaults and the active preset's default force parameters.
 */
function buildDesiredConfigTagMap(
  config: BebouDiagramConfig,
  syntax: DiagramSyntax
): Map<string, string> {
  const p = commentPrefix(syntax);
  const out = new Map<string, string>();
  const add = (key: string, body: string) => out.set(key, `${p} @bebou ${body}`);

  if (config.theme !== DEFAULT_BEBOU_CONFIG.theme) {
    add('theme', `theme: ${config.theme}`);
  }
  if (config.routing !== DEFAULT_BEBOU_CONFIG.routing) {
    add('routing', `routing: ${ROUTING_NAMES[config.routing]}`);
  }
  if (config.card !== DEFAULT_BEBOU_CONFIG.card) {
    add('card', `card: ${CARD_NAMES[config.card]}`);
  }
  if (config.sketch !== DEFAULT_BEBOU_CONFIG.sketch) {
    add('sketch', `sketch: ${config.sketch ? 'on' : 'off'}`);
  }
  if (config.grid !== DEFAULT_BEBOU_CONFIG.grid) {
    add('grid', `grid: ${config.grid ? 'on' : 'off'}`);
  }
  if (config.labels !== DEFAULT_BEBOU_CONFIG.labels) {
    add('labels', `labels: ${config.labels ? 'on' : 'off'}`);
  }
  if (config.legend !== DEFAULT_BEBOU_CONFIG.legend) {
    add('legend', `legend: ${config.legend ? 'on' : 'off'}`);
  }
  if (config.animate !== DEFAULT_BEBOU_CONFIG.animate) {
    add('animate', `animate: ${config.animate ? 'on' : 'off'}`);
  }
  if (config.preset !== DEFAULT_BEBOU_CONFIG.preset) {
    add('preset', `preset: ${PRESET_NAMES[config.preset]}`);
  }

  const presetBase = FORCE_PRESETS[config.preset].params;
  const f = config.forces;
  if (f.flowAxis !== presetBase.flowAxis) {
    add('flow', `flow: ${FLOW_NAMES[f.flowAxis]}`);
  }
  if (Number.isFinite(f.repulsion) && Math.abs(f.repulsion - presetBase.repulsion) > 0.5) {
    add('repulsion', `repulsion: ${Math.round(clamp(f.repulsion, 800, 12000))}`);
  }
  if (Number.isFinite(f.springLen) && Math.abs(f.springLen - presetBase.springLen) > 0.5) {
    add('edge-length', `edge-length: ${Math.round(clamp(f.springLen, 85, 340))}`);
  }
  if (
    Number.isFinite(f.groupCohesion) &&
    Math.abs(f.groupCohesion - presetBase.groupCohesion) > FLOAT_EPS
  ) {
    add('group-tightness', `group-tightness: ${formatFloat(clamp(f.groupCohesion, 0.02, 0.7))}`);
  }
  if (Number.isFinite(f.zoneGap) && Math.abs(f.zoneGap - presetBase.zoneGap) > 0.5) {
    add('group-gap', `group-gap: ${Math.round(clamp(f.zoneGap, 16, 140))}`);
  }
  if (Number.isFinite(f.flowBias) && Math.abs(f.flowBias - presetBase.flowBias) > FLOAT_EPS) {
    add('flow-gravity', `flow-gravity: ${formatFloat(clamp(f.flowBias, 0, 1))}`);
  }
  if (
    Number.isFinite(f.edgeRepulsion) &&
    Math.abs(f.edgeRepulsion - presetBase.edgeRepulsion) > FLOAT_EPS
  ) {
    add('edge-clearance', `edge-clearance: ${formatFloat(clamp(f.edgeRepulsion, 0, 2.5))}`);
  }

  const sortedClassKeys = Object.keys(config.classOverrides).sort();
  for (const rawKey of sortedClassKeys) {
    const clsKey = normalizeClassKey(rawKey);
    if (!clsKey || /[\r\n]/.test(clsKey)) continue;
    const colorVal = normalizeBebouColorValue(config.classOverrides[rawKey]);
    if (!colorVal) continue;
    add(`color:${clsKey}`, `color ${clsKey}: ${colorVal}`);
  }

  return out;
}

interface ScannedLineInfo {
  commentStart: number;
  isFullLine: boolean;
  isAnyBebouTag: boolean;
  managedScope?: ParsedTagScope;
  managedKey?: string;
}

/**
 * Shared line-preserving tag synchronizer for either `'pos'` or `'config'` scope.
 * Updates existing tags in place (deduplicating with last-wins), appends new tags cleanly
 * into an existing trailing `@bebou` block (config before pos, pos at end) or after a single
 * blank line, and removes obsolete tags while cleaning up orphaned separator blank lines.
 */
function syncScopedBebouTags(
  source: string,
  scope: ParsedTagScope,
  desired: Map<string, string>,
  syntax: DiagramSyntax
): string {
  const eol = source.includes('\r\n') ? '\r\n' : '\n';
  const hadTrailingNewline = source.endsWith('\n');
  const body = source.endsWith('\r\n')
    ? source.slice(0, -2)
    : hadTrailingNewline
      ? source.slice(0, -1)
      : source;
  const lines = body.length === 0 ? [] : body.split(/\r?\n/);

  const prefixLen = commentPrefix(syntax).length;
  const quoteState: QuoteState = { inDouble: false, inSingle: false };

  const scanned: ScannedLineInfo[] = lines.map((line) => {
    const commentStart = findCommentStart(line, syntax, quoteState);
    if (commentStart < 0) {
      return { commentStart: -1, isFullLine: false, isAnyBebouTag: false };
    }
    const commentBody = line.slice(commentStart + prefixLen);
    const isFullLine = line.slice(0, commentStart).trim().length === 0;
    const isAnyBebouTag = stripBebouNamespace(commentBody) !== null;
    const managed = parseManagedBebouTag(commentBody);
    if (!managed) {
      return { commentStart, isFullLine, isAnyBebouTag };
    }

    let managedKey = managed.key;
    if (managed.scope === 'pos' && managed.pos && syntax === 'd2' && !desired.has(managedKey)) {
      const normalized = normalizeD2TagId(managed.pos.id);
      managedKey = `pos:${normalized}`;
    }

    return {
      commentStart,
      isFullLine,
      isAnyBebouTag,
      managedScope: managed.scope,
      managedKey,
    };
  });

  // Match parser semantics ("last tag wins"): keep/update the last occurrence per key in our scope
  const lastIndexByKey = new Map<string, number>();
  for (let i = 0; i < scanned.length; i++) {
    const info = scanned[i];
    if (info.managedScope === scope && info.managedKey) {
      lastIndexByKey.set(info.managedKey, i);
    }
  }

  const outLines: string[] = [];
  const outMeta: Array<{ isFullLine: boolean; isAnyBebouTag: boolean; scope?: ParsedTagScope }> = [];
  const writtenKeys = new Set<string>();
  let removedAtStart = false;
  let removedAtTail = false;

  for (let i = 0; i < lines.length; i++) {
    const info = scanned[i];
    if (info.managedScope !== scope || !info.managedKey) {
      outLines.push(lines[i]);
      outMeta.push({
        isFullLine: info.isFullLine,
        isAnyBebouTag: info.isAnyBebouTag,
        scope: info.managedScope,
      });
      continue;
    }

    const formatted = desired.get(info.managedKey);
    if (formatted && lastIndexByKey.get(info.managedKey) === i) {
      outLines.push(`${lines[i].slice(0, info.commentStart)}${formatted}`);
      outMeta.push({
        isFullLine: info.isFullLine,
        isAnyBebouTag: true,
        scope,
      });
      writtenKeys.add(info.managedKey);
      continue;
    }

    if (info.isFullLine) {
      if (outLines.length === 0) removedAtStart = true;
      const hasNonEmptyAfter = lines.slice(i + 1).some((l) => l.trim().length > 0);
      if (!hasNonEmptyAfter) removedAtTail = true;
    } else {
      outLines.push(lines[i].slice(0, info.commentStart).trimEnd());
      outMeta.push({ isFullLine: false, isAnyBebouTag: false });
    }
  }

  const additions: string[] = [];
  for (const [key, formatted] of desired) {
    if (!writtenKeys.has(key)) additions.push(formatted);
  }

  if (additions.length > 0) {
    // Check if the file ends with a contiguous trailing block of full-line `@bebou` tags
    let tailEnd = outLines.length - 1;
    while (tailEnd >= 0 && outLines[tailEnd].trim().length === 0) {
      tailEnd--;
    }

    let tailBlockStart = -1;
    if (tailEnd >= 0 && outMeta[tailEnd].isFullLine && outMeta[tailEnd].isAnyBebouTag) {
      tailBlockStart = tailEnd;
      while (
        tailBlockStart > 0 &&
        outMeta[tailBlockStart - 1].isFullLine &&
        outMeta[tailBlockStart - 1].isAnyBebouTag
      ) {
        tailBlockStart--;
      }
    }

    if (tailBlockStart >= 0) {
      if (scope === 'config') {
        // Insert new config tags after the last config tag in the trailing block (before trailing pos tags)
        let insertAt = tailEnd + 1;
        for (let k = tailBlockStart; k <= tailEnd; k++) {
          if (outMeta[k].scope === 'pos') {
            insertAt = k;
            break;
          }
        }
        outLines.splice(insertAt, 0, ...additions);
      } else {
        // Append new pos tags at the end of the trailing @bebou block
        outLines.splice(tailEnd + 1, 0, ...additions);
      }
    } else {
      if (outLines.length > 0 && outLines[outLines.length - 1].trim().length > 0) {
        outLines.push('');
      }
      outLines.push(...additions);
    }
  } else {
    if (removedAtTail && outLines.length > 0 && outLines[outLines.length - 1].trim().length === 0) {
      outLines.pop();
    }
    if (removedAtStart && outLines.length > 0 && outLines[0].trim().length === 0) {
      outLines.shift();
    }
  }

  if (outLines.length === 0) return '';
  return outLines.join(eol) + (hadTrailingNewline ? eol : '');
}

/**
 * Synchronize `@bebou pos` comment tags in `source` with the exact set of `pinned` nodes,
 * leaving all config tags, unknown `@bebou` tags, and ordinary comments untouched.
 */
export function syncBebouPosTags(
  source: string,
  pinned: readonly PinnedNodePosition[],
  syntax: DiagramSyntax = 'd2'
): string {
  const desired = new Map<string, string>();
  for (const entry of pinned) {
    const formatted = formatBebouPosTag(entry.id, entry.x, entry.y, syntax);
    if (formatted) {
      desired.set(`pos:${entry.id.trim()}`, formatted);
    }
  }
  return syncScopedBebouTags(source, 'pos', desired, syntax);
}

/** Remove all `@bebou pos` comment tags from `source` while preserving config tags and other comments. */
export function stripBebouPosTags(source: string, syntax: DiagramSyntax = 'd2'): string {
  return syncBebouPosTags(source, [], syntax);
}

/**
 * Parse all `@bebou pos` comment tags from D2 or Mermaid source, respecting multiline
 * quoted strings and last-tag-wins semantics.
 */
export function parseBebouPosTags(
  source: string,
  syntax: DiagramSyntax = detectDiagramSyntax(source)
): PinnedNodePosition[] {
  const prefixLen = commentPrefix(syntax).length;
  const quoteState: QuoteState = { inDouble: false, inSingle: false };
  const byId = new Map<string, PinnedNodePosition>();

  for (const line of source.split(/\r?\n/)) {
    const commentStart = findCommentStart(line, syntax, quoteState);
    if (commentStart < 0) continue;
    const pos = parseBebouPosTag(line.slice(commentStart + prefixLen));
    if (!pos) continue;
    const id = syntax === 'd2' ? normalizeD2TagId(pos.id) : pos.id;
    byId.set(id, { id, x: pos.x, y: pos.y });
  }
  return Array.from(byId.values());
}

/**
 * Return `@bebou pos` tags whose node ID does not match any leaf node ID in the parsed graph.
 */
export function findStaleBebouPosTags(
  source: string,
  leafNodeIds: Iterable<string>,
  syntax: DiagramSyntax = detectDiagramSyntax(source)
): PinnedNodePosition[] {
  const validIds = new Set<string>(leafNodeIds);
  return parseBebouPosTags(source, syntax).filter((entry) => !validIds.has(entry.id));
}

/**
 * Rebind a stale `@bebou pos <staleId>: x,y` tag onto `targetId` at the saved coordinates.
 * Replaces any existing `@bebou pos` tag on `targetId` while preserving all other pins,
 * config tags, unknown `@bebou` tags, and ordinary comments.
 */
export function rebindBebouPosTag(
  source: string,
  staleId: string,
  targetId: string,
  syntax: DiagramSyntax = detectDiagramSyntax(source)
): string {
  const cleanTarget = targetId.trim();
  if (!cleanTarget || /[\r\n]/.test(cleanTarget)) return source;

  const normStale = syntax === 'd2' ? normalizeD2TagId(staleId.trim()) : staleId.trim();
  const normTarget = syntax === 'd2' ? normalizeD2TagId(cleanTarget) : cleanTarget;
  if (!normStale || normStale === normTarget) return source;

  const allPos = parseBebouPosTags(source, syntax);
  const staleEntry = allPos.find((entry) => entry.id === normStale);
  if (!staleEntry) return source;

  const nextPinned: PinnedNodePosition[] = [];
  let inserted = false;
  for (const entry of allPos) {
    if (entry.id === normStale || entry.id === normTarget) {
      if (!inserted) {
        nextPinned.push({ id: cleanTarget, x: staleEntry.x, y: staleEntry.y });
        inserted = true;
      }
      continue;
    }
    nextPinned.push(entry);
  }
  return syncBebouPosTags(source, nextPinned, syntax);
}

/**
 * Synchronize live pinned node positions in `source` while preserving any stale
 * `@bebou pos` tags (IDs not in `leafNodeIds`) so dragging/pinning unrelated nodes
 * never silently discards orphaned pins before the user can rebind or remove them.
 */
export function syncLiveBebouPosTags(
  source: string,
  pinned: readonly PinnedNodePosition[],
  leafNodeIds: Iterable<string>,
  syntax: DiagramSyntax = detectDiagramSyntax(source)
): string {
  const stale = findStaleBebouPosTags(source, leafNodeIds, syntax);
  if (stale.length === 0) {
    return syncBebouPosTags(source, pinned, syntax);
  }
  return syncBebouPosTags(source, [...pinned, ...stale], syntax);
}

/**
 * Remove specific `@bebou pos` tags by node ID while preserving all other `@bebou pos`
 * tags, config tags, unknown `@bebou` tags, and ordinary comments.
 */
export function removeBebouPosTags(
  source: string,
  idsToRemove: Iterable<string>,
  syntax: DiagramSyntax = detectDiagramSyntax(source)
): string {
  const dropSet = new Set<string>();
  for (const rawId of idsToRemove) {
    const clean = rawId.trim();
    if (!clean) continue;
    dropSet.add(syntax === 'd2' ? normalizeD2TagId(clean) : clean);
  }
  if (dropSet.size === 0) return source;

  const allPos = parseBebouPosTags(source, syntax);
  const remaining = allPos.filter((entry) => !dropSet.has(entry.id));
  if (remaining.length === allPos.length) return source;
  return syncBebouPosTags(source, remaining, syntax);
}

/**
 * Synchronize non-default `@bebou` config tags (theme, style, preset, force params, class colors)
 * in `source`, leaving `@bebou pos` tags, unknown `@bebou` tags, and ordinary comments untouched.
 */
export function syncBebouConfigTags(
  source: string,
  config: BebouDiagramConfig,
  syntax: DiagramSyntax = detectDiagramSyntax(source)
): string {
  const desired = buildDesiredConfigTagMap(config, syntax);
  return syncScopedBebouTags(source, 'config', desired, syntax);
}

/**
 * Compute the exact `ParsedBebouConfig` snapshot corresponding to the non-default
 * `@bebou` config tags emitted for `config`. Used to keep `appliedTagsRef` in sync
 * synchronously without side effects inside React state updaters.
 */
export function parsedConfigFromLive(config: BebouDiagramConfig): ParsedBebouConfig {
  const out = emptyParsedBebouConfig();
  if (config.theme !== DEFAULT_BEBOU_CONFIG.theme) out.theme = config.theme;
  if (config.routing !== DEFAULT_BEBOU_CONFIG.routing) out.routing = config.routing;
  if (config.card !== DEFAULT_BEBOU_CONFIG.card) out.card = config.card;
  if (config.sketch !== DEFAULT_BEBOU_CONFIG.sketch) out.sketch = config.sketch;
  if (config.grid !== DEFAULT_BEBOU_CONFIG.grid) out.grid = config.grid;
  if (config.labels !== DEFAULT_BEBOU_CONFIG.labels) out.labels = config.labels;
  if (config.legend !== DEFAULT_BEBOU_CONFIG.legend) out.legend = config.legend;
  if (config.animate !== DEFAULT_BEBOU_CONFIG.animate) out.animate = config.animate;
  if (config.preset !== DEFAULT_BEBOU_CONFIG.preset) out.preset = config.preset;

  const presetBase = FORCE_PRESETS[config.preset].params;
  const f = config.forces;
  if (f.flowAxis !== presetBase.flowAxis) out.flow = f.flowAxis;
  if (Number.isFinite(f.repulsion) && Math.abs(f.repulsion - presetBase.repulsion) > 0.5) {
    out.repulsion = Math.round(clamp(f.repulsion, 800, 12000));
  }
  if (Number.isFinite(f.springLen) && Math.abs(f.springLen - presetBase.springLen) > 0.5) {
    out.springLen = Math.round(clamp(f.springLen, 85, 340));
  }
  if (
    Number.isFinite(f.groupCohesion) &&
    Math.abs(f.groupCohesion - presetBase.groupCohesion) > FLOAT_EPS
  ) {
    out.groupCohesion = Number(clamp(f.groupCohesion, 0.02, 0.7).toFixed(2));
  }
  if (Number.isFinite(f.zoneGap) && Math.abs(f.zoneGap - presetBase.zoneGap) > 0.5) {
    out.zoneGap = Math.round(clamp(f.zoneGap, 16, 140));
  }
  if (Number.isFinite(f.flowBias) && Math.abs(f.flowBias - presetBase.flowBias) > FLOAT_EPS) {
    out.flowBias = Number(clamp(f.flowBias, 0, 1).toFixed(2));
  }
  if (
    Number.isFinite(f.edgeRepulsion) &&
    Math.abs(f.edgeRepulsion - presetBase.edgeRepulsion) > FLOAT_EPS
  ) {
    out.edgeRepulsion = Number(clamp(f.edgeRepulsion, 0, 2.5).toFixed(2));
  }

  for (const [rawKey, rawVal] of Object.entries(config.classOverrides)) {
    const clsKey = normalizeClassKey(rawKey);
    if (!clsKey || /[\r\n]/.test(clsKey)) continue;
    const colorVal = normalizeBebouColorValue(rawVal);
    if (colorVal) out.colors[clsKey] = colorVal;
  }
  return out;
}

/**
 * Resolve the next live studio configuration when loading/editing source text containing `@bebou` tags.
 * Tags present in `parsed` take effect immediately; tags that were in `prevApplied` and have now been
 * removed reset cleanly to canonical defaults; settings that were never tagged remain undisturbed
 * (so editing an untagged example keeps its example preset/routing intact).
 */
type ScalarConfigKey = keyof ScalarBebouConfig;

export function resolveConfigFromTags(
  current: BebouDiagramConfig,
  prevApplied: ParsedBebouConfig,
  parsed: ParsedBebouConfig
): ResolvedConfigResult {
  const pickScalar = <K extends ScalarConfigKey>(field: K): ScalarBebouConfig[K] => {
    const pVal = parsed[field];
    if (pVal !== undefined) return pVal as ScalarBebouConfig[K];
    if (prevApplied[field] !== undefined) return DEFAULT_BEBOU_CONFIG[field];
    return current[field];
  };

  const theme = pickScalar('theme');
  const routing = pickScalar('routing');
  const card = pickScalar('card');
  const sketch = pickScalar('sketch');
  const grid = pickScalar('grid');
  const labels = pickScalar('labels');
  const legend = pickScalar('legend');
  const animate = pickScalar('animate');
  const preset = pickScalar('preset');

  const presetChanged = preset !== current.preset;
  const presetDefaults = FORCE_PRESETS[preset].params;
  const baseForces: ForceParams = presetChanged ? { ...presetDefaults } : { ...current.forces };

  const pickForce = <K extends keyof ForceParams>(
    forceKey: K,
    parsedKey: keyof ParsedBebouConfig
  ): ForceParams[K] => {
    const pVal = parsed[parsedKey];
    if (pVal !== undefined) return pVal as ForceParams[K];
    if (!presetChanged && prevApplied[parsedKey] !== undefined) {
      return presetDefaults[forceKey];
    }
    return baseForces[forceKey];
  };

  const forces: ForceParams = {
    flowAxis: pickForce('flowAxis', 'flow'),
    repulsion: pickForce('repulsion', 'repulsion'),
    springLen: pickForce('springLen', 'springLen'),
    groupCohesion: pickForce('groupCohesion', 'groupCohesion'),
    zoneGap: pickForce('zoneGap', 'zoneGap'),
    flowBias: pickForce('flowBias', 'flowBias'),
    edgeRepulsion: pickForce('edgeRepulsion', 'edgeRepulsion'),
  };

  // Match engine/UI rule: explicit directional flow without an explicit flow-gravity gets sensible pull,
  // and reverts cleanly when that directional flow tag is removed or set back to free.
  if (
    parsed.flow !== undefined &&
    parsed.flow !== 0 &&
    parsed.flowBias === undefined &&
    forces.flowBias < 0.08
  ) {
    forces.flowBias = 0.36;
  } else if (
    !presetChanged &&
    prevApplied.flow !== undefined &&
    prevApplied.flow !== 0 &&
    prevApplied.flowBias === undefined &&
    parsed.flowBias === undefined &&
    (parsed.flow === undefined || parsed.flow === 0)
  ) {
    forces.flowBias = presetDefaults.flowBias;
  }

  const classOverrides: Record<string, string> = { ...current.classOverrides };
  for (const oldCls of Object.keys(prevApplied.colors)) {
    if (!(oldCls in parsed.colors)) {
      delete classOverrides[oldCls];
    }
  }
  for (const [cls, val] of Object.entries(parsed.colors)) {
    classOverrides[cls] = val;
  }

  const flowAxisChanged = forces.flowAxis !== current.forces.flowAxis;
  const layoutChanged =
    presetChanged ||
    flowAxisChanged ||
    Math.abs(forces.repulsion - current.forces.repulsion) > 0.5 ||
    Math.abs(forces.springLen - current.forces.springLen) > 0.5 ||
    Math.abs(forces.groupCohesion - current.forces.groupCohesion) > FLOAT_EPS ||
    Math.abs(forces.zoneGap - current.forces.zoneGap) > 0.5 ||
    Math.abs(forces.flowBias - current.forces.flowBias) > FLOAT_EPS ||
    Math.abs(forces.edgeRepulsion - current.forces.edgeRepulsion) > FLOAT_EPS;

  return {
    config: {
      theme,
      routing,
      card,
      sketch,
      grid,
      labels,
      legend,
      animate,
      preset,
      forces,
      classOverrides,
    },
    layoutChanged,
    reseedRecommended: presetChanged || flowAxisChanged,
    routingChanged: routing !== current.routing,
    cardStyleChanged: card !== current.card,
    sketchChanged: sketch !== current.sketch,
  };
}
