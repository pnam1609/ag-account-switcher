---
name: ag-switcher-e2e-testing
description: >-
  Use when authoring, updating, running, or debugging Real-VS-Code Electron
  Playwright E2E tests (`extension/e2e/**`), hermetic sandbox isolation
  (`AG_SWITCHER_SANDBOX_ROOT`), `FakeAgyHub` active-thread hot-reconnect E2E,
  or Live Free-Google-Account E2E across Windows, Linux, and macOS in AG
  Account Switcher (`ag-account-switcher`).
---

# AG Account Switcher — Real-VS-Code Sandbox Playwright E2E Testing

Distilled from `cline/cline` (`_electron.launch` + `@vscode/test-electron`), `microsoft/vscode` (`validate-ui-scenario`), and `trailofbits/skills` (`harness-writing`).

**Core Principle:** Unit tests and mocked-host tests prove internal logic, while Real-VS-Code Playwright E2E proves that the **actual VS Code Electron Workbench**, **nested `vscode-webview://` iframes**, **Extension Host IPC**, and **compiled `ag-switcher-core` binary** work together across **Windows, Linux, and macOS** without ever touching the developer's live credentials or IDE windows.

## 1. Non-Negotiable Sandbox & Harness Invariants

1. **100% Hermetic Host Isolation (`AG_SWITCHER_SANDBOX_ROOT`):**
   - Every E2E worker launches VS Code Electron with `AG_SWITCHER_SANDBOX_ROOT=<tempDir>`.
   - All mutable boundaries — `<sandbox>/vault`, `<sandbox>/home/.gemini/*`, `<sandbox>/appdata/*/state.vscdb`, `<sandbox>/keyring/*.wire`, `<sandbox>/wsl-home/.gemini/*`, `<sandbox>/clipboard.txt`, and `<sandbox>/runtime-state.json` — stay confined inside `<tempDir>`.
   - Loopback OAuth/CloudCode overrides (`AG_SWITCHER_TEST_GOOGLE_BASE_URL`) are accepted **strictly** for `http://127.0.0.1:<port>` or `http://localhost:<port>` when `AG_SWITCHER_SANDBOX_ROOT` is active (`core/src/sandbox.rs`).
2. **Off-Screen Local Execution & Zero Browser Bloat:**
   - Do **NOT** run `npx playwright install` (`PLAYWRIGHT_SKIP_BROWSER_DOWNLOAD=1`); Playwright drives the real VS Code Electron binary cached in `extension/.vscode-test`.
   - Locally, `--window-position=-32000,-32000` and `"window.dialogStyle": "custom"` keep VS Code and modal confirmations completely off-screen so developers are never interrupted (`npm run test:e2e:headed` shows the window on demand).
   - Always keep `"chat.disableAIFeatures": true` in sandbox `settings.json` and `--disable-crash-reporter` in Electron launch args so `app.close()` never hangs on inherited stdio pipes.
3. **Worker-Scoped Electron + `~150ms` Per-Test Reset:**
   - Reuse one `WorkerWorkbenchSession` per Playwright worker and call `wb.resetSandboxForTest()` before every test (stopping `FakeAgyHub`, wiping sandbox directories, resetting settings/theme/editors, and refreshing state) so 25+ E2E cases finish in `< 1 minute`.
4. **Real DOM Interactions & Dual-Frame Assertions:**
   - Drive real HTML clicks and keyboard input across **both** `page` (`.monaco-workbench`, `.statusbar-item`, `.quick-input-widget`, `.notification-list-item`, `.monaco-dialog-box`, `.settings-editor`) and `sidebar` / `explorer` (`Frame` inside nested `vscode-webview://` `<iframe>`s).
   - **Never `await wb.executeCommand(...)` synchronously on interactive prompts** (`openQuickPick`, `addAccountByToken`, `switchAccountTarget`, `removeAccount`) — click the real UI trigger or fire non-blocking (`const p = wb.executeCommand(...);`) while driving `.quick-input-widget` / `.monaco-dialog-box`!

