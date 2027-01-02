# Troubleshooting, Multi-OS Setup & FAQ

Practical solutions for common setup, credential store, and switching questions across **Windows**, **macOS**, **Linux**, and **Remote-SSH / WSL2**.

---

## 1. Platform Credential Store & Keyring Setup

### macOS: Silent Keychain Synchronization (`Zero Password Prompts`)
- **How it works:** Official Antigravity (`2.40+`) and `agy` CLI (`1.6.5+`) store credentials in your macOS Login Keychain under service `"gemini"` (`antigravity-unified` and `antigravity`). To avoid XARA partition (`apple-tool:` vs. ad-hoc `cdhash:`) password modals across extension updates, `ag-switcher-core` wraps C API probes in `SecKeychainSetUserInteractionAllowed(0)`, clears stale entries silently via `SecItemDelete`, writes `apple-tool:` entries over `/usr/bin/security -i` (`stdin`, zero secrets in `argv`) with `-A`, and falls back seamlessly to `~/.gemini/*-unified` files.
- **If your macOS Login Keychain itself is locked** (e.g., after changing your macOS account password or waking from hibernation): unlock the **login** keychain once inside **Keychain Access.app** so local apps can read/write entries normally.

### Linux Desktop vs. Headless Remote-SSH / Containers (`secret-tool` & Disk-First `0600` Fallback)
- **Disk-First Fault-Tolerant Credential Sync:** On every switch, `ag-switcher-core` commits atomic `0600`-permission credential and unified-session marker files under `~/.gemini/` (`jetski-standalone-oauth-token-unified`, `antigravity-cli/antigravity-oauth-token-unified`, `oauth_creds.json`, `google_accounts.json`) *before* syncing OS Keyring slots. On Linux, if `secret-tool store` fails with any non-zero exit code — including missing D-Bus, locked GNOME Keyring, KDE KWallet, KeePassXC, Wayland portals, or non-English localized stderr — `ag-switcher-core` logs a redacted warning and completes the switch cleanly using the `0600` disk files instead of aborting.
- **Desktop Linux (GNOME / KDE / XFCE):** Install `libsecret-tools` (`sudo apt install libsecret-tools` on Debian/Ubuntu or `sudo dnf install libsecret` on Fedora) if you also want `secret-tool` to mirror credentials into your desktop keyring.
- **Remote-SSH, Dev Containers & GitHub Codespaces Multi-Window Hot-Reconnect:** Inside headless Linux remote hosts (`~/.vscode-server`, `~/.antigravity-server`, `~/.cursor-server`, `~/.windsurf-server`, `~/.vscodium-server`, `/vscode/vscode-server`), `ag-switcher-core` isolates each remote window's Extension Host (`--type=extensionHost` / `bootstrap-fork`) independently from the shared remote multiplexer server (`server-main.js`) and `ptyHost`, enabling per-window `Case 1` / `Case 2` switching and scoped `.reconnect-peers.json` peer hot-reconnect across multiple open remote windows.
- **Clipboard for Copy Refresh Token (`[⋯]` card menu / QuickPick) on Linux:** Uses `wl-copy` on Wayland or `xclip` / `xsel` on X11. Over pure headless SSH without X11/Wayland forwarding, use VS Code's local UI extension host or `Export Account Backup…` instead.

### Windows, WSL2 & `agy` CLI (`Shared Server` & `remote-control`) Zero-Interrupt Setup
- **Concurrent Multi-Distro WSL2 Credential Sync:** When `antigravitySwitcher.syncWsl` is `true` (the default on Windows), every switch fans out a single-pass `stdin` credential bundle concurrently across all already-running WSL2 Linux distributions (excluding `docker-desktop*`, never booting stopped distros), updating `~/.gemini/*` and per-slot `*-unified-session` markers with `0600` permissions and strict Unified/Standard cross-slot nulling.
- **Zero-Interrupt `agy` CLI (`Shared Server` & `agy remote-control` `v1.6.0+`):** When `antigravitySwitcher.cliAutoEnableSharedServer` is `true` (default), **AG Account Switcher** configures `"sharedServer": "auto-start"` in `~/.gemini/antigravity-cli/settings.json` (on Host and running WSL2 distros whenever `sharedServer` is not already set). Any `agy` terminal backed by `agy server` or `agy remote-control start` (`cli-server.json`) switches silently when idle and preserves active turns across restarts (`jetbox_summaries_proto.pb` + `tryRediscover`), automatically respawning `agy remote-control start` when the recycled daemon ran in remote-control mode. You can also set this manually inside `agy` via `/config` -> **`Shared Server` -> `auto-start`**.
- **When Auto-Switch Fails Closed on `agy` CLI:** If you explicitly run `agy --no-server` (or disable `sharedServer` to `"off"`), there is no background daemon to hot-reconnect; proactive **Auto-Switch** detects unmanaged standalone CLI processes on Host and running WSL2 distros (never falsely aborting on `agy remote-control` daemons or admin commands) and **fails closed** so your embedded terminal command is never interrupted. Manual switches (`[⇄]`) always execute immediately on your explicit click.
- **Standalone Sidecar CLI Switching (Terminal / Scripts):** You can also switch directly from any terminal using `ag-switcher-core`:
  ```bash
  ag-switcher-core switch alice@example.com   # switch by exact email or account ID
  ag-switcher-core switch --auto              # auto-select & switch to the healthiest standby account
  ```

---

## 2. Account States, OAuth Sign-In & Switching Behavior

### Remote-SSH / Browser Cannot Reach `127.0.0.1` Callback During OAuth Login
1. Run **`Antigravity: Add Account (Google OAuth)`** (`+` icon in the sidebar header).
2. Complete Google sign-in in your local browser. If your editor runs on a remote machine without port forwarding and the final `http://127.0.0.1:<port>/oauth-callback?code=...&state=...` page shows *"Unable to connect"*, copy the **entire URL** from your browser's address bar and paste it into the VS Code prompt box (or use **`Add Account by Token…`**).

### Account Card Shows `Session expired · Re-authentication required` (`[Verify]`)
- Google returned an `invalid_grant` (`401`) or `VALIDATION_REQUIRED` (`403`) challenge for that account.
- Click **`[Verify]`** on the standby card (or right-click -> **Switch / Re-authenticate**) to complete a fresh OAuth browser handshake; Auto-Switch automatically skips blocked or suspended accounts until re-verified.

### Migrating Accounts Safely Across Machines (`Export Account Backup…` / `Import Account Backup…`)
- Local vault files inside `~/.antigravity-switcher/accounts/*.json` are hardware-bound (`agsv3:` HKDF + AES-256-GCM) and cannot be copied directly between machines.
- To migrate or back up accounts safely across Windows, macOS, Linux, or WSL2/containers, run **`Antigravity: Export Account Backup…`** and choose a passphrase (minimum `8` characters; intentional spaces and Unicode are preserved). The exported JSON (`ag-account-switcher-archive-v3-encrypted`) encrypts all OAuth tokens and profile metadata with **Argon2id** (`64 MiB`, `t=3`, `p=1`) + **AES-256-GCM** (with KDF-header AAD), leaving zero plaintext tokens on disk.
- On the destination machine, run **`Antigravity: Import Account Backup…`** and enter the same passphrase; imported grants are immediately re-sealed to the destination machine's local `agsv3:` key. Legacy `v2` backup archives exported by earlier versions continue to import seamlessly without a passphrase prompt.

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
