'use strict';

const { execFileSync } = require('node:child_process');
const { createHash } = require('node:crypto');
const { existsSync, mkdirSync, readFileSync, readdirSync, statSync, writeFileSync } = require('node:fs');
const path = require('node:path');

const root = path.resolve(__dirname, '..');
const manifest = path.join(root, 'src-tauri', 'Cargo.toml');
const metadata = JSON.parse(execFileSync('cargo', [
  'metadata', '--locked', '--format-version', '1', '--manifest-path', manifest,
  '--features', 'custom-protocol', '--filter-platform', 'x86_64-pc-windows-msvc',
], { encoding: 'utf8', maxBuffer: 20 * 1024 * 1024, windowsHide: true }));

const packages = metadata.packages.filter((pkg) => pkg.source).sort((left, right) => (
  left.name.localeCompare(right.name, 'en') || left.version.localeCompare(right.version, 'en')
));
const notices = new Map();
const rows = [];

for (const pkg of packages) {
  const directory = path.dirname(pkg.manifest_path);
  const names = readdirSync(directory).filter((name) => /^(license|licence|copying|copyright|notice)(?:[. _-]|$)/i.test(name));
  if (pkg.license_file) names.push(pkg.license_file);
  const references = [];
  for (const name of [...new Set(names)].sort()) {
    const file = path.resolve(directory, name);
    if (path.relative(directory, file).startsWith('..') || !existsSync(file) || !statSync(file).isFile()) continue;
    const contents = readFileSync(file, 'utf8').replace(/\r\n/g, '\n').trim();
    if (!contents) continue;
    const key = createHash('sha256').update(contents).digest('hex');
    if (!notices.has(key)) notices.set(key, { number: notices.size + 1, contents });
    references.push(notices.get(key).number);
  }
  const details = references.length ? ` | text ${[...new Set(references)].join(', ')}` : '';
  rows.push(`${pkg.name} ${pkg.version} | ${pkg.license || 'See supplied license text'}${details}`);
}

const sections = [
  'AutoClipper Windows x64 third-party notices',
  'This list covers the Rust dependencies in the locked build graph. Each package is listed with its declared license expression and any license, copyright or notice text present in that published package. FFmpeg, FFprobe and yt-dlp are installed separately.',
  rows.join('\n'),
  ...[...notices.values()].map(({ number, contents }) => `===== TEXT ${number} =====\n\n${contents}`),
];
const destination = path.join(root, 'notices');
mkdirSync(destination, { recursive: true });
const output = path.join(destination, 'THIRD_PARTY_NOTICES.txt');
const contents = `${sections.join('\n\n')}\n`;
if (!existsSync(output) || readFileSync(output, 'utf8') !== contents) writeFileSync(output, contents);
