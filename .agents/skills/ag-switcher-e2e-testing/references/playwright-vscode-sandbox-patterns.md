# Playwright Real-IDE Sandbox Patterns, Closed-Loop Recovery & Hidden Desktop Guide

## 1. Architecture of the Real-IDE E2E Harness (`extension/e2e/` & `scripts/run-e2e-hidden.mjs`)

```text
scripts/
├── run-e2e-hidden.mjs                 # Win32 CreateDesktopW Hidden Desktop / Linux xvfb-run / macOS dock-hide wrapper
└── summarize-e2e-evidence.mjs         # 3-OS Markdown step summary & PNG evidence indexer
extension/
├── playwright.config.ts               # workers: 1, trace/video/screenshot on failure, JSON summary
├── .env.e2e.example                   # Template for optional local Live Free-Account tokens
└── e2e/
    ├── tsconfig.json                  # Strict TS check (`npm run typecheck:e2e`)
    ├── fixtures/
    │   ├── vscode-harness.ts          # `e2e`, `e2eLiveGoogle`, `e2eAntigravityIde` + `spawnPeerWorkbench`
    │   ├── mock-google-server.ts      # Authentic Google OAuth + UserInfo + CloudCode RPC error/fallback server
    │   ├── fake-agy-hub.mjs           # `--ag-fake-hub` Connect-RPC daemon + `SummariesState` protobuf reader
    │   └── mock-antigravity-companion/# `google.google-antigravity@99.99.0` per-slot test companion
    └── specs/
        ├── 01-onboarding-and-vault.e2e.ts
        ├── 02-manual-switch-surfaces.e2e.ts
        ├── 03-autoswitch-and-alerts.e2e.ts
        ├── 04-active-thread-hot-reconnect.e2e.ts
        ├── 05-activity-explorer-and-themes.e2e.ts
        ├── 06-live-google-free-accounts.e2e.ts
        ├── 07-multi-window-and-concurrent-threads.e2e.ts
        ├── 08-antigravity-ide-host.e2e.ts
        ├── 09-degraded-states-and-closed-loop-recovery.e2e.ts
        ├── 10-oauth-pkce-multichannel-backup-and-settings.e2e.ts
        └── 11-desktop-app-and-cli-shared-server.e2e.ts
```

## 2. Multi-Window & Cross-App Peer IDE Recipe (`wb.spawnPeerWorkbench`)

Each open IDE window uses its own `--user-data-dir`, `--extensions-dir`, `workspaceDir`, and `AG_E2E_WINDOW_SLOT` (`<sandbox>/slots/<slot>/*`), while sharing `<sandbox>/vault` (including `.reconnect-peers.json`) and `<sandbox>/home/.gemini/antigravity/daemon/hub_<port>.json`:

```ts
const peerB = await wb.spawnPeerWorkbench({
  slot: 'win-proj-b',
  workspaceName: 'project-beta',
  // Optional: pass resolveDownloadedVSCodeBinary() or resolveInstalledAntigravityIdeBinary()
  // to test real Cross-App (Antigravity IDE <-> VS Code) switching!
});
const sidebarB = await peerB.getSidebarFrame();
```

### Verifying Staggered Per-Window Anti-Hijack Checkpoints (`bootProtoRunningIds`)
When `>= 2` windows simultaneously stream active cascades during a switch, `fake-agy-hub.mjs` decodes `<sandbox>/home/.gemini/antigravity/agyhub_summaries_proto.pb` at the exact instant each Gen-2 hub boots and records `bootProtoRunningIds`:
- Assert Window A's `bootProtoRunningIds` contains **only** Window A's cascades (proving Window B's cascades were temporarily held at `IDLE` during Window A's `Store.Init()`).
- Assert Window B's `bootProtoRunningIds` contains **only** Window B's cascades after `.reconnect-peers.json` triggers Window B's `antigravity.reconnect`.

## 3. Authentic Upstream Wire Payloads & Closed-Loop Recovery Pattern

Never stub Google errors with synthetic one-line strings (`{"error":{"message":"VALIDATION_REQUIRED"}}`). Always mirror real upstream schemas in `mock-google-server.ts` so field extraction across `telemetry/mod.rs -> protocol.rs -> accountCardBuilder.ts -> renderHeroCard / renderStandbyCard` is tested end-to-end:

1. **CloudCode `403 VALIDATION_REQUIRED` (Google RPC `ErrorInfo`):**
   Include `error.details: [{ "@type": "type.googleapis.com/google.rpc.ErrorInfo", reason: "VALIDATION_REQUIRED", domain: "cloudcode-pa.googleapis.com", metadata: { validation_url: "https://accounts.google.com/signin/continue?..." } }]`.
   - Assert **both** `Hero Card` (when active) and `Standby Card` (when non-active) display `Validation Required` (never `"Session expired"`).
   - Click the `[Verify]` CTA (`[data-action="reauth-account"]`, or dedicated `[data-action="verify-account"]` if split), verify captured `openExternal` URL equals `validation_url` (never a blind OAuth login that leaves CloudCode returning `403`), clear the upstream `403`, trigger `refreshAll`, and assert clean recovery without an infinite `403` loop.
2. **CloudCode `403 TOS_VIOLATION` (`Account Suspended`):**
   Include `reason: "TOS_VIOLATION"` + `appeal_url`; assert both `Hero` and `Standby` cards display `Account Suspended` and Auto-Switch skips the suspended standby account.
3. **OAuth Token Refresh `400 invalid_grant` (`Session Expired`):**
   Return HTTP `400` `{"error":"invalid_grant","error_description":"Token has been expired or revoked."}` from `/token`; assert `Hero` & `Standby` display `Session expired`, re-authenticate, and confirm post-refresh recovery.
4. **CloudCode Primary `503` Outage -> `fetchAvailableModels` Fallback:**
   Return HTTP `503` on `/v1internal:retrieveUserQuotaSummary` while `/v1internal:fetchAvailableModels` returns `200 OK` -> assert model quotas still hydrate; when both endpoints fail, assert `.error-banner` renders and `[data-action="dismiss-error"]` dismisses it cleanly.
5. **Interactive Browser OAuth PKCE, Multi-Channel Slot Nulling (`VLT-004`) & Multi-Client Sandbox Runtime:**
   - Route Extension Host external URL opens and clipboard writes (such as Remote/SSH OAuth `'Copy Auth URL'`) inside `extension/src/` through `AG_SWITCHER_SANDBOX_ROOT`-aware `openExternalUrl(uri)` and `writeClipboardText(text)` wrappers (matching `core/src/utils/clipboard.rs` -> `<sandbox>/clipboard.txt`) that record `{ url, ts }` into `<sandbox>/slots/<slot>/opened-urls.json` and clipboard text into `<sandbox>/clipboard.txt` without launching the host OS browser or polluting the host clipboard (note: VS Code's per-extension `vscode.env` object is isolated and non-writable across extensions, so companion monkey-patching cannot intercept it), AND ensure Extension Host `litellmPricing.ts` skips live GitHub `fetch()` when `AG_SWITCHER_SANDBOX_ROOT` is set.
   - Intercept the `127.0.0.1:<port>` `auth_url` emitted via `openExternal` (and test headless `'Copy Auth URL'` + `'Paste Callback URL'` toast actions), complete the loopback HTTP callback with valid `code` & `state`, attach a secondary OAuth channel via `addAccountChannel` (`Standard 1071006060591` + `Unified 884354919052`), and inspect `<sandbox>/keyring/*.wire` on switch to confirm unused slots write `"token": null`.
   - Drive `<sandbox>/runtime-state.json` to verify running `classic` Desktop (`classic_running: true` -> `mode: "hot_switch"` without mutating Desktop `state.vscdb`, plus simulated child `language_server` PID recycling) and fail-closed WSL Auto-Switch (`wsl_active_distro` & `wsl_unverifiable_reason`).
   - Enable `"files.simpleDialog.enable": true` in isolated VS Code user settings so `antigravitySwitcher.exportBackup` and `antigravitySwitcher.importBackup` open VS Code's QuickInput path box (type target `<sandbox>/backup.json` + press `Enter`, followed by the passphrase InputBox for Argon2id `v3` encrypted archives — verifying `PASSPHRASE_REQUIRED` / `INVALID_PASSPHRASE` as well as passphrase-free legacy `v2` restore) instead of blocking on native OS file dialogs.

## 4. Running Live Free-Account Google E2E (`06-live-google-free-accounts.e2e.ts`)

1. Copy `extension/.env.e2e.example` to `extension/.env.e2e.local` (gitignored & `.vscodeignore`d) and paste 2–3 dedicated Free Google Test Account `refresh_token`s (`AG_E2E_REFRESH_TOKEN_1..3` — never echo or log raw values!).
2. Run `cd extension && npm run test:e2e` (runs all suites invisibly inside the Win32 Hidden Desktop on Windows, including Suite `06` against real `googleapis.com` and Suite `08` against real `Antigravity IDE` when installed).
