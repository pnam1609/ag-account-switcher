import * as vscode from 'vscode';
import type { CoreClient } from '../core/coreClient';
import type { InspectRelaunchInterruptsResponse } from '../core/types';
import { redactSecrets } from '../utils/redact';
import type { SwitchTarget } from './deferredSwitchController';

export type InterruptItemKind = 'debug' | 'task' | 'terminal' | 'unsaved';

export interface ActiveInterruptItem {
  kind: InterruptItemKind;
  label: string;
  hostLabel: string;
  source: 'extension' | 'sidecar';
}

export interface PreRestartInterruptReport {
  hostCount: number;
  peerHostCount: number;
  items: ActiveInterruptItem[];
}

export interface RestartConfirmModalCopy {
  title: string;
  detail: string;
  primaryButton: 'Restart Anyway';
  secondaryButton: 'Switch Without Restart';
}

export type RestartConfirmDecision = 'restart' | 'in_place' | 'cancel';

const MAX_VISIBLE_ITEMS = 4;
const MAX_LABEL_CHARS = 52;

interface ShellExecutionLike {
  commandLine?: { value?: string };
}

interface ShellExecutionEventLike {
  terminal: vscode.Terminal;
  execution: ShellExecutionLike;
}

interface WindowWithShellIntegration {
  onDidStartTerminalShellExecution?: (
    listener: (e: ShellExecutionEventLike) => void,
  ) => vscode.Disposable;
  onDidEndTerminalShellExecution?: (
    listener: (e: ShellExecutionEventLike) => void,
  ) => vscode.Disposable;
  onDidCloseTerminal?: (listener: (terminal: vscode.Terminal) => void) => vscode.Disposable;
}

export function formatFriendlyCurrentHostLabel(
  appName = vscode.env.appName,
  execPath = process.execPath,
): string {
  const lowerApp = (appName ?? '').toLowerCase();
  const normExec = (execPath ?? '').replace(/\\/g, '/').toLowerCase();
  if (
    lowerApp.includes('antigravity ide') ||
    lowerApp.includes('antigravity-ide') ||
    normExec.includes('antigravity ide') ||
    normExec.includes('antigravity-ide') ||
    normExec.includes('antigravity_ide')
  ) {
    return 'Antigravity IDE';
  }
  if (
    lowerApp.includes('antigravity') ||
    normExec.endsWith('/antigravity.exe') ||
    normExec.includes('/antigravity.app/')
  ) {
    return 'Antigravity Desktop';
  }
  if (lowerApp.includes('insiders') || normExec.includes('code - insiders')) {
    return 'VS Code Insiders';
  }
  if (lowerApp.includes('cursor') || normExec.includes('/cursor')) {
    return 'Cursor';
  }
  if (lowerApp.includes('windsurf') || normExec.includes('/windsurf')) {
    return 'Windsurf';
  }
  if (lowerApp.includes('codium') || normExec.includes('vscodium')) {
    return 'VSCodium';
  }
  return 'VS Code';
}

export function sanitizeCommandLabel(raw: string): string {
  const collapsed = raw.replace(/\s+/g, ' ').trim();
  if (!collapsed) {
    return 'running command';
  }
  const maskedFlags = collapsed
    .replace(
      /(^|\s)((?:--?(?:token|password|passwd|secret|api[-_]?key|auth)\s*=\s*))(\S+)/gi,
      '$1$2[REDACTED]',
    )
    .replace(
      /(^|\s)((?:--(?:token|password|passwd|secret|api[-_]?key|auth)|-p)\s+)(\S+)/gi,
      '$1$2[REDACTED]',
    );
  const redacted = redactSecrets(maskedFlags);
  if (redacted.length <= MAX_LABEL_CHARS) {
    return redacted;
  }
  return `${redacted.slice(0, MAX_LABEL_CHARS - 1).trimEnd()}…`;
}

function formatInterruptBullet(item: ActiveInterruptItem): string {
  const prefix =
    item.kind === 'debug'
      ? 'Debug'
      : item.kind === 'task'
        ? 'Task'
        : item.kind === 'unsaved'
          ? 'Unsaved'
          : 'Terminal';
  return `• ${prefix}: ${item.label} (${item.hostLabel})`;
}

