# Diagrams

Live force-directed technical diagram studio at **https://diagrams.bebou.app**.

Write D2 or Mermaid text, drag nodes or cloud groups to reflow in real time at 120 FPS, switch between 90° obstacle-avoiding orthogonal steps and smooth curves, toggle animated traffic pulses or deterministic sketch mode, and export to PNG, vector SVG, PDF, or 60 fps MP4.

## Architecture

One unified Rust workspace powers both the web studio and the native CLI with zero TypeScript rendering duplication:

- **`crates/topo-core`** — graph IR (`ir.rs`), D2/Mermaid parsers (`d2.rs`, `mermaid.rs`), Barnes-Hut compound force layout (`layout.rs`, `quadtree.rs`), obstacle-aware routing (`router.rs`), label repulsion (`labels.rs`), themes (`themes.rs`), OKLab/WCAG dynamic class palettes (`semantics.rs`), icons (`icons.rs`, `official_icons.rs`), deterministic sketch geometry (`sketch.rs`), `@bebou` tag sync (`bebou_tags.rs`), isolated `cosmic-text` + `wuff` font registry (`fonts.rs`), pre-render `Scene` display list (`scene.rs`), SVG/PDF writers (`svg.rs`, `pdf.rs`), and `tiny-skia` + `resvg` rasterizer with static-layer cache (`render.rs`).
- **`crates/topo-cli`** (`bebou-diagrams`) — standalone native binary with bundled fonts and `rayon` parallel frame workers piping raw RGBA straight to `ffmpeg`.
- **`crates/topo-wasm`** (`TopoWasmStudio`) — WebAssembly bindings exposing `DiagramEngine` and an opaque RGBA8 framebuffer to the browser.
- **`src/`** — thin Next.js UI shell using `src/lib/wasmCanvas.ts` to blit the WASM framebuffer via WebGL2 (`texSubImage2D`, automatic Canvas 2D fallback).

## Development

```bash
npm install
npm run dev
```

Render headless from the CLI (SVG, PNG, PDF, or MP4):

```bash
npm run render -- input.d2 --out output.mp4 --size 1600x900 --duration 6 --all-intra
```

Run the full check suite (Rust workspace + integration suites + WASM + CLI + Vitest + TypeScript + Next.js static export):

```bash
npm run ci
```
