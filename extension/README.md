# AG Account Switcher — Auto-Switch for Antigravity

Lightweight **Zero-Interrupt** multi-account switcher, proactive **Auto-Switch**, and **Activity & Cost Explorer** for **VS Code** and **Antigravity IDE** — powered by a lean cross-platform Rust sidecar.

![AG Account Switcher — 2-Tab Minimal Sidebar (Dark & Light Themes)](https://raw.githubusercontent.com/pnam1609/ag-account-switcher/main/docs/images/marketplace-hero-2tab.png)

---

## Why AG Account Switcher?

- **Minimalist 2-Tab Sidebar (`Accounts` & `Activity`)**: Distraction-free UI built exclusively with VS Code semantic & chart tokens (`Dark Modern`, `Light Modern`, `High Contrast Dark`, `High Contrast Light` — Gemini sky blue, Claude warm orange, right-aligned pastel tier pills, and compact `[⋯]` card overflow menus for `Copy Refresh Token` & `Delete Account`) and responsive down to `240px`.
- **Glanceable Status Bar & Hover Tooltip**: Compact email-free Status Bar showing the custom app logo and Gemini `5h · 7d` quota (`5h: 94% · 7d: 88%`), with a streamlined read-only hover card displaying active email, tier badge, 4-theme `5h`/`7d` progress bars for **Gemini** and **Claude / 3P**, reset countdowns, and live runtime summary.
- **Per-Window Adaptive Switch & Active-Chat Auto-Resume (IDE, `AG App` & `agy` CLI)**: Switches accounts across open `VS Code`, VS Code forks, `Antigravity IDE`, standalone `Antigravity Desktop` (`AG App` `v2.42+`), and `agy` CLI (`Shared Server` mode) without closing windows or interrupting terminals, tasks, or debug sessions. Idle instances (**Case 2**) switch silently in-place via `GetAuthStatus` (`< 300ms`, `0` restarts), while active-thread instances (**Case 1**) hot-reconnect their child Hub / `language_server` (exit code `42` `0ms` respawn on `AG App`) / `agy server` daemon in `1–2s` and automatically resume in-progress AI turns across all open windows and terminals — while stopped apps stay closed.
- **Proactive Auto-Switch on Low Quota**: Rotates automatically to your healthiest standby account when remaining `5h` quota drops to or below your threshold (`0–50%`), seamlessly continuing active IDE, `AG App`, and shared-server `agy` CLI turns while failing closed on unmanaged standalone `agy --no-server` sessions.
- **Activity & Cost Explorer**: Track token consumption, cache hit ratio, daily rhythm charts, model-family breakdown, and estimated spend over `24h`, `7d`, `30d`, or `All`.

![Activity & Cost Explorer Panel](https://raw.githubusercontent.com/pnam1609/ag-account-switcher/main/docs/images/marketplace-activity-explorer.png)

---

## Quick Start

### 1. Capture or Add Your Accounts
- Open the **Antigravity Switcher** icon in the Activity Bar.
- Click **Capture Current Account** to import your already signed-in Antigravity IDE / Desktop / Keyring session into the encrypted local vault (`~/.antigravity-switcher/`), **or** click **`+` Add Account (Google OAuth)** to sign in with additional accounts.
- You can also add credentials by refresh token (`Add Account by Token…`) or restore a portable archive (`Import Account Backup…`).

### 2. Switch in 1 Click or Enable Auto-Switch
- Click the **`⇄`** switch button on any standby account card — or click the Status Bar item (`5h: 94% · 7d: 88%`, hover for full Gemini & Claude progress bars and active account email) to open the native QuickPick switcher. Idle editor windows adopt the new account silently in-place (`0` extension restarts), while windows running an active AI task reconnect in `1–2s` and continue the chat turn automatically without touching your open terminals.
- Toggle **Auto-Switch** in the Automation Pod to rotate automatically when quota falls to `≤ 5%` (configurable in Settings), switching idle windows silently in-place and automatically resuming any active AI chat turns on the new account.

### 3. Zero-Interrupt `agy` CLI Terminal Sessions (`Shared Server` Mode)
- Out of the box (`antigravitySwitcher.cliAutoEnableSharedServer: true`), the extension configures `"sharedServer": "auto-start"` in `~/.gemini/antigravity-cli/settings.json` (only when `sharedServer` is not already set) so open `agy` terminal sessions attach to `agy server`, auto-reconnect on switch, and resume in-progress CLI turns without exiting to your shell prompt. *(If an `agy` terminal was already running before installing the extension, start a new `agy` session once for `auto-start` to apply.)*
- To configure or toggle manually at any time:
  - **Inside `agy` CLI:** Run `agy` -> type `/config` -> set **`Shared Server`** -> **`auto-start`**.
  - **macOS / Linux / WSL2 one-liner:**
    ```bash
    python3 -c 'import json,os; p=os.path.expanduser("~/.gemini/antigravity-cli/settings.json"); os.makedirs(os.path.dirname(p),exist_ok=True); d=json.load(open(p)) if os.path.exists(p) else {}; d["sharedServer"]="auto-start"; json.dump(d,open(p,"w"),indent=2)'
    ```
  - **Windows PowerShell one-liner:**
    ```powershell
    $p="$HOME\.gemini\antigravity-cli\settings.json"; New-Item -ItemType Directory -Force (Split-Path $p) | Out-Null; $d=if(Test-Path $p){Get-Content $p -Raw|ConvertFrom-Json -AsHashtable}else{@{}}; $d['sharedServer']='auto-start'; $d|ConvertTo-Json -Depth 10|Set-Content $p -Encoding UTF8
    ```

---

## Commands

All commands are available from the Command Palette (`Ctrl+Shift+P` / `Cmd+Shift+P`), the View Title toolbar, or right-click account context menus:

| Command ID | Title | Description |
| :--- | :--- | :--- |
| `antigravitySwitcher.openQuickPick` | Antigravity: Switch Account… | Opens the native QuickPick switcher from the Status Bar or Command Palette |
| `antigravitySwitcher.switchAccount` | Antigravity: Switch Account (Zero-Interrupt) | Syncs credentials and reconnects running Antigravity hubs in-place while preserving open threads and active AI tasks |
| `antigravitySwitcher.switchAccountTarget` | Antigravity: Switch for Specific Client… | Switches only a selected client (`ide`, `classic`, or `agy`) |
| `antigravitySwitcher.addAccountOAuth` | Antigravity: Add Account (Google OAuth) | Starts browser OAuth login with Remote/SSH manual callback URL paste support |
| `antigravitySwitcher.addAccountByToken` | Antigravity: Add Account by Token… | Imports an account from a refresh token or credential JSON (transmitted via `stdin`) |
| `antigravitySwitcher.copyAccountToken` | Antigravity: Copy Account Refresh Token | Copies an account's OAuth refresh token directly to the OS clipboard via the Rust core (`stdin`) with zero IPC exposure |
| `antigravitySwitcher.addAccountChannel` | Antigravity: Add Unified 2.40+ / Enterprise OAuth Channel… | Attaches an additional Unified `2.40+` or GCP Enterprise OAuth grant to an account |
| `antigravitySwitcher.captureCurrent` | Antigravity: Capture Current Active Account | Captures currently active local Antigravity credentials into the encrypted vault |
| `antigravitySwitcher.refreshAll` | Antigravity: Refresh Quotas & Status | Refreshes `5h`/`7d` quota windows and active client status |
| `antigravitySwitcher.removeAccount` | Antigravity: Remove Account | Deletes an account from the encrypted vault and suppresses auto-resurrection |
| `antigravitySwitcher.openActivityExplorer` | Antigravity: Open Activity & Cost Explorer | Opens the full-width Activity & Cost Explorer editor tab |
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
| `antigravitySwitcher.pollIntervalSeconds` | `60` | Background quota and hub status refresh interval (`30–3600` seconds) |
| `antigravitySwitcher.syncWsl` | `true` | On Windows, automatically synchronize credentials into running WSL distributions during switch |
| `antigravitySwitcher.cliAutoEnableSharedServer` | `true` | Automatically configure `"sharedServer": "auto-start"` in `~/.gemini/antigravity-cli/settings.json` (only when unset) so open `agy` CLI terminal sessions switch and auto-resume active turns with zero interruption |
| `antigravitySwitcher.autoCaptureOnStartup` | `true` | Automatically capture signed-in local Antigravity credentials into `~/.antigravity-switcher/` on startup |
| `antigravitySwitcher.liveExternalSync` | `true` | Detect and sync account changes performed externally or from another editor window |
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
