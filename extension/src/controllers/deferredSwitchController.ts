import type * as vscode from 'vscode';
import { DEFERRED_MAX_WAIT_MS, DEFERRED_POLL_MS } from '../constants';
import type { CoreClient } from '../core/coreClient';
import type { AccountView, DeferredSwitchView, HubStatusResponse } from '../core/types';
import { appendSafeLog } from '../utils/logger';

export type SwitchTarget = 'all' | 'ide' | 'classic' | 'agy';

export interface DeferredSwitchHooks {
  getWorkspaceDir(): string | undefined;
  isBusy(): boolean;
  onHubStatus(hs: HubStatusResponse): void;
  onStateChanged(deferred: DeferredSwitchView | null): void;
  onReadyToComplete(accountId: string, target: SwitchTarget, isAuto: boolean): Promise<void>;
}

/**
 * Watches active Antigravity chat cascades while a Zero-Interrupt switch is queued,
 * completing the switch automatically once all active threads go idle (bounded by 30m timeout).
 */
export class DeferredSwitchController implements vscode.Disposable {
  private timer: NodeJS.Timeout | undefined;
  private state: DeferredSwitchView | null = null;
  private target: SwitchTarget = 'all';
  private isAuto = false;

  constructor(
    private readonly core: CoreClient,
    private readonly output: vscode.OutputChannel,
    private readonly hooks: DeferredSwitchHooks,
  ) {}

  public getState(): DeferredSwitchView | null {
    return this.state;
  }

  public getTarget(): SwitchTarget {
    return this.target;
  }

  public queue(
    account: AccountView,
    target: SwitchTarget,
    isAuto: boolean,
    activeCascades: DeferredSwitchView['activeCascades'],
  ): void {
    this.stopTimer();
    this.target = target;
    this.isAuto = isAuto;
    this.state = {
      accountId: account.id,
      email: account.email,
      activeCascades,
      queuedAtMs: Date.now(),
    };
    this.hooks.onStateChanged(this.state);

    appendSafeLog(
      this.output,
      `[ZeroInterrupt] Queued switch to ${account.email} while ${activeCascades.length} chat thread(s) are running.`,
    );

    this.timer = setInterval(() => {
      void this.poll();
    }, DEFERRED_POLL_MS);
  }

  public clear(): void {
    this.stopTimer();
    if (this.state !== null) {
      this.state = null;
      this.hooks.onStateChanged(null);
    }
  }

  private async poll(): Promise<void> {
    if (!this.state || this.hooks.isBusy()) return;
    if (Date.now() - this.state.queuedAtMs > DEFERRED_MAX_WAIT_MS) {
      appendSafeLog(this.output, '[ZeroInterrupt] Deferred switch timed out after 30m; cleared queue.');
      this.clear();
      return;
    }

    try {
      const hs = await this.core.hubStatus(this.hooks.getWorkspaceDir());
      this.hooks.onHubStatus(hs);
      if (hs.running_cascades.length === 0) {
        const queuedId = this.state.accountId;
        const queuedTarget = this.target;
        const queuedAuto = this.isAuto;
        this.clear();
        await this.hooks.onReadyToComplete(queuedId, queuedTarget, queuedAuto);
      } else {
        this.state = {
          ...this.state,
          activeCascades: hs.running_cascades,
        };
        this.hooks.onStateChanged(this.state);
      }
    } catch {
      // Retry next interval
    }
  }

  private stopTimer(): void {
    if (this.timer) {
      clearInterval(this.timer);
      this.timer = undefined;
    }
  }

  public dispose(): void {
    this.stopTimer();
    this.state = null;
  }
}
