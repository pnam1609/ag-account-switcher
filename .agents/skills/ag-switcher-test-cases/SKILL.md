---
name: ag-switcher-test-cases
description: >-
  Use when designing test plans, generating exhaustive test cases (100% surface
  inventory, happy, negative, boundary, closed-loop recovery, and 8 ad-hoc
  chaos tours), auditing feature coverage across Windows, Linux, and macOS, or
  triaging test cases into [AI-UNIT-PROPTEST], [AI-E2E-IDE], [AI-E2E-LIVE], and
  [HUMAN-MANUAL] execution tiers for AG Account Switcher (`ag-account-switcher`).
---

# AG Account Switcher — Exhaustive Test-Case, Chaos & 3-OS Triage Architect

Distilled from `qaskills/exploratory-testing` (Rapid Software Testing **SFDPOT** & **FEW HICCUPPS**), `qaskills/test-case-generation` (Equivalence Partitioning, State-Transition & Boundary Value Analysis), and `microsoft/vscode` (`validate-ui-scenario`).

**Core Principle:** Heuristic sampling (*"pick 2–3 examples"*) leaves blind spots where production bugs hide. Always anchor test generation on a **100% Finite Code-Registry & State×Surface Inventory**, trace **closed-loop error-to-recovery transitions** with **authentic upstream wire schemas**, stress-test across **8 hostile chaos tours** and **3 OSes (Windows, Linux, macOS)**, and route every user-visible behavior to **Real-IDE Playwright E2E**.

## 1. Mandatory 5-Stage Exhaustive Test-Case Workflow

Whenever generating test cases or auditing test coverage for a feature, PR, or full app:

### Stage 0 — Live Code-Extracted 100% Finite Surface, Wire-Field & State×Surface Inventory Gate
**Live Extraction Rule:** Always extract live registries directly from `extension/package.json`, `core/src/main.rs` (verifying `print_help()` matches `match command`), `protocol.rs` <-> `types.ts`, and `extension/src/{ui,webview}/**/*.ts` rather than trusting memory. Cross-check **100% of items** across all 9 registries in [references/sfdpot-and-adhoc-chaos-tours.md](./references/sfdpot-and-adhoc-chaos-tours.md):
1. **Commands (`17/17` in `contributes.commands` + `menus`):** `openQuickPick`, `switchAccount`, `switchNextHealthy`, `setAccountLabel`, `addAccountOAuth`, `addAccountByToken`, `copyAccountToken`, `addAccountChannel`, `captureCurrent`, `refreshAll`, `removeAccount`, `openActivityExplorer`, `exportBackup`, `importBackup`, `openSettings`, `copyDiagnostics`, `reportIssue` across *every* surface (`Command Palette`, `view/title`, `issue/reporter`, card `[⋯]` overflow menu, `QuickPick` header/inline/bottom actions, `StatusBar`, native modal dialogs & toasts).
2. **Settings (`12/12` in `contributes.configuration` & `configStore.ts`):** `quotaAlertThreshold`, `autoSwitchEnabled`, `autoSwitchPool` (`any`/`gemini`/`claude`), `statusBarPool` (`auto`/`gemini`/`claude`/`both`/`iconOnly`), `accountLabels`, `pollIntervalSeconds`, `syncWsl`, `cliAutoEnableSharedServer`, `autoCaptureOnStartup`, `liveExternalSync`, `modelPricing`, `diagnosticMode` across Webview controls, native VS Code Settings (`onDidChangeConfiguration`), and **valid non-preset values** (e.g., `pollIntervalSeconds = 600`, `quotaAlertThreshold = 35`).
3. **Webview `[data-action]`s, Keyboard/Focus & `vscode.getState()` (`25` rendered + `0` dead handlers):** Every Sidebar & Explorer action (`24h`/`7d`/`30d`/`all` ranges, `export-activity` CSV/JSON, Hero `.claude-compact-fold` `<details>`, Standby `toggle-standby-expand`, `>= 6` `#standbyFilterInput` `filter-standby`/`clear-standby-filter`, `set-account-label`, `import-backup`, Footer `set-poll-interval`, `.error-banner` `dismiss-error`, keyboard listbox/tab nav) + Frame-1 rehydration across hide/re-open (`retainContextWhenHidden: false`).
4. **Sidecar CLI (`15/15` subcommands) & Zero-Dropped-Field Wire Continuity:** Audit `Upstream HTTP/RPC -> Rust Domain -> protocol.rs -> types.ts -> ViewBuilder -> All Renderers` so zero fields (`validation_url`, `forbidden_reason`, `fetchAvailableModels` fallback, `QuotaRefreshReport.results[].error`, `rec.should_switch`) are dropped or swallowed.
5. **`8 Account States × 5 UI Surfaces` Parity Matrix:** Verify `Active Healthy`, `Standby Healthy`, `Untracked External`, `Quota Null / 503 Model-Fallback`, `Low-Quota / 0% Exhausted`, `403 Validation-Blocked`, `403 Suspended / Forbidden`, and `400/401 Expired / Revoked Grant` across **Hero Card, Standby Card, Status Bar, SVG Hover Tooltip, and QuickPick**.
6. **Multi-Window, Multi-Thread & Client Topology Matrix (`M1..M8`):** `1` window (`0`, `1`, `2–3+` threads), `2–3` windows (`Active+Idle` both directions, `Active+Active` staggered `bootProtoRunningIds` anti-hijack), Cross-App (`Antigravity IDE <-> VS Code`), `classic` Desktop (`credentials_only` vs `hot_switch`), and `agy` CLI (`host` + `WSL /proc`, `--sync-wsl` target scoping).
7. **Activity & Cost Analytics Matrix (`5 States × 2 Surfaces` + Pricing + `conv-catalog`):** `Scanning`, `Error + Retry`, `Zero-Activity Empty` (across `24h`/`7d`/`30d`/`all`), `Populated + +N Overflow`, and `Singleton Reveal` across Sidebar & Explorer; `user modelPricing > LiteLLM > DEFAULT_RATES` precedence + `NaN`/negative rejection; `conv-catalog` title sources & strict `SQLITE_OPEN_READ_ONLY` (zero read-write fallback!).
8. **`ExternalSyncWatcher`, `StatusBar`/`Hover` Priority & Anti-Retry-Storm Cooldown:** `3s`/`15s` focus heartbeat, `suppressVaultEvents`, `liveExternalSync: false` keeping `.reconnect-peers.json` live, TTL/clock-skew/nonce dedupe, `StatusBar` `statusBarPool` (`auto`+`any` Claude bottleneck surfacing, `gemini`/`claude`/`both`/`iconOnly`) + Hover burn-rate ETA + blocked/forbidden warning/error colors, and arming `60s` Auto-Switch cooldown across both successful switches and fail-closed CLI aborts to prevent retry storms.
9. **Legacy Vault Migration & Cross-Language Redaction Parity:** `ags_enc_v2_ -> agsv3:` upgrade, pre-lock rejection of foreign encrypted backups, and `redact.rs === redact.ts` parity (`ya29.*`, `1//*`, `eyJ*.*`, `GOCSPX-*`, `AIza*`, `sk-*`, `agk_*`, `Bearer *`, secret KV pairs).

