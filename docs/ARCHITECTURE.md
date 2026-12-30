# Architecture — AG Account Switcher

**AG Account Switcher** (`ag-account-switcher`) uses a **Hybrid Thin-Host + Clean-Room Rust Sidecar** architecture built specifically for VS Code and Antigravity IDE. All heavyweight platform mechanics — RFC 5869 HKDF-SHA256 + AES-256-GCM AAD cryptography, native OS Keyring drivers (`windows-sys` / `security-framework`), `prost` Protobuf + transactional SQLite state synchronization, process inspection, Clean IDE Restart (`prepare-relaunch` / `finish-relaunch`), Hub RPC orchestration, and bundled SQLite conversation indexing — live in a single statically linked Rust binary (`ag-switcher-core`), while the TypeScript Extension Host (`extension/`) remains a lightweight UI and lifecycle coordinator.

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
        RELAUNCH["Detached Relaunch & Cascade Guard\nswitcher/relaunch.rs + cascade_resume.rs"]
        VAULT["HKDF + AES-256-GCM AAD Vault\nvault/mod.rs + vault/cipher.rs"]
        AUTH["PKCE S256 OAuth & CloudCode Telemetry\nauth/mod.rs + telemetry/mod.rs"]
        HUB["Pre-Mutation Safe 3-Tier Hub RPC\nswitcher/hub_rpc.rs"]
        TARGETS["Polymorphic ClientTarget Adapters\ntargets/{mod,keyring_store,vscdb_store,runtime_probe,wsl_bridge}.rs"]
        ACT["Activity Catalog\nactivity/mod.rs (bundled rusqlite)"]
    end

    WV <-->|"Typed postMessage"| EXT
    NAT <--> EXT
    EXT <-->|"execFile / spawn --json\n(shell: false · stdin secrets)"| CLI
    CLI -->|"prepare-relaunch -> finish-relaunch"| RELAUNCH
    CLI --> VAULT
    CLI --> AUTH
    CLI --> HUB
    CLI --> TARGETS
    CLI --> ACT
    RELAUNCH --> VAULT
    RELAUNCH --> TARGETS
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

## 2. Pre-Mutation `Safe` Guard & 3-Tier Hub RPC (`switcher/hub_rpc.rs` & `targets/mod.rs`)

When `Restart IDE` is toggled OFF (or during background Auto-Switch), **AG Account Switcher** coordinates live `agy --hub` adoption via a pre-mutation `Safe` guard followed by 3-Tier Hub RPC:

```mermaid
flowchart TD
    PREP["1. Refresh OAuth Grants + Verify Account\n2. Discover Live Hubs (daemon/hub_*.json + sysinfo PID check)"]
    PREGUARD{"Strategy == Safe?\nPOST /GetAllCascadeTrajectories"}
    DEFER["Return deferred = true (0 credential writes)\nExtension queues switch until thread goes idle"]
    WRITE["Pre-Write OS Keyring (Unified + Standard) + ~/.gemini/*\n(No state.vscdb writes while IDE is open in RAM)"]
    T1["Tier 1: In-Place Reload\nPOST /GetAuthStatus (poll GetUserStatus <= 6s)"]
    T1OK{"All hubs adopted\ntarget email?"}
    T2["Tier 2: Active-Thread Guard\nPOST /GetAllCascadeTrajectories"]
    RUN{"Any cascade\nRUNNING?"}
    T3["Tier 3: Clean Hub Restart\nPOST /Restart (verify respawn <= 8s)"]
    DONE["Done (0 dropped threads · stopped apps stay closed)"]

    PREP --> PREGUARD
    PREGUARD -- "Safe & cascade RUNNING" --> DEFER
    PREGUARD -- "Safe & idle (or Force)" --> WRITE --> T1 --> T1OK
    T1OK -- Yes --> DONE
    T1OK -- No --> T2 --> RUN
    RUN -- "Yes (Force)" --> T3 --> DONE
    RUN -- "No (Idle)" --> T3
```

### Key Implementation Details
- **Zero-Shell Hub Discovery:** Reads `~/.gemini/antigravity/daemon/hub_*.json` and validates PIDs against a single `sysinfo` snapshot (zero PowerShell, zero `netstat`).
- **Pre-Mutation `Safe` Guard:** `probe_pending_hubs_for_running_cascades` inspects `GetAllCascadeTrajectories` *before* mutating OS Keyring or `~/.gemini/*`, ensuring an active streaming turn never experiences mid-turn credential swaps.
- **Polymorphic `trait ClientTarget` & Running-Only Invariant (`targets/mod.rs`):**
  - `IdeClientAdapter`, `DesktopClientAdapter`, and `AgyCliAdapter` implement `ClientTarget`.
  - If Antigravity IDE or Antigravity Desktop is stopped, adapters stage offline credentials (`state.vscdb`, `app_storage.json`, Keyring) silently and return `mode: "credentials_only"` without launching any process.
  - When `agy --hub` is running and `Restart IDE` is OFF (`hub_handled == true`), `IdeClientAdapter` updates only OS Keyring and shared `~/.gemini/*` files without touching `state.vscdb` while Electron holds it in RAM.
  - Running **Antigravity Desktop `>= 2.40.0`** pre-verifies Unified keyring alignment before clean shutdown → offline credential staging → relaunch.

