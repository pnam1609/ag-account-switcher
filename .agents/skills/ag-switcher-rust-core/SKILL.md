---
name: ag-switcher-rust-core
description: >-
  Use when designing, implementing, refactoring, or auditing the Rust sidecar
  (core/ -> ag-switcher-core): Per-Window Adaptive Hub Switch & staggered active-cascade
  auto-resume, non-closing Desktop hot-switch, HKDF + AES-256-GCM AAD Vault & cross-process locking, bundled Rusqlite/prost/Keyring
  offline credential injection, PKCE S256 OAuth2, async WSL /proc probes, and zero-panic/zero-secret Rust safety.
---

# Antigravity Account Switcher — Clean-Room Rust Core Engineering

Distilled from `microsoft/rust-guidelines` (Pragmatic Rust Guidelines), `trailofbits/skills` (`rust-review`, `insecure-defaults`), and `ag-switcher-core` invariants.

## 1. Core Architectural & Security Invariants

1. **Per-Window Adaptive Switch & Active-Cascade Auto-Resume (`switcher/hub_rpc.rs`, `switcher/cli_server.rs`, `switcher/cascade_resume.rs`, `targets/mod.rs`, `targets/runtime_probe.rs`):**
   - **Never Close Application Windows & Never Auto-Launch Stopped Apps:** VS Code, VS Code forks, Antigravity IDE, and Antigravity Desktop windows NEVER close on switch (integrated terminals, tasks, debug sessions, and unsaved files stay untouched). Stopped apps (`ide`, `classic`, `agy`) receive silent offline credential writes (`mode: "credentials_only"`) and are never auto-launched.
   - **Per-Window Case 1 (Active) vs Case 2 (Idle) Isolation:** Discover `~/.gemini/antigravity/daemon/hub_*.json` + single `sysinfo` snapshot (zero PowerShell / `netstat`), partition open IDE project windows (`HubHostKind::IdeWindow`) and `Antigravity Desktop` (`HubHostKind::DesktopApp`) independently by `window_host_pid`, snapshot `running_cascade_ids` per host, and write OS Keyring (`Unified` + `Standard` with `aicode_scope_sign_out_attempted_at`) + `~/.gemini/*` (including all 4 per-slot `*-unified-session` markers). Idle hosts (`Case 2`) switch in-place via `GetAuthStatus` (`<= 1.5s`, `0` hub kills, `0` AG restarts). Active-thread hosts (`Case 1`) never call `GetAuthStatus`; instead they directly terminate only that host's child `agy --hub` / `language_server` (passing self-restart exit code `42` for `DesktopApp` so `AG App` respawns at `0ms` with `0` crash-counter increments), re-assert Keyring, guard staggered `RUNNING` checkpoints across `agyhub_summaries_proto.pb` & `conversation_summaries.db`, and trigger IDE `antigravity.reconnect` only for Case 1 `IdeWindow` hosts (`initiator_reconnect_required` + per-window `.reconnect-peers.json`, excluding `DesktopApp`).
