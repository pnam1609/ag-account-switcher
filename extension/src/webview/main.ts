/**
 * Antigravity Account Switcher v2 — Minimal Webview Entry Point.
 * Bundled to `dist/webview.js` (IIFE, zero frameworks).
 *
 * Host HTML contract (`SidebarProvider` & `ActivityExplorerPanel`):
 *   <body data-surface="sidebar"> <!-- or "explorer" -->
 *     <div id="app" class="ag-root"></div>
 *     <div id="srStatus" class="sr-only" role="status" aria-live="polite"></div>
 *     <script nonce="..." src=".../dist/webview.js"></script>
 *   </body>
 */

import type {
  AutoSwitchPoolMode,
  ExtensionToWebviewMessage,
  SidebarSnapshot,
} from '../core/types';
import { escHtml, formatRelativeUpdated } from './format';
import { ICON_CLOSE } from './icons';
import { renderAccountsTab } from './renderers/accounts';
import { renderActivityView } from './renderers/activity';
import {
  announceStatus,
  createInitialStore,
  isValidActivityRange,
  persistStore,
  postToHost,
  type AutoSwitchMenuKind,
  type SidebarTab,
} from './state';

const POLL_OPTIONS: ReadonlyArray<{ ms: number; label: string }> = [
  { ms: 30_000, label: '30s' },
  { ms: 60_000, label: '1m' },
  { ms: 120_000, label: '2m' },
  { ms: 300_000, label: '5m' },
];

const store = createInitialStore();
const appEl = document.getElementById('app');
let isRendering = false;
let pointerDownInProgress = false;
let isImeComposing = false;

interface FocusBookmark {
  id?: string;
  action?: string;
  dataId?: string;
  dataTab?: string;
  dataRange?: string;
  dataValue?: string;
  dataFormat?: string;
  selectionStart?: number | null;
  selectionEnd?: number | null;
}

function captureFocusBookmark(): FocusBookmark | null {
  const active = document.activeElement;
  if (!(active instanceof HTMLElement) || !appEl?.contains(active)) {
    return null;
  }
  return {
    id: active.id || undefined,
    action: active.dataset.action || undefined,
    dataId: active.dataset.id || undefined,
    dataTab: active.dataset.tab || undefined,
    dataRange: active.dataset.range || undefined,
    dataValue:
      active.dataset.value !== undefined && active.dataset.value !== ''
        ? active.dataset.value
        : undefined,
    dataFormat: active.dataset.format || undefined,
    selectionStart: active instanceof HTMLInputElement ? active.selectionStart : undefined,
    selectionEnd: active instanceof HTMLInputElement ? active.selectionEnd : undefined,
  };
}

function restoreFocusBookmark(bm: FocusBookmark | null): void {
  if (!bm || !appEl) return;
  let target: HTMLElement | null = null;
  if (bm.id) {
    target = document.getElementById(bm.id);
  }
  if (!target && bm.action) {
    let selector = `[data-action="${CSS.escape(bm.action)}"]`;
    if (bm.dataId) selector += `[data-id="${CSS.escape(bm.dataId)}"]`;
    if (bm.dataTab) selector += `[data-tab="${CSS.escape(bm.dataTab)}"]`;
    if (bm.dataRange) selector += `[data-range="${CSS.escape(bm.dataRange)}"]`;
    if (bm.dataValue !== undefined) selector += `[data-value="${CSS.escape(bm.dataValue)}"]`;
    if (bm.dataFormat) selector += `[data-format="${CSS.escape(bm.dataFormat)}"]`;
    target = appEl.querySelector<HTMLElement>(selector);
  }
  if (target && !target.hasAttribute('disabled')) {
    target.focus({ preventScroll: true });
    if (
      target instanceof HTMLInputElement &&
      typeof bm.selectionStart === 'number' &&
      typeof bm.selectionEnd === 'number'
    ) {
      try {
        target.setSelectionRange(bm.selectionStart, bm.selectionEnd);
      } catch {
        // Ignore non-selectable input types
      }
    }
  }
}

