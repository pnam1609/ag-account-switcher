# Rust Deep Unit Testing, `proptest` Invariants & Loopback Fault-Injection Patterns

Distilled from `trailofbits/skills:property-based-testing`, `trailofbits/skills:harness-writing`, and `microsoft/rust-guidelines`.

---

## 1. Where to Place New Rust Tests

- **Module-internal private helpers:** Inline `#[cfg(test)] mod tests` at the bottom of `core/src/<module>.rs`.
- **Cross-module workflows, property-based suites, and binary CLI contracts:** Dedicated integration files under `core/tests/*.rs` importing `ag_switcher_core::*` or invoking `env!("CARGO_BIN_EXE_ag-switcher-core")`. Placing cross-cutting suites in `core/tests/` verifies public crate boundaries cleanly and minimizes merge conflicts on large source files.

---

## 2. Property-Based Testing Patterns (`proptest`)

Add `proptest` strictly under `[dev-dependencies]` in `core/Cargo.toml` (zero impact on release binary size or supply chain). Focus properties on **system invariants** rather than re-implementing the function in the test:

1. **AEAD Vault Cipher & Profile-Bound AAD (`vault::cipher`):**
   - *Roundtrip:* `forall token in "\\PC{1,512}", profile_id in "[a-zA-Z0-9_-]{1,64}"` -> `open_secret(&seal_secret(&token, &profile_id)?, &profile_id)? == token`.
   - *Nonce Uniqueness:* Two consecutive `seal_secret(&token, &profile_id)` calls produce distinct ciphertexts (`c1 != c2`).
   - *Cross-Profile Tamper Rejection:* If `id_a != id_b`, `open_secret(&seal_secret(&token, &id_a)?, &id_b)` MUST return `Err(_)`.
2. **Secret Redaction Parity (`utils::redact::redact_secrets` === `extension/src/utils/redact.ts`):**
   - *Zero-Leakage & Cross-Language Parity:* Construct arbitrary surrounding JSON/log prose embedding realistic OAuth access tokens (`ya29.[A-Za-z0-9_-]{24,}`), refresh tokens (`1//[A-Za-z0-9_-]{24,}`), JWTs (`eyJ[A-Za-z0-9_-]{12,}\.eyJ[A-Za-z0-9_-]{12,}\.[A-Za-z0-9_-]{12,}`), Google OAuth client secrets (`GOCSPX-[A-Za-z0-9_-]{16,}`), Google API keys (`AIza[0-9A-Za-z_-]{35}`), `sk-*`/`agk_*` keys, `Bearer <secret>` headers, and `client_secret`/`refresh_token`/`access_token`/`id_token`/`csrf_token`/`api_key`/`admin_token` key-values -> output in **both** Rust and TS NEVER contains raw secrets while preserving safe error codes and email/path context.
3. **Declarative `prost` Protobuf State Sync (`codec`):**
   - *Roundtrip & Consumer Domain ToS Guard:* For arbitrary emails, access/refresh tokens, and expiry timestamps, encoding and decoding `antigravityUnifiedStateSync.oauthToken` preserves tokens/expiry accurately AND forces `is_gcp_tos == false` whenever the email belongs to a consumer domain (`@gmail.com`, `@googlemail.com`, `@outlook.com`, `@hotmail.com`, `@icloud.com`, `@yahoo.com`).
4. **Auto-Switch Failover Policy (`policy::select_failover_candidate` / `select_failover_candidate_with_live_pct`):**
   - *Safety Invariant:* Across arbitrary vectors of `AccountProfile` entries, `select_failover_candidate` NEVER selects the currently active account, a `disabled` account, a `banned` account, a `validation_blocked` account, an expired/revoked account, an account whose monitored pool is `<= threshold`, or an account failing `min_gain` hysteresis.
   - *Optimality Invariant:* When `>= 1` eligible standby account exists above `threshold + min_gain` with healthy 7d reserve, the chosen candidate maximizes `(primary_5h, reserve_7d, secondary_5h, tier_priority)` (breaking tier ties deterministically by `Ultra > Enterprise/Team > Pro > Plus > Free`).

---

## 3. Async Loopback HTTP Mock Pattern (`127.0.0.1:0` — Zero External Network)

When testing `telemetry`, `auth`, or `switcher::hub_rpc`, bind a lightweight `tokio::net::TcpListener::bind("127.0.0.1:0")` serving scripted HTTP responses (`200`, `401`, `403`, `429`, `500`, truncated body, or artificial delay):

```rust
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

async fn spawn_scripted_http(status_line: &'static str, body: &'static str) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind loopback");
    let addr = listener.local_addr().expect("local addr");
    tokio::spawn(async move {
        if let Ok((mut socket, _)) = listener.accept().await {
            let mut buf = [0u8; 4096];
            let _ = socket.read(&mut buf).await;
            let resp = format!(
                "HTTP/1.1 {status_line}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = socket.write_all(resp.as_bytes()).await;
        }
    });
    format!("http://{addr}")
}
```

