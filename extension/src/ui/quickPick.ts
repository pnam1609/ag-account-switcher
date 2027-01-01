import * as vscode from 'vscode';
import type { AccountView, ListResponse } from '../core/types';
import { convertRustGroupsToSummary } from '../services/accountCardBuilder';
import {
  dedupeAndCapStrings,
  formatTierBadge,
  pickGeminiQuotaGroup,
  timeLeft,
} from '../shared/helpers';

export type QuickPickAction =
  | { action: 'switch'; account: AccountView }
  | { action: 'reauth'; account: AccountView }
  | { action: 'copyToken'; account: AccountView }
  | { action: 'remove'; account: AccountView }
  | { action: 'addOAuth' }
  | { action: 'addByToken' }
  | { action: 'capture' }
  | { action: 'refresh' }
  | { action: 'openSettings' };

export interface SwitcherQuickPickItem extends vscode.QuickPickItem {
  action?: QuickPickAction['action'];
  account?: AccountView;
}

interface QuickPickButtonWithId extends vscode.QuickInputButton {
  readonly id: 'copyToken' | 'remove' | 'refresh' | 'openSettings';
}

interface ParsedAccountEntry {
  account: AccountView;
  isActive: boolean;
  isBlocked: boolean;
  tierLabel: string;
  g5?: number;
  g7?: number;
  c5?: number;
  g5Reset: string;
  g7Reset: string;
}

function formatClientLabel(client: string): string {
  switch (client.toLowerCase()) {
    case 'ide':
      return 'IDE';
    case 'classic':
      return 'Desktop';
    case 'agy':
      return 'agy';
    default:
      return client;
  }
}

function createButton(
  id: QuickPickButtonWithId['id'],
  iconId: string,
  tooltip: string,
): QuickPickButtonWithId {
  return {
    id,
    iconPath: new vscode.ThemeIcon(iconId),
    tooltip,
  };
}

function parseAccountEntry(acc: AccountView): ParsedAccountEntry {
  const groups = convertRustGroupsToSummary(acc.quota?.groups);
  const gemini = pickGeminiQuotaGroup(groups);
  const claude = groups.find((g) => /claude|gpt|3p/i.test(g.shortName));
  const g5 = gemini?.fiveHour?.percentage ?? acc.quota?.gemini_pct ?? undefined;
  const g7 = gemini?.weekly?.percentage ?? undefined;
  const c5 = claude?.fiveHour?.percentage ?? acc.quota?.claude_pct ?? undefined;
  const g5Reset = timeLeft(gemini?.fiveHour?.resetTime);
  const g7Reset = timeLeft(gemini?.weekly?.resetTime);

  return {
    account: acc,
    isActive: acc.active_on.length > 0,
    isBlocked: Boolean(acc.banned || acc.validation_blocked || acc.quota?.is_forbidden),
    tierLabel: formatTierBadge(acc.quota?.subscription_tier)?.label || 'Free',
    g5,
    g7,
    c5,
    g5Reset: g5Reset && g5Reset !== 'Reset' ? g5Reset : '',
    g7Reset: g7Reset && g7Reset !== 'Reset' ? g7Reset : '',
  };
}

function scorePct(value: number | undefined): number {
  return value == null ? -1 : value;
}

function compareStandbyAccounts(a: ParsedAccountEntry, b: ParsedAccountEntry): number {
  const blockedDiff = Number(a.isBlocked) - Number(b.isBlocked);
  if (blockedDiff !== 0) return blockedDiff;

  const g5Diff = scorePct(b.g5) - scorePct(a.g5);
  if (g5Diff !== 0) return g5Diff;

  const g7Diff = scorePct(b.g7) - scorePct(a.g7);
  if (g7Diff !== 0) return g7Diff;

  const c5Diff = scorePct(b.c5) - scorePct(a.c5);
  if (c5Diff !== 0) return c5Diff;

  return a.account.email.localeCompare(b.account.email);
}

