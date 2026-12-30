# Changelog

All notable changes to Diagrams (`diagrams.bebou.app`) are documented in this file.

## [Unreleased]

## [0.4.0]

### Added
- U-turn & superlinear per-edge bend penalties (`crates/topo-core/src/cognitive.rs`): `u_turn_count` (consecutive same-sign 90° turns forming 180° U-hooks) and `superlinear_bend_penalty` (`Σ max(0, bends - 2)^1.6 / N`) wired into `CognitiveLoadReport`, `EdgeBottleneck`, and `route_cognitive_penalty`, plus 2 deterministic unit tests (`u_turn_scores_strictly_worse_than_z_step`, `superlinear_concentrated_bends_score_worse_than_balanced`).
- Visual declutter & progressive-disclosure modes (`scene.rs`, `svg.rs`, `render.rs`, `engine.rs`, `bebou-diagrams` CLI):
  - Dedicated `topo-edge-jumps` pass rendering 90° orthogonal line-jump hop arcs (background gap + semicircular bridge arc) identically in SVG and `tiny-skia`.
  - Three-tier edge stroke weight & opacity hierarchy across cross-zone, intra-group, and muted edges.
  - CLI flags `--minimal-cards`, `--collapse-labels` (merges identical sibling fan-in badges as `label (×N)`), `--focus <CLASS_OR_GROUP>` (dims non-matching elements to `0.15` opacity), and `--detail macro` (collapses nested compounds to top-level C4/executive groups), plus 5 integration tests in `crates/topo-cli/tests/cli_integration.rs`.

### Changed
- Bend reduction, hub fan-out balancing, stub clearance & box padding (`layout.rs`, `router.rs`, `labels.rs`):
  - Enforced minimum `22 px` orthogonal port stub before the first/last bend on cold renders and dogleg collapses so arrowheads never overlap corners.
  - Raised cold orthogonal edge-to-non-endpoint-box clearance (`node_pad 14.0`, `fast_tight_pad 12.5`, `fast_loose_pad 16.0`, `astar_tight_pad 6.0`, `wide_lanes` nudge `10.0`) while keeping warm interactive drags on tight hysteresis pads with zero reversals.
  - Activated hub congestion balancing (`<= 4` ports/face cap) on both large graphs (`n > 20`) and high-degree star hubs (`max_node_deg >= 8`), plus cold post-pack lane alignment (`n >= 12`), direct 0-bend straight / 1-bend L-shape candidates, multi-face L/U-turn re-siding, stronger `collapse_ortho_doglegs` (6 passes, spans `[6, 5, 4, 3]`), and `+240` A* U-turn turn penalties.
  - Expanded bend-aware group sizing (hub gutters `96×74`, extra `22×18`, pads `44/66/42` depth-0 / `36/58/38` depth-1+) and cold label border-straddle guard (`4800` penalty, `12 px` pad).

### Benchmarks
- Public fixture cognitive-load deltas (`v0.3.0 → v0.4.0`, **18 / 19** fixtures in `Airy` band, `0` collinear overlaps across **19 / 19** fixtures):
  - `10_high_classes_24.d2`: `CLI 17.1 (Airy)` (`8` crossings, `2.50` bends/e, `min_gap 14.4 px`, `close18 3.1%`), down from `38.7 (Moderate)` before high-degree hub balancing.
  - `19_ecosystem_scale_stress.d2`: `CLI 37.3 → 32.7 (Clean)`, `bends 192 → 146` (`2.18/e`), `collinear = 0`, `maxPortsOnFace = 4`.
  - `13_large_mesh_60.d2`: `CLI 11.0 → 7.5 (Airy)`, `close18 0.0%`, `min_gap 18.4 px`.
  - `03_k8s_mesh.d2`: `CLI 17.1 → 13.4 (Airy)`, `close18 0.0%`, `min_gap 18.4 px`.

## [0.3.0]