2. **Cancellation-Safe RAII & Poison-Safe Concurrency:** Guard filesystem locks (`AdvisoryLock`) and shared state with Drop-based RAII and recover poisoned `std::sync::Mutex` locks (`unwrap_or_else(|e| e.into_inner())`).
3. **Zero-Interrupt Desktop (`classic`) & `agy` CLI (`Shared Server`) + Fail-Closed Auto-Switch (`switcher/cli_server.rs`, `targets/`, `targets/wsl_bridge.rs`):**
   - **Standalone `Antigravity Desktop` (`classic` `v2.42+`):** Handled via `hub_rpc.rs` (`desktop_outcome`, always Sync All alongside IDE hubs) so `DesktopClientAdapter` never double-kills a newly respawned `AG App` `language_server` (falling back to exit-code-`42` child `language_server` recycling only for legacy pre-hub Desktop builds).
   - **`agy` CLI `Shared Server` (`cli-server.json`):** Non-destructively provision `"sharedServer": "auto-start"` in `~/.gemini/antigravity-cli/settings.json` (Host + WSL2 when `sharedServer` is absent and `cli_auto_shared_server` is enabled). Switch idle `cli-server.json` daemons in-place via `GetAuthStatus` (`Case 2`) and hot-restart active-turn daemons (`Case 1`) by verifying `exePath`, force-terminating the daemon PID, stamping `RUNNING` into `jetbox_summaries_proto.pb` & `conversation_summaries.db`, and spawning `agy server start` so open TUIs auto-reconnect (`tryRediscover`).
   - **Fail-Closed Auto-Switch:** Allow `--auto` switches to seamlessly switch & resume `Shared Server` CLI sessions, while aborting fail-closed whenever any unmanaged `agy --no-server` / embedded standalone CLI runs on host or WSL (`targets/wsl_bridge.rs` async `/proc` probe, including `Unverifiable`) + 60s cooldown.
4. **HKDF-AEAD Encrypted Vault & Anti-Resurrection (`vault/mod.rs`, `vault/cipher.rs`):**
   - Encrypt all OAuth tokens at rest with **HKDF-SHA256 (RFC 5869) + AES-256-GCM** (`agsv3:`, fresh 96-bit `OsRng` nonce per write, profile-bound AAD).
   - Serialize mutations under `.vault.lock` (`OpenOptions::create_new(true)`, `3s` timeout, `15s` stale lock recovery, RAII `AdvisoryLock`) + atomic `.<name>.tmp.<uuid>` rename (`0600` on Unix).
   - Check `tombstone_digests` **inside the vault lock** so in-flight quota/auto-capture calls never resurrect deleted accounts.
5. **Offline-Only SQLite, `prost` Codec & `compositeTokenStorage` Keyring Fidelity (`targets/vscdb_store.rs`, `codec/mod.rs`, `targets/keyring_store.rs`):**
   - Mutate `state.vscdb` (`stage_profile_in_vscdb`, `sync_offline_onboarding_stores`) **strictly while the target client is closed** (`!running` -> `credentials_only`), never against a running IDE or Desktop process whose Electron `BaseStorageMain` caches `state.vscdb` in RAM. Always copy `.vscdb.backup` first, set `busy_timeout(2000ms)`, use `IMMEDIATE` transactions, encode Protobuf state via `prost`, clear stale `jetskiStateSync.agentManagerInitState`, and sync nested `google.google-antigravity["antigravity-storage"]` across profiles and `~/.vscode-shared`.
   - Enforce strict slot isolation for `agy 1.6.5+` `compositeTokenStorage`: `gemini:antigravity-unified` is hard-bound to `884354919052-...` whenever `"token"` is non-null, while `gemini:antigravity` is hard-bound to `1071006060591-...`. Switching to a Standard-only account MUST write `{"token": null, "aicode_scope_sign_out_attempted_at": ...}` to `gemini:antigravity-unified` and remove all 4 `~/.gemini/*-unified-session` markers; switching to a Unified-only account MUST write `{"token": null}` to `gemini:antigravity`.
6. **Zero Secret Leakage & Channel Separation:**
   - `stdout` emits **only** `ResponseEnvelope<T>` JSON (or documented NDJSON events for `oauth-login`); all `tracing` diagnostics go strictly to `stderr`; never emit secrets in `protocol.rs` or `.reconnect-peers.json`.
   - Read sensitive runtime inputs (`add-token`, manual OAuth callback) from `stdin`, NEVER CLI `argv`, and pipe clipboard tokens directly via child `stdin` (`copy-token`).
   - Redact tokens/headers/JWTs via `utils::redact::redact_secrets` on every error path and log message.
