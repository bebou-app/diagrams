/**
 * Thin WebAssembly studio client + WebGL2/Canvas2D framebuffer blitter.
 *
 * All parsing, layout, routing, text measurement, theming, icons, sketch geometry,
 * rasterization, and SVG/PNG/PDF exports run inside Rust (`TopoWasmStudio`).
 */
import type {
  Bounds,
  Camera,
  DiagramsStateSnapshot,
  DoubleClickResponse,
  ExportPngOptions,
  FlowAxis,
  ForceParams,
  LoadOptions,
  LoadResponse,
  NodeCardStyle,
  PaletteAndLegend,
  PinnedNodePosition,
  PointerMoveResponse,
  PointerUpResponse,
  PresetId,
  RenderOptionsInput,
  RoutingMode,
  ThemesAndPresets,
} from './types';

export const BUNDLED_FONT_FILES = [
  'Inter-500.woff2',
  'Inter-600.woff2',
  'Inter-700.woff2',
  'JetBrainsMono-Medium.woff2',
  'Virgil.woff2',
] as const;

interface RawTopoWasmStudio {
  register_font_bytes(bytes: Uint8Array): boolean;
  load_source(source: string, opts_json: string): string;
  tick(steps: number): boolean;
  alpha(): number;
  last_rms(): number;
  set_preset(preset_id: number): void;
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
  set_render_options(opts_json: string): void;
  scramble(seed: number): void;
  reheat(level: number): void;
  unpin_all(): void;
  set_viewport(css_w: number, css_h: number, dpr: number): void;
  fit_view(pad_top: number, pad_bottom: number, pad_side: number): void;
  set_camera(x: number, y: number, zoom: number): void;
  get_camera_json(): string;
  get_bounds_json(): string;
  pan_by(dx_css: number, dy_css: number): void;
  zoom_at(sx_css: number, sy_css: number, factor: number): void;
  pointer_down(sx: number, sy: number): boolean;
  pointer_move(sx: number, sy: number): string;
  pointer_up(shift_key: boolean): string;
  double_click(sx: number, sy: number): string;
  render_frame(elapsed_sec: number): boolean;
  framebuffer_ptr(): number;
  framebuffer_len(): number;
  framebuffer_width(): number;
  framebuffer_height(): number;
  export_svg(): string;
  export_png(opts_json: string): Uint8Array;
  export_pdf(scale: number): Uint8Array;
  sync_config_tags(source: string): string;
  sync_pos_tags(source: string): string;
  rebind_stale_pin(source: string, stale_id: string, target_id: string): string;
  remove_stale_pins(source: string, ids_json: string): string;
  strip_pos_tags(source: string): string;
  find_stale_pins_json(source: string): string;
  themes_and_presets_json(): string;
  palette_and_legend_json(): string;
  state_json(): string;
  free(): void;
}

interface WasmInitOutput {
  readonly memory: WebAssembly.Memory;
}

interface WasmModuleExports {
  default: (opts?: {
    module_or_path: string | BufferSource | WebAssembly.Module;
  }) => Promise<WasmInitOutput>;
  initSync: (opts: { module: BufferSource | WebAssembly.Module }) => WasmInitOutput;
  TopoWasmStudio: new () => RawTopoWasmStudio;
}

export interface TopoStudioCreateOptions {
  wasmBaseUrl?: string;
  fontsBaseUrl?: string;
  wasmBytes?: BufferSource;
  fontBytesList?: Uint8Array[];
}

let cachedModulePromise: Promise<WasmModuleExports> | null = null;

async function loadWasmExports(baseUrl: string): Promise<WasmModuleExports> {
  if (!cachedModulePromise) {
    const jsUrl = `${baseUrl.replace(/\/$/, '')}/topo_engine.js`;
    cachedModulePromise = import(/* webpackIgnore: true */ jsUrl) as Promise<WasmModuleExports>;
  }
  return cachedModulePromise;
}

