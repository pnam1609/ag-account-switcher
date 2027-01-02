/**
 * Remote model rate registry sourced from LiteLLM's public JSON catalog.
 * Hydrates instantaneously from a persistent `globalStorageUri` snapshot
 * (`litellm-pricing-cache.json`) for cold/offline startup and refreshes in the
 * background whenever entries age past the 6-hour staleness window.
 */

import * as fs from 'node:fs/promises';
import * as path from 'node:path';
import type * as vscode from 'vscode';
import { createLogger } from '../utils/logger';

const logger = createLogger('LiteLLM');

const CATALOG_ENDPOINT =
  'https://raw.githubusercontent.com/BerriAI/litellm/main/model_prices_and_context_window.json';
const CATALOG_CACHE_FILE = 'litellm-pricing-cache.json';
const CATALOG_CACHE_VERSION = 1;
const CATALOG_STALE_AFTER_MS = 21_600_000;
const REFRESH_FAILURE_BACKOFF_MS = 900_000;
const REQUEST_TIMEOUT_MS = 9_000;

const PROVIDER_PREFIXES: readonly string[] = [
  'models/',
  'models-',
  'models_',
  'vertex_ai/',
  'anthropic/',
  'google/',
  'openai/',
];

const VARIANT_SUFFIXES: readonly string[] = [
  '-exp',
  '-latest',
  '-preview',
  '-thinking',
  '-low',
  '-high',
  '-c',
];

const SUPPORTED_MODES = new Set(['chat', 'completion']);

export interface ModelPricing {
  outputCostPerToken: number;
  cacheWriteCostPerToken?: number;
  inputCostPerToken: number;
  reasoningCostPerToken?: number;
  cacheReadCostPerToken?: number;
}

interface DiskPricingCache {
  version: number;
  fetchedAtMs: number;
  entries: Record<string, ModelPricing>;
}

let catalogRegistry: Map<string, ModelPricing> | null = null;
let refreshedAtEpochMs = 0;
let lastRefreshAttemptMs = 0;
let pendingRefresh: Promise<void> | null = null;
let diskCachePath: string | null = null;
let diskWriteSeq = 0;

function resolveCachePath(storage?: vscode.Uri | string): string | null {
  if (!storage) return diskCachePath;
  const dir = typeof storage === 'string' ? storage : storage.fsPath;
  return dir ? path.join(dir, CATALOG_CACHE_FILE) : diskCachePath;
}

/**
 * Warm the rate registry during extension startup:
 * 1. Immediately hydrate from `globalStorageUri/litellm-pricing-cache.json` (zero-latency offline cold start).
 * 2. Refresh from GitHub when absent or stale past 6h (skipped in hermetic E2E sandbox).
 */
export async function initPricingCatalog(globalStorageUri?: vscode.Uri | string): Promise<void> {
  diskCachePath = resolveCachePath(globalStorageUri);

  if (diskCachePath && !catalogRegistry) {
    await hydrateFromDiskCache(diskCachePath);
  }

  if (process.env.AG_SWITCHER_SANDBOX_ROOT?.trim()) {
    return;
  }

  const isFreshFromDisk =
    catalogRegistry !== null && Date.now() - refreshedAtEpochMs <= CATALOG_STALE_AFTER_MS;
  if (isFreshFromDisk) {
    return;
  }

  return refreshCatalogOnce().catch((err: unknown) => {
    const detail = err instanceof Error ? err.message : String(err);
    logger.warn(`Remote catalog unavailable; bundled fallback rates remain active (${detail})`);
  });
}

/** Reset cached LiteLLM catalog state between isolated unit tests (`TST-004`). */
export function resetPricingCatalogForTests(): void {
  catalogRegistry = null;
  refreshedAtEpochMs = 0;
  lastRefreshAttemptMs = 0;
  pendingRefresh = null;
  diskCachePath = null;
}

/** Look up per-token USD rates for a model identifier, or return null to fall back locally. */
export function resolveLiteLlmPricing(rawModel: string): ModelPricing | null {
  const registry = catalogRegistry;
  if (!registry) {
    return null;
  }

  const now = Date.now();
  if (
    now - refreshedAtEpochMs > CATALOG_STALE_AFTER_MS &&
    now - lastRefreshAttemptMs > REFRESH_FAILURE_BACKOFF_MS
  ) {
    void refreshCatalogOnce().catch(() => undefined);
  }

  const canonical = canonicalizeModelId(rawModel);
  const matched = registry.get(canonical);
  if (matched) {
    return matched;
  }

  for (const slug of deriveLookupFallbackSlugs(canonical)) {
    const aliasHit = registry.get(slug);
    if (aliasHit) {
      return aliasHit;
    }
  }

  return null;
}

