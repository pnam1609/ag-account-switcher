# SFDPOT Heuristics & 6 Ad-Hoc Chaos Tours for AG Account Switcher

Distilled from Rapid Software Testing (`SFDPOT` / `FEW HICCUPPS`) and tailored to `ag-account-switcher`'s Hybrid Extension Host + Rust Sidecar architecture.

---

## 1. Domain-Specific SFDPOT Interrogation Checklist

Use these questions to uncover non-obvious edge cases for any feature under test:

| Axis | Questions Every Test Matrix Must Answer |
| :--- | :--- |
| **S — Structure** | Does the change cross `Webview <-> Extension Host <-> CoreClient (execFile/stdin) <-> ag-switcher-core <-> Vault / Keyring / SQLite / Hub RPC / WSL`? What happens if one boundary returns malformed JSON, exits non-zero, or hangs? |
| **F — Function** | Does the command work from ALL entry points (`Command Palette`, `QuickPick`, `StatusBar` click, `view/title` toolbar, `webview/context` right-click, `Accounts` tab button, background `Auto-Switch` timer)? Are all 6 Core Switcher Invariants preserved? |
| **D — Data** | What happens with `0` items, `1` item, `30+` duplicate-email items, `150+` char emails/paths, multi-byte UTF-8 (`🔥 開発 / فريق`) at truncation offsets, `<img src=x onerror=...>` in emails/conversation titles, missing optional fields (`quota: null`, `reset_time: ""`), and mixed OAuth tracks (`standard` + `unified` + `gcp`)? |
| **P — Platform** | How does behavior differ on **Windows** (`CredWriteW`, mandatory file locks, `\r\n`, spaces/Unicode in `%USERPROFILE%`, `CREATE_NO_WINDOW`, WSL2), **Linux** (`secret-tool` vs headless SSH `0600` `~/.gemini/*` files, case-sensitive paths, `wl-copy`/`xclip`, AppArmor), and **macOS** (`security-framework` `go-keyring-base64:`, `.app` Helper PIDs, `pbcopy`, `+x` bit)? |
| **O — Operations** | What if the user clicks Switch 5 times in 400ms? Switches while an AI chat turn is actively streaming vs while 3 windows sit idle? Runs `agy` CLI in a terminal while Auto-Switch triggers? Switches only `--targets classic` while IDE stays on Account A? |
| **T — Time** | What if an access token expires 500ms before switch? Two editor windows write `.vault.lock` concurrently? `Case 2` `GetAuthStatus` takes `1.8s` (> `1.5s` budget)? Auto-Switch fires twice inside the `60s` cooldown? System clock is 10 minutes behind Google's `reset_time`? |

---

## 2. The 6 Project-Specific Ad-Hoc & Chaos Tours

Select at least 2–3 scenarios from every applicable tour whenever building a test plan:

### Tour 1 — Interrupt, Timeout & Partial-Failure Tour
- **T1.1 Sidecar Hang / Kill:** Child `ag-switcher-core` stalls past `CoreClient` timeout or terminates via signal mid-command -> Extension Host releases `inFlightSwitch` lock in `finally`, resets Status Bar spinner, logs redacted diagnostic, and stays operable on next click.
- **T1.2 Abandoned OAuth Login:** User starts `oauth-login`, receives NDJSON `auth_url`, then cancels the VS Code progress notification or pastes a malformed/wrong-`state` callback URL over `stdin` -> Loopback `127.0.0.1:<port>` listener closes immediately with zero leaked sockets.
- **T1.3 Upstream CloudCode Partial Outage:** Vault holds 5 accounts; Account 1 returns `401 Unauthorized` (revoked grant -> `validation_blocked = true`), Account 2 returns `403 Forbidden` (`is_forbidden = true`), Account 3 returns `429 Too Many Requests`, Account 4 times out, Account 5 returns `200 OK` (or needs fallback from `retrieveUserQuotaSummary` to `fetchAvailableModels`) -> Batch `quota` completes gracefully without aborting healthy accounts.

### Tour 2 — Corrupt State & Cryptographic Sabotage Tour
- **T2.1 Corrupt Manifest / Half-Written Profile:** `index.json` is `0` bytes, truncated JSON, or references a deleted `profiles/<id>.json` (or an orphan `profiles/<id>.json` exists on disk not listed in `index.json`) -> Vault reconciles safely without panicking (`unwrap()` forbidden).
- **T2.2 Cross-Profile AAD Tampering:** Copy `agsv3:...` ciphertext from `profile_A.json` into `profile_B.json` -> AES-256-GCM AAD verification (`profile.id` mismatch) rejects decryption cleanly without leaking partial plaintext.
- **T2.3 Vault Lock Contention:** Process A holds `.vault.lock` actively (`< 15s` age) while Process B times out at `3s` -> Process B fails closed with a lock-timeout error and NEVER deletes Process A's active `.vault.lock`; conversely, a crashed process's `>= 15s` stale `.vault.lock` is recovered cleanly.
- **T2.4 Locked or Corrupt Offline `state.vscdb`:** Target client is stopped (`!running`), and `state.vscdb` is either held under an `EXCLUSIVE` lock by another process past `busy_timeout(2000ms)` (`SQLITE_BUSY`) or has a corrupt header -> `.vscdb.backup` remains intact, transaction aborts cleanly, and live running clients' `state.vscdb` files are NEVER opened for write (`mtime` unchanged).
- **T2.5 Secret-Laced Error Strings:** Force errors containing `ya29.a0AfH6...`, `1//0g7x...`, `eyJhbGci...`, `Bearer secret`, or `AIzaSy...` -> `stdout` JSON `error.message`, `stderr`, `OutputChannel`, and Webview error banner contain zero raw tokens.

