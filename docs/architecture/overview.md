# Architecture — AG Account Switcher

**AG Account Switcher** (`ag-account-switcher`) uses a **Hybrid Thin-Host + Clean-Room Rust Sidecar** architecture built specifically for VS Code and Antigravity IDE. All heavyweight platform mechanics — RFC 5869 HKDF-SHA256 + AES-256-GCM AAD cryptography, native OS Keyring drivers (`windows-sys` / `security-framework`), `prost` Protobuf + transactional SQLite state synchronization, process inspection, In-Place Hub Hot-Reconnect & Active-Cascade Auto-Resume, and bundled SQLite conversation indexing — live in a single statically linked Rust binary (`ag-switcher-core`), while the TypeScript Extension Host (`extension/`) remains a lightweight UI and lifecycle coordinator.

---

## 1. System Topology & IPC Contract

```mermaid
flowchart TD
    subgraph IDE["VS Code / Antigravity IDE Process"]
        WV["2-Tab Sidebar Webview & Activity Explorer\n(Vanilla TS/CSS · Strict Nonce CSP)"]
        NAT["Native VS Code Surfaces\n(Status Bar · QuickPick · Toasts · Settings)"]
        EXT["Extension Host (extension/src/)\nCoreClient · SwitcherController"]
    end

    subgraph CORE["Clean-Room Rust Sidecar (ag-switcher-core)"]
        CLI["CLI Router (--json)\nmain.rs + protocol.rs"]
        VAULT["HKDF + AES-256-GCM AAD Vault\nvault/mod.rs + vault/cipher.rs"]
        AUTH["PKCE S256 OAuth & CloudCode Telemetry\nauth/mod.rs + telemetry/mod.rs"]
        HUB["Hub Hot-Reconnect & Cascade Resume\nswitcher/hub_rpc.rs + switcher/cascade_resume.rs"]
        TARGETS["Polymorphic ClientTarget Adapters\ntargets/{mod,keyring_store,vscdb_store,runtime_probe,wsl_bridge}.rs"]
        ACT["Activity Catalog\nactivity/mod.rs (bundled rusqlite)"]
    end

    WV <-->|"Typed postMessage"| EXT
    NAT <--> EXT
    EXT <-->|"execFile / spawn --json\n(shell: false · stdin secrets)"| CLI
    CLI --> VAULT
    CLI --> AUTH
    CLI --> HUB
    CLI --> TARGETS
    CLI --> ACT
```

### Extension Host ↔ Rust Sidecar IPC (`coreClient.ts` ↔ `protocol.rs`)
- **Invocation Safety:** `extension/src/core/coreClient.ts` spawns `ag-switcher-core` strictly via `child_process.execFile` or `spawn` with argument arrays (`shell: false`, `windowsHide: true`).
- **Binary Resolution Order:**
  1. Universal VSIX layout: `extension/bin/<platform>-<arch>/ag-switcher-core(.exe)`
  2. Platform-specific VSIX layout: `extension/bin/ag-switcher-core(.exe)`
  3. Local dev fallbacks: `core/target/release/` then `core/target/debug/`
- **Standard Envelope (`core/src/protocol.rs`):** Every non-streaming command emits a single JSON line:
  ```json
  { "ok": true, "data": { ... } }
  { "ok": false, "error": { "code": "ERROR_CODE", "message": "..." } }
  ```
- **NDJSON Streaming Command:**
  - `oauth-login`: Immediately emits `{"event":"auth_url","auth_url":"...","redirect_uri":"...","state":"...","channel":"..."}` (with PKCE `S256` challenge) so VS Code can open the user's browser while accepting manual Remote/SSH callback paste over `stdin`, followed by the final `ResponseEnvelope`.
- **Zero-Secret Protocol Invariant:** `AccountView` (`protocol.rs`) is strictly redacted — raw OAuth `access_token`, `refresh_token`, and `id_token` values never cross the IPC boundary.

---

