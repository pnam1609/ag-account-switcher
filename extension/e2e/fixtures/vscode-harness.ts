import { execFileSync, spawnSync } from 'node:child_process';
import * as crypto from 'node:crypto';
import * as fs from 'node:fs';
import * as os from 'node:os';
import * as path from 'node:path';
import {
  _electron as electron,
  type ElectronApplication,
  expect,
  type Frame,
  type Page,
  test as base,
} from '@playwright/test';
import { downloadAndUnzipVSCode, SilentReporter } from '@vscode/test-electron';
import { MockGoogleCloudServer } from './mock-google-server';

export const EXT_ROOT_DIR = path.resolve(__dirname, '..', '..');
export const REPO_ROOT_DIR = path.resolve(EXT_ROOT_DIR, '..');
const COMPANION_EXT_DIR = path.join(__dirname, 'mock-antigravity-companion');

function loadLocalE2eEnvFile(): void {
  const candidates = [
    path.join(EXT_ROOT_DIR, '.env.e2e.local'),
    path.join(REPO_ROOT_DIR, '.env.e2e.local'),
  ];
  for (const envPath of candidates) {
    if (!fs.existsSync(envPath)) continue;
    const raw = fs.readFileSync(envPath, 'utf8');
    for (const line of raw.split(/\r?\n/)) {
      const trimmed = line.trim();
      if (!trimmed || trimmed.startsWith('#')) continue;
      const eq = trimmed.indexOf('=');
      if (eq <= 0) continue;
      const key = trimmed.slice(0, eq).trim();
      let val = trimmed.slice(eq + 1).trim();
      if (
        (val.startsWith('"') && val.endsWith('"')) ||
        (val.startsWith("'") && val.endsWith("'"))
      ) {
        val = val.slice(1, -1);
      }
      if (!process.env[key] && val.length > 0) {
        process.env[key] = val;
      }
    }
  }
}

loadLocalE2eEnvFile();

export function getLiveGoogleTestTokens(): string[] {
  return [
    process.env.AG_E2E_REFRESH_TOKEN_1?.trim() || '',
    process.env.AG_E2E_REFRESH_TOKEN_2?.trim() || '',
    process.env.AG_E2E_REFRESH_TOKEN_3?.trim() || '',
  ].filter((t) => t.length > 0);
}

export interface PortableProfileSeed {
  id: string;
  email: string;
  displayName?: string;
  preferredTrack?: 'standard' | 'unified' | 'gcp';
  refreshToken: string;
  accessToken?: string;
  tier?: string;
  gemini5h?: number;
  gemini7d?: number;
  claude5h?: number;
  claude7d?: number;
  disabled?: boolean;
  banned?: boolean;
  validationBlocked?: boolean;
  isForbidden?: boolean;
  omitQuota?: boolean;
  lastUpdatedOffsetSec?: number;
}

export interface SandboxRuntimeStatePatch {
  ide_running?: boolean;
  classic_running?: boolean;
  agy_cli_active?: boolean;
  wsl_active_distro?: string | null;
  wsl_unverifiable_reason?: string | null;
}

export interface FakeHubControlState {
  activeEmail: string;
  gemini5hFraction?: number;
  claude5hFraction?: number;
  runningCascades?: string[];
  expectedResumeCascades?: string[];
  stallGetAuthStatusMs?: number;
  refuseEmailAdoption?: boolean;
  pinLowQuotaAfterReconnect?: boolean;
  getAuthStatusCalls?: number;
  bootGeneration?: number;
  resumedFromRunningProto?: boolean;
  streamedChunks?: string[];
  currentPort?: number;
  currentPid?: number;
}

export interface CompanionDiagnostics {
  reconnectCount: number;
  currentHubPort: number | null;
  hubPid: number | null;
}

interface WorkerWorkbenchSession {
  app: ElectronApplication;
  page: Page;
  sandboxRoot: string;
  userDataDir: string;
  extensionsDir: string;
  workspaceDir: string;
  mockGoogle: MockGoogleCloudServer | null;
  coreBinPath: string;
}

