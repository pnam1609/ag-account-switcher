/**
 * Translates vault snapshots from the Rust core together with live Hub telemetry
 * into normalized `AccountCard` view models organized by Gemini and Claude / 3P pools.
 */

import type {
  AccountCard,
  AccountView,
  AutoSwitchPoolMode,
  HubUserStatusPayload,
  ListResponse,
  LocalQuotaData,
  QuotaGroup,
  QuotaSummaryGroup,
  QuotaView,
  QuotaWindowBucket,
} from '../core/types';
import { parseUserTier } from '../utils/lsTypes';

export const THIRD_PARTY_RE = /(?:^|[^a-z0-9])3p(?:$|[^a-z0-9])|third|gpt|claude|anthropic|sonnet|opus|haiku/i;
export const GEMINI_FAMILY_RE = /gemini|orchestrator|neon|carbon|helium|hydrogen|argon/i;
export const INTERNAL_MODEL_RE = /tab_|chat_\d+/i;
const WEEKLY_WINDOW_RE = /7d|week/i;

/**
 * Matches all 6 terminal OAuth refresh error literals emitted by Rust
 * `core/src/telemetry/mod.rs::is_terminal_oauth_refresh_error` (plus short
 * "expired or revoked" phrasing) so UI cards & recovery flows agree with Rust.
 */
export function isTerminalOAuthRefreshReason(reason?: string | null): boolean {
  if (!reason) {
    return false;
  }
  const lower = reason.toLowerCase();
  return (
    lower.includes('invalid_grant') ||
    lower.includes('token has been expired or revoked') ||
    lower.includes('expired or revoked') ||
    lower.includes('unauthorized_client') ||
    lower.includes('invalid_client') ||
    lower.includes('token endpoint rejected grant (400)') ||
    lower.includes('token endpoint rejected grant (401)')
  );
}

export interface LiveTierIdentity {
  tierName: string | null;
  tierId: string | null;
}

interface AccountAlertState {
  isError: boolean;
  errorMessage?: string;
}

export interface BuildCardsOptions {
  activeEmailRaw: string;
  localData: LocalQuotaData | null;
  pendingEmailRaw?: string;
  list: ListResponse | null;
  switchingAccountId?: string | null;
  localDataAt: number;
  accountLabels?: Record<string, string>;
}

function normalizeEmail(raw?: string | null): string {
  return (raw ?? '').trim().toLowerCase();
}

function toClampedPercent(remainingFraction: number): number {
  if (!Number.isFinite(remainingFraction)) {
    return 0;
  }
  const scaled = remainingFraction * 100 + 1e-6;
  return Math.floor(Math.min(100, Math.max(0, scaled)));
}

function toClampedWholePercent(pct: number): number {
  if (!Number.isFinite(pct)) {
    return 0;
  }
  return Math.min(100, Math.max(0, Math.round(pct)));
}

function extractScalarFallbackPools(quota?: QuotaView | null): QuotaSummaryGroup[] {
  if (!quota || quota.is_forbidden) {
    return [];
  }

  const pools: QuotaSummaryGroup[] = [];
  if (typeof quota.gemini_pct === 'number' && Number.isFinite(quota.gemini_pct)) {
    pools.push({
      shortName: 'Gemini',
      name: 'Gemini Models',
      fiveHour: {
        bucketId: 'gemini-5h',
        window: '5h',
        percentage: toClampedWholePercent(quota.gemini_pct),
        resetTime: '',
      },
    });
  }
  if (typeof quota.claude_pct === 'number' && Number.isFinite(quota.claude_pct)) {
    pools.push({
      shortName: 'Claude / 3P',
      name: 'Claude and GPT models',
      fiveHour: {
        bucketId: '3p-5h',
        window: '5h',
        percentage: toClampedWholePercent(quota.claude_pct),
        resetTime: '',
      },
    });
  }
  return pools;
}

function classifyBucketFamily(
  groupLabel: string,
  bucketIds: readonly string[],
): 'Claude / 3P' | 'Gemini' {
  const isThirdParty =
    THIRD_PARTY_RE.test(groupLabel) || bucketIds.some((id) => THIRD_PARTY_RE.test(id));
  return isThirdParty ? 'Claude / 3P' : 'Gemini';
}

function retainLowestBucket(
  existing: QuotaWindowBucket | undefined,
  candidate: QuotaWindowBucket,
): QuotaWindowBucket {
  if (!existing || candidate.percentage < existing.percentage) {
    return candidate;
  }
  return existing;
}

