#!/usr/bin/env node
/**
 * Fetches official multi-color Cloud & Kubernetes SVGs at build/commit time
 * and writes them into `crates/topo-core/src/official_icons.rs` so runtime has zero external fetches.
 */
import { writeFileSync } from 'node:fs';
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const __dirname = dirname(fileURLToPath(import.meta.url));
const OUT_FILE = resolve(__dirname, '../crates/topo-core/src/official_icons.rs');

const THESVG_BASE = 'https://raw.githubusercontent.com/glincker/thesvg/main/public/icons';

const ICON_SOURCES = {
  'azure/entra': 'https://upload.wikimedia.org/wikipedia/commons/8/8c/Microsoft_Entra_ID_color_icon.svg',
  'azure/aks': `${THESVG_BASE}/azure-kubernetes-services/default.svg`,
  'azure/keyvault': `${THESVG_BASE}/azure-key-vaults/default.svg`,
  'azure/sentinel': `${THESVG_BASE}/azure-azure-sentinel/default.svg`,
  'azure/appgw': `${THESVG_BASE}/azure-application-gateways/default.svg`,
  'azure/cosmos': `${THESVG_BASE}/azure-azure-cosmos-db/default.svg`,
  'aws/cloudfront': `${THESVG_BASE}/aws-amazon-cloudfront/default.svg`,
  'aws/alb': `${THESVG_BASE}/aws-res-elastic-load-balancing-application-load-balancer/default.svg`,
  'aws/eks': `${THESVG_BASE}/aws-amazon-elastic-kubernetes-service/default.svg`,
  'aws/rds': `${THESVG_BASE}/aws-amazon-rds/default.svg`,
  'aws/aurora': `${THESVG_BASE}/aws-amazon-aurora/default.svg`,
  'aws/s3': `${THESVG_BASE}/aws-amazon-simple-storage-service/default.svg`,
  'aws/waf': `${THESVG_BASE}/aws-aws-waf/default.svg`,
  'aws/kms': `${THESVG_BASE}/aws-aws-key-management-service/default.svg`,
  'aws/ec2': `${THESVG_BASE}/aws-amazon-ec2/default.svg`,
  'aws/lambda': `${THESVG_BASE}/aws-aws-lambda/default.svg`,
  'aws/dynamodb': `${THESVG_BASE}/aws-amazon-dynamodb/default.svg`,
  'aws/sqs': `${THESVG_BASE}/aws-amazon-simple-queue-service/default.svg`,
  'aws/tgw': `${THESVG_BASE}/aws-aws-transit-gateway/default.svg`,
  'gcp/gke': `${THESVG_BASE}/gcp-google-kubernetes-engine/default.svg`,
  'gcp/bigquery': `${THESVG_BASE}/gcp-bigquery/default.svg`,
  'gcp/pubsub': `${THESVG_BASE}/gcp-pubsub/default.svg`,
  'gcp/armor': `${THESVG_BASE}/gcp-cloud-armor/default.svg`,
  'gcp/cloudrun': `${THESVG_BASE}/gcp-cloud-run/default.svg`,
  'gcp/sql': `${THESVG_BASE}/gcp-cloud-sql/default.svg`,
  'gcp/storage': `${THESVG_BASE}/gcp-cloud-storage/default.svg`,
  'k8s/cluster': `${THESVG_BASE}/kubernetes/default.svg`,
  'k8s/ingress': `${THESVG_BASE}/k8s-ingress/default.svg`,
  'k8s/pod': `${THESVG_BASE}/k8s-pod/default.svg`,
  'k8s/deploy': `${THESVG_BASE}/k8s-deployment/default.svg`,
  'k8s/svc': `${THESVG_BASE}/k8s-service/default.svg`,
  'k8s/np': `${THESVG_BASE}/k8s-networkpolicy/default.svg`,
  'k8s/pvc': `${THESVG_BASE}/k8s-persistentvolumeclaim/default.svg`,
  'k8s/cm': `${THESVG_BASE}/k8s-configmap/default.svg`,
  'k8s/secret': `${THESVG_BASE}/k8s-secret/default.svg`,
};

