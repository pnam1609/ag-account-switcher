# In-Place Hub Hot-Reconnect, Active-Cascade Auto-Resume & Async WSL Bridge Reference

Distilled from `microsoft/rust-guidelines` (async/concurrency), `trailofbits/skills/rust-review`, and `core/src/{switcher,targets}/`.

---

## 1. Per-Window Adaptive Hub Switch & Active-Cascade Auto-Resume (`targets/mod.rs`, `switcher/{hub_rpc,cli_server,cascade_resume}.rs`)

1. **Zero-Shell Discovery:** Parse `~/.gemini/antigravity/daemon/hub_*.json` (`pid`, `httpPort`, `httpsPort`, `csrfToken`, `lsVersion`) and `~/.gemini/antigravity-cli/daemon/cli-server.json` (`cli_<port>.json`) and validate PIDs against **one** `sysinfo::System` process refresh (never spawn `powershell`, `ps`, `lsof`, or `netstat`).
2. **Per-Window Adaptive Case 1 (Active) vs Case 2 (Idle) Execution (Manual & `Auto-Switch`):**
   - Partition open IDE project windows (`HubHostKind::IdeWindow`) and `Antigravity Desktop` (`HubHostKind::DesktopApp`) independently by `window_host_pid` (`classify_hub_host_from_entries`, always syncing all clients together) and snapshot `running_cascade_ids` per host while never closing any VS Code, VS Code fork, Antigravity IDE, or Antigravity Desktop window.
   - Write OS Keyring (`Unified` + `Standard` with `aicode_scope_sign_out_attempted_at`) + `~/.gemini/*` credential files (including per-slot `*-unified-session` markers).
   - **Case 2 (Idle Host — `0` running cascades):** Call `GetAuthStatus` RPC in-place (`<= 1.5s` `GetUserStatus` email confirmation) with `0` hub kills and `0` `antigravity.reconnect` calls (promoting only an unresponsive host to Case 1).
   - **Case 1 (Active-Thread Host — `>= 1` running cascade):** Never call `GetAuthStatus` on that host's hub; directly terminate only that host's child `agy --hub` / `language_server` (`WaitForSingleObject`, passing self-restart exit code `42` for `DesktopApp`), re-assert Keyring, guard staggered `CASCADE_RUN_STATUS_RUNNING` checkpoints across both `agyhub_summaries_proto.pb` & `conversation_summaries.db`, and trigger IDE `antigravity.reconnect` only for Case 1 `IdeWindow` hosts (`initiator_reconnect_required` + per-window `.reconnect-peers.json` at `0ms` backoff, excluding `DesktopApp`).

---

## 2. `trait ClientTarget`, Zero-Interrupt Desktop / CLI & Async WSL Boundaries (`targets/`)

- **Offline-Only `state.vscdb` Sync:** Because Electron Main Process (`BaseStorageMain`) caches `state.vscdb` in RAM while an IDE or Desktop app is open, `vscdb_store::sync_offline_onboarding_stores` and `vscdb_store::stage_profile_in_vscdb` run **only** while the target client is closed (`!running` -> `mode: "credentials_only"`).
- **Zero-Interrupt Standalone `Antigravity Desktop` (`classic` `v2.42+`):** When `classic` registers `hub_<port>.json`, `hot_reconnect_hubs_filtered` handles both `Case 2` (`GetAuthStatus` in-place) and `Case 1` (exit-code-`42` `0ms` self-restart + staggered `agyhub_summaries_proto.pb` checkpoints + automatic `/c/<id>` reload) and returns `desktop_outcome` so `DesktopClientAdapter` never double-kills the newly respawned `language_server` (falling back to exit-code-`42` child `language_server` recycling only for legacy pre-hub builds).
- **Zero-Interrupt `agy` CLI `Shared Server` (`cli-server.json`):** Non-destructively ensure `"sharedServer": "auto-start"` in `~/.gemini/antigravity-cli/settings.json` when `sharedServer` is unset (`cliAutoEnableSharedServer`). When `cli-server.json` is live, `cli_server::hot_switch_cli_server` runs `Case 2` (`GetAuthStatus`) when idle or `Case 1` (pre-verifying `exePath`, force-terminating the daemon PID, preserving `RUNNING` checkpoints in `jetbox_summaries_proto.pb` & `conversation_summaries.db`, and spawning `agy server start` so open terminal TUIs auto-reconnect via `tryRediscover`).
- **Never Auto-Launch Stopped Clients:** If `ide`, `classic`, or `agy` is not running, adapters write offline SQLite + Keyring + onboarding files and return `mode: "credentials_only"`.
- **Scoped Process Termination:** Hub Hot-Reconnect, `cli_server`, and legacy `hot_switch` may terminate **only** verified child `agy --hub` / `language_server` / `agy server` processes — never host IDE/Desktop windows or interactive user TUI shells.
- **Fail-Closed Async WSL `/proc` Probe & Unified Sync (`targets/wsl_bridge.rs`):** Ignore IDE-embedded `--hub` / `language_server` daemons (Remote-WSL) and shared-server `agy` CLI sessions (`cli-server.json` alive + `auto-start` / `--server` without `--no-server`) while failing closed on any unmanaged `agy --no-server` CLI session or `WslCliSafety::Unverifiable` probe; pipe `6`-record `WslSyncBundle` over `stdin` to atomically sync Unified (`*-oauth-token-unified` + all 4 `*-unified-session` markers), Standard (`*-oauth-token` + `antigravity-cli/*` + `oauth_creds.json`), and non-clobbering `antigravity-cli/settings.json`.
