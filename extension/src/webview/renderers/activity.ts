/**
 * Activity & Cost Renderer — shared cleanly by both `data-surface="sidebar"` (Tab 2)
 * and `data-surface="explorer"` (full Editor panel).
 * Strict CSP compliance: zero inline style attributes, zero raw hex literals.
 * Bar heights use `.bh-0`..`.bh-100`; horizontal share meters use `.w-0`..`.w-100`.
 */

import type {
  ActivityBucketPoint,
  ActivityModelShare,
  ActivityRange,
  ActivitySummaryView,
  ActivityThreadItem,
} from '../../core/types';
import {
  clampPct,
  escHtml,
  fmtCompactNum,
  fmtInt,
  fmtUsd,
  formatRelativeUpdated,
} from '../format';
import { ICON_DOWNLOAD, ICON_EXTERNAL, ICON_REFRESH } from '../icons';
import type { WebviewSurface } from '../state';

const RANGES: ReadonlyArray<{ value: ActivityRange; label: string }> = [
  { value: '24h', label: '24h' },
  { value: '7d', label: '7d' },
  { value: '30d', label: '30d' },
  { value: 'all', label: 'All' },
];

const SIDEBAR_MAX_MODELS = 4;
const EXPLORER_MAX_MODELS = 20;
const SIDEBAR_MAX_THREADS = 3;
const EXPLORER_MAX_THREADS = 20;
const SIDEBAR_MAX_BUCKETS = 30;
const EXPLORER_MAX_BUCKETS = 60;

function renderRangeBar(activeRange: ActivityRange, dateLabel: string): string {
  const chips = RANGES.map(
    (r) =>
      `<button type="button" class="range-chip${activeRange === r.value ? ' is-active' : ''}" ` +
      `data-action="set-activity-range" data-range="${r.value}" ` +
      `aria-pressed="${activeRange === r.value ? 'true' : 'false'}">${r.label}</button>`,
  ).join('');

  return (
    `<div class="activity-range-bar" role="group" aria-label="Activity time range">` +
    `<div class="range-chips">${chips}</div>` +
    (dateLabel
      ? `<span class="range-date tabular-nums" title="${escHtml(dateLabel)}">${escHtml(dateLabel)}</span>`
      : '') +
    `</div>`
  );
}

function renderKpiGrid(activity: ActivitySummaryView): string {
  const ioTokens = Math.max(0, (activity.inputTokens || 0) + (activity.outputTokens || 0));
  const hitPct = Math.max(0, Math.min(100, Number(activity.cacheHitPct) || 0));
  const hitNote =
    hitPct >= 75 ? 'Optimal reuse' : hitPct >= 40 ? 'Steady reuse' : activity.totalTokens > 0 ? 'Warming cache' : 'No cache hits';
  const threadSub = `${fmtInt(activity.activeThreads)} active thread${activity.activeThreads !== 1 ? 's' : ''}`;
  const totalTokensVal = fmtCompactNum(activity.totalTokens);
  const totalTokensSub = `${fmtCompactNum(activity.cacheTokens)} cache · ${fmtCompactNum(ioTokens)} io`;
  const estCostVal = fmtUsd(activity.estimatedCostUsd);
  const estCostSub = `${fmtUsd(activity.cacheSavedUsd)} cache saved`;
  const cacheHitVal = `${hitPct.toFixed(1)}%`;
  const apiTurnsVal = fmtInt(activity.apiTurns);

  const hasSavings = (activity.cacheSavedUsd || 0) > 0;
  const hitPositive = hitPct >= 75;

  return (
    `<div class="kpi-grid">` +
    `<div class="kpi-card">` +
    `<div class="kpi-label">Total Tokens</div>` +
    `<div class="kpi-val tabular-nums" title="${escHtml(totalTokensVal)}">${escHtml(totalTokensVal)}</div>` +
    `<div class="kpi-sub tabular-nums" title="${escHtml(totalTokensSub)}">${escHtml(totalTokensSub)}</div>` +
    `</div>` +
    `<div class="kpi-card">` +
    `<div class="kpi-label">Est. Cost</div>` +
    `<div class="kpi-val tabular-nums" title="${escHtml(estCostVal)}">${escHtml(estCostVal)}</div>` +
    `<div class="kpi-sub tabular-nums${hasSavings ? ' is-positive' : ''}" title="${escHtml(estCostSub)}">${escHtml(estCostSub)}</div>` +
    `</div>` +
    `<div class="kpi-card">` +
    `<div class="kpi-label">Cache Hit</div>` +
    `<div class="kpi-val tabular-nums" title="${escHtml(cacheHitVal)}">${escHtml(cacheHitVal)}</div>` +
    `<div class="kpi-sub${hitPositive ? ' is-positive' : ''}" title="${escHtml(hitNote)}">${escHtml(hitNote)}</div>` +
    `</div>` +
    `<div class="kpi-card">` +
    `<div class="kpi-label">API Turns</div>` +
    `<div class="kpi-val tabular-nums" title="${escHtml(apiTurnsVal)}">${escHtml(apiTurnsVal)}</div>` +
    `<div class="kpi-sub tabular-nums" title="${escHtml(threadSub)}">${escHtml(threadSub)}</div>` +
    `</div>` +
    `</div>`
  );
}