export class WorkbenchTestController {
  private cachedSidebarFrame: Frame | null = null;

  constructor(private readonly session: WorkerWorkbenchSession) {}

  public get app(): ElectronApplication {
    return this.session.app;
  }

  public get page(): Page {
    return this.session.page;
  }

  public get sandboxRoot(): string {
    return this.session.sandboxRoot;
  }

  public get mockGoogle(): MockGoogleCloudServer {
    if (!this.session.mockGoogle) {
      throw new Error('MockGoogleCloudServer is disabled in Live Google E2E mode');
    }
    return this.session.mockGoogle;
  }

  public resolveCoreBinary(): string {
    return this.session.coreBinPath;
  }

  /** Fast ~120ms per-test sandbox & Extension Host reset without rebooting Electron. */
  public async resetSandboxForTest(): Promise<void> {
    this.cachedSidebarFrame = null;
    this.session.mockGoogle?.resetDefaults();

    // 1. Stop any running fake hub first before wiping sandbox files
    await this.companionRpc('stopHub').catch(() => undefined);

    // 2. Wipe mutable sandbox directories while preserving RPC channel directory
    for (const sub of ['vault', 'home', 'appdata', 'keyring', 'wsl-home']) {
      const target = path.join(this.sandboxRoot, sub);
      rmSyncWithRetries(target);
    }
    for (const file of ['clipboard.txt', 'runtime-state.json', 'hub-control.json']) {
      rmSyncWithRetries(path.join(this.sandboxRoot, file));
    }

    fs.mkdirSync(path.join(this.sandboxRoot, 'vault', 'accounts'), { recursive: true });
    fs.mkdirSync(path.join(this.sandboxRoot, 'home', '.gemini', 'antigravity', 'daemon'), {
      recursive: true,
    });
    fs.mkdirSync(path.join(this.sandboxRoot, 'appdata'), { recursive: true });

    // 3. Reset extension settings, close extra editors, focus sidebar, and refresh snapshot
    await this.companionRpc('resetForNextTest');

    // 4. Ensure persisted Webview `vscode.getState()` starts on the default `Accounts` tab
    const frame = await this.getSidebarFrame().catch(() => null);
    if (frame) {
      const accountsTab = frame.locator('#tab-btn-accounts[aria-selected="false"]');
      if ((await accountsTab.count().catch(() => 0)) > 0) {
        await accountsTab.click().catch(() => undefined);
      }
    }
  }

  public async companionRpc<T = unknown>(
    action: string,
    extra: Record<string, unknown> = {},
    timeoutMs = 15_000,
  ): Promise<T> {
    const id = `${Date.now()}-${crypto.randomUUID()}`;
    const reqPath = path.join(this.sandboxRoot, 'companion-rpc-req.json');
    const resPath = path.join(this.sandboxRoot, 'companion-rpc-res.json');

    const tmpReq = `${reqPath}.tmp.${process.pid}.${Date.now()}`;
    fs.writeFileSync(tmpReq, JSON.stringify({ id, action, ...extra }), 'utf8');
    renameSyncWithRetries(tmpReq, reqPath);

    const deadline = Date.now() + timeoutMs;
    while (Date.now() < deadline) {
      if (fs.existsSync(resPath)) {
        try {
          const parsed = JSON.parse(fs.readFileSync(resPath, 'utf8')) as {
            id?: string;
            ok?: boolean;
            data?: T;
            error?: string;
          };
          if (parsed.id === id) {
            if (!parsed.ok) {
              throw new Error(`Companion RPC '${action}' failed: ${parsed.error || 'unknown'}`);
            }
            return parsed.data as T;
          }
        } catch (err) {
          if (err instanceof Error && err.message.startsWith('Companion RPC')) {
            throw err;
          }
        }
      }
      await new Promise((r) => setTimeout(r, 35));
    }
    throw new Error(`Timed out after ${timeoutMs}ms waiting for companion RPC '${action}'`);
  }

