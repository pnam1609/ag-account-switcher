# QA Suite 06 — 2-Tab Sidebar Webview, Activity Explorer, Native Surfaces & 4-Theme A11y (`TC-UIX-*`)

Covers `extension/src/ui/*`, `extension/src/webview/**`, `extension/media/{sidebar,explorer}.css`, and Headless Chromium CDP Suite B in `extension/test/run-qa.mjs`.

---

## `TC-UIX-001` — Responsive Width Matrix (`240px..960px`), 4-Theme Parity & Hostile Data Stress (Chaos Tour 6.1)
- **Tier:** `[AI-AUTO]` (Real Headless Chromium CDP) · **OS:** Windows, Linux (CSS/JS shared across macOS)
- **Automated In:** `extension/test/run-qa.mjs` (`Suite B: Real Headless Chromium (CDP) Dirty Stress Matrix`)
- **Preconditions:** Dirty Stress dataset containing `30+` duplicate-email accounts (`team@corp.example`), `150+` char email & error paths, CJK/Arabic/emoji names (`🔥 開発チーム / فريق التطوير`), `7` duplicate channel tags, `24` activity threads, and `<img src=x onerror="window.__xss=1">` payloads across account emails, model names, thread titles, and error banners.
- **Trigger:** Render real `media/sidebar.css`, `media/explorer.css`, `media/ag-icons.woff`, and `dist/webview.js` under strict nonce CSP across `240px`, `320px`, `600px`, `240 -> 600 -> 240` resize roundtrips, and `960px` Explorer panel across **Dark Modern**, **Light Modern**, **High Contrast Dark**, and **High Contrast Light**.
- **Expected Invariants:**
  1. **Zero Horizontal Overflow:** `scrollWidth <= clientWidth` across root, 2-tab segmented control (`Accounts` | `Activity`), 1-row Auto-Switch control pod, and cards; `150`-char emails truncate with `text-overflow: ellipsis` without pushing `[⇄]` / `[⋯]` off-card; `.claude-compact-fold` collapses secondary pool cleanly at `<= 260px`.
  2. **4-Theme, Live Churn & High Contrast Accessibility:** `0` hardcoded `#hex`/`rgb()` colors, `0` `@property` Blink cache triggers, and `0` inline `style=` attributes; High Contrast removes all `box-shadow`, zeroes out `.tier-pill.tier-*` backgrounds, and renders `1px solid var(--vscode-contrastBorder)`; 20-transition rapid 4-theme churn (`body.ag-theme-recalc` CSP-safe layout flush) renders exact theme tokens with `0` stale `ComputedStyle` values; real CDP keyboard `Tab` `:focus-visible` (`--vscode-focusBorder`) visually beats pointer `:hover`.
  3. **Dynamic Collection Caps & Zero XSS:** Sidebar models cap at `<= 4` (`+N`), sidebar threads cap at `<= 3` (`+N`), Explorer threads cap at `<= 20`, `window.__xss === undefined`, and `ag-icons.woff` (`U+EA01`) + StatusBar `304px` hover SVG decode with crisp pixels (`isTrusted === false`).

## `TC-UIX-002` — Empty-State Ergonomics, 10× Rapid Snapshot Re-Render Stability & `vscode.getState()` Frame-1 Rehydration (Chaos Tour 6.2)
- **Tier:** `[AI-AUTO]` (Real Headless Chromium CDP + Real-VS-Code Playwright E2E) · **OS:** Windows, Linux
- **Automated In:** `extension/test/run-qa.mjs` (`Empty States (0 accounts & 0 activity)...`, `10x Rapid Snapshot Re-renders`, `vscode.getState() Frame-1 Rehydration`) & `extension/e2e/specs/01-onboarding-and-vault.e2e.ts`
- **Trigger:**
  1. Render `accountCards: []` at `240px` across all 4 VS Code themes (`Dark`, `Light`, `HC Dark`, `HC Light`), click every empty-state CTA (`add-account`, `capture-current`, `add-account-by-token`, `import-backup`), and verify single-account (`cards.length === 1`) Auto-Switch enabled state.
  2. Open a standby account `<details>` disclosure, focus an interactive control via keyboard, and dispatch `10` rapid back-to-back `snapshot` updates.
  3. Destroy and reload the Webview iframe (simulating `retainContextWhenHidden: false` sidebar hide/show) with pre-persisted `vscode.getState()` and zero host `postMessage` traffic.
- **Expected Invariants:**
  1. When `cards.length === 0`, the `Auto-Switch` Control Pod is NOT rendered above the empty state; **`Add Account (Google OAuth)`** is primary (`.btn-primary`, with explicit `1px` `--vscode-contrastBorder` in High Contrast Dark & Light), **`Capture Current Account`** is secondary (`.btn-quiet`), and **`Add by Token… · Import Backup…`** render as subtle utility links posting `addAccountByToken` / `importBackup` with `0` horizontal overflow at `240px` across all 4 themes. When `cards.length === 1` with `autoSwitchEnabled: true`, the Control Pod stays a single `.pod-row` (`data-single-account="true"`) with a non-bloating hover/`aria-label` hint.
  2. Expanded `<details>` state and keyboard focus bookmark survive all `10` re-renders with `0` duplicate event listeners.
  3. Frame 1 paints the cached active tab, accounts, standby filter query, and activity range synchronously from `vscode.getState()` with `0` console errors or uncaught page exceptions.

## `TC-UIX-003` — Configurable Status Bar Pools, Hover Burn-Rate Pace, Account Labels & `>= 6` Standby Filter
- **Tier:** `[AI-AUTO]` (Suite A + Headless Chromium CDP Suite B + Real VS Code Playwright E2E) · **OS:** Windows, Linux, macOS
- **Automated In:** `extension/test/run-qa.mjs` (`PR 6 UX & Diagnostics (Suite A)` & `PR 6 UX (Suite B)`), `extension/e2e/specs/02-manual-switch-surfaces.e2e.ts`, and `extension/e2e/specs/03-autoswitch-and-alerts.e2e.ts`
- **Trigger:** Cycle `statusBarPool` across `"auto"`, `"gemini"`, `"claude"`, `"both"`, and `"iconOnly"` (including Gemini `100%` + Claude `0%` under `"auto"` + `"any"`), render Hover Tooltip burn-rate pace (`elapsed >= 5m` exhausting before reset), label accounts via `[⋯] -> Set Label…` (including 24-char labels and `<img src=x onerror=...>` XSS payloads), exercise pool-aware QuickPick sorting (`claude`/`any`/`gemini`) + active-healthy Enter no-op, and test the `>= 6` standby inline filter across `240px`/`320px` and all 4 themes.
- **Expected Invariants:**
  1. `"auto"` + `"any"` surfaces `C 5h: 0% · 7d: ...` with `statusBarItem.errorBackground` whenever Claude is depleted/low even if Gemini is `100%`; `"both"` displays `G xx% · C xx%`; `"iconOnly"` keeps bare `$(ag-switcher-logo)` with pool-driven alert color.
  2. Hover Tooltip pace line (`~Xm left at current pace`) renders only when `0 < pct < 100`, `elapsed >= 5m`, and projected exhaustion precedes `reset_time`, keeping `isTrusted = false` and XML escaping intact.
  3. Account labels escape XSS safely with `scrollWidth <= clientWidth` at `240px` across all 4 themes; `[⋯] -> Set Label…` supports `ArrowUp`/`ArrowDown`/`Home`/`End`/`Escape`; `#standbyFilterInput` renders strictly when `standbyCards.length >= 6`, filters by label/email, clears on `Escape`, and rehydrates from `vscode.getState()`.
