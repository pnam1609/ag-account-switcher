/**
 * Accounts Tab Renderer — Quiet Operate Minimalism v2.1.
 * Strict CSP compliance: zero inline style attributes, zero raw hex literals.
 * All meter widths use `.w-0`..`.w-100` utility classes.
 */

import type {
  AccountCard,
  AutoSwitchConfigView,
  DeferredSwitchView,
  QuotaSummaryGroup,
  QuotaWindowBucket,
  SidebarSnapshot,
} from '../../core/types';
import {
  buildCardContextAttr,
  clampPct,
  escHtml,
  formatCardCredits,
  formatCountdown,
  isBucketLow,
  normalizeTier,
  pickQuotaPools,
} from '../format';
import {
  ICON_CHECK,
  ICON_CHEVRON_DOWN_SM,
  ICON_CHEVRON_RIGHT,
  ICON_CLOCK,
  ICON_ERROR,
  ICON_INFO,
  ICON_KEY,
  ICON_ORBIT,
  ICON_SWAP,
  ICON_WARN,
} from '../icons';
import type { AutoSwitchMenuKind } from '../state';

const THRESHOLD_OPTIONS = [0, 5, 10, 15, 20] as const;

const POOL_OPTIONS: ReadonlyArray<{ value: AutoSwitchConfigView['pool']; label: string }> = [
  { value: 'any', label: 'Any' },
  { value: 'gemini', label: 'Gemini' },
  { value: 'claude', label: 'Claude' },
];

export interface AccountsRenderOptions {
  restartInfoOpen: boolean;
  openAsMenu: AutoSwitchMenuKind | null;
  claudeFoldOpen: boolean;
  expandedStandbyIds: ReadonlySet<string>;
}