function asFiniteNumber(candidate: unknown): number | undefined {
  return typeof candidate === 'number' && Number.isFinite(candidate) && candidate >= 0
    ? candidate
    : undefined;
}

function isPlainRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

function canonicalizeModelId(rawName: string): string {
  const lowered = rawName.trim().toLowerCase();
  for (const prefix of PROVIDER_PREFIXES) {
    if (lowered.startsWith(prefix)) {
      return lowered.slice(prefix.length).trim();
    }
  }
  return lowered;
}

/**
 * Exact-version registry aliases safe to seed into `nextRegistry`.
 * Intentionally NEVER strips minor versions (e.g. `3.1` -> `3`) so `gemini-3.1-pro`
 * cannot collide with or overwrite `gemini-3-pro` regardless of JSON key ordering.
 */
function deriveRegistryAliases(canonical: string): string[] {
  const aliases = new Set<string>();
  const addExactVersionForms = (candidate: string) => {
    if (candidate && candidate !== canonical) {
      aliases.add(candidate);
    }
    const dotted = candidate.replace(/(\d+)-(\d+)(?!-)/, '$1.$2');
    if (dotted !== candidate && dotted !== canonical) {
      aliases.add(dotted);
    }
    const dashed = candidate.replace(/(\d+)\.(\d+)/, '$1-$2');
    if (dashed !== candidate && dashed !== canonical) {
      aliases.add(dashed);
    }
  };

  addExactVersionForms(canonical);

  let stripped = canonical;
  for (let pass = 0; pass < 2; pass++) {
    let changed = false;
    for (const suffix of VARIANT_SUFFIXES) {
      if (stripped.endsWith(suffix)) {
        stripped = stripped.slice(0, stripped.length - suffix.length);
        addExactVersionForms(stripped);
        changed = true;
        break;
      }
    }
    if (!changed) break;
  }

  return Array.from(aliases);
}

/**
 * Ordered lookup-time fallback slugs: tries exact-version variant/punctuation aliases first,
 * and falls back to major-only (`3.x` -> `3`) strictly at query time if no exact match exists.
 */
function deriveLookupFallbackSlugs(canonical: string): string[] {
  const slugs: string[] = [];
  const seen = new Set<string>([canonical]);
  const push = (val: string) => {
    if (val && !seen.has(val)) {
      seen.add(val);
      slugs.push(val);
    }
  };

  for (const exactAlias of deriveRegistryAliases(canonical)) {
    push(exactAlias);
  }

  const bases = [canonical, ...slugs];
  for (const base of bases) {
    const majorOnly = base.replace(/(\d+)\.\d+/, '$1');
    if (majorOnly !== base) {
      push(majorOnly);
    }
    const majorOnlyDash = base.replace(/(\d+)-\d+(?!-)/, '$1');
    if (majorOnlyDash !== base) {
      push(majorOnlyDash);
    }
  }

  return slugs;
}

function parseCatalogEntry(entry: Record<string, unknown>): ModelPricing | null {
  if (typeof entry.mode === 'string' && entry.mode.length > 0 && !SUPPORTED_MODES.has(entry.mode)) {
    return null;
  }

  const inputRate = asFiniteNumber(entry.input_cost_per_token);
  const outputRate = asFiniteNumber(entry.output_cost_per_token);
  if (!inputRate && !outputRate) {
    return null;
  }

  return {
    outputCostPerToken: outputRate ?? 0,
    cacheWriteCostPerToken: asFiniteNumber(entry.cache_creation_input_token_cost),
    inputCostPerToken: inputRate ?? 0,
    reasoningCostPerToken: asFiniteNumber(entry.output_cost_per_reasoning_token),
    cacheReadCostPerToken: asFiniteNumber(entry.cache_read_input_token_cost),
  };
}

function parseCachedModelPricing(entry: unknown): ModelPricing | null {
  if (!isPlainRecord(entry)) return null;
  const inputRate = asFiniteNumber(entry.inputCostPerToken);
  const outputRate = asFiniteNumber(entry.outputCostPerToken);
  if (!inputRate && !outputRate) return null;
  return {
    inputCostPerToken: inputRate ?? 0,
    outputCostPerToken: outputRate ?? 0,
    cacheReadCostPerToken: asFiniteNumber(entry.cacheReadCostPerToken),
    cacheWriteCostPerToken: asFiniteNumber(entry.cacheWriteCostPerToken),
    reasoningCostPerToken: asFiniteNumber(entry.reasoningCostPerToken),
  };
}

