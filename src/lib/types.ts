export type ThemeId = 'swiss' | 'bento' | 'blueprint' | 'paper' | 'darkops';
export type NodeCardStyle = 0 | 1 | 2; // 0 = Bento, 1 = Stripe, 2 = Icon
export type RoutingMode = 0 | 1; // 0 = 90° Step Orthogonal, 1 = Curved
export type FlowAxis = 0 | 1 | 2; // 0 = None, 1 = LeftToRight, 2 = TopToBottom
export type PresetId = 0 | 1 | 2 | 3; // 0 = Organic, 1 = Zones, 2 = Flow L->R, 3 = Pedagogic T->B
export type DiagramSyntax = 'd2' | 'mermaid';
export type EdgeMarker =
  | 'none'
  | 'arrow'
  | 'hollow-triangle'
  | 'filled-diamond'
  | 'hollow-diamond';

export type Bounds = [number, number, number, number];

export interface NodeMeta {
  id: string;
  label: string;
  icon: string;
  shape: string;
  stereotype?: string;
  fields?: string[];
  methods?: string[];
  cls: string;
  stroke?: string;
}

export interface GroupMeta {
  id: string;
  label: string;
  shape?: string;
  stereotype?: string;
  cls: string;
  stroke?: string;
  dashed: boolean;
  depth: number;
}

export interface EdgeMeta {
  from: number;
  to: number;
  label: string;
  bidirectional: boolean;
  undirected: boolean;
  dashed: boolean;
  startMarker?: EdgeMarker;
  endMarker?: EdgeMarker;
  cls: string;
  stroke?: string;
}

export interface ClassDefMeta {
  name: string;
  label: string;
  stroke: string;
}

export interface GraphMetadata {
  syntax?: DiagramSyntax;
  nodes: NodeMeta[];
  groups: GroupMeta[];
  edges: EdgeMeta[];
  classes?: ClassDefMeta[];
  warnings: string[];
}

export interface ForceParams {
  repulsion: number;
  springLen: number;
  groupCohesion: number;
  zoneGap: number;
  flowAxis: FlowAxis;
  flowBias: number;
  edgeRepulsion: number;
}

export interface ForcePreset {
  id: PresetId;
  name: string;
  desc: string;
  recommendedRouting: RoutingMode;
  params: ForceParams;
}

export interface Camera {
  x: number;
  y: number;
  zoom: number;
}

export interface DiagramTheme {
  id: ThemeId;
  name: string;
  dark: boolean;
  canvasBg: string;
  gridColor: string;
  gridType: 'dots' | 'lines';
  groupFill: string;
  groupFillNested: string;
  groupStroke: string;
  groupDash: number[];
  groupRadius: number;
  groupHeaderBg: string;
  groupTitle: string;
  nodeFill: string;
  nodeStroke: string;
  nodeStrokeWidth: number;
  nodeShadow: string;
  nodeText: string;
  nodeSub: string;
  anchorFill: string;
  anchorStroke: string;
  anchorText: string;
  anchorSub: string;
  edgeColor: string;
  edgeWidth: number;
  labelBg: string;
  labelBorder: string;
  labelText: string;
  okColor: string;
  warnColor: string;
  dangerColor: string;
  netColor: string;
  dataColor: string;
  authColor: string;
  eventColor: string;
  accentColor: string;
  hudBg: string;
  hudBorder: string;
  hudText: string;
}

export interface ThemeSwatch {
  name: string;
  hex: string;
}

export interface ThemeWithSwatches extends DiagramTheme {
  swatches: ThemeSwatch[];
}

export interface ThemesAndPresets {
  themes: ThemeWithSwatches[];
  presets: ForcePreset[];
}

export interface PinnedNodePosition {
  id: string;
  x: number;
  y: number;
}

export interface BebouDiagramConfig {
  theme: ThemeId;
  routing: RoutingMode;
  card: NodeCardStyle;
  sketch: boolean;
  grid: boolean;
  labels: boolean;
  legend: boolean;
  animate: boolean;
  preset: PresetId;
  forces: ForceParams;
  classOverrides: Record<string, string>;
}