---

## 3. Offline-Only SQLite & `prost` State Codec (`targets/vscdb_store.rs` & `codec/mod.rs`)

While VS Code or Antigravity IDE is running, Electron's Main Process (`BaseStorageMain`) caches `globalStorage/state.vscdb` in RAM and flushes its in-memory map back to disk. **AG Account Switcher** enforces **offline-only `state.vscdb` mutation**:

1. **Offline-Only Execution Window:** `sync_offline_onboarding_stores` and `stage_profile_in_vscdb` run **exclusively while the target client is closed** — either inside `relaunch::execute_finish_relaunch` (after `workbench.action.quit` has exited RAM) or when updating a stopped client (`!running` → `mode: "credentials_only"`).
2. **Pre-Write Backup & `IMMEDIATE` Transactions:** Before opening `state.vscdb` for writes, `vscdb_store` copies the database to `state.vscdb.backup`, sets `busy_timeout(2000ms)`, and commits inside a parameterized `TransactionBehavior::Immediate` transaction.
3. **Declarative `prost` State Sync (`codec/mod.rs`):** Encodes `antigravityUnifiedStateSync.oauthToken` (`authStateWithContextSentinelKey` + `oauthTokenInfoSentinelKey`), `antigravityUnifiedStateSync.userStatus`, `cloudcode.userState`, and `antigravityUnifiedStateSync.enterprisePreferences` via declarative `#[derive(prost::Message)]` types, and deletes stale `jetskiStateSync.agentManagerInitState`.
4. **Multi-Profile & Shared-Storage Onboarding Sync:** `sync_offline_onboarding_stores` updates `ItemTable["google.google-antigravity"]["antigravity-storage"]` across default profiles, custom `User/profiles/*/globalStorage/state.vscdb`, `~/.vscode-shared/sharedStorage/state.vscdb`, and existing `app_storage.json` files.

---

## 4. HKDF-AEAD Encrypted Vault & Cross-Process Locking (`vault/mod.rs` & `vault/cipher.rs`)

- **At-Rest Encryption (`agsv3:`):** Every `access_token`, `refresh_token`, and `id_token` in `AccountProfile.grants` is encrypted with **AES-256-GCM** using a fresh 96-bit `OsRng` nonce, an **RFC 5869 HKDF-SHA256** hardware-derived key, and **AAD** binding the ciphertext to `profile.id`.
- **Bounded Cross-Process Advisory Lock (`.vault.lock`):** Atomic `OpenOptions::create_new(true)` with `3s` timeout, `15s` stale-lock recovery, RAII `AdvisoryLock`, and `0600` atomic temp-file renames.
- **Anti-Resurrection Tombstone Digests:** `remove_account` records 16-hex-char SHA-256 digests (`tombstone_digests`, capped at 200) checked inside `.vault.lock` during `quota` saves and `capture --auto`.

---

## 5. Bundled `rusqlite` Conversation Catalog (`activity/mod.rs`)

Compiles `rusqlite` with `features = ["bundled"]` (zero system `sqlite3` or native `.node` addons) to index local conversation titles and timestamps read-only for the `Activity` tab and `Activity & Cost Explorer`.

---

## 6. Coordinated Multi-IDE Clean Restart & Staggered Cascade Resume Engine (`switcher/relaunch.rs`, `cascade_resume.rs` & `targets/runtime_probe.rs`)

