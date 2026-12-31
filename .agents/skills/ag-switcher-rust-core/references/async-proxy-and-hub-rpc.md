# In-Place Hub Hot-Reconnect, Active-Cascade Auto-Resume & Async WSL Bridge Reference

Distilled from `microsoft/rust-guidelines` (async/concurrency), `trailofbits/skills/rust-review`, and `core/src/{switcher,targets}/`.

---

## 1. Pre-Mutation `Safe` Guard & In-Place Hub Hot-Reconnect (`targets/mod.rs`, `switcher/hub_rpc.rs`, `switcher/cascade_resume.rs`)

1. **Zero-Shell Discovery:** Parse `~/.gemini/antigravity/daemon/hub_*.json` (`pid`, `httpPort`, `httpsPort`, `csrfToken`, `lsVersion`) and validate PIDs against **one** `sysinfo::System` process refresh (never spawn `powershell`, `ps`, `lsof`, or `netstat`).
2. **Pre-Mutation `Safe` Guard (`probe_pending_hubs_for_running_cascades`):** In `SwitchStrategy::Safe` (`Auto-Switch` with `threadProtectionMode = "safe"`), query `GetAllCascadeTrajectories` *before* writing OS Keyring or `~/.gemini/*`. If any cascade reports `CASCADE_RUN_STATUS_RUNNING` (or if probing fails), immediately return `deferred = true` with `RunningCascadeInfo` and `0` credential mutations so active streaming turns never hit mid-turn auth swaps.
3. **Active-Cascade Snapshot & Direct Child-Hub Termination (Manual / `Force` / Idle `Auto-Switch`):**
   - Snapshot `running_cascade_ids` partitioned per `host_root_pid` via `GetAllCascadeTrajectories` while never closing any VS Code, VS Code fork, or Antigravity IDE window.
   - Write OS Keyring (`Unified` + `Standard`) + `~/.gemini/*` credential files, then directly terminate **only** verified child `agy --hub` / `language_server` subprocesses (**NEVER** call `GetAuthStatus` or `/Restart` RPC on an account-changing live hub, which previously wiped `workspaceState["lastConversationId"]` and cancelled running turns).
   - Re-assert OS Keyring so late shutdown flushes from the outgoing hub cannot clobber the incoming grant.
4. **Per-Host Staggered Checkpoint Handoff & `0ms`-Backoff Reconnect:**
   - Stamp `CASCADE_RUN_STATUS_RUNNING` resume checkpoints in `agyhub_summaries_proto.pb` & `conversation_summaries.db` (staggered per `host_root_pid` when 2+ open IDEs own active cascades so each IDE resumes only its own trajectories without cross-IDE hijacking).
   - Trigger `vscode.commands.executeCommand('antigravity.reconnect')` in the active IDE and emit a lightweight zero-secret `.reconnect-peers.json` signal for open peer IDEs (`ExternalSyncWatcher`) to reconnect in `1–2s` with `0ms` backoff without hitting Google's 3-crash-per-10-min limit.

---

## 2. `trait ClientTarget`, Standalone Desktop `2.40+` Relaunch & Async WSL Boundaries (`targets/`)

- **Offline-Only `state.vscdb` Sync:** Because Electron Main Process (`BaseStorageMain`) caches `state.vscdb` in RAM while an IDE is open, `vscdb_store::sync_offline_onboarding_stores` and `vscdb_store::stage_profile_in_vscdb` run **only** while the target client is closed — when `!running` (`mode: "credentials_only"`) or after standalone `Antigravity Desktop >= 2.40.0` (`classic`) exits prior to relaunch, never against a running IDE.
- **Standalone `Antigravity Desktop >= 2.40.0` (`classic`) Zero-Handle-Inheritance Relaunch:** When `classic` is running, pre-verify Unified keyring grant alignment, execute clean shutdown (skipping ancestor PIDs of the current sidecar), sync offline `state.vscdb` + onboarding stores, and spawn (`start_executable_detached`) via Win32 `CreateProcessW(..., bInheritHandles = FALSE, DETACHED_PROCESS | CREATE_BREAKAWAY_FROM_JOB | CREATE_NEW_PROCESS_GROUP)` (`Stdio::null()` + `process_group(0)` on Unix) so child handles never block `execFile`.
- **Never Auto-Launch Stopped Clients:** If `ide`, `classic`, or `agy` is not running, adapters write offline SQLite + Keyring + onboarding files and return `mode: "credentials_only"`.
- **Scoped Process Termination:** Hub Hot-Reconnect and legacy IDE `<= 2.5` Hot-Switch may terminate **only** verified child `agy --hub` / `language_server` processes — never host IDE windows or unrelated user editors.
- **Fail-Closed Async WSL `/proc` Probe & Unified Sync (`targets/wsl_bridge.rs`):** Ignore IDE-embedded `--hub` / `language_server` daemons (Remote-WSL) while failing closed on any active standalone `agy` CLI session or `WslCliSafety::Unverifiable` probe; pipe `WslSyncBundle` over `stdin` to atomically sync both Unified (`*-oauth-token-unified` + `antigravity-unified-session`) and Standard (`*-oauth-token` + `antigravity-cli/*` + `oauth_creds.json`) slots.
