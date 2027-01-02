const { spawn } = require('node:child_process');
const fs = require('node:fs');
const path = require('node:path');
const vscode = require('vscode');

let childHub = null;
let currentHubPort = undefined;
let reconnectCount = 0;
let lastReconnectAt = 0;
let rpcPollTimer = null;
const inFlightRpcIds = new Set();

function getSandboxPaths() {
  const sb = (process.env.AG_SWITCHER_SANDBOX_ROOT || '').trim();
  if (!sb) return null;
  const slot = (process.env.AG_E2E_WINDOW_SLOT || 'win-0').trim() || 'win-0';
  const slotDir = path.join(sb, 'slots', slot);
  fs.mkdirSync(slotDir, { recursive: true });
  return {
    sandboxRoot: sb,
    slot,
    slotDir,
    controlFile: path.join(slotDir, 'hub-control.json'),
    companionStateFile: path.join(slotDir, 'companion-state.json'),
    rpcReqFile: path.join(slotDir, 'companion-rpc-req.json'),
    rpcResFile: path.join(slotDir, 'companion-rpc-res.json'),
    hubScript: path.resolve(__dirname, '..', 'fake-agy-hub.mjs'),
  };
}

function writeJsonAtomic(filePath, data) {
  const tmp = `${filePath}.tmp.${process.pid}.${Date.now()}.${Math.random().toString(16).slice(2, 8)}`;
  fs.writeFileSync(tmp, JSON.stringify(data, null, 2), 'utf8');
  for (let attempt = 1; attempt <= 8; attempt++) {
    try {
      fs.renameSync(tmp, filePath);
      return;
    } catch (err) {
      if (attempt === 8) {
        try {
          fs.unlinkSync(tmp);
        } catch {
          // ignore
        }
        throw err;
      }
      Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 20 * attempt);
    }
  }
}

function writeCompanionState() {
  const paths = getSandboxPaths();
  if (!paths) return;
  try {
    writeJsonAtomic(paths.companionStateFile, {
      reconnectCount,
      currentHubPort: currentHubPort ?? null,
      hubPid: childHub?.pid ?? null,
    });
  } catch {
    // ignore
  }
}

function readControlPort(controlFile) {
  try {
    const parsed = JSON.parse(fs.readFileSync(controlFile, 'utf8'));
    return typeof parsed.currentPort === 'number' ? parsed.currentPort : undefined;
  } catch {
    return undefined;
  }
}

function stopChildHub() {
  if (childHub && childHub.exitCode === null) {
    try {
      childHub.kill();
    } catch {
      // ignore
    }
  }
  childHub = null;
  currentHubPort = undefined;
  writeCompanionState();
}

async function spawnChildHub(incrementGen = false) {
  const paths = getSandboxPaths();
  if (!paths || !fs.existsSync(paths.controlFile)) {
    return null;
  }
  stopChildHub();

  if (incrementGen) {
    try {
      const st = JSON.parse(fs.readFileSync(paths.controlFile, 'utf8'));
      st.bootGeneration = (st.bootGeneration || 1) + 1;
      delete st.currentPort;
      writeJsonAtomic(paths.controlFile, st);
    } catch {
      // ignore
    }
  }

  const wsDir = vscode.workspace.workspaceFolders?.[0]?.uri?.fsPath || '';
  const args = [
    paths.hubScript,
    '--ag-fake-hub',
    '--hub',
    '--hub-slot',
    paths.slot,
    '--sandbox-root',
    paths.sandboxRoot,
    '--state-file',
    paths.controlFile,
  ];
  if (wsDir) {
    args.push(`--add-dir=${wsDir}`);
  }

  const nodeBin = (process.env.AG_E2E_NODE_BINARY || '').trim() || process.execPath;
  const childEnv = { ...process.env };
  if (nodeBin !== process.execPath) {
    delete childEnv.ELECTRON_RUN_AS_NODE;
  }

  const proc = spawn(nodeBin, args, {
    env: childEnv,
    stdio: 'ignore',
    windowsHide: true,
  });
  childHub = proc;
  proc.on('exit', () => {
    if (childHub === proc) {
      childHub = null;
      currentHubPort = undefined;
      writeCompanionState();
    }
  });

  const deadline = Date.now() + 4_000;
  while (Date.now() < deadline) {
    const p = readControlPort(paths.controlFile);
    if (p && p > 0) {
      currentHubPort = p;
      writeCompanionState();
      return { port: p, pid: proc.pid };
    }
    await new Promise((r) => setTimeout(r, 35));
  }
  return null;
}

async function resetExtensionSettings(overrides = {}) {
  const cfg = vscode.workspace.getConfiguration('antigravitySwitcher');
  const defaults = {
    autoSwitchEnabled: false,
    quotaAlertThreshold: 10,
    autoSwitchPool: 'any',
    statusBarPool: 'auto',
    accountLabels: {},
    pollIntervalSeconds: 60,
    syncWsl: true,
    cliAutoEnableSharedServer: true,
    autoCaptureOnStartup: false,
    liveExternalSync: true,
    modelPricing: undefined,
    diagnosticMode: false,
    ...overrides,
  };
  for (const [k, v] of Object.entries(defaults)) {
    await cfg.update(k, v, vscode.ConfigurationTarget.Global);
  }
}