7. **CloudCode Upstream Protocol & Multi-Endpoint Fallback Fidelity (`spec/mod.rs`, `telemetry/mod.rs`, `sandbox.rs`):**
   - Never include internal Googler `.sandbox.googleapis.com` hosts in consumer endpoint lists (`CLOUDCODE_*_ENDPOINTS` must target production `daily-cloudcode-pa.googleapis.com` and `cloudcode-pa.googleapis.com` only).
   - In multi-endpoint fallback loops, non-`VALIDATION_REQUIRED` / non-`TOS_VIOLATION` `403` responses or `5xx`/transport failures on a non-final endpoint MUST fall through to remaining production endpoints before returning terminal `Forbidden`.
   - Inspect `v1internal:loadCodeAssist` for `403 VALIDATION_REQUIRED` and `ineligibleTiers[].reasonCode == "VALIDATION_REQUIRED"` (`validationUrl`) symmetrically with `retrieveUserQuotaSummary`, and preserve multi-endpoint fallback chains (`>= 2` loopback paths) inside `sandbox.rs` test overrides.

## 2. Idiomatic Rust, Async Runtime & Memory Discipline

- **Never Block Tokio Worker Threads (`trailofbits/rust-review:ASYNCBLOCK`):** Offload synchronous disk/SQLite/process calls (`rusqlite::Connection`, `sysinfo` scans, OS Keyring I/O) via `tokio::task::spawn_blocking` whenever invoked from async contexts.
- **Avoid Scrutinee Double-Lock Deadlocks (`trailofbits/rust-review:DLOCK`):** Never place an unbound `m.lock()` temporary inside an `if let` / `match` / `while let` scrutinee.
- **Zero-Panic Arithmetic & UTF-8 Slicing (`trailofbits/rust-review:UNWRAP, ARITHOFL, STRSLICE`):**
  - Ban `.unwrap()`, `.expect()`, and `println!` in non-test library code.
  - Use `usize::try_from` + `checked_add` + `.get(start..end)` on binary slices, `.is_char_boundary(idx)` / `.get(..idx)` before UTF-8 string slicing, and validate identifiers (`ensure_safe_identifier`) before `Path::join`.
- **Loopback & PKCE OAuth Discipline (`auth/mod.rs`):** Bind local OAuth callback listeners strictly to `127.0.0.1`, enforce PKCE `S256` + CSRF `state`, and shut down immediately once the code is received or timed out.
- **Cross-Platform Build & Foreign-`#[cfg]` Clippy Hygiene (`6` Targets):** Keep `rusqlite` (`bundled`), `reqwest` (`rustls-tls`), `prost`, `windows-sys` (Windows), and `security-framework` (macOS) clean of external OpenSSL/C-sysroot dependencies so all 6 targets compile cleanly. Because host `cargo clippy` does NOT lint non-host `#[cfg(target_os = "...")]` / `#[cfg(unix)]` / `#[cfg(windows)]` blocks (`targets/keyring_store.rs`, `targets/runtime_probe.rs`, `utils/clipboard.rs`, `targets/wsl_bridge.rs`), manually audit every edited foreign `#[cfg]` block for `clippy::collapsible_str_replace`, `clippy::needless_return`, `unused_imports`, `dead_code`, and `#[cfg]`-mismatched imports before pushing.

## 3. Verification Gate (Mandatory Before Claiming Completion)

```bash
cd core && cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test
```

## 4. On-Demand References (Load Only What You Need)

| Task | Load Reference |
| :--- | :--- |
| Per-Window Adaptive Hub Switch (`hub_rpc`, `cascade_resume`), non-closing Desktop hot-switch, `trait ClientTarget`, async WSL guard | [references/async-proxy-and-hub-rpc.md](./references/async-proxy-and-hub-rpc.md) |
| HKDF-AEAD Vault, `.vault.lock`, `rusqlite` + `prost` safety, OS Keyring Unified/Standard rules, redaction | [references/vault-sqlite-and-systems-security.md](./references/vault-sqlite-and-systems-security.md) |
