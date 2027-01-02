import { type ChildProcess, execFileSync, spawn, spawnSync } from 'node:child_process';
import * as crypto from 'node:crypto';
import * as fs from 'node:fs';
import * as os from 'node:os';
import * as path from 'node:path';
import {
  _electron as electron,
  type ElectronApplication,
  expect,
  type Frame,
  type Locator,
  type Page,
  test as base,
} from '@playwright/test';
import { downloadAndUnzipVSCode, SilentReporter } from '@vscode/test-electron';
import { MockGoogleCloudServer } from './mock-google-server';

export const EXT_ROOT_DIR = path.resolve(__dirname, '..', '..');
export const REPO_ROOT_DIR = path.resolve(EXT_ROOT_DIR, '..');
const EXT_PACKAGE_JSON = JSON.parse(
  fs.readFileSync(path.join(EXT_ROOT_DIR, 'package.json'), 'utf8'),
) as { publisher: string; name: string };
export const EXT_STORAGE_ID = `${EXT_PACKAGE_JSON.publisher}.${EXT_PACKAGE_JSON.name}`;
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

/**
 * Resolves the locally installed Google Antigravity IDE Electron executable if present on disk.
 * Returns `null` on clean hosted CI VMs where only `@vscode/test-electron` VS Code is available.
 */
export function resolveInstalledAntigravityIdeBinary(): string | null {
  const explicit = process.env.AG_E2E_ANTIGRAVITY_EXECUTABLE_PATH?.trim();
  if (explicit && fs.existsSync(explicit)) {
    return explicit;
  }

  const candidates: string[] = [];
  if (process.platform === 'win32') {
    const localAppData = process.env.LOCALAPPDATA || path.join(os.homedir(), 'AppData', 'Local');
    candidates.push(
      path.join(localAppData, 'Programs', 'Antigravity IDE', 'Antigravity IDE.exe'),
      path.join(localAppData, 'Programs', 'antigravity-ide', 'Antigravity IDE.exe'),
    );
  } else if (process.platform === 'darwin') {
    candidates.push(
      '/Applications/Antigravity IDE.app/Contents/MacOS/Electron',
      '/Applications/Antigravity IDE.app/Contents/MacOS/Antigravity IDE',
      path.join(os.homedir(), 'Applications', 'Antigravity IDE.app', 'Contents', 'MacOS', 'Electron'),
    );
  } else {
    candidates.push(
      '/usr/bin/antigravity-ide',
      '/usr/local/bin/antigravity-ide',
      '/opt/Antigravity IDE/antigravity-ide',
      '/opt/antigravity-ide/antigravity-ide',
    );
  }

  return candidates.find((p) => fs.existsSync(p)) ?? null;
}

function normalizePlatformExecutablePath(rawPath: string): string {
  if (fs.existsSync(rawPath) && fs.statSync(rawPath).isFile()) {
    return rawPath;
  }
  if (process.platform === 'darwin') {
    // Handle `.app` bundle root OR `@vscode/test-electron` returning legacy `Contents/MacOS/Electron`
    // when VS Code 1.151+ renamed the macOS binary to `Contents/MacOS/Code` (`CFBundleExecutable`).
    const macOsDir = rawPath.endsWith('.app')
      ? path.join(rawPath, 'Contents', 'MacOS')
      : path.dirname(rawPath);
    const infoPlist = path.resolve(macOsDir, '..', 'Info.plist');
    if (fs.existsSync(infoPlist)) {
      const plistRaw = fs.readFileSync(infoPlist, 'utf8');
      const match = plistRaw.match(/<key>CFBundleExecutable<\/key>\s*<string>([^<]+)<\/string>/);
      if (match?.[1]) {
        const plistBin = path.join(macOsDir, match[1].trim());
        if (fs.existsSync(plistBin)) {
          return plistBin;
        }
      }
    }
    for (const candidate of ['Code', 'Code - Insiders', 'Electron']) {
      const bin = path.join(macOsDir, candidate);
      if (fs.existsSync(bin)) {
        return bin;
      }
    }
    if (fs.existsSync(macOsDir)) {
      const firstFile = fs
        .readdirSync(macOsDir)
        .find((f) => !f.startsWith('.') && fs.statSync(path.join(macOsDir, f)).isFile());
      if (firstFile) {
        return path.join(macOsDir, firstFile);
      }
    }
  }
  return rawPath;
}

export async function resolveDownloadedVSCodeBinary(): Promise<string> {
  const resolved =
    process.env.VSCODE_EXECUTABLE_PATH?.trim() ||
    (await downloadAndUnzipVSCode({
      cachePath: path.join(EXT_ROOT_DIR, '.vscode-test'),
      version: 'stable',
      reporter: new SilentReporter(),
    }));
  return normalizePlatformExecutablePath(resolved);
}

export interface PortableProfileSeed {
  id: string;
  email: string;
  displayName?: string;
  preferredTrack?: 'standard' | 'unified' | 'gcp';
  refreshToken: string;
  accessToken?: string;
  expiresAtOffsetSec?: number;
  tier?: string;
  tierId?: string;
  emptyPaidTier?: boolean;
  gemini5h?: number;
  gemini7d?: number;
  claude5h?: number;
  claude7d?: number;
  disabled?: boolean;
  banned?: boolean;
  appealUrl?: string | null;
  validationBlocked?: boolean;
  validationUrl?: string | null;
  isForbidden?: boolean;
  forbiddenReason?: string;
  totalOutage?: boolean;
  omitQuota?: boolean;
  lastUpdatedOffsetSec?: number;
}