function renderControlPod(
  autoSwitch: AutoSwitchConfigView,
  cleanRestartOnSwitch: boolean,
  restartInfoOpen: boolean,
  openAsMenu: AutoSwitchMenuKind | null,
): string {
  const threadSafe = autoSwitch.threadMode !== 'force';
  const modeLabel = threadSafe ? 'Safe' : 'Instant';
  const modeTitle = threadSafe
    ? 'Safe mode: waits for active chat threads before restarting hub'
    : 'Instant mode: switches immediately even if a chat thread is active';

  const activePoolLabel =
    POOL_OPTIONS.find((p) => p.value === autoSwitch.pool)?.label ?? 'Any';

  const thresholdOpen = openAsMenu === 'threshold';
  const poolOpen = openAsMenu === 'pool';

  const thresholdOptsHtml = THRESHOLD_OPTIONS.map((v) => {
    const selected = autoSwitch.threshold === v;
    return (
      `<button type="button" role="option" class="as-menu-opt tabular-nums${selected ? ' is-selected' : ''}" ` +
      `aria-selected="${selected ? 'true' : 'false'}" data-action="select-as-threshold" data-value="${v}">` +
      `<span>≤ ${v}%</span>` +
      `<span class="as-menu-check" aria-hidden="true">${selected ? ICON_CHECK : ''}</span>` +
      `</button>`
    );
  }).join('');

  const poolOptsHtml = POOL_OPTIONS.map((p) => {
    const selected = autoSwitch.pool === p.value;
    return (
      `<button type="button" role="option" class="as-menu-opt${selected ? ' is-selected' : ''}" ` +
      `aria-selected="${selected ? 'true' : 'false'}" data-action="select-as-pool" data-value="${p.value}">` +
      `<span>${escHtml(p.label)}</span>` +
      `<span class="as-menu-check" aria-hidden="true">${selected ? ICON_CHECK : ''}</span>` +
      `</button>`
    );
  }).join('');

  return (
    `<section class="control-pod" aria-label="Automation and Switch Behavior">` +
    `<div class="pod-row">` +
    `<div class="pod-left">` +
    `<button type="button" role="switch" aria-checked="${autoSwitch.enabled ? 'true' : 'false'}" aria-label="Enable Auto-Switch" class="sw-toggle" data-action="toggle-autoswitch"></button>` +
    `<span class="pod-label">Auto-Switch</span>` +
    `</div>` +
    `<div class="pod-as-chips">` +
    `<div class="as-dropdown as-dropdown-threshold${thresholdOpen ? ' is-open' : ''}">` +
    `<button type="button" id="asThresholdBtn" class="as-chip as-chip-threshold" data-action="toggle-as-menu" data-menu="threshold" aria-haspopup="listbox" aria-expanded="${thresholdOpen ? 'true' : 'false'}" aria-controls="asThresholdMenu" aria-label="Auto-Switch low quota threshold" title="Trigger threshold">` +
    `<span class="as-chip-face tabular-nums"><span>≤ ${autoSwitch.threshold}%</span>${ICON_CHEVRON_DOWN_SM}</span>` +
    `</button>` +
    `<div id="asThresholdMenu" class="as-menu${thresholdOpen ? '' : ' hidden'}" role="listbox" aria-label="Trigger threshold">${thresholdOptsHtml}</div>` +
    `</div>` +
    `<div class="as-dropdown as-dropdown-pool${poolOpen ? ' is-open' : ''}">` +
    `<button type="button" id="asPoolBtn" class="as-chip as-chip-pool" data-action="toggle-as-menu" data-menu="pool" aria-haspopup="listbox" aria-expanded="${poolOpen ? 'true' : 'false'}" aria-controls="asPoolMenu" aria-label="Auto-Switch monitored quota pool" title="Monitored pool">` +
    `<span class="as-chip-face"><span>${escHtml(activePoolLabel)}</span>${ICON_CHEVRON_DOWN_SM}</span>` +
    `</button>` +
    `<div id="asPoolMenu" class="as-menu${poolOpen ? '' : ' hidden'}" role="listbox" aria-label="Monitored quota pool">${poolOptsHtml}</div>` +
    `</div>` +
    `<button type="button" class="as-chip as-chip-mode" data-action="toggle-thread-mode" aria-pressed="${threadSafe ? 'false' : 'true'}" title="${escHtml(modeTitle)}">${modeLabel}</button>` +
    `</div>` +
    `</div>` +
    `<div class="pod-divider" role="separator"></div>` +
    `<div class="pod-row">` +
    `<div class="pod-left">` +
    `<button type="button" role="switch" aria-checked="${cleanRestartOnSwitch ? 'true' : 'false'}" aria-label="Restart IDE on manual account switch" class="sw-toggle" data-action="toggle-clean-restart"></button>` +
    `<span class="pod-label">Restart IDE</span>` +
    `<button type="button" id="restartInfoBtn" class="info-btn" data-action="toggle-restart-info" aria-label="About Restart IDE on Switch" aria-expanded="${restartInfoOpen ? 'true' : 'false'}" aria-controls="restartInfoPopover" title="About Restart IDE on Switch">${ICON_INFO}</button>` +
    `</div>` +
    `</div>` +
    `<div id="restartInfoPopover" class="info-popover${restartInfoOpen ? '' : ' hidden'}" role="region" aria-label="Clean IDE Restart details">` +
    `<div class="info-pop-title">Clean IDE Restart on Switch</div>` +
    `<p class="info-pop-body">Restarts open VS Code and Antigravity windows cleanly on manual switch. Unsaved files are preserved, Welcome prompts are skipped, and running AI tasks continue automatically on the new account. When off, reloads in-place without closing windows (running tasks may stop and a Welcome prompt may appear).</p>` +
    `<div class="info-pop-note" role="note">` +
    `<span class="info-pop-note-icon" aria-hidden="true">${ICON_WARN}</span>` +
    `<span class="info-pop-note-text">Note: You will be asked to confirm if an active terminal command, task, or debug session would be interrupted.</span>` +
    `</div>` +
    `</div>` +
    `</section>`
  );
}

