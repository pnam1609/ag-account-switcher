/**
 * Pure Activity & Cost aggregation helpers (zero I/O, browser & Node safe).
 */

import type {
  ActivityBucketPoint,
  ActivityModelShare,
  ActivityRange,
  ActivitySummaryView,
  ActivityThreadItem,
} from '../core/types';
import { fmtShortDate, localDateKey } from '../shared/helpers';
import { resolveLiteLlmPricing } from './litellmPricing';

export interface PricingRate {
  input: number;
  output: number;
  cache: number;
  reasoning: number;
}

export interface TokenTurn {
  rid?: string;
  src?: 'm' | 's';
  inp: number;
  out: number;
  cache: number;
  reas: number;
  model: string;
  tsMs: number;
}

export interface CachedConvo {
  mtimeMs: number;
  title: string;
  turns: TokenTurn[];
}

const DAY_MS = 86_400_000;
const HOUR_MS = 3_600_000;
const WEEKDAY_LETTERS = ['S', 'M', 'T', 'W', 'T', 'F', 'S'];
const WEEKDAY_SHORT = ['Sun', 'Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat'];
const MONTH_SHORT = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];

export const DEFAULT_RATES: Record<string, PricingRate> = {
  opus: { input: 5, output: 25, cache: 0.5, reasoning: 25 },
  sonnet: { input: 3, output: 15, cache: 0.3, reasoning: 15 },
  haiku: { input: 0.8, output: 4, cache: 0.08, reasoning: 4 },
  'gemini-3-pro': { input: 2, output: 12, cache: 0.2, reasoning: 12 },
  'gemini-3-flash': { input: 0.5, output: 3, cache: 0.05, reasoning: 3 },
  'gemini-2-pro': { input: 1.25, output: 10, cache: 0.125, reasoning: 10 },
  'gemini-2-flash': { input: 0.3, output: 2.5, cache: 0.03, reasoning: 2.5 },
  'flash-lite': { input: 0.1, output: 0.4, cache: 0.01, reasoning: 0.4 },
  'gpt-oss': { input: 2.5, output: 10, cache: 0.25, reasoning: 10 },
};

const ZERO_RATE: PricingRate = { input: 0, output: 0, cache: 0, reasoning: 0 };

const PLACEHOLDER_MODELS: Record<string, string> = {
  MODEL_PLACEHOLDER_M7: 'gemini-3-pro',
  MODEL_PLACEHOLDER_M8: 'gemini-3-pro',
  MODEL_PLACEHOLDER_M9: 'gemini-3-pro-image',
  MODEL_PLACEHOLDER_M12: 'claude-opus-4.5',
  MODEL_PLACEHOLDER_M18: 'gemini-3-flash',
  MODEL_PLACEHOLDER_M26: 'claude-opus-4.6',
  MODEL_PLACEHOLDER_M35: 'claude-sonnet-4.6',
  MODEL_PLACEHOLDER_M36: 'gemini-3.1-pro',
  MODEL_PLACEHOLDER_M37: 'gemini-3.1-pro',
  MODEL_PLACEHOLDER_M47: 'gemini-3-flash',
};

export function resolveRawModelId(raw: string): string {
  return (
    PLACEHOLDER_MODELS[raw] ??
    raw.replace(/^MODEL_(?:GOOGLE|ANTHROPIC|OPENAI)_/i, '').toLowerCase().replace(/_/g, '-')
  );
}

export function classifyModel(raw: string): { displayName: string; family: 'gemini' | 'claude' | 'other' } {
  const id = resolveRawModelId(raw);
  const verMatch = id.match(/(?:opus|sonnet|haiku|gemini)[-\s](\d+(?:[.-]\d+)?)/i);
  const ver = verMatch ? ` ${verMatch[1].replace('-', '.')}` : '';
  if (/claude|opus|sonnet|haiku/i.test(id)) {
    const sub = /opus/i.test(id) ? 'Opus' : /haiku/i.test(id) ? 'Haiku' : /sonnet/i.test(id) ? 'Sonnet' : '';
    return { displayName: `Claude${sub ? ` ${sub}` : ''}${ver}`.trim(), family: 'claude' };
  }
  if (/gemini/i.test(id)) {
    const sub = /flash[-\s]?lite/i.test(id) ? 'Flash Lite' : /flash/i.test(id) ? 'Flash' : /pro/i.test(id) ? 'Pro' : '';
    return { displayName: `Gemini${ver}${sub ? ` ${sub}` : ''}`.trim(), family: 'gemini' };
  }
  if (/gpt/i.test(id)) return { displayName: 'GPT-OSS 120B', family: 'other' };
  const clean = id.replace(/^models[/\-_]/i, '').replace(/[-_]+/g, ' ').trim();
  return { displayName: clean ? clean.replace(/\b\w/g, (c) => c.toUpperCase()) : 'Unknown', family: 'other' };
}

