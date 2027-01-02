import * as crypto from 'node:crypto';
import * as vscode from 'vscode';
import type {
  ActivityRange,
  ExtensionToWebviewMessage,
  SidebarSnapshot,
} from '../core/types';
import { errorMessage } from '../shared/helpers';
import { redactSecrets } from '../utils/redact';
import { isValidWebviewMessage } from './sidebarProvider';

export interface ActivityExplorerActions {
  onReady(): Promise<void>;
  onRefresh(): Promise<void>;
  onSetActivityRange(range: ActivityRange): Promise<void>;
  onExportActivity?(format: 'csv' | 'json'): Promise<void>;
}

/**
 * Singleton WebviewPanel (`antigravitySwitcher.activityExplorer`) sharing the
 * strict nonce-only CSP and typed snapshot protocol with `SidebarProvider`.
 */
export class ActivityExplorerPanel implements vscode.Disposable {
  public static readonly viewType = 'antigravitySwitcher.activityExplorer';
  public static readonly title = 'Activity & Cost Explorer';

  private panel: vscode.WebviewPanel | undefined;
  private panelDisposables: vscode.Disposable[] = [];
  private latestSnapshot: SidebarSnapshot | null = null;

  constructor(
    private readonly extensionUri: vscode.Uri,
    private readonly actions: ActivityExplorerActions,
    private readonly onLog?: (line: string) => void,
  ) {}

  public show(snapshot: SidebarSnapshot | null): void {
    this.latestSnapshot = snapshot;
    if (this.panel) {
      this.panel.reveal(vscode.ViewColumn.Active);
      this.postSnapshot();
      return;
    }

    const panel = vscode.window.createWebviewPanel(
      ActivityExplorerPanel.viewType,
      ActivityExplorerPanel.title,
      vscode.ViewColumn.Active,
      {
        enableScripts: true,
        localResourceRoots: [
          vscode.Uri.joinPath(this.extensionUri, 'media'),
          vscode.Uri.joinPath(this.extensionUri, 'dist'),
        ],
      },
    );
    panel.iconPath = vscode.Uri.joinPath(this.extensionUri, 'media', 'icon.png');
    this.panel = panel;

    panel.webview.onDidReceiveMessage(
      (raw: unknown) => {
        void this.handleMessage(raw).catch((err) => this.logActionError('message', err));
      },
      undefined,
      this.panelDisposables,
    );

    panel.onDidDispose(
      () => {
        this.panel = undefined;
        this.disposePanelListeners();
      },
      undefined,
      this.panelDisposables,
    );

    panel.webview.html = this.buildHtml(panel.webview);
    this.postSnapshot();
  }

  public updateSnapshot(snapshot: SidebarSnapshot): void {
    this.latestSnapshot = snapshot;
    this.postSnapshot();
  }

  public setLoading(loading: boolean): void {
    this.postMessage({ type: 'loading', loading });
  }

  public setError(message: string | null): void {
    if (this.latestSnapshot) {
      this.latestSnapshot = { ...this.latestSnapshot, errorBanner: message };
    }
    this.postMessage({ type: 'error', message });
  }

  public get isOpen(): boolean {
    return this.panel !== undefined;
  }

  private postSnapshot(): void {
    if (!this.latestSnapshot) return;
    this.postMessage({ type: 'snapshot', snapshot: this.latestSnapshot });
  }

  private postMessage(msg: ExtensionToWebviewMessage): void {
    if (!this.panel) return;
    void Promise.resolve(this.panel.webview.postMessage(msg)).catch(() => undefined);
  }

  private logActionError(context: string, err: unknown): void {
    this.onLog?.(`[Explorer] Unhandled ${context} error: ${redactSecrets(errorMessage(err))}`);
  }

  private async handleMessage(raw: unknown): Promise<void> {
    if (!isValidWebviewMessage(raw)) {
      return;
    }
    switch (raw.type) {
      case 'ready':
        this.postSnapshot();
        await this.actions.onReady();
        break;
      case 'refresh':
        await this.actions.onRefresh();
        break;
      case 'setActivityRange':
        await this.actions.onSetActivityRange(raw.range);
        break;
      case 'exportActivity':
        await this.actions.onExportActivity?.(raw.format);
        break;
    }
  }

  private buildHtml(webview: vscode.Webview): string {
    const nonce = crypto.randomBytes(16).toString('base64');
    const sidebarStyleUri = webview.asWebviewUri(
      vscode.Uri.joinPath(this.extensionUri, 'media', 'sidebar.css'),
    );
    const explorerStyleUri = webview.asWebviewUri(
      vscode.Uri.joinPath(this.extensionUri, 'media', 'explorer.css'),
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
  <link rel="stylesheet" href="${sidebarStyleUri.toString()}" />
  <link rel="stylesheet" href="${explorerStyleUri.toString()}" />
  <title>${ActivityExplorerPanel.title}</title>
</head>
<body data-surface="explorer" data-vscode-context="{&quot;preventDefaultContextMenuItems&quot;:true}">
  <div id="app" class="ag-root"></div>
  <div id="srStatus" class="sr-only" role="status" aria-live="polite"></div>
  <script nonce="${nonce}" src="${scriptUri.toString()}"></script>
</body>
</html>`;
  }

  private disposePanelListeners(): void {
    while (this.panelDisposables.length > 0) {
      this.panelDisposables.pop()?.dispose();
    }
  }

  public dispose(): void {
    this.disposePanelListeners();
    const p = this.panel;
    this.panel = undefined;
    p?.dispose();
  }
}