function downsampleBuckets(
  buckets: readonly ActivityBucketPoint[],
  maxBuckets: number,
): ActivityBucketPoint[] {
  if (buckets.length <= maxBuckets) {
    return [...buckets];
  }
  const out: ActivityBucketPoint[] = [];
  const total = buckets.length;
  for (let i = 0; i < maxBuckets; i++) {
    const start = Math.floor((i * total) / maxBuckets);
    const end = Math.max(start + 1, Math.floor(((i + 1) * total) / maxBuckets));
    let tokens = 0;
    let inputTokens = 0;
    let outputTokens = 0;
    let cacheTokens = 0;
    let costUsd = 0;
    let turns = 0;
    let isCurrent = false;
    for (let j = start; j < end; j++) {
      const b = buckets[j];
      tokens += b.tokens;
      inputTokens += b.inputTokens;
      outputTokens += b.outputTokens;
      cacheTokens += b.cacheTokens;
      costUsd += b.costUsd;
      turns += b.turns;
      if (b.isCurrent) isCurrent = true;
    }
    const first = buckets[start];
    const last = buckets[end - 1];
    const label = i === maxBuckets - 1 ? last.label : first.label;
    const firstFull = first.fullLabel || first.label;
    const lastFull = last.fullLabel || last.label;
    const fullLabel =
      end - start === 1 || firstFull === lastFull ? firstFull : `${firstFull} – ${lastFull}`;
    out.push({
      label,
      fullLabel,
      tokens,
      inputTokens,
      outputTokens,
      cacheTokens,
      costUsd,
      turns,
      isCurrent,
    });
  }
  return out;
}

function computeAxisTickIndices(
  buckets: readonly ActivityBucketPoint[],
  surface: WebviewSurface,
): Set<number> {
  const total = buckets.length;
  const ticks = new Set<number>();
  if (total <= 0) return ticks;
  const maxLabelLen = buckets.reduce((max, b) => Math.max(max, (b.label || '').length), 0);
  if (total <= 8 && (surface === 'explorer' || maxLabelLen <= 3)) {
    for (let i = 0; i < total; i++) ticks.add(i);
    return ticks;
  }
  const maxTicks = surface === 'explorer' ? 10 : 3;
  const slots = Math.min(total, maxTicks);
  if (slots === 1) {
    ticks.add(0);
    return ticks;
  }
  for (let i = 0; i < slots; i++) {
    ticks.add(Math.round((i * (total - 1)) / (slots - 1)));
  }
  return ticks;
}