### Added
- Quantitative Cognitive Load Index (`crates/topo-core/src/cognitive.rs`): `CognitiveLoadReport`, `CognitiveLoadBand` (`Airy` / `Clean` / `Moderate` / `Overloaded`), `EdgeBottleneck`, `route_cognitive_penalty`, and 8 orthogonal normalized sub-scores (`edge_crowding`, `crossings`, `clearance`, `bends`, `labels`, `ports`, `density`, `sprawl`), wired into `DiagramEngine::cognitive_load()` and CLI `--metrics-json` (`cognitive`).
- Permanent per-tier cognitive-load CI regression gates across all 19 fixtures (`crates/topo-core/tests/cognitive_load.rs`) locking `cli_score`, `close_parallel_frac_18`, and `collinear_overlaps` with deterministic bit-identical repeatability.
- 7 synthetic unit tests verifying monotonic parallel-gap crowding, port-neighborhood masking, acute vs. orthogonal crossing weights, parallel-only border hugging, hub port fan-out, label owner ambiguity, and dogleg micro-jogs.

### Changed
- Wider orthogonal edge spacing & routing (`router.rs`): raised cold `lane_step` to `22 / 18 px` and `min_sep` to `18 / 15 px`, emitted multi-lane inter-group corridor axes (`±20 / ±40 px`), split parallel proximity into a three-tier cold cost (`< 4 px`, `4..18 px`, `18..26 px`) below crossing cost (`cross_weight = 900.0`, cold curved A* fallback `520.0`), widened port distribution (`face_cap` divisor `16.5`, `stub_step` up to `10 px`), added cognitive-guided cold rip-up-and-reroute, crossing-hotspot rip-up, collinear/crowding breaker with PCB stub-jog escape, and post-nudge dogleg collapse across all pairs. Live-drag routes retain smooth hysteresis with zero reversals.
- Balanced compound gutters (`layout.rs`): raised `pack_leaf_block` gutters (`gx = 72/56`, `gy = 58/46`, hub `80/64`), `group_inner_gaps` (`60 + (t · 5.8).min(88)`), border pads (`36/60/34` & `28/54/30`), and `busiest_seam`-scaled inter-root corridors clamped to `[90, 172]` with horizontal aspect bias.
- Stricter label ownership (`labels.rs`): expanded cold non-owner wire halo to `8 px+`, group-border straddle guard to `±10 px`, and long-leader penalty (`> 28 / > 48 px`).
- Updated `pre_render_invariants.rs` crossing ceiling for `03_k8s_mesh.d2` (`r=1` Curved mode) from `6 → 7` (Orthogonal improved `24.3 → 17.1 Airy`, `21.3% → 0.0% < 18%`, `collinear_overlaps == 0` across all 19 fixtures).

### Benchmarks
- Public fixture cognitive-load deltas (`v0.2.1 → v0.3.0`, **17 / 19** fixtures in `Airy` band, `0` collinear overlaps across 18 / 19 fixtures):
  - `19_ecosystem_scale_stress.d2`: `CLI 41.1 → 37.3`, `close18 12.8% → 6.4%`, `pre_render` `collinear = 0` (`37` crossings).
  - `01_multi_cloud.d2`: `CLI 10.4 → 5.4`, `close18 2.9% → 0.0%`.
  - `03_k8s_mesh.d2`: `CLI 24.3 → 17.1` (`Airy`), `close18 21.3% → 0.0%`.
  - `13_large_mesh_60.d2`: `CLI 18.9 → 11.0`, `close18 10.6% → 0.0%`, `min_gap 9.2 → 22.0 px`.
  - `02_security_zero_trust.d2`: `CLI 15.8 → 9.1`, `close18 14.6% → 0.0%`.
  - `16_crossing_stress.d2`: `CLI 13.6 → 8.2`, `close18 6.8% → 0.0%`, `min_gap 2.1 → 18.0 px`.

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
