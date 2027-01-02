import * as vscode from 'vscode';

export const LS_SERVICE_PATH = '/exa.language_server_pb.LanguageServerService';
export const DEFAULT_LS_TIMEOUT_MS = 8_000;

function resolveSandboxCooldownMs(envKey: string, fallbackMs: number): number {
  if (!process.env.AG_SWITCHER_SANDBOX_ROOT?.trim()) {
    return fallbackMs;
  }
  const parsed = Number.parseInt(process.env[envKey] ?? '', 10);
  return Number.isFinite(parsed) && parsed >= 200 ? parsed : fallbackMs;
}

export const AUTO_SWITCH_COOLDOWN_MS = resolveSandboxCooldownMs(
  'AG_SWITCHER_SANDBOX_COOLDOWN_MS',
  60_000,
);
export const LOW_QUOTA_ALERT_COOLDOWN_MS = resolveSandboxCooldownMs(
  'AG_SWITCHER_SANDBOX_ALERT_COOLDOWN_MS',
  10 * 60_000,
);

export const MUTED_LOW_QUOTA_STATE_KEY = 'antigravitySwitcher.mutedLowQuotaAccounts';

const DIAG_CACHE_TTL_MS = 5_000;
let cachedDiagFlag: boolean | null = null;
let cachedDiagTs = 0;

export function resetDiagCache(): void {
  cachedDiagFlag = null;
  cachedDiagTs = 0;
}

export function readStrictBoolean(raw: unknown, fallback: boolean): boolean {
  return typeof raw === 'boolean' ? raw : fallback;
}

export function isDiagEnabled(): boolean {
  const now = Date.now();
  if (cachedDiagFlag !== null && now - cachedDiagTs < DIAG_CACHE_TTL_MS) {
    return cachedDiagFlag;
  }
  try {
    cachedDiagFlag = readStrictBoolean(
      vscode.workspace.getConfiguration('antigravitySwitcher').get<unknown>('diagnosticMode', false),
      false,
    );
  } catch {
    cachedDiagFlag = false;
  }
  cachedDiagTs = now;
  return cachedDiagFlag;
}
