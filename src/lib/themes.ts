import type { ForcePreset, PresetId, ThemeId } from './types';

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

export const THEMES: Record<ThemeId, DiagramTheme> = {
  swiss: {
    id: 'swiss',
    name: 'Swiss Tech',
    dark: false,
    canvasBg: '#FFFFFF',
    gridColor: '#E8E8EE',
    gridType: 'dots',
    groupFill: 'rgba(247, 247, 250, 0.88)',
    groupFillNested: 'rgba(239, 240, 246, 0.72)',
    groupStroke: '#C6C6D0',
    groupDash: [5, 4],
    groupRadius: 12,
    groupHeaderBg: '#FFFFFF',
    groupTitle: '#18181B',
    nodeFill: '#FFFFFF',
    nodeStroke: '#18181B',
    nodeStrokeWidth: 1.3,
    nodeShadow: 'rgba(24, 24, 27, 0.04)',
    nodeText: '#09090B',
    nodeSub: '#71717A',
    anchorFill: '#18181B',
    anchorStroke: '#18181B',
    anchorText: '#FAFAFA',
    anchorSub: '#A1A1AA',
    edgeColor: '#52525B',
    edgeWidth: 1.45,
    labelBg: '#F4F4F6',
    labelBorder: '#D4D4DC',
    labelText: '#18181B',
    okColor: '#15803D',
    warnColor: '#DC2626',
    dangerColor: '#BE123C',
    netColor: '#2563EB',
    dataColor: '#0D9488',
    authColor: '#7C3AED',
    eventColor: '#D97706',
    accentColor: '#2563EB',
    hudBg: 'rgba(255, 255, 255, 0.92)',
    hudBorder: '#D4D4DC',
    hudText: '#3F3F46',
  },
  bento: {
    id: 'bento',
    name: 'Bento Clean',
    dark: false,
    canvasBg: '#F5F5F7',
    gridColor: '#DCDCE2',
    gridType: 'dots',
    groupFill: 'rgba(235, 235, 240, 0.78)',
    groupFillNested: 'rgba(255, 255, 255, 0.65)',
    groupStroke: '#CFCFD8',
    groupDash: [],
    groupRadius: 16,
    groupHeaderBg: 'transparent',
    groupTitle: '#52525B',
    nodeFill: '#FFFFFF',
    nodeStroke: '#E4E4EA',
    nodeStrokeWidth: 1.25,
    nodeShadow: 'rgba(24, 24, 27, 0.09)',
    nodeText: '#1D1D1F',
    nodeSub: '#6E6E73',
    anchorFill: '#1D1D1F',
    anchorStroke: '#1D1D1F',
    anchorText: '#FFFFFF',
    anchorSub: '#A1A1AA',
    edgeColor: '#71717A',
    edgeWidth: 1.5,
    labelBg: '#FFFFFF',
    labelBorder: '#E4E4E7',
    labelText: '#3F3F46',
    okColor: '#15803D',
    warnColor: '#DC2626',
    dangerColor: '#BE123C',
    netColor: '#2563EB',
    dataColor: '#0D9488',
    authColor: '#7C3AED',
    eventColor: '#D97706',
    accentColor: '#2563EB',
    hudBg: 'rgba(255, 255, 255, 0.90)',
    hudBorder: '#E2E2E8',
    hudText: '#52525B',
  },
  blueprint: {
    id: 'blueprint',
    name: 'Blueprint',
    dark: false,
    canvasBg: '#EDF4FC',
    gridColor: '#D6E6F8',
    gridType: 'lines',
    groupFill: 'rgba(219, 234, 254, 0.45)',
    groupFillNested: 'rgba(191, 219, 254, 0.35)',
    groupStroke: '#2563EB',
    groupDash: [6, 3],
    groupRadius: 6,
    groupHeaderBg: '#EDF4FC',
    groupTitle: '#1E3A8A',
    nodeFill: '#FFFFFF',
    nodeStroke: '#1E40AF',
    nodeStrokeWidth: 1.35,
    nodeShadow: 'rgba(30, 64, 175, 0.06)',
    nodeText: '#0F172A',
    nodeSub: '#3B66A8',
    anchorFill: '#1E3A8A',
    anchorStroke: '#1E3A8A',
    anchorText: '#F8FAFC',
    anchorSub: '#93C5FD',
    edgeColor: '#476A99',
    edgeWidth: 1.5,
    labelBg: '#EDF4FC',
    labelBorder: '#93C5FD',
    labelText: '#1E3A8A',
    okColor: '#15803D',
    warnColor: '#DC2626',
    dangerColor: '#B91C1C',
    netColor: '#1D4ED8',
    dataColor: '#0D9488',
    authColor: '#7C3AED',
    eventColor: '#D97706',
    accentColor: '#2563EB',
    hudBg: 'rgba(237, 244, 252, 0.92)',
    hudBorder: '#93C5FD',
    hudText: '#1E3A8A',
  },
  paper: {
    id: 'paper',
    name: 'Paper',
    dark: false,
    canvasBg: '#FAF6EE',
    gridColor: '#E5DEC9',
    gridType: 'dots',
    groupFill: 'rgba(240, 234, 218, 0.55)',
    groupFillNested: 'rgba(255, 253, 248, 0.72)',
    groupStroke: '#C2B8A3',
    groupDash: [],
    groupRadius: 12,
    groupHeaderBg: 'transparent',
    groupTitle: '#57534E',
    nodeFill: '#FFFDF8',
    nodeStroke: '#B8AD98',
    nodeStrokeWidth: 1.25,
    nodeShadow: 'rgba(28, 25, 23, 0.04)',
    nodeText: '#1C1917',
    nodeSub: '#78716C',
    anchorFill: '#292524',
    anchorStroke: '#292524',
    anchorText: '#FAFAF9',
    anchorSub: '#A8A29E',
    edgeColor: '#78716C',
    edgeWidth: 1.4,
    labelBg: '#FFFDF8',
    labelBorder: '#D6CEBC',
    labelText: '#44403C',
    okColor: '#15803D',
    warnColor: '#DC2626',
    dangerColor: '#B91C1C',
    netColor: '#2563EB',
    dataColor: '#0D9488',
    authColor: '#7C3AED',
    eventColor: '#D97706',
    accentColor: '#3B5998',
    hudBg: 'rgba(250, 246, 238, 0.92)',
    hudBorder: '#D6CEBC',
    hudText: '#57534E',
  },
  darkops: {
    id: 'darkops',
    name: 'Dark Ops',
    dark: true,
    canvasBg: '#0E1117',
    gridColor: '#1E2430',
    gridType: 'dots',
    groupFill: 'rgba(24, 29, 40, 0.80)',
    groupFillNested: 'rgba(32, 39, 54, 0.70)',
    groupStroke: '#323C50',
    groupDash: [4, 4],
    groupRadius: 14,
    groupHeaderBg: 'transparent',
    groupTitle: '#94A3B8',
    nodeFill: '#161B26',
    nodeStroke: '#2D374B',
    nodeStrokeWidth: 1.25,
    nodeShadow: 'rgba(0, 0, 0, 0.35)',
    nodeText: '#F1F5F9',
    nodeSub: '#94A3B8',
    anchorFill: '#E2E8F0',
    anchorStroke: '#E2E8F0',
    anchorText: '#0F172A',
    anchorSub: '#475569',
    edgeColor: '#64748B',
    edgeWidth: 1.5,
    labelBg: '#161B26',
    labelBorder: '#2D374B',
    labelText: '#CBD5E1',
    okColor: '#34D399',
    warnColor: '#FB923C',
    dangerColor: '#F87171',
    netColor: '#60A5FA',
    dataColor: '#2DD4BF',
    authColor: '#A78BFA',
    eventColor: '#FBBF24',
    accentColor: '#60A5FA',
    hudBg: 'rgba(22, 27, 38, 0.90)',
    hudBorder: '#2D374B',
    hudText: '#94A3B8',
  },
};

