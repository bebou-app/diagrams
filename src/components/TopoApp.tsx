'use client';

import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import HelpMenu from '@/components/HelpMenu';
import StalePinBanner from '@/components/StalePinBanner';
import {
  DEFAULT_BEBOU_CONFIG,
  collectPinnedPositions,
  detectDiagramSyntax,
  emptyParsedBebouConfig,
  findStaleBebouPosTags,
  parseBebouConfig,
  parsedConfigFromLive,
  rebindBebouPosTag,
  removeBebouPosTags,
  resolveConfigFromTags,
  stripBebouPosTags,
  syncBebouConfigTags,
  syncLiveBebouPosTags,
  type BebouDiagramConfig,
  type ParsedBebouConfig,
  type PinnedNodePosition,
} from '@/lib/bebouTags';
import { EXAMPLES } from '@/lib/examples';
import {
  buildSvgString,
  exportDiagramPDF,
  exportDiagramPNG,
  exportDiagramSVG,
  renderDiagramToDataUrl,
  type RenderDataUrlOptions,
} from '@/lib/export';
import {
  computeFitCamera,
  parseDiagramUrlParams,
  settleEngineLayout,
  syncLabelSizesToEngine,
  syncNodeSizesToEngine,
} from '@/lib/headless';
import { preloadIcons } from '@/lib/icons';
import { renderDiagram } from '@/lib/renderer';
import {
  SKETCH_FONT_FAMILY,
  buildClassPalette,
  computeLegendData,
  getThemeSwatches,
  pickReadableTextColor,
} from '@/lib/semantics';
import { matchGlobalShortcut } from '@/lib/shortcuts';
import { FORCE_PRESETS, PRESET_LIST, THEME_LIST, THEMES } from '@/lib/themes';
import type {
  Camera,
  FlowAxis,
  ForceParams,
  FrameGeometry,
  GraphMetadata,
  NodeCardStyle,
  PresetId,
  RoutingMode,
  ThemeId,
} from '@/lib/types';
import { TopoEngineClient } from '@/lib/wasm';

const FIXED_DT = 1 / 120;
const LEGEND_INLINE_LIMIT = 8;

type DragState =
  | { kind: 'pan'; startX: number; startY: number; camX: number; camY: number }
  | { kind: 'node'; idx: number; ox: number; oy: number; moved: boolean; wasPinned: boolean }
  | {
      kind: 'group';
      gidx: number;
      lastWx: number;
      lastWy: number;
      moved: boolean;
      pinnedBefore: PinnedNodePosition[];
    };

