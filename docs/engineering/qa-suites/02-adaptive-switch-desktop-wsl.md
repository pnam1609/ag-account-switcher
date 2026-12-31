# QA Suite 02 — Per-Window Adaptive Hub Switch, Active-Cascade Auto-Resume, Desktop & WSL2 (`TC-SWT-*`)

Covers `core/src/switcher/{hub_rpc,cascade_resume}.rs`, `core/src/targets/{mod,runtime_probe,wsl_bridge}.rs`, `extension/src/controllers/switcherController.ts`, and `extension/src/core/externalSyncWatcher.ts`.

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

## `TC-SWT-008` — Fail-Closed WSL2 CLI Guard & Single-Pass `stdin` Credential Bundle (Chaos Tour 3.4)
- **Tier:** `[AI-AUTO]` · **OS:** Windows + WSL2
- **Automated In:** `core/src/targets/wsl_bridge.rs::tests` & `extension/test/run-qa.mjs`
- **Trigger:** Decode UTF-16LE `wsl -l` output containing `docker-desktop*`, build `WslSyncBundle` across `Standard`/`Unified`/dual profiles, and trigger `--auto` switch when host/WSL `agy` is active or `Unverifiable`.
- **Expected Invariants:** Filters container distros, passes zero secrets in `wsl.exe` `argv`, nulls unused Unified/Standard WSL files, and aborts Auto-Switch fail-closed on active CLI or probe failure.