function earliestResetIso(groups: readonly QuotaSummaryGroup[] | undefined): string {
  if (!groups || groups.length === 0) {
    return '';
  }

  const nowMs = Date.now();
  let earliestDepletedMs = Number.POSITIVE_INFINITY;
  let earliestDepletedIso = '';
  let earliestAnyMs = Number.POSITIVE_INFINITY;
  let earliestAnyIso = '';

  for (const group of groups) {
    const windows = [group.fiveHour, group.weekly];
    for (const bucket of windows) {
      if (!bucket || !bucket.resetTime) {
        continue;
      }

      const resetMs = Date.parse(bucket.resetTime);
      if (Number.isNaN(resetMs) || resetMs <= nowMs) {
        continue;
      }

      if (resetMs < earliestAnyMs) {
        earliestAnyMs = resetMs;
        earliestAnyIso = bucket.resetTime;
      }

      if (bucket.percentage < 100 && resetMs < earliestDepletedMs) {
        earliestDepletedMs = resetMs;
        earliestDepletedIso = bucket.resetTime;
      }
    }
  }

  return earliestDepletedIso || earliestAnyIso;
}

function extractLiveTierIdentity(hubUser: HubUserStatusPayload | undefined): LiveTierIdentity {
  const tier = parseUserTier(hubUser?.userTier);
  return {
    tierName: tier.name,
    tierId: tier.id,
  };
}

/**
 * Resolves the effective `(tierName, tierId)` identity for an account across Sidebar,
 * Status Bar Hover, QuickPick, and Command Palette pickers.
 *
 * When live `agy --hub` `localData` matches `account.email` and reports a non-empty tier,
 * it takes precedence while guarding both halves of `(tierName, tierId)` symmetrically so
 * ID-only or name-only live updates never inherit stale, mismatched vault metadata.
 */
export function resolveEffectiveTierIdentity(
  account: AccountView,
  localData?: LocalQuotaData | null,
): LiveTierIdentity {
  const vaultName = account.quota?.subscription_tier?.trim() || null;
  const vaultId = account.quota?.subscription_tier_id?.trim() || null;

  const hubEmail = normalizeEmail(localData?.userStatus?.email);
  const isHubMatch = Boolean(hubEmail && normalizeEmail(account.email) === hubEmail);
  if (!isHubMatch) {
    return { tierName: vaultName, tierId: vaultId };
  }

  const liveTier = parseUserTier(localData?.userStatus?.userTier);
  const liveName = liveTier.name?.trim() || null;
  const liveId = liveTier.id?.trim() || null;
  if (!liveName && !liveId) {
    return { tierName: vaultName, tierId: vaultId };
  }

  const sameName = Boolean(
    liveName && vaultName && liveName.toLowerCase() === vaultName.toLowerCase(),
  );
  const sameId = Boolean(liveId && vaultId && liveId.toLowerCase() === vaultId.toLowerCase());

  return {
    tierId: liveId ?? (sameName ? vaultId : null),
    tierName: liveName ?? (sameId ? vaultName : null),
  };
}

function extractLiveHubFallbackPools(localData: LocalQuotaData | null): QuotaSummaryGroup[] {
  const modelConfigs = localData?.userStatus?.cascadeModelConfigData?.clientModelConfigs ?? [];
  let geminiFiveHour: QuotaWindowBucket | undefined;
  let thirdPartyFiveHour: QuotaWindowBucket | undefined;

  for (const cfg of modelConfigs) {
    const fraction = cfg.quotaInfo?.remainingFraction;
    if (fraction === undefined) {
      continue;
    }

    const signature = [cfg.label, cfg.modelId, cfg.modelOrAlias?.model].filter(Boolean).join(' ');
    if (INTERNAL_MODEL_RE.test(signature)) {
      continue;
    }

    const percentage = toClampedPercent(fraction);
    const resetTime = cfg.quotaInfo?.resetTime ?? '';

    if (THIRD_PARTY_RE.test(signature)) {
      thirdPartyFiveHour = retainLowestBucket(thirdPartyFiveHour, {
        bucketId: '3p-5h',
        window: '5h',
        percentage,
        resetTime,
      });
    } else if (GEMINI_FAMILY_RE.test(signature)) {
      geminiFiveHour = retainLowestBucket(geminiFiveHour, {
        bucketId: 'gemini-5h',
        window: '5h',
        percentage,
        resetTime,
      });
    }
  }

  const pools: QuotaSummaryGroup[] = [];
  if (geminiFiveHour) {
    pools.push({
      shortName: 'Gemini',
      name: 'Gemini Models',
      fiveHour: geminiFiveHour,
    });
  }
  if (thirdPartyFiveHour) {
    pools.push({
      shortName: 'Claude / 3P',
      name: 'Claude and GPT models',
      fiveHour: thirdPartyFiveHour,
    });
  }
  return pools;
}

