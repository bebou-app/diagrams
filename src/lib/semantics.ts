import type { DiagramTheme } from './themes';
import type { GraphMetadata, ThemeId } from './types';

export const SKETCH_FONT_FAMILY =
  '"Virgil", "Chalkboard SE", "Noteworthy", "Bradley Hand", cursive, system-ui';

export interface ThemeSwatch {
  name: string;
  hex: string;
}

/**
 * Curated 15-color harmonious swatch palettes (5x3 grid, Excalidraw-inspired) tailored per theme.
 * All 5 themes share the same 15 chromatic slots so picking a swatch adapts cleanly across themes:
 *   0-2: Neutrals / inks    3-5: Blues / indigo     6-8: Teals / greens
 *   9-11: Warm / alerts     12-14: Violets / rose
 */
export const THEME_SWATCHES: Record<ThemeId, readonly ThemeSwatch[]> = {
  swiss: [
    { name: 'Ink', hex: '#18181B' },
    { name: 'Slate', hex: '#475569' },
    { name: 'Stone', hex: '#57534E' },
    { name: 'Cobalt', hex: '#2563EB' },
    { name: 'Cerulean', hex: '#0369A1' },
    { name: 'Indigo', hex: '#4338CA' },
    { name: 'Teal', hex: '#0F766E' },
    { name: 'Emerald', hex: '#15803D' },
    { name: 'Olive', hex: '#4D7C0F' },
    { name: 'Amber', hex: '#B45309' },
    { name: 'Terracotta', hex: '#9A3412' },
    { name: 'Crimson', hex: '#DC2626' },
    { name: 'Violet', hex: '#7C3AED' },
    { name: 'Plum', hex: '#A21CAF' },
    { name: 'Rose', hex: '#BE185D' },
  ],
  bento: [
    { name: 'Graphite', hex: '#1D1D1F' },
    { name: 'Titanium', hex: '#48484A' },
    { name: 'Steel', hex: '#636366' },
    { name: 'Blue', hex: '#0066CC' },
    { name: 'Sky', hex: '#0369A1' },
    { name: 'Indigo', hex: '#4F46E5' },
    { name: 'Teal', hex: '#0D7A71' },
    { name: 'Green', hex: '#1F8536' },
    { name: 'Sage', hex: '#557A1F' },
    { name: 'Amber', hex: '#B25E00' },
    { name: 'Rust', hex: '#B84418' },
    { name: 'Red', hex: '#D72638' },
    { name: 'Purple', hex: '#7A3FE6' },
    { name: 'Orchid', hex: '#A8249E' },
    { name: 'Pink', hex: '#C72162' },
  ],
  blueprint: [
    { name: 'Navy Ink', hex: '#0F172A' },
    { name: 'Steel', hex: '#334155' },
    { name: 'Graphite', hex: '#475569' },
    { name: 'Blueprint', hex: '#1D4ED8' },
    { name: 'Cyan Ink', hex: '#0369A1' },
    { name: 'Deep Indigo', hex: '#3730A3' },
    { name: 'Teal', hex: '#0F766E' },
    { name: 'Forest', hex: '#166534' },
    { name: 'Pine', hex: '#3F6212' },
    { name: 'Ochre', hex: '#A16207' },
    { name: 'Copper', hex: '#9A3412' },
    { name: 'Vermilion', hex: '#B91C1C' },
    { name: 'Violet', hex: '#6D28D9' },
    { name: 'Magenta', hex: '#86198F' },
    { name: 'Burgundy', hex: '#9D174D' },
  ],
  paper: [
    { name: 'Charcoal', hex: '#292524' },
    { name: 'Sepia Gray', hex: '#57534E' },
    { name: 'Umber', hex: '#7C4A2D' },
    { name: 'Prussian', hex: '#2B5B84' },
    { name: 'Aegean', hex: '#1E6B7B' },
    { name: 'Indigo Ink', hex: '#3E4A89' },
    { name: 'Pine Teal', hex: '#0F766E' },
    { name: 'Botanical', hex: '#2D7A32' },
    { name: 'Moss', hex: '#5C6F1E' },
    { name: 'Ochre Gold', hex: '#A35D0A' },
    { name: 'Sienna', hex: '#B84A27' },
    { name: 'Carmine', hex: '#B8292F' },
    { name: 'Iris', hex: '#6B3FA0' },
    { name: 'Mulberry', hex: '#8E2E7A' },
    { name: 'Berry', hex: '#A82854' },
  ],
  darkops: [
    { name: 'Silver', hex: '#E2E8F0' },
    { name: 'Slate', hex: '#94A3B8' },
    { name: 'Sand', hex: '#D6D3D1' },
    { name: 'Sky Blue', hex: '#60A5FA' },
    { name: 'Cyan', hex: '#22D3EE' },
    { name: 'Indigo', hex: '#818CF8' },
    { name: 'Teal', hex: '#2DD4BF' },
    { name: 'Emerald', hex: '#4ADE80' },
    { name: 'Lime', hex: '#A3E635' },
    { name: 'Amber', hex: '#FBBF24' },
    { name: 'Orange', hex: '#FB923C' },
    { name: 'Coral', hex: '#F87171' },
    { name: 'Violet', hex: '#A78BFA' },
    { name: 'Fuchsia', hex: '#E879F9' },
    { name: 'Rose', hex: '#F472B6' },
  ],
};

