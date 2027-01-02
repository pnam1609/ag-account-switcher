import * as fs from 'node:fs';
import * as os from 'node:os';
import * as path from 'node:path';
import * as vscode from 'vscode';
import type { CoreClient } from './coreClient';
import type { ActiveClientsStatus, ClientRuntimeStatus } from './types';
import { appendSafeLog } from '../utils/logger';

export type ClientTargetKey = 'ide' | 'classic' | 'agy';

export interface ExternalSyncEvent {
  clients: ActiveClientsStatus;
  changedTargets: ClientTargetKey[];
  hasUncapturedActive: boolean;
  vaultChanged: boolean;
}

const FOCUSED_HEARTBEAT_MS = 3_000;
const UNFOCUSED_HEARTBEAT_MS = 15_000;
const PEER_SIGNAL_HEARTBEAT_MS = 1_000;
const PEER_SIGNAL_RETRY_DELAYS_MS = [45, 180] as const;
const FS_DEBOUNCE_MS = 350;
const PEER_RECONNECT_FILE = '.reconnect-peers.json';
const PEER_SIGNAL_MAX_AGE_SEC = 60;

interface PeerReconnectSignalPayload {
  nonce?: unknown;
  created_at_unix?: unknown;
  peer_root_pids?: unknown;
  peer_tree_pids?: unknown;
}

function clientSig(c: ClientRuntimeStatus): string {
  return `${c.active_account_id ?? ''}|${(c.active_email ?? '').toLowerCase()}|${c.token_fingerprint ?? ''}`;
}

export function hasActiveTokenButNotInVault(c: ClientRuntimeStatus): boolean {
  if (c.suppressed) {
    return false;
  }
  return !c.active_account_id && Boolean(c.active_email || c.token_fingerprint);
}

/**
 * Watches local Antigravity credential files (`~/.gemini`, `state.vscdb`, `~/.antigravity-switcher`),
 * window focus events, and a lightweight local-only keyring heartbeat so switches performed by any
 * external switcher or the other editor (VS Code <-> Antigravity IDE) reflect immediately.
 */
export class ExternalSyncWatcher implements vscode.Disposable {
  private readonly watchers: fs.FSWatcher[] = [];
  private readonly disposables: vscode.Disposable[] = [];
  private readonly peerRetryTimers = new Set<NodeJS.Timeout>();
  private heartbeatTimer: NodeJS.Timeout | undefined;
  private peerSignalTimer: NodeJS.Timeout | undefined;
  private debounceTimer: NodeJS.Timeout | undefined;

  private lastStatus: ActiveClientsStatus | null = null;
  private checkInFlight = false;
  private pendingRecheck = false;
  private started = false;
  private disposed = false;
  private paused = false;
  private vaultSuppressionDepth = 0;
  private suppressVaultUntilMs = 0;
  private pendingVaultChange = false;
  private lastHandledReconnectNonce = '';
  private isFocused = vscode.window.state.focused;

  constructor(
    private readonly core: CoreClient,
    private readonly output: vscode.OutputChannel,
    private readonly isEnabled: () => boolean,
    private readonly onExternalChange: (evt: ExternalSyncEvent) => Promise<void>,
    private readonly onPeerHubReconnect?: (nonce: string) => Promise<void> | void,
  ) {}

  public start(initialStatus?: ActiveClientsStatus): void {
    if (this.disposed) {
      return;
    }
    if (initialStatus) {
      this.lastStatus = initialStatus;
    }
    if (this.started) {
      return;
    }
    this.started = true;

    this.attachFileWatchers();
    this.checkPeerReconnectSignal();

    if (this.peerSignalTimer) {
      clearInterval(this.peerSignalTimer);
    }
    this.peerSignalTimer = setInterval(() => {
      this.checkPeerReconnectSignal();
    }, PEER_SIGNAL_HEARTBEAT_MS);

    this.disposables.push(
      vscode.window.onDidChangeWindowState((state) => {
        if (this.disposed) {
          return;
        }
        this.isFocused = state.focused;
        this.checkPeerReconnectSignal();
        this.rescheduleHeartbeat();
        if (state.focused && this.isEnabled()) {
          this.scheduleCheck(100, false);
        }
      }),
    );

    this.rescheduleHeartbeat();
  }

