# Changelog

All notable changes to Diagrams (`diagrams.bebou.app`) are documented in this file.

## [Unreleased]

### Changed
- Rewrote the entire rendering, theming, typography, icon, sketch, `@bebou` tag-sync, and export pipeline into a unified Rust workspace (`crates/topo-core`, `crates/topo-cli` / `bebou-diagrams`, `crates/topo-wasm`) with zero TypeScript duplication.
- Introduced a deterministic, inspectable pre-render `Scene` display list IR consumed identically by `svg.rs`, `pdf.rs`, and the `tiny-skia` + `cosmic-text` + `resvg` rasterizer (`render.rs`) with split underlay/overlay static-layer caching and an opaque `alpha == 255` framebuffer invariant.
- Replaced the browser Canvas 2D renderer with a thin Next.js UI shell (`src/components/TopoApp.tsx`, `src/lib/wasmCanvas.ts`) loading `/wasm/topo_engine*` and 5 bundled `.woff2` fonts in parallel and blitting via WebGL2 fullscreen quad (`texSubImage2D`, with Canvas 2D `putImageData` fallback).
- Replaced `scripts/render-diagram.mjs` with the standalone native Rust binary `bebou-diagrams` (launched via `scripts/run-cli.mjs`) using `rayon` parallel frame rendering piped straight to `ffmpeg`.
- Extracted URL parameter / base64url deep-linking helpers into `src/lib/urlParams.ts`.

### Removed
- Deleted legacy `engine/` crate, `scripts/render-diagram.mjs`, and obsolete TypeScript modules (`renderer.ts`, `export.ts`, `export.test.ts`, `icons.ts`, `officialIcons.ts`, `sketch.ts`, `semantics.ts`, `themes.ts`, `bebouTags.ts`, `bebouTags.test.ts`, `wasm.ts`, `headless.ts`, `headless.test.ts`).

### Benchmarks
- Cached animated frame (`01_multi_cloud.d2`, `1600x900`, `dpr=1.0`): **1.16 ms** total (`build_scene` 0.04 ms + `render_scene` 1.12 ms).
- Standalone native MP4 export (`01_multi_cloud.d2`, `1600x900`, 1s @ 60 fps): **159.1 render fps** (`--all-intra` `libx264 -g 1`, 377.2 ms total) and **90.0 render fps** (`h264_videotoolbox`, 666.4 ms total).
- TypeScript duplication across layout, theming, icon, sketch, tag-sync, and export logic: **0** files.
