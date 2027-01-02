/**
 * Activity & Cost Service (MIT).
 * Combines Rust `conv-catalog` discovery with bounded-concurrency local Language Server
 * trajectory queries and persistent `mtime_ms`-keyed disk caching in `globalStorageUri`.
 */

import * as fs from 'node:fs/promises';
import * as path from 'node:path';
import type * as vscode from 'vscode';
import type { CoreClient } from '../core/coreClient';
import type { ActivityRange, ActivitySummaryView, ServerInfo } from '../core/types';
import { isRecord } from '../shared/helpers';
import { createLogger } from '../utils/logger';
import { callLsJson } from '../utils/lsClient';
import {
  aggregateActivity,
  DEFAULT_RATES,
  type CachedConvo,
  type PricingRate,
  type TokenTurn,
} from './activityAggregator';

const log = createLogger('Activity');
const CACHE_FILE = 'activity-cache-v2.json';
const CACHE_VERSION = 2;
const LS_CONCURRENCY = 6;
const MAX_PAGES = 20;
let cacheWriteSeq = 0;

interface ActivityCacheFile {
  version: number;
  convos: Record<string, CachedConvo>;
}

export class ActivityService {
  private readonly cachePath: string;
  private convos: Record<string, CachedConvo> = {};
  private cacheLoaded = false;
  private rates: Record<string, PricingRate> = { ...DEFAULT_RATES };
  private explicitRateKeys = new Set<string>();
  private refreshInFlight: Promise<void> | null = null;
  private refreshInFlightForce = false;
  private pendingForceScan: ServerInfo | null = null;
  private lastSyncError: string | null = null;

  constructor(
    private readonly core: CoreClient,
    private readonly globalStorageUri: vscode.Uri,
  ) {
    this.cachePath = path.join(this.globalStorageUri.fsPath, CACHE_FILE);
  }

  public updateUserPricing(
    overrides:
      | Record<
          string,
          { input?: number; output?: number; cache?: number; cacheWrite?: number; reasoning?: number }
        >
      | undefined,
  ): void {
    this.rates = { ...DEFAULT_RATES };
    this.explicitRateKeys.clear();
    if (!overrides) return;
    const isValidNonNeg = (n: unknown): n is number =>
      typeof n === 'number' && Number.isFinite(n) && n >= 0;
    for (const [rawKey, v] of Object.entries(overrides)) {
      const k = rawKey.trim().toLowerCase();
      if (!k || !v || !isValidNonNeg(v.input)) continue;
      const base = this.rates[k] ?? DEFAULT_RATES.sonnet;
      const out = isValidNonNeg(v.output) ? v.output : base.output;
      const cache = isValidNonNeg(v.cache) ? v.cache : base.cache;
      const cacheWrite = isValidNonNeg(v.cacheWrite) ? v.cacheWrite : v.input * 1.25;
      const reasoning = isValidNonNeg(v.reasoning) ? v.reasoning : out;
      const def = DEFAULT_RATES[k];
      const nextRate: PricingRate = {
        input: v.input,
        output: out,
        cache,
        cacheWrite,
        reasoning,
      };
      this.rates[k] = nextRate;
      if (
        !def ||
        def.input !== nextRate.input ||
        def.output !== nextRate.output ||
        def.cache !== nextRate.cache ||
        def.cacheWrite !== nextRate.cacheWrite ||
        (def.reasoning !== undefined && def.reasoning !== nextRate.reasoning)
      ) {
        this.explicitRateKeys.add(k);
      }
    }
  }

  public async getSummary(
    range: ActivityRange,
    serverInfo: ServerInfo | null,
    forceScan = false,
  ): Promise<ActivitySummaryView> {
    await this.loadCache();
    if (serverInfo) {
      await this.syncFromSources(serverInfo, forceScan);
    }
    const view = aggregateActivity(this.convos, range, this.rates, undefined, this.explicitRateKeys);
    if (this.lastSyncError && view.totalTokens === 0 && view.apiTurns === 0) {
      return { ...view, error: this.lastSyncError };
    }
    return view;
  }

