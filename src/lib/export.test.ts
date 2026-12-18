import { describe, expect, it } from 'vitest';
import { EXAMPLES } from './examples';
import { buildPdfBytes, buildSvgString } from './export';
import { getIconSvgBody, getOfficialIcon, isOfficialIcon, normalizeIconKey } from './icons';
import { OFFICIAL_ICONS } from './officialIcons';
import {
  THEME_SWATCHES,
  buildClassPalette,
  computeLegendData,
  contrastRatio,
  formatClassLabel,
  getThemeSwatches,
  perceptualColorDistance,
  semanticColor,
} from './semantics';
import { sketchEdgePaths, sketchHachurePaths, sketchRoundedRectPath } from './sketch';
import { THEME_LIST, THEMES } from './themes';
import type { FrameGeometry, GraphMetadata, RenderOptions } from './types';

describe('icon normalization & official multi-color SVGs', () => {
  it('resolves shorthand and Terrastruct cloud URLs', () => {
    expect(normalizeIconKey('aws/alb')).toBe('aws/alb');
    expect(normalizeIconKey('gcp/bigquery')).toBe('gcp/bigquery');
    expect(normalizeIconKey('azure/entra')).toBe('azure/entra');
    expect(normalizeIconKey('k8s/pod')).toBe('k8s/pod');
    expect(normalizeIconKey('https://icons.terrastruct.com/aws/Database/Amazon-RDS.svg')).toBe('aws/rds');
    expect(normalizeIconKey('https://icons.terrastruct.com/gcp/Products%20and%20services/BigQuery.svg')).toBe('gcp/bigquery');
    expect(normalizeIconKey('https://icons.terrastruct.com/azure/Security/Key-Vault.svg')).toBe('azure/keyvault');
    expect(getIconSvgBody('ml/attn', '#7C3AED')).toContain('#7C3AED');
    expect(getIconSvgBody('uml/component', '#4338CA')).toContain('#4338CA');
    expect(getIconSvgBody('uml/deployment', '#4338CA')).toContain('#4338CA');
  });

  it('includes bundled official multi-color icons with unique namespaced IDs', () => {
    const requiredKeys = [
      'azure/entra',
      'azure/aks',
      'azure/keyvault',
      'azure/sentinel',
      'aws/cloudfront',
      'aws/alb',
      'gcp/gke',
      'k8s/pod',
    ];
    for (const key of requiredKeys) {
      expect(isOfficialIcon(key)).toBe(true);
      const ico = getOfficialIcon(key);
      expect(ico).not.toBeNull();
      expect(ico!.viewBox.length).toBeGreaterThan(0);
      expect(ico!.fullSvg).toContain('xmlns="http://www.w3.org/2000/svg"');
    }

    // Verify zero ID collisions across all official icons
    const seenIds = new Set<string>();
    for (const [key, ico] of Object.entries(OFFICIAL_ICONS)) {
      const idMatches = ico.inner.matchAll(/\bid="([^"]+)"/g);
      for (const m of idMatches) {
        const id = m[1];
        expect(id.startsWith('ico_')).toBe(true);
        expect(seenIds.has(id), `Duplicate SVG id "${id}" in ${key}`).toBe(false);
        seenIds.add(id);
      }
    }
    expect(seenIds.size).toBeGreaterThan(0);
  });
});

describe('sketch determinism', () => {
  it('produces identical paths for identical seeds', () => {
    const a = sketchRoundedRectPath(10, 20, 160, 54, 12, 'node:api');
    const b = sketchRoundedRectPath(10, 20, 160, 54, 12, 'node:api');
    expect(a).toEqual(b);

    const e1 = sketchEdgePaths(true, [[0, 0], [50, 0], [50, 80]], 'edge:0');
    const e2 = sketchEdgePaths(true, [[0, 0], [50, 0], [50, 80]], 'edge:0');
    expect(e1).toEqual(e2);

    const h1 = sketchHachurePaths(0, 0, 160, 54, 'hach:api', 10, 42);
    const h2 = sketchHachurePaths(0, 0, 160, 54, 'hach:api', 10, 42);
    expect(h1).toEqual(h2);
    expect(h1).toContain('M');
  });
});