export type ClassEntryKind = 'flow' | 'anchor';

export interface ClassPaletteEntry {
  kind: ClassEntryKind;
  cls: string;
  rawName: string;
  label: string;
  color: string;
  defaultColor: string;
  isCustom: boolean;
}

export interface ResolvedClassPalette {
  entries: ClassPaletteEntry[];
  colorByKey: Record<string, string>;
  defaultColorByKey: Record<string, string>;
  labelByKey: Record<string, string>;
}

export type LegendLineKind = 'solid' | 'dashed' | 'bidir';

export interface LegendLineItem {
  kind: LegendLineKind;
  label: string;
}

export interface LegendData {
  lines: LegendLineItem[];
  colors: ClassPaletteEntry[];
  isEmpty: boolean;
}

export interface PaletteAndLegend {
  palette: ResolvedClassPalette;
  legend: LegendData;
}

export interface LoadOptions {
  preservePositions?: boolean;
  settleTicks?: number;
  themeOverride?: ThemeId;
  resetToDefaults?: boolean;
  preset?: PresetId;
  routing?: RoutingMode;
}

export interface LoadResponse {
  metadata: GraphMetadata;
  config: BebouDiagramConfig;
  stalePins: PinnedNodePosition[];
  palette: ResolvedClassPalette;
  legend: LegendData;
  pinnedCount: number;
  pinnedIds: string[];
  bounds: Bounds;
  camera: Camera;
  syntax: DiagramSyntax;
  warnings: string[];
}

export interface RenderOptionsInput {
  themeId?: ThemeId;
  cardStyle?: NodeCardStyle;
  showGrid?: boolean;
  showLabels?: boolean;
  showLegend?: boolean;
  animateEdges?: boolean;
  sketchMode?: boolean;
  classOverrides?: Record<string, string>;
}

export interface ExportPngOptions {
  scale?: number;
  animateEdges?: boolean;
  elapsedSec?: number;
  width?: number;
  height?: number;
  camera?: Camera;
}

export interface PointerMoveResponse {
  cursor: 'pointer' | 'grab' | 'grabbing';
  dirty: boolean;
  hoverNode: number | null;
  hoverGroup: number | null;
  dragging: boolean;
}

export interface PointerUpResponse {
  dirty: boolean;
  pinsChanged: boolean;
  pinnedCount: number;
  pinnedIds: string[];
}

export interface DoubleClickResponse {
  toggled: boolean;
  pinnedCount: number;
  pinnedIds: string[];
}

export interface DiagramsStateSnapshot {
  theme: ThemeId;
  routing: RoutingMode;
  cardStyle: NodeCardStyle;
  sketchMode: boolean;
  showGrid: boolean;
  showEdgeLabels: boolean;
  showLegend: boolean;
  animateEdges: boolean;
  nodeCount: number;
  edgeCount: number;
  groupCount: number;
  pinnedCount: number;
  pinnedIds: string[];
}

export interface DiagramsController {
  ready: true;
  load: (
    source: string,
    opts?: { preservePositions?: boolean; settleTicks?: number }
  ) => Promise<GraphMetadata>;
  setCamera: (cam: Partial<Camera>) => void;
  fitView: (padding?: number) => void;
  getCamera: () => Camera;
  getBounds: () => Bounds | null;
  setElapsed: (sec: number | null) => void;
  renderFrame: (sec?: number) => void;
  exportSVG: () => string;
  exportPNGDataUrl: (opts?: ExportPngOptions) => string;
  getState: () => DiagramsStateSnapshot;
}

declare global {
  interface Window {
    __diagrams?: DiagramsController;
  }
}

export interface DiagramExample {
  id: string;
  label: string;
  desc: string;
  preset: PresetId;
  routing: RoutingMode;
  d2: string;
}
