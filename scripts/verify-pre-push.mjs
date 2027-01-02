#!/usr/bin/env node
/**
 * Unified Pre-Push & Local Verification Gate for AG Account Switcher.
 *
 * Enforces:
 *   1. Branch governance: blocks accidental direct pushes to `main` or `develop`
 *      (unless `AG_ALLOW_PROTECTED_PUSH=1` is explicitly set for a release merge).
 *   2. Diff-aware or `--full` verification across Pure-Docs Fast-Gate
 *      (`verifyDocsFastGate`), Rust Core (`cargo fmt --check`,
 *      `cargo clippy --all-targets -- -D warnings`, `cargo test`), sidecar binary
 *      staging into `extension/bin/`, and Extension Host / Headless Chromium QA
 *      (`npm run typecheck`, `npm run typecheck:e2e`, `npm run compile -- --production`, `npm test`).
 *
 * Usage:
 *   node scripts/verify-pre-push.mjs          # Smart diff-aware verification
 *   node scripts/verify-pre-push.mjs --full   # Full Rust + Staged Binary + Extension QA
 */
import { execFileSync } from 'node:child_process';
import * as fs from 'node:fs';
import * as path from 'node:path';
import { fileURLToPath } from 'node:url';
import { areAllPathsPureDocsOrGovernance, verifyDocsFastGate } from './verify-docs-fast-gate.mjs';

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const defaultRepoRoot = path.resolve(__dirname, '..');

function captureGitRaw(targetRoot, gitArgs) {
  try {
    return execFileSync('git', gitArgs, {
      cwd: targetRoot,
      encoding: 'utf8',
      stdio: ['ignore', 'pipe', 'ignore'],
    });
  } catch {
    return null;
  }
}

function captureGitTrimmed(targetRoot, gitArgs) {
  const out = captureGitRaw(targetRoot, gitArgs);
  return out === null ? '' : out.trim();
}

/**
 * Collect all committed (against `origin/develop` / `develop` / `origin/main`
 * merge-base) and uncommitted (staged, unstaged, untracked) repository-relative
 * paths using `--no-renames -z` so:
 *   - Code-to-docs renames (`git mv core/foo.rs docs/foo.md`) emit BOTH paths
 *     and never falsely enter `DOCS-FAST-GATE`.
 *   - Leading status spaces on unstaged porcelain lines (`" M README.md"`) are
 *     never stripped by `.trim()` before `slice(3)`.
 *   - Missing base refs / unresolvable shallow `merge-base` / git command errors
 *     return `[]`, failing closed to `FULL` mode in `classifyPrePushScope`.
 */
export function collectChangedFiles(targetRoot = defaultRepoRoot, pushedRevs = []) {
  const files = new Set();
  const baseCandidates = ['origin/develop', 'develop', 'origin/main'];
  let baseRef = '';
  for (const cand of baseCandidates) {
    if (captureGitTrimmed(targetRoot, ['rev-parse', '--verify', cand])) {
      baseRef = cand;
      break;
    }
  }
  if (!baseRef) {
    return [];
  }
  const headSha = captureGitTrimmed(targetRoot, ['rev-parse', '--verify', 'HEAD']);
  if (!headSha) {
    return [];
  }
  const revsToDiff = Array.isArray(pushedRevs) && pushedRevs.length > 0 ? pushedRevs : ['HEAD'];
  let includesHead = revsToDiff.includes('HEAD') || revsToDiff.includes(headSha);

  for (const rev of revsToDiff) {
    const resolvedRev = captureGitTrimmed(targetRoot, ['rev-parse', '--verify', `${rev}^{commit}`]);
    if (!resolvedRev) {
      return [];
    }
    if (resolvedRev === headSha) {
      includesHead = true;
    }
    const mergeBase = captureGitTrimmed(targetRoot, ['merge-base', resolvedRev, baseRef]);
    if (!mergeBase) {
      return [];
    }
    const committed = captureGitRaw(targetRoot, [
      'diff',
      '--name-only',
      '--no-renames',
      '-z',
      `${mergeBase}...${resolvedRev}`,
    ]);
    if (committed === null) {
      return [];
    }
    for (const entry of committed.split('\0')) {
      if (entry) files.add(entry.replace(/\\/g, '/'));
    }
  }

  if (includesHead) {
    const uncommitted = captureGitRaw(targetRoot, ['status', '--porcelain=v1', '-z', '--no-renames']);
    if (uncommitted === null) {
      return [];
    }
    const porcelainEntries = uncommitted.split('\0');
    for (let i = 0; i < porcelainEntries.length; i++) {
      const entry = porcelainEntries[i];
      if (entry.length <= 3) continue;
      const xy = entry.slice(0, 2);
      const rel = entry.slice(3).replace(/\\/g, '/');
      if (rel) files.add(rel);
      if ((xy[0] === 'R' || xy[0] === 'C') && i + 1 < porcelainEntries.length) {
        const origRel = porcelainEntries[++i].replace(/\\/g, '/');
        if (origRel) files.add(origRel);
      }
    }
  }
  return Array.from(files);
}