export function encodeBytesToBase64(bytes: Uint8Array): string {
  let binary = '';
  const chunkSize = 0x8000;
  for (let i = 0; i < bytes.length; i += chunkSize) {
    const chunk = bytes.subarray(i, Math.min(i + chunkSize, bytes.length));
    binary += String.fromCharCode(...chunk);
  }
  return btoa(binary);
}

/**
 * Typed client wrapping `TopoWasmStudio` and holding the live `WebAssembly.Memory` handle
 * so the blitter can upload opaque RGBA8 pixels straight from WASM linear memory.
 */
export class TopoStudioClient {
  private disposed = false;

  private constructor(
    private readonly raw: RawTopoWasmStudio,
    public readonly memory: WebAssembly.Memory
  ) {}

  static async create(opts?: TopoStudioCreateOptions): Promise<TopoStudioClient> {
    const wasmBase = (opts?.wasmBaseUrl ?? '/wasm').replace(/\/$/, '');
    const fontsBase = (opts?.fontsBaseUrl ?? '/fonts').replace(/\/$/, '');

    const fontsPromise: Promise<Uint8Array[]> = opts?.fontBytesList
      ? Promise.resolve(opts.fontBytesList)
      : Promise.all(
          BUNDLED_FONT_FILES.map(async (file) => {
            const res = await fetch(`${fontsBase}/${file}`);
            if (!res.ok) {
              throw new Error(`Failed to fetch font ${file}: ${res.status}`);
            }
            return new Uint8Array(await res.arrayBuffer());
          })
        );

    const wasmInitPromise: Promise<{ mod: WasmModuleExports; output: WasmInitOutput }> = (async () => {
      const mod = await loadWasmExports(wasmBase);
      if (opts?.wasmBytes) {
        const output = mod.initSync({ module: opts.wasmBytes });
        return { mod, output };
      }
      const res = await fetch(`${wasmBase}/topo_engine_bg.wasm`);
      if (!res.ok) {
        throw new Error(`Failed to fetch WASM binary: ${res.status}`);
      }
      const wasmBuf = await res.arrayBuffer();
      const output = await mod.default({ module_or_path: wasmBuf });
      return { mod, output };
    })();

    const [{ mod, output }, fontBytesList] = await Promise.all([wasmInitPromise, fontsPromise]);
    const raw = new mod.TopoWasmStudio();

    for (const fontBytes of fontBytesList) {
      raw.register_font_bytes(fontBytes);
    }

    return new TopoStudioClient(raw, output.memory);
  }

  registerFontBytes(bytes: Uint8Array): boolean {
    return this.raw.register_font_bytes(bytes);
  }

