import * as vscode from 'vscode';
import { AUTO_SWITCH_COOLDOWN_MS, LOW_QUOTA_ALERT_COOLDOWN_MS } from '../constants';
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
  ThreadProtectionMode,
} from '../core/types';
import { buildAccountCardsFromRust } from '../services/accountCardBuilder';
import { ActivityService } from '../services/activityService';
import { errorMessage } from '../shared/helpers';
import {
  isLowQuotaAlertMuted,
  withMutedAccount,
  withoutMutedAccount,
} from '../ui/alerts';
import { ActivityExplorerPanel } from '../ui/activityExplorerPanel';
import { SidebarProvider } from '../ui/sidebarProvider';
import { pickPrimaryActiveAccount, SwitcherStatusBar } from '../ui/statusBar';
import { appendSafeLog } from '../utils/logger';
import { redactSecrets } from '../utils/redact';
import { ConfigStore } from './configStore';
import { DeferredSwitchController, type SwitchTarget } from './deferredSwitchController';
import {
  promptRestartConfirmation,
  RelaunchInterruptGuard,
} from './relaunchInterruptGuard';

export function detectCurrentHostTarget(
  appName = vscode.env.appName,
  execPath = process.execPath,
): 'ide' | 'classic' {
  const lowerApp = (appName ?? '').toLowerCase();
  const normExec = (execPath ?? '').replace(/\\/g, '/').toLowerCase();
  const isAntigravityIde =
    lowerApp.includes('antigravity ide') ||
    lowerApp.includes('antigravity-ide') ||
    normExec.includes('antigravity ide') ||
    normExec.includes('antigravity-ide') ||
    normExec.includes('antigravity_ide');
  if (isAntigravityIde) {
    return 'ide';
  }
  const isClassicDesktop =
    lowerApp.includes('antigravity') ||
    normExec.endsWith('/antigravity.exe') ||
    normExec.includes('/antigravity.app/') ||
    normExec.endsWith('/programs/antigravity/antigravity');
  return isClassicDesktop ? 'classic' : 'ide';
}

export function doesTargetIncludeCurrentHost(
  target: SwitchTarget,
  appName = vscode.env.appName,
  execPath = process.execPath,
): boolean {
  if (target === 'all') {
    return true;
  }
  if (target === 'agy') {
    return false;
  }
  return target === detectCurrentHostTarget(appName, execPath);
}

export class SwitcherController implements vscode.Disposable {
  private readonly deferred: DeferredSwitchController;
  private readonly externalWatcher: ExternalSyncWatcher;
  private readonly interruptGuard: RelaunchInterruptGuard;

  private pollTimer: NodeJS.Timeout | undefined;
  private quitFallbackTimer: NodeJS.Timeout | undefined;
  private refreshInFlight: Promise<ListResponse | null> | null = null;
  private activityInFlight: Promise<void> | null = null;
  private isBusy = false;
  private vaultMutationEpoch = 0;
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
    this.statusBar.setCleanRestartOnSwitch(this.config.isCleanRestartOnSwitchEnabled());

    this.deferred = new DeferredSwitchController(core, output, {
      getWorkspaceDir: () => this.config.getWorkspaceDir(),
      isBusy: () => this.isBusy,
      onHubStatus: (hs) => {
        this.lastHubStatus = hs;
        this.lastServerInfo = this.pickServerInfo(hs);
      },
      onStateChanged: (deferredState) => {
        this.statusBar.setDeferredSwitch(deferredState);
        this.pushSnapshots(true);
      },
      onReadyToComplete: async (accountId, target, isAuto) => {
        const acc = this.findAccount(accountId);
        if (acc) {
          appendSafeLog(
            this.output,
            `[ZeroInterrupt] Active chat thread finished -> completing queued switch to ${acc.email}.`,
          );
          await this.runSwitch(acc, target, isAuto, 'safe');
        }
      },
    });

