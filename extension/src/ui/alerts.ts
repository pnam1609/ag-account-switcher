import type { AccountView } from '../core/types';

export interface LowQuotaMuteRecord {
  mutedAt: number;
  windowKey: string;
}

export type LowQuotaMuteMap = Record<string, LowQuotaMuteRecord>;

const FALLBACK_MUTE_DURATION_MS = 6 * 60 * 60_000;

/**
 * Produces a stable key identifying the current 5h reset window for an account,
 * so muting a low-quota toast suppresses notifications for that window only and
 * automatically resets when the quota window rolls over.
 */
export function buildLowQuotaWindowKey(account: AccountView): string {
  const quota = account.quota;
  if (!quota) {
    return 'none';
  }
  const resets: string[] = [];
  for (const g of quota.groups) {
    for (const b of g.buckets) {
      const w = `${b.window} ${b.bucket_id}`.toLowerCase();
      if ((w.includes('5h') || w.includes('five') || w.includes('hour')) && b.reset_time) {
        resets.push(`${b.bucket_id}:${b.reset_time}`);
      }
    }
  }
  if (resets.length > 0) {
    resets.sort();
    return resets.join('|');
  }
  const anyReset = quota.groups.flatMap((g) => g.buckets).find((b) => b.reset_time)?.reset_time;
  return anyReset ? `r:${anyReset}` : 'none';
}

export function isLowQuotaAlertMuted(
  muteMap: LowQuotaMuteMap,
  account: AccountView,
  nowMs = Date.now(),
): boolean {
  const entry = muteMap[account.id];
  if (!entry) {
    return false;
  }
  const currentKey = buildLowQuotaWindowKey(account);
  if (currentKey !== 'none' && entry.windowKey !== 'none') {
    return entry.windowKey === currentKey;
  }
  return nowMs - entry.mutedAt < FALLBACK_MUTE_DURATION_MS;
}

export function withMutedAccount(
  muteMap: LowQuotaMuteMap,
  account: AccountView,
  nowMs = Date.now(),
): LowQuotaMuteMap {
  return {
    ...muteMap,
    [account.id]: {
      mutedAt: nowMs,
      windowKey: buildLowQuotaWindowKey(account),
    },
  };
}

export function withoutMutedAccount(muteMap: LowQuotaMuteMap, accountId: string): LowQuotaMuteMap {
  if (!(accountId in muteMap)) {
    return muteMap;
  }
  const next = { ...muteMap };
  delete next[accountId];
  return next;
}
