---
name: ag-switcher-architecture
description: >-
  Use when designing, implementing, or refactoring Extension Host architecture,
  activation events, esbuild bundling, Disposable/memory lifecycle, Rust sidecar
  IPC (coreClient.ts <-> protocol.rs), SecretStorage/vault security, or Webview
  CSP/postMessage/state persistence in AG Account Switcher (`ag-account-switcher`).
---

# AG Account Switcher — Extension Architecture & Hygiene

This extension uses a **Hybrid Architecture**: a thin VS Code Node.js shell (`extension/src/`) delegating credential, keyring, SQLite, process, and quota operations to the compiled Clean-Room Rust sidecar (`core/` -> `ag-switcher-core(.exe)`).

## 1. Non-Negotiable Core & Switcher Invariants

Every architectural change must preserve these invariants (load `ag-switcher-rust-core` when editing `core/src/`):
1. **Never Auto-Launch Stopped Apps:** Sync All writes updated credentials silently for stopped apps (`ide`, `classic`, `agy` -> `mode: "credentials_only"`) and ONLY reloads/restarts **running** processes.
2. **Coordinated Clean IDE Restart & 3-Tier Zero-Interrupt Switching:** Manual switch with `Restart IDE` ON (`cleanRestartOnSwitch`, routed per target via `doesTargetIncludeCurrentHost`) runs `prepare-relaunch` -> `workbench.action.quit` (plus `0ms` `.relaunch-peers.json` peer `ExternalSyncWatcher` broadcast) -> detached `finish-relaunch` with Per-Host Staggered Checkpoint Handoff (zero Welcome modals + isolated active-chat resumption across multiple open IDEs). In-place / Auto-Switch checks `GetAllCascadeTrajectories` *before* mutating OS Keyring in `safe` mode (queueing while chat threads stream), then executes Tier 1 (`GetAuthStatus` `<= 6s`) -> Tier 2 (`GetAllCascadeTrajectories`) -> Tier 3 (`Restart` RPC `<= 8s`), with legacy `<= 2.5` descendant `language_server` Hot-Switch (`<= 15s`) fallback.
3. **Desktop 2.40+ Clean Restart:** Running Antigravity Desktop `>= 2.40.0` pre-verifies Unified keyring grant alignment before clean shutdown -> credential sync -> relaunch.
4. **Offline-Only SQLite & Onboarding Protection:** Mutate `state.vscdb` (`targets::vscdb_store`) strictly while the target IDE is closed (`finish-relaunch` or `!running` -> `credentials_only`), never while Electron holds `state.vscdb` in RAM; always use `busy_timeout(2000ms)` + `.vscdb.backup` + `IMMEDIATE` transactions, preserve onboarding/ToS flags, and clear stale `jetskiStateSync.agentManagerInitState`.
5. **Auto-Switch Safety:** Fail-closed when any `agy` CLI process is running on host or WSL (`/proc` probe) + 60s cooldown; never close the IDE automatically during background Auto-Switch.
6. **Zero Secret Leakage:** Raw OAuth tokens stay strictly inside the HKDF + AES-256-GCM AAD vault (`~/.antigravity-switcher/`) + OS Keyring and pass exclusively via `stdin` (or zero-leak OS clipboard piping via `copy-token`). Never emit secrets over `protocol.rs`, `.relaunch.json`, `argv`, `stdout`, `OutputChannel`, `globalState`, or UI tooltips.

## 2. Activation Events & Bundle Performance

- **NEVER use `"*"` in `activationEvents`.**
- Rely on VS Code `>= 1.74` implicit activation (`onCommand`, `onView`) whenever possible. Keep `"onStartupFinished"` ONLY because the Status Bar & optional startup auto-capture/polling must initialize passively after workbench startup — **never** run blocking synchronous I/O or wait on remote quota network calls inside `activate()`.
- **Slim `esbuild` bundle:** keep `extension/esbuild.mjs` targeting `platform: 'node'`, `format: 'cjs'`, `external: ['vscode']`, `--production` minification without inline source maps. Because `esbuild` strips types without checking, ALWAYS pair builds with `tsc --noEmit`.
- **Zero native `.node` addons** in `extension/` (Antigravity IDE and VS Code ship different Node ABIs; all OS FFI lives in `core/`). Keep `.vscodeignore` excluding `src/`, `node_modules/`, maps, and dev artifacts.