export function getThemeSwatches(themeId: ThemeId): readonly ThemeSwatch[] {
  return THEME_SWATCHES[themeId] ?? THEME_SWATCHES.swiss;
}

/**
 * Curated auto-assignment order from each theme's 15-color palette (vibrant chromatic
 * colors first, skipping near-neutral grays unless needed by high class counts).
 * Indices refer to `THEME_SWATCHES[theme.id]`.
 */
const AUTO_SLOT_ORDER: readonly number[] = [
  3,  // 0: Blue
  6,  // 1: Teal
  12, // 2: Violet
  9,  // 3: Amber
  7,  // 4: Green
  11, // 5: Red
  14, // 6: Rose
  5,  // 7: Indigo
  4,  // 8: Cyan
  10, // 9: Terracotta / Orange
  1,  // 10: Slate
  13, // 11: Plum / Fuchsia
];

/**
 * Soft palette-slot hints (indexing into `AUTO_SLOT_ORDER`) so intuitive concepts
 * naturally land on fitting hues when free — while ANY arbitrary class name
 * receives a collision-free dynamic color.
 */
const SOFT_SLOT_HINTS: Array<{ slot: number; tokens: readonly string[] }> = [
  {
    slot: 0,
    tokens: ['net', 'network', 'http', 'https', 'rpc', 'grpc', 'api', 'rest', 'tcp', 'traffic', 'tensor', 'forward', 'association', 'trigger', 'internal'],
  },
  {
    slot: 1,
    tokens: ['data', 'storage', 'db', 'sql', 'memory', 'kv', 'cache', 'stream', 'artifact', 'composition', 'cross'],
  },
  {
    slot: 2,
    tokens: ['auth', 'security', 'iam', 'secret', 'oidc', 'sso', 'jwt', 'residual', 'skip', 'inheritance', 'extends'],
  },
  {
    slot: 3,
    tokens: ['event', 'async', 'queue', 'telemetry', 'audit', 'trace', 'traces', 'rollout', 'aggregation', 'amqp'],
  },
  {
    slot: 4,
    tokens: ['ok', 'good', 'safe', 'secure', 'trusted', 'verified', 'allow', 'realization', 'implements', 'pass'],
  },
  {
    slot: 5,
    tokens: ['warn', 'warning', 'caution', 'untrusted', 'mask', 'danger', 'alert', 'error', 'critical', 'bad'],
  },
  {
    slot: 6,
    tokens: ['dependency', 'uses', 'external', 'dmz', 'fraud'],
  },
];

