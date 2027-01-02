---
name: ag-switcher-ux-webview
description: >-
  Use when designing, building, prototyping (Figma or code), or auditing UI/UX
  for AG Account Switcher (`ag-account-switcher`): Native VS Code surfaces
  (Activity Bar, Status Bar, QuickPick, Hover Tooltips, Notifications, Context
  Menus, Settings) and the 2-Tab narrow-sidebar Webview (`Accounts` & `Activity`)
  + Activity & Cost Explorer panel. Enforces Macro-UX/IA before Micro-UI,
  240px-360px narrow budget, dynamic collection caps, 100% VS Code Theme Parity
  (Dark/Light/HC), and A11y.
---

# Antigravity Account Switcher — UX & Webview Discipline

**Pure Operate-mode tool.** The extension must disappear into the developer's workflow with native VS Code familiarity, calm status visibility, and zero clutter.

## 1. Macro-UX & Information Architecture Gate (MUST Pass First)

Run this gate **before** choosing fonts, spacing, icons, or CSS. Any violation blocks merge.

### 1.1 Surface Hierarchy & Quiet Operate Minimalism (`docs/architecture/ui-design-system.md`)
- **Hybrid Surface Contract:** Use native VS Code primitives for global editor integration (**1** `StatusBarItem` + Markdown Hover -> `QuickPick` -> `view/title` Menu -> Native Settings -> Notifications), paired with the Vanilla TS/CSS **2-Tab Sidebar `WebviewView` (`Accounts` & `Activity`, `[⋯]` card overflow menu with suppressed in-webview right-click popups)** and on-demand **Activity & Cost Explorer** Editor Panel.
- **No Unjustified Webviews:** Never build custom Webviews for Settings, multi-step onboarding wizards, or promotions — route settings exclusively to VS Code Native Settings.
- **Quiet Operate Minimalism & v2.3 Soft Semantic Colors:** Keep `92%` architectural neutrals (`1px` `--vscode-panel-border` / `--vscode-widget-border` hairlines) paired with `--vscode-charts-*` + `color-mix()` token-derived pastel tier pills (flattened to transparent in High Contrast), distinct Gemini blue vs Claude orange pool meters, and **color-by-exception** overrides (green active dot, amber `<= quotaAlertThreshold`, coral `0%`/banned/expired, and single `--vscode-button-background` control accent).
- **Status Bar cap:** strictly **1** `StatusBarItem` (right-aligned contextual switcher with custom app logo font `$(ag-switcher-logo)` and configurable `antigravitySwitcher.statusBarPool` — `auto`, `gemini`, `claude`, `both`, or `iconOnly` — automatically surfacing low/depleted Claude `C 5h: xx% · 7d: xx%` in `auto` + `any` mode so Claude-primary users never miss `0%`). Reserve `statusBarItem.warningBackground` / `errorBackground` strictly for actionable low-quota (`<= threshold`) or blocked/0% states.
- **Notification restraint:** never spam `showInformationMessage` on background polls. Follow the VS Code notification decision tree: discreet progress -> Status Bar `$(sync~spin)`; routine completion -> brief single toast; recurring warning (low quota) -> deduplicated per account/window with cooldown and a `Do not show again` / silence path.