export function buildRestartConfirmModal(
  accountEmail: string,
  report: PreRestartInterruptReport,
): RestartConfirmModalCopy {
  const title =
    report.hostCount > 1
      ? `Restart open IDEs to switch to ${accountEmail}?`
      : `Restart IDE to switch to ${accountEmail}?`;

  const total = report.items.length;
  const visible = report.items.slice(0, MAX_VISIBLE_ITEMS);
  const hiddenCount = total - visible.length;

  const lines: string[] = [
    `Restarting will interrupt ${total} active ${total === 1 ? 'process' : 'processes'}:`,
    ...visible.map(formatInterruptBullet),
  ];
  if (hiddenCount > 0) {
    lines.push(`• and ${hiddenCount} more`);
  }

  const hasHotExitOff = report.items.some((item) => item.kind === 'unsaved');
  const footer = hasHotExitOff
    ? 'Running AI tasks are preserved.'
    : 'Unsaved files and running AI tasks are preserved.';

  return {
    title,
    detail: `${lines.join('\n')}\n\n${footer}`,
    primaryButton: 'Restart Anyway',
    secondaryButton: 'Switch Without Restart',
  };
}

export async function promptRestartConfirmation(
  accountEmail: string,
  report: PreRestartInterruptReport,
): Promise<RestartConfirmDecision> {
  const modal = buildRestartConfirmModal(accountEmail, report);
  const picked = await vscode.window.showWarningMessage(
    modal.title,
    { modal: true, detail: modal.detail },
    modal.primaryButton,
    modal.secondaryButton,
  );
  if (picked === modal.primaryButton) {
    return 'restart';
  }
  if (picked === modal.secondaryButton) {
    return 'in_place';
  }
  return 'cancel';
}

function labelsOverlapOnSameHost(shellExecLabel: string, sidecarLabel: string): boolean {
  const a = shellExecLabel.toLowerCase();
  const b = sidecarLabel.toLowerCase();
  if (a === b || a.includes(b) || b.includes(a)) {
    return true;
  }
  const aFirst = a.split(/\s+/)[0] ?? '';
  const bFirst = b.split(/\s+/)[0] ?? '';
  if (aFirst && bFirst && aFirst === bFirst) {
    return true;
  }
  // e.g. Shell Integration captured `npm run dev` while sidecar captured child `node vite.js`
  if (
    (aFirst === 'npm' || aFirst === 'pnpm' || aFirst === 'yarn' || aFirst === 'npx' || aFirst === 'bun') &&
    (bFirst === 'node' || bFirst === 'bun' || bFirst === 'esbuild' || bFirst === 'vite')
  ) {
    return true;
  }
  return false;
}

/**
 * Tracks active Debug sessions and VS Code Shell Integration executions in RAM (< 1ms)
 * and merges them with the Rust sidecar's fast (~30-60ms) multi-IDE terminal process-tree scan
 * so Clean IDE Restart only prompts when an active process would actually be interrupted.
 */
export class RelaunchInterruptGuard implements vscode.Disposable {
  private readonly disposables: vscode.Disposable[] = [];
  private readonly activeDebugSessions = new Set<vscode.DebugSession>();
  private readonly activeShellExecutions = new Map<
    ShellExecutionLike,
    { terminal: vscode.Terminal; label: string }
  >();

  constructor(private readonly core: CoreClient) {
    this.attachListeners();
  }

  private attachListeners(): void {
    const debugApi = vscode.debug as typeof vscode.debug | undefined;
    if (debugApi?.onDidStartDebugSession) {
      this.disposables.push(
        debugApi.onDidStartDebugSession((session) => {
          this.activeDebugSessions.add(session);
        }),
      );
    }
    if (debugApi?.onDidTerminateDebugSession) {
      this.disposables.push(
        debugApi.onDidTerminateDebugSession((session) => {
          this.activeDebugSessions.delete(session);
        }),
      );
    }

    const winApi = vscode.window as unknown as WindowWithShellIntegration | undefined;
    if (typeof winApi?.onDidStartTerminalShellExecution === 'function') {
      this.disposables.push(
        winApi.onDidStartTerminalShellExecution((evt) => {
          const rawCmd = evt.execution?.commandLine?.value?.trim() || evt.terminal?.name || 'command';
          this.activeShellExecutions.set(evt.execution, {
            terminal: evt.terminal,
            label: sanitizeCommandLabel(rawCmd),
          });
        }),
      );
    }
    if (typeof winApi?.onDidEndTerminalShellExecution === 'function') {
      this.disposables.push(
        winApi.onDidEndTerminalShellExecution((evt) => {
          this.activeShellExecutions.delete(evt.execution);
        }),
      );
    }
    if (typeof winApi?.onDidCloseTerminal === 'function') {
      this.disposables.push(
        winApi.onDidCloseTerminal((closedTerminal) => {
          for (const [exec, entry] of this.activeShellExecutions.entries()) {
            if (entry.terminal === closedTerminal) {
              this.activeShellExecutions.delete(exec);
            }
          }
        }),
      );
    }
  }

