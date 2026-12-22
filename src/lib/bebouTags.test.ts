import { describe, expect, it } from 'vitest';
import {
  DEFAULT_BEBOU_CONFIG,
  collectPinnedPositions,
  detectDiagramSyntax,
  emptyParsedBebouConfig,
  findStaleBebouPosTags,
  formatBebouPosTag,
  normalizeBebouColorValue,
  parseBebouConfig,
  parseBebouPosTag,
  parseBebouPosTags,
  parsedConfigFromLive,
  rebindBebouPosTag,
  removeBebouPosTags,
  resolveConfigFromTags,
  stripBebouPosTags,
  syncBebouConfigTags,
  syncBebouPosTags,
  syncLiveBebouPosTags,
  type BebouDiagramConfig,
} from './bebouTags';
import { FORCE_PRESETS } from './themes';
import type { FrameGeometry, GraphMetadata } from './types';

function makeDefaultConfig(overrides: Partial<BebouDiagramConfig> = {}): BebouDiagramConfig {
  const preset = overrides.preset ?? DEFAULT_BEBOU_CONFIG.preset;
  return {
    ...DEFAULT_BEBOU_CONFIG,
    preset,
    forces: { ...FORCE_PRESETS[preset].params },
    classOverrides: {},
    ...overrides,
  };
}

describe('@bebou pos tag parsing and formatting', () => {
  it('parses canonical and colon forms with dotted, spaced, and colon node ids', () => {
    expect(parseBebouPosTag(' @bebou pos aws.eks.api: 120,-45 ')).toEqual({
      id: 'aws.eks.api',
      x: 120,
      y: -45,
    });
    expect(parseBebouPosTag('@bebou:pos API Gateway.sub: 12.5, -33.25')).toEqual({
      id: 'API Gateway.sub',
      x: 12.5,
      y: -33.25,
    });
    expect(parseBebouPosTag('@bebou pos svc:v2: 0, 0')).toEqual({
      id: 'svc:v2',
      x: 0,
      y: 0,
    });
  });

  it('rejects non-pos @bebou tags, malformed numbers, hex/binary literals, and out-of-range coordinates', () => {
    expect(parseBebouPosTag('@bebou theme: blueprint')).toBeNull();
    expect(parseBebouPosTag('@beboupos cdn: 10,20')).toBeNull();
    expect(parseBebouPosTag('@bebou pos cdn: NaN,20')).toBeNull();
    expect(parseBebouPosTag('@bebou pos cdn: 0x10,20')).toBeNull();
    expect(parseBebouPosTag('@bebou pos cdn: 0b10,20')).toBeNull();
    expect(parseBebouPosTag('@bebou pos cdn: 10,20,30')).toBeNull();
    expect(parseBebouPosTag('@bebou pos cdn: 250000,20')).toBeNull();
    expect(parseBebouPosTag('@bebou pos : 10,20')).toBeNull();
  });

  it('formats rounded coordinates without negative zero for D2 and Mermaid', () => {
    expect(formatBebouPosTag('aws.alb', -0.2, 44.6, 'd2')).toBe('# @bebou pos aws.alb: 0,45');
    expect(formatBebouPosTag('api', -120.4, 33.7, 'mermaid')).toBe('%% @bebou pos api: -120,34');
    expect(formatBebouPosTag('bad\nid', 10, 20, 'd2')).toBeNull();
    expect(formatBebouPosTag('ok', Number.POSITIVE_INFINITY, 20, 'd2')).toBeNull();
  });
});

