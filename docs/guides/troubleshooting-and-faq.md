# Troubleshooting, Multi-OS Setup & FAQ

Practical solutions for common setup, credential store, and switching questions across **Windows**, **macOS**, **Linux**, and **Remote-SSH / WSL2**.

---

## 1. Platform Credential Store & Keyring Setup

### macOS: Silent Keychain Synchronization (`Zero Password Prompts`)
- **How it works:** Official Antigravity (`2.40+`) and `agy` CLI (`1.6.5+`) store credentials in your macOS Login Keychain under service `"gemini"` (`antigravity-unified` and `antigravity`). To avoid XARA partition (`apple-tool:` vs. ad-hoc `cdhash:`) password modals across extension updates, `ag-switcher-core` wraps C API probes in `SecKeychainSetUserInteractionAllowed(0)`, clears stale entries silently via `SecItemDelete`, writes `apple-tool:` entries over `/usr/bin/security -i` (`stdin`, zero secrets in `argv`) with `-A`, and falls back seamlessly to `~/.gemini/*-unified` files.
- **If your macOS Login Keychain itself is locked** (e.g., after changing your macOS account password or waking from hibernation): unlock the **login** keychain once inside **Keychain Access.app** so local apps can read/write entries normally.

### Linux Desktop vs. Headless Remote-SSH / Containers (`secret-tool` & `0600` File Fallback)
- **Desktop Linux (GNOME / KDE / XFCE):** `ag-switcher-core` uses `secret-tool` (`libsecret`) over `stdin` when a live D-Bus Secret Service session (`DBUS_SESSION_BUS_ADDRESS`) is unlocked. Install `libsecret-tools` (`sudo apt install libsecret-tools` on Debian/Ubuntu or `sudo dnf install libsecret` on Fedora) if your desktop keyring CLI is missing.
- **Headless Linux / Remote-SSH / Docker:** When no D-Bus Secret Service or GUI keyring is present, `ag-switcher-core` **automatically falls back** to atomic `0600`-permission credential files under `~/.gemini/` (`jetski-standalone-oauth-token-unified`, `antigravity-cli/antigravity-oauth-token-unified`, `oauth_creds.json`, `google_accounts.json`) — no desktop keyring daemon is required.
- **Clipboard for Copy Refresh Token (`[⋯]` card menu / QuickPick) on Linux:** Uses `wl-copy` on Wayland or `xclip` / `xsel` on X11. Over pure headless SSH without X11/Wayland forwarding, use VS Code's local UI extension host or `Export Account Backup…` instead.

### Windows, WSL2 & `agy` CLI Zero-Interrupt Setup (`syncWsl` & `cliAutoEnableSharedServer`)
- **Automatic WSL2 Credential Sync:** When `antigravitySwitcher.syncWsl` is `true` (the default on Windows), every switch pipes a single-pass `stdin` credential bundle into all running WSL2 Linux distributions (excluding `docker-desktop*`), updating `~/.gemini/*` and per-slot `*-unified-session` markers with `0600` permissions and strict Unified/Standard cross-slot nulling.
- **Zero-Interrupt `agy` CLI (`Shared Server` Mode):** When `antigravitySwitcher.cliAutoEnableSharedServer` is `true` (default), **AG Account Switcher** configures `"sharedServer": "auto-start"` in `~/.gemini/antigravity-cli/settings.json` (on Host and running WSL2 distros whenever `sharedServer` is not already set). Any `agy` terminal opened with `auto-start` active runs against `agy server` (`cli-server.json`), allowing switches and **Auto-Switch** to preserve your terminal screen and resume in-progress CLI turns automatically (`jetbox_summaries_proto.pb` + `tryRediscover`). You can also set this manually inside `agy` via `/config` -> **`Shared Server` -> `auto-start`**.
- **When Auto-Switch Fails Closed on `agy` CLI:** If you explicitly run `agy --no-server` (or disable `sharedServer` to `"off"`), there is no background daemon to hot-reconnect; proactive **Auto-Switch** detects unmanaged standalone CLI processes on Host/WSL `/proc` and **fails closed** so your embedded terminal command is never interrupted. Manual switches (`[⇄]`) always execute immediately on your explicit click.

