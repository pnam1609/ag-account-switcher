import * as vscode from 'vscode';
import type {
  AccountView,
  ActiveClientsStatus,
  AutoSwitchConfigView,
  ListResponse,
  LocalQuotaData,
  QuotaSummaryGroup,
  QuotaWindowBucket,
} from '../core/types';
import {
  convertRustGroupsToSummary,
  GEMINI_FAMILY_RE,
  INTERNAL_MODEL_RE,
  THIRD_PARTY_RE,
} from '../services/accountCardBuilder';
import {
  escHtml,
  formatTierBadge,
  pickGeminiQuotaGroup,
  timeLeft,
  type TierBadgeInfo,
  type TierVariant,
} from '../shared/helpers';
import { parseUserTier } from '../utils/lsTypes';

export interface StatusBarTooltipContext {
  autoSwitch?: AutoSwitchConfigView | null;
  themeKind?: vscode.ColorThemeKind;
  localData?: LocalQuotaData | null;
}

export interface TierPillColors {
  bg: string;
  border: string;
  fg: string;
}

export interface TooltipPalette {
  fgPrimary: string;
  fgMuted: string;
  fgSubtle: string;
  divider: string;
  pillBg: string;
  pillBorder: string;
  tierPills: Record<'ultra' | 'pro' | 'plus' | 'team' | 'free', TierPillColors>;
  gemini5h: string;
  gemini7d: string;
  claude5h: string;
  claude7d: string;
  trackBg: string;
  trackStroke: string;
  activeDot: string;
  warn: string;
  warnSurface: string;
  err: string;
  hcBorder: boolean;
}

/**
 * Exact 4-theme Quiet Operate Minimalism + Soft Semantic Color (v2.3) token map
 * matching `docs/UI_DESIGN.md`, Figma Section 05 (`60:413`), and Section 06 (`67:423`)
 * for the unified Status Bar hover card SVG.
 */
const THEME_PALETTES: Record<number, TooltipPalette> = {
  // ColorThemeKind.Light = 1
  1: {
    fgPrimary: '#13151A',
    fgMuted: '#5F6675',
    fgSubtle: '#7A8291',
    divider: '#E2E5EC',
    pillBg: '#F6F7F9',
    pillBorder: '#C8CEDB',
    tierPills: {
      ultra: { bg: '#F1ECFE', border: '#D3C2F7', fg: '#6B3FA0' },
      pro: { bg: '#EAF3FF', border: '#BBD6FA', fg: '#1466C2' },
      plus: { bg: '#E8F7EE', border: '#B6E2C6', fg: '#1E7A44' },
      team: { bg: '#FDF2E9', border: '#F0CBB0', fg: '#B85A1E' },
      free: { bg: '#F6F7F9', border: '#C8CEDB', fg: '#5F6675' },
    },
    gemini5h: '#1A85FF',
    gemini7d: '#85B8F2',
    claude5h: '#D16928',
    claude7d: '#E4AD87',
    trackBg: '#E2E5EC',
    trackStroke: '#C8CEDB',
    activeDot: '#388A34',
    warn: '#BF8803',
    warnSurface: '#FEF9E7',
    err: '#E51400',
    hcBorder: false,
  },
  // ColorThemeKind.Dark = 2
  2: {
    fgPrimary: '#ECEEF3',
    fgMuted: '#8B92A2',
    fgSubtle: '#6B7280',
    divider: '#272A33',
    pillBg: '#16171B',
    pillBorder: '#363B47',
    tierPills: {
      ultra: { bg: '#2A223A', border: '#4A3A6A', fg: '#C4A5F7' },
      pro: { bg: '#1B283A', border: '#2C486B', fg: '#79B8FF' },
      plus: { bg: '#1B2E26', border: '#2B523E', fg: '#6BD089' },
      team: { bg: '#31231B', border: '#5A3E2D', fg: '#E5A170' },
      free: { bg: '#16171B', border: '#363B47', fg: '#8B92A2' },
    },
    gemini5h: '#58A6FF',
    gemini7d: '#3D74B0',
    claude5h: '#E09158',
    claude7d: '#966240',
    trackBg: '#2A2D36',
    trackStroke: '#363B47',
    activeDot: '#3FB950',
    warn: '#D49B35',
    warnSurface: '#2A2212',
    err: '#F14C4C',
    hcBorder: false,
  },
  // ColorThemeKind.HighContrast = 3
  3: {
    fgPrimary: '#FFFFFF',
    fgMuted: '#D4D4D4',
    fgSubtle: '#B8B8B8',
    divider: '#6FC3DF',
    pillBg: '#000000',
    pillBorder: '#6FC3DF',
    tierPills: {
      ultra: { bg: '#000000', border: '#6FC3DF', fg: '#D3B8FF' },
      pro: { bg: '#000000', border: '#6FC3DF', fg: '#8AC7FF' },
      plus: { bg: '#000000', border: '#6FC3DF', fg: '#89D185' },
      team: { bg: '#000000', border: '#6FC3DF', fg: '#F5A66E' },
      free: { bg: '#000000', border: '#6FC3DF', fg: '#D4D4D4' },
    },
    gemini5h: '#75BEFF',
    gemini7d: '#4A90D9',
    claude5h: '#F5A66E',
    claude7d: '#C47B46',
    trackBg: '#12161E',
    trackStroke: '#6FC3DF',
    activeDot: '#89D185',
    warn: '#CCA700',
    warnSurface: '#1F1A00',
    err: '#F48771',
    hcBorder: true,
  },
  // ColorThemeKind.HighContrastLight = 4
  4: {
    fgPrimary: '#292929',
    fgMuted: '#3B3B3B',
    fgSubtle: '#595959',
    divider: '#0F4A85',
    pillBg: '#FFFFFF',
    pillBorder: '#0F4A85',
    tierPills: {
      ultra: { bg: '#FFFFFF', border: '#0F4A85', fg: '#5A2EA6' },
      pro: { bg: '#FFFFFF', border: '#0F4A85', fg: '#0F4A85' },
      plus: { bg: '#FFFFFF', border: '#0F4A85', fg: '#285C16' },
      team: { bg: '#FFFFFF', border: '#0F4A85', fg: '#9A4712' },
      free: { bg: '#FFFFFF', border: '#0F4A85', fg: '#3B3B3B' },
    },
    gemini5h: '#0F4A85',
    gemini7d: '#4E7FB3',
    claude5h: '#9A4712',
    claude7d: '#B87447',
    trackBg: '#F2F4F8',
    trackStroke: '#0F4A85',
    activeDot: '#374E06',
    warn: '#B5200D',
    warnSurface: '#FFF4E5',
    err: '#B5200D',
    hcBorder: true,
  },
};