function renderSegmentedTabs(activeTab: SidebarTab): string {
  const isAccounts = activeTab === 'accounts';
  const isActivity = activeTab === 'activity';

  return (
    `<nav class="seg-tabs" role="tablist" aria-label="Switcher views">` +
    `<button type="button" id="tab-btn-accounts" class="seg-tab${isAccounts ? ' is-active' : ''}" ` +
    `role="tab" aria-selected="${isAccounts ? 'true' : 'false'}" aria-controls="panel-accounts" ` +
    `tabindex="${isAccounts ? '0' : '-1'}" data-action="switch-tab" data-tab="accounts">Accounts</button>` +
    `<button type="button" id="tab-btn-activity" class="seg-tab${isActivity ? ' is-active' : ''}" ` +
    `role="tab" aria-selected="${isActivity ? 'true' : 'false'}" aria-controls="panel-activity" ` +
    `tabindex="${isActivity ? '0' : '-1'}" data-action="switch-tab" data-tab="activity">Activity</button>` +
    `</nav>`
  );
}

function renderErrorBanner(message: string | null): string {
  if (!message || message === store.dismissedErrorBanner) return '';
  return (
    `<div class="error-banner" role="alert">` +
    `<span class="error-banner-text">${escHtml(message)}</span>` +
    `<button type="button" class="icon-dismiss-btn" data-action="dismiss-error" aria-label="Dismiss error message" title="Dismiss">${ICON_CLOSE}</button>` +
    `</div>`
  );
}

function formatCustomPollLabel(ms: number): string {
  const sec = Math.max(30, Math.round(ms / 1000));
  if (sec % 60 === 0) {
    return `${sec / 60}m`;
  }
  return `${sec}s`;
}

function renderFooter(snapshot: SidebarSnapshot): string {
  const updatedText = formatRelativeUpdated(snapshot.lastUpdatedMs);
  const currentMs = snapshot.pollIntervalMs || 60_000;
  const hasPreset = POLL_OPTIONS.some((opt) => opt.ms === currentMs);
  const effectiveOptions = hasPreset
    ? POLL_OPTIONS
    : [...POLL_OPTIONS, { ms: currentMs, label: formatCustomPollLabel(currentMs) }].sort(
        (a, b) => a.ms - b.ms,
      );
  const optionsHtml = effectiveOptions
    .map(
      (opt) =>
        `<option value="${opt.ms}"${currentMs === opt.ms ? ' selected' : ''}>${escHtml(opt.label)}</option>`,
    )
    .join('');

  return (
    `<footer class="ag-footer">` +
    `<span id="lastUpdatedText" class="foot-updated tabular-nums">${escHtml(updatedText)}</span>` +
    `<label class="foot-refresh">` +
    `<span class="foot-refresh-lbl">Auto-refresh</span>` +
    `<select class="foot-select tabular-nums" data-action="set-poll-interval" aria-label="Auto-refresh interval">${optionsHtml}</select>` +
    `</label>` +
    `</footer>`
  );
}

function renderLoadingSkeleton(): string {
  return (
    `<section class="panel-card loading-card" role="status" aria-live="polite">` +
    `<div class="placeholder-title">Connecting…</div>` +
    `<p class="placeholder-desc">Loading accounts and quota state.</p>` +
    `</section>`
  );
}

