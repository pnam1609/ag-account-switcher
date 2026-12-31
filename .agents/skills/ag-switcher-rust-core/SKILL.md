---
name: ag-switcher-rust-core
description: >-
  Use when designing, implementing, refactoring, or auditing the Rust sidecar
  (core/ -> ag-switcher-core): In-Place Hub Hot-Reconnect & staggered active-cascade
  auto-resume, Pre-Mutation Safe trajectory guard, standalone Desktop 2.40+ detached
  relaunch, HKDF + AES-256-GCM AAD Vault & cross-process locking, bundled Rusqlite/prost/Keyring
  offline credential injection, PKCE S256 OAuth2, async WSL /proc probes, and zero-panic/zero-secret Rust safety.
---

# Antigravity Account Switcher — Clean-Room Rust Core Engineering

Distilled from `microsoft/rust-guidelines` (Pragmatic Rust Guidelines), `trailofbits/skills` (`rust-review`, `insecure-defaults`), and `ag-switcher-core` invariants.

## 1. Core Architectural & Security Invariants

1. **In-Place Hub Hot-Reconnect & Active-Cascade Auto-Resume (`switcher/hub_rpc.rs`, `switcher/cascade_resume.rs`, `targets/mod.rs`, `targets/runtime_probe.rs`):**
   - **Never Close IDE Windows & Never Auto-Launch Stopped Apps:** VS Code, VS Code forks, and Antigravity IDE windows NEVER close on switch (integrated terminals, tasks, debug sessions, and unsaved files stay untouched). Stopped apps (`ide`, `classic`, `agy`) receive silent offline credential writes (`mode: "credentials_only"`) and are never auto-launched.
   - **Pre-Mutation `Safe` Guard:** Under `Safe` mode (`Auto-Switch` with `threadProtectionMode = "safe"`), discover `~/.gemini/antigravity/daemon/hub_*.json` + single `sysinfo` snapshot (zero PowerShell / `netstat`) and probe `GetAllCascadeTrajectories` *before* mutating OS Keyring or `~/.gemini/*`; if any cascade is `CASCADE_RUN_STATUS_RUNNING` (or probing fails), return `deferred = true` with zero credential mutations.
   - **Direct Child-Hub Termination & Checkpoint Auto-Resume:** On manual switch (or `Force` / idle `Auto-Switch`), snapshot `running_cascade_ids` partitioned per `host_root_pid` via `GetAllCascadeTrajectories`, write OS Keyring (`Unified` + `Standard`) + `~/.gemini/*`, directly terminate only verified child `agy --hub` / `language_server` subprocesses (**NEVER** call `GetAuthStatus` or `/Restart` RPC on an account-changing live hub, which wipes `workspaceState["lastConversationId"]` and cancels running turns), re-assert Keyring, and stamp `RUNNING` resume checkpoints in `agyhub_summaries_proto.pb` & `conversation_summaries.db` (staggered per host when 2+ open IDEs own active cascades) so `antigravity.reconnect` (plus zero-secret `.reconnect-peers.json` peer signal) reconnects in `1–2s` with `0ms` backoff without hitting Google's 3-crash-per-10-min limit.
2. **Cancellation-Safe RAII & Poison-Safe Concurrency:** Guard filesystem locks (`AdvisoryLock`) and shared state with Drop-based RAII and recover poisoned `std::sync::Mutex` locks (`unwrap_or_else(|e| e.into_inner())`).
3. **Standalone Desktop `2.40+` Relaunch, Legacy Fallback & Fail-Closed Auto-Switch (`targets/`, `targets/wsl_bridge.rs`):**
   - **Standalone `Antigravity Desktop >= 2.40.0` (`classic`):** When running, pre-verify Unified keyring grant alignment, perform clean shutdown (with ancestor self-termination protection) -> offline `state.vscdb` + onboarding sync -> zero-handle-inheritance `CreateProcessW` (`bInheritHandles = FALSE`, `DETACHED_PROCESS | CREATE_BREAKAWAY_FROM_JOB`; Unix `Stdio::null()` + `process_group(0)`) relaunch (`start_executable_detached`). Legacy IDE `<= 2.5` uses descendant `language_server` Hot-Switch (`<= 15s`).
   - **Fail-Closed Auto-Switch:** Abort `--auto` switches when any standalone `agy` CLI runs on host or WSL (`targets/wsl_bridge.rs` async `/proc` probe, including `Unverifiable`) + enforce 60s cooldown.
4. **HKDF-AEAD Encrypted Vault & Anti-Resurrection (`vault/mod.rs`, `vault/cipher.rs`):**
   - Encrypt all OAuth tokens at rest with **HKDF-SHA256 (RFC 5869) + AES-256-GCM** (`agsv3:`, fresh 96-bit `OsRng` nonce per write, profile-bound AAD).
   - Serialize mutations under `.vault.lock` (`OpenOptions::create_new(true)`, `3s` timeout, `15s` stale lock recovery, RAII `AdvisoryLock`) + atomic `.<name>.tmp.<uuid>` rename (`0600` on Unix).
   - Check `tombstone_digests` **inside the vault lock** so in-flight quota/auto-capture calls never resurrect deleted accounts.
