# AG Account Switcher — Auto-Switch for Antigravity

Lightweight, **Clean IDE Restart** & **Zero-Interrupt** multi-account switcher, proactive **Auto-Switch**, and **Activity & Cost Explorer** for **VS Code** and **Antigravity IDE** — powered by a lean cross-platform Rust sidecar.

![AG Account Switcher — 2-Tab Minimal Sidebar (Dark & Light Themes)](https://raw.githubusercontent.com/pnam1609/ag-account-switcher/main/docs/images/marketplace-hero-2tab.png)

---

## Why AG Account Switcher?

- **Minimalist 2-Tab Sidebar (`Accounts` & `Activity`)**: Distraction-free UI built exclusively with VS Code semantic & chart tokens (`Dark Modern`, `Light Modern`, `High Contrast Dark`, `High Contrast Light` — Gemini sky blue, Claude warm orange, pastel tier pills, one-click `[🔑]` Copy Refresh Token on Active & Standby cards) and responsive down to `240px`.
- **Glanceable Status Bar & Hover Tooltip**: Compact email-free Status Bar showing the custom app logo and Gemini `5h · 7d` quota (`5h: 94% · 7d: 88%`), with a streamlined read-only hover card displaying active email, tier badge, 4-theme `5h`/`7d` progress bars for **Gemini** and **Claude / 3P**, reset countdowns, and live runtime summary.
- **Clean IDE Restart & Zero-Interrupt Switching**: Toggle **Restart IDE** ON for a coordinated clean close-and-reopen across open IDEs (`VS Code` + `Antigravity IDE` / Desktop) on manual switches (preserving unsaved files, eliminating Welcome modals across all open IDEs, and automatically resuming active chat turns inside each owning IDE), or toggle it OFF for in-place `GetAuthStatus` hub reload without closing editor windows (Antigravity's account-change prompt may appear because VS Code caches `globalState` in RAM while open). Background Auto-Switch checks active chat threads *before* mutating credentials in `safe` mode and never launches stopped desktop apps.
- **Proactive Auto-Switch on Low Quota**: Rotates automatically to your healthiest standby account when remaining `5h` quota drops to or below your threshold (`0–50%`), with pre-mutation active-thread protection (`safe` mode) and fail-closed `agy` CLI safety checks.
- **Activity & Cost Explorer**: Track token consumption, cache hit ratio, daily rhythm charts, model-family breakdown, and estimated spend over `24h`, `7d`, `30d`, or `All`.

![Activity & Cost Explorer Panel](https://raw.githubusercontent.com/pnam1609/ag-account-switcher/main/docs/images/marketplace-activity-explorer.png)

---

## Quick Start

### 1. Capture or Add Your Accounts
- Open the **Antigravity Switcher** icon in the Activity Bar.
- Click **Capture Current Account** to import your already signed-in Antigravity IDE / Desktop / Keyring session into the encrypted local vault (`~/.antigravity-switcher/`), **or** click **`+` Add Account (Google OAuth)** to sign in with additional accounts.
- You can also add credentials by refresh token (`Add Account by Token…`) or restore a portable archive (`Import Account Backup…`).

### 2. Switch in 1 Click or Enable Auto-Switch
- Click the **`⇄`** switch button on any standby account card — or click the Status Bar item (`5h: 94% · 7d: 88%`, hover for full Gemini & Claude progress bars and active account email) to open the native QuickPick switcher.
- Toggle **Auto-Switch** in the Automation Pod to rotate automatically when quota falls to `≤ 5%` (configurable in Settings). In `safe` mode, active chat threads finish cleanly before any hub restart occurs.

### 3. Clean IDE Restart on Switch
- Keep **Restart IDE** toggled ON in the sidebar (click **`ⓘ`** for details) so manual switches cleanly restart open VS Code and Antigravity windows, skipping Welcome prompts, preserving unsaved files, and continuing running AI tasks on the new account. If an active terminal command, task, or debug session would be interrupted, a confirmation dialog lets you choose **Restart Anyway**, **Switch Without Restart**, or **Cancel**.
- Prefer switching in-place without closing your editor window? Toggle **Restart IDE** OFF to reload via Hub RPC instead (running tasks may stop and Antigravity may show a Welcome prompt because VS Code caches `globalState` in memory while open).

---

## Commands

All commands are available from the Command Palette (`Ctrl+Shift+P` / `Cmd+Shift+P`), the View Title toolbar, or right-click account context menus:

| Command ID | Title | Description |
| :--- | :--- | :--- |
| `antigravitySwitcher.openQuickPick` | Antigravity: Switch Account… | Opens the native QuickPick switcher from the Status Bar or Command Palette |
| `antigravitySwitcher.switchAccount` | Antigravity: Switch Account (Zero-Interrupt) | Syncs credentials and applies 3-Tier Zero-Interrupt adoption across running clients |
| `antigravitySwitcher.switchAccountTarget` | Antigravity: Switch for Specific Client… | Switches only a selected client (`ide`, `classic`, or `agy`) |
| `antigravitySwitcher.addAccountOAuth` | Antigravity: Add Account (Google OAuth) | Starts browser OAuth login with Remote/SSH manual callback URL paste support |
| `antigravitySwitcher.addAccountByToken` | Antigravity: Add Account by Token… | Imports an account from a refresh token or credential JSON (transmitted via `stdin`) |
| `antigravitySwitcher.copyAccountToken` | Antigravity: Copy Account Refresh Token | Copies an account's OAuth refresh token directly to the OS clipboard via the Rust core (`stdin`) with zero IPC exposure |
| `antigravitySwitcher.addAccountChannel` | Antigravity: Add Unified 2.40+ / Enterprise OAuth Channel… | Attaches an additional Unified `2.40+` or GCP Enterprise OAuth grant to an account |
| `antigravitySwitcher.captureCurrent` | Antigravity: Capture Current Active Account | Captures currently active local Antigravity credentials into the encrypted vault |
| `antigravitySwitcher.refreshAll` | Antigravity: Refresh Quotas & Status | Refreshes `5h`/`7d` quota windows and active client status |
| `antigravitySwitcher.removeAccount` | Antigravity: Remove Account | Deletes an account from the encrypted vault and suppresses auto-resurrection |
| `antigravitySwitcher.openActivityExplorer` | Antigravity: Open Activity & Cost Explorer | Opens the full-width Activity & Cost Explorer editor tab |
| `antigravitySwitcher.toggleCleanRestart` | Antigravity: Toggle Clean IDE Restart on Switch | Toggles automatic clean close-and-reopen of VS Code / Antigravity on manual switch |
| `antigravitySwitcher.exportBackup` | Antigravity: Export Account Backup… | Exports vault accounts to a backup file |
| `antigravitySwitcher.importBackup` | Antigravity: Import Account Backup… | Restores accounts from a previously exported backup |
| `antigravitySwitcher.openSettings` | Antigravity: Open Switcher Settings | Opens VS Code Settings filtered to `antigravitySwitcher` |

---

## Settings

Configure behavior natively in VS Code Settings (`Settings` → search `antigravitySwitcher`):

| Setting | Default | Description |
| :--- | :--- | :--- |
| `antigravitySwitcher.quotaAlertThreshold` | `5` | Low-quota threshold (`0–50%`) for warning badges, toasts, and Auto-Switch triggers |
| `antigravitySwitcher.autoSwitchEnabled` | `false` | Automatically rotate to the highest-quota healthy account when quota drops to or below threshold |
| `antigravitySwitcher.autoSwitchPool` | `"any"` | Quota pool monitored by Auto-Switch: `"any"` (lowest of Gemini & Claude `5h`), `"gemini"`, or `"claude"` |
| `antigravitySwitcher.threadProtectionMode` | `"safe"` | `"safe"` tries in-place reload first and queues restart while any chat thread is running; `"force"` restarts immediately if in-place reload is unavailable |
| `antigravitySwitcher.pollIntervalSeconds` | `60` | Background quota and hub status refresh interval (`30–3600` seconds) |
| `antigravitySwitcher.syncWsl` | `true` | On Windows, automatically synchronize credentials into running WSL distributions during switch |
| `antigravitySwitcher.autoCaptureOnStartup` | `true` | Automatically capture signed-in local Antigravity credentials into `~/.antigravity-switcher/` on startup |
| `antigravitySwitcher.liveExternalSync` | `true` | Detect and sync account changes performed externally or from another editor window |
| `antigravitySwitcher.cleanRestartOnSwitch` | `true` | Restart open VS Code and Antigravity windows cleanly on manual account switch. Preserves unsaved files, skips Welcome prompts, continues running AI tasks, and confirms before interrupting active terminal commands, tasks, or debug sessions |
| `antigravitySwitcher.modelPricing` | *(preset map)* | Per-1M-token `{ input, output, cache }` rates used for Activity & Cost Explorer estimates |
| `antigravitySwitcher.diagnosticMode` | `false` | Enables redacted diagnostic logs in the **Antigravity Switcher** Output Channel |

---

## Security & Privacy

- **Encrypted Local Vault:** All OAuth tokens are encrypted at rest using **HKDF-SHA256 + AES-256-GCM (with profile-bound AAD)** inside `~/.antigravity-switcher/` (`0600` atomic writes on Unix + cross-process advisory locking).
- **OS Keyring Integration:** Local client credentials use native OS keyrings (Windows Credential Manager, macOS Keychain, Linux `secret-tool`).
- **Zero Secret Leakage:** Raw OAuth tokens are never passed in process `argv`, never emitted in JSON IPC responses, never logged, and never sent to Webviews.
- **Strict Webview Isolation:** Webviews enforce a strict cryptographic `nonce` CSP with zero `'unsafe-inline'`.

---

## License

Released under the **[MIT License](./LICENSE)**. Copyright (c) 2026 **pnam1609** (`AG Account Switcher`) and Contributors.

*Disclaimer: AG Account Switcher is an independent, unofficial open-source extension and is not affiliated with, sponsored, or endorsed by Google.*