describe('@bebou pos comment sync round-trip', () => {
  const BASE_D2 = [
    '# Production topology',
    '# @bebou theme: swiss',
    'cdn: "CloudFront # @bebou pos cdn: 999,999"',
    'aws: AWS {',
    '  alb: ALB',
    '}',
    'cdn -> aws.alb: HTTPS',
  ].join('\n');

  it('adds, updates, removes, and restores the exact original D2 across drag/pin/unpin/re-layout', () => {
    // 1. Pin first node
    const pinnedOne = syncBebouPosTags(BASE_D2, [{ id: 'cdn', x: -240.3, y: 12.6 }], 'd2');
    expect(pinnedOne).toBe(`${BASE_D2}\n\n# @bebou pos cdn: -240,13`);

    // 2. Pin second node (appends cleanly to existing trailing block)
    const pinnedTwo = syncBebouPosTags(
      pinnedOne,
      [
        { id: 'cdn', x: -240.3, y: 12.6 },
        { id: 'aws.alb', x: 88.2, y: -44.8 },
      ],
      'd2'
    );
    expect(pinnedTwo).toBe(
      `${BASE_D2}\n\n# @bebou pos cdn: -240,13\n# @bebou pos aws.alb: 88,-45`
    );

    // 3. Drag first pinned node to a new position (updates in place)
    const dragged = syncBebouPosTags(
      pinnedTwo,
      [
        { id: 'cdn', x: -100, y: 64 },
        { id: 'aws.alb', x: 88, y: -45 },
      ],
      'd2'
    );
    expect(dragged).toBe(
      `${BASE_D2}\n\n# @bebou pos cdn: -100,64\n# @bebou pos aws.alb: 88,-45`
    );

    // 4. Unpin first node (removes only cdn tag, keeps aws.alb and other @bebou tags)
    const unpinnedOne = syncBebouPosTags(dragged, [{ id: 'aws.alb', x: 88, y: -45 }], 'd2');
    expect(unpinnedOne).toBe(`${BASE_D2}\n\n# @bebou pos aws.alb: 88,-45`);

    // 5. Unpin all / Re-layout restores exact original D2 byte-for-byte
    const cleared = stripBebouPosTags(unpinnedOne, 'd2');
    expect(cleared).toBe(BASE_D2);
  });

  it('preserves trailing newlines, CRLF endings, inline statements, and deduplicates duplicate tags', () => {
    const withInlineAndDup = [
      '# @bebou pos a: 1,2',
      'a: Alpha # @bebou pos a: 10,20',
      'b: Beta # regular inline comment',
      'a -> b',
      '',
    ].join('\r\n');

    const updated = syncBebouPosTags(withInlineAndDup, [{ id: 'a', x: 55, y: -12 }], 'd2');
    expect(updated).toBe(
      ['a: Alpha # @bebou pos a: 55,-12', 'b: Beta # regular inline comment', 'a -> b', ''].join(
        '\r\n'
      )
    );

    const stripped = stripBebouPosTags(updated, 'd2');
    expect(stripped).toBe(
      ['a: Alpha', 'b: Beta # regular inline comment', 'a -> b', ''].join('\r\n')
    );
  });

  it('supports Mermaid %% @bebou pos tags without corrupting multiline quoted labels', () => {
    const mmd = [
      'flowchart LR',
      '  api["API',
      '%% @bebou pos db: 1,2',
      'Service"] --> db[(Postgres)]',
    ].join('\n');

    const pinned = syncBebouPosTags(mmd, [{ id: 'api', x: -180, y: 65 }], 'mermaid');
    expect(pinned).toBe(`${mmd}\n\n%% @bebou pos api: -180,65`);
    expect(stripBebouPosTags(pinned, 'mermaid')).toBe(mmd);
  });

  it('handles mixed CRLF + trailing LF and multiline D2 quoted labels without truncating content', () => {
    const mixed = 'a: Alpha\r\nb: Beta\n';
    const pinnedMixed = syncBebouPosTags(mixed, [{ id: 'a', x: 10, y: 20 }], 'd2');
    expect(pinnedMixed).toBe('a: Alpha\r\nb: Beta\r\n\r\n# @bebou pos a: 10,20\r\n');

    const multilineD2 = [
      'a: "Line 1',
      '# @bebou pos a: 999,999',
      'Line 3" # @bebou pos a: 10,20',
      'b: Beta',
    ].join('\n');
    const updatedD2 = syncBebouPosTags(multilineD2, [{ id: 'a', x: 50, y: -15 }], 'd2');
    expect(updatedD2).toBe(
      ['a: "Line 1', '# @bebou pos a: 999,999', 'Line 3" # @bebou pos a: 50,-15', 'b: Beta'].join(
        '\n'
      )
    );
    expect(stripBebouPosTags(updatedD2, 'd2')).toBe(
      ['a: "Line 1', '# @bebou pos a: 999,999', 'Line 3"', 'b: Beta'].join('\n')
    );
  });

  it('collects only pinned nodes from engine geometry snapshots', () => {
    const meta: GraphMetadata = {
      syntax: 'd2',
      nodes: [
        { id: 'cdn', label: 'CDN', icon: '', shape: 'rectangle', cls: '' },
        { id: 'aws.alb', label: 'ALB', icon: '', shape: 'rectangle', cls: '' },
        { id: 'aws.rds', label: 'RDS', icon: '', shape: 'cylinder', cls: '' },
      ],
      groups: [],
      edges: [],
      warnings: [],
    };
    const geom: FrameGeometry = {
      nodes: new Float32Array([
        -240, 12, 152, 54, 1,
        10, 20, 152, 54, 0,
        300, -80, 152, 54, 1,
      ]),
      groups: new Float32Array(),
      edgesMeta: new Float32Array(),
      edgesPoints: new Float32Array(),
      labels: new Float32Array(),
    };

    expect(collectPinnedPositions(meta, geom)).toEqual([
      { id: 'cdn', x: -240, y: 12 },
      { id: 'aws.rds', x: 300, y: -80 },
    ]);
  });
});

