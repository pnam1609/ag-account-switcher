# Native VS Code Surfaces — Distilled Guidelines

Tailored to **AG Account Switcher (`ag-account-switcher`)** from official `microsoft/vscode-docs/api/ux-guidelines/*` and `microsoft/vscode/.github/skills/{design-system,context-menus,hover,setting-names}`.

---

## 1. Activity Bar, Sidebar & View Toolbar

- **Single View Container:** `antigravitySwitcher` on the Activity Bar with **1 WebviewView** (`antigravitySwitcher.accountsView` — `AG Account Switcher`, matching the container title to avoid redundant header text and housing the 2-Tab `Accounts` | `Activity` switcher). Do not fragment into multiple View Containers or duplicate native action toolbars inside the Webview DOM.
- **Single-View Toolbar Consolidation:** When a View Container holds only 1 View, VS Code promotes that View's `navigation` actions directly into the Sidebar title toolbar. Pin strictly **`2` inline icons** (`+` Add Account OAuth `navigation@1`, `↻` Refresh `navigation@2`) so the `"AG ACCOUNT SWITCHER"` view title is never crushed at `240px`, and fold `Add Account by Token…` (`1_accounts@1`), `Capture Current Active Account` (`1_accounts@2`), `Open Activity & Cost Explorer`, `Export Backup…`, `Import Backup…`, and `Open Settings` cleanly into the `⋯` overflow menu.
- **View Icons:** Always define a monochrome 24×24 SVG icon (`media/icon.svg` using `currentColor`) for the Activity Bar View Container alongside the `512×512` (`>= 256×256` Retina) PNG Marketplace icon (`media/icon.png`).
- **Sidebar Webview & Empty-State Hygiene:**
  - Keep `retainContextWhenHidden: false` paired with `vscode.getState()` / `vscode.setState()` for instant frame-1 rehydration and zero background RAM when collapsed.
  - Show view-scoped progress via `vscode.window.withProgress({ location: { viewId: 'antigravitySwitcher.accountsView' } }, ...)` or discreet Status Bar `$(sync~spin)` instead of global notification spam.
  - When the vault is empty (`accounts.length === 0`), hide the `Auto-Switch` Control Pod and present **1 primary CTA** (`Add Account (Google OAuth)`), **1 secondary CTA** (`Capture Current Account`), and a subtle utility link row (`Add by Token… · Import Backup…`).

---

## 2. Status Bar & Hover Tooltips

- **Item Cap, Alignment & Configurable `statusBarPool` (5 Modes):** Contribute **1** `StatusBarItem` (`StatusBarAlignment.Right`) using the custom product icon font `$(ag-switcher-logo)` (`contributes.icons` -> `extension/media/ag-icons.woff`, `U+EA01`). Keep text compact, email-free, and configurable via `antigravitySwitcher.statusBarPool`:
  - `"auto"` *(default)*: follows `autoSwitchPool` (`"gemini"` -> `5h: 94% · 7d: 88%`, `"claude"` -> `C 5h: 64% · 7d: 81%`, `"any"` -> Gemini `5h · 7d` when healthy, automatically surfacing bottleneck `C 5h: xx% · 7d: xx%` + warning/error background whenever Claude is `<= quotaAlertThreshold` or `0%` so Claude-primary users never miss `0%`).
  - `"gemini"`: `$(ag-switcher-logo) 5h: 94% · 7d: 88%` (middle dot `·` centered).
  - `"claude"`: `$(ag-switcher-logo) C 5h: 64% · 7d: 81%`.
  - `"both"`: compact `$(ag-switcher-logo) G 94% · C 64%`.
  - `"iconOnly"`: bare `$(ag-switcher-logo)` with pool-driven alert background.
- **Background Highlighting (Last Resort Only, Pool-Matched):**
  - Healthy (`monitored 5h > quotaAlertThreshold`): `backgroundColor = undefined` (inherits native Status Bar theme).
  - Warning (`monitored 5h <= quotaAlertThreshold` and `> 0%`): `new vscode.ThemeColor('statusBarItem.warningBackground')`.
  - Error (`banned`, `is_forbidden`, `validation_blocked`, expired grant, or `monitored 5h <= 0%`): `new vscode.ThemeColor('statusBarItem.errorBackground')`.
  - Never inject custom hex colors.
- **Discreet Progress:** Use `$(sync~spin) Switching…` (omitting email) in the Status Bar for short background switches/refreshes instead of blocking modals or global progress toasts.
- **Hover Tooltip Contract (`MarkdownString` — Streamlined Option A):**
  - Keep `md.isTrusted = false` (`supportThemeIcons = true`, `supportHtml = true`) to prevent `command:` URI injection; XML-escape all dynamic strings (`email`, `tier`) via `escHtml` inside the script-disabled Base64 SVG image.
  - Anchor calm read-only telemetry in the hover (zero Sidebar toggle duplication): active status dot + email + pastel Plan Tier badge, theme-synced vector SVG `5h`/`7d` progress bars for **Gemini** and **Claude / 3P** with reset timers (re-rendered via `onDidChangeActiveColorTheme` across all 4 VS Code themes), optional single-line **burn-rate exhaustion ETA** (`~7m left at current pace`) when `0 < pct < 100`, `elapsed >= 5m`, and projected depletion precedes reset, 1-line runtime footer (`Auto-Switch · Clients`), and discreet click hint (`Click status bar to switch account`).
  - **VS Code Hover Policy:** First hover waits for `workbench.hover.delay`; never invent zero-delay timers. In Webviews, avoid native `title="..."` attributes where custom/consistent tooltips exist. Element-anchored hovers (buttons/actions/rich rows) carry a pointer; mouse-anchored simple text hovers carry no pointer.

