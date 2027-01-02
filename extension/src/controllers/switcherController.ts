import * as fs from 'node:fs/promises';
import * as os from 'node:os';
import * as path from 'node:path';
import * as vscode from 'vscode';
import {
  AUTO_SWITCH_COOLDOWN_MS,
  LOW_QUOTA_ALERT_COOLDOWN_MS,
  resetDiagCache,
} from '../constants';
import { CoreClient, CoreError } from '../core/coreClient';
import {
  ExternalSyncWatcher,
  type ClientTargetKey,
  type ExternalSyncEvent,
} from '../core/externalSyncWatcher';
import type {
  AccountView,
  ActivityRange,
  ActivitySummaryView,
  AutoSwitchConfigView,
  HubStatusResponse,
  ListResponse,
  LocalQuotaData,
  ServerInfo,
  SidebarSnapshot,
} from '../core/types';
import {
  buildAccountCardsFromRust,
  convertRustGroupsToSummary,
  isTerminalOAuthRefreshReason,
  resolveLiveActivePoolPct,
} from '../services/accountCardBuilder';
import {
  buildActivityExportCsv,
  buildActivityExportJson,
} from '../services/activityAggregator';
import { ActivityService } from '../services/activityService';
import { errorMessage, pickGeminiQuotaGroup } from '../shared/helpers';
import {
  isLowQuotaAlertMuted,
  withMutedAccount,
  withoutMutedAccount,
} from '../ui/alerts';
import { ActivityExplorerPanel } from '../ui/activityExplorerPanel';
import { SidebarProvider } from '../ui/sidebarProvider';
import { pickPrimaryActiveAccount, SwitcherStatusBar } from '../ui/statusBar';
import { appendSafeLog, getRecentDiagnosticLogs } from '../utils/logger';
import { openExternalUrl, writeClipboardText } from '../utils/sandboxEnv';
import { redactDiagnosticReport, redactSecrets } from '../utils/redact';
import { ConfigStore } from './configStore';

function scoreAccountPct(value: number | undefined): number {
  return value == null ? -1 : value;
}

function isAccountBlockedForFallback(account: AccountView): boolean {
  return Boolean(
    account.disabled || account.banned || account.validation_blocked || account.quota?.is_forbidden,
  );
}

/**
 * Picks the best remaining saved account to switch to after deleting the active account.
 * Ranking mirrors QuickPick Standby sorting:
 *   1. Healthy before blocked/expired
 *   2. Highest Gemini 5h remaining %
 *   3. Highest Gemini 7d remaining %
 *   4. Highest Claude 5h remaining %
 *   5. Alphabetical email
 */
export function pickFallbackAccountAfterDelete(
  accounts: readonly AccountView[],
  deletingAccountId: string,
): AccountView | undefined {
  const candidates = accounts.filter((a) => a.id !== deletingAccountId);
  if (candidates.length === 0) return undefined;

  const scored = candidates.map((account) => {
    const groups = convertRustGroupsToSummary(account.quota?.groups);
    const gemini = pickGeminiQuotaGroup(groups);
    const claude = groups.find((g) => /claude|gpt|3p/i.test(g.shortName));
    return {
      account,
      isBlocked: isAccountBlockedForFallback(account),
      g5: gemini?.fiveHour?.percentage ?? account.quota?.gemini_pct ?? undefined,
      g7: gemini?.weekly?.percentage ?? undefined,
      c5: claude?.fiveHour?.percentage ?? account.quota?.claude_pct ?? undefined,
    };
  });

  scored.sort((a, b) => {
    const blockedDiff = Number(a.isBlocked) - Number(b.isBlocked);
    if (blockedDiff !== 0) return blockedDiff;
    const g5Diff = scoreAccountPct(b.g5) - scoreAccountPct(a.g5);
    if (g5Diff !== 0) return g5Diff;
    const g7Diff = scoreAccountPct(b.g7) - scoreAccountPct(a.g7);
    if (g7Diff !== 0) return g7Diff;
    const c5Diff = scoreAccountPct(b.c5) - scoreAccountPct(a.c5);
    if (c5Diff !== 0) return c5Diff;
    return a.account.email.localeCompare(b.account.email);
  });

  return scored[0]?.account;
}

const VAULT_SUPPRESS_GRACE_MS = 1_500;
const POLL_JITTER_FRACTION = 0.15;
const PENDING_BROWSER_VERIFY_TTL_MS = 15 * 60_000;
const PENDING_VERIFY_MIN_AGE_FOR_FOCUS_MS = 150;
const FOCUS_VERIFY_DEBOUNCE_MS = 120;
const FOCUS_VERIFY_THROTTLE_MS = 2_000;
const FOCUS_VERIFY_FOLLOWUP_PROD_MS = 5_000;
const FOCUS_VERIFY_FOLLOWUP_SANDBOX_MS = 750;
const VERIFIED_TOAST_DEDUP_MS = 1_500;
const POST_VERIFY_BACKGROUND_POLL_DELAYS_MS = [10_000, 15_000, 20_000, 30_000] as const;
let exportWriteSeq = 0;

/**
 * Applies `±15%` random jitter to a background polling interval so multiple open IDE windows
 * desynchronize upstream polling timers instead of thundering-herding `cloudcode-pa`.
 */
export function computeJitteredPollDelayMs(
  baseMs: number,
  randomFn: () => number = Math.random,
): number {
  const safeBase = Number.isFinite(baseMs) && baseMs > 0 ? baseMs : 60_000;
  const raw = randomFn();
  const clampedRand = Number.isFinite(raw) ? Math.min(1, Math.max(0, raw)) : 0.5;
  const factor = 1 - POLL_JITTER_FRACTION + clampedRand * (POLL_JITTER_FRACTION * 2);
  return Math.max(1_000, Math.round(safeBase * factor));
}

interface RefreshStateOptions {
  allowClearLocalDataWhileBusy?: boolean;
  deferAutoCheck?: boolean;
  passive?: boolean;
}

export class SwitcherController implements vscode.Disposable {
  private readonly externalWatcher: ExternalSyncWatcher;

  private pollTimer: NodeJS.Timeout | undefined;
  private reconnectVerifyTimer: NodeJS.Timeout | undefined;
  private focusVerifyDebounceTimer: NodeJS.Timeout | undefined;
  private focusVerifyFollowupTimer: NodeJS.Timeout | undefined;
  private postVerifyWatchTimer: NodeJS.Timeout | undefined;
  private postVerifyWatchStep = 0;
  private refreshInFlight: Promise<ListResponse | null> | null = null;
  private refreshInFlightEpoch = -1;
  private quotaRefreshInFlight: Promise<ListResponse | null> | null = null;
  private quotaRefreshInFlightTarget: string | null = null;
  private quotaRefreshInFlightPassive = false;
  private quotaRefreshInFlightEpoch = -1;
  private pendingQuotaRefresh: { accountId: string | null; passive: boolean } | null = null;
  private nextRefreshSeq = 0;
  private lastAppliedRefreshSeq = 0;
  private activityInFlight: Promise<void> | null = null;
  private autoCheckInFlight = false;
  private autoCheckPending = false;
  private oauthInFlight = false;
  private readonly verifyInFlight = new Set<string>();
  private readonly pendingBrowserVerifyAt = new Map<string, number>();
  private readonly lastVerifiedToastAt = new Map<string, number>();
  private focusVerifyInFlight = false;
  private focusVerifyPendingFollowup = false;
  private focusVerifyQueuedAfterInFlight = false;
  private lastFocusVerifyAt = 0;
  private isBusy = false;
  private vaultMutationEpoch = 0;
  private watcherPauseDepth = 0;
  private lastAutoSwitchAt = 0;
  private lastLowQuotaPromptAt = 0;
  private reloadPromptShown = false;

  private preferredDisplayTarget: ClientTargetKey | undefined;
  private lastList: ListResponse | null = null;
  private lastHubStatus: HubStatusResponse | null = null;
  private lastLocalData: LocalQuotaData | null = null;
  private lastLocalDataAt = 0;
  private lastServerInfo: ServerInfo | null = null;
  private lastActivity: ActivitySummaryView | null = null;
  private currentActivityRange: ActivityRange = '24h';
  private lastUpdatedMs: number | null = null;
  private lastErrorBanner: string | null = null;
  private switchingAccountId: string | null = null;
  private pendingSwitchEmail = '';
  private reconnectHandledDuringSwitch = false;
  private disposed = false;

  constructor(
    public readonly core: CoreClient,
    public readonly config: ConfigStore,
    public readonly statusBar: SwitcherStatusBar,
    public readonly activityService: ActivityService,
    public readonly sidebar: SidebarProvider,
    public readonly explorer: ActivityExplorerPanel,
    public readonly output: vscode.OutputChannel,
  ) {
    this.statusBar.setAutoSwitchConfig(this.config.getAutoSwitchConfig());
    this.statusBar.setStatusBarPool(this.config.getStatusBarPool());

    this.externalWatcher = new ExternalSyncWatcher(
      core,
      output,
      () => this.config.isLiveExternalSyncEnabled(),
      (evt) => this.handleExternalSync(evt),
      (nonce) => this.handlePeerHubReconnect(nonce),
    );
  }