function resolveTierPillColors(palette: TooltipPalette, variant?: TierVariant): TierPillColors {
  switch (variant) {
    case 'ultra':
      return palette.tierPills.ultra;
    case 'pro':
      return palette.tierPills.pro;
    case 'plus':
      return palette.tierPills.plus;
    case 'team':
    case 'enterprise':
    case 'payg':
      return palette.tierPills.team;
    default:
      return palette.tierPills.free;
  }
}

export function resolveTooltipPalette(themeKind?: vscode.ColorThemeKind): TooltipPalette {
  const kind = themeKind ?? vscode.window.activeColorTheme?.kind ?? 2;
  return THEME_PALETTES[kind] ?? THEME_PALETTES[2];
}

interface PoolMeterData {
  title: 'Gemini' | 'Claude / 3P';
  fivePct: number | null;
  fiveReset: string;
  fivePace?: string;
  sevenPct: number | null;
  sevenReset: string;
}

const FIVE_HOUR_WINDOW_MINUTES = 300;
const MIN_PACE_ELAPSED_MINUTES = 5;

export interface WindowPaceEstimate {
  etaMinutes: number;
  label: string;
}

/**
 * Projects time-to-exhaustion inside a rolling 5h (`300m`) quota window when
 * remaining quota is strictly between `0%` and `100%`, `elapsedMin >= 5`,
 * and the projected exhaustion occurs strictly before `resetTime`.
 */