  public getCachedSummary(range: ActivityRange, scanning = false): ActivitySummaryView {
    const view = aggregateActivity(this.convos, range, this.rates, undefined, this.explicitRateKeys);
    if (scanning) {
      return { ...view, scanning: true };
    }
    if (this.lastSyncError && view.totalTokens === 0 && view.apiTurns === 0) {
      return { ...view, error: this.lastSyncError };
    }
    return view;
  }

  private async loadCache(): Promise<void> {
    if (this.cacheLoaded) return;
    this.cacheLoaded = true;
    try {
      const parsed = JSON.parse(await fs.readFile(this.cachePath, 'utf8')) as Partial<ActivityCacheFile>;
      if (parsed.version === CACHE_VERSION && isRecord(parsed.convos)) {
        this.convos = parsed.convos as Record<string, CachedConvo>;
      }
    } catch {
      // Cache file not yet created
    }
  }

  private async saveCache(): Promise<void> {
    let tmp: string | null = null;
    try {
      await fs.mkdir(this.globalStorageUri.fsPath, { recursive: true });
      tmp = `${this.cachePath}.tmp.${process.pid}.${Date.now()}.${++cacheWriteSeq}`;
      const payload: ActivityCacheFile = { version: CACHE_VERSION, convos: this.convos };
      await fs.writeFile(tmp, JSON.stringify(payload), 'utf8');
      await fs.rename(tmp, this.cachePath);
    } catch (err) {
      if (tmp) {
        await fs.unlink(tmp).catch(() => undefined);
      }
      log.warn('Failed saving activity cache:', err);
    }
  }

  private async syncFromSources(serverInfo: ServerInfo, forceScan: boolean): Promise<void> {
    if (this.refreshInFlight) {
      if (forceScan && !this.refreshInFlightForce) {
        this.pendingForceScan = serverInfo;
      }
      await this.refreshInFlight;
      return;
    }

    const runLoop = async (): Promise<void> => {
      let currentServer: ServerInfo | null = serverInfo;
      let currentForce = forceScan;
      while (currentServer) {
        this.refreshInFlightForce = currentForce;
        await this.runSync(currentServer, currentForce);
        if (this.pendingForceScan) {
          currentServer = this.pendingForceScan;
          this.pendingForceScan = null;
          currentForce = true;
        } else {
          currentServer = null;
        }
      }
    };

    const job = runLoop().finally(() => {
      if (this.refreshInFlight === job) {
        this.refreshInFlight = null;
        this.refreshInFlightForce = false;
        this.pendingForceScan = null;
      }
    });
    this.refreshInFlight = job;
    await job;
  }

  private async runSync(serverInfo: ServerInfo, forceScan: boolean): Promise<void> {
    this.lastSyncError = null;
    try {
      const [catalog, titleRes] = await Promise.all([
        this.core.convCatalog().catch((err: unknown) => {
          this.lastSyncError = err instanceof Error ? err.message : String(err);
          return null;
        }),
        this.fetchTrajectoryTitles(serverInfo),
      ]);
      if (!catalog) return;
      const lsTitles = titleRes.titles;
      const items = catalog.items ?? [];

      const activeIds = new Set(items.map((i) => i.id));
      let mutated = false;
      for (const cachedId of Object.keys(this.convos)) {
        if (!activeIds.has(cachedId)) {
          delete this.convos[cachedId];
          mutated = true;
        }
      }

      if (items.length === 0) {
        if (mutated) await this.saveCache();
        if (titleRes.failed) {
          this.lastSyncError = 'Unable to query local Antigravity Language Server trajectories.';
        }
        return;
      }

      const dirty = items.filter((item) => {
        const prev = this.convos[item.id];
        if (prev && !forceScan && prev.mtimeMs === item.mtime_ms) {
          const title = item.title?.trim() || lsTitles.get(item.id) || prev.title;
          if (title && title !== prev.title) {
            prev.title = title;
            mutated = true;
          }
          return false;
        }
        return true;
      });

      let dirtyFailures = 0;
      if (dirty.length > 0) {
        await runPool(dirty, LS_CONCURRENCY, async (item) => {
          const turnRes = await this.fetchConvoTurns(serverInfo, item.id, item.mtime_ms);
          if (turnRes.failed && turnRes.turns.length === 0) {
            dirtyFailures++;
            if (forceScan && this.convos[item.id]) {
              delete this.convos[item.id];
              mutated = true;
            }
            return;
          }
          const title =
            item.title?.trim() || lsTitles.get(item.id) || this.convos[item.id]?.title || 'Conversation';
          this.convos[item.id] = { mtimeMs: item.mtime_ms, title, turns: turnRes.turns };
          mutated = true;
        });
      }

      if (dirty.length > 0 && dirtyFailures === dirty.length) {
        this.lastSyncError = 'Unable to query local Antigravity Language Server trajectories.';
      }

      if (mutated) await this.saveCache();
    } catch (err) {
      this.lastSyncError = err instanceof Error ? err.message : String(err);
      log.warn('Activity scan skipped:', err);
    }
  }