  public getLastList(): ListResponse | null {
    return this.lastList;
  }

  public getLastLocalData(): LocalQuotaData | null {
    return this.lastLocalData;
  }

  public findAccount(accountId: string | undefined): AccountView | undefined {
    if (!accountId) return undefined;
    return this.lastList?.accounts.find((a) => a.id === accountId);
  }

  public getActiveAccount(): AccountView | undefined {
    if (!this.lastList) return undefined;
    return pickPrimaryActiveAccount(this.lastList, this.preferredDisplayTarget, this.lastLocalData);
  }

  public isAccountActive(account: AccountView): boolean {
    if (this.getActiveAccount()?.id === account.id) return true;
    return account.active_on.length > 0;
  }

  public getFallbackAccountForDeletion(accountId: string): AccountView | undefined {
    return pickFallbackAccountAfterDelete(this.lastList?.accounts ?? [], accountId);
  }

  public buildSnapshot(): SidebarSnapshot {
    const active = this.getActiveAccount();
    const activeEmail = this.lastLocalData?.userStatus?.email || active?.email || '';
    const accountCards = buildAccountCardsFromRust({
      list: this.lastList,
      localData: this.lastLocalData,
      localDataAt: this.lastLocalDataAt,
      activeEmailRaw: activeEmail,
      switchingAccountId: this.switchingAccountId,
      pendingEmailRaw: this.pendingSwitchEmail,
      accountLabels: this.config.getAccountLabels(),
    });
    return {
      accountCards,
      autoSwitch: this.config.getAutoSwitchConfig(),
      activity: this.lastActivity,
      pollIntervalMs: this.config.getPollIntervalMs(),
      lastUpdatedMs: this.lastUpdatedMs,
      errorBanner: this.lastErrorBanner,
    };
  }

  public pushSnapshots(force = false): void {
    const snapshot = this.buildSnapshot();
    this.sidebar.updateSnapshot(snapshot);
    if (force) {
      this.sidebar.postSnapshot(true);
    }
    if (this.explorer.isOpen) {
      this.explorer.updateSnapshot(snapshot);
    }
  }

  /**
   * Serializes vault mutation epoch fencing and ref-counted ExternalSyncWatcher vault-event
   * suppression around every vault-mutating sidecar call (`S6-01`, `S6-04`, `S6-R2-01`).
   */
  public async runVaultMutation<T>(
    fn: () => Promise<T>,
    options?: { bumpEpoch?: boolean },
  ): Promise<T> {
    const bumpEpoch = options?.bumpEpoch !== false;
    if (bumpEpoch) {
      this.vaultMutationEpoch++;
    }
    this.externalWatcher.beginVaultSuppression();
    try {
      return await fn();
    } finally {
      if (bumpEpoch) {
        this.vaultMutationEpoch++;
      }
      this.externalWatcher.endVaultSuppression(VAULT_SUPPRESS_GRACE_MS);
    }
  }

  private pauseExternalWatcher(): void {
    this.watcherPauseDepth++;
    if (this.watcherPauseDepth === 1) {
      this.externalWatcher.setPaused(true);
    }
  }

  private resumeExternalWatcher(): void {
    if (this.watcherPauseDepth <= 0) {
      this.watcherPauseDepth = 0;
      return;
    }
    this.watcherPauseDepth--;
    if (this.watcherPauseDepth === 0) {
      this.externalWatcher.setPaused(false);
    }
  }

  public async refreshState(
    fetchFreshQuota = false,
    quotaAccountId?: string,
    passive = false,
  ): Promise<ListResponse | null> {
    return this.refreshStateInternal(fetchFreshQuota, quotaAccountId, passive ? { passive: true } : undefined);
  }

  private async refreshStateInternal(
    fetchFreshQuota: boolean,
    quotaAccountId?: string,
    options?: RefreshStateOptions,
  ): Promise<ListResponse | null> {
    if (this.disposed) {
      return this.lastList;
    }

    if (!fetchFreshQuota) {
      const canReuseInFlight =
        this.refreshInFlight &&
        this.refreshInFlightEpoch === this.vaultMutationEpoch &&
        !options?.allowClearLocalDataWhileBusy;
      if (canReuseInFlight) {
        return this.refreshInFlight;
      }

      const epochAtStart = this.vaultMutationEpoch;
      const work = this.executeRefreshState(false, undefined, options);
      this.refreshInFlight = work;
      this.refreshInFlightEpoch = epochAtStart;
      try {
        return await work;
      } finally {
        if (this.refreshInFlight === work) {
          this.refreshInFlight = null;
          this.refreshInFlightEpoch = -1;
        }
      }
    }

    const reqTarget = quotaAccountId ?? null;
    const reqPassive = Boolean(options?.passive);
    if (this.quotaRefreshInFlight) {
      const sameEpoch = this.quotaRefreshInFlightEpoch === this.vaultMutationEpoch;
      const modeCovered = reqPassive || !this.quotaRefreshInFlightPassive;
      const coveredByInFlight =
        sameEpoch &&
        modeCovered &&
        (this.quotaRefreshInFlightTarget === null ||
          this.quotaRefreshInFlightTarget === reqTarget);
      if (!coveredByInFlight) {
        if (!this.pendingQuotaRefresh) {
          this.pendingQuotaRefresh = { accountId: reqTarget, passive: reqPassive };
        } else {
          if (this.pendingQuotaRefresh.accountId !== reqTarget) {
            this.pendingQuotaRefresh.accountId = null;
          }
          // Explicit manual refresh always upgrades any queued passive refresh
          this.pendingQuotaRefresh.passive = this.pendingQuotaRefresh.passive && reqPassive;
        }
      }
      return this.quotaRefreshInFlight;
    }

    const runQuotaLoop = async (): Promise<ListResponse | null> => {
      let currentReq: { accountId: string | null; passive: boolean } | undefined = {
        accountId: reqTarget,
        passive: reqPassive,
      };
      let latestResult: ListResponse | null = this.lastList;
      while (currentReq !== undefined && !this.disposed) {
        this.quotaRefreshInFlightTarget = currentReq.accountId;
        this.quotaRefreshInFlightPassive = currentReq.passive;
        this.quotaRefreshInFlightEpoch = this.vaultMutationEpoch;
        latestResult = await this.executeRefreshState(
          true,
          currentReq.accountId ?? undefined,
          { ...options, passive: currentReq.passive },
        );
        if (this.pendingQuotaRefresh && !this.disposed) {
          currentReq = this.pendingQuotaRefresh;
          this.pendingQuotaRefresh = null;
        } else {
          currentReq = undefined;
        }
      }
      return latestResult;
    };

    const job = runQuotaLoop().finally(() => {
      if (this.quotaRefreshInFlight === job) {
        this.quotaRefreshInFlight = null;
        this.quotaRefreshInFlightTarget = null;
        this.quotaRefreshInFlightPassive = false;
        this.quotaRefreshInFlightEpoch = -1;
        this.pendingQuotaRefresh = null;
      }
    });
    this.quotaRefreshInFlight = job;
    return job;
  }