describe('dynamic class labels, user color overrides, and high class counts', () => {
  it('formats dynamic class labels directly from class names used in code', () => {
    expect(formatClassLabel('network')).toBe('Network');
    expect(formatClassLabel('causal-mask')).toBe('Causal Mask');
    expect(formatClassLabel('kv_memory')).toBe('KV Memory');
    expect(formatClassLabel('rpc')).toBe('RPC');
    expect(formatClassLabel('gRPC')).toBe('gRPC');
    expect(formatClassLabel('async-event')).toBe('Async Event');
    expect(formatClassLabel('billingTier2')).toBe('Billing Tier2');
    expect(formatClassLabel('delivery_sms')).toBe('Delivery SMS');
    expect(formatClassLabel('lock_tx')).toBe('Lock TX');
  });

  it('honors D2/Mermaid classDefs and user UI color overrides with highest priority', () => {
    const meta: GraphMetadata = {
      nodes: [
        { id: 'a', label: 'A', icon: '', shape: 'rectangle', cls: 'anchor' },
        { id: 'b', label: 'B', icon: '', shape: 'rectangle', cls: '' },
      ],
      groups: [],
      edges: [
        { from: 0, to: 1, label: 'Skip', bidirectional: false, undirected: false, dashed: true, cls: 'residual' },
        { from: 1, to: 0, label: 'Pay', bidirectional: false, undirected: false, dashed: false, cls: 'payment' },
      ],
      classes: [{ name: 'residual', label: 'Residual Skip', stroke: '#7C3AED' }],
      warnings: [],
    };

    const base = buildClassPalette(meta, THEMES.swiss);
    expect(base.labelByKey['residual']).toBe('Residual Skip');
    expect(base.labelByKey['payment']).toBe('Payment');
    expect(base.colorByKey['residual']).toBe('#7C3AED');

    const overridden = buildClassPalette(meta, THEMES.swiss, {
      payment: '#E11D48',
      anchor: '#1D4ED8',
    });
    expect(overridden.colorByKey['payment']).toBe('#E11D48');
    expect(overridden.colorByKey['anchor']).toBe('#1D4ED8');
    const paymentEntry = overridden.entries.find((e) => e.cls === 'payment');
    expect(paymentEntry?.isCustom).toBe(true);

    // Theme-adaptive swatch slot overrides adapt harmoniously across themes
    const paperSlot = buildClassPalette(meta, THEMES.paper, { payment: 'palette:11' });
    const darkSlot = buildClassPalette(meta, THEMES.darkops, { payment: 'palette:11' });
    expect(paperSlot.colorByKey['payment']).toBe(THEME_SWATCHES.paper[11].hex);
    expect(darkSlot.colorByKey['payment']).toBe(THEME_SWATCHES.darkops[11].hex);
  });

  it('provides a curated 15-color harmonious high-contrast swatch palette for every theme', () => {
    for (const theme of THEME_LIST) {
      const swatches = getThemeSwatches(theme.id);
      expect(swatches.length).toBe(15);
      const uniqueHexes = new Set(swatches.map((s) => s.hex.toUpperCase()));
      expect(uniqueHexes.size, `[${theme.id}] duplicate swatch hex`).toBe(15);
      for (const sw of swatches) {
        const cr = contrastRatio(sw.hex, theme.labelBg);
        expect(
          cr,
          `[${theme.id}] Low contrast (${cr.toFixed(2)}) for swatch ${sw.name} (${sw.hex}) on ${theme.labelBg}`
        ).toBeGreaterThanOrEqual(4.0);
      }
    }
  });

  it('supports high number of classes (24+) with unique high-contrast colors across every theme and clean SVG export', () => {
    const classCount = 24;
    const nodes = Array.from({ length: classCount + 1 }, (_, i) => ({
      id: `n${i}`,
      label: `Node ${i}`,
      icon: '',
      shape: 'rectangle',
      cls: i === 0 ? 'anchor' : '',
    }));
    const edges = Array.from({ length: classCount }, (_, i) => ({
      from: 0,
      to: i + 1,
      label: `Flow ${i + 1}`,
      bidirectional: false,
      undirected: false,
      dashed: i % 3 === 0,
      cls: `flow_tier_${i + 1}`,
    }));
    const meta: GraphMetadata = { nodes, groups: [], edges, warnings: [] };

    for (const theme of THEME_LIST) {
      const palette = buildClassPalette(meta, theme);
      const flowEntries = palette.entries.filter((e) => e.kind === 'flow');
      expect(flowEntries).toHaveLength(classCount);

      const uniqueHexes = new Set(flowEntries.map((e) => e.color.toUpperCase()));
      expect(
        uniqueHexes.size,
        `[${theme.id}] Expected ${classCount} unique colors, got ${uniqueHexes.size}`
      ).toBe(classCount);

      for (const entry of flowEntries) {
        const crLabel = contrastRatio(entry.color, theme.labelBg);
        expect(
          crLabel,
          `[${theme.id}] Low contrast (${crLabel.toFixed(2)}) for ${entry.cls} (${entry.color}) on ${theme.labelBg}`
        ).toBeGreaterThanOrEqual(4.0);
      }

      // Every pair of classes in a 24-class diagram must remain perceptually separated in OKLab
      for (let i = 0; i < flowEntries.length; i++) {
        for (let j = i + 1; j < flowEntries.length; j++) {
          const dist = perceptualColorDistance(flowEntries[i].color, flowEntries[j].color);
          expect(
            dist,
            `[${theme.id}] OKLab colors too close (${dist.toFixed(1)}): ${flowEntries[i].cls} (${flowEntries[i].color}) vs ${flowEntries[j].cls} (${flowEntries[j].color})`
          ).toBeGreaterThanOrEqual(7.0);
        }
      }
    }

    // Verify SVG export legend renders all 24 dynamic classes cleanly across wrapped rows
    const geom: FrameGeometry = {
      nodes: new Float32Array(
        nodes.flatMap((_, i) => [i * 20, (i % 4) * 80, 150, 54, 0])
      ),
      groups: new Float32Array([]),
      edgesMeta: new Float32Array(
        edges.flatMap((_, i) => [0, i * 2, 2, 0, 0, 100])
      ),
      edgesPoints: new Float32Array(
        edges.flatMap((_, i) => [0, 0, 100, i * 10])
      ),
      labels: new Float32Array(
        edges.flatMap((_, i) => [i, 50, i * 10, 64, 20, 50, i * 10])
      ),
    };
    const svg = buildSvgString(meta, geom, [-100, -100, 500, 300], {
      themeId: 'swiss',
      cardStyle: 0,
      showGrid: true,
      showLabels: true,
      showLegend: true,
      animateEdges: false,
      sketchMode: false,
      hoverNode: -1,
      hoverGroup: -1,
      elapsedSec: 0,
    });
    expect(svg).toContain('class="topo-legend"');
    for (let i = 1; i <= classCount; i++) {
      expect(svg).toContain(`Flow Tier ${i}`);
    }
    const legendHeightMatch = svg.match(/<g class="topo-legend"><rect[^>]*\sheight="([\d.]+)"/);
    expect(legendHeightMatch).not.toBeNull();
    expect(Number(legendHeightMatch![1])).toBeGreaterThan(80);
  });
});