  loadSource(source: string, opts?: LoadOptions): LoadResponse {
    const json = this.raw.load_source(source, opts ? JSON.stringify(opts) : '');
    return JSON.parse(json) as LoadResponse;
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

  setPreset(presetId: PresetId): void {
    this.raw.set_preset(presetId);
  }

  setForces(params: ForceParams): void {
    this.raw.set_forces(
      params.repulsion,
      params.springLen,
      params.groupCohesion,
      params.zoneGap,
      params.flowAxis as FlowAxis,
      params.flowBias,
      params.edgeRepulsion
    );
  }

  setRoutingMode(mode: RoutingMode): void {
    this.raw.set_routing_mode(mode);
  }

  setCardStyle(style: NodeCardStyle): void {
    this.raw.set_card_style(style);
  }

  setRenderOptions(opts: RenderOptionsInput): void {
    this.raw.set_render_options(JSON.stringify(opts));
  }

  scramble(seed: number): void {
    this.raw.scramble(seed >>> 0);
  }

  reheat(level: number): void {
    this.raw.reheat(level);
  }

  unpinAll(): void {
    this.raw.unpin_all();
  }

  setViewport(cssW: number, cssH: number, dpr: number): void {
    this.raw.set_viewport(cssW, cssH, dpr);
  }

  fitView(padTop: number, padBottom: number, padSide: number): void {
    this.raw.fit_view(padTop, padBottom, padSide);
  }

  setCamera(x: number, y: number, zoom: number): void {
    this.raw.set_camera(x, y, zoom);
  }

  getCamera(): Camera {
    return JSON.parse(this.raw.get_camera_json()) as Camera;
  }

  getBounds(): Bounds {
    return JSON.parse(this.raw.get_bounds_json()) as Bounds;
  }

  panBy(dxCss: number, dyCss: number): void {
    this.raw.pan_by(dxCss, dyCss);
  }

  zoomAt(sxCss: number, syCss: number, factor: number): void {
    this.raw.zoom_at(sxCss, syCss, factor);
  }

  pointerDown(sx: number, sy: number): boolean {
    return this.raw.pointer_down(sx, sy);
  }

  pointerMove(sx: number, sy: number): PointerMoveResponse {
    return JSON.parse(this.raw.pointer_move(sx, sy)) as PointerMoveResponse;
  }

  pointerUp(shiftKey: boolean): PointerUpResponse {
    return JSON.parse(this.raw.pointer_up(shiftKey)) as PointerUpResponse;
  }

  doubleClick(sx: number, sy: number): DoubleClickResponse {
    return JSON.parse(this.raw.double_click(sx, sy)) as DoubleClickResponse;
  }

  renderFrame(elapsedSec: number): boolean {
    return this.raw.render_frame(elapsedSec);
  }

  framebuffer(): { ptr: number; len: number; width: number; height: number } {
    return {
      ptr: this.raw.framebuffer_ptr(),
      len: this.raw.framebuffer_len(),
      width: this.raw.framebuffer_width(),
      height: this.raw.framebuffer_height(),
    };
  }

  exportSvg(): string {
    return this.raw.export_svg();
  }

  exportPng(opts?: ExportPngOptions): Uint8Array {
    return this.raw.export_png(opts ? JSON.stringify(opts) : '');
  }

  exportPngDataUrl(opts?: ExportPngOptions): string {
    const bytes = this.exportPng(opts);
    return `data:image/png;base64,${encodeBytesToBase64(bytes)}`;
  }

  exportPdf(scale = 3.0): Uint8Array {
    return this.raw.export_pdf(scale);
  }

  syncConfigTags(source: string): string {
    return this.raw.sync_config_tags(source);
  }

  syncPosTags(source: string): string {
    return this.raw.sync_pos_tags(source);
  }

  rebindStalePin(source: string, staleId: string, targetId: string): string {
    return this.raw.rebind_stale_pin(source, staleId, targetId);
  }

  removeStalePins(source: string, ids: string[]): string {
    return this.raw.remove_stale_pins(source, JSON.stringify(ids));
  }

  stripPosTags(source: string): string {
    return this.raw.strip_pos_tags(source);
  }

  findStalePins(source: string): PinnedNodePosition[] {
    return JSON.parse(this.raw.find_stale_pins_json(source)) as PinnedNodePosition[];
  }

  themesAndPresets(): ThemesAndPresets {
    return JSON.parse(this.raw.themes_and_presets_json()) as ThemesAndPresets;
  }

  paletteAndLegend(): PaletteAndLegend {
    return JSON.parse(this.raw.palette_and_legend_json()) as PaletteAndLegend;
  }

  getState(): DiagramsStateSnapshot {
    return JSON.parse(this.raw.state_json()) as DiagramsStateSnapshot;
  }

  dispose(): void {
    if (this.disposed) return;
    this.disposed = true;
    this.raw.free();
  }
}

const VERT_SRC = `#version 300 es
in vec2 a_pos;
out vec2 v_uv;
void main() {
  v_uv = a_pos * 0.5 + 0.5;
  gl_Position = vec4(a_pos, 0.0, 1.0);
}`;

const FRAG_SRC = `#version 300 es
precision mediump float;
in vec2 v_uv;
uniform sampler2D u_tex;
out vec4 outColor;
void main() {
  outColor = texture(u_tex, v_uv);
}`;

function compileShader(gl: WebGL2RenderingContext, type: number, source: string): WebGLShader | null {
  const shader = gl.createShader(type);
  if (!shader) return null;
  gl.shaderSource(shader, source);
  gl.compileShader(shader);
  if (!gl.getShaderParameter(shader, gl.COMPILE_STATUS)) {
    gl.deleteShader(shader);
    return null;
  }
  return shader;
}

/**
 * Uploads an opaque RGBA8 framebuffer directly from WASM linear memory to `<canvas>`.
 * Primary path: WebGL2 fullscreen textured quad (`texSubImage2D`).
 * Automatic fallback: Canvas 2D `putImageData` (when WebGL2 is unavailable).
 */
export class CanvasBlitter {
  private gl: WebGL2RenderingContext | null = null;
  private ctx2d: CanvasRenderingContext2D | null = null;
  private program: WebGLProgram | null = null;
  private vao: WebGLVertexArrayObject | null = null;
  private vbo: WebGLBuffer | null = null;
  private tex: WebGLTexture | null = null;
  private texW = 0;
  private texH = 0;
  private glLost = false;
  private mode: 'webgl2' | '2d' | 'none' = 'none';
  private readonly onContextLostFallback?: () => void;
  private readonly onContextRestored?: () => void;
  private readonly handleLost: (e: Event) => void;
  private readonly handleRestored: () => void;