export default function TopoApp() {
  const [exampleId, setExampleId] = useState<string>(EXAMPLES[0].id);
  const [d2Text, setD2Text] = useState<string>(EXAMPLES[0].d2);
  const [themeId, setThemeId] = useState<ThemeId>('swiss');
  const [cardStyle, setCardStyle] = useState<NodeCardStyle>(0);
  const [routingMode, setRoutingMode] = useState<RoutingMode>(EXAMPLES[0].routing);
  const [presetId, setPresetId] = useState<PresetId>(EXAMPLES[0].preset);
  const [forces, setForces] = useState<ForceParams>({ ...FORCE_PRESETS[EXAMPLES[0].preset].params });
  const [showGrid, setShowGrid] = useState(true);
  const [showLabels, setShowLabels] = useState(true);
  const [showLegend, setShowLegend] = useState(true);
  const [legendCollapsed, setLegendCollapsed] = useState(false);
  const [legendShowAll, setLegendShowAll] = useState(false);
  const [classOverrides, setClassOverrides] = useState<Record<string, string>>({});
  const [openPicker, setOpenPicker] = useState<{ cls: string; top: number; left: number } | null>(null);
  const [helpOpen, setHelpOpen] = useState(false);
  const [animateEdges, setAnimateEdges] = useState(true);
  const [sketchMode, setSketchMode] = useState(false);
  const [codeOpen, setCodeOpen] = useState(true);
  const [panelOpen, setPanelOpen] = useState(true);
  const [embedMode, setEmbedMode] = useState(false);
  const [metaState, setMetaState] = useState<GraphMetadata>({ nodes: [], groups: [], edges: [], warnings: [] });
  const [loadedSource, setLoadedSource] = useState<string>('');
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
  const engineRef = useRef<TopoEngineClient | null>(null);
  const metaRef = useRef<GraphMetadata>({ nodes: [], groups: [], edges: [], warnings: [] });
  const geomRef = useRef<FrameGeometry | null>(null);
  const camRef = useRef<Camera>({ x: 0, y: 0, zoom: 1 });
  const dragRef = useRef<DragState | null>(null);
  const hoverNodeRef = useRef<number>(-1);
  const hoverGroupRef = useRef<number>(-1);
  const sizeRef = useRef<{ w: number; h: number }>({ w: 800, h: 560 });
  const userCameraMovedRef = useRef<boolean>(false);
  const autoFitFramesRef = useRef<number>(0);
  const dirtyRenderRef = useRef<boolean>(true);
  const embedModeRef = useRef<boolean>(false);
  const urlThemeRef = useRef<ThemeId | null>(null);
  const fixedElapsedRef = useRef<number | null>(null);
  const elapsedSecRef = useRef<number>(0);
  const legendCollapsedRef = useRef<boolean>(legendCollapsed);
  legendCollapsedRef.current = legendCollapsed;
  const configRef = useRef<BebouDiagramConfig>({
    theme: 'swiss',
    routing: EXAMPLES[0].routing,
    card: 0,
    sketch: false,
    grid: true,
    labels: true,
    legend: true,
    animate: true,
    preset: EXAMPLES[0].preset,
    forces: { ...FORCE_PRESETS[EXAMPLES[0].preset].params },
    classOverrides: {},
  });
  const appliedTagsRef = useRef<ParsedBebouConfig>(emptyParsedBebouConfig());

  const activeTheme = THEMES[themeId];
  const classPalette = useMemo(
    () => buildClassPalette(metaState, activeTheme, classOverrides),
    [metaState, activeTheme, classOverrides]
  );
  const legendData = useMemo(
    () => computeLegendData(metaState, activeTheme, classOverrides),
    [metaState, activeTheme, classOverrides]
  );

  // Mirror React render options into a ref read every animation frame at 120 FPS
  const renderOptsRef = useRef({
    themeId,
    cardStyle,
    showGrid,
    showLabels,
    showLegend,
    animateEdges,
    sketchMode,
    classOverrides,
    classColors: classPalette.colorByKey,
  });
  renderOptsRef.current = {
    themeId,
    cardStyle,
    showGrid,
    showLabels,
    showLegend,
    animateEdges,
    sketchMode,
    classOverrides,
    classColors: classPalette.colorByKey,
  };

  const markDirty = useCallback(() => {
    dirtyRenderRef.current = true;
  }, []);

  // Collapse side drawers automatically on narrow viewports (both on mount and resize)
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
      configRef.current = { ...configRef.current, animate: false };
      setAnimateEdges(false);
    }
    return () => {
      mq.removeEventListener('change', onChange);
      mqPhone.removeEventListener('change', onPhoneChange);
    };
  }, []);

  const syncSizesToEngine = useCallback(
    (engine: TopoEngineClient, meta: GraphMetadata, style: NodeCardStyle, sketch: boolean) => {
      const ctx = canvasRef.current?.getContext('2d') ?? null;
      syncNodeSizesToEngine(engine, meta, style, sketch, ctx);
      syncLabelSizesToEngine(engine, meta, sketch, ctx);
    },
    []
  );

  const renderCanvasNow = useCallback(
    (sec?: number) => {
      const engine = engineRef.current;
      const canvas = canvasRef.current;
      if (!engine || !canvas) return;
      const ctx = canvas.getContext('2d');
      if (!ctx) return;
      const geom = engine.snapshot();
      geomRef.current = geom;
      const t = sec !== undefined ? sec : (fixedElapsedRef.current ?? elapsedSecRef.current);
      renderDiagram(ctx, sizeRef.current.w, sizeRef.current.h, camRef.current, metaRef.current, geom, {
        ...renderOptsRef.current,
        hoverNode: hoverNodeRef.current,
        hoverGroup: hoverGroupRef.current,
        elapsedSec: t,
        onAssetLoad: markDirty,
      });
      dirtyRenderRef.current = false;
    },
    [markDirty]
  );

  const fitView = useCallback((padding?: number) => {
    const engine = engineRef.current;
    if (!engine) return;
    const bounds = engine.bounds();
    const { w, h } = sizeRef.current;
    const legendExpanded = !legendCollapsedRef.current;
    const showLeg = renderOptsRef.current.showLegend;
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
    const cam = computeFitCamera(bounds, w, h, { padTop, padBottom, padSide });
    camRef.current = cam;
    userCameraMovedRef.current = false;
    dirtyRenderRef.current = true;
    setZoomPct(Math.round(cam.zoom * 100));
  }, []);

  const countPinned = useCallback((geom: FrameGeometry) => {
    const pinned = collectPinnedPositions(metaRef.current, geom);
    setPinnedCount(pinned.length);
    setPinnedIds(new Set(pinned.map((p) => p.id)));
  }, []);

  const syncPinnedTagsToSource = useCallback((geom: FrameGeometry) => {
    const meta = metaRef.current;
    const syntax = meta.syntax === 'mermaid' ? 'mermaid' : 'd2';
    const pinned = collectPinnedPositions(meta, geom);
    const prev = d2TextRef.current;
    const next = syncLiveBebouPosTags(
      prev,
      pinned,
      meta.nodes.map((n) => n.id),
      syntax
    );
    if (next !== prev) {
      d2TextRef.current = next;
      setD2Text(next);
      setLoadedSource(next);
    }
  }, []);

  const syncConfigTagsToSource = useCallback((nextConfig: BebouDiagramConfig) => {
    configRef.current = nextConfig;
    appliedTagsRef.current = parsedConfigFromLive(nextConfig);
    const prev = d2TextRef.current;
    const syntax = detectDiagramSyntax(prev);
    const next = syncBebouConfigTags(prev, nextConfig, syntax);
    if (next !== prev) {
      d2TextRef.current = next;
      setD2Text(next);
    }
  }, []);

  const applyResolvedConfigToState = useCallback((prevCfg: BebouDiagramConfig, nextCfg: BebouDiagramConfig) => {
    if (nextCfg.theme !== prevCfg.theme) setThemeId(nextCfg.theme);
    if (nextCfg.routing !== prevCfg.routing) setRoutingMode(nextCfg.routing);
    if (nextCfg.card !== prevCfg.card) setCardStyle(nextCfg.card);
    if (nextCfg.sketch !== prevCfg.sketch) setSketchMode(nextCfg.sketch);
    if (nextCfg.grid !== prevCfg.grid) setShowGrid(nextCfg.grid);
    if (nextCfg.labels !== prevCfg.labels) setShowLabels(nextCfg.labels);
    if (nextCfg.legend !== prevCfg.legend) setShowLegend(nextCfg.legend);
    if (nextCfg.animate !== prevCfg.animate) setAnimateEdges(nextCfg.animate);
    if (nextCfg.preset !== prevCfg.preset) setPresetId(nextCfg.preset);
    const forcesChanged =
      nextCfg.forces.flowAxis !== prevCfg.forces.flowAxis ||
      nextCfg.forces.repulsion !== prevCfg.forces.repulsion ||
      nextCfg.forces.springLen !== prevCfg.forces.springLen ||
      nextCfg.forces.groupCohesion !== prevCfg.forces.groupCohesion ||
      nextCfg.forces.zoneGap !== prevCfg.forces.zoneGap ||
      nextCfg.forces.flowBias !== prevCfg.forces.flowBias ||
      nextCfg.forces.edgeRepulsion !== prevCfg.forces.edgeRepulsion;
    if (forcesChanged) setForces({ ...nextCfg.forces });
    const prevOverrideKeys = Object.keys(prevCfg.classOverrides);
    const nextOverrideKeys = Object.keys(nextCfg.classOverrides);
    const overridesChanged =
      prevOverrideKeys.length !== nextOverrideKeys.length ||
      nextOverrideKeys.some((k) => prevCfg.classOverrides[k] !== nextCfg.classOverrides[k]);
    if (overridesChanged) setClassOverrides({ ...nextCfg.classOverrides });
  }, []);

  const loadSource = useCallback(
    (
      source: string,
      preservePositions: boolean,
      preset?: PresetId,
      routing?: RoutingMode,
      opts?: { themeOverride?: ThemeId; settleTicks?: number; resetToDefaults?: boolean }
    ): GraphMetadata | null => {
      const engine = engineRef.current;
      if (!engine) return null;

      const syntax = detectDiagramSyntax(source);
      const parsedTags = parseBebouConfig(source, syntax);
      const prevCfg = configRef.current;
      const fallbackTheme =
        opts?.themeOverride ?? (!preservePositions ? urlThemeRef.current ?? undefined : undefined);
      const seedCfg = opts?.resetToDefaults ? DEFAULT_BEBOU_CONFIG : prevCfg;
      const seedPreset = preset ?? seedCfg.preset;
      const baseCfg: BebouDiagramConfig = !preservePositions
        ? {
            ...seedCfg,
            theme: fallbackTheme ?? seedCfg.theme,
            preset: seedPreset,
            routing: routing ?? seedCfg.routing,
            forces:
              preset !== undefined || opts?.resetToDefaults
                ? { ...FORCE_PRESETS[seedPreset].params }
                : { ...prevCfg.forces },
            classOverrides: {},
          }
        : prevCfg;
      const prevApplied = !preservePositions ? emptyParsedBebouConfig() : appliedTagsRef.current;
      const resolved = resolveConfigFromTags(baseCfg, prevApplied, parsedTags);
      const nextCfg = resolved.config;

      configRef.current = nextCfg;
      appliedTagsRef.current = parsedTags;
      applyResolvedConfigToState(prevCfg, nextCfg);
      renderOptsRef.current = {
        ...renderOptsRef.current,
        themeId: nextCfg.theme,
        cardStyle: nextCfg.card,
        showGrid: nextCfg.grid,
        showLabels: nextCfg.labels,
        showLegend: nextCfg.legend,
        animateEdges: nextCfg.animate,
        sketchMode: nextCfg.sketch,
        classOverrides: nextCfg.classOverrides,
      };

      // Configure engine forces, routing, and card style BEFORE loadD2 so prewarm runs once cleanly
      engine.applyLayoutConfig(nextCfg.forces, nextCfg.routing, nextCfg.card);
      const effectivePreserve = preservePositions && !resolved.reseedRecommended;
      const meta = engine.loadD2(source, effectivePreserve);
      metaRef.current = meta;
      renderOptsRef.current.classColors = buildClassPalette(
        meta,
        THEMES[nextCfg.theme],
        nextCfg.classOverrides
      ).colorByKey;
      setMetaState(meta);
      setLoadedSource(source);
      syncSizesToEngine(engine, meta, nextCfg.card, nextCfg.sketch);
      if (opts?.settleTicks !== undefined && opts.settleTicks > 0) {
        settleEngineLayout(engine, opts.settleTicks);
      }
      const snap = engine.snapshot();
      geomRef.current = snap;
      countPinned(snap);
      setWarnings(meta.warnings);
      setStatus(
        meta.warnings.length
          ? `${meta.warnings.length} warning${meta.warnings.length > 1 ? 's' : ''}`
          : ''
      );
      setHudText(`${meta.nodes.length} nodes · ${meta.groups.length} groups · ${meta.edges.length} edges`);
      dirtyRenderRef.current = true;
      if (!effectivePreserve) {
        userCameraMovedRef.current = false;
        fitView();
      }
      return meta;
    },
    [applyResolvedConfigToState, countPinned, fitView, syncSizesToEngine]
  );

  useEffect(() => {
    dirtyRenderRef.current = true;
  }, [themeId, cardStyle, showGrid, showLabels, showLegend, legendCollapsed, animateEdges, sketchMode, classOverrides]);

  useEffect(() => {
    const engine = engineRef.current;
    if (!engine) return;
    syncSizesToEngine(engine, metaRef.current, cardStyle, sketchMode);
    geomRef.current = engine.snapshot();
    dirtyRenderRef.current = true;
  }, [sketchMode, cardStyle, syncSizesToEngine]);

  // Initialize WASM engine, URL deep-linking, embed mode, window.__diagrams controller, & 120 FPS loop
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

    const resize = () => {
      const canvas = canvasRef.current;
      const stage = stageRef.current;
      if (!canvas || !stage) return;
      const rect = stage.getBoundingClientRect();
      const dpr = Math.min(window.devicePixelRatio || 1, 2.5);
      const w = Math.max(embedModeRef.current ? 100 : 260, rect.width);
      const h = Math.max(embedModeRef.current ? 100 : 300, rect.height);
      const prev = sizeRef.current;
      const sizeChanged = Math.abs(prev.w - w) > 0.5 || Math.abs(prev.h - h) > 0.5;
      sizeRef.current = { w, h };
      canvas.width = Math.round(w * dpr);
      canvas.height = Math.round(h * dpr);
      const ctx = canvas.getContext('2d');
      ctx?.setTransform(dpr, 0, 0, dpr, 0, 0);
      dirtyRenderRef.current = true;
      if (sizeChanged && !userCameraMovedRef.current && engineRef.current) {
        fitView();
      }
    };

    resize();
    const ro = new ResizeObserver(resize);
    if (stageRef.current) ro.observe(stageRef.current);

    TopoEngineClient.create()
      .then(async (engine) => {
        if (cancelled) {
          engine.dispose();
          return;
        }
        engineRef.current = engine;

        if (urlParams.source !== null) {
          const matched = EXAMPLES.find((e) => e.d2 === urlParams.source);
          setExampleId(matched ? matched.id : '');
          d2TextRef.current = urlParams.source;
          setD2Text(urlParams.source);
          const meta = loadSource(urlParams.source, false, undefined, undefined, {
            themeOverride: urlParams.theme ?? undefined,
          });
          if (meta) {
            await preloadIcons(meta, THEMES[configRef.current.theme], renderOptsRef.current.classColors);
          }
        } else {
          const initial = EXAMPLES[0];
          const meta = loadSource(initial.d2, false, initial.preset, initial.routing, {
            themeOverride: urlParams.theme ?? undefined,
          });
          if (meta) {
            await preloadIcons(meta, THEMES[configRef.current.theme], renderOptsRef.current.classColors);
          }
        }

        if (cancelled) {
          engine.dispose();
          return;
        }

        // Wait one frame after embed layout settles, then re-fit and paint synchronously
        resize();
        fitView();
        renderCanvasNow(0);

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
            const meta = loadSource(source, Boolean(opts?.preservePositions), undefined, undefined, {
              themeOverride: urlThemeRef.current ?? undefined,
              settleTicks: opts?.settleTicks ?? 240,
              resetToDefaults: !opts?.preservePositions,
            });
            const resolvedMeta = meta ?? metaRef.current;
            await preloadIcons(
              resolvedMeta,
              THEMES[configRef.current.theme],
              renderOptsRef.current.classColors
            );
            resize();
            fitView();
            renderCanvasNow();
            return resolvedMeta;
          },
          setCamera: (cam: Partial<Camera>) => {
            camRef.current = { ...camRef.current, ...cam };
            userCameraMovedRef.current = true;
            autoFitFramesRef.current = 0;
            setZoomPct(Math.round(camRef.current.zoom * 100));
            renderCanvasNow();
          },
          fitView: (padding?: number) => {
            fitView(padding);
            renderCanvasNow();
          },
          getCamera: () => ({ ...camRef.current }),
          getBounds: () => (engineRef.current ? engineRef.current.bounds() : null),
          setElapsed: (sec: number | null) => {
            if (typeof sec === 'number' && Number.isFinite(sec)) {
              fixedElapsedRef.current = sec;
              renderCanvasNow(sec);
            } else {
              fixedElapsedRef.current = null;
              dirtyRenderRef.current = true;
            }
          },
          renderFrame: (sec?: number) => {
            renderCanvasNow(sec);
          },
          exportSVG: () => {
            const eng = engineRef.current;
            if (!eng) return '';
            const geom = eng.snapshot();
            geomRef.current = geom;
            return buildSvgString(metaRef.current, geom, eng.bounds(), {
              ...renderOptsRef.current,
              hoverNode: -1,
              hoverGroup: -1,
              elapsedSec: 0,
            });
          },
          exportPNGDataUrl: (opts?: RenderDataUrlOptions) => {
            const eng = engineRef.current;
            if (!eng) return '';
            const geom = eng.snapshot();
            geomRef.current = geom;
            return renderDiagramToDataUrl(
              metaRef.current,
              geom,
              eng.bounds(),
              {
                ...renderOptsRef.current,
                hoverNode: -1,
                hoverGroup: -1,
                elapsedSec: opts?.elapsedSec ?? 0,
              },
              opts
            );
          },
          getState: () => ({
            theme: configRef.current.theme,
            routing: configRef.current.routing,
            cardStyle: configRef.current.card,
            sketchMode: configRef.current.sketch,
            showGrid: configRef.current.grid,
            showEdgeLabels: configRef.current.labels,
            showLegend: configRef.current.legend,
            animateEdges: configRef.current.animate,
            nodeCount: metaRef.current.nodes.length,
            edgeCount: metaRef.current.edges.length,
          }),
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

          const changed = steps > 0 ? engine.tick(steps) : false;
          if (changed && !userCameraMovedRef.current && autoFitFramesRef.current > 0) {
            autoFitFramesRef.current -= 1;
            fitView();
          }

          const opts = renderOptsRef.current;
          const isFrozen = fixedElapsedRef.current !== null;
          if (changed || (!isFrozen && opts.animateEdges) || dirtyRenderRef.current) {
            renderCanvasNow(isFrozen ? fixedElapsedRef.current! : elapsedSecRef.current);
          }

          rafId = requestAnimationFrame(loop);
        };
        rafId = requestAnimationFrame(loop);
      })
      .catch(() => {
        if (!cancelled) setStatus('Engine failed to load');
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
      engineRef.current?.dispose();
      engineRef.current = null;
    };
  }, [fitView, loadSource, renderCanvasNow]);

  // Debounced live parsing when editing source text
  const editTimerRef = useRef<number | null>(null);
  const pendingEditRef = useRef<string | null>(null);

  const flushPendingEdit = useCallback(() => {
    if (editTimerRef.current) {
      window.clearTimeout(editTimerRef.current);
      editTimerRef.current = null;
    }
    const pending = pendingEditRef.current;
    if (pending !== null) {
      pendingEditRef.current = null;
      loadSource(pending, true);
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
      if (src !== null) loadSource(src, true);
    }, 180);
  };

  // Actions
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
    if (engineRef.current) {
      loadSource(ex.d2, false, ex.preset, ex.routing);
    } else {
      const nextForces = { ...FORCE_PRESETS[ex.preset].params };
      configRef.current = {
        ...configRef.current,
        preset: ex.preset,
        routing: ex.routing,
        forces: nextForces,
        classOverrides: {},
      };
      appliedTagsRef.current = emptyParsedBebouConfig();
      setPresetId(ex.preset);
      setRoutingMode(ex.routing);
      setForces(nextForces);
      setClassOverrides({});
    }
  };

  const changeTheme = (id: ThemeId) => {
    flushPendingEdit();
    urlThemeRef.current = null;
    setThemeId(id);
    syncConfigTagsToSource({ ...configRef.current, theme: id });
    dirtyRenderRef.current = true;
  };

  const changeSketchMode = (next: boolean) => {
    flushPendingEdit();
    setSketchMode(next);
    syncConfigTagsToSource({ ...configRef.current, sketch: next });
    dirtyRenderRef.current = true;
  };

  const changeShowGrid = (next: boolean) => {
    flushPendingEdit();
    setShowGrid(next);
    syncConfigTagsToSource({ ...configRef.current, grid: next });
    dirtyRenderRef.current = true;
  };

  const changeShowLabels = (next: boolean) => {
    flushPendingEdit();
    setShowLabels(next);
    syncConfigTagsToSource({ ...configRef.current, labels: next });
    dirtyRenderRef.current = true;
  };

  const changeShowLegend = (next: boolean) => {
    flushPendingEdit();
    setShowLegend(next);
    syncConfigTagsToSource({ ...configRef.current, legend: next });
    dirtyRenderRef.current = true;
  };

  const changeAnimateEdges = (next: boolean) => {
    flushPendingEdit();
    setAnimateEdges(next);
    syncConfigTagsToSource({ ...configRef.current, animate: next });
    dirtyRenderRef.current = true;
  };

  const setClassColor = (clsKey: string, color: string) => {
    flushPendingEdit();
    const nextOverrides = { ...configRef.current.classOverrides, [clsKey]: color };
    setClassOverrides(nextOverrides);
    syncConfigTagsToSource({ ...configRef.current, classOverrides: nextOverrides });
    dirtyRenderRef.current = true;
  };

  const resetClassColor = (clsKey: string) => {
    flushPendingEdit();
    if (!(clsKey in configRef.current.classOverrides)) return;
    const nextOverrides = { ...configRef.current.classOverrides };
    delete nextOverrides[clsKey];
    setClassOverrides(nextOverrides);
    syncConfigTagsToSource({ ...configRef.current, classOverrides: nextOverrides });
    dirtyRenderRef.current = true;
  };

  const resetAllClassColors = () => {
    flushPendingEdit();
    setClassOverrides({});
    syncConfigTagsToSource({ ...configRef.current, classOverrides: {} });
    dirtyRenderRef.current = true;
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
    const pr = FORCE_PRESETS[id];
    const nextForces = { ...pr.params };
    const nextConfig: BebouDiagramConfig = {
      ...configRef.current,
      preset: id,
      forces: nextForces,
    };
    setPresetId(id);
    setForces(nextForces);
    syncConfigTagsToSource(nextConfig);
    const engine = engineRef.current;
    if (!engine) return;
    engine.setPreset(id);
    engine.setRoutingMode(nextConfig.routing);
    geomRef.current = engine.snapshot();
    countPinned(geomRef.current);
    userCameraMovedRef.current = false;
    autoFitFramesRef.current = 0;
    fitView();
  };

  const updateForce = <K extends keyof ForceParams>(key: K, value: ForceParams[K]) => {
    flushPendingEdit();
    const next: ForceParams = { ...configRef.current.forces, [key]: value };
    if (key === 'flowBias' && (value as number) > 0 && next.flowAxis === 0) {
      next.flowAxis = 1;
    }
    if (key === 'flowAxis' && (value as number) !== 0 && next.flowBias < 0.08) {
      next.flowBias = 0.36;
    }
    setForces(next);
    syncConfigTagsToSource({ ...configRef.current, forces: next });
    const engine = engineRef.current;
    if (engine) {
      engine.setForces(next);
      if (key === 'flowAxis') {
        geomRef.current = engine.snapshot();
        userCameraMovedRef.current = false;
        autoFitFramesRef.current = 0;
        fitView();
      }
    }
    dirtyRenderRef.current = true;
  };

  const changeRouting = (mode: RoutingMode) => {
    flushPendingEdit();
    setRoutingMode(mode);
    syncConfigTagsToSource({ ...configRef.current, routing: mode });
    const engine = engineRef.current;
    if (!engine) return;
    engine.setRoutingMode(mode);
    geomRef.current = engine.snapshot();
    dirtyRenderRef.current = true;
  };

  const changeCardStyle = (style: NodeCardStyle) => {
    flushPendingEdit();
    setCardStyle(style);
    syncConfigTagsToSource({ ...configRef.current, card: style });
    const engine = engineRef.current;
    if (!engine) return;
    engine.setCardStyle(style);
    syncNodeSizesToEngine(
      engine,
      metaRef.current,
      style,
      configRef.current.sketch,
      canvasRef.current?.getContext('2d') ?? null
    );
    geomRef.current = engine.snapshot();
    dirtyRenderRef.current = true;
  };

  const handleScramble = () => {
    const engine = engineRef.current;
    if (!engine) return;
    flushPendingEdit();
    const syntax = metaRef.current.syntax === 'mermaid' ? 'mermaid' : 'd2';
    engine.unpinAll();
    engine.scramble((Date.now() & 0xffffffff) >>> 0);
    geomRef.current = engine.snapshot();
    setPinnedCount(0);
    setPinnedIds(new Set());
    const prev = d2TextRef.current;
    const next = stripBebouPosTags(prev, syntax);
    if (next !== prev) {
      d2TextRef.current = next;
      setD2Text(next);
      setLoadedSource(next);
    }
    userCameraMovedRef.current = false;
    autoFitFramesRef.current = 45;
    fitView();
  };

  const handleUnpinAll = () => {
    const engine = engineRef.current;
    if (!engine) return;
    flushPendingEdit();
    const syntax = metaRef.current.syntax === 'mermaid' ? 'mermaid' : 'd2';
    engine.unpinAll();
    geomRef.current = engine.snapshot();
    setPinnedCount(0);
    setPinnedIds(new Set());
    const prev = d2TextRef.current;
    const next = stripBebouPosTags(prev, syntax);
    if (next !== prev) {
      d2TextRef.current = next;
      setD2Text(next);
      setLoadedSource(next);
    }
    dirtyRenderRef.current = true;
  };

  const handleRebindStalePin = (staleId: string, targetId: string) => {
    flushPendingEdit();
    const current = d2TextRef.current;
    const syntax = metaRef.current.syntax === 'mermaid' ? 'mermaid' : detectDiagramSyntax(current);
    const nextSource = rebindBebouPosTag(current, staleId, targetId, syntax);
    if (nextSource === current) return;
    const matched = EXAMPLES.find((e) => e.d2 === nextSource);
    setExampleId(matched ? matched.id : '');
    d2TextRef.current = nextSource;
    setD2Text(nextSource);
    loadSource(nextSource, true);
  };

  const handleRemoveStalePin = (staleId: string) => {
    flushPendingEdit();
    const current = d2TextRef.current;
    const syntax = metaRef.current.syntax === 'mermaid' ? 'mermaid' : detectDiagramSyntax(current);
    const nextSource = removeBebouPosTags(current, [staleId], syntax);
    if (nextSource === current) return;
    const matched = EXAMPLES.find((e) => e.d2 === nextSource);
    setExampleId(matched ? matched.id : '');
    d2TextRef.current = nextSource;
    setD2Text(nextSource);
    setLoadedSource(nextSource);
  };

  const handleRemoveAllStalePins = () => {
    flushPendingEdit();
    if (stalePins.length === 0) return;
    const current = d2TextRef.current;
    const syntax = metaRef.current.syntax === 'mermaid' ? 'mermaid' : detectDiagramSyntax(current);
    const nextSource = removeBebouPosTags(
      current,
      stalePins.map((p) => p.id),
      syntax
    );
    if (nextSource === current) return;
    const matched = EXAMPLES.find((e) => e.d2 === nextSource);
    setExampleId(matched ? matched.id : '');
    d2TextRef.current = nextSource;
    setD2Text(nextSource);
    setLoadedSource(nextSource);
  };

  // Pointer & Wheel Interaction (pan, zoom, live node drag + reflow, group drag, double-click pin)
  const screenToWorld = (sx: number, sy: number): [number, number] => {
    const cam = camRef.current;
    const { w, h } = sizeRef.current;
    return [(sx - w * 0.5) / cam.zoom + cam.x, (sy - h * 0.5) / cam.zoom + cam.y];
  };

  const hitTest = (wx: number, wy: number): { kind: 'node'; idx: number } | { kind: 'group'; gidx: number } | null => {
    const geom = geomRef.current;
    if (!geom) return null;
    const n = Math.floor(geom.nodes.length / 5);
    for (let i = n - 1; i >= 0; i--) {
      const b = i * 5;
      const x = geom.nodes[b];
      const y = geom.nodes[b + 1];
      const hw = geom.nodes[b + 2] * 0.5;
      const hh = geom.nodes[b + 3] * 0.5;
      if (wx >= x - hw && wx <= x + hw && wy >= y - hh && wy <= y + hh) {
        return { kind: 'node', idx: i };
      }
    }
    const g = Math.floor(geom.groups.length / 5);
    for (let gi = 0; gi < g; gi++) {
      const b = gi * 5;
      const minX = geom.groups[b];
      const minY = geom.groups[b + 1];
      const maxX = geom.groups[b + 2];
      if (wx >= minX && wx <= maxX && wy >= minY - 10 && wy <= minY + 34) {
        return { kind: 'group', gidx: gi };
      }
    }
    return null;
  };

  const onPointerDown = (e: React.PointerEvent<HTMLCanvasElement>) => {
    const canvas = canvasRef.current;
    const engine = engineRef.current;
    if (!canvas || !engine) return;
    flushPendingEdit();
    const rect = canvas.getBoundingClientRect();
    const sx = e.clientX - rect.left;
    const sy = e.clientY - rect.top;
    const [wx, wy] = screenToWorld(sx, sy);
    const hit = hitTest(wx, wy);

    canvas.setPointerCapture(e.pointerId);
    canvas.classList.add('dragging');

    if (hit?.kind === 'node') {
      const b = hit.idx * 5;
      const nx = geomRef.current!.nodes[b];
      const ny = geomRef.current!.nodes[b + 1];
      const wasPinned = geomRef.current!.nodes[b + 4] > 0.5;
      engine.beginDragNode(hit.idx);
      dragRef.current = { kind: 'node', idx: hit.idx, ox: nx - wx, oy: ny - wy, moved: false, wasPinned };
    } else if (hit?.kind === 'group') {
      const pinnedBefore = geomRef.current
        ? collectPinnedPositions(metaRef.current, geomRef.current)
        : [];
      engine.beginDragGroup(hit.gidx);
      dragRef.current = {
        kind: 'group',
        gidx: hit.gidx,
        lastWx: wx,
        lastWy: wy,
        moved: false,
        pinnedBefore,
      };
    } else {
      dragRef.current = {
        kind: 'pan',
        startX: sx,
        startY: sy,
        camX: camRef.current.x,
        camY: camRef.current.y,
      };
    }
  };

  const onPointerMove = (e: React.PointerEvent<HTMLCanvasElement>) => {
    const canvas = canvasRef.current;
    const engine = engineRef.current;
    if (!canvas || !engine) return;
    const rect = canvas.getBoundingClientRect();
    const sx = e.clientX - rect.left;
    const sy = e.clientY - rect.top;
    const [wx, wy] = screenToWorld(sx, sy);
    const drag = dragRef.current;

    if (!drag) {
      const hit = hitTest(wx, wy);
      const nextHoverNode = hit?.kind === 'node' ? hit.idx : -1;
      const nextHoverGroup = hit?.kind === 'group' ? hit.gidx : -1;
      if (nextHoverNode !== hoverNodeRef.current || nextHoverGroup !== hoverGroupRef.current) {
        hoverNodeRef.current = nextHoverNode;
        hoverGroupRef.current = nextHoverGroup;
        dirtyRenderRef.current = true;
      }
      canvas.style.cursor = hit ? 'pointer' : 'grab';
      return;
    }

    if (drag.kind === 'node') {
      drag.moved = true;
      engine.moveNode(drag.idx, wx + drag.ox, wy + drag.oy);
      dirtyRenderRef.current = true;
    } else if (drag.kind === 'group') {
      drag.moved = true;
      engine.moveGroupDelta(drag.gidx, wx - drag.lastWx, wy - drag.lastWy);
      drag.lastWx = wx;
      drag.lastWy = wy;
      dirtyRenderRef.current = true;
    } else {
      if (Math.hypot(sx - drag.startX, sy - drag.startY) > 2) {
        userCameraMovedRef.current = true;
        autoFitFramesRef.current = 0;
      }
      camRef.current.x = drag.camX - (sx - drag.startX) / camRef.current.zoom;
      camRef.current.y = drag.camY - (sy - drag.startY) / camRef.current.zoom;
      dirtyRenderRef.current = true;
    }
  };

  const endDrag = (e: React.PointerEvent<HTMLCanvasElement>) => {
    const drag = dragRef.current;
    const engine = engineRef.current;
    if (!drag || !engine) return;
    if (drag.kind === 'node') {
      // Shift-release pins node at drop point; already-pinned nodes stay pinned at their new drop point
      const keepPinned = drag.wasPinned || e.shiftKey;
      engine.endDragNode(drag.idx, keepPinned);
      const snap = engine.snapshot();
      geomRef.current = snap;
      countPinned(snap);
      if (keepPinned && (drag.moved || !drag.wasPinned)) {
        syncPinnedTagsToSource(snap);
      }
    } else if (drag.kind === 'group') {
      engine.endDragGroup(drag.gidx);
      const snap = engine.snapshot();
      geomRef.current = snap;
      if (drag.moved && drag.pinnedBefore.length > 0) {
        const pinnedAfter = collectPinnedPositions(metaRef.current, snap);
        const changed =
          pinnedAfter.length !== drag.pinnedBefore.length ||
          pinnedAfter.some((p, i) => {
            const prev = drag.pinnedBefore[i];
            return (
              p.id !== prev.id ||
              Math.abs(p.x - prev.x) > 0.01 ||
              Math.abs(p.y - prev.y) > 0.01
            );
          });
        if (changed) {
          syncPinnedTagsToSource(snap);
        }
      }
    }
    dragRef.current = null;
    dirtyRenderRef.current = true;
    canvasRef.current?.classList.remove('dragging');
  };

  const onDoubleClick = (e: React.MouseEvent<HTMLCanvasElement>) => {
    const canvas = canvasRef.current;
    const engine = engineRef.current;
    if (!canvas || !engine) return;
    flushPendingEdit();
    const rect = canvas.getBoundingClientRect();
    const [wx, wy] = screenToWorld(e.clientX - rect.left, e.clientY - rect.top);
    const hit = hitTest(wx, wy);
    if (hit?.kind === 'node') {
      engine.togglePin(hit.idx);
      const snap = engine.snapshot();
      geomRef.current = snap;
      countPinned(snap);
      syncPinnedTagsToSource(snap);
      dirtyRenderRef.current = true;
    }
  };

  const onWheel = (e: React.WheelEvent<HTMLCanvasElement>) => {
    const canvas = canvasRef.current;
    if (!canvas) return;
    const rect = canvas.getBoundingClientRect();
    const sx = e.clientX - rect.left;
    const sy = e.clientY - rect.top;
    const [bx, by] = screenToWorld(sx, sy);
    const factor = e.deltaY < 0 ? 1.1 : 0.91;
    camRef.current.zoom = Math.max(0.15, Math.min(2.6, camRef.current.zoom * factor));
    const [ax, ay] = screenToWorld(sx, sy);
    camRef.current.x += bx - ax;
    camRef.current.y += by - ay;
    userCameraMovedRef.current = true;
    autoFitFramesRef.current = 0;
    dirtyRenderRef.current = true;
    setZoomPct(Math.round(camRef.current.zoom * 100));
  };

  const adjustZoom = (mult: number) => {
    camRef.current.zoom = Math.max(0.15, Math.min(2.6, camRef.current.zoom * mult));
    userCameraMovedRef.current = true;
    autoFitFramesRef.current = 0;
    dirtyRenderRef.current = true;
    setZoomPct(Math.round(camRef.current.zoom * 100));
  };

  const shortcutHandlersRef = useRef({
    relayout: handleScramble,
    fit: () => fitView(),
    unpin: handleUnpinAll,
    toggleSketch: () => changeSketchMode(!configRef.current.sketch),
    zoomIn: () => adjustZoom(1.18),
    zoomOut: () => adjustZoom(1 / 1.18),
  });
  shortcutHandlersRef.current = {
    relayout: handleScramble,
    fit: () => fitView(),
    unpin: handleUnpinAll,
    toggleSketch: () => changeSketchMode(!configRef.current.sketch),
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

  const currentRenderOpts = () => ({
    ...renderOptsRef.current,
    hoverNode: -1,
    hoverGroup: -1,
    elapsedSec: 0,
  });

  const handleExport = (fmt: 'png' | 'svg' | 'pdf') => {
    const engine = engineRef.current;
    const geom = geomRef.current;
    if (!engine || !geom) return;
    const bounds = engine.bounds();
    const base = `diagrams-${exampleId}-${themeId}${sketchMode ? '-sketch' : ''}`;
    if (fmt === 'png') exportDiagramPNG(`${base}.png`, metaRef.current, geom, bounds, currentRenderOpts());
    else if (fmt === 'svg') exportDiagramSVG(`${base}.svg`, metaRef.current, geom, bounds, currentRenderOpts());
    else exportDiagramPDF(`${base}.pdf`, metaRef.current, geom, bounds, currentRenderOpts());
  };

  const hasCustomClassColor = classPalette.entries.some((e) => e.isCustom);
  const themeSwatches = useMemo(() => getThemeSwatches(themeId), [themeId]);
  const activePickerEntry = openPicker
    ? classPalette.entries.find((e) => e.cls === openPicker.cls) ?? null
    : null;
  const syntaxLabel = metaState.syntax === 'mermaid' ? 'Mermaid' : 'D2';
  const stalePins = useMemo(() => {
    if (!loadedSource) return [];
    const syntax = metaState.syntax === 'mermaid' ? 'mermaid' : detectDiagramSyntax(loadedSource);
    return findStaleBebouPosTags(
      loadedSource,
      metaState.nodes.map((n) => n.id),
      syntax
    );
  }, [loadedSource, metaState]);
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
            <section className="sec">
              <div className="sec-title">
                <span>Theme</span>
              </div>
              <div className="grid-2">
                {THEME_LIST.map((th) => (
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

            {classPalette.entries.length > 0 && (
              <section className="sec">
                <div className="sec-title">
                  <span>Classes ({classPalette.entries.length})</span>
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
                  {classPalette.entries.map((entry) => (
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

            <section className="sec">
              <div className="sec-title">
                <span>Force presets</span>
              </div>
              {PRESET_LIST.map((pr) => (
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

            <section className="sec">
              <div className="sec-title">
                <span>Engine tuning</span>
                {pinnedCount > 0 && (
                  <button type="button" className="btn" style={{ padding: '2px 7px', fontSize: 11 }} onClick={handleUnpinAll}>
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

      {openPicker && activePickerEntry && (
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
                    color: pickReadableTextColor(sw.hex),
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
