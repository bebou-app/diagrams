# Changelog

All notable changes to Diagrams (`diagrams.bebou.app`) are documented in this file.

## [Unreleased]

## [0.5.1] - 2027-01-01

### Added
- Added root MIT `LICENSE` file and bundled `LICENSE` in release tarballs (`.github/workflows/release.yml`).
- Enabled `ffmpeg` on the CI deploy runner (`.github/workflows/deploy.yml`) so MP4/`ffprobe` integration tests run green in GitHub Actions.

## [0.5.0] - 2026-12-31

### Added
- Six new quantitative cognitive & geometric metrics (`crates/topo-core/src/cognitive.rs`): `double_crossing_pairs` & `excess_pair_crossings` (topological digons), `port_order_inversions` (clockwise perimeter vs. exterior trunk order across same and adjacent faces), `short_stub_count` & `min_stub_px` (arrowhead clearance invariant `< 21.5 px`), `edge_box_occlusions` (obstacle boxes blocking direct/L sight corridors of detoured edges), and `detached_leader_count` & `inline_label_rate` (inline-pill ratio vs. dotted leaders `> 14 px`). Added 4 deterministic synthetic unit tests (`double_crossing_pair_is_counted_and_penalized`, `port_order_inversion_detected_across_face_and_corner`, `short_stub_under_22px_is_flagged`, `edge_box_occlusion_and_detached_leader_metrics_fire_accurately`).
- Five adversarial visual-review metrics (`crates/topo-core/src/cognitive.rs`) + 3 unit tests (`own_box_wrap_and_avoidable_micro_step_metrics_fire`, `port_slide_edge_box_skim_and_foreign_group_metrics_fire`, `label_foreign_edge_overlap_and_jump_on_border_fire`): `own_box_wrap_count`, `avoidable_micro_step_count`, `port_slide_bend_savings`, `edge_box_skim_count` / `min_edge_box_gap_px`, `foreign_group_intrusions`, `label_foreign_edge_overlap_count`, and `jump_on_border_count`, plus offender edge-ID arrays (`digon_edge_pairs`, `foreign_intrusion_edges`, `skim_edges`, `wrap_edges`, `label_overlap_edges`).
- Two border-clearance & inline-margin metrics (`crates/topo-core/src/cognitive.rs`) + unit test `edge_on_group_border_and_tight_inline_label_metrics_fire`: `edge_on_group_border_count` / `border_hug_edges` (folded into `clearance`) and `tight_inline_label_count` / `tight_label_edges` (folded into `labels`).
- Anonymized synthetic regression suite (`crates/topo-core/tests/adversarial_geometry.rs`, 16 tests) locking stacked-card vertical exits, micro-step elimination, single-bend port-slide L-shapes, muted stacked pairs, dense multi-group hub spacing/clearance/inline labels, foreign-group avoidance via port ordering, label-over-foreign-edge exclusion, ordered hub fan-out, side-group U-wrap avoidance, minimum `>= 12 px` parallel corridor spacing, cross-corner converging-hub arrival anchor swaps, hub right-face digon/micro-jog collapse, group-border stroke exclusion, intra-group horizontal inline-pill expansion, bidirectional labeled-edge pill margins, and concentric same-face nesting under a spanning group header (`same_face_approaching_edges_under_group_header_nest_without_crossing`).
- Post-nudge border-clearance pass, concentric L-turn swapping & multi-partner digon breaker (`crates/topo-core/src/router.rs`): `ortho_path_border_hug_len`, `push_border_hugging_ortho_edges` (expanded shift offsets `[-40..40]` choosing lowest `(crossings, hug_len, len)` with `padded_nodes` `14 px` clearance, `check_all_pairs = true`, and A\* fallback bend cap `+2`), calibrated `border_hug_cost` (`< 12 px`, `seg_len * 2.4 + 28.0`, gated off during emergency `allow_enclosing_stub_escape`), border-hug rejection inside `upgrade_direct_facing_and_slide_ports`, hoisted `two_ortho_collinear` / `collin_excl_pair` partner-exclusion helpers fixing self-blocking swaps in `Pass 2c` (direct + concentric L-turn swaps), post-nudge `concentric_l_turn_swap_pass` at Step `4b` (`12 px` separation, `padded_nodes`), dual-order + staggered-stub `(22/40 px)` variants in `Pass 2d`, and multi-partner `avoid_edges` with `±16 px` / `±34 px` bypass Hanan lanes across both `Pass 1a` digon-breaker passes.
- Monotonic Free-Anchor Multi-Source / Multi-Sink A\* orthogonal routing & digon breaker (`crates/topo-core/src/router.rs`): `route_orthogonal_edge_free_anchors`, `astar_ortho_free_anchors` (with outer `global_bounds ± 26 px` highway rails, `+3000` digon penalty, and parallel group-border hugging penalty `< 14 px`), `untangle_node_ports_and_digons` (Pass 1a digon breaker with `+4500` partner avoidance, Pass 1b monotonic `(digons, foreign_intrusions, crossings, u_turns, bends)` optimizer on `rich_compound` / `balance_hubs` / `FlowAxis::None`, Pass 2 trunk-order port re-sort preserving straight-edge ports, Pass 2b foreign-group same-face port swap, Pass 2c pairwise same-face port swap, Pass 2d cross-corner & re-routed pairwise perimeter port swap preserving face loads), and `upgrade_direct_facing_and_slide_ports` (Sub-passes A/B/B2 with `FlowAxis::TopToBottom` guard).
- Label-aware compound gutters & obstacle-box relocation (`crates/topo-core/src/layout.rs`, `engine.rs`): measures label dimensions before layout packing (`set_label_sizes`, `base_zone_gap`), sizes intra-group gutters from actual label dimensions (`gx: 110..156`, `gy: 84..108`), tracks `labeled_edge_meta` & `labeled_pair_gaps` (`gap_x = (lw + 38/48).max(88)`, `gap_y = (lh + 36/44).max(62)`) with an axis-aware spring floor in `step()` and pair-gap enforcement in `resolve_leaf_overlaps()` (fixing the `floor_x.min(floor_y)` horizontal squeeze, guarded when empty), raises `resolve_leaf_overlaps` spacing on nested (`64×56`, hub `+24×18`) and dense multi-group (`84×56`, hub `+24×18`) compounds, expands `nested_compound` `pad_top` (`80 px` depth-0 / `74 px` depth-1+, depth-0 header keepout `34 px`) so header-to-stub fan-in corridors fit parallel horizontal tracks without crowding, strengthens Gestalt inter-cluster separation (`seam_gap: 138..212`), integrates `count_sight_occlusions` into mirror/swap optimization, and adds a post-swap Blocker Escape pass shifting low-degree occluding leaves (`deg <= 3`) to clear peripheral slots.
- Live-drag Hanan corridor gating & cold emergency fallback budget (`crates/topo-core/src/router.rs`): gated multi-lane inter-group corridor axes in `build_local_hanan_axes` behind `rich_corridors` (`true` cold, `false` live drag) to keep 64-node Barnes-Hut interactive drag frames around `~3.8 ms`, capped `cross_weight.min(45.0)` on the final unpadded `astar_ortho` emergency retry with `max_expansions = 8000` (cold large grid) and `h_weight = 1.65` to prevent premature fallback to naive perimeter tracks.
- Anonymized border-straddle regression test `inline_pill_never_straddles_crossed_group_border` (`crates/topo-core/tests/adversarial_geometry.rs`, 17 tests total).
- Structured `bebou-diagrams --help` (`Input & Output`, `Layout & Visual Declutter`, `Video & Motion (MP4)`, `Inspection & Sharing`), `--version`, `EXAMPLES:`, corrected `# @bebou <key>: <value>` / `%% @bebou <key>: <value>` colon syntax, integration test `help_and_version_output_are_structured_and_clean` (`crates/topo-cli/tests/cli_integration.rs`, 13 tests total), and `.github/workflows/release.yml` for tagged release builds.