/**
 * Compute verification scope (`runAll`, `pureDocsOnly`, `coreTouched`,
 * `extOrGovernanceTouched`) from `changedFiles` and `forceFull`, guaranteeing
 * zero unhandled file paths can silently exit without running a gate.
 */
export function classifyPrePushScope(changedFiles, forceFull = false) {
  const runAll = Boolean(forceFull) || !Array.isArray(changedFiles) || changedFiles.length === 0;
  const pureDocsOnly = !runAll && areAllPathsPureDocsOrGovernance(changedFiles);
  const coreTouched =
    !pureDocsOnly &&
    (runAll ||
      changedFiles.some(
        (f) =>
          f.startsWith('core/') ||
          f.startsWith('scripts/') ||
          f.startsWith('.github/workflows/') ||
          f === 'rust-toolchain.toml',
      ));
  // Exhaustive partition: any non-empty diff that is not pureDocsOnly runs
  // Suite A + Extension QA (and Rust Core too whenever coreTouched is true).
  const extOrGovernanceTouched = !pureDocsOnly;
  return { runAll, pureDocsOnly, coreTouched, extOrGovernanceTouched };
}

function runMain() {
  const repoRoot = defaultRepoRoot;
  const coreDir = path.join(repoRoot, 'core');
  const extDir = path.join(repoRoot, 'extension');
  const exeName = process.platform === 'win32' ? 'ag-switcher-core.exe' : 'ag-switcher-core';
  const stagedBinary = path.join(extDir, 'bin', exeName);

  const args = process.argv.slice(2);
  const fromHook = args.includes('--from-hook');
  let forceFull = args.includes('--full');

  function run(cmd, cmdArgs, cwd) {
    const relCwd = path.relative(repoRoot, cwd) || '.';
    console.log(`\n[verify-pre-push] (${relCwd}) ${cmd} ${cmdArgs.join(' ')}`);
    execFileSync(cmd, cmdArgs, {
      cwd,
      stdio: 'inherit',
      shell: process.platform === 'win32' && (cmd === 'npm' || cmd === 'npx'),
    });
  }

  function readHookStdinUpdates() {
    if (!fromHook || process.stdin.isTTY) {
      return [];
    }
    try {
      const raw = fs.readFileSync(0, 'utf8');
      return raw
        .split(/\r?\n/)
        .map((line) => line.trim())
        .filter(Boolean)
        .map((line) => {
          const [localRef, localSha, remoteRef, remoteSha] = line.split(/\s+/);
          return { localRef, localSha, remoteRef, remoteSha };
        });
    } catch {
      return [];
    }
  }

  // 1. Branch & Tag Governance Check (when triggered by .githooks/pre-push)
  const updates = readHookStdinUpdates();
  const zeroShaRe = /^0+$/;
  let hasNonDeleteUpdate = updates.length === 0;

  for (const upd of updates) {
    if (!upd.localSha || zeroShaRe.test(upd.localSha)) {
      continue; // Remote branch deletion; nothing local to test.
    }
    hasNonDeleteUpdate = true;

    if (
      (upd.remoteRef === 'refs/heads/main' || upd.remoteRef === 'refs/heads/develop') &&
      process.env.AG_ALLOW_PROTECTED_PUSH !== '1'
    ) {
      console.error(
        `\n[verify-pre-push] BLOCKED: Direct push to protected branch '${upd.remoteRef}' is forbidden by .agents/rules/changelog-and-release-governance.md.`,
      );
      console.error(
        'Cut a topic branch from `develop` (`feat/*`, `fix/*`, `test/*`, `ci/*`, `chore/*`, `docs/*`) and open a Pull Request instead.',
      );
      console.error(
        '(Maintainers performing an intentional release merge may set AG_ALLOW_PROTECTED_PUSH=1.)',
      );
      process.exit(1);
    }

    if (upd.remoteRef && upd.remoteRef.startsWith('refs/tags/v')) {
      forceFull = true;
    }
  }

  if (!hasNonDeleteUpdate && fromHook) {
    console.log('[verify-pre-push] Remote ref deletion only — skipping test suite.');
    process.exit(0);
  }

  // 2. Determine Touched Scope (Smart Diff vs --full)
  const pushedShas = updates
    .map((upd) => upd.localSha)
    .filter((sha) => Boolean(sha) && !zeroShaRe.test(sha));
  const changedFiles = forceFull ? [] : collectChangedFiles(repoRoot, pushedShas);
  const { runAll, pureDocsOnly, coreTouched, extOrGovernanceTouched } = classifyPrePushScope(changedFiles, forceFull);

  const startMs = Date.now();
  console.log(
    `[verify-pre-push] Mode: ${
      runAll
        ? 'FULL'
        : pureDocsOnly
          ? `DOCS-FAST-GATE (${changedFiles.length} pure docs/governance file(s))`
          : `DIFF-AWARE (${changedFiles.length} changed file(s))`
    }`,
  );

  if (pureDocsOnly) {
    const summary = verifyDocsFastGate(repoRoot);
    console.log(
      `[verify-pre-push] Verified ${summary.auditedMarkdownFiles} Markdown files, ${summary.skillsCount} skills, Dual-Changelog & Dual-License parity.`,
    );
    const elapsedDocsSec = ((Date.now() - startMs) / 1000).toFixed(1);
    console.log(`\n[verify-pre-push] PASSED in ${elapsedDocsSec}s.`);
    process.exit(0);
  }

  // 3. Rust Core Gate + Binary Staging
  if (coreTouched || !fs.existsSync(stagedBinary)) {
    run('cargo', ['fmt', '--check'], coreDir);
    run('cargo', ['clippy', '--locked', '--all-targets', '--', '-D', 'warnings'], coreDir);
    run('cargo', ['test', '--locked'], coreDir);

    run('cargo', ['build', '--locked'], coreDir);
    const builtDebug = path.join(coreDir, 'target', 'debug', exeName);
    const builtRelease = path.join(coreDir, 'target', 'release', exeName);
    const sourceBinary = fs.existsSync(builtDebug) ? builtDebug : builtRelease;
    if (!fs.existsSync(sourceBinary)) {
      console.error(`[verify-pre-push] Expected compiled core binary not found: ${sourceBinary}`);
      process.exit(1);
    }
    fs.mkdirSync(path.dirname(stagedBinary), { recursive: true });
    fs.copyFileSync(sourceBinary, stagedBinary);
    if (process.platform !== 'win32') {
      fs.chmodSync(stagedBinary, 0o755);
    }
    console.log(`[verify-pre-push] Staged sidecar -> ${path.relative(repoRoot, stagedBinary)}`);
  }

  // 4. Extension Typecheck, Production Bundle & QA Suite (Suite A + Headless Chromium Suite B)
  if (extOrGovernanceTouched) {
    if (!fs.existsSync(path.join(extDir, 'node_modules'))) {
      run('npm', ['ci', '--ignore-scripts'], extDir);
    }
    run('npm', ['run', 'typecheck'], extDir);
    run('npm', ['run', 'typecheck:e2e'], extDir);
    run('npm', ['run', 'compile', '--', '--production'], extDir);
    run('npm', ['test'], extDir);
  }

  const elapsedSec = ((Date.now() - startMs) / 1000).toFixed(1);
  console.log(`\n[verify-pre-push] PASSED in ${elapsedSec}s.`);
}

const isCliEntry =
  process.argv[1] && path.resolve(process.argv[1]) === __filename;

if (isCliEntry) {
  runMain();
}