function resolveAccountAlert(account: AccountView): AccountAlertState {
  if (account.banned) {
    return {
      isError: true,
      errorMessage: account.appeal_url
        ? 'Account suspended · Appeal required'
        : 'Account suspended by Google',
    };
  }
  if (account.validation_blocked) {
    return { isError: true, errorMessage: 'Validation required · Verify Google account' };
  }
  if (account.quota?.is_forbidden) {
    if (isTerminalOAuthRefreshReason(account.quota.forbidden_reason)) {
      return { isError: true, errorMessage: 'Session expired · Re-authentication required' };
    }
    return { isError: true, errorMessage: 'Access forbidden · Re-authentication required' };
  }
  return { isError: false };
}

function compareAccountCards(left: AccountCard, right: AccountCard): number {
  if (left.isActive !== right.isActive) {
    return left.isActive ? -1 : 1;
  }

  return left.email.localeCompare(right.email);
}

function resolveCardTimestamp(
  isHubMatch: boolean,
  hubFetchedAtMs: number,
  vaultQuotaEpochSecs?: number,
): number {
  if (isHubMatch && hubFetchedAtMs > 0) {
    return hubFetchedAtMs;
  }
  return vaultQuotaEpochSecs ? vaultQuotaEpochSecs * 1_000 : 0;
}

/** Collapse raw sidecar quota groups into merged, sorted Gemini-first 5h/weekly summaries. */
export function convertRustGroupsToSummary(rawGroups?: QuotaGroup[]): QuotaSummaryGroup[] {
  if (!rawGroups || rawGroups.length === 0) {
    return [];
  }

  const byPool = new Map<'Gemini' | 'Claude / 3P', QuotaSummaryGroup>();

  for (const group of rawGroups) {
    const shortName = classifyBucketFamily(
      group.display_name,
      group.buckets.map((bucket) => bucket.bucket_id),
    );

    let fiveHour: QuotaWindowBucket | undefined;
    let weekly: QuotaWindowBucket | undefined;

    for (const raw of group.buckets) {
      const mapped: QuotaWindowBucket = {
        description: raw.display_name,
        resetTime: raw.reset_time || '',
        percentage: toClampedPercent(raw.remaining_fraction),
        window: raw.window,
        bucketId: raw.bucket_id,
      };

      if (WEEKLY_WINDOW_RE.test(raw.window) || WEEKLY_WINDOW_RE.test(raw.bucket_id)) {
        weekly = retainLowestBucket(weekly, mapped);
      } else {
        fiveHour = retainLowestBucket(fiveHour, mapped);
      }
    }

    if (!fiveHour && !weekly) {
      continue;
    }

    const existing = byPool.get(shortName);
    if (!existing) {
      byPool.set(shortName, {
        weekly,
        fiveHour,
        shortName,
        name: group.display_name,
      });
    } else {
      if (fiveHour) {
        existing.fiveHour = retainLowestBucket(existing.fiveHour, fiveHour);
      }
      if (weekly) {
        existing.weekly = retainLowestBucket(existing.weekly, weekly);
      }
    }
  }

  const summaries = Array.from(byPool.values());
  summaries.sort((left, right) => {
    const leftWeight = THIRD_PARTY_RE.test(left.shortName) ? 1 : 0;
    const rightWeight = THIRD_PARTY_RE.test(right.shortName) ? 1 : 0;
    return leftWeight - rightWeight;
  });

  return summaries;
}