function renderDeferredNotice(deferred: DeferredSwitchView | null): string {
  if (!deferred) return '';
  const count = deferred.activeCascades?.length ?? 1;
  const threadLabel = `${count} active thread${count !== 1 ? 's' : ''}`;
  const fullText = `Queued → ${deferred.email} (waiting for ${threadLabel})`;

  return (
    `<div class="notice-strip notice-queued" role="status" aria-live="polite">` +
    `<span class="dot-sm dot-warn" aria-hidden="true"></span>` +
    `<span class="notice-text" title="${escHtml(fullText)}">` +
    `Queued → <span class="notice-strong" translate="no">${escHtml(deferred.email)}</span> ` +
    `<span class="notice-muted">(waiting for ${escHtml(threadLabel)})</span>` +
    `</span>` +
    `<div class="notice-actions">` +
    `<button type="button" class="notice-link-btn" data-action="force-deferred-switch" title="Switch now (may interrupt active chat)">Now</button>` +
    `<button type="button" class="notice-link-btn is-muted" data-action="cancel-deferred-switch" title="Cancel queued switch">Cancel</button>` +
    `</div>` +
    `</div>`
  );
}

function renderWindowMeterRow(
  kind: '5h' | '7d',
  bucket: QuotaWindowBucket | undefined,
  threshold: number,
  poolName: string,
): string {
  if (!bucket) return '';
  const pct = clampPct(bucket.percentage);
  const low = kind === '5h' && isBucketLow(bucket, threshold);
  const countdown = formatCountdown(bucket.resetTime);
  const resetDisplay = countdown || '—';
  const resetHint = countdown ? ` (resets in ${countdown})` : '';
  const tooltip = `${poolName} ${kind}: ${pct}% remaining${resetHint}`;
  const barKindCls = kind === '5h' ? 'bar-5h' : 'bar-7d';
  const trackKindCls = kind === '5h' ? 'track-5h' : 'track-7d';

  return (
    `<div class="meter-row" title="${escHtml(tooltip)}">` +
    `<span class="meter-win tabular-nums">${ICON_CLOCK}<span>${kind}</span></span>` +
    `<div class="meter-track ${trackKindCls}" role="progressbar" aria-label="${escHtml(poolName)} ${kind} quota" aria-valuenow="${pct}" aria-valuemin="0" aria-valuemax="100">` +
    `<div class="bar-fill ${barKindCls} w-${pct}${low ? ' is-low' : ''}"></div>` +
    `</div>` +
    `<span class="meter-pct tabular-nums${low ? ' is-low' : ''}${kind === '7d' ? ' is-secondary' : ''}">${pct}%</span>` +
    `<span class="meter-reset tabular-nums${low ? ' is-low' : ''}">${escHtml(resetDisplay)}</span>` +
    `</div>`
  );
}

function renderPoolBlock(
  title: string,
  group: QuotaSummaryGroup,
  threshold: number,
  showTitle = true,
  poolKind: 'gemini' | 'claude' = 'gemini',
): string {
  const rows =
    renderWindowMeterRow('5h', group.fiveHour, threshold, title) +
    renderWindowMeterRow('7d', group.weekly, threshold, title);
  if (!rows) return '';

  const hdr = showTitle
    ? `<div class="pool-hdr"><span class="pool-name">${escHtml(title)}</span></div>`
    : '';

  return `<div class="pool-block pool-${poolKind}">${hdr}${rows}</div>`;
}

function renderClaudeCompactFold(
  group: QuotaSummaryGroup,
  threshold: number,
  isOpen: boolean,
): string {
  const fivePct = group.fiveHour ? clampPct(group.fiveHour.percentage) : null;
  const weekPct = group.weekly ? clampPct(group.weekly.percentage) : null;
  const low = isBucketLow(group.fiveHour, threshold);
  const summaryParts: string[] = [];
  if (fivePct !== null) summaryParts.push(`5h ${fivePct}%`);
  if (weekPct !== null) summaryParts.push(`7d ${weekPct}%`);
  const summaryText = summaryParts.join(' · ') || 'No data';

  const bodyRows =
    renderWindowMeterRow('5h', group.fiveHour, threshold, 'Claude') +
    renderWindowMeterRow('7d', group.weekly, threshold, 'Claude');

  return (
    `<details class="claude-compact-fold pool-claude" data-fold="claude"${isOpen ? ' open' : ''}>` +
    `<summary class="claude-fold-summary">` +
    `<span class="fold-left">${ICON_CHEVRON_RIGHT}<span class="fold-name">Claude</span></span>` +
    `<span class="fold-meta tabular-nums${low ? ' is-low' : ''}">${escHtml(summaryText)}</span>` +
    `</summary>` +
    `<div class="claude-fold-body">${bodyRows}</div>` +
    `</details>`
  );
}

