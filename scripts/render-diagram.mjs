#!/usr/bin/env node
/**
 * Zero-dependency CLI renderer for Bebou Diagrams (SVG, PNG, deterministic 60fps MP4, & deep-link URLs).
 *
 * Usage:
 *   node scripts/render-diagram.mjs <input.d2|input.mmd> --out <file.svg|file.png|file.mp4> [options]
 *   node scripts/render-diagram.mjs --stages timeline.json --out reveal.mp4 [options]
 *   node scripts/render-diagram.mjs <input.d2> --print-url [--theme darkops]
 *
 * Options:
 *   --out <path>       Output path (.svg, .png, or .mp4)
 *   --size WxH         Viewport/video dimensions (default: 1600x900)
 *   --scale N          Pixel scale factor (default: 2 for PNG, 1 for MP4)
 *   --fps N            Video frame rate (default: 60)
 *   --duration S       Video duration in seconds for single-diagram MP4 (default: 8)
 *   --all-intra        Encode all-intra H.264 (-g 1) for instant frame-accurate VideoPlate seeking
 *   --theme <id>       Theme override: swiss | bento | blueprint | paper | darkops
 *   --url <baseUrl>    Use an existing diagrams server instead of auto-serving ./out
 *   --stages <json>    Multi-stage progressive reveal timeline JSON
 *   --browser          Force Chrome headless renderer even for SVG
 *   --print-url        Print https://diagrams.bebou.app/#d2=... deep link
 *   --chrome <path>    Override Chrome executable path
 *   --help             Show usage
 */