## 3. Disposable & Memory Leak Hygiene (Zero-Leak Standard)

- **Own every resource:** Push ALL top-level disposables (`OutputChannel`, `StatusBarItem`, `WebviewViewProvider`, `ExternalSyncWatcher`, registered commands, `workspace.onDidChangeConfiguration`, timers wrapped as `{ dispose: () => clearInterval(id) }`) into `context.subscriptions`.
- **Never register inside repeated calls:** Methods/commands invoked multiple times MUST NOT call `context.subscriptions.push(...)` unboundedly. Replace prior subscriptions using a single-slot `MutableDisposable` pattern (dispose old before assigning new).
- **One-shot lifecycle cleanup:** On `WebviewPanel`/`WebviewView` `onDidDispose`, immediately clear all intervals/timeouts, remove message listeners, and drop panel references.
- **No overlapping polls / concurrent switches:** Guard background quota polling and `runSwitch` with an in-flight lock / single-flight promise so rapid clicks or slow sidecar calls cannot race or overlap.

## 4. Sidecar IPC & Typed Webview Security Contract

### 4.1 Extension Host <-> Rust Sidecar (`coreClient.ts` <-> `protocol.rs`)
- Invoke `ag-switcher-core` strictly via `child_process.execFile` (one-shot JSON commands with bounded `timeout` and `maxBuffer`) or `child_process.spawn` (`shell: false`, `windowsHide: true` for NDJSON streaming commands such as `oauth-login`) — **NEVER** `exec()` or shell string interpolation.
- Deliver runtime secrets (refresh tokens on `add-token`, manual OAuth callback URLs) exclusively over `stdin`, never CLI `argv`; ensure detached workers (`finish-relaunch`) and relaunched GUI clients (`start_executable_detached`) never inherit `stdout`/`stderr` pipe handles (`bInheritHandles = FALSE`).
- Keep `extension/src/core/types.ts` strictly synchronized with `core/src/protocol.rs`. Logs go strictly to `stderr`; `stdout` emits only `ResponseEnvelope<T>` JSON (or documented NDJSON events).
- Redact secrets in error handling before logging to `OutputChannel` or surfacing to VS Code notifications.

### 4.2 Webview Security & State
- **Strict CSP:** `<meta http-equiv="Content-Security-Policy" content="default-src 'none'; img-src ${webview.cspSource} https:; style-src ${webview.cspSource}; script-src 'nonce-${nonce}';">` — cryptographic per-render `nonce`, zero `unsafe-inline` scripts, zero `http:` loads.
- **Minimal `localResourceRoots`:** restrict to `[vscode.Uri.joinPath(context.extensionUri, 'dist'), vscode.Uri.joinPath(context.extensionUri, 'media')]`; convert URIs exclusively with `webview.asWebviewUri(...)`.
- **Typed `postMessage` + Sanitization:** define discriminated unions, runtime-validate incoming payloads before acting, keep `acquireVsCodeApi()` inside an IIFE closure, and HTML-escape dynamic strings.
- **Stateless persistence:** use `vscode.getState()` / `vscode.setState()`. **Do NOT enable `retainContextWhenHidden: true`** unless explicitly justified.
- **Extension-side secrets:** if the extension ever stores a secret directly, use `context.secrets` (`vscode.SecretStorage`) — NEVER `globalState` or `settings.json`.

## 5. On-Demand References (Load Only What You Need)

| Task | Load Reference |
| :--- | :--- |
| Activation events, esbuild/packaging, Disposable & memory-leak patterns, polling/concurrency guards | [references/lifecycle-and-disposables.md](./references/lifecycle-and-disposables.md) |
| Sidecar IPC contract, Webview CSP + `nonce`, typed `postMessage`, `getState`/`setState`, `SecretStorage` vs Rust Vault | [references/ipc-security-and-secrets.md](./references/ipc-security-and-secrets.md) |
