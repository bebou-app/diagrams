# Topo: notes for agents

Force-directed infrastructure, network, security, and technical diagram studio (`diagrams.bebou.app`). English only; minimal Bebou style (`#FFD23F`, `#2B1A10`, `#D3336A`, light/dark mode, 320–390 px mobile checks, header links to `bebou.app` and `@pierre_paci`).

## Commands

- `npm run dev`: builds the Rust/WASM engine into `public/wasm/`, then runs Next.js dev server
- `npm run build:wasm`: compiles `engine/` with `wasm-pack` (`+simd128`) into `public/wasm/`
- `npm run ci`: runs `npm run test:rust && npm run build:wasm && npm test && npm run typecheck && npm run build`
- `npm run render -- <input.d2|input.mmd> --out <file.svg|file.png|file.mp4>`: zero-dependency CLI renderer (pure Node WASM fast path for `.svg`; deterministic headless Chrome CDP + `ffmpeg` for `.png`, `60 fps` `.mp4`, `--all-intra` for `bebou-motion` `VideoPlate`, `--stages <json>` progressive reveals with `lockCameraToFinal`, and `--print-url` for `https://diagrams.bebou.app/#d2=...`).

## Architecture rules

- All parsing, physics layout, obstacle-aware routing, and label repulsion live in `engine/` (Rust compiled to WebAssembly). Do not reimplement layout or routing in TypeScript.
- `engine/src/ir.rs` is the language-agnostic graph IR (`d2.rs` and `mermaid.rs` both target it, with `parse_source` auto-detecting D2 vs Mermaid `flowchart`/`graph`/`classDiagram`/`C4Component`/`C4Deployment`).
- Dynamic classes & colors (`src/lib/semantics.ts`): never hardcode a closed class enum or fixed legend labels; preserve arbitrary `class` names verbatim from D2/Mermaid (`classes` / `classDef` / element `class`), derive legend labels dynamically from the class name, assign collision-free OKLab-separated contrast-checked colors for arbitrary class counts (1–30+), and use curated per-theme 15-color swatch palettes (Excalidraw-style 5×3 popover, never a raw RGB color picker) for user overrides across canvas, legend, and SVG/PNG/PDF exports.
- UML support: `GraphIR` supports UML Class compartments (`fields`, `methods`, `stereotype`), Component / Artifact / 3D Deployment Node shapes, and UML relationship markers (`hollow-triangle`, `filled-diamond`, `hollow-diamond`). Keep Mermaid multiline quoted labels intact via `split_logical_lines`.
- Physics advances by real elapsed time accumulated in fixed steps (`FIXED_DT = 1/120`) so 60 Hz and 120 Hz screens move at the same speed.
- Geometric invariants enforced in `engine/src/tests.rs`: zero node-node overlap, zero sibling group overlap, zero edge segments cutting through non-endpoint nodes (in both 90° Step and Curved modes), zero edge labels overlapping nodes, group headers, or other labels, settled `frame_rms < 0.08 px`, and natural Left→Right / Top→Bottom reading flow anchored from entry points (`in_degree == 0`).
- UI & visual rules: never display engine/WASM/FPS telemetry jargon; keep `D2 source` above `Examples` in the left pane; keep Force Preset descriptions, slider labels, and Legend terms general-purpose (never coupled to a single example); Sketch Mode adds hand-drawn strokes and typography while keeping the active theme's neutral background and grid.
- Sketch mode (`src/lib/sketch.ts`) uses deterministic seeded PRNG per element id so strokes never jitter at 120 FPS and match cleanly between Canvas and SVG export.
- Headless embed, URL deep-linking & controller (`src/lib/headless.ts`, `src/components/TopoApp.tsx`): supports `?embed=1` (hides chrome so `.stage` fills `100vw × 100vh`, keeping legend when `@bebou legend: on`), `#d2=<base64url>` / `?d2=<base64url>` (UTF-8 base64url source auto-load), `?theme=<id>` (fallback when no `@bebou theme:` tag is present), and `window.__diagrams` (`ready`, `load`, `setCamera`, `fitView`, `getCamera`, `getBounds`, `setElapsed`, `renderFrame`, `exportSVG`, `exportPNGDataUrl`, `getState`). Includes 6 `agent/*` glyphs (`agent/bot`, `agent/brain`, `agent/loop`, `agent/doc`, `agent/check`, `agent/git`) and `preloadIcons()`.
