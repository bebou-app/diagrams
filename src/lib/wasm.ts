/**
 * Loads the compiled Rust/WebAssembly engine from `/wasm/topo_engine.js` and exposes
 * TRUE zero-copy `Float32Array` views directly into `wasm.memory.buffer` for 120 FPS rendering.
 */
import type {
  FlowAxis,
  ForceParams,
  FrameGeometry,
  GraphMetadata,
  NodeCardStyle,
  PresetId,
  RoutingMode,
} from './types';

interface RawTopoEngine {
  load_d2(source: string, preserve_positions: boolean): string;
  set_preset(preset_id: number): void;
  apply_layout_config(
    repulsion: number,
    spring_len: number,
    group_cohesion: number,
    zone_gap: number,
    flow_axis: number,
    flow_bias: number,
    edge_repulsion: number,
    routing_mode: number,
    card_style: number
  ): void;
  set_forces(
    repulsion: number,
    spring_len: number,
    group_cohesion: number,
    zone_gap: number,
    flow_axis: number,
    flow_bias: number,
    edge_repulsion: number
  ): void;
  set_routing_mode(mode: number): void;
  set_card_style(style: number): void;
  set_node_sizes(widths: Float32Array, heights: Float32Array): void;
  set_label_sizes(widths: Float32Array, heights: Float32Array): void;
  scramble(seed: number): void;
  reheat(level: number): void;
  begin_drag_node(idx: number): void;
  move_node(idx: number, x: number, y: number): void;
  end_drag_node(idx: number, keep_pinned: boolean): void;
  toggle_pin(idx: number): boolean;
  unpin_all(): void;
  begin_drag_group(gidx: number): void;
  move_group_delta(gidx: number, dx: number, dy: number): void;
  end_drag_group(gidx: number): void;
  tick(steps: number): boolean;
  alpha(): number;
  last_rms(): number;
  node_count(): number;
  group_count(): number;
  edge_count(): number;
  nodes_ptr(): number;
  nodes_len(): number;
  groups_ptr(): number;
  groups_len(): number;
  edges_meta_ptr(): number;
  edges_meta_len(): number;
  edges_points_ptr(): number;
  edges_points_len(): number;
  labels_ptr(): number;
  labels_len(): number;
  bounds_ptr(): number;
  free(): void;
}

interface WasmInitOutput {
  memory: WebAssembly.Memory;
}

interface WasmExports {
  default: (opts?: { module_or_path: string | BufferSource | WebAssembly.Module }) => Promise<WasmInitOutput>;
  initSync: (opts: { module: BufferSource | WebAssembly.Module }) => WasmInitOutput;
  TopoEngine: new () => RawTopoEngine;
}

export interface TopoEngineCreateOptions {
  wasmBaseUrl?: string;
  wasmBytes?: BufferSource;
  wasmModule?: unknown;
}

function isWasmBindingsModule(v: unknown): v is WasmExports {
  return (
    typeof v === 'object' &&
    v !== null &&
    'TopoEngine' in v &&
    typeof (v as WasmExports).TopoEngine === 'function'
  );
}

let loadedMod: Promise<{ mod: WasmExports; memory: WebAssembly.Memory }> | null = null;

async function loadWasmModule(
  opts?: TopoEngineCreateOptions
): Promise<{ mod: WasmExports; memory: WebAssembly.Memory }> {
  const hasCustomOpts = Boolean(opts?.wasmBaseUrl || opts?.wasmBytes || opts?.wasmModule);
  if (!loadedMod || hasCustomOpts) {
    const promise = (async () => {
      const compiledModule =
        typeof WebAssembly !== 'undefined' && opts?.wasmModule instanceof WebAssembly.Module
          ? opts.wasmModule
          : undefined;
      const providedBindings = isWasmBindingsModule(opts?.wasmModule) ? opts.wasmModule : undefined;

      let jsUrl = '';
      let mod: WasmExports;
      if (providedBindings) {
        mod = providedBindings;
      } else {
        if (opts?.wasmBaseUrl) {
          jsUrl = `${opts.wasmBaseUrl.replace(/\/+$/, '')}/topo_engine.js`;
        } else if (typeof window !== 'undefined') {
          jsUrl = `${window.location.origin}/wasm/topo_engine.js`;
        } else {
          const URLCtor = globalThis.URL;
          jsUrl = new URLCtor('../../public/wasm/topo_engine.js', import.meta.url).href;
        }
        mod = (await import(
          /* webpackIgnore: true */ /* turbopackIgnore: true */ jsUrl
        )) as WasmExports;
      }

      let initOut: WasmInitOutput;
      if (compiledModule) {
        initOut = mod.initSync({ module: compiledModule });
      } else if (opts?.wasmBytes) {
        initOut = mod.initSync({ module: opts.wasmBytes });
      } else if (typeof window === 'undefined' && jsUrl.startsWith('file:')) {
        const URLCtor = globalThis.URL;
        const wasmUrl = new URLCtor('topo_engine_bg.wasm', jsUrl);
        const fsSpec = 'node:fs/promises';
        const { readFile } = (await import(
          /* webpackIgnore: true */ /* turbopackIgnore: true */ fsSpec
        )) as { readFile: (p: URL) => Promise<Uint8Array> };
        const bytes = await readFile(wasmUrl);
        initOut = mod.initSync({ module: bytes });
      } else {
        const wasmUrl = opts?.wasmBaseUrl
          ? `${opts.wasmBaseUrl.replace(/\/+$/, '')}/topo_engine_bg.wasm`
          : `${window.location.origin}/wasm/topo_engine_bg.wasm`;
        initOut = await mod.default({ module_or_path: wasmUrl });
      }

      return { mod, memory: initOut.memory };
    })();

    if (!hasCustomOpts) {
      loadedMod = promise;
      promise.catch(() => {
        if (loadedMod === promise) loadedMod = null;
      });
    } else if (!loadedMod) {
      loadedMod = promise;
      promise.catch(() => {
        if (loadedMod === promise) loadedMod = null;
      });
    }
    return promise;
  }
  return loadedMod;
}

