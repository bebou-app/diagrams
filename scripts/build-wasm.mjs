// Compiles crates/topo-wasm (pure-Rust DiagramEngine) to WebAssembly into public/wasm/
// and syncs assets/fonts/*.woff2 into public/fonts/.
// Prerequisites: rustup target add wasm32-unknown-unknown && cargo install wasm-pack
import { execSync } from 'node:child_process';
import { copyFileSync, existsSync, mkdirSync, readdirSync, rmSync } from 'node:fs';
import { dirname, join } from 'node:path';

// Put rustup's active toolchain and Homebrew rustup bin ahead of /opt/homebrew/bin
// so wasm-pack uses rustup's rustc (with wasm32-unknown-unknown std) instead of Homebrew rustc.
const env = { ...process.env };
const pathEntries = (env.PATH ?? '').split(':').filter(Boolean);
const prependPath = (dir) => {
  if (!dir || !existsSync(dir)) return;
  const idx = pathEntries.indexOf(dir);
  if (idx !== -1) pathEntries.splice(idx, 1);
  pathEntries.unshift(dir);
};

const rustupBin = '/opt/homebrew/opt/rustup/bin';
prependPath(rustupBin);

try {
  const rustupRustc = execSync('rustup which rustc', {
    encoding: 'utf8',
    stdio: ['ignore', 'pipe', 'ignore'],
    env: { ...env, PATH: pathEntries.join(':') },
  }).trim();
  if (rustupRustc && existsSync(rustupRustc)) {
    env.RUSTC = rustupRustc;
    prependPath(dirname(rustupRustc));
  }
} catch {
  // Fall back to /opt/homebrew/opt/rustup/bin or existing PATH.
}
env.PATH = pathEntries.join(':');

const has = (cmd) => {
  try {
    execSync(`${cmd} --version`, { stdio: 'ignore', env });
    return true;
  } catch {
    return false;
  }
};

// Sync runtime web fonts (assets/fonts/*.woff2 -> public/fonts/).
const fontSrcDir = 'assets/fonts';
const fontDstDir = 'public/fonts';
if (existsSync(fontSrcDir)) {
  mkdirSync(fontDstDir, { recursive: true });
  const woff2Files = readdirSync(fontSrcDir).filter((f) => f.endsWith('.woff2')).sort();
  for (const file of woff2Files) {
    copyFileSync(join(fontSrcDir, file), join(fontDstDir, file));
  }
  console.log(`✓ Synced ${woff2Files.length} font file(s) to ${fontDstDir}/`);
}

const built = existsSync('public/wasm/topo_engine_bg.wasm');
if (!has('wasm-pack') || !has('cargo')) {
  console.warn(
    `\n⚠  ${has('cargo') ? 'wasm-pack' : 'cargo'} not found: ${
      built ? 'keeping the existing public/wasm/' : 'the layout engine will not run'
    }.`
  );
  console.warn('   Install: rustup target add wasm32-unknown-unknown && cargo install wasm-pack\n');
  process.exit(process.env.CI ? 1 : 0);
}

// Override strip=false during cargo build so wasm-bindgen keeps the `target_features`
// custom section (enabling wasm-opt to auto-detect SIMD/bulk-memory); wasm-opt strips output.
execSync(
  'wasm-pack build crates/topo-wasm --target web --profile wasm-release --out-dir ../../public/wasm --out-name topo_engine --no-pack',
  {
    stdio: 'inherit',
    env: {
      ...env,
      CARGO_PROFILE_WASM_RELEASE_STRIP: 'false',
      RUSTFLAGS: `${env.RUSTFLAGS ?? ''} -C target-feature=+simd128`.trim(),
    },
  }
);

for (const f of ['.gitignore', 'package.json', 'README.md']) {
  const p = `public/wasm/${f}`;
  if (existsSync(p)) rmSync(p);
}
console.log('✓ WebAssembly engine ready in public/wasm/');