function renderApp(): void {
  if (!appEl) return;

  isRendering = true;
  try {
    const prevScrollTop = Math.max(
      window.scrollY || 0,
      document.documentElement.scrollTop || 0,
      document.body.scrollTop || 0,
    );
    const focusBookmark = captureFocusBookmark();
    const prevDetails = appEl.querySelector<HTMLDetailsElement>('details.claude-compact-fold');
    if (prevDetails) {
      store.claudeFoldOpen = prevDetails.open;
    }

    const errorHtml = renderErrorBanner(store.snapshot.errorBanner);

    if (store.surface === 'explorer') {
      appEl.innerHTML =
        `<main class="explorer-shell${store.loading ? ' is-loading' : ''}">` +
        errorHtml +
        renderActivityView(store.snapshot.activity, 'explorer', store.snapshot.lastUpdatedMs) +
        `</main>`;
    } else {
      const bodyHtml =
        store.loading && !store.hasHydrated
          ? renderLoadingSkeleton()
          : store.activeTab === 'accounts'
            ? `<div id="panel-accounts" class="tab-panel" role="tabpanel" aria-labelledby="tab-btn-accounts">` +
              renderAccountsTab(store.snapshot, {
                openAsMenu: store.openAsMenu,
                openCardMenuId: store.openCardMenuId,
                claudeFoldOpen: store.claudeFoldOpen,
                expandedStandbyIds: store.expandedStandbyIds,
                standbyFilter: store.standbyFilter,
              }) +
              `</div>`
            : `<div id="panel-activity" class="tab-panel" role="tabpanel" aria-labelledby="tab-btn-activity">` +
              renderActivityView(store.snapshot.activity, 'sidebar', store.snapshot.lastUpdatedMs) +
              `</div>`;

      appEl.innerHTML =
        `<div class="sidebar-shell${store.loading ? ' is-loading' : ''}">` +
        renderSegmentedTabs(store.activeTab) +
        errorHtml +
        `<main class="sidebar-main">${bodyHtml}</main>` +
        renderFooter(store.snapshot) +
        `</div>`;
    }

    restoreFocusBookmark(focusBookmark);
    if (prevScrollTop > 0) {
      window.scrollTo(0, prevScrollTop);
    }
  } finally {
    isRendering = false;
  }
}

function switchTab(nextTab: SidebarTab, focusTab = false): void {
  if (store.surface !== 'sidebar' || store.activeTab === nextTab) return;
  store.activeTab = nextTab;
  store.openAsMenu = null;
  store.openCardMenuId = null;
  persistStore(store);
  renderApp();
  announceStatus(nextTab === 'accounts' ? 'Accounts tab selected' : 'Activity tab selected');
  if (focusTab) {
    document.getElementById(`tab-btn-${nextTab}`)?.focus();
  }
}

function setOpenAsMenu(nextMenu: AutoSwitchMenuKind | null, returnFocus = false): void {
  const prevMenu = store.openAsMenu;
  if (prevMenu === nextMenu) return;
  store.openAsMenu = nextMenu;
  if (nextMenu) {
    store.openCardMenuId = null;
  }
  renderApp();
  if (nextMenu) {
    const menuId = nextMenu === 'threshold' ? 'asThresholdMenu' : 'asPoolMenu';
    const focusTarget =
      document.querySelector<HTMLElement>(`#${menuId} .as-menu-opt.is-selected`) ??
      document.querySelector<HTMLElement>(`#${menuId} .as-menu-opt`);
    focusTarget?.focus({ preventScroll: true });
  } else if (returnFocus && prevMenu) {
    const btnId = prevMenu === 'threshold' ? 'asThresholdBtn' : 'asPoolBtn';
    document.getElementById(btnId)?.focus({ preventScroll: true });
  }
}

function setOpenCardMenu(nextCardId: string | null, returnFocus = false): void {
  const prevCardId = store.openCardMenuId;
  if (prevCardId === nextCardId) return;
  store.openCardMenuId = nextCardId;
  if (nextCardId) {
    store.openAsMenu = null;
  }
  renderApp();
  if (nextCardId) {
    const menuEl = document.getElementById(`card-menu-${nextCardId}`);
    menuEl?.querySelector<HTMLElement>('.card-menu-opt')?.focus({ preventScroll: true });
  } else if (returnFocus && prevCardId) {
    appEl
      ?.querySelector<HTMLElement>(`.card-more-btn[data-id="${CSS.escape(prevCardId)}"]`)
      ?.focus({ preventScroll: true });
  }
}

function closeAsMenuInPlace(returnFocus = false): void {
  const prevMenu = store.openAsMenu;
  if (!prevMenu) return;
  store.openAsMenu = null;
  const btnId = prevMenu === 'threshold' ? 'asThresholdBtn' : 'asPoolBtn';
  const menuId = prevMenu === 'threshold' ? 'asThresholdMenu' : 'asPoolMenu';
  const btn = document.getElementById(btnId);
  const menu = document.getElementById(menuId);
  menu?.classList.add('hidden');
  btn?.setAttribute('aria-expanded', 'false');
  btn?.closest('.as-dropdown')?.classList.remove('is-open');
  if (returnFocus) {
    btn?.focus({ preventScroll: true });
  }
}