function processSvg(key, rawSvg) {
  // Strip XML declaration, DOCTYPE, and XML comments
  let cleaned = rawSvg
    .replace(/<\?xml[\s\S]*?\?>/gi, '')
    .replace(/<!DOCTYPE[\s\S]*?>/gi, '')
    .replace(/<!--[\s\S]*?-->/g, '')
    .trim();

  const openMatch = cleaned.match(/<svg\b([^>]*)>/i);
  if (!openMatch) {
    throw new Error(`No <svg> root element found for ${key}`);
  }
  const attrs = openMatch[1];
  const closeIdx = cleaned.lastIndexOf('</svg>');
  if (closeIdx < 0) {
    throw new Error(`No </svg> closing tag found for ${key}`);
  }

  let viewBox = '';
  const vbMatch = attrs.match(/\bviewBox\s*=\s*["']([^"']+)["']/i);
  if (vbMatch) {
    viewBox = vbMatch[1].trim();
  } else {
    const wMatch = attrs.match(/\bwidth\s*=\s*["']([0-9.]+)(?:px)?["']/i);
    const hMatch = attrs.match(/\bheight\s*=\s*["']([0-9.]+)(?:px)?["']/i);
    if (wMatch && hMatch) {
      viewBox = `0 0 ${wMatch[1]} ${hMatch[1]}`;
    } else {
      viewBox = '0 0 24 24';
    }
  }

  // Preserve fill / stroke attributes if declared on root <svg> (e.g. fill="none")
  const rootFill = attrs.match(/\bfill\s*=\s*["']([^"']+)["']/i)?.[1];
  const rootStroke = attrs.match(/\bstroke\s*=\s*["']([^"']+)["']/i)?.[1];

  let inner = cleaned.slice(openMatch.index + openMatch[0].length, closeIdx).trim();

  // Namespace every id, url(#...), href="#...", xlink:href="#..."
  const safeKey = key.replace(/[^a-z0-9]/gi, '_');
  const prefix = `ico_${safeKey}_`;

  // Collect all declared id="..." values first so we only rewrite references to local IDs
  const ids = new Set();
  for (const m of inner.matchAll(/\bid\s*=\s*["']([^"']+)["']/g)) {
    ids.add(m[1]);
  }
  if (ids.size > 0) {
    inner = inner.replace(/\bid\s*=\s*(["'])([^"']+)\1/g, (_, q, id) => `id=${q}${prefix}${id}${q}`);
    inner = inner.replace(/url\(\s*(['"]?)#([^)'"\s]+)\1\s*\)/g, (full, q, id) =>
      ids.has(id) ? `url(${q}#${prefix}${id}${q})` : full
    );
    inner = inner.replace(
      /\b((?:xlink:)?href)\s*=\s*(["'])#([^"']+)\2/g,
      (full, attr, q, id) => (ids.has(id) ? `${attr}=${q}#${prefix}${id}${q}` : full)
    );
  }

  // Namespace CSS classes inside <style> and class="..." attributes to prevent cross-icon collisions
  const styleClasses = new Set();
  inner = inner.replace(/<style\b([^>]*)>([\s\S]*?)<\/style>/gi, (_, sAttrs, css) => {
    const rewrittenCss = css.replace(/\.([A-Za-z_-][A-Za-z0-9_-]*)/g, (__, clsName) => {
      styleClasses.add(clsName);
      return `.${prefix}${clsName}`;
    });
    return `<style${sAttrs}>${rewrittenCss}</style>`;
  });
  if (styleClasses.size > 0) {
    inner = inner.replace(/\bclass\s*=\s*(["'])([^"']+)\1/g, (_, q, clsList) => {
      const next = clsList
        .split(/\s+/)
        .filter(Boolean)
        .map((c) => (styleClasses.has(c) ? `${prefix}${c}` : c))
        .join(' ');
      return `class=${q}${next}${q}`;
    });
  }

  // If root <svg> had fill="none" or stroke, wrap inner in a <g> when embedding or keep it safe
  if (rootFill || rootStroke) {
    const gAttrs = [
      rootFill ? `fill="${rootFill}"` : '',
      rootStroke ? `stroke="${rootStroke}"` : '',
    ]
      .filter(Boolean)
      .join(' ');
    inner = `<g ${gAttrs}>${inner}</g>`;
  }

  // Compact whitespace slightly between tags while keeping attribute spacing intact
  inner = inner.replace(/>\s+</g, '><').trim();

  const usesXlink = /xlink:/.test(inner);
  const xlinkNs = usesXlink ? ' xmlns:xlink="http://www.w3.org/1999/xlink"' : '';
  const fullSvg = `<svg xmlns="http://www.w3.org/2000/svg"${xlinkNs} viewBox="${viewBox}">${inner}</svg>`;

  return { viewBox, inner, fullSvg };
}

async function fetchOne(key, url) {
  const res = await fetch(url, {
    headers: {
      'User-Agent': 'BebouDiagrams/1.0 (+https://diagrams.bebou.app)',
      Accept: 'image/svg+xml,text/plain,*/*',
    },
  });
  if (!res.ok) {
    throw new Error(`HTTP ${res.status} fetching ${key} from ${url}`);
  }
  const text = await res.text();
  return processSvg(key, text);
}

async function main() {
  const entries = Object.entries(ICON_SOURCES);
  const results = {};
  for (const [key, url] of entries) {
    process.stdout.write(`Fetching ${key}... `);
    const icon = await fetchOne(key, url);
    results[key] = icon;
    console.log(`ok (viewBox="${icon.viewBox}", ${icon.inner.length} chars)`);
  }

  const lines = [
    '// Generated by scripts/fetch-icons.mjs — committed static official multi-color SVG icons.',
    '// Strictly sorted by key for binary_search_by_key. Zero runtime external fetches.',
    '',
    '#[derive(Debug, Clone, Copy, PartialEq, Eq)]',
    'pub struct OfficialIcon {',
    "    pub view_box: &'static str,",
    "    pub inner: &'static str,",
    "    pub full_svg: &'static str,",
    '}',
    '',
    'pub const OFFICIAL_ICONS: &[(&str, OfficialIcon)] = &[',
  ];

  const sortedKeys = Object.keys(results).sort((a, b) => (a < b ? -1 : a > b ? 1 : 0));
  for (const key of sortedKeys) {
    const { viewBox, inner, fullSvg } = results[key];
    lines.push(
      `    (${JSON.stringify(key)}, OfficialIcon { view_box: ${JSON.stringify(viewBox)}, inner: ${JSON.stringify(inner)}, full_svg: ${JSON.stringify(fullSvg)} }),`
    );
  }

  lines.push('];', '');
  writeFileSync(OUT_FILE, lines.join('\n'), 'utf8');
  console.log(`\nWrote ${Object.keys(results).length} official icons to ${OUT_FILE}`);
}

main().catch((err) => {
  console.error(err);
  process.exit(1);
});
