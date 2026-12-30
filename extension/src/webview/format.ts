/**
 * Browser-safe display formatters and quota pool helpers for the Minimal Webview.
 */

import type { AccountCard, QuotaSummaryGroup, QuotaWindowBucket } from '../core/types';
import { escHtml, formatTierBadge, isGeminiQuotaGroup, type TierVariant } from '../shared/helpers';

export { escHtml };

type MaybeNumber = number | null | undefined;
type MaybeText = string | null | undefined;

const PREFORMATTED_COUNTDOWN_RE = /^\d+[dhm](?:\s+\d+[hm])?$/i;
const CLAUDE_LABEL_RE = /claude|anthropic|3p/i;
const CLAUDE_BUCKET_RE = /^(?:claude|anthropic|third[-_]?party)/i;
const MAX_TIER_BADGE_LEN = 12;

const integerFormatter = new Intl.NumberFormat(undefined, {
  maximumFractionDigits: 0,
});

function createUsdFormatter(maxFractionDigits: number): Intl.NumberFormat {
  return new Intl.NumberFormat(undefined, {
    currency: 'USD',
    maximumFractionDigits: maxFractionDigits,
    minimumFractionDigits: 2,
    style: 'currency',
  });
}

const standardUsdFormatter = createUsdFormatter(2);
const microUsdFormatter = createUsdFormatter(4);

interface CompactTier {
  readonly floor: number;
  readonly divisor: number;
  readonly fractionDigits: number;
  readonly unit: string;
}

const COMPACT_NUMBER_TIERS: ReadonlyArray<CompactTier> = [
  { floor: 1_000_000_000, divisor: 1_000_000_000, fractionDigits: 2, unit: 'B' },
  { floor: 1_000_000, divisor: 1_000_000, fractionDigits: 1, unit: 'M' },
  { floor: 10_000, divisor: 1_000, fractionDigits: 0, unit: 'K' },
  { floor: 1_000, divisor: 1_000, fractionDigits: 1, unit: 'K' },
];

interface RelativeUnitSpec {
  readonly minSeconds: number;
  readonly secondsPerUnit: number;
  readonly suffix: string;
}

const RELATIVE_TIME_UNITS: ReadonlyArray<RelativeUnitSpec> = [
  { minSeconds: 86_400, secondsPerUnit: 86_400, suffix: 'd' },
  { minSeconds: 3_600, secondsPerUnit: 3_600, suffix: 'h' },
  { minSeconds: 60, secondsPerUnit: 60, suffix: 'm' },
  { minSeconds: 10, secondsPerUnit: 1, suffix: 's' },
];

function finiteOrZero(raw: MaybeNumber): number {
  if (raw == null) return 0;
  const numeric = Number(raw);
  return Number.isFinite(numeric) ? numeric : 0;
}

function twoDigit(value: number): string {
  return String(value).padStart(2, '0');
}

export function clampPct(value: MaybeNumber): number {
  const rounded = Math.round(finiteOrZero(value));
  if (rounded <= 0) return 0;
  if (rounded >= 100) return 100;
  return rounded;
}

export function fmtInt(value: MaybeNumber): string {
  return integerFormatter.format(Math.round(finiteOrZero(value)));
}

export function fmtCompactNum(value: MaybeNumber): string {
  const amount = finiteOrZero(value);
  if (amount <= 0) return '0';
  const tier = COMPACT_NUMBER_TIERS.find((spec) => amount >= spec.floor);
  if (tier) {
    return `${(amount / tier.divisor).toFixed(tier.fractionDigits)}${tier.unit}`;
  }
  return integerFormatter.format(Math.round(amount));
}

export function fmtUsd(usd: MaybeNumber): string {
  const amount = finiteOrZero(usd);
  if (amount <= 0) return standardUsdFormatter.format(0);
  return amount < 0.01 ? microUsdFormatter.format(amount) : standardUsdFormatter.format(amount);
}

