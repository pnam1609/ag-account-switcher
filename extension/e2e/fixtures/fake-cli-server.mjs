#!/usr/bin/env node
/**
 * Sandbox Daemon Simulating `agy` CLI `Shared Server` (`--ag-fake-cli-server`)
 *
 * Registers `<sandbox>/home/.gemini/antigravity-cli/daemon/cli-server.json` (or `cli_<port>.json`),
 * speaks the Antigravity Connect-RPC HTTP JSON endpoints (`GetUserStatus`, `GetAuthStatus`,
 * `GetAllCascadeTrajectories`) on `127.0.0.1:<ephemeral>`, and supports `--respawn-cli` so a
 * sandboxed `fake-agy-launcher.{cmd,sh}` can emulate `agy server start` cleanly across 3 OSes.
 * On Gen-2+ boot, decodes `<sandbox>/home/.gemini/antigravity-cli/jetbox_summaries_proto.pb`
 * to prove `cascade_resume::preserve_cli_interrupted_cascades` preserved `RUNNING` checkpoints.
 */

import { spawn } from 'node:child_process';
import * as fs from 'node:fs';
import * as http from 'node:http';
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
const isRespawnCmd = process.argv.includes('--respawn-cli');

if (!sandboxRoot || !stateFile) {
  console.error(
    'Usage: fake-cli-server.mjs --ag-fake-cli-server --sandbox-root <dir> --state-file <json> [--respawn-cli]',
  );
  process.exit(1);
}

const __filename = fileURLToPath(import.meta.url);
const geminiDir = path.join(sandboxRoot, 'home', '.gemini');
const cliDir = path.join(geminiDir, 'antigravity-cli');
const daemonDir = path.join(cliDir, 'daemon');
const conversationsDir = path.join(cliDir, 'conversations');
fs.mkdirSync(daemonDir, { recursive: true });
fs.mkdirSync(conversationsDir, { recursive: true });

function readControlState() {
  try {
    return JSON.parse(fs.readFileSync(stateFile, 'utf8'));
  } catch {
    return {
      activeEmail: 'alpha.ultra@corp.example',
      runningCascades: [],
      expectedResumeCascades: [],
      stallGetAuthStatusMs: 0,
      refuseEmailAdoption: false,
      getAuthStatusCalls: 0,
      bootGeneration: 1,
      bootProtoRunningIds: [],
      resumedFromRunningProto: false,
      streamedChunks: [],
    };
  }
}