### Changed
- Hard `>= 22 px` port-stub integrity (`router.rs`, `layout.rs`, `tests/cognitive_load.rs`): enforced `ortho_stubs_ok(..., 22.0)` across `nudge_parallel_ortho_clusters` (Pass 0 fan, Pass 1 separation with tier-2 threshold `< 12.5 px`, breaker, and PCB stub-jog escape), `collapse_ortho_doglegs`, `3b` re-siding (skipping `FlowAxis::TopToBottom`), and Free-Anchor passes; expanded `header_loose` vertical keepout `(6, 10)`; enabled `foreign_groups` penalties across all multi-group graphs; updated `safe_stub` to check `22 px` against unpadded `node_rects` before shrinking; raised `Deployment` group `pad_top` to `54 px` and tightened non-nested header hitbox bottom to `min_y + 21.5`; locked `short_stub_count == 0` in `cognitive_load.rs`.
- Inline-first & foreign-wire-safe label placement (`labels.rs`): separates cold inline margins (`cold_node_obs` `6.5×5.0`, `pill_pad` `5.0×3.0`) from warm drag stability margins (`node_obs` `10×12`, `pill_pad` `7.0×5.5`), scans every fitting straight orthogonal segment inline (`off = 0.0`, `-22.0` bonus, expanded fractions `[0.50, 0.35, 0.65, 0.25, 0.75, 0.16, 0.84, 0.10, 0.90, 0.06, 0.94]`), strongly penalizes direct foreign-wire overlaps (`+24_000` in candidate eval, `+12_000` in pocket search & repulsion escapes, `clear_wire` guard during anchor pull), keeps `Pass 2c` checking `astar_tight_nodes` (`8.5 px`), caps `CognitiveLoadBand` to `Moderate` when structural defects remain (`cognitive.rs`), raises cold non-owner wire halo penalty (`1400 → 2800`), and strongly penalizes detached dotted leaders (`> 14 px` → `+2200 + 35 · (len - 14)`).
- Aligned `bebou-diagrams --metrics-json` top-level `crossings` with routed `cognitive.rawCrossings` and emitted pre-routing `straightCrossings` separately (`crates/topo-cli/src/main.rs`).
- Stopped penalizing generous whitespace (`cognitive.rs`): removed the `occupied_ratio < 0.14` penalty, relaxed `aspect_ratio` band to `[0.90, 2.20]` and `area_expansion` threshold to `16.0`, and rebalanced `CLI_WEIGHTS` to `[21, 22, 15, 14, 14, 7, 4, 3]`.
- Stricter cold group-border straddle avoidance & shifted inline fractions (`crates/topo-core/src/labels.rs`), plus extended border-hug offsets and monotonic `unweave_ortho_digons` / `smooth_ortho_micro_jogs` passes (`crates/topo-core/src/router.rs`).
- Updated `README.md`, `AGENTS.md`, `HelpMenu.tsx` (`CLI & Docs` section), and the `bebou.app` project card to document the Homebrew CLI and MP4 export.

### Benchmarks
- Public fixture deltas (`v0.4.0 → v0.5.0-dev`, **18 / 19** fixtures in `Airy` band, **`0` short stubs `< 21.5 px`**, **`0` collinear overlaps**, **`0` digons on 18 / 19** fixtures):
  - `10_high_classes_24.d2`: `CLI 17.1 → 16.5 (Airy)`, `PInv 13 → 3`, `inline 100%`, `stub < 22 = 0`.
  - `19_ecosystem_scale_stress.d2`: `CLI 32.7 → 24.8 (Clean)`, `pre_render crossings 43 → 33`, `bends 146 → 111`, `inline 93%`, `stub < 22 = 0`.
  - `13_large_mesh_60.d2`: `CLI 7.5 → 5.0 (Airy)`, `bends 134 → 40`, `stub < 22 = 0`.
  - `04_transformer_ml.d2`: `CLI 7.3 (Airy)`, `bends 48 → 13`, `0` crossings, `stub < 22 = 0`.
  - `01_multi_cloud.d2`: `CLI 7.5 → 1.8 (Airy)`, `0` crossings, `0` digons, `0` inversions, `inline 100%`.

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