## 2. When New Playwright E2E Coverage Is Mandatory (`TST-007`)

Add or update a spec in `extension/e2e/specs/` whenever a PR adds or modifies:
- Any user-facing UI surface (`Accounts` / `Activity` Sidebar, Control Pod, `Activity & Cost Explorer`, Status Bar, QuickPick, `view/title` or `webview/context` menus, notifications, or modal confirmations).
- Any contributed command (`contributes.commands`) or setting (`contributes.configuration` / `onDidChangeConfiguration`).
- Account switching, Auto-Switch failover triggers, `Case 1` / `Case 2` Per-Window Adaptive Hub Switch, or `cascade_resume.rs` active-thread continuation.

## 3. Modular Per-Feature E2E Suite Map (`extension/e2e/specs/`)

| Spec File | Fixture | Covered End-to-End Scenarios |
| :--- | :---: | :--- |
| `01-onboarding-and-vault.e2e.ts` | `e2e` | Empty state, QuickInput `addAccountByToken` (`ya29.` rejection + refresh token exchange), external `captureCurrent`, 32-account/150-char dirty stress layout, `[🔑]` sandbox clipboard, HTML modal remove + tombstone vs backup restore |
| `02-manual-switch-surfaces.e2e.ts` | `e2e` | Sidebar `[⇄]` swap, Status Bar click -> QuickPick sort & switch, `data-vscode-context` menu dispatch, target picker + WSL sync, offline-only `state.vscdb` + `.vscdb.backup` byte-identity check |
| `03-autoswitch-and-alerts.e2e.ts` | `e2e` | Low-quota toast + `Mute` + recovery unmute, Sidebar Control Pod `0s` failover, native VS Code Settings UI `0s` failover, `1.5s` sandbox cooldown anti-oscillation, fail-closed `agy` CLI guard |
| `04-active-thread-hot-reconnect.e2e.ts` | `e2e` | `Case 2` idle `GetAuthStatus` (`0` kills, `0` reconnects), `Case 1` active cascade recycle + `agyhub_summaries_proto.pb` `RUNNING` checkpoint + `antigravity.reconnect` continuation, `Case 2 -> Case 1` stall fallback, `.reconnect-peers.json` PID scoping |
| `05-activity-explorer-and-themes.e2e.ts` | `e2e` | `Activity` tab range chips & `<= 4` model / `<= 3` thread caps, full `Activity & Cost Explorer` + live `modelPricing`, 4-theme parity (`Dark`/`Light`/`HC Dark`/`HC Light`), strict nonce CSP & `<img onerror>` XSS neutralization |
| `06-live-google-free-accounts.e2e.ts` | `e2eLiveGoogle` | Secret-gated (`AG_E2E_REFRESH_TOKEN_1..3` in `.env.e2e.local` or GitHub Secrets): real `googleapis.com` token exchange + CloudCode quota hydration + `FakeAgyHub`-assisted 3-account Auto-Switch rotation without burning real quota |

## 4. Local Execution Commands

```bash
# 1. Stage latest Rust sidecar + compile extension & webview bundles
node scripts/build-local.mjs --debug

# 2. Typecheck & run all hermetic Real-VS-Code Playwright E2E suites (off-screen)
cd extension && npm run typecheck:e2e && npm run test:e2e

# 3. Optional: Watch live VS Code Electron interactions on screen
cd extension && npm run test:e2e:headed
```

## 5. On-Demand Reference

| Subtask | Load Reference |
| :--- | :--- |
| `WorkbenchTestController` API, `FakeAgyHub` + `mock-antigravity-companion` wiring, `.env.e2e.local` Live Free-Account setup, and 3-OS CI debugging | [references/playwright-vscode-sandbox-patterns.md](./references/playwright-vscode-sandbox-patterns.md) |