describe('full @bebou diagram-as-code config tags', () => {
  it('detects D2 vs Mermaid syntax consistently with the Rust parser', () => {
    expect(detectDiagramSyntax('a -> b')).toBe('d2');
    expect(detectDiagramSyntax('%% leading comment\nflowchart LR\n  a --> b')).toBe('mermaid');
    expect(detectDiagramSyntax('graph tb\n  a --> b')).toBe('mermaid');
    expect(detectDiagramSyntax('classDiagram\n  class A')).toBe('mermaid');
    expect(detectDiagramSyntax('C4Deployment\n  Node(n, "N")')).toBe('mermaid');
    expect(detectDiagramSyntax('graph: Graph Node\ngraph -> b')).toBe('d2');
  });

  it('validates and normalizes palette and hex color tag values', () => {
    expect(normalizeBebouColorValue('palette:0')).toBe('palette:0');
    expect(normalizeBebouColorValue('PALETTE:14')).toBe('palette:14');
    expect(normalizeBebouColorValue('palette:15')).toBeNull();
    expect(normalizeBebouColorValue('palette:-1')).toBeNull();
    expect(normalizeBebouColorValue('#f0a')).toBe('#FF00AA');
    expect(normalizeBebouColorValue('#2563eb')).toBe('#2563EB');
    expect(normalizeBebouColorValue('red')).toBeNull();
    expect(normalizeBebouColorValue('javascript:alert(1)')).toBeNull();
  });

  it('parses all config tags, aliases, clamping, last-wins, and ignores quoted/unknown tags', () => {
    const src = [
      'a: "Label with # @bebou theme: darkops inside"',
      'b: "Multiline',
      '# @bebou sketch: on',
      'end"',
      '# @bebou author: pierre',
      '# @bebou theme: paper',
      '# @bebou:theme: blueprint',
      '# @bebou routing: curved',
      '# @bebou card: stripe',
      '# @bebou sketch: false',
      '# @bebou grid: off',
      '# @bebou labels: 0',
      '# @bebou legend: no',
      '# @bebou animate: off',
      '# @bebou preset: pedagogic',
      '# @bebou flow: lr',
      '# @bebou repulsion: 99999',
      '# @bebou spring-len: 230',
      '# @bebou group-cohesion: 0.42',
      '# @bebou zone-gap: 90',
      '# @bebou flow-bias: 0.72',
      '# @bebou edge-repulsion: 1.4',
      '# @bebou color Network: palette:11',
      '# @bebou color auth: #7c3aed',
      '# @bebou color bad: notacolor',
      '# @bebou theme: invalid-theme',
      '# @bebou pos a: 10,20',
      'a -> b',
    ].join('\n');

    const parsed = parseBebouConfig(src, 'd2');
    expect(parsed).toEqual({
      theme: 'blueprint',
      routing: 1,
      card: 1,
      sketch: false,
      grid: false,
      labels: false,
      legend: false,
      animate: false,
      preset: 3,
      flow: 1,
      repulsion: 12000,
      springLen: 230,
      groupCohesion: 0.42,
      zoneGap: 90,
      flowBias: 0.72,
      edgeRepulsion: 1.4,
      colors: {
        network: 'palette:11',
        auth: '#7C3AED',
      },
    });
  });

  it('emits only non-default settings relative to active preset and restores exact source on reset', () => {
    const base = 'api: API\ndb: DB { shape: cylinder }\napi -> db: SQL { class: data }';

    // Default config emits zero tags
    expect(syncBebouConfigTags(base, makeDefaultConfig(), 'd2')).toBe(base);

    // Selecting Stack preset emits ONLY `# @bebou preset: stack` (all 7 forces match preset)
    const stackCfg = makeDefaultConfig({ preset: 3 });
    const withStack = syncBebouConfigTags(base, stackCfg, 'd2');
    expect(withStack).toBe(`${base}\n\n# @bebou preset: stack`);

    // Tweaking theme, sketch, repulsion, and class color emits only the deltas
    const customized: BebouDiagramConfig = {
      ...stackCfg,
      theme: 'darkops',
      routing: 1,
      card: 2,
      sketch: true,
      grid: false,
      forces: { ...stackCfg.forces, repulsion: 6400, edgeRepulsion: 1.5 },
      classOverrides: { data: 'palette:6', auth: '#E11D48' },
    };
    const withCustom = syncBebouConfigTags(withStack, customized, 'd2');
    expect(withCustom).toBe(
      [
        base,
        '',
        '# @bebou preset: stack',
        '# @bebou theme: darkops',
        '# @bebou routing: curved',
        '# @bebou card: icon',
        '# @bebou sketch: on',
        '# @bebou grid: off',
        '# @bebou repulsion: 6400',
        '# @bebou edge-clearance: 1.5',
        '# @bebou color auth: #E11D48',
        '# @bebou color data: palette:6',
      ].join('\n')
    );

    // Re-parsing produces the exact same live config
    const reparsed = parseBebouConfig(withCustom, 'd2');
    const restored = resolveConfigFromTags(makeDefaultConfig(), emptyParsedBebouConfig(), reparsed);
    expect(restored.config).toEqual(customized);
    expect(restored.reseedRecommended).toBe(true);

    // Resetting back to defaults restores exact original source byte-for-byte
    expect(syncBebouConfigTags(withCustom, makeDefaultConfig(), 'd2')).toBe(base);
  });

  it('keeps config tags and pos tags independent (Unpin/Re-layout keeps theme/engine/colors; config sync keeps pos)', () => {
    const base = 'cdn: CDN\nalb: ALB\ncdn -> alb';
    const withUnknown = `${base}\n\n# @bebou author: pierre`;

    // Add pos tag -> appends inside trailing @bebou block
    const step1 = syncBebouPosTags(withUnknown, [{ id: 'cdn', x: -200, y: 50 }], 'd2');
    expect(step1).toBe(`${base}\n\n# @bebou author: pierre\n# @bebou pos cdn: -200,50`);

    // Add config tags -> inserted cleanly before pos tags inside the same trailing @bebou block
    const cfg = makeDefaultConfig({
      theme: 'blueprint',
      sketch: true,
      classOverrides: { net: 'palette:3' },
    });
    const step2 = syncBebouConfigTags(step1, cfg, 'd2');
    expect(step2).toBe(
      [
        base,
        '',
        '# @bebou author: pierre',
        '# @bebou theme: blueprint',
        '# @bebou sketch: on',
        '# @bebou color net: palette:3',
        '# @bebou pos cdn: -200,50',
      ].join('\n')
    );

    // Strip pos tags (Unpin / Re-layout) -> removes ONLY pos, keeps author + theme + sketch + color
    const step3 = stripBebouPosTags(step2, 'd2');
    expect(step3).toBe(
      [
        base,
        '',
        '# @bebou author: pierre',
        '# @bebou theme: blueprint',
        '# @bebou sketch: on',
        '# @bebou color net: palette:3',
      ].join('\n')
    );

    // Reset config -> removes ONLY config tags, keeps unknown `# @bebou author: pierre`
    const step4 = syncBebouConfigTags(step3, makeDefaultConfig(), 'd2');
    expect(step4).toBe(withUnknown);
  });

  it('resolves live tag edits and deletions without clobbering untagged example presets', () => {
    // 1. Untagged example (Security uses preset 2) + user edits a node -> preset stays 2
    const securityCfg = makeDefaultConfig({ preset: 2 });
    const afterNodeEdit = resolveConfigFromTags(
      securityCfg,
      emptyParsedBebouConfig(),
      emptyParsedBebouConfig()
    );
    expect(afterNodeEdit.config.preset).toBe(2);
    expect(afterNodeEdit.layoutChanged).toBe(false);

    // 2. User adds `# @bebou theme: paper` and `# @bebou color auth: palette:12`
    const tagged = parseBebouConfig('# @bebou theme: paper\n# @bebou color auth: palette:12\na -> b', 'd2');
    const afterTagAdd = resolveConfigFromTags(securityCfg, emptyParsedBebouConfig(), tagged);
    expect(afterTagAdd.config.theme).toBe('paper');
    expect(afterTagAdd.config.preset).toBe(2);
    expect(afterTagAdd.config.classOverrides).toEqual({ auth: 'palette:12' });

    // 3. User deletes `# @bebou theme: paper` -> theme resets to swiss, auth color stays
    const afterDeleteTheme = resolveConfigFromTags(
      afterTagAdd.config,
      tagged,
      parseBebouConfig('# @bebou color auth: palette:12\na -> b', 'd2')
    );
    expect(afterDeleteTheme.config.theme).toBe('swiss');
    expect(afterDeleteTheme.config.classOverrides).toEqual({ auth: 'palette:12' });
    expect(afterDeleteTheme.config.preset).toBe(2);

    // 4. Setting explicit directional flow on organic without flow-gravity bumps flowBias to 0.36,
    // and removing `# @bebou flow: lr` cleanly restores preset flowBias (0) without leaking 0.36
    const organicCfg = makeDefaultConfig({ preset: 0 });
    const flowTags = parseBebouConfig('# @bebou flow: lr\na -> b', 'd2');
    const flowOnOrganic = resolveConfigFromTags(organicCfg, emptyParsedBebouConfig(), flowTags);
    expect(flowOnOrganic.config.forces.flowAxis).toBe(1);
    expect(flowOnOrganic.config.forces.flowBias).toBe(0.36);
    expect(flowOnOrganic.reseedRecommended).toBe(true);

    const afterRemoveFlow = resolveConfigFromTags(
      flowOnOrganic.config,
      flowTags,
      emptyParsedBebouConfig()
    );
    expect(afterRemoveFlow.config.forces.flowAxis).toBe(0);
    expect(afterRemoveFlow.config.forces.flowBias).toBe(0);
  });

  it('handles colons inside class names in @bebou color tags without duplicating lines', () => {
    const base = 'a -> b { class: "svc:v2" }';
    const cfg1 = makeDefaultConfig({
      classOverrides: { 'svc:v2': 'palette:11', 'tier:1:prod': '#E11D48' },
    });
    const synced1 = syncBebouConfigTags(base, cfg1, 'd2');
    expect(synced1).toBe(
      [base, '', '# @bebou color svc:v2: palette:11', '# @bebou color tier:1:prod: #E11D48'].join(
        '\n'
      )
    );
    expect(parseBebouConfig(synced1, 'd2').colors).toEqual({
      'svc:v2': 'palette:11',
      'tier:1:prod': '#E11D48',
    });

    // Updating another setting must update in place, never duplicate `svc:v2`
    const cfg2 = makeDefaultConfig({
      theme: 'blueprint',
      classOverrides: { 'svc:v2': 'palette:4', 'tier:1:prod': '#0F766E' },
    });
    const synced2 = syncBebouConfigTags(synced1, cfg2, 'd2');
    expect(synced2).toBe(
      [
        base,
        '',
        '# @bebou color svc:v2: palette:4',
        '# @bebou color tier:1:prod: #0F766E',
        '# @bebou theme: blueprint',
      ].join('\n')
    );

    // Resetting removes both colon-class tags cleanly
    expect(syncBebouConfigTags(synced2, makeDefaultConfig(), 'd2')).toBe(base);
  });

  it('supports full Mermaid %% @bebou config + pos round-trip and parsedConfigFromLive parity', () => {
    const mmd = 'flowchart LR\n  api[API] --> db[(Postgres)]';
    const cfg = makeDefaultConfig({
      theme: 'paper',
      routing: 1,
      preset: 0,
      forces: { ...FORCE_PRESETS[0].params, repulsion: 6800 },
      classOverrides: { data: '#0F766E' },
    });

    const withCfg = syncBebouConfigTags(mmd, cfg, 'mermaid');
    const withPos = syncBebouPosTags(withCfg, [{ id: 'api', x: -120, y: 40 }], 'mermaid');
    expect(withPos).toBe(
      [
        mmd,
        '',
        '%% @bebou theme: paper',
        '%% @bebou routing: curved',
        '%% @bebou preset: organic',
        '%% @bebou repulsion: 6800',
        '%% @bebou color data: #0F766E',
        '%% @bebou pos api: -120,40',
      ].join('\n')
    );

    const parsed = parseBebouConfig(withPos);
    expect(parsed).toEqual(parsedConfigFromLive(cfg));

    // Stripping pos keeps Mermaid config tags; resetting config keeps pos
    const afterUnpin = stripBebouPosTags(withPos, 'mermaid');
    expect(afterUnpin).toBe(withCfg);
    expect(syncBebouConfigTags(afterUnpin, makeDefaultConfig(), 'mermaid')).toBe(mmd);
  });
});

