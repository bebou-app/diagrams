'use client';

import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import HelpMenu from '@/components/HelpMenu';
import StalePinBanner from '@/components/StalePinBanner';
import { EXAMPLES } from '@/lib/examples';
import { matchGlobalShortcut } from '@/lib/shortcuts';
import { parseDiagramUrlParams } from '@/lib/urlParams';
import type {
  Camera,
  DiagramTheme,
  ExportPngOptions,
  FlowAxis,
  ForceParams,
  ForcePreset,
  GraphMetadata,
  LegendData,
  LoadOptions,
  NodeCardStyle,
  PinnedNodePosition,
  PresetId,
  ResolvedClassPalette,
  RoutingMode,
  ThemeId,
  ThemeWithSwatches,
} from '@/lib/types';
import { CanvasBlitter, TopoStudioClient } from '@/lib/wasmCanvas';

const FIXED_DT = 1 / 120;
const LEGEND_INLINE_LIMIT = 8;
const SKETCH_FONT_FAMILY =
  '"Virgil", "Chalkboard SE", "Noteworthy", "Bradley Hand", cursive, system-ui';

const EMPTY_META: GraphMetadata = { nodes: [], groups: [], edges: [], warnings: [] };
const EMPTY_PALETTE: ResolvedClassPalette = {
  entries: [],
  colorByKey: {},
  defaultColorByKey: {},
  labelByKey: {},
};
const EMPTY_LEGEND: LegendData = { lines: [], colors: [], isEmpty: true };
const DEFAULT_FORCES: ForceParams = {
  repulsion: 5400,
  springLen: 190,
  groupCohesion: 0.16,
  zoneGap: 48,
  flowAxis: 0,
  flowBias: 0,
  edgeRepulsion: 1,
};

// Minimal neutral placeholder used only during the initial async WASM load frame.
const FALLBACK_THEME: DiagramTheme = {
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
};

function swatchCheckColor(hex: string): string {
  const clean = hex.replace('#', '');
  if (clean.length !== 6) return '#FFFFFF';
  const r = Number.parseInt(clean.slice(0, 2), 16) / 255;
  const g = Number.parseInt(clean.slice(2, 4), 16) / 255;
  const b = Number.parseInt(clean.slice(4, 6), 16) / 255;
  const lum = 0.2126 * r + 0.7152 * g + 0.0722 * b;
  return lum > 0.52 ? '#18181B' : '#FFFFFF';
}

function downloadBlob(blob: Blob, filename: string): void {
  const url = URL.createObjectURL(blob);
  const a = document.createElement('a');
  a.href = url;
  a.download = filename;
  document.body.appendChild(a);
  a.click();
  a.remove();
  window.setTimeout(() => URL.revokeObjectURL(url), 1000);
}