/** Build the ordered sidebar `AccountCard` list from vault records and live Hub telemetry. */
export function buildAccountCardsFromRust(input: BuildCardsOptions): AccountCard[] {
  const vaultAccounts = input.list?.accounts ?? [];
  const hubUser = input.localData?.userStatus;
  const hubEmail = normalizeEmail(hubUser?.email);
  const resolvedActiveEmail = normalizeEmail(input.activeEmailRaw) || hubEmail;
  const pendingEmail = normalizeEmail(input.pendingEmailRaw);

  const liveTier = extractLiveTierIdentity(hubUser);
  const fallbackPools = extractLiveHubFallbackPools(input.localData);

  const builtCards: AccountCard[] = [];
  let hubAccountMatchedInVault = false;

  for (const account of vaultAccounts) {
    const emailNorm = normalizeEmail(account.email);
    const isHubMatch = Boolean(hubEmail && emailNorm === hubEmail);
    if (isHubMatch) {
      hubAccountMatchedInVault = true;
    }

    const isActive = resolvedActiveEmail
      ? emailNorm === resolvedActiveEmail
      : account.active_on.length > 0;

    const storedPools = convertRustGroupsToSummary(account.quota?.groups);
    const scalarPools =
      storedPools.length === 0 ? extractScalarFallbackPools(account.quota) : [];
    const quotaGroups =
      storedPools.length > 0
        ? storedPools
        : scalarPools.length > 0
          ? scalarPools
          : isHubMatch
            ? fallbackPools
            : [];

    const alert = resolveAccountAlert(account);
    const isTransitioning = isActive && pendingEmail.length > 0 && pendingEmail !== emailNorm;
    const isPendingTarget =
      account.id === input.switchingAccountId ||
      (!isActive && pendingEmail.length > 0 && emailNorm === pendingEmail);

    const { tierId, tierName } = resolveEffectiveTierIdentity(account, input.localData);

    builtCards.push({
      tierId,
      tierName,
      id: account.id,
      email: account.email,
      label: input.accountLabels?.[emailNorm] || undefined,
      name: account.name ?? undefined,
      trackingId: account.id,
      isActive,
      isLocal: isHubMatch,
      isUntracked: false,
      isError: alert.isError,
      errorMessage: alert.errorMessage,
      banned: account.banned,
      validationBlocked: account.validation_blocked,
      hasValidationUrl: Boolean(account.validation_url),
      hasAppealUrl: Boolean(account.appeal_url),
      isTransitioning,
      pendingEmail: isTransitioning ? input.pendingEmailRaw : undefined,
      isPendingTarget,
      quotaGroups,
      resetTime: earliestResetIso(quotaGroups),
      dataTimestamp: resolveCardTimestamp(
        isHubMatch,
        input.localDataAt,
        account.quota?.last_updated,
      ),
    });
  }

  if (hubUser && hubEmail && !hubAccountMatchedInVault) {
    builtCards.push({
      ...liveTier,
      id: `local:${hubEmail}`,
      email: hubUser.email || hubEmail,
      label: input.accountLabels?.[hubEmail] || undefined,
      name: hubUser.name,
      isActive: true,
      isLocal: true,
      isUntracked: true,
      isError: false,
      quotaGroups: fallbackPools,
      resetTime: earliestResetIso(fallbackPools),
      dataTimestamp: input.localDataAt,
    });
  }

  builtCards.sort(compareAccountCards);
  return builtCards;
}

/**
 * Resolves the active account's live `5h` percentage for the monitored Auto-Switch pool
 * when local `agy --hub` telemetry (`localData`) matches `account.email` and is fresher than
 * (or fills in for a missing) persisted vault `QuotaSnapshot`.
 */
export function resolveLiveActivePoolPct(
  account: AccountView,
  localData: LocalQuotaData | null,
  localDataAt: number,
  pool: AutoSwitchPoolMode,
): number | undefined {
  const hubEmail = normalizeEmail(localData?.userStatus?.email);
  if (!hubEmail || hubEmail !== normalizeEmail(account.email)) {
    return undefined;
  }

  const hasStoredSnapshot =
    Boolean(account.quota) &&
    ((account.quota?.groups?.length ?? 0) > 0 ||
      account.quota?.gemini_pct != null ||
      account.quota?.claude_pct != null);
  const storedAtMs = (account.quota?.last_updated ?? 0) * 1_000;
  if (hasStoredSnapshot && localDataAt <= storedAtMs + 5_000) {
    return undefined;
  }

  const livePools = extractLiveHubFallbackPools(localData);
  if (livePools.length === 0) {
    return undefined;
  }

  const geminiPct = livePools.find((g) => g.shortName === 'Gemini')?.fiveHour?.percentage;
  const claudePct = livePools.find((g) => g.shortName === 'Claude / 3P')?.fiveHour?.percentage;

  if (pool === 'gemini') {
    return geminiPct;
  }
  if (pool === 'claude') {
    return claudePct;
  }

  const storedPools = convertRustGroupsToSummary(account.quota?.groups);
  const storedGeminiPct =
    storedPools.find((g) => g.shortName === 'Gemini')?.fiveHour?.percentage ??
    (!account.quota?.is_forbidden &&
    typeof account.quota?.gemini_pct === 'number' &&
    Number.isFinite(account.quota.gemini_pct)
      ? toClampedWholePercent(account.quota.gemini_pct)
      : undefined);
  const storedClaudePct =
    storedPools.find((g) => g.shortName === 'Claude / 3P')?.fiveHour?.percentage ??
    (!account.quota?.is_forbidden &&
    typeof account.quota?.claude_pct === 'number' &&
    Number.isFinite(account.quota.claude_pct)
      ? toClampedWholePercent(account.quota.claude_pct)
      : undefined);

  const effectiveGemini = geminiPct ?? storedGeminiPct;
  const effectiveClaude = claudePct ?? storedClaudePct;

  if (effectiveGemini !== undefined && effectiveClaude !== undefined) {
    return Math.min(effectiveGemini, effectiveClaude);
  }
  return effectiveGemini ?? effectiveClaude;
}
