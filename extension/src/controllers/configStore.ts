import * as vscode from 'vscode';
import { MUTED_LOW_QUOTA_STATE_KEY } from '../constants';
import type {
  AutoSwitchConfigView,
  AutoSwitchPoolMode,
  ThreadProtectionMode,
} from '../core/types';
import type { LowQuotaMuteMap } from '../ui/alerts';

export type ModelPricingOverrides = Record<
  string,
  { input?: number; output?: number; cache?: number; reasoning?: number }
>;

/**
 * Typed access layer over `antigravitySwitcher.*` workspace settings and `globalState`.
 */
export class ConfigStore {
  constructor(private readonly context: vscode.ExtensionContext) {}

  private cfg(): vscode.WorkspaceConfiguration {
    return vscode.workspace.getConfiguration('antigravitySwitcher');
  }

  public getWorkspaceDir(): string | undefined {
    return vscode.workspace.workspaceFolders?.[0]?.uri.fsPath;
  }

  public getQuotaAlertThreshold(): number {
    return this.cfg().get<number>('quotaAlertThreshold', 5);
  }

  public getAutoSwitchConfig(): AutoSwitchConfigView {
    const c = this.cfg();
    return {
      enabled: c.get<boolean>('autoSwitchEnabled', false),
      threshold: c.get<number>('quotaAlertThreshold', 5),
      pool: c.get<AutoSwitchPoolMode>('autoSwitchPool', 'any'),
      threadMode: c.get<ThreadProtectionMode>('threadProtectionMode', 'safe'),
    };
  }

  public async updateAutoSwitchConfig(patch: Partial<AutoSwitchConfigView>): Promise<void> {
    const c = this.cfg();
    if (typeof patch.enabled === 'boolean') {
      await c.update('autoSwitchEnabled', patch.enabled, vscode.ConfigurationTarget.Global);
    }
    if (typeof patch.threshold === 'number') {
      await c.update('quotaAlertThreshold', patch.threshold, vscode.ConfigurationTarget.Global);
    }
    if (patch.pool) {
      await c.update('autoSwitchPool', patch.pool, vscode.ConfigurationTarget.Global);
    }
    if (patch.threadMode) {
      await c.update('threadProtectionMode', patch.threadMode, vscode.ConfigurationTarget.Global);
    }
  }

  public getPollIntervalMs(): number {
    return Math.max(30, this.cfg().get<number>('pollIntervalSeconds', 60)) * 1000;
  }

  public async setPollIntervalMs(ms: number): Promise<number> {
    const secs = Math.max(30, Math.round(ms / 1000));
    await this.cfg().update('pollIntervalSeconds', secs, vscode.ConfigurationTarget.Global);
    return secs * 1000;
  }

  public isCleanRestartOnSwitchEnabled(): boolean {
    return this.cfg().get<boolean>('cleanRestartOnSwitch', true);
  }

  public async setCleanRestartOnSwitch(enabled: boolean): Promise<void> {
    await this.cfg().update('cleanRestartOnSwitch', enabled, vscode.ConfigurationTarget.Global);
  }

  public isSyncWslEnabled(): boolean {
    return this.cfg().get<boolean>('syncWsl', true);
  }

  public isAutoCaptureOnStartupEnabled(): boolean {
    return this.cfg().get<boolean>('autoCaptureOnStartup', true);
  }

  public isLiveExternalSyncEnabled(): boolean {
    return this.cfg().get<boolean>('liveExternalSync', true);
  }

  public getModelPricing(): ModelPricingOverrides | undefined {
    const raw = this.cfg().get<ModelPricingOverrides>('modelPricing');
    return raw && typeof raw === 'object' ? raw : undefined;
  }

  public getMuteMap(): LowQuotaMuteMap {
    return this.context.globalState.get<LowQuotaMuteMap>(MUTED_LOW_QUOTA_STATE_KEY, {});
  }

  public async saveMuteMap(next: LowQuotaMuteMap): Promise<void> {
    await this.context.globalState.update(MUTED_LOW_QUOTA_STATE_KEY, next);
  }
}