import { spawn, execFileSync } from 'node:child_process';
import { once } from 'node:events';
import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  statSync,
  writeFileSync,
} from 'node:fs';
import { createServer } from 'node:http';
import * as nodeModule from 'node:module';
import { tmpdir } from 'node:os';
import { dirname, extname, join, normalize, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { parseArgs } from 'node:util';

const SCRIPT_DIR = dirname(fileURLToPath(import.meta.url));
const APP_DIR = resolve(SCRIPT_DIR, '..');
const OUT_DIR = join(APP_DIR, 'out');
const WASM_DIR = join(APP_DIR, 'public', 'wasm');

const VALID_THEMES = new Set(['swiss', 'bento', 'blueprint', 'paper', 'darkops']);

const MIME_TYPES = {
  '.html': 'text/html; charset=utf-8',
  '.js': 'text/javascript; charset=utf-8',
  '.mjs': 'text/javascript; charset=utf-8',
  '.css': 'text/css; charset=utf-8',
  '.json': 'application/json; charset=utf-8',
  '.svg': 'image/svg+xml',
  '.png': 'image/png',
  '.jpg': 'image/jpeg',
  '.jpeg': 'image/jpeg',
  '.ico': 'image/x-icon',
  '.wasm': 'application/wasm',
  '.woff2': 'font/woff2',
  '.woff': 'font/woff',
  '.txt': 'text/plain; charset=utf-8',
};

function printHelp() {
  console.log(`Usage:
  node scripts/render-diagram.mjs <input.d2|input.mmd> --out <file.svg|file.png|file.mp4> [options]
  node scripts/render-diagram.mjs --stages <timeline.json> --out <file.mp4> [options]
  node scripts/render-diagram.mjs <input.d2|input.mmd> --print-url [--theme <id>]

Options:
  --out <path>       Output path (.svg, .png, or .mp4)
  --size WxH         Output dimensions (default: 1600x900)
  --scale N          Resolution scale (default: 2 for PNG, 1 for MP4)
  --fps N            Frames per second for MP4 (default: 60)
  --duration S       Duration in seconds for single-diagram MP4 (default: 8)
  --all-intra        Add -g 1 keyframe-every-frame encoding for bebou-motion VideoPlate
  --theme <id>       Theme fallback (swiss, bento, blueprint, paper, darkops)
  --url <baseUrl>    Base URL of a running diagrams server (default: auto-serve ./out)
  --stages <json>    Progressive reveal stages JSON file
  --browser          Force headless Chrome even for SVG output
  --print-url        Print https://diagrams.bebou.app/#d2=... share link
  --chrome <path>    Path to Chrome/Chromium binary
  --help             Show this help message`);
}

function encodeBase64UrlUtf8(source) {
  return Buffer.from(source, 'utf8')
    .toString('base64')
    .replace(/\+/g, '-')
    .replace(/\//g, '_')
    .replace(/=+$/, '');
}

function parseSize(sizeStr) {
  const m = /^(\d+)x(\d+)$/i.exec(sizeStr.trim());
  if (!m) throw new Error(`Invalid --size "${sizeStr}". Expected WxH (e.g. 1600x900).`);
  const w = Number.parseInt(m[1], 10);
  const h = Number.parseInt(m[2], 10);
  if (w < 64 || h < 64) throw new Error(`--size must be at least 64x64 (got ${sizeStr}).`);
  return [w, h];
}

function findChrome(explicitPath) {
  const candidates = [
    explicitPath,
    process.env.CHROME_PATH,
    '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome',
    '/Applications/Google Chrome Canary.app/Contents/MacOS/Google Chrome Canary',
    '/Applications/Chromium.app/Contents/MacOS/Chromium',
    '/Applications/Brave Browser.app/Contents/MacOS/Brave Browser',
  ].filter(Boolean);

  for (const p of candidates) {
    if (existsSync(p)) return p;
  }

  for (const bin of ['google-chrome', 'chromium', 'chromium-browser']) {
    try {
      const resolved = execFileSync('which', [bin], { encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'] }).trim();
      if (resolved && existsSync(resolved)) return resolved;
    } catch {
      // continue searching
    }
  }
  throw new Error(
    'Chrome/Chromium not found. Install Google Chrome or pass --chrome "/path/to/chrome".'
  );
}

function startStaticServer(rootDir) {
  if (!existsSync(join(rootDir, 'index.html'))) {
    throw new Error(
      `Static build not found at ${rootDir}. Run "npm run build" first, or pass --url <serverUrl>.`
    );
  }

  const server = createServer((req, res) => {
    const reqUrl = new URL(req.url ?? '/', 'http://127.0.0.1');
    let relPath = decodeURIComponent(reqUrl.pathname);
    if (relPath === '/' || relPath === '') relPath = '/index.html';

    const safePath = normalize(relPath).replace(/^(\.\.[/\\])+/, '');
    let fullPath = join(rootDir, safePath);
    if (!fullPath.startsWith(rootDir)) {
      res.writeHead(403);
      res.end('Forbidden');
      return;
    }

    if (existsSync(fullPath) && statSync(fullPath).isDirectory()) {
      fullPath = join(fullPath, 'index.html');
    } else if (!existsSync(fullPath) && existsSync(`${fullPath}.html`)) {
      fullPath = `${fullPath}.html`;
    }

    if (!existsSync(fullPath)) {
      res.writeHead(404);
      res.end('Not found');
      return;
    }

    const ext = extname(fullPath).toLowerCase();
    res.writeHead(200, {
      'Content-Type': MIME_TYPES[ext] ?? 'application/octet-stream',
      'Cache-Control': 'no-cache',
    });
    res.end(readFileSync(fullPath));
  });

  return new Promise((res, rej) => {
    server.once('error', rej);
    server.listen(0, '127.0.0.1', () => {
      const addr = server.address();
      if (!addr || typeof addr === 'string') {
        rej(new Error('Failed to bind local static server.'));
        return;
      }
      res({
        url: `http://127.0.0.1:${addr.port}`,
        close: () => new Promise((done) => server.close(() => done())),
      });
    });
  });
}

let tsHooksRegistered = false;
function registerNodeTsHooks() {
  if (tsHooksRegistered) return true;
  if (typeof nodeModule.registerHooks !== 'function') return false;
  nodeModule.registerHooks({
    resolve(specifier, context, nextResolve) {
      try {
        return nextResolve(specifier, context);
      } catch (err) {
        if (specifier.startsWith('.') && !/\.[a-z0-9]+$/i.test(specifier)) {
          return nextResolve(`${specifier}.ts`, context);
        }
        throw err;
      }
    },
    load(url, context, nextLoad) {
      if (url.startsWith('file:')) {
        if (url.endsWith('.ts')) {
          return {
            format: 'module-typescript',
            source: readFileSync(fileURLToPath(url), 'utf8'),
            shortCircuit: true,
          };
        }
        if (url.endsWith('/public/wasm/topo_engine.js')) {
          return {
            format: 'module',
            source: readFileSync(fileURLToPath(url), 'utf8'),
            shortCircuit: true,
          };
        }
      }
      return nextLoad(url, context);
    },
  });
  tsHooksRegistered = true;
  return true;
}

async function renderSvgInNode(source, theme) {
  if (!registerNodeTsHooks()) return null;
  const wasmPath = join(WASM_DIR, 'topo_engine_bg.wasm');
  if (!existsSync(wasmPath)) {
    throw new Error(
      `WASM binary not found at ${wasmPath}. Run "npm run build:wasm" first.`
    );
  }
  const headlessMod = await import(pathToFileURL(join(APP_DIR, 'src', 'lib', 'headless.ts')).href);
  const wasmBytes = readFileSync(wasmPath);
  const result = await headlessMod.renderHeadlessSvg(source, {
    wasmBaseUrl: pathToFileURL(WASM_DIR).href,
    wasmBytes,
    theme: theme || undefined,
  });
  return result.svg;
}

async function launchHeadlessChrome(chromePath, width, height, scale) {
  const profile = mkdtempSync(join(tmpdir(), 'diagrams-render-'));
  const chrome = spawn(
    chromePath,
    [
      '--headless=new',
      `--user-data-dir=${profile}`,
      '--remote-debugging-port=0',
      '--no-first-run',
      '--no-default-browser-check',
      '--disable-extensions',
      '--disable-background-timer-throttling',
      '--disable-backgrounding-occluded-windows',
      '--disable-renderer-backgrounding',
      '--hide-scrollbars',
      '--mute-audio',
      `--window-size=${width},${height}`,
      `--force-device-scale-factor=${scale}`,
      'about:blank',
    ],
    { stdio: ['ignore', 'ignore', 'pipe'] }
  );

  const wsUrl = await new Promise((res, rej) => {
    let stderrBuf = '';
    const timer = setTimeout(() => {
      rej(new Error(`Timed out waiting for headless Chrome DevTools URL.\n${stderrBuf}`));
    }, 15_000);

    chrome.stderr.setEncoding('utf8');
    chrome.stderr.on('data', (chunk) => {
      stderrBuf += chunk;
      const m = /DevTools listening on (ws:\/\/[^\s]+)/.exec(stderrBuf);
      if (m) {
        clearTimeout(timer);
        res(m[1]);
      }
    });
    chrome.once('exit', (code) => {
      clearTimeout(timer);
      rej(new Error(`Chrome exited early (code ${code}).\n${stderrBuf}`));
    });
  });

  const ws = new WebSocket(wsUrl);
  let nextId = 0;
  const pending = new Map();
  ws.onmessage = (event) => {
    const msg = JSON.parse(event.data);
    if (!msg.id) return;
    const item = pending.get(msg.id);
    if (!item) return;
    pending.delete(msg.id);
    if (msg.error) {
      item.rej(new Error(`${item.method}: ${msg.error.message}`));
    } else {
      item.res(msg.result);
    }
  };
  await new Promise((res, rej) => {
    ws.onopen = res;
    ws.onerror = (e) => rej(new Error(`CDP WebSocket error: ${e.message ?? e}`));
  });

  const send = (method, params = {}, sessionId) =>
    new Promise((res, rej) => {
      const id = ++nextId;
      pending.set(id, { res, rej, method });
      ws.send(JSON.stringify({ id, method, params, sessionId }));
    });

  const { targetInfos } = await send('Target.getTargets');
  const pageTarget = targetInfos.find((t) => t.type === 'page') ?? targetInfos[0];
  if (!pageTarget) throw new Error('No Chrome page target available.');
  const { sessionId } = await send('Target.attachToTarget', {
    targetId: pageTarget.targetId,
    flatten: true,
  });

  const pageSend = (method, params = {}) => send(method, params, sessionId);
  const evaluate = async (expression) => {
    const r = await pageSend('Runtime.evaluate', {
      expression,
      awaitPromise: true,
      returnByValue: true,
    });
    if (r.exceptionDetails) {
      const desc =
        r.exceptionDetails.exception?.description ??
        r.exceptionDetails.text ??
        'Runtime.evaluate error';
      throw new Error(desc);
    }
    return r.result?.value;
  };

  await pageSend('Page.enable');
  await pageSend('Emulation.setDeviceMetricsOverride', {
    width,
    height,
    deviceScaleFactor: scale,
    mobile: false,
  });

  const close = async () => {
    try {
      await send('Browser.close');
    } catch {
      // ignore close errors
    }
    try {
      ws.close();
    } catch {
      // ignore
    }
    chrome.kill();
    await new Promise((r) => setTimeout(r, 150));
    rmSync(profile, { recursive: true, force: true });
  };

  return { pageSend, evaluate, close };
}

function loadStagesConfig(stagesPath) {
  const absPath = resolve(stagesPath);
  const baseDir = dirname(absPath);
  const parsed = JSON.parse(readFileSync(absPath, 'utf8'));
  if (!Array.isArray(parsed.stages) || parsed.stages.length === 0) {
    throw new Error(`--stages file "${stagesPath}" must contain a non-empty "stages" array.`);
  }
  const stages = parsed.stages.map((st, idx) => {
    let source = st.source;
    if (typeof st.file === 'string') {
      const filePath = resolve(baseDir, st.file);
      source = readFileSync(filePath, 'utf8');
    }
    if (typeof source !== 'string' || !source.trim()) {
      throw new Error(`Stage #${idx + 1} in "${stagesPath}" must specify a readable "file" or non-empty "source".`);
    }
    const duration = Number(st.duration);
    if (!Number.isFinite(duration) || duration <= 0) {
      throw new Error(`Stage #${idx + 1} in "${stagesPath}" must have a positive numeric "duration".`);
    }
    return {
      source,
      duration,
      preservePositions:
        st.preservePositions !== undefined ? Boolean(st.preservePositions) : idx > 0,
      settleTicks:
        st.settleTicks !== undefined && Number.isFinite(Number(st.settleTicks))
          ? Number(st.settleTicks)
          : 240,
    };
  });
  return {
    stages,
    lockCameraToFinal: Boolean(parsed.lockCameraToFinal),
  };
}

function decodePngDataUrl(dataUrl) {
  const prefix = 'data:image/png;base64,';
  if (typeof dataUrl !== 'string' || !dataUrl.startsWith(prefix)) {
    throw new Error('Expected PNG data URL from window.__diagrams.exportPNGDataUrl().');
  }
  return Buffer.from(dataUrl.slice(prefix.length), 'base64');
}

async function encodeFramesToMp4({ outPath, fps, allIntra, frameGenerator }) {
  mkdirSync(dirname(outPath), { recursive: true });
  const args = [
    '-y',
    '-loglevel',
    'error',
    '-f',
    'image2pipe',
    '-vcodec',
    'png',
    '-r',
    String(fps),
    '-i',
    '-',
    '-vf',
    'scale=trunc(iw/2)*2:trunc(ih/2)*2',
    '-c:v',
    'libx264',
    '-preset',
    'medium',
    '-crf',
    '16',
    ...(allIntra ? ['-g', '1'] : []),
    '-pix_fmt',
    'yuv420p',
    '-movflags',
    '+faststart',
    '-an',
    outPath,
  ];

  const ff = spawn('ffmpeg', args, { stdio: ['pipe', 'ignore', 'pipe'] });
  let ffStderr = '';
  let ffSpawnErr = null;
  ff.on('error', (err) => {
    ffSpawnErr = err;
  });
  ff.stderr.setEncoding('utf8');
  ff.stderr.on('data', (chunk) => {
    ffStderr += chunk;
  });

  const ffExit = new Promise((resolve, reject) => {
    ff.once('error', reject);
    ff.once('close', (code) => resolve(code));
  });
  try {
    for await (const pngBuffer of frameGenerator()) {
      if (ffSpawnErr) throw ffSpawnErr;
      if (!ff.stdin.write(pngBuffer)) {
        await once(ff.stdin, 'drain');
      }
    }
    ff.stdin.end();
    const code = await ffExit;
    if (code !== 0) {
      throw new Error(`ffmpeg exited with code ${code}:\n${ffStderr}`);
    }
  } catch (err) {
    try {
      ff.kill();
    } catch {
      // ignore
    }
    throw err;
  }
}

async function main() {
  const { values, positionals } = parseArgs({
    allowPositionals: true,
    options: {
      out: { type: 'string' },
      size: { type: 'string' },
      scale: { type: 'string' },
      fps: { type: 'string', default: '60' },
      duration: { type: 'string', default: '8' },
      'all-intra': { type: 'boolean', default: false },
      theme: { type: 'string' },
      url: { type: 'string' },
      stages: { type: 'string' },
      browser: { type: 'boolean', default: false },
      'print-url': { type: 'boolean', default: false },
      chrome: { type: 'string' },
      help: { type: 'boolean', short: 'h', default: false },
    },
  });

  if (values.help) {
    printHelp();
    return;
  }

  const inputPath = positionals[0];
  const stagesConfig = values.stages ? loadStagesConfig(values.stages) : null;
  if (!inputPath && !stagesConfig) {
    printHelp();
    process.exitCode = 2;
    return;
  }

  const theme = values.theme ? values.theme.trim().toLowerCase() : '';
  if (theme && !VALID_THEMES.has(theme)) {
    throw new Error(`Invalid --theme "${values.theme}". Valid themes: ${Array.from(VALID_THEMES).join(', ')}`);
  }

  const primarySource = inputPath
    ? readFileSync(resolve(inputPath), 'utf8')
    : stagesConfig.stages[stagesConfig.stages.length - 1].source;

  if (values['print-url']) {
    const encoded = encodeBase64UrlUtf8(primarySource);
    const query = theme ? `?theme=${encodeURIComponent(theme)}` : '';
    console.log(`https://diagrams.bebou.app/${query}#d2=${encoded}`);
    if (!values.out) return;
  }

  if (!values.out) {
    throw new Error('Missing required --out <file.svg|file.png|file.mp4> (or pass --print-url).');
  }

  const outPath = resolve(values.out);
  const outExt = extname(outPath).toLowerCase();
  if (outExt !== '.svg' && outExt !== '.png' && outExt !== '.mp4') {
    throw new Error(`Unsupported output extension "${outExt}". Use .svg, .png, or .mp4.`);
  }

  const explicitSize = Boolean(values.size);
  const [width, height] = parseSize(values.size ?? '1600x900');
  const scale =
    values.scale !== undefined
      ? Number(values.scale)
      : outExt === '.png'
        ? 2
        : 1;
  if (!Number.isFinite(scale) || scale <= 0) {
    throw new Error(`Invalid --scale "${values.scale}". Must be a positive number.`);
  }
  const fps = Number(values.fps);
  if (!Number.isFinite(fps) || fps < 1 || fps > 240) {
    throw new Error(`Invalid --fps "${values.fps}".`);
  }
  const duration = Number(values.duration);
  if (!Number.isFinite(duration) || duration <= 0) {
    throw new Error(`Invalid --duration "${values.duration}".`);
  }

  // Fast pure-Node SVG path (zero browser, ~40ms)
  if (outExt === '.svg' && !values.browser) {
    const svg = await renderSvgInNode(primarySource, theme);
    if (svg !== null) {
      mkdirSync(dirname(outPath), { recursive: true });
      writeFileSync(outPath, svg, 'utf8');
      console.error(`Rendered SVG (Node WASM) -> ${outPath}`);
      return;
    }
  }

  // Deterministic Chrome CDP path for PNG, MP4, or --browser SVG
  const chromePath = findChrome(values.chrome);
  let localServer = null;
  let baseUrl = values.url ? values.url.replace(/\/+$/, '') : '';
  if (!baseUrl) {
    localServer = await startStaticServer(OUT_DIR);
    baseUrl = localServer.url;
  }

  let browser = null;
  try {
    browser = await launchHeadlessChrome(chromePath, width, height, scale);
    const navParams = new URLSearchParams({ embed: '1' });
    if (theme) navParams.set('theme', theme);
    const targetUrl = `${baseUrl}/?${navParams.toString()}`;
    await browser.pageSend('Page.navigate', { url: targetUrl });

    // Wait for window.__diagrams.ready
    await browser.evaluate(`new Promise((resolve, reject) => {
      const deadline = Date.now() + 20000;
      const check = () => {
        if (window.__diagrams && window.__diagrams.ready) return resolve(true);
        if (Date.now() > deadline) return reject(new Error('Timed out waiting for window.__diagrams.ready'));
        setTimeout(check, 25);
      };
      check();
    })`);

    if (outExt === '.svg') {
      await browser.evaluate(`window.__diagrams.load(${JSON.stringify(primarySource)})`);
      const svg = await browser.evaluate('window.__diagrams.exportSVG()');
      mkdirSync(dirname(outPath), { recursive: true });
      writeFileSync(outPath, svg, 'utf8');
      console.error(`Rendered SVG (Chrome) -> ${outPath}`);
      return;
    }

    if (outExt === '.png') {
      await browser.evaluate(`window.__diagrams.load(${JSON.stringify(primarySource)})`);
      await browser.evaluate('document.fonts ? document.fonts.ready : Promise.resolve()');
      const pngOpts = explicitSize
        ? { scale, animateEdges: false, elapsedSec: 0, width, height }
        : { scale, animateEdges: false, elapsedSec: 0 };
      const dataUrl = await browser.evaluate(
        `(() => {
          const opts = ${JSON.stringify(pngOpts)};
          if (opts.width && opts.height) opts.camera = window.__diagrams.getCamera();
          return window.__diagrams.exportPNGDataUrl(opts);
        })()`
      );
      mkdirSync(dirname(outPath), { recursive: true });
      writeFileSync(outPath, decodePngDataUrl(dataUrl));
      console.error(`Rendered PNG (${explicitSize ? `${width}x${height} @ ${scale}x` : `bounds @ ${scale}x`}) -> ${outPath}`);
      return;
    }

    // Deterministic MP4 rendering (single diagram or multi-stage progressive reveal)
    const stages = stagesConfig
      ? stagesConfig.stages
      : [{ source: primarySource, duration, preservePositions: false, settleTicks: 240 }];
    const lockCameraToFinal = stagesConfig ? stagesConfig.lockCameraToFinal : false;

    await browser.evaluate('document.fonts ? document.fonts.ready : Promise.resolve()');
    await browser.evaluate('window.__diagrams.setElapsed(0)');

    let lockedCamera = null;
    if (lockCameraToFinal && stages.length > 0) {
      const finalStage = stages[stages.length - 1];
      await browser.evaluate(
        `window.__diagrams.load(${JSON.stringify(finalStage.source)}, { preservePositions: false, settleTicks: ${finalStage.settleTicks} })`
      );
      lockedCamera = await browser.evaluate('window.__diagrams.getCamera()');
    }

    const totalFrames = stages.reduce((sum, st) => sum + Math.max(1, Math.round(st.duration * fps)), 0);
    const t0 = performance.now();
    let frameIndex = 0;

    await encodeFramesToMp4({
      outPath,
      fps,
      allIntra: Boolean(values['all-intra']),
      async *frameGenerator() {
        for (let si = 0; si < stages.length; si++) {
          const st = stages[si];
          const stageFrames = Math.max(1, Math.round(st.duration * fps));
          await browser.evaluate(
            `window.__diagrams.load(${JSON.stringify(st.source)}, { preservePositions: ${JSON.stringify(st.preservePositions)}, settleTicks: ${st.settleTicks} })`
          );
          if (lockedCamera) {
            await browser.evaluate(`window.__diagrams.setCamera(${JSON.stringify(lockedCamera)})`);
          }
          const stageCamera = await browser.evaluate('window.__diagrams.getCamera()');
          for (let f = 0; f < stageFrames; f++) {
            const elapsedSec = frameIndex / fps;
            const dataUrl = await browser.evaluate(
              `window.__diagrams.exportPNGDataUrl({
                scale: ${scale},
                animateEdges: true,
                elapsedSec: ${elapsedSec},
                width: ${width},
                height: ${height},
                camera: ${JSON.stringify(stageCamera)}
              })`
            );
            frameIndex++;
            yield decodePngDataUrl(dataUrl);
          }
        }
      },
    });

    const elapsedMs = performance.now() - t0;
    const renderFps = totalFrames / (elapsedMs / 1000);
    console.error(
      `Rendered MP4 (${width * scale}x${height * scale}, ${totalFrames} frames @ ${fps} fps${values['all-intra'] ? ', all-intra' : ''}, ${renderFps.toFixed(1)} render fps) -> ${outPath}`
    );
  } finally {
    if (browser) await browser.close();
    if (localServer) await localServer.close();
  }
}

main().catch((err) => {
  console.error(err instanceof Error ? err.message : String(err));
  process.exitCode = 1;
});
