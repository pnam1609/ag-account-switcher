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
   - *Roundtrip:* `forall token in "\\PC{1,512}", profile_id in "[a-zA-Z0-9_-]{1,64}"` -> `unseal_secret(&seal_secret(&token, &profile_id)?, &profile_id)? == token`.
   - *Nonce Uniqueness:* Two consecutive `seal_secret(&token, &profile_id)` calls produce distinct ciphertexts (`c1 != c2`).
   - *Cross-Profile Tamper Rejection:* If `id_a != id_b`, `unseal_secret(&seal_secret(&token, &id_a)?, &id_b)` MUST return `Err(_)`.
2. **Secret Redaction (`utils::redact::redact_secrets`):**
   - *Zero-Leakage:* Construct arbitrary surrounding JSON/log prose embedding realistic OAuth access tokens (`ya29.[A-Za-z0-9_-]{24,}`), refresh tokens (`1//[A-Za-z0-9_-]{24,}`), JWTs (`eyJ[A-Za-z0-9_-]{12,}\.eyJ[A-Za-z0-9_-]{12,}\.[A-Za-z0-9_-]{12,}`), Google API keys (`AIza[0-9A-Za-z_-]{35}`), and `Bearer <secret>` headers -> output NEVER contains the raw secret substring, while preserving non-secret error codes and safe email/path context.
3. **Declarative `prost` Protobuf State Sync (`codec`):**
   - *Roundtrip & Consumer Domain ToS Guard:* For arbitrary emails, access/refresh tokens, and expiry timestamps, encoding and decoding `antigravityUnifiedStateSync.oauthToken` preserves tokens/expiry accurately AND forces `is_gcp_tos == false` whenever the email belongs to a consumer domain (`@gmail.com`, `@googlemail.com`, `@outlook.com`, `@hotmail.com`, `@icloud.com`, `@yahoo.com`).
4. **Auto-Switch Failover Policy (`policy::recommend_fallback`):**
   - *Safety Invariant:* Across arbitrary vectors of `AccountProfile` entries, `recommend_fallback` NEVER selects the currently active account, a `disabled` account, a `banned` account, a `validation_blocked` account, an account whose monitored pool is `<= threshold`, or an account failing `min_gain` hysteresis.
   - *Optimality Invariant:* When `>= 1` eligible standby account exists above `threshold + min_gain` with healthy 7d reserve, the chosen candidate maximizes effective pool quota (breaking ties deterministically by subscription tier `Ultra > Pro > Plus > Free`).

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

Always exercise:
- `401 Unauthorized` / `invalid_grant` -> marks profile `validation_blocked` without crashing batch refresh.
- `403 Forbidden` -> records `is_forbidden: true`.
- `429` / `503` / malformed JSON -> preserves existing cached quota or surfaces clean `Err` with redacted message.
- Primary endpoint failure falling back cleanly to secondary endpoint (`retrieveUserQuotaSummary` -> `fetchAvailableModels`).

---

## 4. Offline SQLite `state.vscdb` & CLI Binary Contract Harness (`core/tests/cli_contract.rs`)

- **SQLite Safety Assertions (`targets::vscdb_store`):**
  1. Seed a real SQLite `ItemTable` inside `tempfile::tempdir()` with pre-existing unrelated VS Code keys (`workbench.panel.alignment`, custom extension keys) plus stale `jetskiStateSync.agentManagerInitState`.
  2. Run offline staging -> assert `.vscdb.backup` exists and matches the pre-write database byte-for-byte, unrelated keys survive untouched, `jetskiStateSync.agentManagerInitState` is deleted, and `antigravityAuthStatus` + `antigravityUnifiedStateSync.oauthToken` + `antigravityOnboarding` are written atomically.
  3. Hold an `EXCLUSIVE` transaction on a 2nd `rusqlite::Connection` to verify `SQLITE_BUSY` fails gracefully after `busy_timeout` without corrupting `ItemTable`.
- **Real Sidecar CLI Binary Contract (`env!("CARGO_BIN_EXE_ag-switcher-core")`):**
  - Spawn with `.env("AG_SWITCHER_VAULT_DIR", temp_vault.path())` and explicit `.args(["--json", ...])` (never via shell).
  - Assert every command emits exactly one valid `ResponseEnvelope` JSON line on `stdout` (`ok: true` or `ok: false` with `error.code`), writes diagnostics only to `stderr`, accepts secrets via `stdin` (`add-token`), and never echoes raw refresh/access tokens on `stdout` or `stderr`.
