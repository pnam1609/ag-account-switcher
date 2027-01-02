#!/usr/bin/env node
/**
 * Release & Marketplace Configuration CLI for AG Account Switcher.
 *
 * Usage examples:
 *   1. Set your official Publisher ID & GitHub Repo once registered:
 *      node scripts/release.mjs --publisher your-publisher-id --repo your-org/ag-account-switcher
 *
 *   2. Bump version atomically across Rust Core (+ Cargo.lock) + VS Code Extension + Changelogs:
 *      node scripts/release.mjs 1.0.1
 *
 *   3. Do both at once:
 *      node scripts/release.mjs 1.0.0 --publisher your-publisher-id --repo your-org/ag-account-switcher
 */

import * as fs from 'node:fs';
import * as path from 'node:path';
import { fileURLToPath } from 'node:url';

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const repoRoot = path.resolve(__dirname, '..');

const SEMVER_RE = /^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?$/;
const REPO_SLUG_RE = /^[A-Za-z0-9_.-]+\/[A-Za-z0-9_.-]+$/;
const PUBLISHER_RE = /^[a-z0-9][a-z0-9-]{1,62}$/i;

/**
 * Deterministically update a single root package's `version = "..."` entry in `Cargo.lock`
 * without altering any other dependency stanza or changing line endings.
 */
export function syncCargoLockPackageVersion(lockRaw, packageName, nextVersion) {
  if (!SEMVER_RE.test(String(nextVersion || ''))) {
    throw new Error(`Invalid SemVer "${nextVersion}" for Cargo.lock sync.`);
  }
  const eol = lockRaw.includes('\r\n') ? '\r\n' : '\n';
  const lines = lockRaw.split(/\r?\n/);
  const targetNameLine = `name = "${packageName}"`;
  let inPackageBlock = false;
  let inTargetPackage = false;
  let replacedCount = 0;

  for (let i = 0; i < lines.length; i++) {
    const trimmed = lines[i].trim();
    if (trimmed === '[[package]]') {
      inPackageBlock = true;
      inTargetPackage = false;
      continue;
    }
    if (trimmed.startsWith('[')) {
      inPackageBlock = false;
      inTargetPackage = false;
      continue;
    }
    if (!inPackageBlock) continue;

    if (trimmed === targetNameLine) {
      inTargetPackage = true;
      continue;
    }
    if (inTargetPackage && /^version\s*=\s*"[^"]*"$/.test(trimmed)) {
      lines[i] = `version = "${nextVersion}"`;
      replacedCount++;
      inTargetPackage = false;
    }
  }

  if (replacedCount !== 1) {
    throw new Error(
      `Expected exactly 1 [[package]] entry for "${packageName}" in Cargo.lock, found ${replacedCount}.`,
    );
  }
  return lines.join(eol);
}