5. **Offline-Only SQLite, `prost` Codec & `compositeTokenStorage` Keyring Fidelity (`targets/vscdb_store.rs`, `codec/mod.rs`, `targets/keyring_store.rs`):**
   - Mutate `state.vscdb` (`stage_profile_in_vscdb`, `sync_offline_onboarding_stores`) **strictly while the target client is closed** (`!running` -> `credentials_only` or standalone Desktop `2.40+` post-exit), never against a running IDE whose Electron `BaseStorageMain` caches `state.vscdb` in RAM. Always copy `.vscdb.backup` first, set `busy_timeout(2000ms)`, use `IMMEDIATE` transactions, encode Protobuf state via `prost`, clear stale `jetskiStateSync.agentManagerInitState`, and sync nested `google.google-antigravity["antigravity-storage"]` across profiles and `~/.vscode-shared`.
   - Enforce strict slot isolation for `agy 1.6.5+` `compositeTokenStorage`: `gemini:antigravity-unified` is hard-bound to `884354919052-...` whenever `"token"` is non-null, while `gemini:antigravity` is hard-bound to `1071006060591-...`. Switching to a Standard-only account MUST write `{"token": null, "aicode_scope_sign_out_attempted_at": ...}` to `gemini:antigravity-unified` and remove `~/.gemini/antigravity-unified-session`; switching to a Unified-only account MUST write `{"token": null}` to `gemini:antigravity`.
6. **Zero Secret Leakage & Channel Separation:**
   - `stdout` emits **only** `ResponseEnvelope<T>` JSON (or documented NDJSON events for `oauth-login`); all `tracing` diagnostics go strictly to `stderr`; never emit secrets in `protocol.rs` or `.reconnect-peers.json`.
   - Read sensitive runtime inputs (`add-token`, manual OAuth callback) from `stdin`, NEVER CLI `argv`, and pipe clipboard tokens directly via child `stdin` (`copy-token`).
   - Redact tokens/headers/JWTs via `utils::redact::redact_secrets` on every error path and log message.

## 2. Idiomatic Rust, Async Runtime & Memory Discipline

- **Never Block Tokio Worker Threads (`trailofbits/rust-review:ASYNCBLOCK`):** Offload synchronous disk/SQLite/process calls (`rusqlite::Connection`, `sysinfo` scans, OS Keyring I/O) via `tokio::task::spawn_blocking` whenever invoked from async contexts.
- **Avoid Scrutinee Double-Lock Deadlocks (`trailofbits/rust-review:DLOCK`):** Never place an unbound `m.lock()` temporary inside an `if let` / `match` / `while let` scrutinee.
- **Zero-Panic Arithmetic & UTF-8 Slicing (`trailofbits/rust-review:UNWRAP, ARITHOFL, STRSLICE`):**
  - Ban `.unwrap()`, `.expect()`, and `println!` in non-test library code.
  - Use `usize::try_from` + `checked_add` + `.get(start..end)` on binary slices, `.is_char_boundary(idx)` / `.get(..idx)` before UTF-8 string slicing, and validate identifiers (`ensure_safe_identifier`) before `Path::join`.
- **Loopback & PKCE OAuth Discipline (`auth/mod.rs`):** Bind local OAuth callback listeners strictly to `127.0.0.1`, enforce PKCE `S256` + CSRF `state`, and shut down immediately once the code is received or timed out.
- **Cross-Platform Build Hygiene (`6` Targets):** Keep `rusqlite` (`bundled`), `reqwest` (`rustls-tls`), `prost`, `windows-sys` (Windows), and `security-framework` (macOS) clean of external OpenSSL/C-sysroot dependencies so all 6 targets compile cleanly.

## 3. Verification Gate (Mandatory Before Claiming Completion)

```bash
cd core && cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test
```

## 4. On-Demand References (Load Only What You Need)

| Task | Load Reference |
| :--- | :--- |
| In-Place Hub Hot-Reconnect (`hub_rpc`, `cascade_resume`), Pre-Mutation `Safe` guard, Desktop `2.40+` detached relaunch, `trait ClientTarget`, async WSL guard | [references/async-proxy-and-hub-rpc.md](./references/async-proxy-and-hub-rpc.md) |
| HKDF-AEAD Vault, `.vault.lock`, `rusqlite` + `prost` safety, OS Keyring Unified/Standard rules, redaction | [references/vault-sqlite-and-systems-security.md](./references/vault-sqlite-and-systems-security.md) |
