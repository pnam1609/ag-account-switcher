#!/usr/bin/env node
/**
 * Read-Only Pre/Post Manual Smoke Doctor for AG Account Switcher.
 *
 * Automates invariant verification around the ~7% `[HUMAN-MANUAL]` release checks
 * (live Google OAuth sign-in, live Antigravity IDE active-cascade turn continuation,
 * live Antigravity Desktop hot-switch, and OS Keychain / WSL2 interop) so human
 * manual testing takes < 10 minutes with deterministic PASS/FAIL evidence.
 *
 * Modes:
 *   node scripts/qa-manual-doctor.mjs           # Run read-only workstation & vault invariant audit
 *   node scripts/qa-manual-doctor.mjs --before  # Capture pre-switch PID/vscdb/account baseline
 *   node scripts/qa-manual-doctor.mjs --after   # Verify zero window closes, offline-only vscdb & vault safety
 */
import { execFileSync } from 'node:child_process';
import * as fs from 'node:fs';
import * as os from 'node:os';
import * as path from 'node:path';
import { fileURLToPath } from 'node:url';

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const repoRoot = path.resolve(__dirname, '..');
const extDir = path.join(repoRoot, 'extension');
const snapshotFile = path.join(os.tmpdir(), 'ag-switcher-manual-smoke-baseline.json');

const cliArgs = process.argv.slice(2);
if (cliArgs.includes('--help') || cliArgs.includes('-h')) {
  console.log(
    [
      'AG Account Switcher — Manual Smoke Doctor',
      '',
      'Usage:',
      '  node scripts/qa-manual-doctor.mjs           Run read-only live vault, keyring-file & sidecar audit',
      '  node scripts/qa-manual-doctor.mjs --before  Record pre-switch baseline before clicking Switch in IDE',
      '  node scripts/qa-manual-doctor.mjs --after   Compare post-switch state against baseline invariants',
    ].join('\n'),
  );
  process.exit(0);
}

const SECRET_RE = /\b(?:ya29\.[A-Za-z0-9._-]{12,}|1\/\/[A-Za-z0-9._-]{12,}|eyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}|GOCSPX-[A-Za-z0-9_-]{12,})/;

function resolveCoreBinary() {
  const exe = process.platform === 'win32' ? 'ag-switcher-core.exe' : 'ag-switcher-core';
  const platDir = `${process.platform}-${process.arch}`;
  const candidates = [
    path.join(extDir, 'bin', platDir, exe),
    path.join(extDir, 'bin', exe),
    path.join(repoRoot, 'core', 'target', 'release', exe),
    path.join(repoRoot, 'core', 'target', 'debug', exe),
  ];
  return candidates.find((p) => fs.existsSync(p)) || null;
}

function invokeCoreJson(binPath, subArgs) {
  const raw = execFileSync(binPath, ['--json', ...subArgs], {
    cwd: repoRoot,
    encoding: 'utf8',
    timeout: 15_000,
    windowsHide: true,
    stdio: ['ignore', 'pipe', 'pipe'],
  });
  const trimmed = raw.trim();
  const lines = trimmed.split(/\r?\n/);
  if (lines.length !== 1) {
    throw new Error(`Expected 1 JSON line for '${subArgs.join(' ')}', got ${lines.length}`);
  }
  if (SECRET_RE.test(trimmed)) {
    throw new Error(`ZERO-SECRET VIOLATION: raw token pattern detected in '${subArgs[0]}' stdout`);
  }
  const parsed = JSON.parse(lines[0]);
  if (!parsed.ok) {
    throw new Error(`Sidecar error [${parsed.error?.code}]: ${parsed.error?.message}`);
  }
  return parsed.data;
}

function getRoamingBase() {
  if (process.platform === 'win32') {
    return process.env.APPDATA || path.join(os.homedir(), 'AppData', 'Roaming');
  }
  if (process.platform === 'darwin') {
    return path.join(os.homedir(), 'Library', 'Application Support');
  }
  return path.join(os.homedir(), '.config');
}

function statVscdbFiles() {
  const base = getRoamingBase();
  const folders = ['Antigravity IDE', 'antigravity-ide', 'Antigravity', 'Code', 'Cursor'];
  const out = {};
  for (const folder of folders) {
    const db = path.join(base, folder, 'User', 'globalStorage', 'state.vscdb');
    if (fs.existsSync(db)) {
      const st = fs.statSync(db);
      out[folder] = { path: db, mtimeMs: st.mtimeMs, size: st.size };
    }
  }
  return out;
}

let passCount = 0;
let failCount = 0;

function check(label, fn) {
  try {
    const note = fn();
    passCount++;
    console.log(`  PASS  ${label}${note ? ` (${note})` : ''}`);
  } catch (err) {
    failCount++;
    console.error(`  FAIL  ${label}: ${err instanceof Error ? err.message : String(err)}`);
  }
}

const bin = resolveCoreBinary();
if (!bin) {
  console.error(
    'Compiled ag-switcher-core binary not found. Run `node scripts/build-local.mjs` or `node scripts/verify-pre-push.mjs --full` first.',
  );
  process.exit(1);
}

console.log(`Using sidecar binary: ${bin}\n`);

const pkg = JSON.parse(fs.readFileSync(path.join(extDir, 'package.json'), 'utf8'));
let pingData = null;
let listData = null;
let hubData = null;

check('[INV-01] Sidecar ping --json & SemVer parity with extension/package.json', () => {
  pingData = invokeCoreJson(bin, ['ping']);
  if (pingData.version !== pkg.version) {
    throw new Error(`Version mismatch: core=${pingData.version} vs extension=${pkg.version}`);
  }
  return `v${pingData.version} on ${pingData.os}-${pingData.arch}, accounts=${pingData.account_count}`;
});