function parseArgs(argv) {
  let version = null;
  let publisher = null;
  let repo = null;

  for (let i = 0; i < argv.length; i++) {
    const arg = argv[i];
    if (arg === '--publisher' && argv[i + 1]) {
      publisher = argv[++i].trim();
    } else if (arg === '--repo' && argv[i + 1]) {
      repo = argv[++i].trim().replace(/^https?:\/\/github\.com\//i, '').replace(/\.git$/i, '');
    } else if (arg === '-h' || arg === '--help') {
      printUsage();
      process.exit(0);
    } else if (!arg.startsWith('--') && !version) {
      version = arg.replace(/^v/, '').trim();
    } else {
      throw new Error(`Unrecognized argument: ${arg}`);
    }
  }

  return { version, publisher, repo };
}

function printUsage() {
  console.log(
    [
      'Usage:',
      '  node scripts/release.mjs [version] [--publisher <id>] [--repo <owner/name>]',
      '',
      'Examples:',
      '  node scripts/release.mjs --publisher myname --repo myname/ag-account-switcher',
      '  node scripts/release.mjs 1.0.1',
    ].join('\n'),
  );
}

function runCli() {
  const { version, publisher, repo } = parseArgs(process.argv.slice(2));

  if (!version && !publisher && !repo) {
    printUsage();
    process.exit(1);
  }

  if (version && !SEMVER_RE.test(version)) {
    throw new Error(`Invalid SemVer "${version}". Expected format like 1.0.1 or 1.1.0-beta.1`);
  }
  if (publisher && !PUBLISHER_RE.test(publisher)) {
    throw new Error(`Invalid Marketplace publisher ID "${publisher}".`);
  }
  if (repo && !REPO_SLUG_RE.test(repo)) {
    throw new Error(`Invalid GitHub repository slug "${repo}". Expected "owner/repo".`);
  }

  // 1. Update extension/package.json (+ package-lock.json top-level version if present)
  const pkgPath = path.join(repoRoot, 'extension', 'package.json');
  const pkg = JSON.parse(fs.readFileSync(pkgPath, 'utf8'));

  if (version) {
    pkg.version = version;
  }
  if (publisher) {
    pkg.publisher = publisher;
  }
  if (repo) {
    const baseUrl = `https://github.com/${repo}`;
    pkg.repository = { type: 'git', url: `${baseUrl}.git` };
    pkg.homepage = `${baseUrl}#readme`;
    pkg.bugs = { url: `${baseUrl}/issues` };
  }
  fs.writeFileSync(pkgPath, `${JSON.stringify(pkg, null, 2)}\n`, 'utf8');
  console.log(`Updated extension/package.json -> ${pkg.publisher}.${pkg.name}@${pkg.version}`);

  const pkgLockPath = path.join(repoRoot, 'extension', 'package-lock.json');
  if (fs.existsSync(pkgLockPath)) {
    const lock = JSON.parse(fs.readFileSync(pkgLockPath, 'utf8'));
    lock.version = pkg.version;
    lock.name = pkg.name;
    if (lock.packages && lock.packages['']) {
      lock.packages[''].version = pkg.version;
      lock.packages[''].name = pkg.name;
      if (pkg.license) {
        lock.packages[''].license = pkg.license;
      }
    }
    fs.writeFileSync(pkgLockPath, `${JSON.stringify(lock, null, 2)}\n`, 'utf8');
    console.log(`Updated extension/package-lock.json -> v${pkg.version}`);
  }

  // 2. Update core/Cargo.toml (+ core/Cargo.lock root package version for --locked builds)
  const cargoPath = path.join(repoRoot, 'core', 'Cargo.toml');
  let cargoToml = fs.readFileSync(cargoPath, 'utf8');
  if (version) {
    cargoToml = cargoToml.replace(/^version\s*=\s*"[^"]+"/m, `version = "${version}"`);
  }
  if (repo) {
    const baseUrl = `https://github.com/${repo}`;
    cargoToml = cargoToml
      .replace(/^repository\s*=\s*"[^"]+"/m, `repository = "${baseUrl}"`)
      .replace(/^homepage\s*=\s*"[^"]+"/m, `homepage = "${baseUrl}#readme"`);
  }
  fs.writeFileSync(cargoPath, cargoToml, 'utf8');
  console.log('Updated core/Cargo.toml');

  const cargoLockPath = path.join(repoRoot, 'core', 'Cargo.lock');
  if (version && fs.existsSync(cargoLockPath)) {
    const rawCargoLock = fs.readFileSync(cargoLockPath, 'utf8');
    const updatedCargoLock = syncCargoLockPackageVersion(rawCargoLock, 'ag-switcher-core', version);
    fs.writeFileSync(cargoLockPath, updatedCargoLock, 'utf8');
    console.log(`Updated core/Cargo.lock -> ag-switcher-core v${version}`);
  }

  // 3. Update raw.githubusercontent.com image URLs in extension/README.md when --repo is provided
  const extReadmePath = path.join(repoRoot, 'extension', 'README.md');
  if (repo && fs.existsSync(extReadmePath)) {
    const rawReadme = fs.readFileSync(extReadmePath, 'utf8');
    const updatedReadme = rawReadme.replace(
      /https:\/\/raw\.githubusercontent\.com\/[A-Za-z0-9_.-]+\/[A-Za-z0-9_.-]+\/main\/docs\/images\//g,
      `https://raw.githubusercontent.com/${repo}/main/docs/images/`,
    );
    if (updatedReadme !== rawReadme) {
      fs.writeFileSync(extReadmePath, updatedReadme, 'utf8');
      console.log(`Updated Marketplace image URLs in extension/README.md -> ${repo}`);
    }
  }

  // 4. Synchronize root CHANGELOG.md -> extension/CHANGELOG.md and LICENSE -> extension/LICENSE
  const rootChangelog = path.join(repoRoot, 'CHANGELOG.md');
  const extChangelog = path.join(repoRoot, 'extension', 'CHANGELOG.md');
  if (fs.existsSync(rootChangelog)) {
    fs.copyFileSync(rootChangelog, extChangelog);
    console.log('Synchronized CHANGELOG.md -> extension/CHANGELOG.md');
  }
  const rootLicense = path.join(repoRoot, 'LICENSE');
  const extLicense = path.join(repoRoot, 'extension', 'LICENSE');
  if (fs.existsSync(rootLicense)) {
    fs.copyFileSync(rootLicense, extLicense);
    console.log('Synchronized LICENSE -> extension/LICENSE');
  }

  const activeVersion = pkg.version;
  console.log('\nNext steps to trigger automated 6-platform CI/CD & Marketplace auto-update:');
  console.log('  1. Verify locally:   node scripts/build-local.mjs --package && cd extension && npm test && cd ..');
  console.log(`  2. Commit changes:   git add -A && git commit -m "chore(release): v${activeVersion}"`);
  console.log(`  3. Push tag:         git tag -a v${activeVersion} -m "Release v${activeVersion}" && git push origin main --follow-tags`);
}

if (process.argv[1] && path.resolve(process.argv[1]) === __filename) {
  runCli();
}