export interface SandboxRuntimeStatePatch {
  ide_running?: boolean;
  classic_running?: boolean;
  classic_ls_pids?: number[];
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
  emptyActivity?: boolean;
  activityError?: boolean;
  getAuthStatusCalls?: number;
  bootGeneration?: number;
  bootProtoRunningIds?: string[];
  resumedFromRunningProto?: boolean;
  streamedChunks?: string[];
  currentPort?: number;
  currentPid?: number;
}

export interface FakeDesktopAppControlState extends FakeHubControlState {
  supervisorPid?: number;
  lastExitCode?: number | null;
  lastExitSignal?: string | null;
  exitHistory?: Array<{ exitCode: number | null; exitSignal: string | null; atMs: number }>;
}

export interface FakeCliServerControlState {
  activeEmail: string;
  runningCascades?: string[];
  expectedResumeCascades?: string[];
  stallGetAuthStatusMs?: number;
  refuseEmailAdoption?: boolean;
  omitExePath?: boolean;
  fallbackFileOnly?: boolean;
  launcherExePath?: string;
  getAuthStatusCalls?: number;
  bootGeneration?: number;
  respawnCommandCalls?: number;
  bootProtoRunningIds?: string[];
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
  slot: string;
  executablePath: string;
  sandboxRoot: string;
  userDataDir: string;
  extensionsDir: string;
  workspaceDir: string;
  mockGoogle: MockGoogleCloudServer | null;
  coreBinPath: string;
  activePeers: PeerWorkbenchHandle[];
  fakeDesktopProc: ChildProcess | null;
  fakeCliProc: ChildProcess | null;
}

export interface SpawnPeerWorkbenchOptions {
  slot?: string;
  executablePath?: string;
  workspaceName?: string;
}

export interface PeerWorkbenchHandle {
  wb: WorkbenchTestController;
  page: Page;
  getSidebarFrame(): Promise<Frame>;
  close(): Promise<void>;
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

  public get slot(): string {
    return this.session.slot;
  }

  public get executablePath(): string {
    return this.session.executablePath;
  }

  private get slotDir(): string {
    const d = path.join(this.sandboxRoot, 'slots', this.session.slot);
    fs.mkdirSync(d, { recursive: true });
    return d;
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

    // 0. Tear down any extra peer IDE windows opened by the previous test
    while (this.session.activePeers.length > 0) {
      const peer = this.session.activePeers.pop();
      await peer?.close().catch(() => undefined);
    }

    // 1. Stop any running fake hubs, fake Desktop App supervisor, and fake CLI server before wiping sandbox files
    await this.stopFakeDesktopApp();
    await this.stopFakeCliServer();
    await this.companionRpc('stopHub').catch(() => undefined);

    // 2. Wipe mutable sandbox contents WITHOUT deleting watched directory inodes (`vault`, `home/.gemini/*`)
    //    so `ExternalSyncWatcher`'s `fs.watch` handles stay live across every test in the worker!
    ensureWatchedSandboxDirectories(this.sandboxRoot);
    clearDirectoryChildrenPreservingDirs(path.join(this.sandboxRoot, 'vault'), new Set(['accounts']));
    clearDirectoryChildrenPreservingDirs(path.join(this.sandboxRoot, 'vault', 'accounts'));
    clearDirectoryChildrenPreservingDirs(
      path.join(this.sandboxRoot, 'home', '.gemini'),
      new Set(['antigravity-cli', 'antigravity']),
    );
    clearDirectoryChildrenPreservingDirs(
      path.join(this.sandboxRoot, 'home', '.gemini', 'antigravity-cli'),
    );
    clearDirectoryChildrenPreservingDirs(
      path.join(this.sandboxRoot, 'home', '.gemini', 'antigravity'),
      new Set(['daemon']),
    );
    clearDirectoryChildrenPreservingDirs(
      path.join(this.sandboxRoot, 'home', '.gemini', 'antigravity', 'daemon'),
    );
    for (const sub of ['appdata', 'keyring', 'wsl-home', 'bin']) {
      rmSyncWithRetries(path.join(this.sandboxRoot, sub));
    }
    for (const file of ['clipboard.txt', 'runtime-state.json']) {
      rmSyncWithRetries(path.join(this.sandboxRoot, file));
    }
    rmSyncWithRetries(path.join(this.slotDir, 'hub-control.json'));
    rmSyncWithRetries(path.join(this.slotDir, 'desktop-hub-control.json'));
    rmSyncWithRetries(path.join(this.slotDir, 'cli-server-control.json'));
    rmSyncWithRetries(path.join(this.slotDir, 'opened-urls.json'));
    rmSyncWithRetries(path.join(this.slotDir, 'output.log'));
    rmSyncWithRetries(
      path.join(
        this.session.userDataDir,
        'User',
        'globalStorage',
        EXT_STORAGE_ID,
        'activity-cache-v2.json',
      ),
    );
    fs.mkdirSync(path.join(this.sandboxRoot, 'appdata'), { recursive: true });

    // 3. Reset extension settings, close extra editors/quick-picks/hovers/notifications, focus sidebar, and refresh snapshot
    await this.executeCommand('workbench.action.closeQuickOpen').catch(() => undefined);
    await this.executeCommand('notifications.clearAll').catch(() => undefined);
    await this.executeCommand('notifications.hideList').catch(() => undefined);
    await this.page.mouse.move(600, 120).catch(() => undefined);
    await this.companionRpc('resetForNextTest');
    await dismissHostWelcomeOverlays(this.page);

    // 4. Ensure persisted Webview `vscode.getState()` starts on the default `Accounts` tab
    //    and restore default wide sidebar width if a previous test narrowed it to 240px.
    const frame = await this.getSidebarFrame().catch(() => null);
    if (frame) {
      const width = await frame.evaluate(() => document.documentElement.clientWidth).catch(() => 320);
      if (width < 280) {
        await this.setSidebarWidth(320).catch(() => undefined);
      }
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
    const reqPath = path.join(this.slotDir, `rpc-req-${id}.json`);
    const resPath = path.join(this.slotDir, `rpc-res-${id}.json`);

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
            rmSyncWithRetries(resPath);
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
      await new Promise((r) => setTimeout(r, 25));
    }
    rmSyncWithRetries(reqPath);
    throw new Error(`Timed out after ${timeoutMs}ms waiting for companion RPC '${action}'`);
  }