function closeCardMenuInPlace(returnFocus = false): void {
  const prevCardId = store.openCardMenuId;
  if (!prevCardId) return;
  store.openCardMenuId = null;
  const menu = document.getElementById(`card-menu-${prevCardId}`);
  const btn = appEl?.querySelector<HTMLElement>(
    `.card-more-btn[data-id="${CSS.escape(prevCardId)}"]`,
  );
  menu?.classList.add('hidden');
  btn?.setAttribute('aria-expanded', 'false');
  btn?.closest('.hero-card, .standby-card')?.classList.remove('has-open-menu');
  if (returnFocus) {
    btn?.focus({ preventScroll: true });
  }
}

function handleFocusIn(event: FocusEvent): void {
  if (isRendering || pointerDownInProgress) return;
  const target = event.target;
  if (!(target instanceof Element)) return;
  if (store.openAsMenu) {
    const btnId = store.openAsMenu === 'threshold' ? 'asThresholdBtn' : 'asPoolBtn';
    const openDropdown = document.getElementById(btnId)?.closest('.as-dropdown');
    if (!openDropdown || target.closest('.as-dropdown') !== openDropdown) {
      closeAsMenuInPlace(false);
    }
  }
  if (store.openCardMenuId) {
    const openWrap = document
      .getElementById(`card-menu-${store.openCardMenuId}`)
      ?.closest('.card-menu-wrap');
    if (!openWrap || target.closest('.card-menu-wrap') !== openWrap) {
      closeCardMenuInPlace(false);
    }
  }
}