### Tour 3 — Multi-Window & Polymorphic Client Concurrency Tour
- **T3.1 Mixed `Case 1` + `Case 2` Same-Root Electron Windows:** Two open project windows share one top-level Electron `root_pid`: Window A has `running_cascade_ids = ["conv-1"]` (`Case 1`), Window B has `running_cascade_ids = []` (`Case 2`). Verify Window B adopts the new email via `GetAuthStatus` in-place (`0` hub kills, excluded from `.reconnect-peers.json`), while Window A never receives `GetAuthStatus`, recycles only Window A's child `agy --hub`, guards `RUNNING` resume checkpoints in `.pb` & `conversation_summaries.db`, and triggers `antigravity.reconnect`.
- **T3.2 Unresponsive `Case 2` Promotion:** Window B is idle (`0` running cascades), but its `agy --hub` fails to adopt the new email within `1.5s` (or refuses connection) -> Only Window B promotes to `Case 1` child-hub recycle without disturbing already-adopted Window C.
- **T3.3 Stopped vs Running Desktop (`classic` `AG App`):** When `Antigravity Desktop` is stopped, switch returns `mode: "credentials_only"`, writes `.vscdb.backup` + `state.vscdb` + `app_storage.json`, and NEVER launches `Antigravity.exe`. When running (`v2.42+`), idle `AG App` adopts Account B via `GetAuthStatus` (`Case 2`, `0` kills), while active-thread `AG App` terminates child `language_server` with self-restart exit code `42` (`0ms` respawn, `0` crash-counter increments), coordinates staggered `agyhub_summaries_proto.pb` & `conversation_summaries.db` checkpoints, skips `DesktopClientAdapter` double-kills, and NEVER mutates `state.vscdb` in RAM.
- **T3.4 Managed `Shared Server` vs Unmanaged `--no-server` `agy` CLI Guard:** When `cli-server.json` is live and `agy` runs in `Shared Server` mode (`"sharedServer": "auto-start"`), both manual switch and `--auto` switch preserve terminal TUI sessions (`Case 2` `GetAuthStatus` when idle; `Case 1` `jetbox_summaries_proto.pb` + `agy server start` when active). When an unmanaged `agy --no-server` session runs on host or WSL (or WSL `/proc` returns `Unverifiable`), `--auto` switch aborts fail-closed.

### Tour 4 — Account Lifecycle, Slot Isolation & Anti-Resurrection Tour
- **T4.1 Cross-Slot Nulling (`Unified 2.40+` <-> `Standard`):** Switch from a `unified`-only account (`884354919052`) to a `standard`-only account (`1071006060591`) -> `gemini:antigravity-unified` receives `{"token": null, "aicode_scope_sign_out_attempted_at": ...}` and all 4 `~/.gemini/*-unified-session` markers are deleted across Host + WSL; reverse switch (`standard` -> `unified`) nulls `gemini:antigravity` and deletes `~/.gemini/oauth_creds.json` across Host + WSL.
- **T4.2 Tombstone Anti-Resurrection:** Remove active Account A -> `tombstone_digests` records its 16-hex SHA-256 fingerprint -> immediate `capture --auto` or in-flight `quota` completion MUST NOT resurrect Account A.
- **T4.3 Personal Domain `is_gcp_tos` Guard:** Encode Protobuf state for `@gmail.com` / `@outlook.com` / `@icloud.com` even if input flag claims `is_gcp_tos = true` -> Codec forces `is_gcp_tos = false` so consumer accounts never get stuck in GCP Enterprise onboarding loops.

### Tour 5 — Hostile Cross-OS Environment Tour
- **T5.1 Windows Path & Lock Edge Cases:** Vault or backup path under `%USERPROFILE%` containing spaces and non-ASCII Unicode (`C:\Users\Nguyễn Văn A\AppData\...`), CRLF `\r\n` config files, and zero console window flashes (`windowsHide: true` / `CREATE_NO_WINDOW`).
- **T5.2 Linux Desktop vs Headless SSH:** Test both `libsecret` (`secret-tool` over `stdin`) AND headless SSH/container where `secret-tool`, `DBUS_SESSION_BUS_ADDRESS`, `wl-copy`, and `xclip` are absent -> Vault & `~/.gemini/*` fallback writes succeed with strict `0600` permissions, while `copy-token` reports a clean actionable clipboard error without leaking the token in the error text.
- **T5.3 macOS Keychain & App Bundle Layout:** Verify `go-keyring-base64:` prefix roundtrip in `keyring_store.rs`, `.app/Contents/MacOS/` parent-child PID grouping in `runtime_probe.rs`, `pbcopy` stdin piping, and `0755` executable bit on `extension/bin/ag-switcher-core`.

### Tour 6 — UI Extreme Density, Resize & Accessibility Storm Tour
- **T6.1 `240px <-> 600px` Resize + 4-Theme Matrix:** Resize `240px -> 600px -> 240px` while toggling `Dark -> Light -> HC Dark -> HC Light` -> Zero horizontal overflow (`scrollWidth <= clientWidth`), `.claude-compact-fold` engages at `<= 260px`, zero `box-shadow` in HC, `:focus-visible` beats `:hover`.
- **T6.2 State Preservation Under 10x Rapid Refresh:** Expand a standby account's `<details>` disclosure, open an Auto-Switch chip dropdown, focus a button via keyboard `Tab`, and push 10 consecutive `snapshot` messages -> Focus bookmark and expanded card state survive with zero console errors or duplicate event listeners.