  constructor(
    private readonly canvas: HTMLCanvasElement,
    callbacks?: { onContextLost?: () => void; onContextRestored?: () => void }
  ) {
    this.onContextLostFallback = callbacks?.onContextLost;
    this.onContextRestored = callbacks?.onContextRestored;

    this.handleLost = (e: Event) => {
      e.preventDefault();
      this.glLost = true;
      this.texW = 0;
      this.texH = 0;
      this.onContextLostFallback?.();
    };
    this.handleRestored = () => {
      this.glLost = false;
      this.initGlResources();
      this.onContextRestored?.();
    };

    const gl = canvas.getContext('webgl2', {
      alpha: false,
      antialias: false,
      depth: false,
      stencil: false,
      preserveDrawingBuffer: true,
    });
    if (gl) {
      this.gl = gl;
      this.mode = 'webgl2';
      canvas.addEventListener('webglcontextlost', this.handleLost);
      canvas.addEventListener('webglcontextrestored', this.handleRestored);
      if (!this.initGlResources()) {
        this.gl = null;
        this.mode = 'none';
      }
    } else {
      const ctx2d = canvas.getContext('2d', { alpha: false });
      if (ctx2d) {
        this.ctx2d = ctx2d;
        this.mode = '2d';
      }
    }
  }

  private initGlResources(): boolean {
    const gl = this.gl;
    if (!gl || gl.isContextLost()) return false;

    const vs = compileShader(gl, gl.VERTEX_SHADER, VERT_SRC);
    const fs = compileShader(gl, gl.FRAGMENT_SHADER, FRAG_SRC);
    if (!vs || !fs) {
      if (vs) gl.deleteShader(vs);
      if (fs) gl.deleteShader(fs);
      return false;
    }

    const program = gl.createProgram();
    if (!program) {
      gl.deleteShader(vs);
      gl.deleteShader(fs);
      return false;
    }
    gl.attachShader(program, vs);
    gl.attachShader(program, fs);
    gl.linkProgram(program);
    gl.deleteShader(vs);
    gl.deleteShader(fs);
    if (!gl.getProgramParameter(program, gl.LINK_STATUS)) {
      gl.deleteProgram(program);
      return false;
    }

    const vao = gl.createVertexArray();
    const vbo = gl.createBuffer();
    const tex = gl.createTexture();
    if (!vao || !vbo || !tex) {
      gl.deleteProgram(program);
      if (vao) gl.deleteVertexArray(vao);
      if (vbo) gl.deleteBuffer(vbo);
      if (tex) gl.deleteTexture(tex);
      return false;
    }

    gl.bindVertexArray(vao);
    gl.bindBuffer(gl.ARRAY_BUFFER, vbo);
    gl.bufferData(
      gl.ARRAY_BUFFER,
      new Float32Array([-1, -1, 1, -1, -1, 1, 1, 1]),
      gl.STATIC_DRAW
    );
    const loc = gl.getAttribLocation(program, 'a_pos');
    gl.enableVertexAttribArray(loc);
    gl.vertexAttribPointer(loc, 2, gl.FLOAT, false, 0, 0);
    gl.bindVertexArray(null);

    gl.bindTexture(gl.TEXTURE_2D, tex);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.NEAREST);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.NEAREST);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
    gl.pixelStorei(gl.UNPACK_ALIGNMENT, 1);
    gl.pixelStorei(gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL, false);
    gl.pixelStorei(gl.UNPACK_FLIP_Y_WEBGL, true);

