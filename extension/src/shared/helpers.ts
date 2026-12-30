/**
 * Pure utility functions shared between Extension Host and Webview bundles.
 * Strictly environment-agnostic (zero Node or DOM dependencies).
 */

type MaybeText = string | null | undefined;

const MS_PER_MINUTE = 60_000;
const MINUTES_PER_HOUR = 60;
const MINUTES_PER_DAY = 24 * MINUTES_PER_HOUR;

const COMPACT_SPAN_RE = /^\d+[dhm](?:\s+\d+[hm])?$/i;
const ISO_DATE_PREFIX_RE = /^(\d{4})-(\d{2})-(\d{2})/;
const GEMINI_BUCKET_PREFIX_RE = /^gemini[-_]/i;

const SHORT_UTC_DATE_FMT = new Intl.DateTimeFormat('en-US', {
  day: 'numeric',
  month: 'short',
  timeZone: 'UTC',
});

// ─── Duration & Reset Countdown ───

/** Converts a positive millisecond span into a compact label (e.g. "2d 5h", "4h 12m", "35m"). */
export function formatDurationMs(ms: number): string {
  if (!Number.isFinite(ms) || ms <= 0) return '';
  const totalMinutes = Math.floor(ms / MS_PER_MINUTE);
  if (totalMinutes >= MINUTES_PER_DAY) {
    const days = Math.floor(totalMinutes / MINUTES_PER_DAY);
    const remHours = Math.floor((totalMinutes % MINUTES_PER_DAY) / MINUTES_PER_HOUR);
    return remHours > 0 ? `${days}d ${remHours}h` : `${days}d`;
  }
  const hours = Math.floor(totalMinutes / MINUTES_PER_HOUR);
  const minutes = totalMinutes % MINUTES_PER_HOUR;
  return hours > 0 ? `${hours}h ${minutes}m` : `${minutes}m`;
}

/** Computes a human-readable countdown until an ISO timestamp (or passes through pre-formatted spans). */
export function timeLeft(resetTimeStr: MaybeText): string {
  const text = typeof resetTimeStr === 'string' ? resetTimeStr.trim() : '';
  if (!text) return '';
  if (COMPACT_SPAN_RE.test(text)) return text;

  const targetEpoch = Date.parse(text);
  if (Number.isNaN(targetEpoch)) return '';

  const remainingMs = targetEpoch - Date.now();
  return remainingMs <= 0 ? 'Reset' : formatDurationMs(remainingMs);
}

// ─── Subscription Tier Classification & Quota Pool Matching ───

export type TierVariant =
  | 'default'
  | 'enterprise'
  | 'free'
  | 'payg'
  | 'plus'
  | 'pro'
  | 'team'
  | 'ultra';

export interface TierBadgeInfo {
  tooltip: string;
  label: string;
  variant: TierVariant;
}

interface TierMatchRule {
  readonly pattern: RegExp;
  readonly variant: TierVariant;
  readonly label: string;
}

const TIER_MATCH_RULES: ReadonlyArray<TierMatchRule> = [
  { pattern: /\bultra\b/, variant: 'ultra', label: 'Ultra' },
  { pattern: /\bpro\b/, variant: 'pro', label: 'Pro' },
  { pattern: /\bplus\b/, variant: 'plus', label: 'Plus' },
  { pattern: /team\s*premium/, variant: 'team', label: 'Team+' },
  { pattern: /\bteam\b|team\s*standard/, variant: 'team', label: 'Team' },
  { pattern: /\bpayg\b|pay\s*as\s*you\s*go/, variant: 'payg', label: 'PAYG' },
  { pattern: /enterprise|workspace/, variant: 'enterprise', label: 'Enterprise' },
  { pattern: /\b(?:free|starter)\b|^antigravity$/, variant: 'free', label: 'Free' },
];

export function formatTierBadge(name: MaybeText, tierId?: MaybeText): TierBadgeInfo | null {
  const displayName = typeof name === 'string' ? name.trim() : '';
  const idText = typeof tierId === 'string' ? tierId.trim() : '';
  if (!displayName && !idText) return null;

  const tooltip = displayName || idText;
  const searchCorpus = [idText, displayName]
    .filter(Boolean)
    .join(' ')
    .toLowerCase()
    .replace(/[_-]+/g, ' ');

  const matchedRule = TIER_MATCH_RULES.find((rule) => rule.pattern.test(searchCorpus));
  if (matchedRule) {
    return { label: matchedRule.label, variant: matchedRule.variant, tooltip };
  }

  if (/\bquota$/i.test(displayName)) {
    return { label: 'Free', variant: 'free', tooltip };
  }

  const normalized = tooltip.replace(/\s+(?:quota|tier)$/i, '').trim();
  const segments = normalized.split(/\s+/);
  const label = segments[segments.length - 1] || normalized;
  return { label, variant: 'default', tooltip };
}