  private async executeRefreshState(
    fetchFreshQuota: boolean,
    quotaAccountId?: string,
    options?: RefreshStateOptions,
  ): Promise<ListResponse | null> {
    const startEpoch = this.vaultMutationEpoch;
    const threshold = this.config.getQuotaAlertThreshold();

    if (fetchFreshQuota) {
      const passive = Boolean(options?.passive);
      const pollIntervalSecs = Math.round(this.config.getPollIntervalMs() / 1_000);
      try {
        const report = await this.runVaultMutation(
          () =>
            passive
              ? this.core.refreshQuotas(quotaAccountId, {
                  passive: true,
                  pollIntervalSecs,
                  threshold,
                })
              : this.core.refreshQuotas(quotaAccountId),
          { bumpEpoch: false },
        );
        if (report.skipped_by_lease) {
          appendSafeLog(
            this.output,
            '[Quota] Passive poll skipped (covered by active sibling window lease).',
          );
        } else {
          const okCount = report.results.filter((r) => r.ok).length;
          const cachedCount = report.results.filter((r) => r.cached).length;
          const cachedNote = cachedCount > 0 ? ` (${cachedCount} cached)` : '';
          appendSafeLog(
            this.output,
            `[Quota] Refreshed ${okCount}/${report.results.length} account(s)${cachedNote}.`,
          );
        }
      } catch (quotaErr) {
        this.logError('Quota refresh failed; displaying cached vault state', quotaErr);
      }

      if (this.disposed || this.vaultMutationEpoch !== startEpoch) {
        return this.lastList;
      }
    }

    const applySeq = ++this.nextRefreshSeq;
    try {
      const [list, hubStatus] = await Promise.all([
        this.core.list(),
        this.core.hubStatus(this.config.getWorkspaceDir()).catch(() => null),
      ]);

      if (
        this.disposed ||
        this.vaultMutationEpoch !== startEpoch ||
        applySeq < this.lastAppliedRefreshSeq
      ) {
        return this.lastList;
      }

      this.lastAppliedRefreshSeq = applySeq;
      this.lastList = list;
      for (const acc of list.accounts) {
        if (acc.validation_blocked || acc.banned || acc.quota?.is_forbidden) {
          this.lastVerifiedToastAt.delete(acc.id);
        }
      }
      if (!this.focusVerifyInFlight) {
        this.pruneResolvedPendingVerifications(list);
      }
      this.lastErrorBanner = null;
      this.lastUpdatedMs = Date.now();
      if (hubStatus) {
        this.lastHubStatus = hubStatus;
        this.lastServerInfo = this.pickServerInfo(hubStatus);
        if (hubStatus.primary_user_status) {
          this.lastLocalData = hubStatus.primary_user_status;
          this.lastLocalDataAt = Date.now();
          this.statusBar.setLocalData(this.lastLocalData);
        } else if (!this.isBusy || options?.allowClearLocalDataWhileBusy) {
          this.lastLocalData = null;
          this.lastLocalDataAt = 0;
          this.statusBar.setLocalData(null);
        }
      }

      this.externalWatcher.syncBaseline(list.clients);
      this.statusBar.update(list, threshold, this.preferredDisplayTarget);
      this.pushSnapshots();
      if (!options?.deferAutoCheck) {
        void this.checkAutoSwitchAndAlert(list);
      }
      return list;
    } catch (err) {
      if (
        this.disposed ||
        this.vaultMutationEpoch !== startEpoch ||
        applySeq < this.lastAppliedRefreshSeq
      ) {
        return this.lastList;
      }
      this.logError('Failed to refresh switcher state', err);
      this.lastErrorBanner = formatErrorBanner(err);
      this.statusBar.update(this.lastList, threshold, this.preferredDisplayTarget);
      this.pushSnapshots(true);
      return null;
    }
  }

  public async refreshActivity(range?: ActivityRange, forceScan = false): Promise<void> {
    if (range) {
      this.currentActivityRange = range;
    }
    this.lastActivity = this.activityService.getCachedSummary(this.currentActivityRange, true);
    this.pushSnapshots();

    if (this.activityInFlight && !forceScan) {
      await this.activityInFlight;
      this.lastActivity = this.activityService.getCachedSummary(this.currentActivityRange, false);
      this.pushSnapshots();
      return;
    }

    const job = (async () => {
      try {
        const serverInfo = this.lastServerInfo ?? this.pickServerInfo(this.lastHubStatus);
        this.lastActivity = await this.activityService.getSummary(
          this.currentActivityRange,
          serverInfo,
          forceScan,
        );
      } catch (err) {
        this.logError('Activity scan failed', err);
        this.lastActivity = this.activityService.getCachedSummary(this.currentActivityRange, false);
      } finally {
        this.pushSnapshots();
      }
    })();

    this.activityInFlight = job;
    try {
      await job;
    } finally {
      if (this.activityInFlight === job) {
        this.activityInFlight = null;
      }
    }
  }

  public async runSwitch(
    account: AccountView,
    isAuto = false,
  ): Promise<void> {
    if (this.isBusy) {
      if (!isAuto) {
        void vscode.window.showInformationMessage('An account switch is already in progress…');
      }
      return;
    }

    this.isBusy = true;
    this.pauseExternalWatcher();
    try {
      await this.executeSwitchLocked(account, isAuto);
    } finally {
      this.isBusy = false;
      this.resumeExternalWatcher();
    }
    if (!this.disposed && this.lastList) {
      void this.checkAutoSwitchAndAlert(this.lastList);
    }
  }

  private async executeSwitchLocked(
    account: AccountView,
    isAuto: boolean,
  ): Promise<void> {
    this.switchingAccountId = account.id;
    this.pendingSwitchEmail = account.email;
    this.reconnectHandledDuringSwitch = false;
    if (
      this.lastLocalData?.userStatus?.email &&
      this.lastLocalData.userStatus.email.toLowerCase() !== account.email.toLowerCase()
    ) {
      this.lastLocalData = null;
      this.lastLocalDataAt = 0;
      this.statusBar.setLocalData(null);
    }
    this.preferredDisplayTarget = undefined;

    this.statusBar.setLoading('Switching…');
    this.pushSnapshots();

    try {
      const res = await this.runVaultMutation(() =>
        this.core.switchAccount(
          account.id,
          this.config.getSyncWsl(),
          isAuto,
          process.pid,
          this.config.getCliAutoEnableSharedServer(),
        ),
      );
      if (isAuto) {
        this.lastAutoSwitchAt = Date.now();
      }

      const summary = res.outcomes.map((o) => `${o.target}: ${o.mode}`).join(', ');
      appendSafeLog(this.output, `[Switch] Switched -> ${res.email} (${summary})`);

      const shouldReconnectHub =
        typeof res.initiator_reconnect_required === 'boolean'
          ? res.initiator_reconnect_required
          : res.outcomes.some(
              (o) => o.mode === 'hub_reconnected' || o.mode === 'hub_restarted',
            );
      if (shouldReconnectHub && !this.reconnectHandledDuringSwitch) {
        await this.triggerAntigravityReconnect();
      }
      void vscode.window
        .showInformationMessage(
          `Switched Antigravity account to ${res.email} (${summary}).`,
          'Show Output',
        )
        .then((btn) => {
          if (btn === 'Show Output') this.output.show(true);
        });
    } catch (err) {
      if (isAuto) {
        this.logError(`Auto-switch skipped for ${account.email}`, err);
      } else {
        this.handleCommandError(`Switch failed for ${account.email}`, err);
      }
    } finally {
      this.switchingAccountId = null;
      this.pendingSwitchEmail = '';
      this.reconnectHandledDuringSwitch = false;
      await this.refreshStateInternal(false, undefined, {
        allowClearLocalDataWhileBusy: true,
        deferAutoCheck: true,
      });
    }
  }

  public async handlePeerHubReconnect(nonce: string): Promise<void> {
    if (this.isBusy) {
      this.reconnectHandledDuringSwitch = true;
    }
    appendSafeLog(
      this.output,
      `[LiveSync] Peer hub hot-reconnect signal (${nonce}); triggering antigravity.reconnect.`,
    );
    await this.triggerAntigravityReconnect();
    if (!this.isBusy) {
      void this.refreshState(false);
    }
  }

  private async triggerAntigravityReconnect(): Promise<void> {
    if (this.disposed) return;
    const agExt = vscode.extensions?.getExtension?.('google.google-antigravity') as
      | { isActive?: boolean; exports?: { port?: number } }
      | undefined;
    const hasLivePortGetter = Boolean(
      agExt?.isActive &&
        agExt.exports &&
        typeof agExt.exports === 'object' &&
        'port' in agExt.exports,
    );

    // Wait for google.google-antigravity's child.on('exit') to clear `exports.port` (and fire
    // any 3-restart `recovery_failed` banner) BEFORE calling `antigravity.reconnect`, ensuring
    // `m.refresh()` never reuses a dying port and immediately clears "Couldn't load this view".
    if (hasLivePortGetter && agExt?.exports?.port !== undefined) {
      const deadline = Date.now() + 300;
      while (!this.disposed && agExt.exports?.port !== undefined && Date.now() < deadline) {
        await new Promise((resolve) => setTimeout(resolve, 20));
      }
    }

    if (this.disposed) return;

    try {
      await vscode.commands.executeCommand('antigravity.reconnect');
    } catch {
      // Host IDE may not have google.google-antigravity active; safe no-op
      return;
    }

    if (this.disposed) return;

    if (hasLivePortGetter) {
      if (this.reconnectVerifyTimer) {
        clearTimeout(this.reconnectVerifyTimer);
      }
      this.reconnectVerifyTimer = setTimeout(() => {
        this.reconnectVerifyTimer = undefined;
        if (this.disposed) return;
        if (agExt?.isActive && agExt.exports?.port === undefined) {
          void Promise.resolve(vscode.commands.executeCommand('antigravity.reconnect')).catch(
            () => undefined,
          );
        }
      }, 1_200);
    }
  }

