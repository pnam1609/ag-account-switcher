# Antigravity Account Switcher (AG) — Zero-Interrupt Auto-Switch & Quota

**Switch Antigravity accounts mid-conversation without closing windows, killing terminals, or breaking active AI chats.**  
Works across **VS Code, Antigravity IDE, Antigravity Desktop (`AG App`), and `agy` CLI** (Windows + WSL2, macOS, Linux) — with automatic `5h`/`7d` low-quota failover and a built-in token/cost explorer.

*Zero Local API Proxy · Safe Native Local Auth · 100% Open Source (MIT) · Local Encrypted Vault (HKDF + AES-256-GCM) · `0 MB` Idle Sidecar RAM*

![AG Account Switcher — Zero-Interrupt Mid-Chat Switch & Active-Thread Auto-Resume Demo](https://raw.githubusercontent.com/pnam1609/ag-account-switcher/main/docs/images/demo-zero-interrupt-switch.gif)

*Switching accounts mid-task in Antigravity IDE: 0 window closes, live terminal PID untouched, active thread auto-resumes right where it left off.*

---

## What Makes It Different

| Scenario | Typical Account Switchers | AG Account Switcher |
| :--- | :--- | :--- |
| **Switching during an active AI chat** | Aborts/breaks the running thread or forces a reload | **Hot-reconnects in 1–2s and auto-resumes the active turn** |
| **Open editor windows, terminals & debuggers** | Closes or restarts editor windows | **Zero window closes** — terminals, tasks & debug sessions stay untouched |
| **Switching while IDE is idle** | Restarts the extension or language server | **Instant in-place switch (`< 300ms`, 0 restarts)** |
| **Desktop (`AG App`), `agy` CLI & WSL2** | IDE-only or requires manual restarts | **Zero-interrupt sync + auto-resume** across IDE, Desktop, CLI & WSL2 |
| **Stopped apps** | May unexpectedly launch closed apps | **Silent credential update** — stopped apps stay closed |
| **API proxy & Google ToS safety** | Routes traffic through a local reverse proxy / MITM | **Zero Local API Proxy · Safe Native Local Auth** — updates official local client credentials directly |
| **Token storage & backups** | Plaintext JSON or background daemon | **HKDF + AES-256-GCM local vault, Argon2id encrypted portable backups & OS Keyring**, `0 MB` idle Rust core |

---

## Quick Start (3 Steps)

### 1. Connect Your Accounts
- Open the **AG Account Switcher** icon in the Activity Bar (or follow the native **Get Started with AG Account Switcher** walkthrough in VS Code's Welcome editor).
- Click **Add Account (Google OAuth)** to sign in with Google, or click **Capture Current Account** to import your already signed-in Antigravity IDE / Desktop / Keyring session into the encrypted local vault (`~/.antigravity-switcher/`).
- You can also import a refresh token (**Add by Token…**) or restore an encrypted/legacy backup archive (**Import Backup…**).

### 2. Switch in 1 Click or Enable Auto-Switch
- Click **`⇄`** on any standby account card, click the Status Bar item (`5h: 94% · 7d: 88%`) to open QuickPick, or press **`Ctrl+Alt+Shift+A`** (`Cmd+Alt+Shift+A` on macOS) to rotate instantly to your healthiest standby account. Idle editor windows adopt the new account silently in-place (`0` restarts); windows running an active AI task reconnect in `1–2s` and continue the turn automatically without touching your terminals.
- Toggle **Auto-Switch** in the Control Pod to rotate automatically when quota drops to `≤ 5%` (configurable in Settings).

### 3. Keep `agy` CLI Sessions Zero-Interrupt (Automatic)
- By default (`antigravitySwitcher.cliAutoEnableSharedServer: true`), the extension sets `"sharedServer": "auto-start"` in `~/.gemini/antigravity-cli/settings.json` (only when unset) so open `agy` terminal sessions auto-reconnect and resume active turns instead of exiting. *(If an `agy` terminal was already running before installing the extension, start a new `agy` session once for `auto-start` to apply.)*

<details>
<summary>Manual <code>agy</code> CLI setup (optional)</summary>

- **Inside `agy` CLI:** Run `agy` -> type `/config` -> set **`Shared Server`** -> **`auto-start`**.
- **macOS / Linux / WSL2 one-liner:**
  ```bash
  python3 -c 'import json,os; p=os.path.expanduser("~/.gemini/antigravity-cli/settings.json"); os.makedirs(os.path.dirname(p),exist_ok=True); d=json.load(open(p)) if os.path.exists(p) else {}; d["sharedServer"]="auto-start"; json.dump(d,open(p,"w"),indent=2)'
  ```
- **Windows PowerShell one-liner:**
  ```powershell
  $p="$HOME\.gemini\antigravity-cli\settings.json"; New-Item -ItemType Directory -Force (Split-Path $p) | Out-Null; $d=if(Test-Path $p){Get-Content $p -Raw|ConvertFrom-Json -AsHashtable}else{@{}}; $d['sharedServer']='auto-start'; $d|ConvertTo-Json -Depth 10|Set-Content $p -Encoding UTF8
  ```

</details>

---

## Key Features

- **Zero-Interrupt Switching & Active-Chat Auto-Resume (IDE, `AG App` & `agy` CLI)**:
  - **VS Code, Antigravity IDE & Remote-SSH / Dev Containers / Codespaces:** Switches accounts across all open local and remote windows without closing editors or interrupting terminals, tasks, or debug sessions. Idle windows switch silently in-place (`< 300ms`, `0` restarts), while active AI threads hot-reconnect in `1–2s` and continue streaming on the new account.
  - **Antigravity Desktop (`AG App`) & `agy` CLI:** Open Desktop (`v2.42+`) windows and shared-server / `remote-control` `agy` CLI sessions stay open and auto-resume active turns — while stopped apps receive silent credential updates without launching.

  <details>
  <summary>How Zero-Interrupt Switching Works Under the Hood</summary>

  - **Idle instances (`Case 2`):** Switched silently in-place via `GetAuthStatus` (`0` hub kills, `0` extension restarts).
  - **Active-thread IDE windows (`Case 1`):** Recycles only that window's child `agy --hub` daemon, stamps staggered resume checkpoints via `cascade_resume.rs` across `agyhub_summaries_proto.pb` & `conversation_summaries.db`, and triggers `antigravity.reconnect` at `0ms` backoff.
  - **Antigravity Desktop (`AG App` `v2.42+`):** Hot-restarts active child `language_server` instances using self-restart exit code `42` on Windows (`0ms` respawn, `0` crash-counter increments) or graceful `SIGTERM` on macOS/Linux with staggered resume checkpoints so `AG App` continues right inside `/c/<id>`.
  - **`agy` CLI (`Shared Server` & `remote-control`):** Hot-switches `agy server` / `agy remote-control` daemons (`cli-server.json`) with checkpoints across `jetbox_summaries_proto.pb` & `conversation_summaries.db` so open terminal TUIs reconnect and keep streaming.
  </details>

- **Proactive Auto-Switch on Low Quota**: Rotates automatically to your healthiest standby account when remaining `5h` quota drops to or below your threshold (`0–50%`, monitoring `any`, `gemini`, or `claude`). Seamlessly continues active IDE, `AG App`, and shared-server `agy` CLI turns while failing closed on unmanaged standalone `agy --no-server` sessions (with a 60s cooldown).
- **Minimalist 2-Tab Sidebar (`Accounts` & `Activity`)**: Distraction-free UI built exclusively with VS Code semantic & chart tokens (`Dark Modern`, `Light Modern`, `High Contrast Dark`, `High Contrast Light` — Gemini sky blue, Claude warm orange, right-aligned pastel tier pills, optional short **Account Labels** + `6+` standby inline filter, compact `[⋯]` card overflow menus for `Add OAuth Channel` (`Unified 2.40+ · Enterprise`), `Set Label…`, `Copy Refresh Token` & `Delete Account`, and a slim 2-icon header toolbar) responsive down to `240px`.

![AG Account Switcher — 2-Tab Minimal Sidebar (Dark & Light Themes)](https://raw.githubusercontent.com/pnam1609/ag-account-switcher/main/docs/images/marketplace-hero-2tab.png)

- **Pool-Aware Status Bar, Burn-Rate Hover & 1-Keystroke Failover**: Compact email-free Status Bar configurable via `antigravitySwitcher.statusBarPool` (`auto`, `gemini`, `claude`, `both`, or `iconOnly`), automatically surfacing low/depleted Claude when monitoring `"any"`, paired with a 4-theme read-only hover card with **Gemini** & **Claude / 3P** `5h`/`7d` bars, reset timers, and burn-rate exhaustion ETA (`~42m left at current pace`). Rotate instantly with `Ctrl+Alt+Shift+A` (`Cmd+Alt+Shift+A` on macOS) or collect zero-secret bug reports via **`Report Issue (Redacted Diagnostics)…`**.
- **Activity & Cost Explorer**: Track token consumption, cache hit ratio, daily rhythm charts, model-family breakdown, CSV/JSON export, and estimated spend over `24h`, `7d`, `30d`, or `All`.

![Activity & Cost Explorer Panel](https://raw.githubusercontent.com/pnam1609/ag-account-switcher/main/docs/images/marketplace-activity-explorer.png)

---

## Commands

All commands are available from the Command Palette (`Ctrl+Shift+P` / `Cmd+Shift+P`), the View Title toolbar (`+` / `↻` / `⋯`), or each account card's **`[⋯]`** overflow menu:

| Command ID | Title | Description |
| :--- | :--- | :--- |
| `antigravitySwitcher.openQuickPick` | AG Switcher: Switch Account… | Opens the pool-aware native QuickPick switcher from the Status Bar or Command Palette |
| `antigravitySwitcher.switchAccount` | AG Switcher: Switch Account (Zero-Interrupt) | Syncs credentials across all clients (`VS Code / Antigravity IDE`, `Antigravity Desktop`, `agy CLI`, and `WSL`) and reconnects running hubs in-place |
| `antigravitySwitcher.switchNextHealthy` | AG Switcher: Switch to Next Healthy Account | Rotates in 1 keystroke (`Ctrl+Alt+Shift+A` / `Cmd+Alt+Shift+A`) to the healthiest standby account for your monitored quota pool |
| `antigravitySwitcher.setAccountLabel` | AG Switcher: Set Account Label… | Assigns or clears a short display alias (`<= 24` chars) for an account across Sidebar cards and QuickPick |
| `antigravitySwitcher.addAccountOAuth` | AG Switcher: Add Account (Google OAuth) | Starts browser OAuth login with Remote/SSH manual callback URL paste support |
| `antigravitySwitcher.addAccountByToken` | AG Switcher: Add Account by Token… | Imports an account from a refresh token or credential JSON (transmitted via `stdin`) |
| `antigravitySwitcher.copyAccountToken` | AG Switcher: Copy Account Refresh Token | Copies an account's OAuth refresh token directly to the OS clipboard via the Rust core (`stdin`) with zero IPC exposure |
| `antigravitySwitcher.addAccountChannel` | AG Switcher: Add Unified 2.40+ / Enterprise OAuth Channel… | Attaches an additional Unified `2.40+` or GCP Enterprise OAuth grant to an account |
| `antigravitySwitcher.captureCurrent` | AG Switcher: Capture Current Active Account | Captures currently active local Antigravity credentials into the encrypted vault |
| `antigravitySwitcher.refreshAll` | AG Switcher: Refresh Quotas & Status | Refreshes `5h`/`7d` quota windows and active client status |
| `antigravitySwitcher.removeAccount` | AG Switcher: Remove Account | Deletes an account from the encrypted vault and suppresses auto-resurrection |
| `antigravitySwitcher.openActivityExplorer` | AG Switcher: Open Activity & Cost Explorer | Opens the full-width Activity & Cost Explorer editor tab |
| `antigravitySwitcher.exportBackup` | AG Switcher: Export Account Backup… | Exports vault accounts to an Argon2id + AES-256-GCM passphrase-encrypted portable backup file |
| `antigravitySwitcher.importBackup` | AG Switcher: Import Account Backup… | Restores accounts from an encrypted (`v3`) or legacy (`v2`) backup file |
| `antigravitySwitcher.openSettings` | AG Switcher: Open Switcher Settings | Opens VS Code Settings filtered to `antigravitySwitcher` |
| `antigravitySwitcher.copyDiagnostics` | AG Switcher: Copy Redacted Diagnostic Report | Copies a zero-secret, PII-redacted Markdown diagnostic report (versions, anonymized counts, settings, last 40 redacted logs) to the clipboard |
| `antigravitySwitcher.reportIssue` | AG Switcher: Report Issue (Redacted Diagnostics)… | Copies redacted diagnostics and opens VS Code's Issue Reporter (or prefilled GitHub Bug Report URL on custom forks) |

---

## Settings

Configure behavior natively in VS Code Settings (`Settings` → search `antigravitySwitcher`; all settings are application-scoped):

| Setting | Default | Description |
| :--- | :--- | :--- |
| `antigravitySwitcher.quotaAlertThreshold` | `5` | Low-quota threshold (`0–50%`) for warning badges, toasts, and Auto-Switch triggers |
| `antigravitySwitcher.autoSwitchEnabled` | `false` | Automatically rotate to the highest-quota healthy account when quota drops to or below threshold |
| `antigravitySwitcher.autoSwitchPool` | `"any"` | Quota pool monitored by Auto-Switch: `"any"` (lowest of Gemini & Claude `5h`), `"gemini"`, or `"claude"` |
| `antigravitySwitcher.statusBarPool` | `"auto"` | Status Bar quota display format: `"auto"` (tracks `autoSwitchPool` & surfaces low/depleted Claude under `"any"`), `"gemini"`, `"claude"`, `"both"` (`G xx% · C xx%`), or `"iconOnly"` |
| `antigravitySwitcher.accountLabels` | `{}` | Optional short account aliases (`<= 24` chars) keyed by lowercase email address for Sidebar cards and QuickPick |
| `antigravitySwitcher.pollIntervalSeconds` | `60` | Background quota and hub status refresh interval (`30–3600` seconds) |
| `antigravitySwitcher.syncWsl` | `true` | On Windows, automatically synchronize credentials into running WSL distributions during switch |
| `antigravitySwitcher.cliAutoEnableSharedServer` | `true` | Automatically configure `"sharedServer": "auto-start"` in `~/.gemini/antigravity-cli/settings.json` (only when unset) so open `agy` CLI terminal sessions switch and auto-resume active turns with zero interruption |
| `antigravitySwitcher.autoCaptureOnStartup` | `true` | Automatically capture signed-in local Antigravity credentials into `~/.antigravity-switcher/` on startup |
| `antigravitySwitcher.liveExternalSync` | `true` | Detect and sync account changes performed externally or from another editor window |
| `antigravitySwitcher.modelPricing` | *(preset map)* | Per-1M-token `{ input, output, cache, cacheWrite?, reasoning? }` rates used for Activity & Cost Explorer estimates |
| `antigravitySwitcher.diagnosticMode` | `false` | Enables redacted diagnostic logs in the **AG Account Switcher** Output Channel |

---

## Security & Privacy

- **Zero Local API Proxy · Safe Native Local Auth:** Updates official local client credential stores directly — never intercepts or proxies API traffic.
- **Encrypted Local Vault & Portable Backups:** All OAuth tokens are encrypted at rest using **HKDF-SHA256 + AES-256-GCM (with profile-bound AAD)** inside `~/.antigravity-switcher/` (`0600` atomic writes on Unix + cross-process advisory locking + unique per-vault `.machine-seed` in containers/VMs), and `Export Account Backup…` protects cross-machine backup files with **Argon2id + AES-256-GCM** passphrase encryption (zero plaintext tokens on disk).
- **OS Keyring Integration:** Local client credentials use native OS keyrings (Windows Credential Manager, macOS Keychain, Linux `secret-tool`).
- **Zero Secret Leakage:** Raw OAuth tokens are never passed in process `argv`, never emitted in JSON IPC responses, never logged, and never sent to Webviews.
- **Strict Webview Isolation:** Webviews enforce a strict cryptographic `nonce` CSP with zero `'unsafe-inline'`.

---

## Feedback & Community

Enjoying zero-interrupt switching? Support the project with a [GitHub Star](https://github.com/pnam1609/ag-account-switcher), or leave a review on the [VS Code Marketplace](https://marketplace.visualstudio.com/items?itemName=pnam1609.ag-account-switcher&ssr=false#review-details) or [Open VSX Registry](https://open-vsx.org/extension/pnam1609/ag-account-switcher/reviews).  
Questions, workflow tips, or feature ideas? Join [GitHub Discussions](https://github.com/pnam1609/ag-account-switcher/discussions).

---

## License

Released under the **[MIT License](./LICENSE)**. Copyright (c) 2026 **pnam1609** (`AG Account Switcher`) and Contributors.

*Disclaimer: AG Account Switcher is an independent, unofficial open-source extension and is not affiliated with, sponsored, or endorsed by Google.*