function renderHeroCard(
  card: AccountCard,
  threshold: number,
  claudeFoldOpen: boolean,
): string {
  const safeId = escHtml(card.id);
  const safeEmail = escHtml(card.email);
  const safeTrackingId = card.trackingId ? escHtml(card.trackingId) : '';
  const tier = normalizeTier(card.tierName, card.tierId);
  const credits = formatCardCredits(card);
  const ctxAttr = buildCardContextAttr(card.trackingId);
  const isBlocked = Boolean(card.validationBlocked || card.banned);

  let rightMeta = '';
  if (isBlocked && safeTrackingId) {
    rightMeta =
      `<div class="hero-right">` +
      `<button type="button" class="pill-btn" data-action="reauth-account" data-id="${safeTrackingId}" aria-label="Verify ${safeEmail}">Verify</button>` +
      `</div>`;
  } else if (card.isUntracked) {
    rightMeta =
      `<div class="hero-right">` +
      `<button type="button" class="pill-btn" data-action="capture-current" aria-label="Save ${safeEmail} to vault">Save</button>` +
      `</div>`;
  } else if (credits || safeTrackingId) {
    const creditsHtml = credits
      ? `<span class="hero-credits tabular-nums">${escHtml(credits)}</span>`
      : '';
    const copyKeyHtml = safeTrackingId
      ? `<button type="button" class="card-icon-btn key-copy-btn" data-action="copy-account-token" data-id="${safeTrackingId}" title="Copy refresh token for ${safeEmail}" aria-label="Copy refresh token for ${safeEmail}">${ICON_KEY}</button>`
      : '';
    rightMeta = `<div class="hero-right">${creditsHtml}${copyKeyHtml}</div>`;
  }

  let bodyHtml = '';
  if (isBlocked) {
    const errText = card.errorMessage || 'Session expired · Re-authentication required';
    bodyHtml =
      `<div class="hero-status-line is-error" title="${escHtml(errText)}">` +
      `<span class="err-full">${escHtml(errText)}</span>` +
      `<span class="err-short">Re-authentication required</span>` +
      `</div>`;
  } else if (card.isError) {
    const errText = card.errorMessage || 'Unable to load quota data';
    bodyHtml = `<div class="hero-status-line is-error" title="${escHtml(errText)}">${escHtml(errText)}</div>`;
  } else {
    const { gemini, claude } = pickQuotaPools(card.quotaGroups);
    const geminiHtml = gemini ? renderPoolBlock('Gemini', gemini, threshold, true, 'gemini') : '';
    const claudeFullHtml = claude
      ? `<div class="claude-full">${renderPoolBlock('Claude', claude, threshold, true, 'claude')}</div>`
      : '';
    const claudeFoldHtml = claude
      ? renderClaudeCompactFold(claude, threshold, claudeFoldOpen)
      : '';

    if (geminiHtml || claudeFullHtml) {
      bodyHtml = `<div class="hero-pools">${geminiHtml}${claudeFullHtml}${claudeFoldHtml}</div>`;
    } else {
      bodyHtml = `<div class="hero-status-line is-muted">Waiting for quota data…</div>`;
    }
  }

  return (
    `<article class="hero-card" data-account-id="${safeId}"${ctxAttr} aria-label="Active account ${safeEmail}">` +
    `<div class="hero-header">` +
    `<span class="active-dot" aria-hidden="true" title="Active account"></span>` +
    `<span class="acct-email hero-email" translate="no" title="${safeEmail}">${safeEmail}</span>` +
    `<span class="tier-pill tier-${tier.variant}" title="${escHtml(tier.tooltip)}">${escHtml(tier.label)}</span>` +
    rightMeta +
    `</div>` +
    `<div class="card-divider" role="separator"></div>` +
    bodyHtml +
    `</article>`
  );
}

