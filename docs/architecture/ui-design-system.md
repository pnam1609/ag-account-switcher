# UI / UX Design System — v2 Quiet Operate Minimalism

> **Design Source of Truth (Figma):** [✦ AG Account Switcher — Design System & Screens (v2.3) (`35:37`)](https://www.figma.com/design/ANp5M7HamMj1mqgp3G7uiM?node-id=35-37)
> **Architecture:** Minimalist 2-Tab Vanilla TypeScript + CSS `WebviewView` (`Accounts` & `Activity`) + Full-Width **Activity & Cost Explorer** Editor Panel + 100% Native VS Code Status Bar, Hover Markdown Tooltip, QuickPick, Walkthrough (`contributes.walkthroughs`), Context Menus, Notifications, and Settings.

---

## 1. Figma Directory & Direct Node Links

| Section | Figma Node Link | Contents |
| :--- | :--- | :--- |
| **v2.3 Master Page** | [✦ AG Account Switcher — Design System & Screens (`35:37`)](https://www.figma.com/design/ANp5M7HamMj1mqgp3G7uiM?node-id=35-37) | Single clean Figma page housing the v2.3 Soft Semantic Color System, reusable component sets, 4-theme screens, Status Bar hover cards, Brand Identity, and Marketplace export frames |
| **01 — Color System (v2.3)** | [01 — Color System & Design Philosophy (`36:2`)](https://www.figma.com/design/ANp5M7HamMj1mqgp3G7uiM?node-id=36-2) | 92% architectural neutrals, eye-friendly VS Code chart pools (`Gemini` sky blue, `Claude` warm orange), single control accent, and exception-only signals |
| **02 — Reusable Components (v2.3)** | [02 — Reusable Component Library (`36:221`)](https://www.figma.com/design/ANp5M7HamMj1mqgp3G7uiM?node-id=36-221) | `v2 / SegmentedTabs`, pastel `v2 / TierPill` (`Ultra`, `Pro`, `Plus`, `Free`), `v2 / Toggle`, `v2 / GhostIconButton`, and 16px vector icon dock |
| **03 — 2-Tab Sidebar Screens (v2.3)** | [03 — 2-Tab Sidebar Screens (`67:423`)](https://www.figma.com/design/ANp5M7HamMj1mqgp3G7uiM?node-id=67-423) | Complete 4-theme screens with 2-icon View Title (`+`/`↻` + `⋯`): Dark Modern `Accounts` (single-row Auto-Switch chips, right-aligned Active Hero tier badge + `[⋯]` overflow menu with `Add OAuth Channel`, `Set Label…`, `Copy Refresh Token` & `Delete Account`, optional Account Labels, `>= 6` Standby Filter, collapsible Standby + `[⇄]`/`[⋯]`, Blocked + `[Verify]`/`[⋯]`), Dark `Activity`, Light Modern `Accounts`, `240px` Narrow Floor, and HC Dark proof |
| **04 — Status Bar & Hover Tooltip (v2.3)** | [04 — Status Bar & Hover Tooltip (`60:413`)](https://www.figma.com/design/ANp5M7HamMj1mqgp3G7uiM?node-id=60-413) | Custom `$(ag-switcher-logo)` product icon (`ag-icons.woff`), configurable `statusBarPool` modes (`auto` + `any` Claude bottleneck surfacing, `gemini`, `claude`, `both`, `iconOnly`), and streamlined read-only Hover Tooltip with v2.3 Soft Semantic Colors + burn-rate ETA (`~7m left at current pace`) across Dark / Light / HC Dark |
| **05 — Brand Identity & Icons** | [05 — Brand Identity (`44:164`)](https://www.figma.com/design/ANp5M7HamMj1mqgp3G7uiM?node-id=44-164) | `v2 / Icon / activitybar-ag-twin` (4-theme `24px`/`16px` mask), `v2 / Brand / Marketplace Logo (MP-1 Aurora)`, and [512×512 PNG Master (`44:223`)](https://www.figma.com/design/ANp5M7HamMj1mqgp3G7uiM?node-id=44-223) |
| **MKT — 01/02/03 Showcase Frames** | [MKT-01 (`84:505`)](https://www.figma.com/design/ANp5M7HamMj1mqgp3G7uiM?node-id=84-505) · [MKT-02 (`51:591`)](https://www.figma.com/design/ANp5M7HamMj1mqgp3G7uiM?node-id=51-591) · [MKT-03 (`51:650`)](https://www.figma.com/design/ANp5M7HamMj1mqgp3G7uiM?node-id=51-650) | Privacy-safe README & Marketplace showcase frames — `MKT-01` (2-Tab Sidebar with 2-icon `+`/`↻`/`⋯` header), `MKT-02` (`Desktop 2.42+`, Argon2id Backup, pool-aware Status Bar & burn-rate ETA hover), and `MKT-03` (Activity & Cost Explorer with `Export CSV`/`Export JSON`) — exported directly to `docs/images/marketplace-*.png` |

---

## 2. Design Philosophy: *Quiet Operate Minimalism*

Developer sidebars sit beside code for 8+ hours a day. v2 replaces loud gradients, colored card washes, and status-chip clutter with four strict rules:

1. **92% Architectural Neutrals:** Surfaces rely on restrained elevation steps (`bg/sidebar` → `bg/recessed` → `bg/card` → `bg/card-active`) separated by crisp `1px` hairlines (`--vscode-panel-border` / `--vscode-widget-border`). Zero muddy background washes or drop shadows.
2. **Calm Semantic Tier Pills:** Subscription badges (`Ultra`, `Pro`, `Plus`, `Team`, `Free`) render with restrained `14%` pastel tints (`--vscode-charts-purple` / `charts-blue` / `charts-green` / `charts-orange` via `color-mix()`), automatically stripping tint fills to `transparent` + `contrastBorder` in High Contrast themes.
3. **Eye-Friendly Semantic Color Hierarchy (`--vscode-charts-*`):**
   - **Calm pool separation (zero harsh pure-white bars):** Gemini `5h`/`7d` bars use soft sky blue (`--vscode-charts-blue`); Claude `5h`/`7d` bars use warm terracotta/orange (`--vscode-charts-orange`); `7d` secondary reserve bars step down to `52%` muted mix.
   - **Single control accent:** `--vscode-button-background` is reserved strictly for active Toggle ON states and primary CTAs.
   - **Actionable signals & positive feedback:**
     - Active Hero Card pairs the `6px` green active dot (`--vscode-testing-iconPassed`) with a subtle `4%` emerald surface lift and hairline border (solid editor background + `contrastBorder` in High Contrast).
     - Amber (`--vscode-editorWarning-foreground`) strictly overrides any quota bar at `<= quotaAlertThreshold` (e.g. `4% · 18m`).
     - Coral/Red (`--vscode-errorForeground`) strictly for `0%`, banned, or expired/validation-blocked accounts.
     - Activity `Daily Volume` uses calm `--vscode-charts-blue`, `Model Families` separates Gemini vs. Claude bars, and positive cache savings (`cache saved`, `Optimal reuse`) highlight in `--vscode-charts-green`.
4. **Clean Microcopy & Zero Clutter:**
   - Top-level navigation has **exactly 2 tabs**: **`Accounts`** and **`Activity`**.
   - Footer displays only **`Updated Xs ago`** (and `Auto-refresh · 1m` at `>= 261px`) — no noisy `WSL ✓`, `Zero-Interrupt`, or redundant `"ACTIVE"` badges.

---

## 3. 4-Theme Semantic Token Map (`--vscode-*`)

Zero hardcoded UI chrome hex colors are allowed in extension CSS or TypeScript. Every surface binds directly to VS Code tokens so **Dark Modern**, **Light Modern**, **High Contrast Dark**, and **High Contrast Light** adapt automatically:

| v2 Semantic Role | CSS Custom Property | Dark Modern Ref | Light Modern Ref | HC Dark Ref | HC Light Ref |
| :--- | :--- | :--- | :--- | :--- | :--- |
| `bg/sidebar` | `var(--vscode-sideBar-background)` | `#16171B` | `#F6F7F9` | `#000000` | `#FFFFFF` |
| `bg/recessed` | `var(--vscode-input-background)` | `#121317` | `#ECEEF3` | `#000000` | `#FFFFFF` |
| `bg/card` | `var(--vscode-editorWidget-background)` | `#1C1E23` | `#FFFFFF` | `#0C141F` | `#FFFFFF` |
| `bg/card-active` | `var(--vscode-editor-background)` | `#21242B` | `#FFFFFF` | `#000000` | `#FFFFFF` |
| `border/subtle` | `var(--vscode-panel-border)` | `#272A33` | `#E2E5EC` | `var(--vscode-contrastBorder)` (`#6FC3DF`) | `var(--vscode-contrastBorder)` (`#0F4A85`) |
| `border/strong` | `var(--vscode-widget-border)` | `#363B47` | `#C8CEDB` | `var(--vscode-contrastBorder)` (`#6FC3DF`) | `var(--vscode-contrastBorder)` (`#0F4A85`) |
| `text/primary` | `var(--vscode-foreground)` | `#ECEEF3` | `#13151A` | `#FFFFFF` | `#292929` |
| `text/secondary` | `var(--vscode-descriptionForeground)` | `#8B92A2` | `#5F6675` | `#D4D4D4` | `#3B3B3B` |
| `pool/gemini-5h` | `color-mix(in srgb, var(--vscode-charts-blue) 88%, var(--vscode-foreground) 12%)` | `#58A6FF` | `#1A85FF` | `#75BEFF` | `#0F4A85` |
| `pool/gemini-7d` | `color-mix(in srgb, var(--vscode-charts-blue) 52%, var(--vscode-sideBar-background))` | `#3D74B0` | `#85B8F2` | `#4A90D9` | `#4E7FB3` |
| `pool/claude-5h` | `color-mix(in srgb, var(--vscode-charts-orange) 88%, var(--vscode-foreground) 12%)` | `#E09158` | `#D16928` | `#F5A66E` | `#9A4712` |
| `pool/claude-7d` | `color-mix(in srgb, var(--vscode-charts-orange) 52%, var(--vscode-sideBar-background))` | `#966240` | `#E4AD87` | `#C47B46` | `#B87447` |
| `tier/ultra · pro · plus` | `color-mix(in srgb, var(--vscode-charts-purple/blue/green) 14%, transparent)` | Soft pastel tint | Soft pastel tint | `transparent` + `contrastBorder` | `transparent` + `contrastBorder` |
| `signal/positive` | `var(--vscode-charts-green)` | `#56C271` | `#1E7A44` | `#89D185` | `#374E06` |
| `accent/primary` | `var(--vscode-button-background)` | `#3B7DD8` | `#2563EB` | `#000000` + `contrastBorder` | `#0F4A85` + `contrastBorder` |
| `signal/active` | `var(--vscode-testing-iconPassed)` | `#3FB950` | `#388A34` | `#89D185` | `#374E06` |
| `signal/warn` | `var(--vscode-editorWarning-foreground)` | `#D49B35` | `#BF8803` | `#CCA700` | `#B5200D` |
| `signal/err` | `var(--vscode-errorForeground)` | `#F14C4C` | `#E51400` | `#F48771` | `#B5200D` |
| `focus/ring` | `var(--vscode-focusBorder)` | `#0078D4` | `#005FB8` | `var(--vscode-contrastActiveBorder)` (`#F38518`) | `var(--vscode-contrastActiveBorder)` (`#006BBD`) |

### High Contrast Accessibility Rules (`.vscode-high-contrast`, `.vscode-high-contrast-light`)
- Remove all shadows and translucent tint fills; render explicit `1px solid var(--vscode-contrastBorder)` outlines on cards, toggles, segmented tabs, meters, and monochrome tier pills.
- Preserve strict focus precedence: `:focus-visible` (`outline: 1px solid var(--vscode-focusBorder)`) always takes visual priority over `:hover` (`var(--vscode-contrastActiveBorder)`).
- Enforce `font-variant-numeric: tabular-nums` (`var(--vscode-editor-font-family)`) on all percentages, countdowns, and KPI metrics.

---

## 4. 2-Tab Sidebar Surface Breakdown (`240px` – `360px`)

### 4.1 Tab 1 — `Accounts`
1. **Top Segmented Control (`v2 / SegmentedTabs`):** Recessed groove (`bg/recessed`) containing `Accounts` and `Activity` buttons (`role="tablist"`, arrow-key navigable, zero horizontal scroll at `240px`).
2. **Automation Pod (1-row hairline card — shown only when `cards.length > 0`):**
   - Hidden in the **Empty State** (`cards.length === 0`) so 0-account setups never display non-functional failover controls.
   - **`Auto-Switch` Row:** Toggle switch + 2 separated hairline micro-chips (`[≤ 5% ▾]` `[Any ▾]`, centered horizontally & vertically; both chips remain visible and operable down to `240px`). When only 1 account exists and `autoSwitchEnabled: true`, the Control Pod stays single-row with zero height bloat and exposes a subtle hover/`aria-label` hint noting that adding a standby account enables rotation.
3. **Empty State (`cards.length === 0`):**
   - Centered quiet welcome card with monochrome orbit emblem (`ICON_ORBIT`), **1 primary CTA** (**`Add Account (Google OAuth)`** — prioritized because `autoCaptureOnStartup` already runs automatically on startup), **1 secondary CTA** (**`Capture Current Account`**), and a compact wrapped utility link row (**`Add by Token… · Import Backup…`**) wired cleanly through `postMessage` (`importBackup` -> `antigravitySwitcher.importBackup`) with `240px` zero-scroll and 4-theme High Contrast parity (including `1px` `--vscode-contrastBorder` on `.btn-primary`).
4. **Active Account Hero Card:**
   - **Identity Row:** `6px` green active dot + flex-expanding truncated email (or bold short **Account Label** `<= 24` chars with muted email subtitle when labeled via `antigravitySwitcher.accountLabels`, strictly escaped and `min-width: 0; ellipsis` safe at `240px`) + right-aligned pastel `TierPill` (`Ultra`) + **`[⋯]` Overflow Menu** button (`Add OAuth Channel` with `Unified 2.40+ · Enterprise` sublabel, `Set Label…`, `Copy Refresh Token`, and `Delete Account` with verb-named modal confirmation naming the fallback account).
   - **Gemini Pool (always expanded, top):** 4-column window rows (`[🕐 5h]` / `[🕐 7d]` | track | `%` | individual reset countdown or `—`).
   - **Claude Pool (below Gemini):**
     - At `>= 261px`: Full `5h` + `7d` rows aligned identically to Gemini (with clock icons and individual reset countdowns).
     - At `<= 260px` (`@container (max-width: 260px)`): Automatically collapses into a native `<details>` disclosure (`▸ Claude   5h 85% · 7d 62%`) so the sidebar stays scannable without vertical bloat or horizontal overflow.
5. **Standby List (`STANDBY · N`):**
   - **Large-Vault Inline Filter (`>= 6` standby accounts):** When `6` or more standby accounts exist, a single minimalist hairline filter input (`Filter accounts…`) renders above `STANDBY · N` to filter standby cards client-side by label or email (persisted in `vscode.getState()`, clearable via `Escape` or `×`, and completely omitted for `1–5` standby setups so compact vaults stay visually spotless).
   - Each standby card displays a collapsible toggle button (`▸`/`▾` + optional bold alias / `email` ellipsis) + right-aligned monochrome `TierPill` + **`[⇄]` Switch** (`v2 / GhostIconButton`) + **`[⋯]` Overflow Menu** (`Add OAuth Channel` with `Unified 2.40+ · Enterprise` sublabel, `Set Label…`, `Copy Refresh Token`, and `Delete Account`) on row 1.
   - Collapsed by default: displays **Gemini `5h` + `7d`** rows (with clock icons and individual reset timers) so users can compare manual switch targets at a glance.
   - Expanded on click (`▾`): reveals **`Gemini`** and **`Claude`** labeled sections with full `5h` + `7d` rows and reset timers, persisting expanded state across auto-refreshes.
   - Validation-blocked / expired accounts display a coral alert icon, `[Verify]` button, and single-line copy (`Session expired · Re-authentication required`).
   - **No In-Webview Right-Click Menus:** All card actions live inside the visible **`[⋯]`** overflow menu (no `menus["webview/context"]` entries), and both Webviews set `data-vscode-context='{"preventDefaultContextMenuItems":true}'` on `<body>` plus `contextmenu` `preventDefault()` to suppress VS Code's default `Cut / Copy / Paste` popup inside the Webview iframe while preserving VS Code's native View Header context menu (`Activity Bar Position`, `Move Primary Side Bar Right`, `Hide Primary Side Bar`).
6. **Clean Footer:** `Updated 12s ago` (left) and `Auto-refresh · 1m` (right; omitted at `<= 260px`). Zero `WSL ✓` or `Zero-Interrupt` footer clutter.

### 4.2 Tab 2 — `Activity` & Full-Width `Activity & Cost Explorer`
- **Range Chips:** `24h` · `7d` · `30d` · `All` alongside the active date window (`Dec 24 – 30`).
- **2×2 Hairline KPI Grid:** `Total Tokens` (with cache vs. I/O split), `Est. Cost` (with estimated cache savings), `Cache Hit` (%), and `API Turns` (with active thread count).
- **Daily Volume Card:** Monochrome 7-bar rhythm chart with peak callout (`Peak 3.1M`).
- **Model Families Card:** Proportional monochrome bars comparing `Gemini` vs. `Claude` token share.
- **Full-Width Launcher:** `Open Activity & Cost Explorer ↗` (`antigravitySwitcher.openActivityExplorer`) opens an Editor WebviewPanel with sortable thread tables, per-model cost breakdown, customizable pricing link, and minimalist **`Export CSV`** & **`Export JSON`** ghost action buttons in the Explorer header (synced in Figma [`MKT-03 (51:650)`](https://www.figma.com/design/ANp5M7HamMj1mqgp3G7uiM?node-id=51-650)) backed by native `vscode.window.showSaveDialog` with secret-redacted titles.

---

## 5. Native VS Code Surfaces & Iconography

| Surface | Behavior |
| :--- | :--- |
| **Activity Bar & Empty-State Icon (`extension/media/icon.svg`)** | Monochrome `24×24` **AG-4 Twin-Antigravity Stack** (solid active Antigravity arch + account core orb + offset standby profile contour) using `fill="currentColor"` and `stroke="currentColor"` across Activity Bar (`24px`), View Tab (`16px`), and Webview Empty State (`.em-emblem`) |
| **Marketplace & Explorer Tab Icon (`extension/media/icon.png`)** | `512×512` crisp Retina PNG (**MP-1 Official Aurora + Glass Twin** — Google Antigravity 4-color Aurora mesh + frosted glass standby profile on dark obsidian squircle), used for Marketplace `"icon"` and `ActivityExplorerPanel.iconPath` |
| **Status Bar (`StatusBarItem`)** | Single right-aligned item using custom app logo font `$(ag-switcher-logo)` (`extension/media/ag-icons.woff` via `contributes.icons`), configurable via `antigravitySwitcher.statusBarPool` (`"auto"` tracks `autoSwitchPool` and surfaces bottleneck `C 5h: xx% · 7d: xx%` + warning/error background when Claude is low/depleted under `"any"`, `"gemini"` shows `5h: 94% · 7d: 88%`, `"claude"` shows `C 5h: 64% · 7d: 81%`, `"both"` shows compact `G 94% · C 64%`, `"iconOnly"` shows bare `$(ag-switcher-logo)` with pool-driven alert background; `$(sync~spin)` while switching, `Verify`/`Suspended`/`Re-auth` when blocked) |
| **Status Bar Hover Tooltip** | Streamlined read-only `vscode.MarkdownString` (`supportThemeIcons = true`, `supportHtml = true`, `isTrusted = false`) showing active status dot + email + pastel Plan Tier pill (flat `contrastBorder` in HC), theme-synced vector SVG `5h`/`7d` progress bars using v2.3 Soft Semantic Colors (**Gemini** sky blue, **Claude / 3P** warm orange, amber warning / coral error overrides) with reset countdowns, optional calm single-line burn-rate pace indicator (`~42m left at current pace`) when a `5h` pool is projected to exhaust before reset (`elapsed >= 5m`), and a compact status footer (`Auto-Switch · Clients`) |
| **QuickPick Switcher** | Native `vscode.window.createQuickPick` (`AG Account Switcher`) with `Active`, `Standby` (pool-aware sorting matching `autoSwitchPool`: `"claude"` by Claude `5h → 7d → Gemini 5h`, `"any"` by `min(G5h, C5h) → G5h`, `"gemini"` by Gemini `5h → 7d → C5h`), and `Actions` separators, searchable `Label · email` rows, Title Case tier labels (`Ultra · G 93% / 43% · C 100%`), `$(clock)` Gemini & Claude reset timers, friendly client names (`IDE, Desktop, agy`), clean no-op Enter on already-active healthy accounts, per-row `$(key)` Copy Refresh Token & `$(trash)` Delete Account buttons, and `$(refresh)` / `$(gear)` title bar buttons |
| **View Title Toolbar & Issue Reporter** | Clean `AG Account Switcher` header (no redundant subtitle) with **2 inline Codicons** (`+` `addAccountOAuth` `navigation@1`, `↻` `refreshAll` `navigation@2`) so `"AG ACCOUNT SWITCHER"` is never crushed at `240px`, with `Add Account by Token…` (`1_accounts@1`), `Capture Current Active Account` (`1_accounts@2`), Explorer, Backup, and Settings cleanly folded into the `⋯` overflow menu. One-click **`Copy Redacted Diagnostic Report`** (`antigravitySwitcher.copyDiagnostics`) and **`Report Issue (Redacted Diagnostics)…`** (`antigravitySwitcher.reportIssue`) live in the Command Palette, native `menus["issue/reporter"]`, and error toast **`Copy Diagnostics`** buttons — adding zero chrome to the `240px` sidebar toolbar |
| **Command Palette** | All 17 user-facing commands use category **`"AG Switcher"`** (`AG Switcher: …`) wired 1-to-1 via `extension/package.nls.json` (`%command.*%`), preventing brand impersonation while keeping all commands discoverable |
| **First-Run Walkthrough (`contributes.walkthroughs`)** | Native 3-step VS Code Welcome walkthrough (`agSwitcher.welcome` — *Get Started with AG Account Switcher*: Connect Accounts, Enable Proactive Auto-Switch, Zero-Interrupt IDE/Desktop/`agy` CLI Resume) backed by 100% `var(--vscode-*)` theme-adaptive SVG media under `extension/media/walkthrough/` (`0` Webview bloat, `0` hardcoded colors, `0` external URLs) |

---

## 6. Strict Webview Security & Memory Contract

1. **Zero `'unsafe-inline'` CSP:**
   ```text
   default-src 'none'; style-src ${webview.cspSource}; script-src 'nonce-${nonce}'; font-src ${webview.cspSource}; img-src ${webview.cspSource} data:;
   ```
   Every inline `<script>` is blocked unless tagged with the per-render cryptographic `nonce`; all styling lives in external `media/` CSS loaded via `webview.asWebviewUri()`.
2. **Restricted Resource Roots:** `localResourceRoots` is locked strictly to `[media, dist]`.
3. **Zero Idle RAM (`retainContextWhenHidden: false`):** Closing or hiding the sidebar releases the Webview process immediately; reopening paints Frame 1 instantaneously from `vscode.getState()` while refreshing asynchronously in the background.
4. **Zero XSS:** All dynamic strings (`email`, `summary`, error text, conversation titles) are escaped or inserted strictly via `textContent`.
5. **Adversarial Stress Verification:** Verified via headless Chromium CDP (`npm test`) across `240px`, `320px`, and `600px` viewports, all 4 VS Code themes, 30+ duplicate accounts, 150-character hostile strings, XSS payloads, and 10× re-render zero-leak checks.