  private async fetchTrajectoryTitles(
    serverInfo: ServerInfo,
  ): Promise<{ titles: Map<string, string>; failed: boolean }> {
    const map = new Map<string, string>();
    let descFailed = false;
    const ingest = (resp: unknown) => {
      if (!isRecord(resp)) return;
      const src = resp.trajectoryDescriptions ?? resp.trajectory_descriptions ?? resp.trajectorySummaries;
      if (Array.isArray(src)) {
        for (const row of src) {
          if (!isRecord(row)) continue;
          const id = str(row.cascadeId ?? row.cascade_id ?? row.id);
          const title = str(row.summary ?? row.title ?? row.displayName ?? row.description);
          if (id && title) map.set(id, title);
        }
      } else if (isRecord(src)) {
        for (const [id, row] of Object.entries(src)) {
          if (!isRecord(row)) continue;
          const title = str(row.summary ?? row.title ?? row.displayName ?? row.description);
          if (title) map.set(id, title);
        }
      }
    };
    ingest(
      await callLsJson(serverInfo, 'GetUserTrajectoryDescriptions', {}, 5_000).catch(() => {
        descFailed = true;
        return null;
      }),
    );
    if (map.size === 0 && !descFailed) {
      ingest(await callLsJson(serverInfo, 'GetAllCascadeTrajectories', {}, 5_000).catch(() => null));
    }
    return { titles: map, failed: descFailed };
  }

  private async fetchConvoTurns(
    serverInfo: ServerInfo,
    cid: string,
    fallbackMs: number,
  ): Promise<{ turns: TokenTurn[]; failed: boolean }> {
    const [metaRes, stepRes] = await Promise.all([
      this.paginateLs(serverInfo, 'GetCascadeTrajectoryGeneratorMetadata', cid, 'generator_metadata_offset', [
        'generatorMetadata',
        'generator_metadata',
      ]),
      this.paginateLs(serverInfo, 'GetCascadeTrajectorySteps', cid, 'step_offset', ['steps']),
    ]);
    const metaRows = metaRes.rows;
    const stepRows = stepRes.rows;

    const byKey = new Map<string, TokenTurn>();
    const add = (turn: TokenTurn) => {
      const key = turn.rid
        ? `r:${turn.rid}`
        : `${turn.inp}:${turn.out}:${turn.cache}:${turn.cacheWrite ?? 0}:${turn.reas}:${Math.floor(turn.tsMs / 1000)}`;
      const prev = byKey.get(key);
      if (!prev || (prev.src !== 'm' && turn.src === 'm')) {
        byKey.set(key, prev ? { ...turn, model: turn.model || prev.model, tsMs: turn.tsMs || prev.tsMs } : turn);
      }
    };

    for (const item of metaRows) {
      if (!isRecord(item)) continue;
      const cm = rec(item.chatModel ?? item.chat_model);
      const usage = rec(cm.usage);
      const start = rec(cm.chatStartMetadata ?? cm.chat_start_metadata);
      const tsMs = parseTs(start.createdAt ?? start.created_at) || fallbackMs;
      const t = parseUsageTurn(usage, str(cm.responseModel ?? cm.response_model ?? usage.model ?? cm.model), tsMs, 'm');
      if (t) add(t);
    }

    for (const step of stepRows) {
      if (!isRecord(step)) continue;
      const meta = rec(step.metadata);
      const usage = rec(step.modelUsage ?? step.model_usage ?? meta.modelUsage);
      const tsMs =
        parseTs(
          meta.createdAt ?? meta.created_at ?? meta.startedAt ?? meta.started_at ??
          step.createdAt ?? step.created_at ?? step.stepTimestamp ?? step.step_timestamp,
        ) || fallbackMs;
      const t = parseUsageTurn(usage, str(usage.model), tsMs, 's');
      if (t) add(t);
    }

    return { turns: [...byKey.values()], failed: metaRes.failed };
  }

