#!/usr/bin/env node
import { execFileSync } from 'node:child_process';
import * as fs from 'node:fs';
import * as path from 'node:path';
import { fileURLToPath } from 'node:url';

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const repoRoot = path.resolve(__dirname, '..');
const coreDir = path.join(repoRoot, 'core');
const extDir = path.join(repoRoot, 'extension');

const isDebug = process.argv.includes('--debug');
const shouldPackage = process.argv.includes('--package');
const profile = isDebug ? 'debug' : 'release';

const exeName = process.platform === 'win32' ? 'ag-switcher-core.exe' : 'ag-switcher-core';
const vsceTarget = resolveVsceTarget(process.platform, process.arch);

function resolveVsceTarget(platform, arch) {
  const map = {
    'win32-x64': 'win32-x64',
    'win32-arm64': 'win32-arm64',
    'darwin-arm64': 'darwin-arm64',
    'darwin-x64': 'darwin-x64',
    'linux-x64': 'linux-x64',
    'linux-arm64': 'linux-arm64',
  };
  return map[`${platform}-${arch}`];
}

function run(cmd, args, cwd) {
  console.log(`\n> (${path.relative(repoRoot, cwd) || '.'}) ${cmd} ${args.join(' ')}`);
  execFileSync(cmd, args, {
    cwd,
    stdio: 'inherit',
    shell: process.platform === 'win32' && (cmd === 'npm' || cmd === 'npx'),
  });
}

// 1. Build Rust core
const cargoArgs = isDebug ? ['build', '--locked'] : ['build', '--release', '--locked'];
run('cargo', cargoArgs, coreDir);

// 2. Stage compiled Rust binary into a clean extension/bin/ directory
const builtBinary = path.join(coreDir, 'target', profile, exeName);
if (!fs.existsSync(builtBinary)) {
  throw new Error(`Expected built binary not found: ${builtBinary}`);
}
const binDir = path.join(extDir, 'bin');
fs.rmSync(binDir, { recursive: true, force: true, maxRetries: 3 });
fs.mkdirSync(binDir, { recursive: true });
const stagedBinary = path.join(binDir, exeName);
fs.copyFileSync(builtBinary, stagedBinary);
if (process.platform !== 'win32') {
  fs.chmodSync(stagedBinary, 0o755);
}
console.log(`Staged core binary -> ${path.relative(repoRoot, stagedBinary)}`);

// 3. Compile TypeScript extension bundle
const compileArgs = isDebug ? ['run', 'compile'] : ['run', 'compile', '--', '--production'];
run('npm', compileArgs, extDir);

// 4. Optional platform-specific .vsix packaging
if (shouldPackage) {
  const pkgArgs = ['--no-install', 'vsce', 'package', '--no-dependencies'];
  if (vsceTarget) {
    pkgArgs.push('--target', vsceTarget);
  }
  run('npx', pkgArgs, extDir);
}

console.log('\nBuild completed successfully.');
