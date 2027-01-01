# Native VS Code Surfaces — Distilled Guidelines

Tailored to **AG Account Switcher (`ag-account-switcher`)** from official `microsoft/vscode-docs/api/ux-guidelines/*` and `microsoft/vscode/.github/skills/{design-system,context-menus,hover,setting-names}`.

---

## 1. Activity Bar, Sidebar & View Toolbar

- **Single View Container:** `antigravitySwitcher` on the Activity Bar with **1 WebviewView** (`antigravitySwitcher.accountsView` — `AG Account Switcher`, matching the container title to avoid redundant header text and housing the 2-Tab `Accounts` | `Activity` switcher). Do not fragment into multiple View Containers or duplicate native action toolbars inside the Webview DOM.
- **Single-View Toolbar Consolidation:** When a View Container holds only 1 View, VS Code promotes that View's `navigation` actions directly into the Sidebar title toolbar. Keep `navigation` actions to **`<= 4` compact icons** (`+` Add OAuth, `🔑` Add by Token, `☁↓` Capture Current, `↻` Refresh) and fold secondary utilities (`Export Backup…`, `Import Backup…`, `Open Activity & Cost Explorer`, `Open Settings`) into the `⋯` overflow menu.
- **View Icons:** Always define a monochrome 24×24 SVG icon (`media/icon.svg` using `currentColor`) for the Activity Bar View Container alongside the `512×512` (`>= 256×256` Retina) PNG Marketplace icon (`media/icon.png`).
- **Sidebar Webview & Empty-State Hygiene:**
  - Keep `retainContextWhenHidden: false` paired with `vscode.getState()` / `vscode.setState()` for instant frame-1 rehydration and zero background RAM when collapsed.
  - Show view-scoped progress via `vscode.window.withProgress({ location: { viewId: 'antigravitySwitcher.accountsView' } }, ...)` or discreet Status Bar `$(sync~spin)` instead of global notification spam.
  - When the vault is empty (`accounts.length === 0`), present **1 primary CTA** (`Capture Current Account`) and clean secondary actions (`Add Account (Google OAuth)`, `Add Account by Token`, keeping `Import Account Backup…` inside the `view/title` `⋯` menu).

---

## 2. Status Bar & Hover Tooltips