function matchPricingFamilyKey(lower: string): string | null {
  if (lower.includes('opus')) return 'opus';
  if (lower.includes('haiku')) return 'haiku';
  if (lower.includes('sonnet')) return 'sonnet';
  if (lower.includes('flash-lite') || lower.includes('flash lite')) return 'flash-lite';
  const is25 = lower.includes('2.5') || lower.includes('2_5');
  if (lower.includes('flash')) return is25 ? 'gemini-2-flash' : 'gemini-3-flash';
  if (lower.includes('gemini') || lower.includes('pro')) return is25 ? 'gemini-2-pro' : 'gemini-3-pro';
  if (lower.includes('gpt')) return 'gpt-oss';
  return null;
}

export function resolvePricingRate(
  rawModel: string,
  displayName: string,
  rates: Record<string, PricingRate>,
  explicitUserKeys?: ReadonlySet<string>,
): PricingRate {
  const modelId = resolveRawModelId(rawModel);
  const lower = `${modelId} ${displayName}`.toLowerCase();
  if (lower.includes('checkpoint')) return ZERO_RATE;

  // 1. Explicit user `antigravitySwitcher.modelPricing` overrides ALWAYS win over remote LiteLLM catalog
  const modelIdLower = modelId.toLowerCase();
  const displayLower = displayName.toLowerCase();
  const directKey = [
    modelIdLower,
    displayLower,
    modelIdLower.replace(/(\d+)-(\d+)(?!-)/, '$1.$2'),
    displayLower.replace(/\s+/g, '-'),
  ].find((k) => rates[k] !== undefined);
  const familyKey = matchPricingFamilyKey(lower);
  if (directKey && (!DEFAULT_RATES[directKey] || explicitUserKeys?.has(directKey))) {
    return rates[directKey];
  }
  if (
    familyKey &&
    rates[familyKey] &&
    (explicitUserKeys
      ? explicitUserKeys.has(familyKey)
      : DEFAULT_RATES[familyKey]?.input !== rates[familyKey].input ||
        DEFAULT_RATES[familyKey]?.output !== rates[familyKey].output ||
        DEFAULT_RATES[familyKey]?.cache !== rates[familyKey].cache)
  ) {
    return rates[familyKey];
  }

  // 2. Remote LiteLLM catalog
  const lite = resolveLiteLlmPricing(modelId) ?? resolveLiteLlmPricing(displayName);
  if (lite) {
    return {
      input: lite.inputCostPerToken * 1e6,
      output: lite.outputCostPerToken * 1e6,
      cache: (lite.cacheReadCostPerToken ?? lite.inputCostPerToken * 0.1) * 1e6,
      reasoning: (lite.reasoningCostPerToken ?? lite.outputCostPerToken) * 1e6,
    };
  }

  // 3. Bundled default rates
  if (familyKey) {
    return rates[familyKey] ?? DEFAULT_RATES[familyKey] ?? ZERO_RATE;
  }
  return ZERO_RATE;
}