check('[INV-02] Sidecar list --json & hub-status --json zero-secret DTO contract', () => {
  listData = invokeCoreJson(bin, ['list']);
  hubData = invokeCoreJson(bin, ['hub-status']);
  return `listed=${listData.accounts.length}, live_hub_found=${(hubData.hubs?.length ?? 0) > 0}`;
});

check('[INV-03] Vault at-rest encryption (`agsv3:`) & zero stuck `.vault.lock`', () => {
  const vaultDir = pingData?.vault_dir;
  if (!vaultDir || !fs.existsSync(vaultDir)) {
    return 'vault directory not initialized yet';
  }
  const lockPath = path.join(vaultDir, '.vault.lock');
  if (fs.existsSync(lockPath)) {
    const ageMs = Date.now() - fs.statSync(lockPath).mtimeMs;
    if (ageMs > 3500) {
      throw new Error(`Stuck .vault.lock detected (age ${(ageMs / 1000).toFixed(1)}s)`);
    }
  }
  const accountsDir = path.join(vaultDir, 'accounts');
  let checkedProfiles = 0;
  if (fs.existsSync(accountsDir)) {
    for (const entry of fs.readdirSync(accountsDir)) {
      if (!entry.endsWith('.json') || entry.startsWith('.')) continue;
      const raw = fs.readFileSync(path.join(accountsDir, entry), 'utf8');
      const doc = JSON.parse(raw);
      for (const [track, grant] of Object.entries(doc.grants || {})) {
        for (const field of ['access_token', 'refresh_token', 'id_token']) {
          const val = grant?.[field];
          if (typeof val === 'string' && val.length > 0 && !val.startsWith('agsv3:')) {
            throw new Error(`Unsealed plaintext ${field} in ${entry} (${track})`);
          }
        }
      }
      checkedProfiles++;
    }
  }
  const peersPath = path.join(vaultDir, '.reconnect-peers.json');
  if (fs.existsSync(peersPath)) {
    const peersRaw = fs.readFileSync(peersPath, 'utf8');
    if (SECRET_RE.test(peersRaw)) {
      throw new Error('Secret pattern leaked inside .reconnect-peers.json');
    }
  }
  return `verified ${checkedProfiles} encrypted profile file(s)`;
});

check('[INV-04] `~/.gemini/` cross-slot file hygiene & POSIX 0600 permissions', () => {
  const geminiDir = path.join(os.homedir(), '.gemini');
  if (!fs.existsSync(geminiDir)) {
    return '~/.gemini not present';
  }
  const filesToCheck = [
    path.join(geminiDir, 'jetski-standalone-oauth-token-unified'),
    path.join(geminiDir, 'jetski-standalone-oauth-token'),
    path.join(geminiDir, 'oauth_creds.json'),
  ].filter((f) => fs.existsSync(f));

  if (process.platform !== 'win32') {
    for (const f of filesToCheck) {
      const mode = fs.statSync(f).mode & 0o777;
      if ((mode & 0o077) !== 0) {
        throw new Error(`Insecure permissions 0o${mode.toString(8)} on ${f} (expected 0600)`);
      }
    }
  }
  return `inspected ${filesToCheck.length} credential fallback file(s)`;
});

if (cliArgs.includes('--before')) {
  const baseline = {
    capturedAt: new Date().toISOString(),
    clients: listData?.clients || {},
    hub: hubData || {},
    vscdb: statVscdbFiles(),
  };
  fs.writeFileSync(snapshotFile, JSON.stringify(baseline, null, 2), 'utf8');
  console.log(`\nSaved pre-switch baseline -> ${snapshotFile}`);
  console.log('Perform your manual UI switch now, then run: node scripts/qa-manual-doctor.mjs --after');
} else if (cliArgs.includes('--after')) {
  check('[INV-05] Post-switch comparison against `--before` baseline', () => {
    if (!fs.existsSync(snapshotFile)) {
      throw new Error(`Baseline not found at ${snapshotFile}. Run with --before first.`);
    }
    const before = JSON.parse(fs.readFileSync(snapshotFile, 'utf8'));
    const afterClients = listData?.clients || {};
    const afterVscdb = statVscdbFiles();

    // 1. Stopped clients must NOT auto-launch (Core Invariant #1)
    for (const key of ['ide', 'classic']) {
      if (before.clients?.[key]?.running === false && afterClients?.[key]?.running === true) {
        throw new Error(`Core Invariant #1 violated: stopped client '${key}' auto-launched during switch`);
      }
      if (before.clients?.[key]?.running === true && afterClients?.[key]?.running === false) {
        throw new Error(`Core Invariant #2/#3 violated: running client '${key}' window closed during switch`);
      }
    }

    // 2. Running Desktop (`Antigravity`) state.vscdb must NOT be mutated while open in RAM (Core Invariant #4)
    if (before.clients?.classic?.running && afterClients?.classic?.running) {
      const bDb = before.vscdb?.Antigravity;
      const aDb = afterVscdb?.Antigravity;
      if (bDb && aDb && aDb.mtimeMs !== bDb.mtimeMs) {
        throw new Error('Core Invariant #4 violated: running Antigravity Desktop state.vscdb was mutated while open');
      }
    }

    return 'running windows stayed open, stopped apps stayed closed, offline-only SQLite respected';
  });
}

console.log(`\nDoctor summary: ${passCount} passed, ${failCount} failed.`);
if (failCount > 0) {
  process.exit(1);
}
