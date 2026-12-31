# Diagrams

Live force-directed technical diagram studio at **https://diagrams.bebou.app**.

Write D2 or Mermaid text, drag nodes or cloud groups to reflow interactively, switch between obstacle-avoiding orthogonal steps with line-jump arcs and smooth curves, toggle animated traffic pulses or deterministic Sketch mode, and export to PNG, vector SVG, PDF, or 60 fps MP4.

## Install

### Homebrew (macOS / Linux)

```bash
brew tap ppaci/tap && brew install bebou-diagrams
```

Or install in one command:

```bash
brew install ppaci/tap/bebou-diagrams
```

MP4 export pipes raw RGBA frames to `ffmpeg` (optional for SVG/PNG/PDF):

```bash
brew install ffmpeg
```

### Build from source

Requires Rust (2024 edition). Fonts are bundled into the binary:

```bash
cargo build --release --bin bebou-diagrams
```

The binary is written to `target/release/bebou-diagrams`. From this repository you can also run `npm run render -- <args>`.

## CLI

```text
bebou-diagrams [OPTIONS] [INPUT]
```

`INPUT` is a `.d2` or `.mmd` file (optional when `--stages` is provided).

### Input & Output

| Flag | Default | Description |
| --- | --- | --- |
| `--out <PATH>` | — | Output file (`.svg`, `.png`, `.pdf`, or `.mp4`). |
| `--size <WxH>` | `1600x900` | Viewport or video dimensions (min `64x64`). Auto-bounds for PNG and PDF when omitted. |
| `--scale <FACTOR>` | `2.0` PNG / `3.0` PDF / `1.0` MP4 | Resolution scale factor (PDF clamped to `1.0..=4.0`). |
| `--theme <ID>` | `swiss` | Theme fallback when no `@bebou theme` tag is present (`swiss`, `bento`, `blueprint`, `paper`, `darkops`). |

### Layout & Visual Declutter

| Flag | Default | Description |
| --- | --- | --- |
| `--minimal-cards` | `false` | Hide redundant generic card subtitles while keeping titles, custom stereotypes, and UML class members. |
| `--collapse-labels` | `false` | Consolidate repeated identical sibling fan-in edge labels (`>= 3` edges to the same target) into one badge. |
| `--focus <CLASS_OR_GROUP>` | — | Highlight matching class names or group ID/label substrings; dim everything else to `0.15` opacity. |
| `--detail <full\|macro>` | `full` | Diagram detail level (`full` or executive/C4 `macro` summary). |

### Video & Motion (MP4)

| Flag | Default | Description |
| --- | --- | --- |
| `--fps <FPS>` | `60` | Video frame rate for MP4 output (`1..=240`). |
| `--duration <SECONDS>` | `8` | Video duration in seconds for single-diagram MP4 output. |
| `--all-intra` | `false` | Encode all-intra H.264 (`-g 1`) for instant frame-accurate seeking in `bebou-motion` `VideoPlate`. |
| `--encoder <auto\|x264\|videotoolbox>` | `auto` | H.264 encoder for MP4 output (`auto` uses `h264_videotoolbox` on macOS unless `--all-intra` is set, otherwise `libx264`). |
| `--stages <PATH>` | — | Multi-stage progressive reveal timeline JSON file. |

### Inspection & Sharing

| Flag | Default | Description |
| --- | --- | --- |
| `--print-url` | `false` | Print a shareable `https://diagrams.bebou.app/#d2=...` deep link (with optional `?theme=...`). |
| `--metrics-json` | `false` | Print JSON render and layout metrics summary (written to stderr when combined with `--print-url`). |

### Examples

```bash
# Auto-bounds SVG, PNG (2x), and PDF (3x) export
bebou-diagrams architecture.d2 --out architecture.svg
bebou-diagrams architecture.d2 --out architecture.png
bebou-diagrams architecture.d2 --out architecture.pdf --theme darkops

# 60 fps all-intra MP4 and multi-stage progressive reveal
bebou-diagrams architecture.d2 --out architecture.mp4 --size 1600x900 --fps 60 --duration 6 --all-intra
bebou-diagrams --stages reveal.json --out reveal.mp4 --size 1600x900 --fps 60 --all-intra

# High-level macro view with class/group focus highlight
bebou-diagrams architecture.d2 --out focus.png --detail macro --focus core

# Declutter dense graphs with minimal cards and collapsed fan-in labels
bebou-diagrams architecture.d2 --out clean.svg --minimal-cards --collapse-labels

# Emit layout metrics and Cognitive Load Index JSON
bebou-diagrams architecture.d2 --out architecture.png --metrics-json

# Generate a shareable live-studio deep link (no output file required)
bebou-diagrams architecture.d2 --print-url --theme blueprint
```

## Diagram-as-Code Tags

Style, layout, and pinned node positions live directly inside source comments as `# @bebou` (D2) or `%% @bebou` (Mermaid) tags, keeping every file valid plain D2 or Mermaid:

| Tag | Values | Purpose |
| --- | --- | --- |
| `theme` | `swiss`, `bento`, `blueprint`, `paper`, `darkops` | Color and surface theme. |
| `card` | `bento`, `stripe`, `icon` | Node card style (alias: `card-style`). |
| `preset` | `organic`, `clustered`, `flow`, `stack` | Force layout preset (aliases: `zones`, `flow-lr`, `lr`, `pedagogic`, `flow-tb`, `tb`). |
| `flow` | `free`, `lr`, `tb` | Primary reading axis (alias: `flow-axis`). |
| `routing` | `step`, `curved` | Orthogonal 90° obstacle-avoiding steps with line-jump arcs or smooth curves (aliases: `ortho`, `orthogonal`, `curve`). |
| `legend` | `true`, `false` | Show or hide the legend card. |
| `labels` | `true`, `false` | Show or hide edge labels. |
| `grid` | `true`, `false` | Show or hide the background grid. |
| `sketch` | `true`, `false` | Toggle deterministic hand-drawn sketch geometry. |
| `pos` | `<id>: <x>,<y>` | Pin a node at exact canvas coordinates. |

Additional supported tags: `animate` (`true`/`false`), `color <class>: <swatch|hex>`, and force-tuning keys (`repulsion`, `edge-length`, `group-tightness`, `group-gap`, `flow-gravity`, `edge-clearance`).

```d2
# @bebou theme: bento
# @bebou card: icon
# @bebou preset: flow
# @bebou flow: lr
# @bebou routing: step
# @bebou legend: true
# @bebou labels: true
# @bebou grid: true
# @bebou sketch: false
# @bebou pos api: -180,0

api: API Gateway
db: Database
api -> db: SQL
```

## Cognitive Load Index

Single-shot SVG, PNG, and PDF runs with `--metrics-json` include a deterministic `cognitive` report computed directly from routed geometry (no rasterization required):

- **`cliScore`** (`0.0–100.0`, lower is easier to read) — weighted composite across 8 normalized sub-scores (`0.0–1.0`): `crossings` (22), `edgeCrowding` (21), `clearance` (15), `bends` (14), `labels` (14), `ports` (7), `density` (4), and `sprawl` (3).
- **`band`** — readability band derived from `cliScore`:
  - `Airy`: `< 20`
  - `Clean`: `20–35`
  - `Moderate`: `35–55`
  - `Overloaded`: `>= 55`
- **Geometry invariants** — tracks `shortStubCount` (minimum orthogonal port stub clearance `21.5 px`), `collinearOverlaps`, `uTurnCount`, `edgeBoxOcclusions`, `foreignGroupIntrusions`, `portOrderInversions`, `detachedLeaderCount`, and `inlineLabelRate`, enforcing zero-stub and zero-collinear regression gates in CI.

## Architecture

One unified Rust workspace powers both the web studio and the native CLI with zero TypeScript rendering duplication:

- **`crates/topo-core`** — graph IR (`ir.rs`), D2/Mermaid parsers (`d2.rs`, `mermaid.rs`), Barnes-Hut compound force layout (`layout.rs`, `quadtree.rs`), obstacle-aware routing with line-jump arcs (`router.rs`), label repulsion (`labels.rs`), themes (`themes.rs`), OKLab/WCAG dynamic class palettes (`semantics.rs`), icons (`icons.rs`, `official_icons.rs`), deterministic sketch geometry (`sketch.rs`), `@bebou` tag sync (`bebou_tags.rs`), Cognitive Load Index analyzer (`cognitive.rs`), isolated `cosmic-text` + `wuff` font registry (`fonts.rs`), pre-render `Scene` display list (`scene.rs`), SVG/PDF writers (`svg.rs`, `pdf.rs`), and `tiny-skia` + `resvg` rasterizer with static-layer cache (`render.rs`).
- **`crates/topo-cli`** (`bebou-diagrams`) — standalone native binary with bundled fonts and `rayon` parallel frame workers piping raw RGBA straight to `ffmpeg`.
- **`crates/topo-wasm`** (`TopoWasmStudio`) — WebAssembly bindings exposing `DiagramEngine` and an opaque RGBA8 framebuffer to the browser.
- **`src/`** — thin Next.js UI shell using `src/lib/wasmCanvas.ts` to blit the WASM framebuffer via WebGL2 (`texSubImage2D`, automatic Canvas 2D fallback).

## Development

```bash
npm install
npm run dev
```

Run the full check suite (Rust workspace + integration suites + WASM + CLI + Vitest + TypeScript + Next.js static export):

```bash
npm run ci
```

The Rust test suite validates a 19-fixture CI corpus (`crates/topo-core/tests/fixtures/`) across:

- `adversarial_geometry` — targeted geometric edge-case regressions (stacked cards, port alignment, wrapping, clearance).
- `cognitive_load` — Cognitive Load Index baseline and band checks across all 19 fixtures.
- `pre_render_invariants` — `Scene` display-list parity, typography bounds, legend wrapping, and sketch passes.
- `render_verification` — opaque framebuffer alpha, byte-identical determinism, `resvg` SVG parity, PNG/PDF signatures, and settled motion stability.
- `cli_integration` — end-to-end `bebou-diagrams` CLI exports, declutter flags, `--metrics-json`, `--print-url`, `--help`, and `--version`.