const KNOWN_ACRONYMS: Record<string, string> = {
  api: 'API',
  rpc: 'RPC',
  grpc: 'gRPC',
  sql: 'SQL',
  db: 'DB',
  tls: 'TLS',
  mtls: 'mTLS',
  http: 'HTTP',
  https: 'HTTPS',
  cdn: 'CDN',
  dns: 'DNS',
  iam: 'IAM',
  sso: 'SSO',
  oidc: 'OIDC',
  jwt: 'JWT',
  vpn: 'VPN',
  dlq: 'DLQ',
  kv: 'KV',
  ml: 'ML',
  ai: 'AI',
  etl: 'ETL',
  cdc: 'CDC',
  tcp: 'TCP',
  udp: 'UDP',
  ip: 'IP',
  k8s: 'K8s',
  ci: 'CI',
  cd: 'CD',
  uml: 'UML',
  rest: 'REST',
  amqp: 'AMQP',
  oci: 'OCI',
  dmz: 'DMZ',
  sms: 'SMS',
  tx: 'TX',
  slo: 'SLO',
  sla: 'SLA',
  sre: 'SRE',
  json: 'JSON',
  xml: 'XML',
  url: 'URL',
  uri: 'URI',
  waf: 'WAF',
  vpc: 'VPC',
  elb: 'ELB',
  alb: 'ALB',
  nlb: 'NLB',
  sqs: 'SQS',
  sns: 'SNS',
  id: 'ID',
  ui: 'UI',
  ux: 'UX',
  os: 'OS',
  vm: 'VM',
  gpu: 'GPU',
  cpu: 'CPU',
  llm: 'LLM',
};

export function normalizeClassKey(cls: string): string {
  return cls.trim().toLowerCase();
}

export function isAnchorClass(cls: string): boolean {
  return normalizeClassKey(cls) === 'anchor';
}

export function isMutedClass(cls: string): boolean {
  return normalizeClassKey(cls) === 'muted';
}

/**
 * Resolve an override value: supports either a theme-adaptive swatch token (`palette:<idx>`)
 * or a direct hex color string (`#2563EB`).
 */
export function resolveOverrideColor(rawOverride: string, theme: DiagramTheme): string | null {
  const trimmed = rawOverride.trim();
  if (!trimmed) return null;
  if (trimmed.startsWith('palette:')) {
    const idx = Number.parseInt(trimmed.slice('palette:'.length), 10);
    const swatches = getThemeSwatches(theme.id);
    if (Number.isInteger(idx) && idx >= 0 && idx < swatches.length) {
      return swatches[idx].hex;
    }
    return null;
  }
  return normalizeHexColor(trimmed) ?? trimmed;
}

/**
 * Format a raw class identifier from D2 / Mermaid code into a clean legend label
 * that faithfully reflects the class name written in the code.
 */
export function formatClassLabel(raw: string): string {
  const trimmed = raw.trim();
  if (!trimmed) return '';
  const rawTokens = trimmed
    .replace(/[_-]+/g, ' ')
    .replace(/\s+/g, ' ')
    .trim()
    .split(' ');

  const out: string[] = [];
  for (const rawTok of rawTokens) {
    if (!rawTok) continue;
    const rawLower = rawTok.toLowerCase();
    if (KNOWN_ACRONYMS[rawLower]) {
      out.push(KNOWN_ACRONYMS[rawLower]);
      continue;
    }
    const camelParts = rawTok.replace(/([a-z0-9])([A-Z])/g, '$1 $2').split(' ');
    for (const tok of camelParts) {
      if (!tok) continue;
      const lower = tok.toLowerCase();
      if (KNOWN_ACRONYMS[lower]) {
        out.push(KNOWN_ACRONYMS[lower]);
      } else if (/[A-Z]/.test(tok)) {
        out.push(tok);
      } else {
        out.push(tok[0].toUpperCase() + tok.slice(1));
      }
    }
  }
  return out.join(' ');
}