export function formatCountdown(resetTimeStr: MaybeText): string {
  const text = typeof resetTimeStr === 'string' ? resetTimeStr.trim() : '';
  if (!text) return '';
  if (PREFORMATTED_COUNTDOWN_RE.test(text)) return text;

  const targetEpoch = Date.parse(text);
  if (Number.isNaN(targetEpoch)) return '';
  const remainingMs = targetEpoch - Date.now();
  if (remainingMs <= 0) return '';

  const minutesTotal = Math.max(1, Math.floor(remainingMs / 60_000));
  const days = Math.floor(minutesTotal / 1_440);
  const hours = Math.floor((minutesTotal % 1_440) / 60);
  const minutes = minutesTotal % 60;

  if (days > 0) {
    return hours > 0 ? `${days}d ${twoDigit(hours)}h` : `${days}d`;
  }
  if (hours > 0) {
    return `${hours}h ${twoDigit(minutes)}m`;
  }
  return `${minutes}m`;
}

export function formatRelativeUpdated(tsMs: MaybeNumber): string {
  if (typeof tsMs !== 'number' || !Number.isFinite(tsMs) || tsMs === 0) {
    return 'Not synced yet';
  }
  const elapsedSeconds = Math.max(0, Math.floor((Date.now() - tsMs) / 1_000));
  const spec = RELATIVE_TIME_UNITS.find((entry) => elapsedSeconds >= entry.minSeconds);
  if (!spec) return 'Updated just now';
  return `Updated ${Math.floor(elapsedSeconds / spec.secondsPerUnit)}${spec.suffix} ago`;
}

export interface NormalizedTier {
  tooltip: string;
  label: string;
  variant: TierVariant;
}

export function normalizeTier(tierName: MaybeText, tierId?: MaybeText): NormalizedTier {
  const badge = formatTierBadge(tierName, tierId);
  if (!badge) {
    return { label: 'Free', tooltip: 'Free plan', variant: 'free' };
  }
  return {
    label: badge.label.slice(0, MAX_TIER_BADGE_LEN),
    tooltip: badge.tooltip,
    variant: badge.variant,
  };
}

export function isGeminiPool(group: QuotaSummaryGroup): boolean {
  return isGeminiQuotaGroup(group);
}

export function isClaudePool(group: QuotaSummaryGroup): boolean {
  const labels = [group.shortName, group.name];
  if (labels.some((item) => typeof item === 'string' && CLAUDE_LABEL_RE.test(item))) {
    return true;
  }
  const bucketIds = [group.fiveHour?.bucketId, group.weekly?.bucketId];
  return bucketIds.some((id) => typeof id === 'string' && CLAUDE_BUCKET_RE.test(id));
}

export interface QuotaPoolPair {
  gemini: QuotaSummaryGroup | null;
  claude: QuotaSummaryGroup | null;
}

export function pickQuotaPools(
  groups: readonly QuotaSummaryGroup[] | undefined,
): QuotaPoolPair {
  if (!Array.isArray(groups) || groups.length === 0) {
    return { gemini: null, claude: null };
  }
  const gemini = groups.find((entry) => isGeminiPool(entry)) ?? null;
  const others = groups.filter((entry) => entry !== gemini);
  const claude = others.find((entry) => isClaudePool(entry)) ?? others[0] ?? null;
  return { gemini, claude };
}

export function isBucketLow(bucket: QuotaWindowBucket | undefined, threshold: number): boolean {
  return bucket !== undefined && clampPct(bucket.percentage) <= threshold;
}

export function formatCardCredits(card: AccountCard): string | null {
  const creditAmount = [card.aiCredits, card.promptCredits].find(
    (entry): entry is number => typeof entry === 'number' && Number.isFinite(entry),
  );
  return creditAmount === undefined ? null : `${fmtInt(creditAmount)} credits`;
}

export function buildCardContextAttr(trackingId: string | undefined): string {
  if (!trackingId) return '';
  const serialized = JSON.stringify({
    accountId: trackingId,
    preventDefaultContextMenuItems: true,
    webviewSection: 'accountCard',
  });
  return ` data-vscode-context="${escHtml(serialized)}"`;
}