  public syncBaseline(status: ActiveClientsStatus): void {
    this.lastStatus = status;
  }

  public setPaused(paused: boolean): void {
    this.paused = paused;
  }

  public beginVaultSuppression(): void {
    this.vaultSuppressionDepth++;
  }

  public endVaultSuppression(graceMs = 1_500): void {
    this.vaultSuppressionDepth = Math.max(0, this.vaultSuppressionDepth - 1);
    if (this.vaultSuppressionDepth === 0) {
      this.suppressVaultUntilMs = Date.now() + Math.max(0, graceMs);
    }
  }

  public suppressVaultEvents(durationMs = 1_500): void {
    this.suppressVaultUntilMs = Math.max(this.suppressVaultUntilMs, Date.now() + durationMs);
  }

  public triggerImmediateCheck(vaultChanged = false): void {
    this.scheduleCheck(50, vaultChanged);
  }

  private resolveHomeDir(): string {
    const sb = process.env.AG_SWITCHER_SANDBOX_ROOT?.trim();
    return sb && sb.length > 0 ? path.join(sb, 'home') : os.homedir();
  }

  private resolveVaultDir(home = this.resolveHomeDir()): string {
    const envDir = process.env.AG_SWITCHER_VAULT_DIR?.trim();
    if (envDir && envDir.length > 0) {
      return envDir;
    }
    const sb = process.env.AG_SWITCHER_SANDBOX_ROOT?.trim();
    return sb && sb.length > 0 ? path.join(sb, 'vault') : path.join(home, '.antigravity-switcher');
  }

  /**
   * Checks `~/.antigravity-switcher/.reconnect-peers.json` with 0ms debounce so open peer IDEs
   * (e.g. Antigravity IDE alongside VS Code) trigger in-place `antigravity.reconnect` immediately
   * without closing windows or interrupting active terminals, tasks, or debug sessions.
   */
  public checkPeerReconnectSignal(
    currentPid = process.pid,
    nowUnixSec = Math.floor(Date.now() / 1000),
  ): string | null {
    if (this.disposed) {
      return null;
    }
    // Note: Intentionally NOT gated on `this.paused` so an initiator window waiting inside
    // `core.switchAccount(...)` during multi-window staggered Case 1 switch ALSO receives its
    // `idx = 0` `.reconnect-peers.json` signal at 0ms backoff (cancelling `1s / 3s / 9s` recovery
    // delays while `ag-switcher-core` guards `idx = 0`'s boot checkpoint).
    const signalPath = path.join(this.resolveVaultDir(), PEER_RECONNECT_FILE);
    let raw: string;
    try {
      if (!fs.existsSync(signalPath)) {
        return null;
      }
      raw = fs.readFileSync(signalPath, 'utf8');
    } catch {
      return null;
    }

    let parsed: PeerReconnectSignalPayload;
    try {
      parsed = JSON.parse(raw) as PeerReconnectSignalPayload;
    } catch {
      return null;
    }

    const nonce = typeof parsed.nonce === 'string' ? parsed.nonce.trim() : '';
    if (!nonce || nonce === this.lastHandledReconnectNonce) {
      return null;
    }

    const createdAt = typeof parsed.created_at_unix === 'number' ? parsed.created_at_unix : NaN;
    const ageSec = nowUnixSec - createdAt;
    if (!Number.isFinite(ageSec) || ageSec < -5 || ageSec > PEER_SIGNAL_MAX_AGE_SEC) {
      return null;
    }

    const treePids = Array.isArray(parsed.peer_tree_pids) ? parsed.peer_tree_pids : [];
    const rootPids = Array.isArray(parsed.peer_root_pids) ? parsed.peer_root_pids : [];
    if (!treePids.includes(currentPid) && !rootPids.includes(currentPid)) {
      return null;
    }

    this.lastHandledReconnectNonce = nonce;
    if (this.onPeerHubReconnect) {
      void Promise.resolve(this.onPeerHubReconnect(nonce)).catch(() => undefined);
    }
    return nonce;
  }