export function computeWindowPaceEta(
  remainingPct: number | null | undefined,
  resetTime: string | null | undefined,
  nowMs = Date.now(),
): WindowPaceEstimate | null {
  if (
    typeof remainingPct !== 'number' ||
    !Number.isFinite(remainingPct) ||
    remainingPct <= 0 ||
    remainingPct >= 100
  ) {
    return null;
  }
  const raw = typeof resetTime === 'string' ? resetTime.trim() : '';
  if (!raw) return null;

  const resetMs = Date.parse(raw);
  if (Number.isNaN(resetMs)) return null;

  const minutesUntilReset = (resetMs - nowMs) / 60_000;
  if (
    !Number.isFinite(minutesUntilReset) ||
    minutesUntilReset <= 0 ||
    minutesUntilReset > FIVE_HOUR_WINDOW_MINUTES
  ) {
    return null;
  }

  const elapsedMin = FIVE_HOUR_WINDOW_MINUTES - minutesUntilReset;
  if (elapsedMin < MIN_PACE_ELAPSED_MINUTES) {
    return null;
  }

  const usedPct = 100 - remainingPct;
  const burnRatePerMin = usedPct / elapsedMin;
  if (!Number.isFinite(burnRatePerMin) || burnRatePerMin <= 0) {
    return null;
  }

  const etaMinutes = remainingPct / burnRatePerMin;
  if (!Number.isFinite(etaMinutes) || etaMinutes >= minutesUntilReset) {
    return null;
  }

  const roundedMin = Math.max(1, Math.round(etaMinutes));
  let span: string;
  if (roundedMin >= 60) {
    const h = Math.floor(roundedMin / 60);
    const m = roundedMin % 60;
    span = m > 0 ? `${h}h ${m}m` : `${h}h`;
  } else {
    span = `${roundedMin}m`;
  }

  return {
    etaMinutes,
    label: `~${span} left at current pace`,
  };
}

const UI_FONT = "-apple-system, BlinkMacSystemFont, 'Segoe UI', Inter, Roboto, sans-serif";
const MONO_FONT = "ui-monospace, 'Cascadia Mono', Consolas, monospace";

function clampPct(value: number): number {
  return Math.max(0, Math.min(100, Math.round(value)));
}

function sanitizeSvgText(raw: string, maxChars: number): string {
  const cleaned = raw.replace(/[\r\n\t\u0000-\u001f\u007f]/g, ' ').trim();
  if (cleaned.length <= maxChars) return cleaned;
  return `${cleaned.slice(0, Math.max(1, maxChars - 1))}…`;
}

function sanitizeSvgCountdown(raw: string): string {
  const cleaned = raw.replace(/[^0-9a-zA-Z\s:\u2014-]/g, '').trim();
  return cleaned.slice(0, 24);
}

function formatTooltipCountdown(resetTime: string | null | undefined): string {
  const raw = timeLeft(resetTime);
  if (!raw || raw === 'Reset') return '';
  return sanitizeSvgCountdown(raw);
}

function isMatchingHubAccount(account: AccountView, localData?: LocalQuotaData | null): boolean {
  const hubEmail = localData?.userStatus?.email?.trim().toLowerCase();
  if (!hubEmail) return false;
  return hubEmail === account.email.trim().toLowerCase();
}

function retainLowestHubBucket(
  existing: QuotaWindowBucket | undefined,
  candidate: QuotaWindowBucket,
): QuotaWindowBucket {
  if (!existing || candidate.percentage < existing.percentage) {
    return candidate;
  }
  return existing;
}

function extractLiveHubFallbackGroups(localData?: LocalQuotaData | null): QuotaSummaryGroup[] {
  const modelConfigs = localData?.userStatus?.cascadeModelConfigData?.clientModelConfigs ?? [];
  let geminiFiveHour: QuotaWindowBucket | undefined;
  let thirdPartyFiveHour: QuotaWindowBucket | undefined;

  for (const cfg of modelConfigs) {
    const fraction = cfg.quotaInfo?.remainingFraction;
    if (typeof fraction !== 'number' || !Number.isFinite(fraction)) continue;

    const signature = [cfg.label, cfg.modelId, cfg.modelOrAlias?.model].filter(Boolean).join(' ');
    if (INTERNAL_MODEL_RE.test(signature)) continue;

    const percentage = Math.floor(Math.min(100, Math.max(0, fraction * 100 + 1e-6)));
    const resetTime = cfg.quotaInfo?.resetTime ?? '';

    if (THIRD_PARTY_RE.test(signature)) {
      thirdPartyFiveHour = retainLowestHubBucket(thirdPartyFiveHour, {
        bucketId: '3p-5h',
        window: '5h',
        percentage,
        resetTime,
      });
    } else if (GEMINI_FAMILY_RE.test(signature)) {
      geminiFiveHour = retainLowestHubBucket(geminiFiveHour, {
        bucketId: 'gemini-5h',
        window: '5h',
        percentage,
        resetTime,
      });
    }
  }

  const pools: QuotaSummaryGroup[] = [];
  if (geminiFiveHour) {
    pools.push({ shortName: 'Gemini', name: 'Gemini Models', fiveHour: geminiFiveHour });
  }
  if (thirdPartyFiveHour) {
    pools.push({
      shortName: 'Claude / 3P',
      name: 'Claude and GPT models',
      fiveHour: thirdPartyFiveHour,
    });
  }
  return pools;
}

