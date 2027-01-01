# QA Suite 05 — Extension Host Lifecycle, Config Cliffs, Commands & Services (`TC-EXT-*`)

Covers `extension/src/extension.ts`, `extension/src/commands/registerCommands.ts`, `extension/src/controllers/{configStore,switcherController}.ts`, `extension/src/services/{activityService,activityAggregator,litellmPricing,accountCardBuilder}.ts`, `extension/src/utils/{lsClient,logger}.ts`, and `extension/test/run-qa.mjs`.

---

## `TC-EXT-001` — Lazy Activation, 14-Command Manifest Parity & Post-`await` Zero-Leak Disposal (`EXT-001..004`)
- **Tier:** `[AI-AUTO]` · **OS:** Windows, Linux, macOS
- **Automated In:** `extension/test/run-qa.mjs` (`ConfigStore CON-005 Cliffs, Logger Secret Redaction, All 14 Commands & Full extension.ts Activation/Deactivation` & `Manifest & Static Source Security Audit`)
- **Trigger:** Inspect `package.json` `activationEvents`, execute `extension.activate(extCtx)` against an isolated temp vault while `initializeRuntime()` is mid-flight, then dispose all `extCtx.subscriptions` and call `deactivate()`.
- **Expected Invariants:**
  1. `activationEvents` uses `"onStartupFinished"` (never `"*"`).
  2. `SidebarProvider` registers with `retainContextWhenHidden: false`.
  3. All `14` commands declared in `package.json` register on activation and unregister cleanly on disposal.
  4. `SwitcherController` post-`await` `this.disposed` guard prevents `setInterval` (`pollTimer`) or `ExternalSyncWatcher` from starting after `dispose()`, allowing the Node event loop to exit with zero open handles.

## `TC-EXT-002` — Configuration Cliff, `cliAutoEnableSharedServer` Guard & `NaN` Fork-Bomb Prevention (`CON-005`)
- **Tier:** `[AI-AUTO]` · **OS:** Windows, Linux, macOS
- **Automated In:** `extension/test/run-qa.mjs` (`ConfigStore CON-005 Cliffs...` & `SwitcherController In-Place Hub Hot-Reconnect...`)
- **Preconditions:** Workspace `settings.json` hand-edited with hostile values (`pollIntervalSeconds: "corrupt-nan-value"` and `3`, `quotaAlertThreshold: 999` and `-25`, `autoSwitchPool: "corrupt-pool-name"`, `cliAutoEnableSharedServer: "not-a-bool"` and `false`).
- **Trigger:** Query `ConfigStore.getPollIntervalMs()`, `getQuotaAlertThreshold()`, `getAutoSwitchConfig()`, and `getCliAutoEnableSharedServer()`, and trace `CoreClient.ping` / `CoreClient.switchAccount` CLI flags.
- **Expected Invariants:**
  1. `NaN` `pollIntervalSeconds` falls back to `60_000ms` (never `NaN`, which Node `setInterval` would treat as `1ms`), and `< 30` clamps to `30_000ms`.
  2. `quotaAlertThreshold` clamps strictly to `[0, 50]`; invalid `autoSwitchPool` falls back to `'any'`; non-boolean `cliAutoEnableSharedServer` falls back to `true`, while `false` omits `--ensure-cli-shared-server` on `ping` and passes `--no-cli-auto-shared-server` on `switch`.

## `TC-EXT-003` — All 14 Command Handlers, Input Validation & Modal Cancel Safety
- **Tier:** `[AI-AUTO]` · **OS:** Windows, Linux, macOS
- **Automated In:** `extension/test/run-qa.mjs` (`ConfigStore CON-005 Cliffs, Logger Secret Redaction, All 14 Commands...`)
- **Trigger:** Invoke `addAccountByToken` (testing `validateInput` on empty/`ya29.*`/`1//*` + 2-step `EMAIL_REQUIRED` retry), `removeAccount` (modal Cancel `undefined` vs `'Delete'`, active-account fallback auto-switch, and argumentless Command Palette QuickPick picker), `switchAccount`, `switchAccountTarget`, `copyAccountToken` (explicit & argumentless picker), `addAccountChannel`, `captureCurrent`, `refreshAll`, `exportBackup`, `importBackup`, `openActivityExplorer`, and `openSettings`.
- **Expected Invariants:**
  1. `addAccountByToken` rejects `ya29.` short-lived access tokens upfront and prompts for `@` email when `CoreError('EMAIL_REQUIRED')` is returned.
  2. Dismissing/canceling `removeAccount`, target/channel QuickPicks, or file dialogs executes `0` destructive sidecar mutations.
  3. `openSettings` filters directly to `@ext:pnam1609.ag-account-switcher`.

## `TC-EXT-004` — Loopback Language Server Transport, LiteLLM Rate Catalog & Activity Cache
- **Tier:** `[AI-AUTO]` · **OS:** Windows, Linux, macOS
- **Automated In:** `extension/test/run-qa.mjs` (`Host Loopback & Pricing Services`)
- **Trigger:** Test `lsClient.callLsJson` against loopback `127.0.0.1:0` (`200` JSON, `200` non-JSON, `500` with leaked `ya29.*`, stalled socket `> 80ms`), `litellmPricing` (`503` outage + provider/variant slug resolution), and `ActivityService` two-pass `getSummary('7d')` with unchanged `mtime_ms`.
- **Expected Invariants:**
  1. `lsClient` sends `X-Codeium-Csrf-Token` + `Connect-Protocol-Version: 1`, returns `null` on non-JSON `200`, redacts tokens in `500` errors, and aborts stalled sockets on timeout.
  2. `litellmPricing` never throws on network failure, ignores non-chat (`embedding`) modes, and resolves `models/gemini-3.1-pro-preview` & `claude-sonnet-4.6-thinking`.
  3. `ActivityService` persists `activity-cache-v2.json` atomically and skips redundant `GetCascadeTrajectoryGeneratorMetadata` calls when `mtime_ms` is unchanged.