  public async executeCommand<T = unknown>(command: string, ...args: unknown[]): Promise<T> {
    const res = await this.companionRpc<{ result: T }>('executeCommand', { command, args });
    return res.result;
  }

  public async getSidebarFrame(): Promise<Frame> {
    if (this.cachedSidebarFrame && !this.cachedSidebarFrame.isDetached()) {
      try {
        const count = await this.cachedSidebarFrame
          .locator('body[data-surface="sidebar"] #app.ag-root')
          .count();
        if (count > 0) {
          return this.cachedSidebarFrame;
        }
      } catch {
        this.cachedSidebarFrame = null;
      }
    }

    await this.executeCommand('antigravitySwitcher.accountsView.focus').catch(() => undefined);

    const timeoutMs = process.platform === 'win32' ? 45_000 : 30_000;
    const deadline = Date.now() + timeoutMs;
    while (Date.now() < deadline) {
      for (const frame of this.page.frames()) {
        if (frame.isDetached()) continue;
        try {
          const count = await frame.locator('body[data-surface="sidebar"] #app.ag-root').count();
          if (count > 0) {
            this.cachedSidebarFrame = frame;
            return frame;
          }
        } catch {
          // frame navigating or cross-context transition
        }
      }
      await new Promise((r) => setTimeout(r, 120));
    }
    throw new Error('AG Account Switcher Sidebar Webview iframe did not mount within timeout');
  }

  public async getExplorerFrame(): Promise<Frame> {
    const deadline = Date.now() + 25_000;
    while (Date.now() < deadline) {
      for (const frame of this.page.frames()) {
        if (frame.isDetached()) continue;
        try {
          const count = await frame.locator('body[data-surface="explorer"] #app.ag-root').count();
          if (count > 0) {
            return frame;
          }
        } catch {
          // ignore
        }
      }
      await new Promise((r) => setTimeout(r, 100));
    }
    throw new Error('Activity & Cost Explorer Webview panel iframe did not mount within timeout');
  }

  public async runCommandPalette(commandTitle: string): Promise<void> {
    await this.executeCommand('workbench.action.quickOpen', `>${commandTitle}`);
    const input = this.page.locator('.quick-input-widget input.input');
    await expect(input).toBeVisible();
    const row = this.page
      .locator('.quick-input-list .monaco-list-row')
      .filter({ hasText: commandTitle })
      .first();
    await expect(row).toBeVisible();
    await row.click();
  }

  public invokeCoreCliJson<T = unknown>(args: string[]): T {
    const env: NodeJS.ProcessEnv = {
      ...process.env,
      AG_SWITCHER_SANDBOX_ROOT: this.sandboxRoot,
    };
    if (this.session.mockGoogle) {
      env.AG_SWITCHER_TEST_GOOGLE_BASE_URL = this.session.mockGoogle.baseUrl;
    }
    const raw = execFileSync(this.session.coreBinPath, ['--json', ...args], {
      env,
      encoding: 'utf8',
      timeout: 20_000,
      windowsHide: true,
    });
    const parsed = JSON.parse(raw.trim()) as { ok: boolean; data?: T; error?: { code: string; message: string } };
    if (!parsed.ok) {
      throw new Error(`Core CLI [${parsed.error?.code}]: ${parsed.error?.message}`);
    }
    return parsed.data as T;
  }

