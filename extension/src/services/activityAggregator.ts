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
import { redactSecrets } from '../utils/redact';
import { resolveLiteLlmPricing } from './litellmPricing';

export interface PricingRate {
  input: number;
  output: number;
  cache: number;
  cacheWrite?: number;
  reasoning: number;
}

export interface TokenTurn {
  rid?: string;
  src?: 'm' | 's';
  inp: number;
  out: number;
  cache: number;
  cacheWrite?: number;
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
  opus: { input: 5, output: 25, cache: 0.5, cacheWrite: 6.25, reasoning: 25 },
  sonnet: { input: 3, output: 15, cache: 0.3, cacheWrite: 3.75, reasoning: 15 },
  haiku: { input: 1, output: 5, cache: 0.1, cacheWrite: 1.25, reasoning: 5 },
  'gemini-3-pro': { input: 2, output: 12, cache: 0.2, cacheWrite: 2.5, reasoning: 12 },
  'gemini-3-flash': { input: 0.5, output: 3, cache: 0.05, cacheWrite: 0.625, reasoning: 3 },
  'gemini-2-pro': { input: 1.25, output: 10, cache: 0.125, cacheWrite: 1.5625, reasoning: 10 },
  'gemini-2-flash': { input: 0.3, output: 2.5, cache: 0.03, cacheWrite: 0.375, reasoning: 2.5 },
  'flash-lite': { input: 0.1, output: 0.4, cache: 0.01, cacheWrite: 0.125, reasoning: 0.4 },
  'gpt-oss': { input: 2.5, output: 10, cache: 0.25, cacheWrite: 3.125, reasoning: 10 },
};

const ZERO_RATE: PricingRate = { input: 0, output: 0, cache: 0, cacheWrite: 0, reasoning: 0 };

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
  const mapped = PLACEHOLDER_MODELS[raw];
  if (mapped) {
    return mapped;
  }
  const normalized = raw
    .trim()
    .replace(/^MODEL_(?:GOOGLE|ANTHROPIC|OPENAI)_/i, '')
    .toLowerCase()
    .replace(/_/g, '-');
  if (/^orchestrator\b/i.test(normalized)) {
    if (normalized.includes('carbon')) return 'orchestrator-carbon';
    if (normalized.includes('neon')) return 'orchestrator-neon';
    if (normalized.includes('argon')) return 'orchestrator-argon';
    if (normalized.includes('helium')) return 'orchestrator-helium';
    if (normalized.includes('hydrogen')) return 'orchestrator-hydrogen';
    return 'orchestrator';
  }
  if (/(?:^|[\s\-/(])neon(?:$|[\s\-/)])/i.test(normalized)) return 'gemini-4-neon';
  if (/(?:^|[\s\-/(])carbon(?:$|[\s\-/)])/i.test(normalized)) return 'gemini-4-carbon';
  if (/(?:^|[\s\-/(])argon(?:$|[\s\-/)])/i.test(normalized)) return 'gemini-argon';
  if (/(?:^|[\s\-/(])helium(?:$|[\s\-/)])/i.test(normalized)) return 'gemini-helium';
  if (/(?:^|[\s\-/(])hydrogen(?:$|[\s\-/)])/i.test(normalized)) return 'gemini-4-hydrogen';
  return normalized;
}

