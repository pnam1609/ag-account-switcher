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

## 2. Pre-Mutation `Safe` Guard, Hub Hot-Reconnect & Active-Cascade Auto-Resume (`switcher/hub_rpc.rs`, `switcher/cascade_resume.rs` & `targets/mod.rs`)

**AG Account Switcher** switches accounts inside open VS Code, VS Code forks, and Antigravity IDE windows **without closing editor windows or interrupting integrated terminals, tasks, or debug sessions**:

```mermaid
flowchart TD
    PREP["1. Refresh OAuth Grants + Verify Account\n2. Discover Live Hubs (daemon/hub_*.json + sysinfo PID check)"]
    PREGUARD{"Strategy == Safe?\nPOST /GetAllCascadeTrajectories"}
    DEFER["Return deferred = true (0 credential writes)\nExtension queues switch until thread goes idle"]
    SNAP["Snapshot running_cascade_ids per host_root_pid\n(Read-only GetAllCascadeTrajectories · <= 800ms)"]
    WRITE["Write OS Keyring (Unified + Standard) + ~/.gemini/*\n(No state.vscdb writes while IDE is open in RAM)"]
    KILL["Terminate Only Child agy --hub / language_server Subprocesses\n(Never call GetAuthStatus on old hub -> preserves lastConversationId)"]
    CKPT["Re-assert Keyring + Stamp RUNNING Checkpoints\n(cascade_resume.rs · staggered per host when 2+ IDEs run active turns)"]
    RECONN["Extension Invokes antigravity.reconnect (+ .reconnect-peers.json)\n0ms Backoff · Reopens Open Chat Thread · Auto-Resumes Active Turn"]

    PREP --> PREGUARD
    PREGUARD -- "Safe & cascade RUNNING" --> DEFER
    PREGUARD -- "Safe & idle (or Force / Manual)" --> SNAP --> WRITE --> KILL --> CKPT --> RECONN
```

### Why Direct Subprocess Hot-Reconnect Preserves Both the Open Thread & Running Turns
1. **Zero-Shell Hub Discovery:** Reads `~/.gemini/antigravity/daemon/hub_*.json` and validates PIDs against a single `sysinfo` snapshot (zero PowerShell, zero `netstat`).
2. **Pre-Mutation `Safe` Guard:** Under `SwitchStrategy::Safe` (background Auto-Switch when `threadProtectionMode == "safe"`), `probe_pending_hubs_for_running_cascades` inspects `GetAllCascadeTrajectories` *before* mutating OS Keyring or `~/.gemini/*`, queueing background switches until active turns go idle.
3. **Never Calling `GetAuthStatus` on Account Changes:** Calling `GetAuthStatus` on a live `agy --hub` after changing OS Keyring triggers `replaceSessionLocked -> CancelAllModelAPISessions()` (marking running turns `IDLE` on disk) and increments `SessionGeneration` while the chat iframe is live (causing Google's router to rewrite `/c/<cascadeId>` to `"/"` and erase `workspaceState["lastConversationId"]`). Terminating the child `agy --hub` subprocess directly bypasses both destructive paths:
   - `google.google-antigravity` transitions its iframe straight to `"Reconnecting..."` (`about:blank`), leaving `workspaceState["lastConversationId"]` intact so the recovered webview mounts directly back onto `/c/<lastConversationId>` (never kicking the user back to Home `/`).
   - `cascade_resume.rs` stamps authoritative `CASCADE_RUN_STATUS_RUNNING` checkpoints into `agyhub_summaries_proto.pb` and `conversation_summaries.db` while the old hub is down (and staggers per `host_root_pid` when multiple open IDEs run active turns simultaneously so `jetbox_summaries_store.(*Store).Init()` never hijacks sibling threads), allowing `ResumeConversationsFromRestart()` on the newly spawned hub to continue in-progress AI turns automatically on the new account.
   - *(Note: Because Electron caches `state.vscdb` in RAM while the IDE stays open, Antigravity's one-time Welcome prompt may appear on top of the thread when switching to a different email; dismissing it leaves the user directly inside the active conversation.)*
4. **Instant `0ms`-Backoff Reconnect (`antigravity.reconnect` + `.reconnect-peers.json`):** Immediately after `ag-switcher-core` recycles the child hub, `SwitcherController` invokes `vscode.commands.executeCommand('antigravity.reconnect')` (and broadcasts an ephemeral zero-secret `.reconnect-peers.json` signal to any open peer IDE running `AG Account Switcher`), cancelling Google's `[1s, 3s, 9s]` crash backoff timer and bypassing its 3-crashes-per-10-minutes recovery limit.
5. **Polymorphic `trait ClientTarget` & Running-Only Invariant (`targets/mod.rs`):**
   - `IdeClientAdapter`, `DesktopClientAdapter`, and `AgyCliAdapter` implement `ClientTarget`.
   - Stopped clients (`!running`) receive offline credential updates (`state.vscdb`, `app_storage.json`, Keyring) silently and return `mode: "credentials_only"` without launching any process.
   - Running **Antigravity Desktop `>= 2.40.0`** (standalone desktop app, `classic`) pre-verifies Unified keyring alignment before clean shutdown → offline credential staging → zero-handle-inheritance relaunch (`CreateProcessW` `bInheritHandles = FALSE` with `DETACHED_PROCESS | CREATE_BREAKAWAY_FROM_JOB`).

---

## 3. Offline-Only SQLite & `prost` State Codec (`targets/vscdb_store.rs` & `codec/mod.rs`)

While VS Code or Antigravity IDE is running, Electron's Main Process (`BaseStorageMain`) caches `globalStorage/state.vscdb` in RAM and flushes its in-memory map back to disk. **AG Account Switcher** enforces **offline-only `state.vscdb` mutation**:

1. **Offline-Only Execution Window:** `sync_offline_onboarding_stores` and `stage_profile_in_vscdb` run **exclusively while the target client is closed** — when updating a stopped client (`!running` → `mode: "credentials_only"`) or during standalone `Antigravity Desktop >= 2.40.0` restart after Desktop exits.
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

## 6. Auto-Switch Safety, Policy & Async WSL Bridge (`policy/mod.rs` & `targets/wsl_bridge.rs`)

- **Fail-Closed `agy` CLI Guard:** Checks host processes and running WSL distributions (`tokio::process::Command` `/proc` scan with bounded `tokio::time::timeout`, ignoring IDE-embedded `--hub` / `language_server` daemons so Remote-WSL stays unblocked) before `--auto` switches; fails closed on active standalone CLI sessions or `Unverifiable` probes.
- **Full Unified & `antigravity-cli` WSL File-Fallback Sync:** Pipes a single-pass `stdin` credential bundle (`WslSyncBundle`, zero secrets in `argv`) into running WSL distros to atomically update Unified (`jetski-standalone-oauth-token-unified`, `antigravity-cli/antigravity-oauth-token-unified`, `antigravity/antigravity-oauth-token-unified`, `antigravity-unified-session`), Standard (`jetski-standalone-oauth-token`, `antigravity-cli/antigravity-oauth-token`, `antigravity/antigravity-oauth-token`, `oauth_creds.json`), and `google_accounts.json` with strict cross-slot nulling.
- **Failover Policy (`policy/mod.rs`):** Enforces threshold, minimum quota gain hysteresis (`min_gain`), 7d reserve check, and subscription tier tie-breaking alongside a 60-second extension cooldown.
