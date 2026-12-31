# In-Place Hub Hot-Reconnect, Active-Cascade Auto-Resume & Async WSL Bridge Reference

Distilled from `microsoft/rust-guidelines` (async/concurrency), `trailofbits/skills/rust-review`, and `core/src/{switcher,targets}/`.

---

## 1. Pre-Mutation `Safe` Guard & In-Place Hub Hot-Reconnect (`targets/mod.rs`, `switcher/hub_rpc.rs`, `switcher/cascade_resume.rs`)

1. **Zero-Shell Discovery:** Parse `~/.gemini/antigravity/daemon/hub_*.json` (`pid`, `httpPort`, `httpsPort`, `csrfToken`, `lsVersion`) and validate PIDs against **one** `sysinfo::System` process refresh (never spawn `powershell`, `ps`, `lsof`, or `netstat`).
2. **Pre-Mutation `Safe` Guard (`probe_pending_hubs_for_running_cascades`):** In `SwitchStrategy::Safe` (`Auto-Switch` with `threadProtectionMode = "safe"`), query `GetAllCascadeTrajectories` *before* writing OS Keyring or `~/.gemini/*`. If any cascade reports `CASCADE_RUN_STATUS_RUNNING` (or if probing fails), immediately return `deferred = true` with `RunningCascadeInfo` and `0` credential mutations so active streaming turns never hit mid-turn auth swaps.
3. **Per-Window Adaptive Case 1 (Active) vs Case 2 (Idle) Execution (Manual / `Force` / Idle `Auto-Switch`):**
   - Partition open IDE project windows independently by `window_host_pid` (`resolve_ide_window_host_from_entries`) and snapshot `running_cascade_ids` per window while never closing any VS Code, VS Code fork, Antigravity IDE, or Antigravity Desktop window.
   - Write OS Keyring (`Unified` + `Standard` with `aicode_scope_sign_out_attempted_at`) + `~/.gemini/*` credential files.
   - **Case 2 (Idle Window — `0` running cascades):** Call `GetAuthStatus` RPC in-place (`<= 1.5s` `GetUserStatus` email confirmation) with `0` hub kills and `0` `antigravity.reconnect` calls (promoting only an unresponsive window to Case 1).
   - **Case 1 (Active-Thread Window — `>= 1` running cascade):** Never call `GetAuthStatus` on that window's hub; directly terminate only that window's child `agy --hub` (`WaitForSingleObject`), re-assert Keyring, stamp staggered `CASCADE_RUN_STATUS_RUNNING` checkpoints in `agyhub_summaries_proto.pb` & `conversation_summaries.db`, and reconnect only Case 1 windows (`initiator_reconnect_required` + per-window `.reconnect-peers.json` at `0ms` backoff).

---

## 2. `trait ClientTarget`, Non-Closing Desktop Hot-Switch & Async WSL Boundaries (`targets/`)

- **Offline-Only `state.vscdb` Sync:** Because Electron Main Process (`BaseStorageMain`) caches `state.vscdb` in RAM while an IDE or Desktop app is open, `vscdb_store::sync_offline_onboarding_stores` and `vscdb_store::stage_profile_in_vscdb` run **only** while the target client is closed (`!running` -> `mode: "credentials_only"`).
- **Non-Closing Standalone `Antigravity Desktop` (`classic`) Hot-Switch:** When `classic` is running, write OS Keyring (`Unified` + `Standard`) + `~/.gemini/*` and recycle child `language_server` processes in-place (`mode: "hot_switch"`), keeping the Desktop window open (interrupting in-progress Desktop chat turns; zero-handle-inheritance `start_executable_detached` remains available as a primitive for future optional Clean Desktop Restart + `cascade_resume` preservation).
- **Never Auto-Launch Stopped Clients:** If `ide`, `classic`, or `agy` is not running, adapters write offline SQLite + Keyring + onboarding files and return `mode: "credentials_only"`.
- **Scoped Process Termination:** Hub Hot-Reconnect and legacy IDE `<= 2.5` Hot-Switch may terminate **only** verified child `agy --hub` / `language_server` processes — never host IDE windows or unrelated user editors.
- **Fail-Closed Async WSL `/proc` Probe & Unified Sync (`targets/wsl_bridge.rs`):** Ignore IDE-embedded `--hub` / `language_server` daemons (Remote-WSL) while failing closed on any active standalone `agy` CLI session or `WslCliSafety::Unverifiable` probe; pipe `WslSyncBundle` over `stdin` to atomically sync both Unified (`*-oauth-token-unified` + `antigravity-unified-session`) and Standard (`*-oauth-token` + `antigravity-cli/*` + `oauth_creds.json`) slots.