export function classifyModel(raw: string): { displayName: string; family: 'gemini' | 'claude' | 'other' } {
  const id = resolveRawModelId(raw);
  const verMatch = id.match(/(?:opus|sonnet|haiku|gemini)[-\s](\d+(?:[.-]\d+)?)/i);
  const ver = verMatch ? ` ${verMatch[1].replace('-', '.')}` : '';
  if (/claude|opus|sonnet|haiku/i.test(id)) {
    const sub = /opus/i.test(id) ? 'Opus' : /haiku/i.test(id) ? 'Haiku' : /sonnet/i.test(id) ? 'Sonnet' : '';
    return { displayName: `Claude${sub ? ` ${sub}` : ''}${ver}`.trim(), family: 'claude' };
  }
  if (/orchestrator/i.test(id)) {
    if (id.includes('carbon')) return { displayName: 'Orchestrator (Carbon)', family: 'gemini' };
    if (id.includes('neon')) return { displayName: 'Orchestrator (Neon)', family: 'gemini' };
    if (id.includes('argon')) return { displayName: 'Orchestrator (Argon)', family: 'gemini' };
    if (id.includes('helium')) return { displayName: 'Orchestrator (Helium)', family: 'gemini' };
    if (id.includes('hydrogen')) return { displayName: 'Orchestrator (Hydrogen)', family: 'gemini' };
    return { displayName: 'Orchestrator', family: 'gemini' };
  }
  if (id.includes('neon')) return { displayName: 'Gemini Neon', family: 'gemini' };
  if (id.includes('carbon')) return { displayName: 'Gemini Carbon', family: 'gemini' };
  if (id.includes('argon')) return { displayName: 'Gemini Argon', family: 'gemini' };
  if (id.includes('helium')) return { displayName: 'Gemini Helium', family: 'gemini' };
  if (id.includes('hydrogen')) return { displayName: 'Gemini Hydrogen', family: 'gemini' };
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
  if (lower.includes('hydrogen') || lower.includes('flash-lite') || lower.includes('flash lite')) {
    return 'flash-lite';
  }
  if (lower.includes('helium')) return 'gemini-3-flash';
  const is25 = lower.includes('2.5') || lower.includes('2_5');
  if (lower.includes('flash')) return is25 ? 'gemini-2-flash' : 'gemini-3-flash';
  if (
    lower.includes('neon') ||
    lower.includes('carbon') ||
    lower.includes('argon') ||
    lower.includes('orchestrator')
  ) {
    return 'gemini-3-pro';
  }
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
  const rawLower = rawModel.trim().toLowerCase();
  const directKey = [
    rawLower,
    modelIdLower,
    displayLower,
    modelIdLower.replace(/(\d+)-(\d+)(?!-)/, '$1.$2'),
    displayLower.replace(/\s+/g, '-'),
  ].find((k) => k.length > 0 && rates[k] !== undefined);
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
        DEFAULT_RATES[familyKey]?.cache !== rates[familyKey].cache ||
        DEFAULT_RATES[familyKey]?.cacheWrite !== rates[familyKey].cacheWrite)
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
      cacheWrite: (lite.cacheWriteCostPerToken ?? lite.inputCostPerToken * 1.25) * 1e6,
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
  let cacheWriteTokens = 0;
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
      const cw = t.cacheWrite ?? 0;
      const cacheWriteRate = rate.cacheWrite ?? rate.input * 1.25;
      const costUsd =
        (t.inp * rate.input +
          t.out * rate.output +
          t.cache * rate.cache +
          cw * cacheWriteRate +
          t.reas * rate.reasoning) /
        1e6;
      const savedUsd = Math.max(0, (t.cache * (rate.input - rate.cache)) / 1e6);
      const total = t.inp + t.out + t.cache + cw + t.reas;

      inputTokens += t.inp;
      outputTokens += t.out;
      cacheTokens += t.cache;
      cacheWriteTokens += cw;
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

  const totalTokens = inputTokens + outputTokens + cacheTokens + cacheWriteTokens + reasoningTokens;
  const models = [...modelMap.values()]
    .map((m) => ({
      ...m,
      costUsd: roundUsd(m.costUsd),
      percentage: totalTokens > 0 ? Math.round((m.tokens / totalTokens) * 1000) / 10 : 0,
    }))
    .sort((a, b) => b.tokens - a.tokens);

  threads.sort((a, b) => b.updatedAtMs - a.updatedAtMs);
  const { buckets, dateLabel } = buildBuckets(range, filteredTurns, now);
  const promptTokens = inputTokens + cacheWriteTokens + cacheTokens;

  return {
    range,
    dateLabel,
    totalTokens,
    inputTokens,
    outputTokens,
    cacheTokens,
    cacheWriteTokens,
    reasoningTokens,
    estimatedCostUsd: roundUsd(estimatedCostUsd),
    cacheSavedUsd: roundUsd(cacheSavedUsd),
    cacheHitPct: promptTokens > 0 ? Math.round((cacheTokens / promptTokens) * 100) : 0,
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
  b.tokens += t.inp + t.out + t.cache + (t.cacheWrite ?? 0) + t.reas;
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

function sanitizeExportText(raw: string): string {
  const redacted = redactSecrets(raw || '');
  return redacted.replace(/[\u0000-\u0008\u000b\u000c\u000e-\u001f\u007f]/g, '').trim();
}

function csvCell(value: string | number | undefined | null): string {
  if (value === undefined || value === null) return '';
  if (typeof value === 'number') {
    return Number.isFinite(value) ? String(value) : '0';
  }
  let text = sanitizeExportText(value).replace(/\r?\n/g, ' ');
  // Neutralize spreadsheet formula injection (`=`, `+`, `-`, `@`, tab)
  if (/^[=+\-@\t]/.test(text)) {
    text = `'${text}`;
  }
  if (text.includes(',') || text.includes('"')) {
    return `"${text.replace(/"/g, '""')}"`;
  }
  return text;
}

/**
 * Serializes an `ActivitySummaryView` to a secret-redacted JSON export payload
 * suitable for saving via VS Code's native save dialog.
 */
export function buildActivityExportJson(
  summary: ActivitySummaryView,
  exportedAt = new Date(),
): string {
  const payload = {
    schema: 'ag-account-switcher-activity-v1',
    exportedAt: exportedAt.toISOString(),
    range: summary.range,
    dateLabel: sanitizeExportText(summary.dateLabel),
    summary: {
      totalTokens: summary.totalTokens,
      inputTokens: summary.inputTokens,
      outputTokens: summary.outputTokens,
      cacheTokens: summary.cacheTokens,
      cacheWriteTokens: summary.cacheWriteTokens ?? 0,
      reasoningTokens: summary.reasoningTokens,
      estimatedCostUsd: summary.estimatedCostUsd,
      cacheSavedUsd: summary.cacheSavedUsd,
      cacheHitPct: summary.cacheHitPct,
      apiTurns: summary.apiTurns,
      activeThreads: summary.activeThreads,
    },
    models: summary.models.map((m) => ({
      displayName: sanitizeExportText(m.displayName),
      family: m.family,
      tokens: m.tokens,
      inputTokens: m.inputTokens,
      outputTokens: m.outputTokens,
      cacheTokens: m.cacheTokens,
      percentage: m.percentage,
      costUsd: m.costUsd,
      turns: m.turns,
    })),
    buckets: summary.buckets.map((b) => ({
      label: sanitizeExportText(b.label),
      fullLabel: sanitizeExportText(b.fullLabel),
      tokens: b.tokens,
      inputTokens: b.inputTokens,
      outputTokens: b.outputTokens,
      cacheTokens: b.cacheTokens,
      costUsd: b.costUsd,
      turns: b.turns,
    })),
    recentThreads: summary.recentThreads.map((t) => ({
      id: sanitizeExportText(t.id),
      title: sanitizeExportText(t.title),
      primaryModel: sanitizeExportText(t.primaryModel),
      turns: t.turns,
      tokens: t.tokens,
      costUsd: t.costUsd,
      updatedAtIso:
        typeof t.updatedAtMs === 'number' && Number.isFinite(t.updatedAtMs) && t.updatedAtMs > 0
          ? new Date(t.updatedAtMs).toISOString()
          : '',
    })),
  };
  return `${JSON.stringify(payload, null, 2)}\n`;
}

/**
 * Serializes an `ActivitySummaryView` to RFC 4180 CSV with secret-redacted titles
 * and spreadsheet formula-injection neutralization.
 */
export function buildActivityExportCsv(summary: ActivitySummaryView): string {
  const rows: string[] = [
    'section,label,family_or_model,turns,tokens,input_tokens,output_tokens,cache_tokens,estimated_cost_usd,share_pct,updated_at',
    [
      'summary',
      summary.dateLabel || summary.range,
      summary.range,
      summary.apiTurns,
      summary.totalTokens,
      summary.inputTokens,
      summary.outputTokens,
      summary.cacheTokens,
      summary.estimatedCostUsd,
      summary.cacheHitPct,
      '',
    ]
      .map(csvCell)
      .join(','),
  ];

  for (const m of summary.models) {
    rows.push(
      [
        'model',
        m.displayName,
        m.family,
        m.turns,
        m.tokens,
        m.inputTokens,
        m.outputTokens,
        m.cacheTokens,
        m.costUsd,
        m.percentage,
        '',
      ]
        .map(csvCell)
        .join(','),
    );
  }

  for (const b of summary.buckets) {
    rows.push(
      [
        'bucket',
        b.fullLabel || b.label,
        summary.range,
        b.turns,
        b.tokens,
        b.inputTokens,
        b.outputTokens,
        b.cacheTokens,
        b.costUsd,
        '',
        '',
      ]
        .map(csvCell)
        .join(','),
    );
  }

  for (const t of summary.recentThreads) {
    const updatedAt =
      typeof t.updatedAtMs === 'number' && Number.isFinite(t.updatedAtMs) && t.updatedAtMs > 0
        ? new Date(t.updatedAtMs).toISOString()
        : '';
    rows.push(
      [
        'thread',
        t.title,
        t.primaryModel,
        t.turns,
        t.tokens,
        '',
        '',
        '',
        t.costUsd,
        '',
        updatedAt,
      ]
        .map(csvCell)
        .join(','),
    );
  }

  return `${rows.join('\n')}\n`;
}