    gl.useProgram(program);
    gl.uniform1i(gl.getUniformLocation(program, 'u_tex'), 0);

    this.program = program;
    this.vao = vao;
    this.vbo = vbo;
    this.tex = tex;
    this.texW = 0;
    this.texH = 0;
    return true;
  }

  getMode(): 'webgl2' | '2d' | 'none' {
    return this.mode;
  }

  blit(memory: WebAssembly.Memory, ptr: number, len: number, width: number, height: number): boolean {
    if (ptr === 0 || len <= 0 || width <= 0 || height <= 0) return false;
    if (len < width * height * 4) return false;

    if (this.canvas.width !== width || this.canvas.height !== height) {
      this.canvas.width = width;
      this.canvas.height = height;
    }

    if (this.mode === 'webgl2' && this.gl && !this.glLost) {
      const gl = this.gl;
      if (gl.isContextLost() || !this.tex || !this.program || !this.vao) return false;
      // Construct a fresh view each frame so WASM memory growth never leaves a detached buffer.
      const pixels = new Uint8Array(memory.buffer, ptr, width * height * 4);
      gl.viewport(0, 0, width, height);
      gl.activeTexture(gl.TEXTURE0);
      gl.bindTexture(gl.TEXTURE_2D, this.tex);
      gl.pixelStorei(gl.UNPACK_ALIGNMENT, 1);
      gl.pixelStorei(gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL, false);
      gl.pixelStorei(gl.UNPACK_FLIP_Y_WEBGL, true);
      if (this.texW !== width || this.texH !== height) {
        gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, width, height, 0, gl.RGBA, gl.UNSIGNED_BYTE, pixels);
        this.texW = width;
        this.texH = height;
      } else {
        gl.texSubImage2D(gl.TEXTURE_2D, 0, 0, 0, width, height, gl.RGBA, gl.UNSIGNED_BYTE, pixels);
      }
      gl.useProgram(this.program);
      gl.bindVertexArray(this.vao);
      gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
      return true;
    }

    if (this.mode === '2d' && this.ctx2d) {
      // Slice copies out of WASM memory so ImageData never fails on resizable/shared buffers.
      const copy = new Uint8ClampedArray(memory.buffer, ptr, width * height * 4).slice();
      this.ctx2d.putImageData(new ImageData(copy, width, height), 0, 0);
      return true;
    }

    return false;
  }

  dispose(): void {
    this.canvas.removeEventListener('webglcontextlost', this.handleLost);
    this.canvas.removeEventListener('webglcontextrestored', this.handleRestored);
    const gl = this.gl;
    if (gl && !gl.isContextLost()) {
      if (this.tex) gl.deleteTexture(this.tex);
      if (this.vbo) gl.deleteBuffer(this.vbo);
      if (this.vao) gl.deleteVertexArray(this.vao);
      if (this.program) gl.deleteProgram(this.program);
    }
    this.tex = null;
    this.vbo = null;
    this.vao = null;
    this.program = null;
    this.gl = null;
    this.ctx2d = null;
    this.mode = 'none';
  }
}
