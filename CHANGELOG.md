# Changelog

All notable changes to Diagrams (`diagrams.bebou.app`) are documented in this file.

## [Unreleased]

## [0.2.1]

### Added
- Added anonymized 66-node / 14-group / 67-edge compound-graph stress fixture `crates/topo-core/tests/fixtures/19_ecosystem_scale_stress.d2` to `pre_render_invariants` (`31` crossings, `0` collinear overlaps, `192` bends, `2321×1648` / `1.41:1`).

### Changed
- Hierarchical compound layout (`layout.rs`): added bottom-up compound packer with external-aware shelf re-orientation and hub-centric subgroup packing, plus whole-group H/V mirror and pairwise leaf-slot crossing minimization.
- Orthogonal routing (`router.rs`): enforced universal group header exclusion, foreign-group corridor routing, turn-direction-sorted `11 px` parallel bus lanes, cold rip-up-and-reroute, and orthogonal dogleg collapse.
- Label placement & scene typography (`labels.rs`, `scene.rs`): added LCA-contained internal labels, header-crossing leader guard, source-third fan-in label bias, stricter border/pill halos, scale-aware root header typography, and centered overview legend.

### Benchmarks
- Large compound-graph readability (`66` nodes, `14` nested groups, `67` edges): crossings **`145 → 71`** (`-51%`), bends **`255 → 250`**, bounds **`4022×1829` (`2.20:1`) → `3467×1960` (`1.77:1`)**, `0` pierced group headers, `0` overlapping label pills, `0` collinear tracks, independent visual QA **`3.20 → 8.84 / 10`**.

## [0.2.0]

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
