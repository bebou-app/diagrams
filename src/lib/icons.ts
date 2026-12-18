/**
 * Bundled vector icon library covering official multi-color AWS, GCP, Azure,
 * and Kubernetes SVGs plus crisp custom glyphs for Security, Network, and ML.
 *
 * Accepts short D2 paths (`aws/alb`, `gcp/gke`, `azure/aks`, `k8s/pod`, `sec/waf`, `ml/attn`)
 * as well as standard Terrastruct URLs (`https://icons.terrastruct.com/aws/...svg`).
 */
import { OFFICIAL_ICONS, type OfficialIcon } from './officialIcons';
import { buildClassPalette, isAnchorClass, pickReadableTextColor, semanticColor } from './semantics';
import type { DiagramTheme } from './themes';
import type { GraphMetadata } from './types';

export interface ProviderStyle {
  id: string;
  tag: string;
  fg: string;
  bg: string;
}

export const PROVIDERS: Record<string, ProviderStyle> = {
  aws: { id: 'aws', tag: 'AWS', fg: '#D97706', bg: 'rgba(245, 158, 11, 0.13)' },
  gcp: { id: 'gcp', tag: 'GCP', fg: '#2563EB', bg: 'rgba(37, 99, 235, 0.12)' },
  azure: { id: 'azure', tag: 'Azure', fg: '#0284C7', bg: 'rgba(2, 132, 199, 0.12)' },
  k8s: { id: 'k8s', tag: 'K8s', fg: '#326CE5', bg: 'rgba(50, 108, 229, 0.13)' },
  sec: { id: 'sec', tag: 'Sec', fg: '#DC2626', bg: 'rgba(220, 38, 38, 0.12)' },
  net: { id: 'net', tag: 'Net', fg: '#0D9488', bg: 'rgba(13, 148, 136, 0.12)' },
  ml: { id: 'ml', tag: 'ML', fg: '#7C3AED', bg: 'rgba(124, 58, 237, 0.12)' },
  uml: { id: 'uml', tag: 'UML', fg: '#4338CA', bg: 'rgba(67, 56, 202, 0.11)' },
  agent: { id: 'agent', tag: 'Agent', fg: '#4F46E5', bg: 'rgba(79, 70, 229, 0.12)' },
  generic: { id: 'generic', tag: 'Node', fg: '#52525B', bg: 'rgba(113, 113, 122, 0.12)' },
};