  public async removeAccount(
    account: AccountView,
    fallbackAccount?: AccountView,
  ): Promise<void> {
    if (this.isBusy) {
      void vscode.window.showWarningMessage(
        fallbackAccount
          ? 'An account switch is already in progress. Try removing the active account again once it completes.'
          : 'An account operation is already in progress. Please try again in a moment.',
      );
      return;
    }

    this.isBusy = true;
    this.pauseExternalWatcher();
    if (
      this.lastLocalData?.userStatus?.email &&
      this.lastLocalData.userStatus.email.toLowerCase() === account.email.toLowerCase()
    ) {
      this.lastLocalData = null;
      this.lastLocalDataAt = 0;
      this.statusBar.setLocalData(null);
    }
    let delegatedToSwitch = false;
    try {
      await this.runVaultMutation(() => this.core.removeAccount(account.id));
      this.clearPendingBrowserVerification(account.id);
      this.lastVerifiedToastAt.delete(account.id);
      await this.config.saveMuteMap(withoutMutedAccount(this.config.getMuteMap(), account.id));
      if (fallbackAccount) {
        delegatedToSwitch = true;
        await this.executeSwitchLocked(fallbackAccount, false);
      } else {
        const refreshed = await this.refreshStateInternal(false, undefined, {
          allowClearLocalDataWhileBusy: true,
          deferAutoCheck: true,
        });
        if (refreshed) {
          this.externalWatcher.syncBaseline(refreshed.clients);
        }
      }
    } catch (err) {
      this.handleCommandError('Remove account failed', err);
      if (!delegatedToSwitch) {
        await this.refreshStateInternal(false, undefined, {
          allowClearLocalDataWhileBusy: true,
          deferAutoCheck: true,
        });
      }
    } finally {
      this.isBusy = false;
      this.resumeExternalWatcher();
    }
    if (!this.disposed && this.lastList) {
      void this.checkAutoSwitchAndAlert(this.lastList);
    }
  }

  public async updateAutoSwitch(patch: Partial<AutoSwitchConfigView>): Promise<void> {
    await this.config.updateAutoSwitchConfig(patch);
    const updatedCfg = this.config.getAutoSwitchConfig();
    this.statusBar.setAutoSwitchConfig(updatedCfg);
    this.pushSnapshots();
    void this.evaluateImmediateAutoSwitchPolicy();
  }

  public async setPollInterval(ms: number): Promise<void> {
    await this.config.setPollIntervalMs(ms);
    this.schedulePolling();
    this.pushSnapshots();
  }

  public async verifyOrReauthAccount(accountId: string): Promise<void> {
    const account = this.findAccount(accountId);
    if (!account) {
      await this.runInteractiveOAuth('standard', accountId);
      return;
    }

    const preferredChannel = resolvePreferredOAuthChannel(account);
    if (!account.validation_blocked && !account.banned) {
      await this.runInteractiveOAuth(preferredChannel, account.id);
      return;
    }

    if (this.verifyInFlight.has(account.id)) {
      return;
    }
    this.verifyInFlight.add(account.id);

    try {
      let refreshItem: {
        ok: boolean;
        error?: string;
        validation_url?: string;
        appeal_url?: string;
      } | undefined;

      await vscode.window.withProgress(
        {
          location: vscode.ProgressLocation.Notification,
          title: `Checking Google account status for ${account.email}…`,
          cancellable: false,
        },
        async () => {
          try {
            const report = await this.runVaultMutation(() =>
              this.core.refreshQuotas(account.id),
            );
            refreshItem = report.results.find((r) => r.account_id === account.id);
          } catch (err) {
            this.logError(`Account status check failed for ${account.email}`, err);
          }
          if (!this.disposed) {
            await this.refreshState(false);
          }
        },
      );

      if (this.disposed) return;

      const updated = this.findAccount(account.id) ?? account;
      const isUnlocked =
        refreshItem?.ok === true ||
        (!updated.validation_blocked && !updated.banned && !updated.quota?.is_forbidden);

      if (isUnlocked) {
        this.clearPendingBrowserVerification(updated.id);
        this.showAccountVerifiedNotification(updated);
        return;
      }

      if (looksLikeOAuthTokenRefreshFailure(refreshItem?.error)) {
        this.clearPendingBrowserVerification(updated.id);
        await this.runInteractiveOAuth(preferredChannel, updated.id);
        return;
      }

      if (updated.banned) {
        const appealUrl =
          sanitizeGoogleActionUrl(refreshItem?.appeal_url) ??
          sanitizeGoogleActionUrl(updated.appeal_url) ??
          (refreshItem === undefined ? sanitizeGoogleActionUrl(account.appeal_url) : null);

        this.markPendingBrowserVerification(updated.id);

        if (appealUrl) {
          const safeHost = new URL(appealUrl).hostname;
          appendSafeLog(
            this.output,
            `[Verify] Opening Google appeal page (${safeHost}) for ${updated.email}`,
          );
          await openExternalUrl(appealUrl);
          void vscode.window
            .showWarningMessage(
              `Account ${updated.email} is suspended by Google. Complete review or appeal in your browser, then refresh.`,
              'Refresh Status',
              'Copy Appeal URL',
              'Re-authenticate (OAuth)',
            )
            .then(async (choice) => {
              if (this.disposed) return;
              if (choice === 'Refresh Status') {
                await this.handleVerificationRefreshAction(updated.id);
              } else if (choice === 'Copy Appeal URL') {
                await writeClipboardText(appealUrl);
                void vscode.window.showInformationMessage('Appeal URL copied to clipboard.');
              } else if (choice === 'Re-authenticate (OAuth)') {
                await this.runInteractiveOAuth(preferredChannel, updated.id);
              }
            });
          return;
        }

        void vscode.window
          .showWarningMessage(
            `Account ${updated.email} is suspended by Google (ToS violation or account disabled).`,
            'Refresh Status',
            'Re-authenticate (OAuth)',
          )
          .then(async (choice) => {
            if (this.disposed) return;
            if (choice === 'Refresh Status') {
              await this.handleVerificationRefreshAction(updated.id);
            } else if (choice === 'Re-authenticate (OAuth)') {
              await this.runInteractiveOAuth(preferredChannel, updated.id);
            }
          });
        return;
      }

      if (updated.validation_blocked) {
        const validationUrl =
          sanitizeGoogleActionUrl(refreshItem?.validation_url) ??
          sanitizeGoogleActionUrl(updated.validation_url) ??
          (refreshItem === undefined ? sanitizeGoogleActionUrl(account.validation_url) : null);

        this.markPendingBrowserVerification(updated.id);

        if (validationUrl) {
          const safeHost = new URL(validationUrl).hostname;
          appendSafeLog(
            this.output,
            `[Verify] Opening Google verification page (${safeHost}) for ${updated.email}`,
          );
          await openExternalUrl(validationUrl);
          void vscode.window
            .showInformationMessage(
              `Google requires account verification for ${updated.email}. Complete verification in your browser (signed into ${updated.email}), then click Refresh Status.`,
              'Refresh Status',
              'Copy Verification URL',
              'Re-authenticate (OAuth)',
            )
            .then(async (choice) => {
              if (this.disposed) return;
              if (choice === 'Refresh Status') {
                await this.handleVerificationRefreshAction(updated.id);
              } else if (choice === 'Copy Verification URL') {
                await writeClipboardText(validationUrl);
                void vscode.window.showInformationMessage(
                  'Verification URL copied to clipboard.',
                );
              } else if (choice === 'Re-authenticate (OAuth)') {
                await this.runInteractiveOAuth(preferredChannel, updated.id);
              }
            });
          return;
        }

        void vscode.window
          .showWarningMessage(
            `Google requires account verification for ${updated.email}, but did not provide a direct verification link. Check your Google Account security alerts, then refresh.`,
            'Refresh Status',
            'Re-authenticate (OAuth)',
          )
          .then(async (choice) => {
            if (this.disposed) return;
            if (choice === 'Refresh Status') {
              await this.handleVerificationRefreshAction(updated.id);
            } else if (choice === 'Re-authenticate (OAuth)') {
              await this.runInteractiveOAuth(preferredChannel, updated.id);
            }
          });
        return;
      }

      await this.runInteractiveOAuth(preferredChannel, updated.id);
    } finally {
      this.verifyInFlight.delete(account.id);
    }
  }

  public handleWindowStateChange(state: { focused: boolean }): void {
    if (this.disposed) return;
    if (this.focusVerifyDebounceTimer) {
      clearTimeout(this.focusVerifyDebounceTimer);
      this.focusVerifyDebounceTimer = undefined;
    }
    if (!state.focused) {
      if (this.focusVerifyFollowupTimer) {
        clearTimeout(this.focusVerifyFollowupTimer);
        this.focusVerifyFollowupTimer = undefined;
      }
      this.focusVerifyPendingFollowup = false;
      return;
    }
    if (this.pendingBrowserVerifyAt.size === 0) {
      return;
    }
    // Brief debounce ensures clicking `[Verify]` directly inside an unfocused IDE window
    // sets `verifyInFlight` before the focus-return background check starts.
    this.focusVerifyDebounceTimer = setTimeout(() => {
      this.focusVerifyDebounceTimer = undefined;
      if (this.disposed) return;
      void this.recheckPendingVerificationsOnFocus(true);
    }, FOCUS_VERIFY_DEBOUNCE_MS);
  }

  private markPendingBrowserVerification(accountId: string): void {
    if (this.disposed || !accountId) return;
    this.lastVerifiedToastAt.delete(accountId);
    this.pendingBrowserVerifyAt.set(accountId, Date.now());
    this.postVerifyWatchStep = 0;
    this.schedulePostVerifyBackgroundWatch();
  }

