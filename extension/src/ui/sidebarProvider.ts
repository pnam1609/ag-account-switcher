import * as crypto from 'node:crypto';
import * as vscode from 'vscode';
import type {
  ActivityRange,
  AutoSwitchConfigView,
  ExtensionToWebviewMessage,
  SidebarSnapshot,
  WebviewToExtensionMessage,
} from '../core/types';
import { errorMessage, isRecord } from '../shared/helpers';
import { redactSecrets } from '../utils/redact';

export interface SidebarActions {
  onReady(): Promise<void>;
  onRefresh(): Promise<void>;
  onCaptureCurrent(): Promise<void>;
  onAddAccount(): Promise<void>;
  onAddAccountByToken(): Promise<void>;
  onImportBackup(): Promise<void>;
  onSwitchAccount(accountId: string): Promise<void>;
  onReauthAccount(accountId: string): Promise<void>;
  onSetAccountLabel(accountId: string): Promise<void>;
  onAddAccountChannel(accountId: string): Promise<void>;
  onCopyAccountToken(accountId: string): Promise<void>;
  onRemoveAccount(accountId: string): Promise<void>;
  onUpdateAutoSwitch(patch: Partial<AutoSwitchConfigView>): Promise<void>;
  onSetActivityRange(range: ActivityRange): Promise<void>;
  onOpenActivityExplorer(): Promise<void>;
  onSetPollInterval(ms: number): Promise<void>;
}

const VALID_POOLS = new Set(['any', 'gemini', 'claude']);
const VALID_RANGES = new Set<ActivityRange>(['24h', '7d', '30d', 'all']);

export function isValidWebviewMessage(raw: unknown): raw is WebviewToExtensionMessage {
  if (!isRecord(raw) || typeof raw.type !== 'string') {
    return false;
  }
  switch (raw.type) {
    case 'ready':
    case 'refresh':
    case 'captureCurrent':
    case 'addAccount':
    case 'addAccountByToken':
    case 'importBackup':
    case 'openActivityExplorer':
      return true;
    case 'switchAccount':
    case 'reauthAccount':
    case 'setAccountLabel':
    case 'addAccountChannel':
    case 'copyAccountToken':
    case 'removeAccount':
      return (
        typeof raw.accountId === 'string' &&
        raw.accountId.trim().length > 0 &&
        raw.accountId.length <= 160
      );
    case 'setActivityRange':
      return typeof raw.range === 'string' && VALID_RANGES.has(raw.range as ActivityRange);
    case 'exportActivity':
      return raw.format === 'csv' || raw.format === 'json';
    case 'setPollInterval':
      return (
        typeof raw.ms === 'number' &&
        Number.isFinite(raw.ms) &&
        raw.ms >= 30_000 &&
        raw.ms <= 3_600_000
      );
    case 'updateAutoSwitch': {
      if (!isRecord(raw.patch)) return false;
      const p = raw.patch;
      if ('enabled' in p && typeof p.enabled !== 'boolean') return false;
      if (
        'threshold' in p &&
        (typeof p.threshold !== 'number' || !Number.isFinite(p.threshold) || p.threshold < 0 || p.threshold > 50)
      ) {
        return false;
      }
      if ('pool' in p && (typeof p.pool !== 'string' || !VALID_POOLS.has(p.pool))) return false;
      if ('threadMode' in p) return false;
      return true;
    }
    default:
      return false;
  }
}

/**
 * Extracts `accountId` from VS Code command arguments originating from:
 * - Direct `{ accountId }` command payloads (e.g. Webview `[⋯]` overflow menu)
 * - Direct string `accountId`
 * - Legacy `{ account: { id } }` shape
 */
export function resolveAccountIdFromCommandArg(arg: unknown): string | undefined {
  if (typeof arg === 'string') {
    const trimmed = arg.trim();
    return trimmed.length > 0 ? trimmed : undefined;
  }
  if (!isRecord(arg)) {
    return undefined;
  }
  if (typeof arg.accountId === 'string' && arg.accountId.trim().length > 0) {
    return arg.accountId.trim();
  }
  if (isRecord(arg.account) && typeof arg.account.id === 'string' && arg.account.id.trim().length > 0) {
    return arg.account.id.trim();
  }
  return undefined;
}

/**
 * Narrow-sidebar WebviewViewProvider (`antigravitySwitcher.accountsView`):
 * - `retainContextWhenHidden` defaults to `false` (stateless rehydration via `getState`/`setState`)
 * - Strict CSP with zero inline styles or inline scripts (`style-src cspSource; script-src nonce`)
 * - Scoped `viewDisposables` disposed on `onDidDispose`
 */
export class SidebarProvider implements vscode.WebviewViewProvider, vscode.Disposable {
  public static readonly viewType = 'antigravitySwitcher.accountsView';

  private view: vscode.WebviewView | undefined;
  private viewDisposables: vscode.Disposable[] = [];
  private resolvedOnce = false;
  private snapshot: SidebarSnapshot = {
    accountCards: [],
    autoSwitch: { enabled: false, threshold: 5, pool: 'any' },
    activity: null,
    pollIntervalMs: 60_000,
    lastUpdatedMs: null,
    errorBanner: null,
  };

  constructor(
    private readonly extensionUri: vscode.Uri,
    private readonly actions: SidebarActions,
    private readonly onLog?: (line: string) => void,
  ) {}

  public get hasResolved(): boolean {
    return this.resolvedOnce;
  }

  public getSnapshot(): SidebarSnapshot {
    return this.snapshot;
  }