/**
 * Resolves quota summary groups for an account, falling back to live `agy --hub`
 * telemetry (`localData`) when stored `quota.groups` and scalar `gemini_pct`/`claude_pct`
 * are absent and `localData.userStatus.email` matches `account.email`.
 */
export function resolveEffectiveQuotaGroups(
  account: AccountView,
  localData?: LocalQuotaData | null,
): QuotaSummaryGroup[] {
  const stored = convertRustGroupsToSummary(account.quota?.groups);
  if (stored.length > 0) {
    return stored;
  }
  if (account.quota?.gemini_pct != null || account.quota?.claude_pct != null) {
    return [];
  }
  if (!isMatchingHubAccount(account, localData)) {
    return [];
  }
  return extractLiveHubFallbackGroups(localData);
}

/**
 * Resolves the effective tier badge for an account, preferring live `agy --hub`
 * `userTier` when `localData.userStatus.email` matches `account.email`.
 */
export function resolveEffectiveTierBadge(
  account: AccountView,
  localData?: LocalQuotaData | null,
): TierBadgeInfo | null {
  if (isMatchingHubAccount(account, localData)) {
    const liveTier = parseUserTier(localData?.userStatus?.userTier);
    const hasLive = Boolean(liveTier.name || liveTier.id);
    const merged = hasLive
      ? formatTierBadge(
          liveTier.name || account.quota?.subscription_tier,
          liveTier.id ||
            (liveTier.name && liveTier.name === account.quota?.subscription_tier
              ? account.quota?.subscription_tier_id
              : null),
        )
      : formatTierBadge(account.quota?.subscription_tier, account.quota?.subscription_tier_id);
    if (merged) return merged;
  }
  return formatTierBadge(account.quota?.subscription_tier, account.quota?.subscription_tier_id);
}

function extractPoolMeters(
  account: AccountView,
  localData?: LocalQuotaData | null,
): PoolMeterData[] {
  const quota = account.quota;
  const groups = resolveEffectiveQuotaGroups(account, localData);
  const gemini = pickGeminiQuotaGroup(groups);
  const claude = groups.find((g) => /claude|gpt|3p/i.test(g.shortName));

  const pools: PoolMeterData[] = [];

  const g5 = gemini?.fiveHour?.percentage ?? quota?.gemini_pct ?? null;
  const g7 = gemini?.weekly?.percentage ?? null;
  if (g5 != null || g7 != null) {
    const g5Clamped = g5 != null ? clampPct(g5) : null;
    pools.push({
      title: 'Gemini',
      fivePct: g5Clamped,
      fiveReset: formatTooltipCountdown(gemini?.fiveHour?.resetTime),
      fivePace: computeWindowPaceEta(g5Clamped, gemini?.fiveHour?.resetTime)?.label ?? '',
      sevenPct: g7 != null ? clampPct(g7) : null,
      sevenReset: formatTooltipCountdown(gemini?.weekly?.resetTime),
    });
  }

  const c5 = claude?.fiveHour?.percentage ?? quota?.claude_pct ?? null;
  const c7 = claude?.weekly?.percentage ?? null;
  if (c5 != null || c7 != null) {
    const c5Clamped = c5 != null ? clampPct(c5) : null;
    pools.push({
      title: 'Claude / 3P',
      fivePct: c5Clamped,
      fiveReset: formatTooltipCountdown(claude?.fiveHour?.resetTime),
      fivePace: computeWindowPaceEta(c5Clamped, claude?.fiveHour?.resetTime)?.label ?? '',
      sevenPct: c7 != null ? clampPct(c7) : null,
      sevenReset: formatTooltipCountdown(claude?.weekly?.resetTime),
    });
  }

  return pools;
}