- **Item Cap & Alignment:** Contribute **1** `StatusBarItem` (`StatusBarAlignment.Right`) using the custom product icon font `$(ag-switcher-logo)` (`contributes.icons` -> `extension/media/ag-icons.woff`, `U+EA01`). Keep text compact, email-free, and locked to Gemini `5h` · `7d` by default (`$(ag-switcher-logo) 5h: 94% · 7d: 88%`, middle dot `·` centered). Use `1` icon only.
- **Background Highlighting (Last Resort Only, Gemini-Text Matched):**
  - Healthy (`Gemini 5h > quotaAlertThreshold`): `backgroundColor = undefined` (inherits native Status Bar theme so a displayed `"5h: 94%"` never turns amber when only Claude is low; Claude's low-quota warning appears in the Hover SVG & Sidebar).
  - Warning (`Gemini 5h <= quotaAlertThreshold` and `> 0%`): `new vscode.ThemeColor('statusBarItem.warningBackground')`.
  - Error (`banned`, `is_forbidden`, `validation_blocked`, expired grant, or `Gemini 5h <= 0%`): `new vscode.ThemeColor('statusBarItem.errorBackground')`.
  - Never inject custom hex colors.
- **Discreet Progress:** Use `$(sync~spin) Switching…` (omitting email) in the Status Bar for short background switches/refreshes instead of blocking modals or global progress toasts.
- **Hover Tooltip Contract (`MarkdownString` — Streamlined Option A):**
  - Keep `md.isTrusted = false` (`supportThemeIcons = true`, `supportHtml = true`) to prevent `command:` URI injection; XML-escape all dynamic strings (`email`, `tier`) via `escHtml` inside the script-disabled Base64 SVG image.
  - Anchor calm read-only telemetry in the hover (zero Sidebar toggle duplication): active status dot + email + pastel Plan Tier badge, theme-synced vector SVG `5h`/`7d` progress bars for **Gemini** and **Claude / 3P** with reset timers (re-rendered via `onDidChangeActiveColorTheme` across all 4 VS Code themes), 1-line runtime footer (`Auto-Switch · Clients`), and discreet click hint (`Click status bar to switch account`).
  - **VS Code Hover Policy:** First hover waits for `workbench.hover.delay`; never invent zero-delay timers. In Webviews, avoid native `title="..."` attributes where custom/consistent tooltips exist. Element-anchored hovers (buttons/actions/rich rows) carry a pointer; mouse-anchored simple text hovers carry no pointer.

---

## 3. QuickPick & Command Palette

- **QuickPick Structure (`showAccountQuickPick`):**
  - Use `vscode.window.createQuickPick` (with strict one-shot listener + `qp.dispose()` cleanup) with `title: 'AG Account Switcher'`, clean `placeholder` (`"Select an account to switch (preserves active chat threads)"`), and `$(refresh)` / `$(gear)` title bar buttons.
  - Use **`QuickPickItemKind.Separator`** to separate `Active` (pinned first), `Standby` (sorted highest Gemini `5h`/`7d` first), and `Actions` — never mix accounts and commands in a flat undifferentiated list.
  - Use Codicons cleanly: `$(check)` for active account, `$(warning)`/`$(error)` for low-quota or blocked accounts, `$(account)` for standby accounts, and per-row `$(key)` item button for zero-leak Copy Refresh Token.
  - `description` = Title Case tier + compact telemetry (`Ultra · G 93% / 43% · C 100%`); `detail` = `$(clock) Gemini 5h: ... · 7d: ...` (+ `Active (IDE, Desktop, agy)` when active, omitting internal OAuth channel noise).
  - Multi-step flows (e.g., Channel Picker -> Remote/SSH manual callback `InputBox`): include step progress (`1/2`, `2/2`) in `title` and keep `<= 3` steps (never build a complex wizard in QuickPick).
- **Command Palette (`contributes.commands`):**
  - Use the `"category": "Antigravity"` field on every user-facing command instead of manually prepending `"Antigravity: "` to `title`.
  - Hide item-context-only commands (`switchAccountTarget`, `addAccountChannel`) from `commandPalette` using `"when": "false"`; keep `removeAccount` and `copyAccountToken` visible in Command Palette so invoking them without context opens an interactive account picker.
  - Never use emojis in command titles; never overwrite built-in VS Code keybindings.

---

## 4. Context Menus (`webview/context` & `view/title`)

- **Group Order:** Attach `data-vscode-context='{"webviewSection":"accountCard","accountId":"...","preventDefaultContextMenuItems":true}'` on each account card so right-click opens native VS Code context menus sorted lexicographically:
  1. `1_switch` — related switch variants kept together (`@1` Zero-Interrupt Switch All, `@2` Switch for Specific Client…).
  2. `2_manage` — object management (`@0` Copy Account Refresh Token, `@1` Add Unified 2.40+ / Enterprise OAuth Channel…, `@2` Add Account by Token…).
  3. `3_danger` — destructive actions ALWAYS last (`@1` Remove Account).
- **Parity Rules:**
  - Card actions (`[⇄]` Switch plus `[⋯]` overflow menu containing `Copy Refresh Token` & `Delete Account`) MUST also appear in the card's native context menu.
  - Use `when` (`webviewId == antigravitySwitcher.accountsView && webviewSection == accountCard`) on `menus["webview/context"]` — NEVER `view ==` (VS Code workbench only injects `webviewId` into the `webview/context` overlay).
  - Use **Title Case** for labels, and end with `…` whenever the command opens a picker, dialog, or confirmation.
  - Keep menus concise (`<= 5` groups, `<= 15` items).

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
- **Walkthroughs (Optional Onboarding):**
  - Keep `<= 3–4` steps if added; use theme-aware SVGs (`--vscode-*` variables) and concrete verb buttons per step.