  private async paginateLs(
    serverInfo: ServerInfo,
    method: string,
    cid: string,
    offsetKey: string,
    listKeys: string[],
  ): Promise<{ rows: unknown[]; failed: boolean }> {
    const out: unknown[] = [];
    let failed = false;
    for (let page = 0; page < MAX_PAGES; page++) {
      const resp = await callLsJson(serverInfo, method, { cascade_id: cid, [offsetKey]: out.length }, 8_000).catch(
        () => {
          failed = true;
          return null;
        },
      );
      if (!isRecord(resp)) break;
      const items = listKeys.map((k) => resp[k]).find(Array.isArray) as unknown[] | undefined;
      if (!items || items.length === 0) break;
      out.push(...items);
    }
    return { rows: out, failed };
  }
}

function parseUsageTurn(
  usage: Record<string, unknown>,
  model: string,
  tsMs: number,
  src: 'm' | 's',
): TokenTurn | null {
  const inp = num(usage.inputTokens ?? usage.input_tokens);
  const out = num(usage.outputTokens ?? usage.output_tokens ?? usage.responseOutputTokens ?? usage.response_output_tokens);
  const cache = num(usage.cacheReadTokens ?? usage.cache_read_tokens);
  const cacheWrite = num(
    usage.cacheCreationTokens ??
      usage.cache_creation_tokens ??
      usage.cacheCreationInputTokens ??
      usage.cache_creation_input_tokens ??
      usage.cacheWriteTokens ??
      usage.cache_write_tokens,
  );
  const reas = num(usage.reasoningTokens ?? usage.reasoning_tokens ?? usage.thinkingOutputTokens ?? usage.thinking_output_tokens);
  if (inp === 0 && out === 0 && cache === 0 && cacheWrite === 0 && reas === 0) return null;
  const turn: TokenTurn = {
    rid: str(usage.responseId ?? usage.response_id) || undefined,
    src,
    inp,
    out,
    cache,
    reas,
    model: model || 'Unknown',
    tsMs,
  };
  if (cacheWrite > 0) {
    turn.cacheWrite = cacheWrite;
  }
  return turn;
}

async function runPool<T>(items: T[], limit: number, worker: (item: T) => Promise<void>): Promise<void> {
  let cursor = 0;
  const runners = Array.from({ length: Math.min(limit, items.length) }, async () => {
    while (cursor < items.length) {
      await worker(items[cursor++]).catch(() => undefined);
    }
  });
  await Promise.all(runners);
}

function parseTs(val: unknown): number {
  if (typeof val === 'number' && Number.isFinite(val) && val > 1e9) return val > 1e12 ? val : val * 1000;
  if (typeof val === 'string' && val.trim()) {
    const asNum = Number(val);
    if (Number.isFinite(asNum) && asNum > 1e9) return asNum > 1e12 ? asNum : asNum * 1000;
    const parsed = Date.parse(val);
    if (!Number.isNaN(parsed)) return parsed;
  }
  return 0;
}

const rec = (v: unknown): Record<string, unknown> => (isRecord(v) ? v : {});
const num = (v: unknown): number => {
  const n = typeof v === 'number' ? v : typeof v === 'string' ? parseInt(v, 10) : 0;
  return Number.isFinite(n) && n > 0 ? n : 0;
};
const str = (v: unknown): string => (typeof v === 'string' ? v.trim() : '');