function handleClick(event: MouseEvent): void {
  const rawTarget = event.target;
  if (!(rawTarget instanceof Element)) return;

  // Close Auto-Switch dropdown menu when clicking outside (DOM-preserving so sibling button clicks stay intact)
  if (store.openAsMenu) {
    const btnId = store.openAsMenu === 'threshold' ? 'asThresholdBtn' : 'asPoolBtn';
    const openDropdown = document.getElementById(btnId)?.closest('.as-dropdown');
    if (!openDropdown || rawTarget.closest('.as-dropdown') !== openDropdown) {
      closeAsMenuInPlace(false);
    }
  }
  // Close Account card overflow menu when clicking outside
  if (store.openCardMenuId) {
    const openWrap = document
      .getElementById(`card-menu-${store.openCardMenuId}`)
      ?.closest('.card-menu-wrap');
    if (!openWrap || rawTarget.closest('.card-menu-wrap') !== openWrap) {
      closeCardMenuInPlace(false);
    }
  }

  const actionEl = rawTarget.closest<HTMLElement>('[data-action]');
  if (!actionEl) return;
  if (actionEl instanceof HTMLButtonElement && actionEl.disabled) return;

  const action = actionEl.dataset.action;
  switch (action) {
    case 'switch-tab': {
      const tab = actionEl.dataset.tab;
      if (tab === 'accounts' || tab === 'activity') {
        switchTab(tab, true);
      }
      break;
    }
    case 'toggle-as-menu': {
      const menu = actionEl.dataset.menu;
      if (menu === 'threshold' || menu === 'pool') {
        setOpenAsMenu(store.openAsMenu === menu ? null : menu, true);
      }
      break;
    }
    case 'select-as-threshold': {
      const val = parseInt(actionEl.dataset.value ?? '', 10);
      if (!Number.isNaN(val)) {
        store.openAsMenu = null;
        store.snapshot = {
          ...store.snapshot,
          autoSwitch: { ...store.snapshot.autoSwitch, threshold: val },
        };
        renderApp();
        document.getElementById('asThresholdBtn')?.focus({ preventScroll: true });
        postToHost({ type: 'updateAutoSwitch', patch: { threshold: val } });
        announceStatus(`Auto-Switch threshold set to ≤ ${val}%`);
      }
      break;
    }
    case 'select-as-pool': {
      const val = actionEl.dataset.value as AutoSwitchPoolMode | undefined;
      if (val === 'any' || val === 'gemini' || val === 'claude') {
        store.openAsMenu = null;
        store.snapshot = {
          ...store.snapshot,
          autoSwitch: { ...store.snapshot.autoSwitch, pool: val },
        };
        renderApp();
        document.getElementById('asPoolBtn')?.focus({ preventScroll: true });
        postToHost({ type: 'updateAutoSwitch', patch: { pool: val } });
        announceStatus(`Auto-Switch pool set to ${val}`);
      }
      break;
    }
    case 'toggle-autoswitch': {
      const nextEnabled = !store.snapshot.autoSwitch.enabled;
      store.snapshot = {
        ...store.snapshot,
        autoSwitch: { ...store.snapshot.autoSwitch, enabled: nextEnabled },
      };
      renderApp();
      postToHost({ type: 'updateAutoSwitch', patch: { enabled: nextEnabled } });
      announceStatus(nextEnabled ? 'Auto-Switch enabled' : 'Auto-Switch disabled');
      break;
    }
    case 'toggle-standby-expand': {
      const accountId = actionEl.dataset.id;
      if (accountId) {
        if (store.expandedStandbyIds.has(accountId)) {
          store.expandedStandbyIds.delete(accountId);
        } else {
          store.expandedStandbyIds.add(accountId);
        }
        renderApp();
      }
      break;
    }
    case 'toggle-card-menu': {
      const cardId = actionEl.dataset.id;
      if (cardId) {
        setOpenCardMenu(store.openCardMenuId === cardId ? null : cardId, true);
      }
      break;
    }
    case 'copy-account-token': {
      const accountId = actionEl.dataset.id;
      if (accountId) {
        if (store.openCardMenuId) {
          setOpenCardMenu(null, true);
        }
        postToHost({ type: 'copyAccountToken', accountId });
        announceStatus('Copying account refresh token…');
      }
      break;
    }
    case 'switch-account': {
      const accountId = actionEl.dataset.id;
      if (accountId) {
        postToHost({ type: 'switchAccount', accountId });
        announceStatus('Switching account…');
      }
      break;
    }
    case 'reauth-account': {
      const accountId = actionEl.dataset.id;
      if (accountId) {
        postToHost({ type: 'reauthAccount', accountId });
      }
      break;
    }
    case 'set-account-label': {
      const accountId = actionEl.dataset.id;
      if (accountId) {
        if (store.openCardMenuId) {
          setOpenCardMenu(null, true);
        }
        postToHost({ type: 'setAccountLabel', accountId });
        announceStatus('Opening account label input…');
      }
      break;
    }
    case 'clear-standby-filter': {
      if (store.standbyFilter) {
        store.standbyFilter = '';
        persistStore(store);
        renderApp();
        document.getElementById('standbyFilterInput')?.focus({ preventScroll: true });
        announceStatus('Account filter cleared');
      }
      break;
    }
    case 'add-account-channel': {
      const accountId = actionEl.dataset.id;
      if (accountId) {
        if (store.openCardMenuId) {
          setOpenCardMenu(null, true);
        }
        postToHost({ type: 'addAccountChannel', accountId });
        announceStatus('Opening OAuth channel selector…');
      }
      break;
    }
    case 'remove-account': {
      const accountId = actionEl.dataset.id;
      if (accountId) {
        if (store.openCardMenuId) {
          setOpenCardMenu(null, true);
        }
        postToHost({ type: 'removeAccount', accountId });
      }
      break;
    }
    case 'capture-current': {
      postToHost({ type: 'captureCurrent' });
      announceStatus('Capturing current account…');
      break;
    }
    case 'add-account': {
      postToHost({ type: 'addAccount' });
      break;
    }
    case 'add-account-by-token': {
      postToHost({ type: 'addAccountByToken' });
      break;
    }
    case 'import-backup': {
      postToHost({ type: 'importBackup' });
      break;
    }
    case 'set-activity-range': {
      const range = actionEl.dataset.range;
      if (isValidActivityRange(range)) {
        if (store.snapshot.activity) {
          store.snapshot = {
            ...store.snapshot,
            activity: { ...store.snapshot.activity, range },
          };
          renderApp();
        }
        postToHost({ type: 'setActivityRange', range });
        announceStatus(`Activity range set to ${range}`);
      }
      break;
    }
    case 'open-activity-explorer': {
      postToHost({ type: 'openActivityExplorer' });
      break;
    }
    case 'export-activity': {
      const format = actionEl.dataset.format;
      if (format === 'csv' || format === 'json') {
        postToHost({ type: 'exportActivity', format });
        announceStatus(`Exporting activity report as ${format.toUpperCase()}…`);
      }
      break;
    }
    case 'refresh': {
      postToHost({ type: 'refresh' });
      announceStatus('Refreshing…');
      break;
    }
    case 'dismiss-error': {
      store.dismissedErrorBanner = store.snapshot.errorBanner;
      store.snapshot = { ...store.snapshot, errorBanner: null };
      renderApp();
      break;
    }
  }
}