// Clean 24x24 custom vector glyphs using `C` placeholder for Security, Network, ML, and fallback
export const ICON_GLYPHS: Record<string, string> = {
  // Security & Network
  'sec/user': `<circle cx="12" cy="8.2" r="3.4" fill="none" stroke="C" stroke-width="1.8"/><path d="M5.5 19.2c.8-3.4 3.2-5.2 6.5-5.2s5.7 1.8 6.5 5.2" fill="none" stroke="C" stroke-width="1.8" stroke-linecap="round"/>`,
  'sec/bastion': `<rect x="5.5" y="10.5" width="13" height="9" rx="2.2" fill="none" stroke="C" stroke-width="1.8"/><path d="M8.5 10.5V8a3.5 3.5 0 017 0v2.5" fill="none" stroke="C" stroke-width="1.8"/><circle cx="12" cy="15" r="1.3" fill="C"/>`,
  'sec/vault': `<polygon points="12,3.5 20,8 20,16 12,20.5 4,16 4,8" fill="none" stroke="C" stroke-width="1.8"/><circle cx="12" cy="11.5" r="2.2" fill="C"/>`,
  'sec/firewall': `<rect x="4" y="6" width="16" height="12" rx="2" fill="none" stroke="C" stroke-width="1.8"/><path d="M4 10h16M4 14h16M9.5 6v4M14.5 10v4M9.5 14v4" stroke="C" stroke-width="1.4"/>`,
  'net/router': `<circle cx="12" cy="12" r="7.5" fill="none" stroke="C" stroke-width="1.8"/><path d="M8 12h8M12 8v8M9.5 9.5l5 5M14.5 9.5l-5 5" stroke="C" stroke-width="1.4" stroke-linecap="round"/>`,
  'net/vpn': `<path d="M5 12h14M12 5v14" stroke="C" stroke-width="1.5" stroke-dasharray="2 2"/><rect x="8" y="8" width="8" height="8" rx="2" fill="C" opacity="0.2" stroke="C" stroke-width="1.7"/>`,

  // ML / Transformer / Pedagogic
  'ml/tokens': `<rect x="3.5" y="8" width="4.5" height="8" rx="1.2" fill="none" stroke="C" stroke-width="1.7"/><rect x="9.75" y="8" width="4.5" height="8" rx="1.2" fill="C" opacity="0.22" stroke="C" stroke-width="1.7"/><rect x="16" y="8" width="4.5" height="8" rx="1.2" fill="none" stroke="C" stroke-width="1.7"/>`,
  'ml/embed': `<path d="M4.5 15c2-6 4-6 6 0s4 6 6 0 2.5-4.5 3.5-3" fill="none" stroke="C" stroke-width="1.8" stroke-linecap="round"/><circle cx="6" cy="7" r="1.2" fill="C"/><circle cx="12" cy="7" r="1.2" fill="C"/><circle cx="18" cy="7" r="1.2" fill="C"/>`,
  'ml/attn': `<circle cx="6" cy="6.5" r="1.8" fill="C"/><circle cx="6" cy="12" r="1.8" fill="C"/><circle cx="6" cy="17.5" r="1.8" fill="C"/><circle cx="18" cy="8.5" r="2" fill="none" stroke="C" stroke-width="1.8"/><circle cx="18" cy="15.5" r="2" fill="none" stroke="C" stroke-width="1.8"/><path d="M7.8 6.8l8.2 1.5M7.8 12l8.2-3.2M7.8 12l8.2 3.2M7.8 17.2l8.2-1.5" stroke="C" stroke-width="1.3" opacity="0.85"/>`,
  'ml/norm': `<circle cx="9.5" cy="12" r="4.8" fill="none" stroke="C" stroke-width="1.8"/><path d="M9.5 9.4v5.2M6.9 12h5.2" stroke="C" stroke-width="1.7" stroke-linecap="round"/><path d="M16 16c1.5-1 2.2-2.5 2.8-5.5.4-1.8 1-2.5 1.7-2.5" fill="none" stroke="C" stroke-width="1.7" stroke-linecap="round"/>`,
  'ml/ffn': `<circle cx="6" cy="7" r="1.7" fill="none" stroke="C" stroke-width="1.7"/><circle cx="6" cy="17" r="1.7" fill="none" stroke="C" stroke-width="1.7"/><circle cx="12" cy="5.5" r="1.7" fill="C"/><circle cx="12" cy="12" r="1.7" fill="C"/><circle cx="12" cy="18.5" r="1.7" fill="C"/><circle cx="18" cy="12" r="1.8" fill="none" stroke="C" stroke-width="1.7"/><path d="M7.7 7l2.6-1.2M7.7 7l2.6 4.5M7.7 17l2.6-4.5M7.7 17l2.6 1.2M13.7 6l2.8 5M13.7 12h2.5M13.7 18l2.8-5" stroke="C" stroke-width="1.2" opacity="0.8"/>`,
  'ml/softmax': `<path d="M4.5 18.5h15" stroke="C" stroke-width="1.7" stroke-linecap="round"/><rect x="6" y="13" width="2.6" height="5.5" rx="0.8" fill="C" opacity="0.4"/><rect x="10.7" y="6" width="2.6" height="12.5" rx="0.8" fill="C"/><rect x="15.4" y="10.5" width="2.6" height="8" rx="0.8" fill="C" opacity="0.65"/>`,

  // UML shapes (Component, Artifact, Deployment 3D cube, Interface lollipop, Database, Queue)
  'uml/component': `<rect x="7" y="5" width="13" height="14" rx="1.5" fill="none" stroke="C" stroke-width="1.7"/><rect x="4" y="7.5" width="5.5" height="3" rx="0.6" fill="C" opacity="0.22" stroke="C" stroke-width="1.5"/><rect x="4" y="13.5" width="5.5" height="3" rx="0.6" fill="C" opacity="0.22" stroke="C" stroke-width="1.5"/>`,
  'uml/artifact': `<path d="M6.5 4.5h8l3.5 3.5v11.5h-11.5z" fill="none" stroke="C" stroke-width="1.7" stroke-linejoin="round"/><path d="M14.5 4.5v3.5h3.5" fill="none" stroke="C" stroke-width="1.5" stroke-linejoin="round"/><path d="M9.5 12h5M9.5 15.5h4" stroke="C" stroke-width="1.4" stroke-linecap="round"/>`,
  'uml/deployment': `<path d="M5 9.5l3.5-3.5h10.5v10.5l-3.5 3.5H5z" fill="none" stroke="C" stroke-width="1.7" stroke-linejoin="round"/><path d="M5 9.5h10.5v10.5M15.5 9.5L19 6" fill="none" stroke="C" stroke-width="1.5" stroke-linejoin="round"/>`,
  'uml/interface': `<circle cx="12" cy="9" r="4" fill="none" stroke="C" stroke-width="1.8"/><path d="M12 13v6.5" stroke="C" stroke-width="1.8" stroke-linecap="round"/>`,
  'uml/cylinder': `<ellipse cx="12" cy="7" rx="6.5" ry="2.6" fill="none" stroke="C" stroke-width="1.7"/><path d="M5.5 7v10c0 1.4 2.9 2.6 6.5 2.6s6.5-1.2 6.5-2.6V7" fill="none" stroke="C" stroke-width="1.7"/><path d="M5.5 12c0 1.4 2.9 2.6 6.5 2.6s6.5-1.2 6.5-2.6" fill="none" stroke="C" stroke-width="1.2" opacity="0.6"/>`,
  'uml/queue': `<rect x="4.5" y="7" width="15" height="10" rx="2" fill="none" stroke="C" stroke-width="1.7"/><path d="M9.5 7v10M14.5 7v10" stroke="C" stroke-width="1.5"/>`,

  // Agent / AI workflow glyphs
  'agent/bot': `<rect x="4.5" y="7.5" width="15" height="11" rx="3" fill="none" stroke="C" stroke-width="1.7"/><path d="M12 7.5V4.5M3 12v2M21 12v2M9.5 15.2h5" fill="none" stroke="C" stroke-width="1.6" stroke-linecap="round"/><circle cx="12" cy="3.8" r="1" fill="C"/><circle cx="9.2" cy="12" r="1.2" fill="C"/><circle cx="14.8" cy="12" r="1.2" fill="C"/>`,
  'agent/brain': `<path d="M12 5.5v13M12 6.8c-1.1-1.6-3.7-1.6-4.7-.1-1.6.4-2.5 2-2.1 3.6-1.1 1-1.2 2.8-.2 3.9-.2 1.7 1 3.2 2.7 3.4 1.1 1.1 3.2 1.1 4.3-.4M12 6.8c1.1-1.6 3.7-1.6 4.7-.1 1.6.4 2.5 2 2.1 3.6 1.1 1 1.2 2.8.2 3.9.2 1.7-1 3.2-2.7 3.4-1.1 1.1-3.2 1.1-4.3-.4" fill="none" stroke="C" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"/><path d="M9.5 10.2c-.9.3-1.5 1-1.5 1.8M14.5 10.2c.9.3 1.5 1 1.5 1.8M9.5 14.8c-.8-.1-1.4-.6-1.6-1.3M14.5 14.8c.8-.1 1.4-.6 1.6-1.3" fill="none" stroke="C" stroke-width="1.35" stroke-linecap="round"/>`,
  'agent/loop': `<path d="M6.2 9.2A6.6 6.6 0 0 1 17.6 8.3M17.8 14.8A6.6 6.6 0 0 1 6.4 15.7" fill="none" stroke="C" stroke-width="1.75" stroke-linecap="round"/><path d="M15.4 5.5l2.6 2.8-3.6.9M8.6 18.5L6 15.7l3.6-.9" fill="none" stroke="C" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"/>`,
  'agent/doc': `<path d="M6.5 4h7.5l3.5 3.5V20h-11z" fill="none" stroke="C" stroke-width="1.7" stroke-linejoin="round"/><path d="M14 4v3.5h3.5" fill="none" stroke="C" stroke-width="1.5" stroke-linejoin="round"/><path d="M9 11.5h6M9 14.7h6M9 17.8h3.8" fill="none" stroke="C" stroke-width="1.45" stroke-linecap="round"/>`,
  'agent/check': `<circle cx="12" cy="12" r="8" fill="none" stroke="C" stroke-width="1.75"/><path d="M8.5 12.2l2.3 2.4 4.8-5.1" fill="none" stroke="C" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/>`,
  'agent/git': `<circle cx="7" cy="6.5" r="2.1" fill="none" stroke="C" stroke-width="1.7"/><circle cx="7" cy="17.5" r="2.1" fill="none" stroke="C" stroke-width="1.7"/><circle cx="17" cy="9.5" r="2.1" fill="none" stroke="C" stroke-width="1.7"/><path d="M7 8.6v6.8M7 15.4c0-3 10-1.6 10-3.8" fill="none" stroke="C" stroke-width="1.7" stroke-linecap="round"/>`,

  // Fallback
  generic: `<rect x="5" y="5" width="14" height="14" rx="3" fill="none" stroke="C" stroke-width="1.8"/><circle cx="12" cy="12" r="2.2" fill="C"/>`,
};

