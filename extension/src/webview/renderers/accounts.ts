/**
 * Accounts Tab Renderer — Quiet Operate Minimalism v2.1.
 * Strict CSP compliance: zero inline style attributes, zero raw hex literals.
 * All meter widths use `.w-0`..`.w-100` utility classes.
 */

import type {
  AccountCard,
  AutoSwitchConfigView,
  QuotaSummaryGroup,
  QuotaWindowBucket,
  SidebarSnapshot,
} from '../../core/types';
import {
  clampPct,
  escHtml,
  formatCountdown,
  isBucketDepleted,
  isBucketLow,
  normalizeTier,
  pickQuotaPools,
} from '../format';
import {
  ICON_CHANNEL,
  ICON_CHECK,
  ICON_CHEVRON_DOWN_SM,
  ICON_CHEVRON_RIGHT,
  ICON_CLOCK,
  ICON_CLOSE,
  ICON_ERROR,
  ICON_KEY,
  ICON_MORE,
  ICON_ORBIT,
  ICON_SWAP,
  ICON_TAG,
  ICON_TRASH,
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
  openAsMenu: AutoSwitchMenuKind | null;
  openCardMenuId: string | null;
  claudeFoldOpen: boolean;
  expandedStandbyIds: ReadonlySet<string>;
  standbyFilter: string;
}

const STANDBY_FILTER_MIN_COUNT = 6;

function renderAccountIdentity(
  email: string,
  label: string | undefined,
  variant: 'hero' | 'standby',
): string {
  const safeEmail = escHtml(email);
  const cleanLabel = typeof label === 'string' ? label.trim() : '';
  const emailCls = variant === 'hero' ? 'acct-email hero-email' : 'acct-email';
  if (!cleanLabel) {
    return `<span class="${emailCls}" translate="no" title="${safeEmail}">${safeEmail}</span>`;
  }
  const safeLabel = escHtml(cleanLabel);
  const fullTitle = `${safeLabel} · ${safeEmail}`;
  const labelCls = variant === 'hero' ? 'acct-label hero-label' : 'acct-label';
  const wrapCls = variant === 'hero' ? 'acct-identity hero-identity' : 'acct-identity';
  return (
    `<span class="${wrapCls}" title="${fullTitle}">` +
    `<span class="${labelCls}">${safeLabel}</span>` +
    `<span class="${emailCls} is-sub" translate="no">${safeEmail}</span>` +
    `</span>`
  );
}

function renderCardMenuControl(
  cardId: string,
  trackingId: string,
  email: string,
  isOpen: boolean,
): string {
  const safeId = escHtml(cardId);
  const safeTrackingId = escHtml(trackingId);
  const safeEmail = escHtml(email);
  return (
    `<div class="card-menu-wrap">` +
    `<button type="button" class="card-icon-btn card-more-btn" data-action="toggle-card-menu" data-id="${safeId}" ` +
    `aria-haspopup="menu" aria-expanded="${isOpen ? 'true' : 'false'}" aria-controls="card-menu-${safeId}" ` +
    `title="More actions for ${safeEmail}" aria-label="More actions for ${safeEmail}">${ICON_MORE}</button>` +
    `<div id="card-menu-${safeId}" class="card-menu${isOpen ? '' : ' hidden'}" role="menu" aria-label="Actions for ${safeEmail}">` +
    `<button type="button" class="card-menu-opt has-sub" role="menuitem" data-action="add-account-channel" data-id="${safeTrackingId}" ` +
    `title="Authorize Unified 2.40+, Google Cloud / Vertex AI Enterprise, or Standard OAuth channel for ${safeEmail}">` +
    `${ICON_CHANNEL}` +
    `<span class="card-menu-copy"><span class="card-menu-title">Add OAuth Channel</span><span class="card-menu-sub">Unified 2.40+ · Enterprise</span></span>` +
    `</button>` +
    `<button type="button" class="card-menu-opt" role="menuitem" data-action="set-account-label" data-id="${safeTrackingId}">` +
    `${ICON_TAG}<span>Set Label…</span>` +
    `</button>` +
    `<button type="button" class="card-menu-opt" role="menuitem" data-action="copy-account-token" data-id="${safeTrackingId}">` +
    `${ICON_KEY}<span>Copy Refresh Token</span>` +
    `</button>` +
    `<button type="button" class="card-menu-opt is-danger" role="menuitem" data-action="remove-account" data-id="${safeTrackingId}">` +
    `${ICON_TRASH}<span>Delete Account</span>` +
    `</button>` +
    `</div>` +
    `</div>`
  );
}

