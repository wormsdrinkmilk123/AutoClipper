'use strict';

const { spawnSync } = require('node:child_process');
const { homedir } = require('node:os');
const path = require('node:path');

require('./cargo-notices.cjs');

const root = path.resolve(__dirname, '..');
const unitSeparator = '\x1f';
const flags = process.env.CARGO_ENCODED_RUSTFLAGS !== undefined
  ? process.env.CARGO_ENCODED_RUSTFLAGS.split(unitSeparator).filter(Boolean)
  : (process.env.RUSTFLAGS || '').trim().split(/\s+/u).filter(Boolean);

// Source paths can appear in Rust diagnostics embedded in the public executable.
const localPaths = [
  [homedir(), '/build/home'],
  [process.env.CARGO_HOME || path.join(homedir(), '.cargo'), '/build/cargo'],
  [process.env.RUSTUP_HOME || path.join(homedir(), '.rustup'), '/build/rustup'],
  [root, '/build/autoclipper'],
];
for (const [directory, replacement] of localPaths) {
  const nativePath = path.resolve(directory);
  const variants = new Set([nativePath, nativePath.replaceAll('\\', '/')]);
  if (process.platform === 'win32' && /^[A-Za-z]:/.test(nativePath)) variants.add(`\\\\?\\${nativePath}`);
  for (const prefix of variants) flags.push('--remap-path-prefix', `${prefix}=${replacement}`);
}

const cli = path.join(path.dirname(require.resolve('@tauri-apps/cli/package.json')), 'tauri.js');
const result = spawnSync(process.execPath, [cli, 'build', '--bundles', 'nsis', '--', '--locked'], {
  cwd: root,
  env: { ...process.env, CARGO_ENCODED_RUSTFLAGS: flags.join(unitSeparator) },
  stdio: 'inherit',
  windowsHide: true,
});
if (result.error) throw result.error;
process.exitCode = result.status ?? 1;
