import { describe, expect, it } from 'vitest';
import {
  decodeDiagramParam,
  encodeDiagramParam,
  isValidThemeId,
  parseDiagramUrlParams,
} from './urlParams';

describe('base64url diagram parameter encoding & URL parsing', () => {
  it('roundtrips ASCII, multiline D2, and Unicode (arrows, accents, guillemets, CJK, emoji)', () => {
    const samples = [
      '',
      'a -> b: hello',
      [
        '# @bebou theme: darkops',
        '# @bebou legend: off',
        'orch: "Orchestrator → Plan" { icon: agent/brain; class: anchor }',
        'rev: "Révision «QA» 日本語 🤖" { icon: agent/check }',
        'orch -> rev: "120 Hz → OK"',
      ].join('\n'),
    ];

    for (const src of samples) {
      const encoded = encodeDiagramParam(src);
      expect(encoded).not.toMatch(/[+/=]/);
      expect(decodeDiagramParam(encoded)).toBe(src);
    }
  });

  it('returns null for malformed base64url strings', () => {
    expect(decodeDiagramParam('!!!not-base64!!!')).toBeNull();
    expect(decodeDiagramParam('abcde')).toBeNull();
    // Invalid UTF-8 byte sequence (0xFF 0xFE) in base64url
    expect(decodeDiagramParam('__4')).toBeNull();
  });

  it('decodes URI-escaped base64url fragments and treats empty string cleanly', () => {
    expect(decodeDiagramParam('')).toBe('');
    const enc = encodeDiagramParam('a -> bcd');
    expect(decodeDiagramParam(`${enc}%3D`)).toBe('a -> bcd');
    expect(decodeDiagramParam('%E0%A4%A')).toBeNull();
  });

  it('validates theme IDs strictly', () => {
    for (const id of ['swiss', 'bento', 'blueprint', 'paper', 'darkops']) {
      expect(isValidThemeId(id)).toBe(true);
    }
    expect(isValidThemeId('unknown')).toBe(false);
    expect(isValidThemeId(null)).toBe(false);
    expect(isValidThemeId(undefined)).toBe(false);
  });

  it('parses ?embed=1, ?theme=, and #d2= / ?d2= URL params cleanly', () => {
    const src = 'a -> b: flow';
    const enc = encodeDiagramParam(src);

    const fromHash = parseDiagramUrlParams('?embed=1&theme=darkops', `#d2=${enc}`);
    expect(fromHash).toEqual({ embed: true, source: src, theme: 'darkops' });

    const fromQuery = parseDiagramUrlParams(`?d2=${enc}&theme=blueprint`, '');
    expect(fromQuery).toEqual({ embed: false, source: src, theme: 'blueprint' });

    const invalidTheme = parseDiagramUrlParams('?embed=0&theme=unknown', '');
    expect(invalidTheme).toEqual({ embed: false, source: null, theme: null });

    // Hash takes precedence over query when both exist
    const hashSrc = 'x -> y';
    const both = parseDiagramUrlParams(`?d2=${enc}`, `#d2=${encodeDiagramParam(hashSrc)}`);
    expect(both.source).toBe(hashSrc);
  });
});