function renderControlPod(
  autoSwitch: AutoSwitchConfigView,
  openAsMenu: AutoSwitchMenuKind | null,
  accountCount: number,
): string {
  const activePoolLabel =
    POOL_OPTIONS.find((p) => p.value === autoSwitch.pool)?.label ?? 'Any';

  const thresholdOpen = openAsMenu === 'threshold';
  const poolOpen = openAsMenu === 'pool';
  const isSingleAccountEnabled = accountCount === 1 && Boolean(autoSwitch.enabled);
  const singleAccountTitleAttr = isSingleAccountEnabled
    ? ` title="Add a standby account so Auto-Switch can rotate on low quota"`
    : '';
  const toggleAriaLabel = isSingleAccountEnabled
    ? 'Enable Auto-Switch (add another account to enable rotation)'
    : 'Enable Auto-Switch';

  const currentThreshold =
    typeof autoSwitch.threshold === 'number' && Number.isFinite(autoSwitch.threshold)
      ? Math.max(0, Math.min(50, Math.round(autoSwitch.threshold)))
      : 5;
  const effectiveThresholds: number[] = THRESHOLD_OPTIONS.includes(
    currentThreshold as (typeof THRESHOLD_OPTIONS)[number],
  )
    ? [...THRESHOLD_OPTIONS]
    : [...THRESHOLD_OPTIONS, currentThreshold].sort((a, b) => a - b);

  const thresholdOptsHtml = effectiveThresholds.map((v) => {
    const selected = currentThreshold === v;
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
    `<section class="control-pod" aria-label="Auto-Switch Settings" data-single-account="${accountCount === 1 ? 'true' : 'false'}">` +
    `<div class="pod-row">` +
    `<div class="pod-left"${singleAccountTitleAttr}>` +
    `<button type="button" role="switch" aria-checked="${autoSwitch.enabled ? 'true' : 'false'}" aria-label="${toggleAriaLabel}" class="sw-toggle" data-action="toggle-autoswitch"${singleAccountTitleAttr}></button>` +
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
    `</div>` +
    `</div>` +
    `</section>`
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
  const depleted = pct <= 0;
  const low = !depleted && pct <= threshold;
  const severityCls = depleted ? ' is-depleted' : low ? ' is-low' : '';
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
    `<div class="bar-fill ${barKindCls} w-${pct}${severityCls}"></div>` +
    `</div>` +
    `<span class="meter-pct tabular-nums${severityCls}${kind === '7d' ? ' is-secondary' : ''}">${pct}%</span>` +
    `<span class="meter-reset tabular-nums${severityCls}">${escHtml(resetDisplay)}</span>` +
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
  const depleted = isBucketDepleted(group.fiveHour) || isBucketDepleted(group.weekly);
  const low =
    !depleted && (isBucketLow(group.fiveHour, threshold) || isBucketLow(group.weekly, threshold));
  const severityCls = depleted ? ' is-depleted' : low ? ' is-low' : '';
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
    `<span class="fold-meta tabular-nums${severityCls}">${escHtml(summaryText)}</span>` +
    `</summary>` +
    `<div class="claude-fold-body">${bodyRows}</div>` +
    `</details>`
  );
}

interface BlockedCardPresentation {
  fullText: string;
  shortText: string;
  buttonLabel: string;
  buttonAria: string;
  buttonTitle: string;
}

function resolveBlockedPresentation(card: AccountCard): BlockedCardPresentation {
  if (card.banned) {
    const fullText =
      card.errorMessage ||
      (card.hasAppealUrl
        ? 'Account suspended · Appeal required'
        : 'Account suspended by Google');
    return {
      fullText,
      shortText: 'Account suspended',
      buttonLabel: card.hasAppealUrl ? 'Appeal' : 'Check',
      buttonAria: card.hasAppealUrl
        ? `Appeal suspension for ${card.email}`
        : `Check account status for ${card.email}`,
      buttonTitle: card.hasAppealUrl
        ? `Open Google appeal page for ${card.email}`
        : `Check Google account status for ${card.email}`,
    };
  }
  if (card.validationBlocked) {
    const fullText = card.errorMessage || 'Validation required · Verify Google account';
    return {
      fullText,
      shortText: 'Validation required',
      buttonLabel: 'Verify',
      buttonAria: `Verify ${card.email}`,
      buttonTitle: `Verify ${card.email} with Google`,
    };
  }
  const fullText = card.errorMessage || 'Session expired · Re-authentication required';
  const shortText = card.errorMessage
    ? card.errorMessage.split(' · ')[0] || 'Re-authentication required'
    : 'Re-authentication required';
  return {
    fullText,
    shortText,
    buttonLabel: 'Re-auth',
    buttonAria: `Re-authenticate ${card.email}`,
    buttonTitle: `Re-authenticate ${card.email}`,
  };
}

function renderHeroCard(
  card: AccountCard,
  threshold: number,
  claudeFoldOpen: boolean,
  openCardMenuId: string | null,
): string {
  const safeId = escHtml(card.id);
  const safeEmail = escHtml(card.email);
  const safeTrackingId = card.trackingId ? escHtml(card.trackingId) : '';
  const tier = normalizeTier(card.tierName, card.tierId);
  const isBlocked = Boolean(card.validationBlocked || card.banned);
  const blockedUi = isBlocked || card.isError ? resolveBlockedPresentation(card) : null;
  const menuOpen = Boolean(safeTrackingId && openCardMenuId === card.id);

  let rightMeta = '';
  if (blockedUi && safeTrackingId) {
    rightMeta =
      `<div class="hero-right">` +
      `<button type="button" class="pill-btn" data-action="reauth-account" data-id="${safeTrackingId}" title="${escHtml(blockedUi.buttonTitle)}" aria-label="${escHtml(blockedUi.buttonAria)}">${escHtml(blockedUi.buttonLabel)}</button>` +
      renderCardMenuControl(card.id, card.trackingId!, card.email, menuOpen) +
      `</div>`;
  } else if (card.isUntracked) {
    rightMeta =
      `<div class="hero-right">` +
      `<button type="button" class="pill-btn" data-action="capture-current" aria-label="Save ${safeEmail} to vault">Save</button>` +
      `</div>`;
  } else if (safeTrackingId) {
    rightMeta =
      `<div class="hero-right">` +
      renderCardMenuControl(card.id, card.trackingId!, card.email, menuOpen) +
      `</div>`;
  }

  let bodyHtml = '';
  if (blockedUi) {
    bodyHtml =
      `<div class="hero-status-line is-error" title="${escHtml(blockedUi.fullText)}">` +
      `<span class="err-full">${escHtml(blockedUi.fullText)}</span>` +
      `<span class="err-short">${escHtml(blockedUi.shortText)}</span>` +
      `</div>`;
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
    `<article class="hero-card${blockedUi ? ' is-blocked' : ''}${menuOpen ? ' has-open-menu' : ''}" data-account-id="${safeId}" aria-label="Active account ${safeEmail}">` +
    `<div class="hero-header">` +
    `<span class="active-dot${blockedUi ? ' is-error' : ''}" aria-hidden="true" title="${blockedUi ? 'Active account needs attention' : 'Active account'}"></span>` +
    renderAccountIdentity(card.email, card.label, 'hero') +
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
  openCardMenuId: string | null,
): string {
  const safeId = escHtml(card.id);
  const safeEmail = escHtml(card.email);
  const safeTrackingId = card.trackingId ? escHtml(card.trackingId) : '';
  const tier = normalizeTier(card.tierName, card.tierId);
  const isBlocked = Boolean(card.validationBlocked || card.banned);
  const menuOpen = Boolean(safeTrackingId && openCardMenuId === card.id);

  if (isBlocked || card.isError) {
    const blockedUi = resolveBlockedPresentation(card);

    const actionHtml = safeTrackingId
      ? `<div class="standby-actions">` +
        `<button type="button" class="pill-btn" data-action="reauth-account" data-id="${safeTrackingId}" title="${escHtml(blockedUi.buttonTitle)}" aria-label="${escHtml(blockedUi.buttonAria)}">${escHtml(blockedUi.buttonLabel)}</button>` +
        renderCardMenuControl(card.id, card.trackingId!, card.email, menuOpen) +
        `</div>`
      : card.isUntracked
        ? `<button type="button" class="pill-btn" data-action="capture-current" aria-label="Save ${safeEmail}">Save</button>`
        : '';

    return (
      `<article class="standby-card is-blocked${menuOpen ? ' has-open-menu' : ''}" data-account-id="${safeId}">` +
      `<div class="standby-top">` +
      `<span class="lead-ico is-error">${ICON_ERROR}</span>` +
      renderAccountIdentity(card.email, card.label, 'standby') +
      `<span class="tier-pill tier-${tier.variant}" title="${escHtml(tier.tooltip)}">${escHtml(tier.label)}</span>` +
      actionHtml +
      `</div>` +
      `<div class="standby-err-line" title="${escHtml(blockedUi.fullText)}">` +
      `<span class="err-full">${escHtml(blockedUi.fullText)}</span>` +
      `<span class="err-short">${escHtml(blockedUi.shortText)}</span>` +
      `</div>` +
      `</article>`
    );
  }

  const { gemini, claude } = pickQuotaPools(card.quotaGroups);
  const anyDepleted =
    isBucketDepleted(gemini?.fiveHour) ||
    isBucketDepleted(gemini?.weekly) ||
    isBucketDepleted(claude?.fiveHour) ||
    isBucketDepleted(claude?.weekly);
  const anyLow =
    !anyDepleted &&
    (isBucketLow(gemini?.fiveHour, threshold) ||
      isBucketLow(gemini?.weekly, threshold) ||
      isBucketLow(claude?.fiveHour, threshold) ||
      isBucketLow(claude?.weekly, threshold));
  const leadSeverityHtml = anyDepleted
    ? `<span class="lead-ico is-error" title="Quota depleted">${ICON_ERROR}</span>`
    : anyLow
      ? `<span class="lead-ico is-warn" title="Low quota">${ICON_WARN}</span>`
      : '';

  let actionsHtml = '';
  if (safeTrackingId) {
    const disabledAttr = card.isPendingTarget ? ' disabled' : '';
    actionsHtml =
      `<div class="standby-actions">` +
      `<button type="button" class="swap-btn" data-action="switch-account" data-id="${safeTrackingId}"${disabledAttr} title="Switch to ${safeEmail}" aria-label="Switch to ${safeEmail}">${ICON_SWAP}</button>` +
      renderCardMenuControl(card.id, card.trackingId!, card.email, menuOpen) +
      `</div>`;
  } else if (card.isUntracked) {
    actionsHtml =
      `<button type="button" class="pill-btn" data-action="capture-current" aria-label="Save ${safeEmail} to vault">Save</button>`;
  }

  const stateTag = card.isPendingTarget
    ? `<span class="state-pill">Switching…</span>`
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
    `<article class="standby-card${isExpanded ? ' is-expanded' : ''}${card.isPendingTarget ? ' is-pending' : ''}${menuOpen ? ' has-open-menu' : ''}" data-account-id="${safeId}">` +
    `<div class="standby-top">` +
    `<button type="button" class="standby-toggle-btn" data-action="toggle-standby-expand" data-id="${safeId}" aria-expanded="${isExpanded ? 'true' : 'false'}" aria-controls="${extraId}" title="${isExpanded ? 'Hide Claude 5h/7d quotas' : 'Show Claude 5h/7d quotas'}">` +
    `<span class="standby-chev">${ICON_CHEVRON_RIGHT}</span>` +
    leadSeverityHtml +
    renderAccountIdentity(card.email, card.label, 'standby') +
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
    `<p class="em-desc">Sign in with Google or capture a local Antigravity session to monitor quotas and switch without interrupting chats.</p>` +
    `<button type="button" class="btn-primary em-cta" data-action="add-account">Add Account (Google OAuth)</button>` +
    `<div class="em-secondary-group">` +
    `<button type="button" class="btn-quiet" data-action="capture-current">Capture Current Account</button>` +
    `</div>` +
    `<div class="em-utility-links">` +
    `<button type="button" class="em-link-btn" data-action="add-account-by-token" aria-label="Add Account by Token…">Add by Token…</button>` +
    `<span class="em-link-sep" aria-hidden="true">·</span>` +
    `<button type="button" class="em-link-btn" data-action="import-backup" aria-label="Import Account Backup…">Import Backup…</button>` +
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

  if (cards.length === 0) {
    return renderEmptyState();
  }

  const parts: string[] = [];
  parts.push(renderControlPod(snapshot.autoSwitch, opts.openAsMenu, cards.length));

  if (activeCard) {
    parts.push(
      renderHeroCard(activeCard, threshold, opts.claudeFoldOpen, opts.openCardMenuId),
    );
  }

  if (standbyCards.length > 0) {
    const showFilter = standbyCards.length >= STANDBY_FILTER_MIN_COUNT;
    const rawFilter = showFilter ? opts.standbyFilter : '';
    const needle = rawFilter.trim().toLowerCase();
    const visibleStandby = needle
      ? standbyCards.filter(
          (card) =>
            card.email.toLowerCase().includes(needle) ||
            (card.label ? card.label.toLowerCase().includes(needle) : false),
        )
      : standbyCards;

    const filterHtml = showFilter
      ? `<div class="standby-filter-wrap">` +
        `<input type="text" id="standbyFilterInput" class="standby-filter-input" data-action="filter-standby" ` +
        `value="${escHtml(rawFilter)}" placeholder="Filter accounts…" aria-label="Filter standby accounts" spellcheck="false" autocomplete="off" />` +
        (rawFilter
          ? `<button type="button" class="icon-dismiss-btn standby-filter-clear" data-action="clear-standby-filter" aria-label="Clear account filter" title="Clear filter">${ICON_CLOSE}</button>`
          : '') +
        `</div>`
      : '';

    const standbyRows =
      visibleStandby.length > 0
        ? visibleStandby
            .map((card) =>
              renderStandbyCard(
                card,
                threshold,
                opts.expandedStandbyIds.has(card.id),
                opts.openCardMenuId,
              ),
            )
            .join('')
        : `<div class="standby-filter-empty">No matching accounts.</div>`;

    const countText = needle
      ? `STANDBY · ${visibleStandby.length} / ${standbyCards.length}`
      : `STANDBY · ${standbyCards.length}`;

    parts.push(
      `<section class="standby-section" aria-label="Standby accounts">` +
      filterHtml +
      `<div class="section-hdr">` +
      `<span class="section-title tabular-nums">${escHtml(countText)}</span>` +
      `</div>` +
      `<div class="standby-list">${standbyRows}</div>` +
      `</section>`,
    );
  }

  return parts.join('');
}
