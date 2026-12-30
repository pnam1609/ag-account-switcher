import * as vscode from 'vscode';

export const LS_SERVICE_PATH = '/exa.language_server_pb.LanguageServerService';
export const DEFAULT_LS_TIMEOUT_MS = 8_000;

export const AUTO_SWITCH_COOLDOWN_MS = 60_000;
export const LOW_QUOTA_ALERT_COOLDOWN_MS = 10 * 60_000;
export const DEFERRED_POLL_MS = 2_500;
export const DEFERRED_MAX_WAIT_MS = 30 * 60_000;

export const MUTED_LOW_QUOTA_STATE_KEY = 'antigravitySwitcher.mutedLowQuotaAccounts';

const DIAG_CACHE_TTL_MS = 5_000;
let cachedDiagFlag: boolean | null = null;
let cachedDiagTs = 0;

export function isDiagEnabled(): boolean {
  const now = Date.now();
  if (cachedDiagFlag !== null && now - cachedDiagTs < DIAG_CACHE_TTL_MS) {
    return cachedDiagFlag;
  }
  try {
    cachedDiagFlag = vscode.workspace
      .getConfiguration('antigravitySwitcher')
      .get<boolean>('diagnosticMode', false);
  } catch {
    cachedDiagFlag = false;
  }
  cachedDiagTs = now;
  return cachedDiagFlag;
}
