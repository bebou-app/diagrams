# Diagrams: notes for agents

Force-directed infrastructure, network, security, UML, and technical diagram studio (`diagrams.bebou.app`). English only; minimal Bebou style (`#FFD23F`, `#2B1A10`, `#D3336A`, light/dark mode, 320–390 px mobile checks, header links to `bebou.app` and `@pierre_paci`).

## Commands

- `npm run dev`: builds the Rust/WASM engine into `public/wasm/` (syncing `assets/fonts/*.woff2` to `public/fonts/`), then runs the Next.js dev server
- `npm run build:wasm`: compiles `crates/topo-wasm` with `wasm-pack` (`+simd128`) into `public/wasm/` and syncs runtime `.woff2` fonts into `public/fonts/`
- `npm run build:cli`: builds the standalone native Rust renderer `target/release/bebou-diagrams` (with bundled fonts)
- `npm run render -- <input.d2|input.mmd> --out <file.svg|file.png|file.pdf|file.mp4>`: launches `target/release/bebou-diagrams` via `scripts/run-cli.mjs` (auto-builds if missing) for zero-browser SVG/PNG/PDF/60 fps MP4 rendering
  - Layout & visual declutter flags: `--minimal-cards`, `--collapse-labels`, `--focus <CLASS_OR_GROUP>`, `--detail full|macro`
  - Video & inspection flags: `--all-intra` for `bebou-motion` `VideoPlate`, `--stages <json>` progressive reveals with `lockCameraToFinal`, `--print-url` for `https://diagrams.bebou.app/#d2=...`, `--metrics-json` (includes `cognitive` report on SVG/PNG/PDF)
- `npm run ci`: runs `npm run test:rust && npm run build:wasm && npm run build:cli && npm test && npm run typecheck && npm run build`

## Releases & Distribution

- `v0.5.0` release workflow: `.github/workflows/release.yml` triggers on `v*` tags, builds `bebou-diagrams` release tarballs for macOS (`aarch64-apple-darwin`, `x86_64-apple-darwin`) and Linux (`x86_64-unknown-linux-gnu`), emits `SHA256SUMS.txt`, and publishes to GitHub Releases.
- Homebrew distribution: `ppaci/tap` (`brew tap ppaci/tap && brew install bebou-diagrams` or `brew install ppaci/tap/bebou-diagrams`; optional `ffmpeg` for MP4 export).

## Architecture rules

- Single Rust workspace with three crates — **zero layout, theming, icon, sketch, tag-parsing, or export duplication in TypeScript**:
  - `crates/topo-core`: graph IR (`ir.rs`), D2/Mermaid parsers (`d2.rs`, `mermaid.rs`), Barnes-Hut force layout (`layout.rs`, `quadtree.rs`), obstacle-aware routing with line-jump arcs (`router.rs`), label repulsion (`labels.rs`), themes (`themes.rs`), dynamic OKLab/WCAG semantic class palettes (`semantics.rs`), vector + official icons (`icons.rs`, `official_icons.rs`), deterministic sketch geometry (`sketch.rs`), `@bebou` tag parser/sync (`bebou_tags.rs`), Cognitive Load Index analyzer (`cognitive.rs`), camera/hit-test (`camera.rs`), isolated `cosmic-text` + `wuff` font registry (`fonts.rs`), pre-render `Scene` display list (`scene.rs`), SVG (`svg.rs`) & PDF (`pdf.rs`) writers, `tiny-skia` + `resvg` rasterizer with static-layer cache (`render.rs`), and pure-Rust `DiagramEngine` (`engine.rs`).
  - `crates/topo-cli`: standalone binary `bebou-diagrams` (`bundled-fonts` feature) with `rayon` parallel frame rendering piped straight to `ffmpeg`.
  - `crates/topo-wasm`: `TopoWasmStudio` WebAssembly bindings exposing `DiagramEngine` and an opaque RGBA8 framebuffer pointer (`alpha == 255`).
- Thin Next.js frontend (`src/`): `src/lib/wasmCanvas.ts` fetches `/wasm/topo_engine*` + the 5 `/fonts/*.woff2` files in parallel, registers fonts into WASM, and blits the opaque RGBA8 framebuffer via WebGL2 fullscreen quad (`texSubImage2D`, with Canvas 2D `putImageData` fallback). `src/components/TopoApp.tsx` is a pure UI shell forwarding pointer/wheel/toolbar actions to Rust.
- `crates/topo-core/src/ir.rs` is the language-agnostic graph IR (`d2.rs` and `mermaid.rs` auto-detect D2 vs Mermaid `flowchart`/`graph`/`classDiagram`/`C4Component`/`C4Deployment`).
- Dynamic classes & colors (`semantics.rs`): never hardcode a closed class enum or fixed legend labels; preserve arbitrary `class` names verbatim, assign collision-free OKLab-separated contrast-checked colors for arbitrary class counts (1–30+), and expose curated per-theme 5×3 swatch palettes (never a raw RGB color picker).
- UML support: `GraphIR` supports UML Class compartments (`fields`, `methods`, `stereotype`), Component / Artifact / 3D Deployment Node shapes, and UML relationship markers (`hollow-triangle`, `filled-diamond`, `hollow-diamond`).
- Physics advances by real elapsed time accumulated in fixed steps (`FIXED_DT = 1/120`) so 60 Hz and 120 Hz screens move at the same speed.
- Geometric, cognitive-load, pre-render, post-render, and CLI CI gates live across `crates/topo-core/src/tests.rs`, `crates/topo-core/tests/adversarial_geometry.rs`, `crates/topo-core/tests/cognitive_load.rs`, `crates/topo-core/tests/pre_render_invariants.rs`, `crates/topo-core/tests/render_verification.rs` (19-fixture corpus under `crates/topo-core/tests/fixtures/`), and `crates/topo-cli/tests/cli_integration.rs`: zero node/group/label overlaps, zero edge-through-node or foldback hits, zero edge cuts through group headers, zero-stub / zero-collinear invariants, CLI baseline gates, opaque `alpha == 255`, byte-identical determinism, animated-dash delta with static node interiors, `resvg` SVG parse parity, PNG/PDF signatures, and settled `frame_rms < 0.08 px`.
- UI & visual rules: never display engine/WASM/FPS telemetry jargon; keep `D2 source` above `Examples` in the left pane; keep Force Preset descriptions, slider labels, and Legend terms general-purpose; Sketch Mode keeps the active theme's neutral background and grid using deterministic seeded geometry.
- Headless embed, URL deep-linking & controller (`src/lib/urlParams.ts`, `src/components/TopoApp.tsx`): supports `?embed=1`, `#d2=<base64url>` / `?d2=<base64url>`, `?theme=<id>`, and `window.__diagrams` (`ready`, `load`, `setCamera`, `fitView`, `getCamera`, `getBounds`, `setElapsed`, `renderFrame`, `exportSVG`, `exportPNGDataUrl`, `getState`).
