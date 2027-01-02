---
name: ag-switcher-e2e-testing
description: >-
  Use when authoring, auditing, updating, running, or debugging Real-VS-Code &
  Antigravity-IDE Electron Playwright E2E tests (`extension/e2e/**`), enforcing
  100% command/action/surface parity & closed-loop error-to-recovery E2E with
  authentic upstream wire schemas, Win32 Hidden Desktop zero-focus-steal
  execution (`scripts/run-e2e-hidden.mjs`), multi-window staggered hot-reconnect,
  or Live Free-Google-Account E2E across Windows, Linux, and macOS.
---

# AG Account Switcher — Real-IDE Sandbox Playwright E2E Testing

Distilled from `cline/cline` (`_electron.launch` + `@vscode/test-electron`), `microsoft/vscode` (`validate-ui-scenario`), and `trailofbits/skills` (`harness-writing`).

**Core Principle:** Mocked-host unit tests NEVER substitute for Real-IDE Playwright E2E on user-visible surfaces. E2E specs must prove that **real VS Code & Antigravity IDE Electron processes**, **multi-project window trees**, **nested `vscode-webview://` iframes**, **Extension Host IPC**, and **compiled `ag-switcher-core`** execute **100% of commands, interactive actions, card states across all surfaces, and closed-loop error recoveries** without touching live credentials or stealing developer focus.

## 1. Non-Negotiable Sandbox & Zero-Focus-Steal Invariants

1. **100% Hermetic Host & Network Isolation (`AG_SWITCHER_SANDBOX_ROOT`):**
   - Every E2E worker launches Electron with `AG_SWITCHER_SANDBOX_ROOT=<tempDir>`, explicitly unsets any inherited `AG_SWITCHER_VAULT_DIR` and `AG_SWITCHER_SANDBOX_USE_REAL_KEYRING` on **both** Electron `launchEnv` and direct harness CLI spawns (`delete env.AG_SWITCHER_VAULT_DIR; delete env.AG_SWITCHER_SANDBOX_USE_REAL_KEYRING`, since `AG_SWITCHER_VAULT_DIR` overrides `<sandbox>/vault` and `AG_SWITCHER_SANDBOX_USE_REAL_KEYRING=1` bypasses `<sandbox>/keyring/*.wire` into the live OS Keyring), and sets per-window `AG_E2E_WINDOW_SLOT=<slot>` (`<sandbox>/slots/<slot>/*` for per-slot companion RPC/control).
   - Shared mutable state — `<sandbox>/vault` (incl. `.reconnect-peers.json`), `<sandbox>/home/.gemini/*`, `<sandbox>/appdata/*/state.vscdb`, `<sandbox>/keyring/*.wire`, `<sandbox>/wsl-home/.gemini/*`, `<sandbox>/clipboard.txt`, and `<sandbox>/runtime-state.json` — stays strictly inside `<tempDir>`.
   - **Zero Live Outbound Network in Both Rust & Extension Host:** Under `AG_SWITCHER_SANDBOX_ROOT` (outside `06-live-google-free-accounts.e2e.ts`), Rust Google URLs (`AG_SWITCHER_TEST_GOOGLE_BASE_URL`) bind strictly to `127.0.0.1` / `localhost`, AND Extension Host background `fetch()` calls (e.g., `litellmPricing.ts` remote GitHub catalog) MUST be disabled or routed to loopback so E2E runs remain 100% offline-deterministic.