/**
 * Normalize either shorthand (`aws/alb`, `k8s/pod`) or Terrastruct URLs
 * (`https://icons.terrastruct.com/aws/Database/Amazon-RDS.svg`) into a bundled icon key.
 */
export function normalizeIconKey(raw: string): string {
  if (!raw) return 'generic';
  const cleaned = raw.trim().toLowerCase().replace(/\.svg$/, '');
  if (OFFICIAL_ICONS[cleaned] || ICON_GLYPHS[cleaned]) return cleaned;

  // Map Terrastruct / external URL paths by vendor + keyword
  const norm = cleaned.replace(/^https?:\/\/[^/]+\//, '');
  if (norm.includes('aws')) {
    if (norm.includes('cloudfront') || norm.includes('cdn')) return 'aws/cloudfront';
    if (norm.includes('alb') || norm.includes('elb') || norm.includes('load-balanc')) return 'aws/alb';
    if (norm.includes('aurora')) return 'aws/aurora';
    if (norm.includes('rds') || norm.includes('postgres')) return 'aws/rds';
    if (norm.includes('dynamo')) return 'aws/dynamodb';
    if (norm.includes('s3') || norm.includes('bucket')) return 'aws/s3';
    if (norm.includes('eks')) return 'aws/eks';
    if (norm.includes('lambda')) return 'aws/lambda';
    if (norm.includes('ec2')) return 'aws/ec2';
    if (norm.includes('sqs') || norm.includes('queue')) return 'aws/sqs';
    if (norm.includes('waf')) return 'aws/waf';
    if (norm.includes('kms') || norm.includes('key')) return 'aws/kms';
    if (norm.includes('transit') || norm.includes('tgw')) return 'aws/tgw';
    return 'aws/ec2';
  }
  if (norm.includes('gcp') || norm.includes('google')) {
    if (norm.includes('bigquery') || norm.includes('bq')) return 'gcp/bigquery';
    if (norm.includes('pubsub') || norm.includes('pub-sub')) return 'gcp/pubsub';
    if (norm.includes('armor')) return 'gcp/armor';
    if (norm.includes('run')) return 'gcp/cloudrun';
    if (norm.includes('sql')) return 'gcp/sql';
    if (norm.includes('storage') || norm.includes('gcs')) return 'gcp/storage';
    return 'gcp/gke';
  }
  if (norm.includes('azure')) {
    if (norm.includes('entra') || norm.includes('active-directory') || norm.includes('iam')) return 'azure/entra';
    if (norm.includes('vault') || norm.includes('kv')) return 'azure/keyvault';
    if (norm.includes('sentinel') || norm.includes('siem')) return 'azure/sentinel';
    if (norm.includes('cosmos')) return 'azure/cosmos';
    if (norm.includes('gateway') || norm.includes('appgw')) return 'azure/appgw';
    return 'azure/aks';
  }
  if (norm.includes('k8s') || norm.includes('kube')) {
    if (norm.includes('ingress')) return 'k8s/ingress';
    if (norm.includes('deploy')) return 'k8s/deploy';
    if (norm.includes('svc') || norm.includes('service')) return 'k8s/svc';
    if (norm.includes('netpol') || norm.includes('np') || norm.includes('policy')) return 'k8s/np';
    if (norm.includes('cluster')) return 'k8s/cluster';
    if (norm.includes('pvc') || norm.includes('vol')) return 'k8s/pvc';
    if (norm.includes('configmap') || norm.includes('/cm')) return 'k8s/cm';
    if (norm.includes('secret')) return 'k8s/secret';
    return 'k8s/pod';
  }
  return 'generic';
}

export function isOfficialIcon(iconKey: string): boolean {
  const norm = normalizeIconKey(iconKey);
  return norm in OFFICIAL_ICONS;
}

export function getOfficialIcon(iconKey: string): OfficialIcon | null {
  const norm = normalizeIconKey(iconKey);
  return OFFICIAL_ICONS[norm] ?? null;
}

export function getProviderStyle(iconKey: string): ProviderStyle {
  const norm = normalizeIconKey(iconKey);
  const prefix = norm.split('/')[0];
  return PROVIDERS[prefix] ?? PROVIDERS.generic;
}

export function resolveNodeIconKey(iconKey: string, shape: string, stereotype?: string): string {
  if (iconKey && iconKey.trim()) return iconKey;
  const st = (stereotype ?? '').trim().toLowerCase();
  if (st === 'interface') return 'uml/interface';
  switch (shape) {
    case 'component':
      return 'uml/component';
    case 'artifact':
      return 'uml/artifact';
    case 'deployment':
      return 'uml/deployment';
    case 'cylinder':
      return 'uml/cylinder';
    case 'queue':
      return 'uml/queue';
    case 'circle':
      return st ? 'uml/interface' : 'generic';
    default:
      return 'generic';
  }
}

export function iconSubLabel(iconKey: string, shape: string, stereotype?: string): string {
  if (stereotype && stereotype.trim()) {
    return `«${stereotype.trim()}»`;
  }
  if (!iconKey) {
    switch (shape) {
      case 'cylinder':
        return 'database';
      case 'queue':
        return 'queue';
      case 'diamond':
        return 'decision';
      case 'component':
        return '«component»';
      case 'artifact':
        return '«artifact»';
      case 'deployment':
        return '«node»';
      default:
        return '';
    }
  }
  const norm = normalizeIconKey(iconKey);
  const [prov, name] = norm.split('/');
  const tag = PROVIDERS[prov]?.tag ?? 'Node';
  return name ? `${tag} · ${name}` : tag;
}

export function getIconSvgBody(iconKey: string, color: string): string {
  const norm = normalizeIconKey(iconKey);
  const official = OFFICIAL_ICONS[norm];
  if (official) return official.inner;
  const template = ICON_GLYPHS[norm] ?? ICON_GLYPHS.generic;
  return template.replaceAll('C', color);
}

/** Build inline SVG markup for embedding either an official multi-color SVG or a 24x24 custom glyph. */
export function buildIconSvgMarkup(
  iconKey: string,
  color: string,
  x: number,
  y: number,
  size: number
): string {
  const norm = normalizeIconKey(iconKey);
  const official = OFFICIAL_ICONS[norm];
  const f = (n: number) => n.toFixed(1);
  if (official) {
    return `<svg x="${f(x)}" y="${f(y)}" width="${f(size)}" height="${f(size)}" viewBox="${official.viewBox}">${official.inner}</svg>`;
  }
  const body = getIconSvgBody(norm, color);
  const scale = size / 24;
  return `<g transform="translate(${f(x)} ${f(y)}) scale(${scale.toFixed(3)})">${body}</g>`;
}

const imageCache = new Map<string, HTMLImageElement>();

export function getIconImage(
  iconKey: string,
  color: string,
  onLoad?: () => void
): HTMLImageElement | null {
  if (typeof Image === 'undefined') return null;
  const norm = normalizeIconKey(iconKey);
  const official = OFFICIAL_ICONS[norm];
  const key = official ? `official|${norm}` : `${norm}|${color}`;
  let img = imageCache.get(key);
  if (!img) {
    const svg = official
      ? official.fullSvg
      : `<svg xmlns="http://www.w3.org/2000/svg" width="48" height="48" viewBox="0 0 24 24">${getIconSvgBody(norm, color)}</svg>`;
    img = new Image();
    img.src = `data:image/svg+xml;charset=utf-8,${encodeURIComponent(svg)}`;
    imageCache.set(key, img);
  }
  if (onLoad && !img.complete) {
    img.addEventListener('load', onLoad, { once: true });
  }
  return img;
}

/**
 * Preload and decode all icon Image elements required to render `meta` with `theme` and `classColors`.
 * Resolves cleanly even if an icon fails or `Image` is unavailable (Node), and never hangs.
 */
export async function preloadIcons(
  meta: GraphMetadata,
  theme: DiagramTheme,
  classColors?: Record<string, string>
): Promise<void> {
  if (typeof Image === 'undefined' || !meta.nodes.length) return;
  const resolvedColors = classColors ?? buildClassPalette(meta, theme).colorByKey;
  const customAnchor = resolvedColors['anchor'];
  const anchorText =
    customAnchor && customAnchor.toUpperCase() !== theme.anchorFill.toUpperCase()
      ? pickReadableTextColor(customAnchor)
      : theme.anchorText;

  const images = new Set<HTMLImageElement>();
  for (const nm of meta.nodes) {
    if (nm.shape === 'class' || (nm.fields && nm.fields.length > 0) || (nm.methods && nm.methods.length > 0)) {
      continue;
    }
    const effIcon = resolveNodeIconKey(nm.icon, nm.shape, nm.stereotype);
    const prov = getProviderStyle(effIcon);
    const isAnchor = isAnchorClass(nm.cls);
    const resolvedStroke = semanticColor(nm.cls, '', theme, resolvedColors, nm.stroke);
    const glyphCol = isAnchor ? (theme.dark ? prov.fg : anchorText) : resolvedStroke || prov.fg;
    const img = getIconImage(effIcon, glyphCol);
    if (img) images.add(img);
  }

  const waitImage = (img: HTMLImageElement): Promise<void> =>
    new Promise((resolve) => {
      let settled = false;
      const done = () => {
        if (settled) return;
        settled = true;
        clearTimeout(timer);
        resolve();
      };
      const timer = setTimeout(done, 3000);
      const tryDecode = () => {
        if (typeof img.decode === 'function') {
          img.decode().then(done, done);
        } else {
          done();
        }
      };
      if (img.complete) {
        if (img.naturalWidth > 0) tryDecode();
        else done();
        return;
      }
      img.addEventListener('load', tryDecode, { once: true });
      img.addEventListener('error', done, { once: true });
    });

  await Promise.all(Array.from(images, waitImage));
}