function formatCompactClients(clients: ActiveClientsStatus): string {
  const running: string[] = [];
  if (clients.ide.running) running.push('IDE');
  if (clients.classic.running) running.push('Desktop');
  if (clients.agy.running) running.push('agy');
  return running.length > 0 ? running.join(', ') : 'Idle';
}

function buildCompactFooterLine(
  clients: ActiveClientsStatus,
  ctx?: StatusBarTooltipContext,
): string {
  const parts: string[] = [];
  if (ctx?.autoSwitch) {
    parts.push(
      ctx.autoSwitch.enabled
        ? `Auto-Switch: On (≤ ${ctx.autoSwitch.threshold}%)`
        : 'Auto-Switch: Off',
    );
  }
  parts.push(formatCompactClients(clients));
  return parts.join(' · ');
}

interface UnifiedCardOptions {
  email: string;
  tierLabel: string;
  tierVariant?: TierVariant;
  dotColor: string;
  statusMessage?: { text: string; color: string } | null;
  pools?: readonly PoolMeterData[];
  alertThreshold: number;
  footerMeta: string;
  footerHint: string;
  palette: TooltipPalette;
}

/**
 * Renders the entire Option A Status Bar Hover Card as a single transparent-background
 * vector SVG (`width="304"`, `innerW="284"`), ensuring exact 1:1 Figma Section 05B (`60:413`) parity:
 * - Balanced outer padding (`10px` X, `8px` Y) pairing with VS Code `.monaco-hover-content` to match Figma `16px / 14px`
 * - Zero GFM `mailto:` blue autolinks on account emails
 * - Right-aligned pastel Title Case tier pill (`Ultra`, `Pro`, `Plus`, `Team`, `Free`; flat `contrastBorder` in HC)
 * - v2.3 Soft Semantic pool bars (Gemini sky blue, Claude warm orange; amber/coral exception overrides)
 * - Exact Figma vertical rhythm (`12px` section gaps, `6px` intra-block gaps, `8px` before `7d` row, `4px` footer line gap)
 * - Fixed-column `7d` progress tracks (`188px`) with crisp `8px` horizontal column spacing
 *
 * Security: All strings are strictly XML-escaped via `escHtml`, and SVG loaded inside
 * HTML `<img>` runs in a script-disabled, non-interactive image document (`isTrusted = false`).
 */
