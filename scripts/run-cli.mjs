#!/usr/bin/env node
// Thin wrapper launching the native Rust CLI (`target/release/bebou-diagrams`),
// building it automatically if missing, and forwarding all CLI arguments.
import { spawnSync } from 'node:child_process';
import { existsSync } from 'node:fs';
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const bin = resolve(root, 'target/release/bebou-diagrams');

if (!existsSync(bin)) {
  const build = spawnSync('cargo', ['build', '--release', '--bin', 'bebou-diagrams'], {
    cwd: root,
    stdio: 'inherit',
  });
  if (build.status !== 0) process.exit(build.status ?? 1);
}

const run = spawnSync(bin, process.argv.slice(2), { cwd: process.cwd(), stdio: 'inherit' });
process.exit(run.status ?? 0);
