import * as vscode from 'vscode';
import type { ClientTargetKey } from '../core/externalSyncWatcher';
import type {
  AccountView,
  ActiveClientsStatus,
  AutoSwitchConfigView,
  AutoSwitchPoolMode,
  ListResponse,
  LocalQuotaData,
  StatusBarPoolMode,
} from '../core/types';
import { pickGeminiQuotaGroup } from '../shared/helpers';
import {
  buildExternalAccountTooltip,
  buildStreamlinedTooltip,
  resolveEffectiveQuotaGroups,
  type StatusBarTooltipContext,
} from './statusBarTooltip';

export interface ResolvedActiveDisplay {
  account?: AccountView;
  externalEmail?: string;
  sourceTarget?: ClientTargetKey;
}

const LOGO_ICON = '$(ag-switcher-logo)';
const MIDDLE_DOT = '·';

/**
 * Single right-aligned native `StatusBarItem`:
 * - Custom app logo `$(ag-switcher-logo)` with compact Gemini `5h: xx% · 7d: xx%` telemetry (zero email clutter)
 * - Uses `$(sync~spin)` while switching
 * - Streamlined Option A read-only Markdown Hover Tooltip (`isTrusted = false`) with active email, Tier pill,
 *   theme-synced Gemini & Claude 5h/7d progress bars, and compact 1-line status footer.
 */
export class SwitcherStatusBar implements vscode.Disposable {
  private readonly item: vscode.StatusBarItem;
  private readonly themeListener?: vscode.Disposable;
  private lastState: ListResponse | null = null;
  private lastThreshold = 5;
  private lastPreferredTarget?: ClientTargetKey;
  private lastLocalData: LocalQuotaData | null = null;
  private autoSwitchConfig: AutoSwitchConfigView | null = null;
  private statusBarPool: StatusBarPoolMode = 'auto';
  private loadingLabel: string | null = null;

  constructor() {
    this.item = vscode.window.createStatusBarItem(vscode.StatusBarAlignment.Right, 100);
    this.item.command = 'antigravitySwitcher.openQuickPick';
    this.item.text = `${LOGO_ICON} 5h: — ${MIDDLE_DOT} 7d: —`;
    this.item.tooltip = 'Click to switch Antigravity account';
    this.item.show();

    if (typeof vscode.window.onDidChangeActiveColorTheme === 'function') {
      this.themeListener = vscode.window.onDidChangeActiveColorTheme(() => {
        if (this.lastState) {
          this.render();
        }
      });
    }
  }

  public setLoading(label = 'Switching…'): void {
    this.loadingLabel = label;
    this.item.text = `$(sync~spin) ${label}`;
    this.item.backgroundColor = undefined;
  }

  public setLocalData(localData: LocalQuotaData | null): void {
    this.lastLocalData = localData;
    if (this.lastState) {
      this.render();
    }
  }

  public setAutoSwitchConfig(config: AutoSwitchConfigView | null): void {
    this.autoSwitchConfig = config;
    if (this.lastState) {
      this.render();
    }
  }

  public setStatusBarPool(mode: StatusBarPoolMode): void {
    this.statusBarPool = mode;
    if (this.lastState) {
      this.render();
    }
  }

  public update(
    state: ListResponse | null,
    alertThreshold: number,
    preferredTarget?: ClientTargetKey,
  ): void {
    this.loadingLabel = null;
    this.lastState = state;
    this.lastThreshold = alertThreshold;
    this.lastPreferredTarget = preferredTarget;
    this.render();
  }

  private getTooltipContext(): StatusBarTooltipContext {
    return {
      autoSwitch: this.autoSwitchConfig,
      themeKind: vscode.window.activeColorTheme?.kind,
      localData: this.lastLocalData,
    };
  }