export function buildUnifiedHoverCardSvg(opts: UnifiedCardOptions): {
  dataUri: string;
  width: number;
  height: number;
  alt: string;
} {
  const width = 304;
  const padX = 10;
  const padTop = 8;
  const padBottom = 8;
  const leftX = padX;
  const rightX = width - padX;
  const innerW = rightX - leftX; // 284px — exact 1:1 match with Figma 60:493
  const { palette } = opts;

  const svgParts: string[] = [];
  const altParts: string[] = [];

  // 1. Header Row (h: 18): 6px active dot + 6px gap + email (left) | pastel Tier pill (right)
  const tierText = sanitizeSvgText(opts.tierLabel || 'Free', 14);
  const pillColors = resolveTierPillColors(palette, opts.tierVariant);
  const pillW = Math.max(36, Math.round(tierText.length * 6.0 + 16));
  const pillX = rightX - pillW;
  const emailX = leftX + 12;
  const emailClipW = Math.max(40, pillX - emailX - 8);
  const maxEmailChars = Math.max(12, Math.floor((innerW - 12 - pillW - 12) / 6.7));
  const emailDisplay = sanitizeSvgText(opts.email, maxEmailChars);
  const altEmailSafe = sanitizeSvgText(opts.email, 120);

  svgParts.push(
    `<defs><clipPath id="ag-email-clip"><rect x="${emailX}" y="${padTop}" width="${emailClipW}" height="18"/></clipPath></defs>`,
  );
  svgParts.push(`<circle cx="${leftX + 3}" cy="${padTop + 9}" r="3" fill="${opts.dotColor}"/>`);
  svgParts.push(
    `<text x="${emailX}" y="${padTop + 13}" clip-path="url(#ag-email-clip)" fill="${palette.fgPrimary}" font-family="${UI_FONT}" font-size="12" font-weight="600">${escHtml(emailDisplay)}</text>`,
  );
  svgParts.push(
    `<rect x="${pillX}" y="${padTop}" width="${pillW}" height="18" rx="4" fill="${pillColors.bg}" stroke="${pillColors.border}" stroke-width="1"/>`,
  );
  svgParts.push(
    `<text x="${pillX + pillW / 2}" y="${padTop + 12.5}" text-anchor="middle" fill="${pillColors.fg}" font-family="${UI_FONT}" font-size="10" font-weight="500">${escHtml(tierText)}</text>`,
  );
  altParts.push(`${altEmailSafe} (${tierText})`);

  // Divider 1 (12px below HeaderRow, 12px above body)
  let y = padTop + 18 + 12;
  svgParts.push(
    `<line x1="${leftX}" y1="${y + 0.5}" x2="${rightX}" y2="${y + 0.5}" stroke="${palette.divider}" stroke-width="1"/>`,
  );
  y += 1 + 12;

  // 2. Body: Status message OR Gemini & Claude / 3P quota blocks
  if (opts.statusMessage) {
    const msg = sanitizeSvgText(opts.statusMessage.text, 48);
    svgParts.push(
      `<text x="${leftX}" y="${y + 13}" fill="${opts.statusMessage.color}" font-family="${UI_FONT}" font-size="11.5" font-weight="500">${escHtml(msg)}</text>`,
    );
    altParts.push(msg);
    y += 20;
  } else if (opts.pools && opts.pools.length > 0) {
    const blockGap = 12; // Uniform 12px Figma rhythm between QuotaBlocks
    const track7X = leftX + 20; // 12px "7d" label + 8px gap
    const track7W = 188; // Fixed column width across all pools for crisp alignment
    const pct7X = rightX - 44; // 8px clear gap before max-width reset countdown ("6d 23h")

    for (let idx = 0; idx < opts.pools.length; idx++) {
      const p = opts.pools[idx];
      const isGemini = p.title === 'Gemini';
      const fivePct = p.fivePct ?? 0;
      const hasFive = p.fivePct != null;
      const isErr = hasFive && fivePct <= 0;
      const isWarn = hasFive && !isErr && fivePct <= opts.alertThreshold;

      const accentColor = isErr ? palette.err : isWarn ? palette.warn : palette.fgPrimary;
      const bar5Color = isErr
        ? palette.err
        : isWarn
          ? palette.warn
          : isGemini
            ? palette.gemini5h
            : palette.claude5h;
      const resetColor = isErr ? palette.err : isWarn ? palette.warn : palette.fgMuted;
      const resetLabel = p.fiveReset
        ? `Resets in ${p.fiveReset}`
        : hasFive && fivePct >= 100
          ? 'Ready'
          : '—';

      // Row 1 (h: 16 + 6px gap): Pool Title (left) + Reset countdown (right)
      svgParts.push(
        `<text x="${leftX}" y="${y + 12}" fill="${palette.fgPrimary}" font-family="${UI_FONT}" font-size="12.5" font-weight="600">${p.title}</text>`,
      );
      svgParts.push(
        `<text x="${rightX}" y="${y + 12}" text-anchor="end" fill="${resetColor}" font-family="${UI_FONT}" font-size="11" font-weight="400">${escHtml(resetLabel)}</text>`,
      );
      y += 16 + 6;

      // Row 2 (h: 24 + 6px gap): Big Bold "% remaining" (left, exact <tspan> flow) + "5h" badge (right)
      const pctDisplay = hasFive ? `${fivePct}%` : '—';
      const remainingSpan = hasFive
        ? `<tspan dx="5" fill="${palette.fgMuted}" font-size="11.5" font-weight="400">remaining</tspan>`
        : '';
      svgParts.push(
        `<text x="${leftX}" y="${y + 19}" font-family="${UI_FONT}">` +
          `<tspan fill="${accentColor}" font-size="20" font-weight="700">${pctDisplay}</tspan>` +
          `${remainingSpan}</text>`,
      );
      svgParts.push(
        `<text x="${rightX}" y="${y + 19}" text-anchor="end" fill="${palette.fgSubtle}" font-family="${MONO_FONT}" font-size="10" font-weight="500">5h</text>`,
      );
      y += 24 + 6;

      // Row 3 (h: 5 + 8px gap before 7d row): 5h Slim Rounded Progress Bar
      const trackStrokeAttr = palette.hcBorder
        ? ` stroke="${palette.trackStroke}" stroke-width="1"`
        : ` stroke="${palette.trackStroke}" stroke-width="0.5"`;
      svgParts.push(
        `<rect x="${leftX}" y="${y}" width="${innerW}" height="5" rx="2.5" fill="${palette.trackBg}"${trackStrokeAttr}/>`,
      );
      if (hasFive && fivePct > 0) {
        const fillW = Math.max(4, Math.round((innerW * fivePct) / 100));
        svgParts.push(
          `<rect x="${leftX}" y="${y}" width="${fillW}" height="5" rx="2.5" fill="${bar5Color}"/>`,
        );
      }

      const altSegs: string[] = [];
      if (hasFive) {
        altSegs.push(`5h ${fivePct}% remaining${p.fiveReset ? ` (resets in ${p.fiveReset})` : ''}`);
      }

      // Row 4 (h: 14): Fixed-grid 7d secondary reserve sub-row
      if (p.sevenPct != null) {
        y += 5 + 8;
        const fill7W = p.sevenPct > 0 ? Math.max(3, Math.round((track7W * p.sevenPct) / 100)) : 0;
        const reset7 = p.sevenReset || '—';
        const isSevenErr = p.sevenPct <= 0;
        const isSevenWarn = !isSevenErr && p.sevenPct <= opts.alertThreshold;
        const bar7Color = isSevenErr
          ? palette.err
          : isSevenWarn
            ? palette.warn
            : isGemini
              ? palette.gemini7d
              : palette.claude7d;
        const pct7Color = isSevenErr ? palette.err : isSevenWarn ? palette.warn : palette.fgMuted;

        svgParts.push(
          `<text x="${leftX}" y="${y + 10.5}" fill="${palette.fgSubtle}" font-family="${MONO_FONT}" font-size="10" font-weight="500">7d</text>`,
        );
        svgParts.push(
          `<rect x="${track7X}" y="${y + 5.5}" width="${track7W}" height="3" rx="1.5" fill="${palette.trackBg}"${palette.hcBorder ? ` stroke="${palette.trackStroke}" stroke-width="0.75"` : ''}/>`,
        );
        if (fill7W > 0) {
          svgParts.push(
            `<rect x="${track7X}" y="${y + 5.5}" width="${fill7W}" height="3" rx="1.5" fill="${bar7Color}"/>`,
          );
        }
        svgParts.push(
          `<text x="${pct7X}" y="${y + 10.5}" text-anchor="end" fill="${pct7Color}" font-family="${MONO_FONT}" font-size="10" font-weight="500">${p.sevenPct}%</text>`,
        );
        svgParts.push(
          `<text x="${rightX}" y="${y + 10.5}" text-anchor="end" fill="${palette.fgSubtle}" font-family="${MONO_FONT}" font-size="9.5" font-weight="400">${escHtml(reset7)}</text>`,
        );

        altSegs.push(`7d ${p.sevenPct}% remaining${p.sevenReset ? ` (${p.sevenReset})` : ''}`);
        y += 14;
      } else {
        y += 5;
      }

      const paceLabel = p.fivePace ? sanitizeSvgText(p.fivePace, 44) : '';
      if (paceLabel) {
        y += 6;
        const paceColor = isErr ? palette.err : isWarn ? palette.warn : palette.fgMuted;
        svgParts.push(
          `<text x="${leftX}" y="${y + 9.5}" fill="${paceColor}" font-family="${UI_FONT}" font-size="10" font-weight="400">${escHtml(paceLabel)}</text>`,
        );
        altSegs.push(paceLabel);
        y += 12;
      }

      altParts.push(`${p.title}: ${altSegs.join(', ')}`);

      if (idx < opts.pools.length - 1) {
        y += blockGap;
      }
    }
  } else {
    svgParts.push(
      `<text x="${leftX}" y="${y + 13}" fill="${palette.fgMuted}" font-family="${UI_FONT}" font-size="11.5" font-weight="400">Waiting for quota data…</text>`,
    );
    altParts.push('Waiting for quota data');
    y += 20;
  }

  // Divider 2 (12px below body, 12px above footer)
  y += 12;
  svgParts.push(
    `<line x1="${leftX}" y1="${y + 0.5}" x2="${rightX}" y2="${y + 0.5}" stroke="${palette.divider}" stroke-width="1"/>`,
  );
  y += 1 + 12;

  // 4. Compact 2-Line Read-Only Footer (exact Figma 4px line gap, upright read-only copy)
  const footerMetaSafe = sanitizeSvgText(opts.footerMeta, 50);
  const footerHintSafe = sanitizeSvgText(opts.footerHint, 50);
  svgParts.push(
    `<text x="${leftX}" y="${y + 10.5}" fill="${palette.fgMuted}" font-family="${MONO_FONT}" font-size="9.5" font-weight="400">${escHtml(footerMetaSafe)}</text>`,
  );
  svgParts.push(
    `<text x="${leftX}" y="${y + 28.5}" fill="${palette.fgSubtle}" font-family="${UI_FONT}" font-size="10.5" font-weight="400">${escHtml(footerHintSafe)}</text>`,
  );
  altParts.push(footerMetaSafe, footerHintSafe);

  const height = y + 32 + padBottom;
  const svg =
    `<svg xmlns="http://www.w3.org/2000/svg" width="${width}" height="${height}" viewBox="0 0 ${width} ${height}">` +
    svgParts.join('') +
    `</svg>`;
  const dataUri = `data:image/svg+xml;base64,${Buffer.from(svg, 'utf8').toString('base64')}`;

  return { dataUri, width, height, alt: altParts.join(' · ') };
}

