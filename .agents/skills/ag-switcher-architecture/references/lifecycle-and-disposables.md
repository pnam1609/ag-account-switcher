# Extension Lifecycle, Performance & Memory-Leak Reference

Distilled from `microsoft/vscode/.github/skills/memory-leak-audit`, `microsoft/vscode-docs/api/references/activation-events.md`, and `microsoft/vscode-docs/api/working-with-extensions/bundling-extension.md`.

---

## 1. Activation Events & Startup Budget

| Activation Event | Status | Guidance for Antigravity Account Switcher |
| :--- | :--- | :--- |
| `"*"` | **FORBIDDEN** | Blocks VS Code startup and flags marketplace/perf audits. |
| `"onStartupFinished"` | **Allowed (Current)** | Fires passively *after* startup completes; appropriate for showing Status Bar & optional background auto-capture/polling. |
| Implicit (`onCommand`, `onView`) | **Preferred for features** | Since `engines.vscode` is `^1.90.0` (`>= 1.74`), commands and views auto-activate without explicit entries. |
| `"onWebviewPanel:<viewType>"` | **Required if serialized** | Needed only if registering a `WebviewPanelSerializer`. |

### Fast `activate()` Checklist
- Register commands, `StatusBarItem`, `WebviewViewProvider` (`SidebarProvider`), and disposables synchronously in `< 20ms`.
- Kick off `core.ping()`, `autoCaptureOnStartup`, and initial `refreshState(false)` asynchronously *without* throwing unhandled rejections out of `activate()`.
- Never run remote quota network calls (`refreshState(true)`) synchronously on the activation critical path; show cached local vault state immediately, then refresh quotas asynchronously on schedule.
- Re-read `pollIntervalSeconds` dynamically via `vscode.workspace.onDidChangeConfiguration` (disposable!) so changing settings updates the timer without reloading the window.

---

## 2. `esbuild` & Packaging Hygiene

- **Separate Typecheck:** `esbuild` strips TypeScript annotations without type-checking. Always run `npm run typecheck` (`tsc --noEmit`) before `npm run compile` / `vsce package`.
- **Production Bundle:** Ensure production packaging runs `node esbuild.mjs --production` (minifies JS, drops sourcemaps, keeps `external: ['vscode']`).
- **Platform Sidecar Resolution (`coreClient.ts`):**
  1. Universal VSIX: `bin/<platform>-<arch>/ag-switcher-core(.exe)`
  2. Platform-specific VSIX: `bin/ag-switcher-core(.exe)`
  3. Dev F5 fallback: `../core/target/{release,debug}/ag-switcher-core(.exe)`
- **Executable bit on POSIX:** CI/packaging must verify `chmod +x` on `ag-switcher-core` for `darwin-*` and `linux-*`.

---

## 3. Disposable & Memory-Leak Audit Patterns

Adapted directly from VS Code's 6-step `memory-leak-audit` for VS Code Extensions:

### Pattern 1: Every Custom Provider / Controller Owning Listeners or Timers Implements `vscode.Disposable`
```ts
// BAD: Provider owns listeners/emitters/timers that are never disposed
const sidebarProvider = new SidebarProvider(context.extensionUri);

// GOOD: implement dispose() and push to context.subscriptions
export class SidebarProvider implements vscode.WebviewViewProvider, vscode.Disposable {
  private readonly viewDisposables: vscode.Disposable[] = [];
  public dispose(): void {
    while (this.viewDisposables.length) {
      this.viewDisposables.pop()?.dispose();
    }
  }
}
context.subscriptions.push(output, statusBar, sidebarProvider);
```

### Pattern 2: Wrap Timers & Watchers as Disposables
```ts
function registerInterval(fn: () => void, ms: number): vscode.Disposable {
  const handle = setInterval(fn, ms);
  return new vscode.Disposable(() => clearInterval(handle));
}
```
Never leave raw `setInterval` / `setTimeout` unmanaged across extension deactivation or Webview disposal.

### Pattern 3: Single-Slot Replacement (`MutableDisposable`) for Repeated Operations
Never push into `context.subscriptions` inside a command handler or refresh loop (each call leaks a registration until window reload):

```ts
class MutableDisposable<T extends vscode.Disposable> implements vscode.Disposable {
  private current: T | undefined;
  public set value(next: T | undefined) {
    if (this.current === next) return;
    this.current?.dispose();
    this.current = next;
  }
  public dispose(): void {
    this.current?.dispose();
    this.current = undefined;
  }
}
```
Use `MutableDisposable` for reconfigurable poll timers, active Webview listeners, or per-panel message subscriptions.

### Pattern 4: Webview Panel & View Scoped Disposal
Tie every Webview listener and timer to a panel-local `disposables: vscode.Disposable[]` array cleared inside `panel.onDidDispose`:

```ts
const panelDisposables: vscode.Disposable[] = [];
panel.webview.onDidReceiveMessage(handleMessage, undefined, panelDisposables);
panel.onDidChangeViewState(handleViewState, undefined, panelDisposables);
panel.onDidDispose(() => {
  currentPanel = undefined;
  while (panelDisposables.length) {
    panelDisposables.pop()?.dispose();
  }
}, undefined, context.subscriptions);
```
Inside Webview DOM code: never assign repeated `.onclick =` or leak `window.addEventListener('message', ...)` on re-render; attach listeners once or clean up with `AbortController` (`signal`).

### Pattern 5: Single-Flight / Concurrency Guard for Switch & Poll
- Maintain an `inFlightSwitch: Promise<void> | null` guard so rapid double-clicks on Status Bar / Sidebar card / QuickPick / Low-Quota Toast cannot launch concurrent `ag-switcher-core switch` processes that race on Keyring writes or Hub hot-reconnects.
- Maintain a `lastAlertedKey` + cooldown timestamp (plus user mute set) in `checkLowQuotaAlert` so polling every `pollIntervalSeconds` does not repeatedly pop identical `showWarningMessage` toasts.

### Quick Leak-Check Table

| Resource | Must Do | Leak Anti-Pattern |
| :--- | :--- | :--- |
| `vscode.EventEmitter` / `ExternalSyncWatcher` | `.dispose()` via owner in `context.subscriptions` | Unregistered emitter or `.reconnect-peers.json` file watcher |
| `setInterval` / `setTimeout` | Clear on `onDidDispose` and `deactivate()` | Uncleaned timer firing on disposed panel |
| Command / refresh subscriptions | `MutableDisposable` (max 1 active) | `context.subscriptions.push(...)` inside handler |
| Webview `onDidReceiveMessage` | Dispose inside `panel.onDidDispose` | Registering on `context.subscriptions` per open/close |
| Polling / Switch async calls | Single-flight guard + bounded timeout | Overlapping `execFile` sidecar races |
