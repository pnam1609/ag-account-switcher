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
2. **Per-Window Adaptive Switch & Active-Cascade Auto-Resume (Zero Window Closes):** Account switching for VS Code, VS Code forks, and Antigravity IDE ALWAYS runs per window (`window_host_pid` in `core/src/switcher/hub_rpc.rs` + `core/src/switcher/cascade_resume.rs`) and NEVER closes IDE windows (preserving integrated terminals, tasks, debug sessions, and unsaved files). On both manual switch and Auto-Switch, it partitions open IDE project windows by `window_host_pid`, writes OS Keyring (`Unified` + `Standard`) + `~/.gemini/*`, switches **idle windows (`Case 2`, `0` running cascades)** in-place via `GetAuthStatus` (`<= 1.5s`, `0` hub kills, `initiator_reconnect_required = false`, excluded from `.reconnect-peers.json`), and hot-reconnects **only active-thread windows (`Case 1`, `>= 1` running cascades)** by terminating only their child `agy --hub` subprocesses (NEVER calling `GetAuthStatus` or `/Restart` RPC on an active-thread hub), re-asserting Keyring, guarding staggered `RUNNING` resume checkpoints across `agyhub_summaries_proto.pb` & `conversation_summaries.db`, and setting `initiator_reconnect_required = true` / scoped zero-secret `.reconnect-peers.json` for `0ms`-backoff `1–2s` `antigravity.reconnect` (promoting an unresponsive `Case 2` window to `Case 1` only if `GetUserStatus` fails to adopt `target_email`).
3. **Zero-Interrupt Standalone Desktop (`classic`) & `agy` CLI (`Shared Server`) Auto-Resume:** Running standalone `Antigravity Desktop` (`AG App` `v2.42+`, `HubHostKind::DesktopApp`) NEVER closes `Antigravity.exe`; idle `AG App` windows switch in-place via `GetAuthStatus` (`Case 2`), while active-thread `AG App` windows hot-restart child `language_server` with self-restart exit code `42` (`0ms` respawn, `0` crash-counter increments, coordinated `agyhub_summaries_proto.pb` & `conversation_summaries.db` checkpoints, excluded from IDE `.reconnect-peers.json`, and zero redundant `DesktopClientAdapter` double-kills). Running `agy` CLI in `Shared Server` mode (`~/.gemini/antigravity-cli/daemon/cli-server.json`, non-destructively configured via `antigravitySwitcher.cliAutoEnableSharedServer`, default `true`) likewise switches idle `agy server` daemons via `GetAuthStatus` and hot-restarts active-turn daemons via `cli_server.rs` (`jetbox_summaries_proto.pb` + `conversation_summaries.db` + `agy server start`).
4. **Offline-Only SQLite & Onboarding Protection:** Mutate `state.vscdb` (`targets::vscdb_store`) strictly while the target client is closed (`!running` -> `credentials_only`), never while an IDE or Desktop client holds `state.vscdb` in RAM; always use `busy_timeout(2000ms)` + `.vscdb.backup` + `IMMEDIATE` transactions, preserve onboarding/ToS flags, and clear stale `jetskiStateSync.agentManagerInitState`.
5. **Auto-Switch Safety:** Seamlessly switches & auto-resumes `agy` CLI sessions backed by a live `Shared Server` (`cli-server.json`), while failing closed when any unmanaged `agy --no-server` / embedded standalone CLI process is running on host or WSL (`/proc` probe) + 60s cooldown; never close any IDE or Desktop window during background Auto-Switch.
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
- Deliver runtime secrets (refresh tokens on `add-token`, manual OAuth callback URLs) exclusively over `stdin`, never CLI `argv`; ensure any detached subprocess spawns (`start_executable_detached`) never inherit `stdout`/`stderr` pipe handles (`bInheritHandles = FALSE`, `DETACHED_PROCESS | CREATE_BREAKAWAY_FROM_JOB`).
- Keep `extension/src/core/types.ts` strictly synchronized with `core/src/protocol.rs`. Logs go strictly to `stderr`; `stdout` emits only `ResponseEnvelope<T>` JSON (or documented NDJSON events).
- Redact secrets in error handling before logging to `OutputChannel` or surfacing to VS Code notifications.

### 4.2 Webview Security & State
- **Strict CSP:** `<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src ${webview.cspSource}; script-src 'nonce-${nonce}'; img-src ${webview.cspSource} data:; font-src ${webview.cspSource};">` — cryptographic per-render `nonce`, zero `unsafe-inline` scripts, zero external `http:`/`https:` loads.
- **Minimal `localResourceRoots`:** restrict to `[vscode.Uri.joinPath(context.extensionUri, 'dist'), vscode.Uri.joinPath(context.extensionUri, 'media')]`; convert URIs exclusively with `webview.asWebviewUri(...)`.
- **Typed `postMessage` + Sanitization:** define discriminated unions, runtime-validate incoming payloads before acting, keep `acquireVsCodeApi()` inside an IIFE closure, and HTML-escape dynamic strings.
- **Stateless persistence:** use `vscode.getState()` / `vscode.setState()`. **Do NOT enable `retainContextWhenHidden: true`** unless explicitly justified.
- **Extension-side secrets:** if the extension ever stores a secret directly, use `context.secrets` (`vscode.SecretStorage`) — NEVER `globalState` or `settings.json`.

### 4.3 External Browser Launches, Focus-Return Recovery & Domain Copy (`sandboxEnv.ts`, `switcherController.ts`)
- **Query-Preserving `vscode.Uri` & Sandbox Shim Fidelity:** Never pass complex percent-encoded nested query URLs (`validation_url` `continue=https%3A%2F%2F...&plt=...`, OAuth `auth_url`, `reportIssue` `&logs=...`) through naked `vscode.Uri.parse(rawUrl)` into `vscode.env.openExternal` (which decodes `%3D`/`%26`/`%2B`/`%2F` and corrupts nested tokens); construct a query-preserving `vscode.Uri` and run that **identical serializer before writing `<sandbox>/slots/<slot>/opened-urls.json`** so sandbox E2E tests verify exact wire URIs.
- **Focus-Return Auto-Recheck on Passive-Poll-Excluded States:** Whenever an account excluded from passive background polling (`validation_blocked`, `banned`, `quota.is_forbidden`) opens an external verification/appeal browser flow, track the pending verification and auto-recheck on `vscode.window.onDidChangeWindowState` (`focused: true`, with bounded cooldown/expiry) instead of relying solely on an auto-hiding toast button.
- **Domain Vocabulary (`"active"`):** Reserve `"active"` / `"is now active"` in user-facing notifications and UI strictly for the **currently switched-in Active account** (`active_on.length > 0`), never for a newly verified/unlocked Standby account.

## 5. On-Demand References (Load Only What You Need)

| Task | Load Reference |
| :--- | :--- |
| Activation events, esbuild/packaging, Disposable & memory-leak patterns, polling/concurrency guards | [references/lifecycle-and-disposables.md](./references/lifecycle-and-disposables.md) |
| Sidecar IPC contract, Webview CSP + `nonce`, typed `postMessage`, `getState`/`setState`, `SecretStorage` vs Rust Vault | [references/ipc-security-and-secrets.md](./references/ipc-security-and-secrets.md) |