  private render(): void {
    if (this.loadingLabel !== null) {
      this.item.text = `$(sync~spin) ${this.loadingLabel}`;
      this.item.backgroundColor = undefined;
      return;
    }

    const state = this.lastState;
    const alertThreshold = this.lastThreshold;
    const preferredTarget = this.lastPreferredTarget;

    if (!state) {
      this.item.text = `${LOGO_ICON} Sign In`;
      this.item.backgroundColor = undefined;
      this.item.tooltip = 'Click to add or capture an Antigravity account';
      return;
    }

    const resolved = resolvePrimaryActiveDisplay(state, preferredTarget, this.lastLocalData);

    if (!resolved.account && resolved.externalEmail) {
      this.item.text = `${LOGO_ICON} Syncing…`;
      this.item.backgroundColor = undefined;
      this.item.tooltip = buildExternalAccountTooltip(
        resolved.externalEmail,
        state.clients,
        this.getTooltipContext(),
      );
      return;
    }

    if (!resolved.account) {
      this.item.text =
        state.accounts.length === 0 ? `${LOGO_ICON} Sign In` : `${LOGO_ICON} Select`;
      this.item.backgroundColor = undefined;
      this.item.tooltip =
        state.accounts.length === 0
          ? 'Click to add or capture an Antigravity account'
          : 'Click to select an active Antigravity account';
      return;
    }

    const active = resolved.account;
    const isForbidden = Boolean(active.quota?.is_forbidden);
    const isBlocked = Boolean(active.banned || active.validation_blocked || isForbidden);

    if (isBlocked) {
      const reason = (active.quota?.forbidden_reason ?? '').toLowerCase();
      const isExpired = reason.includes('invalid_grant') || reason.includes('expired or revoked');
      this.item.text = active.banned
        ? `${LOGO_ICON} Suspended`
        : active.validation_blocked
          ? `${LOGO_ICON} Verify`
          : isExpired
            ? `${LOGO_ICON} Re-auth`
            : `${LOGO_ICON} Forbidden`;
      this.item.backgroundColor = new vscode.ThemeColor('statusBarItem.errorBackground');
      this.item.tooltip = buildStreamlinedTooltip(
        active,
        state,
        alertThreshold,
        this.getTooltipContext(),
      );
      return;
    }

    const groups = resolveEffectiveQuotaGroups(active, this.lastLocalData);
    const gemini = pickGeminiQuotaGroup(groups);
    const claude = groups.find((g) => /claude|gpt|3p/i.test(g.shortName));
    const gemini5h = gemini?.fiveHour?.percentage ?? active.quota?.gemini_pct ?? undefined;
    const gemini7d = gemini?.weekly?.percentage ?? undefined;
    const claude5h = claude?.fiveHour?.percentage ?? active.quota?.claude_pct ?? undefined;
    const claude7d = claude?.weekly?.percentage ?? undefined;

    const autoPool: AutoSwitchPoolMode = this.autoSwitchConfig?.pool ?? 'any';
    const { text, alertPct } = formatStatusBarQuotaDisplay({
      mode: this.statusBarPool,
      autoPool,
      alertThreshold,
      gemini5h,
      gemini7d,
      claude5h,
      claude7d,
    });

    this.item.text = text;

    if (alertPct != null && alertPct <= 0) {
      this.item.backgroundColor = new vscode.ThemeColor('statusBarItem.errorBackground');
    } else if (alertPct != null && alertPct <= alertThreshold) {
      this.item.backgroundColor = new vscode.ThemeColor('statusBarItem.warningBackground');
    } else {
      this.item.backgroundColor = undefined;
    }

    this.item.tooltip = buildStreamlinedTooltip(
      active,
      state,
      alertThreshold,
      this.getTooltipContext(),
    );
  }

  public dispose(): void {
    this.themeListener?.dispose();
    this.item.dispose();
  }
}

function minDefined(a?: number, b?: number): number | undefined {
  if (a != null && b != null) return Math.min(a, b);
  return a ?? b;
}

function formatPoolMetricSegments(
  fiveHour: number | undefined,
  weekly: number | undefined,
  prefix = '',
): string {
  const segs: string[] = [];
  if (fiveHour != null) segs.push(`5h: ${fiveHour}%`);
  if (weekly != null) segs.push(`7d: ${weekly}%`);
  const body =
    segs.length > 0 ? segs.join(` ${MIDDLE_DOT} `) : `5h: — ${MIDDLE_DOT} 7d: —`;
  return prefix ? `${prefix} ${body}` : body;
}