export function aggregateActivity(
  convos: Record<string, CachedConvo>,
  range: ActivityRange,
  rates: Record<string, PricingRate>,
  now = new Date(),
  explicitUserKeys?: ReadonlySet<string>,
): ActivitySummaryView {
  const nowMs = now.getTime();
  const cutoffMs =
    range === '24h'
      ? nowMs - 24 * HOUR_MS
      : range === '7d'
        ? startOfDay(nowMs - 6 * DAY_MS)
        : range === '30d'
          ? startOfDay(nowMs - 29 * DAY_MS)
          : 0;

  let inputTokens = 0;
  let outputTokens = 0;
  let cacheTokens = 0;
  let reasoningTokens = 0;
  let estimatedCostUsd = 0;
  let cacheSavedUsd = 0;
  let apiTurns = 0;

  const filteredTurns: Array<TokenTurn & { costUsd: number }> = [];
  const modelMap = new Map<string, ActivityModelShare>();
  const threads: ActivityThreadItem[] = [];

  for (const [id, convo] of Object.entries(convos)) {
    let cTokens = 0;
    let cCost = 0;
    let cTurns = 0;
    let cUpdated = 0;
    const modelCounts = new Map<string, number>();

    for (const t of convo.turns) {
      if (cutoffMs > 0 && t.tsMs < cutoffMs) continue;
      const { displayName, family } = classifyModel(t.model);
      const rate = resolvePricingRate(t.model, displayName, rates, explicitUserKeys);
      const costUsd = (t.inp * rate.input + t.out * rate.output + t.cache * rate.cache + t.reas * rate.reasoning) / 1e6;
      const savedUsd = Math.max(0, (t.cache * (rate.input - rate.cache)) / 1e6);
      const total = t.inp + t.out + t.cache + t.reas;

      inputTokens += t.inp;
      outputTokens += t.out;
      cacheTokens += t.cache;
      reasoningTokens += t.reas;
      estimatedCostUsd += costUsd;
      cacheSavedUsd += savedUsd;
      apiTurns++;

      cTokens += total;
      cCost += costUsd;
      cTurns++;
      if (t.tsMs > cUpdated) cUpdated = t.tsMs;
      modelCounts.set(displayName, (modelCounts.get(displayName) ?? 0) + total);

      filteredTurns.push({ ...t, costUsd });
      const m = modelMap.get(displayName) ?? {
        family,
        displayName,
        tokens: 0,
        inputTokens: 0,
        outputTokens: 0,
        cacheTokens: 0,
        percentage: 0,
        costUsd: 0,
        turns: 0,
      };
      m.tokens += total;
      m.inputTokens += t.inp;
      m.outputTokens += t.out;
      m.cacheTokens += t.cache;
      m.costUsd += costUsd;
      m.turns++;
      modelMap.set(displayName, m);
    }

    if (cTurns > 0) {
      const primaryModel = [...modelCounts.entries()].sort((a, b) => b[1] - a[1])[0]?.[0] ?? 'Unknown';
      threads.push({
        id,
        title: convo.title || 'Conversation',
        updatedAtMs: cUpdated || convo.mtimeMs,
        tokens: cTokens,
        costUsd: roundUsd(cCost),
        turns: cTurns,
        primaryModel,
      });
    }
  }

  const totalTokens = inputTokens + outputTokens + cacheTokens + reasoningTokens;
  const models = [...modelMap.values()]
    .map((m) => ({
      ...m,
      costUsd: roundUsd(m.costUsd),
      percentage: totalTokens > 0 ? Math.round((m.tokens / totalTokens) * 1000) / 10 : 0,
    }))
    .sort((a, b) => b.tokens - a.tokens);

  threads.sort((a, b) => b.updatedAtMs - a.updatedAtMs);
  const { buckets, dateLabel } = buildBuckets(range, filteredTurns, now);

  return {
    range,
    dateLabel,
    totalTokens,
    inputTokens,
    outputTokens,
    cacheTokens,
    reasoningTokens,
    estimatedCostUsd: roundUsd(estimatedCostUsd),
    cacheSavedUsd: roundUsd(cacheSavedUsd),
    cacheHitPct: inputTokens + cacheTokens > 0 ? Math.round((cacheTokens / (inputTokens + cacheTokens)) * 100) : 0,
    apiTurns,
    activeThreads: threads.length,
    buckets,
    models,
    recentThreads: threads.slice(0, 20),
    scanning: false,
    error: null,
  };
}