  public async seedAccounts(profiles: PortableProfileSeed[], activeEmail?: string): Promise<void> {
    const nowSec = Math.floor(Date.now() / 1000);
    const future5h = new Date(Date.now() + 4 * 3600_000).toISOString();
    const future7d = new Date(Date.now() + 5 * 86400_000).toISOString();

    const archiveProfiles = profiles.map((p, idx) => {
      const track = p.preferredTrack ?? 'unified';
      const emailHex = Buffer.from(p.email).toString('hex').slice(0, 16);
      const access = p.accessToken ?? `ya29.e2e_seed_access_${emailHex}_${p.id}`;
      // Also register in MockGoogleCloudServer so subsequent switches/refreshes succeed
      this.session.mockGoogle?.registerAccount({
        refreshToken: p.refreshToken,
        email: p.email,
        name: p.displayName || p.email.split('@')[0],
        tier: p.tier ?? 'Google AI Pro',
        projectId: `e2e-proj-${idx + 1}`,
        gemini5h: p.gemini5h ?? 0.85,
        gemini7d: p.gemini7d ?? 0.9,
        claude5h: p.claude5h ?? 0.78,
        claude7d: p.claude7d ?? 0.84,
      });

      return {
        id: p.id,
        email: p.email,
        display_name: p.displayName ?? null,
        preferred_track: track,
        grants: {
          [track]: {
            access_token: access,
            refresh_token: p.refreshToken,
            expires_in: 3600,
            expires_at: nowSec + 3600,
            token_type: 'Bearer',
          },
        },
        quota: p.omitQuota
          ? null
          : {
              subscription_tier: p.tier ?? 'Google AI Pro',
              last_updated: nowSec - (p.lastUpdatedOffsetSec ?? 10),
              is_forbidden: Boolean(p.isForbidden),
              models: [],
              groups: [
                {
                  display_name: 'Gemini',
                  buckets: [
                    {
                      bucket_id: 'gemini-5h',
                      window: '5h',
                      remaining_fraction: p.gemini5h ?? 0.85,
                      reset_time: future5h,
                    },
                    {
                      bucket_id: 'gemini-7d',
                      window: '7d',
                      remaining_fraction: p.gemini7d ?? 0.9,
                      reset_time: future7d,
                    },
                  ],
                },
                {
                  display_name: 'Claude / 3P',
                  buckets: [
                    {
                      bucket_id: 'claude-5h',
                      window: '5h',
                      remaining_fraction: p.claude5h ?? 0.78,
                      reset_time: future5h,
                    },
                    {
                      bucket_id: 'claude-7d',
                      window: '7d',
                      remaining_fraction: p.claude7d ?? 0.84,
                      reset_time: future7d,
                    },
                  ],
                },
              ],
            },
        disabled: Boolean(p.disabled),
        banned: Boolean(p.banned),
        validation_blocked: Boolean(p.validationBlocked),
        created_at: nowSec - 600,
        last_used: nowSec - idx * 30,
      };
    });

    const archiveFile = path.join(this.sandboxRoot, `seed-${Date.now()}.json`);
    fs.writeFileSync(
      archiveFile,
      JSON.stringify(
        {
          magic: 'ag-account-switcher-archive-v2',
          exported_at: nowSec,
          profiles: archiveProfiles,
        },
        null,
        2,
      ),
      'utf8',
    );
    this.invokeCoreCliJson(['import-backup', '--in', archiveFile]);
    rmSyncWithRetries(archiveFile);

    if (activeEmail) {
      const target = profiles.find((p) => p.email.toLowerCase() === activeEmail.toLowerCase());
      if (target) {
        this.invokeCoreCliJson(['switch', '--id', target.id, '--targets', 'all']);
      }
    }

    await this.executeCommand('antigravitySwitcher.refreshAll');
  }

  /**
   * Triggers `ExternalSyncWatcher` (`vaultChanged = true` -> `SwitcherController.refreshState(false)`)
   * so the Extension Host reloads `core.list()` + `core.hubStatus()` WITHOUT calling `refreshQuotas()`
   * against `MockGoogleCloudServer` (used when testing divergent stale vault quota vs live Hub quota).
   */
  public async refreshLocalOnly(): Promise<void> {
    const indexPath = path.join(this.sandboxRoot, 'vault', 'index.json');
    if (fs.existsSync(indexPath)) {
      const raw = fs.readFileSync(indexPath, 'utf8');
      const next = raw.endsWith('\n\n') ? `${raw.trimEnd()}\n` : `${raw.trimEnd()}\n\n`;
      fs.writeFileSync(indexPath, next, 'utf8');
    }
    await new Promise((r) => setTimeout(r, 650));
  }

