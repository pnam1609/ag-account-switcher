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
2. **In-Place Hub Hot-Reconnect & Active-Cascade Auto-Resume:** Account switching for VS Code, VS Code forks, and Antigravity IDE ALWAYS runs in-place (`core/src/switcher/hub_rpc.rs` + `core/src/switcher/cascade_resume.rs`) and NEVER closes IDE windows (preserving integrated terminals, tasks, debug sessions, and unsaved files). Under `Safe` mode (`Auto-Switch` with `threadProtectionMode = "safe"`), it probes `GetAllCascadeTrajectories` *before* mutating OS Keyring or `~/.gemini/*`, deferring (`deferred = true`) while any cascade is `RUNNING`. On manual switch (or `Force` / idle `Auto-Switch`), it snapshots `running_cascade_ids` per `host_root_pid`, writes OS Keyring (`Unified` + `Standard`) + `~/.gemini/*`, directly terminates only child `agy --hub` / `language_server` subprocesses (NEVER calling `GetAuthStatus` or `/Restart` RPC on an account-changing live hub), re-asserts Keyring, stamps `RUNNING` resume checkpoints in `agyhub_summaries_proto.pb` & `conversation_summaries.db` (staggered per host across 2+ open IDEs), and invokes `vscode.commands.executeCommand('antigravity.reconnect')` (plus a zero-secret `.reconnect-peers.json` signal watched by `ExternalSyncWatcher` in open peer IDEs) for `0ms`-backoff `1–2s` reconnection (with legacy `<= 2.5` descendant `language_server` Hot-Switch `<= 15s` fallback).
3. **Standalone Desktop `2.40+` Clean Restart:** Running standalone `Antigravity Desktop >= 2.40.0` (`classic`) pre-verifies Unified keyring grant alignment before clean shutdown -> offline `state.vscdb` + onboarding sync -> zero-handle-inheritance detached relaunch (staying closed as `credentials_only` when stopped).
4. **Offline-Only SQLite & Onboarding Protection:** Mutate `state.vscdb` (`targets::vscdb_store`) strictly while the target client is closed (`!running` -> `credentials_only` or standalone Desktop `2.40+` post-exit), never while an IDE is open in RAM; always use `busy_timeout(2000ms)` + `.vscdb.backup` + `IMMEDIATE` transactions, preserve onboarding/ToS flags, and clear stale `jetskiStateSync.agentManagerInitState`.
5. **Auto-Switch Safety:** Fail-closed when any `agy` CLI process is running on host or WSL (`/proc` probe) + 60s cooldown; never close the IDE automatically during background Auto-Switch.
6. **Zero Secret Leakage:** Raw OAuth tokens stay strictly inside the HKDF + AES-256-GCM AAD vault (`~/.antigravity-switcher/`) + OS Keyring and pass exclusively via `stdin` (or zero-leak OS clipboard piping via `copy-token`). Never emit secrets over `protocol.rs`, `.reconnect-peers.json`, `argv`, `stdout`, `OutputChannel`, `globalState`, or UI tooltips.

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
- Deliver runtime secrets (refresh tokens on `add-token`, manual OAuth callback URLs) exclusively over `stdin`, never CLI `argv`; ensure relaunched standalone Desktop `2.40+` GUI clients (`start_executable_detached`) never inherit `stdout`/`stderr` pipe handles (`bInheritHandles = FALSE`, `DETACHED_PROCESS | CREATE_BREAKAWAY_FROM_JOB`).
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
