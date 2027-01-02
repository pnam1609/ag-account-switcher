/**
 * Webview state & VS Code state persistence (`vscode.getState` / `setState`).
 * Enables instant Frame-1 paint when `retainContextWhenHidden: false`.
 */

import type {
  ActivityRange,
  SidebarSnapshot,
  WebviewToExtensionMessage,
} from '../core/types';

export type WebviewSurface = 'sidebar' | 'explorer';
export type SidebarTab = 'accounts' | 'activity';
export type AutoSwitchMenuKind = 'threshold' | 'pool';

interface PersistedWebviewState {
  activeTab?: SidebarTab;
  snapshot?: SidebarSnapshot;
  standbyFilter?: string;
}

const DEFAULT_SNAPSHOT: SidebarSnapshot = {
  accountCards: [],
  autoSwitch: {
    enabled: false,
    threshold: 5,
    pool: 'any',
  },
  activity: null,
  pollIntervalMs: 60_000,
  lastUpdatedMs: null,
  errorBanner: null,
};

const vscodeApi = acquireVsCodeApi();

export interface UiStore {
  surface: WebviewSurface;
  activeTab: SidebarTab;
  snapshot: SidebarSnapshot;
  hasHydrated: boolean;
  loading: boolean;
  openAsMenu: AutoSwitchMenuKind | null;
  openCardMenuId: string | null;
  standbyFilter: string;
  claudeFoldOpen: boolean;
  expandedStandbyIds: Set<string>;
  dismissedErrorBanner: string | null;
  lastHostRequestedTab?: SidebarTab;
}

function readSurface(): WebviewSurface {
  return document.body?.dataset?.surface === 'explorer' ? 'explorer' : 'sidebar';
}

function isValidSnapshot(value: unknown): value is SidebarSnapshot {
  if (!value || typeof value !== 'object') return false;
  const candidate = value as Partial<SidebarSnapshot>;
  return Array.isArray(candidate.accountCards) && typeof candidate.autoSwitch === 'object' && candidate.autoSwitch !== null;
}

export function createInitialStore(): UiStore {
  const surface = readSurface();
  let persisted: PersistedWebviewState = {};
  try {
    const raw = vscodeApi.getState();
    if (raw && typeof raw === 'object') {
      persisted = raw as PersistedWebviewState;
    }
  } catch {
    persisted = {};
  }

  const hasValidSnapshot = isValidSnapshot(persisted.snapshot);
  const activeTab: SidebarTab =
    surface === 'explorer'
      ? 'activity'
      : persisted.activeTab === 'activity'
        ? 'activity'
        : 'accounts';

  return {
    surface,
    activeTab,
    snapshot: hasValidSnapshot ? { ...DEFAULT_SNAPSHOT, ...persisted.snapshot } : { ...DEFAULT_SNAPSHOT },
    hasHydrated: hasValidSnapshot,
    loading: !hasValidSnapshot,
    openAsMenu: null,
    openCardMenuId: null,
    standbyFilter: typeof persisted.standbyFilter === 'string' ? persisted.standbyFilter.slice(0, 80) : '',
    claudeFoldOpen: false,
    expandedStandbyIds: new Set<string>(),
    dismissedErrorBanner: null,
    lastHostRequestedTab: persisted.snapshot?.activeTab,
  };
}

export function persistStore(store: UiStore): void {
  try {
    const payload: PersistedWebviewState = {
      activeTab: store.activeTab,
      snapshot: store.snapshot,
      standbyFilter: store.standbyFilter,
    };
    vscodeApi.setState(payload as unknown as Record<string, unknown>);
  } catch {
    // Ignore storage quota / sandbox edge errors
  }
}

export function postToHost(message: WebviewToExtensionMessage): void {
  vscodeApi.postMessage(message);
}

export function announceStatus(message: string): void {
  const srEl = document.getElementById('srStatus');
  if (!srEl) return;
  srEl.textContent = '';
  requestAnimationFrame(() => {
    srEl.textContent = message;
  });
}

export function isValidActivityRange(value: string | undefined): value is ActivityRange {
  return value === '24h' || value === '7d' || value === '30d' || value === 'all';
}