async function handleRpcRequest(req) {
  switch (req.action) {
    case 'ping':
      return {
        ready: true,
        pid: process.pid,
        appName: vscode.env.appName,
        slot: getSandboxPaths()?.slot || 'win-0',
      };
    case 'resetForNextTest': {
      const priorCfg = vscode.workspace.getConfiguration('antigravitySwitcher');
      const wasAutoSwitchEnabled = priorCfg.get('autoSwitchEnabled') === true;
      // Let any pending 1.2s `reconnectVerifyTimer` or 1.5s `AG_SWITCHER_SANDBOX_COOLDOWN_MS`
      // from a previous Auto-Switch test expire cleanly so cooldown state never bleeds across tests.
      const elapsedSinceReconnect = Date.now() - lastReconnectAt;
      const settleWaitMs = Math.max(
        lastReconnectAt > 0 && elapsedSinceReconnect < 1_350 ? 1_350 - elapsedSinceReconnect : 0,
        wasAutoSwitchEnabled ? 1_550 : 0,
      );
      if (settleWaitMs > 0) {
        await new Promise((r) => setTimeout(r, settleWaitMs));
      }
      stopChildHub();
      reconnectCount = 0;
      lastReconnectAt = 0;
      writeCompanionState();
      await resetExtensionSettings(req.settings || {});
      await vscode.commands.executeCommand('notifications.clearAll').catch(() => undefined);
      await vscode.commands.executeCommand('workbench.action.closeAllEditors');
      await vscode.commands.executeCommand('workbench.colorTheme', undefined).catch(() => undefined);
      const wbCfg = vscode.workspace.getConfiguration('workbench');
      if (wbCfg.get('colorTheme') !== 'Default Dark Modern') {
        await wbCfg.update('colorTheme', 'Default Dark Modern', vscode.ConfigurationTarget.Global);
      }
      await vscode.commands.executeCommand('antigravitySwitcher.accountsView.focus').catch(() => undefined);
      await vscode.commands.executeCommand('antigravitySwitcher.refreshAll').catch(() => undefined);
      return { reset: true };
    }
    case 'startHub':
      return await spawnChildHub(false);
    case 'stopHub': {
      const elapsedSinceReconnect = Date.now() - lastReconnectAt;
      if (lastReconnectAt > 0 && elapsedSinceReconnect < 1_350) {
        await new Promise((r) => setTimeout(r, 1_350 - elapsedSinceReconnect));
      }
      stopChildHub();
      lastReconnectAt = 0;
      return { stopped: true };
    }
    case 'executeCommand': {
      const args = Array.isArray(req.args) ? req.args : [];
      const out = await vscode.commands.executeCommand(req.command, ...args);
      return { executed: true, result: out ?? null };
    }
    case 'setSetting': {
      const section = req.section || 'antigravitySwitcher';
      const cfg = vscode.workspace.getConfiguration(section);
      await cfg.update(req.key, req.value, vscode.ConfigurationTarget.Global);
      return { updated: true };
    }
    case 'getSetting': {
      const section = req.section || 'antigravitySwitcher';
      const cfg = vscode.workspace.getConfiguration(section);
      return { value: cfg.get(req.key) };
    }
    default:
      throw new Error(`Unknown companion RPC action: ${req.action}`);
  }
}

async function processOneRpcRequest(paths, reqPath) {
  let req;
  try {
    req = JSON.parse(fs.readFileSync(reqPath, 'utf8'));
  } catch {
    return;
  }
  try {
    fs.unlinkSync(reqPath);
  } catch {
    // ignore if already removed
  }
  if (!req || !req.id || inFlightRpcIds.has(req.id)) return;

  inFlightRpcIds.add(req.id);
  const resPath = path.join(paths.slotDir, `rpc-res-${req.id}.json`);
  try {
    const data = await handleRpcRequest(req);
    writeJsonAtomic(resPath, { id: req.id, ok: true, data });
  } catch (err) {
    writeJsonAtomic(resPath, {
      id: req.id,
      ok: false,
      error: err instanceof Error ? err.message : String(err),
    });
  } finally {
    inFlightRpcIds.delete(req.id);
  }
}

function pollRpcFile() {
  const paths = getSandboxPaths();
  if (!paths || !fs.existsSync(paths.slotDir)) return;

  let entries;
  try {
    entries = fs.readdirSync(paths.slotDir);
  } catch {
    return;
  }

  for (const name of entries) {
    if (name.startsWith('rpc-req-') && name.endsWith('.json') && !name.includes('.tmp.')) {
      void processOneRpcRequest(paths, path.join(paths.slotDir, name));
    }
  }
}

function activate(context) {
  writeCompanionState();

  rpcPollTimer = setInterval(() => {
    void pollRpcFile();
  }, 50);

  context.subscriptions.push(
    vscode.commands.registerCommand('antigravity.reconnect', async () => {
      reconnectCount += 1;
      lastReconnectAt = Date.now();
      writeCompanionState();
      await spawnChildHub(true);
    }),
    vscode.commands.registerCommand('agE2eCompanion.startHub', async () => {
      await spawnChildHub(false);
    }),
    vscode.commands.registerCommand('agE2eCompanion.stopHub', () => {
      stopChildHub();
    }),
    vscode.commands.registerCommand('agE2eCompanion.resetCounters', () => {
      reconnectCount = 0;
      writeCompanionState();
    }),
    {
      dispose() {
        if (rpcPollTimer) {
          clearInterval(rpcPollTimer);
          rpcPollTimer = null;
        }
        stopChildHub();
      },
    },
  );

  return {
    get port() {
      return currentHubPort;
    },
  };
}

function deactivate() {
  if (rpcPollTimer) {
    clearInterval(rpcPollTimer);
    rpcPollTimer = null;
  }
  stopChildHub();
}

module.exports = { activate, deactivate };