function renderStandbyCard(
  card: AccountCard,
  threshold: number,
  isExpanded: boolean,
): string {
  const safeId = escHtml(card.id);
  const safeEmail = escHtml(card.email);
  const safeTrackingId = card.trackingId ? escHtml(card.trackingId) : '';
  const tier = normalizeTier(card.tierName, card.tierId);
  const ctxAttr = buildCardContextAttr(card.trackingId);
  const isBlocked = Boolean(card.validationBlocked || card.banned);

  if (isBlocked || card.isError) {
    const errText = isBlocked
      ? 'Session expired · Re-authentication required'
      : card.errorMessage || 'Account unavailable';

    const actionHtml = safeTrackingId
      ? `<button type="button" class="pill-btn" data-action="reauth-account" data-id="${safeTrackingId}" aria-label="Verify ${safeEmail}">Verify</button>`
      : card.isUntracked
        ? `<button type="button" class="pill-btn" data-action="capture-current" aria-label="Save ${safeEmail}">Save</button>`
        : '';

    return (
      `<article class="standby-card is-blocked" data-account-id="${safeId}"${ctxAttr}>` +
      `<div class="standby-top">` +
      `<span class="lead-ico is-error">${ICON_ERROR}</span>` +
      `<span class="acct-email" translate="no" title="${safeEmail}">${safeEmail}</span>` +
      `<span class="tier-pill tier-${tier.variant}" title="${escHtml(tier.tooltip)}">${escHtml(tier.label)}</span>` +
      actionHtml +
      `</div>` +
      `<div class="standby-err-line" title="${escHtml(errText)}">` +
      `<span class="err-full">${escHtml(errText)}</span>` +
      `<span class="err-short">${isBlocked ? 'Re-authentication required' : escHtml(errText)}</span>` +
      `</div>` +
      `</article>`
    );
  }

  const { gemini, claude } = pickQuotaPools(card.quotaGroups);
  const gLow = isBucketLow(gemini?.fiveHour, threshold);
  const cLow = isBucketLow(claude?.fiveHour, threshold);
  const anyLow = gLow || cLow;

  let actionsHtml = '';
  if (safeTrackingId) {
    const disabledAttr = card.isPendingTarget ? ' disabled' : '';
    actionsHtml =
      `<div class="standby-actions">` +
      `<button type="button" class="card-icon-btn key-copy-btn" data-action="copy-account-token" data-id="${safeTrackingId}" title="Copy refresh token for ${safeEmail}" aria-label="Copy refresh token for ${safeEmail}">${ICON_KEY}</button>` +
      `<button type="button" class="swap-btn" data-action="switch-account" data-id="${safeTrackingId}"${disabledAttr} title="Switch to ${safeEmail}" aria-label="Switch to ${safeEmail}">${ICON_SWAP}</button>` +
      `</div>`;
  } else if (card.isUntracked) {
    actionsHtml =
      `<button type="button" class="pill-btn" data-action="capture-current" aria-label="Save ${safeEmail} to vault">Save</button>`;
  }

  const stateTag = card.isPendingTarget
    ? `<span class="state-pill">Switching…</span>`
    : card.isDeferredTarget
      ? `<span class="state-pill">Queued</span>`
      : '';

  const extraId = `standby-extra-${safeId}`;
  let poolsHtml = '';

  if (isExpanded) {
    const gemBlock = gemini
      ? renderPoolBlock('Gemini', gemini, threshold, true, 'gemini')
      : `<div class="pool-block pool-gemini"><div class="pool-hdr"><span class="pool-name">Gemini</span></div><div class="standby-empty-note">No Gemini quota data</div></div>`;
    const claudeBlock = claude
      ? renderPoolBlock('Claude', claude, threshold, true, 'claude')
      : `<div class="pool-block pool-claude"><div class="pool-hdr"><span class="pool-name">Claude</span></div><div class="standby-empty-note">No Claude quota data</div></div>`;
    poolsHtml =
      `<div class="card-divider standby-divider" role="separator"></div>` +
      `<div id="${extraId}" class="standby-pools is-expanded">${gemBlock}${claudeBlock}</div>`;
  } else if (gemini) {
    poolsHtml = `<div id="${extraId}" class="standby-pools">${renderPoolBlock('Gemini', gemini, threshold, false, 'gemini')}</div>`;
  } else if (claude) {
    poolsHtml = `<div id="${extraId}" class="standby-pools">${renderPoolBlock('Claude', claude, threshold, true, 'claude')}</div>`;
  } else {
    poolsHtml = `<div id="${extraId}" class="standby-empty-note">Waiting for quota data…</div>`;
  }

  return (
    `<article class="standby-card${isExpanded ? ' is-expanded' : ''}" data-account-id="${safeId}"${ctxAttr}>` +
    `<div class="standby-top">` +
    `<button type="button" class="standby-toggle-btn" data-action="toggle-standby-expand" data-id="${safeId}" aria-expanded="${isExpanded ? 'true' : 'false'}" aria-controls="${extraId}" title="${isExpanded ? 'Hide Claude 5h/7d quotas' : 'Show Claude 5h/7d quotas'}">` +
    `<span class="standby-chev">${ICON_CHEVRON_RIGHT}</span>` +
    (anyLow ? `<span class="lead-ico is-warn" title="Low quota">${ICON_WARN}</span>` : '') +
    `<span class="acct-email" translate="no" title="${safeEmail}">${safeEmail}</span>` +
    stateTag +
    `</button>` +
    `<span class="tier-pill tier-${tier.variant}" title="${escHtml(tier.tooltip)}">${escHtml(tier.label)}</span>` +
    actionsHtml +
    `</div>` +
    poolsHtml +
    `</article>`
  );
}