export interface QuotaGroupLike {
  shortName?: string;
  name?: string;
  weekly?: { bucketId?: string };
  fiveHour?: { bucketId?: string };
}

export function isGeminiQuotaGroup(group: QuotaGroupLike): boolean {
  const displayFields = [group.name, group.shortName];
  if (displayFields.some((field) => typeof field === 'string' && /gemini/i.test(field))) {
    return true;
  }
  const bucketFields = [group.fiveHour?.bucketId, group.weekly?.bucketId];
  return bucketFields.some(
    (bucketId) => typeof bucketId === 'string' && GEMINI_BUCKET_PREFIX_RE.test(bucketId),
  );
}

export function pickGeminiQuotaGroup<T extends QuotaGroupLike>(
  groups: readonly T[] | null | undefined,
): T | null {
  if (!groups?.length) return null;
  return groups.find((entry) => isGeminiQuotaGroup(entry)) ?? null;
}

export interface CappedStringList {
  visible: string[];
  overflow: number;
  allUnique: string[];
}

export function dedupeAndCapStrings(
  items: readonly string[],
  maxVisible = 3,
): CappedStringList {
  const uniqueByLower = new Map<string, string>();
  for (const entry of items) {
    const cleaned = entry.trim();
    if (!cleaned) continue;
    const lowered = cleaned.toLowerCase();
    if (!uniqueByLower.has(lowered)) {
      uniqueByLower.set(lowered, cleaned);
    }
  }
  const allUnique = Array.from(uniqueByLower.values());
  const cap = Math.max(0, maxVisible);
  const visible = allUnique.slice(0, cap);
  return {
    visible,
    overflow: allUnique.length - visible.length,
    allUnique,
  };
}

// ─── Calendar Date Helpers ───

function padTwoDigits(value: number): string {
  return String(value).padStart(2, '0');
}

export function localDateKey(date: Date): string {
  return [
    date.getFullYear(),
    padTwoDigits(date.getMonth() + 1),
    padTwoDigits(date.getDate()),
  ].join('-');
}

export function fmtShortDate(iso: string): string {
  const parsed = ISO_DATE_PREFIX_RE.exec(iso);
  if (!parsed) return iso;
  const year = Number(parsed[1]);
  const month = Number(parsed[2]);
  const day = Number(parsed[3]);
  if (month < 1 || month > 12 || day < 1 || day > 31) return iso;
  return SHORT_UTC_DATE_FMT.format(new Date(Date.UTC(year, month - 1, day)));
}

// ─── Type Guards & Error Extraction ───

export function isRecord(value: unknown): value is Record<string, unknown> {
  return value !== null && typeof value === 'object' && !Array.isArray(value);
}

export function errorMessage(cause: unknown): string {
  if (cause instanceof Error) return cause.message;
  return typeof cause === 'string' ? cause : String(cause);
}

// ─── Escaping Utilities ───

const HTML_ENTITY_TABLE = new Map<string, string>([
  ['&', '&amp;'],
  ['<', '&lt;'],
  ['>', '&gt;'],
  ['"', '&quot;'],
  ["'", '&#39;'],
]);

export function escHtml(text: string): string {
  return String(text).replace(/[&<>"']/g, (ch) => HTML_ENTITY_TABLE.get(ch) ?? ch);
}

const MARKDOWN_ESCAPE_TABLE = new Map<string, string>([
  ['\\', '\\\\'],
  ['|', '\\|'],
  ['`', '\\`'],
  ['[', '\\['],
  [']', '\\]'],
  ['(', '\\('],
  [')', '\\)'],
  ['*', '\\*'],
  ['_', '\\_'],
  ['<', '&lt;'],
  ['>', '&gt;'],
]);

export function escapeMarkdownText(input: string): string {
  return input
    .replace(/\r?\n/g, ' ')
    .replace(/[\\|`[\]()*_<>]/g, (ch) => MARKDOWN_ESCAPE_TABLE.get(ch) ?? ch);
}