### 1.2 Narrow Sidebar Budget (`240px–360px`)
Every Sidebar view (`WebviewView`) must work cleanly at **`240px` width**:
- **Zero horizontal tablist scrolling:** `overflow-x: auto` on a tablist or segmented control is a **merge blocker**.
- **Working-memory ceiling:** `<= 3–4` visual blocks/groups visible simultaneously (Cowan's `<= 4` rule). Never nest cards inside cards.
- **Action budget:** **`1` Primary CTA + `More (⋯)`** overflow (and strictly **`2`** compact inline icon actions `+`/`↻` + `⋯` overflow in the native View Title toolbar so the header never crushes at `240px`).
- **Say It Once:** never repeat identical account/quota text across adjacent regions (e.g., header restating row text, or duplicate in-webview action toolbars).
- **Separate telemetry from detail:** keep standby account rows compact (optional `<= 24`-char **Account Label** + email, `5h`/`7d` summary meters + `[⇄]` / `[⋯]` buttons, with inline `#standbyFilterInput` rendered strictly when `>= 6` standbys exist), and push full Gemini & Claude `5h`/`7d` progress bars, burn-rate exhaustion ETA (`~Xm left at current pace`), active email/tier identity, and runtime status into the Active Hero Card or streamlined read-only Status Bar Hover Tooltip.

### 1.3 Dynamic Collection Hardening
- **Never render unbounded `.map()` collections** of pills, channels, client badges, or per-model rows inline.
- Deduplicate items, cap visible inline badges/chips at **`<= 3–4`**, and fold overflow into a **`+N` disclosure or QuickPick**.
- For large lists (`> 50` accounts/threads), keep DOM rendering lean and bounded.

## 2. 100% VS Code Theme Parity & Accessibility

- **Zero hardcoded hex colors** in Webview CSS/TS & inline Webview SVGs (only `0`, structural `%`, and the 4-theme `vscode.ColorThemeKind` palette inside isolated `MarkdownString` `data:image/svg+xml` `<img>` tooltips in `statusBarTooltip.ts` — which cannot inherit host `var(--vscode-*)` variables — are exempt). Use `vscode.ThemeColor` in Extension Host and `var(--vscode-*)` in Webviews, paired with **Codicons** (`$(account)`, `$(arrow-swap)`, `$(pass-filled)`, `$(warning)`, `$(error)`, `$(sync~spin)`).
- **Four-theme baseline:** verify legible foreground/background pairs across **Dark, Light, HC Dark (`.vscode-high-contrast`), and HC Light (`.vscode-high-contrast-light`)**.
- **Contrast floor:** `>= 4.5:1` for text/placeholders; `>= 3:1` for operable icons, controls, and focus indicators. Never convey status by color alone — pair with Codicons and explicit labels (`C:4%`, `Validation Required`).
- **HC interaction contract & deterministic live theme switching (FORBID `@property` + `body.ag-theme-recalc`):** remove `box-shadow` in HC; use `contrastBorder` for container edges; define `--ag-*` tokens on `:root` only, **NEVER use `@property` custom-property registrations in `media/*.css`**, keep 4 distinct per-theme rule blocks (`html.vscode-*, body.vscode-*`) plus split HC Dark vs HC Light token blocks, define `body.ag-theme-recalc { display: none; }`, and explicitly zero out `.tier-pill.tier-*` backgrounds in HC (`forced-color-adjust: none`). In `webview/main.ts`, `MutationObserver` on `document.body` (`class` + `data-vscode-theme-kind`) MUST mirror `vscode-*` classes onto `<html>` & `#app.ag-root`, toggle `body.ag-theme-recalc` across `documentElement.offsetHeight` (CSP-safe `LayoutObject` detach/reattach — proven necessary because Blink caches stale `body` `BackgroundData` across root-background propagation + `@container` even when `bodyCs.getPropertyValue('--vscode-sideBar-background')` already updated!), and call `renderApp()` preserving focus/scroll. In `run-qa.mjs` (enforced by Suite A static audit so Rust-only PRs cannot regress), pass anti-occlusion flags and swap a single `<style id="vscode-theme-tokens">:root` block + `await Promise.resolve()` before layout/rAF flush (never `bodyStyle.setProperty`). Preserve state precedence: keyboard `:focus-visible` (`1px solid var(--vscode-focusBorder)`) MUST win over pointer hover (dashed `contrastActiveBorder`) and open/expanded state (solid `contrastActiveBorder`).
- **Text overflow contract:** every truncatable single-line label MUST combine `min-width: 0` (on flex children) + `overflow: hidden; white-space: nowrap; text-overflow: ellipsis` + full-text hover tooltip.
- **Keyboard & Screen Reader:** semantic `<button>`/`<a>` (never `<div onClick>`), localized `aria-label` on icon-only controls, `aria-hidden="true"` on decorative icons, `aria-live="polite"` for async updates, `Escape` dismissal, honor `prefers-reduced-motion` / `body.vscode-reduce-motion`, and `font-variant-numeric: tabular-nums` for percentages/reset countdowns.

## 3. Microcopy, Menus & Calm Operate Craft

- **Active voice & specific verbs:** `"Switch to bob.pro@gmail.com"`, `"Capture Current Account"`, `"Remove Account"` — never generic `"OK"`, `"Continue"`, or `"Submit"`. Use `…` for commands requesting input/confirmation and loading labels (`"Switching…"`).
- **Actionable errors:** state *what failed*, *why* (no raw error codes as primary text), and *next recovery step* (e.g., retry or open logs).
- **Card `[⋯]` & context menu order:** group related actions together (`Add OAuth Channel` with `Unified 2.40+ · Enterprise` sublabel, `Set Label…`, `Copy Refresh Token`, and destructive `Delete Account` **last** with verb-named confirmation), and keep `view/title` groups ordered (`navigation@1..2`, `1_accounts`, `3_panels`, `5_backup`, `6_settings`).
- **Empty states teach action:** explain why `~/.antigravity-switcher/` is empty and present **1 primary button** + concise secondary links (avoid a wall of 3+ competing primary buttons).

## 4. On-Demand References (Load Only What You Need)

| Task | Load Reference |
| :--- | :--- |
| Native surfaces (Sidebar, TreeView, Welcome, Status Bar, Hover, QuickPick, Notifications, Menus, Settings, Walkthrough) | [references/native-vscode-surfaces.md](./references/native-vscode-surfaces.md) |
| Narrow Webview (`240px–360px`), CSS overflow/layout, ThemeColor & `--vscode-*` token map, HC state matrix, A11y & Copy critique | [references/narrow-webview-and-theming.md](./references/narrow-webview-and-theming.md) |
