#!/usr/bin/env node
/**
 * Adversarial 2-Tab QA & Chromium Dirty Stress Verification Suite
 * for Antigravity Account Switcher v2 (Quiet Operate Minimalism + Rust Core Sidecar).
 *
 * Runs TWO comprehensive suites:
 *   Suite A: Host Modules, License & Manifest Hygiene, and Security Audit
 *     - Dead-File Absence Gate (all 35 deleted legacy files/dirs absent)
 *     - Secret Redaction (`utils/redact.ts`)
 *     - Pure Services (`helpers`, `accountCardBuilder`, `activityAggregator`, `alerts`, `externalSyncWatcher`)
 *     - Native Surfaces (`SwitcherStatusBar`, `showAccountQuickPick`)
 *     - Strict Webview Security (`SidebarProvider`, `ActivityExplorerPanel`, `isValidWebviewMessage`)
 *     - Manifest & Static Source Security Audit (`package.json`, zero `exec()`, zero `workbench.action.quit`, zero raw `#hex`/`rgb`/`rgba`, zero inline `style=`)
 *     - Cross-OS Workflows, Case-Sensitive Imports, CRLF Safety & `.agents/` Pure-Markdown Audit
 *
 *   Suite B: Real Headless Chromium (CDP) Dirty Stress Matrix
 *     - Renders real compiled `media/sidebar.css`, `media/explorer.css`, and `dist/webview.js`
 *     - Widths: 240px, 320px, 600px, 240 -> 600 -> 240 resize roundtrip, and 960px Explorer panel
 *     - All 4 VS Code Themes: Dark, Light, HC Dark, HC Light (0 overflow, 0 boxShadow in HC,
 *       real CDP keyboard Tab `:focus-visible` using `--vscode-focusBorder` beating pointer `:hover`)
 *     - 2-Tab Segmented Control (`Accounts` | `Activity`), zero horizontal tablist scroll,
 *       ArrowRight / ArrowLeft keyboard switching, and `vscode.getState()` Frame-1 rehydration
 *     - v2 UX Requirements: Single-row `Auto-Switch` Control Pod (0 `Restart IDE`, dropdowns within viewport bounds + Escape dismissal),
 *       minimalist Footer (`Updated ...`, ZERO `WSL`, ZERO `Zero-Interrupt`), 240px `.claude-compact-fold`,
 *       150-char email ellipsis without pushing action buttons outside cards
 *     - Dirty Stress & XSS Defense: 30+ duplicate-email accounts, 150-char hostile strings,
 *       `<img src=x onerror="window.__xss=1">` across Accounts, Activity & Explorer,
 *       Sidebar caps (`<= 4` models + `+N`, `<= 3` threads + `+N`), Explorer caps (`<= 20` threads),
 *       Empty states, Error banner dismiss, and 10x rapid snapshot re-renders with 0 console/page errors.
 */

import assert from 'node:assert/strict';
import { execFileSync, spawn, spawnSync } from 'node:child_process';
import * as fs from 'node:fs';
import * as http from 'node:http';
import { createRequire } from 'node:module';
import * as os from 'node:os';
import * as path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import * as vm from 'node:vm';
import * as esbuild from 'esbuild';

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const extDir = path.resolve(__dirname, '..');
const repoRoot = path.resolve(extDir, '..');

// Isolate `~/.gemini` (`AG_SWITCHER_GEMINI_DIR`) across all Suite A/B sidecar invocations so
// running `npm test` never reads or mutates the developer's host `~/.gemini/*` files (`TST-004`).
const initialGeminiEnv = process.env.AG_SWITCHER_GEMINI_DIR;
const globalQaGeminiDir = fs.mkdtempSync(path.join(os.tmpdir(), 'ag-qa-gemini-'));
process.env.AG_SWITCHER_GEMINI_DIR = globalQaGeminiDir;

let passed = 0;
let failed = 0;

async function test(name, fn) {
  try {
    await fn();
    passed++;
    console.log(`  PASS  ${name}`);
  } catch (err) {
    failed++;
    console.error(`  FAIL  ${name}`);
    console.error(`        ${err instanceof Error ? err.stack || err.message : String(err)}`);
  }
}

// ---------------------------------------------------------------------------
// Dirty Stress Fixture Builders
// ---------------------------------------------------------------------------
const XSS_IMG_PAYLOAD = '<img src=x onerror="window.__xss=1">';

function createDirtyStressList(extraDuplicates = 30) {
  const longEmail =
    'very.long.enterprise.engineering.automation.service.account.subteam.production.cluster.001@extremely-long-corporate-subdomain-example-organization.internal.example.com';
  const future5h = new Date(Date.now() + 4 * 3600_000 + 55 * 60_000).toISOString();
  const future7d = new Date(Date.now() + 5 * 86400_000 + 2 * 3600_000).toISOString();
  const future2h = new Date(Date.now() + 2 * 3600_000 + 14 * 60_000).toISOString();

  const accounts = [
    {
      id: 'acc-long-01',
      email: longEmail,
      name: '🔥 開発チーム / فريق التطوير — Primary Production Account [DO NOT CLIP]',
      channels: ['standard', 'unified', 'gcp', 'STANDARD', 'vertex-eu', 'vertex-us', 'legacy-extra'],
      has_device_profile: true,
      disabled: false,
      banned: false,
      validation_blocked: false,
      active_on: ['ide', 'agy'],
      last_used: Math.floor(Date.now() / 1000) - 30,
      quota: {
        claude_pct: 4,
        gemini_pct: 94,
        subscription_tier: 'Google AI Ultra',
        last_updated: Math.floor(Date.now() / 1000) - 20,
        is_forbidden: false,
        groups: [
          {
            display_name: 'Claude / 3P',
            buckets: [
              { bucket_id: 'c-5h', window: '5h', remaining_fraction: 0.04, reset_time: future2h },
              { bucket_id: 'c-wk', window: 'weekly', remaining_fraction: 0.62, reset_time: future7d },
            ],
          },
          {
            display_name: 'Gemini',
            buckets: [
              { bucket_id: 'g-5h', window: '5h', remaining_fraction: 0.94, reset_time: future5h },
              { bucket_id: 'g-wk', window: '7d', remaining_fraction: 0.88, reset_time: future7d },
            ],
          },
        ],
      },
    },
    {
      id: 'acc-blocked-02',
      email: `locked+[evil](https://evil.example)${XSS_IMG_PAYLOAD}@gmail.com`,
      channels: ['standard'],
      has_device_profile: false,
      disabled: false,
      banned: false,
      validation_blocked: true,
      active_on: [],
      last_used: Math.floor(Date.now() / 1000) - 3600,
      quota: {
        claude_pct: 0,
        gemini_pct: 0,
        last_updated: Math.floor(Date.now() / 1000) - 3600,
        is_forbidden: true,
        groups: [],
      },
    },
    {
      id: 'acc-no-quota-03',
      email: 'fresh.free.user@example.org',
      channels: ['standard'],
      has_device_profile: false,
      disabled: false,
      banned: false,
      validation_blocked: false,
      active_on: [],
      last_used: Math.floor(Date.now() / 1000) - 7200,
      quota: undefined,
    },
  ];

  const tiers = ['Pro', 'Plus', 'Enterprise', 'Free', undefined];
  for (let i = 1; i <= extraDuplicates; i++) {
    const id = `dup-${String(i).padStart(2, '0')}`;
    const g5 = i === 1 ? 3 : ((i * 17) % 91) + 8;
    const g7 = ((i * 23) % 85) + 12;
    const c5 = ((i * 13) % 91) + 8;
    accounts.push({
      id,
      email: i === 2 ? `very.long.standby.duplicate.email.${'x'.repeat(115)}@corp.example` : 'team@corp.example',
      name: 'Shared Team Account',
      channels: ['standard', 'unified', 'gcp', 'enterprise', 'standard', 'extra'],
      has_device_profile: false,
      disabled: false,
      banned: false,
      validation_blocked: false,
      active_on: [],
      last_used: Math.floor(Date.now() / 1000) - i * 60,
      quota: {
        claude_pct: c5,
        gemini_pct: g5,
        subscription_tier: tiers[i % tiers.length],
        last_updated: Math.floor(Date.now() / 1000) - 20,
        is_forbidden: false,
        groups: [
          {
            display_name: 'Gemini',
            buckets: [
              { bucket_id: 'g-5h', window: '5h', remaining_fraction: g5 / 100, reset_time: future5h },
              { bucket_id: 'g-wk', window: '7d', remaining_fraction: g7 / 100, reset_time: i === 2 ? '' : future7d },
            ],
          },
          {
            display_name: 'Claude / 3P',
            buckets: [
              { bucket_id: 'c-5h', window: '5h', remaining_fraction: c5 / 100, reset_time: future2h },
              { bucket_id: 'c-wk', window: '7d', remaining_fraction: ((i * 19) % 80) / 100 + 0.15, reset_time: future7d },
            ],
          },
        ],
      },
    });
  }

  return {
    clients: {
      ide: { running: true, active_account_id: 'acc-long-01', active_email: longEmail },
      classic: { running: false, version: '2.42.0' },
      agy: { running: true, active_account_id: 'acc-long-01', active_email: longEmail },
    },
    accounts,
  };
}

function createSampleLocalData(email) {
  const future5h = new Date(Date.now() + 4 * 3600_000).toISOString();
  return {
    userStatus: {
      email,
      name: 'Live Hub User',
      userTier: {
        id: 'g1-ultra-tier',
        name: 'Google AI Ultra',
        availableCredits: [{ creditType: 'GOOGLE_ONE_AI', creditAmount: '25000' }],
      },
      planStatus: {
        availablePromptCredits: 480,
        availableFlowCredits: 120,
        planInfo: { monthlyPromptCredits: 500, monthlyFlowCredits: 200 },
      },
      cascadeModelConfigData: {
        clientModelConfigs: [
          {
            label: 'Gemini 3.1 Pro (Low)',
            modelOrAlias: { model: 'MODEL_GOOGLE_GEMINI_3_1_PRO_LOW' },
            quotaInfo: { remainingFraction: 0.94, resetTime: future5h },
          },
          {
            label: 'Claude Sonnet 4.6 (Thinking)',
            modelOrAlias: { model: 'MODEL_ANTHROPIC_CLAUDE_SONNET_4_6' },
            quotaInfo: { remainingFraction: 0.04, resetTime: future5h },
          },
          {
            label: 'Tab Autocomplete',
            modelId: 'tab_autocomplete_v2',
            quotaInfo: { remainingFraction: 0.01, resetTime: future5h },
          },
        ],
      },
    },
  };
}

function createDirtyActivitySummary(range = '7d', threadCount = 24) {
  const nowMs = Date.now();
  const bucketCount = range === '24h' ? 24 : range === '30d' ? 30 : 7;
  const weekday = ['S', 'M', 'T', 'W', 'T', 'F', 'S'];
  const buckets = Array.from({ length: bucketCount }, (_, idx) => {
    const label =
      range === '24h'
        ? String(idx).padStart(2, '0')
        : range === '30d'
          ? String(idx + 1)
          : weekday[idx % 7];
    const tokens = ((idx + 1) * 85_000) % 620_000;
    return {
      label,
      fullLabel: `Bucket ${idx + 1}`,
      tokens,
      inputTokens: Math.round(tokens * 0.25),
      outputTokens: Math.round(tokens * 0.15),
      cacheTokens: Math.round(tokens * 0.6),
      costUsd: Math.round((tokens / 1e6) * 2.1 * 100) / 100,
      turns: Math.max(1, (idx % 9) + 1),
      isCurrent: idx === bucketCount - 1,
    };
  });

  // 8 entries with 1 duplicate displayName (case difference) -> 7 unique after dedupe -> Sidebar caps at 4 (+3)
  const models = [
    {
      family: 'gemini',
      displayName: 'Gemini 3.1 Pro',
      tokens: 1_240_000,
      inputTokens: 200_000,
      outputTokens: 50_000,
      cacheTokens: 990_000,
      percentage: 42.5,
      costUsd: 1.85,
      turns: 28,
    },
    {
      family: 'claude',
      displayName: 'Claude Sonnet 4.6',
      tokens: 610_000,
      inputTokens: 120_000,
      outputTokens: 40_000,
      cacheTokens: 450_000,
      percentage: 21.0,
      costUsd: 1.42,
      turns: 16,
    },
    {
      family: 'claude',
      displayName: 'claude sonnet 4.6', // Duplicate by case — must be merged by dedupeModels()
      tokens: 90_000,
      inputTokens: 20_000,
      outputTokens: 10_000,
      cacheTokens: 60_000,
      percentage: 3.0,
      costUsd: 0.22,
      turns: 3,
    },
    {
      family: 'claude',
      displayName: `Claude Opus ${XSS_IMG_PAYLOAD} 4.6`,
      tokens: 410_000,
      inputTokens: 90_000,
      outputTokens: 20_000,
      cacheTokens: 300_000,
      percentage: 14.0,
      costUsd: 1.9,
      turns: 9,
    },
    {
      family: 'gemini',
      displayName: 'Gemini 3 Flash',
      tokens: 260_000,
      inputTokens: 60_000,
      outputTokens: 20_000,
      cacheTokens: 180_000,
      percentage: 9.0,
      costUsd: 0.14,
      turns: 14,
    },
    {
      family: 'other',
      displayName: 'GPT-OSS 120B',
      tokens: 140_000,
      inputTokens: 40_000,
      outputTokens: 15_000,
      cacheTokens: 85_000,
      percentage: 5.0,
      costUsd: 0.28,
      turns: 6,
    },
    {
      family: 'claude',
      displayName: 'Claude Haiku 4.5',
      tokens: 100_000,
      inputTokens: 30_000,
      outputTokens: 10_000,
      cacheTokens: 60_000,
      percentage: 3.5,
      costUsd: 0.08,
      turns: 5,
    },
    {
      family: 'gemini',
      displayName: 'Gemini 2.5 Flash Lite',
      tokens: 60_000,
      inputTokens: 15_000,
      outputTokens: 5_000,
      cacheTokens: 40_000,
      percentage: 2.0,
      costUsd: 0.02,
      turns: 4,
    },
  ];

  const recentThreads = Array.from({ length: threadCount }, (_, i) => ({
    id: `thread-${String(i + 1).padStart(2, '0')}`,
    title:
      i === 0
        ? `Hostile Thread ${XSS_IMG_PAYLOAD} ${'t'.repeat(130)}`
        : `Refactor auth pipeline #${i + 1} (${'long-context-'.repeat(6)})`,
    updatedAtMs: nowMs - (i + 1) * 180_000,
    tokens: 320_000 - i * 8_000,
    costUsd: Math.max(0.05, Math.round((1.2 - i * 0.04) * 100) / 100),
    turns: 12 + (i % 7),
    primaryModel: i % 2 === 0 ? 'Gemini 3.1 Pro' : 'Claude Sonnet 4.6',
  }));

  return {
    range,
    dateLabel: range === '24h' ? 'Last 24 hours' : range === '30d' ? 'Last 30 days' : 'Last 7 days',
    totalTokens: 2_910_000,
    inputTokens: 575_000,
    outputTokens: 170_000,
    cacheTokens: 2_165_000,
    reasoningTokens: 45_000,
    estimatedCostUsd: 5.91,
    cacheSavedUsd: 4.82,
    cacheHitPct: 79,
    apiTurns: 85,
    activeThreads: threadCount,
    buckets,
    models,
    recentThreads,
    scanning: false,
    error: null,
  };
}

// ---------------------------------------------------------------------------
// Load Extension TS Modules in-memory via esbuild + minimal VS Code Mock
// ---------------------------------------------------------------------------
async function loadExtensionModules() {
  const statusBarItemsCreated = [];
  const createdPanels = [];
  const createdQuickPicks = [];
  const quickPickInvocations = [];
  let nextQuickPickSelection = undefined;
  let nextQuickPickDriver = undefined;
  let activePanelListeners = 0;
  let activeThemeListeners = 0;
  let activeQuickPickListeners = 0;
  const themeChangeHandlers = new Set();

  class MockMarkdownString {
    constructor(value = '', supportThemeIcons = false) {
      this.value = value;
      this.supportThemeIcons = supportThemeIcons;
      this.supportHtml = false;
      this.isTrusted = undefined;
    }
    appendMarkdown(str) {
      this.value += str;
      return this;
    }
  }

  class MockThemeColor {
    constructor(id) {
      this.id = id;
    }
  }

  class MockThemeIcon {
    constructor(id) {
      this.id = id;
    }
  }

  const executedCommands = [];
  const registeredCommands = new Map();
  const registeredWebviewProviders = [];
  const configChangeHandlers = new Set();
  const windowFocusHandlers = new Set();
  let activeWindowFocusListeners = 0;
  const warningPrompts = [];
  const infoMessages = [];
  const infoPrompts = [];
  const errorMessages = [];
  const errorPrompts = [];
  const openedExternalUrls = [];
  const copiedClipboardTexts = [];
  let nextWarningResponse = undefined;
  let nextInfoResponse = undefined;
  let nextErrorResponse = undefined;
  let nextInputBoxResponse = undefined;
  let nextSaveDialogUri = undefined;
  let nextOpenDialogUris = undefined;
  const configMap = new Map();

  const mockVscode = {
    version: '1.96.0',
    env: {
      appName: 'Antigravity',
      remoteName: undefined,
      openExternal: async (uri) => {
        openedExternalUrls.push(typeof uri === 'string' ? uri : uri.toString());
        return true;
      },
      clipboard: {
        writeText: async (text) => {
          copiedClipboardTexts.push(String(text));
        },
      },
    },
    ProgressLocation: { Notification: 15, Window: 10, SourceControl: 1 },
    ConfigurationTarget: { Global: 1, Workspace: 2, WorkspaceFolder: 3 },
    StatusBarAlignment: { Left: 1, Right: 2 },
    ColorThemeKind: { Light: 1, Dark: 2, HighContrast: 3, HighContrastLight: 4 },
    QuickPickItemKind: { Separator: -1, Default: 0 },
    ViewColumn: { Active: -1, Beside: -2, One: 1 },
    MarkdownString: MockMarkdownString,
    ThemeColor: MockThemeColor,
    ThemeIcon: MockThemeIcon,
    debug: {
      activeDebugSession: undefined,
      onDidStartDebugSession: () => ({ dispose() {} }),
      onDidTerminateDebugSession: () => ({ dispose() {} }),
    },
    tasks: {
      taskExecutions: [],
    },
    extensions: {
      getExtension: () => undefined,
    },
    commands: {
      registerCommand: (cmd, handler) => {
        registeredCommands.set(cmd, handler);
        return {
          dispose() {
            registeredCommands.delete(cmd);
          },
        };
      },
      executeCommand: async (cmd, ...args) => {
        executedCommands.push([cmd, ...args]);
        const handler = registeredCommands.get(cmd);
        if (handler) {
          return handler(...args);
        }
        return undefined;
      },
    },
    Uri: {
      file: (p) => ({ fsPath: p, toString: () => `file://${p}` }),
      parse: (u) => ({ fsPath: u, toString: () => String(u) }),
      joinPath: (base, ...segs) => {
        const joined = [base.fsPath.replace(/[\\/]+$/, ''), ...segs].join('/');
        return { fsPath: joined, toString: () => `vscode-webview://test/${segs.join('/')}` };
      },
    },
    workspace: {
      workspaceFolders: [{ uri: { fsPath: extDir }, name: 'extension' }],
      textDocuments: [],
      onDidChangeConfiguration: (cb) => {
        configChangeHandlers.add(cb);
        return {
          dispose() {
            configChangeHandlers.delete(cb);
          },
        };
      },
      createFileSystemWatcher: () => ({
        onDidCreate: () => ({ dispose() {} }),
        onDidChange: () => ({ dispose() {} }),
        onDidDelete: () => ({ dispose() {} }),
        dispose() {},
      }),
      getConfiguration: () => ({
        get: (k, d) => (configMap.has(k) ? configMap.get(k) : d),
        update: async (k, v) => {
          configMap.set(k, v);
        },
      }),
    },
    window: {
      state: { focused: true },
      activeColorTheme: { kind: 2 },
      onDidChangeWindowState: (cb) => {
        windowFocusHandlers.add(cb);
        activeWindowFocusListeners++;
        let disposed = false;
        return {
          dispose() {
            if (!disposed) {
              disposed = true;
              windowFocusHandlers.delete(cb);
              activeWindowFocusListeners--;
            }
          },
        };
      },
      showInformationMessage: async (msg, ...items) => {
        infoMessages.push(msg);
        infoPrompts.push({ message: msg, items });
        const resp = nextInfoResponse;
        nextInfoResponse = undefined;
        return typeof resp === 'function' ? resp(msg, items) : resp;
      },
      showWarningMessage: async (message, optionsOrItem, ...items) => {
        warningPrompts.push({ message, optionsOrItem, items });
        const resp = nextWarningResponse;
        nextWarningResponse = undefined;
        return typeof resp === 'function' ? resp(message, optionsOrItem, items) : resp;
      },
      showErrorMessage: async (msg, ...items) => {
        errorMessages.push(msg);
        errorPrompts.push({ message: msg, items });
        const resp = nextErrorResponse;
        nextErrorResponse = undefined;
        return typeof resp === 'function' ? resp(msg, items) : resp;
      },
      showInputBox: async (options) => {
        const resp = nextInputBoxResponse;
        nextInputBoxResponse = undefined;
        return typeof resp === 'function' ? resp(options) : resp;
      },
      showSaveDialog: async () => {
        const resp = nextSaveDialogUri;
        nextSaveDialogUri = undefined;
        return resp;
      },
      showOpenDialog: async () => {
        const resp = nextOpenDialogUris;
        nextOpenDialogUris = undefined;
        return resp;
      },
      withProgress: async (_opts, task) =>
        task({ report() {} }, { isCancellationRequested: false, onCancellationRequested: () => ({ dispose() {} }) }),
      registerWebviewViewProvider: (viewType, provider, options) => {
        const rec = { viewType, provider, options, disposed: false };
        registeredWebviewProviders.push(rec);
        return {
          dispose() {
            rec.disposed = true;
          },
        };
      },
      createOutputChannel: () => {
        const lines = [];
        return {
          lines,
          appendLine(l) {
            lines.push(l);
          },
          show() {},
          dispose() {},
        };
      },
      onDidChangeActiveColorTheme: (cb) => {
        activeThemeListeners++;
        themeChangeHandlers.add(cb);
        return {
          dispose() {
            if (themeChangeHandlers.delete(cb)) {
              activeThemeListeners--;
            }
          },
        };
      },
      createStatusBarItem: (alignment, priority) => {
        const item = {
          alignment,
          priority,
          text: '',
          tooltip: undefined,
          backgroundColor: undefined,
          command: undefined,
          shown: false,
          disposed: false,
          show() {
            this.shown = true;
          },
          dispose() {
            this.disposed = true;
          },
        };
        statusBarItemsCreated.push(item);
        return item;
      },
      showQuickPick: async (items, options) => {
        quickPickInvocations.push({ items, options });
        if (typeof nextQuickPickSelection === 'function') {
          return nextQuickPickSelection(items, options);
        }
        return nextQuickPickSelection;
      },
      createQuickPick: () => {
        const acceptHandlers = new Set();
        const buttonHandlers = new Set();
        const itemButtonHandlers = new Set();
        const hideHandlers = new Set();
        const register = (set, cb) => {
          set.add(cb);
          activeQuickPickListeners++;
          let disposed = false;
          return {
            dispose() {
              if (!disposed) {
                disposed = true;
                set.delete(cb);
                activeQuickPickListeners--;
              }
            },
          };
        };
        const qp = {
          title: '',
          placeholder: '',
          matchOnDescription: false,
          matchOnDetail: false,
          items: [],
          selectedItems: [],
          buttons: [],
          shown: false,
          hidden: false,
          disposed: false,
          onDidAccept: (cb) => register(acceptHandlers, cb),
          onDidTriggerButton: (cb) => register(buttonHandlers, cb),
          onDidTriggerItemButton: (cb) => register(itemButtonHandlers, cb),
          onDidHide: (cb) => register(hideHandlers, cb),
          fireAccept(item) {
            qp.selectedItems = item ? [item] : [];
            for (const cb of [...acceptHandlers]) cb();
          },
          fireTriggerButton(button) {
            for (const cb of [...buttonHandlers]) cb(button);
          },
          fireTriggerItemButton(item, button) {
            for (const cb of [...itemButtonHandlers]) cb({ item, button });
          },
          fireHide() {
            for (const cb of [...hideHandlers]) cb();
          },
          show() {
            qp.shown = true;
            quickPickInvocations.push({ items: qp.items, options: { title: qp.title, placeHolder: qp.placeholder } });
            const driver = nextQuickPickDriver;
            nextQuickPickDriver = undefined;
            queueMicrotask(() => {
              if (typeof driver === 'function') {
                driver(qp);
              } else {
                qp.fireHide();
              }
            });
          },
          hide() {
            qp.hidden = true;
          },
          dispose() {
            qp.disposed = true;
          },
        };
        createdQuickPicks.push(qp);
        return qp;
      },
      createWebviewPanel: (viewType, title, _column, options) => {
        const postedMessages = [];
        let onMsgHandler = null;
        let onDisposeHandler = null;
        const panel = {
          viewType,
          title,
          options,
          revealedCount: 0,
          disposed: false,
          postedMessages,
          webview: {
            cspSource: 'vscode-webview://test',
            html: '',
            options,
            asWebviewUri: (u) => u,
            postMessage: async (msg) => {
              if (panel.disposed) {
                throw new Error('postMessage called on disposed panel');
              }
              postedMessages.push(msg);
              return true;
            },
            onDidReceiveMessage: (cb, _thisArg, disposables) => {
              onMsgHandler = cb;
              activePanelListeners++;
              let disposed = false;
              const d = {
                dispose: () => {
                  if (!disposed) {
                    disposed = true;
                    onMsgHandler = null;
                    activePanelListeners--;
                  }
                },
              };
              disposables?.push(d);
              return d;
            },
          },
          reveal() {
            this.revealedCount++;
          },
          onDidDispose: (cb, _thisArg, disposables) => {
            onDisposeHandler = cb;
            activePanelListeners++;
            let disposed = false;
            const d = {
              dispose: () => {
                if (!disposed) {
                  disposed = true;
                  onDisposeHandler = null;
                  activePanelListeners--;
                }
              },
            };
            disposables?.push(d);
            return d;
          },
          simulateMessage(raw) {
            onMsgHandler?.(raw);
          },
          dispose() {
            if (!this.disposed) {
              this.disposed = true;
              const cb = onDisposeHandler;
              cb?.();
            }
          },
        };
        createdPanels.push(panel);
        return panel;
      },
    },
  };

  const entrySource = `
    export * as redact from './src/utils/redact.ts';
    export * as helpers from './src/shared/helpers.ts';
    export * as cardBuilder from './src/services/accountCardBuilder.ts';
    export * as activityAggregator from './src/services/activityAggregator.ts';
    export * as alerts from './src/ui/alerts.ts';
    export * as statusBar from './src/ui/statusBar.ts';
    export * as statusBarTooltip from './src/ui/statusBarTooltip.ts';
    export * as quickPick from './src/ui/quickPick.ts';
    export * as sidebarProvider from './src/ui/sidebarProvider.ts';
    export * as activityExplorerPanel from './src/ui/activityExplorerPanel.ts';
    export * as syncWatcher from './src/core/externalSyncWatcher.ts';
    export * as coreClient from './src/core/coreClient.ts';
    export * as configStore from './src/controllers/configStore.ts';
    export * as switcherController from './src/controllers/switcherController.ts';
    export * as lsClient from './src/utils/lsClient.ts';
    export * as litellmPricing from './src/services/litellmPricing.ts';
    export * as activityService from './src/services/activityService.ts';
    export * as logger from './src/utils/logger.ts';
    export * as constants from './src/constants.ts';
    export * as sandboxEnv from './src/utils/sandboxEnv.ts';
    export * as registerCommandsMod from './src/commands/registerCommands.ts';
    export * as extensionEntry from './src/extension.ts';
  `;

  const result = await esbuild.build({
    stdin: {
      contents: entrySource,
      resolveDir: extDir,
      loader: 'ts',
    },
    bundle: true,
    write: false,
    format: 'cjs',
    platform: 'node',
    target: 'node20',
    external: ['vscode'],
  });

  const code = result.outputFiles[0].text;
  const mod = { exports: {} };
  const nodeRequire = createRequire(import.meta.url);
  const realChildProcess = nodeRequire('node:child_process');
  const spawnedMockChildren = [];
  const wrappedChildProcess = {
    ...realChildProcess,
    execFile(cmd, args, opts, cb) {
      if (cmd === '__mock_s5_exec_maxbuffer__') {
        const err = Object.assign(new Error('stdout maxBuffer length exceeded'), {
          code: 'ERR_CHILD_PROCESS_STDIO_MAXBUFFER',
        });
        queueMicrotask(() => cb(err, '', ''));
        return {};
      }
      if (cmd === '__mock_s5_exec_sigkill__') {
        const err = Object.assign(new Error('Command failed: killed by SIGKILL'), {
          killed: true,
          signal: 'SIGKILL',
        });
        queueMicrotask(() => cb(err, '', 'killed externally'));
        return {};
      }
      if (cmd === '__mock_s5_exec_sigterm_timeout__') {
        const err = Object.assign(new Error('Command timed out'), {
          killed: true,
          signal: 'SIGTERM',
        });
        queueMicrotask(() => cb(err, '', 'timed out'));
        return {};
      }
      return realChildProcess.execFile(cmd, args, opts, cb);
    },
    spawn(cmd, args, opts) {
      if (cmd === '__mock_s5_epipe_early_exit__') {
        // Exits immediately before reading stdin to provoke EPIPE when parent writes to child.stdin
        const child = realChildProcess.spawn(
          process.execPath,
          ['-e', 'process.stderr.write("early-exit-fail\\n"); process.exit(2);'],
          opts,
        );
        spawnedMockChildren.push(child);
        return child;
      }
      if (cmd === '__mock_s5_stdout_overflow__') {
        // Streams >4 MiB to stdout to trigger CORE_BUFFER_EXCEEDED in addAccountByToken
        const child = realChildProcess.spawn(
          process.execPath,
          [
            '-e',
            'const chunk = Buffer.alloc(256 * 1024, 65); for (let i = 0; i < 20; i++) process.stdout.write(chunk);',
          ],
          opts,
        );
        spawnedMockChildren.push(child);
        return child;
      }
      if (cmd === '__mock_s5_stderr_flood__') {
        // Streams >512 KiB to stderr ending with a sentinel marker to prove bounded rolling tail cap (256 KiB)
        const child = realChildProcess.spawn(
          process.execPath,
          [
            '-e',
            'process.stderr.write("HEAD_SENTINEL_" + "E".repeat(400 * 1024) + "_TAIL_SENTINEL", () => process.exit(1));',
          ],
          opts,
        );
        spawnedMockChildren.push(child);
        return child;
      }
      if (cmd === '__mock_oauth_sidecar_auto__' || cmd === '__mock_oauth_sidecar_manual__') {
        const mode = cmd === '__mock_oauth_sidecar_manual__' ? 'manual' : 'auto';
        const script = `
          const mode = ${JSON.stringify(mode)};
          process.stdin.setEncoding('utf8');
          // Keep event loop alive until parent explicitly ends child.stdin (reproduces Windows ReadFile(stdin) hang!)
          process.stdin.resume();
          process.stdout.write(JSON.stringify({
            event: 'auth_url',
            auth_url: 'https://accounts.google.com/o/oauth2/v2/auth?state=csrf-test-1',
            redirect_uri: 'http://127.0.0.1:54321/oauth-callback',
            state: 'csrf-test-1',
            channel: 'unified'
          }) + '\\n');
          const okEnvelope = JSON.stringify({
            ok: true,
            data: {
              created: true,
              account: {
                id: 'acc-oauth-1',
                email: 'oauth@example.com',
                channels: ['unified'],
                has_device_profile: true,
                disabled: false,
                banned: false,
                validation_blocked: false,
                active_on: []
              }
            }
          }) + '\\n';
          if (mode === 'auto') {
            setTimeout(() => { process.stdout.write(okEnvelope); }, 15);
          } else {
            let buf = '';
            process.stdin.on('data', (chunk) => {
              buf += chunk;
              const nl = buf.indexOf('\\n');
              if (nl !== -1) {
                const line = buf.slice(0, nl).trim();
                const parsed = JSON.parse(line);
                if (typeof parsed.manual_input === 'string' && parsed.manual_input.includes('state=csrf-test-1')) {
                  process.stdout.write(okEnvelope);
                } else {
                  process.stdout.write(JSON.stringify({
                    ok: false,
                    error: { code: 'OAUTH_FAILED', message: 'Invalid manual_input payload' }
                  }) + '\\n');
                }
              }
            });
          }
        `;
        const child = realChildProcess.spawn(process.execPath, ['-e', script, '--', ...(args || [])], opts);
        spawnedMockChildren.push(child);
        return child;
      }
      return realChildProcess.spawn(cmd, args, opts);
    },
  };
  const customRequire = (spec) => {
    if (spec === 'vscode') return mockVscode;
    if (spec === 'node:child_process' || spec === 'child_process') return wrappedChildProcess;
    return nodeRequire(spec);
  };
  const fn = new vm.Script(`(function(require, module, exports){ ${code}\n})`).runInThisContext();
  fn(customRequire, mod, mod.exports);

  return {
    mods: mod.exports,
    mockVscode,
    statusBarItemsCreated,
    createdPanels,
    createdQuickPicks,
    quickPickInvocations,
    executedCommands,
    registeredCommands,
    registeredWebviewProviders,
    configChangeHandlers,
    warningPrompts,
    infoMessages,
    infoPrompts,
    errorMessages,
    errorPrompts,
    openedExternalUrls,
    copiedClipboardTexts,
    configMap,
    setNextWarningResponse: (val) => {
      nextWarningResponse = val;
    },
    setNextInfoResponse: (val) => {
      nextInfoResponse = val;
    },
    setNextErrorResponse: (val) => {
      nextErrorResponse = val;
    },
    setNextInputBoxResponse: (val) => {
      nextInputBoxResponse = val;
    },
    setNextSaveDialogUri: (val) => {
      nextSaveDialogUri = val;
    },
    setNextOpenDialogUris: (val) => {
      nextOpenDialogUris = val;
    },
    setNextQuickPickSelection: (val) => {
      nextQuickPickSelection = val;
    },
    setNextQuickPickDriver: (fn) => {
      nextQuickPickDriver = fn;
    },
    setMockColorThemeKind: (kind) => {
      mockVscode.window.activeColorTheme = { kind };
      for (const cb of themeChangeHandlers) cb({ kind });
    },
    fireWindowFocusChange: (focused) => {
      mockVscode.window.state = { focused: Boolean(focused) };
      for (const cb of [...windowFocusHandlers]) cb({ focused: Boolean(focused) });
    },
    getActiveThemeListeners: () => activeThemeListeners,
    getActiveWindowFocusListeners: () => activeWindowFocusListeners,
    getActivePanelListeners: () => activePanelListeners,
    getActiveQuickPickListeners: () => activeQuickPickListeners,
    spawnedMockChildren,
  };
}

// ---------------------------------------------------------------------------
// File Walking Helper for Static Audits
// ---------------------------------------------------------------------------
function walkFiles(dir, predicate) {
  let out = [];
  if (!fs.existsSync(dir)) return out;
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      out = out.concat(walkFiles(full, predicate));
    } else if (!predicate || predicate(full)) {
      out.push(full);
    }
  }
  return out;
}

// ---------------------------------------------------------------------------
// Suite A: Host Modules, License & Manifest Hygiene, and Security Audit
// ---------------------------------------------------------------------------
async function runSuiteA() {
  console.log('\n=== Suite A: Host Modules, License & Manifest Hygiene, and Security Audit ===');
  const ctx = await loadExtensionModules();
  const {
    redact,
    helpers,
    cardBuilder,
    activityAggregator,
    alerts,
    statusBar,
    quickPick,
    sidebarProvider,
    activityExplorerPanel,
    syncWatcher,
    coreClient,
    configStore,
    switcherController,
    lsClient,
    litellmPricing,
    activityService,
    logger,
    constants,
    sandboxEnv,
    registerCommandsMod,
    extensionEntry,
  } = ctx.mods;

  await test('Dead-File Absence Gate: all 35 deleted legacy & proxy files/directories do NOT exist', () => {
    const legacyPaths = [
      path.join(repoRoot, 'core', 'src', 'guard'),
      path.join(repoRoot, 'core', 'src', 'proxy'),
      path.join(repoRoot, 'core', 'src', 'credentials'),
      path.join(repoRoot, 'core', 'src', 'models'),
      path.join(repoRoot, 'core', 'src', 'oauth'),
      path.join(repoRoot, 'core', 'src', 'quota'),
      path.join(repoRoot, 'core', 'src', 'store'),
      path.join(repoRoot, 'core', 'src', 'wsl'),
      path.join(repoRoot, 'core', 'src', 'utils', 'crypto.rs'),
      path.join(repoRoot, 'core', 'src', 'utils', 'protobuf.rs'),
      path.join(repoRoot, 'core', 'src', 'switcher', 'process.rs'),
      path.join(repoRoot, 'core', 'src', 'switcher', 'recommend.rs'),
      path.join(repoRoot, 'core', 'src', 'switcher', 'relaunch.rs'),
      path.join(extDir, 'src', 'controllers', 'deferredSwitchController.ts'),
      path.join(extDir, 'src', 'controllers', 'relaunchInterruptGuard.ts'),
      path.join(extDir, 'src', 'core', 'proxyManager.ts'),
      path.join(extDir, 'src', 'services', 'tokenBase.ts'),
      path.join(extDir, 'src', 'services', 'contextWindow.ts'),
      path.join(extDir, 'src', 'services', 'contextDetailService.ts'),
      path.join(extDir, 'src', 'services', 'liveStream.ts'),
      path.join(extDir, 'src', 'services', 'usage'),
      path.join(extDir, 'src', 'shared', 'db.ts'),
      path.join(extDir, 'src', 'shared', 'protobuf.ts'),
      path.join(extDir, 'src', 'shared', 'titleResolver.ts'),
      path.join(extDir, 'src', 'ui', 'contextDetailPanel.ts'),
      path.join(extDir, 'src', 'ui', 'usageStatsPanel.ts'),
      path.join(extDir, 'src', 'ui', 'quotaViewProvider.ts'),
      path.join(extDir, 'src', 'webview', 'renderers', 'tokens.ts'),
      path.join(extDir, 'src', 'webview', 'renderers', 'workspace.ts'),
      path.join(extDir, 'media', 'panel.css'),
      path.join(extDir, 'media', 'context-detail.css'),
      path.join(repoRoot, 'docs', 'CORE_EXTRACTION_MAP.md'),
      path.join(repoRoot, 'docs', 'IMPLEMENTATION_PLAN.md'),
      path.join(repoRoot, 'docs', 'PROXY_GUIDE.md'),
      path.join(repoRoot, 'docs', 'images', 'marketplace-proxy-guard.png'),
    ];
    const leftovers = legacyPaths
      .filter((p) => fs.existsSync(p))
      .map((p) => path.relative(repoRoot, p));
    assert.deepEqual(leftovers, [], `Legacy dead files still present on disk: ${leftovers.join(', ')}`);
  });

  await test('Secret Redaction (utils/redact.ts): masks OAuth, JWT, API keys, Bearer & CSRF while keeping safe text', () => {
    const raw = [
      'email=alice.dev@corp.example',
      'access=ya29.a0AfH6SMC_fake_access_token_987654',
      'refresh=1//0gFakeRefreshToken_ABCDEF1234567890',
      'jwt=eyJhbGciOiJSUzI1NiJ9.eyJzdWIiOiIxMjM0NTYifQ.sigXYZ123',
      'openai=sk-proj-abc123XYZ789',
      'agkey=agk_secret_token_key_001122',
      'Authorization: Bearer super_secret_bearer_token_999',
      '{"csrf_token":"csrf-secret-999","x-codeium-csrf-token":"cod-secret-888","api_key":"ak_secret_777","passphrase":"MySecretBackupPassphrase!"}',
      'status=Armed clean IDE restart for active session',
    ].join('\n');

    const safe = redact.redactSecrets(raw);
    assert.ok(safe.includes('alice.dev@corp.example'), 'Normal email must survive redaction');
    assert.ok(safe.includes('Armed clean IDE restart for active session'), 'Normal log message must survive');
    assert.ok(!safe.includes('a0AfH6SMC_fake'), 'ya29.* token must be masked');
    assert.ok(safe.includes('ya29.[REDACTED]'));
    assert.ok(!safe.includes('0gFakeRefreshToken'), '1//* refresh token must be masked');
    assert.ok(safe.includes('1//[REDACTED]'));
    assert.ok(!safe.includes('eyJhbGciOiJSUzI1NiJ9'), 'JWT must be masked');
    assert.ok(safe.includes('eyJ[REDACTED]'));
    assert.ok(!safe.includes('proj-abc123XYZ789'), 'sk-* key must be masked');
    assert.ok(safe.includes('sk-[REDACTED]'));
    assert.ok(!safe.includes('secret_token_key_001122'), 'agk_* key must be masked');
    assert.ok(safe.includes('agk_[REDACTED]'));
    assert.ok(!safe.includes('super_secret_bearer_token_999'), 'Bearer token must be masked');
    assert.ok(safe.includes('Bearer [REDACTED]'));
    assert.ok(!safe.includes('csrf-secret-999'), 'csrf_token value must be masked');
    assert.ok(!safe.includes('cod-secret-888'), 'x-codeium-csrf-token value must be masked');
    assert.ok(!safe.includes('ak_secret_777'), 'api_key value must be masked');
    assert.ok(!safe.includes('MySecretBackupPassphrase!'), 'passphrase value must be masked');
    assert.equal(
      redact.redactSecrets('Backup passphrase must be at least 8 characters.'),
      'Backup passphrase must be at least 8 characters.',
    );
    assert.equal(redact.redactSecrets(''), '');
  });

  await test('Pure Services (helpers.ts): tier normalization, channel dedupe/cap, timeLeft, formatters & escaping', () => {
    assert.deepEqual(helpers.formatTierBadge('Google AI Ultra'), {
      label: 'Ultra',
      variant: 'ultra',
      tooltip: 'Google AI Ultra',
    });
    assert.deepEqual(helpers.formatTierBadge(null, 'g1-pro-tier'), {
      label: 'Pro',
      variant: 'pro',
      tooltip: 'g1-pro-tier',
    });
    assert.deepEqual(helpers.formatTierBadge('Antigravity Plus'), {
      label: 'Plus',
      variant: 'plus',
      tooltip: 'Antigravity Plus',
    });
    assert.deepEqual(helpers.formatTierBadge('Team Premium'), {
      label: 'Team+',
      variant: 'team',
      tooltip: 'Team Premium',
    });
    assert.deepEqual(helpers.formatTierBadge('Pay As You Go'), {
      label: 'PAYG',
      variant: 'payg',
      tooltip: 'Pay As You Go',
    });
    assert.deepEqual(helpers.formatTierBadge('Starter Quota'), {
      label: 'Free',
      variant: 'free',
      tooltip: 'Starter Quota',
    });
    assert.equal(helpers.formatTierBadge(null), null);

    const dedup = helpers.dedupeAndCapStrings(
      ['standard', 'unified', 'gcp', 'STANDARD', '  ', 'vertex-eu', 'vertex-us'],
      3,
    );
    assert.deepEqual(dedup.visible, ['standard', 'unified', 'gcp']);
    assert.equal(dedup.overflow, 2);
    assert.equal(dedup.allUnique.length, 5);

    assert.equal(helpers.timeLeft(''), '');
    assert.equal(helpers.timeLeft('not-a-date'), '');
    assert.equal(helpers.timeLeft('3h 15m'), '3h 15m');
    assert.equal(helpers.timeLeft(new Date(Date.now() - 10_000).toISOString()), 'Reset');
    assert.match(helpers.timeLeft(new Date(Date.now() + 2 * 3600_000 + 30 * 60_000).toISOString()), /^2h 2[89]m|^2h 30m/);
    assert.equal(helpers.formatDurationMs(2 * 86400_000 + 5 * 3600_000), '2d 5h');
    assert.equal(helpers.localDateKey(new Date(2026, 11, 29)), '2026-12-29');
    assert.equal(helpers.fmtShortDate('2026-12-29'), 'Dec 29');
    assert.equal(helpers.isRecord({ a: 1 }), true);
    assert.equal(helpers.isRecord([]), false);
    assert.equal(helpers.errorMessage(new Error('boom')), 'boom');

    assert.equal(
      helpers.escHtml(`<img src="x" onerror='alert(1)'>&`),
      '&lt;img src=&quot;x&quot; onerror=&#39;alert(1)&#39;&gt;&amp;',
    );
    const mdEsc = helpers.escapeMarkdownText('[evil](https://evil.example) | `code`\nnext');
    assert.ok(mdEsc.includes('\\[evil\\]\\(https://evil.example\\)'));
    assert.ok(!mdEsc.includes('\n'));
  });

  await test('Pure Services (accountCardBuilder.ts): empty/null quotas, Gemini-first sort, tier resolution, zero legacy credits & UNSAVED fallback', () => {
    assert.deepEqual(
      cardBuilder.buildAccountCardsFromRust({
        list: null,
        localData: null,
        localDataAt: 0,
        activeEmailRaw: '',
      }),
      [],
    );

    const fixture = createDirtyStressList(3);
    const localData = createSampleLocalData(fixture.accounts[0].email);
    const cards = cardBuilder.buildAccountCardsFromRust({
      list: fixture,
      localData,
      localDataAt: Date.now(),
      activeEmailRaw: fixture.accounts[0].email,
    });

    assert.equal(cards.length, 6);
    assert.equal(cards[0].id, 'acc-long-01', 'Active card sorts first');
    assert.equal(cards[0].isActive, true);
    assert.equal(cards[0].tierId, 'g1-ultra-tier');
    assert.equal(cards[0].tierName, 'Google AI Ultra');
    assert.equal('aiCredits' in cards[0], false, 'AccountCard must NOT expose deprecated aiCredits');
    assert.equal('promptCredits' in cards[0], false, 'AccountCard must NOT expose deprecated promptCredits');
    assert.equal('flowCredits' in cards[0], false, 'AccountCard must NOT expose deprecated flowCredits');
    assert.equal(cards[0].quotaGroups[0].shortName, 'Gemini', 'Gemini always sorts before Claude / 3P');
    assert.equal(cards[0].quotaGroups[1].shortName, 'Claude / 3P');
    assert.equal('models' in cards[0], false, 'AccountCard must not carry per-model bloat');
    assert.equal('isDeferredTarget' in cards[0], false, 'AccountCard must not carry removed isDeferredTarget field');

    const blocked = cards.find((c) => c.id === 'acc-blocked-02');
    assert.equal(blocked?.validationBlocked, true);
    assert.equal(blocked?.isError, true);

    const noQuota = cards.find((c) => c.id === 'acc-no-quota-03');
    assert.deepEqual(noQuota?.quotaGroups, []);
    assert.equal(noQuota?.isError, false);

    // Unsaved active hub account synthesizes fallback groups & excludes internal tab_autocomplete
    const unsaved = cardBuilder.buildAccountCardsFromRust({
      list: { clients: fixture.clients, accounts: [] },
      localData: createSampleLocalData('untracked.live@gmail.com'),
      localDataAt: Date.now(),
      activeEmailRaw: 'untracked.live@gmail.com',
    });
    assert.equal(unsaved.length, 1);
    assert.equal(unsaved[0].isUntracked, true);
    assert.equal(unsaved[0].isActive, true);
    assert.equal(unsaved[0].quotaGroups.length, 2);
    assert.equal(unsaved[0].quotaGroups[0].fiveHour?.percentage, 94);
    assert.equal(unsaved[0].quotaGroups[1].fiveHour?.percentage, 4);

    // Standby Google AI Plus account with generic "Antigravity Starter Quota" display name + "g1-plus-tier" id must resolve to Plus
    const plusStandbyCards = cardBuilder.buildAccountCardsFromRust({
      activeEmailRaw: 'active@gmail.com',
      localData: {
        userStatus: {
          email: 'active@gmail.com',
          userTier: { id: 'g1-ultra-tier', name: 'Google AI Ultra' },
        },
      },
      localDataAt: 1_700_000_000_000,
      list: {
        clients: { ide: { running: true }, classic: { running: false }, agy: { running: false } },
        accounts: [
          {
            id: 'acc-active',
            email: 'active@gmail.com',
            channels: ['standard'],
            has_device_profile: false,
            disabled: false,
            banned: false,
            validation_blocked: false,
            active_on: ['ide'],
            last_used: 100,
            quota: {
              subscription_tier: 'Google AI Ultra',
              subscription_tier_id: 'g1-ultra-tier',
              last_updated: 1_700_000_000,
              is_forbidden: false,
              groups: [],
            },
          },
          {
            id: 'acc-plus-standby',
            email: 'plus.standby@gmail.com',
            channels: ['standard'],
            has_device_profile: false,
            disabled: false,
            banned: false,
            validation_blocked: false,
            active_on: [],
            last_used: 90,
            quota: {
              subscription_tier: 'Antigravity Starter Quota',
              subscription_tier_id: 'g1-plus-tier',
              last_updated: 1_700_000_000,
              is_forbidden: false,
              groups: [],
            },
          },
        ],
      },
    });
    const plusCard = plusStandbyCards.find((c) => c.id === 'acc-plus-standby');
    assert.ok(plusCard);
    assert.equal(plusCard.tierId, 'g1-plus-tier');
    assert.equal(plusCard.tierName, 'Antigravity Starter Quota');
    assert.deepEqual(helpers.formatTierBadge(plusCard.tierName, plusCard.tierId), {
      label: 'Plus',
      variant: 'plus',
      tooltip: 'Antigravity Starter Quota',
    });

    // Live Hub downgrade on active account must not inherit stale vault subscription_tier_id
    const downgradedCards = cardBuilder.buildAccountCardsFromRust({
      activeEmailRaw: 'downgraded@gmail.com',
      localData: {
        userStatus: {
          email: 'downgraded@gmail.com',
          userTier: { id: 'free-tier', name: 'Antigravity Starter Quota' },
        },
      },
      localDataAt: 1_700_000_000_000,
      list: {
        clients: { ide: { running: true }, classic: { running: false }, agy: { running: false } },
        accounts: [
          {
            id: 'acc-down',
            email: 'downgraded@gmail.com',
            channels: ['standard'],
            has_device_profile: false,
            disabled: false,
            banned: false,
            validation_blocked: false,
            active_on: ['ide'],
            last_used: 100,
            quota: {
              subscription_tier: 'Antigravity Starter Quota',
              subscription_tier_id: 'g1-plus-tier',
              last_updated: 1_700_000_000,
              is_forbidden: false,
              groups: [],
            },
          },
        ],
      },
    });
    assert.equal(downgradedCards[0].tierId, 'free-tier');
    assert.equal(helpers.formatTierBadge(downgradedCards[0].tierName, downgradedCards[0].tierId)?.label, 'Free');

    // Live Hub ID-only downgrade ({ id: 'free-tier' }) MUST NOT inherit stale vault 'Google AI Pro'
    const idOnlyDowngradedCards = cardBuilder.buildAccountCardsFromRust({
      activeEmailRaw: 'id.downgrade@gmail.com',
      localData: {
        userStatus: {
          email: 'id.downgrade@gmail.com',
          userTier: { id: 'free-tier' },
        },
      },
      localDataAt: 1_700_000_000_000,
      list: {
        clients: { ide: { running: true }, classic: { running: false }, agy: { running: false } },
        accounts: [
          {
            id: 'acc-id-down',
            email: 'id.downgrade@gmail.com',
            channels: ['standard'],
            has_device_profile: false,
            disabled: false,
            banned: false,
            validation_blocked: false,
            active_on: ['ide'],
            last_used: 100,
            quota: {
              subscription_tier: 'Google AI Pro',
              subscription_tier_id: 'g1-pro-tier',
              last_updated: 1_700_000_000,
              is_forbidden: false,
              groups: [],
            },
          },
        ],
      },
    });
    assert.equal(idOnlyDowngradedCards[0].tierId, 'free-tier');
    assert.equal(idOnlyDowngradedCards[0].tierName, null);
    assert.equal(
      helpers.formatTierBadge(idOnlyDowngradedCards[0].tierName, idOnlyDowngradedCards[0].tierId)?.label,
      'Free',
    );

    // Whitespace-only live Hub userTier ({ id: '   ', name: '   ' }) MUST fall back to vault Plus tier
    const wsHubCards = cardBuilder.buildAccountCardsFromRust({
      activeEmailRaw: 'ws.plus@gmail.com',
      localData: {
        userStatus: {
          email: 'ws.plus@gmail.com',
          userTier: { id: '   ', name: '   ' },
        },
      },
      localDataAt: 1_700_000_000_000,
      list: {
        clients: { ide: { running: true }, classic: { running: false }, agy: { running: false } },
        accounts: [
          {
            id: 'acc-ws-plus',
            email: 'ws.plus@gmail.com',
            channels: ['standard'],
            has_device_profile: false,
            disabled: false,
            banned: false,
            validation_blocked: false,
            active_on: ['ide'],
            last_used: 100,
            quota: {
              subscription_tier: 'Antigravity Starter Quota',
              subscription_tier_id: 'g1-plus-tier',
              last_updated: 1_700_000_000,
              is_forbidden: false,
              groups: [],
            },
          },
        ],
      },
    });
    assert.equal(wsHubCards[0].tierId, 'g1-plus-tier');
    assert.equal(wsHubCards[0].tierName, 'Antigravity Starter Quota');
    assert.equal(helpers.formatTierBadge(wsHubCards[0].tierName, wsHubCards[0].tierId)?.label, 'Plus');
  });

  await test('Pure Services (activityAggregator.ts): 24h/7d/30d/all ranges, exact cost & cache-savings math, model dedupe & 20-thread cap', () => {
    const now = new Date('2026-12-29T18:00:00.000Z');
    const nowMs = now.getTime();
    const HOUR = 3_600_000;
    const DAY = 86_400_000;

    // Empty aggregation checks across all 4 ranges
    const empty24h = activityAggregator.aggregateActivity({}, '24h', activityAggregator.DEFAULT_RATES, now);
    assert.equal(empty24h.buckets.length, 24);
    assert.equal(empty24h.totalTokens, 0);
    assert.equal(empty24h.cacheHitPct, 0);
    assert.equal(activityAggregator.aggregateActivity({}, '7d', activityAggregator.DEFAULT_RATES, now).buckets.length, 7);
    assert.equal(activityAggregator.aggregateActivity({}, '30d', activityAggregator.DEFAULT_RATES, now).buckets.length, 30);
    assert.equal(activityAggregator.aggregateActivity({}, 'all', activityAggregator.DEFAULT_RATES, now).buckets.length, 0);

    // Build turns spanning 2h ago, 3d ago, 15d ago, and 75d ago + duplicate model aliases (placeholder vs full ID)
    const convos = {
      'c-recent-sonnet': {
        mtimeMs: nowMs - 2 * HOUR,
        title: 'Recent Sonnet Turn',
        turns: [
          {
            // Claude Sonnet: input=3, output=15, cache=0.3, reasoning=15 ($ per 1M)
            // cost = (100k*3 + 50k*15 + 500k*0.3 + 10k*15)/1e6 = 1.35
            // saved = (500k*(3 - 0.3))/1e6 = 1.35
            inp: 100_000,
            out: 50_000,
            cache: 500_000,
            reas: 10_000,
            model: 'MODEL_ANTHROPIC_CLAUDE_SONNET_4_6',
            tsMs: nowMs - 2 * HOUR,
          },
          {
            // Same logical model via placeholder M35 -> must dedupe into single "Claude Sonnet 4.6" row!
            // cost = (100k*3 + 0 + 0 + 0)/1e6 = 0.30
            inp: 100_000,
            out: 0,
            cache: 0,
            reas: 0,
            model: 'MODEL_PLACEHOLDER_M35',
            tsMs: nowMs - 1 * HOUR,
          },
        ],
      },
      'c-3d-gemini': {
        mtimeMs: nowMs - 3 * DAY,
        title: '3 Days Ago Gemini',
        turns: [
          {
            // Gemini 3.1 Pro (M36): input=2, output=12, cache=0.2, reasoning=12
            // cost = (200k*2 + 50k*12 + 400k*0.2)/1e6 = (400k + 600k + 80k)/1e6 = 1.08
            // saved = (400k*(2 - 0.2))/1e6 = 0.72
            inp: 200_000,
            out: 50_000,
            cache: 400_000,
            reas: 0,
            model: 'MODEL_PLACEHOLDER_M36',
            tsMs: nowMs - 3 * DAY,
          },
        ],
      },
      'c-15d-flash': {
        mtimeMs: nowMs - 15 * DAY,
        title: '15 Days Ago Flash',
        turns: [
          {
            inp: 100_000,
            out: 20_000,
            cache: 100_000,
            reas: 0,
            model: 'MODEL_PLACEHOLDER_M18',
            tsMs: nowMs - 15 * DAY,
          },
        ],
      },
      'c-75d-old': {
        mtimeMs: nowMs - 75 * DAY,
        title: 'Old Multi-Month Turn',
        turns: [
          {
            inp: 50_000,
            out: 10_000,
            cache: 0,
            reas: 0,
            model: 'MODEL_PLACEHOLDER_M26',
            tsMs: nowMs - 75 * DAY,
          },
        ],
      },
    };

    // Add 22 extra recent conversations to verify recentThreads cap <= 20
    for (let i = 0; i < 22; i++) {
      convos[`c-extra-${i}`] = {
        mtimeMs: nowMs - (3 + i) * 60_000,
        title: `Extra Thread ${i}`,
        turns: [
          {
            inp: 1_000,
            out: 500,
            cache: 0,
            reas: 0,
            model: 'MODEL_ANTHROPIC_CLAUDE_SONNET_4_6',
            tsMs: nowMs - (3 + i) * 60_000,
          },
        ],
      };
    }

    // Exact cost & cache math on 24h window (only c-recent-sonnet + 22 tiny extras, test solo first)
    const solo24h = activityAggregator.aggregateActivity(
      { 'c-recent-sonnet': convos['c-recent-sonnet'] },
      '24h',
      activityAggregator.DEFAULT_RATES,
      now,
    );
    assert.equal(solo24h.models.length, 1, 'Placeholder M35 and MODEL_ANTHROPIC_CLAUDE_SONNET_4_6 must merge');
    assert.equal(solo24h.models[0].displayName, 'Claude Sonnet 4.6');
    assert.equal(solo24h.models[0].turns, 2);
    assert.equal(solo24h.totalTokens, 760_000);
    assert.equal(solo24h.estimatedCostUsd, 1.65);
    assert.equal(solo24h.cacheSavedUsd, 1.35);
    assert.equal(solo24h.cacheHitPct, Math.round((500_000 / 700_000) * 100));

    // Range filtering across 24h / 7d / 30d / all
    const r24 = activityAggregator.aggregateActivity(convos, '24h', activityAggregator.DEFAULT_RATES, now);
    const r7 = activityAggregator.aggregateActivity(convos, '7d', activityAggregator.DEFAULT_RATES, now);
    const r30 = activityAggregator.aggregateActivity(convos, '30d', activityAggregator.DEFAULT_RATES, now);
    const rAll = activityAggregator.aggregateActivity(convos, 'all', activityAggregator.DEFAULT_RATES, now);

    assert.equal(r24.activeThreads, 23);
    assert.equal(r24.recentThreads.length, 20, 'recentThreads must be capped at 20');
    assert.equal(r7.activeThreads, 24, '7d includes 3d-ago Gemini turn');
    assert.equal(r30.activeThreads, 25, '30d includes 15d-ago Flash turn');
    assert.equal(rAll.activeThreads, 26, 'all includes 75d-ago Opus turn');
    assert.ok(rAll.buckets.length >= 2, 'Multi-month "all" range aggregates into monthly buckets');
    assert.match(rAll.dateLabel, /^All time · /);
  });

  await test('Pure Services (alerts.ts & externalSyncWatcher.ts): low-quota mute window rollover, 6h fallback & suppressed stale token', () => {
    const fixture = createDirtyStressList(0);
    const acc = structuredClone(fixture.accounts[0]);
    let map = {};
    assert.equal(alerts.isLowQuotaAlertMuted(map, acc), false);
    map = alerts.withMutedAccount(map, acc, 1_000_000);
    assert.equal(alerts.isLowQuotaAlertMuted(map, acc, 1_000_500), true);

    // Roll over 5h reset_time -> automatically unmuted
    const rolled = structuredClone(acc);
    rolled.quota.groups[0].buckets[0].reset_time = new Date(Date.now() + 7 * 3600_000).toISOString();
    assert.equal(alerts.isLowQuotaAlertMuted(map, rolled, 1_001_000), false);

    // Explicit unmute
    map = alerts.withoutMutedAccount(map, acc.id);
    assert.equal(alerts.isLowQuotaAlertMuted(map, acc, 1_000_500), false);

    // Fallback 6h cooldown when account has no reset_time
    const noResetAcc = structuredClone(fixture.accounts[2]); // quota: undefined
    let fallbackMap = alerts.withMutedAccount({}, noResetAcc, 10_000);
    assert.equal(alerts.isLowQuotaAlertMuted(fallbackMap, noResetAcc, 10_000 + 5 * 3600_000), true);
    assert.equal(alerts.isLowQuotaAlertMuted(fallbackMap, noResetAcc, 10_000 + 6 * 3600_000 + 1), false);

    // Suppressed stale client fingerprint must NOT trigger capture
    assert.equal(
      syncWatcher.hasActiveTokenButNotInVault({
        running: false,
        active_email: 'deleted.stale@gmail.com',
        token_fingerprint: '722603e8b367',
        suppressed: true,
      }),
      false,
    );
    assert.equal(
      syncWatcher.hasActiveTokenButNotInVault({
        running: false,
        active_email: 'brand.new@gmail.com',
        token_fingerprint: 'aaaaaaaaaaaa',
        suppressed: false,
      }),
      true,
    );
  });

  await test('Native Surfaces (SwitcherStatusBar): 1 right-aligned item, $(ag-switcher-logo), Gemini 5h · 7d (0 email), 4-theme SVG hover & XSS-safe read-only tooltip', () => {
    const fixture = createDirtyStressList(2);
    const sb = new statusBar.SwitcherStatusBar();
    assert.equal(ctx.statusBarItemsCreated.length, 1, 'Must create strictly 1 StatusBarItem');
    assert.equal(ctx.getActiveThemeListeners(), 1, 'Must register 1 activeColorTheme listener');
    const item = ctx.statusBarItemsCreated[0];
    assert.equal(item.alignment, ctx.mockVscode.StatusBarAlignment.Right);

    sb.update(null, 5);
    assert.equal(item.text, '$(ag-switcher-logo) Sign In');

    sb.setLoading('Switching…');
    assert.equal(item.text, '$(sync~spin) Switching…');

    // Feed autoSwitch context for compact footer
    sb.setAutoSwitchConfig({ enabled: true, threshold: 5, pool: 'any' });

    // Fixture account[0]: Gemini 5h=94%, 7d=88%, Claude 5h=4%, 7d=62%
    // Under statusBarPool="auto" + autoSwitchPool="any", low Claude (4% <= 5%) MUST surface as bottleneck with warningBackground!
    sb.update(fixture, 5);
    assert.equal(item.text, '$(ag-switcher-logo) C 5h: 4% · 7d: 62%');
    assert.equal(item.backgroundColor?.id, 'statusBarItem.warningBackground');
    assert.ok(!item.text.includes('@'), `StatusBar must omit email, got: ${item.text}`);
    assert.ok(!/%\s*ctx\b/i.test(item.text), `StatusBar must have ZERO "% ctx" clutter, got: ${item.text}`);

    // Explicitly selecting statusBarPool="gemini" keeps Gemini 5h · 7d and healthy background even when Claude is 4%
    sb.setStatusBarPool('gemini');
    assert.equal(item.text, '$(ag-switcher-logo) 5h: 94% · 7d: 88%');
    assert.equal(item.backgroundColor, undefined, 'Healthy Gemini (94%) must not trigger warningBackground in gemini mode');
    sb.setStatusBarPool('auto');
    assert.equal(item.tooltip.isTrusted, false, 'Tooltip MarkdownString must keep isTrusted=false');
    assert.equal(item.tooltip.supportHtml, true, 'Tooltip MarkdownString must enable supportHtml');
    assert.equal(item.tooltip.supportThemeIcons, true, 'Tooltip MarkdownString must enable supportThemeIcons');

    // Decode embedded Base64 unified SVG card and verify Figma Section 05B parity
    const decodeTooltipSvg = (mdVal) => {
      const m = mdVal.match(/src="data:image\/svg\+xml;base64,([A-Za-z0-9+/=]+)"/);
      assert.ok(m, 'Tooltip must embed a base64 SVG hover card image');
      return Buffer.from(m[1], 'base64').toString('utf8');
    };
    const darkSvg = decodeTooltipSvg(item.tooltip.value);
    assert.ok(darkSvg.includes('>Ultra<'), 'Unified SVG header must render Title Case tier pill');
    assert.ok(
      darkSvg.includes('fill="#2A223A" stroke="#4A3A6A"') && darkSvg.includes('fill="#C4A5F7"'),
      'Dark Ultra tier pill must use v2.3 pastel violet palette',
    );
    assert.ok(!darkSvg.includes('Queued →'), 'Removed deferred queued strip must never appear inside SVG');
    assert.ok(
      darkSvg.includes('Auto-Switch: On (≤ 5%) · IDE, agy') && !darkSvg.includes('Restart:'),
      'Compact footer summary must render Auto-Switch: On (≤ 5%) · IDE, agy with zero Restart segment',
    );
    sb.setAutoSwitchConfig({ enabled: false, threshold: 5, pool: 'any' });
    assert.ok(
      decodeTooltipSvg(item.tooltip.value).includes('Auto-Switch: Off · IDE, agy'),
      'Disabling Auto-Switch must update Status Bar SVG footer to Auto-Switch: Off · IDE, agy',
    );
    sb.setAutoSwitchConfig({ enabled: true, threshold: 5, pool: 'any' });
    assert.ok(darkSvg.includes('>Click status bar to switch account<'), 'Upright footer hint must appear inside SVG');
    assert.ok(!item.tooltip.value.includes('mailto:'), 'Hover markdown must never auto-link email as mailto:');
    const gIdx = darkSvg.indexOf('>Gemini<');
    const cIdx = darkSvg.indexOf('>Claude / 3P<');
    assert.ok(gIdx > 0 && cIdx > gIdx, 'Gemini must appear before Claude / 3P in SVG tooltip');
    assert.ok(darkSvg.includes('>94%<') && darkSvg.includes('>88%<'), 'Gemini 5h/7d must appear in SVG');
    assert.ok(darkSvg.includes('>4%<') && darkSvg.includes('>62%<'), 'Claude 5h/7d must appear in SVG');
    assert.ok(darkSvg.includes('#58A6FF') && darkSvg.includes('#3D74B0'), 'Dark theme must use v2.3 Gemini sky blue 5h/7d colors');
    assert.ok(darkSvg.includes('#D49B35'), 'Low Claude 4% must highlight in Dark amber exception color');
    assert.ok(darkSvg.includes('#966240'), 'Healthy Claude 7d (62%) must use v2.3 muted warm orange color');
    // Verify exact Figma 60:493 inner width (284px with 10px X padding) & fixed-column 7d track (188px)
    assert.ok(darkSvg.includes('x="10" y="103" width="284" height="5"'), 'Healthy card Gemini 5h track must match Figma 284px inner width, 10px padding & y=103');
    assert.equal(
      (darkSvg.match(/width="188" height="3"/g) || []).length,
      2,
      'Both Gemini and Claude 7d tracks must share fixed 188px column width',
    );

    // Theme switch to Light / HC Dark / HC Light must immediately re-render tooltip SVG palette
    ctx.setMockColorThemeKind(1); // Light
    const lightSvg = decodeTooltipSvg(item.tooltip.value);
    assert.ok(lightSvg.includes('#1A85FF') && lightSvg.includes('#85B8F2'), 'Light theme must use v2.3 Gemini blue 5h/7d colors');
    assert.ok(lightSvg.includes('#F1ECFE') && lightSvg.includes('#6B3FA0'), 'Light Ultra tier pill must use pastel violet tokens');
    ctx.setMockColorThemeKind(3); // HC Dark
    const hcDarkSvg = decodeTooltipSvg(item.tooltip.value);
    assert.ok(hcDarkSvg.includes('#75BEFF') && hcDarkSvg.includes('#6FC3DF'), 'HC Dark theme must use high-contrast Gemini blue & contrast border');
    assert.ok(hcDarkSvg.includes('fill="#000000" stroke="#6FC3DF"'), 'HC Dark tier pill must use flat black fill with contrastBorder');
    ctx.setMockColorThemeKind(4); // HC Light
    const hcLightSvg = decodeTooltipSvg(item.tooltip.value);
    assert.ok(hcLightSvg.includes('#0F4A85') && hcLightSvg.includes('fill="#FFFFFF" stroke="#0F4A85"'), 'HC Light theme must use HC Light contrast tokens');
    ctx.setMockColorThemeKind(2); // Restore Dark

    // Healthy account (both Gemini 94% and Claude 85% above threshold) -> default $(ag-switcher-logo) 5h: 94% · 7d: 88%
    const healthyClaudePro = structuredClone(fixture);
    healthyClaudePro.accounts[0].quota.subscription_tier = 'Google AI Pro';
    healthyClaudePro.accounts[0].quota.claude_pct = 85;
    healthyClaudePro.accounts[0].quota.groups[0].buckets[0].remaining_fraction = 0.85;
    sb.update(healthyClaudePro, 5);
    assert.equal(item.text, '$(ag-switcher-logo) 5h: 94% · 7d: 88%');
    assert.equal(item.backgroundColor, undefined);
    const proDarkSvg = decodeTooltipSvg(item.tooltip.value);
    assert.ok(proDarkSvg.includes('x="10" y="103" width="284" height="5"'), 'Healthy card Gemini 5h track must sit at exact Figma rhythm y=103');
    assert.ok(proDarkSvg.includes('#E09158'), 'Healthy Claude 5h must use v2.3 warm orange (#E09158)');
    assert.ok(proDarkSvg.includes('fill="#1B283A" stroke="#2C486B"') && proDarkSvg.includes('>Pro<'), 'Pro tier pill must use v2.3 pastel blue palette');

    // Status Bar Hover SVG parity for Google AI Plus (`g1-plus-tier`), live Hub ID-only downgrade & whitespace userTier
    const plusHoverState = structuredClone(healthyClaudePro);
    plusHoverState.accounts[0].quota.subscription_tier = 'Antigravity Starter Quota';
    plusHoverState.accounts[0].quota.subscription_tier_id = 'g1-plus-tier';
    sb.setLocalData(null);
    sb.update(plusHoverState, 5);
    assert.ok(decodeTooltipSvg(item.tooltip.value).includes('>Plus<'), 'Status Bar hover SVG must render Plus from persisted subscription_tier_id');

    // Whitespace live Hub userTier preserves vault Plus tier in Status Bar hover
    sb.setLocalData({
      userStatus: { email: plusHoverState.accounts[0].email, userTier: { id: '   ', name: '   ' } },
    });
    assert.ok(decodeTooltipSvg(item.tooltip.value).includes('>Plus<'), 'Whitespace live Hub userTier must not wipe vault Plus tier in hover SVG');

    // Live Hub ID-only downgrade ({ id: 'free-tier' }) over stale Pro vault must render Free in Status Bar hover
    sb.setLocalData({
      userStatus: { email: healthyClaudePro.accounts[0].email, userTier: { id: 'free-tier' } },
    });
    sb.update(healthyClaudePro, 5);
    const downgradedHoverSvg = decodeTooltipSvg(item.tooltip.value);
    assert.ok(downgradedHoverSvg.includes('>Free<') && !downgradedHoverSvg.includes('>Pro<'), 'Live Hub ID-only free-tier downgrade must not inherit stale vault Pro in hover SVG');
    // Restore clean Pro state without live override for subsequent assertions
    sb.setLocalData(null);
    sb.update(healthyClaudePro, 5);

    // Low Gemini (4% <= threshold 5) with healthy Claude -> warningBackground + Gemini 5h: 4% · 7d: 62%
    const lowGeminiState = structuredClone(healthyClaudePro);
    lowGeminiState.accounts[0].quota.gemini_pct = 4;
    lowGeminiState.accounts[0].quota.groups[1].buckets[0].remaining_fraction = 0.04;
    lowGeminiState.accounts[0].quota.groups[1].buckets[1].remaining_fraction = 0.62;
    sb.update(lowGeminiState, 5);
    assert.equal(item.text, '$(ag-switcher-logo) 5h: 4% · 7d: 62%');
    assert.equal(item.backgroundColor?.id, 'statusBarItem.warningBackground');

    // Depleted Gemini (0%) -> errorBackground
    const depletedState = structuredClone(lowGeminiState);
    depletedState.accounts[0].quota.gemini_pct = 0;
    depletedState.accounts[0].quota.groups[1].buckets[0].remaining_fraction = 0;
    sb.update(depletedState, 5);
    assert.equal(item.text, '$(ag-switcher-logo) 5h: 0% · 7d: 62%');
    assert.equal(item.backgroundColor?.id, 'statusBarItem.errorBackground');

    // Blocked account -> errorBackground, $(ag-switcher-logo) Verify, escapes hostile markdown & XSS
    const blockedState = structuredClone(fixture);
    blockedState.clients.ide = {
      running: true,
      active_account_id: 'acc-blocked-02',
      active_email: blockedState.accounts[1].email,
    };
    sb.update(blockedState, 5);
    assert.equal(item.text, '$(ag-switcher-logo) Verify');
    assert.equal(item.backgroundColor?.id, 'statusBarItem.errorBackground');
    assert.equal(item.tooltip.isTrusted, false);
    assert.ok(!item.tooltip.value.includes('<img src=x'), 'Hostile XSS <img> tag must never appear raw in tooltip');
    const blockedSvg = decodeTooltipSvg(item.tooltip.value);
    assert.ok(!blockedSvg.includes('<img '), 'Hostile XSS <img> tag must be XML-escaped inside SVG');
    assert.ok(blockedSvg.includes('Validation Required'), 'Blocked tooltip must explain validation requirement');

    // Suppressed stale client must be ignored
    const suppressedState = structuredClone(fixture);
    suppressedState.clients.ide = {
      running: false,
      active_email: 'deleted.stale@gmail.com',
      token_fingerprint: '722603e8b367',
      suppressed: true,
    };
    const resolved = statusBar.resolvePrimaryActiveDisplay(suppressedState, 'ide', null);
    assert.notEqual(resolved.externalEmail, 'deleted.stale@gmail.com');

    sb.dispose();
    assert.equal(item.disposed, true);
    assert.equal(ctx.getActiveThemeListeners(), 0, 'dispose() must clean up activeColorTheme listener');
  });

  await test('Native Surfaces (showAccountQuickPick): Active/Standby ordering, Title Case tiers, $(clock) timers, item/title buttons & zero-leak dispose', async () => {
    const fixture = createDirtyStressList(30);
    // Move active account out of index 0 to prove Active pinning works regardless of input order
    const [activeAcc] = fixture.accounts.splice(0, 1);
    fixture.accounts.splice(5, 0, activeAcc);

    // Give one standby account a lower Gemini 5h and another a higher Gemini 5h/7d to prove healthy-first sort
    const lowStandby = fixture.accounts.find((a) => a.id === 'dup-02');
    const highStandby = fixture.accounts.find((a) => a.id === 'dup-12');
    lowStandby.quota.gemini_pct = 25;
    lowStandby.quota.groups[0].buckets[0].remaining_fraction = 0.25;
    highStandby.quota.gemini_pct = 100;
    highStandby.quota.groups[0].buckets[0].remaining_fraction = 1.0;
    highStandby.quota.groups[0].buckets[1].remaining_fraction = 1.0;

    const items = quickPick.buildAccountQuickPickItems(fixture, 5, { pool: 'gemini' });
    const seps = items.filter((i) => i.kind === ctx.mockVscode.QuickPickItemKind.Separator);
    assert.deepEqual(
      seps.map((s) => s.label),
      ['Active', 'Standby', 'Actions'],
    );
    const accItems = items.filter((i) => i.account);
    assert.equal(accItems.length, 33);
    assert.equal(new Set(accItems.map((i) => i.account.id)).size, 33, 'All 33 accounts must retain unique IDs');

    // Active account must be pinned first with Title Case tier, friendly clients & zero Channels clutter
    assert.equal(accItems[0].account.id, 'acc-long-01', 'Active account must be pinned at the top');
    assert.match(accItems[0].label, /^\$\(check\)\s/);
    assert.equal(accItems[0].description, 'Ultra · G 94% / 88% · C 4%');
    assert.ok(accItems[0].detail.includes('$(clock) Gemini 5h:'), 'Detail must use native $(clock) Codicon');
    assert.ok(accItems[0].detail.includes('Claude 5h:'), 'Detail must include Claude reset countdown when available');
    assert.ok(accItems[0].detail.includes('Active (IDE, agy)'), 'Active detail must format friendly client labels');
    assert.ok(!accItems[0].detail.includes('Channels:'), 'QuickPick detail must omit internal OAuth channel noise');
    assert.equal(accItems[0].buttons?.length, 2, 'Account rows must expose inline Copy Refresh Token and Delete Account buttons');
    assert.deepEqual(
      accItems[0].buttons.map((b) => b.iconPath.id),
      ['key', 'trash'],
    );
    assert.equal(accItems[0].action, 'noop', 'Already-active healthy account must map to noop on Enter');

    // Standby accounts must sort healthiest Gemini 5h first and push blocked accounts to the bottom
    assert.equal(accItems[1].account.id, 'dup-12', 'Highest Gemini 5h standby (100%) must sort first in Standby');
    const blockedIdx = accItems.findIndex((i) => i.account.id === 'acc-blocked-02');
    assert.equal(accItems[blockedIdx].action, 'reauth', 'Blocked account must map to reauth action');
    assert.ok(blockedIdx >= accItems.length - 2, 'Blocked accounts must sort at the end of Standby');

    // When no account is active, separator should be Accounts + Actions
    const noActiveState = structuredClone(fixture);
    for (const a of noActiveState.accounts) a.active_on = [];
    const noActiveSeps = quickPick
      .buildAccountQuickPickItems(noActiveState, 5)
      .filter((i) => i.kind === ctx.mockVscode.QuickPickItemKind.Separator)
      .map((s) => s.label);
    assert.deepEqual(noActiveSeps, ['Accounts', 'Actions']);

    const actions = items.filter((i) => !i.account && i.action).map((i) => i.action);
    assert.deepEqual(actions, ['addOAuth', 'addByToken', 'capture', 'refresh']);

    // 1. Accept account selection
    ctx.setNextQuickPickDriver((qp) => {
      assert.equal(qp.title, 'AG Account Switcher');
      assert.ok(!/zero-interrupt/i.test(qp.placeholder), 'Placeholder must not include Zero-Interrupt jargon');
      assert.deepEqual(
        qp.buttons.map((b) => b.iconPath.id),
        ['refresh', 'gear'],
      );
      qp.fireAccept(qp.items.find((i) => i.account?.id === 'dup-12'));
    });
    const chosen = await quickPick.showAccountQuickPick(fixture, 5);
    assert.equal(chosen?.action, 'switch');
    assert.equal(chosen?.account?.id, 'dup-12');

    // 2. Inline item buttons: Copy Refresh Token & Delete Account
    ctx.setNextQuickPickDriver((qp) => {
      const target = qp.items.find((i) => i.account?.id === 'dup-02');
      qp.fireTriggerItemButton(target, target.buttons[0]);
    });
    const copied = await quickPick.showAccountQuickPick(fixture, 5);
    assert.equal(copied?.action, 'copyToken');
    assert.equal(copied?.account?.id, 'dup-02');

    ctx.setNextQuickPickDriver((qp) => {
      const target = qp.items.find((i) => i.account?.id === 'dup-02');
      qp.fireTriggerItemButton(target, target.buttons[1]);
    });
    const removed = await quickPick.showAccountQuickPick(fixture, 5);
    assert.equal(removed?.action, 'remove');
    assert.equal(removed?.account?.id, 'dup-02');

    // 3. Title buttons: Refresh & Settings
    ctx.setNextQuickPickDriver((qp) => qp.fireTriggerButton(qp.buttons[0]));
    assert.deepEqual(await quickPick.showAccountQuickPick(fixture, 5), { action: 'refresh' });
    ctx.setNextQuickPickDriver((qp) => qp.fireTriggerButton(qp.buttons[1]));
    assert.deepEqual(await quickPick.showAccountQuickPick(fixture, 5), { action: 'openSettings' });

    // 4. Dismiss / Escape returns undefined and cleans up every listener & QuickPick instance
    ctx.setNextQuickPickDriver((qp) => qp.fireHide());
    const cancelled = await quickPick.showAccountQuickPick(fixture, 5);
    assert.equal(cancelled, undefined);
    assert.equal(ctx.getActiveQuickPickListeners(), 0, 'Every QuickPick invocation must dispose all listeners');
    assert.ok(
      ctx.createdQuickPicks.every((qp) => qp.disposed && qp.hidden),
      'Every QuickPick instance must be hidden and disposed on close',
    );

    // 5. QuickPick subscription_tier_id & live Hub localData parity (standby Plus, active quota:null + live Plus, live ID-only downgrade)
    const tierQpList = {
      clients: { ide: { running: true }, classic: { running: false }, agy: { running: false } },
      accounts: [
        {
          id: 'qp-active-fresh',
          email: 'active.plus@gmail.com',
          channels: ['standard'],
          has_device_profile: false,
          disabled: false,
          banned: false,
          validation_blocked: false,
          active_on: ['ide'],
          last_used: 200,
          quota: null,
        },
        {
          id: 'qp-standby-plus',
          email: 'standby.plus@gmail.com',
          channels: ['standard'],
          has_device_profile: false,
          disabled: false,
          banned: false,
          validation_blocked: false,
          active_on: [],
          last_used: 150,
          quota: {
            subscription_tier: 'Antigravity Starter Quota',
            subscription_tier_id: 'g1-plus-tier',
            gemini_pct: 90,
            claude_pct: 80,
            last_updated: 1_700_000_000,
            is_forbidden: false,
            groups: [],
          },
        },
      ],
    };
    const tierQpItems = quickPick
      .buildAccountQuickPickItems(tierQpList, 5, {
        localData: {
          userStatus: {
            email: 'active.plus@gmail.com',
            userTier: { id: 'g1-plus-tier', name: 'Antigravity Starter Quota' },
          },
        },
      })
      .filter((i) => i.account);
    assert.equal(tierQpItems[0].description, 'Plus', 'Active quota:null account must pick up live Hub g1-plus-tier in QuickPick');
    assert.ok(tierQpItems[1].description.startsWith('Plus ·'), 'Standby g1-plus-tier account must render Plus in QuickPick');

    const staleProQpList = structuredClone(tierQpList);
    staleProQpList.accounts[0].quota = {
      subscription_tier: 'Google AI Pro',
      subscription_tier_id: 'g1-pro-tier',
      gemini_pct: 70,
      claude_pct: 70,
      last_updated: 1_700_000_000,
      is_forbidden: false,
      groups: [],
    };
    const downgradedQpItems = quickPick
      .buildAccountQuickPickItems(staleProQpList, 5, {
        localData: {
          userStatus: {
            email: 'active.plus@gmail.com',
            userTier: { id: 'free-tier' },
          },
        },
      })
      .filter((i) => i.account);
    assert.ok(
      downgradedQpItems[0].description.startsWith('Free ·'),
      'QuickPick must honor live Hub ID-only downgrade without inheriting stale vault Google AI Pro',
    );
  });

  await test('Strict Webview Security (isValidWebviewMessage & resolveAccountIdFromCommandArg): accepts all 15 valid variants, rejects hostile & removed payloads', () => {
    const validMessages = [
      { type: 'ready' },
      { type: 'refresh' },
      { type: 'captureCurrent' },
      { type: 'addAccount' },
      { type: 'addAccountByToken' },
      { type: 'importBackup' },
      { type: 'switchAccount', accountId: 'dup-01' },
      { type: 'setAccountLabel', accountId: 'dup-02' },
      { type: 'copyAccountToken', accountId: 'dup-05' },
      { type: 'reauthAccount', accountId: 'acc-blocked-02' },
      { type: 'addAccountChannel', accountId: 'dup-03' },
      { type: 'removeAccount', accountId: 'dup-04' },
      { type: 'updateAutoSwitch', patch: { enabled: true, threshold: 10, pool: 'gemini' } },
      { type: 'updateAutoSwitch', patch: { pool: 'claude', threshold: 0 } },
      { type: 'setActivityRange', range: '24h' },
      { type: 'setActivityRange', range: '7d' },
      { type: 'setActivityRange', range: '30d' },
      { type: 'setActivityRange', range: 'all' },
      { type: 'openActivityExplorer' },
      { type: 'setPollInterval', ms: 60_000 },
    ];
    for (const msg of validMessages) {
      assert.equal(sidebarProvider.isValidWebviewMessage(msg), true, `Should accept valid msg: ${JSON.stringify(msg)}`);
    }

    const invalidMessages = [
      null,
      undefined,
      'ready',
      [],
      {},
      { type: 'exec', cmd: 'whoami' },
      { type: 'openFile', path: '/etc/passwd' },
      { type: 'openContextDetail' },
      { type: 'attachToken', accountId: 'dup-03' },
      { type: 'openUsageStats' },
      { type: 'toggleProxy' },
      { type: 'copyProxyUrl' },
      { type: 'copyProxyKey' },
      { type: 'toggleCleanRestart' },
      { type: 'toggle-clean-restart' },
      { type: 'forceDeferredSwitch' },
      { type: 'cancelDeferredSwitch' },
      { type: 'switchAccount', accountId: '' },
      { type: 'switchAccount', accountId: '   ' },
      { type: 'switchAccount', accountId: 'x'.repeat(161) },
      { type: 'setAccountLabel', accountId: '' },
      { type: 'setAccountLabel', accountId: 99 },
      { type: 'copyAccountToken', accountId: '' },
      { type: 'copyAccountToken', accountId: 42 },
      { type: 'removeAccount', accountId: 123 },
      { type: 'setActivityRange', range: '90d' },
      { type: 'setPollInterval', ms: 1_000 },
      { type: 'setPollInterval', ms: 99_999_999 },
      { type: 'setPollInterval', ms: Number.NaN },
      { type: 'setPollInterval', ms: Number.POSITIVE_INFINITY },
      { type: 'updateAutoSwitch', patch: null },
      { type: 'updateAutoSwitch', patch: { enabled: 'true' } },
      { type: 'updateAutoSwitch', patch: { threshold: -1 } },
      { type: 'updateAutoSwitch', patch: { threshold: 51 } },
      { type: 'updateAutoSwitch', patch: { pool: 'evil' } },
      { type: 'updateAutoSwitch', patch: { threadMode: 'safe' } },
      { type: 'updateAutoSwitch', patch: { threadMode: 'yolo' } },
    ];
    for (const msg of invalidMessages) {
      assert.equal(sidebarProvider.isValidWebviewMessage(msg), false, `Should reject invalid msg: ${JSON.stringify(msg)}`);
    }

    assert.equal(
      sidebarProvider.resolveAccountIdFromCommandArg({ webviewSection: 'accountCard', accountId: 'dup-09' }),
      'dup-09',
    );
    assert.equal(sidebarProvider.resolveAccountIdFromCommandArg('acc-1'), 'acc-1');
    assert.equal(sidebarProvider.resolveAccountIdFromCommandArg({ account: { id: 'acc-2' } }), 'acc-2');
    assert.equal(sidebarProvider.resolveAccountIdFromCommandArg({ accountId: '  ' }), undefined);
    assert.equal(sidebarProvider.resolveAccountIdFromCommandArg(null), undefined);
  });

  await test('Strict Webview Security (SidebarProvider): per-render nonce, strict CSP (zero unsafe-inline), localResourceRoots & 10x disposal zero-leak', async () => {
    const calls = [];
    const provider = new sidebarProvider.SidebarProvider(ctx.mockVscode.Uri.file(extDir), {
      onReady: async () => calls.push(['ready']),
      onRefresh: async () => calls.push(['refresh']),
      onCaptureCurrent: async () => calls.push(['captureCurrent']),
      onAddAccount: async () => calls.push(['addAccount']),
      onAddAccountByToken: async () => calls.push(['addAccountByToken']),
      onImportBackup: async () => calls.push(['importBackup']),
      onSwitchAccount: async (id) => calls.push(['switchAccount', id]),
      onSetAccountLabel: async (id) => calls.push(['setAccountLabel', id]),
      onCopyAccountToken: async (id) => calls.push(['copyAccountToken', id]),
      onReauthAccount: async (id) => calls.push(['reauthAccount', id]),
      onAddAccountChannel: async (id) => calls.push(['addAccountChannel', id]),
      onRemoveAccount: async (id) => calls.push(['removeAccount', id]),
      onUpdateAutoSwitch: async (p) => calls.push(['updateAutoSwitch', p]),
      onSetActivityRange: async (r) => calls.push(['setActivityRange', r]),
      onOpenActivityExplorer: async () => calls.push(['openActivityExplorer']),
      onSetPollInterval: async (ms) => calls.push(['setPollInterval', ms]),
    });

    const nonces = new Set();
    let activeListeners = 0;
    let postAfterDisposeCount = 0;
    assert.equal(provider.hasResolved, false);

    for (let round = 0; round < 10; round++) {
      let onMsg = null;
      let onDispose = null;
      let disposed = false;

      const mockView = {
        visible: true,
        webview: {
          cspSource: 'vscode-webview://test',
          html: '',
          options: undefined,
          asWebviewUri: (u) => u,
          postMessage: async () => {
            if (disposed) postAfterDisposeCount++;
            return true;
          },
          onDidReceiveMessage: (cb, _t, disposables) => {
            onMsg = cb;
            activeListeners++;
            const d = {
              dispose: () => {
                onMsg = null;
                activeListeners--;
              },
            };
            disposables?.push(d);
            return d;
          },
        },
        onDidChangeVisibility: (_cb, _t, disposables) => {
          activeListeners++;
          const d = { dispose: () => activeListeners-- };
          disposables?.push(d);
          return d;
        },
        onDidDispose: (cb, _t, disposables) => {
          onDispose = cb;
          activeListeners++;
          const d = { dispose: () => activeListeners-- };
          disposables?.push(d);
          return d;
        },
      };

      provider.resolveWebviewView(mockView);
      assert.equal(provider.hasResolved, true);
      const html = mockView.webview.html;
      const cspMatch = html.match(/Content-Security-Policy" content="([^"]+)"/);
      assert.ok(cspMatch, 'CSP meta tag must exist');
      const csp = cspMatch[1];

      assert.ok(csp.includes("default-src 'none'"), 'CSP must include default-src none');
      assert.ok(!csp.includes('unsafe-inline'), `CSP must NEVER contain unsafe-inline (got: ${csp})`);
      assert.ok(!csp.includes('unsafe-eval'), 'CSP must NEVER contain unsafe-eval');
      assert.match(csp, /style-src vscode-webview:\/\/test(?:;|$)/, 'style-src must restrict to cspSource without unsafe-inline');

      const nonceMatch = csp.match(/script-src 'nonce-([^']+)'/);
      assert.ok(nonceMatch && nonceMatch[1].length >= 16, 'script-src must use >=16-char cryptographic nonce');
      assert.ok(html.includes(`<script nonce="${nonceMatch[1]}"`), 'script tag must match CSP nonce');
      nonces.add(nonceMatch[1]);

      assert.ok(html.includes('data-surface="sidebar"'), 'Sidebar HTML must set data-surface="sidebar"');
      assert.ok(
        html.includes('data-vscode-context="{&quot;preventDefaultContextMenuItems&quot;:true}"'),
        'Sidebar HTML <body> must suppress default Cut/Copy/Paste context menu items',
      );
      const roots = mockView.webview.options.localResourceRoots.map((u) => path.basename(u.fsPath));
      assert.deepEqual(roots, ['media', 'dist'], 'localResourceRoots must be strictly restricted to media & dist');

      if (round === 9) {
        onMsg({ type: 'evil', payload: 123 });
        onMsg({ type: 'toggleCleanRestart' });
        onMsg({ type: 'toggle-clean-restart' });
        onMsg({ type: 'switchAccount', accountId: 'dup-19' });
        onMsg({ type: 'copyAccountToken', accountId: 'dup-19' });
        onMsg({ type: 'addAccountChannel', accountId: 'dup-19' });
        onMsg({ type: 'updateAutoSwitch', patch: { enabled: true, pool: 'claude' } });
        onMsg({ type: 'setActivityRange', range: '30d' });
        onMsg({ type: 'openActivityExplorer' });
        onMsg({ type: 'importBackup' });
        onMsg({ type: 'setAccountLabel', accountId: 'dup-19' });
        await new Promise((r) => setTimeout(r, 10));
      }

      disposed = true;
      onDispose();
      assert.equal(activeListeners, 0, `Round ${round}: all listeners must be disposed on onDidDispose`);

      // Verify post-dispose writes do not leak to disposed view
      provider.postSnapshot(true);
      provider.setLoading(true);
      provider.setError('ignored after dispose');
      assert.equal(postAfterDisposeCount, 0, 'Must not post messages to a disposed webview');
    }

    assert.equal(nonces.size, 10, 'Every SidebarProvider render must produce a unique nonce');
    assert.deepEqual(calls, [
      ['switchAccount', 'dup-19'],
      ['copyAccountToken', 'dup-19'],
      ['addAccountChannel', 'dup-19'],
      ['updateAutoSwitch', { enabled: true, pool: 'claude' }],
      ['setActivityRange', '30d'],
      ['openActivityExplorer'],
      ['importBackup'],
      ['setAccountLabel', 'dup-19'],
    ]);
    provider.dispose();
  });

  await test('Strict Webview Security (ActivityExplorerPanel): singleton reveal, unique nonce, strict CSP, localResourceRoots & zero post-dispose leaks', async () => {
    const calls = [];
    const explorer = new activityExplorerPanel.ActivityExplorerPanel(ctx.mockVscode.Uri.file(extDir), {
      onReady: async () => calls.push(['ready']),
      onRefresh: async () => calls.push(['refresh']),
      onSetActivityRange: async (r) => calls.push(['setActivityRange', r]),
    });

    const nonces = new Set();
    const baseSnapshot = {
      accountCards: [],
      autoSwitch: { enabled: false, threshold: 5, pool: 'any' },
      activity: createDirtyActivitySummary('7d', 5),
      pollIntervalMs: 60_000,
      lastUpdatedMs: Date.now(),
      errorBanner: null,
    };

    for (let round = 0; round < 5; round++) {
      const beforeCount = ctx.createdPanels.length;
      explorer.show(baseSnapshot);
      assert.equal(explorer.isOpen, true);
      assert.equal(ctx.createdPanels.length, beforeCount + 1);
      const panel = ctx.createdPanels[ctx.createdPanels.length - 1];

      // Second show() reveals singleton rather than creating duplicate panel
      explorer.show(baseSnapshot);
      assert.equal(ctx.createdPanels.length, beforeCount + 1, 'Explorer panel must be a singleton');
      assert.equal(panel.revealedCount, 1);

      const html = panel.webview.html;
      const cspMatch = html.match(/Content-Security-Policy" content="([^"]+)"/);
      assert.ok(cspMatch);
      const csp = cspMatch[1];
      assert.ok(csp.includes("default-src 'none'"));
      assert.ok(!csp.includes('unsafe-inline'), `Explorer CSP must NEVER allow unsafe-inline (got: ${csp})`);
      const nonceMatch = csp.match(/script-src 'nonce-([^']+)'/);
      assert.ok(nonceMatch && nonceMatch[1].length >= 16);
      nonces.add(nonceMatch[1]);
      assert.ok(html.includes('data-surface="explorer"'));
      assert.ok(
        html.includes('data-vscode-context="{&quot;preventDefaultContextMenuItems&quot;:true}"'),
        'Explorer HTML <body> must suppress default Cut/Copy/Paste context menu items',
      );
      assert.ok(html.includes('media/sidebar.css') && html.includes('media/explorer.css'));

      const roots = panel.options.localResourceRoots.map((u) => path.basename(u.fsPath));
      assert.deepEqual(roots, ['media', 'dist']);

      if (round === 4) {
        panel.simulateMessage({ type: 'invalid', bad: true });
        panel.simulateMessage({ type: 'ready' });
        panel.simulateMessage({ type: 'setActivityRange', range: '24h' });
        panel.simulateMessage({ type: 'refresh' });
        await new Promise((r) => setTimeout(r, 10));
      }

      panel.dispose();
      assert.equal(explorer.isOpen, false);
      assert.equal(ctx.getActivePanelListeners(), 0, `Round ${round}: explorer listeners must be 0 after dispose`);

      // Post-dispose updates must be safe no-ops
      explorer.updateSnapshot(baseSnapshot);
      explorer.setLoading(false);
      explorer.setError(null);
    }

    assert.equal(nonces.size, 5, 'Every Explorer render must generate a fresh nonce');
    assert.deepEqual(calls, [['ready'], ['setActivityRange', '24h'], ['refresh']]);
    explorer.dispose();
  });

  await test('SwitcherController In-Place Hub Hot-Reconnect, Peer Broadcast & Auto-Switch Safety: antigravity.reconnect at 0ms backoff, .reconnect-peers.json watcher & ZERO workbench.action.quit', async () => {
    ctx.configMap.clear();
    ctx.executedCommands.length = 0;

    // 0. CoreClient boundary contract: switchAccount passes --host-pid, prepareRelaunch/inspectRelaunchInterrupts removed
    assert.equal(
      'prepareRelaunch' in coreClient.CoreClient.prototype,
      false,
      'prepareRelaunch must be removed from CoreClient',
    );
    assert.equal(
      'inspectRelaunchInterrupts' in coreClient.CoreClient.prototype,
      false,
      'inspectRelaunchInterrupts must be removed from CoreClient',
    );
    const capturedExecArgs = [];
    const probeClient = Object.create(coreClient.CoreClient.prototype);
    probeClient.execJson = async (args, timeoutMs) => {
      capturedExecArgs.push({ args, timeoutMs });
      return { account_id: 'acc-1', email: 'a@b.com', outcomes: [] };
    };
    await probeClient.switchAccount('acc-1', true, false, 4242);
    await probeClient.switchAccount('acc-2', false, true, 9001);
    await probeClient.switchAccount('acc-3', false, false, 7777, false);
    await probeClient.ping();
    await probeClient.ping(true);
    await probeClient.status();
    await probeClient.status(true);
    assert.deepEqual(capturedExecArgs, [
      {
        args: ['switch', '--id', 'acc-1', '--host-pid', '4242', '--sync-wsl'],
        timeoutMs: 45_000,
      },
      {
        args: ['switch', '--id', 'acc-2', '--host-pid', '9001', '--auto'],
        timeoutMs: 45_000,
      },
      {
        args: [
          'switch',
          '--id',
          'acc-3',
          '--host-pid',
          '7777',
          '--no-cli-auto-shared-server',
        ],
        timeoutMs: 45_000,
      },
      {
        args: ['ping'],
        timeoutMs: 5_000,
      },
      {
        args: ['ping', '--ensure-cli-shared-server'],
        timeoutMs: 5_000,
      },
      {
        args: ['status'],
        timeoutMs: 10_000,
      },
      {
        args: ['status', '--passive'],
        timeoutMs: 10_000,
      },
    ]);

    // 0b. Real OS Subprocess OAuth Lifecycle: browser loopback closes stdin/readline (0 zombie processes)
    //     and Remote-SSH submitManualInput delivers {"manual_input": "<callback_url>"} cleanly
    ctx.spawnedMockChildren.length = 0;
    const autoOAuthClient = Object.create(coreClient.CoreClient.prototype);
    autoOAuthClient.binaryPath = '__mock_oauth_sidecar_auto__';
    autoOAuthClient.ensureBinaryExists = () => {};
    let autoAuthEvents = 0;
    const autoHandle = autoOAuthClient.startOAuthLogin('unified', undefined, (evt) => {
      autoAuthEvents++;
      assert.equal(evt.state, 'csrf-test-1');
    });
    const autoRes = await autoHandle.promise;
    assert.equal(autoAuthEvents, 1);
    assert.equal(autoRes.account.email, 'oauth@example.com');
    const autoChild = ctx.spawnedMockChildren[0];
    assert.ok(autoChild, 'Auto OAuth test must spawn a real OS subprocess');
    await new Promise((resolve, reject) => {
      if (autoChild.exitCode !== null) return resolve();
      const t = setTimeout(() => {
        autoChild.kill();
        reject(new Error('Zombie sidecar leak: OAuth subprocess stayed alive because child.stdin was not closed!'));
      }, 1500);
      autoChild.once('exit', () => {
        clearTimeout(t);
        resolve();
      });
    });

    const manualOAuthClient = Object.create(coreClient.CoreClient.prototype);
    manualOAuthClient.binaryPath = '__mock_oauth_sidecar_manual__';
    manualOAuthClient.ensureBinaryExists = () => {};
    const manualHandle = manualOAuthClient.startOAuthLogin('unified', undefined, () => {
      manualHandle.submitManualInput(
        'http://127.0.0.1:54321/oauth-callback?code=4/0AeanS_remote&state=csrf-test-1',
      );
    });
    const manualRes = await manualHandle.promise;
    assert.equal(manualRes.account.email, 'oauth@example.com');
    const manualChild = ctx.spawnedMockChildren[1];
    await new Promise((resolve, reject) => {
      if (manualChild.exitCode !== null) return resolve();
      const t = setTimeout(() => {
        manualChild.kill();
        reject(new Error('Zombie sidecar leak after manual OAuth paste: child.stdin was not closed!'));
      }, 1500);
      manualChild.once('exit', () => {
        clearTimeout(t);
        resolve();
      });
    });

    const fixture = createDirtyStressList(2);
    const targetAcc = fixture.accounts[3];
    const coreCalls = [];
    let nextInitiatorReconnectRequired = undefined;
    let nextSwitchOutcomes = [{ target: 'ide', mode: 'hub_reconnected', detail: 'ok' }];

    const fakeCore = {
      switchAccount: async (accountId, syncWsl, isAuto, hostPid) => {
        coreCalls.push(['switchAccount', accountId, syncWsl, isAuto, hostPid]);
        return {
          account_id: accountId,
          email: targetAcc.email,
          initiator_reconnect_required: nextInitiatorReconnectRequired,
          outcomes: nextSwitchOutcomes,
        };
      },
      list: async () => fixture,
      hubStatus: async () => null,
      recommendFallback: async () => ({ should_switch: false, reason: 'healthy' }),
    };

    const fakeContext = {
      globalState: {
        get: (_k, d) => d,
        update: async () => undefined,
      },
    };
    const cfg = new configStore.ConfigStore(fakeContext);
    const sb = new statusBar.SwitcherStatusBar();
    const fakeActivityService = {
      getCachedSummary: () => createDirtyActivitySummary('24h', 1),
      getSummary: async () => createDirtyActivitySummary('24h', 1),
      updateUserPricing: () => undefined,
    };
    const sbProvider = new sidebarProvider.SidebarProvider(ctx.mockVscode.Uri.file(extDir), {
      onReady: async () => {},
      onRefresh: async () => {},
      onCaptureCurrent: async () => {},
      onAddAccount: async () => {},
      onAddAccountByToken: async () => {},
      onSwitchAccount: async () => {},
      onReauthAccount: async () => {},
      onAddAccountChannel: async () => {},
      onCopyAccountToken: async () => {},
      onRemoveAccount: async () => {},
      onUpdateAutoSwitch: async () => {},
      onSetActivityRange: async () => {},
      onOpenActivityExplorer: async () => {},
      onSetPollInterval: async () => {},
    });
    const expPanel = new activityExplorerPanel.ActivityExplorerPanel(ctx.mockVscode.Uri.file(extDir), {
      onReady: async () => {},
      onRefresh: async () => {},
      onSetActivityRange: async () => {},
    });
    const outLines = [];
    const out = {
      appendLine: (line) => outLines.push(line),
      show: () => {},
      dispose: () => {},
    };

    const ctrl = new switcherController.SwitcherController(
      fakeCore,
      cfg,
      sb,
      fakeActivityService,
      sbProvider,
      expPanel,
      out,
    );
    const builtSnap = ctrl.buildSnapshot();
    assert.equal(
      'cleanRestartOnSwitch' in builtSnap,
      false,
      'SidebarSnapshot must NOT contain legacy cleanRestartOnSwitch field',
    );
    assert.equal(
      'deferredSwitch' in builtSnap,
      false,
      'SidebarSnapshot must NOT contain removed deferredSwitch field',
    );
    assert.equal(
      'threadMode' in builtSnap.autoSwitch,
      false,
      'AutoSwitchConfigView must NOT contain removed threadMode field',
    );
    assert.equal(
      'forceDeferredSwitch' in switcherController.SwitcherController.prototype,
      false,
      'forceDeferredSwitch must be removed from SwitcherController',
    );
    assert.equal(
      'cancelDeferredSwitch' in switcherController.SwitcherController.prototype,
      false,
      'cancelDeferredSwitch must be removed from SwitcherController',
    );

    // 1. Manual switch (isAuto=false) -> calls switchAccount(process.pid), triggers antigravity.reconnect, NEVER calls workbench.action.quit
    await ctrl.runSwitch(targetAcc, false);
    assert.deepEqual(coreCalls, [
      ['switchAccount', targetAcc.id, true, false, process.pid],
    ]);
    assert.deepEqual(ctx.executedCommands, [['antigravity.reconnect']]);
    assert.equal(
      ctx.executedCommands.some((c) => c[0] === 'workbench.action.quit'),
      false,
      'Manual switch must NEVER call workbench.action.quit',
    );

    // 2. Non-reconnecting outcome (initiator_reconnect_required=false) -> does NOT trigger antigravity.reconnect or quit
    coreCalls.length = 0;
    ctx.executedCommands.length = 0;
    nextInitiatorReconnectRequired = false;
    nextSwitchOutcomes = [{ target: 'agy', mode: 'synced', detail: 'ok' }];
    await ctrl.runSwitch(targetAcc, false);
    assert.deepEqual(coreCalls, [
      ['switchAccount', targetAcc.id, true, false, process.pid],
    ]);
    assert.deepEqual(ctx.executedCommands, [], 'Non-reconnecting switch must not trigger antigravity.reconnect');

    // 2b. Case 2 Idle Initiator Window (initiator_reconnect_required=false, mode='hot_switch_in_place') -> does NOT restart AG in idle window
    coreCalls.length = 0;
    ctx.executedCommands.length = 0;
    nextInitiatorReconnectRequired = false;
    nextSwitchOutcomes = [{ target: 'hub', mode: 'hot_switch_in_place', detail: 'GetAuthStatus in-place' }];
    await ctrl.runSwitch(targetAcc, false);
    assert.deepEqual(coreCalls, [
      ['switchAccount', targetAcc.id, true, false, process.pid],
    ]);
    assert.deepEqual(
      ctx.executedCommands,
      [],
      'Case 2 idle window in-place GetAuthStatus switch must NOT call antigravity.reconnect',
    );
    nextInitiatorReconnectRequired = undefined;

    // 3. Auto-Switch (isAuto=true) -> uses unified Per-Window Adaptive Switch (no Safe/Instant queue), triggers antigravity.reconnect on Case 1, NEVER quits
    coreCalls.length = 0;
    ctx.executedCommands.length = 0;
    nextSwitchOutcomes = [{ target: 'ide', mode: 'hub_reconnected', detail: 'ok' }];
    await ctrl.runSwitch(targetAcc, true);
    assert.deepEqual(coreCalls, [
      ['switchAccount', targetAcc.id, true, true, process.pid],
    ]);
    assert.deepEqual(ctx.executedCommands, [['antigravity.reconnect']]);

    // 5. Peer Hub Hot-Reconnect Broadcast (.reconnect-peers.json): triggers antigravity.reconnect once per nonce, NEVER quits
    const tmpPeerVault = fs.mkdtempSync(path.join(os.tmpdir(), 'ag-peer-reconnect-'));
    const prevVaultEnv = process.env.AG_SWITCHER_VAULT_DIR;
    process.env.AG_SWITCHER_VAULT_DIR = tmpPeerVault;
    try {
      ctx.executedCommands.length = 0;
      outLines.length = 0;
      const handledNonces = [];
      const watcher = new syncWatcher.ExternalSyncWatcher(
        fakeCore,
        out,
        () => false,
        async () => {},
        async (nonce) => {
          handledNonces.push(nonce);
          await ctrl.handlePeerHubReconnect(nonce);
        },
      );
      const nowSec = Math.floor(Date.now() / 1000);

      // Stale (> 60s old) signal -> ignored
      fs.writeFileSync(
        path.join(tmpPeerVault, '.reconnect-peers.json'),
        JSON.stringify({
          nonce: 'stale-nonce-000',
          created_at_unix: nowSec - 120,
          peer_root_pids: [77777],
          peer_tree_pids: [77777, 88888],
        }),
      );
      assert.equal(watcher.checkPeerReconnectSignal(88888, nowSec), null);

      // Fresh signal -> unmatched PID ignored, matched tree/root PID handled once
      fs.writeFileSync(
        path.join(tmpPeerVault, '.reconnect-peers.json'),
        JSON.stringify({
          nonce: 'peer-nonce-001',
          created_at_unix: nowSec,
          peer_root_pids: [77777],
          peer_tree_pids: [77777, 88888],
        }),
      );
      assert.equal(watcher.checkPeerReconnectSignal(99999, nowSec), null);
      assert.deepEqual(handledNonces, []);

      assert.equal(watcher.checkPeerReconnectSignal(88888, nowSec), 'peer-nonce-001');
      await new Promise((r) => setTimeout(r, 15));
      assert.deepEqual(handledNonces, ['peer-nonce-001']);
      assert.deepEqual(ctx.executedCommands, [['antigravity.reconnect']]);
      assert.ok(
        outLines.some((l) =>
          l.includes('[LiveSync] Peer hub hot-reconnect signal (peer-nonce-001); triggering antigravity.reconnect.'),
        ),
        'Peer reconnect handler must log [LiveSync] Peer hub hot-reconnect signal',
      );
      // Duplicate nonce must be ignored
      assert.equal(watcher.checkPeerReconnectSignal(88888, nowSec), null);

      // Subsequent NEW nonce must still be processed (watcher stays alive because IDE never quits!)
      fs.writeFileSync(
        path.join(tmpPeerVault, '.reconnect-peers.json'),
        JSON.stringify({
          nonce: 'peer-nonce-002',
          created_at_unix: nowSec + 5,
          peer_root_pids: [77777],
          peer_tree_pids: [77777],
        }),
      );
      assert.equal(watcher.checkPeerReconnectSignal(77777, nowSec + 5), 'peer-nonce-002');
      await new Promise((r) => setTimeout(r, 15));
      assert.deepEqual(handledNonces, ['peer-nonce-001', 'peer-nonce-002']);
      assert.deepEqual(ctx.executedCommands, [['antigravity.reconnect'], ['antigravity.reconnect']]);
      assert.equal(
        ctx.executedCommands.some((c) => c[0] === 'workbench.action.quit'),
        false,
        'Peer reconnect must NEVER call workbench.action.quit',
      );

      // Paused watcher (during initiator in-flight switchAccount) STILL processes idx=0 reconnect signal at 0ms backoff,
      // and SwitcherController deduplicates so antigravity.reconnect fires strictly ONCE (no double iframe reload).
      watcher.setPaused(true);
      fs.writeFileSync(
        path.join(tmpPeerVault, '.reconnect-peers.json'),
        JSON.stringify({
          nonce: 'initiator-stagger-nonce-003',
          created_at_unix: nowSec + 8,
          peer_root_pids: [77777],
          peer_tree_pids: [77777],
        }),
      );
      const origSwitchAccount = fakeCore.switchAccount;
      fakeCore.switchAccount = async (...args) => {
        assert.equal(
          watcher.checkPeerReconnectSignal(77777, nowSec + 8),
          'initiator-stagger-nonce-003',
          'checkPeerReconnectSignal must fire at 0ms backoff even while watcher is paused during runSwitch',
        );
        await new Promise((r) => setTimeout(r, 15));
        return origSwitchAccount(...args);
      };
      try {
        ctx.executedCommands.length = 0;
        nextInitiatorReconnectRequired = true;
        await ctrl.runSwitch(targetAcc, false);
        assert.deepEqual(
          ctx.executedCommands,
          [['antigravity.reconnect']],
          'In-flight staggered reconnect signal must deduplicate post-switch reconnect to strictly 1 call',
        );
      } finally {
        fakeCore.switchAccount = origSwitchAccount;
      }

      watcher.dispose();
    } finally {
      if (prevVaultEnv === undefined) {
        delete process.env.AG_SWITCHER_VAULT_DIR;
      } else {
        process.env.AG_SWITCHER_VAULT_DIR = prevVaultEnv;
      }
      fs.rmSync(tmpPeerVault, { recursive: true, force: true });
    }

    // 6. VS Code google.google-antigravity exports.port exit-drain guard: waits for dying port to clear before antigravity.reconnect
    let simulatedHubPort = 50703;
    let portAtReconnectCall = 'not-called';
    const origGetExtension = ctx.mockVscode.extensions.getExtension;
    const origExecCmd = ctx.mockVscode.commands.executeCommand;
    ctx.mockVscode.extensions.getExtension = (id) =>
      id === 'google.google-antigravity'
        ? {
            isActive: true,
            exports: {
              get port() {
                return simulatedHubPort;
              },
            },
          }
        : undefined;
    ctx.mockVscode.commands.executeCommand = async (cmd, ...args) => {
      if (cmd === 'antigravity.reconnect') {
        portAtReconnectCall = simulatedHubPort;
        simulatedHubPort = 56914;
      }
      ctx.executedCommands.push([cmd, ...args]);
      return undefined;
    };
    try {
      ctx.executedCommands.length = 0;
      setTimeout(() => {
        simulatedHubPort = undefined;
      }, 45);
      await ctrl.handlePeerHubReconnect('peer-nonce-port-drain');
      assert.equal(
        portAtReconnectCall,
        undefined,
        'antigravity.reconnect must wait for dying hub exports.port to drain to undefined so m.refresh() clears recovery_failed and spawns a new port',
      );
      assert.deepEqual(ctx.executedCommands, [['antigravity.reconnect']]);
    } finally {
      ctx.mockVscode.extensions.getExtension = origGetExtension;
      ctx.mockVscode.commands.executeCommand = origExecCmd;
    }

    ctrl.dispose();
    sbProvider.dispose();
    expPanel.dispose();
    sb.dispose();
  });

  await test('Host Loopback & Pricing Services (lsClient.ts, litellmPricing.ts & activityService.ts): CSRF headers, timeout, redaction, alias pricing & mtime cache', async () => {
    // 1. Loopback Language Server HTTP harness for lsClient.callLsJson & ActivityService
    let lsMode = 'ok';
    const seenRequests = [];
    const lsServer = http.createServer((req, res) => {
      let body = '';
      req.on('data', (chunk) => {
        body += chunk.toString('utf8');
      });
      req.on('end', () => {
        seenRequests.push({
          method: req.method,
          url: req.url,
          csrf: req.headers['x-codeium-csrf-token'],
          connectVer: req.headers['connect-protocol-version'],
          body,
        });

        if (lsMode === 'hang') {
          return; // Intentionally stall socket past timeoutMs
        }
        if (lsMode === 'non-json') {
          res.writeHead(200, { 'Content-Type': 'text/plain' });
          res.end('not-valid-json');
          return;
        }
        if (lsMode === 'err-secret') {
          res.writeHead(500, { 'Content-Type': 'text/plain' });
          res.end('upstream token failure ya29.a0SECRET_LS_LEAK_PROBE_9876543210');
          return;
        }

        if (req.url?.endsWith('/GetUserTrajectoryDescriptions')) {
          res.writeHead(200, { 'Content-Type': 'application/json' });
          res.end(
            JSON.stringify({
              trajectoryDescriptions: [{ cascadeId: 'conv-alpha', title: 'LS Fallback Title' }],
            }),
          );
          return;
        }
        if (req.url?.endsWith('/GetCascadeTrajectoryGeneratorMetadata')) {
          res.writeHead(200, { 'Content-Type': 'application/json' });
          res.end(
            JSON.stringify({
              generatorMetadata: [
                {
                  chatModel: {
                    responseModel: 'MODEL_GOOGLE_GEMINI_3_1_PRO',
                    chatStartMetadata: { createdAt: new Date().toISOString() },
                    usage: {
                      responseId: 'req-001',
                      inputTokens: 1200,
                      outputTokens: 400,
                      cacheReadTokens: 3000,
                    },
                  },
                },
              ],
            }),
          );
          return;
        }
        if (req.url?.endsWith('/GetCascadeTrajectorySteps')) {
          res.writeHead(200, { 'Content-Type': 'application/json' });
          res.end(JSON.stringify({ steps: [] }));
          return;
        }

        res.writeHead(200, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify({ ok: true, echoed: JSON.parse(body || '{}') }));
      });
    });

    const lsPort = await new Promise((resolve, reject) => {
      lsServer.listen(0, '127.0.0.1', () => {
        const addr = lsServer.address();
        resolve(typeof addr === 'object' && addr ? addr.port : 0);
      });
      lsServer.on('error', reject);
    });

    const endpoint = { port: lsPort, csrfToken: 'csrf-test-token-123', protocol: 'http' };
    const tempStorage = fs.mkdtempSync(path.join(os.tmpdir(), 'ag-qa-act-'));

    try {
      // 1a. Valid Connect/JSON call
      const okResp = await lsClient.callLsJson(endpoint, 'GetUserStatus', { ping: 1 }, 2000);
      assert.equal(okResp.ok, true);
      assert.equal(okResp.echoed.ping, 1);
      assert.equal(seenRequests[0].method, 'POST');
      assert.equal(seenRequests[0].csrf, 'csrf-test-token-123');
      assert.equal(seenRequests[0].connectVer, '1');
      assert.ok(seenRequests[0].url.endsWith('/GetUserStatus'));

      // 1b. Non-JSON 200 body safely resolves null
      lsMode = 'non-json';
      const nullResp = await lsClient.callLsJson(endpoint, 'GetUserStatus', {}, 2000);
      assert.equal(nullResp, null);

      // 1c. HTTP 500 error body redacts embedded OAuth access tokens
      lsMode = 'err-secret';
      await assert.rejects(
        () => lsClient.callLsJson(endpoint, 'GetUserStatus', {}, 2000),
        (err) => {
          assert.ok(err instanceof Error);
          assert.ok(!err.message.includes('ya29.a0SECRET_LS_LEAK_PROBE_9876543210'));
          assert.ok(err.message.includes('[REDACTED]'));
          return true;
        },
      );

      // 1d. Socket stall aborts cleanly on timeoutMs
      lsMode = 'hang';
      await assert.rejects(
        () => lsClient.callLsJson(endpoint, 'GetUserStatus', {}, 80),
        /GetUserStatus timeout/,
      );

      // 2. LiteLLM remote rate catalog parsing, alias resolution & offline fallback
      const origFetch = globalThis.fetch;
      try {
        globalThis.fetch = async () => ({
          ok: false,
          status: 503,
          json: async () => ({}),
        });
        await litellmPricing.initPricingCatalog(); // Must NOT throw on network outage

        globalThis.fetch = async () => ({
          ok: true,
          status: 200,
          json: async () => ({
            sample_spec: { input_cost_per_token: 999 },
            'vertex_ai/gemini-3.1-pro': {
              mode: 'chat',
              input_cost_per_token: 0.000002,
              output_cost_per_token: 0.000012,
              cache_read_input_token_cost: 0.0000002,
            },
            'anthropic/claude-sonnet-4.6': {
              mode: 'chat',
              input_cost_per_token: 0.000003,
              output_cost_per_token: 0.000015,
            },
            'text-embedding-004': {
              mode: 'embedding',
              input_cost_per_token: 0.000001,
            },
          }),
        });
        await litellmPricing.initPricingCatalog();

        const gemRate = litellmPricing.resolveLiteLlmPricing('models/gemini-3.1-pro-preview');
        assert.ok(gemRate, 'Expected Gemini preview slug to match canonical gemini-3.1-pro');
        assert.equal(gemRate.inputCostPerToken, 0.000002);

        const claDotted = litellmPricing.resolveLiteLlmPricing('claude-sonnet-4-6');
        assert.ok(claDotted, 'Expected hyphenated claude-sonnet-4-6 to match dotted claude-sonnet-4.6');
        assert.equal(claDotted.outputCostPerToken, 0.000015);

        const claThinking = litellmPricing.resolveLiteLlmPricing('claude-sonnet-4.6-thinking');
        assert.ok(claThinking, 'Expected -thinking suffix to strip and match claude-sonnet-4.6');
        assert.equal(claThinking.inputCostPerToken, 0.000003);

        assert.equal(
          litellmPricing.resolveLiteLlmPricing('text-embedding-004'),
          null,
          'Non-chat/completion modes must be ignored',
        );
      } finally {
        globalThis.fetch = origFetch;
      }

      // 3. ActivityService mtime cache persistence & deleted conversation pruning
      lsMode = 'ok';
      let catalogItems = [{ id: 'conv-alpha', title: '', mtime_ms: Date.now() }];
      const fakeCoreForAct = {
        convCatalog: async () => ({ items: catalogItems }),
      };
      const actSvc = new activityService.ActivityService(fakeCoreForAct, { fsPath: tempStorage });
      actSvc.updateUserPricing({ 'gemini-3-pro': { input: 4, output: 20, cache: 0.4 } });

      const sum1 = await actSvc.getSummary('7d', endpoint, false);
      assert.ok(sum1.totalTokens >= 4600, `Expected aggregated tokens >= 4600, got ${sum1.totalTokens}`);
      assert.ok(
        fs.existsSync(path.join(tempStorage, 'activity-cache-v2.json')),
        'activity-cache-v2.json must be persisted atomically',
      );

      const reqCountAfterFirst = seenRequests.length;
      await actSvc.getSummary('7d', endpoint, false);
      const generatorCallsSecondPass = seenRequests
        .slice(reqCountAfterFirst)
        .filter((r) => r.url?.endsWith('/GetCascadeTrajectoryGeneratorMetadata'));
      assert.equal(
        generatorCallsSecondPass.length,
        0,
        'Unchanged mtime_ms conversation must be served from cache without re-fetching trajectory metadata',
      );

      // 4. Deleting all conversations (`items: []`) MUST prune stale cached entries instead of freezing old totals
      catalogItems = [];
      const sumEmpty = await actSvc.getSummary('7d', endpoint, false);
      assert.equal(sumEmpty.totalTokens, 0, 'Empty convCatalog must prune deleted conversations from RAM/disk cache');
      assert.equal(sumEmpty.apiTurns, 0);
      assert.equal(sumEmpty.error ?? null, null);

      // 5. Language Server HTTP 500 failure surfaces `activity.error` for `[Retry]` CTA and heals once LS recovers
      catalogItems = [{ id: 'conv-beta', title: '', mtime_ms: Date.now() }];
      lsMode = 'err-secret';
      const sumErr = await actSvc.getSummary('7d', endpoint, true);
      assert.ok(sumErr.error && sumErr.error.length > 0, 'LS trajectory 500 failure must surface activity.error');
      assert.ok(!sumErr.error.includes('SECRET_LS_LEAK_PROBE'), 'activity.error must never leak raw upstream tokens');

      lsMode = 'ok';
      const sumHealed = await actSvc.getSummary('7d', endpoint, true);
      assert.equal(sumHealed.error ?? null, null, 'Retry after LS recovery must clear activity.error');
      assert.ok(sumHealed.totalTokens >= 4600, 'Retry after LS recovery must populate trajectory tokens');
    } finally {
      lsServer.closeAllConnections?.();
      lsServer.close();
      fs.rmSync(tempStorage, { recursive: true, force: true, maxRetries: 3 });
    }
  });

  await test('Real Sidecar IPC E2E Contract (CoreClient.ts <-> compiled ag-switcher-core): isolated vault, backup roundtrip, redaction & PKCE OAuth loopback', async () => {
    // 1. Missing binary guard when extensionPath has no staged or target binary
    const isolatedEmptyRoot = fs.mkdtempSync(path.join(os.tmpdir(), 'ag-qa-nobin-'));
    const emptyExtDir = path.join(isolatedEmptyRoot, 'extension');
    fs.mkdirSync(emptyExtDir, { recursive: true });
    try {
      const missingClient = new coreClient.CoreClient({
        extensionPath: emptyExtDir,
        asAbsolutePath: (rel) => path.join(emptyExtDir, rel),
      });
      await assert.rejects(
        () => missingClient.ping(),
        (err) => err instanceof coreClient.CoreError && err.code === 'CORE_BINARY_MISSING',
      );
    } finally {
      fs.rmSync(isolatedEmptyRoot, { recursive: true, force: true, maxRetries: 3 });
    }

    // 2. Real binary discovery (staged extension/bin/ or core/target/{release,debug}/)
    const realClient = new coreClient.CoreClient({
      extensionPath: extDir,
      asAbsolutePath: (rel) => path.join(extDir, rel),
    });
    const resolvedBin = realClient.getBinaryPath();
    assert.ok(
      fs.existsSync(resolvedBin),
      `Compiled ag-switcher-core binary is required for E2E IPC test (checked ${resolvedBin}). Build core first via "cargo build" or "node scripts/verify-pre-push.mjs --full".`,
    );

    const prevVaultEnv = process.env.AG_SWITCHER_VAULT_DIR;
    const tempBase = fs.mkdtempSync(path.join(os.tmpdir(), 'ag-qa-e2e-'));
    const unicodeVaultDir = path.join(tempBase, 'Nguyễn Văn A — E2E Vault');
    process.env.AG_SWITCHER_VAULT_DIR = unicodeVaultDir;

    try {
      const pingRes = await realClient.ping();
      assert.equal(typeof pingRes.version, 'string');
      assert.equal(pingRes.account_count, 0);
      assert.ok(pingRes.vault_dir.includes('E2E Vault'));

      const emptyList = await realClient.list();
      assert.deepEqual(emptyList.accounts, []);

      const fallback0 = await realClient.recommendFallback({
        pool: 'gemini',
        threshold: 5,
        minGain: 10,
      });
      assert.equal(fallback0.should_switch, false);

      // Idempotent remove on unknown ID + structured ACCOUNT_NOT_FOUND CoreError on copyAccountToken
      const idempotentRem = await realClient.removeAccount('does-not-exist-99');
      assert.equal(idempotentRem.removed, false);

      await assert.rejects(
        () => realClient.copyAccountToken('does-not-exist-99'),
        (err) => err instanceof coreClient.CoreError && err.code === 'ACCOUNT_NOT_FOUND',
      );

      // stdin token validation & secret redaction across real child pipe
      const secretAccessProbe = 'ya29.a0AfH6SMC_SENSITIVE_IPC_E2E_PROBE_9876543210abcdef';
      await assert.rejects(
        () => realClient.addAccountByToken(secretAccessProbe, { channel: 'unified' }),
        (err) => {
          assert.ok(err instanceof coreClient.CoreError);
          assert.equal(err.code, 'INVALID_TOKEN');
          assert.ok(
            !err.message.includes(secretAccessProbe),
            `Leaked stdin secret in CoreError: ${err.message}`,
          );
          return true;
        },
      );

      // Portable archive import -> redacted list -> export -> remove roundtrip
      const rawRefreshSecret = '1//0gE2E_PORTABLE_REFRESH_SECRET_DO_NOT_EXPOSE_12345';
      const rawAccessSecret = 'ya29.a0E2E_PORTABLE_ACCESS_SECRET_DO_NOT_EXPOSE_12345';
      const seedArchivePath = path.join(tempBase, 'seed-archive.json');
      fs.writeFileSync(
        seedArchivePath,
        JSON.stringify({
          magic: 'ag-account-switcher-archive-v2',
          exported_at: Math.floor(Date.now() / 1000),
          profiles: [
            {
              id: 'e2e-prof-01',
              email: 'e2e.sandbox@example.com',
              display_name: 'E2E Sandbox Account',
              preferred_track: 'unified',
              grants: {
                unified: {
                  access_token: rawAccessSecret,
                  refresh_token: rawRefreshSecret,
                  expires_in: 3600,
                  expires_at: Math.floor(Date.now() / 1000) + 3600,
                  token_type: 'Bearer',
                },
              },
              disabled: false,
              banned: false,
              validation_blocked: false,
              created_at: Math.floor(Date.now() / 1000),
              last_used: Math.floor(Date.now() / 1000),
            },
          ],
        }),
        'utf8',
      );

      const imported = await realClient.importBackup(seedArchivePath);
      assert.equal(imported.imported, 1);

      const listed = await realClient.list();
      assert.equal(listed.accounts.length, 1);
      assert.equal(listed.accounts[0].email, 'e2e.sandbox@example.com');
      const serializedList = JSON.stringify(listed);
      assert.ok(
        !serializedList.includes(rawRefreshSecret) && !serializedList.includes(rawAccessSecret),
        'AccountView IPC response must never expose raw OAuth tokens',
      );

      const exportedPath = path.join(tempBase, 'out-backup.json');
      const weakExportPath = path.join(tempBase, 'weak-backup.json');
      await assert.rejects(
        () => realClient.exportBackup(weakExportPath, 'short7!'),
        (err) => err instanceof coreClient.CoreError && err.code === 'WEAK_PASSPHRASE',
      );
      assert.equal(fs.existsSync(weakExportPath), false, 'Weak passphrase export must write zero files');

      const backupPass = '  StrongSidecarPass!2027  ';
      const exported = await realClient.exportBackup(exportedPath, backupPass);
      assert.equal(exported.count, 1);
      assert.equal(exported.encrypted, true);
      assert.ok(fs.existsSync(exportedPath));

      const exportedRaw = fs.readFileSync(exportedPath, 'utf8');
      assert.ok(exportedRaw.includes('ag-account-switcher-archive-v3-encrypted'));
      assert.ok(exportedRaw.includes('agsv3p:'));
      assert.ok(
        !exportedRaw.includes(rawRefreshSecret) &&
          !exportedRaw.includes(rawAccessSecret) &&
          !exportedRaw.includes('1//') &&
          !exportedRaw.includes('ya29.'),
        'Encrypted backup on disk must contain ZERO plaintext tokens',
      );

      const removed = await realClient.removeAccount('e2e-prof-01');
      assert.equal(removed.removed, true);

      // Importing encrypted v3 backup without passphrase -> PASSPHRASE_REQUIRED
      await assert.rejects(
        () => realClient.importBackup(exportedPath),
        (err) => err instanceof coreClient.CoreError && err.code === 'PASSPHRASE_REQUIRED',
      );

      // Importing encrypted v3 backup with wrong passphrase -> INVALID_PASSPHRASE (and zero passphrase leak!)
      const wrongPass = 'WrongSidecarPass!2027';
      await assert.rejects(
        () => realClient.importBackup(exportedPath, wrongPass),
        (err) =>
          err instanceof coreClient.CoreError &&
          err.code === 'INVALID_PASSPHRASE' &&
          !err.message.includes(wrongPass),
      );

      // Importing encrypted v3 backup with matching passphrase restores cleanly and clears tombstone
      const restoredV3 = await realClient.importBackup(exportedPath, backupPass);
      assert.equal(restoredV3.imported, 1);

      const removedAgain = await realClient.removeAccount('e2e-prof-01');
      assert.equal(removedAgain.removed, true);

      // NDJSON streaming `startOAuthLogin`: immediate PKCE S256 127.0.0.1 auth_url + CSRF mismatch rejection
      let resolveAuthEvt;
      const authEvtPromise = new Promise((resolve) => {
        resolveAuthEvt = resolve;
      });
      const loginHandle = realClient.startOAuthLogin('unified', undefined, (evt) => {
        resolveAuthEvt(evt);
      });

      const authEvt = await authEvtPromise;
      assert.equal(authEvt.event, 'auth_url');
      assert.ok(authEvt.redirect_uri.startsWith('http://127.0.0.1:'));
      assert.ok(authEvt.auth_url.includes('code_challenge_method=S256'));

      await new Promise((resolve) => {
        const parsedRedirect = new URL(`${authEvt.redirect_uri}?code=fake_code&state=forged_wrong_csrf_state`);
        const req = http.get(
          {
            hostname: parsedRedirect.hostname,
            port: parsedRedirect.port,
            path: `${parsedRedirect.pathname}${parsedRedirect.search}`,
            agent: false,
          },
          (res) => {
            res.resume();
            res.on('end', resolve);
          },
        );
        req.on('error', resolve);
      });

      await assert.rejects(
        () => loginHandle.promise,
        (err) => err instanceof coreClient.CoreError && err.code === 'OAUTH_FAILED',
      );
      loginHandle.cancel();
    } finally {
      if (prevVaultEnv === undefined) {
        delete process.env.AG_SWITCHER_VAULT_DIR;
      } else {
        process.env.AG_SWITCHER_VAULT_DIR = prevVaultEnv;
      }
      fs.rmSync(tempBase, { recursive: true, force: true, maxRetries: 3 });
    }
  });

  await test('Full-Loop Auto-Switch & Low-Quota Alert E2E (Live Hub Quota -> Real recommend-fallback -> 60s Cooldown, Settings Trigger & Mute Rollover)', async () => {
    const coreBinName = process.platform === 'win32' ? 'ag-switcher-core.exe' : 'ag-switcher-core';
    const coreBinPath = path.join(extDir, 'bin', coreBinName);
    if (!fs.existsSync(coreBinPath)) {
      console.log(`        (Note: skipped real Auto-Switch E2E — ${coreBinPath} not staged)`);
      return;
    }

    // 1. Unit assertions for resolveLiveActivePoolPct across pools, freshness & missing snapshots
    const nowSec = Math.floor(Date.now() / 1000);
    const storedAcc = {
      id: 'auto-active-01',
      email: 'active@corp.example',
      channels: ['unified'],
      has_device_profile: true,
      disabled: false,
      banned: false,
      validation_blocked: false,
      active_on: ['ide'],
      quota: {
        gemini_pct: 45,
        claude_pct: 52,
        last_updated: nowSec - 90,
        is_forbidden: false,
        groups: [
          {
            display_name: 'Gemini',
            buckets: [{ bucket_id: 'g-5h', window: '5h', remaining_fraction: 0.45 }],
          },
        ],
      },
    };
    const makeLiveHub = (email, gemFrac, claFrac) => ({
      userStatus: {
        email,
        cascadeModelConfigData: {
          clientModelConfigs: [
            {
              label: 'Gemini 3.1 Pro',
              modelOrAlias: { model: 'MODEL_GOOGLE_GEMINI_3_1_PRO' },
              quotaInfo: { remainingFraction: gemFrac },
            },
            {
              label: 'Claude Sonnet 4.6',
              modelOrAlias: { model: 'MODEL_ANTHROPIC_CLAUDE_SONNET_4_6' },
              quotaInfo: { remainingFraction: claFrac },
            },
          ],
        },
      },
    });

    const freshAtMs = Date.now();
    assert.equal(
      cardBuilder.resolveLiveActivePoolPct(storedAcc, makeLiveHub('other@corp.example', 0.03, 0.08), freshAtMs, 'any'),
      undefined,
      'Mismatched hub email must never override active account quota',
    );
    assert.equal(
      cardBuilder.resolveLiveActivePoolPct(storedAcc, makeLiveHub('active@corp.example', 0.03, 0.08), (nowSec - 88) * 1000, 'any'),
      undefined,
      'Hub snapshot within <= 5s of stored CloudCode snapshot must defer to stored snapshot',
    );
    assert.equal(
      cardBuilder.resolveLiveActivePoolPct(storedAcc, makeLiveHub('ACTIVE@corp.example', 0.03, 0.19), freshAtMs, 'gemini'),
      3,
    );
    assert.equal(
      cardBuilder.resolveLiveActivePoolPct(storedAcc, makeLiveHub('ACTIVE@corp.example', 0.25, 0.04), freshAtMs, 'claude'),
      4,
    );
    assert.equal(
      cardBuilder.resolveLiveActivePoolPct(storedAcc, makeLiveHub('ACTIVE@corp.example', 0.25, 0.04), freshAtMs, 'any'),
      4,
    );
    assert.equal(
      cardBuilder.resolveLiveActivePoolPct({ ...storedAcc, quota: undefined }, makeLiveHub('active@corp.example', 0.04, 0.6), 1000, 'gemini'),
      4,
      'Missing stored quota snapshot must immediately fall back to live hub 5h quota',
    );

    // 2. Full-Loop E2E with real ag-switcher-core binary (`list` + `recommend-fallback`) & sandboxed `switchAccount`
    const tempBase = fs.mkdtempSync(path.join(os.tmpdir(), 'ag-qa-autoswitch-e2e-'));
    const tempVault = path.join(tempBase, 'vault');
    const prevVaultEnv = process.env.AG_SWITCHER_VAULT_DIR;
    process.env.AG_SWITCHER_VAULT_DIR = tempVault;

    const fakeGlobalState = new Map();
    const extContext = {
      subscriptions: [],
      extensionUri: ctx.mockVscode.Uri.file(extDir),
      extensionPath: extDir,
      globalStorageUri: ctx.mockVscode.Uri.file(path.join(tempBase, 'globalStorage')),
      extension: { id: 'pnam1609.ag-account-switcher' },
      asAbsolutePath: (rel) => path.join(extDir, rel),
      globalState: {
        get: (k, d) => (fakeGlobalState.has(k) ? fakeGlobalState.get(k) : d),
        update: async (k, v) => {
          fakeGlobalState.set(k, v);
        },
      },
    };

    const realCore = new coreClient.CoreClient(extContext);
    const seedPath = path.join(tempBase, 'autoswitch-seed.json');
    const futureReset = new Date(Date.now() + 3 * 3600_000).toISOString();
    fs.writeFileSync(
      seedPath,
      JSON.stringify({
        magic: 'ag-account-switcher-archive-v2',
        exported_at: nowSec,
        profiles: [
          {
            id: 'auto-active-01',
            email: 'active@corp.example',
            preferred_track: 'unified',
            grants: {
              unified: {
                access_token: 'ya29.mock_auto_act',
                refresh_token: '1//0gMockAutoSwitchActiveToken111111',
                expires_in: 3600,
                expires_at: nowSec + 3600,
                token_type: 'Bearer',
              },
            },
            quota: {
              subscription_tier: 'Google AI Pro',
              last_updated: nowSec - 120,
              is_forbidden: false,
              models: [],
              groups: [
                {
                  display_name: 'Gemini',
                  buckets: [
                    { bucket_id: 'g-5h', window: '5h', remaining_fraction: 0.45, reset_time: futureReset },
                    { bucket_id: 'g-7d', window: '7d', remaining_fraction: 0.88, reset_time: futureReset },
                  ],
                },
              ],
            },
            disabled: false,
            banned: false,
            validation_blocked: false,
            created_at: nowSec,
            last_used: nowSec,
          },
          {
            id: 'auto-standby-02',
            email: 'standby@corp.example',
            preferred_track: 'unified',
            grants: {
              unified: {
                access_token: 'ya29.mock_auto_stb',
                refresh_token: '1//0gMockAutoSwitchStandbyToken222222',
                expires_in: 3600,
                expires_at: nowSec + 3600,
                token_type: 'Bearer',
              },
            },
            quota: {
              subscription_tier: 'Google AI Ultra',
              last_updated: nowSec - 20,
              is_forbidden: false,
              models: [],
              groups: [
                {
                  display_name: 'Gemini',
                  buckets: [
                    { bucket_id: 'g-5h', window: '5h', remaining_fraction: 0.9, reset_time: futureReset },
                    { bucket_id: 'g-7d', window: '7d', remaining_fraction: 0.95, reset_time: futureReset },
                  ],
                },
              ],
            },
            disabled: false,
            banned: false,
            validation_blocked: false,
            created_at: nowSec,
            last_used: nowSec,
          },
        ],
      }),
      'utf8',
    );
    await realCore.importBackup(seedPath);

    let liveGemFraction = 0.04; // Live hub dropped to 4% while disk still says 45%!
    let switchBehavior = 'ok';
    const switchCalls = [];
    const recommendSpy = [];
    const origRecommend = realCore.recommendFallback.bind(realCore);
    realCore.recommendFallback = async (opts) => {
      recommendSpy.push(opts);
      return origRecommend(opts);
    };
    realCore.hubStatus = async () => ({
      hubs: [],
      running_cascades: [],
      primary_user_status: makeLiveHub('active@corp.example', liveGemFraction, 0.8),
    });
    realCore.refreshQuotas = async () => ({ results: [] });
    realCore.switchAccount = async (id, syncWsl, isAuto, hostPid) => {
      switchCalls.push({ id, syncWsl, isAuto, hostPid });
      if (switchBehavior === 'cli_busy') {
        throw new coreClient.CoreError(
          'SWITCH_FAILED',
          'Auto-switch aborted: active standalone agy CLI session detected.',
        );
      }
      return {
        account_id: id,
        email: 'standby@corp.example',
        initiator_reconnect_required: true,
        outcomes: [{ target: 'ide', mode: 'hub_reconnected', detail: 'auto ok' }],
      };
    };

    ctx.configMap.set('autoSwitchEnabled', false);
    ctx.configMap.set('quotaAlertThreshold', 10);
    ctx.configMap.set('autoSwitchPool', 'gemini');
    ctx.configMap.set('liveExternalSync', false);
    ctx.configMap.set('autoCaptureOnStartup', false);

    const cfg = new configStore.ConfigStore(extContext);
    const sb = new statusBar.SwitcherStatusBar();
    const out = ctx.mockVscode.window.createOutputChannel('AutoSwitchE2E');
    const sbProvider = new sidebarProvider.SidebarProvider(ctx.mockVscode.Uri.file(extDir), {
      onReady: async () => {},
      onRefresh: async () => {},
      onCaptureCurrent: async () => {},
      onAddAccount: async () => {},
      onAddAccountByToken: async () => {},
      onSwitchAccount: async () => {},
      onReauthAccount: async () => {},
      onAddAccountChannel: async () => {},
      onCopyAccountToken: async () => {},
      onRemoveAccount: async () => {},
      onUpdateAutoSwitch: async () => {},
      onSetActivityRange: async () => {},
      onOpenActivityExplorer: async () => {},
      onSetPollInterval: async () => {},
    });
    const expPanel = new activityExplorerPanel.ActivityExplorerPanel(ctx.mockVscode.Uri.file(extDir), {
      onReady: async () => {},
      onRefresh: async () => {},
      onSetActivityRange: async () => {},
    });
    const fakeAct = {
      getCachedSummary: () => createDirtyActivitySummary('24h', 0),
      getSummary: async () => createDirtyActivitySummary('24h', 0),
      updateUserPricing: () => undefined,
    };

    const ctrl = new switcherController.SwitcherController(
      realCore,
      cfg,
      sb,
      fakeAct,
      sbProvider,
      expPanel,
      out,
    );

    const waitForAutoCheck = async () => {
      for (let i = 0; i < 60; i++) {
        if (!ctrl.autoCheckInFlight && !ctrl.isBusy) {
          await new Promise((r) => setTimeout(r, 25));
          if (!ctrl.autoCheckInFlight && !ctrl.isBusy) return;
        }
        await new Promise((r) => setTimeout(r, 20));
      }
    };

    try {
      // Phase A: Auto-Switch OFF -> live 4% triggers Low-Quota Warning Toast & Mute persistence
      ctx.warningPrompts.length = 0;
      ctx.setNextWarningResponse('Mute');
      await ctrl.refreshState(false);
      await waitForAutoCheck();

      assert.ok(recommendSpy.length >= 1, 'refreshState must invoke real recommendFallback');
      assert.equal(recommendSpy[0].activePct, 4, 'Live hub 4% must be forwarded via --active-pct overriding stale 45% disk quota');
      assert.equal(switchCalls.length, 0, 'Auto-Switch OFF must not auto-switch');
      assert.equal(ctx.warningPrompts.length, 1, 'Low quota with Auto-Switch OFF must show warning prompt');
      assert.ok(
        ctx.warningPrompts[0].message.includes('active@corp.example is low (4%)') &&
          ctx.warningPrompts[0].message.includes('standby@corp.example (90%)'),
        `Unexpected low-quota prompt: ${ctx.warningPrompts[0].message}`,
      );
      assert.ok('auto-active-01' in cfg.getMuteMap(), 'Clicking Mute must persist account mute in ConfigStore');

      // Muted account suppresses subsequent warning even after prompt cooldown resets
      ctrl.lastLowQuotaPromptAt = 0;
      ctx.warningPrompts.length = 0;
      await ctrl.refreshState(false);
      await waitForAutoCheck();
      assert.equal(ctx.warningPrompts.length, 0, 'Muted account must suppress low-quota warning');

      // Live quota recovery (75% > 10%) automatically clears mute entry
      liveGemFraction = 0.75;
      await ctrl.refreshState(false);
      await waitForAutoCheck();
      assert.equal('auto-active-01' in cfg.getMuteMap(), false, 'Quota recovery above threshold must auto-unmute account');

      // Phase B: Live quota drops to 4% -> enabling Auto-Switch immediately switches with 0s lag + 60s cooldown
      liveGemFraction = 0.04;
      await ctrl.refreshState(false);
      await waitForAutoCheck();
      ctx.executedCommands.length = 0;

      await ctrl.updateAutoSwitch({ enabled: true, threshold: 10, pool: 'gemini' });
      await waitForAutoCheck();

      assert.equal(switchCalls.length, 1, 'Enabling Auto-Switch when live quota is 4% must switch immediately without waiting 60s');
      assert.deepEqual(switchCalls[0], {
        id: 'auto-standby-02',
        syncWsl: true,
        isAuto: true,
        hostPid: process.pid,
      });
      assert.ok(
        ctx.executedCommands.some((c) => c[0] === 'antigravity.reconnect'),
        'Auto-Switch Case 1 outcome must trigger antigravity.reconnect',
      );
      assert.equal(
        ctx.executedCommands.some((c) => c[0] === 'workbench.action.quit'),
        false,
        'Auto-Switch must NEVER close IDE windows',
      );

      // Immediate back-to-back refresh within 60s cooldown must NOT trigger a second switch
      await ctrl.refreshState(false);
      await waitForAutoCheck();
      assert.equal(switchCalls.length, 1, '60s AUTO_SWITCH_COOLDOWN_MS must block back-to-back auto-switches');

      // Phase C: Native VS Code Settings change after cooldown + CLI fail-closed abort logs silently (0 error modal spam)
      ctrl.lastAutoSwitchAt = 0;
      switchBehavior = 'cli_busy';
      ctx.errorMessages.length = 0;
      ctrl.handleConfigurationChange({
        affectsConfiguration: (k) => k === 'antigravitySwitcher.quotaAlertThreshold',
      });
      await waitForAutoCheck();

      assert.equal(switchCalls.length, 2, 'Native VS Code Settings threshold update must immediately evaluate Auto-Switch');
      assert.equal(ctx.errorMessages.length, 0, 'Fail-closed CLI auto-switch abort must NOT spam modal error popups');
      assert.ok(
        out.lines.some((l) => l.includes('Auto-switch skipped') && l.includes('standalone agy CLI')),
        'Fail-closed CLI abort must log cleanly to OutputChannel',
      );
      assert.ok(ctrl.lastAutoSwitchAt > 0, 'Failed auto-switch attempt must still arm 60s cooldown against retry storms');

      // Phase D: Un-dismissed non-modal low-quota toast MUST NOT hold autoCheckInFlight=true and deadlock later Auto-Switch enablement
      await ctrl.updateAutoSwitch({ enabled: false, threshold: 10, pool: 'gemini' });
      await waitForAutoCheck();
      await cfg.saveMuteMap({});
      ctrl.lastLowQuotaPromptAt = 0;
      ctrl.lastAutoSwitchAt = 0;
      switchBehavior = 'ok';
      const origShowWarn = ctx.mockVscode.window.showWarningMessage;
      let pendingToastCount = 0;
      ctx.mockVscode.window.showWarningMessage = () => {
        pendingToastCount++;
        return new Promise(() => {}); // User leaves toast sitting open in VS Code Notification Center
      };
      try {
        await ctrl.refreshState(false);
        await waitForAutoCheck();
        assert.equal(pendingToastCount, 1, 'Low-quota warning toast must be displayed while Auto-Switch is OFF');
        assert.equal(ctrl.autoCheckInFlight, false, 'Non-modal warning toast must not keep autoCheckInFlight locked');

        await ctrl.updateAutoSwitch({ enabled: true, threshold: 10, pool: 'gemini' });
        await waitForAutoCheck();
        assert.equal(
          switchCalls.length,
          3,
          'Enabling Auto-Switch while an unread low-quota toast remains open must trigger failover immediately',
        );
      } finally {
        ctx.mockVscode.window.showWarningMessage = origShowWarn;
      }

      // Phase E: Enabling Auto-Switch WHILE a background recommendFallback check is still in-flight
      // must queue re-evaluation (`autoCheckPending`) instead of dropping the user's toggle!
      await ctrl.updateAutoSwitch({ enabled: false, threshold: 10, pool: 'gemini' });
      await waitForAutoCheck();
      ctrl.lastAutoSwitchAt = 0;
      const prevRecommend = realCore.recommendFallback;
      let releaseSlowRecommend;
      let slowOnce = true;
      realCore.recommendFallback = async (opts) => {
        if (slowOnce) {
          slowOnce = false;
          await new Promise((r) => {
            releaseSlowRecommend = r;
          });
        }
        return prevRecommend(opts);
      };
      try {
        const bgRefresh = ctrl.refreshState(false);
        await bgRefresh;
        // `checkAutoSwitchAndAlert` is now mid-flight inside slow `recommendFallback` (`autoCheckInFlight === true`)
        assert.equal(ctrl.autoCheckInFlight, true);
        await ctrl.updateAutoSwitch({ enabled: true, threshold: 10, pool: 'gemini' });
        releaseSlowRecommend();
        await waitForAutoCheck();
        assert.equal(
          switchCalls.length,
          4,
          'Enabling Auto-Switch during an in-flight background check must never drop immediate failover',
        );
      } finally {
        realCore.recommendFallback = prevRecommend;
      }
    } finally {
      ctrl.dispose();
      sbProvider.dispose();
      expPanel.dispose();
      sb.dispose();
      out.dispose();
      ctx.configMap.clear();
      if (prevVaultEnv === undefined) {
        delete process.env.AG_SWITCHER_VAULT_DIR;
      } else {
        process.env.AG_SWITCHER_VAULT_DIR = prevVaultEnv;
      }
      fs.rmSync(tempBase, { recursive: true, force: true, maxRetries: 3 });
    }
  });

  await test('Blocked Account Presentation & Smart Verify Flow: validation_url / appeal_url sanitization, live re-check, zero OAuth loop & invalid_grant fallback', async () => {
    const {
      sanitizeGoogleActionUrl,
      resolvePreferredOAuthChannel,
      looksLikeOAuthTokenRefreshFailure,
    } = switcherController;

    // 1. Strict HTTPS *.google.com URL sanitizer & helper invariants
    const validGoogleVerifyUrl =
      'https://accounts.google.com/v3/signin/continue?plt=PLT_TEST_SECRET_TOKEN&continue=https://developers.google.com/gemini-code-assist/auth/auth_success_gemini&sarp=1';
    const validGoogleAppealUrl = 'https://support.google.com/accounts/contact/disabled2?hl=en';
    assert.equal(sanitizeGoogleActionUrl(validGoogleVerifyUrl), validGoogleVerifyUrl);
    assert.equal(sanitizeGoogleActionUrl(validGoogleAppealUrl), validGoogleAppealUrl);

    for (const bad of [
      'http://accounts.google.com/v3/signin',
      'javascript:alert(1)',
      'file:///etc/passwd',
      'https://accounts.google.com.evil.com/verify',
      'https://notgoogle.com/verify',
      'https://evil.com@accounts.google.com/verify',
      'https://accounts.google.com:8443/verify',
      'https://accounts.google.com/verify\nInjected',
      '',
    ]) {
      assert.equal(sanitizeGoogleActionUrl(bad), null, `Must reject unsafe URL: ${bad}`);
    }

    assert.equal(resolvePreferredOAuthChannel({ channels: ['unified'] }), 'unified');
    assert.equal(resolvePreferredOAuthChannel({ channels: ['gcp'] }), 'gcp');
    assert.equal(resolvePreferredOAuthChannel({ channels: ['unified', 'standard'] }), 'standard');
    assert.equal(looksLikeOAuthTokenRefreshFailure('HTTP 400: {"error":"invalid_grant"}'), true);
    assert.equal(
      looksLikeOAuthTokenRefreshFailure('Token endpoint rejected grant (400): {"error":"invalid_client"}'),
      true,
    );
    assert.equal(looksLikeOAuthTokenRefreshFailure('VALIDATION_REQUIRED'), false);

    // 2. AccountCardBuilder, QuickPick & StatusBar distinguish validation_blocked vs banned vs is_forbidden
    const blockedList = {
      clients: {
        ide: { running: true, active_account_id: 'acc-ban-01', active_email: 'banned@example.com' },
        classic: { running: false },
        agy: { running: false },
      },
      accounts: [
        {
          id: 'acc-val-01',
          email: 'verify.me@gmail.com',
          channels: ['standard'],
          has_device_profile: true,
          disabled: false,
          banned: false,
          validation_blocked: true,
          validation_url: validGoogleVerifyUrl,
          active_on: [],
          last_used: 1_700_000_000,
          quota: { is_forbidden: true, last_updated: 1_700_000_000, groups: [] },
        },
        {
          id: 'acc-ban-01',
          email: 'banned@example.com',
          channels: ['unified'],
          has_device_profile: true,
          disabled: false,
          banned: true,
          validation_blocked: false,
          appeal_url: validGoogleAppealUrl,
          active_on: ['ide'],
          last_used: 1_700_000_000,
          quota: { is_forbidden: true, last_updated: 1_700_000_000, groups: [] },
        },
        {
          id: 'acc-forb-01',
          email: 'forbidden@example.com',
          channels: ['standard'],
          has_device_profile: true,
          disabled: false,
          banned: false,
          validation_blocked: false,
          active_on: [],
          last_used: 1_700_000_000,
          quota: { is_forbidden: true, last_updated: 1_700_000_000, groups: [] },
        },
      ],
    };

    const built = cardBuilder.buildAccountCardsFromRust({
      list: blockedList,
      localData: null,
      localDataAt: 0,
      activeEmailRaw: 'banned@example.com',
    });
    const valCard = built.find((c) => c.id === 'acc-val-01');
    const banCard = built.find((c) => c.id === 'acc-ban-01');
    const forbCard = built.find((c) => c.id === 'acc-forb-01');

    assert.equal(valCard?.errorMessage, 'Validation required · Verify Google account');
    assert.equal(valCard?.hasValidationUrl, true);
    assert.equal('validation_url' in valCard, false, 'AccountCard must NOT leak raw validation_url into Webview state');
    assert.equal(banCard?.errorMessage, 'Account suspended · Appeal required');
    assert.equal(banCard?.hasAppealUrl, true);
    assert.equal(forbCard?.errorMessage, 'Access forbidden · Re-authentication required');

    const qpItems = quickPick.buildAccountQuickPickItems(blockedList, 5).filter((i) => i.account);
    const qpVal = qpItems.find((i) => i.account.id === 'acc-val-01');
    const qpBan = qpItems.find((i) => i.account.id === 'acc-ban-01');
    assert.ok(qpVal?.detail?.includes('verify in browser'), 'QuickPick must explain browser verification');
    assert.ok(qpBan?.detail?.includes('open appeal page'), 'QuickPick must explain appeal link for suspended accounts');

    const sbBanned = new statusBar.SwitcherStatusBar();
    sbBanned.update(blockedList, 5);
    const sbItem = ctx.statusBarItemsCreated.at(-1);
    assert.equal(sbItem.text, '$(ag-switcher-logo) Suspended');
    sbBanned.dispose();

    // 3. SwitcherController.verifyOrReauthAccount live flow scenarios
    let currentAccountsInit = structuredClone(blockedList.accounts);
    let currentAccounts = currentAccountsInit;
    let quotaBehavior = 'validation_url';
    let quotaExtraDelayMs = 0;
    let quotaNextBehaviors = [];
    let quotaCallCount = 0;
    const oauthCalls = [];

    const fakeCore = {
      list: async () => ({ clients: blockedList.clients, accounts: structuredClone(currentAccounts) }),
      hubStatus: async () => ({ hubs: [], running_cascades: [], primary_user_status: null }),
      refreshQuotas: async (id) => {
        quotaCallCount++;
        const behaviorForThisCall =
          quotaNextBehaviors.length > 0 ? quotaNextBehaviors.shift() : quotaBehavior;
        const delayMs = 15 + quotaExtraDelayMs;
        await new Promise((r) => setTimeout(r, delayMs));
        if (behaviorForThisCall === 'validation_url') {
          return {
            results: [
              {
                account_id: id,
                email: 'verify.me@gmail.com',
                ok: false,
                error: 'VALIDATION_REQUIRED',
                validation_url: validGoogleVerifyUrl,
              },
            ],
          };
        }
        if (behaviorForThisCall === 'unlocked') {
          currentAccounts = currentAccounts.map((a) =>
            a.id === id ? { ...a, validation_blocked: false, validation_url: undefined, quota: { is_forbidden: false, last_updated: 1_700_000_050, groups: [] } } : a,
          );
          return { results: [{ account_id: id, email: 'verify.me@gmail.com', ok: true }] };
        }
        if (behaviorForThisCall === 'invalid_grant') {
          return {
            results: [
              {
                account_id: id,
                email: 'verify.me@gmail.com',
                ok: false,
                error: 'HTTP 400: {"error":"invalid_grant"}',
              },
            ],
          };
        }
        if (behaviorForThisCall === 'appeal_url') {
          return {
            results: [
              {
                account_id: id,
                email: 'banned@example.com',
                ok: false,
                error: 'TOS_VIOLATION',
                appeal_url: validGoogleAppealUrl,
              },
            ],
          };
        }
        if (behaviorForThisCall === 'phishing_url') {
          currentAccounts = currentAccounts.map((a) =>
            a.id === id ? { ...a, validation_url: 'https://evil.example/phish' } : a,
          );
          return {
            results: [
              {
                account_id: id,
                email: 'verify.me@gmail.com',
                ok: false,
                error: 'VALIDATION_REQUIRED',
                validation_url: 'https://evil.example/phish',
              },
            ],
          };
        }
        return { results: [] };
      },
    };

    const verifyState = new Map();
    const verifyCfg = new configStore.ConfigStore({
      globalState: {
        get: (k, d) => (verifyState.has(k) ? verifyState.get(k) : d),
        update: async (k, v) => {
          verifyState.set(k, v);
        },
      },
    });
    const verifySb = new statusBar.SwitcherStatusBar();
    const verifyOut = ctx.mockVscode.window.createOutputChannel('VerifyFlowQA');
    const verifySidebar = new sidebarProvider.SidebarProvider(ctx.mockVscode.Uri.file(extDir), {
      onReady: async () => {},
      onRefresh: async () => {},
      onCaptureCurrent: async () => {},
      onAddAccount: async () => {},
      onAddAccountByToken: async () => {},
      onSwitchAccount: async () => {},
      onReauthAccount: async () => {},
      onAddAccountChannel: async () => {},
      onCopyAccountToken: async () => {},
      onRemoveAccount: async () => {},
      onUpdateAutoSwitch: async () => {},
      onSetActivityRange: async () => {},
      onOpenActivityExplorer: async () => {},
      onSetPollInterval: async () => {},
    });
    const verifyExp = new activityExplorerPanel.ActivityExplorerPanel(ctx.mockVscode.Uri.file(extDir), {
      onReady: async () => {},
      onRefresh: async () => {},
      onSetActivityRange: async () => {},
    });
    const verifyCtrl = new switcherController.SwitcherController(
      fakeCore,
      verifyCfg,
      verifySb,
      {
        getCachedSummary: () => createDirtyActivitySummary('24h', 0),
        getSummary: async () => createDirtyActivitySummary('24h', 0),
        updateUserPricing: () => undefined,
      },
      verifySidebar,
      verifyExp,
      verifyOut,
    );
    verifyCtrl.runInteractiveOAuth = async (ch, accId) => {
      oauthCalls.push({ ch, accId });
    };

    try {
      await verifyCtrl.refreshState(false);

      // 3a. validation_blocked + fresh validation_url + concurrent double-click deduplication + Copy URL
      ctx.openedExternalUrls.length = 0;
      ctx.copiedClipboardTexts.length = 0;
      quotaCallCount = 0;
      quotaBehavior = 'validation_url';
      ctx.setNextInfoResponse('Copy Verification URL');
      await Promise.all([
        verifyCtrl.verifyOrReauthAccount('acc-val-01'),
        verifyCtrl.verifyOrReauthAccount('acc-val-01'),
      ]);
      await new Promise((r) => setTimeout(r, 10));

      assert.equal(quotaCallCount, 1, 'Concurrent Verify clicks must deduplicate into a single live status check');
      assert.deepEqual(ctx.openedExternalUrls, [validGoogleVerifyUrl], 'Verify must open fresh Google validation_url instead of looping OAuth');
      assert.equal(oauthCalls.length, 0, 'Verify with validation_url must NOT trigger OAuth login loop');
      assert.deepEqual(ctx.copiedClipboardTexts, [validGoogleVerifyUrl], 'Copy Verification URL action must copy Google validation_url');
      assert.ok(
        !verifyOut.lines.join('\n').includes('PLT_TEST_SECRET_TOKEN'),
        'OutputChannel log must log only hostname and never query challenge params',
      );

      // 3b. invalid_grant on refresh token takes precedence over stale validation_url -> falls back to OAuth
      currentAccounts = currentAccounts.map((a) =>
        a.id === 'acc-val-01' ? { ...a, channels: ['unified'] } : a,
      );
      await verifyCtrl.refreshState(false);
      ctx.openedExternalUrls.length = 0;
      oauthCalls.length = 0;
      quotaBehavior = 'invalid_grant';
      await verifyCtrl.verifyOrReauthAccount('acc-val-01');
      assert.equal(ctx.openedExternalUrls.length, 0, 'invalid_grant must NOT open stale validation_url');
      assert.deepEqual(oauthCalls, [{ ch: 'unified', accId: 'acc-val-01' }], 'invalid_grant must fall back to OAuth using account channel');

      // 3c. Phishing validation_url is rejected safely (never passed to openExternal)
      ctx.openedExternalUrls.length = 0;
      ctx.warningPrompts.length = 0;
      oauthCalls.length = 0;
      quotaBehavior = 'phishing_url';
      await verifyCtrl.verifyOrReauthAccount('acc-val-01');
      assert.equal(ctx.openedExternalUrls.length, 0, 'Unsafe non-Google validation_url must never be opened');
      assert.equal(oauthCalls.length, 0, 'Missing safe validation_url must warn instead of looping OAuth');
      assert.ok(ctx.warningPrompts.length >= 1, 'Missing safe validation_url must warn user');

      // 3d. Standby vs. Active unlocked toast copy, [Switch to Account] CTA, URL query-string preservation & window-focus auto-recheck
      const { validateSafeExternalUrl, openExternalWithVscode } = ctx.mods.sandboxEnv;
      const complexVerifyUrl =
        'https://accounts.google.com/signin/continue?sarp=1&scc=1&continue=https%3A%2F%2Fdevelopers.google.com%2Fgemini-code-assist%2Fauth%2Fauth_success_gemini&plt=AKgnsbt%2Babc%2Fdef%3D';
      assert.equal(validateSafeExternalUrl(complexVerifyUrl), complexVerifyUrl);
      assert.equal(validateSafeExternalUrl('http://127.0.0.1:54321/o/oauth2/v2/auth?state=ok'), 'http://127.0.0.1:54321/o/oauth2/v2/auth?state=ok');
      assert.equal(validateSafeExternalUrl('http://accounts.google.com/signin/continue'), null);
      assert.equal(validateSafeExternalUrl('javascript:alert(1)'), null);
      assert.equal(validateSafeExternalUrl('https://user:pass@accounts.google.com/signin'), null);
      const maxLenPrefix = 'https://github.com/pnam1609/ag-account-switcher/issues/new?logs=';
      const exactMaxUrl = maxLenPrefix + 'a'.repeat(32_768 - maxLenPrefix.length);
      assert.equal(validateSafeExternalUrl(exactMaxUrl), exactMaxUrl, 'Exact 32768-byte external URL must pass');
      assert.equal(validateSafeExternalUrl(exactMaxUrl + 'x'), null, '32769-byte external URL must be rejected');

      // Simulate VS Code's `Uri.parse` re-encoding corruption if `Uri.parse` were called directly
      let uriParseCalled = false;
      const receivedTargets = [];
      const corruptingParseUri = (raw) => {
        uriParseCalled = true;
        return { toString: () => raw.replace(/=/g, '%3D').replace(/&/g, '%26') };
      };
      await openExternalWithVscode(
        complexVerifyUrl,
        async (target) => {
          receivedTargets.push(target);
          return true;
        },
        corruptingParseUri,
      );
      assert.equal(uriParseCalled, false, 'openExternalWithVscode must pass raw string without Uri.parse corruption');
      assert.deepEqual(receivedTargets, [complexVerifyUrl], 'continue= and plt= query parameters must stay byte-for-byte intact');

      // Fallback when a legacy host throws TypeError on string targets
      let fallbackUsed = false;
      await openExternalWithVscode(
        complexVerifyUrl,
        async (target) => {
          if (typeof target === 'string') {
            throw new TypeError('Expected Uri instance');
          }
          fallbackUsed = true;
          return true;
        },
        (raw) => ({ fsPath: raw, toString: () => raw }),
      );
      assert.equal(fallbackUsed, true, 'openExternalWithVscode must fall back cleanly if host rejects string targets');

      // Standby account unlocked (`active_on: []`) -> truthful Standby message + optional `Switch to Account` CTA
      const switchedFromVerifyToast = [];
      verifyCtrl.runSwitch = async (acc, isAuto) => {
        switchedFromVerifyToast.push({ id: acc.id, isAuto });
      };
      ctx.openedExternalUrls.length = 0;
      ctx.infoMessages.length = 0;
      ctx.infoPrompts.length = 0;
      oauthCalls.length = 0;
      quotaBehavior = 'unlocked';
      ctx.setNextInfoResponse('Switch to Account');
      await verifyCtrl.verifyOrReauthAccount('acc-val-01');
      await new Promise((r) => setTimeout(r, 15));
      assert.equal(ctx.openedExternalUrls.length, 0);
      assert.equal(oauthCalls.length, 0);
      assert.ok(
        ctx.infoMessages.some((m) => m === 'Account verified: verify.me@gmail.com is ready on Standby.'),
        `Standby unlocked account must NOT claim "is now active", got: ${JSON.stringify(ctx.infoMessages)}`,
      );
      assert.deepEqual(
        switchedFromVerifyToast,
        [{ id: 'acc-val-01', isAuto: false }],
        'Switch to Account CTA on verified Standby toast must switch to that account',
      );

      // Active account unlocked (`active_on: ['ide']`) -> `"is now active."` without redundant Switch CTA
      currentAccounts = currentAccounts.map((a) =>
        a.id === 'acc-val-01'
          ? {
              ...a,
              validation_blocked: true,
              validation_url: validGoogleVerifyUrl,
              active_on: ['ide'],
              quota: { is_forbidden: true, last_updated: 1_700_000_000, groups: [] },
            }
          : a.id === 'acc-ban-01'
            ? { ...a, active_on: [] }
            : a,
      );
      await verifyCtrl.refreshState(false);
      ctx.infoMessages.length = 0;
      ctx.infoPrompts.length = 0;
      quotaBehavior = 'unlocked';
      await verifyCtrl.verifyOrReauthAccount('acc-val-01');
      assert.ok(
        ctx.infoMessages.some((m) => m === 'Account verified: verify.me@gmail.com is now active.'),
        `Active unlocked account must confirm active state, got: ${JSON.stringify(ctx.infoMessages)}`,
      );
      assert.deepEqual(ctx.infoPrompts.at(-1)?.items ?? [], []);

      // Window-focus auto-recheck: Standby account opens browser on [Verify], user returns from Chrome -> heals automatically!
      currentAccounts = currentAccounts.map((a) =>
        a.id === 'acc-val-01'
          ? {
              ...a,
              validation_blocked: true,
              validation_url: validGoogleVerifyUrl,
              active_on: [],
              quota: { is_forbidden: true, last_updated: 1_700_000_000, groups: [] },
            }
          : a.id === 'acc-ban-01'
            ? { ...a, active_on: ['ide'] }
            : a,
      );
      await verifyCtrl.refreshState(false);
      ctx.openedExternalUrls.length = 0;
      ctx.infoMessages.length = 0;
      quotaBehavior = 'validation_url';
      await verifyCtrl.verifyOrReauthAccount('acc-val-01');
      assert.deepEqual(ctx.openedExternalUrls, [validGoogleVerifyUrl]);

      // Wait >150ms minimum pending age, unlock upstream, and return window focus -> auto-heals without 2nd Verify click!
      await new Promise((r) => setTimeout(r, 180));
      verifyCtrl.handleWindowStateChange({ focused: false });
      quotaBehavior = 'unlocked';
      ctx.openedExternalUrls.length = 0;
      ctx.infoMessages.length = 0;
      verifyCtrl.handleWindowStateChange({ focused: true });
      await new Promise((r) => setTimeout(r, 260));
      assert.equal(ctx.openedExternalUrls.length, 0, 'Focus auto-recheck must never re-open browser');
      assert.equal(verifyCtrl.findAccount('acc-val-01')?.validation_blocked, false);
      assert.ok(
        ctx.infoMessages.some((m) => m === 'Account verified: verify.me@gmail.com is ready on Standby.'),
        `Window-focus auto-recheck must notify Standby readiness once unlocked, got: ${JSON.stringify(ctx.infoMessages)}`,
      );

      // Unfocused-window direct [Verify] click race: focus event at t=0ms + click at t=10ms -> strictly 1 check & 1 toast
      currentAccounts = currentAccounts.map((a) =>
        a.id === 'acc-val-01'
          ? {
              ...a,
              validation_blocked: true,
              validation_url: validGoogleVerifyUrl,
              active_on: [],
              quota: { is_forbidden: true, last_updated: 1_700_000_000, groups: [] },
            }
          : a,
      );
      await verifyCtrl.refreshState(false);
      quotaBehavior = 'validation_url';
      await verifyCtrl.verifyOrReauthAccount('acc-val-01');
      await new Promise((r) => setTimeout(r, 180));
      verifyCtrl.handleWindowStateChange({ focused: false });
      quotaBehavior = 'unlocked';
      quotaCallCount = 0;
      ctx.infoMessages.length = 0;
      verifyCtrl.handleWindowStateChange({ focused: true });
      await new Promise((r) => setTimeout(r, 10));
      await verifyCtrl.verifyOrReauthAccount('acc-val-01');
      await new Promise((r) => setTimeout(r, 200));
      assert.equal(quotaCallCount, 1, 'Debounced focus re-check must yield to explicit Verify click without duplicate refreshQuotas');
      assert.equal(
        ctx.infoMessages.filter((m) => m.startsWith('Account verified:')).length,
        1,
        'Concurrent focus + explicit Verify click must emit strictly 1 verified notification',
      );

      // VARIANT_V3A: Unfocused-window ['Refresh Status'] toast CTA clicked at t=10ms -> strictly 1 refreshQuotas & 1 toast
      currentAccounts = currentAccounts.map((a) =>
        a.id === 'acc-val-01'
          ? {
              ...a,
              validation_blocked: true,
              validation_url: validGoogleVerifyUrl,
              active_on: [],
              quota: { is_forbidden: true, last_updated: 1_700_000_000, groups: [] },
            }
          : a,
      );
      await verifyCtrl.refreshState(false);
      let resolveRefreshCta10ms;
      ctx.setNextInfoResponse(
        () =>
          new Promise((resolve) => {
            resolveRefreshCta10ms = resolve;
          }),
      );
      quotaBehavior = 'validation_url';
      await verifyCtrl.verifyOrReauthAccount('acc-val-01');
      assert.equal(typeof resolveRefreshCta10ms, 'function', 'Verification toast must attach interactive CTA handler');
      await new Promise((r) => setTimeout(r, 180));
      verifyCtrl.handleWindowStateChange({ focused: false });
      quotaBehavior = 'unlocked';
      quotaCallCount = 0;
      ctx.infoMessages.length = 0;
      verifyCtrl.handleWindowStateChange({ focused: true });
      await new Promise((r) => setTimeout(r, 10));
      resolveRefreshCta10ms('Refresh Status');
      await new Promise((r) => setTimeout(r, 220));
      assert.equal(
        quotaCallCount,
        1,
        'Refresh Status CTA clicked during 120ms focus debounce must coalesce to strictly 1 refreshQuotas call',
      );
      assert.equal(
        ctx.infoMessages.filter((m) => m.startsWith('Account verified:')).length,
        1,
        'Refresh Status CTA at t=10ms + window focus must emit strictly 1 verified toast',
      );

      // VARIANT_V3A2: ['Refresh Status'] toast CTA clicked at t=160ms while focus re-check (started at t=120ms) is in flight -> strictly 1 toast
      currentAccounts = currentAccounts.map((a) =>
        a.id === 'acc-val-01'
          ? {
              ...a,
              validation_blocked: true,
              validation_url: validGoogleVerifyUrl,
              active_on: [],
              quota: { is_forbidden: true, last_updated: 1_700_000_000, groups: [] },
            }
          : a,
      );
      await verifyCtrl.refreshState(false);
      let resolveRefreshCta160ms;
      ctx.setNextInfoResponse(
        () =>
          new Promise((resolve) => {
            resolveRefreshCta160ms = resolve;
          }),
      );
      quotaExtraDelayMs = 0;
      quotaBehavior = 'validation_url';
      await verifyCtrl.verifyOrReauthAccount('acc-val-01');
      await new Promise((r) => setTimeout(r, 180));
      verifyCtrl.handleWindowStateChange({ focused: false });
      // Ensure >2000ms throttle window from prior focus check does not defer t=120ms focus check
      verifyCtrl.lastFocusVerifyAt = 0;
      quotaExtraDelayMs = 90;
      quotaBehavior = 'unlocked';
      ctx.infoMessages.length = 0;
      verifyCtrl.handleWindowStateChange({ focused: true });
      await new Promise((r) => setTimeout(r, 160));
      resolveRefreshCta160ms('Refresh Status');
      await new Promise((r) => setTimeout(r, 260));
      quotaExtraDelayMs = 0;
      assert.equal(
        ctx.infoMessages.filter((m) => m.startsWith('Account verified:')).length,
        1,
        `Concurrent in-flight focus recheck + Refresh Status CTA at t=160ms must emit strictly 1 verified toast, got: ${JSON.stringify(ctx.infoMessages)}`,
      );

      // VARIANT_V3B: Window focus arriving while background postVerifyWatch check (`allowFollowup=false`) is already in flight
      // must queue immediate replay instead of dropping the focus signal!
      currentAccounts = currentAccounts.map((a) =>
        a.id === 'acc-val-01'
          ? {
              ...a,
              validation_blocked: true,
              validation_url: validGoogleVerifyUrl,
              active_on: [],
              quota: { is_forbidden: true, last_updated: 1_700_000_000, groups: [] },
            }
          : a,
      );
      await verifyCtrl.refreshState(false);
      quotaExtraDelayMs = 0;
      quotaBehavior = 'validation_url';
      await verifyCtrl.verifyOrReauthAccount('acc-val-01');
      await new Promise((r) => setTimeout(r, 180));
      verifyCtrl.handleWindowStateChange({ focused: false });
      ctx.infoMessages.length = 0;
      // Call #1 (in-flight background watch before QR finished) returns `validation_url`; Call #2 (queued focus replay) returns `unlocked`
      quotaNextBehaviors = ['validation_url', 'unlocked'];
      quotaExtraDelayMs = 170;
      const bgWatchPromise = verifyCtrl.recheckPendingVerificationsOnFocus(false);
      await new Promise((r) => setTimeout(r, 20));
      assert.equal(verifyCtrl.focusVerifyInFlight, true, 'Background watch check must be in flight when focus arrives');
      verifyCtrl.handleWindowStateChange({ focused: true });
      await bgWatchPromise;
      await new Promise((r) => setTimeout(r, 320));
      quotaExtraDelayMs = 0;
      quotaNextBehaviors = [];
      assert.equal(
        verifyCtrl.findAccount('acc-val-01')?.validation_blocked,
        false,
        'Focus event arriving during in-flight background watch must replay and unlock account automatically',
      );
      assert.equal(
        ctx.infoMessages.filter((m) => m === 'Account verified: verify.me@gmail.com is ready on Standby.').length,
        1,
        `Queued focus replay after in-flight watch must emit Standby verified notification, got: ${JSON.stringify(ctx.infoMessages)}`,
      );

      // 3e. Banned account with appeal_url opens appeal URL without OAuth loop
      ctx.openedExternalUrls.length = 0;
      ctx.warningPrompts.length = 0;
      oauthCalls.length = 0;
      quotaBehavior = 'appeal_url';
      await verifyCtrl.verifyOrReauthAccount('acc-ban-01');
      assert.deepEqual(ctx.openedExternalUrls, [validGoogleAppealUrl], 'Suspended account must open Google appeal URL');
      assert.equal(oauthCalls.length, 0, 'Suspended account must NOT silently loop OAuth');
    } finally {
      verifyCtrl.dispose();
      verifySidebar.dispose();
      verifyExp.dispose();
      verifySb.dispose();
      verifyOut.dispose();
    }
  });

  await test('ConfigStore CON-005 Cliffs, Logger Secret Redaction, All 13 Commands & Full extension.ts Activation/Deactivation', async () => {
    // 1. Logger floor filtering & OutputChannel secret redaction (`logger.ts`)
    const outChan = ctx.mockVscode.window.createOutputChannel('TestLog');
    logger.attachOutputChannel(outChan, logger.LogLevel.INFO);
    const scoped = logger.createLogger('QAProbe');
    scoped.debug('debug suppressed below INFO floor');
    assert.equal(outChan.lines.length, 0);

    scoped.error(
      'Auth failed',
      new Error('refresh_token=1//0gLOGGER_SECRET_PROBE_1234567890 bearer ya29.a0LOGGER_ACCESS_999999'),
    );
    logger.appendSafeLog(outChan, 'raw line sk-ant-secret-key-123456789');
    assert.equal(outChan.lines.length, 2);
    const joinedLogs = outChan.lines.join('\n');
    assert.ok(!joinedLogs.includes('1//0gLOGGER_SECRET_PROBE_1234567890'));
    assert.ok(!joinedLogs.includes('ya29.a0LOGGER_ACCESS_999999'));
    assert.ok(!joinedLogs.includes('sk-ant-secret-key-123456789'));

    // 2. ConfigStore CON-005 configuration cliff & NaN clamping (`configStore.ts`)
    const fakeState = new Map();
    const cfgStore = new configStore.ConfigStore({
      globalState: {
        get: (k, d) => (fakeState.has(k) ? fakeState.get(k) : d),
        update: async (k, v) => {
          fakeState.set(k, v);
        },
      },
    });
    ctx.configMap.set('pollIntervalSeconds', 'corrupt-nan-value');
    assert.equal(
      cfgStore.getPollIntervalMs(),
      60_000,
      'NaN pollIntervalSeconds must fall back to 60_000ms (preventing 1ms setInterval fork-bomb)',
    );
    ctx.configMap.set('pollIntervalSeconds', 3);
    assert.equal(cfgStore.getPollIntervalMs(), 30_000, 'pollIntervalSeconds < 30 must clamp to 30_000ms');
    ctx.configMap.set('quotaAlertThreshold', 999);
    assert.equal(cfgStore.getQuotaAlertThreshold(), 50, 'quotaAlertThreshold > 50 must clamp to 50');
    ctx.configMap.set('quotaAlertThreshold', -25);
    assert.equal(cfgStore.getQuotaAlertThreshold(), 0, 'Negative quotaAlertThreshold must clamp to 0');
    ctx.configMap.set('autoSwitchPool', 'corrupt-pool-name');
    assert.equal(cfgStore.getAutoSwitchConfig().pool, 'any', 'Invalid autoSwitchPool must fall back to any');
    assert.equal(
      cfgStore.getCliAutoEnableSharedServer(),
      true,
      'cliAutoEnableSharedServer must default to true',
    );
    ctx.configMap.set('cliAutoEnableSharedServer', false);
    assert.equal(
      cfgStore.getCliAutoEnableSharedServer(),
      false,
      'cliAutoEnableSharedServer must honor explicit false',
    );
    ctx.configMap.set('cliAutoEnableSharedServer', 'corrupt-non-bool');
    assert.equal(
      cfgStore.getCliAutoEnableSharedServer(),
      true,
      'Non-boolean cliAutoEnableSharedServer must fall back to true',
    );
    ctx.configMap.clear();

    // 3. All 14 Command Handlers (`registerCommands.ts`): validation, modal cancel vs confirm, EMAIL_REQUIRED retry, active delete fallback
    const sampleAcc = {
      id: 'cmd-acc-01',
      email: 'cmd.user@example.com',
      channels: ['unified'],
      active_on: [],
    };
    const activeAcc = {
      id: 'cmd-acc-active',
      email: 'active.user@example.com',
      channels: ['unified'],
      active_on: ['ide'],
      quota: { gemini_pct: 40, claude_pct: 40, is_forbidden: false, groups: [] },
    };
    const blockedFallbackAcc = {
      id: 'cmd-acc-blocked',
      email: 'aaa.blocked@example.com',
      channels: ['unified'],
      active_on: [],
      validation_blocked: true,
      quota: { gemini_pct: 100, claude_pct: 100, is_forbidden: true, groups: [] },
    };
    const lowHealthyAcc = {
      id: 'cmd-acc-low',
      email: 'low.healthy@example.com',
      channels: ['unified'],
      active_on: [],
      quota: { gemini_pct: 55, claude_pct: 90, is_forbidden: false, groups: [] },
    };
    const bestFallbackAcc = {
      id: 'cmd-acc-best',
      email: 'best.healthy@example.com',
      channels: ['unified'],
      active_on: [],
      quota: { gemini_pct: 92, claude_pct: 50, is_forbidden: false, groups: [] },
    };
    assert.equal(
      switcherController.pickFallbackAccountAfterDelete(
        [activeAcc, blockedFallbackAcc, lowHealthyAcc, bestFallbackAcc],
        activeAcc.id,
      )?.id,
      bestFallbackAcc.id,
      'Fallback picker must prefer healthy highest-Gemini account over blocked/lower candidates',
    );
    assert.equal(
      switcherController.pickFallbackAccountAfterDelete([activeAcc], activeAcc.id),
      undefined,
      'Fallback picker must return undefined when deleting the only account',
    );

    let fakeAccounts = [sampleAcc];
    let hydrated = true;
    let refreshStateCalls = 0;
    const calls = {
      switched: [],
      removed: [],
      oauth: [],
      addToken: [],
      copied: [],
      exported: [],
      imported: [],
      explorerOpened: 0,
      errors: [],
    };
    let nextAddTokenBehavior = 'email_required_once';
    const fakeCtrl = {
      config: cfgStore,
      statusBar: { setLoading() {} },
      core: {
        addAccountByToken: async (tok, opts) => {
          calls.addToken.push({ tok, opts });
          if (nextAddTokenBehavior === 'email_required_once' && !opts?.email) {
            throw new coreClient.CoreError('EMAIL_REQUIRED', 'Email required for unified grant');
          }
          return {
            created: true,
            account: { id: 'new-01', email: opts?.email || 'added@example.com', channels: ['unified'] },
          };
        },
        copyAccountToken: async (id) => {
          calls.copied.push(id);
          return { account_id: id, email: sampleAcc.email, copied: true, channel: 'unified' };
        },
        captureCurrent: async () => ({
          captured: [{ account_id: 'cap-1', email: 'cap@example.com', channel: 'unified', source: 'keyring', created: true }],
          warnings: [],
        }),
        status: async () => ({
          ide: { running: false },
          classic: { running: false },
          agy: { running: false },
        }),
        exportBackup: async (p, passphrase) => {
          calls.exported.push({ path: p, passphrase });
          return { path: p, count: 1, encrypted: true };
        },
        importBackup: async (p, passphrase) => {
          calls.imported.push({ path: p, passphrase });
          if (p.endsWith('encrypted-v3.json')) {
            if (!passphrase) {
              throw new coreClient.CoreError(
                'PASSPHRASE_REQUIRED',
                'This backup archive is encrypted.',
              );
            }
            if (passphrase !== 'ExactPass!2027') {
              throw new coreClient.CoreError(
                'INVALID_PASSPHRASE',
                'Unable to decrypt backup archive.',
              );
            }
          }
          return { imported: 1, merged: 0, skipped: 0, warnings: [] };
        },
      },
      getLastList: () =>
        hydrated
          ? { clients: { ide: { running: false }, classic: { running: false }, agy: { running: false } }, accounts: fakeAccounts }
          : null,
      findAccount: (id) => (hydrated ? fakeAccounts.find((a) => a.id === id) : undefined),
      isAccountActive: (acc) => acc.active_on.length > 0,
      getFallbackAccountForDeletion: (id) =>
        switcherController.pickFallbackAccountAfterDelete(fakeAccounts, id),
      runSwitch: async (acc, isAuto) => {
        calls.switched.push({ id: acc.id, isAuto });
      },
      runInteractiveOAuth: async (ch, accId) => {
        calls.oauth.push({ ch, accId });
      },
      verifyOrReauthAccount: async (accId) => {
        calls.oauth.push({ ch: 'verify', accId });
      },
      refreshState: async () => {
        refreshStateCalls++;
        hydrated = true;
        return { clients: { ide: { running: false }, classic: { running: false }, agy: { running: false } }, accounts: fakeAccounts };
      },
      refreshActivity: async () => undefined,
      maybePromptWindowReloadAfterUpgrade: () => undefined,
      removeAccount: async (acc, fallback) => {
        calls.removed.push({ id: acc.id, fallbackId: fallback?.id });
      },
      openActivityExplorer: () => {
        calls.explorerOpened++;
      },
      handleCommandError: (prefix, err) => {
        calls.errors.push({ prefix, err });
      },
    };

    const cmdDisposables = registerCommandsMod.registerCommands(fakeCtrl, 'pnam1609.ag-account-switcher');
    try {
      const pkg = JSON.parse(fs.readFileSync(path.join(extDir, 'package.json'), 'utf8'));
      const manifestCmdIds = pkg.contributes.commands.map((c) => c.command);
      assert.equal(cmdDisposables.length, manifestCmdIds.length, 'registerCommands must register all 17 manifest commands');
      for (const id of manifestCmdIds) {
        assert.ok(ctx.registeredCommands.has(id), `Missing registered command handler for ${id}`);
      }

      // 3.0. Command Palette `resolveOrPickAccount` tier parity: standby `g1-plus-tier` + active live Hub `g1-plus-tier`
      const origFakeAccounts = fakeAccounts;
      const origShowQp = ctx.mockVscode.window.showQuickPick;
      let capturedPickerItems = [];
      fakeCtrl.getLastLocalData = () => ({
        userStatus: {
          email: 'live.active.plus@gmail.com',
          userTier: { id: 'g1-plus-tier', name: 'Antigravity Starter Quota' },
        },
      });
      fakeAccounts = [
        {
          id: 'cmd-live-plus',
          email: 'live.active.plus@gmail.com',
          channels: ['standard'],
          has_device_profile: false,
          disabled: false,
          banned: false,
          validation_blocked: false,
          active_on: ['ide'],
          last_used: 200,
          quota: null,
        },
        {
          id: 'cmd-standby-plus',
          email: 'standby.plus@gmail.com',
          channels: ['standard'],
          has_device_profile: false,
          disabled: false,
          banned: false,
          validation_blocked: false,
          active_on: [],
          last_used: 100,
          quota: {
            subscription_tier: 'Antigravity Starter Quota',
            subscription_tier_id: 'g1-plus-tier',
            last_updated: 1_700_000_000,
            is_forbidden: false,
            groups: [],
          },
        },
      ];
      ctx.mockVscode.window.showQuickPick = async (items) => {
        capturedPickerItems = items;
        return undefined;
      };
      try {
        await ctx.mockVscode.commands.executeCommand('antigravitySwitcher.copyAccountToken');
      } finally {
        ctx.mockVscode.window.showQuickPick = origShowQp;
        fakeAccounts = origFakeAccounts;
        delete fakeCtrl.getLastLocalData;
      }
      assert.equal(capturedPickerItems.length, 2);
      assert.equal(capturedPickerItems[0].description, 'Plus · Active', 'Command Palette picker must use live Hub userTier for active quota:null account');
      assert.equal(capturedPickerItems[1].description, 'Plus · Standby', 'Command Palette picker must use subscription_tier_id for standby Plus account');

      // 3a. `addAccountByToken`: verify validateInput rejects empty & ya29.* access tokens, and handles EMAIL_REQUIRED prompt
      let tokenPrompts = 0;
      ctx.setNextInputBoxResponse((opts) => {
        tokenPrompts++;
        if (tokenPrompts === 1) {
          assert.ok(opts.validateInput('   '), 'Empty token must return validation error');
          assert.ok(opts.validateInput('ya29.short_lived_access'), 'ya29. access token must be rejected by validateInput');
          assert.equal(opts.validateInput('1//0gValidRefreshToken'), undefined);
          return '1//0gValidRefreshToken';
        }
        assert.ok(opts.validateInput('invalid-email'), 'Email without @ must fail validateInput');
        assert.equal(opts.validateInput('resolved@example.com'), undefined);
        return 'resolved@example.com';
      });
      // Allow nested input box prompt on EMAIL_REQUIRED retry
      const origShowInputBox = ctx.mockVscode.window.showInputBox;
      let stepIdx = 0;
      ctx.mockVscode.window.showInputBox = async (opts) => {
        stepIdx++;
        if (stepIdx === 1) {
          assert.ok(opts.validateInput('ya29.short_lived'));
          assert.equal(opts.validateInput('1//0gValidRefreshToken'), undefined);
          return '1//0gValidRefreshToken';
        }
        assert.ok(opts.validateInput('no-at-symbol'));
        return 'resolved@example.com';
      };
      try {
        await ctx.mockVscode.commands.executeCommand('antigravitySwitcher.addAccountByToken');
      } finally {
        ctx.mockVscode.window.showInputBox = origShowInputBox;
      }
      assert.equal(calls.addToken.length, 2, 'EMAIL_REQUIRED must retry addAccountByToken once email is supplied');
      assert.equal(calls.addToken[1].opts.email, 'resolved@example.com');

      // 3b. `removeAccount`: standby modal Cancel vs 'Delete', active delete with fallback switch, active delete as only account
      ctx.warningPrompts.length = 0;
      ctx.setNextWarningResponse(undefined);
      await ctx.mockVscode.commands.executeCommand('antigravitySwitcher.removeAccount', sampleAcc.id);
      assert.equal(calls.removed.length, 0, 'Canceling modal delete warning must not delete account');
      assert.ok(ctx.warningPrompts[0].message.includes(sampleAcc.email));
      assert.ok(!/switch to/i.test(ctx.warningPrompts[0].message), 'Standby delete message must not mention switching');

      ctx.setNextWarningResponse('Delete');
      await ctx.mockVscode.commands.executeCommand('antigravitySwitcher.removeAccount', { accountId: sampleAcc.id });
      assert.deepEqual(calls.removed, [{ id: 'cmd-acc-01', fallbackId: undefined }]);

      fakeAccounts = [activeAcc, blockedFallbackAcc, lowHealthyAcc, bestFallbackAcc];
      ctx.warningPrompts.length = 0;
      ctx.setNextWarningResponse('Delete');
      await ctx.mockVscode.commands.executeCommand('antigravitySwitcher.removeAccount', { accountId: activeAcc.id });
      assert.ok(
        ctx.warningPrompts[0].message.includes(activeAcc.email) &&
          ctx.warningPrompts[0].message.includes(bestFallbackAcc.email),
        `Active delete modal must name both active and fallback emails (got: ${ctx.warningPrompts[0].message})`,
      );
      assert.deepEqual(calls.removed[1], { id: activeAcc.id, fallbackId: bestFallbackAcc.id });

      fakeAccounts = [activeAcc];
      ctx.warningPrompts.length = 0;
      ctx.setNextWarningResponse('Delete');
      await ctx.mockVscode.commands.executeCommand('antigravitySwitcher.removeAccount', { accountId: activeAcc.id });
      assert.ok(
        /no other saved accounts remain/i.test(ctx.warningPrompts[0].message),
        `Deleting sole active account must warn no other saved accounts remain (got: ${ctx.warningPrompts[0].message})`,
      );
      assert.deepEqual(calls.removed[2], { id: activeAcc.id, fallbackId: undefined });
      // 3b-ii. Command Palette argumentless `removeAccount` & `copyAccountToken` + explicit unhydrated/stale ID handling (`CQL-002`, `TST-001`)
      fakeAccounts = [];
      ctx.infoMessages.length = 0;
      ctx.quickPickInvocations.length = 0;
      await ctx.mockVscode.commands.executeCommand('antigravitySwitcher.removeAccount');
      assert.ok(ctx.infoMessages.some((m) => /no saved accounts/i.test(m)), 'Empty vault argumentless remove must inform user');
      assert.equal(ctx.quickPickInvocations.length, 0, 'Empty vault must not open QuickPick');
      assert.equal(calls.removed.length, 3);

      fakeAccounts = [activeAcc, bestFallbackAcc];
      ctx.quickPickInvocations.length = 0;
      ctx.setNextQuickPickSelection((items) => items.find((i) => i.label === bestFallbackAcc.email));
      await ctx.mockVscode.commands.executeCommand('antigravitySwitcher.copyAccountToken');
      assert.equal(ctx.quickPickInvocations.length, 1);
      assert.ok(ctx.quickPickInvocations[0].items.some((i) => /Active/.test(i.description)));
      assert.ok(ctx.quickPickInvocations[0].items.some((i) => /Standby/.test(i.description)));
      assert.equal(calls.copied.at(-1), bestFallbackAcc.id);

      ctx.quickPickInvocations.length = 0;
      ctx.setNextQuickPickSelection(() => undefined);
      await ctx.mockVscode.commands.executeCommand('antigravitySwitcher.removeAccount');
      assert.equal(ctx.quickPickInvocations.length, 1);
      assert.equal(calls.removed.length, 3, 'Canceling Command Palette picker must not delete');

      ctx.setNextQuickPickSelection((items) => items.find((i) => i.label === bestFallbackAcc.email));
      ctx.setNextWarningResponse('Delete');
      await ctx.mockVscode.commands.executeCommand('antigravitySwitcher.removeAccount');
      assert.deepEqual(calls.removed[3], { id: bestFallbackAcc.id, fallbackId: undefined });

      // Explicit `{ accountId }` before `lastList` hydrates must refresh & resolve directly without QuickPick
      hydrated = false;
      refreshStateCalls = 0;
      ctx.quickPickInvocations.length = 0;
      ctx.setNextWarningResponse('Delete');
      await ctx.mockVscode.commands.executeCommand('antigravitySwitcher.removeAccount', { accountId: bestFallbackAcc.id });
      assert.equal(refreshStateCalls, 1, 'Unhydrated explicit accountId must hydrate once');
      assert.equal(ctx.quickPickInvocations.length, 0, 'Unhydrated explicit accountId must NOT open QuickPick');
      assert.deepEqual(calls.removed[4], { id: bestFallbackAcc.id, fallbackId: undefined });

      // Explicit stale/missing `{ accountId }` when hydrated must return safely without QuickPick
      ctx.quickPickInvocations.length = 0;
      await ctx.mockVscode.commands.executeCommand('antigravitySwitcher.removeAccount', { accountId: 'stale-missing-id' });
      assert.equal(ctx.quickPickInvocations.length, 0, 'Stale explicit accountId must NOT open QuickPick');
      assert.equal(calls.removed.length, 5, 'Stale explicit accountId must NOT delete anything');

      // 3b-iii. `openQuickPick` forwards inline `$(trash)` button (`action: 'remove'`) to `removeAccount`
      ctx.setNextQuickPickDriver((qp) => {
        const target = qp.items.find((i) => i.account?.id === bestFallbackAcc.id);
        qp.fireTriggerItemButton(target, target.buttons[1]);
      });
      ctx.setNextWarningResponse('Delete');
      await ctx.mockVscode.commands.executeCommand('antigravitySwitcher.openQuickPick');
      assert.deepEqual(calls.removed[5], { id: bestFallbackAcc.id, fallbackId: undefined });

      fakeAccounts = [sampleAcc];

      // 3c. `switchAccount`, `copyAccountToken`, `addAccountChannel`, `captureCurrent`, `exportBackup`, `importBackup`, `openActivityExplorer`, `openSettings`
      await ctx.mockVscode.commands.executeCommand('antigravitySwitcher.switchAccount', sampleAcc.id);
      assert.deepEqual(calls.switched, [{ id: 'cmd-acc-01', isAuto: false }]);

      await ctx.mockVscode.commands.executeCommand('antigravitySwitcher.copyAccountToken', sampleAcc.id);
      assert.deepEqual(calls.copied, [bestFallbackAcc.id, 'cmd-acc-01']);

      ctx.setNextQuickPickSelection((items) => items.find((i) => i.id === 'gcp'));
      await ctx.mockVscode.commands.executeCommand('antigravitySwitcher.addAccountChannel', sampleAcc.id);
      assert.deepEqual(calls.oauth, [{ ch: 'gcp', accId: 'cmd-acc-01' }]);

      // Argumentless Command Palette `addAccountChannel` prompts account picker first, then channel picker
      let addChannelPickStep = 0;
      ctx.quickPickInvocations.length = 0;
      ctx.setNextQuickPickSelection((items) => {
        addChannelPickStep++;
        if (addChannelPickStep === 1) {
          return items.find((i) => i.account?.id === sampleAcc.id);
        }
        return items.find((i) => i.id === 'unified');
      });
      await ctx.mockVscode.commands.executeCommand('antigravitySwitcher.addAccountChannel');
      assert.equal(ctx.quickPickInvocations.length, 2, 'Argumentless addAccountChannel must show account picker then channel picker');
      assert.deepEqual(calls.oauth.at(-1), { ch: 'unified', accId: 'cmd-acc-01' });

      // Stale explicit accountId on `addAccountChannel` must NOT open QuickPick or start OAuth
      const oauthCountBeforeStale = calls.oauth.length;
      ctx.quickPickInvocations.length = 0;
      await ctx.mockVscode.commands.executeCommand('antigravitySwitcher.addAccountChannel', { accountId: 'stale-missing-id' });
      assert.equal(ctx.quickPickInvocations.length, 0, 'Stale explicit accountId on addAccountChannel must NOT open QuickPick');
      assert.equal(calls.oauth.length, oauthCountBeforeStale, 'Stale explicit accountId on addAccountChannel must NOT start OAuth');

      await ctx.mockVscode.commands.executeCommand('antigravitySwitcher.captureCurrent');
      await ctx.mockVscode.commands.executeCommand('antigravitySwitcher.refreshAll');

      const loggedLines = [];
      fakeCtrl.logError = (prefix, err) => {
        const raw = err instanceof coreClient.CoreError ? `[${err.code}] ${err.message}` : String(err);
        loggedLines.push(redact.redactSecrets(`[Error] ${prefix}: ${raw}`));
      };
      fakeCtrl.output = { show() {} };

      // Export backup: Escape on 1st or 2nd passphrase box cancels cleanly with zero core.exportBackup call
      ctx.setNextSaveDialogUri({ fsPath: path.join(os.tmpdir(), 'cancel-exp.json') });
      ctx.setNextInputBoxResponse(undefined);
      await ctx.mockVscode.commands.executeCommand('antigravitySwitcher.exportBackup');
      assert.equal(calls.exported.length, 0, 'Escape on 1st passphrase box must cancel export');

      ctx.setNextSaveDialogUri({ fsPath: path.join(os.tmpdir(), 'mismatch-exp.json') });
      ctx.setNextInputBoxResponse((opts) => {
        assert.equal(opts.password, true);
        assert.ok(opts.validateInput('short7!'), 'Must reject < 8 char passphrase');
        assert.equal(opts.validateInput('  Pass 8  '), undefined, 'Must accept 8+ char passphrase with spaces');
        ctx.setNextInputBoxResponse((confirmOpts) => {
          assert.equal(confirmOpts.password, true);
          assert.ok(confirmOpts.validateInput('DifferentPass!'), 'Must reject mismatched confirmation');
          assert.equal(confirmOpts.validateInput('ExactPass!2027'), undefined);
          return 'DifferentPass!';
        });
        return 'ExactPass!2027';
      });
      ctx.errorMessages.length = 0;
      await ctx.mockVscode.commands.executeCommand('antigravitySwitcher.exportBackup');
      assert.equal(calls.exported.length, 0, 'Mismatched confirmation passphrase must abort export');
      assert.ok(ctx.errorMessages.some((m) => m.includes('Passphrases do not match')));

      // Export backup: matching passphrase + confirmation pipes exact passphrase to core.exportBackup
      ctx.setNextSaveDialogUri({ fsPath: path.join(os.tmpdir(), 'exp.json') });
      ctx.setNextInputBoxResponse(() => {
        ctx.setNextInputBoxResponse('ExactPass!2027');
        return 'ExactPass!2027';
      });
      await ctx.mockVscode.commands.executeCommand('antigravitySwitcher.exportBackup');
      assert.deepEqual(calls.exported, [
        { path: path.join(os.tmpdir(), 'exp.json'), passphrase: 'ExactPass!2027' },
      ]);

      // Import backup: legacy v2 archive imports with ZERO passphrase prompt
      let legacyPromptShown = false;
      ctx.setNextOpenDialogUris([{ fsPath: path.join(os.tmpdir(), 'imp.json') }]);
      ctx.setNextInputBoxResponse(() => {
        legacyPromptShown = true;
        return 'should-not-be-called';
      });
      await ctx.mockVscode.commands.executeCommand('antigravitySwitcher.importBackup');
      assert.equal(legacyPromptShown, false, 'Legacy v2 import must not prompt for passphrase');
      assert.deepEqual(calls.imported.at(-1), {
        path: path.join(os.tmpdir(), 'imp.json'),
        passphrase: undefined,
      });

      // Import backup: encrypted v3 with WRONG passphrase -> surfaces clean error & leaks ZERO passphrase in logs/toasts,
      // then clicking 'Try Again' re-prompts directly and succeeds with the right passphrase!
      const wrongSecretPass = 'WrongSecretPassphraseProbe_987654!';
      ctx.errorMessages.length = 0;
      loggedLines.length = 0;
      const refreshBeforeRetry = refreshStateCalls;
      const importsBeforeRetry = calls.imported.length;
      ctx.setNextOpenDialogUris([{ fsPath: path.join(os.tmpdir(), 'encrypted-v3.json') }]);
      ctx.setNextErrorResponse((msg, items) => {
        assert.ok(msg.includes('Incorrect backup passphrase'));
        assert.ok(items.includes('Try Again'), 'Error toast must offer Try Again CTA');
        return 'Try Again';
      });
      let decryptPromptCount = 0;
      ctx.setNextInputBoxResponse((opts) => {
        decryptPromptCount++;
        assert.equal(opts.password, true);
        assert.equal(opts.title, 'Decrypt Account Backup');
        // Queue the 2nd prompt response for the 'Try Again' recovery callback
        ctx.setNextInputBoxResponse((retryOpts) => {
          decryptPromptCount++;
          assert.equal(retryOpts.password, true);
          assert.equal(retryOpts.title, 'Decrypt Account Backup');
          return 'ExactPass!2027';
        });
        return wrongSecretPass;
      });
      await ctx.mockVscode.commands.executeCommand('antigravitySwitcher.importBackup');
      // Drain async `.then(...)` 'Try Again' recovery microtask chain
      for (let i = 0; i < 10 && refreshStateCalls === refreshBeforeRetry; i++) {
        await new Promise((r) => setTimeout(r, 5));
      }
      assert.equal(decryptPromptCount, 2, 'Try Again CTA must reopen Decrypt Account Backup prompt');
      assert.ok(
        ctx.errorMessages.some((m) => m.includes('Incorrect backup passphrase')),
        `Expected incorrect passphrase error toast, got: ${JSON.stringify(ctx.errorMessages)}`,
      );
      assert.ok(
        !ctx.errorMessages.join('\n').includes(wrongSecretPass),
        'Error toast must never leak entered passphrase',
      );
      assert.ok(
        !loggedLines.join('\n').includes(wrongSecretPass),
        'OutputChannel logger must never leak entered passphrase',
      );
      assert.deepEqual(calls.imported.slice(importsBeforeRetry), [
        { path: path.join(os.tmpdir(), 'encrypted-v3.json'), passphrase: undefined },
        { path: path.join(os.tmpdir(), 'encrypted-v3.json'), passphrase: wrongSecretPass },
        { path: path.join(os.tmpdir(), 'encrypted-v3.json'), passphrase: 'ExactPass!2027' },
      ]);
      assert.equal(
        refreshStateCalls,
        refreshBeforeRetry + 1,
        'Try Again recovery must refresh state after decrypting',
      );

      await ctx.mockVscode.commands.executeCommand('antigravitySwitcher.openActivityExplorer');
      assert.equal(calls.explorerOpened, 1);

      ctx.executedCommands.length = 0;
      await ctx.mockVscode.commands.executeCommand('antigravitySwitcher.openSettings');
      assert.ok(
        ctx.executedCommands.some(
          (c) => c[0] === 'workbench.action.openSettings' && c[1] === '@ext:pnam1609.ag-account-switcher',
        ),
      );
    } finally {
      for (const d of cmdDisposables) d.dispose();
    }
    assert.equal(ctx.registeredCommands.size, 0, 'Disposing command registrations must clear all command handlers');

    // 3d. Real `SwitcherController.removeAccount` single-flight guard & atomic fallback switch (`SWT-005`, `TST-001`)
    let resolveRemoveDeferred;
    const removeDeferred = new Promise((resolve) => {
      resolveRemoveDeferred = resolve;
    });
    const ctrlRemoveCalls = [];
    const ctrlSwitchCalls = [];
    let ctrlListCalls = 0;
    const ctrlAccounts = [
      { ...activeAcc, quota: { gemini_pct: 40, claude_pct: 40, is_forbidden: false, groups: [] } },
      { ...bestFallbackAcc },
      { ...lowHealthyAcc },
    ];
    let currentCtrlAccounts = [...ctrlAccounts];
    const raceCore = {
      list: async () => {
        ctrlListCalls++;
        return {
          clients: { ide: { running: false }, classic: { running: false }, agy: { running: false } },
          accounts: currentCtrlAccounts,
        };
      },
      hubStatus: async () => ({ primary_user_status: null, hubs: [] }),
      refreshQuotas: async () => ({ results: [] }),
      recommendFallback: async () => ({ should_switch: false, active_pct: null, candidate: null, reason: '' }),
      removeAccount: async (id) => {
        ctrlRemoveCalls.push(id);
        await removeDeferred;
        currentCtrlAccounts = currentCtrlAccounts.filter((a) => a.id !== id);
        return { id, removed: true };
      },
      switchAccount: async (id, syncWsl, isAuto) => {
        ctrlSwitchCalls.push({ id, syncWsl, isAuto });
        const acc = currentCtrlAccounts.find((a) => a.id === id) ?? bestFallbackAcc;
        currentCtrlAccounts = currentCtrlAccounts.map((a) => ({
          ...a,
          active_on: a.id === id ? ['ide'] : [],
        }));
        return {
          id: acc.id,
          email: acc.email,
          outcomes: [{ target: 'ide', mode: 'credentials_only' }],
        };
      },
    };
    const raceSb = new statusBar.SwitcherStatusBar();
    const raceOut = ctx.mockVscode.window.createOutputChannel('RemoveRaceQA');
    const raceSidebar = new sidebarProvider.SidebarProvider(ctx.mockVscode.Uri.file(extDir), {
      onReady: async () => {},
      onRefresh: async () => {},
      onCaptureCurrent: async () => {},
      onAddAccount: async () => {},
      onAddAccountByToken: async () => {},
      onSwitchAccount: async () => {},
      onReauthAccount: async () => {},
      onAddAccountChannel: async () => {},
      onCopyAccountToken: async () => {},
      onRemoveAccount: async () => {},
      onUpdateAutoSwitch: async () => {},
      onSetActivityRange: async () => {},
      onOpenActivityExplorer: async () => {},
      onSetPollInterval: async () => {},
    });
    const raceExp = new activityExplorerPanel.ActivityExplorerPanel(ctx.mockVscode.Uri.file(extDir), {
      onReady: async () => {},
      onRefresh: async () => {},
      onSetActivityRange: async () => {},
    });
    const raceCtrl = new switcherController.SwitcherController(
      raceCore,
      cfgStore,
      raceSb,
      {
        getCachedSummary: () => createDirtyActivitySummary('24h', 0),
        getSummary: async () => createDirtyActivitySummary('24h', 0),
        updateUserPricing: () => undefined,
      },
      raceSidebar,
      raceExp,
      raceOut,
    );
    try {
      await raceCtrl.refreshState(false);
      assert.equal(raceCtrl.isAccountActive(ctrlAccounts[0]), true, 'isAccountActive must return true for active account');
      assert.equal(raceCtrl.isAccountActive(ctrlAccounts[1]), false, 'isAccountActive must return false for standby account');

      const listCallsBefore = ctrlListCalls;
      ctx.warningPrompts.length = 0;
      const removePromise = raceCtrl.removeAccount(ctrlAccounts[0], ctrlAccounts[1]);
      // Wait one microtask tick so `removeAccount` enters `await core.removeAccount(...)`
      await Promise.resolve();

      // Concurrent `runSwitch` and `removeAccount` while deletion is in-flight MUST be blocked by single-flight `isBusy`
      await raceCtrl.runSwitch(ctrlAccounts[2], false);
      await raceCtrl.removeAccount(ctrlAccounts[2]);
      assert.equal(ctrlSwitchCalls.length, 0, 'Concurrent runSwitch during removeAccount must be blocked by isBusy');
      assert.equal(ctrlRemoveCalls.length, 1, 'Concurrent removeAccount must be blocked by isBusy');
      assert.ok(ctx.warningPrompts.some((p) => /already in progress/i.test(p.message)));

      resolveRemoveDeferred();
      await removePromise;

      assert.deepEqual(ctrlSwitchCalls, [{ id: ctrlAccounts[1].id, syncWsl: true, isAuto: false }], 'Fallback switch must execute atomically once deletion resolves');
      assert.ok(ctrlListCalls > listCallsBefore, 'removeAccount + fallback switch must call refreshState(false)');
      assert.equal(raceCtrl.isBusy, false, 'isBusy lock must be released after delete + fallback switch complete');
    } finally {
      raceCtrl.dispose();
      raceSidebar.dispose();
      raceExp.dispose();
      raceSb.dispose();
      raceOut.dispose();
    }

    // 4. Full `extension.ts` `activate()` & `deactivate()` lifecycle smoke test on isolated temp vault & gemini dir
    const prevVault = process.env.AG_SWITCHER_VAULT_DIR;
    const prevGemini = process.env.AG_SWITCHER_GEMINI_DIR;
    const actTemp = fs.mkdtempSync(path.join(os.tmpdir(), 'ag-qa-activate-'));
    process.env.AG_SWITCHER_VAULT_DIR = path.join(actTemp, 'vault');
    process.env.AG_SWITCHER_GEMINI_DIR = path.join(actTemp, 'gemini');
    const origFetch = globalThis.fetch;
    globalThis.fetch = async () => ({ ok: false, status: 503, json: async () => ({}) });
    ctx.configMap.set('autoCaptureOnStartup', false);
    ctx.configMap.set('liveExternalSync', false);

    const subscriptions = [];
    const extCtx = {
      subscriptions,
      extensionUri: { fsPath: extDir, toString: () => `file://${extDir}` },
      extensionPath: extDir,
      globalStorageUri: { fsPath: path.join(actTemp, 'globalStorage') },
      extension: { id: 'pnam1609.ag-account-switcher' },
      asAbsolutePath: (rel) => path.join(extDir, rel),
      globalState: {
        get: (_k, d) => d,
        update: async () => undefined,
      },
    };

    const focusListenersBeforeActivate = ctx.getActiveWindowFocusListeners();
    try {
      ctx.registeredWebviewProviders.length = 0;
      extensionEntry.activate(extCtx);
      assert.equal(ctx.registeredWebviewProviders.length, 1);
      assert.equal(
        ctx.registeredWebviewProviders[0].options?.webviewOptions?.retainContextWhenHidden,
        false,
        'activate() must register SidebarProvider with retainContextWhenHidden: false',
      );
      assert.equal(ctx.registeredCommands.size, 17, 'activate() must register all 17 commands');
      assert.equal(
        ctx.getActiveWindowFocusListeners(),
        focusListenersBeforeActivate + 1,
        'activate() must register window focus listener cleanly',
      );
      assert.ok(subscriptions.length >= 25, 'activate() must push all core disposables & commands to context.subscriptions');
    } finally {
      for (const sub of subscriptions) {
        sub.dispose?.();
      }
      assert.equal(
        ctx.getActiveWindowFocusListeners(),
        focusListenersBeforeActivate,
        'Disposing subscriptions must clean up all window focus listeners (0 leaks)',
      );
      ctx.mockVscode.window.state = { focused: true };
      extensionEntry.deactivate();
      await new Promise((r) => setTimeout(r, 150));
      ctx.configMap.clear();
      globalThis.fetch = origFetch;
      if (prevVault === undefined) {
        delete process.env.AG_SWITCHER_VAULT_DIR;
      } else {
        process.env.AG_SWITCHER_VAULT_DIR = prevVault;
      }
      if (prevGemini === undefined) {
        delete process.env.AG_SWITCHER_GEMINI_DIR;
      } else {
        process.env.AG_SWITCHER_GEMINI_DIR = prevGemini;
      }
      fs.rmSync(actTemp, { recursive: true, force: true, maxRetries: 5, retryDelay: 50 });
    }
    assert.equal(ctx.registeredCommands.size, 0, 'Disposing context.subscriptions must unregister all 17 commands');
  });

  await test('Scope S5 Regressions (S5-01/02/04/06/07/08/09/10/11/12): EPIPE, redact parity & idempotency, stdout/stderr caps, strict booleans & ExternalSyncWatcher lifecycle', async () => {
    // --- S5-02: Secret redaction parity with core/src/utils/redact.rs + strict idempotency ---
    const camel =
      '{"clientSecret":"sec1","csrfToken":"csrf2","refreshToken":"rt3","accessToken":"at4","idToken":"id5","apiKey":"key6","adminToken":"adm7"}';
    const camelRedacted = redact.redactSecrets(camel);
    assert.equal(
      camelRedacted,
      '{"clientSecret":"[REDACTED]","csrfToken":"[REDACTED]","refreshToken":"[REDACTED]","accessToken":"[REDACTED]","idToken":"[REDACTED]","apiKey":"[REDACTED]","adminToken":"[REDACTED]"}',
    );
    assert.equal(redact.redactSecrets(camelRedacted), camelRedacted, 'camelCase redaction must be strictly idempotent');

    const escapedJson =
      'body="{\\"refresh_token\\":\\"1//0gEscapedSecret\\",\\"clientSecret\\":\\"mySecretVal\\",\\"ok\\":false}"';
    const escapedRedacted = redact.redactSecrets(escapedJson);
    assert.equal(
      escapedRedacted,
      'body="{\\"refresh_token\\":\\"[REDACTED]\\",\\"clientSecret\\":\\"[REDACTED]\\",\\"ok\\":false}"',
    );
    assert.equal(redact.redactSecrets(escapedRedacted), escapedRedacted, 'Escaped-quote redaction must be idempotent');

    const singleEscaped = "\\'accessToken\\': \\'ya29.esc_secret_99\\'";
    const singleRedacted = redact.redactSecrets(singleEscaped);
    assert.equal(singleRedacted, "\\'accessToken\\': \\'[REDACTED]\\'");
    assert.equal(redact.redactSecrets(singleRedacted), singleRedacted);

    const encodedRt =
      'POST /token body=1%2F%2F0gAbC_dEf-456%2Fpart2&alt=1%2f%2f0gLower_789. bare=1%2F%2F';
    const encodedOut = redact.redactSecrets(encodedRt);
    assert.equal(encodedOut, 'POST /token body=1//[REDACTED]&alt=1//[REDACTED]. bare=1%2F%2F');
    assert.equal(redact.redactSecrets(encodedOut), encodedOut);

    const oauthCallback =
      'GET /oauth-callback?code=4/0AeaYSH_secret123&state=xyz & code=4%2f0Aea_enc456&ok=1';
    const oauthOut = redact.redactSecrets(oauthCallback);
    assert.equal(oauthOut, 'GET /oauth-callback?code=[REDACTED]&state=xyz & code=[REDACTED]&ok=1');
    assert.equal(redact.redactSecrets(oauthOut), oauthOut);

    const benignCodes = 'HTTP code=400 error code=403 {"code":"INVALID_ARGS"} code=4/';
    assert.equal(redact.redactSecrets(benignCodes), benignCodes, 'Benign HTTP/JSON codes must not be redacted');

    const bracketWrapped = 'err [refresh_token=raw_secret_123] api_key=abc_456&next=1';
    const bracketOnce = redact.redactSecrets(bracketWrapped);
    assert.equal(bracketOnce, 'err [refresh_token=[REDACTED]] api_key=[REDACTED]&next=1');
    assert.equal(
      redact.redactSecrets(bracketOnce),
      bracketOnce,
      'Idempotency must never corrupt `[REDACTED]` into `[REDACTED]]`',
    );

    const bearerOnce = redact.redactSecrets('Authorization: Bearer super_secret_token_999');
    assert.equal(bearerOnce, 'Authorization: Bearer [REDACTED]');
    assert.equal(redact.redactSecrets(bearerOnce), bearerOnce);

    // --- S5-06: Strict boolean parsing fails closed on string "false" ---
    const fakeState = new Map();
    const cfgStore = new configStore.ConfigStore({
      globalState: {
        get: (k, d) => (fakeState.has(k) ? fakeState.get(k) : d),
        update: async (k, v) => {
          fakeState.set(k, v);
        },
      },
    });
    ctx.configMap.set('autoSwitchEnabled', 'false');
    assert.equal(
      cfgStore.getAutoSwitchConfig().enabled,
      false,
      'String "false" for autoSwitchEnabled must fail closed to false',
    );
    ctx.configMap.set('autoSwitchEnabled', 'true');
    assert.equal(
      cfgStore.getAutoSwitchConfig().enabled,
      false,
      'Non-boolean string for autoSwitchEnabled must fail closed to false',
    );
    ctx.configMap.set('autoSwitchEnabled', true);
    assert.equal(cfgStore.getAutoSwitchConfig().enabled, true);

    ctx.configMap.set('syncWsl', 'false');
    assert.equal(cfgStore.getSyncWsl(), true, 'Non-boolean syncWsl must fall back to default true');
    ctx.configMap.set('syncWsl', false);
    assert.equal(cfgStore.getSyncWsl(), false);

    ctx.configMap.set('autoCaptureOnStartup', 'false');
    assert.equal(cfgStore.isAutoCaptureOnStartupEnabled(), true);
    ctx.configMap.set('liveExternalSync', 'false');
    assert.equal(cfgStore.isLiveExternalSyncEnabled(), true);

    constants.resetDiagCache();
    ctx.configMap.set('diagnosticMode', 'false');
    assert.equal(
      constants.isDiagEnabled(),
      false,
      'String "false" for diagnosticMode must fail closed to false',
    );
    constants.resetDiagCache();
    ctx.configMap.set('diagnosticMode', true);
    assert.equal(constants.isDiagEnabled(), true);
    constants.resetDiagCache();
    ctx.configMap.clear();

    // --- S5-01 & S5-04: CoreClient EPIPE safety, stdout 4 MiB cap, stderr 256 KiB rolling tail cap ---
    const makeMockCoreClient = (mockBinary) => {
      const client = new coreClient.CoreClient({
        extensionPath: extDir,
        asAbsolutePath: (rel) => path.join(extDir, rel),
      });
      client.binaryPath = mockBinary;
      client.ensureBinaryExists = () => undefined;
      return client;
    };

    const uncaughtErrors = [];
    const onUncaught = (err) => {
      uncaughtErrors.push(err);
    };
    process.on('uncaughtException', onUncaught);
    try {
      // S5-01: addAccountByToken against a child that exits immediately before reading large stdin payload
      const epipeClient = makeMockCoreClient('__mock_s5_epipe_early_exit__');
      await assert.rejects(
        () => epipeClient.addAccountByToken('1//0g' + 'X'.repeat(512 * 1024)),
        (err) => err instanceof coreClient.CoreError && err.code === 'CORE_EXEC_FAILED',
      );
      // S5-01: startOAuthLogin early exit + cancel() must not emit unhandled stdin EPIPE
      const epipeOauth = epipeClient.startOAuthLogin('unified', undefined, () => undefined);
      epipeOauth.submitManualInput('http://127.0.0.1/cb?code=4/test&state=1');
      await assert.rejects(
        () => epipeOauth.promise,
        (err) => err instanceof coreClient.CoreError && err.code === 'OAUTH_ABORTED',
      );
      epipeOauth.cancel();
      await new Promise((r) => setTimeout(r, 30));
      assert.equal(uncaughtErrors.length, 0, `Unexpected uncaught stdin error: ${uncaughtErrors[0]}`);

      // S5-04: addAccountByToken >4 MiB stdout kills child & rejects CORE_BUFFER_EXCEEDED
      const overflowClient = makeMockCoreClient('__mock_s5_stdout_overflow__');
      await assert.rejects(
        () => overflowClient.addAccountByToken('1//0gOverflowProbe'),
        (err) => err instanceof coreClient.CoreError && err.code === 'CORE_BUFFER_EXCEEDED',
      );

      // S5-04: addAccountByToken & startOAuthLogin bound stderr to a 256 KiB rolling tail
      const floodClient = makeMockCoreClient('__mock_s5_stderr_flood__');
      await assert.rejects(
        () => floodClient.addAccountByToken('1//0gStderrFloodProbe'),
        (err) => {
          assert.ok(err instanceof coreClient.CoreError);
          assert.equal(err.code, 'CORE_EXEC_FAILED');
          assert.ok(err.message.length <= 256 * 1024, `stderr exceeded 256 KiB cap: ${err.message.length}`);
          assert.ok(!err.message.includes('HEAD_SENTINEL_'), 'Old stderr head must be evicted by rolling tail');
          assert.ok(err.message.includes('_TAIL_SENTINEL'), 'Recent stderr tail must be preserved');
          return true;
        },
      );
      const oauthFlood = floodClient.startOAuthLogin('unified', undefined, () => undefined);
      await assert.rejects(
        () => oauthFlood.promise,
        (err) => {
          assert.ok(err instanceof coreClient.CoreError);
          assert.equal(err.code, 'OAUTH_ABORTED');
          assert.ok(err.message.length <= 256 * 1024, `OAuth stderr exceeded 256 KiB cap: ${err.message.length}`);
          assert.ok(!err.message.includes('HEAD_SENTINEL_'));
          assert.ok(err.message.includes('_TAIL_SENTINEL'));
          return true;
        },
      );

      // S5-12: execJson maps ERR_CHILD_PROCESS_STDIO_MAXBUFFER -> CORE_BUFFER_EXCEEDED,
      // SIGTERM+killed -> CORE_TIMEOUT, and non-SIGTERM signal (SIGKILL) -> CORE_EXEC_FAILED
      const maxBufClient = makeMockCoreClient('__mock_s5_exec_maxbuffer__');
      await assert.rejects(
        () => maxBufClient.ping(),
        (err) => err instanceof coreClient.CoreError && err.code === 'CORE_BUFFER_EXCEEDED',
      );
      const sigkillClient = makeMockCoreClient('__mock_s5_exec_sigkill__');
      await assert.rejects(
        () => sigkillClient.ping(),
        (err) => err instanceof coreClient.CoreError && err.code === 'CORE_EXEC_FAILED',
      );
      const sigtermClient = makeMockCoreClient('__mock_s5_exec_sigterm_timeout__');
      await assert.rejects(
        () => sigtermClient.ping(),
        (err) => err instanceof coreClient.CoreError && err.code === 'CORE_TIMEOUT',
      );
    } finally {
      process.off('uncaughtException', onUncaught);
    }

    // --- S5-07, S5-10 & S5-11: ExternalSyncWatcher post-dispose, mid-paused, pendingRecheck & start() idempotency ---
    const watcherTmp = fs.mkdtempSync(path.join(os.tmpdir(), 'ag-qa-s5-watcher-'));
    const prevSbEnv = process.env.AG_SWITCHER_SANDBOX_ROOT;
    process.env.AG_SWITCHER_SANDBOX_ROOT = watcherTmp;
    try {
      const baseStatus = {
        ide: { running: true, active_account_id: 'a1', active_email: 'a1@example.com' },
        classic: { running: false },
        agy: { running: false },
      };
      const changedStatus1 = {
        ide: { running: true, active_account_id: 'a2', active_email: 'a2@example.com' },
        classic: { running: false },
        agy: { running: false },
      };
      const changedStatus2 = {
        ide: { running: true, active_account_id: 'a3', active_email: 'a3@example.com' },
        classic: { running: false },
        agy: { running: false },
      };

      // 1) Mid-flight dispose must suppress onExternalChange completely
      let resolveFirstStatus;
      let disposeChangeCalls = 0;
      const out1 = ctx.mockVscode.window.createOutputChannel('S5Watcher1');
      const wDispose = new syncWatcher.ExternalSyncWatcher(
        {
          status: () =>
            new Promise((resolve) => {
              resolveFirstStatus = resolve;
            }),
        },
        out1,
        () => true,
        async () => {
          disposeChangeCalls++;
        },
      );
      wDispose.syncBaseline(baseStatus);
      wDispose.start(baseStatus);
      // S5-11: calling start() twice must be a safe no-op without duplicating watchers/disposables
      const watcherCountAfterFirstStart = wDispose.watchers.length;
      const disposableCountAfterFirstStart = wDispose.disposables.length;
      wDispose.start(baseStatus);
      assert.equal(wDispose.watchers.length, watcherCountAfterFirstStart, 'start() must not duplicate fs.FSWatchers');
      assert.equal(
        wDispose.disposables.length,
        disposableCountAfterFirstStart,
        'start() must not duplicate window state disposables',
      );

      wDispose.triggerImmediateCheck(false);
      await new Promise((r) => setTimeout(r, 70));
      assert.equal(typeof resolveFirstStatus, 'function', 'First status() call should be in flight');
      wDispose.dispose();
      resolveFirstStatus(changedStatus1);
      await new Promise((r) => setTimeout(r, 40));
      assert.equal(disposeChangeCalls, 0, 'Disposed watcher must never invoke onExternalChange after await status()');
      assert.equal(wDispose.watchers.length, 0, 'dispose() must clear watchers array');

      // 2) Mid-flight setPaused(true) must suppress onExternalChange after await status()
      let resolvePausedStatus;
      let pausedChangeCalls = 0;
      const out2 = ctx.mockVscode.window.createOutputChannel('S5Watcher2');
      const wPause = new syncWatcher.ExternalSyncWatcher(
        {
          status: () =>
            new Promise((resolve) => {
              resolvePausedStatus = resolve;
            }),
        },
        out2,
        () => true,
        async () => {
          pausedChangeCalls++;
        },
      );
      wPause.syncBaseline(baseStatus);
      wPause.triggerImmediateCheck(false);
      await new Promise((r) => setTimeout(r, 70));
      wPause.setPaused(true);
      resolvePausedStatus(changedStatus1);
      await new Promise((r) => setTimeout(r, 40));
      assert.equal(pausedChangeCalls, 0, 'Paused watcher must suppress onExternalChange after await status()');
      wPause.dispose();

      // 3) pendingRecheck queues a follow-up check when a trigger arrives while checkInFlight is true
      let statusCallCount = 0;
      let resolveInflight;
      const seenChangeEmails = [];
      const out3 = ctx.mockVscode.window.createOutputChannel('S5Watcher3');
      const wRecheck = new syncWatcher.ExternalSyncWatcher(
        {
          status: () => {
            statusCallCount++;
            if (statusCallCount === 1) {
              return new Promise((resolve) => {
                resolveInflight = resolve;
              });
            }
            return Promise.resolve(changedStatus2);
          },
        },
        out3,
        () => true,
        async (evt) => {
          seenChangeEmails.push(evt.clients.ide.active_email);
        },
      );
      wRecheck.syncBaseline(baseStatus);
      wRecheck.triggerImmediateCheck(false);
      await new Promise((r) => setTimeout(r, 70));
      assert.equal(statusCallCount, 1);
      // Fire second trigger while first status() is still in flight
      wRecheck.triggerImmediateCheck(false);
      await new Promise((r) => setTimeout(r, 70));
      assert.equal(statusCallCount, 1, 'Concurrent check must wait while checkInFlight is true');
      resolveInflight(changedStatus1);
      await new Promise((r) => setTimeout(r, 140));
      assert.equal(statusCallCount, 2, 'Queued pendingRecheck must drain automatically in finally');
      assert.deepEqual(seenChangeEmails, ['a2@example.com', 'a3@example.com']);
      // S5-10: Output logged via appendSafeLog should also mirror into sandbox output.log
      const sandboxLogPath = path.join(watcherTmp, 'slots', 'win-0', 'output.log');
      assert.ok(fs.existsSync(sandboxLogPath), 'LiveSync log must mirror via appendSafeLog to sandbox output.log');
      assert.ok(
        fs.readFileSync(sandboxLogPath, 'utf8').includes('[LiveSync] Detected external change'),
        'Sandbox output.log must contain LiveSync entry',
      );
      wRecheck.dispose();

      // --- S5-08: attachOutputChannel returns Disposable and dispatchToSink mirrors to sandbox output.log ---
      const outLog = ctx.mockVscode.window.createOutputChannel('S5Logger');
      const detach = logger.attachOutputChannel(outLog, logger.LogLevel.INFO);
      const scopedLog = logger.createLogger('S5Scope');
      scopedLog.info('mirror-check-token', 'ya29.a0S5_MIRROR_SECRET_123456');
      assert.equal(outLog.lines.length, 1);
      const mirroredText = fs.readFileSync(sandboxLogPath, 'utf8');
      assert.ok(mirroredText.includes('mirror-check-token'), 'dispatchToSink must mirror to sandbox output.log');
      assert.ok(!mirroredText.includes('a0S5_MIRROR_SECRET_123456'), 'Mirrored log must remain redacted');
      detach.dispose();
      scopedLog.info('after-detach-must-not-write');
      assert.equal(outLog.lines.length, 1, 'Disposing attachOutputChannel handle must detach sink');

      // --- S5-13: writeAtomicUtf8 unlinks orphaned tmp file if renameSync fails on attempt 6 ---
      // Make clipboard.txt a directory so fs.renameSync(file, dir) reliably throws EISDIR/EPERM across OSes
      const collidingDir = path.join(watcherTmp, 'clipboard.txt');
      fs.mkdirSync(collidingDir, { recursive: true });
      await assert.rejects(() => sandboxEnv.writeClipboardText('orphan-cleanup-probe'));
      const leftoverTmps = fs
        .readdirSync(watcherTmp)
        .filter((f) => f.startsWith('clipboard.txt.tmp.'));
      assert.deepEqual(leftoverTmps, [], 'writeAtomicUtf8 must unlink tmpPath when rename fails on attempt 6');
    } finally {
      if (prevSbEnv === undefined) {
        delete process.env.AG_SWITCHER_SANDBOX_ROOT;
      } else {
        process.env.AG_SWITCHER_SANDBOX_ROOT = prevSbEnv;
      }
      fs.rmSync(watcherTmp, { recursive: true, force: true, maxRetries: 3 });
    }

    // --- S5-09: lsClient redacts bounded prefix before slicing to ERROR_SNIPPET_LIMIT ---
    const splitSecretServer = http.createServer((_req, res) => {
      res.writeHead(500, { 'Content-Type': 'text/plain' });
      // Place token spanning the 200-char boundary: without redacting before slicing, a partial secret prefix leaks
      res.end('A'.repeat(190) + 'ya29.a0BOUNDARY_LEAK_TOKEN_9876543210_SECRET');
    });
    const splitPort = await new Promise((resolve, reject) => {
      splitSecretServer.listen(0, '127.0.0.1', () => {
        const addr = splitSecretServer.address();
        resolve(typeof addr === 'object' && addr ? addr.port : 0);
      });
      splitSecretServer.on('error', reject);
    });
    try {
      await assert.rejects(
        () =>
          lsClient.callLsJson(
            { port: splitPort, csrfToken: 'csrf-s5', protocol: 'http' },
            'GetUserStatus',
            {},
            3_000,
          ),
        (err) => {
          const msg = err instanceof Error ? err.message : String(err);
          assert.ok(!msg.includes('a0BOUNDARY'), `Partial secret leaked across 200-char cut: ${msg}`);
          assert.ok(msg.includes('ya29.[REDACTED]') || msg.includes('ya29.'), 'Sanitized snippet expected');
          return true;
        },
      );
    } finally {
      await new Promise((r) => splitSecretServer.close(r));
    }
  });

  await test('Manifest & Static Source Security Audit: package.json hygiene, 0 shell exec(), 0 raw colors & 0 inline style=', () => {
    const pkgRaw = fs.readFileSync(path.join(extDir, 'package.json'), 'utf8');
    const pkg = JSON.parse(pkgRaw);

    assert.equal(pkg.name, 'ag-account-switcher');
    assert.ok(
      typeof pkg.publisher === 'string' && pkg.publisher.trim().length > 0 && pkg.publisher !== 'antigravity-community',
      `extension/package.json publisher must be configured (got "${pkg.publisher}")`,
    );
    assert.equal(pkg.license, 'MIT', 'extension/package.json license must be MIT');
    assert.equal(pkg.icon, 'media/icon.png');
    const iconPath = path.join(extDir, pkg.icon);
    assert.ok(fs.existsSync(iconPath) && fs.statSync(iconPath).size > 0, 'media/icon.png must exist and be non-empty');

    const rootLicense = fs.readFileSync(path.join(repoRoot, 'LICENSE'), 'utf8').replace(/\r\n/g, '\n');
    const extLicense = fs.readFileSync(path.join(extDir, 'LICENSE'), 'utf8').replace(/\r\n/g, '\n');
    assert.equal(extLicense, rootLicense, 'extension/LICENSE must stay synchronized with root LICENSE');
    assert.ok(
      rootLicense.includes('MIT License') && rootLicense.includes('Permission is hereby granted, free of charge'),
      'LICENSE must contain standard MIT License text',
    );

    const rootChangelog = fs.readFileSync(path.join(repoRoot, 'CHANGELOG.md'), 'utf8').replace(/\r\n/g, '\n');
    const extChangelog = fs.readFileSync(path.join(extDir, 'CHANGELOG.md'), 'utf8').replace(/\r\n/g, '\n');
    assert.equal(extChangelog, rootChangelog, 'extension/CHANGELOG.md must stay synchronized with root CHANGELOG.md');

    const extReadme = fs.readFileSync(path.join(extDir, 'README.md'), 'utf8');
    assert.ok(
      !extReadme.includes('antigravity-community'),
      'extension/README.md must not reference placeholder antigravity-community URLs',
    );

    const logoIcon = pkg.contributes?.icons?.['ag-switcher-logo'];
    assert.ok(logoIcon, 'contributes.icons["ag-switcher-logo"] must be declared');
    assert.equal(logoIcon.default?.fontPath, './media/ag-icons.woff');
    assert.equal(logoIcon.default?.fontCharacter, '\\ea01');
    const woffPath = path.join(extDir, 'media', 'ag-icons.woff');
    assert.ok(fs.existsSync(woffPath), 'extension/media/ag-icons.woff must exist');
    const woffBytes = fs.readFileSync(woffPath);
    assert.equal(woffBytes.subarray(0, 4).toString('ascii'), 'wOFF', 'ag-icons.woff must carry valid WOFF1 signature');

    assert.deepEqual(
      pkg.categories,
      ['AI', 'Chat', 'Visualization'],
      `Expected Marketplace categories ["AI", "Chat", "Visualization"], got ${JSON.stringify(pkg.categories)}`,
    );
    assert.deepEqual(
      pkg.keywords,
      [
        'antigravity',
        'agy',
        'account switcher',
        'auto-switch',
        'multi-account',
        'quota',
        'rate limit',
        'token usage',
        'gemini',
        'claude',
      ],
      `Expected 10 optimized ASO keywords, got ${JSON.stringify(pkg.keywords)}`,
    );
    assert.equal(pkg.keywords.length, 10, 'VSCE hard cap requires strictly 10 SEO keywords');
    assert.equal(
      pkg.sponsor?.url,
      'https://github.com/sponsors/pnam1609',
      'extension/package.json sponsor.url must point to GitHub Sponsors',
    );
    const fundingYmlPath = path.join(repoRoot, '.github', 'FUNDING.yml');
    assert.ok(fs.existsSync(fundingYmlPath), '.github/FUNDING.yml must exist');
    assert.ok(
      fs.readFileSync(fundingYmlPath, 'utf8').includes('pnam1609'),
      '.github/FUNDING.yml must configure github sponsor pnam1609',
    );

    // 100% 1-to-1 package.json <-> package.nls.json NLS parity check (zero missing or orphan keys)
    const nlsPath = path.join(extDir, 'package.nls.json');
    assert.ok(fs.existsSync(nlsPath), 'extension/package.nls.json must exist');
    const nls = JSON.parse(fs.readFileSync(nlsPath, 'utf8'));
    const resolveNls = (value) => {
      if (typeof value !== 'string') return value;
      const m = /^%([^%]+)%$/.exec(value);
      return m ? nls[m[1]] : value;
    };
    const referencedNlsKeys = new Set();
    const collectNlsRefs = (node) => {
      if (typeof node === 'string') {
        const m = /^%([^%]+)%$/.exec(node);
        if (m) referencedNlsKeys.add(m[1]);
      } else if (Array.isArray(node)) {
        for (const item of node) collectNlsRefs(item);
      } else if (node && typeof node === 'object') {
        for (const val of Object.values(node)) collectNlsRefs(val);
      }
    };
    collectNlsRefs(pkg);

    const nlsKeys = Object.keys(nls);
    const missingNlsKeys = [...referencedNlsKeys].filter(
      (k) => typeof nls[k] !== 'string' || nls[k].trim().length === 0,
    );
    const orphanNlsKeys = nlsKeys.filter((k) => !referencedNlsKeys.has(k));
    assert.deepEqual(
      missingNlsKeys,
      [],
      `Missing or empty package.nls.json keys referenced by package.json: ${missingNlsKeys.join(', ')}`,
    );
    assert.deepEqual(
      orphanNlsKeys,
      [],
      `Orphan package.nls.json keys not referenced by package.json: ${orphanNlsKeys.join(', ')}`,
    );
    assert.match(pkg.displayName, /^%[^%]+%$/, 'displayName must be wired through package.nls.json');
    assert.match(pkg.description, /^%[^%]+%$/, 'description must be wired through package.nls.json');
    assert.ok(
      String(resolveNls(pkg.displayName)).includes('Antigravity Account Switcher'),
      `Resolved displayName must front-load Antigravity Account Switcher (got "${resolveNls(pkg.displayName)}")`,
    );

    assert.ok(!pkg.activationEvents.includes('*'), 'activationEvents must NEVER include "*"');

    const containerTitleRaw = pkg.contributes.viewsContainers.activitybar[0].title;
    const viewNameRaw = pkg.contributes.views.antigravitySwitcher[0].name;
    assert.match(containerTitleRaw, /^%[^%]+%$/, 'viewsContainers title must use NLS key');
    assert.match(viewNameRaw, /^%[^%]+%$/, 'views name must use NLS key');
    const containerTitle = resolveNls(containerTitleRaw);
    const viewName = resolveNls(viewNameRaw);
    assert.equal(
      viewName,
      containerTitle,
      `Resolved view name must match container title to suppress redundant subtitle (got "${viewName}" vs "${containerTitle}")`,
    );

    const viewTitleMenu = pkg.contributes.menus['view/title'];
    const navItems = viewTitleMenu.filter((m) =>
      String(m.group || '').startsWith('navigation'),
    );
    assert.deepEqual(
      navItems.map((m) => ({ command: m.command, group: m.group })),
      [
        { command: 'antigravitySwitcher.addAccountOAuth', group: 'navigation@1' },
        { command: 'antigravitySwitcher.refreshAll', group: 'navigation@2' },
      ],
      'menus["view/title"] must pin strictly 2 inline navigation icons (+ and refresh) so 240px header title is never crushed',
    );
    assert.ok(
      viewTitleMenu.some((m) => m.command === 'antigravitySwitcher.addAccountByToken' && m.group === '1_accounts@1'),
      'addAccountByToken must live in view/title ⋯ overflow menu (1_accounts@1)',
    );
    assert.ok(
      viewTitleMenu.some((m) => m.command === 'antigravitySwitcher.captureCurrent' && m.group === '1_accounts@2'),
      'captureCurrent must live in view/title ⋯ overflow menu (1_accounts@2)',
    );
    assert.ok(
      pkg.contributes.commands.some((c) => c.command === 'antigravitySwitcher.copyAccountToken'),
      'copyAccountToken command must be registered',
    );
    assert.equal(
      pkg.contributes.commands.length,
      17,
      `Expected 17 contributed commands, got ${pkg.contributes.commands.length}`,
    );
    assert.ok(
      Array.isArray(pkg.contributes.keybindings) &&
        pkg.contributes.keybindings.some(
          (k) => k.command === 'antigravitySwitcher.switchNextHealthy' && k.key === 'ctrl+alt+shift+a' && k.mac === 'cmd+alt+shift+a',
        ),
      'switchNextHealthy chord keybinding must be declared',
    );
    assert.ok(
      Array.isArray(pkg.contributes.menus['issue/reporter']) &&
        pkg.contributes.menus['issue/reporter'].some((m) => m.command === 'antigravitySwitcher.reportIssue'),
      'menus["issue/reporter"] must register antigravitySwitcher.reportIssue',
    );
    for (const cmd of pkg.contributes.commands) {
      assert.match(cmd.title, /^%[^%]+%$/, `Command ${cmd.command} title must use NLS key`);
      assert.match(cmd.category, /^%[^%]+%$/, `Command ${cmd.command} category must use NLS key`);
      assert.equal(
        resolveNls(cmd.category),
        'AG Switcher',
        `Command ${cmd.command} must use brand-safe category "AG Switcher" (got "${resolveNls(cmd.category)}")`,
      );
    }

    // Native Walkthrough (`contributes.walkthroughs`) schema, NLS, theme-safe SVG & command-link audit
    const contributedCmdSet = new Set(pkg.contributes.commands.map((c) => c.command));
    const walkthroughs = pkg.contributes.walkthroughs;
    assert.ok(Array.isArray(walkthroughs) && walkthroughs.length === 1, 'Expected 1 native walkthrough');
    const welcomeWt = walkthroughs[0];
    assert.equal(welcomeWt.id, 'agSwitcher.welcome');
    assert.match(welcomeWt.title, /^%[^%]+%$/);
    assert.match(welcomeWt.description, /^%[^%]+%$/);
    assert.equal(welcomeWt.steps?.length, 3, 'agSwitcher.welcome walkthrough must have 3 steps');
    for (const step of welcomeWt.steps) {
      assert.match(step.title, /^%[^%]+%$/, `Walkthrough step ${step.id} title must use NLS key`);
      assert.match(step.description, /^%[^%]+%$/, `Walkthrough step ${step.id} description must use NLS key`);
      const resolvedStepDesc = String(resolveNls(step.description));
      for (const cmdMatch of resolvedStepDesc.matchAll(/\(command:([a-zA-Z0-9._-]+)\)/g)) {
        assert.ok(
          contributedCmdSet.has(cmdMatch[1]),
          `Walkthrough step ${step.id} references unknown command: ${cmdMatch[1]}`,
        );
      }
      for (const ce of step.completionEvents || []) {
        if (ce.startsWith('onCommand:')) {
          const cid = ce.slice('onCommand:'.length);
          assert.ok(
            contributedCmdSet.has(cid),
            `Walkthrough step ${step.id} completionEvent references unknown command: ${cid}`,
          );
        } else if (ce.startsWith('onSettingChanged:')) {
          const settingKey = ce.slice('onSettingChanged:'.length);
          assert.ok(
            Object.prototype.hasOwnProperty.call(pkg.contributes?.configuration?.properties || {}, settingKey),
            `Walkthrough step ${step.id} completionEvent references unknown setting: ${settingKey}`,
          );
        }
      }
      assert.ok(step.media?.svg, `Walkthrough step ${step.id} must declare SVG media`);
      assert.match(step.media.altText, /^%[^%]+%$/, `Walkthrough step ${step.id} media.altText must use NLS key`);
      const svgAbs = path.join(extDir, step.media.svg);
      assert.ok(fs.existsSync(svgAbs), `Walkthrough media file missing: ${step.media.svg}`);
      const svgRaw = fs.readFileSync(svgAbs, 'utf8');
      assert.ok(svgRaw.includes('var(--vscode-'), `Walkthrough SVG ${step.media.svg} must use VS Code theme variables`);
      assert.ok(!/<script\b/i.test(svgRaw), `Walkthrough SVG ${step.media.svg} must not contain <script>`);
      const svgNoXmlns = svgRaw.replace(/xmlns="http:\/\/www\.w3\.org\/2000\/svg"/g, '');
      assert.ok(
        !/https?:\/\//i.test(svgNoXmlns),
        `Walkthrough SVG ${step.media.svg} must not reference external network URLs`,
      );
      const svgNoEntities = svgRaw.replace(/&#x?[0-9a-fA-F]+;/g, '');
      assert.ok(
        !/(?<![&\w])#(?:[0-9a-fA-F]{3}|[0-9a-fA-F]{4}|[0-9a-fA-F]{6}|[0-9a-fA-F]{8})\b|\brgba?\s*\(/i.test(svgNoEntities),
        `Walkthrough SVG ${step.media.svg} must not contain hardcoded #hex/rgb/rgba colors`,
      );
    }
    assert.ok(
      !pkg.contributes.commands.some((c) => c.command === 'antigravitySwitcher.switchAccountTarget'),
      'switchAccountTarget command must be removed from package.json',
    );
    assert.equal(
      pkg.contributes.menus['webview/context'],
      undefined,
      'menus["webview/context"] must be removed (card actions live in [⋯] overflow menu)',
    );

    const cpItems = pkg.contributes.menus.commandPalette || [];
    const cpCommands = cpItems.map((m) => m.command);
    assert.equal(
      new Set(cpCommands).size,
      cpCommands.length,
      `menus["commandPalette"] must not contain duplicate commands: ${cpCommands.join(', ')}`,
    );
    assert.ok(
      cpItems.every((m) => !('group' in m)),
      'menus["commandPalette"] items must not declare an invalid "group" property',
    );
    assert.ok(
      !cpItems.some((m) => m.command === 'antigravitySwitcher.copyAccountToken' && m.when === 'false'),
      'copyAccountToken must remain visible in Command Palette',
    );
    assert.ok(
      !cpItems.some((m) => m.command === 'antigravitySwitcher.removeAccount' && m.when === 'false'),
      'removeAccount must remain visible in Command Palette',
    );
    assert.ok(
      !cpItems.some((m) => m.command === 'antigravitySwitcher.addAccountChannel' && m.when === 'false'),
      'addAccountChannel must remain visible in Command Palette',
    );

    assert.match(
      pkg.contributes?.configuration?.title || '',
      /^%[^%]+%$/,
      'contributes.configuration.title must use NLS key',
    );
    const configProps = pkg.contributes?.configuration?.properties || {};
    const configKeys = Object.keys(configProps);
    assert.equal(
      configKeys.length,
      12,
      `Expected 12 contributed antigravitySwitcher.* settings, got ${configKeys.length}`,
    );
    const nonNlsConfigDescs = configKeys.filter((k) => !/^%[^%]+%$/.test(configProps[k]?.description || ''));
    assert.deepEqual(
      nonNlsConfigDescs,
      [],
      `Every contributed setting description must use an NLS key (violations: ${nonNlsConfigDescs.join(', ')})`,
    );
    const nonApplicationScopes = configKeys.filter(
      (k) => !k.startsWith('antigravitySwitcher.') || configProps[k]?.scope !== 'application',
    );
    assert.deepEqual(
      nonApplicationScopes,
      [],
      `Every contributed antigravitySwitcher.* setting must declare "scope": "application" (violations: ${nonApplicationScopes.join(', ')})`,
    );

    assert.equal(
      pkg.devDependencies?.['@vscode/vsce'],
      '4.1.1',
      'extension/package.json must pin exact "@vscode/vsce": "4.1.1" in devDependencies',
    );
    assert.equal(
      pkg.devDependencies?.ovsx,
      '1.5.0',
      'extension/package.json must pin exact "ovsx": "1.5.0" in devDependencies',
    );

    const vscodeignoreLines = fs
      .readFileSync(path.join(extDir, '.vscodeignore'), 'utf8')
      .split(/\r?\n/)
      .map((l) => l.trim())
      .filter((l) => l.length > 0 && !l.startsWith('#'));
    assert.equal(
      vscodeignoreLines[0],
      '**',
      '.vscodeignore must start with default-deny "**"',
    );
    for (const requiredAllow of [
      '!package.json',
      '!package.nls*.json',
      '!README.md',
      '!CHANGELOG.md',
      '!LICENSE',
      '!dist/**/*.js',
      '!bin/**',
      '!media/**',
    ]) {
      assert.ok(
        vscodeignoreLines.includes(requiredAllow),
        `.vscodeignore must explicitly allowlist ${requiredAllow}`,
      );
    }
    assert.equal(
      vscodeignoreLines.includes('!dist/**'),
      false,
      '.vscodeignore must use !dist/**/*.js instead of !dist/** (vsce OR-negates all ! lines, so !dist/** leaks dist/*.map)',
    );
    const distIncludeIdx = vscodeignoreLines.indexOf('!dist/**/*.js');
    const mapExcludeIndices = vscodeignoreLines
      .map((line, idx) => (line === '**/*.map' || line === 'dist/**/*.map' ? idx : -1))
      .filter((idx) => idx >= 0);
    assert.ok(distIncludeIdx >= 0, '.vscodeignore must re-include !dist/**/*.js');
    assert.ok(
      mapExcludeIndices.some((idx) => idx > distIncludeIdx),
      '.vscodeignore must exclude sourcemaps after !dist/**/*.js so dist/**/*.map never ships in VSIX',
    );
    assert.ok(
      !vscodeignoreLines.some((line) => /^!(?:src|test|e2e|node_modules)\b/.test(line)),
      '.vscodeignore must never allowlist src/, test/, e2e/, or node_modules/',
    );

    // Live vsce ls verification: ensure default-deny .vscodeignore packages ONLY runtime files
    const vsceCliEntry = path.join(extDir, 'node_modules', '@vscode', 'vsce', 'vsce');
    assert.ok(fs.existsSync(vsceCliEntry), 'Lockfile-pinned @vscode/vsce CLI must be installed in extension/node_modules');
    if (fs.existsSync(path.join(extDir, 'dist', 'extension.js'))) {
      const vsceFiles = execFileSync(process.execPath, [vsceCliEntry, 'ls', '--no-dependencies'], {
        cwd: extDir,
        encoding: 'utf8',
      })
        .split(/\r?\n/)
        .map((l) => l.trim().replace(/\\/g, '/'))
        .filter(Boolean);
      for (const expectedRuntimeFile of [
        'package.json',
        'package.nls.json',
        'README.md',
        'CHANGELOG.md',
        'LICENSE',
        'dist/extension.js',
        'dist/webview.js',
        'media/icon.png',
        'media/icon.svg',
        'media/ag-icons.woff',
      ]) {
        assert.ok(
          vsceFiles.includes(expectedRuntimeFile),
          `vsce ls --no-dependencies must include ${expectedRuntimeFile} (got: ${vsceFiles.join(', ')})`,
        );
      }
      const leakedFiles = vsceFiles.filter(
        (f) =>
          f.endsWith('.map') ||
          f.endsWith('.ts') ||
          f.endsWith('.vsix') ||
          /^\.env/.test(f) ||
          /^(?:src|test|e2e|node_modules|\.vscode|\.vscode-test|test-results|playwright-report)\//.test(f),
      );
      assert.deepEqual(leakedFiles, [], `vsce ls --no-dependencies leaked excluded files: ${leakedFiles.join(', ')}`);
    }

    assert.equal(
      pkg.scripts?.['test:e2e:headed'],
      'node ../scripts/run-e2e-hidden.mjs --headed',
      'package.json test:e2e:headed must invoke scripts/run-e2e-hidden.mjs --headed',
    );
    const e2eLauncherSrc = fs.readFileSync(path.join(repoRoot, 'scripts', 'run-e2e-hidden.mjs'), 'utf8');
    assert.ok(
      !/shell\s*:\s*(?:true|process\.platform)/.test(e2eLauncherSrc),
      'scripts/run-e2e-hidden.mjs must not spawn Playwright with shell: true',
    );
    assert.ok(
      e2eLauncherSrc.includes("'--headed'") && e2eLauncherSrc.includes('process.execPath'),
      'scripts/run-e2e-hidden.mjs must parse --headed and spawn Playwright via process.execPath',
    );

    assert.ok(!pkgRaw.includes('openContextDetail'), 'Zero openContextDetail leftovers in package.json');
    assert.ok(!pkgRaw.includes('openUsageStats'), 'Zero openUsageStats leftovers in package.json');
    assert.ok(!pkgRaw.includes('toggleProxy'), 'Zero toggleProxy leftovers in package.json');
    assert.ok(!pkgRaw.includes('copyProxyEndpoint'), 'Zero copyProxyEndpoint leftovers in package.json');
    assert.ok(!pkgRaw.includes('proxyPort'), 'Zero proxyPort leftovers in package.json');
    assert.ok(!pkgRaw.includes('proxyEnabled'), 'Zero proxyEnabled leftovers in package.json');
    assert.ok(!pkgRaw.includes('toggleCleanRestart'), 'Zero toggleCleanRestart leftovers in package.json');
    assert.ok(!pkgRaw.includes('cleanRestartOnSwitch'), 'Zero cleanRestartOnSwitch leftovers in package.json');

    // 1. Static scan across extension/src/** for forbidden shell exec calls, workbench.action.quit, and legacy publisher hardcodes
    const allSrcTs = walkFiles(path.join(extDir, 'src'), (f) => f.endsWith('.ts'));
    const execViolations = [];
    const quitViolations = [];
    const hardcodedPublisherViolations = [];
    for (const file of allSrcTs) {
      const content = fs.readFileSync(file, 'utf8');
      if (
        /\b(?:child_process|cp)\.exec\s*\(/.test(content) ||
        /\bexecSync\s*\(/.test(content) ||
        /\bspawnSync\s*\(/.test(content) ||
        /import\s*\{[^}]*\bexec\b[^}]*\}\s*from\s*['"](?:node:)?child_process['"]/.test(content)
      ) {
        execViolations.push(path.relative(extDir, file));
      }
      if (content.includes('workbench.action.quit')) {
        quitViolations.push(path.relative(extDir, file));
      }
      if (content.includes('antigravity-community')) {
        hardcodedPublisherViolations.push(path.relative(extDir, file));
      }
    }
    assert.deepEqual(execViolations, [], `Forbidden shell exec calls found: ${execViolations.join(', ')}`);
    assert.deepEqual(quitViolations, [], `Forbidden workbench.action.quit calls found: ${quitViolations.join(', ')}`);
    assert.deepEqual(
      hardcodedPublisherViolations,
      [],
      `Hardcoded placeholder publisher found in extension/src: ${hardcodedPublisherViolations.join(', ')}`,
    );

    // 2. Static scan across extension/media/*.css and extension/src/webview/** for raw #hex / rgb( / rgba(
    const cssFiles = walkFiles(path.join(extDir, 'media'), (f) => f.endsWith('.css'));
    const webviewFiles = walkFiles(path.join(extDir, 'src', 'webview'), (f) => f.endsWith('.ts'));
    const colorViolations = [];
    const inlineStyleViolations = [];

    for (const file of cssFiles) {
      const stripped = fs
        .readFileSync(file, 'utf8')
        .replace(/\/\*[\s\S]*?\*\//g, '');
      // Inspect every CSS declaration value inside `{ ... }` (handles multi-line var(...) values too)
      const blockRe = /\{([^{}]*)\}/g;
      let blockMatch;
      while ((blockMatch = blockRe.exec(stripped)) !== null) {
        for (const decl of blockMatch[1].split(';')) {
          const colonIdx = decl.indexOf(':');
          if (colonIdx === -1) continue;
          const val = decl.slice(colonIdx + 1);
          if (/#[0-9a-fA-F]{3,8}\b|\brgba?\s*\(/i.test(val)) {
            colorViolations.push(`${path.relative(extDir, file)}: ${decl.trim().replace(/\s+/g, ' ')}`);
          }
        }
      }
    }

    for (const file of webviewFiles) {
      const raw = fs.readFileSync(file, 'utf8');
      // Strip block & line comments to avoid flagging comment prose like "Zero raw hex"
      const stripped = raw
        .replace(/\/\*[\s\S]*?\*\//g, '')
        .replace(/\/\/[^\n]*/g, '');
      // Exclude HTML entities like &#39;
      const withoutEntities = stripped.replace(/&#\d+;/g, '');
      if (/(?<![&\w])#(?:[0-9a-fA-F]{3}|[0-9a-fA-F]{4}|[0-9a-fA-F]{6}|[0-9a-fA-F]{8})\b|\brgba?\s*\(/i.test(withoutEntities)) {
        colorViolations.push(path.relative(extDir, file));
      }
      if (/\bstyle\s*=\s*["'`]/i.test(stripped)) {
        inlineStyleViolations.push(path.relative(extDir, file));
      }
    }

    assert.deepEqual(colorViolations, [], `Raw color literals found: ${colorViolations.join(' | ')}`);
    assert.deepEqual(inlineStyleViolations, [], `Inline style= attributes found in webview: ${inlineStyleViolations.join(', ')}`);
  });

  await test('Cross-OS Workflows, Case-Sensitive Imports, CRLF Safety & .agents/ Pure-Markdown Audit', async () => {
    // Helper: exact case-sensitive existence check on disk (catches NTFS/APFS passing when Linux fails)
    const dirEntriesCache = new Map();
    const existsExactCase = (absTarget) => {
      const rel = path.relative(repoRoot, absTarget);
      if (!rel || rel.startsWith('..') || path.isAbsolute(rel)) return false;
      const segments = rel.split(path.sep);
      let cur = repoRoot;
      for (const seg of segments) {
        let entries = dirEntriesCache.get(cur);
        if (!entries) {
          if (!fs.existsSync(cur) || !fs.statSync(cur).isDirectory()) return false;
          entries = new Set(fs.readdirSync(cur));
          dirEntriesCache.set(cur, entries);
        }
        if (!entries.has(seg)) return false;
        cur = path.join(cur, seg);
      }
      return true;
    };

    // 1. GitHub Actions cross-OS shell portability, SHA pinning, retired runners & script-injection audit
    const workflowsDir = path.join(repoRoot, '.github', 'workflows');
    const workflowFiles = walkFiles(workflowsDir, (f) => /\.ya?ml$/i.test(f));
    assert.ok(workflowFiles.length >= 2, `Expected >= 2 workflow files in ${workflowsDir}`);

    const shaPinViolations = [];
    const retiredRunnerViolations = [];
    const windowsShellViolations = [];
    const macosBash32Violations = [];
    const injectionViolations = [];

    const RETIRED_RUNNERS_RE = /\b(macos-12|macos-13|macos-14|ubuntu-20\.04|windows-2019)\b/i;
    const UNTRUSTED_EXPR_RE =
      /\$\{\{\s*github\.(?:event\.(?:issue|pull_request|comment|review|review_comment|discussion|pages|head_commit|commits)\b[^}]*\.(?:title|body|name|email|message|ref|label)|head_ref)\b[^}]*\}\}/;
    const POSIX_IN_RUN_RULES = [
      { label: 'POSIX ${VAR}', re: /(?<!\$)\$\{[A-Za-z_][A-Za-z0-9_]*[^}]*\}/ },
      { label: 'POSIX set -e/-u/-o', re: /(?:^|[\s;&|])set\s+-[a-zA-Z]*[euo]/ },
      { label: 'POSIX chmod', re: /(?:^|[\s;&|])chmod\s+[+0-7]/ },
      { label: 'POSIX rm -rf', re: /(?:^|[\s;&|])rm\s+-(?:[a-zA-Z]*r[a-zA-Z]*f|[a-zA-Z]*f[a-zA-Z]*r)\b/ },
      { label: 'POSIX mkdir -p', re: /(?:^|[\s;&|])mkdir\s+-p\b/ },
      { label: 'POSIX export VAR=', re: /(?:^|[\s;&|])export\s+[A-Za-z_][A-Za-z0-9_]*=/ },
      { label: 'POSIX VAR= assignment', re: /^\s*[A-Za-z_][A-Za-z0-9_]*=/m },
      { label: 'bash shopt', re: /(?:^|[\s;&|])shopt\b/ },
    ];

    for (const wfPath of workflowFiles) {
      const relWf = path.relative(repoRoot, wfPath).replace(/\\/g, '/');
      const wfRaw = fs.readFileSync(wfPath, 'utf8');
      const lines = wfRaw.split(/\r?\n/);
      const workflowHasBashDefault = /^defaults:\s*\r?\n\s+run:\s*\r?\n(?:[ \t]+[^\r\n]*\r?\n)*?[ \t]+shell:\s*bash\b/m.test(
        wfRaw,
      );

      // 1a. 40-char SHA pinning & zero retired runners across all non-comment lines
      for (let i = 0; i < lines.length; i++) {
        const codePart = lines[i].replace(/#.*$/, '');
        if (!codePart.trim()) continue;

        const usesMatch = /^\s*(?:-\s*)?uses:\s*([^\s#]+)/.exec(codePart);
        if (usesMatch) {
          const ref = usesMatch[1].replace(/^['"]|['"]$/g, '');
          if (!ref.startsWith('./') && !ref.startsWith('docker://') && !/^[^@\s]+@[0-9a-f]{40}$/i.test(ref)) {
            shaPinViolations.push(`${relWf}:${i + 1} (${ref})`);
          }
        }
        const retiredMatch = RETIRED_RUNNERS_RE.exec(codePart);
        if (retiredMatch) {
          retiredRunnerViolations.push(`${relWf}:${i + 1} (${retiredMatch[1]})`);
        }
      }

      // 1b. Job & step block scan for Windows shell: bash & run: script-injection safety
      const jobsStart = lines.findIndex((l) => /^jobs:\s*(?:#.*)?$/.test(l));
      if (jobsStart === -1) continue;

      const jobBlocks = [];
      let curJob = null;
      for (let i = jobsStart + 1; i < lines.length; i++) {
        const line = lines[i];
        if (/^[A-Za-z0-9_-]+:/.test(line)) break;
        const jobMatch = /^  ([A-Za-z0-9_-]+):\s*(?:#.*)?$/.exec(line);
        if (jobMatch) {
          if (curJob) jobBlocks.push(curJob);
          curJob = { name: jobMatch[1], lines: [] };
        } else if (curJob) {
          curJob.lines.push({ lineNo: i + 1, text: line });
        }
      }
      if (curJob) jobBlocks.push(curJob);

      for (const job of jobBlocks) {
        const stepsIdx = job.lines.findIndex((entry) => /^    steps:\s*(?:#.*)?$/.test(entry.text));
        if (stepsIdx === -1) continue;

        const headerText = job.lines
          .slice(0, stepsIdx)
          .map((e) => e.text.replace(/#.*$/, ''))
          .join('\n');
        const isWindowsCapable = /\bwindows-[a-z0-9.-]+\b/i.test(headerText);
        const isMacosCapable = /\bmacos-[a-z0-9.-]+\b/i.test(headerText);
        const jobHasBashDefault =
          workflowHasBashDefault || /defaults:\s*\n\s+run:\s*\n[\s\S]*?\bshell:\s*bash\b/i.test(headerText);

        const stepLines = job.lines.slice(stepsIdx + 1);
        const steps = [];
        let curStep = null;
        for (const entry of stepLines) {
          if (/^    [A-Za-z0-9_-]+:/.test(entry.text)) break;
          if (/^      -\s/.test(entry.text)) {
            if (curStep) steps.push(curStep);
            curStep = { entries: [entry] };
          } else if (curStep) {
            curStep.entries.push(entry);
          }
        }
        if (curStep) steps.push(curStep);

        for (const step of steps) {
          let stepName = '(unnamed step)';
          let stepShell = jobHasBashDefault ? 'bash' : '';
          let stepIf = '';
          const runBodyLines = [];
          let runStartLine = step.entries[0].lineNo;

          for (let idx = 0; idx < step.entries.length; idx++) {
            const { lineNo, text } = step.entries[idx];
            const nameMatch = /^\s*(?:-\s*)?name:\s*(.+)$/.exec(text);
            if (nameMatch) stepName = nameMatch[1].trim();

            const shellMatch = /^\s*(?:-\s*)?shell:\s*([^\s#]+)/.exec(text);
            if (shellMatch) stepShell = shellMatch[1].trim().toLowerCase();

            const ifMatch = /^\s*(?:-\s*)?if:\s*(.+)$/.exec(text);
            if (ifMatch) stepIf = ifMatch[1].trim();

            const runMatch = /^(\s*)(?:-\s*)?run:\s*(.*)$/.exec(text);
            if (runMatch) {
              runStartLine = lineNo;
              const runIndent = runMatch[1].length + (text.trimStart().startsWith('- ') ? 2 : 0);
              const inlineRest = runMatch[2].trim();
              if (/^[|>][+-]?\s*(?:#.*)?$/.test(inlineRest)) {
                for (let j = idx + 1; j < step.entries.length; j++) {
                  const nextText = step.entries[j].text;
                  if (nextText.trim() === '') {
                    runBodyLines.push({ lineNo: step.entries[j].lineNo, text: '' });
                    continue;
                  }
                  const nextIndent = nextText.match(/^(\s*)/)[1].length;
                  if (nextIndent <= runIndent) {
                    idx = j - 1;
                    break;
                  }
                  runBodyLines.push({ lineNo: step.entries[j].lineNo, text: nextText });
                  if (j === step.entries.length - 1) idx = j;
                }
              } else if (inlineRest) {
                runBodyLines.push({ lineNo, text: inlineRest });
              }
            }
          }

          if (runBodyLines.length === 0) continue;

          for (const rl of runBodyLines) {
            if (UNTRUSTED_EXPR_RE.test(rl.text)) {
              injectionViolations.push(`${relWf}:${rl.lineNo} [${job.name} / ${stepName}]`);
            }
          }

          const nonWindowsOnlyIf =
            /\b(?:matrix\.vsce_target\s*==\s*'(?:linux|darwin)-|matrix\.os\s*==\s*'(?:ubuntu|macos)-|runner\.os\s*!=\s*'Windows'|runner\.os\s*==\s*'(?:Linux|macOS)')/i.test(
              stepIf,
            );
          if (isWindowsCapable && !nonWindowsOnlyIf && stepShell !== 'bash') {
            const joinedRun = runBodyLines
              .map((rl) => rl.text)
              .filter((line) => !/^\s*#/.test(line))
              .join('\n');
            for (const rule of POSIX_IN_RUN_RULES) {
              if (rule.re.test(joinedRun)) {
                windowsShellViolations.push(
                  `${relWf}:${runStartLine} [${job.name} / ${stepName}]: ${rule.label} without "shell: bash"`,
                );
                break;
              }
            }
          }

          if (isMacosCapable) {
            const joinedMacRun = runBodyLines
              .map((rl) => rl.text)
              .filter((line) => !/^\s*#/.test(line))
              .join('\n');
            if (/(?:^|[\s;&|])set\s+-[a-zA-Z]*u\b/.test(joinedMacRun)) {
              const emptyArrayRe = /\b([A-Za-z_][A-Za-z0-9_]*)=\(\s*\)/g;
              let arrMatch;
              while ((arrMatch = emptyArrayRe.exec(joinedMacRun)) !== null) {
                const arrName = arrMatch[1];
                const bareExpandRe = new RegExp(`\\$\\{${arrName}\\[@\\]\\}`);
                if (bareExpandRe.test(joinedMacRun)) {
                  macosBash32Violations.push(
                    `${relWf}:${runStartLine} [${job.name} / ${stepName}]: empty array ${arrName}=() expanded via "\${${arrName}[@]}" under set -u crashes macOS Bash 3.2`,
                  );
                }
              }
            }
          }
        }
      }
    }

    assert.deepEqual(shaPinViolations, [], `Unpinned GitHub Actions uses: found: ${shaPinViolations.join(', ')}`);
    assert.deepEqual(retiredRunnerViolations, [], `Retired GitHub runner labels found: ${retiredRunnerViolations.join(', ')}`);
    assert.deepEqual(
      windowsShellViolations,
      [],
      `Windows-capable workflow steps using POSIX syntax without "shell: bash": ${windowsShellViolations.join(' | ')}`,
    );
    assert.deepEqual(
      macosBash32Violations,
      [],
      `macOS Bash 3.2 empty-array set -u violations: ${macosBash32Violations.join(' | ')}`,
    );
    assert.deepEqual(
      injectionViolations,
      [],
      `Untrusted GitHub expression interpolated in workflow run: block: ${injectionViolations.join(', ')}`,
    );

    // 1c. Decoupled Release (GitHub Release + SLSA Provenance + CLI Archives) & Publish Marketplaces (VS Code + Open VSX) workflow contract
    const ciWfRaw = fs.readFileSync(path.join(workflowsDir, 'ci.yml'), 'utf8');
    const releaseWfPath = path.join(workflowsDir, 'release-vsix.yml');
    const releaseWfRaw = fs.readFileSync(releaseWfPath, 'utf8');
    const buildLocalRaw = fs.readFileSync(path.join(repoRoot, 'scripts', 'build-local.mjs'), 'utf8');

    assert.equal(
      /npx\s+--yes\b/.test(releaseWfRaw),
      false,
      'release-vsix.yml must NEVER invoke live `npx --yes` downloads (use lockfile-pinned `npx --no-install`)',
    );
    assert.equal(
      /'--yes'|"--yes"|npx\s+--yes\b/.test(buildLocalRaw),
      false,
      'scripts/build-local.mjs must NEVER invoke live `npx --yes` downloads (use `--no-install`)',
    );
    assert.ok(
      buildLocalRaw.includes("'--no-install'") &&
        buildLocalRaw.includes("'--locked'") &&
        buildLocalRaw.includes('rmSync(binDir'),
      'scripts/build-local.mjs must use --locked cargo builds, clean extension/bin before staging, and package with --no-install vsce',
    );

    const releaseTopPermissions = releaseWfRaw.slice(0, releaseWfRaw.indexOf('\njobs:'));
    assert.equal(
      /\bid-token:\s*write\b|\battestations:\s*write\b/.test(releaseTopPermissions),
      false,
      'release-vsix.yml must NOT grant id-token: write or attestations: write at workflow top level',
    );

    const validateTagSection = releaseWfRaw.slice(
      releaseWfRaw.indexOf('  validate-tag:'),
      releaseWfRaw.indexOf('  build-platform-vsix:'),
    );
    assert.ok(
      validateTagSection.includes('core/Cargo.lock'),
      'release-vsix.yml validate-tag must verify core/Cargo.lock matches package.json & core/Cargo.toml',
    );
    assert.ok(
      validateTagSection.includes('cmp -s CHANGELOG.md extension/CHANGELOG.md'),
      'release-vsix.yml validate-tag must verify Dual-Changelog parity before build',
    );
    assert.ok(
      validateTagSection.includes('node scripts/extract-release-notes.mjs') &&
        validateTagSection.includes('--out "${TMP_NOTES}"') &&
        /\[ !\s*-s "\$\{TMP_NOTES\}" \]/.test(validateTagSection),
      'release-vsix.yml validate-tag must verify non-empty extracted CHANGELOG.md release notes via --out and [ ! -s "${TMP_NOTES}" ]',
    );
    // Runtime PPV contract check: extract-release-notes.mjs --out leaves no file for a missing version and writes non-empty notes for an existing version
    const tmpMissingNotes = path.join(os.tmpdir(), `ag-missing-notes-${process.pid}-${Date.now()}.md`);
    const tmpPresentNotes = path.join(os.tmpdir(), `ag-present-notes-${process.pid}-${Date.now()}.md`);
    try {
      fs.writeFileSync(tmpMissingNotes, 'stale', 'utf8');
      const missingRes = spawnSync(
        process.execPath,
        [
          path.join(repoRoot, 'scripts', 'extract-release-notes.mjs'),
          '99.99.99',
          '--changelog',
          path.join(repoRoot, 'CHANGELOG.md'),
          '--out',
          tmpMissingNotes,
        ],
        { encoding: 'utf8' },
      );
      assert.equal(missingRes.status, 0, 'extract-release-notes.mjs should exit 0 on missing section');
      assert.equal(
        fs.existsSync(tmpMissingNotes),
        false,
        'extract-release-notes.mjs --out must delete/omit output file when changelog section is missing',
      );

      const presentRes = spawnSync(
        process.execPath,
        [
          path.join(repoRoot, 'scripts', 'extract-release-notes.mjs'),
          '1.1.0',
          '--changelog',
          path.join(repoRoot, 'CHANGELOG.md'),
          '--out',
          tmpPresentNotes,
        ],
        { encoding: 'utf8' },
      );
      assert.equal(presentRes.status, 0, 'extract-release-notes.mjs should exit 0 for existing section 1.1.0');
      assert.ok(
        fs.existsSync(tmpPresentNotes) && fs.statSync(tmpPresentNotes).size > 0,
        'extract-release-notes.mjs --out must write non-empty file for existing version 1.1.0',
      );
    } finally {
      fs.rmSync(tmpMissingNotes, { force: true });
      fs.rmSync(tmpPresentNotes, { force: true });
    }
    assert.ok(
      !releaseWfRaw.includes('VSCE_PAT') && !releaseWfRaw.includes('OVSX_PAT'),
      'release-vsix.yml must stay decoupled from marketplace secrets (VSCE_PAT/OVSX_PAT belong only in publish-marketplaces.yml)',
    );
    assert.ok(
      !/\b(?:verify-pat|publish)\b[^\r\n]*(?:--pat\b|\s-p\b)/.test(releaseWfRaw),
      'release-vsix.yml must never pass PAT tokens via CLI argv',
    );
    const buildPlatformSection = releaseWfRaw.slice(
      releaseWfRaw.indexOf('  build-platform-vsix:'),
      releaseWfRaw.indexOf('  build-macos-vsix:'),
    );
    const buildMacSection = releaseWfRaw.slice(
      releaseWfRaw.indexOf('  build-macos-vsix:'),
      releaseWfRaw.indexOf('  build-universal-vsix:'),
    );
    const buildUniversalSection = releaseWfRaw.slice(
      releaseWfRaw.indexOf('  build-universal-vsix:'),
      releaseWfRaw.indexOf('  github-release:'),
    );
    const githubReleaseSection = releaseWfRaw.slice(releaseWfRaw.indexOf('  github-release:'));
    assert.ok(
      buildPlatformSection.includes('needs: validate-tag') &&
        buildPlatformSection.includes('rm -rf extension/bin') &&
        buildPlatformSection.includes('npx --no-install vsce "${VSCE_ARGS[@]}"'),
      'build-platform-vsix must depend on validate-tag, clean extension/bin before staging, and package with npx --no-install vsce',
    );
    assert.ok(
      buildMacSection.includes('needs: validate-tag') &&
        buildMacSection.includes('rm -rf extension/bin') &&
        buildMacSection.includes('npx --no-install vsce "${VSCE_ARGS[@]}"'),
      'build-macos-vsix must depend on validate-tag, clean extension/bin before staging, and package with npx --no-install vsce',
    );
    assert.ok(
      buildUniversalSection.includes('rm -rf extension/bin') &&
        buildUniversalSection.includes('npx --no-install vsce "${VSCE_ARGS[@]}"'),
      'build-universal-vsix must clean extension/bin before assembling universal targets and package with npx --no-install vsce',
    );
    assert.ok(
      githubReleaseSection.includes('id-token: write') &&
        githubReleaseSection.includes('attestations: write') &&
        /uses:\s*actions\/attest-build-provenance@[0-9a-f]{40}\b/.test(githubReleaseSection),
      'github-release must scope id-token/attestations write permissions and invoke SHA-pinned actions/attest-build-provenance',
    );
    assert.ok(
      githubReleaseSection.includes('ag-switcher-cli-${target}-${RELEASE_VER}.zip') &&
        githubReleaseSection.includes('ag-switcher-cli-${target}-${RELEASE_VER}.tar.gz') &&
        githubReleaseSection.includes('sha256sum *.vsix ag-switcher-cli-*'),
      'github-release must package 6 standalone CLI archives (.zip/.tar.gz) and include them in SHA256SUMS.txt',
    );

    // Every cargo clippy / test / build command in CI & release workflows must enforce --locked
    for (const [wfName, wfText] of [
      ['ci.yml', ciWfRaw],
      ['release-vsix.yml', releaseWfRaw],
    ]) {
      const unlockedCargoMatches = [];
      for (const line of wfText.split(/\r?\n/)) {
        const code = line.replace(/#.*$/, '');
        if (/^\s*(?:-\s*)?name\s*:/.test(code)) continue;
        if (/\bcargo\s+(?:clippy|test|build)\b/.test(code) && !/\bcargo\s+(?:clippy|test|build)\b[^\r\n]*--locked\b/.test(code)) {
          unlockedCargoMatches.push(code.trim());
        }
      }
      assert.deepEqual(
        unlockedCargoMatches,
        [],
        `${wfName} contains cargo clippy/test/build command without --locked: ${unlockedCargoMatches.join(' | ')}`,
      );
    }

    // 1d. Rust core footprint, toolchain, cargo-deny policy, Dependabot cooldown & release.mjs Cargo.lock sync
    const cargoTomlRaw = fs.readFileSync(path.join(repoRoot, 'core', 'Cargo.toml'), 'utf8');
    const releaseProfileSection = cargoTomlRaw.slice(cargoTomlRaw.indexOf('[profile.release]'));
    assert.ok(
      /^\s*panic\s*=\s*"abort"/m.test(releaseProfileSection),
      'core/Cargo.toml [profile.release] must set panic = "abort"',
    );
    assert.ok(
      /^\s*sysinfo\s*=\s*\{[^}\n]*default-features\s*=\s*false[^}\n]*features\s*=\s*\["system"\]/m.test(cargoTomlRaw),
      'core/Cargo.toml must trim sysinfo to default-features = false, features = ["system"]',
    );
    assert.ok(
      /^\s*tokio\s*=\s*\{[^}\n]*"rt"/.test(cargoTomlRaw.match(/^\s*tokio\s*=.*$/m)?.[0] || '') &&
        !cargoTomlRaw.includes('rt-multi-thread'),
      'core/Cargo.toml must use tokio "rt" (current_thread) instead of "rt-multi-thread"',
    );
    const coreMainRaw = fs.readFileSync(path.join(repoRoot, 'core', 'src', 'main.rs'), 'utf8');
    assert.ok(
      coreMainRaw.includes('Builder::new_current_thread()') && !coreMainRaw.includes('new_multi_thread'),
      'core/src/main.rs must configure tokio::runtime::Builder::new_current_thread()',
    );

    const rustToolchainPath = path.join(repoRoot, 'rust-toolchain.toml');
    assert.ok(existsExactCase(rustToolchainPath), 'rust-toolchain.toml must exist at repo root');
    const rustToolchainRaw = fs.readFileSync(rustToolchainPath, 'utf8');
    assert.ok(
      rustToolchainRaw.includes('channel = "stable"') &&
        rustToolchainRaw.includes('"rustfmt"') &&
        rustToolchainRaw.includes('"clippy"'),
      'rust-toolchain.toml must declare channel = "stable" with rustfmt and clippy components',
    );

    const dependabotPath = path.join(repoRoot, '.github', 'dependabot.yml');
    assert.ok(existsExactCase(dependabotPath), '.github/dependabot.yml must exist');
    const dependabotRaw = fs.readFileSync(dependabotPath, 'utf8');

    const parseDependabotYaml = (raw) => {
      const stripInlineComment = (str) => {
        let inSingle = false;
        let inDouble = false;
        let escaped = false;
        for (let i = 0; i < str.length; i++) {
          const ch = str[i];
          if (inDouble) {
            if (escaped) {
              escaped = false;
            } else if (ch === '\\') {
              escaped = true;
            } else if (ch === '"') {
              inDouble = false;
            }
            continue;
          }
          if (ch === "'") {
            inSingle = !inSingle;
          } else if (ch === '"' && !inSingle) {
            inDouble = true;
          } else if (ch === '#' && !inSingle && (i === 0 || /\s/.test(str[i - 1]))) {
            return str.slice(0, i).trimEnd();
          }
        }
        return str.trimEnd();
      };

      const parseScalar = (rawVal, lineNo) => {
        const val = rawVal.trim();
        if (val.length === 0) {
          throw new Error(`.github/dependabot.yml:${lineNo}: unexpected empty scalar value`);
        }
        if (val.startsWith('[')) {
          if (!val.endsWith(']')) {
            throw new Error(`.github/dependabot.yml:${lineNo}: unclosed YAML flow sequence: ${val}`);
          }
          const inner = val.slice(1, -1).trim();
          if (inner.length === 0) return [];
          const items = [];
          let cur = '';
          let inSingle = false;
          let inDouble = false;
          let escaped = false;
          for (let i = 0; i < inner.length; i++) {
            const ch = inner[i];
            if (inDouble) {
              cur += ch;
              if (escaped) {
                escaped = false;
              } else if (ch === '\\') {
                escaped = true;
              } else if (ch === '"') {
                inDouble = false;
              }
              continue;
            }
            if (ch === "'") {
              inSingle = !inSingle;
              cur += ch;
            } else if (ch === '"' && !inSingle) {
              inDouble = true;
              cur += ch;
            } else if (ch === ',' && !inSingle) {
              items.push(parseScalar(cur, lineNo));
              cur = '';
            } else {
              cur += ch;
            }
          }
          if (inSingle || inDouble) {
            throw new Error(`.github/dependabot.yml:${lineNo}: unterminated quote in flow sequence: ${val}`);
          }
          items.push(parseScalar(cur, lineNo));
          return items;
        }
        if (val.startsWith('"')) {
          if (val.length < 2 || !val.endsWith('"')) {
            throw new Error(`.github/dependabot.yml:${lineNo}: unterminated double-quoted string: ${val}`);
          }
          return JSON.parse(val);
        }
        if (val.startsWith("'")) {
          if (!/^'(?:[^']|'')*'$/.test(val)) {
            throw new Error(`.github/dependabot.yml:${lineNo}: malformed single-quoted string: ${val}`);
          }
          return val.slice(1, -1).replace(/''/g, "'");
        }
        if (/^-?\d+$/.test(val)) {
          return Number.parseInt(val, 10);
        }
        if (val === 'true') return true;
        if (val === 'false') return false;
        return val;
      };

      const parseKeyVal = (text, lineNo) => {
        const match = /^([A-Za-z0-9_-]+)\s*:(?:\s*(.*))?$/.exec(text);
        if (!match) {
          throw new Error(`.github/dependabot.yml:${lineNo}: malformed YAML mapping entry: ${text}`);
        }
        return { key: match[1], rawVal: (match[2] ?? '').trim() };
      };

      const setUniqueKey = (obj, key, val, lineNo) => {
        if (Object.prototype.hasOwnProperty.call(obj, key)) {
          throw new Error(`.github/dependabot.yml:${lineNo}: duplicate YAML key "${key}"`);
        }
        obj[key] = val;
      };

      const doc = {};
      let inUpdates = false;
      let currentUpdate = null;
      let currentSection = null;
      let currentIgnoreItem = null;
      let currentIgnoreListKey = null;

      const lines = raw.split(/\r?\n/);
      for (let idx = 0; idx < lines.length; idx++) {
        const lineNo = idx + 1;
        const original = lines[idx];
        const leadingWs = /^([ \t]*)/.exec(original)[1];
        if (leadingWs.includes('\t')) {
          throw new Error(`.github/dependabot.yml:${lineNo}: tabs are forbidden in YAML indentation`);
        }
        const cleaned = stripInlineComment(original);
        if (cleaned.trim().length === 0) continue;

        const indent = leadingWs.length;
        const trimmed = cleaned.trim();

        if (indent === 0) {
          currentUpdate = null;
          currentSection = null;
          currentIgnoreItem = null;
          currentIgnoreListKey = null;
          const { key, rawVal } = parseKeyVal(trimmed, lineNo);
          if (key === 'updates' && rawVal === '') {
            setUniqueKey(doc, 'updates', [], lineNo);
            inUpdates = true;
          } else {
            inUpdates = false;
            setUniqueKey(doc, key, parseScalar(rawVal, lineNo), lineNo);
          }
          continue;
        }

        if (!inUpdates) {
          throw new Error(`.github/dependabot.yml:${lineNo}: unexpected indented line outside updates: ${trimmed}`);
        }

        if (indent === 2 && trimmed.startsWith('- ')) {
          currentUpdate = {};
          currentSection = null;
          currentIgnoreItem = null;
          currentIgnoreListKey = null;
          doc.updates.push(currentUpdate);
          const { key, rawVal } = parseKeyVal(trimmed.slice(2).trim(), lineNo);
          setUniqueKey(currentUpdate, key, parseScalar(rawVal, lineNo), lineNo);
          continue;
        }

        if (!currentUpdate) {
          throw new Error(`.github/dependabot.yml:${lineNo}: indented entry without parent update item`);
        }

        if (indent === 4) {
          currentSection = null;
          currentIgnoreItem = null;
          currentIgnoreListKey = null;
          const { key, rawVal } = parseKeyVal(trimmed, lineNo);
          if (rawVal === '') {
            if (key === 'labels') {
              const arr = [];
              setUniqueKey(currentUpdate, key, arr, lineNo);
              currentSection = { kind: 'string-list', key, target: arr };
            } else if (key === 'ignore') {
              const arr = [];
              setUniqueKey(currentUpdate, key, arr, lineNo);
              currentSection = { kind: 'ignore-list', key, target: arr };
            } else {
              const obj = {};
              setUniqueKey(currentUpdate, key, obj, lineNo);
              currentSection = { kind: 'map', key, target: obj };
            }
          } else {
            setUniqueKey(currentUpdate, key, parseScalar(rawVal, lineNo), lineNo);
          }
          continue;
        }

        if (indent === 6 && currentSection) {
          currentIgnoreListKey = null;
          if (currentSection.kind === 'map') {
            const { key, rawVal } = parseKeyVal(trimmed, lineNo);
            setUniqueKey(currentSection.target, key, parseScalar(rawVal, lineNo), lineNo);
            continue;
          }
          if (currentSection.kind === 'string-list') {
            if (!trimmed.startsWith('- ')) {
              throw new Error(`.github/dependabot.yml:${lineNo}: expected list item under "${currentSection.key}"`);
            }
            currentSection.target.push(parseScalar(trimmed.slice(2), lineNo));
            continue;
          }
          if (currentSection.kind === 'ignore-list') {
            if (!trimmed.startsWith('- ')) {
              throw new Error(`.github/dependabot.yml:${lineNo}: expected ignore list item starting with "- "`);
            }
            currentIgnoreItem = {};
            currentSection.target.push(currentIgnoreItem);
            const { key, rawVal } = parseKeyVal(trimmed.slice(2).trim(), lineNo);
            if (rawVal === '') {
              const arr = [];
              setUniqueKey(currentIgnoreItem, key, arr, lineNo);
              currentIgnoreListKey = key;
            } else {
              setUniqueKey(currentIgnoreItem, key, parseScalar(rawVal, lineNo), lineNo);
            }
            continue;
          }
        }

        if (indent === 8 && currentSection?.kind === 'ignore-list' && currentIgnoreItem) {
          if (trimmed.startsWith('- ')) {
            if (!currentIgnoreListKey || !Array.isArray(currentIgnoreItem[currentIgnoreListKey])) {
              throw new Error(`.github/dependabot.yml:${lineNo}: unexpected sequence item inside ignore entry`);
            }
            currentIgnoreItem[currentIgnoreListKey].push(parseScalar(trimmed.slice(2), lineNo));
            continue;
          }
          currentIgnoreListKey = null;
          const { key, rawVal } = parseKeyVal(trimmed, lineNo);
          if (rawVal === '') {
            const arr = [];
            setUniqueKey(currentIgnoreItem, key, arr, lineNo);
            currentIgnoreListKey = key;
          } else {
            setUniqueKey(currentIgnoreItem, key, parseScalar(rawVal, lineNo), lineNo);
          }
          continue;
        }

        if (indent === 10 && currentSection?.kind === 'ignore-list' && currentIgnoreItem && currentIgnoreListKey) {
          if (!trimmed.startsWith('- ')) {
            throw new Error(
              `.github/dependabot.yml:${lineNo}: expected sequence item under ignore.${currentIgnoreListKey}`,
            );
          }
          currentIgnoreItem[currentIgnoreListKey].push(parseScalar(trimmed.slice(2), lineNo));
          continue;
        }

        throw new Error(`.github/dependabot.yml:${lineNo}: unexpected YAML indentation (${indent}): ${trimmed}`);
      }
      return doc;
    };

    const validateDependabotDoc = (doc) => {
      assert.equal(doc.version, 2, '.github/dependabot.yml must declare version: 2');
      assert.ok(Array.isArray(doc.updates) && doc.updates.length > 0, '.github/dependabot.yml must declare updates');

      const updatesByEcosystem = new Map();
      const validUpdateTypes = new Set([
        'version-update:semver-major',
        'version-update:semver-minor',
        'version-update:semver-patch',
      ]);
      const validIgnoreKeys = new Set(['dependency-name', 'versions', 'update-types']);
      for (const entry of doc.updates) {
        const eco = entry['package-ecosystem'];
        assert.ok(typeof eco === 'string' && eco.length > 0, '.github/dependabot.yml update entry must set package-ecosystem');
        assert.equal(
          updatesByEcosystem.has(eco),
          false,
          `.github/dependabot.yml must not declare duplicate package-ecosystem "${eco}"`,
        );
        updatesByEcosystem.set(eco, entry);
        assert.equal(
          entry['target-branch'],
          'develop',
          `.github/dependabot.yml (${eco}) must set target-branch: "develop"`,
        );
        assert.equal(
          entry.cooldown?.['default-days'],
          5,
          `.github/dependabot.yml (${eco}) must configure cooldown.default-days: 5`,
        );
        assert.equal(
          entry.schedule?.interval,
          'weekly',
          `.github/dependabot.yml (${eco}) must configure schedule.interval: "weekly"`,
        );
        if (entry.ignore !== undefined) {
          assert.ok(Array.isArray(entry.ignore), `.github/dependabot.yml (${eco}) ignore must be a list`);
          for (const rule of entry.ignore) {
            for (const ruleKey of Object.keys(rule)) {
              assert.ok(
                validIgnoreKeys.has(ruleKey),
                `.github/dependabot.yml (${eco}) ignore rule contains unsupported key "${ruleKey}"`,
              );
            }
            assert.ok(
              typeof rule['dependency-name'] === 'string' && rule['dependency-name'].length > 0,
              `.github/dependabot.yml (${eco}) ignore rule must specify dependency-name`,
            );
            const hasVersions = rule.versions !== undefined;
            const hasUpdateTypes = rule['update-types'] !== undefined;
            assert.ok(
              hasVersions || hasUpdateTypes,
              `.github/dependabot.yml (${eco}) ignore rule for "${rule['dependency-name']}" must specify versions or update-types`,
            );
            if (hasVersions) {
              assert.ok(
                Array.isArray(rule.versions) && rule.versions.length > 0,
                `.github/dependabot.yml (${eco}) ignore rule for "${rule['dependency-name']}" must declare versions as a non-empty list`,
              );
              for (const ver of rule.versions) {
                assert.ok(
                  typeof ver === 'string' && ver.trim().length > 0,
                  `.github/dependabot.yml (${eco}) ignore rule for "${rule['dependency-name']}" must use non-empty string versions`,
                );
              }
            }
            if (hasUpdateTypes) {
              assert.ok(
                Array.isArray(rule['update-types']) && rule['update-types'].length > 0,
                `.github/dependabot.yml (${eco}) ignore rule for "${rule['dependency-name']}" must declare update-types as a non-empty list`,
              );
              for (const ut of rule['update-types']) {
                assert.ok(
                  validUpdateTypes.has(ut),
                  `.github/dependabot.yml (${eco}) ignore rule for "${rule['dependency-name']}" uses unsupported update-type "${ut}"`,
                );
              }
            }
          }
        }
      }
      return updatesByEcosystem;
    };

    // Negative parser & schema contract checks (ensure malformed YAML or ignore rules cannot pass silently)
    assert.throws(
      () => parseDependabotYaml('version: 2\nupdates:\n\t- package-ecosystem: "npm"\n'),
      /tabs are forbidden/,
      'Dependabot YAML parser must reject tab indentation',
    );
    assert.throws(
      () =>
        parseDependabotYaml(
          'version: 2\nupdates:\n  - package-ecosystem: "cargo"\n    ignore:\n      - dependency-name: "hkdf"\n        versions: [">= 0.13.0"\n',
        ),
      /unclosed YAML flow sequence/,
      'Dependabot YAML parser must reject unclosed flow sequences',
    );
    assert.throws(
      () =>
        parseDependabotYaml(
          'version: 2\nupdates:\n  - package-ecosystem: "npm"\n    target-branch: "develop"\n    target-branch: "main"\n',
        ),
      /duplicate YAML key/,
      'Dependabot YAML parser must reject duplicate keys',
    );
    assert.throws(
      () =>
        parseDependabotYaml(
          "version: 2\nupdates:\n  - package-ecosystem: 'npm'\n    ignore:\n      - dependency-name: 'typescript'\n        versions: ['a' 'b']\n",
        ),
      /malformed single-quoted string/,
      'Dependabot YAML parser must reject missing comma in single-quoted flow sequence',
    );
    const makeSingleUpdateYaml = (ignoreLines) =>
      [
        'version: 2',
        'updates:',
        '  - package-ecosystem: "npm"',
        '    directory: "/extension"',
        '    target-branch: "develop"',
        '    schedule:',
        '      interval: "weekly"',
        '    cooldown:',
        '      default-days: 5',
        '    ignore:',
        ...ignoreLines,
      ].join('\n');
    assert.throws(
      () =>
        validateDependabotDoc(
          parseDependabotYaml(
            makeSingleUpdateYaml([
              '      - dependency-name: "@types/node"',
              '        update-types: ["version-update:semver-major"]',
              '        versions: ">= 23.0.0"',
            ]),
          ),
        ),
      /must declare versions as a non-empty list/,
      'Dependabot schema validator must reject scalar versions paired with valid update-types',
    );
    assert.throws(
      () =>
        validateDependabotDoc(
          parseDependabotYaml(
            makeSingleUpdateYaml([
              '      - dependency-name: "@vscode/test-electron"',
              '        versions: [">= 4.0.0"]',
              '        update-types: "bogus"',
            ]),
          ),
        ),
      /must declare update-types as a non-empty list/,
      'Dependabot schema validator must reject scalar update-types paired with valid versions',
    );
    assert.throws(
      () =>
        validateDependabotDoc(
          parseDependabotYaml(
            makeSingleUpdateYaml([
              '      - dependency-name: "@types/node"',
              '        update-types: ["version-update:semver-major"]',
              '        versions: []',
            ]),
          ),
        ),
      /must declare versions as a non-empty list/,
      'Dependabot schema validator must reject empty versions list paired with valid update-types',
    );

    const dependabotDoc = parseDependabotYaml(dependabotRaw);
    assert.ok(
      Array.isArray(dependabotDoc.updates) && dependabotDoc.updates.length >= 3,
      '.github/dependabot.yml must configure updates for cargo, npm, and github-actions',
    );
    const updatesByEcosystem = validateDependabotDoc(dependabotDoc);

    const cargoUpdate = updatesByEcosystem.get('cargo');
    const npmUpdate = updatesByEcosystem.get('npm');
    const actionsUpdate = updatesByEcosystem.get('github-actions');
    assert.ok(cargoUpdate && cargoUpdate.directory === '/core', '.github/dependabot.yml must configure cargo at /core');
    assert.ok(npmUpdate && npmUpdate.directory === '/extension', '.github/dependabot.yml must configure npm at /extension');
    assert.ok(
      actionsUpdate && actionsUpdate.directory === '/',
      '.github/dependabot.yml must configure github-actions at /',
    );

    const findIgnoreRule = (updateEntry, depName) =>
      (updateEntry.ignore || []).find((rule) => rule['dependency-name'] === depName);

    const hkdfIgnore = findIgnoreRule(cargoUpdate, 'hkdf');
    assert.ok(
      hkdfIgnore && Array.isArray(hkdfIgnore.versions) && hkdfIgnore.versions.includes('>= 0.13.0'),
      '.github/dependabot.yml (cargo) must ignore hkdf versions >= 0.13.0 (RustCrypto digest 0.11 incompatibility)',
    );
    const sha2Ignore = findIgnoreRule(cargoUpdate, 'sha2');
    assert.ok(
      sha2Ignore && Array.isArray(sha2Ignore.versions) && sha2Ignore.versions.includes('>= 0.11.0'),
      '.github/dependabot.yml (cargo) must ignore sha2 versions >= 0.11.0 (RustCrypto digest 0.11 incompatibility)',
    );

    const typesNodeIgnore = findIgnoreRule(npmUpdate, '@types/node');
    assert.ok(
      typesNodeIgnore &&
        ((Array.isArray(typesNodeIgnore['update-types']) &&
          typesNodeIgnore['update-types'].includes('version-update:semver-major')) ||
          (Array.isArray(typesNodeIgnore.versions) && typesNodeIgnore.versions.includes('>= 23.0.0'))),
      '.github/dependabot.yml (npm) must ignore @types/node major updates (semver-major or >= 23.0.0) to match Node 22 runtime',
    );
    const testElectronIgnore = findIgnoreRule(npmUpdate, '@vscode/test-electron');
    assert.ok(
      testElectronIgnore && Array.isArray(testElectronIgnore.versions) && testElectronIgnore.versions.includes('>= 4.0.0'),
      '.github/dependabot.yml (npm) must ignore @vscode/test-electron versions >= 4.0.0 (requires Node >= 24.5)',
    );
    const typescriptIgnore = findIgnoreRule(npmUpdate, 'typescript');
    assert.ok(
      typescriptIgnore && Array.isArray(typescriptIgnore.versions) && typescriptIgnore.versions.includes('>= 6.0.0'),
      '.github/dependabot.yml (npm) must ignore typescript versions >= 6.0.0 (TypeScript 6.x/7.x default types migration)',
    );

    const denyTomlPath = path.join(repoRoot, 'core', 'deny.toml');
    assert.ok(existsExactCase(denyTomlPath), 'core/deny.toml must exist');
    const denyTomlRaw = fs.readFileSync(denyTomlPath, 'utf8');
    for (const expectedDenyRule of [
      'wildcards = "deny"',
      'unknown-registry = "deny"',
      'unknown-git = "deny"',
      '"https://github.com/rust-lang/crates.io-index"',
      '"MIT"',
      '"Apache-2.0"',
      '"CDLA-Permissive-2.0"',
    ]) {
      assert.ok(denyTomlRaw.includes(expectedDenyRule), `core/deny.toml must contain ${expectedDenyRule}`);
    }
    const cargoLockRaw = fs.readFileSync(path.join(repoRoot, 'core', 'Cargo.lock'), 'utf8');
    const nonCratesIoSources = cargoLockRaw
      .split(/\r?\n/)
      .map((l) => l.trim())
      .filter((l) => l.startsWith('source = ') && l !== 'source = "registry+https://github.com/rust-lang/crates.io-index"');
    assert.deepEqual(
      nonCratesIoSources,
      [],
      `core/Cargo.lock must contain strictly crates.io sources (found: ${nonCratesIoSources.join(', ')})`,
    );

    const { syncCargoLockPackageVersion } = await import(
      pathToFileURL(path.join(repoRoot, 'scripts', 'release.mjs')).href
    );
    const sampleLockLf = [
      'version = 4',
      '',
      '[[package]]',
      'name = "aes-gcm"',
      'version = "0.10.3"',
      '',
      '[[package]]',
      'name = "ag-switcher-core"',
      'version = "1.1.0"',
      'dependencies = ["serde"]',
      '',
      '[[package]]',
      'name = "serde"',
      'version = "1.0.230"',
      '',
    ].join('\n');
    const syncedLf = syncCargoLockPackageVersion(sampleLockLf, 'ag-switcher-core', '1.2.3-beta.1');
    assert.ok(syncedLf.includes('name = "ag-switcher-core"\nversion = "1.2.3-beta.1"\n'));
    assert.ok(syncedLf.includes('name = "aes-gcm"\nversion = "0.10.3"\n'), 'Other package versions must stay untouched');
    assert.ok(syncedLf.includes('name = "serde"\nversion = "1.0.230"\n'), 'Following package versions must stay untouched');
    assert.equal(syncedLf.includes('\r\n'), false, 'LF Cargo.lock must preserve LF line endings');

    const sampleLockCrlf = sampleLockLf.replace(/\n/g, '\r\n');
    const syncedCrlf = syncCargoLockPackageVersion(sampleLockCrlf, 'ag-switcher-core', '2.0.0');
    assert.ok(syncedCrlf.includes('name = "ag-switcher-core"\r\nversion = "2.0.0"\r\n'));

    assert.throws(
      () => syncCargoLockPackageVersion(sampleLockLf, 'missing-crate', '1.2.0'),
      /Expected exactly 1/,
      'syncCargoLockPackageVersion must throw when target crate is missing',
    );
    assert.throws(
      () => syncCargoLockPackageVersion(`${sampleLockLf}\n[[package]]\nname = "ag-switcher-core"\nversion = "1.1.0"\n`, 'ag-switcher-core', '1.2.0'),
      /Expected exactly 1/,
      'syncCargoLockPackageVersion must throw when target crate appears twice',
    );
    assert.throws(
      () => syncCargoLockPackageVersion(sampleLockLf, 'ag-switcher-core', 'not-a-semver'),
      /Invalid SemVer/,
      'syncCargoLockPackageVersion must reject invalid SemVer strings',
    );

    const realSynced = syncCargoLockPackageVersion(cargoLockRaw, 'ag-switcher-core', '9.9.9-rc.1');
    const origLines = cargoLockRaw.split(/\r?\n/);
    const nextLines = realSynced.split(/\r?\n/);
    assert.equal(nextLines.length, origLines.length, 'Real Cargo.lock sync must not add or drop lines');
    const changedIndices = origLines.map((l, idx) => (l !== nextLines[idx] ? idx : -1)).filter((idx) => idx >= 0);
    assert.equal(changedIndices.length, 1, 'Real Cargo.lock sync must change strictly 1 version line');
    assert.equal(nextLines[changedIndices[0]].trim(), 'version = "9.9.9-rc.1"');

    const publishWfPath = path.join(workflowsDir, 'publish-marketplaces.yml');
    assert.ok(existsExactCase(publishWfPath), 'publish-marketplaces.yml workflow must exist');
    const publishWfRaw = fs.readFileSync(publishWfPath, 'utf8');
    assert.equal(
      /npx\s+--yes\b/.test(publishWfRaw),
      false,
      'publish-marketplaces.yml must NEVER invoke live `npx --yes` downloads (use lockfile-pinned `npx --prefix extension --no-install`)',
    );
    assert.ok(
      publishWfRaw.includes('workflow_run:') && publishWfRaw.includes('Build & Release Multi-OS VSIX'),
      'publish-marketplaces.yml must trigger automatically via workflow_run after Build & Release Multi-OS VSIX',
    );
    assert.ok(
      publishWfRaw.includes('github.event.workflow_run.head_repository.full_name == github.repository') &&
        publishWfRaw.includes("github.event.workflow_run.event == 'push'"),
      'publish-marketplaces.yml must guard workflow_run against fork spoofing and non-push dry-runs',
    );
    assert.ok(
      publishWfRaw.includes('publish_vscode:') && publishWfRaw.includes('publish_openvsx:'),
      'publish-marketplaces.yml workflow_dispatch must expose independent publish_vscode and publish_openvsx toggles',
    );
    assert.ok(
      !/\b(?:verify-pat|publish)\b[^\r\n]*(?:--pat\b|\s-p\b)/.test(publishWfRaw),
      'publish-marketplaces.yml verify-pat and publish must pass tokens strictly via env vars, never CLI argv',
    );
    const publishVscodeSection = publishWfRaw.slice(
      publishWfRaw.indexOf('  publish-vscode:'),
      publishWfRaw.indexOf('  publish-openvsx:'),
    );
    const publishOvsxSection = publishWfRaw.slice(publishWfRaw.indexOf('  publish-openvsx:'));
    for (const [jobName, section] of [
      ['publish-vscode', publishVscodeSection],
      ['publish-openvsx', publishOvsxSection],
    ]) {
      assert.ok(
        section.includes('ref: ${{ github.sha }}') &&
          !section.includes('ref: ${{ needs.resolve-release.outputs.tag }}'),
        `${jobName} must checkout the immutable workflow commit (\${{ github.sha }}) for lockfile-pinned CLIs so historical tags without devDependencies vsce/ovsx can also be republished`,
      );
      const installStepMatch =
        /- name: Install lockfile-pinned Marketplace CLIs[\s\S]*?(?=\n      - name:|$)/.exec(section);
      assert.ok(
        installStepMatch &&
          installStepMatch[0].includes('working-directory: extension') &&
          installStepMatch[0].includes('npm ci --ignore-scripts'),
        `${jobName} must install lockfile-pinned CLIs in extension via npm ci --ignore-scripts`,
      );
      assert.equal(
        /VSCE_PAT|OVSX_PAT/.test(installStepMatch[0]),
        false,
        `${jobName} npm ci step must NOT expose VSCE_PAT or OVSX_PAT in env:`,
      );
    }
    assert.ok(
      publishVscodeSection.includes('sha256sum -c SHA256SUMS.txt --ignore-missing') &&
        publishOvsxSection.includes('sha256sum -c SHA256SUMS.txt --ignore-missing') &&
        publishVscodeSection.includes('release-assets/SHA256SUMS.txt') &&
        publishOvsxSection.includes('release-assets/SHA256SUMS.txt'),
      'both publish-vscode and publish-openvsx jobs must verify SHA256SUMS.txt (--ignore-missing for CLI archives) and confirm every selected VSIX is checksummed',
    );
    assert.ok(
      publishVscodeSection.includes(
        'npx --prefix extension --no-install vsce publish --no-dependencies --skip-duplicate --packagePath "${VSIXS[@]}"',
      ) &&
        !publishVscodeSection.includes('publish --no-dependencies --skip-duplicate --pre-release') &&
        publishVscodeSection.includes('if [[ "${RELEASE_TAG}" == *-* ]]; then'),
      'publish-vscode must invoke lockfile-pinned vsce with --skip-duplicate without forwarding mutable GitHub isPrerelease as --pre-release and must reject hyphenated SemVer tags cleanly',
    );
    assert.ok(
      publishOvsxSection.includes('for vsix in "${VSIXS[@]}"; do') &&
        publishOvsxSection.includes(
          'npx --prefix extension --no-install ovsx publish --skip-duplicate --packagePath "${vsix}"',
        ) &&
        !publishOvsxSection.includes('ovsx publish --skip-duplicate --packagePath "${VSIXS[@]}"') &&
        !publishOvsxSection.includes('"${OVSX_CLI}" publish --skip-duplicate --packagePath "${VSIXS[@]}"'),
      'publish-openvsx must publish each target VSIX sequentially via lockfile-pinned ovsx to avoid Promise.allSettled upload races',
    );
    assert.ok(
      publishOvsxSection.includes('gsub("[\\r\\n]+"; " ")'),
      'publish-openvsx must sanitize newlines from external Open VSX bannerMessage before emitting ::warning::',
    );
    assert.ok(
      publishVscodeSection.includes('\\((401|403)\\)') &&
        publishOvsxSection.includes('\\((401|403)\\)') &&
        !/grep -Eiq '(?:[^']*\|)?401\|403/.test(publishVscodeSection) &&
        !/grep -Eiq '(?:[^']*\|)?401\|403/.test(publishOvsxSection) &&
        !/grep -Eiq '[^']*409/.test(publishOvsxSection),
      'publish retry fail-fast patterns must anchor HTTP 401/403 status codes and never fail-fast on bare 409',
    );

    // 2. .agents/ pure-Markdown supply-chain & skill-routing hygiene
    const agentsDir = path.join(repoRoot, '.agents');
    assert.ok(fs.existsSync(agentsDir), '.agents directory must exist');
    const allAgentFiles = walkFiles(agentsDir, () => true);
    const nonMdAgentFiles = allAgentFiles
      .filter((f) => !f.endsWith('.md'))
      .map((f) => path.relative(repoRoot, f).replace(/\\/g, '/'));
    assert.deepEqual(nonMdAgentFiles, [], `Non-Markdown files forbidden under .agents/: ${nonMdAgentFiles.join(', ')}`);

    const skillsDir = path.join(agentsDir, 'skills');
    const skillDirs = fs
      .readdirSync(skillsDir, { withFileTypes: true })
      .filter((d) => d.isDirectory())
      .map((d) => d.name);
    assert.ok(
      skillDirs.length >= 1 && skillDirs.length <= 8,
      `Expected 1..8 local skills, found ${skillDirs.length}: ${skillDirs.join(', ')}`,
    );

    const {
      PURE_DOCS_PATH_PATTERN,
      areAllPathsPureDocsOrGovernance,
      extractMarkdownLinkTargets,
      isGitHubApiPayloadPureDocs,
      isPureDocsOrGovernancePath,
      stripMarkdownCodeBlocksAndSpans,
      verifyDocsFastGate,
    } = await import(pathToFileURL(path.join(repoRoot, 'scripts', 'verify-docs-fast-gate.mjs')).href);

    const skillSizeViolations = [];
    const brokenAgentLinks = [];
    const uriSchemeRe = /^[a-zA-Z][a-zA-Z0-9+.-]*:/;

    for (const skillName of skillDirs) {
      const skillMd = path.join(skillsDir, skillName, 'SKILL.md');
      assert.ok(existsExactCase(skillMd), `Missing SKILL.md for skill '${skillName}'`);
      const lineCount = fs.readFileSync(skillMd, 'utf8').split(/\r?\n/).length;
      if (lineCount > 150) {
        skillSizeViolations.push(`${skillName}/SKILL.md (${lineCount} lines > 150 cap)`);
      }
    }

    const markdownFilesToAudit = [
      ...allAgentFiles,
      ...walkFiles(path.join(repoRoot, 'docs'), (f) => f.endsWith('.md')),
      ...walkFiles(path.join(repoRoot, '.github', 'ISSUE_TEMPLATE'), (f) => f.endsWith('.md')),
      path.join(repoRoot, 'README.md'),
      path.join(extDir, 'README.md'),
      path.join(repoRoot, 'CHANGELOG.md'),
      path.join(extDir, 'CHANGELOG.md'),
      path.join(repoRoot, 'CONTRIBUTING.md'),
      path.join(repoRoot, 'SECURITY.md'),
      path.join(repoRoot, 'AGENTS.md'),
      path.join(repoRoot, '.github', 'PULL_REQUEST_TEMPLATE.md'),
    ].filter((f) => fs.existsSync(f));

    for (const mdFile of markdownFilesToAudit) {
      const cleanContent = stripMarkdownCodeBlocksAndSpans(fs.readFileSync(mdFile, 'utf8'));
      for (const extractedTarget of extractMarkdownLinkTargets(cleanContent)) {
        const rawTarget = extractedTarget.split('?')[0];
        if (!rawTarget || rawTarget.startsWith('#') || uriSchemeRe.test(rawTarget)) {
          continue;
        }
        const target = rawTarget.startsWith('/')
          ? path.resolve(repoRoot, `.${rawTarget}`)
          : path.resolve(path.dirname(mdFile), rawTarget);
        if (rawTarget.includes('\\') || !existsExactCase(target)) {
          brokenAgentLinks.push(`${path.relative(repoRoot, mdFile).replace(/\\/g, '/')} -> ${rawTarget}`);
        }
      }
    }

    assert.deepEqual(skillSizeViolations, [], `SKILL.md line cap violations: ${skillSizeViolations.join(', ')}`);
    assert.deepEqual(
      brokenAgentLinks,
      [],
      `Broken or case-mismatched relative links inside .agents/ or docs/: ${brokenAgentLinks.join(', ')}`,
    );

    // 3. Exact case-sensitive disk check for relative imports across extension/src/**/*.ts & scripts/*.mjs
    const importScanFiles = [
      ...walkFiles(path.join(extDir, 'src'), (f) => f.endsWith('.ts')),
      ...walkFiles(path.join(repoRoot, 'scripts'), (f) => f.endsWith('.mjs')),
    ];
    const importPatterns = [
      /(?:^|;)\s*(?:import|export)\b[^;'"]*?\bfrom\s*['"](\.[^'"]+)['"]/gm,
      /(?:^|;)\s*import\s+['"](\.[^'"]+)['"]/gm,
      /\bimport\s*\(\s*['"](\.[^'"]+)['"]\s*\)/g,
      /\brequire\s*\(\s*['"](\.[^'"]+)['"]\s*\)/g,
    ];
    const caseImportViolations = [];

    for (const file of importScanFiles) {
      const stripped = fs
        .readFileSync(file, 'utf8')
        .replace(/\/\*[\s\S]*?\*\//g, '')
        .replace(/^\s*\/\/.*$/gm, '');
      const seenSpecs = new Set();
      for (const re of importPatterns) {
        re.lastIndex = 0;
        let m;
        while ((m = re.exec(stripped)) !== null) {
          const spec = m[1];
          if (seenSpecs.has(spec)) continue;
          seenSpecs.add(spec);

          const base = path.resolve(path.dirname(file), spec);
          const candidates = spec.endsWith('.js')
            ? [base, base.replace(/\.js$/, '.ts'), base.replace(/\.js$/, '.tsx')]
            : [
                base,
                `${base}.ts`,
                `${base}.tsx`,
                `${base}.mts`,
                `${base}.js`,
                `${base}.mjs`,
                `${base}.json`,
                path.join(base, 'index.ts'),
                path.join(base, 'index.js'),
              ];
          if (!candidates.some((cand) => existsExactCase(cand))) {
            caseImportViolations.push(`${path.relative(repoRoot, file).replace(/\\/g, '/')} -> '${spec}'`);
          }
        }
      }
    }
    assert.deepEqual(
      caseImportViolations,
      [],
      `Relative imports failing exact case-sensitive resolution on disk: ${caseImportViolations.join(' | ')}`,
    );

    // 4. CRLF-safe line splitting in scripts/*.mjs (forbid raw .split('\n'))
    const scriptFiles = walkFiles(path.join(repoRoot, 'scripts'), (f) => f.endsWith('.mjs'));
    const crlfSplitViolations = [];
    for (const file of scriptFiles) {
      const stripped = fs
        .readFileSync(file, 'utf8')
        .replace(/\/\*[\s\S]*?\*\//g, '')
        .replace(/^\s*\/\/.*$/gm, '');
      if (/\.split\(\s*['"]\\n['"]\s*\)/.test(stripped)) {
        crlfSplitViolations.push(path.relative(repoRoot, file).replace(/\\/g, '/'));
      }
    }
    assert.deepEqual(
      crlfSplitViolations,
      [],
      `Raw .split('\\n') found in scripts/*.mjs (use .split(/\\r?\\n/) for Windows CRLF safety): ${crlfSplitViolations.join(', ')}`,
    );

    // 5. Dual-Changelog parity (CHANGELOG.md === extension/CHANGELOG.md) & ## [Unreleased] header
    const rootChangelogPath = path.join(repoRoot, 'CHANGELOG.md');
    const extChangelogPath = path.join(extDir, 'CHANGELOG.md');
    assert.ok(existsExactCase(rootChangelogPath), 'Root CHANGELOG.md must exist');
    assert.ok(existsExactCase(extChangelogPath), 'extension/CHANGELOG.md must exist');
    const rootChangelog = fs.readFileSync(rootChangelogPath, 'utf8').replace(/\r\n/g, '\n');
    const extChangelog = fs.readFileSync(extChangelogPath, 'utf8').replace(/\r\n/g, '\n');
    assert.equal(
      extChangelog,
      rootChangelog,
      'CHANGELOG.md and extension/CHANGELOG.md must remain identical (update both files together)',
    );
    assert.ok(
      /^## \[Unreleased\]\s*$/m.test(rootChangelog),
      'CHANGELOG.md must contain a "## [Unreleased]" section for upcoming develop changes',
    );

    // 5b. Pure-Docs Fast-Gate (`scripts/verify-docs-fast-gate.mjs` & `ci.yml` preflight parity + negative fault tests)
    const { classifyPrePushScope, collectChangedFiles } = await import(
      pathToFileURL(path.join(repoRoot, 'scripts', 'verify-pre-push.mjs')).href
    );

    // Verify ci.yml preflight embeds the exact same PURE_DOCS_PATH_PATTERN regex and gates both `rust` and `extension` on `should_run_code_ci`
    assert.ok(
      ciWfRaw.includes(`const re = /${PURE_DOCS_PATH_PATTERN}/;`),
      'ci.yml preflight inline classifier must embed the exact PURE_DOCS_PATH_PATTERN regex from scripts/verify-docs-fast-gate.mjs',
    );
    const classifierMatch = /CLASSIFIER_JS='([\s\S]*?)'\r?\n\s*DOCS_ONLY=/.exec(ciWfRaw);
    assert.ok(classifierMatch, 'ci.yml preflight must define single-quoted CLASSIFIER_JS block');
    const extractedClassifierJs = classifierMatch[1];
    for (const [mode, payload, expectedOut] of [
      ['pr-files', JSON.stringify([{ filename: 'README.md' }, { filename: '.agents/rules/skill-routing.md' }]), 'true'],
      ['pr-files', JSON.stringify([{ filename: 'docs/a.md', previous_filename: 'core/src/main.rs' }]), 'false'],
      ['pr-files', JSON.stringify([{ filename: '.github/workflows/ci.yml' }]), 'false'],
      ['compare', JSON.stringify({ status: 'ahead', files: [{ filename: 'CHANGELOG.md' }, { filename: 'extension/CHANGELOG.md' }] }), 'true'],
      ['compare', JSON.stringify({ status: 'diverged', files: [{ filename: 'README.md' }] }), 'false'],
    ]) {
      const clsRes = spawnSync(process.execPath, ['-e', extractedClassifierJs, mode], {
        input: payload,
        encoding: 'utf8',
      });
      assert.equal(clsRes.status, 0, `ci.yml CLASSIFIER_JS failed with stderr: ${clsRes.stderr}`);
      assert.equal(clsRes.stdout, expectedOut, `ci.yml CLASSIFIER_JS mismatch for mode=${mode}, payload=${payload}`);
    }
    assert.ok(
      ciWfRaw.includes('[ "${BASE_REF}" != "main" ]'),
      'ci.yml preflight must never skip 3-OS code/E2E CI on PRs targeting main',
    );
    assert.ok(
      ciWfRaw.includes('run: node scripts/verify-docs-fast-gate.mjs'),
      'ci.yml preflight must execute node scripts/verify-docs-fast-gate.mjs when docs_only == true',
    );
    assert.ok(
      ciWfRaw.includes('name: Check Duplicate Push & E2E Scope'),
      'ci.yml preflight must preserve "Check Duplicate Push & E2E Scope" check-run name',
    );
    const ciWfNoComments = ciWfRaw
      .split(/\r?\n/)
      .map((line) => line.replace(/^\s*#.*$/, ''))
      .join('\n');
    assert.equal(
      /\$\{\{\s*matrix\.os\s*\}\}/.test(ciWfNoComments),
      false,
      'ci.yml must avoid job-level strategy.matrix "${{ matrix.os }}" names so skipped jobs emit exact per-OS Branch Protection check runs',
    );
    const staticCiJobs = [
      ['  rust-ubuntu:', 'name: Rust Core (ubuntu-latest)', '  rust-windows:'],
      ['  rust-windows:', 'name: Rust Core (windows-latest)', '  rust-macos:'],
      ['  rust-macos:', 'name: Rust Core (macos-15)', '  extension-ubuntu:'],
      ['  extension-ubuntu:', 'name: Extension, QA & Playwright E2E (ubuntu-latest)', '  extension-windows:'],
      ['  extension-windows:', 'name: Extension, QA & Playwright E2E (windows-latest)', null],
    ];
    for (const [jobKey, expectedName, nextJobKey] of staticCiJobs) {
      const startIdx = ciWfRaw.indexOf(jobKey);
      assert.ok(startIdx >= 0, `ci.yml must declare static job ${jobKey.trim()}`);
      const endIdx = nextJobKey ? ciWfRaw.indexOf(nextJobKey) : ciWfRaw.length;
      const section = ciWfRaw.slice(startIdx, endIdx);
      assert.ok(section.includes(expectedName), `ci.yml ${jobKey.trim()} must preserve exact check name "${expectedName}"`);
      assert.ok(
        section.includes("needs.preflight.outputs.should_run == 'true' && needs.preflight.outputs.should_run_code_ci == 'true'"),
        `ci.yml ${jobKey.trim()} must gate on should_run && should_run_code_ci`,
      );
    }

    for (const allowedDocPath of [
      'README.md',
      'CONTRIBUTING.md',
      'SECURITY.md',
      'CHANGELOG.md',
      'AGENTS.md',
      'LICENSE',
      'extension/CHANGELOG.md',
      'extension/README.md',
      'extension/LICENSE',
      '.agents/rules/skill-routing.md',
      '.agents/skills/ag-switcher-pr-review/SKILL.md',
      '.agents/skills/ag-switcher-pr-review/references/knowledge-rules-catalog.md',
      'docs/README.md',
      'docs/architecture/overview.md',
      'docs/assets/sidebar-preview.png',
      'docs/diagrams/flow.svg',
      '.github/PULL_REQUEST_TEMPLATE.md',
      '.github/FUNDING.yml',
      '.github/CODEOWNERS',
      '.github/ISSUE_TEMPLATE/bug_report.yml',
      '.github/ISSUE_TEMPLATE/config.yml',
    ]) {
      assert.equal(
        isPureDocsOrGovernancePath(allowedDocPath),
        true,
        `Expected pure docs/governance path to be allowed: ${allowedDocPath}`,
      );
    }

    for (const rejectedPath of [
      '',
      '/README.md',
      'docs/',
      'docs/../core/src/main.rs',
      './README.md',
      'README.md\ncore/src/main.rs',
      'core/src/main.rs',
      'core/Cargo.toml',
      'core/Cargo.lock',
      'extension/src/extension.ts',
      'extension/media/sidebar.css',
      'extension/package.json',
      'extension/package-lock.json',
      'extension/.vscodeignore',
      'extension/test/run-qa.mjs',
      'extension/e2e/specs/sidebar.e2e.ts',
      'scripts/verify-docs-fast-gate.mjs',
      'scripts/release.mjs',
      '.github/workflows/ci.yml',
      '.github/workflows/release-vsix.yml',
      '.github/dependabot.yml',
      '.github/ISSUE_TEMPLATE/nested/evil.yml',
      '.agents/skills/evil/hook.sh',
      '.agents/rules/evil.js',
      'docs/malicious.html',
      'docs/script.mjs',
      '.vscode/tasks.json',
      'rust-toolchain.toml',
    ]) {
      assert.equal(
        isPureDocsOrGovernancePath(rejectedPath),
        false,
        `Expected executable/config/hostile path to require full 3-OS CI: ${rejectedPath}`,
      );
    }

    assert.equal(areAllPathsPureDocsOrGovernance([]), false, 'Empty path list must fail closed to full CI');
    assert.equal(
      areAllPathsPureDocsOrGovernance(['README.md', 'CHANGELOG.md', 'extension/CHANGELOG.md']),
      true,
      'Pure docs multi-file set must pass',
    );
    assert.equal(
      areAllPathsPureDocsOrGovernance(['README.md', 'extension/package.json']),
      false,
      'Mixed docs + manifest set must require full 3-OS CI',
    );

    // GitHub API payload parser tests (PR files array, rename bypass prevention, 100-item pagination cliff, compare status)
    assert.equal(
      isGitHubApiPayloadPureDocs(
        JSON.stringify([{ filename: 'AGENTS.md' }, { filename: '.agents/rules/skill-routing.md' }]),
        'pr-files',
      ),
      true,
    );
    assert.equal(
      isGitHubApiPayloadPureDocs(
        JSON.stringify([{ filename: 'docs/moved.md', previous_filename: 'core/src/main.rs' }]),
        'pr-files',
      ),
      false,
      'Renaming a code file to a docs path must NOT bypass 3-OS code CI',
    );
    assert.equal(
      isGitHubApiPayloadPureDocs(
        JSON.stringify(Array.from({ length: 100 }, (_, i) => ({ filename: `docs/p-${i}.md` }))),
        'pr-files',
      ),
      false,
      '100-file PR payload at pagination boundary must fail closed to full CI',
    );
    assert.equal(
      isGitHubApiPayloadPureDocs(
        JSON.stringify({ status: 'ahead', files: [{ filename: 'CHANGELOG.md' }, { filename: 'extension/CHANGELOG.md' }] }),
        'compare',
      ),
      true,
    );
    assert.equal(
      isGitHubApiPayloadPureDocs(
        JSON.stringify({ status: 'diverged', files: [{ filename: 'README.md' }] }),
        'compare',
      ),
      false,
      'Diverged compare payload must fail closed to full CI',
    );
    assert.equal(isGitHubApiPayloadPureDocs('not-json', 'pr-files'), false);

    // Real repo pass + isolated synthetic temp repo negative fault-injection tests for verifyDocsFastGate
    const liveDocsSummary = verifyDocsFastGate(repoRoot);
    assert.ok(liveDocsSummary.skillsCount >= 1 && liveDocsSummary.skillsCount <= 8);

    const tmpDocsRepo = fs.mkdtempSync(path.join(os.tmpdir(), `ag-docs-gate-${process.pid}-`));
    try {
      const seedFixture = () => {
        fs.rmSync(tmpDocsRepo, { recursive: true, force: true });
        fs.mkdirSync(path.join(tmpDocsRepo, '.agents', 'skills', 'demo-skill'), { recursive: true });
        fs.mkdirSync(path.join(tmpDocsRepo, '.agents', 'rules'), { recursive: true });
        fs.mkdirSync(path.join(tmpDocsRepo, 'docs'), { recursive: true });
        fs.mkdirSync(path.join(tmpDocsRepo, 'extension'), { recursive: true });
        fs.mkdirSync(path.join(tmpDocsRepo, '.github'), { recursive: true });

        const mitText = 'MIT License\n\nPermission is hereby granted, free of charge, to any person...\n';
        const changelogText = '# Changelog\n\n## [Unreleased]\n\n## [1.0.0] - 2026-01-01\n- Initial release.\n';
        fs.writeFileSync(path.join(tmpDocsRepo, 'LICENSE'), mitText, 'utf8');
        fs.writeFileSync(path.join(tmpDocsRepo, 'extension', 'LICENSE'), mitText, 'utf8');
        fs.writeFileSync(path.join(tmpDocsRepo, 'CHANGELOG.md'), changelogText, 'utf8');
        fs.writeFileSync(path.join(tmpDocsRepo, 'extension', 'CHANGELOG.md'), changelogText, 'utf8');
        fs.writeFileSync(path.join(tmpDocsRepo, 'README.md'), '# Demo\nSee [Guide](./docs/guide.md).\n', 'utf8');
        fs.writeFileSync(path.join(tmpDocsRepo, 'CONTRIBUTING.md'), '# Contributing\n', 'utf8');
        fs.writeFileSync(path.join(tmpDocsRepo, 'SECURITY.md'), '# Security\n', 'utf8');
        fs.writeFileSync(path.join(tmpDocsRepo, '.github', 'PULL_REQUEST_TEMPLATE.md'), '## Summary\n', 'utf8');
        fs.writeFileSync(path.join(tmpDocsRepo, '.github', 'FUNDING.yml'), 'github: pnam1609\n', 'utf8');
        fs.writeFileSync(path.join(tmpDocsRepo, 'extension', 'README.md'), '# Ext\n[License](./LICENSE)\n', 'utf8');
        fs.writeFileSync(path.join(tmpDocsRepo, 'docs', 'guide.md'), '# Guide\n', 'utf8');
        fs.writeFileSync(
          path.join(tmpDocsRepo, 'AGENTS.md'),
          '# Rules\nSee [rule](./.agents/rules/r.md).\n',
          'utf8',
        );
        fs.writeFileSync(path.join(tmpDocsRepo, '.agents', 'rules', 'r.md'), '# Rule\n', 'utf8');
        fs.writeFileSync(
          path.join(tmpDocsRepo, '.agents', 'skills', 'demo-skill', 'SKILL.md'),
          '---\nname: demo-skill\ndescription: demo\n---\n# Skill\n',
          'utf8',
        );
      };

      seedFixture();
      assert.equal(verifyDocsFastGate(tmpDocsRepo).skillsCount, 1);

      // Fault 1: Dual-Changelog drift
      fs.appendFileSync(path.join(tmpDocsRepo, 'CHANGELOG.md'), '\n- Extra line\n', 'utf8');
      assert.throws(() => verifyDocsFastGate(tmpDocsRepo), /CHANGELOG\.md and extension\/CHANGELOG\.md must remain identical/);

      // Fault 2: Non-Markdown file under .agents/ (SUP-006)
      seedFixture();
      fs.writeFileSync(path.join(tmpDocsRepo, '.agents', 'evil.sh'), '#!/bin/sh\n', 'utf8');
      assert.throws(() => verifyDocsFastGate(tmpDocsRepo), /Non-Markdown files forbidden under \.agents\//);

      // Fault 3: SKILL.md > 150 lines
      seedFixture();
      fs.writeFileSync(
        path.join(tmpDocsRepo, '.agents', 'skills', 'demo-skill', 'SKILL.md'),
        Array.from({ length: 151 }, (_, i) => `line ${i + 1}`).join('\n'),
        'utf8',
      );
      assert.throws(() => verifyDocsFastGate(tmpDocsRepo), /SKILL\.md line cap violations/);

      // Fault 4: Broken or case-mismatched relative links across CommonMark variants
      //   4a: bare relative path without leading './'
      seedFixture();
      fs.writeFileSync(path.join(tmpDocsRepo, 'README.md'), '# Demo\nSee [Guide](docs/GUIDE.md).\n', 'utf8');
      assert.throws(() => verifyDocsFastGate(tmpDocsRepo), /Broken or case-mismatched relative links/);
      //   4b: nested clickable badge/image link (`[![Docs](https://...)](./docs/GUIDE.md)`)
      seedFixture();
      fs.writeFileSync(
        path.join(tmpDocsRepo, 'README.md'),
        '# Demo\n[![Docs](https://img.shields.io/badge/docs-blue.svg)](./docs/GUIDE.md)\n',
        'utf8',
      );
      assert.throws(() => verifyDocsFastGate(tmpDocsRepo), /Broken or case-mismatched relative links/);
      //   4c: CommonMark §6.1 multi-backtick spans wrapping odd inner backticks must NOT erase prose links between spans
      seedFixture();
      fs.writeFileSync(
        path.join(tmpDocsRepo, 'README.md'),
        '# Demo\nEscape `` ` `` in Markdown, see [Guide](./docs/GUIDE.md), or `` ` ``.\n',
        'utf8',
      );
      assert.throws(() => verifyDocsFastGate(tmpDocsRepo), /Broken or case-mismatched relative links/);
      //   4d: CommonMark §4.5 leading 3-backtick inline span (` ```npm test``` `) must NOT open an unclosed fake fence
      seedFixture();
      fs.writeFileSync(
        path.join(tmpDocsRepo, 'README.md'),
        '# Demo\n```npm test``` must pass.\n\nSee [Guide](./docs/GUIDE.md).\n',
        'utf8',
      );
      assert.throws(() => verifyDocsFastGate(tmpDocsRepo), /Broken or case-mismatched relative links/);
      //   4e: CommonMark §6.3 single-quoted link title (`[Guide](./docs/GUIDE.md 'Guide')`)
      seedFixture();
      fs.writeFileSync(
        path.join(tmpDocsRepo, 'README.md'),
        "# Demo\nSee [Guide](./docs/GUIDE.md 'Guide Title').\n",
        'utf8',
      );
      assert.throws(() => verifyDocsFastGate(tmpDocsRepo), /Broken or case-mismatched relative links/);
      //   4f: Fenced illustrative broken link inside ```markdown ... ``` block is ignored cleanly (matching Suite A)
      seedFixture();
      fs.writeFileSync(
        path.join(tmpDocsRepo, 'README.md'),
        '# Demo\n```markdown\n[Illustrative](./docs/nonexistent.md)\n```\nSee [Guide](./docs/guide.md).\n',
        'utf8',
      );
      assert.equal(verifyDocsFastGate(tmpDocsRepo).skillsCount, 1);
      //   4g: CommonMark §6.3 parenthesized destination (`./docs/arch_(v2).svg`) resolves without truncating at ')'
      seedFixture();
      fs.writeFileSync(path.join(tmpDocsRepo, 'docs', 'arch_(v2).svg'), '<svg/>', 'utf8');
      fs.writeFileSync(
        path.join(tmpDocsRepo, 'README.md'),
        '# Demo\n![Arch](./docs/arch_(v2).svg)\n',
        'utf8',
      );
      assert.equal(verifyDocsFastGate(tmpDocsRepo).skillsCount, 1);
      //   4h: CommonMark §6.1 multi-line inline code spans must NOT cross-pair and erase live links between them
      seedFixture();
      fs.writeFileSync(
        path.join(tmpDocsRepo, 'README.md'),
        '# Demo\n`span1\nend` and [Broken](./docs/GUIDE.md) and `span2\nend`\n',
        'utf8',
      );
      assert.throws(() => verifyDocsFastGate(tmpDocsRepo), /Broken or case-mismatched relative links/);
      //   4i: Raw HTML `<a href>` and `<img src>` relative links are audited (including quoted `>` attributes, while HTML comments are ignored)
      seedFixture();
      fs.writeFileSync(
        path.join(tmpDocsRepo, 'README.md'),
        '# Demo\n<!-- <img src="./docs/ignored.png"> -->\n<img alt="RED -> GREEN" src="./docs/MISSING.png">\n',
        'utf8',
      );
      assert.throws(() => verifyDocsFastGate(tmpDocsRepo), /Broken or case-mismatched relative links/);
      //   4j: `<!--` inside inline code span must NOT pair with a later `-->` comment and erase prose links between them
      seedFixture();
      fs.writeFileSync(
        path.join(tmpDocsRepo, 'README.md'),
        '# Demo\nUse `<!--` token.\n\nSee [Broken](./docs/GUIDE.md).\n\n<!-- footer -->\n',
        'utf8',
      );
      assert.throws(() => verifyDocsFastGate(tmpDocsRepo), /Broken or case-mismatched relative links/);
      //   4k: Windows backslash links (`docs\\guide.md`) and Dual-Changelog broken/VSIX-escaping relative links are rejected
      seedFixture();
      fs.writeFileSync(path.join(tmpDocsRepo, 'README.md'), '# Demo\nSee [Win](docs\\guide.md).\n', 'utf8');
      assert.throws(() => verifyDocsFastGate(tmpDocsRepo), /Broken or case-mismatched relative links/);
      seedFixture();
      const escapedChangelog = '# Changelog\n\n## [Unreleased]\n- See [Guide](./docs/guide.md).\n';
      fs.writeFileSync(path.join(tmpDocsRepo, 'CHANGELOG.md'), escapedChangelog, 'utf8');
      fs.writeFileSync(path.join(tmpDocsRepo, 'extension', 'CHANGELOG.md'), escapedChangelog, 'utf8');
      assert.throws(() => verifyDocsFastGate(tmpDocsRepo), /Broken or case-mismatched relative links/);

      // Fault 5: extension/README.md relative link escaping outside extension/ (extensionless ../LICENSE, nested badge, balanced brackets, & quoted-`>` HTML href)
      seedFixture();
      fs.writeFileSync(path.join(tmpDocsRepo, 'extension', 'README.md'), '# Ext\n[License](../LICENSE)\n', 'utf8');
      assert.throws(() => verifyDocsFastGate(tmpDocsRepo), /must stay within packaged extension\/ directory/);
      seedFixture();
      fs.writeFileSync(
        path.join(tmpDocsRepo, 'extension', 'README.md'),
        '# Ext\n[![License](https://img.shields.io/badge/MIT-blue.svg)](../LICENSE)\n',
        'utf8',
      );
      assert.throws(() => verifyDocsFastGate(tmpDocsRepo), /must stay within packaged extension\/ directory/);
      seedFixture();
      fs.writeFileSync(
        path.join(tmpDocsRepo, 'extension', 'README.md'),
        '# Ext\n[License [MIT]](../LICENSE)\n',
        'utf8',
      );
      assert.throws(() => verifyDocsFastGate(tmpDocsRepo), /must stay within packaged extension\/ directory/);
      seedFixture();
      fs.writeFileSync(
        path.join(tmpDocsRepo, 'extension', 'README.md'),
        '# Ext\n<a title="Host -> Sidecar" href="../LICENSE">License</a>\n',
        'utf8',
      );
      assert.throws(() => verifyDocsFastGate(tmpDocsRepo), /must stay within packaged extension\/ directory/);

      // Fault 6: .github/FUNDING.yml sponsor tamper & required governance doc deletion
      seedFixture();
      fs.writeFileSync(path.join(tmpDocsRepo, '.github', 'FUNDING.yml'), 'github: attacker\n', 'utf8');
      assert.throws(() => verifyDocsFastGate(tmpDocsRepo), /FUNDING\.yml must configure github sponsor pnam1609/);
      seedFixture();
      fs.rmSync(path.join(tmpDocsRepo, 'AGENTS.md'), { force: true });
      assert.throws(() => verifyDocsFastGate(tmpDocsRepo), /AGENTS\.md must exist with exact casing/);

      // Fault 7: Tracked git symlink (mode 120000) in git index & verify-pre-push.mjs rename + unstaged porcelain handling
      seedFixture();
      execFileSync('git', ['init', '-b', 'develop'], { cwd: tmpDocsRepo, stdio: 'ignore' });
      execFileSync('git', ['config', 'user.email', 'qa@example.com'], { cwd: tmpDocsRepo, stdio: 'ignore' });
      execFileSync('git', ['config', 'user.name', 'QA'], { cwd: tmpDocsRepo, stdio: 'ignore' });
      fs.mkdirSync(path.join(tmpDocsRepo, 'core', 'src'), { recursive: true });
      fs.writeFileSync(path.join(tmpDocsRepo, 'core', 'src', 'main.rs'), 'fn main() {}\n', 'utf8');
      execFileSync('git', ['add', '.'], { cwd: tmpDocsRepo, stdio: 'ignore' });
      execFileSync('git', ['commit', '-m', 'base'], { cwd: tmpDocsRepo, stdio: 'ignore' });

      // 7a: Unstaged modification (`" M README.md"`) must preserve full filename without `.trim()` slicing `" M "` -> `"EADME.md"`
      fs.writeFileSync(path.join(tmpDocsRepo, 'README.md'), '# Modified\nSee [Guide](./docs/guide.md).\n', 'utf8');
      assert.deepEqual(collectChangedFiles(tmpDocsRepo), ['README.md']);
      assert.equal(classifyPrePushScope(collectChangedFiles(tmpDocsRepo), false).pureDocsOnly, true);

      // 7b: Committed code-to-docs rename (`git mv core/src/main.rs docs/moved.md`) & non-HEAD pushedRevs (`--from-hook` localSha)
      execFileSync('git', ['checkout', '-b', 'topic'], { cwd: tmpDocsRepo, stdio: 'ignore' });
      execFileSync('git', ['checkout', '--', 'README.md'], { cwd: tmpDocsRepo, stdio: 'ignore' });
      execFileSync('git', ['mv', 'core/src/main.rs', 'docs/moved.md'], { cwd: tmpDocsRepo, stdio: 'ignore' });
      execFileSync('git', ['commit', '-m', 'rename code to docs'], { cwd: tmpDocsRepo, stdio: 'ignore' });
      const topicSha = execFileSync('git', ['rev-parse', 'HEAD'], { cwd: tmpDocsRepo, encoding: 'utf8' }).trim();
      const renamePaths = collectChangedFiles(tmpDocsRepo).sort();
      assert.deepEqual(renamePaths, ['core/src/main.rs', 'docs/moved.md']);
      const renameScope = classifyPrePushScope(renamePaths, false);
      assert.equal(renameScope.pureDocsOnly, false);
      assert.equal(renameScope.coreTouched, true);
      assert.equal(renameScope.extOrGovernanceTouched, true);

      // Even if HEAD sits on a pure-docs branch, passing `topicSha` in `pushedRevs` diffs `topicSha` (not `HEAD`)
      execFileSync('git', ['checkout', '-b', 'docs-only', 'develop'], { cwd: tmpDocsRepo, stdio: 'ignore' });
      fs.writeFileSync(path.join(tmpDocsRepo, 'README.md'), '# Pure docs branch\n', 'utf8');
      execFileSync('git', ['add', 'README.md'], { cwd: tmpDocsRepo, stdio: 'ignore' });
      execFileSync('git', ['commit', '-m', 'docs only'], { cwd: tmpDocsRepo, stdio: 'ignore' });
      assert.deepEqual(collectChangedFiles(tmpDocsRepo, [topicSha]).sort(), ['core/src/main.rs', 'docs/moved.md']);
      assert.equal(classifyPrePushScope(collectChangedFiles(tmpDocsRepo, [topicSha]), false).coreTouched, true);
      execFileSync('git', ['checkout', 'topic'], { cwd: tmpDocsRepo, stdio: 'ignore' });

      // 7c: Mixed docs + governance/config (`README.md` + `rust-toolchain.toml` or `.github/dependabot.yml`) never skips all gates
      const toolchainScope = classifyPrePushScope(['README.md', 'rust-toolchain.toml'], false);
      assert.equal(toolchainScope.pureDocsOnly, false);
      assert.equal(toolchainScope.coreTouched, true);
      assert.equal(toolchainScope.extOrGovernanceTouched, true);
      const dependabotScope = classifyPrePushScope(['README.md', '.github/dependabot.yml'], false);
      assert.equal(dependabotScope.pureDocsOnly, false);
      assert.equal(dependabotScope.extOrGovernanceTouched, true);

      // 7d: Git index mode 120000 symlink detection (`SUP-002`) & fail-closed shallow/single-branch base resolution
      const blobSha = execFileSync('git', ['hash-object', '-w', '--stdin'], {
        cwd: tmpDocsRepo,
        input: '../LICENSE',
        encoding: 'utf8',
      }).trim();
      execFileSync('git', ['update-index', '--add', '--cacheinfo', `120000,${blobSha},docs/evil-link.md`], {
        cwd: tmpDocsRepo,
        stdio: 'ignore',
      });
      assert.throws(() => verifyDocsFastGate(tmpDocsRepo), /Forbidden symlinks or gitlinks detected/);

      // Single-branch repo lacking origin/develop, develop, and origin/main must return [] -> fail closed to FULL mode
      execFileSync('git', ['branch', '-D', 'develop'], { cwd: tmpDocsRepo, stdio: 'ignore' });
      fs.writeFileSync(path.join(tmpDocsRepo, 'README.md'), '# Dirty single-branch\n', 'utf8');
      assert.deepEqual(collectChangedFiles(tmpDocsRepo), []);
      const singleBranchScope = classifyPrePushScope(collectChangedFiles(tmpDocsRepo), false);
      assert.equal(singleBranchScope.runAll, true);
      assert.equal(singleBranchScope.pureDocsOnly, false);
      assert.equal(singleBranchScope.coreTouched, true);
      assert.equal(singleBranchScope.extOrGovernanceTouched, true);

      // 7e: Boundary checks (99 vs 100 PR files, 249 vs 250 /compare files, Windows backslash path, --classify-github-json CLI)
      assert.equal(isPureDocsOrGovernancePath('docs\\architecture\\overview.md'), true);
      assert.equal(
        isGitHubApiPayloadPureDocs(
          JSON.stringify(Array.from({ length: 99 }, (_, i) => ({ filename: `docs/p-${i}.md` }))),
          'pr-files',
        ),
        true,
      );
      assert.equal(
        isGitHubApiPayloadPureDocs(
          JSON.stringify({ status: 'ahead', files: Array.from({ length: 249 }, (_, i) => ({ filename: `docs/f-${i}.md` })) }),
          'compare',
        ),
        true,
      );
      assert.equal(
        isGitHubApiPayloadPureDocs(
          JSON.stringify({ status: 'ahead', files: Array.from({ length: 250 }, (_, i) => ({ filename: `docs/f-${i}.md` })) }),
          'compare',
        ),
        false,
      );
      const cliClassifyRes = spawnSync(
        process.execPath,
        [path.join(repoRoot, 'scripts', 'verify-docs-fast-gate.mjs'), '--classify-github-json', 'pr-files'],
        { input: JSON.stringify([{ filename: 'README.md' }]), encoding: 'utf8' },
      );
      assert.equal(cliClassifyRes.status, 0);
      assert.equal(cliClassifyRes.stdout, 'true');
    } finally {
      fs.rmSync(tmpDocsRepo, { recursive: true, force: true, maxRetries: 3 });
    }

    // 6. Windows Headless Chromium Live Theme-Switch Determinism Gate
    //    Enforces all 4 layers in code so unrelated Rust/Extension PRs never regress Windows CI even when UX skills aren't loaded:
    //    (a) FORBID `@property` in media/*.css (activating Blink PropertyRegistry triggers MatchedPropertiesCache stale non-inherited var() bug!)
    //    (b) Distinct per-theme CSS rule blocks (`body.vscode-dark`, `body.vscode-light`, `body.vscode-high-contrast`, `body.vscode-high-contrast-light`)
    //    (c) Anti-occlusion Chromium flags + single atomic `<style id="vscode-theme-tokens">:root` swap + microtask flush (zero `bodyStyle.setProperty`)
    //    (d) Live theme `MutationObserver` re-render in `webview/main.ts` + explicit HC `.tier-pill.tier-*` transparent rules in `sidebar.css`
    const runQaRaw = fs.readFileSync(__filename, 'utf8');
    for (const requiredFlag of [
      '--disable-renderer-backgrounding',
      '--disable-backgrounding-occluded-windows',
      '--disable-background-timer-throttling',
      '--run-all-compositor-stages-before-draw',
    ]) {
      assert.ok(
        runQaRaw.includes(`'${requiredFlag}'`),
        `run-qa.mjs must pass '${requiredFlag}' to prevent Windows Server WindowOcclusionTrackerWin rAF throttling`,
      );
    }
    assert.ok(
      runQaRaw.includes('id="vscode-theme-tokens"') &&
        runQaRaw.includes("getElementById('vscode-theme-tokens')"),
      'run-qa.mjs must use a single atomic <style id="vscode-theme-tokens"> :root stylesheet for deterministic Blink RuleSet invalidation',
    );
    const suiteBMarker = '// Suite B: Real Headless Chromium (CDP) Dirty Stress Matrix';
    const suiteBIdx = runQaRaw.lastIndexOf(suiteBMarker);
    assert.ok(suiteBIdx > 0, 'run-qa.mjs must contain Suite B marker');
    const runQaSuitesSection = runQaRaw.slice(suiteBIdx);
    assert.equal(
      new RegExp('\\bbodyStyle' + '\\.setProperty\\s*\\(').test(runQaSuitesSection),
      false,
      'run-qa.mjs Suite B must NEVER call bodyStyle.setProperty (shadows :root custom properties)',
    );

    const webviewMainRaw = fs.readFileSync(path.join(extDir, 'src', 'webview', 'main.ts'), 'utf8');
    assert.ok(
      webviewMainRaw.includes('MutationObserver') &&
        webviewMainRaw.includes('data-vscode-theme-kind') &&
        webviewMainRaw.includes('ag-theme-switching') &&
        webviewMainRaw.includes('ag-theme-recalc') &&
        /if\s*\(\s*allowLiveRerender\s*&&\s*changed/.test(webviewMainRaw),
      'webview/main.ts must detach/reattach body.ag-theme-recalc and re-render #app on live theme MutationObserver changes',
    );

    const sidebarCssRaw = fs.readFileSync(path.join(extDir, 'media', 'sidebar.css'), 'utf8');
    const sidebarCssNoComments = sidebarCssRaw.replace(/\/\*[\s\S]*?\*\//g, '');
    const explorerCssNoComments = fs
      .readFileSync(path.join(extDir, 'media', 'explorer.css'), 'utf8')
      .replace(/\/\*[\s\S]*?\*\//g, '');
    assert.equal(
      /@property\s+--/.test(sidebarCssNoComments) || /@property\s+--/.test(explorerCssNoComments),
      false,
      'media/*.css must NOT use @property custom-property registrations (triggers Chromium Blink PropertyRegistry + MatchedPropertiesCache stale backgroundColor bug across live theme switches)',
    );
    for (const distinctThemeRule of [
      /html\.vscode-dark,\s*body\.vscode-dark\s*\{/,
      /html\.vscode-light,\s*body\.vscode-light\s*\{/,
      /html\.vscode-high-contrast,\s*body\.vscode-high-contrast\s*\{/,
      /html\.vscode-high-contrast-light,\s*body\.vscode-high-contrast-light\s*\{/,
    ]) {
      assert.ok(
        distinctThemeRule.test(sidebarCssNoComments),
        `sidebar.css must keep distinct un-grouped rule block matching ${distinctThemeRule} so Blink MatchResult differs per theme`,
      );
    }
    assert.ok(
      sidebarCssNoComments.includes('body.ag-theme-recalc') &&
        sidebarCssNoComments.includes('.tier-pill.tier-ultra') &&
        /body:is\(\.vscode-high-contrast,\s*\.vscode-high-contrast-light\)[\s\S]*?\.tier-pill\.tier-ultra[\s\S]*?background:\s*transparent/.test(
          sidebarCssNoComments,
        ),
      'sidebar.css must define body.ag-theme-recalc and explicitly zero out .tier-pill.tier-ultra background in High Contrast themes',
    );
  });

  // === Audit S6 Regression Tests ===
  await test('Audit S6 (S6-01/02/03/04/16b): vaultMutationEpoch fencing, single-flight quota refresh coalescing, teardown isBusy isolation & ref-counted vault suppression', async () => {
    const accA = {
      id: 's6-acc-a',
      email: 'alpha@example.com',
      channels: ['unified'],
      has_device_profile: true,
      disabled: false,
      banned: false,
      validation_blocked: false,
      active_on: ['ide'],
      last_used: 1_700_000_000,
      quota: { gemini_pct: 50, claude_pct: 50, is_forbidden: false, last_updated: 1_700_000_000, groups: [] },
    };
    const accB = {
      id: 's6-acc-b',
      email: 'beta@example.com',
      channels: ['unified'],
      has_device_profile: true,
      disabled: false,
      banned: false,
      validation_blocked: false,
      active_on: [],
      last_used: 1_700_000_000,
      quota: { gemini_pct: 90, claude_pct: 90, is_forbidden: false, last_updated: 1_700_000_000, groups: [] },
    };

    let activeId = 's6-acc-a';
    let listQueue = [];
    let quotaQueue = [];
    let switchCount = 0;
    let removeCount = 0;
    const quotaTargetsSeen = [];

    const makeListFor = (id) => ({
      clients: {
        ide: {
          running: true,
          active_account_id: id,
          active_email: id === 's6-acc-a' ? accA.email : accB.email,
        },
        classic: { running: false },
        agy: { running: false },
      },
      accounts: [
        { ...accA, active_on: id === 's6-acc-a' ? ['ide'] : [] },
        { ...accB, active_on: id === 's6-acc-b' ? ['ide'] : [] },
      ],
    });

    let deferNextList = false;
    let deferNextQuota = false;
    const fakeCore = {
      list: async () => {
        if (deferNextList) {
          deferNextList = false;
          return new Promise((resolve, reject) => {
            listQueue.push({ resolve, reject });
          });
        }
        return makeListFor(activeId);
      },
      hubStatus: async () => ({ hubs: [], running_cascades: [], primary_user_status: null }),
      refreshQuotas: async (id) => {
        quotaTargetsSeen.push(id ?? null);
        if (deferNextQuota) {
          deferNextQuota = false;
          return new Promise((resolve, reject) => {
            quotaQueue.push({ resolve, reject });
          });
        }
        return { results: [] };
      },
      recommendFallback: async () => ({ should_switch: false, reason: 'ok' }),
      switchAccount: async (id) => {
        switchCount++;
        activeId = id;
        return {
          account_id: id,
          email: id === 's6-acc-a' ? accA.email : accB.email,
          initiator_reconnect_required: false,
          outcomes: [{ target: 'ide', mode: 'hot_switch_in_place', detail: 'ok' }],
        };
      },
      removeAccount: async (id) => {
        removeCount++;
        return { id, removed: true };
      },
      addAccountByToken: async (_tok, opts) => ({
        created: true,
        account: { id: 'tok-1', email: opts?.email || 'tok@example.com', channels: ['unified'] },
      }),
      captureCurrent: async () => ({
        captured: [{ account_id: 'cap-1', email: 'cap@example.com', channel: 'unified', source: 'keyring', created: true }],
        warnings: [],
      }),
      status: async () => ({
        ide: { running: true, active_email: 'uncaptured@example.com', token_fingerprint: 'fp-1' },
        classic: { running: false },
        agy: { running: false },
      }),
      exportBackup: async (p) => ({ path: p, count: 2 }),
      importBackup: async () => ({ imported: 1, merged: 0, skipped: 0, warnings: [] }),
    };

    const stateMap = new Map();
    const cfg = new configStore.ConfigStore({
      globalState: {
        get: (k, d) => (stateMap.has(k) ? stateMap.get(k) : d),
        update: async (k, v) => {
          stateMap.set(k, v);
        },
      },
    });
    const sb = new statusBar.SwitcherStatusBar();
    const out = ctx.mockVscode.window.createOutputChannel('S6RaceQA');
    const sbProv = new sidebarProvider.SidebarProvider(ctx.mockVscode.Uri.file(extDir), {
      onReady: async () => {},
      onRefresh: async () => {},
      onCaptureCurrent: async () => {},
      onAddAccount: async () => {},
      onAddAccountByToken: async () => {},
      onSwitchAccount: async () => {},
      onReauthAccount: async () => {},
      onAddAccountChannel: async () => {},
      onCopyAccountToken: async () => {},
      onRemoveAccount: async () => {},
      onUpdateAutoSwitch: async () => {},
      onSetActivityRange: async () => {},
      onOpenActivityExplorer: async () => {},
      onSetPollInterval: async () => {},
    });
    const exp = new activityExplorerPanel.ActivityExplorerPanel(ctx.mockVscode.Uri.file(extDir), {
      onReady: async () => {},
      onRefresh: async () => {},
      onSetActivityRange: async () => {},
    });
    const ctrl = new switcherController.SwitcherController(
      fakeCore,
      cfg,
      sb,
      {
        getCachedSummary: () => createDirtyActivitySummary('24h', 0),
        getSummary: async () => createDirtyActivitySummary('24h', 0),
        updateUserPricing: () => undefined,
      },
      sbProv,
      exp,
      out,
    );

    const suppressEvents = [];
    const origBeginSuppress = ctrl.externalWatcher.beginVaultSuppression.bind(ctrl.externalWatcher);
    ctrl.externalWatcher.beginVaultSuppression = () => {
      suppressEvents.push({ op: 'begin' });
      origBeginSuppress();
    };
    const origEndSuppress = ctrl.externalWatcher.endVaultSuppression.bind(ctrl.externalWatcher);
    ctrl.externalWatcher.endVaultSuppression = (graceMs) => {
      suppressEvents.push({ op: 'end', graceMs });
      origEndSuppress(graceMs);
    };
    const pauseEvents = [];
    const origSetPaused = ctrl.externalWatcher.setPaused.bind(ctrl.externalWatcher);
    ctrl.externalWatcher.setPaused = (paused) => {
      pauseEvents.push(paused);
      origSetPaused(paused);
    };

    try {
      await ctrl.refreshState(false);
      assert.equal(ctrl.getActiveAccount()?.id, 's6-acc-a');

      // 1. S6-01: Stale pre-switch refreshState(false) resolving AFTER runSwitch MUST be discarded
      deferNextList = true;
      const staleRefreshPromise = ctrl.refreshState(false);
      assert.equal(listQueue.length, 1);

      await ctrl.runSwitch(accB, false);
      assert.equal(ctrl.getActiveAccount()?.id, 's6-acc-b', 'runSwitch must move active account to accB');

      // Now resolve the pre-switch stale list (which still says accA is active!)
      listQueue.shift().resolve(makeListFor('s6-acc-a'));
      await staleRefreshPromise;
      assert.equal(
        ctrl.getActiveAccount()?.id,
        's6-acc-b',
        'S6-01: Stale pre-switch refresh must NOT revert active account back to accA',
      );
      assert.equal(ctrl.buildSnapshot().errorBanner, null);

      // 1b. S6-01 catch guard: Stale pre-switch refresh rejecting AFTER runSwitch MUST NOT paint errorBanner
      deferNextList = true;
      const staleFailingRefresh = ctrl.refreshState(false);
      assert.equal(listQueue.length, 1);
      await ctrl.runSwitch(accA, false);
      assert.equal(ctrl.getActiveAccount()?.id, 's6-acc-a');
      listQueue.shift().reject(new Error('stale pre-switch list timeout'));
      await staleFailingRefresh;
      assert.equal(
        ctrl.buildSnapshot().errorBanner,
        null,
        'S6-01: Stale pre-switch refresh error must NOT clobber post-switch snapshot with errorBanner',
      );

      // 2. S6-02: Single-flight coalescing for refreshState(true) + broader/different target chaining
      quotaTargetsSeen.length = 0;
      deferNextQuota = true;
      const q1 = ctrl.refreshState(true);
      const q2 = ctrl.refreshState(true);
      const q3 = ctrl.refreshState(true, 's6-acc-a');
      assert.equal(quotaTargetsSeen.length, 1, 'S6-02: Concurrent full/subset quota refreshes must coalesce into 1 sidecar call');
      quotaQueue.shift().resolve({ results: [] });
      await Promise.all([q1, q2, q3]);
      assert.deepEqual(quotaTargetsSeen, [null], 'S6-02: Full refresh covers concurrent full & single-account requests');

      // Single-account refresh followed by broader full refresh chains sequentially once
      quotaTargetsSeen.length = 0;
      deferNextQuota = true;
      const qSingle = ctrl.refreshState(true, 's6-acc-a');
      const qBroader = ctrl.refreshState(true);
      const qOther = ctrl.refreshState(true, 's6-acc-b');
      assert.deepEqual(quotaTargetsSeen, ['s6-acc-a'], 'S6-02: Follow-up broader refresh must wait until in-flight single refresh settles');
      quotaQueue.shift().resolve({ results: [] });
      await Promise.all([qSingle, qBroader, qOther]);
      assert.deepEqual(
        quotaTargetsSeen,
        ['s6-acc-a', null],
        'S6-02: Broader/distinct pending quota refresh must chain sequentially once as full refresh',
      );

      // 2b. S6-02 monotonic refreshApplySeq: slow older list() cannot overwrite newer applied list()
      deferNextList = true;
      const slowOlderList = ctrl.refreshState(false);
      assert.equal(listQueue.length, 1);
      // Newer quota refresh finishes list() with accB active before slowOlderList resolves
      activeId = 's6-acc-b';
      await ctrl.refreshState(true);
      assert.equal(ctrl.getActiveAccount()?.id, 's6-acc-b');
      listQueue.shift().resolve(makeListFor('s6-acc-a'));
      await slowOlderList;
      assert.equal(
        ctrl.getActiveAccount()?.id,
        's6-acc-b',
        'S6-02: Older out-of-order list() response must NOT overwrite newer applied snapshot',
      );

      // 3. S6-03: executeSwitchLocked holds isBusy & watcher pause until AFTER teardown refreshState(false)
      pauseEvents.length = 0;
      switchCount = 0;
      removeCount = 0;
      deferNextList = true;
      const switchAPromise = ctrl.runSwitch(accA, false);
      // Wait for switchAccount to finish and enter teardown refreshState(false)
      for (let i = 0; i < 40 && listQueue.length === 0; i++) {
        await new Promise((r) => setTimeout(r, 5));
      }
      assert.equal(listQueue.length, 1, 'Switch A must now be blocked in teardown refreshState(false)');
      assert.equal(ctrl.isBusy, true, 'S6-03: isBusy must remain true during post-switch teardown refreshState(false)');
      assert.deepEqual(pauseEvents, [true], 'S6-03: ExternalSyncWatcher must remain paused during teardown refreshState(false)');

      // Concurrent switch B and removeAccount during teardown must be blocked
      await ctrl.runSwitch(accB, false);
      await ctrl.removeAccount(accB);
      assert.equal(switchCount, 1, 'S6-03: Concurrent switch B must be blocked while Switch A teardown is in flight');
      assert.equal(removeCount, 0, 'S6-03: Concurrent removeAccount must be blocked while Switch A teardown is in flight');

      listQueue.shift().resolve(makeListFor('s6-acc-a'));
      await switchAPromise;
      assert.equal(ctrl.isBusy, false, 'S6-03: isBusy must release after teardown completes');
      assert.deepEqual(pauseEvents, [true, false], 'S6-03: ExternalSyncWatcher must unpause strictly after teardown completes');

      // 4. S6-04 + S6-R2-01: Ref-counted ExternalSyncWatcher beginVaultSuppression/endVaultSuppression
      //    (zero timers, zero Math.max overhang past 1.5s grace, nested depth & throw safety)
      suppressEvents.length = 0;
      await ctrl.runVaultMutation(async () => 'fast');
      const fastTailMs = ctrl.externalWatcher.suppressVaultUntilMs - Date.now();
      assert.equal(ctrl.externalWatcher.vaultSuppressionDepth, 0, 'S6-04: Depth must return to 0 after fast mutation');
      assert.ok(
        fastTailMs > 0 && fastTailMs <= 1_600,
        `S6-R2-01: Fast vault mutation must leave exact <= 1.5s grace tail with zero Math.max overhang (got ${fastTailMs}ms)`,
      );
      assert.deepEqual(suppressEvents, [{ op: 'begin' }, { op: 'end', graceMs: 1_500 }]);

      // Nested + slow mutation: depth stays > 0 until outer completes; inner exit must NOT drop depth to 0
      suppressEvents.length = 0;
      let releaseOuter;
      const outerDone = new Promise((r) => {
        releaseOuter = r;
      });
      const outerMut = ctrl.runVaultMutation(async () => {
        assert.equal(ctrl.externalWatcher.vaultSuppressionDepth, 1);
        await ctrl.runVaultMutation(async () => {
          assert.equal(ctrl.externalWatcher.vaultSuppressionDepth, 2);
          return 'inner';
        });
        assert.equal(
          ctrl.externalWatcher.vaultSuppressionDepth,
          1,
          'S6-04: Inner overlapping vault mutation exit must keep depth > 0 while outer is active',
        );
        await outerDone;
        return 'outer';
      });
      await new Promise((r) => setTimeout(r, 15));
      assert.equal(ctrl.externalWatcher.vaultSuppressionDepth, 1);
      releaseOuter();
      await outerMut;
      assert.equal(ctrl.externalWatcher.vaultSuppressionDepth, 0, 'S6-04: Depth must return to 0 when outer completes');
      assert.deepEqual(suppressEvents, [
        { op: 'begin' },
        { op: 'begin' },
        { op: 'end', graceMs: 1_500 },
        { op: 'end', graceMs: 1_500 },
      ]);
      const slowTailMs = ctrl.externalWatcher.suppressVaultUntilMs - Date.now();
      assert.ok(
        slowTailMs > 0 && slowTailMs <= 1_600,
        `S6-R2-01: Slow mutation exit must leave exact <= 1.5s grace tail (got ${slowTailMs}ms)`,
      );

      // Throwing mutation must still decrement depth to 0 and apply 1500ms grace
      suppressEvents.length = 0;
      await assert.rejects(
        () =>
          ctrl.runVaultMutation(async () => {
            assert.equal(ctrl.externalWatcher.vaultSuppressionDepth, 1);
            throw new Error('simulated sidecar mutation failure');
          }),
        /simulated sidecar mutation failure/,
      );
      assert.equal(ctrl.externalWatcher.vaultSuppressionDepth, 0, 'S6-04: Depth must return to 0 on throw');
      assert.deepEqual(suppressEvents, [{ op: 'begin' }, { op: 'end', graceMs: 1_500 }]);

      // 4b. S6-04 + S6-16b: All vault-mutating commands in registerCommands route through runVaultMutation,
      //     and exportBackup uses an absolute defaultUri path
      const cmdDisps = registerCommandsMod.registerCommands(ctrl, 'pnam1609.ag-account-switcher');
      const origShowSaveDialog = ctx.mockVscode.window.showSaveDialog;
      try {
        // addAccountByToken
        suppressEvents.length = 0;
        const epochBeforeTok = ctrl.vaultMutationEpoch;
        ctx.setNextInputBoxResponse('1//0gValidS6Token');
        await ctx.mockVscode.commands.executeCommand('antigravitySwitcher.addAccountByToken');
        assert.ok(ctrl.vaultMutationEpoch > epochBeforeTok, 'S6-01: addAccountByToken must bump vaultMutationEpoch');
        assert.ok(
          suppressEvents.some((e) => e.op === 'begin') &&
            suppressEvents.some((e) => e.op === 'end' && e.graceMs === 1_500),
          'S6-04: addAccountByToken must pair beginVaultSuppression/endVaultSuppression(1500)',
        );
        assert.equal(ctrl.externalWatcher.vaultSuppressionDepth, 0);
        assert.ok(
          ctrl.externalWatcher.suppressVaultUntilMs - Date.now() <= 1_600,
          'S6-R2-01: addAccountByToken must leave <= 1.5s grace tail',
        );

        // captureCurrent
        suppressEvents.length = 0;
        const epochBeforeCap = ctrl.vaultMutationEpoch;
        await ctx.mockVscode.commands.executeCommand('antigravitySwitcher.captureCurrent');
        assert.ok(ctrl.vaultMutationEpoch > epochBeforeCap, 'S6-01: captureCurrent must bump vaultMutationEpoch');
        assert.ok(
          suppressEvents.some((e) => e.op === 'begin') &&
            suppressEvents.some((e) => e.op === 'end' && e.graceMs === 1_500),
          'S6-04: captureCurrent must pair beginVaultSuppression/endVaultSuppression(1500)',
        );
        assert.equal(ctrl.externalWatcher.vaultSuppressionDepth, 0);

        // refreshAll auto-capture
        suppressEvents.length = 0;
        const epochBeforeRef = ctrl.vaultMutationEpoch;
        await ctx.mockVscode.commands.executeCommand('antigravitySwitcher.refreshAll');
        assert.ok(ctrl.vaultMutationEpoch > epochBeforeRef, 'S6-01: refreshAll auto-capture must bump vaultMutationEpoch');
        assert.ok(
          suppressEvents.some((e) => e.op === 'begin') &&
            suppressEvents.some((e) => e.op === 'end' && e.graceMs === 1_500),
          'S6-04: refreshAll auto-capture must pair beginVaultSuppression/endVaultSuppression(1500)',
        );
        assert.equal(ctrl.externalWatcher.vaultSuppressionDepth, 0);

        // importBackup
        suppressEvents.length = 0;
        const epochBeforeImp = ctrl.vaultMutationEpoch;
        ctx.setNextOpenDialogUris([{ fsPath: path.join(os.tmpdir(), 's6-imp.json') }]);
        await ctx.mockVscode.commands.executeCommand('antigravitySwitcher.importBackup');
        assert.ok(ctrl.vaultMutationEpoch > epochBeforeImp, 'S6-01: importBackup must bump vaultMutationEpoch');
        assert.ok(
          suppressEvents.some((e) => e.op === 'begin') &&
            suppressEvents.some((e) => e.op === 'end' && e.graceMs === 1_500),
          'S6-04: importBackup must pair beginVaultSuppression/endVaultSuppression(1500)',
        );
        assert.equal(ctrl.externalWatcher.vaultSuppressionDepth, 0);

        // S6-16b: exportBackup absolute defaultUri
        let capturedSaveOpts = null;
        ctx.mockVscode.window.showSaveDialog = async (opts) => {
          capturedSaveOpts = opts;
          return undefined;
        };
        await ctx.mockVscode.commands.executeCommand('antigravitySwitcher.exportBackup');
        assert.ok(
          capturedSaveOpts?.defaultUri?.fsPath && path.isAbsolute(capturedSaveOpts.defaultUri.fsPath),
          `S6-16: exportBackup defaultUri must be an absolute path, got: ${capturedSaveOpts?.defaultUri?.fsPath}`,
        );
        assert.ok(
          capturedSaveOpts.defaultUri.fsPath.endsWith('antigravity-accounts-backup.json'),
          'S6-16: exportBackup defaultUri must end with antigravity-accounts-backup.json',
        );
      } finally {
        ctx.mockVscode.window.showSaveDialog = origShowSaveDialog;
        for (const d of cmdDisps) d.dispose();
      }

      // 4c. S6-R2-01 (EXT-002): dispose() resets externalWatcher.vaultSuppressionDepth cleanly
      let releaseDisposedMut;
      const disposedMut = ctrl.runVaultMutation(
        () =>
          new Promise((r) => {
            releaseDisposedMut = r;
          }),
      );
      assert.equal(ctrl.externalWatcher.vaultSuppressionDepth, 1, 'Active mutation must hold suppression depth = 1 before dispose');
      ctrl.dispose();
      assert.equal(
        ctrl.externalWatcher.vaultSuppressionDepth,
        0,
        'S6-R2-01: dispose() must reset externalWatcher.vaultSuppressionDepth to 0 immediately',
      );
      releaseDisposedMut();
      await disposedMut;
      assert.equal(ctrl.externalWatcher.vaultSuppressionDepth, 0);
    } finally {
      ctrl.dispose();
      sbProv.dispose();
      exp.dispose();
      sb.dispose();
      out.dispose();
    }
  });

  await test('Audit S6 (S6-05/08/13/16a/17b): Auto-Switch post-await validation, workspace path boundary, OAuth single-flight/dispose guards & externalSync guards', async () => {
    // 1. S6-08: Workspace path normalization & `/` boundary check
    assert.equal(switcherController.normalizeWorkspacePath('C:\\Users\\dev\\proj\\'), 'c:/users/dev/proj');
    assert.equal(switcherController.normalizeWorkspacePath('C:\\'), 'c:/');
    assert.equal(switcherController.normalizeWorkspacePath('/'), '/');
    assert.equal(
      switcherController.isWorkspacePathMatch('C:\\Users\\dev\\proj', 'C:\\Users\\dev\\proj-2'),
      false,
      'S6-08: Sibling workspace prefix proj vs proj-2 must NOT match',
    );
    assert.equal(
      switcherController.isWorkspacePathMatch('/home/dev/proj/', '/home/dev/proj'),
      true,
      'S6-08: Trailing slash must normalize and match exact workspace',
    );
    assert.equal(
      switcherController.isWorkspacePathMatch('/home/dev/proj', '/home/dev/proj/packages/web'),
      true,
      'S6-08: Nested subdirectory must match parent workspace across / boundary',
    );
    assert.equal(switcherController.isWorkspacePathMatch('C:\\', 'C:\\Users\\dev'), true);
    assert.equal(switcherController.isWorkspacePathMatch('/', '/home/dev'), true);

    // 2. S6-17b: pickFallbackAccountAfterDelete excludes disabled accounts
    const activeDel = {
      id: 'del-active',
      email: 'active@example.com',
      channels: ['unified'],
      active_on: ['ide'],
      disabled: false,
      banned: false,
      validation_blocked: false,
      quota: { gemini_pct: 10, claude_pct: 10, is_forbidden: false, last_updated: 1, groups: [] },
    };
    const disabledHigh = {
      id: 'del-disabled',
      email: 'a-disabled@example.com',
      channels: ['unified'],
      active_on: [],
      disabled: true,
      banned: false,
      validation_blocked: false,
      quota: { gemini_pct: 99, claude_pct: 99, is_forbidden: false, last_updated: 1, groups: [] },
    };
    const healthyLower = {
      id: 'del-healthy',
      email: 'z-healthy@example.com',
      channels: ['unified'],
      active_on: [],
      disabled: false,
      banned: false,
      validation_blocked: false,
      quota: { gemini_pct: 40, claude_pct: 40, is_forbidden: false, last_updated: 1, groups: [] },
    };
    assert.equal(
      switcherController.pickFallbackAccountAfterDelete([activeDel, disabledHigh, healthyLower], activeDel.id)?.id,
      healthyLower.id,
      'S6-17: Disabled account must rank behind healthy standby accounts on deletion fallback',
    );

    // 3. S6-05 + S6-08 (pickServerInfo) + S6-13 + S6-16a on real SwitcherController
    const acc1 = {
      id: 's6-as-1',
      email: 'one@example.com',
      channels: ['unified'],
      has_device_profile: true,
      disabled: false,
      banned: false,
      validation_blocked: false,
      active_on: ['ide'],
      last_used: 1_700_000_000,
      quota: { gemini_pct: 12, claude_pct: 80, is_forbidden: false, last_updated: 1_700_000_000, groups: [] },
    };
    const acc2 = {
      id: 's6-as-2',
      email: 'two@example.com',
      channels: ['unified'],
      has_device_profile: true,
      disabled: false,
      banned: false,
      validation_blocked: false,
      active_on: [],
      last_used: 1_700_000_000,
      quota: { gemini_pct: 95, claude_pct: 95, is_forbidden: false, last_updated: 1_700_000_000, groups: [] },
    };

    const recSeen = [];
    let releaseFirstRec = null;
    let switchCount = 0;
    let oauthStarts = 0;
    let releaseOAuth = null;
    let captureCount = 0;
    const quotaIdsCalled = [];
    let currentAccounts = [acc1, acc2];

    const fakeCore = {
      list: async () => ({
        clients: {
          ide: { running: true, active_account_id: acc1.id, active_email: acc1.email },
          classic: { running: false },
          agy: { running: false },
        },
        accounts: structuredClone(currentAccounts),
      }),
      hubStatus: async () => ({
        hubs: [
          { pid: 1, port: 41001, csrf_token: 'wrong-sibling', protocol: 'http', workspace_dir: `${extDir}-2`, running_cascades: 0 },
          { pid: 2, port: 42002, csrf_token: 'right-ws', protocol: 'http', workspace_dir: `${extDir}${path.sep}`, running_cascades: 0 },
        ],
        running_cascades: [],
        primary_user_status: null,
      }),
      refreshQuotas: async (id) => {
        quotaIdsCalled.push(id ?? null);
        return { results: [] };
      },
      recommendFallback: async (opts) => {
        recSeen.push(opts);
        if (recSeen.length === 1) {
          await new Promise((r) => {
            releaseFirstRec = r;
          });
          return {
            should_switch: true,
            active_pct: 12,
            candidate_id: acc2.id,
            candidate_email: acc2.email,
            candidate_pct: 95,
            reason: 'stale threshold 20',
          };
        }
        return {
          should_switch: opts.threshold >= 12,
          active_pct: 12,
          candidate_id: opts.threshold >= 12 ? acc2.id : undefined,
          candidate_email: opts.threshold >= 12 ? acc2.email : undefined,
          candidate_pct: 95,
          reason: 're-evaluated',
        };
      },
      switchAccount: async (id) => {
        switchCount++;
        return { account_id: id, email: acc2.email, initiator_reconnect_required: false, outcomes: [] };
      },
      startOAuthLogin: () => {
        oauthStarts++;
        return {
          promise: new Promise((resolve) => {
            releaseOAuth = resolve;
          }),
          submitManualInput() {},
          cancel() {},
        };
      },
      captureCurrent: async () => {
        captureCount++;
        return {
          captured: [
            { account_id: 'cap-a', email: 'a@example.com', channel: 'unified', source: 'keyring', created: true },
            { account_id: 'cap-b', email: 'b@example.com', channel: 'unified', source: 'cli', created: true },
          ],
          warnings: [],
        };
      },
    };

    ctx.configMap.set('autoSwitchEnabled', true);
    ctx.configMap.set('quotaAlertThreshold', 20);
    ctx.configMap.set('autoSwitchPool', 'gemini');
    ctx.configMap.set('autoCaptureOnStartup', true);

    const cfg = new configStore.ConfigStore({
      globalState: { get: (_k, d) => d, update: async () => undefined },
    });
    const sb = new statusBar.SwitcherStatusBar();
    const out = ctx.mockVscode.window.createOutputChannel('S6GuardsQA');
    const sbProv = new sidebarProvider.SidebarProvider(ctx.mockVscode.Uri.file(extDir), {
      onReady: async () => {},
      onRefresh: async () => {},
      onCaptureCurrent: async () => {},
      onAddAccount: async () => {},
      onAddAccountByToken: async () => {},
      onSwitchAccount: async () => {},
      onReauthAccount: async () => {},
      onAddAccountChannel: async () => {},
      onCopyAccountToken: async () => {},
      onRemoveAccount: async () => {},
      onUpdateAutoSwitch: async () => {},
      onSetActivityRange: async () => {},
      onOpenActivityExplorer: async () => {},
      onSetPollInterval: async () => {},
    });
    const exp = new activityExplorerPanel.ActivityExplorerPanel(ctx.mockVscode.Uri.file(extDir), {
      onReady: async () => {},
      onRefresh: async () => {},
      onSetActivityRange: async () => {},
    });
    const ctrl = new switcherController.SwitcherController(
      fakeCore,
      cfg,
      sb,
      {
        getCachedSummary: () => createDirtyActivitySummary('24h', 0),
        getSummary: async () => createDirtyActivitySummary('24h', 0),
        updateUserPricing: () => undefined,
      },
      sbProv,
      exp,
      out,
    );

    try {
      // S6-05: threshold lowered 20 -> 5 mid-recommendFallback invalidates stale should_switch=true and re-evaluates!
      await ctrl.refreshState(false);
      // Wait for first recommendFallback to pause
      for (let i = 0; i < 40 && !releaseFirstRec; i++) {
        await new Promise((r) => setTimeout(r, 5));
      }
      assert.equal(recSeen.length, 1);
      assert.equal(recSeen[0].threshold, 20);
      // Also verify S6-08 pickServerInfo picked right-ws (42002) over sibling `${extDir}-2` (41001)
      assert.equal(ctrl.lastServerInfo?.port, 42002, 'S6-08: pickServerInfo must skip sibling prefix workspace and match exact trailing-slash workspace');

      ctx.configMap.set('quotaAlertThreshold', 5);
      releaseFirstRec();
      for (let i = 0; i < 40 && (ctrl.autoCheckInFlight || recSeen.length < 2); i++) {
        await new Promise((r) => setTimeout(r, 10));
      }
      assert.equal(recSeen.length, 2, 'S6-05: Changing threshold mid-await must trigger clean re-evaluation');
      assert.equal(recSeen[1].threshold, 5);
      assert.equal(switchCount, 0, 'S6-05: Stale threshold=20 recommendation must NOT execute switch once lowered to 5');

      // S6-05 toast callback: deleting candidate before clicking toast Switch action must safely no-op
      ctx.configMap.set('autoSwitchEnabled', false);
      ctx.configMap.set('quotaAlertThreshold', 20);
      ctrl.lastLowQuotaPromptAt = 0;
      let resolveWarnToast;
      const origShowWarn = ctx.mockVscode.window.showWarningMessage;
      ctx.mockVscode.window.showWarningMessage = () =>
        new Promise((r) => {
          resolveWarnToast = r;
        });
      try {
        await ctrl.refreshState(false);
        for (let i = 0; i < 40 && !resolveWarnToast; i++) {
          await new Promise((r) => setTimeout(r, 10));
        }
        assert.ok(resolveWarnToast, 'Low-quota warning toast must be shown');
        // Delete acc2 from vault state before user clicks the stale toast button
        currentAccounts = [acc1];
        await ctrl.refreshState(false);
        resolveWarnToast(`Switch to ${acc2.email}`);
        await new Promise((r) => setTimeout(r, 20));
        assert.equal(switchCount, 0, 'S6-05: Clicking Switch on a deleted account in a stale toast must safely no-op');
      } finally {
        ctx.mockVscode.window.showWarningMessage = origShowWarn;
      }

      // S6-13: Duplicate concurrent runInteractiveOAuth invokes sidecar strictly ONCE
      const oa1 = ctrl.runInteractiveOAuth('standard');
      const oa2 = ctrl.runInteractiveOAuth('standard');
      await oa2;
      assert.equal(oauthStarts, 1, 'S6-13: Duplicate concurrent runInteractiveOAuth must be ignored by single-flight guard');
      releaseOAuth({ created: true, account: { id: 'oa-1', email: 'oa@example.com', channels: ['standard'] } });
      await oa1;

      // S6-16a: handleExternalSync skips capture when isBusy flips true mid-refreshState(false),
      //         and refreshes ALL accounts when >1 distinct accounts are captured
      const origRefresh = ctrl.refreshState.bind(ctrl);
      ctrl.refreshState = async (fetchFresh, accId) => {
        if (!fetchFresh) {
          ctrl.isBusy = true;
          return fakeCore.list();
        }
        return origRefresh(fetchFresh, accId);
      };
      captureCount = 0;
      await ctrl.handleExternalSync({
        clients: (await fakeCore.list()).clients,
        changedTargets: ['ide'],
        hasUncapturedActive: true,
        vaultChanged: false,
      });
      assert.equal(captureCount, 0, 'S6-16: handleExternalSync must re-check isBusy after refreshState(false) before capturing');
      ctrl.isBusy = false;
      ctrl.refreshState = origRefresh;

      quotaIdsCalled.length = 0;
      await ctrl.handleExternalSync({
        clients: (await fakeCore.list()).clients,
        changedTargets: ['ide'],
        hasUncapturedActive: true,
        vaultChanged: false,
      });
      assert.equal(captureCount, 1);
      assert.deepEqual(
        quotaIdsCalled,
        [null],
        'S6-16: Capturing >1 distinct accounts must refresh all quotas (undefined) rather than only captured[0]',
      );

      // S6-13: Post-dispose timer guard in triggerAntigravityReconnect
      const origGetExt = ctx.mockVscode.extensions.getExtension;
      const origExecCmd = ctx.mockVscode.commands.executeCommand;
      ctx.mockVscode.extensions.getExtension = (id) =>
        id === 'google.google-antigravity'
          ? { isActive: true, exports: { port: undefined } }
          : undefined;
      ctx.mockVscode.commands.executeCommand = async (cmd) => {
        if (cmd === 'antigravity.reconnect') {
          ctrl.dispose();
        }
        return undefined;
      };
      try {
        await ctrl.handlePeerHubReconnect('dispose-race-nonce');
        assert.equal(
          ctrl.reconnectVerifyTimer,
          undefined,
          'S6-13: triggerAntigravityReconnect must NOT schedule reconnectVerifyTimer after dispose()',
        );
      } finally {
        ctx.mockVscode.extensions.getExtension = origGetExt;
        ctx.mockVscode.commands.executeCommand = origExecCmd;
      }
    } finally {
      ctrl.dispose();
      sbProv.dispose();
      exp.dispose();
      sb.dispose();
      out.dispose();
      ctx.configMap.clear();
    }
  });

  await test('Audit S6 (S6-06/07/11/12/17a + S5-03 + S7-03): Claude/3P regex parity, duplicate pool .min() merge, partial-Hub any-pool merge, 6-literal OAuth matcher, scalar fallback & NaN/null safety', () => {
    const future = new Date(Date.now() + 2 * 3600_000).toISOString();

    // 1. S6-07 + S6-11: Claude/3P regex parity + duplicate pool .min() merge
    const merged = cardBuilder.convertRustGroupsToSummary([
      {
        display_name: 'Gemini Pro',
        buckets: [
          { bucket_id: 'gp-5h', window: '5h', remaining_fraction: 0.8, reset_time: future },
          { bucket_id: 'gp-7d', window: '7d', remaining_fraction: 0.9, reset_time: future },
        ],
      },
      {
        display_name: 'Gemini Flash',
        buckets: [
          { bucket_id: 'gf-5h', window: '5h', remaining_fraction: 0.04, reset_time: future },
          { bucket_id: 'gf-7d', window: '7d', remaining_fraction: 0.55, reset_time: future },
        ],
      },
      {
        display_name: 'Anthropic Opus',
        buckets: [{ bucket_id: 'op-5h', window: '5h', remaining_fraction: 0.72, reset_time: future }],
      },
      {
        display_name: 'Third-Party Haiku',
        buckets: [
          { bucket_id: 'hk-5h', window: '5h', remaining_fraction: 0.06, reset_time: future },
          { bucket_id: 'hk-7d', window: 'weekly', remaining_fraction: 0.41, reset_time: future },
        ],
      },
    ]);
    assert.equal(merged.length, 2, 'S6-11: Duplicate Gemini & Claude/3P groups must collapse to 2 unique pools');
    assert.equal(merged[0].shortName, 'Gemini');
    assert.equal(merged[0].fiveHour?.percentage, 4, 'S6-11: Merged Gemini 5h must retain lowest percentage (4%)');
    assert.equal(merged[0].weekly?.percentage, 55, 'S6-11: Merged Gemini 7d must retain lowest percentage (55%)');
    assert.equal(merged[1].shortName, 'Claude / 3P', 'S6-07: Anthropic / Third-Party / Opus / Haiku must classify as Claude / 3P');
    assert.equal(merged[1].fiveHour?.percentage, 6, 'S6-11: Merged Claude/3P 5h must retain lowest percentage (6%)');
    assert.equal(merged[1].weekly?.percentage, 41);

    // 2. S6-17a: Non-finite remaining_fraction safely clamps to 0 (never NaN)
    const nanGroups = cardBuilder.convertRustGroupsToSummary([
      {
        display_name: 'Gemini',
        buckets: [
          { bucket_id: 'g-nan', window: '5h', remaining_fraction: Number.NaN, reset_time: '' },
          { bucket_id: 'g-inf', window: '7d', remaining_fraction: Number.POSITIVE_INFINITY, reset_time: '' },
        ],
      },
    ]);
    assert.equal(nanGroups[0].fiveHour?.percentage, 0, 'S6-17: NaN remaining_fraction must clamp to 0');
    assert.equal(nanGroups[0].weekly?.percentage, 0, 'S6-17: Infinite remaining_fraction must clamp to 0');

    // 3. S6-06 + S6-07 (live Hub): partial Hub telemetry with pool === 'any' merges complementary stored pool
    const nowSec = Math.floor(Date.now() / 1000);
    const partialStoredAcc = {
      id: 'partial-1',
      email: 'partial@example.com',
      channels: ['unified'],
      has_device_profile: true,
      disabled: false,
      banned: false,
      validation_blocked: false,
      active_on: ['ide'],
      last_used: nowSec,
      quota: {
        gemini_pct: 80,
        claude_pct: 3,
        last_updated: nowSec - 60,
        is_forbidden: false,
        groups: [
          { display_name: 'Gemini', buckets: [{ bucket_id: 'g-5h', window: '5h', remaining_fraction: 0.8, reset_time: '' }] },
          { display_name: 'Claude / 3P', buckets: [{ bucket_id: 'c-5h', window: '5h', remaining_fraction: 0.03, reset_time: '' }] },
        ],
      },
    };
    const geminiOnlyHub = {
      userStatus: {
        email: 'partial@example.com',
        cascadeModelConfigData: {
          clientModelConfigs: [
            { label: 'Gemini 3.1 Pro', quotaInfo: { remainingFraction: 0.8 } },
          ],
        },
      },
    };
    assert.equal(
      cardBuilder.resolveLiveActivePoolPct(partialStoredAcc, geminiOnlyHub, Date.now(), 'any'),
      3,
      'S6-06: pool="any" with Gemini-only live Hub must preserve depleted stored Claude 3% instead of returning 80%',
    );

    const sonnetOnlyHub = {
      userStatus: {
        email: 'partial@example.com',
        cascadeModelConfigData: {
          clientModelConfigs: [
            { label: 'Sonnet 4.6', quotaInfo: { remainingFraction: 0.11 } },
          ],
        },
      },
    };
    assert.equal(
      cardBuilder.resolveLiveActivePoolPct(partialStoredAcc, sonnetOnlyHub, Date.now(), 'claude'),
      11,
      'S6-07: Live Hub Sonnet model without "claude" substring must match Claude / 3P pool',
    );

    // 4. S6-12: All 6 Rust terminal OAuth literals render Session expired (not Access forbidden)
    const terminalReasons = [
      'HTTP 400: invalid_grant',
      'Token has been expired or revoked.',
      'OAuth error: unauthorized_client',
      'OAuth error: invalid_client',
      'Token endpoint rejected grant (400): bad request',
      'Token endpoint rejected grant (401): unauthorized',
    ];
    for (const reason of terminalReasons) {
      assert.equal(cardBuilder.isTerminalOAuthRefreshReason(reason), true, `S6-12: Expected terminal OAuth match for "${reason}"`);
      assert.equal(switcherController.looksLikeOAuthTokenRefreshFailure(reason), true);
      const [card] = cardBuilder.buildAccountCardsFromRust({
        list: {
          clients: { ide: { running: false }, classic: { running: false }, agy: { running: false } },
          accounts: [
            {
              id: 'exp-1',
              email: 'exp@example.com',
              name: null, // S5-03 null-safety probe
              channels: ['unified'],
              has_device_profile: true,
              disabled: false,
              banned: false,
              validation_blocked: false,
              active_on: [],
              last_used: nowSec,
              quota: { is_forbidden: true, forbidden_reason: reason, last_updated: nowSec, groups: [] },
            },
          ],
        },
        localData: null,
        localDataAt: 0,
        activeEmailRaw: '',
      });
      assert.equal(card.errorMessage, 'Session expired · Re-authentication required', `S6-12: Wrong alert message for "${reason}"`);
      assert.equal(card.name, undefined, 'S5-03: null account.name must coerce to undefined');
      assert.deepEqual(card.quotaGroups, [], 'Forbidden empty-groups account must not synthesize scalar pools');
    }
    assert.equal(cardBuilder.isTerminalOAuthRefreshReason('PERMISSION_DENIED'), false);

    // 5. S7-03: Scalar gemini_pct / claude_pct fallback when quota.groups is empty (before live Hub fallback)
    const [scalarCard] = cardBuilder.buildAccountCardsFromRust({
      list: {
        clients: { ide: { running: false }, classic: { running: false }, agy: { running: false } },
        accounts: [
          {
            id: 'scalar-1',
            email: 'scalar@example.com',
            channels: ['unified'],
            has_device_profile: true,
            disabled: false,
            banned: false,
            validation_blocked: false,
            active_on: ['ide'],
            last_used: nowSec,
            quota: {
              gemini_pct: 63,
              claude_pct: 18,
              is_forbidden: false,
              last_updated: nowSec,
              groups: [],
            },
          },
        ],
      },
      localData: {
        userStatus: {
          email: 'scalar@example.com',
          cascadeModelConfigData: {
            clientModelConfigs: [{ label: 'Gemini 3.1 Pro', quotaInfo: { remainingFraction: 0.99 } }],
          },
        },
      },
      localDataAt: Date.now(),
      activeEmailRaw: 'scalar@example.com',
    });
    assert.equal(scalarCard.quotaGroups?.length, 2, 'S7-03: Empty quota.groups must fall back to scalar gemini_pct & claude_pct');
    assert.equal(scalarCard.quotaGroups?.[0].shortName, 'Gemini');
    assert.equal(scalarCard.quotaGroups?.[0].fiveHour?.percentage, 63);
    assert.equal(scalarCard.quotaGroups?.[1].shortName, 'Claude / 3P');
    assert.equal(scalarCard.quotaGroups?.[1].fiveHour?.percentage, 18);
  });

  await test('Audit S6 (S6-09/10/14/15): ActivityService atomic temp cleanup, mid-flight forceScan upgrade, mixed-case pricing & LiteLLM backoff/sandbox guard', async () => {
    // 1. S6-09 + S6-10 + S6-15 on loopback LS server
    let metaCalls = 0;
    const lsServer = http.createServer((req, res) => {
      let reqBody = '';
      req.on('data', (chunk) => {
        reqBody += chunk.toString('utf8');
      });
      req.on('end', () => {
        const parsedBody = reqBody ? JSON.parse(reqBody) : {};
        if (req.url?.endsWith('/GetUserTrajectoryDescriptions')) {
          res.writeHead(200, { 'Content-Type': 'application/json' });
          res.end(JSON.stringify({ trajectoryDescriptions: [{ cascadeId: 's6-c1', title: 'S6 Convo' }] }));
          return;
        }
        if (req.url?.endsWith('/GetCascadeTrajectoryGeneratorMetadata')) {
          if ((parsedBody.generator_metadata_offset ?? 0) > 0) {
            res.writeHead(200, { 'Content-Type': 'application/json' });
            res.end(JSON.stringify({ generatorMetadata: [] }));
            return;
          }
          metaCalls++;
          res.writeHead(200, { 'Content-Type': 'application/json' });
          res.end(
            JSON.stringify({
              generatorMetadata: [
                {
                  chatModel: {
                    responseModel: 'MODEL_ANTHROPIC_CLAUDE_SONNET_4_6',
                    chatStartMetadata: { createdAt: new Date().toISOString() },
                    usage: {
                      responseId: `r-${metaCalls}`,
                      inputTokens: 1_000_000,
                      outputTokens: 0,
                      cacheReadTokens: 0,
                    },
                  },
                },
              ],
            }),
          );
          return;
        }
        res.writeHead(200, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify({ steps: [] }));
      });
    });

    const lsPort = await new Promise((resolve, reject) => {
      lsServer.listen(0, '127.0.0.1', () => {
        const addr = lsServer.address();
        resolve(typeof addr === 'object' && addr ? addr.port : 0);
      });
      lsServer.on('error', reject);
    });

    const tempDir = fs.mkdtempSync(path.join(os.tmpdir(), 'ag-qa-s6-act-'));
    const endpoint = { port: lsPort, csrfToken: 's6-csrf', protocol: 'http' };
    const fixedMtime = Date.now();
    let releaseCatalog = null;
    let holdNextCatalog = false;

    const fakeCore = {
      convCatalog: async () => {
        if (holdNextCatalog) {
          holdNextCatalog = false;
          await new Promise((r) => {
            releaseCatalog = r;
          });
        }
        return { items: [{ id: 's6-c1', title: 'S6 Convo', mtime_ms: fixedMtime }] };
      },
    };

    try {
      litellmPricing.resetPricingCatalogForTests();
      const actSvc = new activityService.ActivityService(fakeCore, { fsPath: tempDir });

      // S6-15: Mixed-case modelPricing override must take effect (1M input @ $100/1M = $100 exact)
      actSvc.updateUserPricing({ '  Claude-Sonnet-4.6  ': { input: 100, output: 200, cache: 10 } });
      const firstSum = await actSvc.getSummary('7d', endpoint, false);
      assert.equal(metaCalls, 1);
      assert.equal(
        firstSum.estimatedCostUsd,
        100,
        'S6-15: Mixed-case modelPricing override must normalize to lowercase and override bundled $3/1M rate',
      );

      // S6-10: Mid-flight forceScan=true arriving during non-forced scan MUST trigger a forced follow-up scan
      holdNextCatalog = true;
      const nonForcedP = actSvc.getSummary('7d', endpoint, false);
      for (let i = 0; i < 40 && !releaseCatalog; i++) {
        await new Promise((r) => setTimeout(r, 5));
      }
      assert.ok(releaseCatalog, 'Non-forced scan must be paused inside convCatalog');
      const forcedP = actSvc.getSummary('7d', endpoint, true);
      releaseCatalog();
      await Promise.all([nonForcedP, forcedP]);
      assert.equal(
        metaCalls,
        2,
        'S6-10: forceScan=true arriving during an in-flight non-forced scan must queue and execute a forced rescan',
      );

      // S6-09: Unique temp paths leave zero orphaned .tmp files even when rename fails
      const leftoversOk = fs.readdirSync(tempDir).filter((f) => f.includes('.tmp'));
      assert.deepEqual(leftoversOk, [], 'S6-09: Successful atomic cache write must leave 0 .tmp files');

      const failDir = fs.mkdtempSync(path.join(os.tmpdir(), 'ag-qa-s6-act-fail-'));
      try {
        // Blocking cache target with a directory forces fs.rename to fail reliably on all OSes
        fs.mkdirSync(path.join(failDir, 'activity-cache-v2.json'));
        const failingSvc = new activityService.ActivityService(fakeCore, { fsPath: failDir });
        await failingSvc.getSummary('7d', endpoint, true);
        const leftoversFail = fs.readdirSync(failDir).filter((f) => f.includes('.tmp'));
        assert.deepEqual(
          leftoversFail,
          [],
          'S6-09: Failed saveCache rename must unlink unique .tmp file instead of leaking orphans',
        );
      } finally {
        fs.rmSync(failDir, { recursive: true, force: true, maxRetries: 3 });
      }
    } finally {
      lsServer.closeAllConnections?.();
      lsServer.close();
      fs.rmSync(tempDir, { recursive: true, force: true, maxRetries: 3 });
    }

    // 2. S6-14: LiteLLM 15-minute failure backoff after 6h staleness & sandbox guard inside refreshCatalogOnce
    const origFetch = globalThis.fetch;
    const origDateNow = Date.now;
    const prevSandboxEnv = process.env.AG_SWITCHER_SANDBOX_ROOT;
    delete process.env.AG_SWITCHER_SANDBOX_ROOT;
    let fakeNow = 1_750_000_000_000;
    let fetchCalls = 0;
    let fetchMode = 'ok';
    try {
      Date.now = () => fakeNow;
      litellmPricing.resetPricingCatalogForTests();
      globalThis.fetch = async () => {
        fetchCalls++;
        if (fetchMode === 'fail') {
          return { ok: false, status: 503, json: async () => ({}) };
        }
        return {
          ok: true,
          status: 200,
          json: async () => ({
            'vertex_ai/gemini-3.1-pro': {
              mode: 'chat',
              input_cost_per_token: 0.000002,
              output_cost_per_token: 0.000012,
            },
          }),
        };
      };

      await litellmPricing.initPricingCatalog();
      assert.equal(fetchCalls, 1);

      // Advance past 6-hour staleness window while offline
      fetchMode = 'fail';
      fakeNow += 21_600_000 + 10_000;
      assert.ok(litellmPricing.resolveLiteLlmPricing('gemini-3.1-pro'));
      await new Promise((r) => setTimeout(r, 10));
      assert.equal(fetchCalls, 2, 'Stale catalog past 6h should attempt one background refresh');

      // Within 15-minute failure backoff: repeated lookups MUST NOT spam fetch()
      fakeNow += 30_000;
      for (let i = 0; i < 5; i++) {
        litellmPricing.resolveLiteLlmPricing('gemini-3.1-pro');
      }
      await new Promise((r) => setTimeout(r, 10));
      assert.equal(fetchCalls, 2, 'S6-14: 15-minute failure backoff must suppress repeated failing fetches');

      // Past 15-minute backoff: retries once
      fakeNow += 900_000 + 5_000;
      litellmPricing.resolveLiteLlmPricing('gemini-3.1-pro');
      await new Promise((r) => setTimeout(r, 10));
      assert.equal(fetchCalls, 3, 'S6-14: Catalog refresh should retry once after 15-minute backoff expires');

      // With AG_SWITCHER_SANDBOX_ROOT set: refreshCatalogOnce must short-circuit with zero network fetch
      process.env.AG_SWITCHER_SANDBOX_ROOT = path.join(os.tmpdir(), 'ag-s6-sandbox-guard');
      fakeNow += 900_000 + 5_000;
      litellmPricing.resolveLiteLlmPricing('gemini-3.1-pro');
      await new Promise((r) => setTimeout(r, 10));
      assert.equal(fetchCalls, 3, 'S6-14: AG_SWITCHER_SANDBOX_ROOT must block outbound fetch inside refreshCatalogOnce');
    } finally {
      Date.now = origDateNow;
      globalThis.fetch = origFetch;
      litellmPricing.resetPricingCatalogForTests();
      if (prevSandboxEnv === undefined) {
        delete process.env.AG_SWITCHER_SANDBOX_ROOT;
      } else {
        process.env.AG_SWITCHER_SANDBOX_ROOT = prevSandboxEnv;
      }
    }
  });

  // === Audit S7 Regression Tests ===
  await test('Audit S7 (S7-02, S7-03, S7-04, S7-11): StatusBar live Hub fallback, setLocalData startup guard, setLoading preservation, past reset filter & SVG email clipPath/alt sanitization', () => {
    const decodeSvg = (mdVal) => {
      const m = mdVal.match(/src="data:image\/svg\+xml;base64,([A-Za-z0-9+/=]+)"/);
      assert.ok(m, 'Tooltip must contain base64 SVG');
      return Buffer.from(m[1], 'base64').toString('utf8');
    };

    // S7-02 & S7-11: Past reset_time never renders "Resets in Reset"; email clipPath & alt newline sanitization
    const pastIso = new Date(Date.now() - 120_000).toISOString();
    const pastFixture = createDirtyStressList(0);
    pastFixture.accounts[0].email = 'MMMMMWWWWW.wide@corp.example\r\ninjected-line';
    pastFixture.accounts[0].quota.groups = [
      {
        display_name: 'Gemini',
        buckets: [
          { bucket_id: 'g-5h', window: '5h', remaining_fraction: 1.0, reset_time: pastIso },
          { bucket_id: 'g-wk', window: '7d', remaining_fraction: 0.4, reset_time: pastIso },
        ],
      },
      {
        display_name: 'Claude / 3P',
        buckets: [
          { bucket_id: 'c-5h', window: '5h', remaining_fraction: 0.45, reset_time: pastIso },
        ],
      },
    ];
    const pastMd = ctx.mods.statusBarTooltip.buildStreamlinedTooltip(
      pastFixture.accounts[0],
      pastFixture,
      5,
      { themeKind: 2 },
    );
    const pastSvg = decodeSvg(pastMd.value);
    assert.ok(!pastSvg.includes('Resets in Reset'), 'Past reset_time must NEVER render "Resets in Reset"');
    assert.ok(!pastMd.value.includes('resets in Reset'), 'Alt text must NEVER contain "resets in Reset"');
    assert.ok(pastSvg.includes('>Ready<'), '100% bucket with elapsed reset_time must render "Ready"');
    assert.ok(pastSvg.includes('>—<'), 'Sub-100% bucket with elapsed reset_time must render "—"');
    assert.ok(
      pastSvg.includes('<clipPath id="ag-email-clip">') &&
        pastSvg.includes('clip-path="url(#ag-email-clip)"'),
      'Header email must be clipped via SVG <clipPath id="ag-email-clip">',
    );
    const altMatch = pastMd.value.match(/alt="([^"]*)"/);
    assert.ok(altMatch, 'Tooltip <img> must include alt attribute');
    assert.equal(/[\r\n]/.test(altMatch[1]), false, 'Tooltip alt attribute must strip CR/LF newlines');

    // S7-03 & S7-04: Startup setLocalData guard, live Hub fallback, and setLoading preservation
    const prevCount = ctx.statusBarItemsCreated.length;
    const sb = new statusBar.SwitcherStatusBar();
    const item = ctx.statusBarItemsCreated[prevCount];
    assert.equal(item.text, '$(ag-switcher-logo) 5h: — · 7d: —');

    // Startup setLocalData before first update() must NOT flash "Sign In"
    const liveEmail = 'live.hub.only@example.com';
    const liveLocal = {
      userStatus: {
        email: liveEmail,
        userTier: { id: 'g1-pro-tier', name: 'Google AI Pro' },
        cascadeModelConfigData: {
          clientModelConfigs: [
            {
              label: 'Gemini 3.1 Pro',
              modelOrAlias: { model: 'MODEL_GOOGLE_GEMINI_3_1_PRO' },
              quotaInfo: {
                remainingFraction: 0.85,
                resetTime: new Date(Date.now() + 3 * 3600_000).toISOString(),
              },
            },
            {
              label: 'Claude Sonnet 4.6',
              modelOrAlias: { model: 'MODEL_ANTHROPIC_CLAUDE_SONNET_4_6' },
              quotaInfo: {
                remainingFraction: 0.2,
                resetTime: new Date(Date.now() + 2 * 3600_000).toISOString(),
              },
            },
            {
              label: 'Tab Autocomplete',
              modelId: 'tab_autocomplete',
              quotaInfo: { remainingFraction: 0.01 },
            },
          ],
        },
      },
    };
    sb.setLocalData(liveLocal);
    assert.equal(
      item.text,
      '$(ag-switcher-logo) 5h: — · 7d: —',
      'setLocalData() before first list update must NOT flash "Sign In"',
    );

    const noQuotaList = {
      clients: {
        ide: { running: true, active_account_id: 'acc-live-01', active_email: liveEmail },
        classic: { running: false },
        agy: { running: true, active_account_id: 'acc-live-01', active_email: liveEmail },
      },
      accounts: [
        {
          id: 'acc-live-01',
          email: liveEmail,
          channels: ['unified'],
          has_device_profile: false,
          disabled: false,
          banned: false,
          validation_blocked: false,
          active_on: ['ide', 'agy'],
          last_used: Math.floor(Date.now() / 1000),
          quota: undefined,
        },
      ],
    };
    sb.update(noQuotaList, 5);
    assert.equal(
      item.text,
      '$(ag-switcher-logo) 5h: 85%',
      'StatusBar must fall back to matching live Hub Gemini 5h quota when stored quota is absent',
    );
    const liveSvg = decodeSvg(item.tooltip.value);
    assert.ok(liveSvg.includes('>Pro<'), 'Hover SVG must resolve live Hub userTier badge');
    assert.ok(liveSvg.includes('>85%<') && liveSvg.includes('>20%<'), 'Hover SVG must render live Hub Gemini & Claude pools');
    assert.ok(!liveSvg.includes('Waiting for quota data'), 'Hover SVG must not show Waiting placeholder when live Hub has pools');

    // Non-matching localData email must NOT bleed live Hub quotas into a different account
    const mismatchList = structuredClone(noQuotaList);
    mismatchList.accounts[0].email = 'different.user@example.com';
    mismatchList.clients.ide.active_email = 'different.user@example.com';
    mismatchList.clients.agy.active_email = 'different.user@example.com';
    const mismatchMd = ctx.mods.statusBarTooltip.buildStreamlinedTooltip(
      mismatchList.accounts[0],
      mismatchList,
      5,
      { localData: liveLocal, themeKind: 2 },
    );
    assert.ok(
      decodeSvg(mismatchMd.value).includes('Waiting for quota data'),
      'Mismatched localData email must NOT leak live Hub quotas into another account',
    );

    // S7-04: setLoading() must survive setLocalData(), setAutoSwitchConfig() & theme changes until update()
    sb.setLoading('Switching…');
    assert.equal(item.text, '$(sync~spin) Switching…');
    sb.setLocalData(liveLocal);
    sb.setAutoSwitchConfig({ enabled: true, threshold: 10, pool: 'gemini' });
    ctx.setMockColorThemeKind(1);
    assert.equal(
      item.text,
      '$(sync~spin) Switching…',
      'Loading spinner must NOT be clobbered by setLocalData/setAutoSwitchConfig/theme changes',
    );
    assert.equal(item.backgroundColor, undefined);
    ctx.setMockColorThemeKind(2);
    sb.update(noQuotaList, 5);
    assert.equal(item.text, '$(ag-switcher-logo) 5h: 85%', 'update() must clear loading state and render latest quota');
    sb.dispose();
  });

  await test('Audit S7 (S7-13, S7-14): Provider unhandled-rejection guards, Explorer setError snapshot mirror & per-pool mute isolation', async () => {
    // S7-13: SidebarProvider catches rejecting actions & postMessage failures with redacted logs
    const sidebarLogs = [];
    let visibilityCb = null;
    let msgCb = null;
    const provider = new sidebarProvider.SidebarProvider(
      ctx.mockVscode.Uri.file(extDir),
      {
        onReady: async () => {},
        onRefresh: async () => {
          throw new Error('refresh boom ya29.a0SECRET_SIDEBAR_LEAK');
        },
        onCaptureCurrent: async () => {},
        onAddAccount: async () => {},
        onAddAccountByToken: async () => {},
        onSwitchAccount: async () => {
          throw new Error('switch boom 1//0gSECRET_REFRESH_LEAK');
        },
        onReauthAccount: async () => {},
        onAddAccountChannel: async () => {},
        onCopyAccountToken: async () => {},
        onRemoveAccount: async () => {},
        onUpdateAutoSwitch: async () => {},
        onSetActivityRange: async () => {},
        onOpenActivityExplorer: async () => {},
        onSetPollInterval: async () => {},
      },
      (line) => sidebarLogs.push(line),
    );
    const mockView = {
      visible: true,
      webview: {
        cspSource: 'vscode-webview://test',
        html: '',
        options: undefined,
        asWebviewUri: (u) => u,
        postMessage: async () => {
          throw new Error('webview disposed mid-post');
        },
        onDidReceiveMessage: (cb, _t, disposables) => {
          msgCb = cb;
          const d = { dispose() {} };
          disposables?.push(d);
          return d;
        },
      },
      onDidChangeVisibility: (cb, _t, disposables) => {
        visibilityCb = cb;
        const d = { dispose() {} };
        disposables?.push(d);
        return d;
      },
      onDidDispose: (_cb, _t, disposables) => {
        const d = { dispose() {} };
        disposables?.push(d);
        return d;
      },
    };
    provider.resolveWebviewView(mockView);
    visibilityCb();
    msgCb({ type: 'switchAccount', accountId: 'acc-1' });
    await new Promise((r) => setTimeout(r, 20));
    const joinedSidebarLogs = sidebarLogs.join('\n');
    assert.ok(joinedSidebarLogs.includes('Unhandled refresh error'), 'SidebarProvider must catch and log onRefresh rejections');
    assert.ok(joinedSidebarLogs.includes('Unhandled message error'), 'SidebarProvider must catch and log handleMessage rejections');
    assert.equal(joinedSidebarLogs.includes('SECRET_SIDEBAR_LEAK'), false, 'Logged errors must redact access tokens');
    assert.equal(joinedSidebarLogs.includes('SECRET_REFRESH_LEAK'), false, 'Logged errors must redact refresh tokens');
    provider.dispose();

    // S7-13: ActivityExplorerPanel.setError() persists into latestSnapshot across ready handshake & catches rejecting actions
    const explorerLogs = [];
    const explorer = new activityExplorerPanel.ActivityExplorerPanel(
      ctx.mockVscode.Uri.file(extDir),
      {
        onReady: async () => {},
        onRefresh: async () => {
          throw new Error('explorer refresh ya29.a0SECRET_EXPLORER_LEAK');
        },
        onSetActivityRange: async () => {},
      },
      (line) => explorerLogs.push(line),
    );
    const snap = {
      accountCards: [],
      autoSwitch: { enabled: false, threshold: 5, pool: 'any' },
      activity: createDirtyActivitySummary('7d', 2),
      pollIntervalMs: 60_000,
      lastUpdatedMs: Date.now(),
      errorBanner: null,
    };
    explorer.show(snap);
    const panel = ctx.createdPanels[ctx.createdPanels.length - 1];
    explorer.setError('Explorer transient failure');
    panel.postedMessages.length = 0;
    panel.simulateMessage({ type: 'ready' });
    panel.simulateMessage({ type: 'refresh' });
    await new Promise((r) => setTimeout(r, 20));
    const readySnapshotMsg = panel.postedMessages.find((m) => m.type === 'snapshot');
    assert.equal(
      readySnapshotMsg?.snapshot?.errorBanner,
      'Explorer transient failure',
      'Explorer ready handshake must preserve errorBanner set via setError()',
    );
    assert.ok(
      explorerLogs.some((l) => l.includes('Unhandled message error') && !l.includes('SECRET_EXPLORER_LEAK')),
      'ActivityExplorerPanel must catch & redact action errors',
    );
    panel.dispose();
    explorer.dispose();

    // S7-14: Per-pool low-quota mute isolation — healthy pool rollover must NOT unmute depleted pool
    const tGem1 = '2027-01-01T20:00:00.000Z';
    const tGem2 = '2027-01-02T01:00:00.000Z';
    const tClaude1 = '2027-01-01T19:00:00.000Z';
    const tClaude2 = '2027-01-02T00:00:00.000Z';
    const baseAcc = createDirtyStressList(0).accounts[0];
    baseAcc.quota.groups = [
      {
        display_name: 'Claude / 3P',
        buckets: [{ bucket_id: 'c-5h', window: '5h', remaining_fraction: 0.03, reset_time: tClaude1 }],
      },
      {
        display_name: 'Gemini',
        buckets: [{ bucket_id: 'g-5h', window: '5h', remaining_fraction: 0.94, reset_time: tGem1 }],
      },
    ];
    const muted = alerts.withMutedAccount({}, baseAcc, 1_000_000);
    assert.equal(muted[baseAcc.id].windowKey, `c-5h:${tClaude1}`, 'Mute key must target only the depleted/low 5h bucket');

    // Healthy Gemini pool rolls over while Claude stays depleted -> MUST stay muted!
    const healthyRolled = structuredClone(baseAcc);
    healthyRolled.quota.groups[1].buckets[0].reset_time = tGem2;
    assert.equal(
      alerts.isLowQuotaAlertMuted(muted, healthyRolled, 1_001_000),
      true,
      'Rollover of unrelated healthy Gemini 5h window must NOT break active mute for depleted Claude',
    );

    // Depleted Claude pool rolls over -> MUST unmute!
    const lowRolled = structuredClone(baseAcc);
    lowRolled.quota.groups[0].buckets[0].reset_time = tClaude2;
    assert.equal(
      alerts.isLowQuotaAlertMuted(muted, lowRolled, 1_001_000),
      false,
      'Rollover of depleted Claude 5h window must unmute',
    );

    // Newly depleted Gemini pool (2% < 3%) while only Claude was muted -> MUST unmute to warn!
    const geminiNewlyDepleted = structuredClone(baseAcc);
    geminiNewlyDepleted.quota.groups[1].buckets[0].remaining_fraction = 0.02;
    assert.equal(
      alerts.isLowQuotaAlertMuted(muted, geminiNewlyDepleted, 1_001_000),
      false,
      'A different pool newly depleting must unmute to notify the user',
    );

    // Legacy multi-bucket persisted key remains compatible when healthy pool rolls over
    const legacyMuteMap = {
      [baseAcc.id]: { mutedAt: 1_000_000, windowKey: `c-5h:${tClaude1}|g-5h:${tGem1}` },
    };
    assert.equal(alerts.isLowQuotaAlertMuted(legacyMuteMap, healthyRolled, 1_001_000), true);
    assert.equal(alerts.isLowQuotaAlertMuted(legacyMuteMap, lowRolled, 1_001_000), false);
  });

  await test('PR 6 UX & Diagnostics (Suite A): statusBarPool 5 modes, Hover pace ETA, accountLabels, pool-aware QuickPick & active-noop, switchNextHealthy, Logger ring buffer, redactDiagnosticReport & copyDiagnostics/reportIssue', async () => {
    // 1. All 5 statusBarPool modes + auto+any Claude 0% errorBackground
    const baseList = createDirtyStressList(0);
    const active0 = baseList.accounts[0];
    // Case: Gemini 100% / 90%, Claude 0% / 50%
    active0.quota.gemini_pct = 100;
    active0.quota.claude_pct = 0;
    active0.quota.groups[0].buckets[0].remaining_fraction = 0;
    active0.quota.groups[0].buckets[1].remaining_fraction = 0.5;
    active0.quota.groups[1].buckets[0].remaining_fraction = 1.0;
    active0.quota.groups[1].buckets[1].remaining_fraction = 0.9;

    const sb = new statusBar.SwitcherStatusBar();
    const item = ctx.statusBarItemsCreated[ctx.statusBarItemsCreated.length - 1];
    sb.setAutoSwitchConfig({ enabled: false, threshold: 5, pool: 'any' });
    sb.setStatusBarPool('auto');
    sb.update(baseList, 5);
    assert.equal(
      item.text,
      '$(ag-switcher-logo) C 5h: 0% · 7d: 50%',
      'statusBarPool="auto" + autoSwitchPool="any" must surface Claude 0% bottleneck even when Gemini is 100%',
    );
    assert.equal(
      item.backgroundColor?.id,
      'statusBarItem.errorBackground',
      'Claude 0% under auto+any must trigger errorBackground so Claude-primary users never miss depletion',
    );

    // statusBarPool="gemini" ignores Claude 0%
    sb.setStatusBarPool('gemini');
    assert.equal(item.text, '$(ag-switcher-logo) 5h: 100% · 7d: 90%');
    assert.equal(item.backgroundColor, undefined);

    // statusBarPool="claude" shows C 5h/7d and drives background from Claude
    sb.setStatusBarPool('claude');
    assert.equal(item.text, '$(ag-switcher-logo) C 5h: 0% · 7d: 50%');
    assert.equal(item.backgroundColor?.id, 'statusBarItem.errorBackground');

    // statusBarPool="both" renders compact G/C 5h summary driven by min(g5, c5)
    sb.setStatusBarPool('both');
    assert.equal(item.text, '$(ag-switcher-logo) G 100% · C 0%');
    assert.equal(item.backgroundColor?.id, 'statusBarItem.errorBackground');

    // statusBarPool="iconOnly" renders bare icon + alert background off active autoSwitchPool
    sb.setStatusBarPool('iconOnly');
    assert.equal(item.text, '$(ag-switcher-logo)');
    assert.equal(item.backgroundColor?.id, 'statusBarItem.errorBackground');
    sb.setAutoSwitchConfig({ enabled: false, threshold: 5, pool: 'gemini' });
    assert.equal(item.text, '$(ag-switcher-logo)');
    assert.equal(item.backgroundColor, undefined, 'iconOnly with autoSwitchPool=gemini must follow Gemini (100%)');

    // statusBarPool="auto" with autoSwitchPool="claude" -> C 5h · 7d
    sb.setStatusBarPool('auto');
    sb.setAutoSwitchConfig({ enabled: false, threshold: 5, pool: 'claude' });
    assert.equal(item.text, '$(ag-switcher-logo) C 5h: 0% · 7d: 50%');
    assert.equal(item.backgroundColor?.id, 'statusBarItem.errorBackground');

    // Blocked account overrides iconOnly with Verify + errorBackground
    sb.setStatusBarPool('iconOnly');
    const blockedOnly = structuredClone(baseList);
    blockedOnly.accounts[0].validation_blocked = true;
    sb.update(blockedOnly, 5);
    assert.equal(item.text, '$(ag-switcher-logo) Verify');
    assert.equal(item.backgroundColor?.id, 'statusBarItem.errorBackground');
    sb.dispose();

    // 2. Hover Tooltip Window Pace / Exhaustion ETA math & SVG rendering
    const fixedNow = Date.parse('2027-01-02T12:00:00.000Z');
    // 60m elapsed (240m until reset), 80% used (20% left) -> burn=80/60=1.333%/m -> eta=15m < 240m
    const fastPace = ctx.mods.statusBarTooltip.computeWindowPaceEta(
      20,
      new Date(fixedNow + 240 * 60_000).toISOString(),
      fixedNow,
    );
    assert.ok(fastPace && Math.abs(fastPace.etaMinutes - 15) < 0.01);
    assert.equal(fastPace.label, '~15m left at current pace');

    // Hour+ formatting: 60m elapsed, 40% used (60% left) -> eta=90m < 240m -> "~1h 30m left at current pace"
    const hourPace = ctx.mods.statusBarTooltip.computeWindowPaceEta(
      60,
      new Date(fixedNow + 240 * 60_000).toISOString(),
      fixedNow,
    );
    assert.equal(hourPace?.label, '~1h 30m left at current pace');

    // Boundary rejections: 100%, 0%, elapsed < 5m, exhaustion after reset, reset > 300m, past reset
    assert.equal(ctx.mods.statusBarTooltip.computeWindowPaceEta(100, new Date(fixedNow + 200 * 60_000).toISOString(), fixedNow), null);
    assert.equal(ctx.mods.statusBarTooltip.computeWindowPaceEta(0, new Date(fixedNow + 200 * 60_000).toISOString(), fixedNow), null);
    assert.equal(ctx.mods.statusBarTooltip.computeWindowPaceEta(50, new Date(fixedNow + 297 * 60_000).toISOString(), fixedNow), null, 'elapsedMin < 5 must return null');
    assert.equal(ctx.mods.statusBarTooltip.computeWindowPaceEta(90, new Date(fixedNow + 60 * 60_000).toISOString(), fixedNow), null, 'ETA >= minutesUntilReset must stay quiet');
    assert.equal(ctx.mods.statusBarTooltip.computeWindowPaceEta(50, new Date(fixedNow + 360 * 60_000).toISOString(), fixedNow), null, 'reset > 300m must return null');
    assert.equal(ctx.mods.statusBarTooltip.computeWindowPaceEta(50, new Date(fixedNow - 60_000).toISOString(), fixedNow), null, 'past reset must return null');

    // Render Hover SVG with active burning pool and confirm pace line appears cleanly with isTrusted=false
    const paceList = createDirtyStressList(0);
    paceList.accounts[0].quota.groups[1].buckets[0].remaining_fraction = 0.25;
    paceList.accounts[0].quota.groups[1].buckets[0].reset_time = new Date(Date.now() + 240 * 60_000).toISOString();
    const paceMd = ctx.mods.statusBarTooltip.buildStreamlinedTooltip(paceList.accounts[0], paceList, 5, { themeKind: 2 });
    assert.equal(paceMd.isTrusted, false);
    const paceSvgMatch = paceMd.value.match(/src="data:image\/svg\+xml;base64,([A-Za-z0-9+/=]+)"/);
    assert.ok(paceSvgMatch);
    const paceSvg = Buffer.from(paceSvgMatch[1], 'base64').toString('utf8');
    assert.ok(paceSvg.includes('left at current pace'), 'Hover SVG must render pace indicator when exhausting before reset');

    // 3. ConfigStore statusBarPool & accountLabels clamping + XSS safety
    const cfgStore = new configStore.ConfigStore({
      globalState: { get: (_k, d) => d, update: async () => undefined },
    });
    ctx.configMap.set('statusBarPool', 'bogus-mode');
    assert.equal(cfgStore.getStatusBarPool(), 'auto', 'Invalid statusBarPool must clamp to auto');
    ctx.configMap.set('statusBarPool', 'both');
    assert.equal(cfgStore.getStatusBarPool(), 'both');

    assert.equal(configStore.sanitizeAccountLabel('  Work\t\nPrimary  '), 'Work Primary');
    assert.equal(configStore.sanitizeAccountLabel('A'.repeat(40)).length, 24, 'Account label must clamp to <= 24 chars');
    ctx.configMap.set('accountLabels', {
      '  ALICE@Example.COM ': '  Production Cluster Primary Very Long Name  ',
      'bad-empty@example.com': '   ',
      'num@example.com': 12345,
    });
    const labels = cfgStore.getAccountLabels();
    assert.equal(labels['alice@example.com']?.length, 24);
    assert.equal(labels['bad-empty@example.com'], undefined);
    assert.equal(labels['num@example.com'], undefined);
    await cfgStore.setAccountLabel('ALICE@Example.COM', 'Work Main');
    assert.equal(cfgStore.getAccountLabel('alice@example.com'), 'Work Main');
    await cfgStore.setAccountLabel('alice@example.com', '   ');
    assert.equal(cfgStore.getAccountLabel('alice@example.com'), undefined, 'Empty submission must clear label');
    ctx.configMap.clear();

    // 4. Pool-aware QuickPick sorting (`claude`, `any`, `gemini`), account labels & active-healthy noop guard
    const qpList = {
      clients: { ide: { running: true, active_account_id: 'a-act', active_email: 'act@example.com' }, classic: { running: false }, agy: { running: false } },
      accounts: [
        {
          id: 'a-act', email: 'act@example.com', channels: ['unified'], active_on: ['ide'], last_used: 10,
          has_device_profile: false, disabled: false, banned: false, validation_blocked: false,
          quota: { gemini_pct: 80, claude_pct: 80, is_forbidden: false, last_updated: 10, groups: [] },
        },
        {
          id: 'a-gem-hi', email: 'gemhi@example.com', channels: ['unified'], active_on: [], last_used: 9,
          has_device_profile: false, disabled: false, banned: false, validation_blocked: false,
          quota: {
            gemini_pct: 95, claude_pct: 20, is_forbidden: false, last_updated: 10,
            groups: [
              { display_name: 'Gemini', buckets: [{ bucket_id: 'g5', window: '5h', remaining_fraction: 0.95, reset_time: new Date(Date.now() + 2 * 3600_000).toISOString() }] },
              { display_name: 'Claude / 3P', buckets: [{ bucket_id: 'c5', window: '5h', remaining_fraction: 0.2, reset_time: new Date(Date.now() + 90 * 60_000).toISOString() }] },
            ],
          },
        },
        {
          id: 'a-cla-hi', email: 'clahi@example.com', channels: ['unified'], active_on: [], last_used: 8,
          has_device_profile: false, disabled: false, banned: false, validation_blocked: false,
          quota: {
            gemini_pct: 70, claude_pct: 92, is_forbidden: false, last_updated: 10,
            groups: [
              { display_name: 'Gemini', buckets: [{ bucket_id: 'g5', window: '5h', remaining_fraction: 0.7, reset_time: new Date(Date.now() + 3 * 3600_000).toISOString() }] },
              { display_name: 'Claude / 3P', buckets: [{ bucket_id: 'c5', window: '5h', remaining_fraction: 0.92, reset_time: new Date(Date.now() + 3 * 3600_000).toISOString() }] },
            ],
          },
        },
      ],
    };
    const qGem = quickPick.buildAccountQuickPickItems(qpList, 5, { pool: 'gemini', accountLabels: { 'clahi@example.com': 'Claude Star' } }).filter((i) => i.account);
    assert.equal(qGem[1].account.id, 'a-gem-hi', 'gemini pool must rank highest Gemini 5h standby first');
    assert.ok(qGem[2].label.includes('Claude Star · clahi@example.com'), 'QuickPick label must display alias + email');

    const qCla = quickPick.buildAccountQuickPickItems(qpList, 5, { pool: 'claude' }).filter((i) => i.account);
    assert.equal(qCla[1].account.id, 'a-cla-hi', 'claude pool must rank highest Claude 5h standby first');
    assert.ok(qCla[1].detail.includes('Claude 5h:'), 'QuickPick detail must surface Claude reset countdown');

    const qAny = quickPick.buildAccountQuickPickItems(qpList, 5, { pool: 'any' }).filter((i) => i.account);
    assert.equal(qAny[1].account.id, 'a-cla-hi', 'any pool must rank min(70,92)=70 above min(95,20)=20');

    // Pressing Enter on already-active healthy account closes cleanly with undefined (no switch!)
    ctx.setNextQuickPickDriver((qp) => {
      qp.fireAccept(qp.items.find((i) => i.account?.id === 'a-act'));
    });
    const activePickResult = await quickPick.showAccountQuickPick(qpList, 5, { pool: 'any' });
    assert.equal(activePickResult, undefined, 'Accepting already-active healthy account in QuickPick must be a clean no-op');

    // 5. Logger 50-entry redacted ring buffer + redactDiagnosticReport PII/path/secret scrubbing
    logger.clearDiagnosticLogBuffer();
    const diagLog = logger.createLogger('DiagRingTest');
    for (let i = 1; i <= 60; i++) {
      diagLog.info(`Event #${i} user=secret.user.${i}@corp.example token=ya29.a0SECRET_RING_${i} rt=1//0gREFRESH_RING_${i}`);
    }
    const recent40 = logger.getRecentDiagnosticLogs(40);
    assert.equal(recent40.length, 40);
    assert.equal(logger.getRecentDiagnosticLogs(100).length, 50, 'Ring buffer must cap strictly at 50 entries');
    assert.ok(recent40[0].includes('Event #21') && recent40[39].includes('Event #60'), 'Ring buffer must retain most recent entries');
    assert.ok(!recent40.join('\n').includes('a0SECRET_RING_'), 'Ring buffer must redact ya29.* on ingress');
    assert.ok(!recent40.join('\n').includes('0gREFRESH_RING_'), 'Ring buffer must redact 1//* on ingress');

    const fakeHome = process.platform === 'win32' ? 'C:\\Users\\alice_dev' : '/home/alice_dev';
    const fakeWs = process.platform === 'win32' ? 'D:\\PrivateRepos\\secret-project' : '/opt/private/secret-project';
    const rawDiag = [
      `Active account: alice.personal@gmail.com and bob+tag@corp.co.uk (%40 url: charlie%40work.io)`,
      `Home path backslash: ${fakeHome}\\.antigravity-switcher\\vault`,
      `Home path forward: ${fakeHome.replace(/\\/g, '/')}/.gemini/google_accounts.json`,
      `WSL path: /home/wsluser/.gemini/antigravity-cli/daemon/cli-server.json`,
      `macOS path: /Users/macdev/Library/Application Support/Antigravity`,
      `Bare multiline POSIX home: /home/bare_posix`,
      `Quoted macOS home: "/Users/quoted_mac"`,
      `Bare Windows home with pipe: C:\\Users\\bare_win | running`,
      `Paren POSIX home: (dir=/home/paren_user)`,
      `Workspace: ${fakeWs}\\src\\secret.ts and ${fakeWs.replace(/\\/g, '/')}/README.md`,
      `Secrets: csrf_token="csrf_top_secret_99" --csrf-token cli_csrf_888 --csrf_token=eq_csrf_777 --csrf_token "quoted csrf 666" --csrf-token 'sq_csrf_555' --csrf-token="esc\\"csrf444" Bearer my_bearer_secret_777 ya29.a0ACCESS_999 1//0gREFRESH_999`,
    ].join('\n');
    const redactedDiag = redact.redactDiagnosticReport(rawDiag, { homeDir: fakeHome, workspaceDirs: [fakeWs] });
    assert.ok(!redactedDiag.includes('alice.personal@gmail.com'), 'Email must be scrubbed');
    assert.ok(!redactedDiag.includes('bob+tag@corp.co.uk'), 'Plus-addressed email must be scrubbed');
    assert.ok(!redactedDiag.includes('charlie%40work.io'), 'URL-encoded email must be scrubbed');
    assert.ok(redactedDiag.includes('[EMAIL]'));
    assert.ok(!redactedDiag.includes('alice_dev'), 'OS homedir username must be scrubbed');
    assert.ok(!redactedDiag.includes('wsluser'), 'POSIX /home/<user> path must be scrubbed');
    assert.ok(!redactedDiag.includes('macdev'), 'macOS /Users/<user> path must be scrubbed');
    assert.ok(!redactedDiag.includes('bare_posix'), 'Multiline non-slash-terminated /home/<user> must be scrubbed');
    assert.ok(!redactedDiag.includes('quoted_mac'), 'Quoted non-slash-terminated "/Users/<user>" must be scrubbed');
    assert.ok(!redactedDiag.includes('bare_win'), 'Delimiter-terminated C:\\Users\\<user> must be scrubbed');
    assert.ok(!redactedDiag.includes('paren_user'), 'Parenthesized /home/<user> must be scrubbed');
    assert.ok(!redactedDiag.includes('secret-project'), 'Workspace path must be scrubbed');
    assert.ok(redactedDiag.includes('[WORKSPACE]'));
    assert.ok(!redactedDiag.includes('csrf_top_secret_99') && !redactedDiag.includes('cli_csrf_888'), 'CSRF tokens must be scrubbed');
    assert.ok(!redactedDiag.includes('eq_csrf_777'), 'Equals-separated --csrf_token=secret must be scrubbed');
    assert.ok(!redactedDiag.includes('quoted csrf 666'), 'Double-quoted --csrf_token "secret" must be scrubbed');
    assert.ok(!redactedDiag.includes('sq_csrf_555'), "Single-quoted --csrf-token 'secret' must be scrubbed");
    assert.ok(!redactedDiag.includes('csrf444'), 'Escaped-quote --csrf-token="..." must be scrubbed');
    assert.ok(!redactedDiag.includes('my_bearer_secret_777') && !redactedDiag.includes('a0ACCESS_999') && !redactedDiag.includes('0gREFRESH_999'));
    assert.equal(
      redact.redactDiagnosticReport(redactedDiag, { homeDir: fakeHome, workspaceDirs: [fakeWs] }),
      redactedDiag,
      'redactDiagnosticReport must be strictly idempotent',
    );

    // 6. Commands: switchNextHealthy, setAccountLabel, copyDiagnostics, reportIssue (native + fallback) & error-toast "Copy Diagnostics"
    const switchedTargets = [];
    const diagSb = new statusBar.SwitcherStatusBar();
    const diagOut = ctx.mockVscode.window.createOutputChannel('DiagCmdQA');
    const diagSidebar = new sidebarProvider.SidebarProvider(ctx.mockVscode.Uri.file(extDir), {
      onReady: async () => {},
      onRefresh: async () => {},
      onCaptureCurrent: async () => {},
      onAddAccount: async () => {},
      onAddAccountByToken: async () => {},
      onSwitchAccount: async () => {},
      onReauthAccount: async () => {},
      onSetAccountLabel: async () => {},
      onAddAccountChannel: async () => {},
      onCopyAccountToken: async () => {},
      onRemoveAccount: async () => {},
      onUpdateAutoSwitch: async () => {},
      onSetActivityRange: async () => {},
      onOpenActivityExplorer: async () => {},
      onSetPollInterval: async () => {},
    });
    const diagExp = new activityExplorerPanel.ActivityExplorerPanel(ctx.mockVscode.Uri.file(extDir), {
      onReady: async () => {},
      onRefresh: async () => {},
      onSetActivityRange: async () => {},
    });
    const diagCore = {
      ping: async () => ({ version: '1.1.0', os: process.platform, arch: process.arch, vault_dir: path.join(os.homedir(), '.antigravity-switcher'), account_count: 3 }),
      list: async () => qpList,
      hubStatus: async () => ({ hubs: [{ pid: 123, port: 4444, protocol: 'http', csrf_token: 'super-secret-csrf', running_cascades: 0 }], running_cascades: [], primary_user_status: null }),
      recommendFallback: async (opts) => {
        assert.equal(opts.excludeId, 'a-act');
        assert.equal(opts.threshold, 0);
        assert.equal(opts.minGain, 1);
        assert.equal(opts.activePct, 0);
        return { should_switch: true, candidate_id: 'a-cla-hi', candidate_email: 'clahi@example.com', candidate_pct: 70, reason: 'Best healthy standby' };
      },
      switchAccount: async (id) => {
        switchedTargets.push(id);
        return { account_id: id, email: 'clahi@example.com', outcomes: [{ target: 'ide', mode: 'hot_switch_in_place', detail: '' }] };
      },
    };
    const diagCtrl = new switcherController.SwitcherController(
      diagCore,
      cfgStore,
      diagSb,
      { getCachedSummary: () => createDirtyActivitySummary('24h', 0), getSummary: async () => createDirtyActivitySummary('24h', 0), updateUserPricing: () => undefined },
      diagSidebar,
      diagExp,
      diagOut,
    );
    const diagDisposables = registerCommandsMod.registerCommands(diagCtrl, 'pnam1609.ag-account-switcher', '1.1.0');
    try {
      await diagCtrl.refreshState(false);

      // 6a. switchNextHealthy rotates to top healthy standby in 1 call
      await ctx.mockVscode.commands.executeCommand('antigravitySwitcher.switchNextHealthy');
      assert.deepEqual(switchedTargets, ['a-cla-hi'], 'switchNextHealthy must rotate to recommendFallback winner');

      // 6b. setAccountLabel persists sanitized label & updates snapshot cards
      ctx.setNextInputBoxResponse('  Primary Work  ');
      await ctx.mockVscode.commands.executeCommand('antigravitySwitcher.setAccountLabel', { accountId: 'a-cla-hi' });
      assert.equal(cfgStore.getAccountLabel('clahi@example.com'), 'Primary Work');
      assert.equal(diagCtrl.buildSnapshot().accountCards.find((c) => c.id === 'a-cla-hi')?.label, 'Primary Work');

      // 6c. copyDiagnostics writes strictly redacted Markdown report to clipboard
      ctx.copiedClipboardTexts.length = 0;
      await ctx.mockVscode.commands.executeCommand('antigravitySwitcher.copyDiagnostics');
      assert.equal(ctx.copiedClipboardTexts.length, 1);
      const copiedReport = ctx.copiedClipboardTexts[0];
      assert.ok(copiedReport.includes('AG Account Switcher — Redacted Diagnostic Report'));
      assert.ok(copiedReport.includes('v1.1.0'));
      assert.ok(copiedReport.includes('total=3, healthy=3, blocked=0'));
      assert.ok(copiedReport.includes('hubs=1, runningCascades=0'));
      assert.ok(copiedReport.includes('statusBarPool=auto'));
      assert.ok(!copiedReport.includes('act@example.com') && !copiedReport.includes('clahi@example.com') && !copiedReport.includes('secret.user.'));
      assert.ok(!copiedReport.includes('super-secret-csrf') && !copiedReport.includes('a0SECRET_RING_'));
      assert.ok(!copiedReport.includes(extDir), 'Workspace directory must never appear raw in diagnostic report');

      // 6d. reportIssue invokes workbench.action.openIssueReporter with redacted body AND copies to clipboard
      ctx.executedCommands.length = 0;
      ctx.copiedClipboardTexts.length = 0;
      await ctx.mockVscode.commands.executeCommand('antigravitySwitcher.reportIssue');
      assert.equal(ctx.copiedClipboardTexts.length, 1);
      const issueCall = ctx.executedCommands.find((c) => c[0] === 'workbench.action.openIssueReporter');
      assert.ok(issueCall, 'reportIssue must invoke workbench.action.openIssueReporter');
      assert.equal(issueCall[1]?.extensionId, 'pnam1609.ag-account-switcher');
      assert.ok(issueCall[1]?.issueBody?.includes('Redacted Diagnostic Report'));

      // 6e. reportIssue fallback when openIssueReporter throws on custom VS Code fork -> opens GitHub bug_report.yml URL
      ctx.openedExternalUrls.length = 0;
      const origExec = ctx.mockVscode.commands.executeCommand;
      ctx.mockVscode.commands.executeCommand = async (cmd, ...args) => {
        if (cmd === 'workbench.action.openIssueReporter') {
          throw new Error('command not found on custom fork');
        }
        return origExec(cmd, ...args);
      };
      try {
        await ctx.mockVscode.commands.executeCommand('antigravitySwitcher.reportIssue');
      } finally {
        ctx.mockVscode.commands.executeCommand = origExec;
      }
      assert.equal(ctx.openedExternalUrls.length, 1, 'Fallback must open GitHub bug report URL');
      assert.ok(ctx.openedExternalUrls[0].startsWith('https://github.com/pnam1609/ag-account-switcher/issues/new?template=bug_report.yml&logs='));

      // 6e-ii. Changing statusBarPool while Switching… spinner is active must preserve the spinner
      const diagSbItem = ctx.statusBarItemsCreated[ctx.statusBarItemsCreated.length - 1];
      diagSb.setLoading('Switching…');
      ctx.configMap.set('statusBarPool', 'both');
      diagCtrl.handleConfigurationChange({
        affectsConfiguration: (k) => k === 'antigravitySwitcher.statusBarPool',
      });
      assert.equal(
        diagSbItem.text,
        '$(sync~spin) Switching…',
        'Changing statusBarPool config while switching must NOT clobber active Switching… spinner',
      );
      ctx.configMap.set('statusBarPool', 'auto');

      // 6f. Error notification includes "Copy Diagnostics" button and triggers copyDiagnostics when clicked
      ctx.errorPrompts.length = 0;
      ctx.copiedClipboardTexts.length = 0;
      ctx.setNextErrorResponse('Copy Diagnostics');
      diagCtrl.handleCommandError('Switch failed', new Error('boom ya29.a0SECRET_ERR'));
      await new Promise((r) => setTimeout(r, 25));
      assert.ok(ctx.errorPrompts[0]?.items?.includes('Copy Diagnostics'), 'Error toast must include Copy Diagnostics button');
      assert.ok(ctx.errorPrompts[0]?.items?.includes('Show Output'), 'Error toast must retain Show Output button');
      assert.equal(ctx.copiedClipboardTexts.length, 1, 'Clicking Copy Diagnostics on error toast must copy redacted report');
      assert.ok(!ctx.copiedClipboardTexts[0].includes('a0SECRET_ERR'));
    } finally {
      for (const d of diagDisposables) d.dispose();
      diagCtrl.dispose();
      diagSidebar.dispose();
      diagExp.dispose();
      diagSb.dispose();
      diagOut.dispose();
      ctx.configMap.clear();
    }
  });

  await test('Elemental Model Pricing, cacheWrite Math, LiteLLM Collision/Offline Disk Cache, Argon/Haiku/GPT Pool Parity, Jittered Polling & Explorer Export', async () => {
    litellmPricing.resetPricingCatalogForTests();
    const now = new Date('2027-01-02T12:00:00.000Z');
    const tsMs = now.getTime() - 60_000;

    // 1. Elemental model classification & rates (never $0!)
    assert.deepEqual(activityAggregator.classifyModel('Orchestrator (Carbon)'), {
      displayName: 'Orchestrator (Carbon)',
      family: 'gemini',
    });
    assert.deepEqual(activityAggregator.classifyModel('Orchestrator (Neon)'), {
      displayName: 'Orchestrator (Neon)',
      family: 'gemini',
    });
    assert.deepEqual(activityAggregator.classifyModel('Gemini Carbon (High)'), {
      displayName: 'Gemini Carbon',
      family: 'gemini',
    });
    assert.deepEqual(activityAggregator.classifyModel('gemini-4-neon'), {
      displayName: 'Gemini Neon',
      family: 'gemini',
    });
    assert.deepEqual(activityAggregator.classifyModel('gemini-argon'), {
      displayName: 'Gemini Argon',
      family: 'gemini',
    });
    assert.deepEqual(activityAggregator.classifyModel('Gemini Helium (High)'), {
      displayName: 'Gemini Helium',
      family: 'gemini',
    });
    assert.deepEqual(activityAggregator.classifyModel('gemini-4-hydrogen'), {
      displayName: 'Gemini Hydrogen',
      family: 'gemini',
    });

    const elementalConvos = {
      'c-orch-carbon': {
        mtimeMs: tsMs,
        title: 'Orchestrator Carbon Task',
        turns: [
          {
            // Gemini Pro default: input=2, output=12, cache=0.2, cacheWrite=2.5 ($/1M)
            // cost = (100k*2 + 50k*12 + 200k*0.2 + 100k*2.5)/1e6 = (200k+600k+40k+250k)/1e6 = 1.09
            inp: 100_000,
            out: 50_000,
            cache: 200_000,
            cacheWrite: 100_000,
            reas: 0,
            model: 'Orchestrator (Carbon)',
            tsMs,
          },
        ],
      },
      'c-helium': {
        mtimeMs: tsMs,
        title: 'Gemini Helium Task',
        turns: [
          {
            // Gemini Flash default (NOT Pro!): input=0.5, output=3, cache=0.05
            // cost = (1_000_000*0.5 + 100_000*3)/1e6 = 0.80
            inp: 1_000_000,
            out: 100_000,
            cache: 0,
            reas: 0,
            model: 'Gemini Helium',
            tsMs,
          },
        ],
      },
      'c-hydrogen': {
        mtimeMs: tsMs,
        title: 'Gemini Hydrogen Task',
        turns: [
          {
            // Flash-Lite default: input=0.1, output=0.4
            // cost = (1_000_000*0.1 + 1_000_000*0.4)/1e6 = 0.50
            inp: 1_000_000,
            out: 1_000_000,
            cache: 0,
            reas: 0,
            model: 'gemini-4-hydrogen',
            tsMs,
          },
        ],
      },
      'c-haiku': {
        mtimeMs: tsMs,
        title: 'Claude Haiku 4.5 Task',
        turns: [
          {
            // Claude Haiku 4.5 default: input=1, output=5, cache=0.1, cacheWrite=1.25
            // cost = (1_000_000*1 + 200_000*5 + 400_000*1.25)/1e6 = (1M + 1M + 500k)/1e6 = 2.50
            inp: 1_000_000,
            out: 200_000,
            cache: 0,
            cacheWrite: 400_000,
            reas: 0,
            model: 'claude-haiku-4.5',
            tsMs,
          },
        ],
      },
    };

    const orchAgg = activityAggregator.aggregateActivity(
      { 'c-orch-carbon': elementalConvos['c-orch-carbon'] },
      '24h',
      activityAggregator.DEFAULT_RATES,
      now,
    );
    assert.equal(orchAgg.estimatedCostUsd, 1.09, 'Orchestrator (Carbon) with cacheWrite must use Pro rates (never $0)');
    assert.equal(orchAgg.cacheWriteTokens, 100_000);
    assert.equal(orchAgg.totalTokens, 450_000);
    assert.equal(orchAgg.cacheSavedUsd, 0.36, 'cacheSavedUsd must count cache reads only, not cache writes');

    const heliumAgg = activityAggregator.aggregateActivity(
      { 'c-helium': elementalConvos['c-helium'] },
      '24h',
      activityAggregator.DEFAULT_RATES,
      now,
    );
    assert.equal(heliumAgg.estimatedCostUsd, 0.8, 'Gemini Helium must use Gemini Flash rate, NOT Pro');

    const hydrogenAgg = activityAggregator.aggregateActivity(
      { 'c-hydrogen': elementalConvos['c-hydrogen'] },
      '24h',
      activityAggregator.DEFAULT_RATES,
      now,
    );
    assert.equal(hydrogenAgg.estimatedCostUsd, 0.5, 'Gemini Hydrogen must use Flash-Lite rate');

    const haikuAgg = activityAggregator.aggregateActivity(
      { 'c-haiku': elementalConvos['c-haiku'] },
      '24h',
      activityAggregator.DEFAULT_RATES,
      now,
    );
    assert.equal(haikuAgg.estimatedCostUsd, 2.5, 'Haiku default must use Claude Haiku 4.5 ($1/$5 + $1.25 cacheWrite)');

    // 1b. Seam Test: extension/package.json `modelPricing.default` must match DEFAULT_RATES 1:1
    // so startup `updateUserPricing()` leaves `explicitRateKeys` EMPTY and never shadows LiteLLM!
    const pkgManifest = JSON.parse(fs.readFileSync(path.join(extDir, 'package.json'), 'utf8'));
    const pkgNls = JSON.parse(fs.readFileSync(path.join(extDir, 'package.nls.json'), 'utf8'));
    const pkgPricingProp = pkgManifest.contributes.configuration.properties['antigravitySwitcher.modelPricing'];
    const rawPricingDesc = String(pkgPricingProp.description || '');
    const pricingNlsMatch = /^%([^%]+)%$/.exec(rawPricingDesc);
    const resolvedPricingDesc = pricingNlsMatch ? String(pkgNls[pricingNlsMatch[1]] || '') : rawPricingDesc;
    const pkgDefaultPricing = pkgPricingProp.default;
    assert.ok(
      resolvedPricingDesc.includes('cacheWrite?') && resolvedPricingDesc.includes('reasoning?'),
      'package.json/package.nls.json modelPricing description must document optional cacheWrite? and reasoning? keys',
    );
    assert.deepEqual(
      Object.keys(pkgDefaultPricing).sort(),
      Object.keys(activityAggregator.DEFAULT_RATES).sort(),
      'package.json modelPricing.default keys must match DEFAULT_RATES 1:1',
    );
    assert.deepEqual(
      pkgDefaultPricing.haiku,
      { input: 1, output: 5, cache: 0.1 },
      'package.json default haiku rate must match Claude Haiku 4.5 ($1/$5/$0.1)',
    );
    const seamPricingDir = fs.mkdtempSync(path.join(os.tmpdir(), 'ag-pkg-pricing-seam-'));
    const origSeamFetch = globalThis.fetch;
    try {
      const seamAct = new activityService.ActivityService(
        { convCatalog: async () => ({ items: [] }) },
        { fsPath: seamPricingDir },
      );
      seamAct.updateUserPricing(pkgDefaultPricing);
      assert.equal(
        seamAct.explicitRateKeys.size,
        0,
        `package.json defaults must leave explicitRateKeys empty, got: ${[...seamAct.explicitRateKeys].join(', ')}`,
      );
      // Confirm Haiku uses Claude Haiku 4.5 default ($1/$5) when LiteLLM is absent, and allows LiteLLM to override
      const haikuDefaultRate = activityAggregator.resolvePricingRate(
        'claude-haiku-4.5',
        'Claude Haiku 4.5',
        seamAct.rates,
        seamAct.explicitRateKeys,
      );
      assert.equal(haikuDefaultRate.input, 1, 'Default Haiku input rate must be $1/1M');
      assert.equal(haikuDefaultRate.output, 5, 'Default Haiku output rate must be $5/1M');

      globalThis.fetch = async () => ({
        ok: true,
        status: 200,
        json: async () => ({
          'claude-haiku-4.5': {
            mode: 'chat',
            input_cost_per_token: 0.0000015,
            output_cost_per_token: 0.0000075,
            cache_read_input_token_cost: 0.00000015,
          },
        }),
      });
      await litellmPricing.initPricingCatalog({ fsPath: seamPricingDir });
      const haikuRemoteRate = activityAggregator.resolvePricingRate(
        'claude-haiku-4.5',
        'Claude Haiku 4.5',
        seamAct.rates,
        seamAct.explicitRateKeys,
      );
      assert.equal(
        haikuRemoteRate.input,
        1.5,
        'package.json defaults must NOT shadow remote LiteLLM Haiku rates',
      );
    } finally {
      globalThis.fetch = origSeamFetch;
      litellmPricing.resetPricingCatalogForTests();
      fs.rmSync(seamPricingDir, { recursive: true, force: true });
    }

    // 2. LiteLLM collision fix (`gemini-3.1-pro` must NOT clobber `gemini-3-pro`) + offline disk cache hydration
    const tempPricingDir = fs.mkdtempSync(path.join(os.tmpdir(), 'ag-litellm-cache-'));
    const origFetch = globalThis.fetch;
    try {
      globalThis.fetch = async () => ({
        ok: true,
        status: 200,
        json: async () => ({
          'vertex_ai/gemini-3.1-pro': {
            mode: 'chat',
            input_cost_per_token: 0.000004,
            output_cost_per_token: 0.00002,
            cache_creation_input_token_cost: 0.000005,
          },
          'google/gemini-3-pro-preview': {
            mode: 'chat',
            input_cost_per_token: 0.000002,
            output_cost_per_token: 0.000012,
          },
        }),
      });
      await litellmPricing.initPricingCatalog({ fsPath: tempPricingDir });
      assert.equal(
        litellmPricing.resolveLiteLlmPricing('gemini-3.1-pro')?.inputCostPerToken,
        0.000004,
      );
      assert.equal(
        litellmPricing.resolveLiteLlmPricing('gemini-3-pro')?.inputCostPerToken,
        0.000002,
        'gemini-3.1-pro must NOT overwrite gemini-3-pro in LiteLLM registry',
      );
      assert.equal(
        litellmPricing.resolveLiteLlmPricing('gemini-3.2-pro')?.inputCostPerToken,
        0.000002,
        'Unknown minor version should fall back to gemini-3-pro at lookup time',
      );
      assert.ok(
        fs.existsSync(path.join(tempPricingDir, 'litellm-pricing-cache.json')),
        'initPricingCatalog must persist litellm-pricing-cache.json to globalStorageUri',
      );

      // Cold/offline restart: reset memory, fail network -> disk cache hydrates instantly!
      litellmPricing.resetPricingCatalogForTests();
      globalThis.fetch = async () => {
        throw new Error('offline ECONNREFUSED');
      };
      await litellmPricing.initPricingCatalog({ fsPath: tempPricingDir });
      assert.equal(
        litellmPricing.resolveLiteLlmPricing('gemini-3.1-pro')?.cacheWriteCostPerToken,
        0.000005,
        'Offline cold start must hydrate cached LiteLLM rates from globalStorageUri',
      );
      assert.equal(
        litellmPricing.resolveLiteLlmPricing('gemini-3-pro')?.inputCostPerToken,
        0.000002,
      );
    } finally {
      globalThis.fetch = origFetch;
      litellmPricing.resetPricingCatalogForTests();
      fs.rmSync(tempPricingDir, { recursive: true, force: true });
    }

    // 3. Multi-Surface Live-Hub Pool Parity: Sidebar Card + SwitcherStatusBar + buildStreamlinedTooltip
    // must classify Elemental `Argon (High)`, non-colliding `Gemini 3Pro`, and `Haiku 4.5` identically!
    const argonLocal = {
      userStatus: {
        email: 'argon@example.com',
        cascadeModelConfigData: {
          clientModelConfigs: [
            { label: 'Argon (High)', modelId: 'argon-high', quotaInfo: { remainingFraction: 0.42 } },
            { label: 'Gemini 3Pro', modelId: 'gemini-3pro', quotaInfo: { remainingFraction: 0.65 } },
            { label: 'Haiku 4.5', modelId: 'haiku-4-5', quotaInfo: { remainingFraction: 0.19 } },
          ],
        },
      },
    };
    const argonAcc = {
      id: 'acc-argon',
      email: 'argon@example.com',
      channels: ['unified'],
      has_device_profile: true,
      disabled: false,
      banned: false,
      validation_blocked: false,
      active_on: ['ide'],
      last_used: Math.floor(Date.now() / 1000),
      quota: { last_updated: 1, is_forbidden: false, groups: [] },
    };
    const argonList = {
      clients: {
        ide: { running: true, active_email: 'argon@example.com', active_account_id: 'acc-argon' },
        classic: { running: false },
        agy: { running: false },
      },
      accounts: [argonAcc],
    };
    assert.equal(
      cardBuilder.resolveLiveActivePoolPct(argonAcc, argonLocal, Date.now(), 'gemini'),
      42,
      'Argon (High) must classify into Gemini pool',
    );
    assert.equal(
      cardBuilder.resolveLiveActivePoolPct(argonAcc, argonLocal, Date.now(), 'claude'),
      19,
      'Haiku 4.5 (without "claude" prefix) must classify into Claude / 3P pool',
    );
    const argonCards = cardBuilder.buildAccountCardsFromRust({
      activeEmailRaw: 'argon@example.com',
      localData: argonLocal,
      list: argonList,
      localDataAt: Date.now(),
    });
    const heroGemini = argonCards[0]?.quotaGroups.find((g) => g.shortName === 'Gemini')?.fiveHour?.percentage;
    const heroClaude = argonCards[0]?.quotaGroups.find((g) => g.shortName === 'Claude / 3P')?.fiveHour?.percentage;
    assert.equal(heroGemini, 42, 'Sidebar Hero Card must display 42% Gemini for Argon (High)');
    assert.equal(heroClaude, 19, 'Sidebar Hero Card must display 19% Claude / 3P for Haiku 4.5');

    const tooltipGroups = ctx.mods.statusBarTooltip.resolveEffectiveQuotaGroups(argonAcc, argonLocal);
    const ttGemini = tooltipGroups.find((g) => g.shortName === 'Gemini')?.fiveHour?.percentage;
    const ttClaude = tooltipGroups.find((g) => g.shortName === 'Claude / 3P')?.fiveHour?.percentage;
    assert.equal(ttGemini, 42, 'statusBarTooltip.resolveEffectiveQuotaGroups must extract 42% for Argon (High)');
    assert.equal(ttClaude, 19, 'statusBarTooltip.resolveEffectiveQuotaGroups must extract 19% for Haiku 4.5');

    const paritySb = new statusBar.SwitcherStatusBar();
    try {
      paritySb.setLocalData(argonLocal);
      paritySb.update(argonList, 5);
      const sbItem = ctx.statusBarItemsCreated.at(-1);
      assert.ok(
        sbItem.text.includes('5h: 42%'),
        `SwitcherStatusBar must show "5h: 42%" for Argon (High), got: ${sbItem.text}`,
      );
      const parityMd = ctx.mods.statusBarTooltip.buildStreamlinedTooltip(argonAcc, argonList, 5, {
        localData: argonLocal,
      });
      const svgMatch = /data:image\/svg\+xml;base64,([A-Za-z0-9+/=]+)/.exec(parityMd.value);
      assert.ok(svgMatch, 'Hover tooltip must embed rendered SVG meter');
      const decodedSvg = Buffer.from(svgMatch[1], 'base64').toString('utf8');
      assert.ok(decodedSvg.includes('42%'), 'Hover tooltip SVG must show 42% Gemini for Argon (High)');
      assert.ok(decodedSvg.includes('19%'), 'Hover tooltip SVG must show 19% Claude / 3P for Haiku 4.5');
    } finally {
      paritySb.dispose();
    }

    // 4. Jittered background polling bounds (±15%) + passive flag + dispose() zero-leak teardown
    assert.equal(switcherController.computeJitteredPollDelayMs(60_000, () => 0), 51_000);
    assert.equal(switcherController.computeJitteredPollDelayMs(60_000, () => 0.5), 60_000);
    assert.equal(switcherController.computeJitteredPollDelayMs(60_000, () => 1), 69_000);

    const origSetTimeout = globalThis.setTimeout;
    const origClearTimeout = globalThis.clearTimeout;
    let scheduledPollCb = null;
    let scheduledPollDelay = 0;
    let clearedCount = 0;
    const refreshQuotaCalls = [];
    try {
      globalThis.setTimeout = (fn, delay) => {
        if (delay >= 20_000) {
          scheduledPollCb = fn;
          scheduledPollDelay = delay;
          return { __mockPollTimer: true };
        }
        return origSetTimeout(fn, delay);
      };
      globalThis.clearTimeout = (handle) => {
        if (handle && handle.__mockPollTimer) {
          clearedCount++;
          scheduledPollCb = null;
          return;
        }
        return origClearTimeout(handle);
      };

      const fakeList = {
        clients: { ide: { running: false }, classic: { running: false }, agy: { running: false } },
        accounts: [],
      };
      const pollCore = {
        ping: async () => ({ version: '1.1.0', os: 'win32', arch: 'x64', vault_dir: '/tmp', account_count: 0 }),
        list: async () => fakeList,
        hubStatus: async () => null,
        captureCurrent: async () => ({ captured: [], warnings: [] }),
        refreshQuotas: async (id, opts) => {
          refreshQuotaCalls.push({ id, opts });
          return { results: [], skipped_by_lease: Boolean(opts?.passive) };
        },
        recommendFallback: async () => ({ should_switch: false, reason: 'none' }),
      };
      const pollCfg = new configStore.ConfigStore({
        globalState: { get: (_k, d) => d, update: async () => {} },
      });
      const pollOut = ctx.mockVscode.window.createOutputChannel();
      const pollSb = new statusBar.SwitcherStatusBar();
      const pollSidebar = new sidebarProvider.SidebarProvider(ctx.mockVscode.Uri.file(extDir), {
        onReady: async () => {},
        onRefresh: async () => {},
        onCaptureCurrent: async () => {},
        onAddAccount: async () => {},
        onAddAccountByToken: async () => {},
        onSwitchAccount: async () => {},
        onReauthAccount: async () => {},
        onAddAccountChannel: async () => {},
        onCopyAccountToken: async () => {},
        onRemoveAccount: async () => {},
        onUpdateAutoSwitch: async () => {},
        onSetActivityRange: async () => {},
        onOpenActivityExplorer: async () => {},
        onSetPollInterval: async () => {},
      });
      const pollExp = new activityExplorerPanel.ActivityExplorerPanel(ctx.mockVscode.Uri.file(extDir), {
        onReady: async () => {},
        onRefresh: async () => {},
        onSetActivityRange: async () => {},
      });
      const pollAct = new activityService.ActivityService(pollCore, { fsPath: os.tmpdir() });
      const pollCtrl = new switcherController.SwitcherController(
        pollCore,
        pollCfg,
        pollSb,
        pollAct,
        pollSidebar,
        pollExp,
        pollOut,
      );

      await pollCtrl.initializeRuntime();
      assert.ok(
        scheduledPollDelay >= 51_000 && scheduledPollDelay <= 69_000,
        `Background poll delay ${scheduledPollDelay}ms must stay within 60s ±15%`,
      );
      assert.equal(refreshQuotaCalls[0]?.opts?.passive, true, 'Startup passive refresh must pass passive: true');

      // Manual refresh passes NO passive flag
      await pollCtrl.refreshState(true);
      assert.equal(refreshQuotaCalls[1]?.opts, undefined, 'Manual refreshState(true) must NOT pass passive flag');

      // Firing background timer invokes passive refresh and reschedules
      const tickFn = scheduledPollCb;
      assert.ok(tickFn, 'Background setTimeout callback must be armed');
      tickFn();
      await new Promise((r) => origSetTimeout(r, 25));
      assert.equal(refreshQuotaCalls[2]?.opts?.passive, true, 'Background poll tick must pass passive: true');
      assert.ok(scheduledPollCb, 'Background poll tick must schedule next jittered setTimeout');

      // dispose() cancels pending timer cleanly (zero leaks!)
      pollCtrl.dispose();
      assert.equal(scheduledPollCb, null, 'dispose() must clear active jittered pollTimer');
      assert.ok(clearedCount >= 1);
      pollSb.dispose();
      pollSidebar.dispose();
      pollExp.dispose();
    } finally {
      globalThis.setTimeout = origSetTimeout;
      globalThis.clearTimeout = origClearTimeout;
    }

    // 5. Explorer CSV & JSON export validation, secret redaction, formula neutralization & showSaveDialog handler
    assert.equal(sidebarProvider.isValidWebviewMessage({ type: 'exportActivity', format: 'csv' }), true);
    assert.equal(sidebarProvider.isValidWebviewMessage({ type: 'exportActivity', format: 'json' }), true);
    assert.equal(sidebarProvider.isValidWebviewMessage({ type: 'exportActivity', format: 'xml' }), false);

    const dirtyExportSummary = {
      ...orchAgg,
      recentThreads: [
        {
          id: 'thr-secret-1',
          title: '=HYPERLINK("http://evil") ya29.a0SUPER_SECRET_EXPORT_TOKEN_1234567890',
          primaryModel: 'Orchestrator (Carbon)',
          turns: 1,
          tokens: 450_000,
          costUsd: 1.09,
          updatedAtMs: tsMs,
        },
      ],
    };
    const csvOut = activityAggregator.buildActivityExportCsv(dirtyExportSummary);
    const jsonOut = activityAggregator.buildActivityExportJson(dirtyExportSummary, now);
    assert.ok(!csvOut.includes('ya29.a0SUPER_SECRET_EXPORT_TOKEN'), 'CSV export must redact OAuth tokens');
    assert.ok(!jsonOut.includes('ya29.a0SUPER_SECRET_EXPORT_TOKEN'), 'JSON export must redact OAuth tokens');
    assert.ok(csvOut.includes("'=HYPERLINK("), 'CSV export must neutralize spreadsheet formula injection');
    const parsedJson = JSON.parse(jsonOut);
    assert.equal(parsedJson.schema, 'ag-account-switcher-activity-v1');
    assert.equal(parsedJson.summary.estimatedCostUsd, 1.09);
    assert.equal(parsedJson.summary.cacheWriteTokens, 100_000);

    const exportDir = fs.mkdtempSync(path.join(os.tmpdir(), 'ag-explorer-export-'));
    try {
      const csvPath = path.join(exportDir, 'report.csv');
      const jsonPath = path.join(exportDir, 'report.json');
      const expCore = { convCatalog: async () => ({ items: [] }) };
      const expCfg = new configStore.ConfigStore({
        globalState: { get: (_k, d) => d, update: async () => {} },
      });
      const expOut = ctx.mockVscode.window.createOutputChannel();
      const expSb = new statusBar.SwitcherStatusBar();
      const expSidebar = new sidebarProvider.SidebarProvider(ctx.mockVscode.Uri.file(extDir), {
        onReady: async () => {},
        onRefresh: async () => {},
        onCaptureCurrent: async () => {},
        onAddAccount: async () => {},
        onAddAccountByToken: async () => {},
        onSwitchAccount: async () => {},
        onReauthAccount: async () => {},
        onAddAccountChannel: async () => {},
        onCopyAccountToken: async () => {},
        onRemoveAccount: async () => {},
        onUpdateAutoSwitch: async () => {},
        onSetActivityRange: async () => {},
        onOpenActivityExplorer: async () => {},
        onSetPollInterval: async () => {},
      });
      const expPanel = new activityExplorerPanel.ActivityExplorerPanel(ctx.mockVscode.Uri.file(extDir), {
        onReady: async () => {},
        onRefresh: async () => {},
        onSetActivityRange: async () => {},
        onExportActivity: async (fmt) => {
          await expCtrl.exportActivity(fmt);
        },
      });
      const expActSvc = new activityService.ActivityService(expCore, { fsPath: exportDir });
      expActSvc.getCachedSummary = () => dirtyExportSummary;
      const expCtrl = new switcherController.SwitcherController(
        expCore,
        expCfg,
        expSb,
        expActSvc,
        expSidebar,
        expPanel,
        expOut,
      );

      ctx.setNextSaveDialogUri(ctx.mockVscode.Uri.file(csvPath));
      await expCtrl.exportActivity('csv');
      assert.ok(fs.existsSync(csvPath), 'exportActivity(csv) must write CSV file');
      assert.ok(fs.readFileSync(csvPath, 'utf8').includes('Orchestrator (Carbon)'));

      ctx.setNextSaveDialogUri(ctx.mockVscode.Uri.file(jsonPath));
      await expCtrl.exportActivity('json');
      assert.ok(fs.existsSync(jsonPath), 'exportActivity(json) must write JSON file');
      assert.equal(JSON.parse(fs.readFileSync(jsonPath, 'utf8')).summary.estimatedCostUsd, 1.09);

      // Cancelled dialog writes nothing and does not throw
      ctx.setNextSaveDialogUri(undefined);
      await expCtrl.exportActivity('csv');

      expCtrl.dispose();
      expSb.dispose();
      expSidebar.dispose();
      expPanel.dispose();
    } finally {
      fs.rmSync(exportDir, { recursive: true, force: true });
    }
  });

  return { cardBuilder, statusBarTooltip: ctx.mods.statusBarTooltip };
}

// ---------------------------------------------------------------------------
// Suite B: Real Headless Chromium (CDP) Dirty Stress Matrix
// ---------------------------------------------------------------------------
function findBrowserBinary() {
  const envCandidates = [process.env.CHROME_BIN, process.env.CHROME_PATH].filter(Boolean);
  const candidates = [
    ...envCandidates,
    'C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe',
    'C:\\Program Files (x86)\\Microsoft\\Edge\\Application\\msedge.exe',
    'C:\\Program Files\\Microsoft\\Edge\\Application\\msedge.exe',
    '/usr/bin/google-chrome',
    '/usr/bin/google-chrome-stable',
    '/usr/bin/chromium-browser',
    '/usr/bin/chromium',
    '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome',
  ];
  return candidates.find((p) => fs.existsSync(p));
}

function getFreePort() {
  return new Promise((resolve, reject) => {
    const srv = http.createServer();
    srv.listen(0, '127.0.0.1', () => {
      const addr = srv.address();
      const port = typeof addr === 'object' && addr ? addr.port : 0;
      srv.close((err) => (err ? reject(err) : resolve(port)));
    });
    srv.on('error', reject);
  });
}

function httpRequestJson(url, method = 'GET') {
  return new Promise((resolve, reject) => {
    const req = http.request(url, { method }, (res) => {
      let raw = '';
      res.on('data', (c) => (raw += c));
      res.on('end', () => {
        try {
          resolve(JSON.parse(raw));
        } catch (e) {
          reject(e);
        }
      });
    });
    req.on('error', reject);
    req.end();
  });
}

class CdpSession {
  constructor(wsUrl) {
    this.wsUrl = wsUrl;
    this.nextId = 1;
    this.pending = new Map();
    this.errors = [];
  }
  async connect() {
    this.ws = new WebSocket(this.wsUrl);
    await new Promise((resolve, reject) => {
      this.ws.addEventListener('open', resolve, { once: true });
      this.ws.addEventListener('error', reject, { once: true });
    });
    this.ws.addEventListener('message', (ev) => {
      const msg = JSON.parse(String(ev.data));
      if (msg.id && this.pending.has(msg.id)) {
        const { resolve, reject } = this.pending.get(msg.id);
        this.pending.delete(msg.id);
        if (msg.error) reject(new Error(`CDP ${msg.error.code}: ${msg.error.message}`));
        else resolve(msg.result);
      } else if (msg.method === 'Runtime.exceptionThrown') {
        const d = msg.params?.exceptionDetails;
        this.errors.push(`PageException: ${d?.exception?.description || d?.text || 'unknown'}`);
      } else if (msg.method === 'Runtime.consoleAPICalled' && msg.params?.type === 'error') {
        const text = (msg.params.args || []).map((a) => a.value ?? a.description ?? '').join(' ');
        this.errors.push(`ConsoleError: ${text}`);
      }
    });
  }
  send(method, params = {}) {
    const id = this.nextId++;
    return new Promise((resolve, reject) => {
      this.pending.set(id, { resolve, reject });
      this.ws.send(JSON.stringify({ id, method, params }));
    });
  }
  async evalJson(expression) {
    const res = await this.send('Runtime.evaluate', {
      expression,
      returnByValue: true,
      awaitPromise: true,
    });
    if (res.exceptionDetails) {
      throw new Error(
        `Page exception: ${res.exceptionDetails.exception?.description || res.exceptionDetails.text}`,
      );
    }
    return res.result?.value;
  }
  close() {
    this.ws?.close();
  }
}

// Inject --vscode-* tokens onto :root (matching VS Code's real <html style="--vscode-*">)
// with distinct contrastActiveBorder vs focusBorder in HC themes so computed outlineColor proves :focus-visible wins!
const VSCODE_THEME_TOKENS = {
  'vscode-dark': {
    '--vscode-sideBar-background': '#252526',
    '--vscode-input-background': '#1e1e1e',
    '--vscode-editor-background': '#1e1e1e',
    '--vscode-editorWidget-background': '#2d2d30',
    '--vscode-foreground': '#cccccc',
    '--vscode-descriptionForeground': '#9d9d9d',
    '--vscode-widget-border': '#3c3c3c',
    '--vscode-panel-border': '#3c3c3c',
    '--vscode-focusBorder': '#007fd4',
    '--vscode-button-background': '#0e639c',
    '--vscode-button-foreground': '#ffffff',
    '--vscode-button-hoverBackground': '#1177bb',
    '--vscode-dropdown-background': '#3c3c3c',
    '--vscode-dropdown-foreground': '#f0f0f0',
    '--vscode-list-hoverBackground': '#2a2d2e',
    '--vscode-textLink-foreground': '#3794ff',
    '--vscode-testing-iconPassed': '#89d185',
    '--vscode-editorWarning-foreground': '#cca700',
    '--vscode-errorForeground': '#f14c4c',
    '--vscode-charts-blue': '#3794ff',
    '--vscode-charts-orange': '#d18616',
    '--vscode-charts-purple': '#b180d7',
    '--vscode-charts-green': '#89d185',
    '--vscode-charts-yellow': '#cca700',
    '--vscode-charts-red': '#f14c4c',
    '--vscode-inputValidation-errorBackground': '#5a1d1d',
    '--vscode-inputValidation-errorBorder': '#be1100',
    '--vscode-font-family': '"Segoe UI", system-ui, sans-serif',
    '--vscode-editor-font-family': 'Consolas, monospace',
    '--vscode-font-size': '13px',
  },
  'vscode-light': {
    '--vscode-sideBar-background': '#f3f3f3',
    '--vscode-input-background': '#ffffff',
    '--vscode-editor-background': '#ffffff',
    '--vscode-editorWidget-background': '#ffffff',
    '--vscode-foreground': '#333333',
    '--vscode-descriptionForeground': '#616161',
    '--vscode-widget-border': '#d4d4d4',
    '--vscode-panel-border': '#d4d4d4',
    '--vscode-focusBorder': '#0090f1',
    '--vscode-button-background': '#007acc',
    '--vscode-button-foreground': '#ffffff',
    '--vscode-button-hoverBackground': '#0062a3',
    '--vscode-dropdown-background': '#ffffff',
    '--vscode-dropdown-foreground': '#333333',
    '--vscode-list-hoverBackground': '#e8e8e8',
    '--vscode-textLink-foreground': '#006ab1',
    '--vscode-testing-iconPassed': '#388a34',
    '--vscode-editorWarning-foreground': '#bf8803',
    '--vscode-errorForeground': '#e51400',
    '--vscode-charts-blue': '#1a85ff',
    '--vscode-charts-orange': '#d18616',
    '--vscode-charts-purple': '#652d90',
    '--vscode-charts-green': '#388a34',
    '--vscode-charts-yellow': '#bf8803',
    '--vscode-charts-red': '#e51400',
    '--vscode-inputValidation-errorBackground': '#f2dede',
    '--vscode-inputValidation-errorBorder': '#be1100',
    '--vscode-font-family': '"Segoe UI", system-ui, sans-serif',
    '--vscode-editor-font-family': 'Consolas, monospace',
    '--vscode-font-size': '13px',
  },
  'vscode-high-contrast': {
    '--vscode-sideBar-background': '#000000',
    '--vscode-input-background': '#000000',
    '--vscode-editor-background': '#000000',
    '--vscode-editorWidget-background': '#000000',
    '--vscode-foreground': '#ffffff',
    '--vscode-descriptionForeground': '#e7e7e7',
    '--vscode-widget-border': '#6fc3df',
    '--vscode-panel-border': '#6fc3df',
    '--vscode-contrastBorder': '#6fc3df',
    '--vscode-contrastActiveBorder': '#00e5ff',
    '--vscode-focusBorder': '#f38518',
    '--vscode-button-background': '#000000',
    '--vscode-button-foreground': '#ffffff',
    '--vscode-button-hoverBackground': '#000000',
    '--vscode-dropdown-background': '#000000',
    '--vscode-dropdown-foreground': '#ffffff',
    '--vscode-list-hoverBackground': '#000000',
    '--vscode-textLink-foreground': '#3794ff',
    '--vscode-testing-iconPassed': '#89d185',
    '--vscode-editorWarning-foreground': '#ffd33d',
    '--vscode-errorForeground': '#f48771',
    '--vscode-charts-blue': '#75beff',
    '--vscode-charts-orange': '#f5a66e',
    '--vscode-charts-purple': '#c9a7f5',
    '--vscode-charts-green': '#89d185',
    '--vscode-charts-yellow': '#ffd33d',
    '--vscode-charts-red': '#f48771',
    '--vscode-inputValidation-errorBackground': '#000000',
    '--vscode-inputValidation-errorBorder': '#f48771',
    '--vscode-font-family': '"Segoe UI", system-ui, sans-serif',
    '--vscode-editor-font-family': 'Consolas, monospace',
    '--vscode-font-size': '13px',
  },
  'vscode-high-contrast-light': {
    '--vscode-sideBar-background': '#ffffff',
    '--vscode-input-background': '#ffffff',
    '--vscode-editor-background': '#ffffff',
    '--vscode-editorWidget-background': '#ffffff',
    '--vscode-foreground': '#292929',
    '--vscode-descriptionForeground': '#292929',
    '--vscode-widget-border': '#0f4a85',
    '--vscode-panel-border': '#0f4a85',
    '--vscode-contrastBorder': '#0f4a85',
    '--vscode-contrastActiveBorder': '#004a80',
    '--vscode-focusBorder': '#006bbd',
    '--vscode-button-background': '#0f4a85',
    '--vscode-button-foreground': '#ffffff',
    '--vscode-button-hoverBackground': '#0f4a85',
    '--vscode-dropdown-background': '#ffffff',
    '--vscode-dropdown-foreground': '#292929',
    '--vscode-list-hoverBackground': '#ffffff',
    '--vscode-textLink-foreground': '#0f4a85',
    '--vscode-testing-iconPassed': '#374e06',
    '--vscode-editorWarning-foreground': '#895503',
    '--vscode-errorForeground': '#b5200d',
    '--vscode-charts-blue': '#0f4a85',
    '--vscode-charts-orange': '#9a4712',
    '--vscode-charts-purple': '#5a2ea6',
    '--vscode-charts-green': '#374e06',
    '--vscode-charts-yellow': '#895503',
    '--vscode-charts-red': '#b5200d',
    '--vscode-inputValidation-errorBackground': '#ffffff',
    '--vscode-inputValidation-errorBorder': '#b5200d',
    '--vscode-font-family': '"Segoe UI", system-ui, sans-serif',
    '--vscode-editor-font-family': 'Consolas, monospace',
    '--vscode-font-size': '13px',
  },
};

function buildThemeStylesheetText(themeCls) {
  const vars = VSCODE_THEME_TOKENS[themeCls];
  if (!vars) {
    throw new Error(`Unknown VS Code theme class: ${themeCls}`);
  }
  const body = Object.entries(vars)
    .map(([k, v]) => `    ${k}: ${v};`)
    .join('\n');
  return `  :root {\n${body}\n  }`;
}

function buildHarnessHtml({ surface, sidebarCss, explorerCss, jsText, preSeededState = null, theme = 'vscode-dark' }) {
  const seedJson = JSON.stringify(preSeededState);
  const extraLink = surface === 'explorer' ? `<link rel="stylesheet" href="/media/explorer.css" />` : '';
  const initialThemeCss = buildThemeStylesheetText(theme);
  return `<!DOCTYPE html>
<html lang="en" class="${theme}">
<head>
  <meta charset="UTF-8" />
  <meta name="viewport" content="width=device-width, initial-scale=1.0" />
  <style id="vscode-theme-tokens">\n${initialThemeCss}\n  </style>
  <link rel="stylesheet" href="/media/sidebar.css" />
  ${extraLink}
  <script>
    window.__postedMessages = [];
    window.__savedState = ${seedJson};
    window.acquireVsCodeApi = function () {
      return {
        postMessage(msg) { window.__postedMessages.push(msg); },
        getState() { return window.__savedState ?? undefined; },
        setState(state) { window.__savedState = state; },
      };
    };
  </script>
</head>
<body class="${theme}" data-vscode-theme-kind="${theme}" data-surface="${surface}">
  <div id="app" class="ag-root"></div>
  <div id="srStatus" class="sr-only" role="status" aria-live="polite"></div>
  <script src="/dist/webview.js"></script>
</body>
</html>`;
}

async function runSuiteB(cardBuilder, statusBarTooltip) {
  console.log('\n=== Suite B: Real Headless Chromium (CDP) Dirty Stress Matrix (2-Tab + Explorer) ===');
  const browserPath = findBrowserBinary();
  if (!browserPath) {
    console.log('  SKIP  needs: infrastructure — no local Chrome/Edge binary found');
    return;
  }

  const sidebarCss = fs.readFileSync(path.join(extDir, 'media', 'sidebar.css'), 'utf8');
  const explorerCss = fs.readFileSync(path.join(extDir, 'media', 'explorer.css'), 'utf8');
  const jsText = fs.readFileSync(path.join(extDir, 'dist', 'webview.js'), 'utf8');

  let currentHtml = buildHarnessHtml({ surface: 'sidebar', sidebarCss, explorerCss, jsText });
  const server = http.createServer((req, res) => {
    if (req.url === '/media/sidebar.css') {
      res.writeHead(200, { 'Content-Type': 'text/css; charset=utf-8' });
      res.end(sidebarCss);
      return;
    }
    if (req.url === '/media/explorer.css') {
      res.writeHead(200, { 'Content-Type': 'text/css; charset=utf-8' });
      res.end(explorerCss);
      return;
    }
    if (req.url === '/dist/webview.js') {
      res.writeHead(200, { 'Content-Type': 'application/javascript; charset=utf-8' });
      res.end(jsText);
      return;
    }
    res.writeHead(200, { 'Content-Type': 'text/html; charset=utf-8' });
    res.end(currentHtml);
  });
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
  const { port: httpPort } = server.address();
  const baseUrl = `http://127.0.0.1:${httpPort}/`;

  const userDataDir = fs.mkdtempSync(path.join(os.tmpdir(), 'ag-switcher-qa-v2-'));
  const debugPort = await getFreePort();
  let browserStderr = '';
  const proc = spawn(
    browserPath,
    [
      '--headless=new',
      '--no-sandbox',
      '--disable-setuid-sandbox',
      '--disable-dev-shm-usage',
      '--disable-gpu',
      '--disable-extensions',
      '--disable-background-networking',
      '--disable-renderer-backgrounding',
      '--disable-backgrounding-occluded-windows',
      '--disable-background-timer-throttling',
      '--disable-ipc-flooding-protection',
      '--run-all-compositor-stages-before-draw',
      '--disable-sync',
      '--mute-audio',
      '--force-color-profile=srgb',
      '--no-first-run',
      '--no-default-browser-check',
      `--remote-debugging-port=${debugPort}`,
      `--user-data-dir=${userDataDir}`,
      'about:blank',
    ],
    { stdio: ['ignore', 'ignore', 'pipe'] },
  );
  proc.stderr?.on('data', (chunk) => {
    if (browserStderr.length < 4096) {
      browserStderr += String(chunk);
    }
  });

  let cdp;
  try {
    let target;
    for (let attempt = 0; attempt < 100; attempt++) {
      try {
        const list = await httpRequestJson(`http://127.0.0.1:${debugPort}/json/list`);
        target = list.find((t) => t.type === 'page' && t.webSocketDebuggerUrl);
        if (!target && Array.isArray(list)) {
          const created = await httpRequestJson(
            `http://127.0.0.1:${debugPort}/json/new?about:blank`,
            'PUT',
          ).catch(() => null);
          if (created?.webSocketDebuggerUrl) {
            target = created;
          }
        }
        if (target) break;
      } catch {
        // Still booting
      }
      if (proc.exitCode !== null) break;
      await new Promise((r) => setTimeout(r, 200));
    }
    assert.ok(
      target,
      `Headless browser DevTools target failed to start (bin=${browserPath}, exit=${proc.exitCode}): ${browserStderr.slice(0, 600)}`,
    );

    cdp = new CdpSession(target.webSocketDebuggerUrl);
    await cdp.connect();
    await cdp.send('Page.enable');
    await cdp.send('Runtime.enable');
    await cdp.send('Emulation.setEmulatedMedia', {
      features: [{ name: 'forced-colors', value: 'none' }],
    });

    const waitFrames = async () => {
      await cdp.evalJson(`new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r)))`);
    };

    const setViewport = async (width, height = 900) => {
      await cdp.send('Emulation.setDeviceMetricsOverride', {
        width,
        height,
        deviceScaleFactor: 1,
        mobile: false,
      });
      await waitFrames();
    };

    const navigateAndWait = async (width, height = 900) => {
      await setViewport(width, height);
      await cdp.send('Page.navigate', { url: `${baseUrl}?t=${Date.now()}-${Math.random()}` });
      for (let i = 0; i < 60; i++) {
        const ready = await cdp.evalJson(
          `document.readyState === 'complete' && Array.isArray(window.__postedMessages) && window.__postedMessages.some(m => m.type === 'ready')`,
        );
        if (ready) {
          await waitFrames();
          return;
        }
        await new Promise((r) => setTimeout(r, 50));
      }
      throw new Error('Webview did not emit ready message in time');
    };

    const postToWebview = async (msg) => {
      await cdp.evalJson(`
        window.dispatchEvent(new MessageEvent('message', { data: ${JSON.stringify(msg)} }));
        new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r)));
      `);
    };

    const pressKey = async (key, code, windowsVirtualKeyCode) => {
      await cdp.send('Input.dispatchKeyEvent', { type: 'keyDown', key, code, windowsVirtualKeyCode });
      await cdp.send('Input.dispatchKeyEvent', { type: 'keyUp', key, code, windowsVirtualKeyCode });
      await waitFrames();
    };

    const applyThemeInPage = async (themeCls) => {
      const nextCssText = buildThemeStylesheetText(themeCls);
      await cdp.evalJson(`(async () => {
        let styleEl = document.getElementById('vscode-theme-tokens');
        if (!styleEl) {
          styleEl = document.createElement('style');
          styleEl.id = 'vscode-theme-tokens';
          document.head.prepend(styleEl);
        }
        document.documentElement.removeAttribute('style');
        document.body.removeAttribute('style');
        styleEl.textContent = ${JSON.stringify(nextCssText)};
        document.documentElement.className = ${JSON.stringify(themeCls)};
        document.body.dataset.vscodeThemeKind = ${JSON.stringify(themeCls)};
        document.body.className = ${JSON.stringify(themeCls)};
        // Yield one microtask so MutationObserver (syncRootThemeClass + live renderApp) runs BEFORE layout & rAF flush
        await Promise.resolve();
        void getComputedStyle(document.documentElement).backgroundColor;
        void getComputedStyle(document.body).backgroundColor;
        void document.documentElement.offsetHeight;
        void document.body.offsetHeight;
        const appRoot = document.getElementById('app');
        if (appRoot) void appRoot.offsetHeight;
        const heroEl = document.querySelector('.hero-card');
        if (heroEl) void heroEl.offsetHeight;
        const ultraEl = document.querySelector('.hero-card .tier-pill.tier-ultra');
        if (ultraEl) void getComputedStyle(ultraEl).backgroundColor;
        await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)));
      })()`);
    };

    // Build full dirty stress SidebarSnapshot
    const fixtureList = createDirtyStressList(30);
    const localData = createSampleLocalData(fixtureList.accounts[0].email);
    const accountCards = cardBuilder.buildAccountCardsFromRust({
      list: fixtureList,
      localData,
      localDataAt: Date.now(),
      activeEmailRaw: fixtureList.accounts[0].email,
    });
    // Inject an extra hostile XSS errorMessage into one blocked card to verify error-line sanitization
    const blockedCard = accountCards.find((c) => c.id === 'acc-blocked-02');
    if (blockedCard) {
      blockedCard.errorMessage = `Validation blocked ${XSS_IMG_PAYLOAD}`;
    }

    const dirtySnapshot = {
      accountCards,
      autoSwitch: { enabled: true, threshold: 10, pool: 'gemini' },
      activity: createDirtyActivitySummary('7d', 24),
      pollIntervalMs: 60_000,
      lastUpdatedMs: Date.now() - 25_000,
      errorBanner: null,
    };

    await navigateAndWait(320);
    await postToWebview({ type: 'snapshot', snapshot: dirtySnapshot });

    await test('320px Sidebar: 2-Tab Segmented Control (Accounts | Activity), zero Token Budget, ArrowRight/ArrowLeft switching & minimalist Footer', async () => {
      const m = await cdp.evalJson(`(() => {
        const tablist = document.querySelector('.seg-tabs[role="tablist"]');
        const tabs = [...document.querySelectorAll('.seg-tab[role="tab"]')];
        const footerText = document.querySelector('.ag-footer')?.textContent || '';
        const updatedText = document.getElementById('lastUpdatedText')?.textContent?.trim() || '';
        const cards = [...document.querySelectorAll('[data-account-id]')];
        const cardIds = cards.map(c => c.dataset.accountId);
        const cardContextAttrCount = document.querySelectorAll('#app [data-vscode-context]').length;
        const ctxEvt = new MouseEvent('contextmenu', { bubbles: true, cancelable: true });
        document.querySelector('.hero-card')?.dispatchEvent(ctxEvt);
        return {
          docOverflow: document.documentElement.scrollWidth > document.documentElement.clientWidth,
          tabCount: tabs.length,
          tabLabels: tabs.map(t => t.textContent?.trim()),
          tablistOverflowX: getComputedStyle(tablist).overflowX,
          hasTokenBudgetText: /token\s+budget/i.test(document.body.textContent || ''),
          updatedText,
          hasWslInFooter: /wsl/i.test(footerText),
          hasZeroInterruptInFooter: /zero-?interrupt/i.test(footerText),
          cardCount: cards.length,
          uniqueIds: new Set(cardIds).size,
          cardContextAttrCount,
          contextMenuPrevented: ctxEvt.defaultPrevented,
          claudeFullVisible: getComputedStyle(document.querySelector('.claude-full')).display !== 'none',
          claudeFoldHidden: getComputedStyle(document.querySelector('.claude-compact-fold')).display === 'none',
          xssTriggered: window.__xss !== undefined,
          injectedImgs: document.querySelectorAll('#app img').length,
          injectedScripts: document.querySelectorAll('#app script').length,
        };
      })()`);

      assert.equal(m.docOverflow, false, '0 horizontal overflow at 320px');
      assert.equal(m.tabCount, 2, 'Must have strictly 2 tabs');
      assert.deepEqual(m.tabLabels, ['Accounts', 'Activity']);
      assert.notEqual(m.tablistOverflowX, 'auto', 'Tablist must NEVER use overflow-x: auto');
      assert.notEqual(m.tablistOverflowX, 'scroll', 'Tablist must NEVER use overflow-x: scroll');
      assert.equal(m.hasTokenBudgetText, false, 'Zero legacy "Token Budget" text');
      assert.match(m.updatedText, /^Updated /, 'Footer must display "Updated ..."');
      assert.equal(m.hasWslInFooter, false, 'Footer must contain ZERO "WSL" text');
      assert.equal(m.hasZeroInterruptInFooter, false, 'Footer must contain ZERO "Zero-Interrupt" text');
      assert.equal(m.cardCount, 33, '33 total account cards (1 hero + 32 standby incl. 30 dupes)');
      assert.equal(m.uniqueIds, 33, 'All 33 cards must carry unique accountId');
      assert.equal(m.cardContextAttrCount, 0, 'Cards must NOT carry legacy data-vscode-context attributes');
      assert.equal(m.contextMenuPrevented, true, 'Webview contextmenu events must be defaultPrevented');
      assert.equal(m.claudeFullVisible, true, 'At 320px full Claude pool should be visible');
      assert.equal(m.claudeFoldHidden, true, 'At 320px compact Claude fold should be hidden');
      assert.equal(m.xssTriggered, false, 'XSS payload must NEVER execute');
      assert.equal(m.injectedImgs, 0, 'XSS must NOT inject <img> tags');
      assert.equal(m.injectedScripts, 0);

      // Keyboard ArrowRight / ArrowLeft switching
      await cdp.evalJson(`document.getElementById('tab-btn-accounts').focus();`);
      await pressKey('ArrowRight', 'ArrowRight', 39);
      const afterRight = await cdp.evalJson(`({
        accountsSel: document.getElementById('tab-btn-accounts').getAttribute('aria-selected'),
        activitySel: document.getElementById('tab-btn-activity').getAttribute('aria-selected'),
        panelExists: Boolean(document.getElementById('panel-activity')),
        activeId: document.activeElement?.id,
      })`);
      assert.equal(afterRight.accountsSel, 'false');
      assert.equal(afterRight.activitySel, 'true');
      assert.equal(afterRight.panelExists, true);
      assert.equal(afterRight.activeId, 'tab-btn-activity');

      await pressKey('ArrowLeft', 'ArrowLeft', 37);
      const afterLeft = await cdp.evalJson(`({
        accountsSel: document.getElementById('tab-btn-accounts').getAttribute('aria-selected'),
        activitySel: document.getElementById('tab-btn-activity').getAttribute('aria-selected'),
        panelExists: Boolean(document.getElementById('panel-accounts')),
        activeId: document.activeElement?.id,
      })`);
      assert.equal(afterLeft.accountsSel, 'true');
      assert.equal(afterLeft.activitySel, 'false');
      assert.equal(afterLeft.panelExists, true);
      assert.equal(afterLeft.activeId, 'tab-btn-accounts');
    });

    await test('v2.1 UI Polish: separated centered Auto-Switch chips, 5h/7d clock + individual reset timers, collapsible Standby + [⋯] Overflow Menu', async () => {
      await setViewport(320);
      const v21 = await cdp.evalJson(`(() => {
        const chips = [...document.querySelectorAll('.pod-as-chips .as-chip')];
        const chipRects = chips.map(c => c.getBoundingClientRect());
        const chipsSeparated =
          chipRects.length === 2 &&
          chipRects[1].left > chipRects[0].right + 1;
        const hasLegacyModeChip = Boolean(document.querySelector('.as-chip-mode, [data-action="toggle-thread-mode"]'));
        const hasLegacyQueuedNotice = Boolean(document.querySelector('.notice-queued, [data-action="force-deferred-switch"]'));

        const faceDeltas = chips.map(chip => {
          const face = chip.querySelector('.as-chip-face');
          const cr = chip.getBoundingClientRect();
          const fr = face.getBoundingClientRect();
          return {
            dx: Math.abs((fr.left + fr.width / 2) - (cr.left + cr.width / 2)),
            dy: Math.abs((fr.top + fr.height / 2) - (cr.top + cr.height / 2)),
          };
        });

        const allHeroRows = [...document.querySelectorAll('.hero-card .meter-row')];
        const heroRows = allHeroRows.filter(r => r.getBoundingClientRect().height > 0);
        const heroClocks = allHeroRows.every(r => Boolean(r.querySelector('.meter-win .meter-clock')));
        const heroResets = heroRows.map(r => r.querySelector('.meter-reset')?.textContent?.trim() || '');
        const hasPoolReset = Boolean(document.querySelector('.pool-reset'));
        const heroCreditsEl = document.querySelector('.hero-card .hero-credits');
        const heroHdrText = document.querySelector('.hero-card .hero-header')?.textContent || '';
        const headerKeyBtnCount = document.querySelectorAll('.key-copy-btn').length;
        const heroEmailEl = document.querySelector('.hero-card .hero-email');
        const heroEmailFlexGrow = heroEmailEl ? getComputedStyle(heroEmailEl).flexGrow : '0';
        const heroTierEl = document.querySelector('.hero-card .tier-pill');
        const heroMoreBtn = document.querySelector('.hero-card .card-more-btn');
        const heroCardR = document.querySelector('.hero-card')?.getBoundingClientRect();
        const heroTierR = heroTierEl?.getBoundingClientRect();
        const heroMoreR = heroMoreBtn?.getBoundingClientRect();

        window.__postedMessages = [];
        heroMoreBtn?.click();
        const heroMenuEl = document.querySelector('.hero-card .card-menu');
        const heroMenuRect = heroMenuEl?.getBoundingClientRect();
        const heroMenuLabels = heroMenuEl
          ? [...heroMenuEl.querySelectorAll('.card-menu-opt')].map(
              el => el.querySelector('.card-menu-title')?.textContent?.trim() ?? el.textContent?.trim(),
            )
          : [];
        const heroChannelSub =
          heroMenuEl?.querySelector('[data-action="add-account-channel"] .card-menu-sub')?.textContent?.trim() || '';
        const heroMenuHiddenWhenOpen = heroMenuEl ? heroMenuEl.classList.contains('hidden') : true;
        heroMenuEl?.querySelector('[data-action="add-account-channel"]')?.click();
        const heroChannelMsgs = [...window.__postedMessages];
        const heroMenuClosedAfterChannel = Boolean(document.querySelector('.hero-card .card-menu.hidden'));
        const heroFocusAfterChannelIsMoreBtn = Boolean(
          document.activeElement?.closest('.hero-card') &&
            document.activeElement?.classList?.contains('card-more-btn'),
        );

        window.__postedMessages = [];
        heroMoreBtn?.click();
        document.querySelector('.hero-card .card-menu [data-action="copy-account-token"]')?.click();
        const heroCopyMsgs = [...window.__postedMessages];
        const heroMenuClosedAfterCopy = Boolean(document.querySelector('.hero-card .card-menu.hidden'));
        const heroFocusAfterCopyIsMoreBtn = Boolean(
          document.activeElement?.closest('.hero-card') &&
            document.activeElement?.classList?.contains('card-more-btn'),
        );

        const standbyHdrText = document.querySelector('.standby-section .section-hdr')?.textContent || '';
        const card1 = document.querySelector('.standby-card[data-account-id="dup-01"]');
        const card2 = document.querySelector('.standby-card[data-account-id="dup-02"]');
        const tierR = card1.querySelector('.tier-pill').getBoundingClientRect();
        const swapR = card1.querySelector('.swap-btn').getBoundingClientRect();
        const moreR = card1.querySelector('.card-more-btn').getBoundingClientRect();
        const card1RowsCollapsed = [...card1.querySelectorAll('.meter-row')];
        const card2Resets = [...card2.querySelectorAll('.meter-reset')].map(n => n.textContent?.trim());

        window.__postedMessages = [];
        document.querySelector('.standby-card[data-account-id="dup-01"] .card-more-btn').click();
        document.querySelector('.standby-card[data-account-id="dup-01"] .card-menu [data-action="remove-account"]').click();
        const standbyDeleteMsgs = [...window.__postedMessages];
        const standbyFocusAfterDeleteIsMoreBtn = Boolean(
          document.activeElement?.closest('.standby-card[data-account-id="dup-01"]') &&
            document.activeElement?.classList?.contains('card-more-btn'),
        );
        const expandedAfterMenuClick = document.querySelector('.standby-card[data-account-id="dup-01"] .standby-toggle-btn').getAttribute('aria-expanded');

        return {
          chipCount: chips.length,
          chipsSeparated,
          hasLegacyModeChip,
          hasLegacyQueuedNotice,
          faceDeltas,
          heroRowCount: heroRows.length,
          heroClocks,
          heroResets,
          hasPoolReset,
          hasHeroCreditsEl: Boolean(heroCreditsEl),
          hasHeroCreditsText: /\bcredits\b/i.test(heroHdrText),
          headerKeyBtnCount,
          heroEmailFlexGrow,
          heroTierRightOfEmailAndLeftOfMore: Boolean(
            heroTierR &&
              heroMoreR &&
              heroCardR &&
              heroTierR.right <= heroMoreR.left + 1 &&
              heroMoreR.right <= heroCardR.right + 0.5 &&
              heroCardR.right - heroMoreR.right <= 16,
          ),
          heroMenuLabels,
          heroChannelSub,
          heroMenuHiddenWhenOpen,
          heroMenuInsideViewport: Boolean(heroMenuRect && heroMenuRect.left >= 0 && heroMenuRect.right <= window.innerWidth + 0.5),
          heroChannelMsgs,
          heroMenuClosedAfterChannel,
          heroFocusAfterChannelIsMoreBtn,
          heroCopyMsgs,
          heroMenuClosedAfterCopy,
          heroFocusAfterCopyIsMoreBtn,
          has5hRemainingHint: /5h\s+remaining/i.test(standbyHdrText),
          standbyOrderTierSwapMore: tierR.right <= swapR.left + 1 && swapR.right <= moreR.left + 1,
          card1CollapsedRows: card1RowsCollapsed.length,
          card1CollapsedClocks: card1RowsCollapsed.every(r => Boolean(r.querySelector('.meter-clock'))),
          card1CollapsedWins: card1RowsCollapsed.map(r => r.querySelector('.meter-win')?.textContent?.trim()),
          card2EmptyResetFallback: card2Resets[1],
          standbyDeleteMsgs,
          standbyFocusAfterDeleteIsMoreBtn,
          expandedAfterMenuClick,
        };
      })()`);

      assert.equal(v21.chipCount, 2, 'Must render strictly 2 separated Auto-Switch micro-chips (threshold + pool, zero Safe/Instant clutter)');
      assert.equal(v21.chipsSeparated, true, 'Auto-Switch chips must be visually separated with gaps');
      assert.equal(v21.hasLegacyModeChip, false, 'Safe/Instant .as-chip-mode must NOT exist');
      assert.equal(v21.hasLegacyQueuedNotice, false, 'Queued deferred notice strip must NOT exist');
      for (const d of v21.faceDeltas) {
        assert.ok(d.dx <= 1.5 && d.dy <= 1.5, `Chip face must be centered inside chip box (dx=${d.dx}, dy=${d.dy})`);
      }
      assert.equal(v21.heroRowCount, 4, 'Active Hero must render 4 visible rows (Gemini 5h/7d + Claude 5h/7d)');
      assert.equal(v21.heroClocks, true, 'Every quota row must render a clock icon before 5h/7d');
      assert.ok(v21.heroResets.every((r) => r.length > 0 && r !== '—'), `All 4 Active Hero rows should show reset countdowns, got ${JSON.stringify(v21.heroResets)}`);
      assert.equal(v21.hasPoolReset, false, 'Old single pool-header reset must be removed');
      assert.equal(v21.hasHeroCreditsEl, false, 'Deprecated .hero-credits badge must NOT render');
      assert.equal(v21.hasHeroCreditsText, false, 'Active Hero header must NOT show legacy credits text');
      assert.equal(v21.headerKeyBtnCount, 0, 'Header [🔑] .key-copy-btn must be removed from all cards');
      assert.equal(v21.heroEmailFlexGrow, '1', 'Active Hero email must flex-grow to right-align Tier Pill beside [⋯]');
      assert.equal(v21.heroTierRightOfEmailAndLeftOfMore, true, 'Active Hero Tier Pill must be right-aligned beside [⋯] inside card bounds');
      assert.equal(v21.heroMenuHiddenWhenOpen, false, 'Card [⋯] menu must open visibly on click');
      assert.equal(v21.heroMenuInsideViewport, true, 'Card [⋯] menu must stay within viewport bounds');
      assert.deepEqual(v21.heroMenuLabels, ['Add OAuth Channel', 'Set Label…', 'Copy Refresh Token', 'Delete Account']);
      assert.equal(v21.heroChannelSub, 'Unified 2.40+ · Enterprise', 'Add OAuth Channel menu item must display Enterprise sublabel');
      assert.deepEqual(v21.heroChannelMsgs, [{ type: 'addAccountChannel', accountId: 'acc-long-01' }]);
      assert.equal(v21.heroMenuClosedAfterChannel, true, 'Card [⋯] menu must close after clicking Add OAuth Channel');
      assert.equal(v21.heroFocusAfterChannelIsMoreBtn, true, 'Clicking Add OAuth Channel inside Hero [⋯] menu must restore focus to .card-more-btn');
      assert.deepEqual(v21.heroCopyMsgs, [{ type: 'copyAccountToken', accountId: 'acc-long-01' }]);
      assert.equal(v21.heroMenuClosedAfterCopy, true, 'Card [⋯] menu must close after clicking Copy Refresh Token');
      assert.equal(v21.heroFocusAfterCopyIsMoreBtn, true, 'Clicking Copy Refresh Token inside Hero [⋯] menu must restore focus to .card-more-btn');
      assert.equal(v21.has5hRemainingHint, false, 'STANDBY header must NOT show "5h remaining"');
      assert.equal(v21.standbyOrderTierSwapMore, true, 'Standby header order must be [Tier] [⇄] [⋯]');
      assert.equal(v21.card1CollapsedRows, 2, 'Collapsed Standby card must display Gemini 5h + 7d rows');
      assert.equal(v21.card1CollapsedClocks, true, 'Standby rows must include clock icons');
      assert.deepEqual(v21.card1CollapsedWins, ['5h', '7d']);
      assert.equal(v21.card2EmptyResetFallback, '—', 'Missing resetTime must fall back cleanly to "—"');
      assert.deepEqual(v21.standbyDeleteMsgs, [{ type: 'removeAccount', accountId: 'dup-01' }]);
      assert.equal(v21.standbyFocusAfterDeleteIsMoreBtn, true, 'Clicking Delete Account inside Standby [⋯] menu must restore focus to .card-more-btn');
      assert.equal(v21.expandedAfterMenuClick, 'false', 'Clicking [⋯] menu must NOT toggle Standby expansion');

      // Test card [⋯] menu ArrowDown navigation, Escape focus return & outside-click close
      await cdp.evalJson(`document.querySelector('.hero-card .card-more-btn').click();`);
      await waitFrames();
      await pressKey('ArrowDown', 'ArrowDown', 40);
      const focusedOpt0 = await cdp.evalJson(`document.activeElement?.dataset?.action`);
      assert.equal(focusedOpt0, 'set-account-label', 'First ArrowDown inside card [⋯] menu must move focus to Set Label…');
      await pressKey('ArrowDown', 'ArrowDown', 40);
      const focusedOpt1 = await cdp.evalJson(`document.activeElement?.dataset?.action`);
      assert.equal(focusedOpt1, 'copy-account-token', 'Second ArrowDown inside card [⋯] menu must move focus to Copy Refresh Token');
      await pressKey('ArrowDown', 'ArrowDown', 40);
      const focusedOpt2 = await cdp.evalJson(`document.activeElement?.dataset?.action`);
      assert.equal(focusedOpt2, 'remove-account', 'Third ArrowDown inside card [⋯] menu must move focus to Delete Account');
      await pressKey('Escape', 'Escape', 27);
      const cardMenuAfterEsc = await cdp.evalJson(`({
        hidden: Boolean(document.querySelector('.hero-card .card-menu.hidden')),
        focusedMore: document.activeElement?.classList?.contains('card-more-btn'),
      })`);
      assert.equal(cardMenuAfterEsc.hidden, true, 'Escape must close card [⋯] menu');
      assert.equal(cardMenuAfterEsc.focusedMore, true, 'Escape must return focus to card [⋯] button');

      await cdp.evalJson(`document.querySelector('.hero-card .card-more-btn').click();`);
      await waitFrames();
      await cdp.evalJson(`document.querySelector('.section-title')?.click();`);
      await waitFrames();
      const cardMenuAfterOutside = await cdp.evalJson(`Boolean(document.querySelector('.hero-card .card-menu.hidden'))`);
      assert.equal(cardMenuAfterOutside, true, 'Clicking outside must close card [⋯] menu');

      // Test custom VS Code-styled Auto-Switch dropdown menus (width, padding, viewport bounds, Escape, selection)
      await cdp.evalJson(`document.getElementById('asThresholdBtn').click();`);
      await waitFrames();
      const thMenuState = await cdp.evalJson(`(() => {
        const btn = document.getElementById('asThresholdBtn');
        const menu = document.getElementById('asThresholdMenu');
        const opt = menu?.querySelector('.as-menu-opt');
        const mr = menu.getBoundingClientRect();
        const cs = getComputedStyle(opt);
        return {
          expanded: btn.getAttribute('aria-expanded'),
          hidden: menu.classList.contains('hidden'),
          width: mr.width,
          left: mr.left,
          right: mr.right,
          innerWidth: window.innerWidth,
          padLeft: parseFloat(cs.paddingLeft),
          padRight: parseFloat(cs.paddingRight),
          docOverflow: document.documentElement.scrollWidth > document.documentElement.clientWidth,
        };
      })()`);
      assert.equal(thMenuState.expanded, 'true', 'Threshold menu should open on trigger click');
      assert.equal(thMenuState.hidden, false);
      assert.ok(thMenuState.width >= 100, `Threshold dropdown must have spacious width >= 100px, got ${thMenuState.width}`);
      assert.ok(thMenuState.padLeft >= 8 && thMenuState.padRight >= 8, `Dropdown options must have comfortable horizontal padding (got L=${thMenuState.padLeft}, R=${thMenuState.padRight})`);
      assert.ok(thMenuState.left >= 0 && thMenuState.right <= thMenuState.innerWidth + 0.5, 'Threshold dropdown must stay inside viewport bounds');
      assert.equal(thMenuState.docOverflow, false);

      // Escape closes dropdown & restores focus to trigger
      await pressKey('Escape', 'Escape', 27);
      const afterEsc = await cdp.evalJson(`({
        hidden: document.getElementById('asThresholdMenu').classList.contains('hidden'),
        expanded: document.getElementById('asThresholdBtn').getAttribute('aria-expanded'),
        activeId: document.activeElement?.id,
      })`);
      assert.equal(afterEsc.hidden, true, 'Escape must close Auto-Switch dropdown');
      assert.equal(afterEsc.expanded, 'false');
      assert.equal(afterEsc.activeId, 'asThresholdBtn', 'Escape must return focus to trigger button');

      // Open threshold & pool menus, select <= 15% and Claude, verify zero width jump across selections!
      const widthsBefore = await cdp.evalJson(`(() => {
        const th = document.getElementById('asThresholdBtn').getBoundingClientRect();
        const pl = document.getElementById('asPoolBtn').getBoundingClientRect();
        return { thW: th.width, plW: pl.width, thLeft: th.left };
      })()`);

      await cdp.evalJson(`(() => {
        window.__postedMessages = [];
        document.getElementById('asThresholdBtn').click();
        document.querySelector('#asThresholdMenu .as-menu-opt[data-value="15"]').click();
        document.getElementById('asPoolBtn').click();
        document.querySelector('#asPoolMenu .as-menu-opt[data-value="claude"]').click();
      })()`);
      await waitFrames();

      const afterSelect = await cdp.evalJson(`(() => {
        const th = document.getElementById('asThresholdBtn').getBoundingClientRect();
        const pl = document.getElementById('asPoolBtn').getBoundingClientRect();
        return {
          faces: [...document.querySelectorAll('.as-chip-face')].map(el => el.textContent?.trim()),
          thW: th.width,
          plW: pl.width,
          thLeft: th.left,
          msgs: window.__postedMessages,
        };
      })()`);
      assert.deepEqual(afterSelect.faces, ['≤ 15%', 'Claude']);
      assert.ok(Math.abs(afterSelect.thW - widthsBefore.thW) < 0.5, `Threshold chip must keep fixed width (before=${widthsBefore.thW}, after=${afterSelect.thW})`);
      assert.ok(Math.abs(afterSelect.plW - widthsBefore.plW) < 0.5, `Pool chip must keep fixed width (before=${widthsBefore.plW}, after=${afterSelect.plW})`);
      assert.ok(Math.abs(afterSelect.thLeft - widthsBefore.thLeft) < 0.5, `Changing dropdown values must not shift sibling chips (before=${widthsBefore.thLeft}, after=${afterSelect.thLeft})`);
      assert.deepEqual(afterSelect.msgs, [
        { type: 'updateAutoSwitch', patch: { threshold: 15 } },
        { type: 'updateAutoSwitch', patch: { pool: 'claude' } },
      ]);

      // Test clicking Standby card toggle expands Gemini + Claude 5h/7d rows & collapses back
      await cdp.evalJson(`document.querySelector('.standby-card[data-account-id="dup-01"] .standby-toggle-btn').click();`);
      await waitFrames();
      const expanded = await cdp.evalJson(`(() => {
        const card = document.querySelector('.standby-card[data-account-id="dup-01"]');
        const poolTitles = [...card.querySelectorAll('.pool-name')].map(n => n.textContent?.trim());
        const rows = [...card.querySelectorAll('.meter-row')];
        return {
          overflow: document.documentElement.scrollWidth > document.documentElement.clientWidth,
          ariaExpanded: card.querySelector('.standby-toggle-btn').getAttribute('aria-expanded'),
          hasClass: card.classList.contains('is-expanded'),
          poolTitles,
          rowCount: rows.length,
          resetsNonEmpty: rows.every(r => (r.querySelector('.meter-reset')?.textContent?.trim() || '').length > 0),
        };
      })()`);
      assert.equal(expanded.overflow, false, 'Expanded Standby card at 320px must have 0 overflow');
      assert.equal(expanded.ariaExpanded, 'true');
      assert.equal(expanded.hasClass, true);
      assert.deepEqual(expanded.poolTitles, ['Gemini', 'Claude']);
      assert.equal(expanded.rowCount, 4, 'Expanded Standby card must show Gemini 5h/7d + Claude 5h/7d');
      assert.equal(expanded.resetsNonEmpty, true);

      // Collapse dup-01 back and restore snapshot state
      await cdp.evalJson(`document.querySelector('.standby-card[data-account-id="dup-01"] .standby-toggle-btn').click();`);
      await postToWebview({ type: 'snapshot', snapshot: dirtySnapshot });
    });

    await test('v2.3 Soft Semantic Colors: Gemini Blue vs Claude Warm Orange bars, pastel Tier Pills, HC flat fallback & Activity chart accents', async () => {
      await setViewport(320);
      await applyThemeInPage('vscode-dark');
      const colorCheck = await cdp.evalJson(`(() => {
        // Expand dup-02 first so every queried element below belongs to the live DOM tree
        document.querySelector('.standby-card[data-account-id="dup-02"] .standby-toggle-btn').click();
        const gem5 = document.querySelector('.hero-card .pool-gemini .bar-5h');
        const claude5 = document.querySelector('.hero-card .claude-full .pool-claude .bar-5h');
        const gem7 = document.querySelector('.hero-card .pool-gemini .bar-7d');
        const claude7 = document.querySelector('.hero-card .claude-full .pool-claude .bar-7d');
        const lowBar = document.querySelector('.standby-card[data-account-id="dup-01"] .bar-fill.is-low');
        const ultraPill = document.querySelector('.hero-card .tier-pill.tier-ultra');
        const proPill = document.querySelector('.standby-card .tier-pill.tier-pro');
        const plusPill = document.querySelector('.standby-card .tier-pill.tier-plus');
        const freePill = document.querySelector('.standby-card .tier-pill.tier-free');
        const dup02Gem5 = document.querySelector('.standby-card[data-account-id="dup-02"] .pool-gemini .bar-5h');
        const dup02Claude5 = document.querySelector('.standby-card[data-account-id="dup-02"] .pool-claude .bar-5h');
        const res = {
          gem5Bg: getComputedStyle(gem5).backgroundColor,
          claude5Bg: getComputedStyle(claude5).backgroundColor,
          gem7Bg: getComputedStyle(gem7).backgroundColor,
          claude7Bg: getComputedStyle(claude7).backgroundColor,
          dup02Gem5Bg: getComputedStyle(dup02Gem5).backgroundColor,
          dup02Claude5Bg: getComputedStyle(dup02Claude5).backgroundColor,
          lowBarBg: getComputedStyle(lowBar).backgroundColor,
          ultraExists: Boolean(ultraPill),
          proExists: Boolean(proPill),
          plusExists: Boolean(plusPill),
          freeExists: Boolean(freePill),
          ultraFg: getComputedStyle(ultraPill).color,
          proFg: getComputedStyle(proPill).color,
          plusFg: getComputedStyle(plusPill).color,
          freeFg: getComputedStyle(freePill).color,
        };
        document.querySelector('.standby-card[data-account-id="dup-02"] .standby-toggle-btn').click();
        return res;
      })()`);

      assert.equal(colorCheck.ultraExists && colorCheck.proExists && colorCheck.plusExists && colorCheck.freeExists, true, 'All semantic tier pill classes must render');
      assert.notEqual(colorCheck.dup02Gem5Bg, colorCheck.dup02Claude5Bg, 'Healthy Gemini 5h and Claude 5h bars must have distinct semantic colors');
      assert.notEqual(colorCheck.gem7Bg, colorCheck.claude7Bg, 'Gemini 7d and Claude 7d bars must have distinct semantic colors');
      assert.equal(colorCheck.lowBarBg, 'rgb(204, 167, 0)', 'Low-quota bar must still override to --vscode-editorWarning-foreground');
      assert.notEqual(colorCheck.ultraFg, colorCheck.proFg, 'Ultra and Pro tier pills must use distinct semantic colors');
      assert.notEqual(colorCheck.proFg, colorCheck.plusFg, 'Pro and Plus tier pills must use distinct semantic colors');
      assert.notEqual(colorCheck.plusFg, colorCheck.freeFg, 'Plus and Free tier pills must use distinct semantic colors');

      // Check Activity tab semantic colors (Gemini vs Claude model bars + positive green cache saved & optimal reuse)
      await cdp.evalJson(`document.getElementById('tab-btn-activity').click();`);
      await waitFrames();
      const actColors = await cdp.evalJson(`(() => {
        const gemBar = document.querySelector('.models-list .bar-gemini');
        const claudeBar = document.querySelector('.models-list .bar-claude');
        const posSubs = [...document.querySelectorAll('.kpi-sub.is-positive')];
        const volPast = document.querySelector('.vol-fill:not(.is-current)');
        const volCur = document.querySelector('.vol-fill.is-current');
        return {
          gemBarBg: getComputedStyle(gemBar).backgroundColor,
          claudeBarBg: getComputedStyle(claudeBar).backgroundColor,
          posCount: posSubs.length,
          posColor: posSubs[0] ? getComputedStyle(posSubs[0]).color : '',
          volPastBg: getComputedStyle(volPast).backgroundColor,
          volCurBg: getComputedStyle(volCur).backgroundColor,
        };
      })()`);
      assert.notEqual(actColors.gemBarBg, actColors.claudeBarBg, 'Activity Model Families must distinguish Gemini vs Claude');
      assert.equal(actColors.posCount, 2, 'Est. Cost cache saved and Optimal reuse must both carry .is-positive');
      assert.equal(actColors.posColor, 'rgb(137, 209, 133)', 'Positive KPI subtext must resolve to --vscode-charts-green');
      assert.notEqual(actColors.volPastBg, actColors.volCurBg, 'Current volume bar must stand out from past bars');

      // Verify High Contrast drops translucent tint backgrounds on Tier Pills & uses contrastBorder on Hero Card
      await cdp.evalJson(`document.getElementById('tab-btn-accounts').click();`);
      await waitFrames();
      await applyThemeInPage('vscode-high-contrast');
      const hcColors = await cdp.evalJson(`({
        ultraBg: getComputedStyle(document.querySelector('.hero-card .tier-pill.tier-ultra')).backgroundColor,
        ultraBorder: getComputedStyle(document.querySelector('.hero-card .tier-pill.tier-ultra')).borderTopColor,
        heroBg: getComputedStyle(document.querySelector('.hero-card')).backgroundColor,
        heroBorder: getComputedStyle(document.querySelector('.hero-card')).borderTopColor,
      })`);
      assert.equal(hcColors.ultraBg, 'rgba(0, 0, 0, 0)', 'HC tier pill must have transparent background (no translucent tint)');
      assert.equal(hcColors.ultraBorder, 'rgb(111, 195, 223)', 'HC tier pill must use --vscode-contrastBorder');
      assert.equal(hcColors.heroBg, 'rgb(0, 0, 0)', 'HC hero card must use solid --vscode-editor-background');
      assert.equal(hcColors.heroBorder, 'rgb(111, 195, 223)', 'HC hero card must use --vscode-contrastBorder');

      await applyThemeInPage('vscode-dark');
    });

    await test('v2 UX: Single-Row Auto-Switch Control Pod (0 Restart IDE clutter) & Dropdown Interaction across 240px / 320px / 600px', async () => {
      for (const width of [240, 320, 600]) {
        await setViewport(width);
        const podCheck = await cdp.evalJson(`(() => {
          const pod = document.querySelector('section.control-pod');
          const rows = pod ? [...pod.querySelectorAll('.pod-row')] : [];
          const podText = pod?.textContent || '';
          return {
            ariaLabel: pod?.getAttribute('aria-label'),
            rowCount: rows.length,
            hasDivider: Boolean(document.querySelector('.pod-divider')),
            hasRestartBtn: Boolean(document.getElementById('restartInfoBtn')),
            hasRestartPopover: Boolean(document.getElementById('restartInfoPopover')),
            hasToggleCleanRestart: Boolean(document.querySelector('[data-action="toggle-clean-restart"]')),
            hasRestartIdeText: /restart\\s+ide/i.test(podText),
            thresholdExpandedBefore: document.getElementById('asThresholdBtn')?.getAttribute('aria-expanded'),
            thresholdHiddenBefore: document.getElementById('asThresholdMenu')?.classList.contains('hidden'),
          };
        })()`);
        assert.equal(podCheck.ariaLabel, 'Auto-Switch Settings', `width=${width}: control-pod aria-label`);
        assert.equal(podCheck.rowCount, 1, `width=${width}: .control-pod must contain strictly 1 .pod-row`);
        assert.equal(podCheck.hasDivider, false, `width=${width}: 0 .pod-divider`);
        assert.equal(podCheck.hasRestartBtn, false, `width=${width}: 0 #restartInfoBtn`);
        assert.equal(podCheck.hasRestartPopover, false, `width=${width}: 0 #restartInfoPopover`);
        assert.equal(podCheck.hasToggleCleanRestart, false, `width=${width}: 0 toggle-clean-restart button`);
        assert.equal(podCheck.hasRestartIdeText, false, `width=${width}: 0 "Restart IDE" text`);
        assert.equal(podCheck.thresholdExpandedBefore, 'false');
        assert.equal(podCheck.thresholdHiddenBefore, true);

        // Open threshold dropdown via click & verify viewport bounds + 0 horizontal overflow
        await cdp.evalJson(`document.getElementById('asThresholdBtn').click();`);
        await waitFrames();
        const opened = await cdp.evalJson(`(() => {
          const btn = document.getElementById('asThresholdBtn');
          const menu = document.getElementById('asThresholdMenu');
          const r = menu.getBoundingClientRect();
          return {
            expanded: btn.getAttribute('aria-expanded'),
            hidden: menu.classList.contains('hidden'),
            left: r.left,
            right: r.right,
            height: r.height,
            innerWidth: window.innerWidth,
            docOverflow: document.documentElement.scrollWidth > document.documentElement.clientWidth,
          };
        })()`);
        assert.equal(opened.expanded, 'true', `width=${width}: threshold aria-expanded must become true`);
        assert.equal(opened.hidden, false, `width=${width}: #asThresholdMenu must become visible`);
        assert.ok(opened.height > 20, `width=${width}: dropdown must have visible height`);
        assert.ok(
          opened.left >= 0 && opened.right <= opened.innerWidth + 0.5,
          `width=${width}: dropdown must stay inside viewport bounds (left=${opened.left}, right=${opened.right}, vw=${opened.innerWidth})`,
        );
        assert.equal(opened.docOverflow, false, `width=${width}: open dropdown must not cause horizontal overflow`);

        // Press real CDP Escape key -> closes dropdown and restores focus to #asThresholdBtn
        await pressKey('Escape', 'Escape', 27);
        const closed = await cdp.evalJson(`({
          expanded: document.getElementById('asThresholdBtn').getAttribute('aria-expanded'),
          hidden: document.getElementById('asThresholdMenu').classList.contains('hidden'),
          activeId: document.activeElement?.id,
        })`);
        assert.equal(closed.expanded, 'false', `width=${width}: Escape must set aria-expanded="false"`);
        assert.equal(closed.hidden, true, `width=${width}: Escape must hide #asThresholdMenu`);
        assert.equal(closed.activeId, 'asThresholdBtn', `width=${width}: Escape must restore focus to #asThresholdBtn`);
      }

      // Verify Auto-Switch toggle switch flips aria-checked and posts updateAutoSwitch
      const toggled = await cdp.evalJson(`(() => {
        window.__postedMessages = [];
        const sw = document.querySelector('button[data-action="toggle-autoswitch"]');
        const beforeChecked = sw?.getAttribute('aria-checked');
        sw?.click();
        const afterOff = document.querySelector('button[data-action="toggle-autoswitch"]')?.getAttribute('aria-checked');
        document.querySelector('button[data-action="toggle-autoswitch"]')?.click();
        const afterOn = document.querySelector('button[data-action="toggle-autoswitch"]')?.getAttribute('aria-checked');
        return { beforeChecked, afterOff, afterOn, msgs: window.__postedMessages };
      })()`);
      assert.equal(toggled.beforeChecked, 'true');
      assert.equal(toggled.afterOff, 'false');
      assert.equal(toggled.afterOn, 'true');
      assert.deepEqual(toggled.msgs, [
        { type: 'updateAutoSwitch', patch: { enabled: false } },
        { type: 'updateAutoSwitch', patch: { enabled: true } },
      ]);
    });

    await test('240px Narrow Floor: .claude-compact-fold visible, 150-char email ellipsis without pushing actions out & 0 overflow on Accounts + Activity (24h/7d/30d)', async () => {
      await setViewport(240);
      const acctCheck = await cdp.evalJson(`(() => {
        const claudeFull = document.querySelector('.claude-full');
        const claudeFold = document.querySelector('details.claude-compact-fold');
        const heroEmail = document.querySelector('.hero-email');
        const heroCard = document.querySelector('.hero-card');
        const longStandbyCard = document.querySelector('.standby-card[data-account-id="dup-02"]');
        const longStandbyEmail = longStandbyCard?.querySelector('.acct-email');
        const longStandbyMore = longStandbyCard?.querySelector('.card-more-btn');
        const longStandbySwap = longStandbyCard?.querySelector('.swap-btn');
        const blockedCard = document.querySelector('.standby-card[data-account-id="acc-blocked-02"]');
        const blockedBtn = blockedCard?.querySelector('.pill-btn');
        const blockedMore = blockedCard?.querySelector('.card-more-btn');
        const blockedErrFull = blockedCard?.querySelector('.err-full')?.textContent || '';
        const blockedErrShort = blockedCard?.querySelector('.err-short')?.textContent || '';

        const heroCs = getComputedStyle(heroEmail);
        const standbyCs = getComputedStyle(longStandbyEmail);

        return {
          docOverflow: document.documentElement.scrollWidth > document.documentElement.clientWidth,
          claudeFullDisplay: getComputedStyle(claudeFull).display,
          claudeFoldDisplay: getComputedStyle(claudeFold).display,
          heroTruncated: heroEmail.scrollWidth > heroEmail.clientWidth,
          heroOverflow: heroCs.overflow,
          heroEllipsis: heroCs.textOverflow,
          standbyTruncated: longStandbyEmail.scrollWidth > longStandbyEmail.clientWidth,
          standbyOverflow: standbyCs.overflow,
          standbyEllipsis: standbyCs.textOverflow,
          moreInsideCard: longStandbyMore.getBoundingClientRect().right <= longStandbyCard.getBoundingClientRect().right + 0.5,
          swapInsideCard: longStandbySwap.getBoundingClientRect().right <= longStandbyCard.getBoundingClientRect().right + 0.5,
          swapInsideViewport: longStandbySwap.getBoundingClientRect().right <= window.innerWidth + 0.5,
          verifyInsideCard: blockedBtn.getBoundingClientRect().right <= blockedCard.getBoundingClientRect().right + 0.5,
          blockedMoreInsideCard: blockedMore.getBoundingClientRect().right <= blockedCard.getBoundingClientRect().right + 0.5,
          blockedErrFull,
          blockedErrShort,
          blockedBtnText: blockedBtn?.textContent?.trim() || '',
          heroInsideViewport: heroCard.getBoundingClientRect().right <= window.innerWidth + 0.5,
        };
      })()`);

      assert.equal(acctCheck.docOverflow, false, 'Accounts tab at 240px must have 0 horizontal overflow');
      assert.equal(acctCheck.claudeFullDisplay, 'none', 'At 240px full Claude rows must hide');
      assert.notEqual(acctCheck.claudeFoldDisplay, 'none', 'At 240px .claude-compact-fold must be visible');
      assert.equal(acctCheck.heroTruncated, true, '150-char hero email must truncate via ellipsis');
      assert.equal(acctCheck.heroOverflow, 'hidden');
      assert.equal(acctCheck.heroEllipsis, 'ellipsis');
      assert.equal(acctCheck.standbyTruncated, true, '150-char standby email must truncate via ellipsis');
      assert.equal(acctCheck.standbyOverflow, 'hidden');
      assert.equal(acctCheck.standbyEllipsis, 'ellipsis');
      assert.equal(acctCheck.moreInsideCard, true, 'Overflow [⋯] button must remain inside standby card at 240px');
      assert.equal(acctCheck.swapInsideCard, true, 'Swap action button must remain inside standby card');
      assert.equal(acctCheck.swapInsideViewport, true, 'Swap action button must remain inside 240px viewport');
      assert.equal(acctCheck.verifyInsideCard, true, 'Verify action button must remain inside blocked card');
      assert.equal(acctCheck.blockedMoreInsideCard, true, 'Overflow [⋯] button must remain inside blocked card at 240px');
      assert.equal(acctCheck.blockedBtnText, 'Verify');
      assert.ok(
        acctCheck.blockedErrFull.includes('Validation blocked') &&
          !acctCheck.blockedErrFull.includes('Session expired'),
        `Validation-blocked card must render its real errorMessage instead of hardcoded Session expired (got: ${acctCheck.blockedErrFull})`,
      );
      assert.equal(acctCheck.blockedErrShort, 'Validation required', '240px short label must state Validation required');
      assert.equal(acctCheck.heroInsideViewport, true);

      // Open card [⋯] menu at 240px and verify viewport bounds + 0 overflow
      await cdp.evalJson(`document.querySelector('.standby-card[data-account-id="dup-02"] .card-more-btn').click();`);
      await waitFrames();
      const narrowCardMenu = await cdp.evalJson(`(() => {
        const menu = document.querySelector('.standby-card[data-account-id="dup-02"] .card-menu');
        const mr = menu?.getBoundingClientRect();
        return {
          hidden: menu ? menu.classList.contains('hidden') : true,
          insideViewport: Boolean(mr && mr.left >= 0 && mr.right <= window.innerWidth + 0.5),
          overflow: document.documentElement.scrollWidth > document.documentElement.clientWidth,
        };
      })()`);
      assert.equal(narrowCardMenu.hidden, false, 'Standby card [⋯] menu must open at 240px');
      assert.equal(narrowCardMenu.insideViewport, true, 'Standby card [⋯] menu must stay inside 240px viewport');
      assert.equal(narrowCardMenu.overflow, false, 'Open Standby card [⋯] menu at 240px must have 0 horizontal overflow');
      await pressKey('Escape', 'Escape', 27);

      // Expand a Standby card at 240px and confirm 0 horizontal overflow
      await cdp.evalJson(`document.querySelector('.standby-card[data-account-id="dup-02"] .standby-toggle-btn').click();`);
      await waitFrames();
      const narrowStandbyExp = await cdp.evalJson(`({
        expanded: document.querySelector('.standby-card[data-account-id="dup-02"] .standby-toggle-btn').getAttribute('aria-expanded'),
        overflow: document.documentElement.scrollWidth > document.documentElement.clientWidth,
      })`);
      assert.equal(narrowStandbyExp.expanded, 'true', 'Standby expand must work at 240px');
      assert.equal(narrowStandbyExp.overflow, false, 'Expanded Standby card at 240px must have 0 overflow');
      await cdp.evalJson(`document.querySelector('.standby-card[data-account-id="dup-02"] .standby-toggle-btn').click();`);
      await waitFrames();

      // Interactively expand <details class="claude-compact-fold"> at 240px and verify 0 overflow
      await cdp.evalJson(`document.querySelector('details.claude-compact-fold > summary').click();`);
      await waitFrames();
      const foldExpanded = await cdp.evalJson(`({
        open: Boolean(document.querySelector('details.claude-compact-fold')?.open),
        overflow: document.documentElement.scrollWidth > document.documentElement.clientWidth,
      })`);
      assert.equal(foldExpanded.open, true, 'Clicking compact Claude summary must expand <details>');
      assert.equal(foldExpanded.overflow, false, 'Expanded compact Claude fold at 240px must have 0 overflow');
      await cdp.evalJson(`document.querySelector('details.claude-compact-fold > summary').click();`);
      await waitFrames();

      // Switch to Activity tab at 240px and stress 7d, 24h (24 bars), and 30d (30 bars)
      await cdp.evalJson(`document.getElementById('tab-btn-activity').click();`);
      await waitFrames();

      for (const range of ['7d', '24h', '30d']) {
        await postToWebview({
          type: 'snapshot',
          snapshot: { ...dirtySnapshot, activity: createDirtyActivitySummary(range, 24) },
        });
        const actCheck = await cdp.evalJson(`(() => {
          const modelRows = document.querySelectorAll('.model-row');
          const threadRows = document.querySelectorAll('.thread-row');
          const overflowBtns = [...document.querySelectorAll('.overflow-link-btn')].map(b => b.textContent?.trim());
          return {
            docOverflow: document.documentElement.scrollWidth > document.documentElement.clientWidth,
            modelCount: modelRows.length,
            threadCount: threadRows.length,
            overflowBtns,
            xssTriggered: window.__xss !== undefined,
            injectedImgs: document.querySelectorAll('#app img').length,
          };
        })()`);
        assert.equal(actCheck.docOverflow, false, `Activity tab (${range}) at 240px must have 0 horizontal overflow`);
        assert.ok(actCheck.modelCount <= 4, `Sidebar models must cap at <= 4, got ${actCheck.modelCount}`);
        assert.equal(actCheck.modelCount, 4, '7 unique models should render 4 visible rows in Sidebar');
        assert.ok(actCheck.overflowBtns.some((t) => /^\+3 more/.test(t)), `Expected +3 model overflow button, got ${JSON.stringify(actCheck.overflowBtns)}`);
        assert.ok(actCheck.threadCount <= 3, `Sidebar recent threads must cap at <= 3, got ${actCheck.threadCount}`);
        assert.equal(actCheck.threadCount, 3);
        assert.ok(actCheck.overflowBtns.some((t) => /^\+21 more/.test(t)), `Expected +21 thread overflow button, got ${JSON.stringify(actCheck.overflowBtns)}`);
        assert.equal(actCheck.xssTriggered, false);
        assert.equal(actCheck.injectedImgs, 0);
      }

      // Restore 7d & switch back to Accounts
      await postToWebview({ type: 'snapshot', snapshot: dirtySnapshot });
      await cdp.evalJson(`document.getElementById('tab-btn-accounts').click();`);
      await waitFrames();
    });

    await test('Width Matrix (600px Wide Sidebar + 240 -> 600 -> 240 Resize Roundtrip) across both tabs', async () => {
      await setViewport(600);
      for (const tab of ['accounts', 'activity']) {
        await cdp.evalJson(`document.getElementById('tab-btn-${tab}').click();`);
        await waitFrames();
        const wide = await cdp.evalJson(`(() => ({
          overflow: document.documentElement.scrollWidth > document.documentElement.clientWidth,
          kpiCols: document.querySelector('.kpi-grid') ? getComputedStyle(document.querySelector('.kpi-grid')).gridTemplateColumns.split(' ').length : 0,
        }))()`);
        assert.equal(wide.overflow, false, `Tab "${tab}" at 600px must have 0 overflow`);
        if (tab === 'activity') {
          assert.equal(wide.kpiCols, 4, 'Activity KPI grid should expand to 4 columns at 600px');
        }
      }

      // Roundtrip back to 240px
      await setViewport(240);
      for (const tab of ['activity', 'accounts']) {
        await cdp.evalJson(`document.getElementById('tab-btn-${tab}').click();`);
        await waitFrames();
        const back = await cdp.evalJson(`document.documentElement.scrollWidth > document.documentElement.clientWidth`);
        assert.equal(back, false, `Roundtrip 240->600->240 on tab "${tab}" must have 0 overflow`);
      }
    });

    await test('All 4 VS Code Themes (Dark / Light / HC Dark / HC Light): 0 overflow, 0 boxShadow in HC & keyboard Tab :focus-visible beats pointer :hover', async () => {
      await setViewport(320);
      const themes = [
        { cls: 'vscode-dark', isHc: false, expectedBodyBg: 'rgb(37, 37, 38)' },
        { cls: 'vscode-light', isHc: false, expectedBodyBg: 'rgb(243, 243, 243)' },
        {
          cls: 'vscode-high-contrast',
          isHc: true,
          expectedBodyBg: 'rgb(0, 0, 0)',
          expectedFocusRgb: 'rgb(243, 133, 24)',
          expectedContrastBorderRgb: 'rgb(111, 195, 223)',
        },
        {
          cls: 'vscode-high-contrast-light',
          isHc: true,
          expectedBodyBg: 'rgb(255, 255, 255)',
          expectedFocusRgb: 'rgb(0, 107, 189)',
          expectedContrastBorderRgb: 'rgb(15, 74, 133)',
        },
      ];

      for (const t of themes) {
        await applyThemeInPage(t.cls);

        // Check Accounts tab
        const acctMetrics = await cdp.evalJson(`(() => {
          const hero = document.querySelector('.hero-card');
          const standby = document.querySelector('.standby-card');
          const pod = document.querySelector('.control-pod');
          const appRoot = document.getElementById('app');
          const bodyCs = getComputedStyle(document.body);
          const rootCs = appRoot ? getComputedStyle(appRoot) : bodyCs;
          const heroCs = getComputedStyle(hero);
          return {
            overflow: document.documentElement.scrollWidth > document.documentElement.clientWidth,
            htmlClass: document.documentElement.className,
            bodyClass: document.body.className,
            bodyBg: bodyCs.backgroundColor,
            bodyFg: bodyCs.color,
            contrastBorderVar: bodyCs.getPropertyValue('--vscode-contrastBorder').trim(),
            rootBorderStrongVar: rootCs.getPropertyValue('--ag-border-strong').trim(),
            heroShadow: heroCs.boxShadow,
            standbyShadow: getComputedStyle(standby).boxShadow,
            podShadow: getComputedStyle(pod).boxShadow,
            heroBorderW: heroCs.borderTopWidth,
            heroBorderColor: heroCs.borderTopColor,
          };
        })()`);
        assert.equal(acctMetrics.overflow, false, `${t.cls} (Accounts): 0 horizontal overflow`);
        assert.equal(acctMetrics.bodyBg, t.expectedBodyBg, `${t.cls}: body background must match theme token`);
        assert.notEqual(acctMetrics.bodyBg, acctMetrics.bodyFg, `${t.cls}: bg and fg must contrast`);

        // Check Activity tab overflow + card shadows too
        await cdp.evalJson(`document.getElementById('tab-btn-activity').click();`);
        await waitFrames();
        const actMetrics = await cdp.evalJson(`(() => {
          const kpi = document.querySelector('.kpi-card');
          const panel = document.querySelector('.panel-card');
          return {
            overflow: document.documentElement.scrollWidth > document.documentElement.clientWidth,
            kpiShadow: getComputedStyle(kpi).boxShadow,
            panelShadow: getComputedStyle(panel).boxShadow,
          };
        })()`);
        assert.equal(actMetrics.overflow, false, `${t.cls} (Activity): 0 horizontal overflow`);

        await cdp.evalJson(`document.getElementById('tab-btn-accounts').click();`);
        await waitFrames();

        if (t.isHc) {
          await cdp.evalJson(`document.querySelector('.hero-card .card-more-btn').click();`);
          await waitFrames();
          const hcCardMenu = await cdp.evalJson(`(() => {
            const menu = document.querySelector('.hero-card .card-menu');
            const mcs = menu ? getComputedStyle(menu) : null;
            return {
              shadow: mcs?.boxShadow,
              borderColor: mcs?.borderTopColor,
              borderW: mcs?.borderTopWidth,
            };
          })()`);
          assert.equal(hcCardMenu.shadow, 'none', `${t.cls}: card [⋯] menu boxShadow must be none`);
          assert.equal(hcCardMenu.borderW, '1px', `${t.cls}: card [⋯] menu must have 1px contrastBorder`);
          assert.equal(hcCardMenu.borderColor, t.expectedContrastBorderRgb, `${t.cls}: card [⋯] menu border must use --vscode-contrastBorder`);
          await pressKey('Escape', 'Escape', 27);

          assert.equal(acctMetrics.heroShadow, 'none', `${t.cls}: hero card boxShadow must be none`);
          assert.equal(acctMetrics.standbyShadow, 'none', `${t.cls}: standby card boxShadow must be none`);
          assert.equal(acctMetrics.podShadow, 'none', `${t.cls}: control pod boxShadow must be none`);
          assert.equal(actMetrics.kpiShadow, 'none', `${t.cls}: kpi card boxShadow must be none`);
          assert.equal(actMetrics.panelShadow, 'none', `${t.cls}: panel card boxShadow must be none`);
          assert.equal(acctMetrics.heroBorderW, '1px', `${t.cls}: hero card must have 1px contrastBorder`);
          assert.equal(
            acctMetrics.heroBorderColor,
            t.expectedContrastBorderRgb,
            `${t.cls}: hero card border must use --vscode-contrastBorder (html=${acctMetrics.htmlClass}, body=${acctMetrics.bodyClass}, bg=${acctMetrics.bodyBg}, contrastVar=${acctMetrics.contrastBorderVar}, rootBorderStrong=${acctMetrics.rootBorderStrongVar})`,
          );

          // Test REAL CDP keyboard Tab -> :focus-visible outline using --vscode-focusBorder beating pointer :hover!
          // Tab twice to land on an unselected control (Auto-Switch toggle) so hover would try to draw dashed contrastActiveBorder
          await cdp.evalJson(`document.activeElement?.blur?.(); document.body.focus?.();`);
          await pressKey('Tab', 'Tab', 9);
          await pressKey('Tab', 'Tab', 9);

          const focused = await cdp.evalJson(`(() => {
            const el = document.activeElement;
            if (!el || el === document.body) return null;
            const r = el.getBoundingClientRect();
            return {
              tag: el.tagName,
              action: el.dataset?.action || '',
              x: r.left + r.width / 2,
              y: r.top + r.height / 2,
              matchesFocusVisible: el.matches(':focus-visible'),
            };
          })()`);
          assert.ok(focused && focused.matchesFocusVisible, `${t.cls}: real CDP Tab must trigger :focus-visible`);

          // Move real mouse pointer directly over the focused element to trigger :hover simultaneously
          await cdp.send('Input.dispatchMouseEvent', { type: 'mouseMoved', x: focused.x, y: focused.y });
          await waitFrames();

          const focusVsHover = await cdp.evalJson(`(() => {
            const el = document.activeElement;
            const cs = getComputedStyle(el);
            return {
              matchesHover: el.matches(':hover'),
              matchesFocusVisible: el.matches(':focus-visible'),
              outlineStyle: cs.outlineStyle,
              outlineWidth: cs.outlineWidth,
              outlineColor: cs.outlineColor,
            };
          })()`);
          assert.equal(focusVsHover.matchesHover, true, `${t.cls}: pointer must actually hover focused control`);
          assert.equal(focusVsHover.matchesFocusVisible, true);
          assert.equal(focusVsHover.outlineStyle, 'solid', `${t.cls}: :focus-visible solid must override hover dashed`);
          assert.equal(focusVsHover.outlineWidth, '1px');
          assert.equal(
            focusVsHover.outlineColor,
            t.expectedFocusRgb,
            `${t.cls}: :focus-visible must use --vscode-focusBorder (${t.expectedFocusRgb}), got ${focusVsHover.outlineColor}`,
          );
        }
      }

      // Rapid 20-transition 4-theme churn stress test (5 full cycles interleaved with tab switches)
      // Guarantees 0% intermittent flake under rapid Windows Headless Blink theme invalidations
      await cdp.send('Input.dispatchMouseEvent', { type: 'mouseMoved', x: 0, y: 0 });
      for (let cycle = 0; cycle < 5; cycle++) {
        for (const t of themes) {
          if (cycle % 2 === 1) {
            await cdp.evalJson(`document.getElementById('tab-btn-activity').click();`);
            await cdp.evalJson(`document.getElementById('tab-btn-accounts').click();`);
          }
          await applyThemeInPage(t.cls);
          const churn = await cdp.evalJson(`(() => {
            const ultra = document.querySelector('.hero-card .tier-pill.tier-ultra');
            const hero = document.querySelector('.hero-card');
            return {
              bodyBg: getComputedStyle(document.body).backgroundColor,
              ultraBg: ultra ? getComputedStyle(ultra).backgroundColor : null,
              heroBorder: hero ? getComputedStyle(hero).borderTopColor : null,
              appCls: document.getElementById('app')?.className || '',
            };
          })()`);
          assert.equal(
            churn.bodyBg,
            t.expectedBodyBg,
            `Rapid theme churn cycle=${cycle} ${t.cls}: bodyBg must equal ${t.expectedBodyBg}`,
          );
          assert.ok(
            churn.appCls.includes(t.cls),
            `Rapid theme churn cycle=${cycle} ${t.cls}: #app.ag-root must carry ${t.cls} (got '${churn.appCls}')`,
          );
          if (t.isHc) {
            assert.equal(
              churn.ultraBg,
              'rgba(0, 0, 0, 0)',
              `Rapid theme churn cycle=${cycle} ${t.cls}: HC tier pill must be transparent`,
            );
            assert.equal(
              churn.heroBorder,
              t.expectedContrastBorderRgb,
              `Rapid theme churn cycle=${cycle} ${t.cls}: HC hero border must match contrastBorder`,
            );
          }
        }
      }
      await applyThemeInPage('vscode-dark');
    });

    await test('Empty States (0 accounts & 0 activity) + Hostile XSS Error Banner render & dismiss cleanly at 240px', async () => {
      await setViewport(240);
      await postToWebview({
        type: 'snapshot',
        snapshot: {
          accountCards: [],
          autoSwitch: { enabled: false, threshold: 5, pool: 'any' },
          activity: {
            range: '7d',
            dateLabel: 'Last 7 days',
            totalTokens: 0,
            inputTokens: 0,
            outputTokens: 0,
            cacheTokens: 0,
            reasoningTokens: 0,
            estimatedCostUsd: 0,
            cacheSavedUsd: 0,
            cacheHitPct: 0,
            apiTurns: 0,
            activeThreads: 0,
            buckets: [],
            models: [],
            recentThreads: [],
            scanning: false,
            error: null,
          },
          pollIntervalMs: 60_000,
          lastUpdatedMs: null,
          errorBanner: `Core binary missing ${XSS_IMG_PAYLOAD}`,
        },
      });

      const emptyAcct = await cdp.evalJson(`(() => {
        window.__postedMessages = [];
        const hasControlPod = Boolean(document.querySelector('section.control-pod'));
        const primaryAction = document.querySelector('.empty-state button.btn-primary')?.dataset?.action || null;
        const secondaryAction = document.querySelector('.empty-state button.btn-quiet')?.dataset?.action || null;
        document.querySelector('button[data-action="add-account"]').click();
        document.querySelector('button[data-action="capture-current"]').click();
        document.querySelector('button[data-action="add-account-by-token"]').click();
        document.querySelector('button[data-action="import-backup"]').click();
        const errBanner = document.querySelector('.error-banner');
        const errText = errBanner?.querySelector('.error-banner-text')?.textContent || '';
        const errImgs = errBanner?.querySelectorAll('img').length ?? -1;
        return {
          overflow: document.documentElement.scrollWidth > document.documentElement.clientWidth,
          hasControlPod,
          primaryAction,
          secondaryAction,
          title: document.querySelector('.em-title')?.textContent?.trim(),
          errText,
          errImgs,
          xssTriggered: window.__xss !== undefined,
          msgs: window.__postedMessages,
        };
      })()`);

      assert.equal(emptyAcct.overflow, false, 'Empty Accounts state at 240px must have 0 overflow');
      assert.equal(emptyAcct.hasControlPod, false, 'Empty Accounts state (0 accounts) must NOT render Auto-Switch Control Pod');
      assert.equal(emptyAcct.primaryAction, 'add-account', 'Empty State primary CTA must be Add Account (Google OAuth)');
      assert.equal(emptyAcct.secondaryAction, 'capture-current', 'Empty State secondary CTA must be Capture Current Account');
      assert.equal(emptyAcct.title, 'No Accounts Configured');
      assert.ok(emptyAcct.errText.includes('Core binary missing'));
      assert.equal(emptyAcct.errImgs, 0, 'XSS in error banner must not inject <img>');
      assert.equal(emptyAcct.xssTriggered, false);
      assert.deepEqual(emptyAcct.msgs, [
        { type: 'addAccount' },
        { type: 'captureCurrent' },
        { type: 'addAccountByToken' },
        { type: 'importBackup' },
      ]);

      // Verify Empty State zero-overflow & High Contrast parity (card + primary CTA border) across all 4 VS Code themes at 240px
      const emptyThemeExpectations = [
        { cls: 'vscode-dark', hcBorder: null },
        { cls: 'vscode-light', hcBorder: null },
        { cls: 'vscode-high-contrast', hcBorder: 'rgb(111, 195, 223)' },
        { cls: 'vscode-high-contrast-light', hcBorder: 'rgb(15, 74, 133)' },
      ];
      for (const t of emptyThemeExpectations) {
        await applyThemeInPage(t.cls);
        const emptyTheme = await cdp.evalJson(`(() => {
          const card = document.querySelector('.empty-state');
          const primaryBtn = document.querySelector('.empty-state .btn-primary');
          const cs = card ? getComputedStyle(card) : null;
          const btnCs = primaryBtn ? getComputedStyle(primaryBtn) : null;
          return {
            overflow: document.documentElement.scrollWidth > document.documentElement.clientWidth,
            shadow: cs?.boxShadow,
            borderW: cs?.borderTopWidth,
            primaryBtnShadow: btnCs?.boxShadow,
            primaryBtnBorderW: btnCs?.borderTopWidth,
            primaryBtnBorderColor: btnCs?.borderTopColor,
          };
        })()`);
        assert.equal(emptyTheme.overflow, false, `Empty State at 240px (${t.cls}) must have 0 horizontal overflow`);
        if (t.hcBorder) {
          assert.equal(emptyTheme.shadow, 'none', `Empty State (${t.cls}) must have no boxShadow`);
          assert.equal(emptyTheme.borderW, '1px', `Empty State (${t.cls}) must render 1px contrastBorder`);
          assert.equal(emptyTheme.primaryBtnShadow, 'none', `Empty State .btn-primary (${t.cls}) must have no boxShadow`);
          assert.equal(emptyTheme.primaryBtnBorderW, '1px', `Empty State .btn-primary (${t.cls}) must render 1px contrastBorder`);
          assert.equal(
            emptyTheme.primaryBtnBorderColor,
            t.hcBorder,
            `Empty State .btn-primary (${t.cls}) border must use --vscode-contrastBorder (${t.hcBorder}), got ${emptyTheme.primaryBtnBorderColor}`,
          );
        }
      }
      await applyThemeInPage('vscode-dark');

      // Dismiss error banner
      await cdp.evalJson(`document.querySelector('button[data-action="dismiss-error"]').click();`);
      await waitFrames();
      const afterDismiss = await cdp.evalJson(`Boolean(document.querySelector('.error-banner'))`);
      assert.equal(afterDismiss, false, 'Dismiss button must remove error banner');

      // Check empty Activity state at 240px
      await cdp.evalJson(`document.getElementById('tab-btn-activity').click();`);
      await waitFrames();
      const emptyAct = await cdp.evalJson(`({
        overflow: document.documentElement.scrollWidth > document.documentElement.clientWidth,
        title: document.querySelector('.placeholder-title')?.textContent?.trim(),
      })`);
      assert.equal(emptyAct.overflow, false, 'Empty Activity state at 240px must have 0 overflow');
      assert.equal(emptyAct.title, 'No activity in this window');

      // Verify single-account Auto-Switch enabled renders clean 1-row Control Pod with non-bloating hint
      await cdp.evalJson(`document.getElementById('tab-btn-accounts').click();`);
      await postToWebview({
        type: 'snapshot',
        snapshot: {
          accountCards: [
            {
              id: 'solo-acc-01',
              trackingId: 'solo-acc-01',
              email: 'solo@studio.dev',
              tierName: 'Pro',
              isActive: true,
              isLocal: true,
              isError: false,
              resetTime: '',
            },
          ],
          autoSwitch: { enabled: true, threshold: 5, pool: 'any' },
          activity: null,
          pollIntervalMs: 60_000,
          lastUpdatedMs: Date.now(),
          errorBanner: null,
        },
      });
      const soloPod = await cdp.evalJson(`(() => {
        const pod = document.querySelector('section.control-pod');
        const sw = pod?.querySelector('.sw-toggle');
        return {
          singleAttr: pod?.dataset?.singleAccount,
          rowCount: pod ? pod.querySelectorAll('.pod-row').length : 0,
          podHeight: pod ? Math.round(pod.getBoundingClientRect().height) : 0,
          swTitle: sw?.getAttribute('title') || '',
          swAria: sw?.getAttribute('aria-label') || '',
          overflow: document.documentElement.scrollWidth > document.documentElement.clientWidth,
        };
      })()`);
      assert.equal(soloPod.singleAttr, 'true');
      assert.equal(soloPod.rowCount, 1, 'Single-account Auto-Switch Control Pod must stay strictly 1 row');
      assert.ok(soloPod.podHeight > 0 && soloPod.podHeight <= 42, `Single-account Control Pod must not bloat height (got ${soloPod.podHeight}px)`);
      assert.ok(soloPod.swTitle.length > 0 && soloPod.swAria.includes('add another account'));
      assert.equal(soloPod.overflow, false);

      // Suspended Hero + Standby cards render accurate status copy & Appeal/Check actions without Session expired text
      await postToWebview({
        type: 'snapshot',
        snapshot: {
          accountCards: [
            {
              id: 'hero-banned-01',
              trackingId: 'hero-banned-01',
              email: 'suspended.hero@gmail.com',
              tierName: 'Free',
              isActive: true,
              isLocal: true,
              isError: true,
              banned: true,
              hasAppealUrl: true,
              errorMessage: 'Account suspended · Appeal required',
              resetTime: '',
            },
            {
              id: 'standby-banned-02',
              trackingId: 'standby-banned-02',
              email: 'suspended.noappeal@gmail.com',
              tierName: 'Free',
              isActive: false,
              isLocal: false,
              isError: true,
              banned: true,
              hasAppealUrl: false,
              errorMessage: 'Account suspended by Google',
              resetTime: '',
            },
            {
              id: 'standby-validation-03',
              trackingId: 'standby-validation-03',
              email: 'verify.google@gmail.com',
              tierName: 'Free',
              isActive: false,
              isLocal: false,
              isError: true,
              validationBlocked: true,
              hasValidationUrl: true,
              errorMessage: 'Validation required · Verify Google account',
              resetTime: '',
            },
          ],
          autoSwitch: { enabled: false, threshold: 5, pool: 'any' },
          activity: null,
          pollIntervalMs: 60_000,
          lastUpdatedMs: Date.now(),
          errorBanner: null,
        },
      });
      const bannedDom = await cdp.evalJson(`(() => {
        const hero = document.querySelector('.hero-card[data-account-id="hero-banned-01"]');
        const standby = document.querySelector('.standby-card[data-account-id="standby-banned-02"]');
        const valCard = document.querySelector('.standby-card[data-account-id="standby-validation-03"]');
        const heroBtn = hero?.querySelector('.pill-btn');
        const standbyBtn = standby?.querySelector('.pill-btn');
        const valBtn = valCard?.querySelector('.pill-btn');
        return {
          overflow: document.documentElement.scrollWidth > document.documentElement.clientWidth,
          heroFull: hero?.querySelector('.err-full')?.textContent || '',
          heroShort: hero?.querySelector('.err-short')?.textContent || '',
          heroBtn: heroBtn?.textContent?.trim() || '',
          standbyFull: standby?.querySelector('.err-full')?.textContent || '',
          standbyShort: standby?.querySelector('.err-short')?.textContent || '',
          standbyBtn: standbyBtn?.textContent?.trim() || '',
          valFull: valCard?.querySelector('.err-full')?.textContent || '',
          valShort: valCard?.querySelector('.err-short')?.textContent || '',
          valBtn: valBtn?.textContent?.trim() || '',
          heroBtnInside: heroBtn.getBoundingClientRect().right <= hero.getBoundingClientRect().right + 0.5,
          standbyBtnInside: standbyBtn.getBoundingClientRect().right <= standby.getBoundingClientRect().right + 0.5,
          valBtnInside: valBtn.getBoundingClientRect().right <= valCard.getBoundingClientRect().right + 0.5,
        };
      })()`);
      assert.equal(bannedDom.overflow, false, 'Suspended and validation-blocked cards at 240px must have 0 overflow');
      assert.equal(bannedDom.heroFull, 'Account suspended · Appeal required');
      assert.equal(bannedDom.heroShort, 'Account suspended');
      assert.equal(bannedDom.heroBtn, 'Appeal');
      assert.equal(bannedDom.standbyFull, 'Account suspended by Google');
      assert.equal(bannedDom.standbyShort, 'Account suspended');
      assert.equal(bannedDom.standbyBtn, 'Check');
      assert.equal(bannedDom.valFull, 'Validation required · Verify Google account');
      assert.equal(bannedDom.valShort, 'Validation required');
      assert.equal(bannedDom.valBtn, 'Verify');
      assert.equal(bannedDom.heroBtnInside, true);
      assert.equal(bannedDom.standbyBtnInside, true);
      assert.equal(bannedDom.valBtnInside, true);
    });

    await test('10x Rapid Snapshot Re-renders: preserves focus bookmark, open <details> fold, 0 duplicate listeners & 0 console errors', async () => {
      await setViewport(240);
      await cdp.evalJson(`document.getElementById('tab-btn-accounts').click();`);
      await postToWebview({ type: 'snapshot', snapshot: dirtySnapshot });

      // Open the narrow <details class="claude-compact-fold">, expand Standby dup-03, and focus a standby swap button
      await cdp.evalJson(`
        const d = document.querySelector('details.claude-compact-fold');
        d.open = true;
        d.dispatchEvent(new Event('toggle'));
        document.querySelector('.standby-card[data-account-id="dup-03"] .standby-toggle-btn').click();
        document.querySelector('button[data-action="switch-account"][data-id="dup-17"]').focus();
      `);
      await waitFrames();

      for (let i = 0; i < 10; i++) {
        await postToWebview({
          type: 'snapshot',
          snapshot: { ...dirtySnapshot, lastUpdatedMs: Date.now() - i * 1000 },
        });
      }

      const stress = await cdp.evalJson(`(() => {
        const active = document.activeElement;
        const detailsOpen = Boolean(document.querySelector('details.claude-compact-fold')?.open);
        const standbyExpanded = document.querySelector('.standby-card[data-account-id="dup-03"] .standby-toggle-btn')?.getAttribute('aria-expanded');
        window.__postedMessages = [];
        document.querySelector('.standby-card[data-account-id="dup-17"] .card-more-btn').click();
        document.querySelector('button[data-action="copy-account-token"][data-id="dup-17"]').click();
        document.querySelector('button[data-action="switch-account"][data-id="dup-17"]').click();
        document.querySelector('button[data-action="reauth-account"][data-id="acc-blocked-02"]').click();
        return {
          focusAction: active?.dataset?.action,
          focusId: active?.dataset?.id,
          detailsOpen,
          standbyExpanded,
          msgs: window.__postedMessages,
        };
      })()`);

      assert.equal(stress.focusAction, 'switch-account', 'Focus action must survive 10x rapid snapshot re-renders');
      assert.equal(stress.focusId, 'dup-17', 'Focus account ID must survive 10x rapid snapshot re-renders');
      assert.equal(stress.detailsOpen, true, 'Open .claude-compact-fold state must survive 10x rapid re-renders');
      assert.equal(stress.standbyExpanded, 'true', 'Expanded Standby card must survive 10x rapid re-renders');
      assert.deepEqual(stress.msgs, [
        { type: 'copyAccountToken', accountId: 'dup-17' },
        { type: 'switchAccount', accountId: 'dup-17' },
        { type: 'reauthAccount', accountId: 'acc-blocked-02' },
      ]);
    });

    await test('vscode.getState() Frame-1 Rehydration (retainContextWhenHidden=false): renders immediately with ZERO host messages', async () => {
      const savedState = {
        activeTab: 'accounts',
        snapshot: dirtySnapshot,
      };
      currentHtml = buildHarnessHtml({
        surface: 'sidebar',
        sidebarCss,
        explorerCss,
        jsText,
        preSeededState: savedState,
      });
      await navigateAndWait(320);

      // Send ZERO snapshot messages from host — Frame 1 must paint straight from getState()!
      const rehydrated = await cdp.evalJson(`({
        hasLoadingSkeleton: Boolean(document.querySelector('.loading-card')),
        heroEmail: document.querySelector('.hero-email')?.textContent?.trim(),
        cardCount: document.querySelectorAll('[data-account-id]').length,
        emittedReady: window.__postedMessages.some(m => m.type === 'ready'),
      })`);
      assert.equal(rehydrated.hasLoadingSkeleton, false, 'Frame-1 rehydration must skip loading skeleton');
      assert.equal(rehydrated.heroEmail, fixtureList.accounts[0].email);
      assert.equal(rehydrated.cardCount, 33);
      assert.equal(rehydrated.emittedReady, true);
    });

    await test('960px data-surface="explorer" Full Panel: 2-col split, 4-col KPI, <=20 threads, 7 deduplicated models, 0 XSS & 0 overflow', async () => {
      currentHtml = buildHarnessHtml({
        surface: 'explorer',
        sidebarCss,
        explorerCss,
        jsText,
        preSeededState: null,
      });
      await navigateAndWait(960, 900);
      await postToWebview({ type: 'snapshot', snapshot: dirtySnapshot });

      const exp = await cdp.evalJson(`(() => {
        const split = document.querySelector('.explorer-split');
        const kpi = document.querySelector('.kpi-grid');
        const layout = {
          overflow: document.documentElement.scrollWidth > document.documentElement.clientWidth,
          title: document.querySelector('.explorer-title')?.textContent?.trim(),
          hasSegTabs: Boolean(document.querySelector('.seg-tabs')),
          hasExplorerCta: Boolean(document.querySelector('.explorer-cta')),
          kpiCols: getComputedStyle(kpi).gridTemplateColumns.split(' ').length,
          splitCols: getComputedStyle(split).gridTemplateColumns.split(' ').length,
          modelCount: document.querySelectorAll('.model-row').length,
          threadCount: document.querySelectorAll('.thread-row').length,
          xssTriggered: window.__xss !== undefined,
          injectedImgs: document.querySelectorAll('#app img').length,
        };
        window.__postedMessages = [];
        document.querySelector('button[data-action="set-activity-range"][data-range="30d"]').click();
        document.querySelector('button[data-action="refresh"]').click();
        return { ...layout, msgs: window.__postedMessages };
      })()`);

      assert.equal(exp.overflow, false, 'Explorer panel at 960px must have 0 horizontal overflow');
      assert.equal(exp.title, 'Activity & Cost Explorer');
      assert.equal(exp.hasSegTabs, false, 'Explorer panel must NOT render sidebar segmented tabs');
      assert.equal(exp.hasExplorerCta, false, 'Explorer panel must NOT render self-linking CTA button');
      assert.equal(exp.kpiCols, 4, 'Explorer KPI grid must have 4 columns at 960px');
      assert.equal(exp.splitCols, 2, 'Explorer split must show Models & Recent Threads side-by-side at 960px');
      assert.equal(exp.modelCount, 7, 'Explorer must show all 7 deduplicated models');
      assert.equal(exp.threadCount, 20, 'Explorer must cap 24 threads at <= 20');
      assert.equal(exp.xssTriggered, false, 'Explorer XSS payload must not execute');
      assert.equal(exp.injectedImgs, 0, 'Explorer XSS must not inject <img>');
      assert.deepEqual(exp.msgs, [
        { type: 'setActivityRange', range: '30d' },
        { type: 'refresh' },
      ]);
    });

    await test('Chromium OTS & Visual Verification: ag-icons.woff loads via @font-face (U+EA01 renders filled glyph) & StatusBar Hover SVG decodes cleanly', async () => {
      const woffB64 = fs.readFileSync(path.join(extDir, 'media', 'ag-icons.woff')).toString('base64');
      const sampleFixture = createDirtyStressList(1);
      const md = statusBarTooltip.buildStreamlinedTooltip(sampleFixture.accounts[0], sampleFixture, 5, {
        autoSwitch: { enabled: true, threshold: 5, pool: 'any' },
        themeKind: 2,
      });
      const svgMatch = md.value.match(/src="(data:image\/svg\+xml;base64,[A-Za-z0-9+/=]+)"/);
      assert.ok(svgMatch, 'Tooltip must contain data:image/svg+xml base64 image');

      const probe = await cdp.evalJson(`(async () => {
        const face = new FontFace('ag-switcher-ots-test', 'url(data:font/woff;base64,${woffB64}) format("woff")');
        const loaded = await face.load();
        document.fonts.add(loaded);

        const canvas = document.createElement('canvas');
        canvas.width = 64;
        canvas.height = 64;
        const ctx2d = canvas.getContext('2d');
        ctx2d.clearRect(0, 0, 64, 64);
        ctx2d.fillStyle = '#ffffff';
        ctx2d.font = '48px "ag-switcher-ots-test"';
        ctx2d.textBaseline = 'middle';
        ctx2d.textAlign = 'center';
        ctx2d.fillText('\\uEA01', 32, 32);
        const data = ctx2d.getImageData(0, 0, 64, 64).data;
        let inkedPixels = 0;
        for (let i = 3; i < data.length; i += 4) {
          if (data[i] > 32) inkedPixels++;
        }

        const img = new Image();
        const imgLoaded = await new Promise((resolve) => {
          img.onload = () => resolve({ ok: true, w: img.naturalWidth, h: img.naturalHeight });
          img.onerror = () => resolve({ ok: false, w: 0, h: 0 });
          img.src = ${JSON.stringify(svgMatch[1])};
        });

        return { fontStatus: loaded.status, inkedPixels, imgLoaded };
      })()`);

      assert.equal(probe.fontStatus, 'loaded', 'Chromium OTS must accept ag-icons.woff cleanly');
      assert.ok(
        probe.inkedPixels > 180 && probe.inkedPixels < 3200,
        `U+EA01 glyph must render a crisp filled icon (got ${probe.inkedPixels} inked pixels in 64x64)`,
      );
      assert.equal(probe.imgLoaded.ok, true, 'StatusBar hover SVG data URI must decode cleanly in Chromium');
      assert.equal(probe.imgLoaded.w, 304, 'Unified hover SVG naturalWidth must be 304px');
      assert.ok(probe.imgLoaded.h >= 220, `Unified hover SVG naturalHeight must cover header, both pools & footer (got ${probe.imgLoaded.h})`);
    });

    // === Audit S7 Regression Tests ===
    await test('Audit S7 (S7-01, S7-05, S7-08, S7-15): Blocked card error styling (4 themes), 0% coral & 7d low/depleted severity, 240px pending standby & Re-auth label', async () => {
      currentHtml = buildHarnessHtml({
        surface: 'sidebar',
        sidebarCss,
        explorerCss,
        jsText,
        preSeededState: null,
      });
      await navigateAndWait(240, 900);
      await applyThemeInPage('vscode-dark');

      const future5h = new Date(Date.now() + 3 * 3600_000).toISOString();
      const future7d = new Date(Date.now() + 4 * 86400_000).toISOString();

      // 1. Compare healthy green hero border vs blocked error hero border in Dark, Light, HC Dark & HC Light
      const healthySnap = {
        accountCards: [
          {
            id: 'hero-ok',
            trackingId: 'hero-ok',
            email: 'healthy.hero@gmail.com',
            tierName: 'Pro',
            isActive: true,
            isLocal: true,
            isError: false,
            resetTime: future5h,
            quotaGroups: [
              {
                shortName: 'Gemini',
                name: 'Gemini',
                fiveHour: { bucketId: 'g-5h', window: '5h', percentage: 0, resetTime: future5h },
                weekly: { bucketId: 'g-7d', window: '7d', percentage: 4, resetTime: future7d },
              },
              {
                shortName: 'Claude / 3P',
                name: 'Claude / 3P',
                fiveHour: { bucketId: 'c-5h', window: '5h', percentage: 50, resetTime: future5h },
                weekly: { bucketId: 'c-7d', window: '7d', percentage: 0, resetTime: future7d },
              },
            ],
          },
          {
            id: 'standby-pending',
            trackingId: 'standby-pending',
            email: 'pending.low.enterprise@corp.example',
            tierName: 'Enterprise',
            isActive: false,
            isLocal: false,
            isError: false,
            isPendingTarget: true,
            resetTime: future5h,
            quotaGroups: [
              {
                shortName: 'Gemini',
                name: 'Gemini',
                fiveHour: { bucketId: 'g-5h', window: '5h', percentage: 0, resetTime: future5h },
                weekly: { bucketId: 'g-7d', window: '7d', percentage: 45, resetTime: future7d },
              },
            ],
          },
        ],
        autoSwitch: { enabled: true, threshold: 10, pool: 'any' },
        activity: null,
        pollIntervalMs: 60_000,
        lastUpdatedMs: Date.now(),
        errorBanner: null,
      };
      await postToWebview({ type: 'snapshot', snapshot: healthySnap });

      const healthyMetrics = await cdp.evalJson(`(() => {
        const hero = document.querySelector('.hero-card');
        const g5Pct = hero.querySelector('.pool-gemini .meter-row:nth-of-type(2) .meter-pct');
        const g7Pct = hero.querySelector('.pool-gemini .meter-row:nth-of-type(3) .meter-pct');
        const g7Bar = hero.querySelector('.pool-gemini .meter-row:nth-of-type(3) .bar-fill');
        const foldMeta = hero.querySelector('.claude-compact-fold .fold-meta');
        const pendingCard = document.querySelector('.standby-card[data-account-id="standby-pending"]');
        const toggleBtn = pendingCard.querySelector('.standby-toggle-btn');
        const tierPill = pendingCard.querySelector('.tier-pill');
        const swapBtn = pendingCard.querySelector('.swap-btn');
        const leadErr = pendingCard.querySelector('.lead-ico.is-error');
        return {
          overflow: document.documentElement.scrollWidth > document.documentElement.clientWidth,
          heroBorder: getComputedStyle(hero).borderTopColor,
          heroBg: getComputedStyle(hero).backgroundColor,
          g5Depleted: g5Pct?.classList.contains('is-depleted'),
          g5Color: g5Pct ? getComputedStyle(g5Pct).color : '',
          g7Low: g7Pct?.classList.contains('is-low'),
          g7BarColor: g7Bar ? getComputedStyle(g7Bar).backgroundColor : '',
          foldDepleted: foldMeta?.classList.contains('is-depleted'),
          foldColor: foldMeta ? getComputedStyle(foldMeta).color : '',
          pendingHasClass: pendingCard.classList.contains('is-pending'),
          toggleOverflow: getComputedStyle(toggleBtn).overflow,
          tierHiddenNarrow: getComputedStyle(tierPill).display === 'none',
          noCollisionWithSwap: toggleBtn.getBoundingClientRect().right <= swapBtn.getBoundingClientRect().left + 0.5,
          leadErrTitle: leadErr?.getAttribute('title') || '',
        };
      })()`);
      assert.equal(healthyMetrics.overflow, false, '240px depleted/pending cards must have 0 horizontal overflow');
      assert.equal(healthyMetrics.g5Depleted, true, '0% 5h bucket must carry .is-depleted');
      assert.equal(healthyMetrics.g5Color, 'rgb(241, 76, 76)', '0% 5h meter-pct must use --vscode-errorForeground');
      assert.equal(healthyMetrics.g7Low, true, '4% 7d bucket (<= 10% threshold) must carry .is-low');
      assert.equal(healthyMetrics.g7BarColor, 'rgb(204, 167, 0)', 'Low 7d bar must use --vscode-editorWarning-foreground');
      assert.equal(healthyMetrics.foldDepleted, true, 'Claude fold with 0% 7d must carry .is-depleted');
      assert.equal(healthyMetrics.foldColor, 'rgb(241, 76, 76)', 'Depleted Claude fold-meta must use coral --ag-error');
      assert.equal(healthyMetrics.pendingHasClass, true);
      assert.equal(healthyMetrics.toggleOverflow, 'hidden', '.standby-toggle-btn must clip overflow');
      assert.equal(healthyMetrics.tierHiddenNarrow, true, '240px pending standby hides tier pill to avoid collision');
      assert.equal(healthyMetrics.noCollisionWithSwap, true, 'Pending standby toggle must not collide with swap button');
      assert.equal(healthyMetrics.leadErrTitle, 'Quota depleted', '0% standby must show coral Quota depleted lead icon');

      // 2. Blocked Hero (expired OAuth -> Re-auth) + Blocked Standby styling across Dark, Light, HC Dark & HC Light
      const blockedSnap = {
        ...healthySnap,
        accountCards: [
          {
            id: 'hero-expired',
            trackingId: 'hero-expired',
            email: 'expired.hero@gmail.com',
            tierName: 'Ultra',
            isActive: true,
            isLocal: true,
            isError: true,
            banned: false,
            validationBlocked: false,
            errorMessage: 'Session expired · Re-authentication required',
            resetTime: '',
          },
          {
            id: 'standby-blocked',
            trackingId: 'standby-blocked',
            email: 'forbidden.standby@gmail.com',
            tierName: 'Pro',
            isActive: false,
            isLocal: false,
            isError: true,
            banned: false,
            validationBlocked: false,
            errorMessage: 'Access forbidden · Re-authentication required',
            resetTime: '',
          },
        ],
      };
      await postToWebview({ type: 'snapshot', snapshot: blockedSnap });

      const darkBlocked = await cdp.evalJson(`(() => {
        const hero = document.querySelector('.hero-card.is-blocked');
        const standby = document.querySelector('.standby-card.is-blocked');
        const btn = hero.querySelector('[data-action="reauth-account"]');
        return {
          overflow: document.documentElement.scrollWidth > document.documentElement.clientWidth,
          heroBorder: getComputedStyle(hero).borderTopColor,
          heroBg: getComputedStyle(hero).backgroundColor,
          standbyBorder: getComputedStyle(standby).borderTopColor,
          btnText: btn.textContent?.trim(),
          btnAria: btn.getAttribute('aria-label'),
        };
      })()`);
      assert.equal(darkBlocked.overflow, false, 'Blocked hero with Re-auth button at 240px must have 0 overflow');
      assert.notEqual(darkBlocked.heroBorder, healthyMetrics.heroBorder, 'Blocked hero border must NOT remain healthy green in Dark theme');
      assert.notEqual(darkBlocked.heroBg, healthyMetrics.heroBg, 'Blocked hero background must NOT remain healthy green tint in Dark theme');
      assert.equal(darkBlocked.btnText, 'Re-auth', 'Expired OAuth card must label CTA "Re-auth" (reserving "Verify" for validationBlocked)');
      assert.equal(darkBlocked.btnAria, 'Re-authenticate expired.hero@gmail.com');

      await applyThemeInPage('vscode-high-contrast');
      const hcDarkBlocked = await cdp.evalJson(`(() => {
        const hero = document.querySelector('.hero-card.is-blocked');
        const standby = document.querySelector('.standby-card.is-blocked');
        return {
          heroBg: getComputedStyle(hero).backgroundColor,
          heroBorder: getComputedStyle(hero).borderTopColor,
          standbyBorder: getComputedStyle(standby).borderTopColor,
        };
      })()`);
      assert.equal(hcDarkBlocked.heroBg, 'rgb(0, 0, 0)', 'HC Dark blocked hero must preserve solid editor background');
      assert.equal(hcDarkBlocked.heroBorder, 'rgb(111, 195, 223)', 'HC Dark blocked hero must preserve contrastBorder');
      assert.equal(hcDarkBlocked.standbyBorder, 'rgb(111, 195, 223)', 'HC Dark blocked standby must preserve contrastBorder');

      await applyThemeInPage('vscode-high-contrast-light');
      const hcLightBlocked = await cdp.evalJson(`(() => {
        const hero = document.querySelector('.hero-card.is-blocked');
        return {
          heroBg: getComputedStyle(hero).backgroundColor,
          heroBorder: getComputedStyle(hero).borderTopColor,
        };
      })()`);
      assert.equal(hcLightBlocked.heroBg, 'rgb(255, 255, 255)', 'HC Light blocked hero must preserve solid editor background');
      assert.equal(hcLightBlocked.heroBorder, 'rgb(15, 74, 133)', 'HC Light blocked hero must preserve contrastBorder');
      await applyThemeInPage('vscode-dark');
    });

    await test('Audit S7 (S7-06, S7-12, S7-13): Tab/focusin menu dismissal, non-preset 35% threshold, data-value focus bookmark & dismissed error recurrence', async () => {
      await setViewport(320);
      await postToWebview({
        type: 'snapshot',
        snapshot: {
          ...dirtySnapshot,
          autoSwitch: { enabled: true, threshold: 35, pool: 'gemini' },
          errorBanner: 'Transient sync error',
        },
      });

      // S7-12: Custom non-preset threshold 35% rendered & selected; focus bookmark preserves data-value across snapshot
      await cdp.evalJson(`document.getElementById('asThresholdBtn').click();`);
      await waitFrames();
      const customTh = await cdp.evalJson(`(() => {
        const opt35 = document.querySelector('#asThresholdMenu .as-menu-opt[data-value="35"]');
        const opt15 = document.querySelector('#asThresholdMenu .as-menu-opt[data-value="15"]');
        opt15?.focus();
        return {
          has35: Boolean(opt35),
          selected35: opt35?.getAttribute('aria-selected'),
          focusedBefore: document.activeElement?.dataset?.value,
        };
      })()`);
      assert.equal(customTh.has35, true, 'Custom threshold 35% must be appended to #asThresholdMenu');
      assert.equal(customTh.selected35, 'true', 'Custom threshold 35% must be marked aria-selected="true"');
      assert.equal(customTh.focusedBefore, '15');

      // Background snapshot while focused on data-value="15" must NOT jump back to data-value="0"
      await postToWebview({
        type: 'snapshot',
        snapshot: {
          ...dirtySnapshot,
          autoSwitch: { enabled: true, threshold: 35, pool: 'gemini' },
          lastUpdatedMs: Date.now(),
          errorBanner: 'Transient sync error',
        },
      });
      const focusedAfterSnap = await cdp.evalJson(`document.activeElement?.dataset?.value`);
      assert.equal(focusedAfterSnap, '15', 'Snapshot re-render must preserve focused option data-value');

      // S7-06: Real CDP Tab closes Auto-Switch dropdown & moves focus cleanly to #asPoolBtn
      await pressKey('Tab', 'Tab', 9);
      const afterAsTab = await cdp.evalJson(`({
        menuHidden: document.getElementById('asThresholdMenu')?.classList.contains('hidden'),
        expanded: document.getElementById('asThresholdBtn')?.getAttribute('aria-expanded'),
        activeId: document.activeElement?.id,
      })`);
      assert.equal(afterAsTab.menuHidden, true, 'Tab must dismiss open Auto-Switch dropdown');
      assert.equal(afterAsTab.expanded, 'false');
      assert.equal(afterAsTab.activeId, 'asPoolBtn', 'Tab from threshold menu must advance focus naturally to #asPoolBtn');

      // S7-06: Real CDP Tab closes Hero [⋯] card menu & advances focus outside .card-menu-wrap
      await cdp.evalJson(`document.querySelector('.hero-card .card-more-btn').click();`);
      await waitFrames();
      await pressKey('Tab', 'Tab', 9);
      const afterCardTab = await cdp.evalJson(`({
        menuHidden: document.querySelector('.hero-card .card-menu')?.classList.contains('hidden'),
        expanded: document.querySelector('.hero-card .card-more-btn')?.getAttribute('aria-expanded'),
        insideWrap: Boolean(document.activeElement?.closest('.hero-card .card-menu-wrap')),
      })`);
      assert.equal(afterCardTab.menuHidden, true, 'Tab must dismiss open card [⋯] overflow menu');
      assert.equal(afterCardTab.expanded, 'false');
      assert.equal(afterCardTab.insideWrap, false, 'Tab must advance focus outside .card-menu-wrap');

      // S7-06: Programmatic focusin outside open card menu closes it cleanly
      await cdp.evalJson(`document.querySelector('.hero-card .card-more-btn').click();`);
      await waitFrames();
      await cdp.evalJson(`document.getElementById('tab-btn-activity').focus();`);
      await waitFrames();
      const afterFocusOut = await cdp.evalJson(`({
        menuHidden: document.querySelector('.hero-card .card-menu')?.classList.contains('hidden'),
        activeId: document.activeElement?.id,
      })`);
      assert.equal(afterFocusOut.menuHidden, true, 'focusin outside card menu must close it');
      assert.equal(afterFocusOut.activeId, 'tab-btn-activity');

      // S7-13: Dismissed errorBanner resets when snapshot clears to null and reappears if same error recurs
      await cdp.evalJson(`document.querySelector('button[data-action="dismiss-error"]').click();`);
      await waitFrames();
      assert.equal(await cdp.evalJson(`Boolean(document.querySelector('.error-banner'))`), false);
      await postToWebview({
        type: 'snapshot',
        snapshot: { ...dirtySnapshot, errorBanner: null },
      });
      await postToWebview({
        type: 'snapshot',
        snapshot: { ...dirtySnapshot, errorBanner: 'Transient sync error' },
      });
      const recurred = await cdp.evalJson(
        `document.querySelector('.error-banner .error-banner-text')?.textContent?.trim()`,
      );
      assert.equal(
        recurred,
        'Transient sync error',
        'Recurrence of same errorBanner after a cleared snapshot must render again',
      );
    });

    await test('Audit S7 (S7-07, S7-09, S7-10): 90-bucket volume cap & non-colliding axis labels at 240px, KPI title tooltips & Explorer parity', async () => {
      await setViewport(240);
      await cdp.evalJson(`document.getElementById('tab-btn-activity').click();`);
      await waitFrames();

      const ninetyBuckets = Array.from({ length: 90 }, (_, idx) => ({
        label: `Dec ${String((idx % 28) + 1).padStart(2, '0')}`,
        fullLabel: `2026-12-${String((idx % 28) + 1).padStart(2, '0')}`,
        tokens: 100_000 + idx * 5_000,
        inputTokens: 25_000,
        outputTokens: 15_000,
        cacheTokens: 60_000,
        costUsd: 0.42,
        turns: 3,
        isCurrent: idx === 89,
      }));
      await postToWebview({
        type: 'snapshot',
        snapshot: {
          ...dirtySnapshot,
          activity: {
            ...createDirtyActivitySummary('all', 24),
            range: 'all',
            dateLabel: 'All time · Oct 2026 – Dec 2026',
            buckets: ninetyBuckets,
          },
        },
      });

      const chartMetrics = await cdp.evalJson(`(() => {
        const bars = document.querySelector('.vol-bars');
        const barsR = bars.getBoundingClientRect();
        const cols = [...document.querySelectorAll('.vol-col')];
        const visibleLbls = [...document.querySelectorAll('.vol-lbl')]
          .filter(el => (el.textContent || '').trim().length > 0)
          .map(el => {
            const r = el.getBoundingClientRect();
            return { text: el.textContent.trim(), left: r.left, right: r.right };
          });
        let anyLabelCollision = false;
        for (let i = 1; i < visibleLbls.length; i++) {
          if (visibleLbls[i - 1].right > visibleLbls[i].left + 0.5) {
            anyLabelCollision = true;
          }
        }
        const allLabelsInsideBars = visibleLbls.every(
          l => l.left >= barsR.left - 0.5 && l.right <= barsR.right + 0.5,
        );
        const rangeDateTitle = document.querySelector('.range-date')?.getAttribute('title') || '';
        const kpiValTitles = [...document.querySelectorAll('.kpi-val')].map(el => el.getAttribute('title') || '');
        const kpiSubTitles = [...document.querySelectorAll('.kpi-sub')].map(el => el.getAttribute('title') || '');
        return {
          overflow: document.documentElement.scrollWidth > document.documentElement.clientWidth,
          colCount: cols.length,
          visibleLblCount: visibleLbls.length,
          anyLabelCollision,
          allLabelsInsideBars,
          rangeDateTitle,
          kpiValTitles,
          kpiSubTitles,
        };
      })()`);
      assert.equal(chartMetrics.overflow, false, '90-bucket All-time chart at 240px must have 0 horizontal overflow');
      assert.equal(chartMetrics.colCount, 30, '90-bucket Sidebar chart must downsample to <= 30 bars');
      assert.ok(chartMetrics.visibleLblCount >= 2 && chartMetrics.visibleLblCount <= 5);
      assert.equal(chartMetrics.anyLabelCollision, false, 'Axis labels must NEVER collide horizontally at 240px');
      assert.equal(chartMetrics.allLabelsInsideBars, true, 'First/last axis labels must align inward within .vol-bars');
      assert.equal(chartMetrics.rangeDateTitle, 'All time · Oct 2026 – Dec 2026', '.range-date must expose full title');
      assert.equal(chartMetrics.kpiValTitles.filter(Boolean).length, 4, 'All 4 .kpi-val elements must expose title');
      assert.equal(chartMetrics.kpiSubTitles.filter(Boolean).length, 4, 'All 4 .kpi-sub elements must expose title');

      // S7-10: Explorer surface parity (+N more threads, #lastUpdatedText, .explorer-shell.is-loading)
      currentHtml = buildHarnessHtml({
        surface: 'explorer',
        sidebarCss,
        explorerCss,
        jsText,
        preSeededState: null,
      });
      await navigateAndWait(960, 900);
      await postToWebview({ type: 'snapshot', snapshot: dirtySnapshot });
      await postToWebview({ type: 'loading', loading: true });

      const expParity = await cdp.evalJson(`({
        threadsOverflowNote: document.querySelector('.threads-card .overflow-note')?.textContent?.trim() || '',
        subId: document.querySelector('.explorer-sub')?.id || '',
        hasLoadingClass: document.querySelector('.explorer-shell')?.classList.contains('is-loading') || false,
      })`);
      assert.equal(expParity.threadsOverflowNote, '+4 more threads', 'Explorer must render "+N more threads" overflow note');
      assert.equal(expParity.subId, 'lastUpdatedText', 'Explorer .explorer-sub must have id="lastUpdatedText" for 15s ticker');
      assert.equal(expParity.hasLoadingClass, true, 'Explorer loading message must toggle .explorer-shell.is-loading');

      await postToWebview({ type: 'loading', loading: false });
      const loadingCleared = await cdp.evalJson(
        `document.querySelector('.explorer-shell')?.classList.contains('is-loading') || false`,
      );
      assert.equal(loadingCleared, false, 'Explorer loading=false must clear .explorer-shell.is-loading');

      // Explorer Export CSV & Export JSON header buttons: visible, 0 overflow, post typed exportActivity message
      const expExportCheck = await cdp.evalJson(`(() => {
        window.__postedMessages = [];
        const csvBtn = document.querySelector('.explorer-export-btn[data-format="csv"]');
        const jsonBtn = document.querySelector('.explorer-export-btn[data-format="json"]');
        if (csvBtn) csvBtn.click();
        if (jsonBtn) jsonBtn.click();
        return {
          hasCsv: Boolean(csvBtn) && !csvBtn.disabled,
          hasJson: Boolean(jsonBtn) && !jsonBtn.disabled,
          overflow: document.documentElement.scrollWidth > document.documentElement.clientWidth,
          posted: window.__postedMessages,
        };
      })()`);
      assert.equal(expExportCheck.hasCsv, true, 'Explorer must render enabled Export CSV button when data exists');
      assert.equal(expExportCheck.hasJson, true, 'Explorer must render enabled Export JSON button when data exists');
      assert.equal(expExportCheck.overflow, false, 'Explorer header with Export buttons must have 0 horizontal overflow');
      assert.deepEqual(
        expExportCheck.posted,
        [
          { type: 'exportActivity', format: 'csv' },
          { type: 'exportActivity', format: 'json' },
        ],
        'Clicking Export CSV & Export JSON must post typed exportActivity messages to Extension Host',
      );
    });

    await test('PR 6 UX (Suite B): 24-char Account Labels + XSS escaping, [⋯] -> Set Label… keyboard a11y, and >= 6 standby inline filter across 240px/320px & 4 themes', async () => {
      currentHtml = buildHarnessHtml({
        surface: 'sidebar',
        sidebarCss,
        explorerCss,
        jsText,
        preSeededState: null,
      });
      await navigateAndWait(240, 820);

      // 1. Small setup (5 standby cards): filter input MUST be completely omitted
      const smallSnap = {
        ...dirtySnapshot,
        accountCards: dirtySnapshot.accountCards.slice(0, 6).map((c, idx) =>
          idx === 0
            ? { ...c, label: 'Production Cluster 24Chr' }
            : idx === 1
              ? { ...c, label: XSS_IMG_PAYLOAD }
              : c,
        ),
      };
      await postToWebview({ type: 'snapshot', snapshot: smallSnap });
      const smallCheck = await cdp.evalJson(`({
        hasFilter: Boolean(document.getElementById('standbyFilterInput')),
        heroLabel: document.querySelector('.hero-card .hero-label')?.textContent?.trim() || '',
        xssGlobal: window.__xss,
        overflow240: document.documentElement.scrollWidth > document.documentElement.clientWidth,
      })`);
      assert.equal(smallCheck.hasFilter, false, 'Filter input must be omitted when standbyCards.length < 6');
      assert.equal(smallCheck.heroLabel, 'Production Cluster 24Chr');
      assert.equal(smallCheck.xssGlobal, undefined, 'XSS payload in account label must be strictly escaped');
      assert.equal(smallCheck.overflow240, false, '24-char label on Hero/Standby must have 0 horizontal overflow at 240px');

      // 2. Large setup (>= 6 standby cards) with 24-char labels + XSS label across 240px & 320px and all 4 themes
      const labeledDirtySnap = {
        ...dirtySnapshot,
        accountCards: dirtySnapshot.accountCards.map((c, idx) =>
          idx === 0
            ? { ...c, label: 'Primary Production 24Chr' }
            : c.id === 'dup-01'
              ? { ...c, label: 'Claude Workhorse Primary' }
              : c.id === 'dup-02'
                ? { ...c, label: XSS_IMG_PAYLOAD }
                : c,
        ),
      };
      await postToWebview({ type: 'snapshot', snapshot: labeledDirtySnap });

      const themeList = ['vscode-dark', 'vscode-light', 'vscode-high-contrast', 'vscode-high-contrast-light'];
      for (const width of [240, 320]) {
        await setViewport(width);
        for (const cls of themeList) {
          await applyThemeInPage(cls);
          const layoutCheck = await cdp.evalJson(`(() => {
            const filterEl = document.getElementById('standbyFilterInput');
            const fr = filterEl?.getBoundingClientRect();
            const heroMore = document.querySelector('.hero-card .card-more-btn')?.getBoundingClientRect();
            const heroCard = document.querySelector('.hero-card')?.getBoundingClientRect();
            return {
              hasFilter: Boolean(filterEl),
              filterFits: Boolean(fr && fr.left >= 0 && fr.right <= window.innerWidth + 0.5),
              heroMoreInside: Boolean(heroMore && heroCard && heroMore.right <= heroCard.right + 0.5),
              overflow: document.documentElement.scrollWidth > document.documentElement.clientWidth,
              xss: window.__xss,
            };
          })()`);
          assert.equal(layoutCheck.hasFilter, true, `Filter input must render at ${width}px (${cls})`);
          assert.equal(layoutCheck.filterFits, true, `Filter input must stay inside viewport at ${width}px (${cls})`);
          assert.equal(layoutCheck.heroMoreInside, true, `24-char label must not push [⋯] off Hero card at ${width}px (${cls})`);
          assert.equal(layoutCheck.overflow, false, `Labeled cards + filter must have 0 overflow at ${width}px (${cls})`);
          assert.equal(layoutCheck.xss, undefined, `XSS in label must never execute (${cls})`);
        }
      }
      await applyThemeInPage('vscode-dark');
      await setViewport(240);

      // 3. [⋯] -> Set Label… keyboard accessibility (ArrowDown -> Home -> End -> ArrowUp -> Enter/click)
      await cdp.evalJson(`(() => {
        window.__postedMessages = [];
        document.querySelector('.hero-card .card-more-btn').click();
      })()`);
      await waitFrames();
      await pressKey('End', 'End', 35);
      assert.equal(await cdp.evalJson(`document.activeElement?.dataset?.action`), 'remove-account');
      await pressKey('Home', 'Home', 36);
      assert.equal(await cdp.evalJson(`document.activeElement?.dataset?.action`), 'add-account-channel');
      await pressKey('ArrowDown', 'ArrowDown', 40);
      assert.equal(await cdp.evalJson(`document.activeElement?.dataset?.action`), 'set-account-label');
      await cdp.evalJson(`document.activeElement.click();`);
      await waitFrames();
      const labelMsg = await cdp.evalJson(`({
        msgs: window.__postedMessages,
        menuClosed: Boolean(document.querySelector('.hero-card .card-menu.hidden')),
        focusedMore: Boolean(document.activeElement?.classList?.contains('card-more-btn')),
      })`);
      assert.deepEqual(labelMsg.msgs, [{ type: 'setAccountLabel', accountId: 'acc-long-01' }]);
      assert.equal(labelMsg.menuClosed, true);
      assert.equal(labelMsg.focusedMore, true);

      // 3b. [UIX-001] Pointer click outside open [⋯] menu must NOT collapse menu on mousedown/focusin mid-click
      const midClickCheck = await cdp.evalJson(`(() => {
        window.__postedMessages = [];
        const moreBtn = document.querySelector('.standby-card[data-account-id="dup-02"] .card-more-btn');
        moreBtn.click();
        const menu = document.querySelector('#card-menu-dup-02');
        const swapBtn = document.querySelector('.standby-card[data-account-id="dup-01"] [data-action="switch-account"]');
        document.dispatchEvent(new PointerEvent('pointerdown', { bubbles: true }));
        swapBtn.focus();
        const hiddenMidClick = menu.classList.contains('hidden');
        document.dispatchEvent(new PointerEvent('pointerup', { bubbles: true }));
        swapBtn.click();
        const hiddenAfterClick = menu.classList.contains('hidden');
        return { hiddenMidClick, hiddenAfterClick, msgs: window.__postedMessages };
      })()`);
      assert.equal(midClickCheck.hiddenMidClick, false, 'pointerdown + focusin must NOT collapse card menu before click fires');
      assert.equal(midClickCheck.hiddenAfterClick, true, 'click outside card menu must close it cleanly');
      assert.deepEqual(midClickCheck.msgs, [{ type: 'switchAccount', accountId: 'dup-01' }], 'Sibling [⇄] click must fire reliably');

      // 4. Client-side filter by label and email + IME composition guard + vscode.getState() persistence + Escape clear
      const imeCheck = await cdp.evalJson(`(() => {
        const input = document.getElementById('standbyFilterInput');
        input.focus();
        input.dispatchEvent(new CompositionEvent('compositionstart', { bubbles: true }));
        input.value = 'no_match_ime_draft';
        input.dispatchEvent(new InputEvent('input', { bubbles: true, isComposing: true }));
        const countDuringIme = document.querySelectorAll('.standby-card').length;
        input.value = 'Workhorse';
        input.dispatchEvent(new CompositionEvent('compositionend', { bubbles: true, data: 'Workhorse' }));
        return {
          countDuringIme,
          afterImeIds: [...document.querySelectorAll('.standby-card')].map(el => el.dataset.accountId),
        };
      })()`);
      assert.ok(imeCheck.countDuringIme >= 30, 'Mid-composition IME input must NOT trigger destructive re-render');
      assert.deepEqual(imeCheck.afterImeIds, ['dup-01'], 'compositionend must apply standby filter');

      await cdp.evalJson(`(() => {
        const input = document.getElementById('standbyFilterInput');
        input.focus();
        input.value = 'Workhorse';
        input.dispatchEvent(new Event('input', { bubbles: true }));
      })()`);
      await waitFrames();
      const filteredByLabel = await cdp.evalJson(`({
        visibleIds: [...document.querySelectorAll('.standby-card')].map(el => el.dataset.accountId),
        sectionTitle: document.querySelector('.standby-section .section-title')?.textContent?.trim() || '',
        persistedFilter: window.__savedState?.standbyFilter || '',
        stillFocused: document.activeElement?.id === 'standbyFilterInput',
      })`);
      assert.deepEqual(filteredByLabel.visibleIds, ['dup-01'], 'Typing label query must filter standby cards by label');
      assert.match(filteredByLabel.sectionTitle, /^STANDBY · 1 \/ \d+$/);
      assert.equal(filteredByLabel.persistedFilter, 'Workhorse', 'standbyFilter must persist in vscode.setState()');
      assert.equal(filteredByLabel.stillFocused, true, 'Filter input must preserve focus while typing');

      // Pressing Escape inside non-empty filter clears filter cleanly
      await pressKey('Escape', 'Escape', 27);
      const afterFilterEsc = await cdp.evalJson(`({
        val: document.getElementById('standbyFilterInput')?.value || '',
        cardCount: document.querySelectorAll('.standby-card').length,
        persistedFilter: window.__savedState?.standbyFilter || '',
      })`);
      assert.equal(afterFilterEsc.val, '');
      assert.ok(afterFilterEsc.cardCount >= 30, 'Clearing filter must restore full standby list');
      assert.equal(afterFilterEsc.persistedFilter, '');

      // Rehydration from persisted standbyFilter via vscode.getState()
      currentHtml = buildHarnessHtml({
        surface: 'sidebar',
        sidebarCss,
        explorerCss,
        jsText,
        preSeededState: { activeTab: 'accounts', snapshot: labeledDirtySnap, standbyFilter: 'fresh.free.user' },
      });
      await navigateAndWait(240, 820);
      const rehydratedFilter = await cdp.evalJson(`({
        val: document.getElementById('standbyFilterInput')?.value || '',
        visibleIds: [...document.querySelectorAll('.standby-card')].map(el => el.dataset.accountId),
      })`);
      assert.equal(rehydratedFilter.val, 'fresh.free.user');
      assert.deepEqual(rehydratedFilter.visibleIds, ['acc-no-quota-03'], 'Frame-1 getState() must restore standbyFilter immediately');
    });

    await test('Zero Console Errors & Zero Uncaught Page Exceptions across entire Chromium Suite B', () => {
      assert.deepEqual(cdp.errors, [], `Browser reported console/page errors: ${cdp.errors.join(' | ')}`);
    });
  } finally {
    try {
      await cdp?.send('Browser.close');
    } catch {
      // Ignore if already closed
    }
    cdp?.close();
    if (proc.exitCode === null) {
      proc.kill();
      await Promise.race([
        new Promise((r) => proc.once('exit', r)),
        new Promise((r) => setTimeout(r, 2000)),
      ]);
    }
    server.close();
    try {
      fs.rmSync(userDataDir, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 });
    } catch {
      // Best-effort temp profile cleanup on Windows
    }
  }
}

try {
  const { cardBuilder, statusBarTooltip } = await runSuiteA();
  if (!process.argv.includes('--suite-a-only')) {
    await runSuiteB(cardBuilder, statusBarTooltip);
  } else {
    console.log('\n=== Suite B skipped (--suite-a-only) ===');
  }
} finally {
  if (initialGeminiEnv === undefined) {
    delete process.env.AG_SWITCHER_GEMINI_DIR;
  } else {
    process.env.AG_SWITCHER_GEMINI_DIR = initialGeminiEnv;
  }
  try {
    fs.rmSync(globalQaGeminiDir, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 });
  } catch {
    // Best-effort temp cleanup on Windows
  }
}

console.log(`\nSummary: ${passed} passed, ${failed} failed.`);
if (failed > 0) {
  process.exit(1);
}
