---
name: ag-switcher-unit-testing
description: >-
  Use immediately after writing new code, fixing bugs, or modifying existing
  logic in Rust (`core/`) or TypeScript (`extension/`) to author deep unit
  tests, property-based invariant tests (`proptest`), and real sidecar CLI/IPC
  contract tests, or to safely migrate outdated unit tests without weakening
  assertions in AG Account Switcher (`ag-account-switcher`).
---

# AG Account Switcher — Deep Unit Testing, Property Fuzzing & Test Migration

Distilled from `trailofbits/skills` (`property-based-testing`, `harness-writing`, `sharp-edges`, `post-patch-validation`), `obra/superpowers` (`test-driven-development`, `verification-before-completion`), and `microsoft/rust-guidelines` (`M-TAUTOLOGICAL-TESTS`).

**Core Principle:** Untested branches are latent production bugs, and a unit test that passes when the production guard is broken is worse than no test at all. Pair this skill (`1` slot) with your active domain skill (`ag-switcher-rust-core` or `ag-switcher-architecture`).

## 1. Iron Laws of Post-Code Unit Testing

1. **100% Diff-Branch Coverage (Happy + Error + Boundary):** Inspect `git diff` for every touched file. Every new or modified function, `match` arm, `Result::Err` / `Option::None` fallback, CLI flag, or IPC message MUST have automated tests covering: (a) nominal valid input, (b) hostile/malformed/error input (`401`/`403`/`429`/`500`, `SQLITE_BUSY`, timeout, invalid UTF-8/JSON), and (c) exact numeric/length boundaries (`min-1`, `min`, `max`, `max+1`).
2. **Safe Test Migration When Logic Intentionally Changes (Zero Sabotage):**
   - When modifying production logic breaks an existing test, first diagnose **why**:
     - **Case A — Intentional Contract Change:** Update the test's setup and expected value to assert the **new exact contract** at equal or stricter specificity, and add a test for the new edge behavior.
     - **Case B — Unintended Regression of a Core Invariant:** **DO NOT edit the test.** Fix the production code!
   - **Forbidden Shortcuts:** NEVER delete failing assertions, add `#[ignore]` / `.skip`, replace `assert_eq!(actual, expected)` with `assert!(res.is_ok())` / `let _ = ...`, or relax security/redaction checks just to get a green build (`TST-002`).
3. **Anti-Tautology Proof (`RED -> GREEN` Sanity):**
   - Never mock the function under test and assert the mock's own return value (`M-TAUTOLOGICAL-TESTS`).
   - Verify every new bugfix or guard UT is **falsifiable**: confirm that reverting or inverting the new production condition causes the new UT to **FAIL (`RED`)**, and restoring it causes **PASS (`GREEN`)**.
4. **Strict Sandbox Isolation & Determinism (`Zero Host Pollution`):**
   - Never read or write the developer's real `~/.antigravity-switcher/`, live `state.vscdb`, real OS Keyring slots, or external internet hosts in unit/integration tests.
   - Always isolate filesystem state inside `tempfile::tempdir()` / `os.tmpdir()` (setting `AG_SWITCHER_VAULT_DIR`), inject mock `SecretStoreBackend` / clipboard sinks, and bind local mock HTTP servers to `127.0.0.1:0` (`TST-004`).
5. **Full-Loop Hybrid Seam & Multi-Entry-Point Coverage (`Zero Mocked-Middle`, `TST-006`):**
   - Whenever adding or modifying orchestration, settings-driven behavior, or cross-layer IPC (`SwitcherController`, `ConfigStore`, `ExternalSyncWatcher`, `CoreClient` <-> `ag-switcher-core`), testing leaf helpers (`select_failover_candidate`, `runSwitch`) in isolation is **insufficient**.
   - Always include at least one full-loop test driving the **upstream trigger** (`refreshState` poll, Webview message, `onDidChangeConfiguration` native VS Code Settings update, or watcher event) through `SwitcherController` -> `CoreClient` -> **real `ag-switcher-core` binary**, explicitly testing **divergent live-RAM vs. stale-disk state** (`lastLocalData` vs `vault` snapshot) and **all entry points** (Webview + Settings + Commands).

## 2. Three Mandatory Test Layers by Code Area

| Touched Code Area | Required Automated Test Layer | Reference Pattern |
| :--- | :--- | :--- |
| **Pure Parsers, Crypto, Codecs, Redaction, Failover Policy** (`vault/cipher.rs`, `codec/`, `utils/redact.*`, `policy/`, `helpers.ts`, `activityAggregator.ts`) | **Unit + Property-Based Invariant Tests (`proptest`)**: test roundtrips (`decode(encode(x)) == x`), AAD rejection, zero-secret leakage across 256+ arbitrary inputs, and policy monotonicity. | [references/rust-ut-proptest-and-mock-patterns.md](./references/rust-ut-proptest-and-mock-patterns.md) |
| **Async Network, Hub RPC, SQLite, Vault Lock, Targets** (`telemetry/`, `auth/`, `switcher/`, `targets/`, `vault/mod.rs`) | **Deterministic Fault-Injection Integration Tests**: `127.0.0.1:0` loopback HTTP servers (`200/401/403/429/500/hang`), temp SQLite (`SQLITE_BUSY` + `.vscdb.backup` + offline-only `mtime` guard), cross-slot Keyring nulling. | [references/rust-ut-proptest-and-mock-patterns.md](./references/rust-ut-proptest-and-mock-patterns.md) |
| **CLI Router, `CoreClient` IPC, Extension Services & UI** (`main.rs`, `protocol.rs`, `coreClient.ts`, `controllers/`, `services/`, `ui/`, `webview/`) | **Real Binary CLI & Host/CDP Contract Tests**: `core/tests/cli_contract.rs` + `CoreClient` spawning real `ag-switcher-core` (`stdin` secrets, NDJSON `oauth-login`, redacted errors) + `run-qa.mjs` Suite A & Headless Chromium Suite B. | [references/extension-ipc-and-test-migration-patterns.md](./references/extension-ipc-and-test-migration-patterns.md) |

## 3. Mandatory Pre-Push Execution Gate

Before finishing any coding or test-writing task, run the unified verification script (or full component commands) and inspect fresh output:

```bash
node scripts/verify-pre-push.mjs --full
```

*(Which enforces `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` — remembering to manually audit foreign `#[cfg(target_os = ...)]` blocks! — `cargo test`, release/debug binary staging into `extension/bin/`, `npm run typecheck`, `npm run compile -- --production`, and `npm test`.)*

## 4. On-Demand References (Load Only What You Need)

| Subtask | Load Reference |
| :--- | :--- |
| Rust `proptest` invariants, loopback HTTP mocks (`telemetry`/`auth`/`hub`), SQLite lock tests, `core/tests/` CLI harness | [references/rust-ut-proptest-and-mock-patterns.md](./references/rust-ut-proptest-and-mock-patterns.md) |
| Real `CoreClient` <-> `ag-switcher-core` E2E tests, TS service fault injection (`lsClient`/`litellmPricing`), safe test migration | [references/extension-ipc-and-test-migration-patterns.md](./references/extension-ipc-and-test-migration-patterns.md) |
