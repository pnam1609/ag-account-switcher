/**
 * Remote model rate registry sourced from LiteLLM's public JSON catalog.
 * Loaded asynchronously during extension activation and refreshed in the
 * background whenever entries age past the 6-hour staleness window.
 */

import { createLogger } from '../utils/logger';

const logger = createLogger('LiteLLM');

const CATALOG_ENDPOINT =
  'https://raw.githubusercontent.com/BerriAI/litellm/main/model_prices_and_context_window.json';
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

let catalogRegistry: Map<string, ModelPricing> | null = null;
let refreshedAtEpochMs = 0;
let lastRefreshAttemptMs = 0;
let pendingRefresh: Promise<void> | null = null;

/** Warm the remote rate registry during extension startup (non-fatal on failure; skipped in hermetic E2E sandbox). */
export function initPricingCatalog(): Promise<void> {
  if (process.env.AG_SWITCHER_SANDBOX_ROOT?.trim()) {
    return Promise.resolve();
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

  for (const slug of deriveFallbackSlugs(canonical)) {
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

function deriveFallbackSlugs(canonical: string): string[] {
  const slugs: string[] = [];

  for (const suffix of VARIANT_SUFFIXES) {
    if (canonical.endsWith(suffix)) {
      slugs.push(canonical.slice(0, canonical.length - suffix.length));
    }
  }

  const majorOnly = canonical.replace(/(\d+)\.\d+/, '$1');
  if (majorOnly !== canonical) {
    slugs.push(majorOnly);
  }

  const dottedVersion = canonical.replace(/(\d+)-(\d+)(?!-)/, '$1.$2');
  if (dottedVersion !== canonical) {
    slugs.push(dottedVersion);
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
  const nextRegistry = new Map<string, ModelPricing>();

  for (const [rawKey, rawValue] of Object.entries(payload)) {
    if (rawKey === 'sample_spec' || !isPlainRecord(rawValue)) {
      continue;
    }

    const parsed = parseCatalogEntry(rawValue);
    if (!parsed) {
      continue;
    }

    const canonical = canonicalizeModelId(rawKey);
    nextRegistry.set(canonical, parsed);
    directEntries.push([canonical, parsed]);
  }

  for (const [canonical, pricing] of directEntries) {
    for (const slug of deriveFallbackSlugs(canonical)) {
      if (!nextRegistry.has(slug)) {
        nextRegistry.set(slug, pricing);
      }
    }
  }

  catalogRegistry = nextRegistry;
  refreshedAtEpochMs = Date.now();
  logger.info(`Loaded ${directEntries.length} chat model rates from remote catalog`);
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