function parseHexRgb(hex: string): [number, number, number] | null {
  const clean = hex.trim().replace(/^#/, '');
  if (clean.length === 3 && /^[0-9a-fA-F]{3}$/.test(clean)) {
    return [
      parseInt(clean[0] + clean[0], 16),
      parseInt(clean[1] + clean[1], 16),
      parseInt(clean[2] + clean[2], 16),
    ];
  }
  if (clean.length === 6 && /^[0-9a-fA-F]{6}$/.test(clean)) {
    return [
      parseInt(clean.slice(0, 2), 16),
      parseInt(clean.slice(2, 4), 16),
      parseInt(clean.slice(4, 6), 16),
    ];
  }
  return null;
}

export function normalizeHexColor(color: string): string | null {
  const rgb = parseHexRgb(color);
  if (!rgb) return null;
  const toHex = (v: number) => Math.max(0, Math.min(255, Math.round(v))).toString(16).padStart(2, '0');
  return `#${toHex(rgb[0])}${toHex(rgb[1])}${toHex(rgb[2])}`.toUpperCase();
}

function relativeLuminance(rgb: [number, number, number]): number {
  const lin = (c: number) => {
    const s = c / 255;
    return s <= 0.03928 ? s / 12.92 : Math.pow((s + 0.055) / 1.055, 2.4);
  };
  return 0.2126 * lin(rgb[0]) + 0.7152 * lin(rgb[1]) + 0.0722 * lin(rgb[2]);
}

export function contrastRatio(hexA: string, hexB: string): number {
  const a = parseHexRgb(hexA);
  const b = parseHexRgb(hexB);
  if (!a || !b) return 1;
  const la = relativeLuminance(a);
  const lb = relativeLuminance(b);
  const lighter = Math.max(la, lb);
  const darker = Math.min(la, lb);
  return (lighter + 0.05) / (darker + 0.05);
}

/** Pick high-contrast foreground text color (#FFFFFF or #18181B) for any background hex. */
export function pickReadableTextColor(bgHex: string): string {
  const whiteCr = contrastRatio('#FFFFFF', bgHex);
  const darkCr = contrastRatio('#18181B', bgHex);
  return whiteCr >= darkCr ? '#FFFFFF' : '#18181B';
}

function hslToHex(h: number, s: number, l: number): string {
  const hh = ((h % 360) + 360) % 360;
  const ss = Math.max(0, Math.min(1, s));
  const ll = Math.max(0, Math.min(1, l));
  const c = (1 - Math.abs(2 * ll - 1)) * ss;
  const x = c * (1 - Math.abs(((hh / 60) % 2) - 1));
  const m = ll - c / 2;
  let r = 0;
  let g = 0;
  let b = 0;
  if (hh < 60) [r, g, b] = [c, x, 0];
  else if (hh < 120) [r, g, b] = [x, c, 0];
  else if (hh < 180) [r, g, b] = [0, c, x];
  else if (hh < 240) [r, g, b] = [0, x, c];
  else if (hh < 300) [r, g, b] = [x, 0, c];
  else [r, g, b] = [c, 0, x];
  const toHex = (v: number) => Math.round((v + m) * 255).toString(16).padStart(2, '0');
  return `#${toHex(r)}${toHex(g)}${toHex(b)}`.toUpperCase();
}

function rgbToOklab(rgb: [number, number, number]): [number, number, number] {
  const toLin = (c: number) => {
    const s = c / 255;
    return s <= 0.04045 ? s / 12.92 : Math.pow((s + 0.055) / 1.055, 2.4);
  };
  const r = toLin(rgb[0]);
  const g = toLin(rgb[1]);
  const b = toLin(rgb[2]);
  const l = Math.cbrt(0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b);
  const m = Math.cbrt(0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b);
  const s = Math.cbrt(0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b);
  return [
    0.2104542553 * l + 0.7936177850 * m - 0.0040720468 * s,
    1.9779984951 * l - 2.4285922050 * m + 0.4505937099 * s,
    0.0259040371 * l + 0.7827717662 * m - 0.8086757660 * s,
  ];
}

/**
 * Perceptual color distance in OKLab space scaled to [0, 100], matching human
 * perception far more faithfully than raw RGB.
 */
export function perceptualColorDistance(hexA: string, hexB: string): number {
  const a = parseHexRgb(hexA);
  const b = parseHexRgb(hexB);
  if (!a || !b) return 0;
  const la = rgbToOklab(a);
  const lb = rgbToOklab(b);
  const dL = la[0] - lb[0];
  const da = la[1] - lb[1];
  const db = la[2] - lb[2];
  return Math.sqrt(dL * dL + da * da + db * db) * 100;
}

/**
 * Generate a perceptually distinct, WCAG-contrasting color for high class counts (>12)
 * via farthest-point (max-min OKLab ΔE) selection across a calibrated HSL gamut.
 */
function generateOverflowColor(
  overflowIdx: number,
  theme: DiagramTheme,
  usedHexes: Set<string>
): string {
  const minRatio = theme.dark ? 5.2 : 4.5;
  const existing = Array.from(usedHexes);
  const satBands = theme.dark ? [0.82, 0.56, 0.38, 0.92] : [0.76, 0.46, 0.28, 0.90];
  const lightBands = theme.dark ? [0.68, 0.78, 0.84, 0.58] : [0.38, 0.26, 0.45, 0.20];

  let bestHex = '';
  let bestMinDist = -1;

  const hueOffset = (overflowIdx * 7) % 5;
  for (let hStep = 0; hStep < 72; hStep++) {
    const hue = (hStep * 5 + hueOffset) % 360;
    for (let b = 0; b < satBands.length; b++) {
      let light = lightBands[b];
      let hex = hslToHex(hue, satBands[b], light);
      for (let iter = 0; iter < 14; iter++) {
        const crLabel = contrastRatio(hex, theme.labelBg);
        const crCanvas = contrastRatio(hex, theme.canvasBg);
        if (crLabel >= minRatio && crCanvas >= minRatio - 0.3) break;
        light = theme.dark ? Math.min(0.88, light + 0.025) : Math.max(0.16, light - 0.025);
        hex = hslToHex(hue, satBands[b], light);
      }
      if (usedHexes.has(hex)) continue;
      if (contrastRatio(hex, theme.labelBg) < minRatio - 0.15) continue;

      let minDist = Infinity;
      for (const prev of existing) {
        const d = perceptualColorDistance(hex, prev);
        if (d < minDist) minDist = d;
      }
      if (minDist > bestMinDist) {
        bestMinDist = minDist;
        bestHex = hex;
      }
    }
  }

  if (bestHex) return bestHex;
  const GOLDEN_ANGLE = 137.50776405003785;
  return hslToHex((overflowIdx * GOLDEN_ANGLE) % 360, 0.7, theme.dark ? 0.72 : 0.34);
}

function getAutoPaletteForTheme(theme: DiagramTheme): string[] {
  const swatches = getThemeSwatches(theme.id);
  const chosen: string[] = [];
  for (const idx of AUTO_SLOT_ORDER) {
    const hex = swatches[idx]?.hex;
    if (!hex) continue;
    if (chosen.every((prev) => perceptualColorDistance(hex, prev) >= 7.5)) {
      chosen.push(hex);
    }
  }
  // Fill up to 12 slots from any remaining well-separated theme swatches (e.g. olive/lime/silver)
  for (const sw of swatches) {
    if (chosen.length >= 12) break;
    if (chosen.every((prev) => perceptualColorDistance(sw.hex, prev) >= 7.5)) {
      chosen.push(sw.hex);
    }
  }
  return chosen;
}

function preferredSlotForKey(key: string): number | null {
  const parts = key.split(/[-_\s]+/).filter(Boolean);
  for (const hint of SOFT_SLOT_HINTS) {
    if (hint.tokens.includes(key)) return hint.slot;
    for (const p of parts) {
      if (hint.tokens.includes(p)) return hint.slot;
    }
  }
  return null;
}

export interface ClassPaletteEntry {
  kind: 'flow' | 'anchor';
  cls: string;          // normalized lowercase key
  rawName: string;      // first-seen raw identifier in source code
  label: string;        // legend display label
  color: string;        // active resolved color (after override / D2 classDef / dynamic)
  defaultColor: string; // default color before UI override
  isCustom: boolean;    // true when overridden via UI swatch palette
}

export interface ResolvedClassPalette {
  entries: ClassPaletteEntry[];
  colorByKey: Record<string, string>;
  defaultColorByKey: Record<string, string>;
  labelByKey: Record<string, string>;
}

/**
 * Build a deterministic, collision-free, theme-aware color palette for EVERY class
 * used anywhere in the diagram (edges, groups, nodes), honoring:
 *   1. Interactive user UI overrides (`overrides[key]`, either `palette:<idx>` or `#HEX`)
 *   2. Explicit D2 `classes` / Mermaid `classDef` stroke colors
 *   3. Theme-curated harmonious palette with soft semantic slot affinity
 *   4. OKLab farthest-point contrast-calibrated colors for 13..N classes
 */
export function buildClassPalette(
  meta: GraphMetadata,
  theme: DiagramTheme,
  overrides?: Record<string, string>
): ResolvedClassPalette {
  const defByKey = new Map<string, { name: string; label: string; stroke: string }>();
  if (meta.classes) {
    for (const cd of meta.classes) {
      const k = normalizeClassKey(cd.name);
      if (k) defByKey.set(k, cd);
    }
  }

  const orderedKeys: string[] = [];
  const rawNameByKey = new Map<string, string>();
  const record = (raw: string) => {
    const k = normalizeClassKey(raw);
    if (!k) return;
    if (!rawNameByKey.has(k)) {
      rawNameByKey.set(k, raw.trim());
      orderedKeys.push(k);
    }
  };
  for (const e of meta.edges) if (e.cls) record(e.cls);
  for (const g of meta.groups) if (g.cls) record(g.cls);
  for (const n of meta.nodes) if (n.cls) record(n.cls);

  const basePalette = getAutoPaletteForTheme(theme);
  const takenSlots = new Set<number>();
  const usedHexes = new Set<string>();
  const defaultColorByKey: Record<string, string> = {};
  const colorByKey: Record<string, string> = {};
  const labelByKey: Record<string, string> = {};

  // Pass 1: Reserve explicit D2/Mermaid classDef colors and special classes (`anchor`, `muted`)
  for (const key of orderedKeys) {
    const def = defByKey.get(key);
    const raw = rawNameByKey.get(key) ?? key;
    labelByKey[key] = def?.label?.trim() ? def.label.trim() : formatClassLabel(raw);

    if (key === 'anchor') {
      defaultColorByKey[key] = theme.anchorFill;
      continue;
    }
    if (key === 'muted') {
      defaultColorByKey[key] = theme.nodeSub;
      continue;
    }
    if (def?.stroke) {
      const norm = normalizeHexColor(def.stroke) ?? def.stroke;
      defaultColorByKey[key] = norm;
      usedHexes.add(norm);
      const slotIdx = basePalette.findIndex((c) => c.toUpperCase() === norm.toUpperCase());
      if (slotIdx >= 0) takenSlots.add(slotIdx);
    }
  }

  // Pass 2: Assign soft semantic hints if the preferred base slot is still free
  for (const key of orderedKeys) {
    if (defaultColorByKey[key]) continue;
    const pref = preferredSlotForKey(key);
    if (pref !== null && !takenSlots.has(pref)) {
      takenSlots.add(pref);
      const hex = basePalette[pref];
      defaultColorByKey[key] = hex;
      usedHexes.add(hex);
    }
  }

  // Pass 3: Assign remaining classes to next free base slots, then OKLab farthest-point colors
  let nextSlot = 0;
  let overflowIdx = 0;
  for (const key of orderedKeys) {
    if (defaultColorByKey[key]) continue;
    while (nextSlot < basePalette.length && takenSlots.has(nextSlot)) {
      nextSlot++;
    }
    if (nextSlot < basePalette.length) {
      takenSlots.add(nextSlot);
      const hex = basePalette[nextSlot];
      defaultColorByKey[key] = hex;
      usedHexes.add(hex);
      nextSlot++;
    } else {
      const hex = generateOverflowColor(overflowIdx++, theme, usedHexes);
      defaultColorByKey[key] = hex;
      usedHexes.add(hex);
    }
  }

  const entries: ClassPaletteEntry[] = [];
  const flowEntries: ClassPaletteEntry[] = [];
  let anchorEntry: ClassPaletteEntry | null = null;

  for (const key of orderedKeys) {
    const defColor = defaultColorByKey[key] ?? theme.edgeColor;
    const rawOverride = overrides?.[key];
    const overrideHex = rawOverride ? resolveOverrideColor(rawOverride, theme) : null;
    const activeColor = overrideHex ?? defColor;
    colorByKey[key] = activeColor;

    const entry: ClassPaletteEntry = {
      kind: key === 'anchor' ? 'anchor' : 'flow',
      cls: key,
      rawName: rawNameByKey.get(key) ?? key,
      label: labelByKey[key] ?? formatClassLabel(key),
      color: activeColor,
      defaultColor: defColor,
      isCustom: overrideHex !== null && overrideHex.toUpperCase() !== defColor.toUpperCase(),
    };
    if (key === 'anchor') {
      anchorEntry = entry;
    } else {
      flowEntries.push(entry);
    }
  }

  entries.push(...flowEntries);
  if (anchorEntry) entries.push(anchorEntry);

  return {
    entries,
    colorByKey,
    defaultColorByKey,
    labelByKey,
  };
}

/**
 * Resolve color for a class name, using the precomputed dynamic palette when provided
 * (zero-allocation O(1) lookup at 120 FPS) or falling back cleanly for standalone calls.
 */
export function semanticColor(
  cls: string,
  fallback: string,
  theme: DiagramTheme,
  classColors?: Record<string, string>,
  explicitStroke?: string
): string {
  if (explicitStroke && explicitStroke.trim()) {
    return explicitStroke.trim();
  }
  const key = normalizeClassKey(cls);
  if (!key) return fallback;
  if (key === 'anchor') {
    return fallback;
  }
  if (classColors && classColors[key]) {
    return classColors[key];
  }
  if (key === 'muted') {
    return theme.nodeSub;
  }
  const basePalette = getAutoPaletteForTheme(theme);
  const pref = preferredSlotForKey(key);
  if (pref !== null) return basePalette[pref];

  let h = 2166136261;
  for (let i = 0; i < key.length; i++) {
    h ^= key.charCodeAt(i);
    h = Math.imul(h, 16777619);
  }
  return basePalette[(h >>> 0) % basePalette.length];
}

export interface LegendLineItem {
  kind: 'solid' | 'dashed' | 'bidir';
  label: string;
}

export interface LegendColorItem {
  kind: 'flow' | 'anchor';
  cls: string;
  rawName: string;
  label: string;
  color: string;
  defaultColor: string;
  isCustom: boolean;
}

export interface LegendData {
  lines: LegendLineItem[];
  colors: LegendColorItem[];
  isEmpty: boolean;
}

export function computeLegendData(
  meta: GraphMetadata,
  theme: DiagramTheme,
  overrides?: Record<string, string>
): LegendData {
  const lines: LegendLineItem[] = [];
  const hasSolid = meta.edges.some((e) => !e.dashed && !e.bidirectional && !e.undirected);
  const hasDashed = meta.edges.some((e) => e.dashed);
  const hasBidir = meta.edges.some((e) => e.bidirectional);

  if (hasSolid) lines.push({ kind: 'solid', label: 'Direct' });
  if (hasDashed) lines.push({ kind: 'dashed', label: 'Dashed' });
  if (hasBidir) lines.push({ kind: 'bidir', label: 'Bidirectional' });

  const palette = buildClassPalette(meta, theme, overrides);
  const colors: LegendColorItem[] = palette.entries;

  return {
    lines,
    colors,
    isEmpty: lines.length === 0 && colors.length === 0,
  };
}