  private clearPendingBrowserVerification(accountId: string): void {
    if (accountId) {
      this.pendingBrowserVerifyAt.delete(accountId);
    }
    if (this.pendingBrowserVerifyAt.size === 0) {
      if (this.focusVerifyDebounceTimer) {
        clearTimeout(this.focusVerifyDebounceTimer);
        this.focusVerifyDebounceTimer = undefined;
      }
      if (this.focusVerifyFollowupTimer) {
        clearTimeout(this.focusVerifyFollowupTimer);
        this.focusVerifyFollowupTimer = undefined;
      }
      if (this.postVerifyWatchTimer) {
        clearTimeout(this.postVerifyWatchTimer);
        this.postVerifyWatchTimer = undefined;
      }
      this.postVerifyWatchStep = 0;
      this.focusVerifyPendingFollowup = false;
      this.focusVerifyQueuedAfterInFlight = false;
    }
  }

  private pruneResolvedPendingVerifications(list: ListResponse): void {
    if (this.pendingBrowserVerifyAt.size === 0) return;
    const now = Date.now();
    for (const [id, startedAt] of this.pendingBrowserVerifyAt) {
      if (this.verifyInFlight.has(id)) {
        continue;
      }
      if (now - startedAt > PENDING_BROWSER_VERIFY_TTL_MS) {
        this.pendingBrowserVerifyAt.delete(id);
        continue;
      }
      const acc = list.accounts.find((a) => a.id === id);
      if (!acc || (!acc.validation_blocked && !acc.banned && !acc.quota?.is_forbidden)) {
        this.pendingBrowserVerifyAt.delete(id);
      }
    }
    if (this.pendingBrowserVerifyAt.size === 0) {
      this.clearPendingBrowserVerification('');
    }
  }

  private showAccountVerifiedNotification(account: AccountView): void {
    if (this.disposed) return;
    const now = Date.now();
    const prevAt = this.lastVerifiedToastAt.get(account.id);
    if (prevAt !== undefined && now - prevAt < VERIFIED_TOAST_DEDUP_MS) {
      return;
    }
    this.lastVerifiedToastAt.set(account.id, now);
    if (this.isAccountActive(account)) {
      void vscode.window.showInformationMessage(
        `Account verified: ${account.email} is now active.`,
      );
      return;
    }
    const switchAction = 'Switch to Account';
    void Promise.resolve(
      vscode.window.showInformationMessage(
        `Account verified: ${account.email} is ready on Standby.`,
        switchAction,
      ),
    ).then(async (choice) => {
      if (this.disposed || this.isBusy) return;
      if (choice === switchAction) {
        const liveTarget = this.findAccount(account.id);
        if (liveTarget) {
          await this.runSwitch(liveTarget, false);
        }
      }
    });
  }

  private async handleVerificationRefreshAction(accountId: string): Promise<void> {
    if (this.disposed || this.verifyInFlight.has(accountId)) {
      return;
    }
    const wasPending = this.pendingBrowserVerifyAt.has(accountId);
    this.verifyInFlight.add(accountId);
    try {
      let refreshOk = false;
      try {
        const report = await this.runVaultMutation(
          () => this.core.refreshQuotas(accountId),
          { bumpEpoch: false },
        );
        const item = report.results.find((r) => r.account_id === accountId);
        refreshOk = item?.ok === true;
      } catch (err) {
        this.logError('Verification status refresh failed', err);
      }
      if (this.disposed) return;
      await this.refreshState(false);
      if (this.disposed) return;
      const refreshed = this.findAccount(accountId);
      if (!refreshed) {
        this.clearPendingBrowserVerification(accountId);
        return;
      }
      const isUnlocked =
        refreshOk ||
        (!refreshed.validation_blocked &&
          !refreshed.banned &&
          !refreshed.quota?.is_forbidden);
      if (isUnlocked) {
        const claimed = this.pendingBrowserVerifyAt.delete(refreshed.id);
        this.clearPendingBrowserVerification(refreshed.id);
        if (!wasPending || claimed) {
          this.showAccountVerifiedNotification(refreshed);
        }
      }
    } finally {
      this.verifyInFlight.delete(accountId);
    }
  }

  private scheduleFocusVerifyFollowup(carryFollowup = false): void {
    if (carryFollowup) {
      this.focusVerifyPendingFollowup = true;
    }
    if (
      this.disposed ||
      this.pendingBrowserVerifyAt.size === 0 ||
      this.focusVerifyFollowupTimer
    ) {
      return;
    }
    const delayMs = process.env.AG_SWITCHER_SANDBOX_ROOT?.trim()
      ? FOCUS_VERIFY_FOLLOWUP_SANDBOX_MS
      : FOCUS_VERIFY_FOLLOWUP_PROD_MS;
    this.focusVerifyFollowupTimer = setTimeout(() => {
      this.focusVerifyFollowupTimer = undefined;
      if (this.disposed) return;
      const nextAllowFollowup = this.focusVerifyPendingFollowup;
      this.focusVerifyPendingFollowup = false;
      void this.recheckPendingVerificationsOnFocus(nextAllowFollowup);
    }, delayMs);
  }

  private schedulePostVerifyBackgroundWatch(): void {
    if (this.disposed || this.pendingBrowserVerifyAt.size === 0) {
      return;
    }
    if (this.postVerifyWatchStep >= POST_VERIFY_BACKGROUND_POLL_DELAYS_MS.length) {
      return;
    }
    if (this.postVerifyWatchTimer) {
      clearTimeout(this.postVerifyWatchTimer);
      this.postVerifyWatchTimer = undefined;
    }
    const delayMs = POST_VERIFY_BACKGROUND_POLL_DELAYS_MS[this.postVerifyWatchStep++];
    this.postVerifyWatchTimer = setTimeout(() => {
      this.postVerifyWatchTimer = undefined;
      if (this.disposed || this.pendingBrowserVerifyAt.size === 0) return;
      void this.recheckPendingVerificationsOnFocus(false).finally(() => {
        if (!this.disposed && this.pendingBrowserVerifyAt.size > 0) {
          this.schedulePostVerifyBackgroundWatch();
        }
      });
    }, delayMs);
  }

  private async recheckPendingVerificationsOnFocus(
    allowFollowup: boolean,
    bypassThrottle = false,
  ): Promise<void> {
    if (this.disposed || this.pendingBrowserVerifyAt.size === 0) return;

    if (this.focusVerifyInFlight) {
      if (allowFollowup) {
        this.focusVerifyPendingFollowup = true;
      }
      this.focusVerifyQueuedAfterInFlight = true;
      return;
    }

    if (this.isBusy) {
      this.scheduleFocusVerifyFollowup(allowFollowup);
      return;
    }

    const now = Date.now();
    const candidateIds: string[] = [];
    for (const [id, startedAt] of this.pendingBrowserVerifyAt) {
      if (this.verifyInFlight.has(id)) {
        continue;
      }
      if (now - startedAt > PENDING_BROWSER_VERIFY_TTL_MS) {
        this.pendingBrowserVerifyAt.delete(id);
        continue;
      }
      const acc = this.findAccount(id);
      if (!acc || (!acc.validation_blocked && !acc.banned && !acc.quota?.is_forbidden)) {
        this.pendingBrowserVerifyAt.delete(id);
        continue;
      }
      if (now - startedAt >= PENDING_VERIFY_MIN_AGE_FOR_FOCUS_MS) {
        candidateIds.push(id);
      }
    }

    if (this.pendingBrowserVerifyAt.size === 0) {
      this.clearPendingBrowserVerification('');
      return;
    }

    if (candidateIds.length === 0) {
      return;
    }

    if (
      !bypassThrottle &&
      allowFollowup &&
      now - this.lastFocusVerifyAt < FOCUS_VERIFY_THROTTLE_MS
    ) {
      this.scheduleFocusVerifyFollowup(false);
      return;
    }

    this.focusVerifyInFlight = true;
    this.lastFocusVerifyAt = now;
    try {
      const resultsById = new Map<string, { ok: boolean }>();
      for (const id of candidateIds) {
        if (this.disposed || this.isBusy || this.verifyInFlight.has(id)) continue;
        try {
          const report = await this.runVaultMutation(
            () => this.core.refreshQuotas(id),
            { bumpEpoch: false },
          );
          const item = report.results.find((r) => r.account_id === id);
          if (item) {
            resultsById.set(id, { ok: item.ok });
          }
        } catch (err) {
          this.logError('Window-focus verification check failed', err);
        }
      }

      if (this.disposed) return;

      const unlockedBeforeRefresh: string[] = [];
      for (const id of candidateIds) {
        if (resultsById.get(id)?.ok === true) {
          unlockedBeforeRefresh.push(id);
        }
      }

      await this.refreshState(false);
      if (this.disposed) return;

      for (const id of candidateIds) {
        if (this.verifyInFlight.has(id)) {
          continue;
        }
        const refreshed = this.findAccount(id);
        if (!refreshed) {
          this.clearPendingBrowserVerification(id);
          continue;
        }
        const unlocked =
          unlockedBeforeRefresh.includes(id) ||
          (!refreshed.validation_blocked &&
            !refreshed.banned &&
            !refreshed.quota?.is_forbidden);
        if (unlocked) {
          const claimed = this.pendingBrowserVerifyAt.delete(id);
          this.clearPendingBrowserVerification(id);
          if (claimed) {
            appendSafeLog(
              this.output,
              `[Verify] Account ${refreshed.email} verified automatically on window focus.`,
            );
            this.showAccountVerifiedNotification(refreshed);
          }
        }
      }

      if (
        allowFollowup &&
        !this.focusVerifyQueuedAfterInFlight &&
        !this.disposed &&
        this.pendingBrowserVerifyAt.size > 0
      ) {
        this.scheduleFocusVerifyFollowup(false);
      }
    } finally {
      this.focusVerifyInFlight = false;
      const replayNow = this.focusVerifyQueuedAfterInFlight;
      const carryFollowup = this.focusVerifyPendingFollowup;
      this.focusVerifyQueuedAfterInFlight = false;
      this.focusVerifyPendingFollowup = false;
      if (!this.disposed && this.pendingBrowserVerifyAt.size > 0) {
        if (replayNow) {
          void this.recheckPendingVerificationsOnFocus(carryFollowup, true);
        } else if (carryFollowup) {
          this.scheduleFocusVerifyFollowup(false);
        }
      }
    }
  }

