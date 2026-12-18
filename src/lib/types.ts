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
  params: ForceParams;
  recommendedRouting: RoutingMode;
}

export interface FrameGeometry {
  nodes: Float32Array;       // [x, y, w, h, pinned] * N
  groups: Float32Array;      // [min_x, min_y, max_x, max_y, depth] * G
  edgesMeta: Float32Array;   // [kind(0=ortho,1=cubic), pt_offset, pt_count, start_angle, end_angle, total_len] * E
  edgesPoints: Float32Array; // [x, y, ...]
  labels: Float32Array;      // [edge_idx, x, y, w, h, anchor_x, anchor_y] * L
}

export interface Camera {
  x: number;
  y: number;
  zoom: number;
}

export interface RenderOptions {
  themeId: ThemeId;
  cardStyle: NodeCardStyle;
  showGrid: boolean;
  showLabels: boolean;
  showLegend: boolean;
  animateEdges: boolean;
  sketchMode: boolean;
  hoverNode: number;
  hoverGroup: number;
  elapsedSec: number;
  classOverrides?: Record<string, string>;
  classColors?: Record<string, string>;
  onAssetLoad?: () => void;
}

export interface DiagramExample {
  id: string;
  label: string;
  desc: string;
  preset: PresetId;
  routing: RoutingMode;
  d2: string;
}
