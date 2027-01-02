# QA Suite 02 — Per-Window Adaptive Hub Switch, Active-Cascade Auto-Resume, Desktop & WSL2 (`TC-SWT-*`)

Covers `core/src/switcher/{hub_rpc,cli_server,cascade_resume}.rs`, `core/src/targets/{mod,keyring_store,runtime_probe,wsl_bridge}.rs`, `extension/src/controllers/switcherController.ts`, and `extension/src/core/externalSyncWatcher.ts`.

---

## `TC-SWT-001` — Idle IDE Window In-Place `GetAuthStatus` Switch (`Case 2`)
- **Tier:** `[AI-AUTO]` · **OS:** Windows, Linux, macOS
- **Automated In:** `core/src/switcher/hub_rpc.rs::tests::case2_idle_window_switches_in_place_via_get_auth_status_with_zero_kills_and_no_reconnect`
- **Preconditions:** Open IDE window whose loopback `agy --hub` reports `0` `CASCADE_RUN_STATUS_RUNNING` trajectories.
- **Trigger:** Switch from Account A to Account B.
- **Expected Invariants:**
  1. Calls `POST /GetAuthStatus` and verifies `GetUserStatus` adopts Account B's email within `<= 1.5s` on the **exact same Hub PID**.
  2. `0` hub processes killed, `initiator_reconnect_required == false`, and window excluded from `.reconnect-peers.json`.

## `TC-SWT-002` — Active-Thread IDE Window Hot-Reconnect & Checkpoint Stamping (`Case 1`)
- **Tier:** `[AI-AUTO]` · **OS:** Windows, Linux, macOS
- **Automated In:** `core/src/switcher/hub_rpc.rs::tests::account_changing_hot_reconnect_never_calls_get_auth_status_or_restart_and_preserves_cascades`
- **Preconditions:** Open IDE window with `>= 1` active `CASCADE_RUN_STATUS_RUNNING` trajectory.
- **Trigger:** Switch from Account A to Account B.
- **Expected Invariants:**
  1. **NEVER** calls `/GetAuthStatus` or `/Restart` RPC on the active hub.
  2. Terminates only that window's child `agy --hub`, stamps `RUNNING` resume checkpoints across `agyhub_summaries_proto.pb` and `conversation_summaries.db`, and sets `initiator_reconnect_required == true`.

## `TC-SWT-003` — Multi-Window Electron `root_pid` Isolation (`Case 1` + `Case 2` Mixed, Chaos Tour 3.1)
- **Tier:** `[AI-AUTO]` · **OS:** Windows, Linux, macOS
- **Automated In:** `core/src/switcher/hub_rpc.rs::tests::multi_window_vscode_three_projects_isolates_two_active_windows_case1_and_one_idle_window_case2`
- **Preconditions:** 3 open project windows under one shared Electron `root_pid` (`2` running AI cascades, `1` idle).
- **Trigger:** Execute account switch from Window 1.
- **Expected Invariants:** Idle Window 3 switches in-place (`0` kills/reloads); active Windows 1 & 2 stagger resume checkpoints per `window_host_pid` without cross-window trajectory hijacking; `.reconnect-peers.json` lists only peer active `Case 1` host PIDs and `0` secrets.

## `TC-SWT-004` — Staggered Checkpoint Clobber Healing (`cascade_resume.rs`)
- **Tier:** `[AI-AUTO]` · **OS:** Windows, Linux, macOS
- **Automated In:** `core/src/switcher/cascade_resume.rs::tests::guard_reapplies_running_checkpoint_when_sibling_hub_overwrites_pb_and_syncs_authoritative_trajectory_meta`
- **Trigger:** Simulate a dying or sibling hub overwriting `.pb` / SQLite status back to `IDLE` or `USER_CANCELED` before the replacement `hub_<port>.json` registers.
- **Expected Invariants:** Guard heals the `RUNNING` checkpoint losslessly and validates `cascade_id` against path traversal.

## `TC-SWT-005` — Disabled, Banned & Missing Account Pre-Switch Gate
- **Tier:** `[AI-AUTO]` · **OS:** Windows, Linux, macOS
- **Automated In:** `core/tests/domain_spec_codec_and_targets.rs::targets_parse_spec_and_prepare_account_blocks_disabled_and_banned_profiles`
- **Trigger:** Call `prepare_account_for_switch` on `disabled = true`, `banned = true`, and unknown `account_id`.
- **Expected Invariants:** Rejects immediately with descriptive `Err` before mutating OS Keyring, `~/.gemini/*`, or live hubs.