function buildRegistryFromDirectEntries(
  directEntries: ReadonlyArray<readonly [string, ModelPricing]>,
): Map<string, ModelPricing> {
  const nextRegistry = new Map<string, ModelPricing>();
  // Sort deterministically (canonical/shorter unsuffixed keys first, then lexicographical)
  const sorted = [...directEntries].sort(([a], [b]) => {
    const aHasSuffix = VARIANT_SUFFIXES.some((s) => a.endsWith(s)) ? 1 : 0;
    const bHasSuffix = VARIANT_SUFFIXES.some((s) => b.endsWith(s)) ? 1 : 0;
    if (aHasSuffix !== bHasSuffix) return aHasSuffix - bHasSuffix;
    if (a.length !== b.length) return a.length - b.length;
    return a.localeCompare(b);
  });

  for (const [canonical, pricing] of sorted) {
    if (!nextRegistry.has(canonical)) {
      nextRegistry.set(canonical, pricing);
    }
  }

  for (const [canonical, pricing] of sorted) {
    for (const slug of deriveRegistryAliases(canonical)) {
      if (!nextRegistry.has(slug)) {
        nextRegistry.set(slug, pricing);
      }
    }
  }

  return nextRegistry;
}

async function hydrateFromDiskCache(cacheFile: string): Promise<void> {
  try {
    const raw = await fs.readFile(cacheFile, 'utf8');
    const parsed = JSON.parse(raw) as Partial<DiskPricingCache>;
    if (
      parsed.version !== CATALOG_CACHE_VERSION ||
      typeof parsed.fetchedAtMs !== 'number' ||
      !Number.isFinite(parsed.fetchedAtMs) ||
      !isPlainRecord(parsed.entries)
    ) {
      return;
    }

    const directEntries: Array<[string, ModelPricing]> = [];
    for (const [key, val] of Object.entries(parsed.entries)) {
      const pricing = parseCachedModelPricing(val);
      if (pricing) {
        directEntries.push([canonicalizeModelId(key), pricing]);
      }
    }
    if (directEntries.length === 0) {
      return;
    }

    catalogRegistry = buildRegistryFromDirectEntries(directEntries);
    refreshedAtEpochMs = parsed.fetchedAtMs;
    logger.info(`Hydrated ${directEntries.length} model rates from offline disk cache`);
  } catch {
    // Missing or unreadable cache file is non-fatal
  }
}

async function persistDiskCache(
  cacheFile: string,
  fetchedAtMs: number,
  directEntries: ReadonlyArray<readonly [string, ModelPricing]>,
): Promise<void> {
  let tmp: string | null = null;
  try {
    await fs.mkdir(path.dirname(cacheFile), { recursive: true });
    const entriesObj: Record<string, ModelPricing> = {};
    for (const [key, pricing] of directEntries) {
      if (!(key in entriesObj)) {
        entriesObj[key] = pricing;
      }
    }
    const payload: DiskPricingCache = {
      version: CATALOG_CACHE_VERSION,
      fetchedAtMs,
      entries: entriesObj,
    };
    tmp = `${cacheFile}.tmp.${process.pid}.${Date.now()}.${++diskWriteSeq}`;
    await fs.writeFile(tmp, JSON.stringify(payload), 'utf8');
    await fs.rename(tmp, cacheFile);
  } catch (err) {
    if (tmp) {
      await fs.unlink(tmp).catch(() => undefined);
    }
    logger.warn('Failed persisting offline LiteLLM pricing cache:', err);
  }
}

async function fetchRemoteCatalog(): Promise<void> {
  const response = await fetch(CATALOG_ENDPOINT, {
    signal: AbortSignal.timeout(REQUEST_TIMEOUT_MS),
  });
  if (!response.ok) {
    throw new Error(`HTTP ${response.status} fetching model rate catalog`);
  }

  const payload: unknown = await response.json();
  if (!isPlainRecord(payload)) {
    throw new Error('Unexpected root payload from model rate catalog');
  }

  const directEntries: Array<[string, ModelPricing]> = [];

  for (const [rawKey, rawValue] of Object.entries(payload)) {
    if (rawKey === 'sample_spec' || !isPlainRecord(rawValue)) {
      continue;
    }

    const parsed = parseCatalogEntry(rawValue);
    if (!parsed) {
      continue;
    }

    directEntries.push([canonicalizeModelId(rawKey), parsed]);
  }

  catalogRegistry = buildRegistryFromDirectEntries(directEntries);
  refreshedAtEpochMs = Date.now();
  logger.info(`Loaded ${directEntries.length} chat model rates from remote catalog`);

  if (diskCachePath && directEntries.length > 0) {
    await persistDiskCache(diskCachePath, refreshedAtEpochMs, directEntries);
  }
}

function refreshCatalogOnce(): Promise<void> {
  if (process.env.AG_SWITCHER_SANDBOX_ROOT?.trim()) {
    return Promise.resolve();
  }
  if (!pendingRefresh) {
    lastRefreshAttemptMs = Date.now();
    pendingRefresh = fetchRemoteCatalog().finally(() => {
      pendingRefresh = null;
    });
  }
  return pendingRefresh;
}
