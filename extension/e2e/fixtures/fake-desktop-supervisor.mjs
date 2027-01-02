#!/usr/bin/env node
/**
 * Sandbox Supervisor Simulating `Antigravity Desktop` (`AG App` v2.42+) `dist/languageServer.js`
 *
 * Spawns `fake-agy-hub.mjs --ag-fake-hub --ag-fake-desktop-hub` as a child process outside VS Code's
 * Electron tree so `ag-switcher-core` classifies it as `HubHostKind::DesktopApp`.
 * When `ag-switcher-core` terminates the child LS (Windows self-restart exit code `42` or Unix graceful `SIGTERM`),
 * this supervisor records `{ exitCode, exitSignal, atMs }` into `stateFile`, removes the stale
 * `hub_<port>.json`, increments `bootGeneration`, and immediately respawns Gen-2 (`0ms` on exit 42)
 * so Gen-2 reads `agyhub_summaries_proto.pb` and resumes active Desktop cascades automatically.
 */

import { spawn } from 'node:child_process';
import * as fs from 'node:fs';
import * as path from 'node:path';
import { fileURLToPath } from 'node:url';

function findArg(flag) {
  const idx = process.argv.indexOf(flag);
  if (idx !== -1 && idx + 1 < process.argv.length) {
    return process.argv[idx + 1];
  }
  const pref = `${flag}=`;
  const hit = process.argv.find((a) => a.startsWith(pref));
  return hit ? hit.slice(pref.length) : undefined;
}

const sandboxRoot = findArg('--sandbox-root');
const stateFile = findArg('--state-file');
const hubSlot = findArg('--hub-slot') || 'ag-app';

if (!sandboxRoot || !stateFile) {
  console.error(
    'Usage: fake-desktop-supervisor.mjs --sandbox-root <dir> --state-file <json> [--hub-slot ag-app]',
  );
  process.exit(1);
}

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const fakeHubScript = path.join(__dirname, 'fake-agy-hub.mjs');
const daemonDir = path.join(sandboxRoot, 'home', '.gemini', 'antigravity', 'daemon');
fs.mkdirSync(daemonDir, { recursive: true });

let stopping = false;
let child = null;

function readState() {
  try {
    return JSON.parse(fs.readFileSync(stateFile, 'utf8'));
  } catch {
    return {
      activeEmail: 'alpha.ultra@corp.example',
      bootGeneration: 1,
      exitHistory: [],
    };
  }
}

function writeState(mutator) {
  const curr = readState();
  mutator(curr);
  const tmp = `${stateFile}.sup.tmp.${process.pid}.${Date.now()}`;
  fs.writeFileSync(tmp, JSON.stringify(curr, null, 2), 'utf8');
  for (let attempt = 1; attempt <= 6; attempt++) {
    try {
      fs.renameSync(tmp, stateFile);
      return curr;
    } catch {
      if (attempt === 6) {
        try {
          fs.rmSync(tmp, { force: true });
        } catch {
          // ignore
        }
      }
    }
  }
  return curr;
}

function removeStaleHubFile(port) {
  if (!port || port <= 0) return;
  try {
    fs.rmSync(path.join(daemonDir, `hub_${port}.json`), { force: true });
  } catch {
    // ignore
  }
}

function launchChild() {
  if (stopping) return;
  const proc = spawn(
    process.execPath,
    [
      fakeHubScript,
      '--ag-fake-hub',
      '--ag-fake-desktop-hub',
      '--sandbox-root',
      sandboxRoot,
      '--state-file',
      stateFile,
      '--hub-slot',
      hubSlot,
    ],
    {
      env: { ...process.env, AG_SWITCHER_SANDBOX_ROOT: sandboxRoot },
      stdio: 'ignore',
      windowsHide: true,
    },
  );
  child = proc;

  proc.on('exit', (code, signal) => {
    if (child === proc) {
      child = null;
    }
    const prev = readState();
    removeStaleHubFile(prev.currentPort);
    if (stopping) {
      return;
    }
    writeState((st) => {
      st.exitHistory = [
        ...(Array.isArray(st.exitHistory) ? st.exitHistory : []),
        { exitCode: code, exitSignal: signal, atMs: Date.now() },
      ];
      st.lastExitCode = code;
      st.lastExitSignal = signal;
      st.bootGeneration = (st.bootGeneration || 1) + 1;
      st.currentPort = 0;
      st.currentPid = 0;
    });
    // Mirror AG App `dist/languageServer.js`: 0ms immediate respawn on exit code 42 (Win32) or Unix SIGTERM/exit-0/SIGKILL
    const delayMs = code === 42 || code === 0 || signal === 'SIGTERM' || signal === 'SIGKILL' ? 0 : 120;
    setTimeout(launchChild, delayMs);
  });
}

function shutdown() {
  stopping = true;
  const st = readState();
  if (child && !child.killed) {
    try {
      child.kill('SIGKILL');
    } catch {
      // ignore
    }
  }
  removeStaleHubFile(st.currentPort);
  process.exit(0);
}

process.on('SIGTERM', shutdown);
process.on('SIGINT', shutdown);

writeState((st) => {
  st.supervisorPid = process.pid;
  if (!Array.isArray(st.exitHistory)) {
    st.exitHistory = [];
  }
});
launchChild();