## 2. Per-Window Adaptive Switch & Active-Cascade Auto-Resume (`switcher/hub_rpc.rs`, `switcher/cascade_resume.rs` & `targets/mod.rs`)

**AG Account Switcher** switches accounts inside open VS Code, VS Code forks, Antigravity IDE, and Antigravity Desktop windows **without closing any application window or interrupting integrated terminals, tasks, or debug sessions**, evaluating each open IDE project window (`window_host_pid`) independently across both manual switches and proactive Auto-Switch:

```mermaid
flowchart TD
    PREP["1. Refresh OAuth Grants + Verify Account\n2. Discover Live Hubs (daemon/hub_*.json + sysinfo PID check)"]
    SNAP["Partition open IDE windows by window_host_pid & snapshot running_cascade_ids\n(Read-only GetAllCascadeTrajectories · <= 800ms)"]
    WRITE["Write OS Keyring (Unified + Standard) + ~/.gemini/*\n(No state.vscdb writes while IDE/Desktop is open in RAM)"]
    BRANCH{"Evaluate each IDE window independently"}
    CASE2["Case 2 (Idle Window — 0 running cascades):\nPOST /GetAuthStatus in-place on same PID (<= 1.5s) · 0 hub kills · 0 AG restarts"]
    CASE1["Case 1 (Active-Thread Window — >= 1 running cascade):\nRecycle only that window's agy --hub + Guard staggered RUNNING checkpoints"]
    RECONN["Reconnect ONLY Case 1 Windows\n(initiator_reconnect_required + per-window .reconnect-peers.json at 0ms backoff)"]

    PREP --> SNAP --> WRITE --> BRANCH
    BRANCH -- "0 running threads" --> CASE2
    BRANCH -- ">= 1 running thread" --> CASE1 --> RECONN
```