  public async inspectBeforeRestart(target: SwitchTarget): Promise<PreRestartInterruptReport> {
    const currentHostLabel = formatFriendlyCurrentHostLabel();
    const items: ActiveInterruptItem[] = [];
    const seenKeys = new Set<string>();

    const pushUnique = (item: ActiveInterruptItem): void => {
      const key = `${item.kind}|${item.hostLabel.toLowerCase()}|${item.label.toLowerCase()}`;
      if (!seenKeys.has(key)) {
        seenKeys.add(key);
        items.push(item);
      }
    };

    // 1. Active Debug Sessions (0ms in-memory)
    const debugSessions = new Set<vscode.DebugSession>(this.activeDebugSessions);
    const activeDebug = (vscode.debug as typeof vscode.debug | undefined)?.activeDebugSession;
    if (activeDebug) {
      debugSessions.add(activeDebug);
    }
    for (const session of debugSessions) {
      const name = sanitizeCommandLabel(session.name || session.type || 'Debug session');
      pushUnique({
        kind: 'debug',
        label: name,
        hostLabel: currentHostLabel,
        source: 'extension',
      });
    }

    // 2. Running VS Code Tasks (0ms in-memory)
    const taskExecutions = (vscode.tasks as typeof vscode.tasks | undefined)?.taskExecutions ?? [];
    for (const exec of taskExecutions) {
      const task = exec.task;
      const rawName =
        task?.source && task?.name && !task.name.toLowerCase().startsWith(task.source.toLowerCase())
          ? `${task.source}: ${task.name}`
          : task?.name || 'Running task';
      pushUnique({
        kind: 'task',
        label: sanitizeCommandLabel(rawName),
        hostLabel: currentHostLabel,
        source: 'extension',
      });
    }

    // 3. Active Shell Integration Executions on current IDE (0ms in-memory, VS Code >= 1.93)
    const currentShellLabels: string[] = [];
    for (const entry of this.activeShellExecutions.values()) {
      currentShellLabels.push(entry.label);
      pushUnique({
        kind: 'terminal',
        label: entry.label,
        hostLabel: currentHostLabel,
        source: 'extension',
      });
    }

    // 4. Unsaved files ONLY when user explicitly disabled VS Code Hot Exit (`files.hotExit === "off"`)
    const hotExitMode = vscode.workspace
      .getConfiguration('files')
      .get<string>('hotExit', 'onExit');
    if (hotExitMode === 'off') {
      const dirtyDocs = (vscode.workspace.textDocuments ?? []).filter((doc) => doc.isDirty);
      if (dirtyDocs.length > 0) {
        pushUnique({
          kind: 'unsaved',
          label: `${dirtyDocs.length} unsaved ${dirtyDocs.length === 1 ? 'file' : 'files'} (Hot Exit is off)`,
          hostLabel: currentHostLabel,
          source: 'extension',
        });
      }
    }

    // 5. Fast (~30-60ms) Rust `sysinfo` scan across ALL participating open IDEs (including peer IDEs & cmd.exe)
    let sidecarReport: InspectRelaunchInterruptsResponse | null = null;
    if (typeof this.core.inspectRelaunchInterrupts === 'function') {
      try {
        sidecarReport = await this.core.inspectRelaunchInterrupts(process.pid, target);
      } catch {
        // Fail open: never block switching if process probe fails or times out
      }
    }

    if (sidecarReport?.items?.length) {
      for (const rawItem of sidecarReport.items) {
        const cleanLabel = sanitizeCommandLabel(rawItem.label);
        const isCurrentHost =
          rawItem.host_label.toLowerCase() === currentHostLabel.toLowerCase();
        if (
          isCurrentHost &&
          currentShellLabels.some((sl) => labelsOverlapOnSameHost(sl, cleanLabel))
        ) {
          continue;
        }
        pushUnique({
          kind: 'terminal',
          label: cleanLabel,
          hostLabel: rawItem.host_label || currentHostLabel,
          source: 'sidecar',
        });
      }
    }

    return {
      hostCount: Math.max(1, sidecarReport?.host_count ?? 1),
      peerHostCount: sidecarReport?.peer_host_count ?? 0,
      items,
    };
  }

  public dispose(): void {
    this.activeDebugSessions.clear();
    this.activeShellExecutions.clear();
    for (const d of this.disposables) {
      d.dispose();
    }
    this.disposables.length = 0;
  }
}