function renderVolumeChart(
  range: ActivityRange,
  buckets: readonly ActivityBucketPoint[],
  surface: WebviewSurface,
): string {
  const title = range === '24h' ? 'Hourly Volume' : 'Daily Volume';
  if (!Array.isArray(buckets) || buckets.length === 0) {
    return (
      `<section class="panel-card chart-card" aria-label="${title}">` +
      `<div class="card-hdr"><span class="card-title">${title}</span></div>` +
      `<div class="muted-empty">No timeline samples in this range.</div>` +
      `</section>`
    );
  }

  const maxBuckets = surface === 'explorer' ? EXPLORER_MAX_BUCKETS : SIDEBAR_MAX_BUCKETS;
  const renderedBuckets = downsampleBuckets(buckets, maxBuckets);
  const axisTicks = computeAxisTickIndices(renderedBuckets, surface);

  let peak = 0;
  for (const b of renderedBuckets) {
    if (b.tokens > peak) peak = b.tokens;
  }

  const cols = renderedBuckets
    .map((b, idx) => {
      const ratio = peak > 0 ? Math.round((b.tokens / peak) * 100) : 0;
      const bh = b.tokens > 0 ? Math.max(6, Math.min(100, ratio)) : 0;
      const tooltip = `${b.fullLabel || b.label}: ${fmtCompactNum(b.tokens)} tokens · ${fmtUsd(b.costUsd)} · ${fmtInt(b.turns)} turns`;
      const showLbl = axisTicks.has(idx);
      const currentCls = b.isCurrent ? ' is-current' : '';

      return (
        `<div class="vol-col" title="${escHtml(tooltip)}">` +
        `<div class="vol-well"><div class="vol-fill bh-${bh}${currentCls}"></div></div>` +
        `<span class="vol-lbl tabular-nums${currentCls}">${showLbl ? escHtml(b.label) : ''}</span>` +
        `</div>`
      );
    })
    .join('');

  const densityCls =
    renderedBuckets.length > 36
      ? ' is-ultra-dense'
      : renderedBuckets.length > 14
        ? ' is-dense'
        : '';

  return (
    `<section class="panel-card chart-card" aria-label="${title}">` +
    `<div class="card-hdr">` +
    `<span class="card-title">${title}</span>` +
    `<span class="card-meta tabular-nums">Peak ${escHtml(fmtCompactNum(peak))}</span>` +
    `</div>` +
    `<div class="vol-bars${densityCls}">${cols}</div>` +
    `</section>`
  );
}

function dedupeModels(models: readonly ActivityModelShare[]): ActivityModelShare[] {
  const byKey = new Map<string, ActivityModelShare>();
  for (const m of models) {
    const rawName = (m.displayName || 'Other').trim();
    const key = rawName.toLowerCase();
    const prev = byKey.get(key);
    if (!prev) {
      byKey.set(key, { ...m, displayName: rawName });
    } else {
      byKey.set(key, {
        ...prev,
        tokens: prev.tokens + m.tokens,
        inputTokens: prev.inputTokens + m.inputTokens,
        outputTokens: prev.outputTokens + m.outputTokens,
        cacheTokens: prev.cacheTokens + m.cacheTokens,
        percentage: Math.min(100, prev.percentage + m.percentage),
        costUsd: prev.costUsd + m.costUsd,
        turns: prev.turns + m.turns,
      });
    }
  }
  return Array.from(byKey.values()).sort((a, b) => b.tokens - a.tokens);
}