export default function TopoApp() {
  const [exampleId, setExampleId] = useState<string>(EXAMPLES[0].id);
  const [d2Text, setD2Text] = useState<string>(EXAMPLES[0].d2);
  const [themes, setThemes] = useState<ThemeWithSwatches[]>([]);
  const [presets, setPresets] = useState<ForcePreset[]>([]);
  const [themeId, setThemeId] = useState<ThemeId>('swiss');
  const [cardStyle, setCardStyle] = useState<NodeCardStyle>(0);
  const [routingMode, setRoutingMode] = useState<RoutingMode>(EXAMPLES[0].routing);
  const [presetId, setPresetId] = useState<PresetId>(EXAMPLES[0].preset);
  const [forces, setForces] = useState<ForceParams>(DEFAULT_FORCES);
  const [showGrid, setShowGrid] = useState(true);
  const [showLabels, setShowLabels] = useState(true);
  const [showLegend, setShowLegend] = useState(true);
  const [legendCollapsed, setLegendCollapsed] = useState(false);
  const [legendShowAll, setLegendShowAll] = useState(false);
  const [classOverrides, setClassOverrides] = useState<Record<string, string>>({});
  const [palette, setPalette] = useState<ResolvedClassPalette>(EMPTY_PALETTE);
  const [legendData, setLegendData] = useState<LegendData>(EMPTY_LEGEND);
  const [stalePins, setStalePins] = useState<PinnedNodePosition[]>([]);
  const [openPicker, setOpenPicker] = useState<{ cls: string; top: number; left: number } | null>(null);
  const [helpOpen, setHelpOpen] = useState(false);
  const [animateEdges, setAnimateEdges] = useState(true);
  const [sketchMode, setSketchMode] = useState(false);
  const [codeOpen, setCodeOpen] = useState(true);
  const [panelOpen, setPanelOpen] = useState(true);
  const [embedMode, setEmbedMode] = useState(false);
  const [metaState, setMetaState] = useState<GraphMetadata>(EMPTY_META);
  const [status, setStatus] = useState<string>('Loading…');
  const [warnings, setWarnings] = useState<string[]>([]);
  const [hudText, setHudText] = useState('0 nodes · 0 edges');
  const [zoomPct, setZoomPct] = useState(100);
  const [pinnedCount, setPinnedCount] = useState(0);
  const [pinnedIds, setPinnedIds] = useState<ReadonlySet<string>>(() => new Set());

  const d2TextRef = useRef<string>(d2Text);
  d2TextRef.current = d2Text;
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const stageRef = useRef<HTMLDivElement | null>(null);
  const legendRef = useRef<HTMLElement | null>(null);
  const pickerRef = useRef<HTMLDivElement | null>(null);
  const studioRef = useRef<TopoStudioClient | null>(null);
  const blitterRef = useRef<CanvasBlitter | null>(null);
  const metaRef = useRef<GraphMetadata>(EMPTY_META);
  const sizeRef = useRef<{ w: number; h: number; dpr: number }>({ w: 800, h: 560, dpr: 1 });
  const panStartRef = useRef<{ x: number; y: number } | null>(null);
  const userCameraMovedRef = useRef<boolean>(false);
  const autoFitFramesRef = useRef<number>(0);
  const dirtyRenderRef = useRef<boolean>(true);
  const embedModeRef = useRef<boolean>(false);
  const urlThemeRef = useRef<ThemeId | null>(null);
  const fixedElapsedRef = useRef<number | null>(null);
  const elapsedSecRef = useRef<number>(0);
  const animateEdgesRef = useRef<boolean>(animateEdges);
  animateEdgesRef.current = animateEdges;
  const showLegendRef = useRef<boolean>(showLegend);
  showLegendRef.current = showLegend;
  const legendCollapsedRef = useRef<boolean>(legendCollapsed);
  legendCollapsedRef.current = legendCollapsed;
  const sketchModeRef = useRef<boolean>(sketchMode);
  sketchModeRef.current = sketchMode;
  const editTimerRef = useRef<number | null>(null);
  const pendingEditRef = useRef<string | null>(null);

  const activeThemeEntry = useMemo(
    () => themes.find((t) => t.id === themeId) ?? themes[0] ?? null,
    [themes, themeId]
  );
  const activeTheme: DiagramTheme = activeThemeEntry ?? FALLBACK_THEME;
  const themeSwatches = activeThemeEntry?.swatches ?? [];

  const markDirty = useCallback(() => {
    dirtyRenderRef.current = true;
  }, []);

  // Collapse side drawers automatically on narrow viewports and honor reduced-motion preference
  useEffect(() => {
    if (typeof window === 'undefined') return;
    const mq = window.matchMedia('(max-width: 900px)');
    const mqPhone = window.matchMedia('(max-width: 640px)');
    const syncNarrow = (narrow: boolean) => {
      if (narrow) {
        setPanelOpen(false);
        setCodeOpen(false);
      }
    };
    const syncPhone = (phone: boolean) => {
      if (!embedModeRef.current) {
        setLegendCollapsed(phone);
      }
    };
    syncNarrow(mq.matches);
    syncPhone(mqPhone.matches);
    const onChange = (e: MediaQueryListEvent) => syncNarrow(e.matches);
    const onPhoneChange = (e: MediaQueryListEvent) => syncPhone(e.matches);
    mq.addEventListener('change', onChange);
    mqPhone.addEventListener('change', onPhoneChange);
    if (window.matchMedia('(prefers-reduced-motion: reduce)').matches) {
      setAnimateEdges(false);
      animateEdgesRef.current = false;
    }
    return () => {
      mq.removeEventListener('change', onChange);
      mqPhone.removeEventListener('change', onPhoneChange);
    };
  }, []);

  const renderFrameNow = useCallback((sec?: number) => {
    const studio = studioRef.current;
    const blitter = blitterRef.current;
    if (!studio || !blitter) return;
    const t = sec !== undefined ? sec : (fixedElapsedRef.current ?? elapsedSecRef.current);
    studio.renderFrame(t);
    const fb = studio.framebuffer();
    blitter.blit(studio.memory, fb.ptr, fb.len, fb.width, fb.height);
    dirtyRenderRef.current = false;
  }, []);

  const getFitPads = useCallback(
    (padding?: number): [number, number, number] => {
      const { h } = sizeRef.current;
      const legendExpanded = !legendCollapsedRef.current;
      const showLeg = showLegendRef.current;
      const measuredLegendH =
        showLeg && legendExpanded && legendRef.current
          ? legendRef.current.offsetHeight + 18
          : showLeg && legendExpanded
            ? 74
            : 28;
      const padTop =
        padding !== undefined
          ? showLeg && legendExpanded
            ? Math.max(padding, Math.min(measuredLegendH, h * 0.34))
            : padding
          : Math.max(28, Math.min(measuredLegendH, h * 0.34));
      const padBottom = padding !== undefined ? padding : embedModeRef.current ? 28 : 56;
      const padSide = padding !== undefined ? padding : 36;
      return [padTop, padBottom, padSide];
    },
    []
  );

  const fitView = useCallback(
    (padding?: number) => {
      const studio = studioRef.current;
      if (!studio) return;
      const [padTop, padBottom, padSide] = getFitPads(padding);
      studio.fitView(padTop, padBottom, padSide);
      const cam = studio.getCamera();
      userCameraMovedRef.current = false;
      dirtyRenderRef.current = true;
      setZoomPct(Math.round(cam.zoom * 100));
    },
    [getFitPads]
  );

  const syncPaletteAndLegendFromWasm = useCallback((studio: TopoStudioClient) => {
    const res = studio.paletteAndLegend();
    setPalette(res.palette);
    setLegendData(res.legend);
  }, []);

  const syncConfigTagsFromWasm = useCallback((studio: TopoStudioClient) => {
    const prev = d2TextRef.current;
    const next = studio.syncConfigTags(prev);
    if (next !== prev) {
      d2TextRef.current = next;
      setD2Text(next);
    }
  }, []);

  const syncPosTagsFromWasm = useCallback((studio: TopoStudioClient) => {
    const prev = d2TextRef.current;
    const next = studio.syncPosTags(prev);
    if (next !== prev) {
      d2TextRef.current = next;
      setD2Text(next);
      setStalePins(studio.findStalePins(next));
    }
  }, []);

  const loadSource = useCallback(
    (source: string, opts?: LoadOptions): GraphMetadata | null => {
      const studio = studioRef.current;
      if (!studio) return null;
      const resp = studio.loadSource(source, {
        ...opts,
        themeOverride:
          opts?.themeOverride ?? (!opts?.preservePositions ? urlThemeRef.current ?? undefined : undefined),
      });
      metaRef.current = resp.metadata;
      setMetaState(resp.metadata);
      setPalette(resp.palette);
      setLegendData(resp.legend);
      setStalePins(resp.stalePins);
      setPinnedCount(resp.pinnedCount);
      setPinnedIds(new Set(resp.pinnedIds));
      setWarnings(resp.warnings);
      setStatus(
        resp.warnings.length
          ? `${resp.warnings.length} warning${resp.warnings.length > 1 ? 's' : ''}`
          : ''
      );
      setHudText(
        `${resp.metadata.nodes.length} nodes · ${resp.metadata.groups.length} groups · ${resp.metadata.edges.length} edges`
      );

      setThemeId(resp.config.theme);
      setRoutingMode(resp.config.routing);
      setCardStyle(resp.config.card);
      setSketchMode(resp.config.sketch);
      setShowGrid(resp.config.grid);
      setShowLabels(resp.config.labels);
      setShowLegend(resp.config.legend);
      setAnimateEdges(resp.config.animate);
      setPresetId(resp.config.preset);
      setForces({ ...resp.config.forces });
      setClassOverrides({ ...resp.config.classOverrides });

      showLegendRef.current = resp.config.legend;
      animateEdgesRef.current = resp.config.animate;
      sketchModeRef.current = resp.config.sketch;

      dirtyRenderRef.current = true;
      if (!opts?.preservePositions) {
        userCameraMovedRef.current = false;
        fitView();
      }
      return resp.metadata;
    },
    [fitView]
  );

  // Initialize WASM studio, font loading, WebGL2/Canvas2D blitter, URL deep-linking, & window.__diagrams
  useEffect(() => {
    let cancelled = false;
    let rafId = 0;

    const urlParams = parseDiagramUrlParams(window.location.search, window.location.hash);
    if (urlParams.embed) {
      embedModeRef.current = true;
      setEmbedMode(true);
      setCodeOpen(false);
      setPanelOpen(false);
      setLegendCollapsed(false);
    }
    if (urlParams.theme) {
      urlThemeRef.current = urlParams.theme;
    }

    const canvas = canvasRef.current;
    if (canvas) {
      blitterRef.current = new CanvasBlitter(canvas, {
        onContextLost: () => {
          dirtyRenderRef.current = true;
        },
        onContextRestored: () => {
          renderFrameNow();
        },
      });
    }

    const resize = () => {
      const stage = stageRef.current;
      if (!stage) return;
      const rect = stage.getBoundingClientRect();
      const dpr = Math.min(window.devicePixelRatio || 1, 2);
      const w = Math.max(embedModeRef.current ? 100 : 260, rect.width);
      const h = Math.max(embedModeRef.current ? 100 : 300, rect.height);
      const prev = sizeRef.current;
      const sizeChanged =
        Math.abs(prev.w - w) > 0.5 ||
        Math.abs(prev.h - h) > 0.5 ||
        Math.abs(prev.dpr - dpr) > 0.01;
      sizeRef.current = { w, h, dpr };
      const studio = studioRef.current;
      if (studio) {
        studio.setViewport(w, h, dpr);
        if (sizeChanged && !userCameraMovedRef.current) {
          fitView();
        }
      }
      dirtyRenderRef.current = true;
    };

    resize();
    const ro = new ResizeObserver(resize);
    if (stageRef.current) ro.observe(stageRef.current);

    TopoStudioClient.create()
      .then((studio) => {
        if (cancelled) {
          studio.dispose();
          return;
        }
        studioRef.current = studio;

        const catalog = studio.themesAndPresets();
        setThemes(catalog.themes);
        setPresets(catalog.presets);

        studio.setViewport(sizeRef.current.w, sizeRef.current.h, sizeRef.current.dpr);

        if (window.matchMedia('(prefers-reduced-motion: reduce)').matches) {
          studio.setRenderOptions({ animateEdges: false });
        }

        if (urlParams.source !== null) {
          const matched = EXAMPLES.find((e) => e.d2 === urlParams.source);
          setExampleId(matched ? matched.id : '');
          d2TextRef.current = urlParams.source;
          setD2Text(urlParams.source);
          loadSource(urlParams.source, {
            preservePositions: false,
            themeOverride: urlParams.theme ?? undefined,
          });
        } else {
          const initial = EXAMPLES[0];
          loadSource(initial.d2, {
            preservePositions: false,
            preset: initial.preset,
            routing: initial.routing,
            themeOverride: urlParams.theme ?? undefined,
          });
        }

        if (window.matchMedia('(prefers-reduced-motion: reduce)').matches) {
          setAnimateEdges(false);
          animateEdgesRef.current = false;
        }

        resize();
        fitView();
        renderFrameNow(0);

        window.__diagrams = {
          ready: true,
          load: async (source: string, opts?: { preservePositions?: boolean; settleTicks?: number }) => {
            if (editTimerRef.current) {
              window.clearTimeout(editTimerRef.current);
              editTimerRef.current = null;
            }
            pendingEditRef.current = null;
            const matched = EXAMPLES.find((e) => e.d2 === source);
            setExampleId(matched ? matched.id : '');
            d2TextRef.current = source;
            setD2Text(source);
            const meta = loadSource(source, {
              preservePositions: Boolean(opts?.preservePositions),
              settleTicks: opts?.settleTicks ?? 240,
              themeOverride: urlThemeRef.current ?? undefined,
              resetToDefaults: !opts?.preservePositions,
            });
            resize();
            fitView();
            renderFrameNow();
            return meta ?? metaRef.current;
          },
          setCamera: (cam: Partial<Camera>) => {
            const st = studioRef.current;
            if (!st) return;
            const cur = st.getCamera();
            const next = {
              x: cam.x ?? cur.x,
              y: cam.y ?? cur.y,
              zoom: cam.zoom ?? cur.zoom,
            };
            st.setCamera(next.x, next.y, next.zoom);
            userCameraMovedRef.current = true;
            autoFitFramesRef.current = 0;
            setZoomPct(Math.round(st.getCamera().zoom * 100));
            renderFrameNow();
          },
          fitView: (padding?: number) => {
            fitView(padding);
            renderFrameNow();
          },
          getCamera: () => {
            const st = studioRef.current;
            return st ? st.getCamera() : { x: 0, y: 0, zoom: 1 };
          },
          getBounds: () => {
            const st = studioRef.current;
            return st ? st.getBounds() : null;
          },
          setElapsed: (sec: number | null) => {
            if (typeof sec === 'number' && Number.isFinite(sec)) {
              fixedElapsedRef.current = sec;
              renderFrameNow(sec);
            } else {
              fixedElapsedRef.current = null;
              dirtyRenderRef.current = true;
            }
          },
          renderFrame: (sec?: number) => {
            renderFrameNow(sec);
          },
          exportSVG: () => {
            const st = studioRef.current;
            return st ? st.exportSvg() : '';
          },
          exportPNGDataUrl: (opts?: ExportPngOptions) => {
            const st = studioRef.current;
            return st ? st.exportPngDataUrl(opts) : '';
          },
          getState: () => {
            const st = studioRef.current;
            return st
              ? st.getState()
              : {
                  theme: 'swiss',
                  routing: 0,
                  cardStyle: 0,
                  sketchMode: false,
                  showGrid: true,
                  showEdgeLabels: true,
                  showLegend: true,
                  animateEdges: true,
                  nodeCount: 0,
                  edgeCount: 0,
                  groupCount: 0,
                  pinnedCount: 0,
                  pinnedIds: [],
                };
          },
        };

        let lastTs = 0;
        let acc = 0;

        const loop = (ts: number) => {
          if (cancelled) return;
          if (!lastTs) lastTs = ts;
          const dt = Math.min(0.05, (ts - lastTs) / 1000);
          lastTs = ts;
          acc += dt;
          if (fixedElapsedRef.current === null) {
            elapsedSecRef.current += dt;
          }

          let steps = 0;
          while (acc >= FIXED_DT && steps < 10) {
            acc -= FIXED_DT;
            steps++;
          }

          const changed = steps > 0 ? studio.tick(steps) : false;
          if (changed && !userCameraMovedRef.current && autoFitFramesRef.current > 0) {
            autoFitFramesRef.current -= 1;
            fitView();
          }

          const isFrozen = fixedElapsedRef.current !== null;
          if (changed || (!isFrozen && animateEdgesRef.current) || dirtyRenderRef.current) {
            renderFrameNow(isFrozen ? fixedElapsedRef.current! : elapsedSecRef.current);
          }

          rafId = requestAnimationFrame(loop);
        };
        rafId = requestAnimationFrame(loop);
      })
      .catch(() => {
        if (!cancelled) setStatus('Failed to load');
      });

    return () => {
      cancelled = true;
      cancelAnimationFrame(rafId);
      delete window.__diagrams;
      if (editTimerRef.current) {
        window.clearTimeout(editTimerRef.current);
        editTimerRef.current = null;
      }
      pendingEditRef.current = null;
      ro.disconnect();
      blitterRef.current?.dispose();
      blitterRef.current = null;
      studioRef.current?.dispose();
      studioRef.current = null;
    };
  }, [fitView, loadSource, renderFrameNow]);

  // Debounced live parsing when editing source text
  const flushPendingEdit = useCallback(() => {
    if (editTimerRef.current) {
      window.clearTimeout(editTimerRef.current);
      editTimerRef.current = null;
    }
    const pending = pendingEditRef.current;
    if (pending !== null) {
      pendingEditRef.current = null;
      loadSource(pending, { preservePositions: true });
    }
  }, [loadSource]);

  const handleD2Change = (next: string) => {
    d2TextRef.current = next;
    setD2Text(next);
    const matched = EXAMPLES.find((e) => e.d2 === next);
    setExampleId(matched ? matched.id : '');
    pendingEditRef.current = next;
    if (editTimerRef.current) window.clearTimeout(editTimerRef.current);
    editTimerRef.current = window.setTimeout(() => {
      editTimerRef.current = null;
      const src = pendingEditRef.current;
      pendingEditRef.current = null;
      if (src !== null) loadSource(src, { preservePositions: true });
    }, 180);
  };

  // Studio actions
  const selectExample = (id: string) => {
    const ex = EXAMPLES.find((e) => e.id === id);
    if (!ex) return;
    if (editTimerRef.current) {
      window.clearTimeout(editTimerRef.current);
      editTimerRef.current = null;
    }
    pendingEditRef.current = null;
    setOpenPicker(null);
    setExampleId(id);
    d2TextRef.current = ex.d2;
    setD2Text(ex.d2);
    setLegendShowAll(false);
    if (studioRef.current) {
      loadSource(ex.d2, {
        preservePositions: false,
        preset: ex.preset,
        routing: ex.routing,
      });
    }
  };

  const applyRenderOption = <K extends keyof Parameters<TopoStudioClient['setRenderOptions']>[0]>(
    key: K,
    value: NonNullable<Parameters<TopoStudioClient['setRenderOptions']>[0][K]>
  ) => {
    flushPendingEdit();
    const studio = studioRef.current;
    if (!studio) return;
    studio.setRenderOptions({ [key]: value });
    syncConfigTagsFromWasm(studio);
    if (key === 'themeId' || key === 'classOverrides') {
      syncPaletteAndLegendFromWasm(studio);
    }
    markDirty();
  };

  const changeTheme = (id: ThemeId) => {
    urlThemeRef.current = null;
    setThemeId(id);
    applyRenderOption('themeId', id);
  };

  const changeSketchMode = (next: boolean) => {
    setSketchMode(next);
    sketchModeRef.current = next;
    applyRenderOption('sketchMode', next);
  };

  const changeShowGrid = (next: boolean) => {
    setShowGrid(next);
    applyRenderOption('showGrid', next);
  };

  const changeShowLabels = (next: boolean) => {
    setShowLabels(next);
    applyRenderOption('showLabels', next);
  };

  const changeShowLegend = (next: boolean) => {
    setShowLegend(next);
    showLegendRef.current = next;
    applyRenderOption('showLegend', next);
  };

  const changeAnimateEdges = (next: boolean) => {
    setAnimateEdges(next);
    animateEdgesRef.current = next;
    applyRenderOption('animateEdges', next);
  };

  const setClassColor = (clsKey: string, color: string) => {
    const nextOverrides = { ...classOverrides, [clsKey]: color };
    setClassOverrides(nextOverrides);
    applyRenderOption('classOverrides', nextOverrides);
  };

  const resetClassColor = (clsKey: string) => {
    if (!(clsKey in classOverrides)) return;
    const nextOverrides = { ...classOverrides };
    delete nextOverrides[clsKey];
    setClassOverrides(nextOverrides);
    applyRenderOption('classOverrides', nextOverrides);
  };

  const resetAllClassColors = () => {
    setClassOverrides({});
    applyRenderOption('classOverrides', {});
  };

  const toggleSwatchPicker = (clsKey: string, anchorEl: HTMLElement) => {
    setHelpOpen(false);
    setOpenPicker((prev) => {
      if (prev?.cls === clsKey) return null;
      const rect = anchorEl.getBoundingClientRect();
      const popW = 196;
      const popH = 148;
      const vw = window.innerWidth;
      const vh = window.innerHeight;
      let left = rect.left;
      if (left + popW > vw - 10) left = Math.max(10, vw - popW - 10);
      let top = rect.bottom + 6;
      if (top + popH > vh - 10) top = Math.max(10, rect.top - popH - 6);
      return { cls: clsKey, top, left };
    });
  };

  useEffect(() => {
    if (!openPicker) return;
    const onPointerDownDoc = (e: PointerEvent) => {
      const target = e.target as HTMLElement | null;
      if (pickerRef.current?.contains(target)) return;
      if (target?.closest('[data-swatch-trigger="true"]')) return;
      setOpenPicker(null);
    };
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') setOpenPicker(null);
    };
    const onResize = () => setOpenPicker(null);
    window.addEventListener('pointerdown', onPointerDownDoc);
    window.addEventListener('keydown', onKeyDown);
    window.addEventListener('resize', onResize);
    return () => {
      window.removeEventListener('pointerdown', onPointerDownDoc);
      window.removeEventListener('keydown', onKeyDown);
      window.removeEventListener('resize', onResize);
    };
  }, [openPicker]);

  const selectPreset = (id: PresetId) => {
    flushPendingEdit();
    const pr = presets.find((p) => p.id === id);
    if (pr) {
      setPresetId(id);
      setForces({ ...pr.params });
    }
    const studio = studioRef.current;
    if (!studio) return;
    studio.setPreset(id);
    syncConfigTagsFromWasm(studio);
    const st = studio.getState();
    setPinnedCount(st.pinnedCount);
    setPinnedIds(new Set(st.pinnedIds));
    userCameraMovedRef.current = false;
    autoFitFramesRef.current = 0;
    fitView();
  };

  const updateForce = <K extends keyof ForceParams>(key: K, value: ForceParams[K]) => {
    flushPendingEdit();
    const next: ForceParams = { ...forces, [key]: value };
    if (key === 'flowBias' && (value as number) > 0 && next.flowAxis === 0) {
      next.flowAxis = 1;
    }
    if (key === 'flowAxis' && (value as number) !== 0 && next.flowBias < 0.08) {
      next.flowBias = 0.36;
    }
    setForces(next);
    const studio = studioRef.current;
    if (studio) {
      studio.setForces(next);
      syncConfigTagsFromWasm(studio);
      if (key === 'flowAxis') {
        userCameraMovedRef.current = false;
        autoFitFramesRef.current = 0;
        fitView();
      }
    }
    markDirty();
  };

  const changeRouting = (mode: RoutingMode) => {
    flushPendingEdit();
    setRoutingMode(mode);
    const studio = studioRef.current;
    if (!studio) return;
    studio.setRoutingMode(mode);
    syncConfigTagsFromWasm(studio);
    markDirty();
  };

  const changeCardStyle = (style: NodeCardStyle) => {
    flushPendingEdit();
    setCardStyle(style);
    const studio = studioRef.current;
    if (!studio) return;
    studio.setCardStyle(style);
    syncConfigTagsFromWasm(studio);
    markDirty();
  };

  const handleScramble = () => {
    const studio = studioRef.current;
    if (!studio) return;
    flushPendingEdit();
    studio.unpinAll();
    studio.scramble((Date.now() & 0xffffffff) >>> 0);
    setPinnedCount(0);
    setPinnedIds(new Set());
    const prev = d2TextRef.current;
    const next = studio.stripPosTags(prev);
    if (next !== prev) {
      d2TextRef.current = next;
      setD2Text(next);
      setStalePins(studio.findStalePins(next));
    }
    userCameraMovedRef.current = false;
    autoFitFramesRef.current = 45;
    fitView();
  };

  const handleUnpinAll = () => {
    const studio = studioRef.current;
    if (!studio) return;
    flushPendingEdit();
    studio.unpinAll();
    setPinnedCount(0);
    setPinnedIds(new Set());
    const prev = d2TextRef.current;
    const next = studio.stripPosTags(prev);
    if (next !== prev) {
      d2TextRef.current = next;
      setD2Text(next);
      setStalePins(studio.findStalePins(next));
    }
    markDirty();
  };

  const handleRebindStalePin = (staleId: string, targetId: string) => {
    const studio = studioRef.current;
    if (!studio) return;
    flushPendingEdit();
    const current = d2TextRef.current;
    const nextSource = studio.rebindStalePin(current, staleId, targetId);
    if (nextSource === current) return;
    const matched = EXAMPLES.find((e) => e.d2 === nextSource);
    setExampleId(matched ? matched.id : '');
    d2TextRef.current = nextSource;
    setD2Text(nextSource);
    loadSource(nextSource, { preservePositions: true });
  };

  const handleRemoveStalePin = (staleId: string) => {
    const studio = studioRef.current;
    if (!studio) return;
    flushPendingEdit();
    const current = d2TextRef.current;
    const nextSource = studio.removeStalePins(current, [staleId]);
    if (nextSource === current) return;
    const matched = EXAMPLES.find((e) => e.d2 === nextSource);
    setExampleId(matched ? matched.id : '');
    d2TextRef.current = nextSource;
    setD2Text(nextSource);
    setStalePins(studio.findStalePins(nextSource));
  };

  const handleRemoveAllStalePins = () => {
    const studio = studioRef.current;
    if (!studio || stalePins.length === 0) return;
    flushPendingEdit();
    const current = d2TextRef.current;
    const nextSource = studio.removeStalePins(
      current,
      stalePins.map((p) => p.id)
    );
    if (nextSource === current) return;
    const matched = EXAMPLES.find((e) => e.d2 === nextSource);
    setExampleId(matched ? matched.id : '');
    d2TextRef.current = nextSource;
    setD2Text(nextSource);
    setStalePins(studio.findStalePins(nextSource));
  };

  // Pointer & Wheel handlers forwarded directly to Rust
  const onPointerDown = (e: React.PointerEvent<HTMLCanvasElement>) => {
    const canvas = canvasRef.current;
    const studio = studioRef.current;
    if (!canvas || !studio) return;
    flushPendingEdit();
    const rect = canvas.getBoundingClientRect();
    const sx = e.clientX - rect.left;
    const sy = e.clientY - rect.top;
    const hitElement = studio.pointerDown(sx, sy);
    panStartRef.current = hitElement ? null : { x: sx, y: sy };
    canvas.setPointerCapture(e.pointerId);
    canvas.classList.add('dragging');
  };

  const onPointerMove = (e: React.PointerEvent<HTMLCanvasElement>) => {
    const canvas = canvasRef.current;
    const studio = studioRef.current;
    if (!canvas || !studio) return;
    const rect = canvas.getBoundingClientRect();
    const sx = e.clientX - rect.left;
    const sy = e.clientY - rect.top;
    if (panStartRef.current && Math.hypot(sx - panStartRef.current.x, sy - panStartRef.current.y) > 2) {
      userCameraMovedRef.current = true;
      autoFitFramesRef.current = 0;
    }
    const res = studio.pointerMove(sx, sy);
    canvas.style.cursor = res.cursor;
    if (res.dirty) markDirty();
  };

  const endDrag = (e: React.PointerEvent<HTMLCanvasElement>) => {
    const studio = studioRef.current;
    panStartRef.current = null;
    canvasRef.current?.classList.remove('dragging');
    if (!studio) return;
    const res = studio.pointerUp(e.shiftKey);
    setPinnedCount(res.pinnedCount);
    setPinnedIds(new Set(res.pinnedIds));
    if (res.pinsChanged) {
      syncPosTagsFromWasm(studio);
    }
    if (res.dirty) markDirty();
  };

  const onDoubleClick = (e: React.MouseEvent<HTMLCanvasElement>) => {
    const canvas = canvasRef.current;
    const studio = studioRef.current;
    if (!canvas || !studio) return;
    flushPendingEdit();
    const rect = canvas.getBoundingClientRect();
    const res = studio.doubleClick(e.clientX - rect.left, e.clientY - rect.top);
    if (res.toggled) {
      setPinnedCount(res.pinnedCount);
      setPinnedIds(new Set(res.pinnedIds));
      syncPosTagsFromWasm(studio);
      markDirty();
    }
  };

  const onWheel = (e: React.WheelEvent<HTMLCanvasElement>) => {
    const canvas = canvasRef.current;
    const studio = studioRef.current;
    if (!canvas || !studio) return;
    const rect = canvas.getBoundingClientRect();
    const sx = e.clientX - rect.left;
    const sy = e.clientY - rect.top;
    const factor = e.deltaY < 0 ? 1.1 : 0.91;
    studio.zoomAt(sx, sy, factor);
    userCameraMovedRef.current = true;
    autoFitFramesRef.current = 0;
    setZoomPct(Math.round(studio.getCamera().zoom * 100));
    markDirty();
  };

  const adjustZoom = (mult: number) => {
    const studio = studioRef.current;
    if (!studio) return;
    studio.zoomAt(sizeRef.current.w * 0.5, sizeRef.current.h * 0.5, mult);
    userCameraMovedRef.current = true;
    autoFitFramesRef.current = 0;
    setZoomPct(Math.round(studio.getCamera().zoom * 100));
    markDirty();
  };

  const shortcutHandlersRef = useRef({
    relayout: handleScramble,
    fit: () => fitView(),
    unpin: handleUnpinAll,
    toggleSketch: () => changeSketchMode(!sketchModeRef.current),
    zoomIn: () => adjustZoom(1.18),
    zoomOut: () => adjustZoom(1 / 1.18),
  });
  shortcutHandlersRef.current = {
    relayout: handleScramble,
    fit: () => fitView(),
    unpin: handleUnpinAll,
    toggleSketch: () => changeSketchMode(!sketchModeRef.current),
    zoomIn: () => adjustZoom(1.18),
    zoomOut: () => adjustZoom(1 / 1.18),
  };

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      const action = matchGlobalShortcut(e);
      if (!action) return;
      if (action === 'close') {
        setHelpOpen(false);
        setOpenPicker(null);
        return;
      }
      e.preventDefault();
      switch (action) {
        case 'help':
          setOpenPicker(null);
          setHelpOpen((v) => !v);
          break;
        case 'relayout':
          shortcutHandlersRef.current.relayout();
          break;
        case 'fit':
          shortcutHandlersRef.current.fit();
          break;
        case 'unpin':
          shortcutHandlersRef.current.unpin();
          break;
        case 'zoomIn':
          shortcutHandlersRef.current.zoomIn();
          break;
        case 'zoomOut':
          shortcutHandlersRef.current.zoomOut();
          break;
        case 'toggleSketch':
          shortcutHandlersRef.current.toggleSketch();
          break;
        case 'toggleCode':
          setCodeOpen((v) => !v);
          break;
        case 'toggleEngine':
          setPanelOpen((v) => !v);
          break;
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, []);

  const handleExport = (fmt: 'png' | 'svg' | 'pdf') => {
    const studio = studioRef.current;
    if (!studio) return;
    const base = `diagrams-${exampleId || 'custom'}-${themeId}${sketchMode ? '-sketch' : ''}`;
    if (fmt === 'svg') {
      const svg = studio.exportSvg();
      downloadBlob(new Blob([svg], { type: 'image/svg+xml;charset=utf-8' }), `${base}.svg`);
    } else if (fmt === 'png') {
      const bytes = studio.exportPng({ scale: 2 });
      downloadBlob(new Blob([new Uint8Array(bytes)], { type: 'image/png' }), `${base}.png`);
    } else {
      const bytes = studio.exportPdf(3);
      downloadBlob(new Blob([new Uint8Array(bytes)], { type: 'application/pdf' }), `${base}.pdf`);
    }
  };

  const hasCustomClassColor = palette.entries.some((e) => e.isCustom);
  const activePickerEntry = openPicker
    ? palette.entries.find((e) => e.cls === openPicker.cls) ?? null
    : null;
  const syntaxLabel = metaState.syntax === 'mermaid' ? 'Mermaid' : 'D2';
  const hiddenLegendCount =
    !legendShowAll && legendData.colors.length > LEGEND_INLINE_LIMIT
      ? legendData.colors.length - LEGEND_INLINE_LIMIT
      : 0;
  const visibleLegendColors =
    hiddenLegendCount > 0 ? legendData.colors.slice(0, LEGEND_INLINE_LIMIT) : legendData.colors;

  return (
    <div className={`shell${embedMode ? ' embed-mode' : ''}`} data-theme={activeTheme.dark ? 'dark' : 'light'}>
      {!embedMode && (
        <header className="topbar">
          <div className="group-row">
            <div className="brand">
              <img src="/favicon.svg" alt="Diagrams" />
              <h1>Diagrams</h1>
              <nav className="brand-links" aria-label="Links">
                <a className="author-link" href="https://bebou.app">
                  bebou.app
                </a>
                <a
                  className="author-link"
                  href="https://x.com/pierre_paci"
                  target="_blank"
                  rel="noopener noreferrer"
                >
                  @pierre_paci
                </a>
              </nav>
            </div>
            <span className="sep" />
            <button
              type="button"
              className="btn"
              aria-pressed={codeOpen}
              title="Toggle Code pane (C)"
              onClick={() => setCodeOpen((v) => !v)}
            >
              Code
            </button>
          </div>

          <div className="group-row">
            <button
              type="button"
              className="btn"
              aria-pressed={animateEdges}
              onClick={() => changeAnimateEdges(!animateEdges)}
            >
              Animate
            </button>
            <button
              type="button"
              className="btn"
              aria-pressed={sketchMode}
              title="Toggle Sketch mode (S)"
              onClick={() => changeSketchMode(!sketchMode)}
            >
              Sketch
            </button>
            <button type="button" className="btn" title="Re-layout diagram (R)" onClick={handleScramble}>
              Re-layout
            </button>
            <button type="button" className="btn" title="Fit to view (F)" onClick={() => fitView()}>
              Fit
            </button>
            <span className="sep" />
            <button type="button" className="btn" onClick={() => handleExport('png')}>
              PNG
            </button>
            <button type="button" className="btn" onClick={() => handleExport('svg')}>
              SVG
            </button>
            <button type="button" className="btn primary" onClick={() => handleExport('pdf')}>
              PDF
            </button>
            <button
              type="button"
              className="btn"
              aria-pressed={panelOpen}
              title="Toggle Engine panel (E)"
              onClick={() => setPanelOpen((v) => !v)}
            >
              Engine
            </button>
          </div>
        </header>
      )}

      <div className="workspace">
        {!embedMode && codeOpen && (
          <aside className="pane pane-left" aria-label="Diagram source editor and examples">
            <div className="editor-sec">
              <div className="pane-head">
                <strong>{syntaxLabel} source</strong>
                {status ? (
                  <span className={warnings.length ? 'status-warn' : ''}>{status}</span>
                ) : (
                  <span className="syntax-hint">D2 · Mermaid · UML</span>
                )}
              </div>
              <textarea
                className="editor"
                value={d2Text}
                onChange={(e) => handleD2Change(e.target.value)}
                spellCheck={false}
                aria-label="Diagram source code"
              />
              {warnings.length > 0 && (
                <div className="editor-foot status-warn">
                  {warnings[0]}
                </div>
              )}
              <div className="editor-foot">
                <span>class:</span>
                <code>any name</code>
                <code>anchor</code>
                <span>syntax:</span>
                <code>D2</code>
                <code>flowchart</code>
                <code>classDiagram</code>
                <code>C4</code>
              </div>
            </div>

            <div className="examples-sec">
              <div className="sec-title">
                <span>Examples</span>
              </div>
              <div className="examples-list" role="tablist" aria-label="Example diagrams">
                {EXAMPLES.map((ex) => (
                  <button
                    key={ex.id}
                    type="button"
                    className="btn example-btn"
                    aria-pressed={exampleId === ex.id}
                    onClick={() => selectExample(ex.id)}
                  >
                    <span>{ex.label}</span>
                    <small>{ex.desc}</small>
                  </button>
                ))}
              </div>
            </div>
          </aside>
        )}

        <main ref={stageRef} className="stage">
          <canvas
            ref={canvasRef}
            onPointerDown={onPointerDown}
            onPointerMove={onPointerMove}
            onPointerUp={endDrag}
            onPointerCancel={endDrag}
            onDoubleClick={onDoubleClick}
            onWheel={onWheel}
          />

          {showLegend && !legendData.isEmpty && (
            <aside
              ref={legendRef}
              className={`legend-card${legendShowAll ? ' legend-expanded' : ''}`}
              aria-label="Diagram legend"
              style={{
                background: activeTheme.hudBg,
                borderColor: activeTheme.hudBorder,
                color: activeTheme.hudText,
                fontFamily: sketchMode ? SKETCH_FONT_FAMILY : undefined,
              }}
            >
              <button
                type="button"
                className="legend-toggle"
                aria-expanded={!legendCollapsed}
                onClick={() => setLegendCollapsed((v) => !v)}
              >
                <span>
                  Legend
                  {legendCollapsed && legendData.colors.length > 0 ? ` (${legendData.colors.length})` : ''}
                </span>
                <span className="legend-caret">{legendCollapsed ? '▸' : '▾'}</span>
              </button>
              {!legendCollapsed && (
                <div className="legend-body">
                  {legendData.lines.length > 0 && (
                    <div className="legend-group">
                      {legendData.lines.map((item) => (
                        <div key={item.kind} className="legend-row">
                          <svg width="24" height="10" viewBox="0 0 24 10" aria-hidden="true">
                            <line
                              x1={item.kind === 'bidir' ? 4 : 1}
                              y1="5"
                              x2="19"
                              y2="5"
                              stroke={activeTheme.edgeColor}
                              strokeWidth="1.6"
                              strokeDasharray={item.kind === 'dashed' ? '4 2.5' : undefined}
                              strokeLinecap="round"
                            />
                            <polygon points="23,5 17.5,2 19,5 17.5,8" fill={activeTheme.edgeColor} />
                            {item.kind === 'bidir' && (
                              <polygon points="1,5 6.5,2 5,5 6.5,8" fill={activeTheme.edgeColor} />
                            )}
                          </svg>
                          <span>{item.label}</span>
                        </div>
                      ))}
                    </div>
                  )}
                  {legendData.colors.length > 0 && (
                    <div className="legend-group">
                      {visibleLegendColors.map((item) => (
                        <button
                          key={item.cls}
                          type="button"
                          data-swatch-trigger="true"
                          className="legend-row legend-color-trigger"
                          aria-expanded={openPicker?.cls === item.cls}
                          aria-label={`Change color for ${item.label}`}
                          title={`Click to pick palette color for "${item.rawName}"`}
                          onClick={(e) => toggleSwatchPicker(item.cls, e.currentTarget)}
                        >
                          {item.kind === 'anchor' ? (
                            <span
                              className="legend-anchor-swatch"
                              style={{
                                background: item.color,
                                border: `1.5px solid ${activeTheme.dark ? '#60A5FA' : item.color}`,
                              }}
                            />
                          ) : (
                            <span className="legend-dot" style={{ background: item.color }} />
                          )}
                          <span>{item.label}</span>
                        </button>
                      ))}
                      {hiddenLegendCount > 0 && (
                        <button
                          type="button"
                          className="legend-more-btn"
                          onClick={() => setLegendShowAll(true)}
                        >
                          +{hiddenLegendCount} more
                        </button>
                      )}
                      {legendShowAll && legendData.colors.length > LEGEND_INLINE_LIMIT && (
                        <button
                          type="button"
                          className="legend-more-btn"
                          onClick={() => setLegendShowAll(false)}
                        >
                          Less
                        </button>
                      )}
                    </div>
                  )}
                </div>
              )}
            </aside>
          )}

          {!embedMode && (
            <>
              {stalePins.length > 0 && (
                <StalePinBanner
                  stalePins={stalePins}
                  nodes={metaState.nodes}
                  pinnedIds={pinnedIds}
                  onRebind={handleRebindStalePin}
                  onRemove={handleRemoveStalePin}
                  onRemoveAll={handleRemoveAllStalePins}
                />
              )}

              <div
                className="hud"
                style={{
                  background: activeTheme.hudBg,
                  borderColor: activeTheme.hudBorder,
                  color: activeTheme.hudText,
                }}
              >
                <span>{hudText}</span>
                <span>· {zoomPct}%</span>
              </div>

              <div className="zoom-bar">
                <button
                  type="button"
                  className="zoom-btn"
                  aria-label="Zoom out"
                  title="Zoom out (−)"
                  style={{
                    background: activeTheme.hudBg,
                    borderColor: activeTheme.hudBorder,
                    color: activeTheme.hudText,
                  }}
                  onClick={() => adjustZoom(1 / 1.18)}
                >
                  −
                </button>
                <button
                  type="button"
                  className="zoom-btn"
                  aria-label="Zoom in"
                  title="Zoom in (+)"
                  style={{
                    background: activeTheme.hudBg,
                    borderColor: activeTheme.hudBorder,
                    color: activeTheme.hudText,
                  }}
                  onClick={() => adjustZoom(1.18)}
                >
                  +
                </button>
              </div>

              <HelpMenu
                open={helpOpen}
                onToggle={() => {
                  setOpenPicker(null);
                  setHelpOpen((v) => !v);
                }}
                onClose={() => setHelpOpen(false)}
                theme={activeTheme}
                syntax={metaState.syntax === 'mermaid' ? 'mermaid' : 'd2'}
                pinnedCount={pinnedCount}
              />
            </>
          )}
        </main>

        {!embedMode && panelOpen && (
          <aside className="pane pane-right" aria-label="Style and force engine controls">
            {themes.length > 0 && (
              <section className="sec">
                <div className="sec-title">
                  <span>Theme</span>
                </div>
                <div className="grid-2">
                  {themes.map((th) => (
                    <button
                      key={th.id}
                      type="button"
                      className="btn theme-btn"
                      aria-pressed={themeId === th.id}
                      onClick={() => changeTheme(th.id)}
                    >
                      <span
                        className="swatch"
                        style={{ background: th.canvasBg, borderColor: th.nodeStroke }}
                      />
                      <span>{th.name}</span>
                    </button>
                  ))}
                </div>
              </section>
            )}

            {palette.entries.length > 0 && (
              <section className="sec">
                <div className="sec-title">
                  <span>Classes ({palette.entries.length})</span>
                  {hasCustomClassColor && (
                    <button
                      type="button"
                      className="btn class-reset-all"
                      onClick={resetAllClassColors}
                    >
                      Reset
                    </button>
                  )}
                </div>
                <div className="class-color-list" aria-label="Class color controls">
                  {palette.entries.map((entry) => (
                    <div key={entry.cls} className="class-color-row">
                      <button
                        type="button"
                        data-swatch-trigger="true"
                        className="class-swatch-label"
                        aria-expanded={openPicker?.cls === entry.cls}
                        aria-label={`Color for ${entry.label}`}
                        title={`Pick palette color for ${entry.rawName}`}
                        onClick={(e) => toggleSwatchPicker(entry.cls, e.currentTarget)}
                      >
                        <span
                          className={`class-swatch${entry.kind === 'anchor' ? ' class-swatch-rect' : ''}`}
                          style={{ background: entry.color }}
                        />
                        <span className="class-name">{entry.label}</span>
                      </button>
                      <div className="class-meta">
                        <code title={entry.rawName}>{entry.rawName}</code>
                        {entry.isCustom && (
                          <button
                            type="button"
                            className="class-reset-one"
                            aria-label={`Reset ${entry.label} color`}
                            title="Reset to default color"
                            onClick={() => resetClassColor(entry.cls)}
                          >
                            ×
                          </button>
                        )}
                      </div>
                    </div>
                  ))}
                </div>
              </section>
            )}

            <section className="sec">
              <div className="sec-title">
                <span>Style</span>
              </div>
              <div className="seg" role="group" aria-label="Edge routing">
                <button type="button" aria-pressed={routingMode === 0} onClick={() => changeRouting(0)}>
                  90° Step
                </button>
                <button type="button" aria-pressed={routingMode === 1} onClick={() => changeRouting(1)}>
                  Curved
                </button>
              </div>
              <div className="seg" role="group" aria-label="Node card style">
                <button type="button" aria-pressed={cardStyle === 0} onClick={() => changeCardStyle(0)}>
                  Bento
                </button>
                <button type="button" aria-pressed={cardStyle === 1} onClick={() => changeCardStyle(1)}>
                  Stripe
                </button>
                <button type="button" aria-pressed={cardStyle === 2} onClick={() => changeCardStyle(2)}>
                  Icon
                </button>
              </div>
              <label className="toggle-row">
                <span>Background grid</span>
                <input type="checkbox" checked={showGrid} onChange={(e) => changeShowGrid(e.target.checked)} />
              </label>
              <label className="toggle-row">
                <span>Edge labels</span>
                <input type="checkbox" checked={showLabels} onChange={(e) => changeShowLabels(e.target.checked)} />
              </label>
              <label className="toggle-row">
                <span>Legend</span>
                <input type="checkbox" checked={showLegend} onChange={(e) => changeShowLegend(e.target.checked)} />
              </label>
            </section>

            {presets.length > 0 && (
              <section className="sec">
                <div className="sec-title">
                  <span>Force presets</span>
                </div>
                {presets.map((pr) => (
                  <button
                    key={pr.id}
                    type="button"
                    className="btn preset-btn"
                    aria-pressed={presetId === pr.id}
                    onClick={() => selectPreset(pr.id)}
                  >
                    <span>{pr.name}</span>
                    <small>{pr.desc}</small>
                  </button>
                ))}
              </section>
            )}

            <section className="sec">
              <div className="sec-title">
                <span>Engine tuning</span>
                {pinnedCount > 0 && (
                  <button
                    type="button"
                    className="btn"
                    style={{ padding: '2px 7px', fontSize: 11 }}
                    onClick={handleUnpinAll}
                  >
                    Unpin ({pinnedCount})
                  </button>
                )}
              </div>

              <div className="seg" role="group" aria-label="Flow direction">
                {(
                  [
                    [0, 'Free'],
                    [1, 'L → R'],
                    [2, 'T → B'],
                  ] as Array<[FlowAxis, string]>
                ).map(([ax, lbl]) => (
                  <button
                    key={ax}
                    type="button"
                    aria-pressed={forces.flowAxis === ax}
                    onClick={() => updateForce('flowAxis', ax)}
                  >
                    {lbl}
                  </button>
                ))}
              </div>

              <div className="slider-row">
                <div className="slider-head">
                  <span>Repulsion</span>
                  <b>{Math.round(forces.repulsion)}</b>
                </div>
                <input
                  type="range"
                  min={1500}
                  max={9000}
                  step={100}
                  value={forces.repulsion}
                  onChange={(e) => updateForce('repulsion', Number(e.target.value))}
                />
              </div>

              <div className="slider-row">
                <div className="slider-head">
                  <span>Edge length</span>
                  <b>{Math.round(forces.springLen)} px</b>
                </div>
                <input
                  type="range"
                  min={100}
                  max={280}
                  step={5}
                  value={forces.springLen}
                  onChange={(e) => updateForce('springLen', Number(e.target.value))}
                />
              </div>

              <div className="slider-row">
                <div className="slider-head">
                  <span>Group tightness</span>
                  <b>{forces.groupCohesion.toFixed(2)}</b>
                </div>
                <input
                  type="range"
                  min={0.04}
                  max={0.55}
                  step={0.02}
                  value={forces.groupCohesion}
                  onChange={(e) => updateForce('groupCohesion', Number(e.target.value))}
                />
              </div>

              <div className="slider-row">
                <div className="slider-head">
                  <span>Group gap</span>
                  <b>{Math.round(forces.zoneGap)} px</b>
                </div>
                <input
                  type="range"
                  min={24}
                  max={120}
                  step={2}
                  value={forces.zoneGap}
                  onChange={(e) => updateForce('zoneGap', Number(e.target.value))}
                />
              </div>

              <div className="slider-row">
                <div className="slider-head">
                  <span>Flow gravity</span>
                  <b>{forces.flowBias.toFixed(2)}</b>
                </div>
                <input
                  type="range"
                  min={0}
                  max={0.9}
                  step={0.04}
                  value={forces.flowBias}
                  onChange={(e) => updateForce('flowBias', Number(e.target.value))}
                />
              </div>

              <div className="slider-row">
                <div className="slider-head">
                  <span>Edge clearance</span>
                  <b>{forces.edgeRepulsion.toFixed(2)}</b>
                </div>
                <input
                  type="range"
                  min={0}
                  max={2.0}
                  step={0.1}
                  value={forces.edgeRepulsion}
                  onChange={(e) => updateForce('edgeRepulsion', Number(e.target.value))}
                />
              </div>

              <p className="hint">
                Drag any node or group title to reposition; forces resume on drop. Double-click a node (or hold Shift on drop) to pin it in <code>@bebou</code> comment tags.
              </p>
            </section>
          </aside>
        )}
      </div>

      {openPicker && activePickerEntry && themeSwatches.length > 0 && (
        <div
          ref={pickerRef}
          className="swatch-popover"
          role="dialog"
          aria-label={`Color palette for ${activePickerEntry.label}`}
          style={{ top: openPicker.top, left: openPicker.left }}
        >
          <div className="swatch-pop-head">
            <span className="swatch-pop-title">{activePickerEntry.label}</span>
            {activePickerEntry.isCustom && (
              <button
                type="button"
                className="swatch-pop-reset"
                onClick={() => resetClassColor(activePickerEntry.cls)}
              >
                Reset
              </button>
            )}
          </div>
          <div className="swatch-grid" role="listbox" aria-label={`${activeTheme.name} palette`}>
            {themeSwatches.map((sw, idx) => {
              const selected = activePickerEntry.color.toUpperCase() === sw.hex.toUpperCase();
              return (
                <button
                  key={sw.hex}
                  type="button"
                  role="option"
                  aria-selected={selected}
                  aria-label={sw.name}
                  title={sw.name}
                  className={`swatch-chip${selected ? ' selected' : ''}`}
                  style={{
                    background: sw.hex,
                    color: swatchCheckColor(sw.hex),
                  }}
                  onClick={() => setClassColor(activePickerEntry.cls, `palette:${idx}`)}
                >
                  {selected && <span className="swatch-check" aria-hidden="true">✓</span>}
                </button>
              );
            })}
          </div>
        </div>
      )}
    </div>
  );
}