  private attachFileWatchers(): void {
    const home = this.resolveHomeDir();
    const vaultDir = this.resolveVaultDir(home);
    try {
      fs.mkdirSync(vaultDir, { recursive: true });
    } catch {
      // Ignore if read-only; heartbeat still operates safely
    }

    const watchTargets: Array<{
      dir: string;
      isVault: boolean;
      isVaultRoot?: boolean;
      filter?: (name: string) => boolean;
    }> = [
      { dir: path.join(home, '.gemini'), isVault: false },
      { dir: path.join(home, '.gemini', 'antigravity-cli'), isVault: false },
      { dir: path.join(home, '.gemini', 'antigravity'), isVault: false },
      {
        dir: vaultDir,
        isVault: true,
        isVaultRoot: true,
        filter: (name) => name === 'index.json' || name === PEER_RECONNECT_FILE,
      },
      {
        dir: path.join(vaultDir, 'accounts'),
        isVault: true,
        filter: (name) => name.endsWith('.json') && !name.includes('.tmp.'),
      },
    ];

    for (const dir of resolveGlobalStorageDirs(home)) {
      watchTargets.push({
        dir,
        isVault: false,
        filter: (name) =>
          name.startsWith('state.vscdb') || name === 'storage.json',
      });
    }

    for (const target of watchTargets) {
      try {
        if (!fs.existsSync(target.dir)) {
          continue;
        }
        const watcher = fs.watch(target.dir, { persistent: false }, (_eventType, filename) => {
          if (this.disposed) {
            return;
          }
          const nameStr = filename ? filename.toString() : '';
          if (
            target.isVaultRoot &&
            (!nameStr || nameStr === PEER_RECONNECT_FILE || nameStr.includes('reconnect-peers'))
          ) {
            if (this.checkPeerReconnectSignal()) {
              return;
            }
            this.schedulePeerSignalRetries();
            if (nameStr === PEER_RECONNECT_FILE || nameStr.includes('reconnect-peers')) {
              return;
            }
          }
          if (!this.isEnabled() || this.paused) {
            return;
          }
          if (target.filter && nameStr) {
            if (!target.filter(nameStr)) {
              return;
            }
          }
          if (
            target.isVault &&
            (this.vaultSuppressionDepth > 0 || Date.now() < this.suppressVaultUntilMs)
          ) {
            return;
          }
          this.scheduleCheck(FS_DEBOUNCE_MS, target.isVault);
        });
        watcher.on('error', () => {
          // Ignore transient watcher errors (e.g., folder recreated during update)
        });
        this.watchers.push(watcher);
      } catch {
        // Directory absent or watch unsupported; heartbeat still catches all changes
      }
    }
  }

  private rescheduleHeartbeat(): void {
    if (this.heartbeatTimer) {
      clearInterval(this.heartbeatTimer);
      this.heartbeatTimer = undefined;
    }
    if (this.disposed) {
      return;
    }
    const interval = this.isFocused ? FOCUSED_HEARTBEAT_MS : UNFOCUSED_HEARTBEAT_MS;
    this.heartbeatTimer = setInterval(() => {
      if (this.disposed) {
        return;
      }
      this.checkPeerReconnectSignal();
      if (this.isEnabled() && !this.paused) {
        void this.runCheck();
      }
    }, interval);
  }

  private scheduleCheck(delayMs: number, vaultChanged: boolean): void {
    if (this.disposed) {
      return;
    }
    if (vaultChanged) {
      this.pendingVaultChange = true;
    }
    if (this.debounceTimer) {
      clearTimeout(this.debounceTimer);
    }
    this.debounceTimer = setTimeout(() => {
      this.debounceTimer = undefined;
      if (this.disposed) {
        return;
      }
      void this.runCheck();
    }, delayMs);
  }

  private schedulePeerSignalRetries(): void {
    if (this.disposed) {
      return;
    }
    for (const delayMs of PEER_SIGNAL_RETRY_DELAYS_MS) {
      const timer = setTimeout(() => {
        this.peerRetryTimers.delete(timer);
        if (this.disposed) {
          return;
        }
        this.checkPeerReconnectSignal();
      }, delayMs);
      this.peerRetryTimers.add(timer);
    }
  }