describe('stale @bebou pos detection, explicit rebind, and prune', () => {
  const K8S_D2 = [
    'api: API Service',
    'redis_cache: Redis Cache',
    'db: Postgres',
    'api -> redis_cache: TCP',
    'api -> db: SQL',
    '',
    '# @bebou theme: swiss',
    '# @bebou pos api: -180,40',
    '# @bebou pos redis: 240,-120',
    '# @bebou pos legacy_worker: 310,95',
  ].join('\n');

  it('detects stale @bebou pos tags in D2 and Mermaid while excluding valid leaf IDs and quoted text', () => {
    const staleD2 = findStaleBebouPosTags(K8S_D2, ['api', 'redis_cache', 'db'], 'd2');
    expect(staleD2).toEqual([
      { id: 'redis', x: 240, y: -120 },
      { id: 'legacy_worker', x: 310, y: 95 },
    ]);

    // When all pins match leaf node IDs, returns empty list
    expect(findStaleBebouPosTags(K8S_D2, ['api', 'redis', 'legacy_worker'], 'd2')).toEqual([]);

    // Mermaid: detects stale pins, ignores multiline quoted labels and last-tag-wins
    const mmd = [
      'flowchart LR',
      '  api["API',
      '%% @bebou pos ghost: 1,2',
      'Service"] --> cache_v2[(Redis)]',
      '',
      '%% @bebou pos api: -100,20',
      '%% @bebou pos cache_v1: 10,20',
      '%% @bebou pos cache_v1: 185,-64',
    ].join('\n');
    expect(parseBebouPosTags(mmd, 'mermaid')).toEqual([
      { id: 'api', x: -100, y: 20 },
      { id: 'cache_v1', x: 185, y: -64 },
    ]);
    expect(findStaleBebouPosTags(mmd, ['api', 'cache_v2'], 'mermaid')).toEqual([
      { id: 'cache_v1', x: 185, y: -64 },
    ]);
  });

  it('rebinds a stale pin onto an explicit target ID preserving exact coordinates and other tags', () => {
    const rebound = rebindBebouPosTag(K8S_D2, 'redis', 'redis_cache', 'd2');
    expect(rebound).toBe(
      [
        'api: API Service',
        'redis_cache: Redis Cache',
        'db: Postgres',
        'api -> redis_cache: TCP',
        'api -> db: SQL',
        '',
        '# @bebou theme: swiss',
        '# @bebou pos api: -180,40',
        '# @bebou pos legacy_worker: 310,95',
        '# @bebou pos redis_cache: 240,-120',
      ].join('\n')
    );

    // Rebinding onto a target that is ALREADY pinned replaces target coordinates without duplicates
    const reboundOverExisting = rebindBebouPosTag(K8S_D2, 'redis', 'api', 'd2');
    expect(reboundOverExisting).toBe(
      [
        'api: API Service',
        'redis_cache: Redis Cache',
        'db: Postgres',
        'api -> redis_cache: TCP',
        'api -> db: SQL',
        '',
        '# @bebou theme: swiss',
        '# @bebou pos api: 240,-120',
        '# @bebou pos legacy_worker: 310,95',
      ].join('\n')
    );

    // Mermaid rebind preserves %% prefix and exact coordinates
    const mmd = [
      'flowchart LR',
      '  api --> cache_v2',
      '',
      '%% @bebou theme: paper',
      '%% @bebou pos cache_v1: 185,-64',
    ].join('\n');
    expect(rebindBebouPosTag(mmd, 'cache_v1', 'cache_v2', 'mermaid')).toBe(
      [
        'flowchart LR',
        '  api --> cache_v2',
        '',
        '%% @bebou theme: paper',
        '%% @bebou pos cache_v2: 185,-64',
      ].join('\n')
    );

    // Unknown stale ID or empty/invalid target is a safe no-op
    expect(rebindBebouPosTag(K8S_D2, 'missing', 'redis_cache', 'd2')).toBe(K8S_D2);
    expect(rebindBebouPosTag(K8S_D2, 'redis', '   ', 'd2')).toBe(K8S_D2);
    expect(rebindBebouPosTag(K8S_D2, 'redis', 'bad\nid', 'd2')).toBe(K8S_D2);
  });

  it('removes a single stale pin or all stale pins without touching valid pins or config tags', () => {
    const dropOne = removeBebouPosTags(K8S_D2, ['redis'], 'd2');
    expect(dropOne).toBe(
      [
        'api: API Service',
        'redis_cache: Redis Cache',
        'db: Postgres',
        'api -> redis_cache: TCP',
        'api -> db: SQL',
        '',
        '# @bebou theme: swiss',
        '# @bebou pos api: -180,40',
        '# @bebou pos legacy_worker: 310,95',
      ].join('\n')
    );

    const dropAllStale = removeBebouPosTags(K8S_D2, ['redis', 'legacy_worker'], 'd2');
    expect(dropAllStale).toBe(
      [
        'api: API Service',
        'redis_cache: Redis Cache',
        'db: Postgres',
        'api -> redis_cache: TCP',
        'api -> db: SQL',
        '',
        '# @bebou theme: swiss',
        '# @bebou pos api: -180,40',
      ].join('\n')
    );

    // Removing an ID not present in source is a no-op
    expect(removeBebouPosTags(K8S_D2, ['does_not_exist'], 'd2')).toBe(K8S_D2);
  });

  it('handles quoted/spaced D2 IDs, inline stale tags, CRLF endings, and preserves stale pins during live pin sync', () => {
    // (a) Quoted and spaced D2 node IDs
    const quotedD2 = [
      'aws: AWS {',
      '  "API Gateway": {',
      '    cache_v2: Cache',
      '  }',
      '}',
      '',
      '# @bebou pos "aws"."eks.redis": 140,-80',
      '# @bebou pos "API Gateway".old_node: 20,30',
    ].join('\n');
    expect(findStaleBebouPosTags(quotedD2, ['aws.API Gateway.cache_v2'], 'd2')).toEqual([
      { id: 'aws.eks.redis', x: 140, y: -80 },
      { id: 'API Gateway.old_node', x: 20, y: 30 },
    ]);
    const reboundQuoted = rebindBebouPosTag(
      quotedD2,
      '"aws"."eks.redis"',
      'aws.API Gateway.cache_v2',
      'd2'
    );
    expect(reboundQuoted).toContain('# @bebou pos aws.API Gateway.cache_v2: 140,-80');
    expect(reboundQuoted).not.toContain('eks.redis');
    expect(reboundQuoted).toContain('# @bebou pos API Gateway.old_node: 20,30');

    // (b) Inline stale tags preserve the D2 statement on remove and rebind
    const inlineD2 = [
      'a: Alpha # @bebou pos old_a: 10,20',
      'b: Beta # regular inline comment',
      'a -> b',
    ].join('\n');
    expect(removeBebouPosTags(inlineD2, ['old_a'], 'd2')).toBe(
      ['a: Alpha', 'b: Beta # regular inline comment', 'a -> b'].join('\n')
    );
    expect(rebindBebouPosTag(inlineD2, 'old_a', 'a', 'd2')).toBe(
      ['a: Alpha', 'b: Beta # regular inline comment', 'a -> b', '', '# @bebou pos a: 10,20'].join(
        '\n'
      )
    );

    // (c) CRLF + trailing newline preservation on rebind and remove
    const crlfD2 = [
      'api: API',
      'redis_cache: Redis',
      'api -> redis_cache',
      '',
      '# @bebou pos redis: 210,-95',
      '',
    ].join('\r\n');
    expect(rebindBebouPosTag(crlfD2, 'redis', 'redis_cache', 'd2')).toBe(
      [
        'api: API',
        'redis_cache: Redis',
        'api -> redis_cache',
        '',
        '# @bebou pos redis_cache: 210,-95',
        '',
      ].join('\r\n')
    );
    expect(removeBebouPosTags(crlfD2, ['redis'], 'd2')).toBe(
      ['api: API', 'redis_cache: Redis', 'api -> redis_cache', ''].join('\r\n')
    );

    // (d) Syncing live pinned nodes preserves existing stale pins untouched
    const withLiveAndStale = [
      'api: API',
      'redis_cache: Redis',
      'db: Postgres',
      'api -> redis_cache',
      'api -> db',
      '',
      '# @bebou pos api: -180,40',
      '# @bebou pos redis: 240,-120',
    ].join('\n');
    const afterDragLive = syncLiveBebouPosTags(
      withLiveAndStale,
      [
        { id: 'api', x: -120, y: 55 },
        { id: 'db', x: 300, y: 80 },
      ],
      ['api', 'redis_cache', 'db'],
      'd2'
    );
    expect(afterDragLive).toBe(
      [
        'api: API',
        'redis_cache: Redis',
        'db: Postgres',
        'api -> redis_cache',
        'api -> db',
        '',
        '# @bebou pos api: -120,55',
        '# @bebou pos redis: 240,-120',
        '# @bebou pos db: 300,80',
      ].join('\n')
    );
  });
});