2. **100% Invisible Zero-Focus-Steal Local Execution (`scripts/run-e2e-hidden.mjs`):**
   - Electron has no native `--headless` flag, and `--window-position=-32000,-32000` is clamped back onto the primary monitor by VS Code (`SetForegroundWindow()`).
   - `npm run test:e2e` invokes `scripts/run-e2e-hidden.mjs`: **Windows** creates a kernel-level Win32 Hidden Desktop (`CreateDesktopW("ag_e2e_hidden_<pid>")`) so 1–3 Electron IDE windows render full DOM/focus/screenshots with **0 visible windows, 0 taskbar icons, and 0 focus theft**; **Linux** uses `xvfb-run -a`; **macOS** calls `app.dock.hide()`. Use `npm run test:e2e:headed` only when visually inspecting windows.
   - Do **NOT** run `npx playwright install` (`PLAYWRIGHT_SKIP_BROWSER_DOWNLOAD=1`); keep `"chat.disableAIFeatures": true`, `"window.dialogStyle": "custom"`, `"files.simpleDialog.enable": true` (required so `exportBackup` / `importBackup` render VS Code's QuickInput file dialog instead of hanging on native OS file pickers!), and `--disable-crash-reporter`.
3. **Worker-Scoped Electron + Multi-Window Peer Spawning (`wb.spawnPeerWorkbench`):**
   - Reuse one primary `WorkerWorkbenchSession` per worker (`~150ms` `wb.resetSandboxForTest()`, closing peer windows cleanly).
   - Drive real HTML clicks across `page` and nested `sidebar` / `explorer` `Frame`s; never `await wb.executeCommand(...)` synchronously on interactive prompts (`openQuickPick`, `addAccountOAuth`, `addAccountByToken`, `addAccountChannel`, `removeAccount`, `exportBackup`, `importBackup`).

## 2. Five Mandatory E2E Completeness & Realism Laws (`TST-007`)

1. **100% Finite Surface & Action Coverage:** Every `contributes.commands` (`17/17`), `contributes.configuration` (`12/12`, incl. `statusBarPool`, `accountLabels`, non-preset values, `syncWsl`, `cliAutoEnableSharedServer`, `autoCaptureOnStartup`, `liveExternalSync`, `modelPricing`, `diagnosticMode`), rendered Webview `[data-action]` (`25/25` across Sidebar & Explorer), `QuickPick` header/inline/bottom action, Footer `set-poll-interval` + `vscode.getState()` hide/re-open rehydration, `ExternalSyncWatcher` live change detection, native modal delete (`Delete` & `Cancel`), Argon2id passphrase-encrypted `v3` + legacy `v2` backup dialogs, and `isBusy` rapid-click single-flight guard MUST have Real-IDE E2E coverage.
2. **Multi-Surface State Parity (`Hero`, `Standby`, `Activity`, `Explorer`, `StatusBar`, `Hover SVG`, `QuickPick`):** Assert every account state (`untracked`, `quota: null`, `503` model-fallback, `low-quota`/`0%` across `any`/`gemini`/`claude` failover pools + Gemini `5h` StatusBar highlight, `403 VALIDATION_REQUIRED`, `403 TOS_VIOLATION` / `is_forbidden`, `400 invalid_grant`) across **both Active (`Hero`, wide & `240px` narrow) and Non-Active (`Standby`) cards plus `StatusBar`, `Hover SVG`, and `QuickPick`**, and assert all 5 `Activity` states (`Scanning`, `Error + Retry`, `Zero-Activity Empty` across `24h`/`7d`/`30d`/`all`, `Populated + +N`, `Singleton Reveal`) across Sidebar & Explorer.
3. **Closed-Loop Recovery & Sandbox `openExternal` / Clipboard Sink Verification (Ban Open-Loop Error Tests):** Route Extension Host external URL launches and clipboard writes (e.g., Remote/SSH `'Copy Auth URL'`) through sandbox-aware helpers inside `extension/src/` that record `{ url, ts }` into `<sandbox>/slots/<slot>/opened-urls.json` and text into `<sandbox>/clipboard.txt` under `AG_SWITCHER_SANDBOX_ROOT` without opening the host OS browser or clobbering the host OS clipboard (never rely on companion monkey-patching of VS Code's per-extension frozen `vscode.env`). Click every recovery CTA (`[Verify]`/`reauth-account`, `[Save]` `capture-current`, `[✕]` `dismiss-error`, Activity `[Retry]`, OAuth PKCE loopback callback + Remote-SSH `'Copy Auth URL'` & `'Paste Callback URL'`, `addAccountChannel` + `EMAIL_REQUIRED` prompt), verify the exact side-effect (`openExternal(validation_url)` vs OAuth login), and run a follow-up refresh proving clean recovery with zero infinite `403` loops and proper Auto-Switch failover when active becomes unhealthy.
4. **Authentic Upstream Wire Schemas, Keyring `.wire` & Multi-Client Runtime Audits:** `MockGoogleCloudServer` MUST serve authentic Google RPC `ErrorInfo` (`error.details[].metadata.validation_url` / `TOS_VIOLATION`), RFC 6749 `400 invalid_grant`, `503` summary -> `fetchAvailableModels` fallback, and `Unified 884354919052` vs `Standard 1071006060591` grants. Switch specs must inspect `<sandbox>/keyring/*.wire` for `VLT-004` `"token": null` cross-slot nulling and exercise `<sandbox>/runtime-state.json` for running `classic` Desktop (`hot_switch`, untouched Desktop `state.vscdb`) and WSL fail-closed guards (`wsl_active_distro` & `wsl_unverifiable_reason`).
5. **Click-and-Outcome & No-CLI-Bypass Rule:** Checking `.toBeVisible()` without clicking and asserting the resulting state change, or calling `invokeCoreCliJson(...)` instead of invoking the VS Code command (`exportBackup`, `importBackup`, `captureCurrent`, `addAccountOAuth`, `addAccountChannel`), counts as **0% E2E coverage**.

## 3. Modular Per-Feature E2E Suite Map (`extension/e2e/specs/`)

| Spec File | Fixture | CI / Local | Covered End-to-End Scenarios |
| :--- | :---: | :---: | :--- |
| `01-onboarding-and-vault.e2e.ts` | `e2e` | 3-OS CI + Local | Empty state, QuickInput `addAccountByToken` (`ya29.` reject + exchange), `captureCurrent`, 32-account/150-char stress, Hero `[⋯]` menu clipboard, Standby `[⋯]` modal `'Delete'` + tombstone vs restore |
| `02-manual-switch-surfaces.e2e.ts` | `e2e` | 3-OS CI + Local | Sidebar `[⇄]`, Status Bar -> QuickPick sort & switch + inline `[🔑]`/`[🗑]` buttons, argumentless Command Palette pickers, suppressed in-webview `contextmenu` + `[⋯]` `Add OAuth Channel…` picker, unified Sync All + WSL sync, offline-only `state.vscdb` + `.vscdb.backup` byte-identity |
| `03-autoswitch-and-alerts.e2e.ts` | `e2e` | 3-OS CI + Local | Low-quota toast + `Mute` + recovery unmute, Control Pod `0s` failover, native Settings UI `0s` failover, `1.5s` cooldown chaining (`Acc 1->2->3`), fail-closed `agy` CLI guard |
| `04-active-thread-hot-reconnect.e2e.ts` | `e2e` | 3-OS CI + Local | `Case 2` idle `GetAuthStatus` (`0` kills), `Case 1` active cascade `RUNNING` `.pb` + `antigravity.reconnect` resume, `Case 2->1` stall promotion, `.reconnect-peers.json` PID scoping |
| `05-activity-explorer-and-themes.e2e.ts` | `e2e` | 3-OS CI + Local | `Activity` tab ranges & `<= 4` model / `<= 3` thread caps, `Activity & Cost Explorer` + live `modelPricing`, 4-theme parity (`Dark`/`Light`/`HC`), strict CSP & XSS defense |
| `06-live-google-free-accounts.e2e.ts` | `e2eLiveGoogle` | Secret CI + Local | Real `googleapis.com` OAuth refresh + CloudCode quota + manual rotation + **3-concurrent-thread live Auto-Switch** across 2–3 real Free Google test accounts |
| `07-multi-window-and-concurrent-threads.e2e.ts` | `e2e` | 3-OS CI + Local | **M3** (3 concurrent threads in 1 window), **M4/M6** (2 windows mixed Active + Idle both directions), **M5/M7** (2 & 3 project windows streaming simultaneously — staggered `bootProtoRunningIds` anti-hijack) |
| `08-antigravity-ide-host.e2e.ts` | `e2eAntigravityIde` | Auto Local | **M8** (real `Antigravity IDE` binary Workbench/QuickPick/Sidebar) + **Real Cross-App `Antigravity IDE` <-> `VS Code`** mixed & dual-active staggered Auto-Switch |
| `09-degraded-states-and-closed-loop-recovery.e2e.ts` | `e2e` | 3-OS CI + Local | **`S3..S8` × 5 Surfaces & Closed-Loop Recovery:** `403 VALIDATION_REQUIRED` (`validation_url` open + heal), `403 TOS_VIOLATION` (`appeal_url` + unhealthy-active failover), `400 invalid_grant` PKCE recovery, `503` `fetchAvailableModels` fallback, and Untracked `[Save]` |
| `10-oauth-pkce-multichannel-backup-and-settings.e2e.ts` | `e2e` | 3-OS CI + Local | Interactive OAuth PKCE loopback + Remote/SSH `Paste Callback URL`, `EMAIL_REQUIRED` + `addAccountChannel` + `VLT-004` `.wire` nulling (incl. all 4 `*-unified-session` markers), `cliAutoEnableSharedServer` Host/WSL non-clobbering, Argon2id passphrase-encrypted `v3` + legacy `v2` `exportBackup`/`importBackup` via `simpleDialog`, modal Cancel/Remove, non-preset `600s`/`35%`, `vscode.getState()` hide/re-open, and live `ExternalSyncWatcher` |
| `11-desktop-app-and-cli-shared-server.e2e.ts` | `e2e` | 3-OS CI + Local | Zero-Interrupt `AG App` (`HubHostKind::DesktopApp` Case 2 idle `GetAuthStatus` & Case 1 exit-code `42` active-thread resume, zero `DesktopClientAdapter` double-kill, zero `.reconnect-peers.json` leak), `agy` CLI `Shared Server` (`cli-server.json` Case 2, Case 2->1, Case 1 `jetbox_summaries_proto.pb` + `conversation_summaries.db` respawn, missing-binary fail-safe), and 4-client simultaneous Auto-Switch |

## 4. Local Execution Commands & On-Demand Reference

```bash
node scripts/build-local.mjs --debug
cd extension && npm run typecheck:e2e && npm run test:e2e
```

Load [references/playwright-vscode-sandbox-patterns.md](./references/playwright-vscode-sandbox-patterns.md) for `WorkbenchTestController`, `spawnPeerWorkbench`, `openExternal` capture, QuickInput `simpleDialog` backup/restore driving, authentic `MockGoogleCloudServer` error payloads, and `.env.e2e.local` setup.
