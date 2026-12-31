---
name: ag-switcher-test-cases
description: >-
  Use when designing test plans, generating comprehensive test cases (happy,
  negative, boundary, and ad-hoc/exploratory chaos scenarios), auditing feature
  coverage across Windows, Linux, and macOS, or triaging test cases into
  [AI-AUTO], [AI-SANDBOX], and [HUMAN-MANUAL] execution tiers for AG Account
  Switcher (`ag-account-switcher`).
---

# AG Account Switcher — Test-Case, Ad-Hoc Chaos & 3-OS Triage Architect

Distilled from `qaskills/exploratory-testing` (Rapid Software Testing **SFDPOT** & **FEW HICCUPPS**), `qaskills/test-case-generation` (Equivalence Partitioning & Boundary Value Analysis), and `microsoft/vscode` (`validate-ui-scenario`).

**Core Principle:** Never derive test cases merely by mirroring happy-path code or testing layers in isolation. Systematically interrogate every feature across 6 structural dimensions, cross-layer hybrid seams, sharp numeric/temporal boundaries, 7 hostile chaos tours, and 3 operating systems (**Windows**, **Linux**, **macOS**), then classify every test case by who executes it.

## 1. Mandatory 4-Stage Test-Case Generation Workflow

Whenever asked to generate test cases for a feature, module, bugfix, or release candidate:

### Stage 1 — 6-Axis SFDPOT Decomposition
Scan the target scope across all 6 dimensions before writing cases (full prompts in [references/sfdpot-and-adhoc-chaos-tours.md](./references/sfdpot-and-adhoc-chaos-tours.md)):
1. **Structure (`S`):** Extension Host (`CoreClient`, `SwitcherController`, `ExternalSyncWatcher`), 2-Tab Webview + Explorer DOM/CSP, Rust Sidecar CLI (`--json` + `stdin`), Vault (`agsv3:`), OS Keyring, offline SQLite `state.vscdb`.
2. **Function (`F`):** All 14 VS Code commands, 9 settings, 13 sidecar CLI commands, Per-Window Adaptive Switch (`Case 1` active vs `Case 2` idle), Desktop (`classic`) `hot_switch`, Auto-Switch policy, backup/restore — checking **every entry point** (`Webview`, `Native VS Code Settings onDidChangeConfiguration`, `QuickPick`, `StatusBar`, `view/title`, `webview/context`, `Command Palette`, background `Poll` / `Watcher`) and **display-vs-decision state parity** (`live Hub RAM` vs `Vault disk`).
3. **Data (`D`):** `0` accounts, `30+` duplicate-email accounts, `150+` char emails/paths, CJK/RTL/emoji UTF-8 boundaries, XSS/Markdown payloads, truncated JSON/Protobuf, `NaN`/negative fractions, cross-track (`standard`/`unified`/`gcp`) grants.
4. **Platform (`P`):** **Windows** (Win32 CredMan, NTFS `EBUSY` locks, spaces/Unicode paths, `CREATE_NO_WINDOW`, WSL2 `/proc`), **Linux** (`secret-tool` vs headless SSH `0600` `~/.gemini/*` fallback, case-sensitive paths, Wayland/X11 clipboard, Ubuntu AppArmor), **macOS** (`security-framework` `go-keyring-base64:`, `.app` Helper PID trees, `pbcopy`, `+x` mode).
5. **Operations (`O`):** Real user habits — rapid 5x Switch clicks, mid-stream AI turn switching, canceling OAuth mid-flow, running 2+ VS Code windows + AG IDE + AG Desktop + `agy` CLI simultaneously.
6. **Time (`T`):** `.vault.lock` contention (`3s` wait / `15s` stale recovery), `Case 2` `1.5s` `GetAuthStatus` adopt deadline, `60s` Auto-Switch cooldown, token expiry mid-switch, negative clock skew on `reset_time`.

### Stage 2 — Boundary Value Analysis (`min-1 / min / min+1 / max-1 / max / max+1`)
Generate explicit boundary cases for every threshold, cap, and timeout:
- `quotaAlertThreshold`: `0%`, `threshold - 0.1%`, `threshold` *(exact trigger)*, `threshold + 0.1%`, `50%`, out-of-range (`-5`, `99`).
- `pollIntervalSeconds`: `29` *(clamped)*, `30`, `60`, `3600`, `3601`.
- Dynamic UI & Vault caps: `tombstone_digests` (`199`, `200`, `201`), Sidebar models (`4` vs `5` -> `+1`), Sidebar threads (`3` vs `4` -> `+1`), Explorer threads (`20` vs `25`).

