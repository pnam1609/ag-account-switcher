import * as vscode from 'vscode';
import { MUTED_LOW_QUOTA_STATE_KEY, readStrictBoolean } from '../constants';
import type {
  AutoSwitchConfigView,
  AutoSwitchPoolMode,
  StatusBarPoolMode,
} from '../core/types';
import type { LowQuotaMuteMap } from '../ui/alerts';

export type ModelPricingOverrides = Record<
  string,
  { input?: number; output?: number; cache?: number; cacheWrite?: number; reasoning?: number }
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
    return clampFiniteInt(this.cfg().get<unknown>('quotaAlertThreshold', 5), 0, 50, 5);
  }

  public getAutoSwitchConfig(): AutoSwitchConfigView {
    const c = this.cfg();
    const rawPool = c.get<unknown>('autoSwitchPool', 'any');
    const pool: AutoSwitchPoolMode =
      rawPool === 'gemini' || rawPool === 'claude' || rawPool === 'any' ? rawPool : 'any';
    return {
      enabled: readStrictBoolean(c.get<unknown>('autoSwitchEnabled', false), false),
      threshold: this.getQuotaAlertThreshold(),
      pool,
    };
  }

  public async updateAutoSwitchConfig(patch: Partial<AutoSwitchConfigView>): Promise<void> {
    const c = this.cfg();
    if (typeof patch.enabled === 'boolean') {
      await c.update('autoSwitchEnabled', patch.enabled, vscode.ConfigurationTarget.Global);
    }
    if (typeof patch.threshold === 'number' && Number.isFinite(patch.threshold)) {
      const safeThreshold = clampFiniteInt(patch.threshold, 0, 50, 5);
      await c.update('quotaAlertThreshold', safeThreshold, vscode.ConfigurationTarget.Global);
    }
    if (patch.pool === 'any' || patch.pool === 'gemini' || patch.pool === 'claude') {
      await c.update('autoSwitchPool', patch.pool, vscode.ConfigurationTarget.Global);
    }
  }

  public getStatusBarPool(): StatusBarPoolMode {
    const raw = this.cfg().get<unknown>('statusBarPool', 'auto');
    if (
      raw === 'auto' ||
      raw === 'gemini' ||
      raw === 'claude' ||
      raw === 'both' ||
      raw === 'iconOnly'
    ) {
      return raw;
    }
    return 'auto';
  }

  public getAccountLabels(): Record<string, string> {
    const raw = this.cfg().get<unknown>('accountLabels', {});
    if (!raw || typeof raw !== 'object' || Array.isArray(raw)) {
      return {};
    }
    const clean: Record<string, string> = {};
    for (const [k, v] of Object.entries(raw as Record<string, unknown>)) {
      const emailKey = k.trim().toLowerCase();
      if (!emailKey) continue;
      const label = sanitizeAccountLabel(v);
      if (label) {
        clean[emailKey] = label;
      }
    }
    return clean;
  }

  public getAccountLabel(email: string): string | undefined {
    const key = email.trim().toLowerCase();
    if (!key) return undefined;
    return this.getAccountLabels()[key];
  }

  public async setAccountLabel(email: string, rawLabel: string): Promise<string | undefined> {
    const key = email.trim().toLowerCase();
    if (!key) return undefined;
    const next = this.getAccountLabels();
    const sanitized = sanitizeAccountLabel(rawLabel);
    if (sanitized) {
      next[key] = sanitized;
    } else {
      delete next[key];
    }
    await this.cfg().update('accountLabels', next, vscode.ConfigurationTarget.Global);
    return sanitized || undefined;
  }

  public getPollIntervalMs(): number {
    const secs = clampFiniteInt(this.cfg().get<unknown>('pollIntervalSeconds', 60), 30, 3600, 60);
    return secs * 1000;
  }

  public async setPollIntervalMs(ms: number): Promise<number> {
    const rawSecs = typeof ms === 'number' && Number.isFinite(ms) ? Math.round(ms / 1000) : 60;
    const secs = clampFiniteInt(rawSecs, 30, 3600, 60);
    await this.cfg().update('pollIntervalSeconds', secs, vscode.ConfigurationTarget.Global);
    return secs * 1000;
  }

  public getSyncWsl(): boolean {
    return readStrictBoolean(this.cfg().get<unknown>('syncWsl', true), true);
  }

  public isSyncWslEnabled(): boolean {
    return this.getSyncWsl();
  }

  public getCliAutoEnableSharedServer(): boolean {
    return readStrictBoolean(this.cfg().get<unknown>('cliAutoEnableSharedServer', true), true);
  }

  public isAutoCaptureOnStartupEnabled(): boolean {
    return readStrictBoolean(this.cfg().get<unknown>('autoCaptureOnStartup', true), true);
  }

  public isLiveExternalSyncEnabled(): boolean {
    return readStrictBoolean(this.cfg().get<unknown>('liveExternalSync', true), true);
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

export const MAX_ACCOUNT_LABEL_CHARS = 24;

export function sanitizeAccountLabel(raw: unknown): string {
  if (typeof raw !== 'string') {
    return '';
  }
  const normalized = raw
    .replace(/[\u0000-\u001f\u007f]/g, ' ')
    .replace(/\s+/g, ' ')
    .trim();
  if (!normalized) {
    return '';
  }
  return Array.from(normalized).slice(0, MAX_ACCOUNT_LABEL_CHARS).join('').trim();
}

function clampFiniteInt(raw: unknown, min: number, max: number, fallback: number): number {
  const num = typeof raw === 'number' ? raw : typeof raw === 'string' && raw.trim() !== '' ? Number(raw) : NaN;
  if (!Number.isFinite(num)) {
    return fallback;
  }
  return Math.min(max, Math.max(min, Math.round(num)));
}