### Stage 1 — 6-Axis SFDPOT Decomposition
Interrogate every inventoried item across **Structure (`S`)**, **Function (`F`)** (incl. all `17` commands, `12` settings including `statusBarPool`, `accountLabels` & `cliAutoEnableSharedServer`, `15` sidecar CLI commands, Per-Window Adaptive Switch across IDEs, `AG App` exit-code `42`, and `agy` CLI `Shared Server` `cli-server.json`), **Data (`D`)**, **Platform (`P`: Windows / Linux / macOS)**, **Operations (`O`)**, and **Time (`T`)** per [references/sfdpot-and-adhoc-chaos-tours.md](./references/sfdpot-and-adhoc-chaos-tours.md).

### Stage 2 — Boundary Value Analysis (`min-1 / min / min+1 / max-1 / max / max+1`)
Test exact numeric/collection edges: `quotaAlertThreshold` (`0%`, `threshold - 0.1%`, `threshold`, `threshold + 0.1%`, `50%`, `-5`, `99`), `pollIntervalSeconds` (`29`, `30`, `60`, `300`, `3600`, `3601` — plus Webview `isValidWebviewMessage` `setPollInterval >= 30_000ms` parity), `tombstone_digests` (`199/200/201`), Sidebar models (`4` vs `5` -> `+1`), Sidebar threads (`3` vs `4` -> `+1`), Explorer threads (`20` vs `25`), and `1.5s` `Case 2` Hub adopt timeout.