function wrapSvgTooltip(card: {
  dataUri: string;
  width: number;
  height: number;
  alt: string;
}): vscode.MarkdownString {
  const md = new vscode.MarkdownString(undefined, true);
  md.isTrusted = false;
  md.supportHtml = true;
  md.appendMarkdown(
    `<img src="${card.dataUri}" width="${card.width}" height="${card.height}" alt="${escHtml(card.alt)}" />`,
  );
  return md;
}

export function buildExternalAccountTooltip(
  email: string,
  clients: ActiveClientsStatus,
  ctx?: StatusBarTooltipContext,
): vscode.MarkdownString {
  const palette = resolveTooltipPalette(ctx?.themeKind);
  const card = buildUnifiedHoverCardSvg({
    email,
    tierLabel: 'External',
    tierVariant: 'free',
    dotColor: palette.activeDot,
    statusMessage: {
      text: 'Detected from running hub · syncing into vault…',
      color: palette.fgMuted,
    },
    alertThreshold: 5,
    footerMeta: buildCompactFooterLine(clients, ctx),
    footerHint: 'Click status bar to switch or manage accounts',
    palette,
  });
  return wrapSvgTooltip(card);
}

/**
 * Builds the streamlined Option A Hover Tooltip (read-only, `isTrusted = false`)
 * matching Figma Section 05B (`60:413`) 1:1 across Dark, Light, HC Dark, and HC Light.
 */