  private async runCheck(): Promise<void> {
    if (this.disposed) {
      return;
    }
    this.checkPeerReconnectSignal();
    if (this.paused || !this.isEnabled()) {
      return;
    }
    if (this.checkInFlight) {
      this.pendingRecheck = true;
      return;
    }
    this.checkInFlight = true;
    const vaultChanged = this.pendingVaultChange;
    this.pendingVaultChange = false;

    try {
      const current = await this.core.status(true);
      if (this.disposed || this.paused || !this.isEnabled()) {
        return;
      }
      const prev = this.lastStatus;
      this.lastStatus = current;

      if (!prev) {
        if (vaultChanged) {
          await this.onExternalChange({
            clients: current,
            changedTargets: [],
            hasUncapturedActive:
              hasActiveTokenButNotInVault(current.ide) ||
              hasActiveTokenButNotInVault(current.classic) ||
              hasActiveTokenButNotInVault(current.agy),
            vaultChanged: true,
          });
        }
        return;
      }

      const changedTargets: ClientTargetKey[] = [];
      if (clientSig(prev.ide) !== clientSig(current.ide)) {
        changedTargets.push('ide');
      }
      if (clientSig(prev.classic) !== clientSig(current.classic)) {
        changedTargets.push('classic');
      }
      if (clientSig(prev.agy) !== clientSig(current.agy)) {
        changedTargets.push('agy');
      }

      const hasUncapturedActive =
        hasActiveTokenButNotInVault(current.ide) ||
        hasActiveTokenButNotInVault(current.classic) ||
        hasActiveTokenButNotInVault(current.agy);

      if (changedTargets.length > 0 || vaultChanged) {
        appendSafeLog(
          this.output,
          `[LiveSync] Detected external change (targets: ${changedTargets.join(',') || 'vault'}, uncaptured: ${hasUncapturedActive}).`,
        );
        await this.onExternalChange({
          clients: current,
          changedTargets,
          hasUncapturedActive,
          vaultChanged,
        });
      }
    } catch {
      // Quietly ignore transient local read races during external switcher atomic writes
    } finally {
      this.checkInFlight = false;
      if (this.pendingRecheck && !this.disposed) {
        this.pendingRecheck = false;
        if (!this.paused && this.isEnabled()) {
          this.scheduleCheck(50, false);
        }
      }
    }
  }

  public dispose(): void {
    if (this.disposed) {
      return;
    }
    this.disposed = true;
    this.pendingRecheck = false;
    this.vaultSuppressionDepth = 0;
    if (this.heartbeatTimer) {
      clearInterval(this.heartbeatTimer);
      this.heartbeatTimer = undefined;
    }
    if (this.peerSignalTimer) {
      clearInterval(this.peerSignalTimer);
      this.peerSignalTimer = undefined;
    }
    if (this.debounceTimer) {
      clearTimeout(this.debounceTimer);
      this.debounceTimer = undefined;
    }
    for (const timer of this.peerRetryTimers) {
      clearTimeout(timer);
    }
    this.peerRetryTimers.clear();
    for (const w of this.watchers) {
      try {
        w.close();
      } catch {
        // Ignore close errors
      }
    }
    this.watchers.length = 0;
    for (const d of this.disposables) {
      d.dispose();
    }
    this.disposables.length = 0;
  }
}

function resolveGlobalStorageDirs(home: string): string[] {
  const dirs: string[] = [];
  const appFolders = ['Antigravity IDE', 'Antigravity'];
  const sb = process.env.AG_SWITCHER_SANDBOX_ROOT?.trim();
  if (sb && sb.length > 0) {
    for (const f of appFolders) {
      dirs.push(path.join(sb, 'appdata', f, 'User', 'globalStorage'));
    }
    return dirs;
  }

  if (process.platform === 'win32') {
    const appData = process.env.APPDATA;
    if (appData) {
      for (const f of appFolders) {
        dirs.push(path.join(appData, f, 'User', 'globalStorage'));
      }
    }
  } else if (process.platform === 'darwin') {
    for (const f of appFolders) {
      dirs.push(path.join(home, 'Library', 'Application Support', f, 'User', 'globalStorage'));
    }
  } else {
    for (const f of appFolders) {
      dirs.push(path.join(home, '.config', f, 'User', 'globalStorage'));
    }
  }
  return dirs;
}