  public writeRuntimeState(state: SandboxRuntimeStatePatch): void {
    const target = path.join(this.sandboxRoot, 'runtime-state.json');
    fs.writeFileSync(target, JSON.stringify(state, null, 2), 'utf8');
  }

  public async startFakeHub(initial: FakeHubControlState): Promise<void> {
    const controlPath = path.join(this.sandboxRoot, 'hub-control.json');
    const fullState: FakeHubControlState = {
      gemini5hFraction: 0.92,
      claude5hFraction: 0.64,
      runningCascades: [],
      expectedResumeCascades: [],
      stallGetAuthStatusMs: 0,
      getAuthStatusCalls: 0,
      bootGeneration: 1,
      resumedFromRunningProto: false,
      streamedChunks: [],
      ...initial,
    };
    fs.writeFileSync(controlPath, JSON.stringify(fullState, null, 2), 'utf8');
    await this.companionRpc('startHub');
  }

  public readHubControl(): FakeHubControlState {
    const controlPath = path.join(this.sandboxRoot, 'hub-control.json');
    return JSON.parse(fs.readFileSync(controlPath, 'utf8')) as FakeHubControlState;
  }

  public updateHubControl(patch: Partial<FakeHubControlState>): FakeHubControlState {
    const controlPath = path.join(this.sandboxRoot, 'hub-control.json');
    const curr = this.readHubControl();
    const next = { ...curr, ...patch };
    const tmp = `${controlPath}.tmp.${Date.now()}`;
    fs.writeFileSync(tmp, JSON.stringify(next, null, 2), 'utf8');
    renameSyncWithRetries(tmp, controlPath);
    return next;
  }

  public readCompanionDiagnostics(): CompanionDiagnostics {
    const p = path.join(this.sandboxRoot, 'companion-state.json');
    if (!fs.existsSync(p)) {
      return { reconnectCount: 0, currentHubPort: null, hubPid: null };
    }
    return JSON.parse(fs.readFileSync(p, 'utf8')) as CompanionDiagnostics;
  }

  public readSandboxClipboard(): string {
    const p = path.join(this.sandboxRoot, 'clipboard.txt');
    return fs.existsSync(p) ? fs.readFileSync(p, 'utf8') : '';
  }

  public async saveEvidenceScreenshot(slug: string): Promise<string> {
    const dir = path.join(EXT_ROOT_DIR, 'test-results', 'evidence');
    fs.mkdirSync(dir, { recursive: true });
    const safeSlug = slug.replace(/[^a-zA-Z0-9_-]+/g, '-');
    const outPath = path.join(dir, `${process.platform}-${safeSlug}.png`);
    await this.page.screenshot({ path: outPath });
    return outPath;
  }
}

function renameSyncWithRetries(src: string, dest: string): void {
  for (let attempt = 1; attempt <= 8; attempt++) {
    try {
      fs.renameSync(src, dest);
      return;
    } catch (err) {
      if (attempt === 8) {
        throw err;
      }
      Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 25 * attempt);
    }
  }
}

function rmSyncWithRetries(target: string): void {
  for (let attempt = 1; attempt <= 5; attempt++) {
    try {
      fs.rmSync(target, { recursive: true, force: true });
      return;
    } catch {
      if (attempt < 5) {
        Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 40 * attempt);
      }
    }
  }
}

