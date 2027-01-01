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
4. **Strict Sandbox Isolation, Singleton Reset Hygiene & Exact Numeric Oracles (`Zero Host/Cache Pollution`):**
   - Never read or write the developer's real `~/.antigravity-switcher/`, live `state.vscdb`, real OS Keyring slots, live `hub_*.json`, OS clipboard, or external internet hosts (`googleapis.com`, GitHub `litellmPricing`) in unit/integration tests; use `AG_SWITCHER_SANDBOX_ROOT` (+ loopback `127.0.0.1:0` `AG_SWITCHER_TEST_GOOGLE_BASE_URL`) for all sidecar CLI/target/switch/auth/quota subprocess tests (reserving `AG_SWITCHER_VAULT_DIR` / `Vault::open_at(temp.path())` strictly for pure vault-only unit tests) (`TST-004`).
   - Always reset module-level singletons/caches (`litellmPricing` `catalogRegistry`, `constants.ts` `cachedDiagFlag`) between tests so prior tests cannot mask precedence bugs, and assert **exact calculated values** (e.g., exact `estimatedCostUsd` proving user `modelPricing` overrides `LiteLLM` catalog) rather than loose `>=` bounds.
5. **Full-Loop Hybrid Seam, Zero-Dropped-Field Continuity & Surface Parity (`Zero Mocked-Middle`, `TST-006` / `TST-007`):**
   - Whenever adding or modifying orchestration, upstream HTTP/RPC error parsing, settings-driven behavior, or cross-layer IPC (`telemetry/`, `auth/`, `activity/`, `protocol.rs` <-> `types.ts`, `SwitcherController`, `AccountCardBuilder`, `ActivityAggregator`, UI renderers), testing leaf helpers or synthetic one-line mock error strings is **insufficient**.
   - Use **authentic upstream wire schemas** (Google RPC `error.details[].metadata.validation_url` / `TOS_VIOLATION`, OAuth `400 invalid_grant`, `503` summary -> `fetchAvailableModels`), audit every DTO hop (`Domain -> protocol.rs -> types.ts -> ViewBuilder -> All 5 Surfaces`) so zero fields or `QuotaRefreshReport.results[].error` failures are dropped, verify `rec.should_switch` precedence over numeric `rec.active_pct > threshold` + `60s` anti-retry-storm cooldown arming, and enforce `redact.rs === redact.ts` secret-redaction parity + strict `SQLITE_OPEN_READ_ONLY` (zero read-write `Connection::open` fallback!).

## 2. Three Mandatory Test Layers by Code Area

| Touched Code Area | Required Automated Test Layer | Reference Pattern |
| :--- | :--- | :--- |
| **Pure Parsers, Crypto, Codecs, Redaction, Failover Policy** (`vault/cipher.rs`, `codec/`, `utils/redact.*`, `policy/`, `helpers.ts`, `activityAggregator.ts`) | **Unit + Property-Based Invariant Tests (`proptest`)**: test roundtrips (`decode(encode(x)) == x`), AAD rejection, zero-secret leakage across 256+ arbitrary inputs, and policy monotonicity. | [references/rust-ut-proptest-and-mock-patterns.md](./references/rust-ut-proptest-and-mock-patterns.md) |
| **Async Network, Hub RPC, SQLite, Vault Lock, Targets** (`telemetry/`, `auth/`, `switcher/`, `targets/`, `vault/mod.rs`) | **Deterministic Fault-Injection Integration Tests**: `127.0.0.1:0` loopback HTTP servers (`200/401/403/429/500/hang`), temp SQLite (`SQLITE_BUSY` + `.vscdb.backup` + offline-only `mtime` guard), cross-slot Keyring nulling. | [references/rust-ut-proptest-and-mock-patterns.md](./references/rust-ut-proptest-and-mock-patterns.md) |
| **CLI Router, `CoreClient` IPC, Extension Services & UI** (`main.rs`, `protocol.rs`, `coreClient.ts`, `controllers/`, `services/`, `ui/`, `webview/`) | **Real Binary CLI & Host/CDP Contract Tests**: `core/tests/cli_contract.rs` + `CoreClient` spawning real `ag-switcher-core` (`stdin` secrets, NDJSON `oauth-login`, redacted errors) + `run-qa.mjs` Suite A & Headless Chromium Suite B. | [references/extension-ipc-and-test-migration-patterns.md](./references/extension-ipc-and-test-migration-patterns.md) |

## 3. Mandatory Pre-Push Execution & Workflow Hygiene Gate

Before finishing any coding or test-writing task, run the unified verification script plus E2E typecheck and inspect fresh output:

```bash
node scripts/verify-pre-push.mjs --full
cd extension && npm run typecheck:e2e
```

*(Note: Ensure `scripts/verify-pre-push.mjs` also includes `npm run typecheck:e2e` alongside `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` — manually auditing foreign `#[cfg(target_os = ...)]` blocks! — `cargo test`, binary staging, `npm run typecheck`, `npm run compile -- --production`, and `npm test`; and verify all `.github/workflows/*.yml` — including `release-vsix.yml` — enforce `npm ci --ignore-scripts` per `SUP-001`.)*

## 4. On-Demand References (Load Only What You Need)

| Subtask | Load Reference |
| :--- | :--- |
| Rust `proptest` invariants, loopback HTTP mocks (`telemetry`/`auth`/`hub`), SQLite lock tests, `core/tests/` CLI harness | [references/rust-ut-proptest-and-mock-patterns.md](./references/rust-ut-proptest-and-mock-patterns.md) |
| Real `CoreClient` <-> `ag-switcher-core` E2E tests, TS service fault injection (`lsClient`/`litellmPricing`), safe test migration | [references/extension-ipc-and-test-migration-patterns.md](./references/extension-ipc-and-test-migration-patterns.md) |
