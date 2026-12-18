import { readFileSync } from 'node:fs';
import { dirname, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { describe, expect, it } from 'vitest';
import {
  computeFitCamera,
  decodeDiagramParam,
  encodeDiagramParam,
  parseDiagramUrlParams,
  renderHeadlessSvg,
} from './headless';
import {
  ICON_GLYPHS,
  buildIconSvgMarkup,
  getIconSvgBody,
  getProviderStyle,
  iconSubLabel,
  normalizeIconKey,
  preloadIcons,
} from './icons';
import { THEMES } from './themes';
import { TopoEngineClient } from './wasm';

const LIB_DIR = dirname(fileURLToPath(import.meta.url));
const WASM_DIR = resolve(LIB_DIR, '../../public/wasm');

describe('base64url diagram parameter encoding & URL parsing', () => {
  it('roundtrips ASCII, multiline D2, and Unicode (arrows, accents, guillemets, CJK, emoji)', () => {
    const samples = [
      '',
      'a -> b: hello',
      [
        '# @bebou theme: darkops',
        '# @bebou legend: off',
        'orch: "Orchestrator → Plan" { icon: agent/brain; class: anchor }',
        'rev: "Révision «QA» 日本語 🤖" { icon: agent/check }',
        'orch -> rev: "120 Hz → OK"',
      ].join('\n'),
    ];

    for (const src of samples) {
      const encoded = encodeDiagramParam(src);
      expect(encoded).not.toMatch(/[+/=]/);
      expect(decodeDiagramParam(encoded)).toBe(src);
    }
  });

  it('returns null for malformed base64url strings', () => {
    expect(decodeDiagramParam('!!!not-base64!!!')).toBeNull();
    expect(decodeDiagramParam('abcde')).toBeNull();
    // Invalid UTF-8 byte sequence (0xFF 0xFE) in base64url
    expect(decodeDiagramParam('__4')).toBeNull();
  });

  it('parses ?embed=1, ?theme=, and #d2= / ?d2= URL params cleanly', () => {
    const src = 'a -> b: flow';
    const enc = encodeDiagramParam(src);

    const fromHash = parseDiagramUrlParams('?embed=1&theme=darkops', `#d2=${enc}`);
    expect(fromHash).toEqual({ embed: true, source: src, theme: 'darkops' });

    const fromQuery = parseDiagramUrlParams(`?d2=${enc}&theme=blueprint`, '');
    expect(fromQuery).toEqual({ embed: false, source: src, theme: 'blueprint' });

    const invalidTheme = parseDiagramUrlParams('?embed=0&theme=unknown', '');
    expect(invalidTheme).toEqual({ embed: false, source: null, theme: null });

    // Hash takes precedence over query when both exist
    const hashSrc = 'x -> y';
    const both = parseDiagramUrlParams(`?d2=${enc}`, `#d2=${encodeDiagramParam(hashSrc)}`);
    expect(both.source).toBe(hashSrc);
  });
});

describe('agent icon glyphs and preloadIcons', () => {
  const agentKeys = [
    'agent/bot',
    'agent/brain',
    'agent/loop',
    'agent/doc',
    'agent/check',
    'agent/git',
  ] as const;

  it('exposes all 6 clean 24x24 agent stroke glyphs and provider styling', () => {
    for (const key of agentKeys) {
      expect(ICON_GLYPHS[key]).toBeTruthy();
      expect(normalizeIconKey(key)).toBe(key);
      expect(normalizeIconKey(`  ${key.toUpperCase()}.svg `)).toBe(key);

      const prov = getProviderStyle(key);
      expect(prov.id).toBe('agent');
      expect(prov.tag).toBe('Agent');
      expect(iconSubLabel(key, 'rectangle')).toBe(`Agent · ${key.split('/')[1]}`);

      const body = getIconSvgBody(key, '#4F46E5');
      expect(body).toContain('#4F46E5');
      expect(body).not.toContain('stroke="C"');
      expect(body).not.toContain('fill="C"');

      const markup = buildIconSvgMarkup(key, '#2563EB', 10, 20, 24);
      expect(markup).toContain('<g transform="translate(10.0 20.0) scale(1.000)">');
      expect(markup).toContain('#2563EB');
    }
  });

  it('preloadIcons resolves cleanly when Image is absent (Node)', async () => {
    await expect(
      preloadIcons(
        {
          nodes: [{ id: 'a', label: 'Bot', icon: 'agent/bot', shape: 'rectangle', cls: '' }],
          groups: [],
          edges: [],
          warnings: [],
        },
        THEMES.swiss
      )
    ).resolves.toBeUndefined();
  });
});

describe('computeFitCamera', () => {
  it('centers bounds cleanly and clamps zoom within limits', () => {
    const cam = computeFitCamera([0, 0, 800, 400], 1600, 900, { padding: 40 });
    expect(cam.x).toBeCloseTo(400, 5);
    expect(cam.y).toBeCloseTo(200, 5);
    // Available 1520x820 vs 800x400 -> 1.9, clamped to default maxZoom 1.22
    expect(cam.zoom).toBeCloseTo(1.22, 5);

    const zoomedOut = computeFitCamera([-1000, -500, 1000, 500], 800, 600, {
      padTop: 80,
      padBottom: 40,
      padSide: 40,
    });
    // availW = 720, bw = 2000 -> zoom = 0.36; availH = 480, bh = 1000 -> 0.48
    expect(zoomedOut.zoom).toBeCloseTo(0.36, 5);
    expect(zoomedOut.x).toBeCloseTo(0, 5);
    // Asymmetric top/bottom padding shifts camera center upward slightly so diagram clears top legend
    expect(zoomedOut.y).toBeCloseTo(-((80 - 40) * 0.5) / 0.36, 3);
  });
});

describe('headless Node WASM SVG rendering via initSync', () => {
  it('initializes TopoEngineClient with wasmBytes and generates standalone vector SVG', async () => {
    const wasmBytes = readFileSync(resolve(WASM_DIR, 'topo_engine_bg.wasm'));
    const wasmBaseUrl = pathToFileURL(WASM_DIR).href;

    const d2 = [
      '# @bebou theme: darkops',
      '# @bebou legend: on',
      'plan: "Planner" { icon: agent/brain; class: anchor }',
      'code: "Coder" { icon: agent/bot; class: worker }',
      'review: "Verifier" { icon: agent/check; class: worker }',
      'git: "Commit" { icon: agent/git; class: output }',
      'plan -> code: "spec"',
      'code -> review: "diff"',
      'review -> plan: "retry" { style.stroke-dash: 3 }',
      'review -> git: "pass"',
    ].join('\n');

    // Direct TopoEngineClient.create({ wasmBytes }) sanity check
    const client = await TopoEngineClient.create({ wasmBaseUrl, wasmBytes });
    try {
      const meta = client.loadD2(d2, false);
      expect(meta.nodes.length).toBe(4);
      expect(meta.edges.length).toBe(4);
      const bounds = client.bounds();
      expect(bounds[2] - bounds[0]).toBeGreaterThan(100);
    } finally {
      client.dispose();
    }

    // End-to-end headless SVG render
    const { svg, meta, config } = await renderHeadlessSvg(d2, { wasmBaseUrl, wasmBytes });
    expect(config.theme).toBe('darkops');
    expect(meta.nodes.length).toBe(4);
    expect(svg.startsWith('<svg xmlns="http://www.w3.org/2000/svg"')).toBe(true);
    expect(svg.endsWith('</svg>')).toBe(true);
    expect(svg).toContain('Planner');
    expect(svg).toContain('Verifier');
    expect(svg).toContain('topo-legend');
  });

  it('applies theme fallback when @bebou theme is absent', async () => {
    const wasmBytes = readFileSync(resolve(WASM_DIR, 'topo_engine_bg.wasm'));
    const wasmBaseUrl = pathToFileURL(WASM_DIR).href;
    const { svg, config } = await renderHeadlessSvg('a: "Docs" { icon: agent/doc }\nb: "Loop" { icon: agent/loop }\na -> b', {
      wasmBaseUrl,
      wasmBytes,
      theme: 'blueprint',
    });
    expect(config.theme).toBe('blueprint');
    expect(svg).toContain(THEMES.blueprint.canvasBg);
  });
});