function applyStandbyFilterInput(el: HTMLInputElement): void {
  store.standbyFilter = el.value.slice(0, 80);
  persistStore(store);
  renderApp();
}

function handleInput(event: Event): void {
  const el = event.target;
  if (!(el instanceof HTMLInputElement)) return;
  if (el.dataset.action === 'filter-standby') {
    if (isImeComposing || (event as InputEvent).isComposing) return;
    applyStandbyFilterInput(el);
  }
}

function handleChange(event: Event): void {
  const el = event.target;
  if (!(el instanceof HTMLSelectElement)) return;
  if (el.dataset.action === 'set-poll-interval') {
    const ms = parseInt(el.value, 10);
    if (!Number.isNaN(ms) && ms >= 30_000) {
      store.snapshot = { ...store.snapshot, pollIntervalMs: ms };
      persistStore(store);
      postToHost({ type: 'setPollInterval', ms });
    }
  }
}

function handleKeydown(event: KeyboardEvent): void {
  if (event.key === 'Escape') {
    if (store.openCardMenuId) {
      event.preventDefault();
      setOpenCardMenu(null, true);
      return;
    }
    if (store.openAsMenu) {
      event.preventDefault();
      setOpenAsMenu(null, true);
      return;
    }
    if (
      event.target instanceof HTMLInputElement &&
      event.target.dataset.action === 'filter-standby' &&
      store.standbyFilter
    ) {
      event.preventDefault();
      store.standbyFilter = '';
      persistStore(store);
      renderApp();
      document.getElementById('standbyFilterInput')?.focus({ preventScroll: true });
      return;
    }
  }

  if (event.key === 'Tab') {
    if (store.openCardMenuId) {
      const openWrap = document
        .getElementById(`card-menu-${store.openCardMenuId}`)
        ?.closest('.card-menu-wrap');
      const inside = event.target instanceof Element && Boolean(openWrap?.contains(event.target));
      closeCardMenuInPlace(inside);
    }
    if (store.openAsMenu) {
      const btnId = store.openAsMenu === 'threshold' ? 'asThresholdBtn' : 'asPoolBtn';
      const openDrop = document.getElementById(btnId)?.closest('.as-dropdown');
      const inside = event.target instanceof Element && Boolean(openDrop?.contains(event.target));
      closeAsMenuInPlace(inside);
    }
    return;
  }

  const target = event.target;
  if (store.openCardMenuId && target instanceof HTMLElement && target.closest('.card-menu')) {
    const menuEl = target.closest('.card-menu');
    const opts = menuEl ? Array.from(menuEl.querySelectorAll<HTMLElement>('.card-menu-opt')) : [];
    const curIdx = opts.indexOf(target);
    if (opts.length > 0 && curIdx !== -1) {
      if (event.key === 'ArrowDown') {
        event.preventDefault();
        opts[(curIdx + 1) % opts.length]?.focus();
        return;
      }
      if (event.key === 'ArrowUp') {
        event.preventDefault();
        opts[(curIdx - 1 + opts.length) % opts.length]?.focus();
        return;
      }
      if (event.key === 'Home') {
        event.preventDefault();
        opts[0]?.focus();
        return;
      }
      if (event.key === 'End') {
        event.preventDefault();
        opts[opts.length - 1]?.focus();
        return;
      }
    }
  }
  if (store.openAsMenu && target instanceof HTMLElement && target.closest('.as-menu')) {
    const menuEl = target.closest('.as-menu');
    const opts = menuEl ? Array.from(menuEl.querySelectorAll<HTMLElement>('.as-menu-opt')) : [];
    const curIdx = opts.indexOf(target);
    if (opts.length > 0 && curIdx !== -1) {
      if (event.key === 'ArrowDown') {
        event.preventDefault();
        opts[(curIdx + 1) % opts.length]?.focus();
        return;
      }
      if (event.key === 'ArrowUp') {
        event.preventDefault();
        opts[(curIdx - 1 + opts.length) % opts.length]?.focus();
        return;
      }
      if (event.key === 'Home') {
        event.preventDefault();
        opts[0]?.focus();
        return;
      }
      if (event.key === 'End') {
        event.preventDefault();
        opts[opts.length - 1]?.focus();
        return;
      }
    }
  }

  if (target instanceof HTMLElement && target.getAttribute('role') === 'tab') {
    if (event.key === 'ArrowLeft' || event.key === 'ArrowRight') {
      event.preventDefault();
      const next: SidebarTab = store.activeTab === 'accounts' ? 'activity' : 'accounts';
      switchTab(next, true);
    } else if (event.key === 'Home') {
      event.preventDefault();
      switchTab('accounts', true);
    } else if (event.key === 'End') {
      event.preventDefault();
      switchTab('activity', true);
    }
  }
}