Always exercise distinct upstream failure semantics with authentic wire schemas (never conflating them!):
- OAuth `/token` `400 invalid_grant` (or `401 Unauthorized` persisting after forced token-refresh retry) -> records expired/revoked grant state (`S8`, requiring OAuth re-auth and excluding the account from `recommend_fallback`, NEVER silently retaining stale healthy quota or conflating with CloudCode `validation_blocked`) without crashing batch refresh.
- CloudCode `403` with `google.rpc.ErrorInfo` `reason: "VALIDATION_REQUIRED"` + `metadata.validation_url` -> marks `validation_blocked: true` (`S6`) and extracts/propagates `validation_url` through `protocol.rs`.
- CloudCode `403` `TOS_VIOLATION` / `SUBSCRIPTION_REQUIRED` / generic `403 Forbidden` -> marks `banned` / `is_forbidden: true` (`S7`) and preserves `forbidden_reason` even when `profile.quota` was `None`.
- `429` / `503` / malformed JSON -> preserves existing cached quota or surfaces clean `Err` with redacted message; when primary `retrieveUserQuotaSummary` returns `503` and `fetchAvailableModels` succeeds (`200`), clears stale `validation_blocked`/`banned` flags and populates card-consumable quota groups/models across `protocol.rs`.

---

## 4. Offline/Read-Only SQLite, Legacy Vault Migration & All-15 CLI Binary Contract Harness (`core/tests/cli_contract.rs`)

- **SQLite Offline-Write & Strict Read-Only Probe Assertions (`targets::vscdb_store` & `activity`):**
  1. Seed a real SQLite `ItemTable` inside `tempfile::tempdir()` with pre-existing unrelated VS Code keys (`workbench.panel.alignment`, custom extension keys) plus stale `jetskiStateSync.agentManagerInitState` (and also test a fresh `0`-byte `state.vscdb` lacking `ItemTable`).
  2. Run offline staging -> assert `.vscdb.backup` exists and matches the pre-write database byte-for-byte (never overwritten by subsequent no-op onboarding sync), unrelated keys survive untouched, `jetskiStateSync.agentManagerInitState` is deleted, and `antigravityAuthStatus` + `antigravityUnifiedStateSync.oauthToken` + `antigravityOnboarding` are written atomically.
  3. Hold an `EXCLUSIVE` transaction on a 2nd `rusqlite::Connection` to verify `SQLITE_BUSY` fails gracefully after `busy_timeout`, AND verify every read-only SQLite probe (`open_vscdb_readonly` on live IDEs, `conv-catalog` on `conversation_summaries.db`, and `cascade_resume::read_authoritative_trajectory_meta` on `conversations/<id>.db`) uses `OpenFlags::SQLITE_OPEN_READ_ONLY` **strictly without falling back to read-write `Connection::open`**.
- **Legacy Vault Migration & Backup Integrity (`vault`):**
  - Exercise `ags_enc_v2_` -> `agsv3:` automatic upgrade, duplicate-email reconciliation under `.vault.lock`, and atomic pre-lock rejection of foreign-machine encrypted backup archives (`import-backup` fails cleanly without touching existing profiles).
- **Real Sidecar CLI Binary Contract Across All 15 Subcommands (`env!("CARGO_BIN_EXE_ag-switcher-core")`):**
  - Spawn with `.env_remove("AG_SWITCHER_VAULT_DIR").env_remove("AG_SWITCHER_SANDBOX_USE_REAL_KEYRING").env("AG_SWITCHER_SANDBOX_ROOT", temp_sandbox.path())` (+ `.env("AG_SWITCHER_TEST_GOOGLE_BASE_URL", loopback_url)` for OAuth/quota commands — always clear inherited `AG_SWITCHER_VAULT_DIR` and `AG_SWITCHER_SANDBOX_USE_REAL_KEYRING` so `<sandbox>/vault` and `<sandbox>/keyring/*.wire` are used, and never use `AG_SWITCHER_VAULT_DIR` alone for commands touching Keyring, `~/.gemini/*`, `hub_*.json`, `state.vscdb`, clipboard, or network!) and explicit `.args(["--json", ...])` across all 15 subcommands (`ping`, `status --passive`, `hub-status`, `recommend-fallback`, `conv-catalog`, `list`, `remove`, `copy-token`, `oauth-login` incl. manual `stdin` callback, `add-token`, `capture --auto`, `switch`, `quota`, `export-backup`, `import-backup`), plus `--help` parity check confirming every subcommand is listed.
  - Assert every `--json` command emits one valid `ResponseEnvelope` line on `stdout`, logs only to `stderr`, accepts secrets strictly via `stdin`, and leaks zero raw tokens on `stdout` or `stderr`.