  public async runInteractiveOAuth(
    channel: 'standard' | 'unified' | 'gcp',
    accountId?: string,
  ): Promise<void> {
    if (this.disposed) return;
    if (this.oauthInFlight) {
      void vscode.window.showInformationMessage('Google OAuth sign-in is already in progress…');
      return;
    }

    this.oauthInFlight = true;
    try {
      await vscode.window.withProgress(
        {
          location: vscode.ProgressLocation.Notification,
          title: `Antigravity OAuth (${channel}): Waiting for browser authorization…`,
          cancellable: true,
        },
        async (progress, token) => {
          let authUrlReceived = '';
          const handle = this.core.startOAuthLogin(channel, accountId, (evt) => {
            if (this.disposed) return;
            authUrlReceived = evt.auth_url;
            appendSafeLog(this.output, `[OAuth] Opening authorization URL (${evt.channel})…`);
            void openExternalUrl(evt.auth_url);
            progress.report({
              message: 'Browser opened. Complete sign-in, or use Paste URL if on Remote/SSH.',
            });

            void vscode.window
              .showInformationMessage(
                'Complete Google sign-in in your browser. Running over Remote/SSH?',
                'Copy Auth URL',
                'Paste Callback URL',
              )
              .then(async (choice) => {
                if (this.disposed) return;
                if (choice === 'Copy Auth URL' && authUrlReceived) {
                  await writeClipboardText(authUrlReceived);
                  void vscode.window.showInformationMessage('Authorization URL copied to clipboard.');
                } else if (choice === 'Paste Callback URL') {
                  const raw = await vscode.window.showInputBox({
                    title: 'Paste OAuth Callback URL',
                    prompt:
                      'Paste the full http://127.0.0.1:.../oauth-callback?code=...&state=... URL from your browser',
                    ignoreFocusOut: true,
                  });
                  if (raw?.trim()) {
                    handle.submitManualInput(raw.trim());
                  }
                }
              });
          });

          const cancelSub = token.onCancellationRequested(() => handle.cancel());

          try {
            const res = await this.runVaultMutation(() => handle.promise);
            if (this.disposed) return;
            void vscode.window.showInformationMessage(
              `${res.created ? 'Added' : 'Updated'} Antigravity account: ${res.account.email} (${res.account.channels.join('+')}).`,
            );
            await this.refreshState(true);
          } catch (err) {
            if (!token.isCancellationRequested && !this.disposed) {
              this.handleCommandError('OAuth login failed', err);
            }
          } finally {
            cancelSub.dispose();
          }
        },
      );
    } finally {
      this.oauthInFlight = false;
    }
  }

  public openActivityExplorer(): void {
    this.explorer.show(this.buildSnapshot());
    if (!this.lastActivity) {
      void this.refreshActivity(this.currentActivityRange, false);
    }
  }

  public async exportActivity(format: 'csv' | 'json'): Promise<void> {
    if (this.disposed) return;
    const activity =
      this.lastActivity ?? this.activityService.getCachedSummary(this.currentActivityRange, false);
    if (!activity || (activity.totalTokens === 0 && activity.apiTurns === 0)) {
      void vscode.window.showInformationMessage(
        'No activity data available to export for the selected time range.',
      );
      return;
    }

    const defaultDir = this.config.getWorkspaceDir() || os.homedir();
    const defaultName = `antigravity-activity-${activity.range}.${format}`;
    const target = await vscode.window.showSaveDialog({
      defaultUri: vscode.Uri.file(path.join(defaultDir, defaultName)),
      filters: format === 'csv' ? { CSV: ['csv'] } : { JSON: ['json'] },
    });
    if (!target || this.disposed) return;

    const content =
      format === 'csv' ? buildActivityExportCsv(activity) : buildActivityExportJson(activity);
    const outPath = target.fsPath;
    const tmpPath = `${outPath}.tmp.${process.pid}.${Date.now()}.${++exportWriteSeq}`;
    try {
      await fs.mkdir(path.dirname(outPath), { recursive: true });
      await fs.writeFile(tmpPath, content, 'utf8');
      await fs.rename(tmpPath, outPath);
      appendSafeLog(
        this.output,
        `[Activity] Exported ${format.toUpperCase()} (${activity.range}) to ${outPath}`,
      );
      void vscode.window.showInformationMessage(
        `Exported Activity & Cost report (${format.toUpperCase()}) to ${outPath}.`,
      );
    } catch (err) {
      await fs.unlink(tmpPath).catch(() => undefined);
      this.handleCommandError(`Export activity (${format.toUpperCase()}) failed`, err);
    }
  }

  public maybePromptWindowReloadAfterUpgrade(list: ListResponse | null): void {
    if (this.reloadPromptShown || this.sidebar.hasResolved || !list || list.accounts.length === 0) {
      return;
    }
    this.reloadPromptShown = true;
    void vscode.window
      .showInformationMessage(
        'AG Account Switcher upgraded its sidebar view. Reload the window once to display your accounts.',
        'Reload Window',
      )
      .then((choice) => {
        if (choice === 'Reload Window') {
          void vscode.commands.executeCommand('workbench.action.reloadWindow');
        }
      });
  }

  public handleConfigurationChange(e: vscode.ConfigurationChangeEvent): void {
    if (e.affectsConfiguration('antigravitySwitcher.pollIntervalSeconds')) {
      this.schedulePolling();
      this.pushSnapshots();
    }
    if (
      e.affectsConfiguration('antigravitySwitcher.quotaAlertThreshold') ||
      e.affectsConfiguration('antigravitySwitcher.autoSwitchEnabled') ||
      e.affectsConfiguration('antigravitySwitcher.autoSwitchPool')
    ) {
      const autoCfg = this.config.getAutoSwitchConfig();
      this.statusBar.setAutoSwitchConfig(autoCfg);
      this.pushSnapshots();
      if (this.lastList) {
        this.statusBar.update(
          this.lastList,
          this.config.getQuotaAlertThreshold(),
          this.preferredDisplayTarget,
        );
      }
      void this.evaluateImmediateAutoSwitchPolicy();
    }
    if (e.affectsConfiguration('antigravitySwitcher.statusBarPool')) {
      this.statusBar.setStatusBarPool(this.config.getStatusBarPool());
    }
    if (e.affectsConfiguration('antigravitySwitcher.accountLabels')) {
      this.pushSnapshots(true);
    }
    if (e.affectsConfiguration('antigravitySwitcher.modelPricing')) {
      this.activityService.updateUserPricing(this.config.getModelPricing());
      if (this.lastActivity) {
        this.lastActivity = this.activityService.getCachedSummary(this.currentActivityRange, false);
      }
      this.pushSnapshots();
    }
    if (e.affectsConfiguration('antigravitySwitcher.liveExternalSync')) {
      this.externalWatcher.triggerImmediateCheck(false);
    }
    if (
      e.affectsConfiguration('antigravitySwitcher.cliAutoEnableSharedServer') &&
      this.config.getCliAutoEnableSharedServer()
    ) {
      void this.core.ping(true).catch(() => undefined);
    }
    if (e.affectsConfiguration('antigravitySwitcher.diagnosticMode')) {
      resetDiagCache();
    }
  }