function resolveStagedCoreBinary(): string {
  const exe = process.platform === 'win32' ? 'ag-switcher-core.exe' : 'ag-switcher-core';
  const candidates = [
    path.join(EXT_ROOT_DIR, 'bin', `${process.platform}-${process.arch}`, exe),
    path.join(EXT_ROOT_DIR, 'bin', exe),
    path.join(REPO_ROOT_DIR, 'core', 'target', 'release', exe),
    path.join(REPO_ROOT_DIR, 'core', 'target', 'debug', exe),
  ];
  const found = candidates.find((p) => fs.existsSync(p));
  if (!found) {
    throw new Error(`ag-switcher-core binary not found. Run 'node scripts/build-local.mjs' first.`);
  }
  return found;
}

async function closeElectronAppSafely(app: ElectronApplication): Promise<void> {
  const proc = app.process();
  let timedOut = false;
  await Promise.race([
    app.close().catch(() => undefined),
    new Promise<void>((resolve) => {
      setTimeout(() => {
        timedOut = true;
        resolve();
      }, 8_000);
    }),
  ]);

  if (timedOut && proc?.pid) {
    try {
      if (process.platform === 'win32') {
        spawnSync('taskkill', ['/PID', String(proc.pid), '/T', '/F'], { windowsHide: true });
      } else {
        process.kill(-proc.pid, 'SIGKILL');
      }
    } catch {
      try {
        proc.kill('SIGKILL');
      } catch {
        // already exited
      }
    }
  }
}

async function createWorkbenchSession(useLiveGoogle: boolean): Promise<WorkerWorkbenchSession> {
  const coreBinPath = resolveStagedCoreBinary();
  const executablePath =
    process.env.VSCODE_EXECUTABLE_PATH?.trim() ||
    (await downloadAndUnzipVSCode({
      cachePath: path.join(EXT_ROOT_DIR, '.vscode-test'),
      version: 'stable',
      reporter: new SilentReporter(),
    }));

  const mockGoogle = useLiveGoogle ? null : new MockGoogleCloudServer();
  if (mockGoogle) {
    await mockGoogle.start();
  }

  const sandboxRoot = fs.mkdtempSync(path.join(os.tmpdir(), 'ag-e2e-sb-'));
  const userDataDir = fs.mkdtempSync(path.join(os.tmpdir(), 'ag-e2e-ud-'));
  const extensionsDir = fs.mkdtempSync(path.join(os.tmpdir(), 'ag-e2e-ex-'));
  const workspaceDir = fs.mkdtempSync(path.join(os.tmpdir(), 'ag-e2e-ws-'));

  fs.mkdirSync(path.join(sandboxRoot, 'vault', 'accounts'), { recursive: true });
  fs.mkdirSync(path.join(sandboxRoot, 'home', '.gemini', 'antigravity', 'daemon'), {
    recursive: true,
  });
  fs.mkdirSync(path.join(sandboxRoot, 'appdata'), { recursive: true });
  fs.writeFileSync(path.join(workspaceDir, 'README.md'), '# AG Account Switcher E2E Workspace\n', 'utf8');

  const userSettingsDir = path.join(userDataDir, 'User');
  fs.mkdirSync(userSettingsDir, { recursive: true });
  fs.writeFileSync(
    path.join(userSettingsDir, 'settings.json'),
    JSON.stringify(
      {
        'chat.disableAIFeatures': true,
        'security.workspace.trust.enabled': false,
        'workbench.startupEditor': 'none',
        'workbench.tips.enabled': false,
        'workbench.welcomePage.walkthroughs.openOnInstall': false,
        'telemetry.telemetryLevel': 'off',
        'update.mode': 'none',
        'extensions.autoUpdate': false,
        'extensions.autoCheckUpdates': false,
        'window.restoreWindows': 'none',
        'window.dialogStyle': 'custom',
        'antigravitySwitcher.autoCaptureOnStartup': false,
        'antigravitySwitcher.liveExternalSync': true,
        'antigravitySwitcher.pollIntervalSeconds': 60,
      },
      null,
      2,
    ),
    'utf8',
  );

  const launchEnv: Record<string, string> = {};
  for (const [k, v] of Object.entries(process.env)) {
    if (typeof v === 'string') {
      launchEnv[k] = v;
    }
  }
  launchEnv.AG_SWITCHER_SANDBOX_ROOT = sandboxRoot;
  launchEnv.AG_SWITCHER_SANDBOX_COOLDOWN_MS = '1500';
  launchEnv.AG_SWITCHER_SANDBOX_ALERT_COOLDOWN_MS = '1500';
  launchEnv.AG_E2E_NODE_BINARY = process.execPath;
  if (mockGoogle) {
    launchEnv.AG_SWITCHER_TEST_GOOGLE_BASE_URL = mockGoogle.baseUrl;
  } else {
    delete launchEnv.AG_SWITCHER_TEST_GOOGLE_BASE_URL;
  }

  const hideOffscreenLocally = !process.env.CI && !process.env.AG_E2E_HEADED;
  const launchArgs = [
    '--no-sandbox',
    '--disable-crash-reporter',
    '--disable-updates',
    '--disable-workspace-trust',
    '--disable-extensions',
    '--skip-welcome',
    '--skip-release-notes',
    '--disable-gpu',
    '--disable-renderer-backgrounding',
    '--disable-backgrounding-occluded-windows',
    '--window-size=1280,860',
    ...(hideOffscreenLocally ? ['--window-position=-32000,-32000'] : []),
    `--user-data-dir=${userDataDir}`,
    `--extensions-dir=${extensionsDir}`,
    `--extensionDevelopmentPath=${EXT_ROOT_DIR}`,
    `--extensionDevelopmentPath=${COMPANION_EXT_DIR}`,
    workspaceDir,
  ];

  const app = await electron.launch({
    executablePath,
    env: launchEnv,
    args: launchArgs,
  });

  const page = await app.firstWindow();
  await page.locator('.monaco-workbench').waitFor({ state: 'visible', timeout: 45_000 });

  const session: WorkerWorkbenchSession = {
    app,
    page,
    sandboxRoot,
    userDataDir,
    extensionsDir,
    workspaceDir,
    mockGoogle,
    coreBinPath,
  };

  // Wait until the companion extension's RPC listener inside the Extension Host is live
  const ctrl = new WorkbenchTestController(session);
  await ctrl.companionRpc('ping', {}, 30_000);

  return session;
}