function renderEmptyState(): string {
  return (
    `<section class="empty-state" aria-label="No accounts configured">` +
    `<div class="em-emblem">${ICON_ORBIT}</div>` +
    `<h2 class="em-title">No Accounts Configured</h2>` +
    `<p class="em-desc">Capture your signed-in Antigravity account or add accounts to monitor quotas and switch without interrupting chats.</p>` +
    `<button type="button" class="btn-primary em-cta" data-action="capture-current">Capture Current Account</button>` +
    `<div class="em-secondary-group">` +
    `<button type="button" class="btn-quiet" data-action="add-account">Add Account (Google OAuth)</button>` +
    `<button type="button" class="btn-quiet" data-action="add-account-by-token">Add Account by Token…</button>` +
    `</div>` +
    `</section>`
  );
}

export function renderAccountsTab(
  snapshot: SidebarSnapshot,
  opts: AccountsRenderOptions,
): string {
  const threshold = snapshot.autoSwitch?.threshold ?? 5;
  const cards = Array.isArray(snapshot.accountCards) ? snapshot.accountCards : [];
  const activeCard = cards.find((c) => c.isActive) ?? null;
  const standbyCards = activeCard ? cards.filter((c) => c !== activeCard) : cards;

  const parts: string[] = [];
  parts.push(
    renderControlPod(
      snapshot.autoSwitch,
      snapshot.cleanRestartOnSwitch ?? true,
      opts.restartInfoOpen,
      opts.openAsMenu,
    ),
  );

  const deferredHtml = renderDeferredNotice(snapshot.deferredSwitch);
  if (deferredHtml) parts.push(deferredHtml);

  if (cards.length === 0) {
    parts.push(renderEmptyState());
  } else {
    if (activeCard) {
      parts.push(renderHeroCard(activeCard, threshold, opts.claudeFoldOpen));
    }

    if (standbyCards.length > 0) {
      const standbyRows = standbyCards
        .map((card) =>
          renderStandbyCard(card, threshold, opts.expandedStandbyIds.has(card.id)),
        )
        .join('');

      parts.push(
        `<section class="standby-section" aria-label="Standby accounts">` +
        `<div class="section-hdr">` +
        `<span class="section-title tabular-nums">STANDBY · ${standbyCards.length}</span>` +
        `</div>` +
        `<div class="standby-list">${standbyRows}</div>` +
        `</section>`,
      );
    }
  }

  return parts.join('');
}