  public async initializeRuntime(): Promise<void> {
    if (this.disposed) return;
    try {
      const ping = await this.core.ping(this.config.getCliAutoEnableSharedServer());
      if (this.disposed) return;
      appendSafeLog(
        this.output,
        `[Core] Ready: v${ping.version} (${ping.os}/${ping.arch}) | vault: ${ping.vault_dir} | accounts: ${ping.account_count}`,
      );

      const cachedList = await this.refreshState(false);
      if (this.disposed) return;
      this.externalWatcher.start(cachedList?.clients);
      this.schedulePolling();

      if (this.config.isAutoCaptureOnStartupEnabled()) {
        try {
          const cap = await this.runVaultMutation(() => this.core.captureCurrent(true));
          if (this.disposed) return;
          if (cap.captured.length > 0) {
            appendSafeLog(
              this.output,
              `[AutoCapture] Captured ${cap.captured.length} local credential(s) on startup.`,
            );
            await this.refreshState(false);
          }
        } catch (capErr) {
          this.logError('Startup auto-capture skipped', capErr);
        }
      }

      if (this.disposed) return;
      await this.refreshState(true, undefined, true);
      if (this.disposed) return;
      void this.refreshActivity(this.currentActivityRange, false);
    } catch (err) {
      this.logError('Core binary health check failed', err);
      this.lastErrorBanner = formatErrorBanner(err);
      this.sidebar.setError(this.lastErrorBanner);
    }
  }

  public logError(prefix: string, err: unknown): void {
    const raw = err instanceof CoreError ? `[${err.code}] ${err.message}` : errorMessage(err);
    appendSafeLog(this.output, `[Error] ${prefix}: ${raw}`);
  }

  public handleCommandError(prefix: string, err: unknown): void {
    this.logError(prefix, err);
    const msg = redactSecrets(errorMessage(err));
    void Promise.resolve(
      vscode.window.showErrorMessage(`${prefix}: ${msg}`, 'Copy Diagnostics', 'Show Output'),
    ).then((btn) => {
      if (btn === 'Copy Diagnostics') {
        void vscode.commands.executeCommand('antigravitySwitcher.copyDiagnostics');
      } else if (btn === 'Show Output') {
        this.output.show(true);
      }
    });
  }

  public async buildDiagnosticReport(extensionVersion = 'unknown'): Promise<string> {
    const [pingRes, listRes, hubRes] = await Promise.all([
      typeof this.core.ping === 'function'
        ? this.core.ping(false).catch(() => null)
        : Promise.resolve(null),
      this.lastList
        ? Promise.resolve(this.lastList)
        : typeof this.core.list === 'function'
          ? this.core.list().catch(() => null)
          : Promise.resolve(null),
      this.lastHubStatus
        ? Promise.resolve(this.lastHubStatus)
        : typeof this.core.hubStatus === 'function'
          ? this.core.hubStatus(this.config.getWorkspaceDir()).catch(() => null)
          : Promise.resolve(null),
    ]);

    const accounts = listRes?.accounts ?? [];
    const totalAccounts = accounts.length;
    const blockedAccounts = accounts.filter((a) =>
      Boolean(a.disabled || a.banned || a.validation_blocked || a.quota?.is_forbidden),
    ).length;
    const healthyAccounts = Math.max(0, totalAccounts - blockedAccounts);

    const clients = listRes?.clients;
    const runningClients: string[] = [];
    if (clients?.ide?.running) runningClients.push('ide');
    if (clients?.classic?.running) runningClients.push('desktop');
    if (clients?.agy?.running) runningClients.push('agy');

    const hubCount = hubRes?.hubs?.length ?? 0;
    const runningCascades = hubRes?.running_cascades?.length ?? 0;
    const autoCfg = this.config.getAutoSwitchConfig();
    const statusBarPool = this.config.getStatusBarPool();
    const pollSeconds = Math.round(this.config.getPollIntervalMs() / 1000);
    const syncWsl = this.config.getSyncWsl();
    const cliSharedServer = this.config.getCliAutoEnableSharedServer();
    const remoteName = vscode.env.remoteName || 'local';
    const hostVersion = typeof vscode.version === 'string' && vscode.version ? vscode.version : 'unknown';
    const coreSummary = pingRes
      ? `v${pingRes.version} (${pingRes.os}/${pingRes.arch})`
      : 'unavailable';

    const recentLogs = getRecentDiagnosticLogs(40);
    const logBlock =
      recentLogs.length > 0 ? recentLogs.join('\n') : '(no recent diagnostic log entries)';

    const rawReport = [
      '### AG Account Switcher — Redacted Diagnostic Report',
      '',
      '- **OS / Arch:** `' + `${process.platform} (${process.arch}) · ${os.release()}` + '`',
      '- **Host Editor:** `' + `${vscode.env.appName} ${hostVersion}` + '`',
      '- **Remote:** `' + remoteName + '`',
      '- **Extension / Core:** `' + `v${extensionVersion}` + '` / `' + coreSummary + '`',
      '- **Vault Accounts (anonymized):** `total=' +
        totalAccounts +
        ', healthy=' +
        healthyAccounts +
        ', blocked=' +
        blockedAccounts +
        '`',
      '- **Live Clients & Hubs:** `runningClients=' +
        runningClients.length +
        ' (' +
        (runningClients.length > 0 ? runningClients.join(', ') : 'none') +
        '), hubs=' +
        hubCount +
        ', runningCascades=' +
        runningCascades +
        '`',
      '- **Active Settings:** `' +
        `autoSwitchEnabled=${autoCfg.enabled}, autoSwitchPool=${autoCfg.pool}, statusBarPool=${statusBarPool}, quotaAlertThreshold=${autoCfg.threshold}, pollIntervalSeconds=${pollSeconds}, syncWsl=${syncWsl}, cliAutoEnableSharedServer=${cliSharedServer}` +
        '`',
      '',
      '#### Recent Logs (last ' + recentLogs.length + ' lines, redacted)',
      '```text',
      logBlock,
      '```',
    ].join('\n');

    const workspaceDirs = (vscode.workspace.workspaceFolders ?? [])
      .map((f) => f.uri.fsPath)
      .filter(Boolean);
    const primaryWs = this.config.getWorkspaceDir();
    if (primaryWs && !workspaceDirs.includes(primaryWs)) {
      workspaceDirs.push(primaryWs);
    }

    return redactDiagnosticReport(rawReport, { workspaceDirs });
  }

  private schedulePolling(): void {
    if (this.pollTimer) {
      clearTimeout(this.pollTimer);
      this.pollTimer = undefined;
    }
    if (this.disposed) return;
    const delayMs = computeJitteredPollDelayMs(this.config.getPollIntervalMs());
    this.pollTimer = setTimeout(() => {
      this.pollTimer = undefined;
      if (this.disposed) return;
      const runTick = async () => {
        if (!this.isBusy && !this.disposed) {
          await this.refreshState(true, undefined, true);
        }
      };
      void runTick().finally(() => {
        if (!this.disposed) {
          this.schedulePolling();
        }
      });
    }, delayMs);
  }

  private async evaluateImmediateAutoSwitchPolicy(): Promise<void> {
    if (this.disposed || this.isBusy) return;
    if (this.lastList) {
      await this.checkAutoSwitchAndAlert(this.lastList);
    }
    if (this.disposed || this.isBusy) return;
    if (!this.config.getAutoSwitchConfig().enabled) return;

    const active = this.lastList
      ? pickPrimaryActiveAccount(this.lastList, this.preferredDisplayTarget, this.lastLocalData)
      : undefined;
    const nowSec = Math.floor(Date.now() / 1_000);
    const quotaStaleOrMissing =
      !this.lastList || !active?.quota || nowSec - active.quota.last_updated > 30;
    if (quotaStaleOrMissing) {
      await this.refreshState(true);
    }
  }

