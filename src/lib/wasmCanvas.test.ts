import { readFileSync } from 'node:fs';
import { dirname, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { describe, expect, it } from 'vitest';
import { BUNDLED_FONT_FILES, TopoStudioClient } from './wasmCanvas';

const LIB_DIR = dirname(fileURLToPath(import.meta.url));
const WASM_DIR = resolve(LIB_DIR, '../../public/wasm');
const FONTS_DIR = resolve(LIB_DIR, '../../public/fonts');

function loadLocalStudioAssets() {
  const wasmBytes = readFileSync(resolve(WASM_DIR, 'topo_engine_bg.wasm'));
  const fontBytesList = BUNDLED_FONT_FILES.map((file) => new Uint8Array(readFileSync(resolve(FONTS_DIR, file))));
  const wasmBaseUrl = pathToFileURL(WASM_DIR).href;
  return { wasmBytes, fontBytesList, wasmBaseUrl };
}

describe('TopoStudioClient (WASM initSync + bundled fonts)', () => {
  it('initializes, loads themes/presets, parses D2, renders opaque RGBA, and exports SVG/PNG/PDF', async () => {
    const assets = loadLocalStudioAssets();
    const client = await TopoStudioClient.create(assets);
    try {
      const meta = client.themesAndPresets();
      expect(meta.themes.length).toBe(5);
      expect(meta.presets.length).toBe(4);
      for (const th of meta.themes) {
        expect(th.swatches.length).toBe(15);
      }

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

      client.setViewport(800, 450, 1);
      const loaded = client.loadSource(d2, { settleTicks: 120 });
      expect(loaded.config.theme).toBe('darkops');
      expect(loaded.metadata.nodes.length).toBe(4);
      expect(loaded.metadata.edges.length).toBe(4);
      expect(loaded.legend.isEmpty).toBe(false);

      client.fitView(28, 28, 28);
      client.renderFrame(0);
      const fb = client.framebuffer();
      expect(fb.width).toBe(800);
      expect(fb.height).toBe(450);
      expect(fb.len).toBe(800 * 450 * 4);
      expect(fb.ptr).toBeGreaterThan(0);

      // Verify opaque alpha invariant directly from WASM linear memory
      const rgba = new Uint8Array(client.memory.buffer, fb.ptr, fb.len);
      expect(rgba[3]).toBe(255);
      expect(rgba[rgba.length - 1]).toBe(255);

      const svg = client.exportSvg();
      expect(svg.startsWith('<svg xmlns="http://www.w3.org/2000/svg"')).toBe(true);
      expect(svg.endsWith('</svg>')).toBe(true);
      expect(svg).toContain('Planner');
      expect(svg).toContain('topo-legend');

      const png = client.exportPng({ scale: 1 });
      expect(png[0]).toBe(0x89);
      expect(png[1]).toBe(0x50);
      expect(png[2]).toBe(0x4e);
      expect(png[3]).toBe(0x47);

      const pdf = client.exportPdf(1);
      const header = new TextDecoder().decode(pdf.subarray(0, 8));
      expect(header).toBe('%PDF-1.4');

      const state = client.getState();
      expect(state.theme).toBe('darkops');
      expect(state.nodeCount).toBe(4);
      expect(state.edgeCount).toBe(4);
    } finally {
      client.dispose();
    }
  });
});