---

## 2. Account States, OAuth Sign-In & Switching Behavior

### Remote-SSH / Browser Cannot Reach `127.0.0.1` Callback During OAuth Login
1. Run **`Antigravity: Add Account (Google OAuth)`** (`+` icon in the sidebar header).
2. Complete Google sign-in in your local browser. If your editor runs on a remote machine without port forwarding and the final `http://127.0.0.1:<port>/oauth-callback?code=...&state=...` page shows *"Unable to connect"*, copy the **entire URL** from your browser's address bar and paste it into the VS Code prompt box (or use **`Add Account by Token…`**).

### Account Card Shows `Session expired · Re-authentication required` (`[Verify]`)
- Google returned an `invalid_grant` (`401`) or `VALIDATION_REQUIRED` (`403`) challenge for that account.
- Click **`[Verify]`** on the standby card (or right-click -> **Switch / Re-authenticate**) to complete a fresh OAuth browser handshake; Auto-Switch automatically skips blocked or suspended accounts until re-verified.

### Why Do Idle Windows Switch Without `"Reconnecting..."` While Active AI Windows Briefly Reconnect?
**AG Account Switcher** evaluates every open VS Code / Antigravity IDE window independently (**Per-Window Adaptive Switch**):
- **Idle Window (`Case 2` — no AI turn running):** Calls `GetAuthStatus` directly on that window's live `agy --hub` (`< 300ms`, `0` hub kills, `0` extension restarts). Your editor and terminals remain untouched; clicking back into the idle chat pane later displays the newly active account cleanly.
- **Active-Thread Window (`Case 1` — AI turn actively streaming):** Recycles only that window's child `agy --hub` subprocess, stamps `RUNNING` resume checkpoints across local trajectory summaries, and triggers `antigravity.reconnect` at `0ms` backoff so your active conversation (`/c/<id>`) resumes automatically on the new account within `1–2s` without closing your window or integrated terminals.

---

## 3. Collecting Safe Redacted Diagnostics for Bug Reports

Never share raw files from `~/.antigravity-switcher/`, `~/.gemini/`, or `state.vscdb`.

### Recommended: 1-Click Redacted Diagnostic Report
1. Open the Command Palette (`Ctrl+Shift+P` / `Cmd+Shift+P`) and run:
   - **`Antigravity: Report Issue (Redacted Diagnostics)…`** — copies a redacted Markdown diagnostic bundle to your clipboard and opens VS Code's Issue Reporter prefilled (or falls back to the prefilled GitHub Bug Report form on custom forks), **or**
   - **`Antigravity: Copy Redacted Diagnostic Report`** — copies the redacted Markdown report straight to your clipboard.
   - *(Tip: Whenever a switch or command error notification appears, click **`Copy Diagnostics`** directly on the error toast!)*
2. The generated report automatically scrubs all email addresses (`[EMAIL]`), OS home directory paths (`~`), workspace directories (`[WORKSPACE]`), `csrf_token`s, and OAuth/JWT/API tokens — sharing only OS/arch, editor/extension/core versions, remote type, anonymized account/hub counts, active switcher settings, and the last 40 redacted log lines.

### Optional: Verbose `diagnosticMode` & Local Doctor Script
If a maintainer asks for deeper step-by-step traces:
1. Open VS Code Settings and enable **`antigravitySwitcher.diagnosticMode`**.
2. Open the **Output** panel (`Ctrl+Shift+U` / `Cmd+Shift+U`) and select **AG Account Switcher** from the dropdown.
3. Reproduce the issue and run **`Antigravity: Copy Redacted Diagnostic Report`** (or copy the relevant redacted log lines).
4. Optional CLI health check:
   ```bash
   node scripts/qa-manual-doctor.mjs
   ```