  private async checkAutoSwitchAndAlert(state: ListResponse): Promise<void> {
    if (this.disposed || this.isBusy) return;
    if (this.autoCheckInFlight) {
      this.autoCheckPending = true;
      return;
    }
    const active = pickPrimaryActiveAccount(state, this.preferredDisplayTarget, this.lastLocalData);
    if (!active) return;

    this.autoCheckInFlight = true;
    this.autoCheckPending = false;
    try {
      const startEpoch = this.vaultMutationEpoch;
      const cfg = this.config.getAutoSwitchConfig();
      const liveActivePct = resolveLiveActivePoolPct(
        active,
        this.lastLocalData,
        this.lastLocalDataAt,
        cfg.pool,
      );

      let rec;
      try {
        rec = await this.core.recommendFallback({
          excludeId: active.id,
          pool: cfg.pool,
          threshold: cfg.threshold,
          minGain: 10,
          activePct: liveActivePct,
        });
      } catch {
        return;
      }

      if (this.disposed || this.isBusy) return;

      const latestCfg = this.config.getAutoSwitchConfig();
      if (
        this.vaultMutationEpoch !== startEpoch ||
        latestCfg.threshold !== cfg.threshold ||
        latestCfg.pool !== cfg.pool
      ) {
        this.autoCheckPending = true;
        return;
      }

      const activeUnhealthy = Boolean(
        active.disabled ||
          active.banned ||
          active.validation_blocked ||
          active.quota?.is_forbidden,
      );

      if (!activeUnhealthy && rec.active_pct != null && rec.active_pct > latestCfg.threshold) {
        const existingMutes = this.config.getMuteMap();
        if (active.id in existingMutes) {
          await this.config.saveMuteMap(withoutMutedAccount(existingMutes, active.id));
        }
        return;
      }

      if (!rec.should_switch || !rec.candidate_id || !rec.candidate_email) {
        return;
      }

      const liveList = this.lastList ?? state;
      const bestAlternative = liveList.accounts.find((a) => a.id === rec.candidate_id);
      if (!bestAlternative) return;

      if (latestCfg.enabled) {
        if (Date.now() - this.lastAutoSwitchAt < AUTO_SWITCH_COOLDOWN_MS) return;
        this.lastAutoSwitchAt = Date.now();
        appendSafeLog(this.output, `[AutoSwitch] ${rec.reason}`);
        await this.runSwitch(bestAlternative, true);
        return;
      }

      if (isLowQuotaAlertMuted(this.config.getMuteMap(), active)) return;
      if (Date.now() - this.lastLowQuotaPromptAt < LOW_QUOTA_ALERT_COOLDOWN_MS) return;
      this.lastLowQuotaPromptAt = Date.now();

      const actionLabel = `Switch to ${bestAlternative.email}`;
      const muteLabel = 'Mute';
      const promptMessage = activeUnhealthy
        ? active.banned
          ? `Antigravity account ${active.email} is suspended by Google. Switch to ${bestAlternative.email} (${rec.candidate_pct ?? 0}%)?`
          : active.validation_blocked
            ? `Antigravity account ${active.email} requires Google verification. Switch to ${bestAlternative.email} (${rec.candidate_pct ?? 0}%)?`
            : `Antigravity account ${active.email} requires re-authentication. Switch to ${bestAlternative.email} (${rec.candidate_pct ?? 0}%)?`
        : `Antigravity quota for ${active.email} is low (${rec.active_pct ?? 0}%). Switch to ${bestAlternative.email} (${rec.candidate_pct ?? 0}%)?`;
      void Promise.resolve(
        vscode.window.showWarningMessage(promptMessage, actionLabel, muteLabel),
      ).then(async (picked) => {
        if (this.disposed || this.isBusy) return;
        if (picked === actionLabel) {
          const liveTarget = this.findAccount(bestAlternative.id);
          if (!liveTarget) return;
          await this.runSwitch(liveTarget, false);
        } else if (picked === muteLabel) {
          await this.config.saveMuteMap(withMutedAccount(this.config.getMuteMap(), active));
          appendSafeLog(
            this.output,
            `[QuotaAlert] Muted low-quota prompt for ${active.email} until the next reset window.`,
          );
        }
      });
    } finally {
      this.autoCheckInFlight = false;
      if (this.autoCheckPending && !this.disposed && !this.isBusy && this.lastList) {
        this.autoCheckPending = false;
        void this.checkAutoSwitchAndAlert(this.lastList);
      }
    }
  }

  private async handleExternalSync(evt: ExternalSyncEvent): Promise<void> {
    if (this.disposed || this.isBusy) return;
    if (evt.changedTargets.includes('ide')) this.preferredDisplayTarget = 'ide';
    else if (evt.changedTargets.includes('agy')) this.preferredDisplayTarget = 'agy';
    else if (evt.changedTargets.includes('classic')) this.preferredDisplayTarget = 'classic';

    const listBeforeCapture = await this.refreshState(false);
    if (this.disposed || this.isBusy) return;

    if (evt.hasUncapturedActive && this.config.isAutoCaptureOnStartupEnabled()) {
      try {
        const cap = await this.runVaultMutation(() => this.core.captureCurrent(true));
        if (this.disposed || this.isBusy) return;
        if (cap.captured.length > 0) {
          const emails = [...new Set(cap.captured.map((c) => c.email))].join(', ');
          appendSafeLog(this.output, `[LiveSync] Auto-captured external account(s): ${emails}`);
          const uniqueIds = [...new Set(cap.captured.map((c) => c.account_id).filter(Boolean))];
          await this.refreshState(true, uniqueIds.length === 1 ? uniqueIds[0] : undefined);
          return;
        }
      } catch (err) {
        this.logError('Live external auto-capture failed', err);
      }
    }

    if (this.disposed || this.isBusy) return;

    if (listBeforeCapture && evt.changedTargets.length > 0) {
      const newlyActive = pickPrimaryActiveAccount(
        listBeforeCapture,
        this.preferredDisplayTarget,
        this.lastLocalData,
      );
      if (newlyActive) {
        const nowSec = Math.floor(Date.now() / 1000);
        const isStale = !newlyActive.quota || nowSec - newlyActive.quota.last_updated > 60;
        if (isStale) {
          await this.refreshState(true, newlyActive.id);
        }
      }
    }
  }

  private pickServerInfo(hs: HubStatusResponse | null): ServerInfo | null {
    if (!hs || hs.hubs.length === 0) return null;
    const wsDir = this.config.getWorkspaceDir();
    const wsNorm = normalizeWorkspacePath(wsDir);
    const matched =
      (wsNorm
        ? hs.hubs.find((h) => normalizeWorkspacePath(h.workspace_dir) === wsNorm) ??
          hs.hubs.find((h) => isWorkspacePathMatch(h.workspace_dir, wsDir))
        : undefined) ?? hs.hubs[0];
    return {
      port: matched.port,
      csrfToken: matched.csrf_token,
      protocol: matched.protocol,
      httpsPort: matched.https_port,
    };
  }

  public dispose(): void {
    this.disposed = true;
    this.verifyInFlight.clear();
    this.pendingBrowserVerifyAt.clear();
    this.lastVerifiedToastAt.clear();
    this.focusVerifyPendingFollowup = false;
    this.focusVerifyQueuedAfterInFlight = false;
    if (this.pollTimer) {
      clearTimeout(this.pollTimer);
      this.pollTimer = undefined;
    }
    if (this.reconnectVerifyTimer) {
      clearTimeout(this.reconnectVerifyTimer);
      this.reconnectVerifyTimer = undefined;
    }
    if (this.focusVerifyDebounceTimer) {
      clearTimeout(this.focusVerifyDebounceTimer);
      this.focusVerifyDebounceTimer = undefined;
    }
    if (this.focusVerifyFollowupTimer) {
      clearTimeout(this.focusVerifyFollowupTimer);
      this.focusVerifyFollowupTimer = undefined;
    }
    if (this.postVerifyWatchTimer) {
      clearTimeout(this.postVerifyWatchTimer);
      this.postVerifyWatchTimer = undefined;
    }
    this.externalWatcher.dispose();
  }
}

function formatErrorBanner(err: unknown): string {
  if (err instanceof CoreError) {
    if (err.code === 'CORE_BINARY_MISSING') {
      return 'Core helper binary missing. Reinstall the platform VSIX or build ag-switcher-core.';
    }
    return redactSecrets(`${err.code}: ${err.message}`);
  }
  return redactSecrets(errorMessage(err));
}

export function sanitizeGoogleActionUrl(raw?: string | null): string | null {
  if (!raw || typeof raw !== 'string') return null;
  const trimmed = raw.trim();
  if (!trimmed || trimmed.length > 4096 || /[\s\u0000-\u001f\u007f]/.test(trimmed)) {
    return null;
  }
  try {
    const parsed = new URL(trimmed);
    if (parsed.protocol !== 'https:') return null;
    if (parsed.username !== '' || parsed.password !== '' || parsed.port !== '') return null;
    const host = parsed.hostname.toLowerCase();
    if (!host || host.startsWith('.') || host.includes('..')) return null;
    if (host !== 'google.com' && !host.endsWith('.google.com')) return null;
    return parsed.toString();
  } catch {
    return null;
  }
}

export function resolvePreferredOAuthChannel(
  account?: Pick<AccountView, 'channels'>,
): 'standard' | 'unified' | 'gcp' {
  const normalized = (account?.channels ?? []).map((ch) => ch.toLowerCase());
  if (normalized.includes('standard')) return 'standard';
  if (normalized.includes('unified')) return 'unified';
  if (normalized.includes('gcp')) return 'gcp';
  return 'standard';
}

export function normalizeWorkspacePath(raw?: string | null): string {
  if (!raw) return '';
  let norm = raw.trim().replace(/\\/g, '/').toLowerCase();
  while (norm.length > 1 && norm.endsWith('/') && !/^[a-z]:\/$/.test(norm)) {
    norm = norm.slice(0, -1);
  }
  return norm;
}

export function isWorkspacePathMatch(aRaw?: string | null, bRaw?: string | null): boolean {
  const a = normalizeWorkspacePath(aRaw);
  const b = normalizeWorkspacePath(bRaw);
  if (!a || !b) return false;
  if (a === b) return true;
  const aPrefix = a.endsWith('/') ? a : `${a}/`;
  const bPrefix = b.endsWith('/') ? b : `${b}/`;
  return a.startsWith(bPrefix) || b.startsWith(aPrefix);
}

export function looksLikeOAuthTokenRefreshFailure(errorText?: string | null): boolean {
  if (!errorText) return false;
  if (isTerminalOAuthRefreshReason(errorText)) return true;
  const lower = errorText.toLowerCase();
  return (
    lower.includes('token refresh failed') ||
    lower.includes('http 400') ||
    lower.includes('http 401')
  );
}
