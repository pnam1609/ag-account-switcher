#!/usr/bin/env node
/**
 * Sandbox Child Daemon Simulating `agy --hub` (`--ag-fake-hub`)
 *
 * Speaks the real Antigravity Connect-RPC HTTP JSON protocol on `127.0.0.1:<ephemeral>` and
 * registers `<sandbox>/home/.gemini/antigravity/daemon/hub_<port>.json`:
 *   - `Case 2` (Idle Window): handles `GetAuthStatus`, adopting the newly switched active email
 *     from `<sandbox>/home/.gemini/google_accounts.json` with 0 process restarts (or stalling when
 *     `stallGetAuthStatusMs > 0` to test Case 2 -> Case 1 responsive fallback!).
 *   - `Case 1` (Active Thread Window): exposes `runningCascades` via `GetAllCascadeTrajectories`;
 *     on respawn (`bootGeneration >= 2` after `antigravity.reconnect`), inspects
 *     `agyhub_summaries_proto.pb` to verify `cascade_resume.rs` preserved `CASCADE_RUN_STATUS_RUNNING`
 *     (`field 5 = 2`) and records auto-resumed stream chunks into `stateFile`!
 *   - `Activity` & `Activity Explorer`: serves deterministic trajectory descriptions & token usage
 *     generator metadata (including hostile XSS titles to test real VS Code iframe CSP defense).
 */

import * as fs from 'node:fs';
import * as http from 'node:http';
import * as path from 'node:path';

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
const hubSlot = findArg('--hub-slot') || 'primary';

if (!sandboxRoot || !stateFile) {
  console.error('Usage: fake-agy-hub.mjs --ag-fake-hub --sandbox-root <dir> --state-file <json>');
  process.exit(1);
}

const geminiDir = path.join(sandboxRoot, 'home', '.gemini');
const agDir = path.join(geminiDir, 'antigravity');
const daemonDir = path.join(agDir, 'daemon');
const conversationsDir = path.join(agDir, 'conversations');
fs.mkdirSync(daemonDir, { recursive: true });
fs.mkdirSync(conversationsDir, { recursive: true });

function ensureCatalogFiles(emptyActivity) {
  const cids = ['conv-e2e-01', 'conv-e2e-02', 'conv-e2e-03', 'conv-e2e-04'];
  if (emptyActivity) {
    for (const cid of cids) {
      try {
        fs.rmSync(path.join(conversationsDir, `${cid}.pb`), { force: true });
      } catch {
        // ignore
      }
    }
    return;
  }
  fs.mkdirSync(conversationsDir, { recursive: true });
  for (const cid of cids) {
    const pbFile = path.join(conversationsDir, `${cid}.pb`);
    if (!fs.existsSync(pbFile)) {
      fs.writeFileSync(pbFile, '');
    }
  }
}

