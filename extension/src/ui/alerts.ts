import type { AccountView } from '../core/types';

export interface LowQuotaMuteRecord {
  mutedAt: number;
  windowKey: string;
}

export type LowQuotaMuteMap = Record<string, LowQuotaMuteRecord>;

const FALLBACK_MUTE_DURATION_MS = 6 * 60 * 60_000;

interface FiveHourBucketInfo {
  bucketId: string;
  resetTime: string;
  pct: number;
}

const MAX_ALERT_THRESHOLD_PCT = 50;

function extractFiveHourBuckets(account: AccountView): FiveHourBucketInfo[] {
  const quota = account.quota;
  if (!quota) {
    return [];
  }
  const buckets: FiveHourBucketInfo[] = [];
  for (const g of quota.groups) {
    for (const b of g.buckets) {
      const w = `${b.window} ${b.bucket_id}`.toLowerCase();
      if ((w.includes('5h') || w.includes('five') || w.includes('hour')) && b.reset_time) {
        const pct = Math.floor(Math.min(100, Math.max(0, b.remaining_fraction * 100 + 1e-6)));
        buckets.push({
          bucketId: b.bucket_id,
          resetTime: b.reset_time,
          pct,
        });
      }
    }
  }
  return buckets;
}

function selectTargetFiveHourBuckets(
  buckets: readonly FiveHourBucketInfo[],
  threshold?: number,
): FiveHourBucketInfo[] {
  if (buckets.length === 0) {
    return [];
  }
  if (threshold !== undefined && Number.isFinite(threshold)) {
    const low = buckets.filter((b) => b.pct <= threshold);
    if (low.length > 0) {
      return low;
    }
    return [...buckets];
  }

  let minPct = Number.POSITIVE_INFINITY;
  for (const b of buckets) {
    if (b.pct < minPct) {
      minPct = b.pct;
    }
  }
  if (minPct <= MAX_ALERT_THRESHOLD_PCT) {
    return buckets.filter((b) => b.pct <= minPct);
  }
  return [...buckets];
}

function parseBucketWindowKey(windowKey: string): Map<string, string> | null {
  if (!windowKey || windowKey === 'none' || windowKey.startsWith('r:')) {
    return null;
  }
  const parsed = new Map<string, string>();
  for (const segment of windowKey.split('|')) {
    const sep = segment.indexOf(':');
    if (sep <= 0) continue;
    parsed.set(segment.slice(0, sep), segment.slice(sep + 1));
  }
  return parsed.size > 0 ? parsed : null;
}

/**
 * Produces a stable key identifying the current 5h reset window for an account's
 * low/depleted pool(s), so muting a low-quota toast suppresses notifications for
 * that pool's window only and does not unmute when an unrelated healthy pool rolls over.
 */
export function buildLowQuotaWindowKey(account: AccountView, threshold?: number): string {
  const quota = account.quota;
  if (!quota) {
    return 'none';
  }
  const targetBuckets = selectTargetFiveHourBuckets(extractFiveHourBuckets(account), threshold);
  if (targetBuckets.length > 0) {
    const resets = targetBuckets.map((b) => `${b.bucketId}:${b.resetTime}`);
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
  threshold?: number,
): boolean {
  const entry = muteMap[account.id];
  if (!entry) {
    return false;
  }
  const savedBuckets = parseBucketWindowKey(entry.windowKey);
  const currentTargetBuckets = selectTargetFiveHourBuckets(
    extractFiveHourBuckets(account),
    threshold,
  );
  if (savedBuckets && currentTargetBuckets.length > 0) {
    return currentTargetBuckets.every((b) => savedBuckets.get(b.bucketId) === b.resetTime);
  }
  const currentKey = buildLowQuotaWindowKey(account, threshold);
  if (currentKey !== 'none' && entry.windowKey !== 'none') {
    return entry.windowKey === currentKey;
  }
  return nowMs - entry.mutedAt < FALLBACK_MUTE_DURATION_MS;
}

export function withMutedAccount(
  muteMap: LowQuotaMuteMap,
  account: AccountView,
  nowMs = Date.now(),
  threshold?: number,
): LowQuotaMuteMap {
  return {
    ...muteMap,
    [account.id]: {
      mutedAt: nowMs,
      windowKey: buildLowQuotaWindowKey(account, threshold),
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
