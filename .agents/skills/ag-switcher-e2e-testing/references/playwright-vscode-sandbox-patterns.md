# Playwright Real-VS-Code Sandbox Patterns, `FakeAgyHub` & 3-OS CI Guide

## 1. Architecture of the Real-VS-Code E2E Harness (`extension/e2e/`)

```text
extension/
├── playwright.config.ts               # workers: 1, trace/video/screenshot on failure, JSON summary
├── .env.e2e.example                   # Template for optional local Live Free-Account tokens
└── e2e/
    ├── tsconfig.json                  # Strict TS check (`npm run typecheck:e2e`)
    ├── fixtures/
    │   ├── vscode-harness.ts          # `e2e` & `e2eLiveGoogle` fixtures + `WorkbenchTestController`
    │   ├── mock-google-server.ts      # Loopback 127.0.0.1 OAuth + UserInfo + CloudCode HTTP server
    │   ├── fake-agy-hub.mjs           # `--ag-fake-hub` Connect-RPC child process (`hub_<port>.json`)
    │   └── mock-antigravity-companion/# `google.google-antigravity` test companion (`exports.port`, `antigravity.reconnect`, 50ms RPC)
    └── specs/
        ├── 01-onboarding-and-vault.e2e.ts
        ├── 02-manual-switch-surfaces.e2e.ts
        ├── 03-autoswitch-and-alerts.e2e.ts
        ├── 04-active-thread-hot-reconnect.e2e.ts
        ├── 05-activity-explorer-and-themes.e2e.ts
        └── 06-live-google-free-accounts.e2e.ts
```

## 2. Key `WorkbenchTestController` (`wb`) Recipes

### Seeding Deterministic Accounts & Active Selection
```ts
await wb.seedAccounts(
  [
    {
      id: 'acc-alpha',
      email: 'alpha.ultra@corp.example',
      refreshToken: '1//0gE2EAlphaRefreshTokenPrimaryAccount1111111111',
      tier: 'Google AI Ultra',
      gemini5h: 0.92,
      gemini7d: 0.88,
      claude5h: 0.64,
      claude7d: 0.81,
    },
  ],
  'alpha.ultra@corp.example',
);
```

### Simulating `Case 2` (Idle) vs `Case 1` (Active Streaming Thread) `agy --hub`
- **`Case 2` (Idle Window):**
  ```ts
  await wb.startFakeHub({ activeEmail: 'alpha.ultra@corp.example', runningCascades: [] });
  await wb.executeCommand('antigravitySwitcher.refreshAll');
  ```
  Switching calls `/GetAuthStatus` in-place (`bootGeneration === 1`, `reconnectCount === 0`, `hubPid` unchanged).
- **`Case 1` (Active Running Thread):**
  Seed `<sandbox>/home/.gemini/antigravity/conversations/<cascadeId>.db`, then:
  ```ts
  await wb.startFakeHub({
    activeEmail: 'alpha.ultra@corp.example',
    runningCascades: ['cascade-live-01'],
    expectedResumeCascades: ['cascade-live-01'],
  });
  ```
  Switching terminates the child `fake-agy-hub.mjs` (`getAuthStatusCalls === 0`), runs `cascade_resume.rs` to write `CASCADE_RUN_STATUS_RUNNING` (`[0x28, 0x02]`) into `agyhub_summaries_proto.pb`, drains `exports.port`, calls `antigravity.reconnect`, and boots `bootGeneration === 2` with `resumedFromRunningProto === true` and `streamedChunks` containing `resumed-gen2-as-<newEmail>`.

### Controlling Host Process / WSL / SQLite Runtime State Without Touching the Real OS
```ts
wb.writeRuntimeState({
  ide_running: true,
  classic_running: false,
  agy_cli_active: false,
  wsl_active_distro: 'Ubuntu-24.04',
});
```

### Saving 3-OS PR Evidence Screenshots
```ts
await wb.saveEvidenceScreenshot('03-autoswitch-control-pod-failover');
```
Writes `extension/test-results/evidence/<platform>-<slug>.png`, automatically indexed by `scripts/summarize-e2e-evidence.mjs` into `$GITHUB_STEP_SUMMARY` and uploaded to `e2e-evidence-<os>`.

## 3. Running Live Free-Account Google E2E (`06-live-google-free-accounts.e2e.ts`)

1. Copy `extension/.env.e2e.example` to `extension/.env.e2e.local` (gitignored & `.vscodeignore`d) and paste 2–3 dedicated Free Google Test Account `refresh_token`s (`AG_E2E_REFRESH_TOKEN_1..3`). Never use personal primary accounts.
2. Run `cd extension && npx playwright test e2e/specs/06-live-google-free-accounts.e2e.ts`.
3. `e2eLiveGoogle` omits `AG_SWITCHER_TEST_GOOGLE_BASE_URL` so `ag-switcher-core` talks to real `oauth2.googleapis.com` and CloudCode `retrieveUserQuotaSummary`, while `AG_SWITCHER_SANDBOX_ROOT` still confines all vault/keyring/gemini files to `os.tmpdir()` and `FakeAgyHub` injects a `4%` live-quota signal so 3-account Auto-Switch executes deterministically without burning real LLM tokens.

## 4. Cross-OS Troubleshooting Checklist

- **Nested Webview `<iframe>` Detached After Full Reload:** Always re-acquire via `await wb.getSidebarFrame()` or `await wb.getExplorerFrame()` if an operation disposes and recreates the webview container.
- **Interactive Commands Hanging `executeCommand`:** Commands calling `showInputBox`, `showQuickPick`, or `{ modal: true }` dialogs resolve **only after** the user dismisses the UI. Trigger via real HTML click or `const pending = wb.executeCommand(...);`, interact with `.quick-input-widget` / `.monaco-dialog-box`, then `await pending`.
- **Linux CI Headless Display:** Always run under `xvfb-run -a --server-args="-screen 0 1440x900x24" npm run test:e2e` on `ubuntu-latest` (with `--no-sandbox` already set in `vscode-harness.ts` for Ubuntu 24.04 AppArmor compatibility).