export const THEME_LIST: DiagramTheme[] = [
  THEMES.swiss,
  THEMES.bento,
  THEMES.blueprint,
  THEMES.paper,
  THEMES.darkops,
];

export const FORCE_PRESETS: Record<PresetId, ForcePreset> = {
  0: {
    id: 0,
    name: 'Organic',
    desc: 'Balanced repulsion and springs for free-form meshes and cycles',
    recommendedRouting: 1,
    params: {
      repulsion: 5400,
      springLen: 190,
      groupCohesion: 0.16,
      zoneGap: 48,
      flowAxis: 0,
      flowBias: 0,
      edgeRepulsion: 1.0,
    },
  },
  1: {
    id: 1,
    name: 'Clustered',
    desc: 'Tighter group cohesion with wider gaps between clusters',
    recommendedRouting: 0,
    params: {
      repulsion: 5000,
      springLen: 185,
      groupCohesion: 0.28,
      zoneGap: 64,
      flowAxis: 1,
      flowBias: 0.36,
      edgeRepulsion: 1.0,
    },
  },
  2: {
    id: 2,
    name: 'Flow (L → R)',
    desc: 'Force layout with left-to-right pull from entry points',
    recommendedRouting: 0,
    params: {
      repulsion: 4600,
      springLen: 195,
      groupCohesion: 0.24,
      zoneGap: 60,
      flowAxis: 1,
      flowBias: 0.48,
      edgeRepulsion: 1.0,
    },
  },
  3: {
    id: 3,
    name: 'Stack (T → B)',
    desc: 'Force layout with top-to-bottom pull for layered stages',
    recommendedRouting: 0,
    params: {
      repulsion: 4200,
      springLen: 174,
      groupCohesion: 0.26,
      zoneGap: 66,
      flowAxis: 2,
      flowBias: 0.62,
      edgeRepulsion: 0.9,
    },
  },
};

export const PRESET_LIST: ForcePreset[] = [
  FORCE_PRESETS[0],
  FORCE_PRESETS[1],
  FORCE_PRESETS[2],
  FORCE_PRESETS[3],
];