async function teardownWorkbenchSession(session: WorkerWorkbenchSession): Promise<void> {
  await closeElectronAppSafely(session.app);
  await session.mockGoogle?.stop();
  rmSyncWithRetries(session.sandboxRoot);
  rmSyncWithRetries(session.userDataDir);
  rmSyncWithRetries(session.extensionsDir);
  rmSyncWithRetries(session.workspaceDir);
}

function buildE2eTest(useLiveGoogle: boolean) {
  return base.extend<
    {
      wb: WorkbenchTestController;
      sidebar: Frame;
      page: Page;
    },
    {
      workerSession: WorkerWorkbenchSession;
    }
  >({
    workerSession: [
      async ({}, use) => {
        const session = await createWorkbenchSession(useLiveGoogle);
        try {
          await use(session);
        } finally {
          await teardownWorkbenchSession(session);
        }
      },
      { scope: 'worker' },
    ],
    wb: async ({ workerSession }, use) => {
      const controller = new WorkbenchTestController(workerSession);
      await controller.resetSandboxForTest();
      await use(controller);
    },
    page: async ({ wb }, use) => {
      await use(wb.page);
    },
    sidebar: async ({ wb }, use) => {
      const frame = await wb.getSidebarFrame();
      await use(frame);
    },
  });
}

/** Hermetic Real-VS-Code E2E test fixture (runs on every PR across Windows, Linux, and macOS). */
export const e2e = buildE2eTest(false);

/** Live Real-Google-API E2E test fixture (uses 2-3 dedicated Free Google Test Account refresh tokens). */
export const e2eLiveGoogle = buildE2eTest(true);

export { expect };