function buildBuckets(
  range: ActivityRange,
  turns: Array<TokenTurn & { costUsd: number }>,
  now: Date,
): { buckets: ActivityBucketPoint[]; dateLabel: string } {
  const buckets: ActivityBucketPoint[] = [];
  const keyToIdx = new Map<string, number>();

  if (range === '24h') {
    const endHour = new Date(now.getFullYear(), now.getMonth(), now.getDate(), now.getHours()).getTime();
    for (let i = 23; i >= 0; i--) {
      const d = new Date(endHour - i * HOUR_MS);
      const hh = String(d.getHours()).padStart(2, '0');
      keyToIdx.set(`${localDateKey(d)}-${hh}`, buckets.length);
      buckets.push(emptyBucket(hh, `${fmtShortDate(localDateKey(d))}, ${hh}:00`, i === 0));
    }
    for (const t of turns) {
      const d = new Date(t.tsMs);
      const idx = keyToIdx.get(`${localDateKey(d)}-${String(d.getHours()).padStart(2, '0')}`);
      if (idx !== undefined) addToBucket(buckets[idx], t);
    }
    return { buckets, dateLabel: 'Last 24 hours' };
  }

  if (range === '7d' || range === '30d') {
    const days = range === '7d' ? 7 : 30;
    const todayStart = startOfDay(now.getTime());
    for (let i = days - 1; i >= 0; i--) {
      const d = new Date(todayStart - i * DAY_MS);
      const key = localDateKey(d);
      keyToIdx.set(key, buckets.length);
      const label = range === '7d' ? WEEKDAY_LETTERS[d.getDay()] : String(d.getDate());
      const fullLabel = range === '7d' ? `${WEEKDAY_SHORT[d.getDay()]}, ${fmtShortDate(key)}` : fmtShortDate(key);
      buckets.push(emptyBucket(label, fullLabel, i === 0));
    }
    for (const t of turns) {
      const idx = keyToIdx.get(localDateKey(new Date(t.tsMs)));
      if (idx !== undefined) addToBucket(buckets[idx], t);
    }
    return { buckets, dateLabel: range === '7d' ? 'Last 7 days' : 'Last 30 days' };
  }

  const monthKeys = [...new Set(turns.map((t) => localDateKey(new Date(t.tsMs)).slice(0, 7)))].sort();
  const currentMonth = localDateKey(now).slice(0, 7);
  if (monthKeys.length > 1) {
    for (const mk of monthKeys) {
      const [y, m] = mk.split('-');
      const mName = MONTH_SHORT[parseInt(m, 10) - 1] ?? m;
      keyToIdx.set(mk, buckets.length);
      buckets.push(emptyBucket(mName, `${mName} ${y}`, mk === currentMonth));
    }
    for (const t of turns) {
      const idx = keyToIdx.get(localDateKey(new Date(t.tsMs)).slice(0, 7));
      if (idx !== undefined) addToBucket(buckets[idx], t);
    }
    return { buckets, dateLabel: `All time · ${buckets[0].fullLabel} – ${buckets[buckets.length - 1].fullLabel}` };
  }

  const dayKeys = [...new Set(turns.map((t) => localDateKey(new Date(t.tsMs))))].sort();
  const todayKey = localDateKey(now);
  for (const dk of dayKeys) {
    keyToIdx.set(dk, buckets.length);
    buckets.push(emptyBucket(dk.slice(8), fmtShortDate(dk), dk === todayKey));
  }
  for (const t of turns) {
    const idx = keyToIdx.get(localDateKey(new Date(t.tsMs)));
    if (idx !== undefined) addToBucket(buckets[idx], t);
  }
  return { buckets, dateLabel: 'All time' };
}

function emptyBucket(label: string, fullLabel: string, isCurrent: boolean): ActivityBucketPoint {
  return {
    label,
    fullLabel,
    tokens: 0,
    inputTokens: 0,
    outputTokens: 0,
    cacheTokens: 0,
    costUsd: 0,
    turns: 0,
    isCurrent,
  };
}

function addToBucket(b: ActivityBucketPoint, t: TokenTurn & { costUsd: number }): void {
  b.tokens += t.inp + t.out + t.cache + t.reas;
  b.inputTokens += t.inp;
  b.outputTokens += t.out;
  b.cacheTokens += t.cache;
  b.costUsd = roundUsd(b.costUsd + t.costUsd);
  b.turns++;
}

function startOfDay(tsMs: number): number {
  const d = new Date(tsMs);
  return new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
}

function roundUsd(v: number): number {
  return Math.round(v * 10_000) / 10_000;
}