function renderModelFamilies(
  rawModels: readonly ActivityModelShare[],
  surface: WebviewSurface,
): string {
  const models = Array.isArray(rawModels) ? dedupeModels(rawModels) : [];
  if (models.length === 0) {
    return (
      `<section class="panel-card models-card" aria-label="Model Families">` +
      `<div class="card-hdr"><span class="card-title">Model Families</span></div>` +
      `<div class="muted-empty">No model usage recorded yet.</div>` +
      `</section>`
    );
  }

  const maxVisible = surface === 'explorer' ? EXPLORER_MAX_MODELS : SIDEBAR_MAX_MODELS;
  const visible = models.slice(0, maxVisible);
  const overflow = Math.max(0, models.length - visible.length);

  const rows = visible
    .map((m) => {
      const pct = clampPct(m.percentage);
      const barCls =
        m.family === 'gemini'
          ? 'bar-gemini'
          : m.family === 'claude'
            ? 'bar-claude'
            : 'bar-7d';
      const meta =
        surface === 'explorer'
          ? `${fmtCompactNum(m.tokens)} · ${fmtUsd(m.costUsd)} · ${pct}%`
          : `${fmtCompactNum(m.tokens)} · ${pct}%`;
      const tooltip = `${m.displayName}: ${fmtCompactNum(m.tokens)} tokens (${pct}%) · ${fmtUsd(m.costUsd)} · ${fmtInt(m.turns)} turns`;

      return (
        `<div class="model-row" title="${escHtml(tooltip)}">` +
        `<div class="model-row-top">` +
        `<span class="model-name" translate="no">${escHtml(m.displayName)}</span>` +
        `<span class="model-meta tabular-nums">${escHtml(meta)}</span>` +
        `</div>` +
        `<div class="model-track" role="progressbar" aria-label="${escHtml(m.displayName)} share" aria-valuenow="${pct}" aria-valuemin="0" aria-valuemax="100">` +
        `<div class="bar-fill ${barCls} w-${pct}"></div>` +
        `</div>` +
        `</div>`
      );
    })
    .join('');

  const overflowHtml =
    overflow > 0
      ? surface === 'sidebar'
        ? `<button type="button" class="overflow-link-btn" data-action="open-activity-explorer">+${overflow} more in Explorer</button>`
        : `<div class="overflow-note tabular-nums">+${overflow} more models</div>`
      : '';

  return (
    `<section class="panel-card models-card" aria-label="Model Families">` +
    `<div class="card-hdr">` +
    `<span class="card-title">Model Families</span>` +
    (surface === 'explorer' ? `<span class="card-meta tabular-nums">${models.length} total</span>` : '') +
    `</div>` +
    `<div class="models-list">${rows}</div>` +
    overflowHtml +
    `</section>`
  );
}

function dedupeThreads(threads: readonly ActivityThreadItem[]): ActivityThreadItem[] {
  const seen = new Set<string>();
  const out: ActivityThreadItem[] = [];
  for (const t of threads) {
    const key = t.id || `${t.title}:${t.updatedAtMs}`;
    if (seen.has(key)) continue;
    seen.add(key);
    out.push(t);
  }
  return out;
}

function renderRecentThreads(
  rawThreads: readonly ActivityThreadItem[],
  surface: WebviewSurface,
): string {
  const threads = Array.isArray(rawThreads) ? dedupeThreads(rawThreads) : [];
  if (threads.length === 0) {
    return '';
  }

  const maxVisible = surface === 'explorer' ? EXPLORER_MAX_THREADS : SIDEBAR_MAX_THREADS;
  const visible = threads.slice(0, maxVisible);
  const overflow = Math.max(0, threads.length - visible.length);

  const rows = visible
    .map((t) => {
      const title = (t.title || 'Untitled thread').trim();
      const tooltip = `${title} · ${t.primaryModel} · ${fmtCompactNum(t.tokens)} tokens · ${fmtUsd(t.costUsd)} · ${fmtInt(t.turns)} turns`;
      if (surface === 'explorer') {
        return (
          `<div class="thread-row is-explorer" title="${escHtml(tooltip)}">` +
          `<div class="thread-main">` +
          `<span class="thread-title">${escHtml(title)}</span>` +
          `<span class="thread-sub tabular-nums">${escHtml(t.primaryModel)} · ${fmtInt(t.turns)} turn${t.turns !== 1 ? 's' : ''} · ${escHtml(formatRelativeUpdated(t.updatedAtMs))}</span>` +
          `</div>` +
          `<div class="thread-metrics tabular-nums">` +
          `<span class="thread-tok">${escHtml(fmtCompactNum(t.tokens))}</span>` +
          `<span class="thread-cost">${escHtml(fmtUsd(t.costUsd))}</span>` +
          `</div>` +
          `</div>`
        );
      }

      return (
        `<div class="thread-row" title="${escHtml(tooltip)}">` +
        `<span class="thread-title">${escHtml(title)}</span>` +
        `<span class="thread-meta tabular-nums">${escHtml(fmtCompactNum(t.tokens))}</span>` +
        `</div>`
      );
    })
    .join('');

  const overflowHtml =
    overflow > 0
      ? surface === 'sidebar'
        ? `<button type="button" class="overflow-link-btn" data-action="open-activity-explorer">+${overflow} more threads</button>`
        : `<div class="overflow-note tabular-nums">+${overflow} more threads</div>`
      : '';

  return (
    `<section class="panel-card threads-card" aria-label="Recent Threads">` +
    `<div class="card-hdr">` +
    `<span class="card-title">Recent Threads</span>` +
    `<span class="card-meta tabular-nums">${threads.length}</span>` +
    `</div>` +
    `<div class="threads-list">${rows}</div>` +
    overflowHtml +
    `</section>`
  );
}