### Why Per-Window Adaptive Switch Combines Zero-Restart Idle Speed with Active-Turn Continuity
1. **Single-Pass Process Snapshot & Targeted PID Discovery:** `execute_account_switch_with_options` and `detect_clients_status_with_profiles` capture **one** shared `ProcessEntriesSnapshot` upfront (reused across standalone CLI safety checks, client-running detection, Linux `<install_dir>/resources/app/package.json` semver lookup, offline `state.vscdb` editor guards, and hub host-tree classification — eliminating 5–7 redundant full-OS `sysinfo` scans). Live daemon validation in `hub_rpc::discover_live_hubs_in_dir` (`~/.gemini/antigravity/daemon/hub_*.json`) and `cli_server::discover_live_cli_server_in_dir` (`cli-server.json`) uses targeted `ProcessesToUpdate::Some(&candidate_pids)` (zero PowerShell, zero `netstat`, zero full-OS scans).
2. **Independent Per-Window Isolation (`window_host_pid` — Multi-Project VS Code, AG IDE & Remote-SSH / Dev Containers / Codespaces):** Even when multiple VS Code or Antigravity IDE windows share a single top-level Electron `root_pid` — or when multiple **Remote-SSH, Dev Container, or GitHub Codespaces** windows share one headless Linux remote server multiplexer (`node` under `~/.vscode-server`, `~/.antigravity-server`, `~/.cursor-server`, `~/.windsurf-server`, `~/.vscodium-server`, or `/vscode/vscode-server`) — each project window owns a distinct Extension Host (`window_host_pid`, matching `--type=extensionHost` / `bootstrap-fork` and excluding `ptyHost` / `fileWatcher` / `server-main.js`) and child `agy --hub`. `group_pending_hubs_by_host_from_entries` classifies every local and remote window independently as `HubHostKind::IdeWindow` (never merging sibling remote windows under the shared remote multiplexer PID):
   - **Disk-First Credential Commit & Fault-Tolerant Linux Keyring:** `sync_shared_host_credentials` commits atomic `0600` `~/.gemini/*` token and per-slot `*-unified-session` marker files *before* updating OS Keyring (`Unified` + `Standard`). On Linux, any `secret-tool` non-zero exit (D-Bus unavailable, KWallet, Wayland portal, locked collection, or non-English localized stderr) degrades gracefully with a redacted warning instead of aborting the switch.
   - **Case 2 — Idle Window (`running_cascade_ids.is_empty()`):** Calls `GetAuthStatus` RPC directly on the live `agy --hub` and verifies `GetUserStatus` adopts the target email within `<= 1.5s` on the **same PID** (`mode: "hot_switch_in_place"`). The Antigravity extension in that idle window is **not restarted** (`initiator_reconnect_required = false` and excluded from `.reconnect-peers.json`), avoiding any `"Reconnecting..."` reload or crash-counter increment (when the user later clicks into that idle chat pane, Google Antigravity's focus listener reloads its view onto Home `/` with the new account; if an unresponsive hub fails to adopt within `1.5s`, only that window promotes to Case 1).
   - **Case 1 — Active-Thread Window (`!running_cascade_ids.is_empty()`):** Never calls `GetAuthStatus` on that window's hub (which would cancel streaming turns). Instead, terminates only that window's child `agy --hub` subprocess (Win32 `WaitForSingleObject` zero-crash exit `0`; Unix graceful `SIGTERM` with bounded `400ms` exit poll before `SIGKILL` fallback so sockets/SQLite flush cleanly), re-asserts credentials, stamps and guards `CASCADE_RUN_STATUS_RUNNING` checkpoints across both `agyhub_summaries_proto.pb` and `conversation_summaries.db` via `cascade_resume.rs` (staggered per window across all active windows until each new `hub_<port>.json` registers), and triggers `antigravity.reconnect` at `0ms` backoff (plus `.reconnect-peers.json` scoped strictly to Case 1 `window_host_pid` subtrees) so the chat pane stays inside `/c/<lastConversationId>` and in-progress AI turns continue automatically on the new account.
3. **Polymorphic `trait ClientTarget`, Zero-Interrupt `AG App` & `agy` CLI (`server` / `remote-control`) Auto-Resume (`targets/mod.rs` & `switcher/cli_server.rs`):**
   - `IdeClientAdapter`, `DesktopClientAdapter`, and `AgyCliAdapter` implement `ClientTarget`.
   - Stopped clients (`!running`) receive offline credential updates (`state.vscdb`, `app_storage.json`, Keyring) silently and return `mode: "credentials_only"` without launching any process.
   - Running **Antigravity Desktop (`AG App`, `classic` `v2.42+`)** runs `language_server --standalone --subclient_type hub --app_data_dir antigravity` (registering `hub_<port>.json` in `~/.gemini/antigravity/daemon/` and sharing `agyhub_summaries_proto.pb` & `conversation_summaries.db`). `hot_reconnect_hubs` classifies `AG App` hubs as `HubHostKind::DesktopApp`:
     - **Idle `AG App` (`Case 2`):** Switches silently in-place via `GetAuthStatus` (`0` kills, `0` window reloads).
     - **Active-Thread `AG App` (`Case 1`):** Terminates `language_server` with self-restart exit code `42` on Windows (`LS_SELF_RESTART_EXIT_CODE = 42`, bypassing `AG App`'s `2000ms` crash cooldown and `MAX_RESTARTS = 3` counter) or graceful `SIGTERM` (`400ms` bounded poll before `SIGKILL` fallback) on macOS/Linux, coordinates staggered `RUNNING` checkpoints with any open VS Code / AG IDE windows, omits VS Code `.reconnect-peers.json` signals, and skips redundant `DesktopClientAdapter` double-kills so `AG App`'s `onPortChanged` + `buildLsRestartWindowUrl` reloads directly inside `/c/<conversationId>` and resumes the running chat turn automatically.
   - Running **`agy` CLI Shared Server & `agy remote-control` (`v1.6.0+`) (`~/.gemini/antigravity-cli/daemon/cli-server.json`)**: When `antigravitySwitcher.cliAutoEnableSharedServer` is enabled (default `true`), `ensure_cli_shared_server_auto_start` non-destructively merges `"sharedServer": "auto-start"` into `~/.gemini/antigravity-cli/settings.json` (on Host and WSL2 when `sharedServer` is unset). During a switch, `cli_server::hot_switch_cli_server` switches idle `agy server` / `agy remote-control` daemons via `GetAuthStatus` (`Case 2`) and hot-restarts active-turn daemons (`Case 1`) after stamping `RUNNING` checkpoints across `~/.gemini/antigravity-cli/jetbox_summaries_proto.pb` and `conversation_summaries.db`, automatically respawning with `agy remote-control start` when the recycled daemon ran in `remote-control` mode (otherwise `agy server start`) so open terminal `agy` TUIs and remote-control sessions auto-reconnect (`tryRediscover`) and continue streaming turns without exiting to the shell.

---

## 3. Offline-Only SQLite & `prost` State Codec (`targets/vscdb_store.rs` & `codec/mod.rs`)

While VS Code or Antigravity IDE is running, Electron's Main Process (`BaseStorageMain`) caches `globalStorage/state.vscdb` in RAM and flushes its in-memory map back to disk. **AG Account Switcher** enforces **offline-only `state.vscdb` mutation**:

1. **Offline-Only Execution Window:** `sync_offline_onboarding_stores` and `stage_profile_in_vscdb` run **exclusively while the target client is closed** (`!running` → `mode: "credentials_only"`), never against a running IDE or running Antigravity Desktop process holding `state.vscdb` in RAM.
2. **Pre-Write Backup & `IMMEDIATE` Transactions:** Before opening `state.vscdb` for writes, `vscdb_store` copies the database to `state.vscdb.backup`, sets `busy_timeout(2000ms)`, and commits inside a parameterized `TransactionBehavior::Immediate` transaction.
3. **Declarative `prost` State Sync (`codec/mod.rs`):** Encodes `antigravityUnifiedStateSync.oauthToken` (`authStateWithContextSentinelKey` + `oauthTokenInfoSentinelKey`), `antigravityUnifiedStateSync.userStatus`, `cloudcode.userState`, and `antigravityUnifiedStateSync.enterprisePreferences` via declarative `#[derive(prost::Message)]` types, and deletes stale `jetskiStateSync.agentManagerInitState`.
4. **Multi-Profile & Shared-Storage Onboarding Sync:** `sync_offline_onboarding_stores` updates `ItemTable["google.google-antigravity"]["antigravity-storage"]` across default profiles, custom `User/profiles/*/globalStorage/state.vscdb`, `~/.vscode-shared/sharedStorage/state.vscdb`, and existing `app_storage.json` files.

---

## 4. HKDF-AEAD Encrypted Vault, Portable Argon2id Backups & Cross-Process Locking (`vault/mod.rs` & `vault/cipher.rs`)

- **At-Rest Local Encryption (`agsv3:`):** Every `access_token`, `refresh_token`, and `id_token` in `AccountProfile.grants` is encrypted with **AES-256-GCM** using a fresh 96-bit `OsRng` nonce, an **RFC 5869 HKDF-SHA256** key derived from the local hardware UID (or a per-vault `0600` 32-byte random `.machine-seed` in containers/VMs where `machine_uid` is unavailable, with automatic read migration from legacy static seeds), and **AAD** binding the ciphertext to `profile.id`.
- **Portable Passphrase-Encrypted Backups (`ag-account-switcher-archive-v3-encrypted` / `agsv3p:`):** `export-backup` requires a user passphrase (`>= 8` chars via `stdin`, wrapped in `zeroize::Zeroizing`), derives a 256-bit key via **Argon2id** (`64 MiB`, `t=3`, `p=1`, fresh 16-byte `OsRng` salt), encrypts the full account archive with **AES-256-GCM** (fresh 12-byte nonce + canonical KDF-header AAD), and writes atomically with `0600` permissions — leaving zero plaintext OAuth tokens on disk while enabling seamless cross-machine restore. `import-backup` decrypts `v3` archives (with `PASSPHRASE_REQUIRED` / `INVALID_PASSPHRASE` structured codes and safe KDF bounds) or imports legacy `v2` archives seamlessly, then re-seals all grants into the local machine's `agsv3:` vault.
- **Bounded Cross-Process Advisory Lock (`.vault.lock`):** Atomic `OpenOptions::create_new(true)` with `3s` wait timeout (preserving live locks `< 15s` old and recovering exclusively orphaned locks `>= 15s` `STALE_LOCK_AGE`), RAII `AdvisoryLock`, single-lock transactional `import-backup` with pre-lock decryption validation, and `0600` atomic temp-file renames.
- **Anti-Resurrection Tombstone Digests:** `remove_account` records 16-hex-char SHA-256 digests (`tombstone_digests`, capped at 200) checked inside `.vault.lock` during `quota` saves and `capture --auto`, and cleared automatically when a user explicitly re-adds or re-imports that account.

---

## 5. Bundled `rusqlite` Conversation Catalog, Offline Pricing Cache & Explorer Export (`activity/mod.rs`)

- Compiles `rusqlite` with `features = ["bundled"]` (zero system `sqlite3` or native `.node` addons) to index local conversation titles and timestamps read-only for the `Activity` tab and full-width **Activity & Cost Explorer**.
- Maps Antigravity Elemental models (`Neon`, `Carbon`, `Argon`, `Orchestrator`, `Helium`, `Hydrogen`) and `cacheCreationTokens` (`cacheWrite`) accurately alongside a persistent offline LiteLLM rate snapshot (`globalStorageUri/litellm-pricing-cache.json`) for instant cold/offline startup.
- Exposes **Export CSV** and **Export JSON** actions in the Activity & Cost Explorer header via native `vscode.window.showSaveDialog` with secret-redacted conversation titles and CSV formula-injection neutralization.

---

## 6. Auto-Switch Safety, Policy & Concurrent Async WSL Bridge (`policy/mod.rs` & `targets/wsl_bridge.rs`)

- **Fail-Closed `agy` CLI Guard (`server` & `remote-control` Parity):** Checks host processes (reusing the preflight `ProcessEntriesSnapshot`) and all running WSL distributions concurrently via `tokio::task::JoinSet` (`--list --running --quiet` only — never booting stopped distros, cutting multi-distro latency from `O(N * timeout)` to `O(max_distro)`). Ignores IDE-embedded `--hub` / `language_server` daemons, managed `agy server` / `agy remote-control` (`start|run|serve` daemons & `stop|status|restart` management commands), and shared-server-attached clients, while failing closed whenever ANY host or WSL distro reports an unmanaged standalone/`--no-server` CLI session or `Unverifiable` probe.
- **Concurrent Unified & `antigravity-cli` WSL File-Fallback Sync:** Fans out a single-pass `stdin` credential bundle (`WslSyncBundle`, zero secrets in `argv`) concurrently across all running WSL distros via `JoinSet` to atomically update Unified (`jetski-standalone-oauth-token-unified`, `antigravity-cli/antigravity-oauth-token-unified`, `antigravity/antigravity-oauth-token-unified`, and all 4 `*-unified-session` markers), Standard (`jetski-standalone-oauth-token`, `antigravity-cli/antigravity-oauth-token`, `antigravity/antigravity-oauth-token`, `oauth_creds.json`), `google_accounts.json`, and non-clobbering `antigravity-cli/settings.json` with strict cross-slot nulling.
- **Failover Policy (`policy/mod.rs`):** Enforces threshold, minimum quota gain hysteresis (`min_gain`), 7d reserve check, and subscription tier tie-breaking alongside a 60-second extension cooldown, and powers both `recommend-fallback` and standalone `ag-switcher-core switch --auto`.