---

## 3. QuickPick & Command Palette

- **QuickPick Structure (`showAccountQuickPick`):**
  - Use `vscode.window.createQuickPick` (with strict one-shot listener + `qp.dispose()` cleanup) with `title: 'AG Account Switcher'`, clean `placeholder` (`"Select an account to switch (preserves active chat threads)"`), and `$(refresh)` / `$(gear)` title bar buttons.
  - Use **`QuickPickItemKind.Separator`** to separate `Active` (pinned first), `Standby` (**pool-aware sorting matching `autoSwitchPool`**: `"claude"` by Claude `5h → 7d → Gemini 5h`, `"any"` by `min(G5h, C5h) → G5h`, `"gemini"` by Gemini `5h → 7d → C5h`), and `Actions` — never mix accounts and commands in a flat undifferentiated list.
  - Display searchable `Label · email` rows when an account has a configured alias (`antigravitySwitcher.accountLabels`), and treat pressing `Enter` on an already-active healthy account as a clean no-op (never triggering a redundant switch).
  - Use Codicons cleanly: `$(check)` for active account, `$(warning)`/`$(error)` for low-quota or blocked accounts, `$(account)` for standby accounts, and per-row `$(key)` Copy Refresh Token + `$(trash)` Delete Account item buttons.
  - `description` = Title Case tier + compact telemetry (`Ultra · G 93% / 43% · C 100%`); `detail` = `$(clock) Gemini 5h: ... · 7d: ...` (+ `Active (IDE, Desktop, agy)` when active, omitting internal OAuth channel noise).
  - Multi-step flows (e.g., Channel Picker -> Remote/SSH manual callback `InputBox`): include step progress (`1/2`, `2/2`) in `title` and keep `<= 3` steps (never build a complex wizard in QuickPick).
- **Command Palette (`contributes.commands` — `17` Commands):**
  - Use the `"category": "%command.category%"` (`"AG Switcher"`) field on every user-facing command instead of manually prepending `"AG Switcher: "` to `title` (avoiding upstream brand impersonation).
  - Keep `removeAccount`, `copyAccountToken`, `setAccountLabel`, and `addAccountChannel` visible in Command Palette so invoking them without context opens an interactive account picker / channel picker (no `commandPalette` `"when": "false"` hiding needed).
  - Never use emojis in command titles; never overwrite built-in VS Code keybindings (`switchNextHealthy` binds `Ctrl+Alt+Shift+A` / `Cmd+Alt+Shift+A`).

---

## 4. Card Overflow Menu (`[⋯]`) & `view/title` Menu

- **Card Overflow Menu (`[⋯]`):** All per-card secondary actions live in the in-card **`[⋯]`** menu (`Add OAuth Channel` with `Unified 2.40+ · Enterprise` sublabel, `Set Label…`, `Copy Refresh Token`, `Delete Account` with keyboard `ArrowUp`/`ArrowDown`/`Home`/`End`/`Escape` navigation and focus return). Do **not** register `menus["webview/context"]` entries.
- **Suppress Default In-Webview Right-Click Menu:** Set `data-vscode-context='{"preventDefaultContextMenuItems":true}'` on `<body>` (in both `SidebarProvider` and `ActivityExplorerPanel`) plus `document.addEventListener('contextmenu', (e) => e.preventDefault())` so right-clicking inside the Webview iframe never opens VS Code's default `Cut / Copy / Paste` popup, while leaving VS Code's native View Header context menu untouched.
- **Label Rules:** Use **Title Case** for labels, and end with `…` whenever the command opens a picker, dialog, or confirmation.

---

## 5. Notifications, Modals & Settings

- **Notifications Decision Tree:**
  - Background polling / passive refresh -> **no notification** (update Sidebar Webview + Status Bar silently).
  - Low-quota alert -> single `showWarningMessage` with **1 primary action** (`Switch to <best_account>`) plus `[Mute]` per account/reset-window so repeated polls never stack duplicate toasts.
  - Switch result -> at most **1** concise `showInformationMessage` summarizing per-client outcome (`hub: hot_switch_in_place, ide: credentials_only, ...`).
  - Failure -> `showErrorMessage` naming what failed (with secrets redacted) + next step (`Show Output` button opening the `AG Account Switcher` OutputChannel).
- **Modal Dialogs:** Use `{ modal: true }` **only** for irreversible destructive confirmation (`Remove <email> from ~/.antigravity-switcher/?`) with explicit verb button (`Remove`), never `Yes`/`OK`.
- **Settings (`contributes.configuration`):**
  - Never build a custom Webview full settings page — route global settings to VS Code native Settings (`workbench.action.openSettings` filtered dynamically via `@ext:${context.extension.id}`).
  - Every setting MUST define `type`, `default`, bounded `minimum`/`maximum` (for numbers), and a concise `description` (use `markdownDescription` to link related `#antigravitySwitcher.*#` setting IDs).
  - **Setting Naming (from `microsoft/vscode` `setting-names`):** Name settings for *what they control*, never maturity (`experimental`/`beta`). Put maturity in `"tags": ["experimental" | "preview" | "advanced"]` so graduating a setting never breaks user `settings.json`.
- **Walkthroughs (`contributes.walkthroughs`):**
  - Ship a concise 3-step native Welcome walkthrough (`agSwitcher.welcome`, `extension/media/walkthrough/*.svg`) using 100% `var(--vscode-*)` theme-adaptive SVGs (`0` hardcoded hex colors, `0` scripts, `0` external URLs) and concrete verb command links per step.
