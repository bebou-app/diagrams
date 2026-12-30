#!/usr/bin/env node
/**
 * Fetches full-glyph SIL OFL static .woff2 fonts into `assets/fonts/` for `topo-core`
 * (decompressed via `wuff::decompress_woff2` and loaded into `cosmic_text::FontSystem`).
 *
 * Uses official rsms/inter v4.1 and JetBrainsMono v2.304 static webfonts so arrows/symbols
 * (`→`, `←`, `↔`, `✓`, `×`, `«`, `»`, `·`, `…`) and European accents render natively everywhere,
 * plus Excalidraw's Virgil (with local ShantellSans fallback).
 */
import { copyFileSync, existsSync, mkdirSync, writeFileSync } from 'node:fs';
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const __dirname = dirname(fileURLToPath(import.meta.url));
const OUT_DIR = resolve(__dirname, '../assets/fonts');
const SHANTELL_FALLBACK =
  '/Users/pierrepaci/Library/CloudStorage/GoogleDrive-pierre.paci@gmail.com/Mon Drive/Area/Bebou Studio/studio/fonts/ShantellSans-600.woff2';

const FONTS = [
  {
    file: 'Inter-500.woff2',
    urls: [
      'https://cdn.jsdelivr.net/gh/rsms/inter@v4.1/docs/font-files/Inter-Medium.woff2',
      'https://raw.githubusercontent.com/rsms/inter/v4.1/docs/font-files/Inter-Medium.woff2',
    ],
  },
  {
    file: 'Inter-600.woff2',
    urls: [
      'https://cdn.jsdelivr.net/gh/rsms/inter@v4.1/docs/font-files/Inter-SemiBold.woff2',
      'https://raw.githubusercontent.com/rsms/inter/v4.1/docs/font-files/Inter-SemiBold.woff2',
    ],
  },
  {
    file: 'Inter-700.woff2',
    urls: [
      'https://cdn.jsdelivr.net/gh/rsms/inter@v4.1/docs/font-files/Inter-Bold.woff2',
      'https://raw.githubusercontent.com/rsms/inter/v4.1/docs/font-files/Inter-Bold.woff2',
    ],
  },
  {
    file: 'JetBrainsMono-Medium.woff2',
    urls: [
      'https://cdn.jsdelivr.net/gh/JetBrains/JetBrainsMono@2.304/fonts/webfonts/JetBrainsMono-Medium.woff2',
      'https://raw.githubusercontent.com/JetBrains/JetBrainsMono/v2.304/fonts/webfonts/JetBrainsMono-Medium.woff2',
    ],
  },
  {
    file: 'Virgil.woff2',
    urls: [
      'https://unpkg.com/@excalidraw/excalidraw@0.17.6/dist/excalidraw-assets/Virgil.woff2',
      'https://cdn.jsdelivr.net/npm/@excalidraw/excalidraw@0.17.6/dist/excalidraw-assets/Virgil.woff2',
      'https://virgil.excalidraw.com/Virgil.woff2',
    ],
    fallbackFile: SHANTELL_FALLBACK,
  },
];

async function downloadFirstOk(urls) {
  let lastErr = null;
  for (const url of urls) {
    try {
      const res = await fetch(url, {
        headers: {
          'User-Agent': 'BebouDiagrams/1.0 (+https://diagrams.bebou.app)',
          Accept: 'font/woff2,application/octet-stream,*/*',
        },
      });
      if (!res.ok) {
        lastErr = new Error(`HTTP ${res.status} from ${url}`);
        continue;
      }
      const buf = Buffer.from(await res.arrayBuffer());
      if (buf.length < 4 || buf.subarray(0, 4).toString('ascii') !== 'wOF2') {
        lastErr = new Error(`Not a valid wOF2 file from ${url} (${buf.length} bytes)`);
        continue;
      }
      return { buf, url };
    } catch (err) {
      lastErr = err;
    }
  }
  throw lastErr ?? new Error('No download URLs provided');
}

async function main() {
  mkdirSync(OUT_DIR, { recursive: true });
  for (const spec of FONTS) {
    const outPath = resolve(OUT_DIR, spec.file);
    try {
      const { buf, url } = await downloadFirstOk(spec.urls);
      writeFileSync(outPath, buf);
      console.log(`ok ${spec.file} (${buf.length} bytes) <- ${url}`);
    } catch (err) {
      if (spec.fallbackFile && existsSync(spec.fallbackFile)) {
        copyFileSync(spec.fallbackFile, outPath);
        console.log(`fallback ${spec.file} <- ${spec.fallbackFile} (${err.message})`);
      } else {
        throw err;
      }
    }
  }
}

main().catch((err) => {
  console.error(err);
  process.exit(1);
});
