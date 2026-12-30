import * as fs from 'node:fs';
import * as os from 'node:os';
import * as path from 'node:path';
import * as vscode from 'vscode';
import type { CoreClient } from './coreClient';
import type { ActiveClientsStatus, ClientRuntimeStatus } from './types';

export type ClientTargetKey = 'ide' | 'classic' | 'agy';

export interface ExternalSyncEvent {
  clients: ActiveClientsStatus;
  changedTargets: ClientTargetKey[];
  hasUncapturedActive: boolean;
  vaultChanged: boolean;
}

const FOCUSED_HEARTBEAT_MS = 3_000;
const UNFOCUSED_HEARTBEAT_MS = 15_000;
const FS_DEBOUNCE_MS = 350;
const PEER_SIGNAL_FILE = '.relaunch-peers.json';
const PEER_SIGNAL_MAX_AGE_SEC = 60;

interface PeerQuitSignalPayload {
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
  private heartbeatTimer: NodeJS.Timeout | undefined;
  private debounceTimer: NodeJS.Timeout | undefined;

  private lastStatus: ActiveClientsStatus | null = null;
  private checkInFlight = false;
  private paused = false;
  private suppressVaultUntilMs = 0;
  private pendingVaultChange = false;
  private lastHandledPeerNonce = '';
  private isFocused = vscode.window.state.focused;

  constructor(
    private readonly core: CoreClient,
    private readonly output: vscode.OutputChannel,
    private readonly isEnabled: () => boolean,
    private readonly onExternalChange: (evt: ExternalSyncEvent) => Promise<void>,
    private readonly onPeerQuitRequested?: (nonce: string) => Promise<void> | void,
  ) {}

  public start(initialStatus?: ActiveClientsStatus): void {
    if (initialStatus) {
      this.lastStatus = initialStatus;
    }

    this.attachFileWatchers();

    this.disposables.push(
      vscode.window.onDidChangeWindowState((state) => {
        this.isFocused = state.focused;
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

  public suppressVaultEvents(durationMs = 1_500): void {
    this.suppressVaultUntilMs = Math.max(this.suppressVaultUntilMs, Date.now() + durationMs);
  }

  public triggerImmediateCheck(vaultChanged = false): void {
    this.scheduleCheck(50, vaultChanged);
  }

  private resolveVaultDir(home = os.homedir()): string {
    const envDir = process.env.AG_SWITCHER_VAULT_DIR?.trim();
    return envDir && envDir.length > 0 ? envDir : path.join(home, '.antigravity-switcher');
  }

  /**
   * Checks `~/.antigravity-switcher/.relaunch-peers.json` with 0ms debounce so a peer open IDE
   * (e.g. Antigravity IDE alongside VS Code) quits gracefully via official `workbench.action.quit`
   * during Coordinated Multi-IDE Clean Restart — preserving Hot Exit & multi-window layouts.
   */
  public checkPeerRelaunchSignal(
    currentPid = process.pid,
    parentPid = process.ppid,
  ): boolean {
    if (this.paused || !this.onPeerQuitRequested) {
      return false;
    }

    const signalPath = path.join(this.resolveVaultDir(), PEER_SIGNAL_FILE);
    let raw: string;
    try {
      if (!fs.existsSync(signalPath)) {
        return false;
      }
      raw = fs.readFileSync(signalPath, 'utf8');
    } catch {
      return false;
    }

    let parsed: PeerQuitSignalPayload;
    try {
      parsed = JSON.parse(raw) as PeerQuitSignalPayload;
    } catch {
      return false;
    }

    const nonce = typeof parsed.nonce === 'string' ? parsed.nonce.trim() : '';
    if (!nonce || nonce === this.lastHandledPeerNonce) {
      return false;
    }

    const createdAt = typeof parsed.created_at_unix === 'number' ? parsed.created_at_unix : NaN;
    const nowUnix = Math.floor(Date.now() / 1000);
    const ageSec = nowUnix - createdAt;
    if (!Number.isFinite(ageSec) || ageSec < -5 || ageSec > PEER_SIGNAL_MAX_AGE_SEC) {
      return false;
    }

    const treePids = Array.isArray(parsed.peer_tree_pids) ? parsed.peer_tree_pids : [];
    const rootPids = Array.isArray(parsed.peer_root_pids) ? parsed.peer_root_pids : [];
    const matchesTree = treePids.includes(currentPid);
    const matchesRoot =
      rootPids.includes(currentPid) ||
      (typeof parentPid === 'number' && parentPid > 1 && rootPids.includes(parentPid));

    if (!matchesTree && !matchesRoot) {
      return false;
    }

    this.lastHandledPeerNonce = nonce;
    this.paused = true;
    void Promise.resolve(this.onPeerQuitRequested(nonce)).catch(() => undefined);
    return true;
  }

  private attachFileWatchers(): void {
    const home = os.homedir();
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
        filter: (name) => name === 'index.json' || name === PEER_SIGNAL_FILE,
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
          const nameStr = filename ? filename.toString() : '';
          if (
            target.isVaultRoot &&
            (!nameStr || nameStr === PEER_SIGNAL_FILE || nameStr.includes('relaunch-peers'))
          ) {
            if (this.checkPeerRelaunchSignal()) {
              return;
            }
            if (nameStr === PEER_SIGNAL_FILE) {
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
          if (target.isVault && Date.now() < this.suppressVaultUntilMs) {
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
    const interval = this.isFocused ? FOCUSED_HEARTBEAT_MS : UNFOCUSED_HEARTBEAT_MS;
    this.heartbeatTimer = setInterval(() => {
      if (this.checkPeerRelaunchSignal()) {
        return;
      }
      if (this.isEnabled() && !this.paused) {
        void this.runCheck();
      }
    }, interval);
  }

  private scheduleCheck(delayMs: number, vaultChanged: boolean): void {
    if (vaultChanged) {
      this.pendingVaultChange = true;
    }
    if (this.debounceTimer) {
      clearTimeout(this.debounceTimer);
    }
    this.debounceTimer = setTimeout(() => {
      this.debounceTimer = undefined;
      void this.runCheck();
    }, delayMs);
  }

  private async runCheck(): Promise<void> {
    if (this.checkInFlight || this.paused || !this.isEnabled()) {
      return;
    }
    this.checkInFlight = true;
    const vaultChanged = this.pendingVaultChange;
    this.pendingVaultChange = false;

    try {
      const current = await this.core.status();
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
        this.output.appendLine(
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
    }
  }

  public dispose(): void {
    if (this.heartbeatTimer) {
      clearInterval(this.heartbeatTimer);
    }
    if (this.debounceTimer) {
      clearTimeout(this.debounceTimer);
    }
    for (const w of this.watchers) {
      try {
        w.close();
      } catch {
        // Ignore close errors
      }
    }
    for (const d of this.disposables) {
      d.dispose();
    }
  }
}

function resolveGlobalStorageDirs(home: string): string[] {
  const dirs: string[] = [];
  const appFolders = ['Antigravity IDE', 'Antigravity'];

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
