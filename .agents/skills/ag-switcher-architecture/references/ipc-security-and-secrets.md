# IPC, Webview Security & Secrets Reference

Distilled from `microsoft/vscode-docs/api/extension-guides/webview.md`, `getsentry/skills/security-review`, and `antigravity-account-switcher` `protocol.rs` / `coreClient.ts`.

---

## 1. Extension Host <-> Rust Sidecar IPC Contract

### 1.1 Safe Subprocess Invocation (`coreClient.ts`)
- **Always** invoke `ag-switcher-core` via `child_process.execFile(binaryPath, ['--json', ...args], options)` (or `child_process.spawn(binaryPath, ['--json', ...args], { shell: false, windowsHide: true, stdio: ['pipe', 'pipe', 'pipe'] })` for NDJSON streaming commands) — NEVER `exec()`, `execSync()`, or `shell: true`.
- **Always** enforce explicit bounds on one-shot `execFile` commands:
  - `timeout`: `5_000ms` (`ping`), `10_000–15_000ms` (`list`/`status`/`backup`/`conv-catalog`), `30_000–60_000ms` (`capture`/`quota`), `45_000ms` (`switch`/`add-token`).
  - `maxBuffer`: `4 * 1024 * 1024` (4 MB ceiling).
  - `windowsHide: true` (prevents flashing console windows on Windows).
- **Stdin Secret Delivery (Zero-Argv Exposure):**
  - `add-token`: write `{"token_input":"..."}` to child `stdin` and close `stdin`.
  - `oauth-login`: accept `{"event":"auth_url",...}` over NDJSON `stdout` and deliver manual Remote/SSH callback paste via `{"manual_input":"..."}` on `stdin`.
- **Strict Channel Separation:**
  - `stdout`: single valid JSON `ResponseEnvelope<T>` (`{ ok: true, data }` or `{ ok: false, error: { code, message } }`), or documented NDJSON event lines for `oauth-login`.
  - `stderr`: diagnostic logs only (never mixed into `stdout`).

### 1.2 Schema Parity & Redaction (`protocol.rs` <-> `types.ts`)
- Any field added/renamed in `core/src/protocol.rs` MUST be updated atomically in `extension/src/core/types.ts`.
- **Redaction Invariant:** `AccountView` MUST NEVER include `access_token`, `refresh_token`, `id_token`, `client_secret`, or raw Keyring blobs.
- Treat all strings coming from external/OAuth/vault data (`email`, `name`, `subscription_tier`, `detail`, `reset_time`) as **untrusted display text** — never interpolate unescaped into HTML or trusted Markdown (`MarkdownString.isTrusted = false`).

---

## 2. Secrets & Credential Storage Boundary

| Data Class | Authorized Store | Forbidden Stores |
| :--- | :--- | :--- |
| OAuth `access_token`, `refresh_token`, `id_token`, Telemetry IDs | Rust HKDF + AES-256-GCM AAD Vault (`~/.antigravity-switcher/`) + OS Keyring | `settings.json`, `globalState`, `workspaceState`, `.reconnect-peers.json`, `OutputChannel`, `console.log`, tooltips |
| Extension-managed secrets *(if any added in future)* | `context.secrets` (`vscode.SecretStorage`), passed via `stdin` | CLI `argv`, `settings.json`, `globalState`, `workspaceState`, plain JSON files |
| Non-sensitive UI prefs (alert threshold, poll interval, WSL toggle, muted alert IDs) | VS Code `configuration` (`settings.json`) / `context.globalState` | Hardcoded constants or unencrypted custom dotfiles |

---

## 3. Webview Security Blueprint (Mandatory Whenever Any Webview Exists)

### 3.1 Cryptographic Nonce + Strict CSP
Generate a fresh 128-bit+ random nonce via `crypto.randomBytes(16).toString('base64')` on every HTML render:

```html
<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="UTF-8" />
  <meta http-equiv="Content-Security-Policy" content="
    default-src 'none';
    img-src ${webview.cspSource} https: data:;
    font-src ${webview.cspSource};
    style-src ${webview.cspSource};
    script-src 'nonce-${nonce}';
  " />
  <meta name="viewport" content="width=device-width, initial-scale=1.0" />
  <link rel="stylesheet" href="${styleUri}" />
  <title>Antigravity Account Switcher</title>
</head>
<body>
  <div id="root"></div>
  <script nonce="${nonce}" src="${scriptUri}"></script>
</body>
</html>
```

**Hard Security Bans:**
- NO `'unsafe-inline'` or `'unsafe-eval'` in `script-src`.
- NO `http:` origins in `img-src`, `connect-src`, or `script-src`.
- NO `enableScripts: true` if the Webview is static read-only content.
- Restrict `localResourceRoots` strictly to `[vscode.Uri.joinPath(context.extensionUri, 'dist'), vscode.Uri.joinPath(context.extensionUri, 'media')]` (never open workspace root unless explicitly needed).
- Sanitize all interpolated user/workspace/file-path values; prefer `textContent` over `innerHTML`.

### 3.2 Typed `postMessage` Contract
Define a shared discriminated union and validate message shape at the boundary:

```ts
export type WebviewToExtMsg =
  | { type: 'ready' }
  | { type: 'switchAccount'; accountId: string; target: 'all' | 'ide' | 'classic' | 'agy' }
  | { type: 'refreshQuotas' };

export type ExtToWebviewMsg =
  | { type: 'stateUpdate'; payload: ListResponse; alertThreshold: number }
  | { type: 'switchStatus'; accountId: string; phase: 'loading' | 'done' | 'error'; message?: string };
```

- **Host validation:** validate `typeof msg?.type === 'string'` and every argument type/allowlist (`target` in `['all','ide','classic','agy']`) before passing to `CoreClient`.
- **Private VS Code API handle:** call `const vscode = acquireVsCodeApi()` once inside a module/IIFE closure — **never** expose it on `window` or `globalThis`.

### 3.3 State Persistence (`getState`/`setState` vs `retainContextWhenHidden`)
- **Default:** Keep Webviews stateless + persist lightweight UI state (expanded row IDs, active filter, scroll offset) via `vscode.setState(state)` and restore via `vscode.getState()`.
- **Avoid `retainContextWhenHidden: true`:** It keeps the hidden iframe DOM + JS heap alive indefinitely. Only permit it if state cannot be serialized quickly AND document the justification in code comments + PR review.
