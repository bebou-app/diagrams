# Diagrams

Live force-directed technical diagram studio at **https://diagrams.bebou.app**.

Write D2 text, drag nodes or cloud groups to reflow in real time at 120 FPS, switch between 90° obstacle-avoiding orthogonal steps and smooth curves, toggle animated traffic pulses or deterministic sketch mode, and export to PNG, vector SVG, or PDF.

## Engine

The layout, routing, and label repulsion engine lives in `engine/` (Rust compiled to WebAssembly):

- **Compound force layout** (`layout.rs`, `quadtree.rs`): Barnes-Hut repulsion, edge-node corridor repulsion, adaptive edge springs, configurable flow gravity, and position-based node and nested-group collision projection.
- **Obstacle-aware edge routing** (`router.rs`): sorted port spreading along node faces, Hanan-grid bend-penalized A\* with parallel bus nudging for 90° Step mode, and multi-obstacle cubic Bézier / smooth spline routing for Curved mode.
- **Force-based label placement** (`labels.rs`): multi-candidate arc-length search plus 2D separation against nodes, group headers, group borders, and other edge labels.

## Development

```bash
npm install
npm run dev
```

Run the full check suite (Rust invariant tests + Vitest + TypeScript + WASM & Next.js static export):

```bash
npm run ci
```