  public resolveWebviewView(webviewView: vscode.WebviewView): void {
    this.disposeViewListeners();
    this.view = webviewView;
    this.resolvedOnce = true;
    this.onLog?.('[Webview] Resolved AG Account Switcher sidebar view.');

    webviewView.webview.options = {
      enableScripts: true,
      localResourceRoots: [
        vscode.Uri.joinPath(this.extensionUri, 'media'),
        vscode.Uri.joinPath(this.extensionUri, 'dist'),
      ],
    };

    webviewView.webview.onDidReceiveMessage(
      (raw: unknown) => {
        void this.handleMessage(raw).catch((err) => this.logActionError('message', err));
      },
      undefined,
      this.viewDisposables,
    );

    webviewView.onDidChangeVisibility(
      () => {
        if (webviewView.visible) {
          this.postSnapshot(true);
          void this.actions.onRefresh().catch((err) => this.logActionError('refresh', err));
        }
      },
      undefined,
      this.viewDisposables,
    );

    webviewView.onDidDispose(
      () => {
        this.view = undefined;
        this.disposeViewListeners();
      },
      undefined,
      this.viewDisposables,
    );

    webviewView.webview.html = this.buildHtml(webviewView.webview);
  }

  public updateSnapshot(patch: Partial<SidebarSnapshot>): void {
    this.snapshot = { ...this.snapshot, ...patch };
    this.postSnapshot(false);
  }

  public postSnapshot(force = false): void {
    this.postMessage({ type: 'snapshot', snapshot: this.snapshot }, force);
  }

  public setLoading(loading: boolean): void {
    this.postMessage({ type: 'loading', loading });
  }

  public setError(message: string | null): void {
    this.snapshot = { ...this.snapshot, errorBanner: message };
    this.postMessage({ type: 'error', message }, true);
  }

  public postMessage(msg: ExtensionToWebviewMessage, force = false): void {
    if (!this.view || (!force && !this.view.visible)) {
      return;
    }
    void Promise.resolve(this.view.webview.postMessage(msg)).catch(() => undefined);
  }

  private logActionError(context: string, err: unknown): void {
    this.onLog?.(`[Webview] Unhandled ${context} error: ${redactSecrets(errorMessage(err))}`);
  }

  private async handleMessage(raw: unknown): Promise<void> {
    if (!isValidWebviewMessage(raw)) {
      return;
    }
    switch (raw.type) {
      case 'ready':
        this.postSnapshot(true);
        await this.actions.onReady();
        break;
      case 'refresh':
        await this.actions.onRefresh();
        break;
      case 'captureCurrent':
        await this.actions.onCaptureCurrent();
        break;
      case 'addAccount':
        await this.actions.onAddAccount();
        break;
      case 'addAccountByToken':
        await this.actions.onAddAccountByToken();
        break;
      case 'importBackup':
        await this.actions.onImportBackup();
        break;
      case 'switchAccount':
        await this.actions.onSwitchAccount(raw.accountId);
        break;
      case 'reauthAccount':
        await this.actions.onReauthAccount(raw.accountId);
        break;
      case 'setAccountLabel':
        await this.actions.onSetAccountLabel(raw.accountId);
        break;
      case 'addAccountChannel':
        await this.actions.onAddAccountChannel(raw.accountId);
        break;
      case 'copyAccountToken':
        await this.actions.onCopyAccountToken(raw.accountId);
        break;
      case 'removeAccount':
        await this.actions.onRemoveAccount(raw.accountId);
        break;
      case 'updateAutoSwitch':
        await this.actions.onUpdateAutoSwitch(raw.patch);
        break;
      case 'setActivityRange':
        await this.actions.onSetActivityRange(raw.range);
        break;
      case 'openActivityExplorer':
        await this.actions.onOpenActivityExplorer();
        break;
      case 'setPollInterval':
        await this.actions.onSetPollInterval(raw.ms);
        break;
    }
  }

  private buildHtml(webview: vscode.Webview): string {
    const nonce = crypto.randomBytes(16).toString('base64');
    const styleUri = webview.asWebviewUri(
      vscode.Uri.joinPath(this.extensionUri, 'media', 'sidebar.css'),
    );
    const scriptUri = webview.asWebviewUri(
      vscode.Uri.joinPath(this.extensionUri, 'dist', 'webview.js'),
    );

    const csp = [
      "default-src 'none'",
      `style-src ${webview.cspSource}`,
      `script-src 'nonce-${nonce}'`,
      `img-src ${webview.cspSource} data:`,
      `font-src ${webview.cspSource}`,
    ].join('; ');

    return `<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="UTF-8" />
  <meta name="viewport" content="width=device-width, initial-scale=1.0" />
  <meta http-equiv="Content-Security-Policy" content="${csp}" />
  <link rel="stylesheet" href="${styleUri.toString()}" />
  <title>AG Account Switcher</title>
</head>
<body data-surface="sidebar" data-vscode-context="{&quot;preventDefaultContextMenuItems&quot;:true}">
  <div id="app" class="ag-root"></div>
  <div id="srStatus" class="sr-only" role="status" aria-live="polite"></div>
  <script nonce="${nonce}" src="${scriptUri.toString()}"></script>
</body>
</html>`;
  }

  private disposeViewListeners(): void {
    while (this.viewDisposables.length > 0) {
      this.viewDisposables.pop()?.dispose();
    }
  }

  public dispose(): void {
    this.disposeViewListeners();
    this.view = undefined;
  }
}