## `TC-SWT-006` — Target Specification Normalization & Validation
- **Tier:** `[AI-AUTO]` · **OS:** Windows, Linux, macOS
- **Automated In:** `core/tests/domain_spec_codec_and_targets.rs::targets_parse_spec_and_prepare_account_blocks_disabled_and_banned_profiles`
- **Trigger:** Call `parse_targets_spec` with `""`, `"all"`, `"vscode, desktop, cli, IDE"`, and `"ide,invalid_client"`.
- **Expected Invariants:** Resolves valid aliases without duplicates (`["ide", "classic", "agy"]`) and rejects unknown target names.

## `TC-SWT-007` — Extension Single-Flight Switch Lock, Dying-Port Drain & Zero Window Quit
- **Tier:** `[AI-AUTO]` · **OS:** Windows, Linux, macOS
- **Automated In:** `extension/test/run-qa.mjs` (`SwitcherController In-Place Hub Hot-Reconnect, Peer Broadcast & Auto-Switch Safety` & `Manifest & Static Source Security Audit`)
- **Trigger:** Rapid concurrent switch calls + peer `.reconnect-peers.json` broadcast while `google.google-antigravity` `exports.port` drains to `undefined`.
- **Expected Invariants:** At most `1` concurrent sidecar switch runs; `antigravity.reconnect` executes at `0ms` backoff after old port drains; `0` occurrences of `workbench.action.quit` exist anywhere in source.

## `TC-SWT-008` — Fail-Closed Concurrent Multi-Distro WSL2 CLI Guard, `agy remote-control` Parity & Single-Pass `stdin` Bundle (Chaos Tour 3.4)
- **Tier:** `[AI-AUTO]` · **OS:** Windows + WSL2
- **Automated In:** `core/src/targets/wsl_bridge.rs::tests`, `core/src/targets/runtime_probe.rs::tests`, & `extension/test/run-qa.mjs`
- **Trigger:** Decode UTF-16LE `wsl -l` output containing `docker-desktop*`, build `6`-record `WslSyncBundle` across `Standard`/`Unified`/dual profiles (including `auto_enable_cli_shared_server`), fan out multi-distro probes/syncs concurrently via `tokio::task::JoinSet`, and classify `agy server`, `agy remote-control` (`start|run|serve|stop|status|restart`), unmanaged `--no-server`, and `Unverifiable` WSL/host states.
- **Expected Invariants:** Filters container distros and never boots stopped distros; passes zero secrets in `wsl.exe` `argv`; syncs/deletes all 4 `*-unified-session` markers; allows Auto-Switch for managed `agy server` and `agy remote-control` daemons/admin commands on Host & WSL `PROC_SCAN_SH`; aggregates concurrent multi-distro probes fail-closed (`1 Active + 2 Idle => Active`, `1 Unverifiable + 2 Idle => Unverifiable`) in `O(max_distro)` wall-clock time; and aborts Auto-Switch fail-closed on unmanaged/`--no-server` CLI or `Unverifiable` probe failure.

## `TC-SWT-009` — Zero-Interrupt `Antigravity Desktop` (`AG App` `v2.42+`) Exit-42 / Unix Graceful `SIGTERM` Hot-Restart Alongside IDE Hubs
- **Tier:** `[AI-AUTO]` · **OS:** Windows, Linux, macOS
- **Automated In:** `core/src/switcher/hub_rpc.rs::tests::desktop_ag_app_case2_idle_switches_alongside_ide_hubs`, `core/src/targets/runtime_probe.rs::tests`, & `extension/e2e/specs/11-desktop-app-and-cli-shared-server.e2e.ts`
- **Preconditions:** Running `AG App` (`HubHostKind::DesktopApp` child `language_server --subclient_type hub`) alongside open IDE windows (`HubHostKind::IdeWindow`).
- **Trigger:** Execute switches across idle `AG App` (`0` running cascades) and active `AG App` (`>= 1` running cascades) alongside open IDE hubs (Sync All across all clients).
- **Expected Invariants:**
  1. Idle `AG App` adopts Account B in-place via `GetAuthStatus` (`0` kills, `desktop_outcome.mode == "hot_switch_in_place"`).
  2. Active `AG App` terminates via `terminate_desktop_hub_pid` (Win32 exit code `42` for `0ms` immediate respawn without crash-counter increment; Unix graceful `SIGTERM` with bounded `400ms` exit poll before `SIGKILL` fallback so signal traps and SQLite/sockets flush cleanly), coordinates staggered `RUNNING` resume checkpoints in `agyhub_summaries_proto.pb` & `conversation_summaries.db`, never leaks `AG App` PIDs into IDE `.reconnect-peers.json`, and skips redundant `DesktopClientAdapter` double-kills.

