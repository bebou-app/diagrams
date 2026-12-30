import type { ThemeId } from './types';

export interface ParsedDiagramUrlParams {
  embed: boolean;
  source: string | null;
  theme: ThemeId | null;
}

const VALID_THEME_IDS: ReadonlySet<string> = new Set<ThemeId>([
  'swiss',
  'bento',
  'blueprint',
  'paper',
  'darkops',
]);

export function isValidThemeId(value: string | null | undefined): value is ThemeId {
  return typeof value === 'string' && VALID_THEME_IDS.has(value);
}

/**
 * Parse `?embed=1`, `?theme=`, and `#d2=` / `?d2=` URL parameters for deep-linking and embeds.
 */
export function parseDiagramUrlParams(search: string, hash: string): ParsedDiagramUrlParams {
  const qs = new URLSearchParams(search.startsWith('?') ? search.slice(1) : search);
  const embedRaw = (qs.get('embed') ?? '').trim().toLowerCase();
  const embed = embedRaw === '1' || embedRaw === 'true';

  const themeRaw = (qs.get('theme') ?? '').trim().toLowerCase();
  const theme = isValidThemeId(themeRaw) ? themeRaw : null;

  let rawD2: string | null = null;
  const hashBody = hash.startsWith('#') ? hash.slice(1) : hash;
  const hashMatch = /(?:^|&)d2=([^&]*)/.exec(hashBody);
  if (hashMatch && hashMatch[1] !== undefined) {
    rawD2 = hashMatch[1];
  } else {
    const searchMatch = /(?:^|[?&])d2=([^&]*)/.exec(search);
    if (searchMatch && searchMatch[1] !== undefined) {
      rawD2 = searchMatch[1];
    }
  }

  const decoded = rawD2 !== null ? decodeDiagramParam(rawD2) : null;
  const source = decoded !== null && decoded.trim().length > 0 ? decoded : null;

  return { embed, source, theme };
}

/**
 * Encode diagram source text into a compact UTF-8 base64url string suitable for `#d2=` / `?d2=` URLs.
 */
export function encodeDiagramParam(source: string): string {
  const bytes = new TextEncoder().encode(source);
  let binary = '';
  const chunkSize = 0x8000;
  for (let i = 0; i < bytes.length; i += chunkSize) {
    const chunk = bytes.subarray(i, Math.min(i + chunkSize, bytes.length));
    binary += String.fromCharCode(...chunk);
  }
  return btoa(binary).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
}

/**
 * Decode a UTF-8 base64url string from `#d2=` / `?d2=` back into diagram source text.
 * Returns `null` if the input is malformed.
 */
export function decodeDiagramParam(param: string): string | null {
  if (typeof param !== 'string') return null;
  let cleaned = param.trim();
  if (!cleaned) return '';
  if (cleaned.includes('%')) {
    try {
      cleaned = decodeURIComponent(cleaned);
    } catch {
      return null;
    }
  }
  if (!/^[A-Za-z0-9\-_]+={0,2}$/.test(cleaned)) return null;
  const base64 = cleaned.replace(/-/g, '+').replace(/_/g, '/');
  const padLen = (4 - (base64.length % 4)) % 4;
  if (padLen === 3) return null;
  try {
    const binary = atob(base64 + '='.repeat(padLen));
    const bytes = new Uint8Array(binary.length);
    for (let i = 0; i < binary.length; i++) {
      bytes[i] = binary.charCodeAt(i);
    }
    return new TextDecoder('utf-8', { fatal: true }).decode(bytes);
  } catch {
    return null;
  }
}