function handleHostMessage(event: MessageEvent): void {
  const msg = event.data as ExtensionToWebviewMessage | undefined;
  if (!msg || typeof msg !== 'object' || typeof msg.type !== 'string') return;

  switch (msg.type) {
    case 'snapshot': {
      const incoming = msg.snapshot;
      if (!incoming) return;
      if (!incoming.errorBanner || incoming.errorBanner !== store.dismissedErrorBanner) {
        store.dismissedErrorBanner = null;
      }
      if (
        store.surface === 'sidebar' &&
        (incoming.activeTab === 'accounts' || incoming.activeTab === 'activity') &&
        incoming.activeTab !== store.lastHostRequestedTab
      ) {
        store.activeTab = incoming.activeTab;
        store.lastHostRequestedTab = incoming.activeTab;
      }
      if (
        store.openCardMenuId &&
        (!Array.isArray(incoming.accountCards) ||
          !incoming.accountCards.some((card) => card.id === store.openCardMenuId))
      ) {
        store.openCardMenuId = null;
      }
      store.snapshot = incoming;
      store.hasHydrated = true;
      store.loading = false;
      persistStore(store);
      renderApp();
      break;
    }
    case 'loading': {
      store.loading = Boolean(msg.loading);
      if (store.hasHydrated) {
        const shell = appEl?.querySelector('.sidebar-shell, .explorer-shell');
        shell?.classList.toggle('is-loading', store.loading);
      } else {
        renderApp();
      }
      break;
    }
    case 'error': {
      const nextErr = msg.message ?? null;
      if (nextErr) {
        store.dismissedErrorBanner = null;
      }
      store.snapshot = { ...store.snapshot, errorBanner: nextErr };
      store.loading = false;
      renderApp();
      break;
    }
  }
}