function readControlState() {
  try {
    return JSON.parse(fs.readFileSync(stateFile, 'utf8'));
  } catch {
    return {
      activeEmail: 'alpha.ultra@corp.example',
      gemini5hFraction: 0.92,
      claude5hFraction: 0.64,
      runningCascades: [],
      stallGetAuthStatusMs: 0,
      getAuthStatusCalls: 0,
      bootGeneration: 1,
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
  fs.renameSync(tmp, stateFile);
  return current;
}

function readDiskActiveEmail() {
  try {
    const raw = JSON.parse(fs.readFileSync(path.join(geminiDir, 'google_accounts.json'), 'utf8'));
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
  if (wireType === 1) {
    return offset + 8 <= buf.length ? offset + 8 : null;
  }
  if (wireType === 2) {
    const lenPair = readVarint(buf, offset);
    if (!lenPair) return null;
    const end = lenPair[1] + lenPair[0];
    return end <= buf.length ? end : null;
  }
  if (wireType === 5) {
    return offset + 4 <= buf.length ? offset + 4 : null;
  }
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

/**
 * Decodes `<agDir>/agyhub_summaries_proto.pb` (`SummariesState` protobuf map) and returns the
 * exact sorted list of `cascade_id` keys currently marked `CASCADE_RUN_STATUS_RUNNING (2)` +
 * `not_fully_idle = true (1)` at the exact moment this hub process boots.
 */
function readRunningCascadeIdsFromSummariesProto() {
  try {
    const pbPath = path.join(agDir, 'agyhub_summaries_proto.pb');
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

const csrfToken = `e2e-csrf-${hubSlot}-${process.pid}`;
let hubFilePath = '';

// On respawn after Case 1 hot-reconnect, adopt disk credentials and check exact RUNNING proto map entries!
const bootState = writeControlState((st) => {
  const diskEmail = readDiskActiveEmail();
  if ((st.bootGeneration ?? 1) >= 2 && diskEmail) {
    st.activeEmail = diskEmail;
    // Reset artificial low-quota override once switched onto the fresh account unless pinned
    if (!st.pinLowQuotaAfterReconnect) {
      st.gemini5hFraction = 0.86;
      st.claude5hFraction = 0.89;
    }
  }
  if ((st.bootGeneration ?? 1) >= 2) {
    const protoRunningIds = readRunningCascadeIdsFromSummariesProto();
    st.bootProtoRunningIds = protoRunningIds;
    if (Array.isArray(st.expectedResumeCascades) && st.expectedResumeCascades.length > 0) {
      const resumedIds = st.expectedResumeCascades.filter((cid) => protoRunningIds.includes(cid));
      const allExpectedPreserved =
        resumedIds.length === st.expectedResumeCascades.length && resumedIds.length > 0;
      st.resumedFromRunningProto = allExpectedPreserved;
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
ensureCatalogFiles(Boolean(bootState.emptyActivity));

const server = http.createServer(async (req, res) => {
  let rawBody = '';
  for await (const chunk of req) {
    rawBody += chunk.toString('utf8');
  }
  let reqJson = {};
  if (rawBody.trim().startsWith('{')) {
    try {
      reqJson = JSON.parse(rawBody);
    } catch {
      reqJson = {};
    }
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
    const future5h = new Date(Date.now() + 4 * 3600_000).toISOString();
    res.writeHead(200, { 'Content-Type': 'application/json' });
    res.end(
      JSON.stringify({
        userStatus: {
          email: st.activeEmail,
          name: 'E2E Hub Active User',
          cascadeModelConfigData: {
            clientModelConfigs: [
              {
                label: 'Gemini 3.1 Pro',
                modelOrAlias: { model: 'MODEL_GOOGLE_GEMINI_3_1_PRO' },
                quotaInfo: {
                  remainingFraction: typeof st.gemini5hFraction === 'number' ? st.gemini5hFraction : 0.92,
                  resetTime: future5h,
                },
              },
              {
                label: 'Claude Sonnet 4.6',
                modelOrAlias: { model: 'MODEL_ANTHROPIC_CLAUDE_SONNET_4_6' },
                quotaInfo: {
                  remainingFraction: typeof st.claude5hFraction === 'number' ? st.claude5hFraction : 0.64,
                  resetTime: future5h,
                },
              },
            ],
          },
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
        summary: `Streaming Task ${cid}`,
      };
    }
    res.writeHead(200, { 'Content-Type': 'application/json' });
    res.end(JSON.stringify({ trajectorySummaries: summaries }));
    return;
  }

  if (url.endsWith('/GetUserTrajectoryDescriptions')) {
    ensureCatalogFiles(Boolean(st.emptyActivity));
    if (st.activityError) {
      res.writeHead(500, { 'Content-Type': 'application/json' });
      res.end(JSON.stringify({ error: 'Simulated Language Server trajectory failure' }));
      return;
    }
    if (st.emptyActivity) {
      res.writeHead(200, { 'Content-Type': 'application/json' });
      res.end(JSON.stringify({ trajectoryDescriptions: [] }));
      return;
    }
    res.writeHead(200, { 'Content-Type': 'application/json' });
    res.end(
      JSON.stringify({
        trajectoryDescriptions: [
          { cascadeId: 'conv-e2e-01', title: 'Implement 3-OS Playwright Harness <img src=x onerror="window.__e2e_xss=1">' },
          { cascadeId: 'conv-e2e-02', title: 'Audit HKDF Vault & Keyring Isolation' },
          { cascadeId: 'conv-e2e-03', title: 'Optimize Narrow 240px Sidebar Layout' },
          { cascadeId: 'conv-e2e-04', title: 'Historical 14-Day Refactor Session' },
        ],
      }),
    );
    return;
  }

  if (url.endsWith('/GetCascadeTrajectoryGeneratorMetadata')) {
    if (st.activityError) {
      res.writeHead(500, { 'Content-Type': 'application/json' });
      res.end(JSON.stringify({ error: 'Simulated Language Server generator metadata failure' }));
      return;
    }
    if (st.emptyActivity) {
      res.writeHead(200, { 'Content-Type': 'application/json' });
      res.end(JSON.stringify({ generatorMetadata: [] }));
      return;
    }
    const offset = Number(reqJson.generator_metadata_offset || 0);
    if (offset > 0) {
      res.writeHead(200, { 'Content-Type': 'application/json' });
      res.end(JSON.stringify({ generatorMetadata: [] }));
      return;
    }

    const cid = String(reqJson.cascade_id || 'conv-e2e-01');
    const now = Date.now();
    const DAY = 86_400_000;
    const byCascade = {
      'conv-e2e-01': [
        {
          chatModel: {
            responseModel: 'MODEL_GOOGLE_GEMINI_3_1_PRO',
            chatStartMetadata: { createdAt: new Date(now - 30 * 60_000).toISOString() },
            usage: { responseId: 'r-1', inputTokens: 120_000, outputTokens: 25_000, cacheReadTokens: 480_000 },
          },
        },
      ],
      'conv-e2e-02': [
        {
          chatModel: {
            responseModel: 'MODEL_ANTHROPIC_CLAUDE_SONNET_4_6',
            chatStartMetadata: { createdAt: new Date(now - 2 * 3600_000).toISOString() },
            usage: { responseId: 'r-2', inputTokens: 80_000, outputTokens: 18_000, cacheReadTokens: 310_000 },
          },
        },
      ],
      'conv-e2e-03': [
        {
          chatModel: {
            responseModel: 'MODEL_ANTHROPIC_CLAUDE_OPUS_4_6',
            chatStartMetadata: { createdAt: new Date(now - 3 * DAY).toISOString() },
            usage: { responseId: 'r-3', inputTokens: 60_000, outputTokens: 15_000, cacheReadTokens: 200_000 },
          },
        },
      ],
      'conv-e2e-04': [
        {
          chatModel: {
            responseModel: 'MODEL_GOOGLE_GEMINI_3_FLASH',
            chatStartMetadata: { createdAt: new Date(now - 12 * DAY).toISOString() },
            usage: { responseId: 'r-4', inputTokens: 90_000, outputTokens: 20_000, cacheReadTokens: 150_000 },
          },
        },
        {
          chatModel: {
            responseModel: 'MODEL_ANTHROPIC_CLAUDE_HAIKU_4_5',
            chatStartMetadata: { createdAt: new Date(now - 18 * DAY).toISOString() },
            usage: { responseId: 'r-5', inputTokens: 45_000, outputTokens: 10_000, cacheReadTokens: 95_000 },
          },
        },
      ],
    };

    res.writeHead(200, { 'Content-Type': 'application/json' });
    res.end(JSON.stringify({ generatorMetadata: byCascade[cid] || [] }));
    return;
  }

  if (url.endsWith('/GetCascadeTrajectorySteps')) {
    res.writeHead(200, { 'Content-Type': 'application/json' });
    res.end(JSON.stringify({ steps: [] }));
    return;
  }

  res.writeHead(200, { 'Content-Type': 'application/json' });
  res.end(JSON.stringify({ ok: true }));
});

server.listen(0, '127.0.0.1', () => {
  const addr = server.address();
  const port = typeof addr === 'object' && addr ? addr.port : 0;
  hubFilePath = path.join(daemonDir, `hub_${port}.json`);
  fs.writeFileSync(
    hubFilePath,
    JSON.stringify({
      pid: process.pid,
      httpPort: port,
      httpsPort: 0,
      csrfToken,
      lsVersion: '1.6.9',
    }),
    'utf8',
  );
  writeControlState((s) => {
    s.currentPort = port;
    s.currentPid = process.pid;
  });
  if (bootState.runningCascades?.length > 0) {
    writeControlState((s) => {
      s.streamedChunks = [...(s.streamedChunks || []), `started-gen${s.bootGeneration || 1}-as-${s.activeEmail}`];
    });
  }
});

function cleanup() {
  try {
    if (hubFilePath && fs.existsSync(hubFilePath)) {
      fs.unlinkSync(hubFilePath);
    }
  } catch {
    // ignore
  }
  process.exit(0);
}

process.on('SIGTERM', cleanup);
process.on('SIGINT', cleanup);