function buildAccountItem(
  entry: ParsedAccountEntry,
  alertThreshold: number,
  copyTokenButton: QuickPickButtonWithId,
  removeAccountButton: QuickPickButtonWithId,
): SwitcherQuickPickItem {
  const { account: acc, isActive, isBlocked, tierLabel, g5, g7, c5, g5Reset, g7Reset } = entry;
  const isLow =
    !isBlocked &&
    ((g5 != null && g5 <= alertThreshold) || (c5 != null && c5 <= alertThreshold));

  const icon = isBlocked
    ? '$(error)'
    : isActive
      ? '$(check)'
      : isLow
        ? '$(warning)'
        : '$(account)';

  const descParts: string[] = [tierLabel];
  if (isBlocked) {
    const reason = (acc.quota?.forbidden_reason ?? '').toLowerCase();
    const isExpired = reason.includes('invalid_grant') || reason.includes('expired or revoked');
    descParts.push(
      acc.banned
        ? 'Suspended'
        : acc.validation_blocked
          ? 'Validation Required'
          : isExpired
            ? 'Session Expired'
            : 'Access Forbidden',
    );
  } else {
    if (g5 != null && g7 != null) {
      descParts.push(`G ${g5}% / ${g7}%`);
    } else if (g5 != null) {
      descParts.push(`G ${g5}%`);
    } else if (g7 != null) {
      descParts.push(`G 7d ${g7}%`);
    }
    if (c5 != null) {
      descParts.push(`C ${c5}%`);
    }
  }

  const detailParts: string[] = [];
  if (isBlocked) {
    const reason = (acc.quota?.forbidden_reason ?? '').toLowerCase();
    const isExpired = reason.includes('invalid_grant') || reason.includes('expired or revoked');
    if (acc.banned) {
      detailParts.push(
        acc.appeal_url
          ? 'Account suspended by Google · Select to open appeal page'
          : 'Account suspended by Google · Select to check status',
      );
    } else if (acc.validation_blocked) {
      detailParts.push('Google requires verification · Select to verify in browser');
    } else if (isExpired) {
      detailParts.push('Session expired · Select to re-authenticate via Google OAuth');
    } else {
      detailParts.push('Access forbidden · Select to re-authenticate via Google OAuth');
    }
  } else {
    const resetSegments: string[] = [];
    if (g5Reset) resetSegments.push(`5h: ${g5Reset}`);
    if (g7Reset) resetSegments.push(`7d: ${g7Reset}`);
    if (resetSegments.length > 0) {
      detailParts.push(`$(clock) Gemini ${resetSegments.join(' · ')}`);
    }
  }

  if (isActive) {
    const clients = dedupeAndCapStrings(acc.active_on.map(formatClientLabel), 3);
    const clientList =
      clients.visible.join(', ') + (clients.overflow > 0 ? ` +${clients.overflow}` : '');
    detailParts.push(clientList ? `Active (${clientList})` : 'Active');
  }

  return {
    label: `${icon} ${acc.email}`,
    description: descParts.join(' · '),
    detail: detailParts.length > 0 ? detailParts.join(' · ') : undefined,
    buttons: [copyTokenButton, removeAccountButton],
    action: isBlocked ? 'reauth' : 'switch',
    account: acc,
  };
}