    this.externalWatcher = new ExternalSyncWatcher(
      core,
      output,
      () => this.config.isLiveExternalSyncEnabled(),
      (evt) => this.handleExternalSync(evt),
      (nonce) => this.handlePeerRelaunchQuit(nonce),
    );
    this.interruptGuard = new RelaunchInterruptGuard(core);
  }

  public getLastList(): ListResponse | null {
    return this.lastList;
  }

  public findAccount(accountId: string | undefined): AccountView | undefined {
    if (!accountId) return undefined;
    return this.lastList?.accounts.find((a) => a.id === accountId);
  }

  public getActiveAccount(): AccountView | undefined {
    if (!this.lastList) return undefined;
    return pickPrimaryActiveAccount(this.lastList, this.preferredDisplayTarget, this.lastLocalData);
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
      deferredAccountId: this.deferred.getState()?.accountId ?? null,
    });
    return {
      accountCards,
      autoSwitch: this.config.getAutoSwitchConfig(),
      cleanRestartOnSwitch: this.config.isCleanRestartOnSwitchEnabled(),
      deferredSwitch: this.deferred.getState(),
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

  public async refreshState(
    fetchFreshQuota = false,
    quotaAccountId?: string,
  ): Promise<ListResponse | null> {
    if (!fetchFreshQuota && this.refreshInFlight) {
      return this.refreshInFlight;
    }

    const work = this.executeRefreshState(fetchFreshQuota, quotaAccountId);
    if (!fetchFreshQuota) {
      this.refreshInFlight = work;
    }
    try {
      return await work;
    } finally {
      if (this.refreshInFlight === work) {
        this.refreshInFlight = null;
      }
    }
  }

  private async executeRefreshState(
    fetchFreshQuota: boolean,
    quotaAccountId?: string,
  ): Promise<ListResponse | null> {
    const startEpoch = this.vaultMutationEpoch;
    const threshold = this.config.getQuotaAlertThreshold();

    if (fetchFreshQuota) {
      this.externalWatcher.suppressVaultEvents(2_000);
      try {
        const report = await this.core.refreshQuotas(quotaAccountId);
        this.externalWatcher.suppressVaultEvents(1_500);
        const okCount = report.results.filter((r) => r.ok).length;
        appendSafeLog(this.output, `[Quota] Refreshed ${okCount}/${report.results.length} account(s).`);
      } catch (quotaErr) {
        this.logError('Quota refresh failed; displaying cached vault state', quotaErr);
      }
    }

    try {
      const [list, hubStatus] = await Promise.all([
        this.core.list(),
        this.core.hubStatus(this.config.getWorkspaceDir()).catch(() => null),
      ]);

      if (this.vaultMutationEpoch !== startEpoch) {
        return this.lastList;
      }

      this.lastList = list;
      this.lastErrorBanner = null;
      this.lastUpdatedMs = Date.now();
      if (hubStatus) {
        this.lastHubStatus = hubStatus;
        this.lastServerInfo = this.pickServerInfo(hubStatus);
        if (hubStatus.primary_user_status) {
          this.lastLocalData = hubStatus.primary_user_status;
          this.lastLocalDataAt = Date.now();
          this.statusBar.setLocalData(this.lastLocalData);
        }
      }

      this.externalWatcher.syncBaseline(list.clients);
      this.statusBar.update(list, threshold, this.preferredDisplayTarget);
      this.pushSnapshots();
      void this.checkAutoSwitchAndAlert(list);
      return list;
    } catch (err) {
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
    target: SwitchTarget = 'all',
    isAuto = false,
    strategyOverride?: ThreadProtectionMode,
  ): Promise<void> {
    if (this.isBusy) {
      if (!isAuto) {
        void vscode.window.showInformationMessage('An account switch is already in progress…');
      }
      return;
    }

    const targetIncludesCurrentHost = doesTargetIncludeCurrentHost(target);
    let useCleanRestart =
      !isAuto &&
      !strategyOverride &&
      targetIncludesCurrentHost &&
      this.config.isCleanRestartOnSwitchEnabled();

    const strategy =
      strategyOverride ?? (isAuto ? this.config.getAutoSwitchConfig().threadMode : 'force');
    this.isBusy = true;

    let quitArmed = false;
    let switchCommitted = false;

    try {
      if (useCleanRestart) {
        const interruptReport = await this.interruptGuard.inspectBeforeRestart(target);
        if (interruptReport.items.length > 0) {
          const decision = await promptRestartConfirmation(account.email, interruptReport);
          if (decision === 'cancel') {
            return;
          }
          if (decision === 'in_place') {
            useCleanRestart = false;
          }
        }
      }

      switchCommitted = true;
      this.switchingAccountId = account.id;
      this.pendingSwitchEmail = account.email;
      this.externalWatcher.setPaused(true);
      this.preferredDisplayTarget = target !== 'all' ? target : undefined;

      this.statusBar.setLoading(useCleanRestart ? 'Restarting IDE…' : 'Switching…');
      this.pushSnapshots();

      if (useCleanRestart) {
        const prep = await this.core.prepareRelaunch(
          account.id,
          process.pid,
          target,
          this.config.isSyncWslEnabled(),
        );
        if (this.deferred.getState()?.accountId === account.id) {
          this.deferred.clear();
        }
        appendSafeLog(
          this.output,
          `[Switch] Armed clean IDE restart -> ${prep.email} (host=${prep.host_kind} pid=${prep.host_root_pid} peers=${prep.peer_host_count ?? 0})`,
        );
        quitArmed = true;
        await vscode.commands.executeCommand('workbench.action.quit');
        return;
      }

      const result = await this.core.switchAccount(
        account.id,
        target,
        this.config.isSyncWslEnabled(),
        isAuto,
        strategy,
      );
      if (isAuto) {
        this.lastAutoSwitchAt = Date.now();
      }

      const summary = result.outcomes.map((o) => `${o.target}: ${o.mode}`).join(', ');
      appendSafeLog(
        this.output,
        `[Switch] ${result.deferred ? 'Deferred' : 'Switched'} -> ${result.email} (${summary})`,
      );

      if (result.deferred) {
        this.deferred.queue(account, target, isAuto, result.active_cascades ?? []);
        void vscode.window
          .showInformationMessage(
            `Active chat thread protected — switch to ${result.email} will complete automatically once idle.`,
            'Switch Now',
            'Cancel',
          )
          .then((btn) => {
            if (btn === 'Switch Now') {
              this.deferred.clear();
              void this.runSwitch(account, target, false, 'force');
            } else if (btn === 'Cancel') {
              this.deferred.clear();
            }
          });
      } else {
        if (this.deferred.getState()?.accountId === account.id) {
          this.deferred.clear();
        }
        void vscode.window
          .showInformationMessage(
            `Switched Antigravity account to ${result.email} (${summary}).`,
            'Show Output',
          )
          .then((btn) => {
            if (btn === 'Show Output') this.output.show(true);
          });
      }
    } catch (err) {
      if (isAuto) {
        this.logError(`Auto-switch skipped for ${account.email}`, err);
      } else {
        this.handleCommandError(`Switch failed for ${account.email}`, err);
      }
    } finally {
      if (quitArmed) {
        if (this.quitFallbackTimer) {
          clearTimeout(this.quitFallbackTimer);
        }
        this.quitFallbackTimer = setTimeout(() => {
          this.quitFallbackTimer = undefined;
          this.isBusy = false;
          this.switchingAccountId = null;
          this.pendingSwitchEmail = '';
          this.externalWatcher.setPaused(false);
          void this.refreshState(false);
        }, 3_000);
      } else {
        this.isBusy = false;
        this.switchingAccountId = null;
        this.pendingSwitchEmail = '';
        if (switchCommitted) {
          await this.refreshState(false);
        }
        this.externalWatcher.setPaused(false);
      }
    }
  }

  public async forceDeferredSwitch(): Promise<void> {
    const queued = this.deferred.getState();
    if (!queued) return;
    const acc = this.findAccount(queued.accountId);
    const tgt = this.deferred.getTarget();
    this.deferred.clear();
    if (acc) {
      await this.runSwitch(acc, tgt, false, 'force');
    }
  }

  public cancelDeferredSwitch(): void {
    this.deferred.clear();
  }

  private async handlePeerRelaunchQuit(nonce: string): Promise<void> {
    if (this.isBusy) {
      return;
    }
    this.isBusy = true;
    this.externalWatcher.setPaused(true);
    this.statusBar.setLoading('Restarting IDE…');
    this.pushSnapshots();
    appendSafeLog(
      this.output,
      `[Switch] Coordinated multi-IDE clean restart received (nonce=${nonce.slice(0, 8)}) — quitting cleanly via workbench.action.quit`,
    );
    try {
      await vscode.commands.executeCommand('workbench.action.quit');
    } finally {
      if (this.quitFallbackTimer) {
        clearTimeout(this.quitFallbackTimer);
      }
      this.quitFallbackTimer = setTimeout(() => {
        this.quitFallbackTimer = undefined;
        this.isBusy = false;
        this.externalWatcher.setPaused(false);
      }, 3_000);
    }
  }

  public async removeAccount(account: AccountView): Promise<void> {
    this.externalWatcher.setPaused(true);
    this.vaultMutationEpoch++;
    try {
      await this.core.removeAccount(account.id);
      await this.config.saveMuteMap(withoutMutedAccount(this.config.getMuteMap(), account.id));
      if (this.deferred.getState()?.accountId === account.id) {
        this.deferred.clear();
      }
      const refreshed = await this.refreshState(false);
      if (refreshed) {
        this.externalWatcher.syncBaseline(refreshed.clients);
      }
    } catch (err) {
      this.handleCommandError('Remove account failed', err);
    } finally {
      this.externalWatcher.setPaused(false);
    }
  }

  public async updateAutoSwitch(patch: Partial<AutoSwitchConfigView>): Promise<void> {
    await this.config.updateAutoSwitchConfig(patch);
    const updatedCfg = this.config.getAutoSwitchConfig();
    this.statusBar.setAutoSwitchConfig(updatedCfg);
    this.pushSnapshots();
    if (this.lastList) {
      void this.checkAutoSwitchAndAlert(this.lastList);
    }
  }

  public async toggleCleanRestart(): Promise<void> {
    const next = !this.config.isCleanRestartOnSwitchEnabled();
    await this.config.setCleanRestartOnSwitch(next);
    this.statusBar.setCleanRestartOnSwitch(next);
    this.pushSnapshots();
  }

  public async setPollInterval(ms: number): Promise<void> {
    await this.config.setPollIntervalMs(ms);
    this.schedulePolling();
    this.pushSnapshots();
  }

  public async runInteractiveOAuth(
    channel: 'standard' | 'unified' | 'gcp',
    accountId?: string,
  ): Promise<void> {
    await vscode.window.withProgress(
      {
        location: vscode.ProgressLocation.Notification,
        title: `Antigravity OAuth (${channel}): Waiting for browser authorization…`,
        cancellable: true,
      },
      async (progress, token) => {
        let authUrlReceived = '';
        const handle = this.core.startOAuthLogin(channel, accountId, (evt) => {
          authUrlReceived = evt.auth_url;
          appendSafeLog(this.output, `[OAuth] Opening authorization URL (${evt.channel})…`);
          void vscode.env.openExternal(vscode.Uri.parse(evt.auth_url));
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
              if (choice === 'Copy Auth URL' && authUrlReceived) {
                await vscode.env.clipboard.writeText(authUrlReceived);
                void vscode.window.showInformationMessage('Authorization URL copied to clipboard.');
              } else if (choice === 'Paste Callback URL') {
                const raw = await vscode.window.showInputBox({
                  title: 'Paste OAuth Callback URL or Code',
                  prompt:
                    'Paste the full http://localhost:.../oauth-callback?code=... URL from your browser',
                  ignoreFocusOut: true,
                });
                if (raw?.trim()) {
                  handle.submitManualInput(raw.trim());
                }
              }
            });
        });

        token.onCancellationRequested(() => handle.cancel());

        try {
          const res = await handle.promise;
          void vscode.window.showInformationMessage(
            `${res.created ? 'Added' : 'Updated'} Antigravity account: ${res.account.email} (${res.account.channels.join('+')}).`,
          );
          await this.refreshState(true);
        } catch (err) {
          if (!token.isCancellationRequested) {
            this.handleCommandError('OAuth login failed', err);
          }
        }
      },
    );
  }

  public openActivityExplorer(): void {
    this.explorer.show(this.buildSnapshot());
    if (!this.lastActivity) {
      void this.refreshActivity(this.currentActivityRange, false);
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
      e.affectsConfiguration('antigravitySwitcher.autoSwitchPool') ||
      e.affectsConfiguration('antigravitySwitcher.threadProtectionMode')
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
    }
    if (e.affectsConfiguration('antigravitySwitcher.cleanRestartOnSwitch')) {
      const cleanRestart = this.config.isCleanRestartOnSwitchEnabled();
      this.statusBar.setCleanRestartOnSwitch(cleanRestart);
      this.pushSnapshots();
      if (this.lastList) {
        this.statusBar.update(
          this.lastList,
          this.config.getQuotaAlertThreshold(),
          this.preferredDisplayTarget,
        );
      }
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
  }

  public async initializeRuntime(): Promise<void> {
    try {
      const ping = await this.core.ping();
      appendSafeLog(
        this.output,
        `[Core] Ready: v${ping.version} (${ping.os}/${ping.arch}) | vault: ${ping.vault_dir} | accounts: ${ping.account_count}`,
      );

      const cachedList = await this.refreshState(false);
      this.externalWatcher.start(cachedList?.clients);
      this.schedulePolling();

      if (this.config.isAutoCaptureOnStartupEnabled()) {
        this.externalWatcher.suppressVaultEvents(2_000);
        try {
          const cap = await this.core.captureCurrent(true);
          this.externalWatcher.suppressVaultEvents(1_500);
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

      await this.refreshState(true);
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
    void vscode.window.showErrorMessage(`${prefix}: ${msg}`, 'Show Output').then((btn) => {
      if (btn === 'Show Output') this.output.show(true);
    });
  }

  private schedulePolling(): void {
    if (this.pollTimer) {
      clearInterval(this.pollTimer);
      this.pollTimer = undefined;
    }
    this.pollTimer = setInterval(() => {
      if (!this.isBusy) {
        void this.refreshState(true);
      }
    }, this.config.getPollIntervalMs());
  }

  private async checkAutoSwitchAndAlert(state: ListResponse): Promise<void> {
    const active = pickPrimaryActiveAccount(state, this.preferredDisplayTarget, this.lastLocalData);
    if (!active) return;

    const cfg = this.config.getAutoSwitchConfig();
    let rec;
    try {
      rec = await this.core.recommendFallback({
        excludeId: active.id,
        pool: cfg.pool,
        threshold: cfg.threshold,
        minGain: 10,
      });
    } catch {
      return;
    }

    if (rec.active_pct != null && rec.active_pct > cfg.threshold) {
      const existingMutes = this.config.getMuteMap();
      if (active.id in existingMutes) {
        await this.config.saveMuteMap(withoutMutedAccount(existingMutes, active.id));
      }
      return;
    }

    if (!rec.should_switch || !rec.candidate_id || !rec.candidate_email) {
      return;
    }

    const bestAlternative = state.accounts.find((a) => a.id === rec.candidate_id);
    if (!bestAlternative) return;

    if (cfg.enabled) {
      if (this.deferred.getState()?.accountId === bestAlternative.id) return;
      if (Date.now() - this.lastAutoSwitchAt < AUTO_SWITCH_COOLDOWN_MS) return;
      appendSafeLog(this.output, `[AutoSwitch] ${rec.reason}`);
      await this.runSwitch(bestAlternative, 'all', true, cfg.threadMode);
      return;
    }

    if (isLowQuotaAlertMuted(this.config.getMuteMap(), active)) return;
    if (Date.now() - this.lastLowQuotaPromptAt < LOW_QUOTA_ALERT_COOLDOWN_MS) return;
    this.lastLowQuotaPromptAt = Date.now();

    const actionLabel = `Switch to ${bestAlternative.email}`;
    const muteLabel = 'Mute';
    const picked = await vscode.window.showWarningMessage(
      `Antigravity quota for ${active.email} is low (${rec.active_pct ?? 0}%). Switch to ${bestAlternative.email} (${rec.candidate_pct ?? 0}%)?`,
      actionLabel,
      muteLabel,
    );
    if (picked === actionLabel) {
      await this.runSwitch(bestAlternative, 'all', false);
    } else if (picked === muteLabel) {
      await this.config.saveMuteMap(withMutedAccount(this.config.getMuteMap(), active));
      appendSafeLog(
        this.output,
        `[QuotaAlert] Muted low-quota prompt for ${active.email} until the next reset window.`,
      );
    }
  }

  private async handleExternalSync(evt: ExternalSyncEvent): Promise<void> {
    if (this.isBusy) return;
    if (evt.changedTargets.includes('ide')) this.preferredDisplayTarget = 'ide';
    else if (evt.changedTargets.includes('agy')) this.preferredDisplayTarget = 'agy';
    else if (evt.changedTargets.includes('classic')) this.preferredDisplayTarget = 'classic';

    const listBeforeCapture = await this.refreshState(false);

    if (evt.hasUncapturedActive && this.config.isAutoCaptureOnStartupEnabled()) {
      this.externalWatcher.suppressVaultEvents(2_000);
      try {
        const cap = await this.core.captureCurrent(true);
        this.externalWatcher.suppressVaultEvents(1_500);
        if (cap.captured.length > 0) {
          const emails = [...new Set(cap.captured.map((c) => c.email))].join(', ');
          appendSafeLog(this.output, `[LiveSync] Auto-captured external account(s): ${emails}`);
          await this.refreshState(true, cap.captured[0]?.account_id);
          return;
        }
      } catch (err) {
        this.logError('Live external auto-capture failed', err);
      }
    }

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
    const wsNorm = this.config.getWorkspaceDir()?.replace(/\\/g, '/').toLowerCase();
    const matched =
      (wsNorm
        ? hs.hubs.find((h) => {
            const d = h.workspace_dir?.replace(/\\/g, '/').toLowerCase();
            return Boolean(d && (d === wsNorm || d.startsWith(wsNorm) || wsNorm.startsWith(d)));
          })
        : undefined) ?? hs.hubs[0];
    return {
      port: matched.port,
      csrfToken: matched.csrf_token,
      protocol: matched.protocol,
      httpsPort: matched.https_port,
    };
  }

  public dispose(): void {
    if (this.pollTimer) clearInterval(this.pollTimer);
    if (this.quitFallbackTimer) clearTimeout(this.quitFallbackTimer);
    this.deferred.dispose();
    this.externalWatcher.dispose();
    this.interruptGuard.dispose();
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