  public async executeCommand<T = unknown>(command: string, ...args: unknown[]): Promise<T> {
    const res = await this.companionRpc<{ result: T }>('executeCommand', { command, args });
    return res.result;
  }

  public async getSidebarFrame(): Promise<Frame> {
    await dismissHostWelcomeOverlays(this.page);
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
    delete env.AG_SWITCHER_VAULT_DIR;
    delete env.AG_SWITCHER_SANDBOX_USE_REAL_KEYRING;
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

  public async seedAccounts(
    profiles: PortableProfileSeed[],
    activeEmail?: string,
    opts: { skipInitialRefresh?: boolean } = {},
  ): Promise<void> {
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
        tierId: p.tierId,
        emptyPaidTier: p.emptyPaidTier,
        projectId: `e2e-proj-${idx + 1}`,
        gemini5h: p.gemini5h ?? 0.85,
        gemini7d: p.gemini7d ?? 0.9,
        claude5h: p.claude5h ?? 0.78,
        claude7d: p.claude7d ?? 0.84,
        validationBlocked: p.validationBlocked,
        validationUrl: p.validationUrl,
        suspended: p.banned,
        appealUrl: p.appealUrl,
        totalOutage: p.totalOutage,
      });

      const expiryOffset = p.expiresAtOffsetSec ?? 3600;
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
            expires_at: nowSec + expiryOffset,
            token_type: 'Bearer',
          },
        },
        quota: p.omitQuota
          ? null
          : {
              subscription_tier: p.tier ?? 'Google AI Pro',
              last_updated: nowSec - (p.lastUpdatedOffsetSec ?? 10),
              is_forbidden: Boolean(p.isForbidden),
              forbidden_reason: p.forbiddenReason ?? null,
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
        validation_url: p.validationUrl ?? null,
        appeal_url: p.appealUrl ?? null,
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
        this.invokeCoreCliJson(['switch', '--id', target.id]);
      }
    }

    if (opts.skipInitialRefresh) {
      await this.refreshLocalOnly();
    } else {
      await this.executeCommand('antigravitySwitcher.refreshAll');
    }
  }

  /**
   * Triggers `ExternalSyncWatcher` (`vaultChanged = true` -> `SwitcherController.refreshState(false)`)
   * so the Extension Host reloads `core.list()` + `core.hubStatus()` WITHOUT calling `refreshQuotas()`
   * against `MockGoogleCloudServer` (used when testing divergent stale vault quota vs live Hub quota).
   */
  public async refreshLocalOnly(): Promise<void> {
    const indexPath = path.join(this.sandboxRoot, 'vault', 'index.json');
    const touchIndex = () => {
      if (fs.existsSync(indexPath)) {
        const raw = fs.readFileSync(indexPath, 'utf8');
        const next = raw.endsWith('\n\n') ? `${raw.trimEnd()}\n` : `${raw.trimEnd()}\n\n`;
        fs.writeFileSync(indexPath, next, 'utf8');
      }
    };
    touchIndex();
    await new Promise((r) => setTimeout(r, 2_050));
    // Re-touch after any prior `refreshState(true)` `suppressVaultEvents(1500..2000)` window expires
    touchIndex();
    await new Promise((r) => setTimeout(r, 700));
  }

  public writeRuntimeState(state: SandboxRuntimeStatePatch): void {
    const target = path.join(this.sandboxRoot, 'runtime-state.json');
    fs.writeFileSync(target, JSON.stringify(state, null, 2), 'utf8');
  }

  public async startFakeHub(initial: FakeHubControlState): Promise<void> {
    const controlPath = path.join(this.slotDir, 'hub-control.json');
    const fullState: FakeHubControlState = {
      gemini5hFraction: 0.92,
      claude5hFraction: 0.64,
      runningCascades: [],
      expectedResumeCascades: [],
      stallGetAuthStatusMs: 0,
      getAuthStatusCalls: 0,
      bootGeneration: 1,
      bootProtoRunningIds: [],
      resumedFromRunningProto: false,
      streamedChunks: [],
      ...initial,
    };
    fs.writeFileSync(controlPath, JSON.stringify(fullState, null, 2), 'utf8');
    await this.companionRpc('startHub');
  }

  public readHubControl(): FakeHubControlState {
    const controlPath = path.join(this.slotDir, 'hub-control.json');
    return JSON.parse(fs.readFileSync(controlPath, 'utf8')) as FakeHubControlState;
  }

  public async startFakeDesktopApp(initial: FakeDesktopAppControlState): Promise<void> {
    await this.stopFakeDesktopApp();
    const controlPath = path.join(this.slotDir, 'desktop-hub-control.json');
    const fullState: FakeDesktopAppControlState = {
      gemini5hFraction: 0.92,
      claude5hFraction: 0.64,
      runningCascades: [],
      expectedResumeCascades: [],
      stallGetAuthStatusMs: 0,
      getAuthStatusCalls: 0,
      bootGeneration: 1,
      bootProtoRunningIds: [],
      resumedFromRunningProto: false,
      streamedChunks: [],
      exitHistory: [],
      currentPort: 0,
      currentPid: 0,
      ...initial,
    };
    fs.writeFileSync(controlPath, JSON.stringify(fullState, null, 2), 'utf8');

    const supScript = path.join(__dirname, 'fake-desktop-supervisor.mjs');
    const proc = spawn(
      process.execPath,
      [supScript, '--sandbox-root', this.sandboxRoot, '--state-file', controlPath, '--hub-slot', 'ag-app'],
      {
        env: { ...process.env, AG_SWITCHER_SANDBOX_ROOT: this.sandboxRoot },
        stdio: 'ignore',
        windowsHide: true,
      },
    );
    this.session.fakeDesktopProc = proc;

    const deadline = Date.now() + 8_000;
    while (Date.now() < deadline) {
      try {
        const cur = this.readDesktopAppControl();
        if (cur.currentPid && cur.currentPid > 0 && cur.currentPort && cur.currentPort > 0) {
          const hubJson = path.join(
            this.sandboxRoot,
            'home',
            '.gemini',
            'antigravity',
            'daemon',
            `hub_${cur.currentPort}.json`,
          );
          if (fs.existsSync(hubJson)) {
            return;
          }
        }
      } catch {
        // retry
      }
      await new Promise((r) => setTimeout(r, 40));
    }
    throw new Error('Timed out waiting for fake Desktop App hub to register hub_<port>.json');
  }

  public readDesktopAppControl(): FakeDesktopAppControlState {
    const controlPath = path.join(this.slotDir, 'desktop-hub-control.json');
    return JSON.parse(fs.readFileSync(controlPath, 'utf8')) as FakeDesktopAppControlState;
  }

  public updateDesktopAppControl(
    patch: Partial<FakeDesktopAppControlState>,
  ): FakeDesktopAppControlState {
    const controlPath = path.join(this.slotDir, 'desktop-hub-control.json');
    const curr = this.readDesktopAppControl();
    const next = { ...curr, ...patch };
    const tmp = `${controlPath}.tmp.${Date.now()}`;
    fs.writeFileSync(tmp, JSON.stringify(next, null, 2), 'utf8');
    renameSyncWithRetries(tmp, controlPath);
    return next;
  }

  public async stopFakeDesktopApp(): Promise<void> {
    const controlPath = path.join(this.slotDir, 'desktop-hub-control.json');
    let state: FakeDesktopAppControlState | null = null;
    if (fs.existsSync(controlPath)) {
      try {
        state = JSON.parse(fs.readFileSync(controlPath, 'utf8')) as FakeDesktopAppControlState;
      } catch {
        state = null;
      }
    }
    if (this.session.fakeDesktopProc && !this.session.fakeDesktopProc.killed) {
      try {
        this.session.fakeDesktopProc.kill('SIGKILL');
      } catch {
        // ignore
      }
    }
    this.session.fakeDesktopProc = null;
    for (const pid of [state?.supervisorPid, state?.currentPid]) {
      if (pid && pid > 0) {
        try {
          process.kill(pid, 'SIGKILL');
        } catch {
          // already dead
        }
      }
    }
    if (state?.currentPort && state.currentPort > 0) {
      rmSyncWithRetries(
        path.join(
          this.sandboxRoot,
          'home',
          '.gemini',
          'antigravity',
          'daemon',
          `hub_${state.currentPort}.json`,
        ),
      );
    }
  }

  public async startFakeCliServer(initial: FakeCliServerControlState): Promise<void> {
    await this.stopFakeCliServer();
    const controlPath = path.join(this.slotDir, 'cli-server-control.json');
    const cliScript = path.join(__dirname, 'fake-cli-server.mjs');
    const binDir = path.join(this.sandboxRoot, 'bin');
    fs.mkdirSync(binDir, { recursive: true });

    let launcherExePath: string | undefined;
    if (!initial.omitExePath) {
      if (process.platform === 'win32') {
        launcherExePath = path.join(binDir, 'fake-agy-launcher.cmd');
        fs.writeFileSync(
          launcherExePath,
          `@echo off\r\n"${process.execPath}" "${cliScript}" --ag-fake-cli-server --respawn-cli --sandbox-root "${this.sandboxRoot}" --state-file "${controlPath}"\r\n`,
          'utf8',
        );
      } else {
        launcherExePath = path.join(binDir, 'fake-agy-launcher.sh');
        fs.writeFileSync(
          launcherExePath,
          `#!/bin/sh\nexec "${process.execPath}" "${cliScript}" --ag-fake-cli-server --respawn-cli --sandbox-root "${this.sandboxRoot}" --state-file "${controlPath}"\n`,
          'utf8',
        );
        fs.chmodSync(launcherExePath, 0o755);
      }
    }

    const fullState: FakeCliServerControlState = {
      runningCascades: [],
      expectedResumeCascades: [],
      stallGetAuthStatusMs: 0,
      refuseEmailAdoption: false,
      omitExePath: false,
      fallbackFileOnly: false,
      launcherExePath,
      getAuthStatusCalls: 0,
      bootGeneration: 1,
      respawnCommandCalls: 0,
      bootProtoRunningIds: [],
      resumedFromRunningProto: false,
      streamedChunks: [],
      currentPort: 0,
      currentPid: 0,
      ...initial,
    };
    fs.writeFileSync(controlPath, JSON.stringify(fullState, null, 2), 'utf8');

    const proc = spawn(
      process.execPath,
      [cliScript, '--ag-fake-cli-server', '--sandbox-root', this.sandboxRoot, '--state-file', controlPath],
      {
        env: { ...process.env, AG_SWITCHER_SANDBOX_ROOT: this.sandboxRoot },
        stdio: 'ignore',
        windowsHide: true,
      },
    );
    this.session.fakeCliProc = proc;

    const daemonDir = path.join(this.sandboxRoot, 'home', '.gemini', 'antigravity-cli', 'daemon');
    const deadline = Date.now() + 8_000;
    while (Date.now() < deadline) {
      try {
        const cur = this.readCliServerControl();
        if (cur.currentPid && cur.currentPid > 0 && cur.currentPort && cur.currentPort > 0) {
          const discFile = cur.fallbackFileOnly
            ? path.join(daemonDir, `cli_${cur.currentPort}.json`)
            : path.join(daemonDir, 'cli-server.json');
          if (fs.existsSync(discFile)) {
            return;
          }
        }
      } catch {
        // retry
      }
      await new Promise((r) => setTimeout(r, 40));
    }
    throw new Error('Timed out waiting for fake CLI shared server to write cli-server.json');
  }

  public readCliServerControl(): FakeCliServerControlState {
    const controlPath = path.join(this.slotDir, 'cli-server-control.json');
    return JSON.parse(fs.readFileSync(controlPath, 'utf8')) as FakeCliServerControlState;
  }

  public updateCliServerControl(
    patch: Partial<FakeCliServerControlState>,
  ): FakeCliServerControlState {
    const controlPath = path.join(this.slotDir, 'cli-server-control.json');
    const curr = this.readCliServerControl();
    const next = { ...curr, ...patch };
    const tmp = `${controlPath}.tmp.${Date.now()}`;
    fs.writeFileSync(tmp, JSON.stringify(next, null, 2), 'utf8');
    renameSyncWithRetries(tmp, controlPath);
    return next;
  }

  public async stopFakeCliServer(): Promise<void> {
    const controlPath = path.join(this.slotDir, 'cli-server-control.json');
    const daemonDir = path.join(this.sandboxRoot, 'home', '.gemini', 'antigravity-cli', 'daemon');
    const pidsToKill = new Set<number>();
    if (fs.existsSync(controlPath)) {
      try {
        const st = JSON.parse(fs.readFileSync(controlPath, 'utf8')) as FakeCliServerControlState;
        if (st.currentPid && st.currentPid > 0) pidsToKill.add(st.currentPid);
      } catch {
        // ignore
      }
    }
    if (fs.existsSync(daemonDir)) {
      for (const entry of fs.readdirSync(daemonDir)) {
        if (entry === 'cli-server.json' || (entry.startsWith('cli_') && entry.endsWith('.json'))) {
          try {
            const doc = JSON.parse(fs.readFileSync(path.join(daemonDir, entry), 'utf8')) as {
              pid?: number;
            };
            if (doc.pid && doc.pid > 0) pidsToKill.add(doc.pid);
          } catch {
            // ignore
          }
          rmSyncWithRetries(path.join(daemonDir, entry));
        }
      }
    }
    if (this.session.fakeCliProc && !this.session.fakeCliProc.killed) {
      try {
        this.session.fakeCliProc.kill('SIGKILL');
      } catch {
        // ignore
      }
    }
    this.session.fakeCliProc = null;
    for (const pid of pidsToKill) {
      try {
        process.kill(pid, 'SIGKILL');
      } catch {
        // already dead
      }
    }
  }

  public updateHubControl(patch: Partial<FakeHubControlState>): FakeHubControlState {
    const controlPath = path.join(this.slotDir, 'hub-control.json');
    const curr = this.readHubControl();
    const next = { ...curr, ...patch };
    const tmp = `${controlPath}.tmp.${Date.now()}`;
    fs.writeFileSync(tmp, JSON.stringify(next, null, 2), 'utf8');
    renameSyncWithRetries(tmp, controlPath);
    return next;
  }

  public readCompanionDiagnostics(): CompanionDiagnostics {
    const p = path.join(this.slotDir, 'companion-state.json');
    if (!fs.existsSync(p)) {
      return { reconnectCount: 0, currentHubPort: null, hubPid: null };
    }
    return JSON.parse(fs.readFileSync(p, 'utf8')) as CompanionDiagnostics;
  }

  /**
   * Launches an additional real Electron IDE window (either a 2nd/3rd VS Code project window
   * or a real `Antigravity IDE` window when `executablePath` is specified) sharing the exact
   * same `AG_SWITCHER_SANDBOX_ROOT` (`vault/`, `home/.gemini/*`, `.reconnect-peers.json`).
   */
  public async spawnPeerWorkbench(
    opts: SpawnPeerWorkbenchOptions = {},
  ): Promise<PeerWorkbenchHandle> {
    const slot = opts.slot || `peer-${this.session.activePeers.length + 1}-${Date.now()}`;
    const exePath = opts.executablePath || this.session.executablePath;
    const peerUserDataDir = fs.mkdtempSync(path.join(os.tmpdir(), 'ag-e2e-pud-'));
    const peerExtensionsDir = fs.mkdtempSync(path.join(os.tmpdir(), 'ag-e2e-pex-'));
    const wsParent = fs.mkdtempSync(path.join(os.tmpdir(), 'ag-e2e-pws-'));
    const peerWorkspaceDir = path.join(wsParent, opts.workspaceName || slot);
    fs.mkdirSync(peerWorkspaceDir, { recursive: true });
    fs.writeFileSync(
      path.join(peerWorkspaceDir, 'README.md'),
      `# Peer Workspace (${slot})\n`,
      'utf8',
    );

    writeIsolatedUserSettings(peerUserDataDir);
    const app = await launchIsolatedElectronIde({
      executablePath: exePath,
      sandboxRoot: this.sandboxRoot,
      slot,
      userDataDir: peerUserDataDir,
      extensionsDir: peerExtensionsDir,
      workspaceDir: peerWorkspaceDir,
      mockGoogleBaseUrl: this.session.mockGoogle?.baseUrl,
    });

    const page = await app.firstWindow();
    await page.locator('.monaco-workbench').waitFor({ state: 'visible', timeout: 45_000 });
    await dismissHostWelcomeOverlays(page);

    const peerSession: WorkerWorkbenchSession = {
      app,
      page,
      slot,
      executablePath: exePath,
      sandboxRoot: this.sandboxRoot,
      userDataDir: peerUserDataDir,
      extensionsDir: peerExtensionsDir,
      workspaceDir: peerWorkspaceDir,
      mockGoogle: this.session.mockGoogle,
      coreBinPath: this.session.coreBinPath,
      activePeers: [],
      fakeDesktopProc: null,
      fakeCliProc: null,
    };
    const peerCtrl = new WorkbenchTestController(peerSession);
    await peerCtrl.companionRpc('ping', {}, 30_000);

    let closed = false;
    const handle: PeerWorkbenchHandle = {
      wb: peerCtrl,
      page,
      getSidebarFrame: () => peerCtrl.getSidebarFrame(),
      close: async () => {
        if (closed) return;
        closed = true;
        await peerCtrl.companionRpc('stopHub').catch(() => undefined);
        await closeElectronAppSafely(app);
        rmSyncWithRetries(path.join(this.sandboxRoot, 'slots', slot));
        rmSyncWithRetries(peerUserDataDir);
        rmSyncWithRetries(peerExtensionsDir);
        rmSyncWithRetries(wsParent);
      },
    };
    this.session.activePeers.push(handle);
    return handle;
  }

  public readSandboxClipboard(): string {
    const p = path.join(this.sandboxRoot, 'clipboard.txt');
    return fs.existsSync(p) ? fs.readFileSync(p, 'utf8') : '';
  }

  public clearSandboxClipboard(): void {
    rmSyncWithRetries(path.join(this.sandboxRoot, 'clipboard.txt'));
  }

  public readSandboxOutputLog(): string {
    const p = path.join(this.slotDir, 'output.log');
    return fs.existsSync(p) ? fs.readFileSync(p, 'utf8') : '';
  }

  public clearSandboxOutputLog(): void {
    rmSyncWithRetries(path.join(this.slotDir, 'output.log'));
  }

  /**
   * Hovers a Status Bar item in real VS Code Electron and decodes the rendered
   * base64 SVG data URI inside `.monaco-hover`, then dismisses the hover cleanly.
   */
  public async readStatusBarHoverSvg(
    statusBarLocator: Locator,
  ): Promise<{ alt: string; svg: string }> {
    await this.page.mouse.move(4, 4);
    await statusBarLocator.hover();
    const img = this.page
      .locator('.monaco-hover img[src^="data:image/svg+xml;base64,"]')
      .first();
    try {
      await img.waitFor({ state: 'visible', timeout: 8_000 });
    } catch {
      await this.page.mouse.move(4, 4);
      await new Promise((r) => setTimeout(r, 150));
      await statusBarLocator.hover();
      await img.waitFor({ state: 'visible', timeout: 8_000 });
    }

    const src = (await img.getAttribute('src')) || '';
    const alt = (await img.getAttribute('alt')) || '';
    const b64 = src.slice('data:image/svg+xml;base64,'.length);
    const svg = Buffer.from(b64, 'base64').toString('utf8');

    await this.page.mouse.move(600, 120);
    const hoverBox = this.page.locator('.monaco-hover').first();
    const hiddenQuickly = await hoverBox
      .waitFor({ state: 'hidden', timeout: 1_500 })
      .then(() => true)
      .catch(() => false);
    if (!hiddenQuickly) {
      await this.page.mouse.move(10, 400);
      await this.page.keyboard.press('Escape').catch(() => undefined);
      await hoverBox.waitFor({ state: 'hidden', timeout: 3_000 }).catch(() => undefined);
    }

    return { alt, svg };
  }

  /**
   * Drags VS Code's sidebar split sash horizontally to test real responsive narrow (`240px`)
   * vs wide (`320px+`) `@container` layouts inside the live sidebar iframe.
   */
  public async setSidebarWidth(targetPx: number): Promise<number> {
    const sidebarPart = this.page.locator('.part.sidebar').first();
    await sidebarPart.waitFor({ state: 'visible', timeout: 10_000 });
    const frame = await this.getSidebarFrame();

    for (let attempt = 0; attempt < 3; attempt++) {
      const box = await sidebarPart.boundingBox();
      if (!box) break;
      const curWidth = await frame.evaluate(() => document.documentElement.clientWidth);
      const delta = targetPx - curWidth;
      if (Math.abs(delta) <= 12) {
        return curWidth;
      }

      // Find the vertical sash closest to the sidebar's right border
      const rightEdge = box.x + box.width;
      const sashes = this.page.locator('.monaco-sash.vertical');
      const count = await sashes.count();
      let bestX = rightEdge;
      let bestY = box.y + Math.min(box.height / 2, 220);
      let bestDist = Number.POSITIVE_INFINITY;
      for (let i = 0; i < count; i++) {
        const sb = await sashes.nth(i).boundingBox().catch(() => null);
        if (!sb || sb.height < 100) continue;
        const centerX = sb.x + sb.width / 2;
        const dist = Math.abs(centerX - rightEdge);
        if (dist < bestDist) {
          bestDist = dist;
          bestX = centerX;
          bestY = sb.y + Math.min(sb.height / 2, 220);
        }
      }

      await this.page.mouse.move(bestX, bestY);
      await this.page.mouse.down();
      await this.page.mouse.move(bestX + delta, bestY, { steps: 10 });
      await this.page.mouse.up();
      await new Promise((r) => setTimeout(r, 180));
    }

    return frame.evaluate(() => document.documentElement.clientWidth);
  }

  public readOpenedUrls(): Array<{ url: string; ts: number }> {
    const p = path.join(this.slotDir, 'opened-urls.json');
    if (!fs.existsSync(p)) return [];
    try {
      const parsed = JSON.parse(fs.readFileSync(p, 'utf8'));
      return Array.isArray(parsed) ? (parsed as Array<{ url: string; ts: number }>) : [];
    } catch {
      return [];
    }
  }

  public clearOpenedUrls(): void {
    rmSyncWithRetries(path.join(this.slotDir, 'opened-urls.json'));
  }

  public readKeyringWire(service: string, account: string): string | null {
    const sanitize = (s: string) => s.replace(/[^a-zA-Z0-9_-]/g, '_');
    const file = path.join(
      this.sandboxRoot,
      'keyring',
      `${sanitize(service)}__${sanitize(account)}.wire`,
    );
    return fs.existsSync(file) ? fs.readFileSync(file, 'utf8') : null;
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

function ensureWatchedSandboxDirectories(sandboxRoot: string): void {
  fs.mkdirSync(path.join(sandboxRoot, 'vault', 'accounts'), { recursive: true });
  fs.mkdirSync(path.join(sandboxRoot, 'home', '.gemini', 'antigravity-cli'), { recursive: true });
  fs.mkdirSync(path.join(sandboxRoot, 'home', '.gemini', 'antigravity', 'daemon'), {
    recursive: true,
  });
  fs.mkdirSync(path.join(sandboxRoot, 'appdata'), { recursive: true });
}

function clearDirectoryChildrenPreservingDirs(
  dirPath: string,
  preserveSubdirs: ReadonlySet<string> = new Set(),
): void {
  if (!fs.existsSync(dirPath)) return;
  for (const entry of fs.readdirSync(dirPath, { withFileTypes: true })) {
    if (entry.isDirectory() && preserveSubdirs.has(entry.name)) {
      continue;
    }
    rmSyncWithRetries(path.join(dirPath, entry.name));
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

/**
 * Dismisses host-specific first-run modal overlays (such as Google Antigravity IDE's
 * `.antigravity-ide-welcome.visible` dialog in fresh `--user-data-dir` sandboxes) and
 * installs an idempotent `MutationObserver` so asynchronous welcome overlays never
 * intercept pointer events over the Sidebar or Workbench during automated E2E runs.
 */
async function dismissHostWelcomeOverlays(page: Page): Promise<void> {
  await page
    .evaluate(() => {
      const clearOverlays = () => {
        const overlays = Array.from(
          document.querySelectorAll<HTMLElement>(
            '.antigravity-ide-welcome, [aria-labelledby="antigravity-ide-welcome-title"]',
          ),
        );
        for (const el of overlays) {
          el.classList.remove('visible');
          el.remove();
        }
      };
      clearOverlays();
      const win = window as unknown as { __agE2eWelcomeObserver?: boolean };
      if (!win.__agE2eWelcomeObserver && document.body) {
        win.__agE2eWelcomeObserver = true;
        const obs = new MutationObserver(() => clearOverlays());
        obs.observe(document.body, { childList: true, subtree: true, attributes: true });
      }
    })
    .catch(() => undefined);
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

function writeIsolatedUserSettings(userDataDir: string): void {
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
        'files.simpleDialog.enable': true,
        'antigravitySwitcher.autoCaptureOnStartup': false,
        'antigravitySwitcher.liveExternalSync': true,
        'antigravitySwitcher.pollIntervalSeconds': 60,
      },
      null,
      2,
    ),
    'utf8',
  );
}

async function launchIsolatedElectronIde(params: {
  executablePath: string;
  sandboxRoot: string;
  slot: string;
  userDataDir: string;
  extensionsDir: string;
  workspaceDir: string;
  mockGoogleBaseUrl?: string;
}): Promise<ElectronApplication> {
  const launchEnv: Record<string, string> = {};
  for (const [k, v] of Object.entries(process.env)) {
    if (typeof v === 'string') {
      launchEnv[k] = v;
    }
  }
  delete launchEnv.AG_SWITCHER_VAULT_DIR;
  delete launchEnv.AG_SWITCHER_SANDBOX_USE_REAL_KEYRING;
  launchEnv.AG_SWITCHER_SANDBOX_ROOT = params.sandboxRoot;
  launchEnv.AG_E2E_WINDOW_SLOT = params.slot;
  launchEnv.AG_SWITCHER_SANDBOX_COOLDOWN_MS = '1500';
  launchEnv.AG_SWITCHER_SANDBOX_ALERT_COOLDOWN_MS = '1500';
  launchEnv.AG_E2E_NODE_BINARY = process.execPath;
  if (params.mockGoogleBaseUrl) {
    launchEnv.AG_SWITCHER_TEST_GOOGLE_BASE_URL = params.mockGoogleBaseUrl;
  } else {
    delete launchEnv.AG_SWITCHER_TEST_GOOGLE_BASE_URL;
  }

  const isAntigravityHost = params.executablePath.toLowerCase().includes('antigravity');
  const launchArgs = [
    '--no-sandbox',
    '--disable-crash-reporter',
    '--disable-updates',
    '--disable-workspace-trust',
    '--disable-extensions',
    ...(isAntigravityHost ? ['--disable-extension=google.antigravity-code-executor'] : []),
    '--skip-welcome',
    '--skip-release-notes',
    '--disable-gpu',
    '--disable-renderer-backgrounding',
    '--disable-backgrounding-occluded-windows',
    '--window-size=1280,860',
    `--user-data-dir=${params.userDataDir}`,
    `--extensions-dir=${params.extensionsDir}`,
    `--extensionDevelopmentPath=${EXT_ROOT_DIR}`,
    `--extensionDevelopmentPath=${COMPANION_EXT_DIR}`,
    params.workspaceDir,
  ];

  const app = await electron.launch({
    executablePath: params.executablePath,
    env: launchEnv,
    args: launchArgs,
  });

  if (process.platform === 'darwin' && process.env.AG_E2E_HIDE_MACOS_DOCK === '1') {
    await app
      .evaluate(({ app: electronApp }) => {
        electronApp.dock?.hide();
      })
      .catch(() => undefined);
  }

  return app;
}

async function createWorkbenchSession(
  useLiveGoogle: boolean,
  explicitExecutablePath?: string,
): Promise<WorkerWorkbenchSession> {
  const coreBinPath = resolveStagedCoreBinary();
  const executablePath = explicitExecutablePath
    ? normalizePlatformExecutablePath(explicitExecutablePath)
    : await resolveDownloadedVSCodeBinary();

  const mockGoogle = useLiveGoogle ? null : new MockGoogleCloudServer();
  if (mockGoogle) {
    await mockGoogle.start();
  }

  const sandboxRoot = fs.mkdtempSync(path.join(os.tmpdir(), 'ag-e2e-sb-'));
  const userDataDir = fs.mkdtempSync(path.join(os.tmpdir(), 'ag-e2e-ud-'));
  const extensionsDir = fs.mkdtempSync(path.join(os.tmpdir(), 'ag-e2e-ex-'));
  const workspaceDir = fs.mkdtempSync(path.join(os.tmpdir(), 'ag-e2e-ws-'));
  const slot = 'win-0';

  fs.mkdirSync(path.join(sandboxRoot, 'slots', slot), { recursive: true });
  ensureWatchedSandboxDirectories(sandboxRoot);
  fs.writeFileSync(path.join(workspaceDir, 'README.md'), '# AG Account Switcher E2E Workspace\n', 'utf8');

  writeIsolatedUserSettings(userDataDir);

  const app = await launchIsolatedElectronIde({
    executablePath,
    sandboxRoot,
    slot,
    userDataDir,
    extensionsDir,
    workspaceDir,
    mockGoogleBaseUrl: mockGoogle?.baseUrl,
  });

  const page = await app.firstWindow();
  await page.locator('.monaco-workbench').waitFor({ state: 'visible', timeout: 45_000 });

  const session: WorkerWorkbenchSession = {
    app,
    page,
    slot,
    executablePath,
    sandboxRoot,
    userDataDir,
    extensionsDir,
    workspaceDir,
    mockGoogle,
    coreBinPath,
    activePeers: [],
    fakeDesktopProc: null,
    fakeCliProc: null,
  };

  // Wait until the companion extension's RPC listener inside the Extension Host is live
  const ctrl = new WorkbenchTestController(session);
  await ctrl.companionRpc('ping', {}, 30_000);
  await dismissHostWelcomeOverlays(page);

  return session;
}

async function teardownWorkbenchSession(session: WorkerWorkbenchSession): Promise<void> {
  const ctrl = new WorkbenchTestController(session);
  await ctrl.stopFakeDesktopApp().catch(() => undefined);
  await ctrl.stopFakeCliServer().catch(() => undefined);
  while (session.activePeers.length > 0) {
    const peer = session.activePeers.pop();
    await peer?.close().catch(() => undefined);
  }
  await closeElectronAppSafely(session.app);
  await session.mockGoogle?.stop();
  rmSyncWithRetries(session.sandboxRoot);
  rmSyncWithRetries(session.userDataDir);
  rmSyncWithRetries(session.extensionsDir);
  rmSyncWithRetries(session.workspaceDir);
}

function buildE2eTest(useLiveGoogle: boolean, useAntigravityHost = false) {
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
        const agExe = useAntigravityHost ? resolveInstalledAntigravityIdeBinary() : null;
        const session = await createWorkbenchSession(useLiveGoogle, agExe ?? undefined);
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
export const e2e = buildE2eTest(false, false);

/** Live Real-Google-API E2E test fixture (uses 2-3 dedicated Free Google Test Account refresh tokens). */
export const e2eLiveGoogle = buildE2eTest(true, false);

/** Hermetic Real-Antigravity-IDE E2E test fixture (boots installed `Antigravity IDE` binary in sandbox). */
export const e2eAntigravityIde = buildE2eTest(false, true);

export { expect };