### Stage 3 — 7 Project-Specific Ad-Hoc & Chaos Tours
Always include adversarial ad-hoc cases from all relevant tours (detailed in [references/sfdpot-and-adhoc-chaos-tours.md](./references/sfdpot-and-adhoc-chaos-tours.md)):
1. **Tour 1 — Interrupt & Kill:** Sidecar killed/hung mid-switch, browser closed during `oauth-login`, network dropped mid-`quota` batch (`401`/`403`/`429`/`500`/timeout).
2. **Tour 2 — Corrupt & Sabotage:** `0`-byte/corrupt `index.json`, active vs stale `.vault.lock`, `SQLITE_BUSY` locked `state.vscdb`, cross-profile AAD ciphertext swap, secret-laced `stderr` error strings.
3. **Tour 3 — Multi-Window & Multi-Actor:** Mixed `Case 1` (active cascade) + `Case 2` (idle window, including unresponsive `> 1.5s` hub promotion) sharing one Electron `root_pid`, plus standalone `classic` Desktop & `agy` CLI.
4. **Tour 4 — Lifecycle & Anti-Resurrection:** Add -> Switch -> Remove (tombstone recorded) -> `capture --auto` (must suppress) -> explicit Re-add / Backup Import -> Switch.
5. **Tour 5 — Hostile OS Environment:** Windows Unicode/space user profile paths & hung WSL2, Linux headless SSH without `secret-tool`/D-Bus/X11, macOS `go-keyring-base64:` legacy Keychain entries.
6. **Tour 6 — UI Resize & Theme Storm:** `240px -> 600px -> 240px` resize across `Dark / Light / HC Dark / HC Light` while popovers/folds are open and 10x rapid snapshots stream in.
7. **Tour 7 — Hybrid Seam, State-Source & Entry-Point Parity:** Divergence between live UI telemetry (`hub-status` RAM / optimistic DOM) and background policy disk state (`accounts/*.json`), asymmetry across multiple entry points (`Webview` action vs `VS Code Settings` vs `Commands/Watchers`), and `CoreClient <-> ag-switcher-core` JSON/CLI wire-key mismatches without a full-loop Trigger -> Controller -> real Sidecar test.

### Stage 4 — Mandatory 3-Tier Execution & Auto/Manual Triage
Every generated test case (`TC-<DOMAIN>-<NNN>`) MUST carry one exact execution tag (criteria & output template in [references/three-os-and-manual-triage-matrix.md](./references/three-os-and-manual-triage-matrix.md)):
- **`[AI-AUTO]` (~75%):** Pure logic, crypto, SQLite, Protobuf, loopback mock HTTP, CLI `--json` contract, or Headless Chromium CDP (`run-qa.mjs`). Hand off directly to `ag-switcher-unit-testing` to implement in Rust/TS.
- **`[AI-SANDBOX]` (~18%):** Multi-process E2E using `AG_SWITCHER_VAULT_DIR`, temp `HOME`/`APPDATA`, mock `hub_<port>.json` servers, real `CoreClient` <-> `ag-switcher-core` binary, or CI `gnome-keyring-daemon` / ephemeral macOS Keychain. AI automates and executes locally/CI.
- **`[HUMAN-MANUAL]` (~7% — Irreducible Physical Boundaries Only):** Real Google OAuth browser consent, real `Antigravity IDE` / `Antigravity Desktop` live streaming LLM turn continuation after switch, or physical OS GUI Keychain/WSL2 prompts. Pair every manual case with `node scripts/qa-manual-doctor.mjs` pre/post snapshots so human verification takes `< 10` minutes.
- **Living Registry Sync:** Whenever permanent feature test cases (`TC-<DOMAIN>-<NNN>`) are added or retired, update the matching domain suite under `docs/engineering/qa-suites/01..06-*.md` (indexed in `docs/engineering/testing-and-qa.md`) so repository test specifications stay synchronized with `core/tests/*.rs` and `extension/test/run-qa.mjs`.

## 2. On-Demand References (Load Only What You Need)

| Subtask | Load Reference |
| :--- | :--- |
| Full SFDPOT prompts & 7 Ad-hoc Chaos Tour scenario catalog | [references/sfdpot-and-adhoc-chaos-tours.md](./references/sfdpot-and-adhoc-chaos-tours.md) |
| `[AI-AUTO]` / `[AI-SANDBOX]` / `[HUMAN-MANUAL]` rubric, Test-Case table schema & 3-OS matrix | [references/three-os-and-manual-triage-matrix.md](./references/three-os-and-manual-triage-matrix.md) |