1. **Smart Pre-Restart Interrupt Guard (`RelaunchInterruptGuard` + `inspect-relaunch-interrupts`):** Before closing any window, the Extension Host inspects in-memory Debug sessions, running VS Code Tasks, Shell Integration executions (`>= 1.93`), and dirty buffers (only when `files.hotExit === "off"`) in `< 1ms` and merges them with a fast (`~30–60ms`) local Rust `sysinfo` scan (`inspect-relaunch-interrupts`) for active non-idle child commands running under integrated terminal shells across **all** participating open IDEs (ignoring idle shells, console helpers, and IDE LSPs, and redacting sensitive CLI flags). When idle, switching proceeds immediately with zero popup; when any active process would be interrupted, VS Code shows a native modal listing up to 4 items (`+ N more`) with **`Restart Anyway`**, **`Switch Without Restart`** (in-place Hub RPC fallback), and **`Cancel`**.
2. **Multi-Host & Per-Host Cascade Discovery (`prepare-relaunch`):** Refreshes and verifies target OAuth grants while open, resolves the Initiator's Root Electron Main Process PID plus any participating peer IDE / Desktop hosts (`VS Code`, `VS Code forks`, `Antigravity IDE`, and `Antigravity Desktop` when targeted) via a strict IDE executable allowlist (never targeting terminals or shells), partitions active `CASCADE_RUN_STATUS_RUNNING` cascade IDs per `host_root_pid` (disjoint even when two IDEs open the same workspace), writes `~/.antigravity-switcher/.relaunch.json` (`300s` TTL, zero secrets), and spawns `finish-relaunch` via Win32 `CreateProcessW` (`bInheritHandles = FALSE`, `CREATE_BREAKAWAY_FROM_JOB | CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW`) or Unix `Stdio::null()` + `process_group(0)`.
3. **2-Tier Hybrid Graceful Multi-IDE Quit (`workbench.action.quit` + Non-Destructive Fallback):**
   - The Initiator invokes `workbench.action.quit` cleanly. Once the Initiator's renderer window closes (so cancelling a Save prompt on the Initiator never disturbs peer IDEs), `finish-relaunch` broadcasts `~/.antigravity-switcher/.relaunch-peers.json` (`60s` max age, zero secrets) containing `peer_root_pids` and `peer_tree_pids`.
   - **Tier A:** Any peer IDE running `AG Account Switcher` (`ExternalSyncWatcher`) matches its `process.pid` in `O(1)` with `0ms` debounce and invokes official `workbench.action.quit` (preserving Hot Exit buffers and multi-window layouts).
   - **Tier B:** For peers without the extension (e.g., `Antigravity Desktop` or secondary profiles), `finish-relaunch` sends a non-destructive OS close signal (`WM_CLOSE` via `taskkill /PID` without `/F` on Windows; `SIGTERM` on macOS/Linux) after `900ms`. Any peer still holding an unsaved Save dialog past `25s` is safely skipped (never force-killed).
4. **Single Atomic Offline Sync & Per-Host Staggered Checkpoint Handoff (`finish-relaunch`):**
   - Once all participating hosts exit RAM, the worker runs `sync_offline_onboarding_stores` once across all closed `state.vscdb` stores, writes OS Keyring + `~/.gemini/*` (Unified + Standard slots), and stages offline `IdeClientAdapter` / `DesktopClientAdapter` stores — eliminating Welcome modals across **every** restarted IDE.
   - If `0` cascades were active, all exited hosts relaunch immediately in parallel (`0ms` stagger) via zero-handle-inheritance `start_executable_detached`.
   - If any cascades were active, because `agy --hub`'s `jetbox_summaries_store.(*Store).Init()` reads `agyhub_summaries_proto.pb` synchronously before writing `daemon/hub_<port>.json` without `--add-dir` workspace filtering, `finish-relaunch` executes **Per-Host Staggered Checkpoint Handoff**: each host launches with **only its own cascades marked `RUNNING`** (while sibling hosts' cascades are temporarily held at `IDLE` and guarded against periodic flushes from earlier-booted hubs) until its new `daemon/hub_<port>.json` registers — ensuring every active thread resumes inside its owning IDE with zero cross-IDE hijacking.

---

## 7. Auto-Switch Safety, Policy & Async WSL Bridge (`policy/mod.rs` & `targets/wsl_bridge.rs`)

- **Fail-Closed `agy` CLI Guard:** Checks host processes and running WSL distributions (`tokio::process::Command` `/proc` scan with bounded `tokio::time::timeout`, ignoring IDE-embedded `--hub` / `language_server` daemons so Remote-WSL stays unblocked) before `--auto` switches; fails closed on active standalone CLI sessions or `Unverifiable` probes.
- **Full Unified & `antigravity-cli` WSL File-Fallback Sync:** Pipes a single-pass `stdin` credential bundle (`WslSyncBundle`, zero secrets in `argv`) into running WSL distros to atomically update Unified (`jetski-standalone-oauth-token-unified`, `antigravity-cli/antigravity-oauth-token-unified`, `antigravity/antigravity-oauth-token-unified`, `antigravity-unified-session`), Standard (`jetski-standalone-oauth-token`, `antigravity-cli/antigravity-oauth-token`, `antigravity/antigravity-oauth-token`, `oauth_creds.json`), and `google_accounts.json` with strict cross-slot nulling.
- **Failover Policy (`policy/mod.rs`):** Enforces threshold, minimum quota gain hysteresis (`min_gain`), 7d reserve check, and subscription tier tie-breaking alongside a 60-second extension cooldown.