function writeControlState(mutator) {
  const current = readControlState();
  mutator(current);
  const tmp = `${stateFile}.tmp.${process.pid}.${Date.now()}`;
  fs.writeFileSync(tmp, JSON.stringify(current, null, 2), 'utf8');
  for (let attempt = 1; attempt <= 6; attempt++) {
    try {
      fs.renameSync(tmp, stateFile);
      return current;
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
  return current;
}

// `--respawn-cli` emulates `agy server start`: bumps generation, spawns detached Gen-2 daemon,
// waits until Gen-2 publishes its new PID/port, and exits 0 cleanly!
if (isRespawnCmd) {
  const prev = readControlState();
  const prevPid = prev.currentPid || 0;
  writeControlState((st) => {
    st.bootGeneration = (st.bootGeneration || 1) + 1;
    st.respawnCommandCalls = (st.respawnCommandCalls || 0) + 1;
  });

  const child = spawn(
    process.execPath,
    [
      __filename,
      '--ag-fake-cli-server',
      '--sandbox-root',
      sandboxRoot,
      '--state-file',
      stateFile,
    ],
    {
      env: { ...process.env, AG_SWITCHER_SANDBOX_ROOT: sandboxRoot },
      detached: true,
      stdio: 'ignore',
      windowsHide: true,
    },
  );
  child.unref();

  const deadline = Date.now() + 3_500;
  const poll = () => {
    const cur = readControlState();
    if (cur.currentPid && cur.currentPid !== prevPid && cur.currentPort > 0) {
      process.exit(0);
    }
    if (Date.now() >= deadline) {
      process.exit(0);
    }
    setTimeout(poll, 35);
  };
  poll();
} else {
  function readDiskActiveEmail() {
    try {
      const raw = JSON.parse(
        fs.readFileSync(path.join(geminiDir, 'google_accounts.json'), 'utf8'),
      );
      if (typeof raw?.active === 'string' && raw.active.includes('@')) {
        return raw.active.trim();
      }
    } catch {
      // ignore
    }
    return null;
  }

  function readVarint(buf, offset) {
    let result = 0n;
    let shift = 0n;
    let pos = offset;
    while (pos < buf.length) {
      const byte = buf[pos++];
      result |= BigInt(byte & 0x7f) << shift;
      if ((byte & 0x80) === 0) {
        return [Number(result), pos];
      }
      shift += 7n;
      if (shift > 63n) return null;
    }
    return null;
  }

  function skipProtoField(buf, offset, wireType) {
    if (wireType === 0) {
      const v = readVarint(buf, offset);
      return v ? v[1] : null;
    }
    if (wireType === 1) return offset + 8 <= buf.length ? offset + 8 : null;
    if (wireType === 2) {
      const lenPair = readVarint(buf, offset);
      if (!lenPair) return null;
      const end = lenPair[1] + lenPair[0];
      return end <= buf.length ? end : null;
    }
    if (wireType === 5) return offset + 4 <= buf.length ? offset + 4 : null;
    return null;
  }

  function summaryBlobHasActiveRunningFlags(blob) {
    let offset = 0;
    let isRunning = false;
    let notFullyIdle = false;
    while (offset < blob.length) {
      const tagPair = readVarint(blob, offset);
      if (!tagPair) return false;
      const [tag, afterTag] = tagPair;
      const wireType = tag & 7;
      const fieldNum = tag >>> 3;
      const nextOffset = skipProtoField(blob, afterTag, wireType);
      if (nextOffset === null) return false;
      if (wireType === 0) {
        const valPair = readVarint(blob, afterTag);
        if (valPair) {
          if (fieldNum === 5 && valPair[0] === 2) isRunning = true;
          if (fieldNum === 21 && valPair[0] !== 0) notFullyIdle = true;
        }
      }
      offset = nextOffset;
    }
    return isRunning && notFullyIdle;
  }

  function readRunningCascadeIdsFromJetboxProto() {
    try {
      const pbPath = path.join(cliDir, 'jetbox_summaries_proto.pb');
      if (!fs.existsSync(pbPath)) return [];
      const buf = fs.readFileSync(pbPath);
      const runningIds = [];
      let offset = 0;
      while (offset < buf.length) {
        const tagPair = readVarint(buf, offset);
        if (!tagPair) break;
        const [tag, afterTag] = tagPair;
        const wireType = tag & 7;
        const fieldNum = tag >>> 3;
        const fieldEnd = skipProtoField(buf, afterTag, wireType);
        if (fieldEnd === null) break;
        if (fieldNum === 1 && wireType === 2) {
          const lenPair = readVarint(buf, afterTag);
          if (lenPair) {
            const entryBuf = buf.subarray(lenPair[1], lenPair[1] + lenPair[0]);
            let ePos = 0;
            let key = '';
            let valBlob = null;
            while (ePos < entryBuf.length) {
              const eTagPair = readVarint(entryBuf, ePos);
              if (!eTagPair) break;
              const [eTag, eAfter] = eTagPair;
              const eWire = eTag & 7;
              const eField = eTag >>> 3;
              const eEnd = skipProtoField(entryBuf, eAfter, eWire);
              if (eEnd === null) break;
              if (eWire === 2) {
                const vLen = readVarint(entryBuf, eAfter);
                if (vLen) {
                  const slice = entryBuf.subarray(vLen[1], vLen[1] + vLen[0]);
                  if (eField === 1) key = slice.toString('utf8');
                  else if (eField === 2) valBlob = slice;
                }
              }
              ePos = eEnd;
            }
            if (key && valBlob && summaryBlobHasActiveRunningFlags(valBlob)) {
              runningIds.push(key);
            }
          }
        }
        offset = fieldEnd;
      }
      return [...new Set(runningIds)].sort();
    } catch {
      return [];
    }
  }

  const csrfToken = `e2e-cli-csrf-${process.pid}`;
  let discoveryFilePath = '';

  const bootState = writeControlState((st) => {
    const diskEmail = readDiskActiveEmail();
    if ((st.bootGeneration ?? 1) >= 2 && diskEmail) {
      st.activeEmail = diskEmail;
    }
    if ((st.bootGeneration ?? 1) >= 2) {
      const protoRunningIds = readRunningCascadeIdsFromJetboxProto();
      st.bootProtoRunningIds = protoRunningIds;
      if (Array.isArray(st.expectedResumeCascades) && st.expectedResumeCascades.length > 0) {
        const resumedIds = st.expectedResumeCascades.filter((cid) => protoRunningIds.includes(cid));
        const allExpected =
          resumedIds.length === st.expectedResumeCascades.length && resumedIds.length > 0;
        st.resumedFromRunningProto = allExpected;
        st.runningCascades = resumedIds;
        if (resumedIds.length > 0) {
          st.streamedChunks = [
            ...(st.streamedChunks || []),
            `resumed-gen${st.bootGeneration}-as-${st.activeEmail}`,
            `resumed-cascades:${resumedIds.join(',')}`,
          ];
        }
      }
    }
    st.currentPid = process.pid;
  });

  const server = http.createServer(async (req, res) => {
    let rawBody = '';
    for await (const chunk of req) {
      rawBody += chunk.toString('utf8');
    }
    const url = req.url || '';
    const st = readControlState();

    if (url.endsWith('/GetAuthStatus')) {
      if (st.stallGetAuthStatusMs && st.stallGetAuthStatusMs > 0) {
        await new Promise((r) => setTimeout(r, st.stallGetAuthStatusMs));
      }
      const updated = writeControlState((s) => {
        s.getAuthStatusCalls = (s.getAuthStatusCalls || 0) + 1;
        const diskEmail = readDiskActiveEmail();
        if (diskEmail && !s.refuseEmailAdoption) {
          s.activeEmail = diskEmail;
        }
      });
      res.writeHead(200, { 'Content-Type': 'application/json' });
      res.end(JSON.stringify({ email: updated.activeEmail, authenticated: true }));
      return;
    }

    if (url.endsWith('/GetUserStatus')) {
      res.writeHead(200, { 'Content-Type': 'application/json' });
      res.end(
        JSON.stringify({
          userStatus: {
            email: st.activeEmail,
            name: 'E2E CLI Shared Server User',
          },
        }),
      );
      return;
    }

    if (url.endsWith('/GetAllCascadeTrajectories')) {
      const summaries = {};
      for (const cid of st.runningCascades || []) {
        summaries[cid] = {
          status: 'CASCADE_RUN_STATUS_RUNNING',
          summary: `Streaming CLI Turn ${cid}`,
        };
      }
      res.writeHead(200, { 'Content-Type': 'application/json' });
      res.end(JSON.stringify({ trajectorySummaries: summaries }));
      return;
    }

    res.writeHead(200, { 'Content-Type': 'application/json' });
    res.end(JSON.stringify({ ok: true }));
  });

  server.listen(0, '127.0.0.1', () => {
    const addr = server.address();
    const port = typeof addr === 'object' && addr ? addr.port : 0;
    const st = readControlState();
    const fileName = st.fallbackFileOnly ? `cli_${port}.json` : 'cli-server.json';
    discoveryFilePath = path.join(daemonDir, fileName);
    const payload = {
      pid: process.pid,
      port,
      httpPort: port,
      httpsPort: 0,
      csrfToken,
      version: '1.6.9',
    };
    if (!st.omitExePath && st.launcherExePath) {
      payload.exePath = st.launcherExePath;
    }
    const tmp = `${discoveryFilePath}.tmp.${process.pid}.${Date.now()}`;
    fs.writeFileSync(tmp, JSON.stringify(payload, null, 2), 'utf8');
    fs.renameSync(tmp, discoveryFilePath);

    writeControlState((s) => {
      s.currentPort = port;
      s.currentPid = process.pid;
    });
    if (bootState.runningCascades?.length > 0) {
      writeControlState((s) => {
        s.streamedChunks = [
          ...(s.streamedChunks || []),
          `started-gen${s.bootGeneration || 1}-as-${s.activeEmail}`,
        ];
      });
    }
  });

  function cleanup() {
    try {
      if (discoveryFilePath && fs.existsSync(discoveryFilePath)) {
        fs.unlinkSync(discoveryFilePath);
      }
    } catch {
      // ignore
    }
    process.exit(0);
  }

  process.on('SIGTERM', cleanup);
  process.on('SIGINT', cleanup);
}
