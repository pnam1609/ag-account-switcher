# Extension Host, Real Sidecar IPC E2E & Safe Test Migration Patterns

Distilled from `microsoft/vscode` (`validate-ui-scenario`, `memory-leak-audit`), `getsentry/skills` (`secret-serialization`), and `trailofbits/skills` (`post-patch-validation`).

---

## 1. Real `CoreClient` <-> `ag-switcher-core` E2E Contract Testing

Mocking `CoreClient` tests controller wiring, **not** the actual OS subprocess/pipe/JSON protocol. In `extension/test/run-qa.mjs`, whenever the staged sidecar binary (`extension/bin/ag-switcher-core(.exe)` or `core/target/{release,debug}/ag-switcher-core(.exe)`) is present, execute real `CoreClient` integration checks against an isolated temp vault:

1. **Hermetic Sandbox Isolation (`AG_SWITCHER_SANDBOX_ROOT` with `AG_SWITCHER_VAULT_DIR` & `AG_SWITCHER_SANDBOX_USE_REAL_KEYRING` Unset):** Create `const tempSandbox = fs.mkdtempSync(path.join(os.tmpdir(), 'ag-qa-sandbox-'))`, pass `AG_SWITCHER_SANDBOX_ROOT: tempSandbox`, and explicitly unset both `AG_SWITCHER_VAULT_DIR` and `AG_SWITCHER_SANDBOX_USE_REAL_KEYRING` (`delete childEnv.AG_SWITCHER_VAULT_DIR; delete childEnv.AG_SWITCHER_SANDBOX_USE_REAL_KEYRING` — because those overrides bypass `<sandbox>/vault` and `<sandbox>/keyring/*.wire`!), restore `process.env` inside `try / finally`, and clean up with `fs.rmSync(tempSandbox, { recursive: true, force: true, maxRetries: 3 })` (Windows mandatory-lock safe).
2. **Real Subprocess Assertions:**
   - `ping()` & `list()` -> resolves valid typed DTOs with `vault_dir` matching `path.join(tempSandbox, 'vault')` and `accounts: []`.
   - `exportBackup()` / `importBackup()` roundtrip on synthetic archive -> verifies file creation, merge/import counts, and `list()` redacted `AccountView` (`0` `refresh_token` / `access_token` keys anywhere in serialized JSON).
   - Missing / unsafe account IDs -> `removeAccount('non-existent')` resolves idempotently with `{ id: 'non-existent', removed: false }` (while unsafe path-traversal IDs reject with `CoreError` `VAULT_ERROR`), and `copyAccountToken('non-existent')` rejects with structured `CoreError` (`ACCOUNT_NOT_FOUND`), never unhandled JSON parse errors.
   - Secret redaction on `addAccountByToken` failure (e.g., unreachable/invalid token over `stdin`) -> error surfaced to Extension Host never contains the raw `1//...` secret passed into `stdin`.
3. **Full-Loop Controller-to-Sidecar Seam & Entry-Point Parity Checks (`TST-006`):**
   - Never stop at calling leaf controller methods (e.g., `ctrl.runSwitch(..., true)`) while mocking out the coordinator or `CoreClient` IPC.
   - Seed an isolated `AG_SWITCHER_SANDBOX_ROOT` (with `AG_SWITCHER_VAULT_DIR` and `AG_SWITCHER_SANDBOX_USE_REAL_KEYRING` unset) containing realistic profiles whose persisted disk state intentionally diverges from live Hub telemetry (`hubStatus` `primary_user_status`, e.g., live `4%` vs stale `45%` on disk or `quota: undefined`), then drive **every entry point** (`refreshState`, Webview action `updateAutoSwitch`, and `handleConfigurationChange` native VS Code Settings) end-to-end through `SwitcherController` -> real `ag-switcher-core` (`list`, `recommend-fallback`, etc.), stubbing only host-mutating `switchAccount` / OS Keyring calls. Assert cooldowns (`60s`), re-entrancy guards, mute/unmute rollover, and silent `OutputChannel` logging on fail-closed CLI aborts.

---

## 2. Fault-Injection & Singleton-Clean Unit Tests for Extension Services

Cover all non-UI host modules inside `extension/test/run-qa.mjs` Suite A (resetting module-level singletons like `litellmPricing` `catalogRegistry` and `constants.ts` `cachedDiagFlag` before/after each test!):
- **`litellmPricing.ts`, `activityAggregator.ts` & `activityService.ts`:** Test strict pricing precedence (**user `antigravitySwitcher.modelPricing` MUST override loaded `LiteLLM` catalog entries**, which in turn override `DEFAULT_RATES`) using exact `estimatedCostUsd` assertions; reject `NaN`, `Infinity`, and `< 0` rates in both user `modelPricing` and upstream LiteLLM JSON; verify sandbox/offline `fetch()` isolation, cache TTL reuse, model-alias matching, and empty-window detection across `24h`/`7d`/`30d`/`all` even when time-series buckets exist.
- **`lsClient.ts` & `externalSyncWatcher.ts`:** Test loopback mock language-server HTTP responses, connection-refused / timeout `null` fallback, `ExternalSyncWatcher` `3s` (focused) vs `15s` (unfocused) intervals, `suppressVaultEvents`, `liveExternalSync: false` keeping `.reconnect-peers.json` active, and peer-signal TTL / negative clock-skew / nonce deduplication.
- **`configStore.ts`, `constants.ts` (`diagnosticMode`) & `registerCommands.ts`:** Test boundary clamping (`quotaAlertThreshold` `0..50`, `pollIntervalSeconds` `30..3600`), non-preset values (`35%`, `600s`), `diagnosticMode` `isDiagEnabled()` / `logger.diag()` toggling, and `Disposable` cleanup on deactivation.

---

## 3. Safe Test Migration Decision Matrix (When Logic Changes Break Old Tests)

When refactoring or changing product requirements causes an existing unit/QA test to fail, follow this decision tree strictly:

| Failure Cause | Allowed Action | Forbidden Action (`TST-002` Auto-Reject) |
| :--- | :--- | :--- |
| **1. Intentional UI/UX or Output Format Update** *(e.g., Status Bar format changed from showing email to `5h: 94% · 7d: 88%` per updated spec)* | Update the assertion to check the **exact new format** AND assert the old format is absent if privacy/minimalism motivated the change. | Changing `assert.equal(text, ...)` to `assert.ok(text.length > 0)`. |
| **2. Intentional Function Signature or DTO Addition** *(e.g., new required field on `SwitchResponse` in `protocol.rs` & `types.ts`)* | Update test fixtures across both Rust and TS to populate realistic values and add assertions for the new field's behavior. | Casting `as any` in TypeScript or using `..Default::default()` to skip asserting the new field where it matters. |
| **3. Tightened Security / Validation Guard** *(e.g., stricter `isValidWebviewMessage` or `ensure_safe_identifier` rejecting previously loose test IDs)* | Update benign fixture IDs to valid format AND add a dedicated negative test proving the old unsafe input is now rejected! | Weakening the validator to let unsafe legacy test strings pass. |
| **4. Unexpected Failure in Unrelated Invariant** *(e.g., changing quota refresh broke `.vault.lock`, `240px` overflow, HC `contrastBorder`, or `Case 2` `0`-kill rule)* | **STOP.** Treat as a genuine regression Caught By Tests. Keep the test unchanged and fix your production code. | Deleting, skipping, increasing pixel overflow tolerances (`scrollWidth <= clientWidth + 5`), or mocking out the failing layer. |