export function buildStreamlinedTooltip(
  account: AccountView,
  state: ListResponse,
  alertThreshold: number,
  ctx?: StatusBarTooltipContext,
): vscode.MarkdownString {
  const palette = resolveTooltipPalette(ctx?.themeKind);
  const tierBadge = resolveEffectiveTierBadge(account, ctx?.localData);
  const tierLabel = tierBadge?.label || 'Free';
  const tierVariant = tierBadge?.variant ?? 'free';
  const isForbidden = Boolean(account.quota?.is_forbidden);
  const isBlocked = Boolean(account.banned || account.validation_blocked || isForbidden);

  let statusMessage: { text: string; color: string } | null = null;
  let pools: PoolMeterData[] | undefined;

  if (account.banned) {
    statusMessage = { text: 'Account Suspended', color: palette.err };
  } else if (account.validation_blocked) {
    statusMessage = {
      text: 'Validation Required · Verify Google account',
      color: palette.err,
    };
  } else if (isForbidden) {
    const reason = (account.quota?.forbidden_reason ?? '').toLowerCase();
    const isExpired = reason.includes('invalid_grant') || reason.includes('expired or revoked');
    statusMessage = {
      text: isExpired
        ? 'Session Expired · Re-authentication required'
        : 'Access Forbidden · Re-authentication required',
      color: palette.err,
    };
  } else {
    pools = extractPoolMeters(account, ctx?.localData);
  }

  const card = buildUnifiedHoverCardSvg({
    email: account.email,
    tierLabel,
    tierVariant,
    dotColor: isBlocked ? palette.err : palette.activeDot,
    statusMessage,
    pools,
    alertThreshold,
    footerMeta: buildCompactFooterLine(state.clients, ctx),
    footerHint: 'Click status bar to switch account',
    palette,
  });

  return wrapSvgTooltip(card);
}
