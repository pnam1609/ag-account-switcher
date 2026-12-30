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
- **Zero-Handle-Inheritance Relaunch & Staggered Multi-IDE Cascade Handoff:** Spawn both `finish-relaunch` and relaunched GUI binaries (`start_executable_detached`) via Win32 `CreateProcessW(..., bInheritHandles = FALSE, CREATE_BREAKAWAY_FROM_JOB | CREATE_NEW_PROCESS_GROUP)` (`Stdio::null()` + `process_group(0)` on Unix). Broadcast `.relaunch-peers.json` after Initiator window close (Tier A `workbench.action.quit` + Tier B non-destructive `WM_CLOSE`/`SIGTERM`, never `/F`), sync offline `state.vscdb` once across all exited hosts, and run Per-Host Staggered Checkpoint Handoff (`apply_staggered_cascade_checkpoint` + `guard_staggered_cascades_until_new_hub_starts`) so each IDE boots with only its own cascades marked `RUNNING` until its `daemon/hub_<port>.json` registers.
- **Never Auto-Launch Stopped Clients:** If `ide` or `classic` is not running, `IdeClientAdapter` and `DesktopClientAdapter` write offline SQLite + Keyring + onboarding files and return `mode: "credentials_only"`.
- **Scoped Process Termination:** Classic Hot-Switch (legacy IDE `<= 2.5`) may terminate **only** verified descendant `language_server` / `agy` child processes, and `shutdown_sibling_client` skips ancestor PIDs of the current sidecar — never kill unrelated user editors or host IDE windows.
- **Fail-Closed Async WSL `/proc` Probe & Unified Sync (`targets/wsl_bridge.rs`):** Ignore IDE-embedded `--hub` / `language_server` daemons (Remote-WSL) while failing closed on any active standalone `agy` CLI session or `WslCliSafety::Unverifiable` probe; pipe `WslSyncBundle` over `stdin` to atomically sync both Unified (`*-oauth-token-unified` + `antigravity-unified-session`) and Standard (`*-oauth-token` + `antigravity-cli/*` + `oauth_creds.json`) slots.
