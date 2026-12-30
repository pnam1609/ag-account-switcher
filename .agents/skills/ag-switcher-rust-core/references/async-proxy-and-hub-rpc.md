# Clean IDE Restart, 3-Tier Hub RPC & Async WSL Bridge Reference

Distilled from `microsoft/rust-guidelines` (async/concurrency), `trailofbits/skills/rust-review`, and `core/src/{switcher,targets}/`.

---

## 1. Pre-Mutation `Safe` Guard & 3-Tier Hub Adoption (`targets/mod.rs`, `switcher/hub_rpc.rs`)

1. **Zero-Shell Discovery:** Parse `~/.gemini/antigravity/daemon/hub_*.json` (`pid`, `httpPort`, `httpsPort`, `csrfToken`, `lsVersion`) and validate PIDs against **one** `sysinfo::System` process refresh (never spawn `powershell`, `ps`, `lsof`, or `netstat`).
2. **Pre-Mutation `Safe` Guard (`probe_pending_hubs_for_running_cascades`):** In `SwitchStrategy::Safe` (including Auto-Switch), query `GetAllCascadeTrajectories` *before* writing OS Keyring or `~/.gemini/*`. If any cascade reports `CASCADE_RUN_STATUS_RUNNING` (or if probing fails), immediately return `deferred = true` with `RunningCascadeInfo` and `0` credential mutations so active streaming turns never hit mid-turn auth swaps.
3. **Tier 1 — In-Place Reload (`<= 6_000ms`):** After writing OS Keyring + `~/.gemini/*`, call `POST /exa.language_server_pb.LanguageServerService/GetAuthStatus` on `127.0.0.1` with `x-codeium-csrf-token` and poll `GetUserStatus` (`350ms` interval) until target email is adopted.
4. **Tier 2 — Active-Thread Guard:** If Tier 1 leaves any hub un-adopted, query `GetAllCascadeTrajectories` and defer in `SwitchStrategy::Safe` when running.
5. **Tier 3 — Clean Hub Restart (`<= 8_000ms`):** Issue `POST .../Restart` and verify hub respawn.

---

## 2. Clean IDE Restart, `trait ClientTarget` & Async WSL Boundaries (`switcher/relaunch.rs`, `cascade_resume.rs`, `targets/`)

- **Offline-Only `state.vscdb` Sync & Clean IDE Restart:** Because Electron Main Process (`BaseStorageMain`) caches `state.vscdb` in RAM while an IDE is open, `vscdb_store::sync_offline_onboarding_stores` and `vscdb_store::stage_profile_in_vscdb` run **only** while the target IDE is closed — during `finish-relaunch` (after `workbench.action.quit` exits) or when `!running` (`mode: "credentials_only"`), never against a running Hub-RPC IDE.
- **Zero-Handle-Inheritance Detached Relaunch & Sibling-Hub Guard:** Spawn `finish-relaunch` via Win32 `CreateProcessW(..., bInheritHandles = FALSE, CREATE_BREAKAWAY_FROM_JOB | CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW)` (`Stdio::null()` + `process_group(0)` on Unix), preserve interrupted `CASCADE_RUN_STATUS_RUNNING` checkpoints in `conversation_summaries.db` and `agyhub_summaries_proto.pb`, and guard them against sibling-IDE overwrites until the relaunched IDE's new `agy --hub` boots.
- **Never Auto-Launch Stopped Clients:** If `ide` or `classic` is not running, `IdeClientAdapter` and `DesktopClientAdapter` write offline SQLite + Keyring + onboarding files and return `mode: "credentials_only"`.
- **Scoped Process Termination:** Classic Hot-Switch (legacy IDE `<= 2.5`) may terminate **only** verified descendant `language_server` / `agy` child processes, and `shutdown_sibling_client` skips ancestor PIDs of the current sidecar — never kill unrelated user editors or host IDE windows.
- **Fail-Closed Async WSL `/proc` Probe (`targets/wsl_bridge.rs`):** When `syncWsl` is active on Windows during `--auto` switches, inspect `/proc/[0-9]*/comm` & `cmdline` via `tokio::process::Command` with a bounded `tokio::time::timeout`. If any standalone `agy` CLI is active **or** the WSL probe fails/times out (`WslCliSafety::Unverifiable`), abort Auto-Switch safely rather than mutating credentials under an active CLI session.