export class TopoEngineClient {
  private raw: RawTopoEngine;
  private memory: WebAssembly.Memory;

  private constructor(raw: RawTopoEngine, memory: WebAssembly.Memory) {
    this.raw = raw;
    this.memory = memory;
  }

  static async create(opts?: TopoEngineCreateOptions): Promise<TopoEngineClient> {
    const { mod, memory } = await loadWasmModule(opts);
    return new TopoEngineClient(new mod.TopoEngine(), memory);
  }

  loadD2(source: string, preservePositions = false): GraphMetadata {
    const json = this.raw.load_d2(source, preservePositions);
    return JSON.parse(json) as GraphMetadata;
  }

  setPreset(preset: PresetId): void {
    this.raw.set_preset(preset);
  }

  applyLayoutConfig(p: ForceParams, routing: RoutingMode, cardStyle: NodeCardStyle): void {
    this.raw.apply_layout_config(
      p.repulsion,
      p.springLen,
      p.groupCohesion,
      p.zoneGap,
      p.flowAxis as FlowAxis,
      p.flowBias,
      p.edgeRepulsion,
      routing,
      cardStyle
    );
  }

  setForces(p: ForceParams): void {
    this.raw.set_forces(
      p.repulsion,
      p.springLen,
      p.groupCohesion,
      p.zoneGap,
      p.flowAxis as FlowAxis,
      p.flowBias,
      p.edgeRepulsion
    );
  }

  setRoutingMode(mode: RoutingMode): void {
    this.raw.set_routing_mode(mode);
  }

  setCardStyle(style: NodeCardStyle): void {
    this.raw.set_card_style(style);
  }

  setNodeSizes(widths: Float32Array, heights: Float32Array): void {
    this.raw.set_node_sizes(widths, heights);
  }

  setLabelSizes(widths: Float32Array, heights: Float32Array): void {
    this.raw.set_label_sizes(widths, heights);
  }

  scramble(seed: number): void {
    this.raw.scramble(seed >>> 0);
  }

  reheat(level = 0.7): void {
    this.raw.reheat(level);
  }

  beginDragNode(idx: number): void {
    this.raw.begin_drag_node(idx);
  }

  moveNode(idx: number, x: number, y: number): void {
    this.raw.move_node(idx, x, y);
  }

  endDragNode(idx: number, keepPinned = false): void {
    this.raw.end_drag_node(idx, keepPinned);
  }

  togglePin(idx: number): boolean {
    return this.raw.toggle_pin(idx);
  }

  unpinAll(): void {
    this.raw.unpin_all();
  }

  beginDragGroup(gidx: number): void {
    this.raw.begin_drag_group(gidx);
  }

  moveGroupDelta(gidx: number, dx: number, dy: number): void {
    this.raw.move_group_delta(gidx, dx, dy);
  }

  endDragGroup(gidx: number): void {
    this.raw.end_drag_group(gidx);
  }

  tick(steps: number): boolean {
    return this.raw.tick(steps);
  }

  alpha(): number {
    return this.raw.alpha();
  }

  lastRms(): number {
    return this.raw.last_rms();
  }

  /** Zero-copy typed-array views into WASM linear memory (valid until the next WASM mutation). */
  snapshot(): FrameGeometry {
    const buf = this.memory.buffer;
    return {
      nodes: new Float32Array(buf, this.raw.nodes_ptr(), this.raw.nodes_len()),
      groups: new Float32Array(buf, this.raw.groups_ptr(), this.raw.groups_len()),
      edgesMeta: new Float32Array(buf, this.raw.edges_meta_ptr(), this.raw.edges_meta_len()),
      edgesPoints: new Float32Array(buf, this.raw.edges_points_ptr(), this.raw.edges_points_len()),
      labels: new Float32Array(buf, this.raw.labels_ptr(), this.raw.labels_len()),
    };
  }

  bounds(): [number, number, number, number] {
    const view = new Float32Array(this.memory.buffer, this.raw.bounds_ptr(), 4);
    return [view[0], view[1], view[2], view[3]];
  }

  dispose(): void {
    this.raw.free();
  }
}