function formatStatusBarQuotaDisplay(input: {
  mode: StatusBarPoolMode;
  autoPool: AutoSwitchPoolMode;
  alertThreshold: number;
  gemini5h?: number;
  gemini7d?: number;
  claude5h?: number;
  claude7d?: number;
}): { text: string; alertPct?: number } {
  const { mode, autoPool, alertThreshold, gemini5h, gemini7d, claude5h, claude7d } = input;

  if (mode === 'iconOnly') {
    const alertPct =
      autoPool === 'gemini'
        ? gemini5h
        : autoPool === 'claude'
          ? claude5h
          : minDefined(gemini5h, claude5h);
    return { text: LOGO_ICON, alertPct };
  }

  if (mode === 'gemini') {
    return {
      text: `${LOGO_ICON} ${formatPoolMetricSegments(gemini5h, gemini7d)}`,
      alertPct: gemini5h,
    };
  }

  if (mode === 'claude') {
    return {
      text: `${LOGO_ICON} ${formatPoolMetricSegments(claude5h, claude7d, 'C')}`,
      alertPct: claude5h,
    };
  }

  if (mode === 'both') {
    const gPart = gemini5h != null ? `G ${gemini5h}%` : 'G —';
    const cPart = claude5h != null ? `C ${claude5h}%` : 'C —';
    return {
      text: `${LOGO_ICON} ${gPart} ${MIDDLE_DOT} ${cPart}`,
      alertPct: minDefined(gemini5h, claude5h),
    };
  }

  // Default `"auto"` mode: tracks `autoSwitchPool`
  if (autoPool === 'gemini') {
    return {
      text: `${LOGO_ICON} ${formatPoolMetricSegments(gemini5h, gemini7d)}`,
      alertPct: gemini5h,
    };
  }

  if (autoPool === 'claude') {
    return {
      text: `${LOGO_ICON} ${formatPoolMetricSegments(claude5h, claude7d, 'C')}`,
      alertPct: claude5h,
    };
  }

  // `autoPool === 'any'`: surface Claude when strictly lower and low/depleted (or when Gemini is absent)
  const claudeIsBottleneck =
    claude5h != null &&
    (gemini5h == null ||
      (claude5h < gemini5h && (claude5h <= alertThreshold || claude5h <= 0)));
  const text = claudeIsBottleneck
    ? `${LOGO_ICON} ${formatPoolMetricSegments(claude5h, claude7d, 'C')}`
    : `${LOGO_ICON} ${formatPoolMetricSegments(gemini5h, gemini7d)}`;

  return {
    text,
    alertPct: minDefined(gemini5h, claude5h),
  };
}

function getClientPriorityOrder(
  clients: ActiveClientsStatus,
  preferredTarget?: ClientTargetKey,
): ClientTargetKey[] {
  const isAntigravityIdeHost = vscode.env.appName.toLowerCase().includes('antigravity');
  const baseOrder: ClientTargetKey[] = isAntigravityIdeHost
    ? ['ide', 'agy', 'classic']
    : [
        ...(clients.agy.active_email ? (['agy'] as ClientTargetKey[]) : []),
        ...(clients.ide.running ? (['ide'] as ClientTargetKey[]) : []),
        ...(clients.classic.running ? (['classic'] as ClientTargetKey[]) : []),
        'agy',
        'ide',
        'classic',
      ];

  const ordered: ClientTargetKey[] = [];
  if (preferredTarget) {
    ordered.push(preferredTarget);
  }
  for (const t of baseOrder) {
    if (!ordered.includes(t)) {
      ordered.push(t);
    }
  }
  return ordered;
}

export function resolvePrimaryActiveDisplay(
  state: ListResponse,
  preferredTarget?: ClientTargetKey,
  localData?: LocalQuotaData | null,
): ResolvedActiveDisplay {
  const hubEmail = localData?.userStatus?.email?.trim();
  if (hubEmail) {
    const matched = state.accounts.find(
      (a) => a.email.toLowerCase() === hubEmail.toLowerCase(),
    );
    if (matched) {
      return { account: matched, sourceTarget: 'agy' };
    }
    return { externalEmail: hubEmail, sourceTarget: 'agy' };
  }

  const order = getClientPriorityOrder(state.clients, preferredTarget);
  for (const target of order) {
    const client = state.clients[target];
    if (client.suppressed && !client.active_account_id) {
      continue;
    }
    if (client.active_account_id) {
      const matched = state.accounts.find((a) => a.id === client.active_account_id);
      if (matched) {
        return { account: matched, sourceTarget: target };
      }
    }
    if (client.active_email) {
      const matchedByEmail = state.accounts.find(
        (a) => a.email.toLowerCase() === client.active_email!.toLowerCase(),
      );
      if (matchedByEmail) {
        return { account: matchedByEmail, sourceTarget: target };
      }
      return { externalEmail: client.active_email, sourceTarget: target };
    }
  }

  return { account: state.accounts[0] };
}

export function pickPrimaryActiveAccount(
  state: ListResponse,
  preferredTarget?: ClientTargetKey,
  localData?: LocalQuotaData | null,
): AccountView | undefined {
  return resolvePrimaryActiveDisplay(state, preferredTarget, localData).account;
}

/** Backwards-compatible export for tests and direct callers. */
export function buildMarkdownTooltip(
  account: AccountView,
  state: ListResponse,
  alertThreshold = 5,
  ctx?: StatusBarTooltipContext,
): vscode.MarkdownString {
  return buildStreamlinedTooltip(account, state, alertThreshold, ctx);
}