export function buildAccountQuickPickItems(
  state: ListResponse | null,
  alertThreshold = 5,
): SwitcherQuickPickItem[] {
  const items: SwitcherQuickPickItem[] = [];
  const copyTokenButton = createButton('copyToken', 'key', 'Copy Refresh Token');
  const removeAccountButton = createButton('remove', 'trash', 'Delete Account');

  if (state && state.accounts.length > 0) {
    const parsed = state.accounts.map(parseAccountEntry);
    const activeEntries = parsed.filter((e) => e.isActive);
    const standbyEntries = parsed.filter((e) => !e.isActive).sort(compareStandbyAccounts);

    if (activeEntries.length > 0) {
      items.push({
        label: 'Active',
        kind: vscode.QuickPickItemKind.Separator,
      });
      for (const entry of activeEntries) {
        items.push(buildAccountItem(entry, alertThreshold, copyTokenButton, removeAccountButton));
      }
    }

    if (standbyEntries.length > 0) {
      items.push({
        label: activeEntries.length > 0 ? 'Standby' : 'Accounts',
        kind: vscode.QuickPickItemKind.Separator,
      });
      for (const entry of standbyEntries) {
        items.push(buildAccountItem(entry, alertThreshold, copyTokenButton, removeAccountButton));
      }
    }
  }

  items.push(
    {
      label: 'Actions',
      kind: vscode.QuickPickItemKind.Separator,
    },
    {
      label: '$(add) Add Account (Google OAuth)',
      description: 'Sign in via browser or Remote/SSH callback',
      action: 'addOAuth',
    },
    {
      label: '$(key) Add Account by Token',
      description: 'Paste OAuth refresh token or credential JSON',
      action: 'addByToken',
    },
    {
      label: '$(cloud-download) Capture Current Account',
      description: 'Scan local IDE, Desktop App, or Keyring',
      action: 'capture',
    },
    {
      label: '$(refresh) Refresh Quotas',
      description: 'Update Gemini & Claude remaining percentages',
      action: 'refresh',
    },
  );

  return items;
}

export async function showAccountQuickPick(
  state: ListResponse | null,
  alertThreshold = 5,
): Promise<QuickPickAction | undefined> {
  const items = buildAccountQuickPickItems(state, alertThreshold);
  const refreshButton = createButton('refresh', 'refresh', 'Refresh Quotas');
  const settingsButton = createButton('openSettings', 'gear', 'Open Switcher Settings');

  const qp = vscode.window.createQuickPick<SwitcherQuickPickItem>();
  qp.title = 'AG Account Switcher';
  qp.placeholder = 'Select an account to switch (preserves active chat threads)';
  qp.matchOnDescription = true;
  qp.matchOnDetail = true;
  qp.items = items;
  qp.buttons = [refreshButton, settingsButton];

  return new Promise<QuickPickAction | undefined>((resolve) => {
    let settled = false;
    const disposables: vscode.Disposable[] = [];

    const finish = (result: QuickPickAction | undefined): void => {
      if (settled) return;
      settled = true;
      for (const d of disposables) {
        d.dispose();
      }
      disposables.length = 0;
      qp.hide();
      qp.dispose();
      resolve(result);
    };

    disposables.push(
      qp.onDidAccept(() => {
        const picked = qp.selectedItems[0];
        if (!picked?.action) {
          finish(undefined);
          return;
        }
        if (
          picked.action === 'switch' ||
          picked.action === 'reauth' ||
          picked.action === 'copyToken' ||
          picked.action === 'remove'
        ) {
          if (!picked.account) {
            finish(undefined);
            return;
          }
          finish({ action: picked.action, account: picked.account });
          return;
        }
        finish({ action: picked.action });
      }),
      qp.onDidTriggerButton((button) => {
        const id = (button as Partial<QuickPickButtonWithId>).id;
        if (id === 'refresh') {
          finish({ action: 'refresh' });
        } else if (id === 'openSettings') {
          finish({ action: 'openSettings' });
        }
      }),
      qp.onDidTriggerItemButton((event) => {
        const id = (event.button as Partial<QuickPickButtonWithId>).id;
        if (id === 'copyToken' && event.item.account) {
          finish({ action: 'copyToken', account: event.item.account });
        } else if (id === 'remove' && event.item.account) {
          finish({ action: 'remove', account: event.item.account });
        }
      }),
      qp.onDidHide(() => {
        finish(undefined);
      }),
    );

    qp.show();
  });
}