// Attach delegated listeners ONCE (zero listener leaks across re-renders)
document.addEventListener(
  'pointerdown',
  () => {
    pointerDownInProgress = true;
  },
  true,
);
document.addEventListener(
  'pointerup',
  () => {
    pointerDownInProgress = false;
  },
  true,
);
document.addEventListener(
  'pointercancel',
  () => {
    pointerDownInProgress = false;
  },
  true,
);
window.addEventListener('blur', () => {
  pointerDownInProgress = false;
});
document.addEventListener('click', handleClick);
document.addEventListener('keydown', handleKeydown);
document.addEventListener('focusin', handleFocusIn);
document.addEventListener('contextmenu', (event) => {
  event.preventDefault();
});
appEl?.addEventListener('compositionstart', () => {
  isImeComposing = true;
});
appEl?.addEventListener('compositionend', (event) => {
  isImeComposing = false;
  const el = event.target;
  if (el instanceof HTMLInputElement && el.dataset.action === 'filter-standby') {
    applyStandbyFilterInput(el);
  }
});
appEl?.addEventListener('input', handleInput);
appEl?.addEventListener('change', handleChange);
appEl?.addEventListener(
  'toggle',
  (event) => {
    const target = event.target;
    if (target instanceof HTMLDetailsElement && target.dataset.fold === 'claude') {
      store.claudeFoldOpen = target.open;
    }
  },
  true,
);
window.addEventListener('message', handleHostMessage);

// Lightweight relative timestamp ticker (updates text node only; zero DOM churn)
window.setInterval(() => {
  if (document.hidden || !store.snapshot.lastUpdatedMs) return;
  const el = document.getElementById('lastUpdatedText');
  if (el) {
    el.textContent = formatRelativeUpdated(store.snapshot.lastUpdatedMs);
  }
}, 15_000);

// Mirror VS Code's `body.vscode-*` theme class onto `<html>` and `#app.ag-root` (`container-type: inline-size`)
// and re-render `#app` on live theme changes so Blink flushes `@container` & `MatchedPropertiesCache` deterministically.
let activeThemeSignature = '';

function readBodyThemeClasses(): string[] {
  return Array.from(document.body.classList).filter((cls) => cls.startsWith('vscode-'));
}

function computeThemeSignature(themeClasses: readonly string[]): string {
  const kind = document.body.dataset.vscodeThemeKind ?? '';
  return `${[...themeClasses].sort().join(' ')}|${kind}`;
}

function syncTargetThemeClasses(target: Element, themeClasses: readonly string[]): void {
  for (const cls of Array.from(target.classList)) {
    if (cls.startsWith('vscode-') && !themeClasses.includes(cls)) {
      target.classList.remove(cls);
    }
  }
  for (const cls of themeClasses) {
    if (!target.classList.contains(cls)) {
      target.classList.add(cls);
    }
  }
}

function syncRootThemeClass(allowLiveRerender: boolean): void {
  const themeClasses = readBodyThemeClasses();
  const nextSignature = computeThemeSignature(themeClasses);
  syncTargetThemeClasses(document.documentElement, themeClasses);
  if (appEl) {
    syncTargetThemeClasses(appEl, themeClasses);
  }
  const changed = activeThemeSignature !== '' && activeThemeSignature !== nextSignature;
  activeThemeSignature = nextSignature;

  if (allowLiveRerender && changed && appEl) {
    const prevScrollTop = Math.max(
      window.scrollY || 0,
      document.documentElement.scrollTop || 0,
      document.body.scrollTop || 0,
    );
    const focusBookmark = captureFocusBookmark();
    document.documentElement.classList.add('ag-theme-switching');
    // CSP-safe LayoutObject detach/reattach on `document.body` forces Chromium Blink to discard
    // cached `MatchedPropertiesCache` / root-background propagation `ComputedStyle` across `body` and `@container` `#app`.
    document.body.classList.add('ag-theme-recalc');
    void document.documentElement.offsetHeight;
    document.body.classList.remove('ag-theme-recalc');
    renderApp();
    void document.documentElement.offsetHeight;
    void document.body.offsetHeight;
    void appEl.offsetHeight;
    document.documentElement.classList.remove('ag-theme-switching');
    restoreFocusBookmark(focusBookmark);
    if (prevScrollTop > 0) {
      window.scrollTo(0, prevScrollTop);
    }
  }
}

syncRootThemeClass(false);
if (typeof MutationObserver !== 'undefined') {
  new MutationObserver(() => syncRootThemeClass(true)).observe(document.body, {
    attributes: true,
    attributeFilter: ['class', 'data-vscode-theme-kind'],
  });
}

// Frame-1 paint from persisted state + handshake with Extension Host
renderApp();
postToHost({ type: 'ready' });