describe('SVG and PDF export', () => {
  const meta: GraphMetadata = {
    nodes: [
      { id: 'a', label: 'Ingress', icon: 'k8s/ingress', shape: 'rectangle', cls: 'anchor' },
      { id: 'b', label: 'Aurora DB', icon: 'aws/rds', shape: 'cylinder', cls: '' },
    ],
    groups: [{ id: 'vpc', label: 'AWS VPC', cls: '', dashed: false, depth: 0 }],
    edges: [
      { from: 0, to: 1, label: 'SQL :5432', bidirectional: false, undirected: false, dashed: false, cls: 'data' },
      { from: 1, to: 0, label: 'Health', bidirectional: false, undirected: false, dashed: true, cls: 'network' },
    ],
    warnings: [],
  };
  const geom: FrameGeometry = {
    nodes: new Float32Array([0, 0, 160, 54, 0, 260, 0, 160, 54, 0]),
    groups: new Float32Array([-110, -70, 370, 60, 0]),
    edgesMeta: new Float32Array([0, 0, 2, Math.PI, 0, 100, 0, 2, 2, 0, Math.PI, 100]),
    edgesPoints: new Float32Array([80, 0, 180, 0, 180, 12, 80, 12]),
    labels: new Float32Array([0, 130, 0, 76, 20, 130, 0]),
  };
  const opts: RenderOptions = {
    themeId: 'swiss',
    cardStyle: 0,
    showGrid: true,
    showLabels: true,
    showLegend: true,
    animateEdges: true,
    sketchMode: false,
    hoverNode: -1,
    hoverGroup: -1,
    elapsedSec: 0,
  };

  it('emits dynamic class colors, official icons, user overrides, and dynamic legend in SVG', () => {
    const palette = buildClassPalette(meta, THEMES.swiss);
    const svg = buildSvgString(meta, geom, [-150, -100, 410, 100], opts);
    expect(svg).toContain('<svg ');
    expect(svg).toContain('Ingress');
    expect(svg).toContain('SQL :5432');
    expect(svg).toContain('AWS VPC');
    expect(svg).toContain(palette.colorByKey['data']);
    expect(svg).toContain(palette.colorByKey['network']);
    // Official multi-color icon embedded
    expect(svg).toContain(OFFICIAL_ICONS['aws/rds'].viewBox);
    // Dynamic legend matches class names in code
    expect(svg).toContain('class="topo-legend"');
    expect(svg).toContain('Direct');
    expect(svg).toContain('Dashed');
    expect(svg).toContain('>Data</text>');
    expect(svg).toContain('>Network</text>');
    expect(svg).toContain('>Anchor</text>');

    // User override propagates to SVG edges & legend
    const customSvg = buildSvgString(meta, geom, [-150, -100, 410, 100], {
      ...opts,
      classOverrides: { data: '#9333EA' },
    });
    expect(customSvg).toContain('#9333EA');

    const noLegendSvg = buildSvgString(meta, geom, [-150, -100, 410, 100], { ...opts, showLegend: false });
    expect(noLegendSvg).not.toContain('class="topo-legend"');
  });

  it('renders UML Class compartments, UML Deployment 3D bevel, and UML markers in SVG', () => {
    const umlMeta: GraphMetadata = {
      syntax: 'mermaid',
      nodes: [
        {
          id: 'PaymentGateway',
          label: 'PaymentGateway',
          icon: '',
          shape: 'class',
          stereotype: 'interface',
          fields: [],
          methods: ['+charge(amount: Money) Receipt'],
          cls: '',
        },
        {
          id: 'StripeGateway',
          label: 'StripeGateway',
          icon: '',
          shape: 'class',
          stereotype: '',
          fields: ['-apiKey: string'],
          methods: ['+charge(amount: Money) Receipt'],
          cls: '',
        },
      ],
      groups: [
        {
          id: 'node1',
          label: 'Worker Node',
          shape: 'deployment',
          stereotype: 'device',
          cls: '',
          dashed: false,
          depth: 0,
        },
      ],
      edges: [
        {
          from: 1,
          to: 0,
          label: 'implements',
          bidirectional: false,
          undirected: false,
          dashed: true,
          startMarker: 'none',
          endMarker: 'hollow-triangle',
          cls: 'realization',
        },
      ],
      warnings: [],
    };
    const umlGeom: FrameGeometry = {
      nodes: new Float32Array([0, 0, 220, 80, 0, 300, 0, 220, 96, 0]),
      groups: new Float32Array([-140, -90, 440, 80, 0]),
      edgesMeta: new Float32Array([0, 0, 2, Math.PI, 0, 80]),
      edgesPoints: new Float32Array([190, 0, 110, 0]),
      labels: new Float32Array([0, 150, 0, 84, 20, 150, 0]),
    };
    const umlSvg = buildSvgString(umlMeta, umlGeom, [-160, -110, 460, 110], opts);
    expect(umlSvg).toContain('«interface»');
    expect(umlSvg).toContain('-apiKey: string');
    expect(umlSvg).toContain('+charge(amount: Money) Receipt');
    expect(umlSvg).toContain('«DEVICE» WORKER NODE');
    expect(umlSvg).toContain('>Realization</text>');
    // Hollow triangle polygon marker
    expect(umlSvg).toContain('points="1,0 -10.2,-5.6 -10.2,5.6"');
  });

  it('keeps active theme neutral background & grid in Sketch mode while emitting hachure strokes', () => {
    const sketchSvg = buildSvgString(meta, geom, [-150, -100, 410, 100], { ...opts, sketchMode: true });
    expect(sketchSvg).toContain(THEMES.swiss.canvasBg);
    expect(sketchSvg).toContain('id="topo-grid"');
    expect(sketchSvg).not.toContain('#FAF7F0');
    expect(sketchSvg).toContain('Virgil');
    expect(sketchSvg).toContain('<path d="M');
    expect((sketchSvg.match(/<path d="M/g) ?? []).length).toBeGreaterThan(8);
  });

  it('produces a valid PDF header and trailer', () => {
    const dummyJpeg = new Uint8Array([0xff, 0xd8, 0xff, 0xd9]);
    const pdf = buildPdfBytes(dummyJpeg, 100, 100, 400, 300);
    const text = new TextDecoder().decode(pdf);
    expect(text.startsWith('%PDF-1.4')).toBe(true);
    expect(text.endsWith('%%EOF')).toBe(true);
  });

  it('expands narrow-diagram exports to >= 340px so legend rows wrap cleanly inside box', () => {
    const narrowSvg = buildSvgString(meta, geom, [-80, -60, 80, 60], opts);
    const widthMatch = narrowSvg.match(/<svg[^>]*width="(\d+)"/);
    expect(widthMatch).not.toBeNull();
    expect(Number(widthMatch![1])).toBeGreaterThanOrEqual(340);
    expect(narrowSvg).toContain('class="topo-legend"');
    const legendRect = narrowSvg.match(/<g class="topo-legend"><rect[^>]*\swidth="([\d.]+)"/);
    expect(legendRect).not.toBeNull();
    expect(Number(legendRect![1])).toBeGreaterThanOrEqual(308);
  });

  it('renders multi-line \\n node and edge labels as separate SVG text lines and handles muted/anchor semanticColor', () => {
    expect(semanticColor('muted', '', THEMES.swiss)).toBe(THEMES.swiss.nodeSub);
    expect(semanticColor('anchor', '', THEMES.swiss)).toBe('');
    expect(semanticColor('anchor', THEMES.swiss.edgeColor, THEMES.swiss)).toBe(THEMES.swiss.edgeColor);

    const mlMeta: GraphMetadata = {
      nodes: [
        { id: 'n1', label: 'Edge Gateway\nLine Two', icon: 'k8s/ingress', shape: 'rectangle', cls: 'anchor' },
        { id: 'n2', label: 'Archive\nBucket', icon: 'aws/s3', shape: 'cylinder', cls: 'muted' },
      ],
      groups: [],
      edges: [
        { from: 0, to: 1, label: 'PutObject\nAsync', bidirectional: false, undirected: false, dashed: true, cls: 'muted' },
      ],
      warnings: [],
    };
    const mlGeom: FrameGeometry = {
      nodes: new Float32Array([0, 0, 180, 69, 0, 260, 0, 160, 69, 0]),
      groups: new Float32Array([]),
      edgesMeta: new Float32Array([0, 0, 2, Math.PI, 0, 100]),
      edgesPoints: new Float32Array([90, 0, 180, 0]),
      labels: new Float32Array([0, 135, 0, 88, 34, 135, 0]),
    };
    const mlSvg = buildSvgString(mlMeta, mlGeom, [-120, -80, 380, 80], opts);
    expect(mlSvg).toContain('>Edge Gateway</text>');
    expect(mlSvg).toContain('>Line Two</text>');
    expect(mlSvg).toContain('>PutObject</text>');
    expect(mlSvg).toContain('>Async</text>');
    expect(mlSvg).toContain('opacity="0.65"');
  });

  it('includes D2, Mermaid, and UML Class/Component/Deployment examples with domain-aligned classes', () => {
    const ids = EXAMPLES.map((e) => e.id);
    expect(ids).toContain('transformer');
    expect(ids).toContain('mermaid-pipeline');
    expect(ids).toContain('uml-class');
    expect(ids).toContain('uml-component');
    expect(ids).toContain('uml-deployment');

    const transformer = EXAMPLES.find((e) => e.id === 'transformer')!;
    expect(transformer.d2).toContain('class: tensor');
    expect(transformer.d2).toContain('class: residual');
    expect(transformer.d2).toContain('class: kv-memory');
    expect(transformer.d2).toContain('class: causal-mask');
    expect(transformer.d2).not.toContain('class: auth');
    expect(transformer.d2).not.toContain('class: net');

    const legend = computeLegendData(
      {
        nodes: [
          { id: 'inputs', label: 'Input Tokens', icon: 'ml/tokens', shape: 'rectangle', cls: 'anchor' },
          { id: 'cross', label: 'Cross-Attention', icon: 'ml/attn', shape: 'rectangle', cls: 'kv-memory' },
          { id: 'mask', label: 'Masked Self-Attn', icon: 'ml/attn', shape: 'rectangle', cls: 'causal-mask' },
        ],
        groups: [],
        edges: [
          { from: 0, to: 1, label: 'Q', bidirectional: false, undirected: false, dashed: false, cls: 'tensor' },
          { from: 1, to: 2, label: 'Res', bidirectional: false, undirected: false, dashed: true, cls: 'residual' },
        ],
        warnings: [],
      },
      THEMES.swiss
    );
    expect(legend.colors.map((c) => c.label)).toEqual([
      'Tensor',
      'Residual',
      'KV Memory',
      'Causal Mask',
      'Anchor',
    ]);
  });
});