## `TC-SWT-010` — Zero-Interrupt `agy` CLI `Shared Server` & `remote-control` (`cli-server.json`) Auto-Resume & Non-Clobbering `settings.json`
- **Tier:** `[AI-AUTO]` / `[AI-SANDBOX]` · **OS:** Windows, Linux, macOS
- **Automated In:** `core/src/switcher/cli_server.rs::tests`, `core/src/switcher/cascade_resume.rs::tests`, `core/src/targets/keyring_store.rs::tests`, & `core/tests/cli_contract.rs`
- **Preconditions:** Isolated `AG_SWITCHER_GEMINI_DIR` sandbox with `antigravity-cli/settings.json` and mock loopback `cli-server.json` daemon (`agy server` or `agy remote-control start`).
- **Trigger:** Run `ping --ensure-cli-shared-server` against missing/existing/explicit-`"off"`/malformed `settings.json`, then switch accounts across idle `cli-server.json` (`Case 2`), active-turn `cli-server.json` (`Case 1` in both `server` and `remote-control` modes), and missing `exePath` (`Case 1` fail-safe).
- **Expected Invariants:**
  1. `ensure_cli_shared_server_auto_start` sets `"sharedServer": "auto-start"` only when `sharedServer` / `shared_server` is absent — never clobbering `"off"`, `"attach"`, sibling keys, or malformed JSON.
  2. Idle `cli-server.json` switches in-place via `GetAuthStatus` (`0` kills, `0` respawns).
  3. Active-turn `cli-server.json` verifies `exePath` before force-terminating the daemon PID, stamps `RUNNING` into `jetbox_summaries_proto.pb` & `conversation_summaries.db`, and respawns with `agy remote-control start` when the live daemon ran in `remote-control` mode (otherwise `agy server start`) so open terminal TUIs auto-reconnect and resume active turns.

## `TC-SWT-011` — Remote-SSH, Dev Containers & Codespaces Per-Window Extension Host Isolation
- **Tier:** `[AI-AUTO]` · **OS:** Linux, Windows, macOS
- **Automated In:** `core/src/targets/runtime_probe.rs::tests` & `core/src/switcher/hub_rpc.rs::tests`
- **Preconditions:** Process tree simulating a shared headless remote multiplexer server (`node .../out/server-main.js` under `~/.vscode-server`, `~/.antigravity-server`, `~/.cursor-server`, `~/.windsurf-server`, `~/.vscodium-server`, or `/vscode/vscode-server`) parenting two independent Extension Host `node` windows (`--type=extensionHost` / `bootstrap-fork`), plus a `ptyHost` terminal child.
- **Trigger:** Run `classify_hub_host_from_entries` and `hot_reconnect_hub_list` with Window 1 active (`Case 1`) and Window 2 idle (`Case 2`), or both active.
- **Expected Invariants:**
  1. Each Remote Extension Host window classifies as `HubHostKind::IdeWindow` with `window_host_pid` set strictly to that window's Extension Host PID (never the shared multiplexer PID).
  2. `ptyHost` / `fileWatcher` / `server-main.js` hubs remain `HubHostKind::Standalone` and are never grouped with editor windows.
  3. `.reconnect-peers.json` scopes `peer_root_pids` and `peer_tree_pids` strictly to `Case 1` remote windows so idle remote windows never receive collateral reconnect signals.

## `TC-SWT-012` — Single-Pass `ProcessEntriesSnapshot`, Targeted PID Refresh, Linux Semver & Ergonomic CLI `switch`
- **Tier:** `[AI-AUTO]` · **OS:** Windows, Linux, macOS
- **Automated In:** `core/src/targets/runtime_probe.rs::tests`, `core/src/switcher/{hub_rpc,cli_server}.rs::tests`, & `core/tests/cli_contract.rs`
- **Trigger:** Validate `ProcessEntriesSnapshot` parity across running-client / CLI / editor-folder checks, targeted `ProcessesToUpdate::Some` PID verification, Linux `<install_dir>/resources/app/package.json` semver reading (including `bin/` wrapper layout), and CLI `switch <email>`, `switch --id <email>`, ambiguous/missing email errors, and `switch --auto` (without `--id`).
- **Expected Invariants:** Single-pass snapshot matches direct probes identically; Linux semver reads `resources/app/package.json` cleanly; `switch <email>` resolves exact ID then case-insensitive email; and `switch --auto` without `--id` selects and switches to the healthiest standby candidate via `policy::select_failover_candidate` (`threshold = 5`, `pool = Any`, `min_gain = 10`) while preserving exact `--id <id> --auto` Extension Host semantics.
