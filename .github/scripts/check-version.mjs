#!/usr/bin/env node
// Version-consistency gate for release tags.
// Env: GITHUB_REF_NAME, or argv[2] fallback for local testing.

import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..');

function readText(rel) {
  return fs.readFileSync(path.join(ROOT, rel), 'utf8');
}

const tagRaw = process.env.GITHUB_REF_NAME ?? process.argv[2];
if (!tagRaw) {
  console.error('ERROR: missing release tag (set GITHUB_REF_NAME or pass as argv[2]).');
  process.exit(1);
}
const tagVersion = tagRaw.replace(/^v/, '');

// Root Cargo.toml [workspace.package] version
const cargoText = readText('Cargo.toml');
const sectionMatch = cargoText.match(/\[workspace\.package\]\s*\n([\s\S]*?)(?=\n\[|\s*$)/);
const cargoVersionMatch = sectionMatch ? sectionMatch[1].match(/^version\s*=\s*"([^"]+)"/m) : null;
const cargoVersion = cargoVersionMatch ? cargoVersionMatch[1] : null;

// VS Code package.json version
let vscodeVersion = null;
let packageJsonError = null;
try {
  const pkg = JSON.parse(readText('editors/vscode/package.json'));
  vscodeVersion = typeof pkg.version === 'string' ? pkg.version : null;
} catch (err) {
  packageJsonError = String(err && err.message ? err.message : err);
}

// The Studio plugin reports this version in CLIENT_HELLO so the server can let
// only the newest copy sync. It ships with the same tag, so it must match.
let pluginVersion = null;
try {
  const match = /Network\.PLUGIN_VERSION\s*=\s*"([^"]+)"/.exec(
    readText('plugin/src/Network/init.luau')
  );
  pluginVersion = match ? match[1] : null;
} catch {
  pluginVersion = null;
}

// Neovim plugin version, shown by `:Rovue version`.
let nvimVersion = null;
try {
  const match = /M\.version\s*=\s*"([^"]+)"/.exec(
    readText('editors/nvim/lua/rovue/version.lua')
  );
  nvimVersion = match ? match[1] : null;
} catch {
  nvimVersion = null;
}

// Crate manifests: must use version.workspace = true, not a hardcoded version.
const crateManifests = ['crates/rovue-core/Cargo.toml', 'crates/rovue-cli/Cargo.toml'];
const crateErrors = [];
for (const rel of crateManifests) {
  let text;
  try {
    text = readText(rel);
  } catch (err) {
    crateErrors.push(`${rel}: cannot read (${String(err && err.message ? err.message : err)})`);
    continue;
  }
  const section = text.match(/\[package\]\s*\n([\s\S]*?)(?=\n\[|\s*$)/);
  const block = section ? section[1] : text;
  if (!/^\s*version\.workspace\s*=\s*true\s*$/m.test(block)) {
    crateErrors.push(`${rel}: missing "version.workspace = true" in [package]`);
  }
  if (/^\s*version\s*=\s*"/m.test(block)) {
    crateErrors.push(`${rel}: hardcodes its own version ("version = ...") instead of version.workspace = true`);
  }
}

const values = {
  tag: tagVersion,
  cargo: cargoVersion,
  vscode: vscodeVersion,
  plugin: pluginVersion,
  nvim: nvimVersion,
};

const problems = [];
if (cargoVersion === null) problems.push('could not parse [workspace.package] version from Cargo.toml');
if (vscodeVersion === null) problems.push(`could not parse version from editors/vscode/package.json${packageJsonError ? ` (${packageJsonError})` : ''}`);
if (pluginVersion === null) problems.push('could not parse Network.PLUGIN_VERSION from plugin/src/Network/init.luau');
if (nvimVersion === null) problems.push('could not parse M.version from editors/nvim/lua/rovue/version.lua');
if (tagVersion !== cargoVersion) problems.push(`tag (${tagVersion}) != cargo (${cargoVersion})`);
if (tagVersion !== vscodeVersion) problems.push(`tag (${tagVersion}) != vscode (${vscodeVersion})`);
if (tagVersion !== pluginVersion) problems.push(`tag (${tagVersion}) != plugin (${pluginVersion})`);
if (tagVersion !== nvimVersion) problems.push(`tag (${tagVersion}) != nvim (${nvimVersion})`);
if (cargoVersion !== vscodeVersion) problems.push(`cargo (${cargoVersion}) != vscode (${vscodeVersion})`);
if (cargoVersion !== pluginVersion) problems.push(`cargo (${cargoVersion}) != plugin (${pluginVersion})`);
if (cargoVersion !== nvimVersion) problems.push(`cargo (${cargoVersion}) != nvim (${nvimVersion})`);
if (crateErrors.length > 0) problems.push(...crateErrors);

if (problems.length > 0) {
  console.error('Version consistency check FAILED:');
  for (const p of problems) console.error(`  - ${p}`);
  console.error('Found values:');
  console.error(`  tag:     ${tagVersion}`);
  console.error(`  cargo:   ${cargoVersion ?? '(unparsed)'}`);
  console.error(`  vscode:  ${vscodeVersion ?? '(unparsed)'}`);
  console.error(`  plugin:  ${pluginVersion ?? '(unparsed)'}`);
  console.error(`  nvim:    ${nvimVersion ?? '(unparsed)'}`);
  process.exit(1);
}

console.log('Version consistency check OK');
console.log(`  tag:     ${tagVersion}`);
console.log(`  cargo:   ${cargoVersion}`);
console.log(`  vscode:  ${vscodeVersion}`);
console.log(`  nvim:    ${nvimVersion}`);
process.exit(0);