export function renderActivityView(
  activity: ActivitySummaryView | null,
  surface: WebviewSurface,
  lastUpdatedMs: number | null,
): string {
  const parts: string[] = [];

  if (surface === 'explorer') {
    const canExport = Boolean(
      activity && !activity.error && (activity.totalTokens > 0 || activity.apiTurns > 0),
    );
    const disabledAttr = canExport ? '' : ' disabled aria-disabled="true"';
    parts.push(
      `<header class="explorer-hdr">` +
      `<div class="explorer-title-group">` +
      `<h1 class="explorer-title">Activity &amp; Cost Explorer</h1>` +
      `<span id="lastUpdatedText" class="explorer-sub tabular-nums">${escHtml(formatRelativeUpdated(lastUpdatedMs))}</span>` +
      `</div>` +
      `<div class="explorer-actions">` +
      `<button type="button" class="pill-btn explorer-export-btn" data-action="export-activity" data-format="csv" aria-label="Export activity report as CSV" title="Export CSV"${disabledAttr}>${ICON_DOWNLOAD}<span>Export CSV</span></button>` +
      `<button type="button" class="pill-btn explorer-export-btn" data-action="export-activity" data-format="json" aria-label="Export activity report as JSON" title="Export JSON"${disabledAttr}>${ICON_DOWNLOAD}<span>Export JSON</span></button>` +
      `<button type="button" class="pill-btn explorer-refresh-btn" data-action="refresh" aria-label="Refresh activity data">${ICON_REFRESH}<span>Refresh</span></button>` +
      `</div>` +
      `</header>`,
    );
  }

  const activeRange: ActivityRange = activity?.range ?? '24h';
  const dateLabel = activity?.dateLabel ?? '';
  parts.push(renderRangeBar(activeRange, dateLabel));

  if (!activity || (activity.scanning && activity.totalTokens === 0 && activity.apiTurns === 0)) {
    parts.push(
      `<section class="panel-card activity-placeholder" role="status" aria-live="polite">` +
      `<div class="placeholder-title">Scanning local activity…</div>` +
      `<p class="placeholder-desc">Reading local conversation logs for token volume and cost estimates.</p>` +
      `</section>`,
    );
  } else if (activity.error) {
    parts.push(
      `<section class="panel-card activity-placeholder" role="alert">` +
      `<div class="placeholder-title is-error">Unable to load activity</div>` +
      `<p class="placeholder-desc">${escHtml(activity.error)}</p>` +
      `<button type="button" class="pill-btn" data-action="refresh">Retry</button>` +
      `</section>`,
    );
  } else if (activity.totalTokens === 0 && activity.apiTurns === 0) {
    parts.push(
      `<section class="panel-card activity-placeholder">` +
      `<div class="placeholder-title">No activity in this window</div>` +
      `<p class="placeholder-desc">Run a prompt in Antigravity or widen the time range to inspect token usage and cache savings.</p>` +
      `</section>`,
    );
  } else {
    parts.push(renderKpiGrid(activity));
    parts.push(renderVolumeChart(activeRange, activity.buckets, surface));

    const modelsHtml = renderModelFamilies(activity.models, surface);
    const threadsHtml = renderRecentThreads(activity.recentThreads, surface);
    if (surface === 'explorer') {
      parts.push(`<div class="explorer-split">${modelsHtml}${threadsHtml}</div>`);
    } else {
      parts.push(modelsHtml);
      if (threadsHtml) parts.push(threadsHtml);
    }
  }

  if (surface === 'sidebar') {
    parts.push(
      `<button type="button" class="explorer-cta" data-action="open-activity-explorer">` +
      `<span>Open Activity &amp; Cost Explorer</span>` +
      ICON_EXTERNAL +
      `</button>`,
    );
  }

  return parts.join('');
}