### Stage 3 — 8 Project-Specific Ad-Hoc & Chaos Tours (100% Applicable Coverage)
Cover **every** applicable scenario across all 8 tours in [references/sfdpot-and-adhoc-chaos-tours.md](./references/sfdpot-and-adhoc-chaos-tours.md) (never sample 2–3):
1. **Tour 1 — Interrupt & Timeout:** Sidecar hang/kill lock release, canceled/wrong-`state` OAuth PKCE & Remote-SSH callback paste, mixed batch HTTP faults.
2. **Tour 2 — Corrupt & Cryptographic Sabotage:** Corrupt `index.json`, cross-profile AAD swap, active vs stale `.vault.lock`, `SQLITE_BUSY` + `.vscdb.backup` preservation, secret-laced `stderr` redaction.
3. **Tour 3 — Multi-Window & Polymorphic Concurrency:** Same-root/multi-project `Case 1 + Case 2`, `1.5s` `Case 2->1` promotion, `classic` Desktop (`AG App` `v2.42+` exit-code `42` auto-resume vs stopped `credentials_only`), `agy` CLI (`Shared Server` `cli-server.json` zero-interrupt resume vs unmanaged `--no-server` fail-closed on `host` + `WSL`).
4. **Tour 4 — Account Lifecycle, Multi-Channel & Anti-Resurrection:** Untracked external `[Save]` capture, `addAccountChannel` (`Standard + Unified 2.40+ + GCP`) + `EMAIL_REQUIRED` second prompt, `VLT-004` cross-slot `"token": null` nulling (incl. all 4 `*-unified-session` markers), tombstone suppression, personal-domain `is_gcp_tos = false`.
5. **Tour 5 — Hostile Cross-OS Environment:** Windows Unicode/space paths & `CREATE_NO_WINDOW`, Linux `secret-tool` vs headless SSH `0600` `~/.gemini/*` + clipboard error, macOS `go-keyring-base64:` & `.app` PIDs.
6. **Tour 6 — UI Extreme Density, Resize & A11y Storm:** `240px <-> 600px` × `4` themes, `30+` dupes & `150+` char ellipsis, focus/disclosure/`vscode.getState()` preservation across rapid snapshots.
7. **Tour 7 — Hybrid Seam, State-Source & Entry-Point Parity:** Live Hub RAM vs stale Vault disk reconciliation, full multi-entry-point parity, unbroken Trigger -> Controller -> real `ag-switcher-core` wire loop.
8. **Tour 8 — Closed-Loop Degraded-Account, Wire-Schema Fidelity & Recovery State Machine:** Authentic Google `403 VALIDATION_REQUIRED` (`validation_url`), `403 TOS_VIOLATION` (`banned`), `400 invalid_grant`, and `503` model-fallback payloads -> cause-specific `Hero & Standby` copy -> CTA click side-effect (`openExternal(validation_url)` vs OAuth re-auth vs failover exclusion) -> post-refresh clean resolution with **zero infinite `403` loops**.

### Stage 4 — Mandatory 4-Tier Execution & Auto/Manual Triage (`~98%` Automated)
Assign every `TC-<DOMAIN>-<NNN>` one execution tag ([references/three-os-and-manual-triage-matrix.md](./references/three-os-and-manual-triage-matrix.md)):
- **`[AI-UNIT-PROPTEST]` (~50%):** Rust/TS internal branches, `proptest` fuzzing, SQLite/lock/keyring fault injection, static governance (`Suite A`), and `240px`/4-theme Dirty Stress CSS/A11y (`Suite B`).
- **`[AI-E2E-IDE]` (~45% — Mandatory for 100% of User-Visible Commands, Actions, Card States, Closed-Loop Recoveries & Multi-Window Flows):** Sandboxed Real-Electron `VS Code` & `Antigravity IDE` Playwright E2E (`extension/e2e/specs/`) across 3-OS CI + Hidden Desktop local runs.
- **`[AI-E2E-LIVE]` (~3%):** Real `googleapis.com` Playwright E2E with Free Google Test Accounts (`06-live-google-free-accounts.e2e.ts`) guarding against upstream Google API drift.
- **`[HUMAN-MANUAL]` (<= 2%):** Irreducible physical checks only (real Google browser consent UI, live `Antigravity Desktop` streaming turn, OS GUI Keychain/WSL2 prompts) paired with `node scripts/qa-manual-doctor.mjs`.
- **Living Registry Sync:** Keep `docs/engineering/qa-suites/01..06-*.md` and `docs/engineering/testing-and-qa.md` synchronized whenever permanent feature test cases are added or updated.

## 2. On-Demand References (Load Only What You Need)

| Subtask | Load Reference |
| :--- | :--- |
| Stage 0 Finite Inventory Matrix, SFDPOT prompts & 8 Ad-hoc Chaos Tours (incl. Closed-Loop Recovery) | [references/sfdpot-and-adhoc-chaos-tours.md](./references/sfdpot-and-adhoc-chaos-tours.md) |
| 4-Tier `[AI-UNIT-PROPTEST]` / `[AI-E2E-IDE]` / `[AI-E2E-LIVE]` / `[HUMAN-MANUAL]` rubric & 3-OS matrix | [references/three-os-and-manual-triage-matrix.md](./references/three-os-and-manual-triage-matrix.md) |
