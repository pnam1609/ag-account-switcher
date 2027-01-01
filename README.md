<p align="center">
  <img src="./extension/media/icon.png" width="96" height="96" alt="AG Account Switcher Logo" />
</p>

<h1 align="center">AG Account Switcher — Auto-Switch for Antigravity</h1>

<p align="center">
  <a href="./LICENSE"><img src="https://img.shields.io/badge/License-MIT-blue.svg" alt="License: MIT" /></a>
  <a href="./.github/workflows/ci.yml"><img src="https://img.shields.io/badge/CI-Rust%20%2B%20TypeScript-brightgreen.svg" alt="CI" /></a>
  <a href="https://marketplace.visualstudio.com/items?itemName=pnam1609.ag-account-switcher"><img src="https://img.shields.io/badge/VS%20Code-Marketplace-007ACC.svg" alt="VS Code Marketplace" /></a>
  <a href="https://open-vsx.org/extension/pnam1609/ag-account-switcher"><img src="https://img.shields.io/badge/Open%20VSX-Registry-c160ef.svg" alt="Open VSX" /></a>
  <a href="https://www.rust-lang.org/"><img src="https://img.shields.io/badge/Rust-1.80%2B-orange.svg" alt="Rust 1.80+" /></a>
</p>

**`ag-account-switcher`** is a lightweight, open-source (**MIT**) VS Code & Antigravity IDE extension powered by a lean cross-platform Rust sidecar (`ag-switcher-core`). It delivers **Zero-Interrupt In-Place Hub Reconnect** multi-account switching, automatic **Active-Chat Turn Resumption**, proactive **Auto-Switch on Low Quota**, and a minimalist **2-Tab UI (`Accounts` & `Activity`)**.

<p align="center">
  <img src="./docs/images/marketplace-hero-2tab.png" width="100%" alt="AG Account Switcher — 2-Tab Minimal Sidebar (Dark & Light Themes)" />
</p>

---

## Highlights

- **Minimalist 2-Tab UI (`Accounts` & `Activity`)**: Designed around *Quiet Operate Minimalism* (`92%` architectural neutrals paired with eye-friendly **v2.3 Soft Semantic Colors** — sky blue for Gemini, warm orange for Claude, pastel tier pills, and color-by-exception signals) with 100% `var(--vscode-*)` token parity across all 4 VS Code themes (**Dark Modern**, **Light Modern**, **High Contrast Dark**, **High Contrast Light**) and a verified `240px` narrow sidebar layout.
- **Glanceable Status Bar & Streamlined Hover Tooltip**: Single right-aligned Status Bar item using the custom app logo (`$(ag-switcher-logo)`) and compact email-free Gemini quota format (`5h: 94% · 7d: 88%`). Hovering opens a read-only, 4-theme tooltip with active account identity, tier badge, vector `5h`/`7d` progress bars for **Gemini** and **Claude / 3P** with reset timers, and a compact status summary (`Auto-Switch · Clients`).
- **Zero-Interrupt In-Place Hub Reconnect & Active-Chat Auto-Resume (IDE, `AG App` & `agy` CLI)**:
  1. **Per-Window Adaptive IDE Switch (Zero Window Closes):** Switches accounts across open VS Code, VS Code forks, and Antigravity IDE windows **without closing your editor or interrupting integrated terminals, tasks, or debug sessions**. Idle windows (**Case 2**) switch in-place via `GetAuthStatus` (`0` hub kills, `0` Antigravity extension restarts), while active-thread windows (**Case 1**) update OS Keyring (`Unified 2.40+` & `Standard` slots) + `~/.gemini/*`, recycle only that window's child `agy --hub` daemon, stamp active conversation resume checkpoints (`cascade_resume.rs`, staggered per window across multiple concurrent editors), and trigger `antigravity.reconnect` at `0ms` backoff so open chat threads (`/c/<id>`) and in-progress AI tasks continue automatically on the new account.
  2. **Zero-Interrupt `Antigravity Desktop` (`AG App`) Auto-Resume & Stopped Apps Stay Closed:** Open `Antigravity Desktop` (`v2.42+`) windows participate in the same adaptive pipeline — switching idle Desktop hubs silently in-place via `GetAuthStatus` (`0` restarts) and hot-restarting active-thread Desktop `language_server` instances with self-restart exit code `42` (`0ms` respawn, `0` crash-counter increments) + staggered `cascade_resume` checkpoints so `AG App` reloads directly inside `/c/<id>` and resumes running chat turns without closing the window, while stopped desktop/IDE apps receive silent `credentials_only` updates without launching.
  3. **Zero-Interrupt `agy` CLI Shared Server Auto-Resume:** Automatically provisions `"sharedServer": "auto-start"` in `~/.gemini/antigravity-cli/settings.json` (when unset, configurable via `antigravitySwitcher.cliAutoEnableSharedServer`) and hot-switches running `agy server` daemons (`cli-server.json`) — switching idle CLI servers via `GetAuthStatus` and preserving active CLI turns across `jetbox_summaries_proto.pb` & `conversation_summaries.db` so open terminal TUIs reconnect automatically and continue streaming.
- **Auto-Switch on Low Quota**: Automatically rotates to the healthiest standby account when remaining quota drops to or below your threshold (`0–50%`, monitoring `any`, `gemini`, or `claude`), seamlessly resuming shared-server `agy` CLI and `AG App` sessions while failing closed on unmanaged standalone `agy --no-server` sessions + 60-second cooldown.
- **Activity & Cost Explorer**: Inspect token volume, estimated cost, cache hit ratio, daily rhythm charts, and model-family distribution (`24h` / `7d` / `30d` / `All`) inside the `Activity` tab or full-width Editor Explorer.
- **Cross-Platform Native Rust Core (6 Targets)**: Prebuilt zero-dependency sidecars (with bundled `rusqlite` and `rustls-tls`) for `win32-x64`, `win32-arm64`, `darwin-arm64`, `darwin-x64`, `linux-x64`, and `linux-arm64`, plus a Universal `.vsix` package.

<p align="center">
  <img src="./docs/images/marketplace-activity-explorer.png" width="100%" alt="Activity & Cost Explorer Full Editor Panel" />
</p>

---

## Architecture Overview

```mermaid
flowchart LR
    UI["VS Code / Antigravity IDE\n2-Tab Webview + Native Status Bar & QuickPick"]
    HOST["Thin TypeScript Extension Host\n(extension/src/ — execFile IPC)"]
    CORE["Lean Rust Core Sidecar\n(ag-switcher-core --json)"]
    VAULT["Encrypted Vault\n(~/.antigravity-switcher/ HKDF + AES-256-GCM AAD)"]
    CLIENTS["Local Antigravity Clients\n(OS Keyring + Hub Hot-Reconnect + state.vscdb + WSL)"]

    UI <-->|"Typed postMessage (Strict CSP)"| HOST
    HOST <-->|"execFile --json / stdin secrets"| CORE
    CORE <--> VAULT
    CORE <--> CLIENTS
```

- **Zero native `.node` addons & zero background daemons:** Extension Host stays slim (`esbuild` bundle) and spawns short-lived `ag-switcher-core --json` invocations (`0 MB` idle sidecar RAM).
- **Zero raw secrets in IPC or UI:** OAuth tokens remain encrypted at rest in `~/.antigravity-switcher/` and never appear in `protocol.rs`, `stdout`, `OutputChannel`, tooltips, or Webview DOM.

---

## Zero-Interrupt `agy` CLI Setup (`Shared Server` Mode)

`agy` CLI (`v1.6.7+`) supports two runtime modes: **Standalone Embedded** (`sharedServer: "off"` / `--no-server`, where the terminal UI and OAuth token cache share a single process) and **Shared Local CLI Server** (`sharedServer: "auto-start"`, where terminal sessions attach as thin clients to a background `agy server` daemon that auto-reconnects on restart).

- **Enabled Out of the Box:** When `antigravitySwitcher.cliAutoEnableSharedServer` is `true` (the default), **AG Account Switcher** non-destructively sets `"sharedServer": "auto-start"` in `~/.gemini/antigravity-cli/settings.json` (on Host and running WSL2 distros whenever `sharedServer` has not been configured yet, never overwriting an explicit `"off"` / `"attach"` user preference). Any `agy` terminal session opened afterward automatically preserves its screen and resumes in-progress turns during account switches. *(If an `agy` terminal was already open in standalone mode before installing the extension, open a new `agy` session once for `auto-start` to take effect.)*
- **Manual `agy` CLI Configuration (Optional):**
  - **Inside `agy` TUI:** Launch `agy` -> run `/config` -> set **`Shared Server`** to **`auto-start`**.
  - **One-line CLI command (macOS / Linux / WSL2):**
    ```bash
    python3 -c 'import json,os; p=os.path.expanduser("~/.gemini/antigravity-cli/settings.json"); os.makedirs(os.path.dirname(p),exist_ok=True); d=json.load(open(p)) if os.path.exists(p) else {}; d["sharedServer"]="auto-start"; json.dump(d,open(p,"w"),indent=2)'
    ```
  - **One-line CLI command (Windows PowerShell):**
    ```powershell
    $p="$HOME\.gemini\antigravity-cli\settings.json"; New-Item -ItemType Directory -Force (Split-Path $p) | Out-Null; $d=if(Test-Path $p){Get-Content $p -Raw|ConvertFrom-Json -AsHashtable}else{@{}}; $d['sharedServer']='auto-start'; $d|ConvertTo-Json -Depth 10|Set-Content $p -Encoding UTF8
    ```

---

## Quick Build & Package

### Prerequisites
- **Rust `1.80+`** (`cargo`, `rustfmt`, `clippy`)
- **Node.js `22+`** (`npm`)

### Build Locally

```bash
# 1. Install extension dependencies
cd extension && npm ci && cd ..

# 2. Build Rust core (release) + stage into extension/bin/ + bundle extension
node scripts/build-local.mjs

# 3. Package a platform-specific .vsix (optional)
node scripts/build-local.mjs --package
```

### Run Full Verification Suites

```bash
# Enable local pre-push verification hook once per clone (zero dependencies)
node scripts/setup-hooks.mjs

# Run unified full verification (Rust fmt/clippy/tests + staged sidecar + TypeScript + Headless Chromium QA)
node scripts/verify-pre-push.mjs --full
```

---

## Documentation Index

| Document | Description |
| :--- | :--- |
| [docs/README.md](./docs/README.md) | Documentation hub & community Issue / RFC / ADR / PR workflow guide |
| [docs/guides/troubleshooting-and-faq.md](./docs/guides/troubleshooting-and-faq.md) | macOS Keychain prompts, Linux `libsecret` vs. headless `0600` fallback, Windows + WSL2 sync, and safe redacted diagnostics |
| [docs/architecture/overview.md](./docs/architecture/overview.md) | Deep dive into Extension Host ↔ Rust Sidecar IPC, Per-Window Adaptive Hub Switch & Active-Cascade Auto-Resume, Offline-Only SQLite, and Vault Lock |
| [docs/architecture/ui-design-system.md](./docs/architecture/ui-design-system.md) | v2.3 *Quiet Operate Minimalism* 2-Tab Design System, Figma links, `--vscode-*` 4-theme token matrix, `240px` layout, and CSP spec |
| [docs/architecture/interop-protocol.md](./docs/architecture/interop-protocol.md) | Clean-room external interoperability, OAuth tracks, `go-keyring` slots, `prost` schema, and sidecar CLI JSON specification |
| [docs/architecture/adr/README.md](./docs/architecture/adr/README.md) | Architecture Decision Records (`ADR-0001`..`ADR-0003`) explaining key system design trade-offs |
| [docs/engineering/testing-and-qa.md](./docs/engineering/testing-and-qa.md) | 5-layer verification pyramid, 6 modular QA test-case suites (`TC-*`), pre-push gate, and 3-OS release smoke runbook |
| [docs/engineering/release-and-publishing.md](./docs/engineering/release-and-publishing.md) | 6-target + Universal `.vsix` build pipeline, `SHA256SUMS.txt` verification, and automated VS Code Marketplace & Open VSX publishing |
| [extension/README.md](./extension/README.md) | Marketplace storefront documentation (Quick Start, Commands, and Settings reference) |
| [CONTRIBUTING.md](./CONTRIBUTING.md) | Development setup, engineering & MIT licensing standards, and PR checklist |
| [SECURITY.md](./SECURITY.md) | Vulnerability reporting policy and complete threat model |
| [CHANGELOG.md](./CHANGELOG.md) | Release history following *Keep a Changelog* |

---

## License

Released under the **[MIT License](./LICENSE)**.

Copyright (c) 2026 **pnam1609** (`AG Account Switcher`) and Contributors.

*Disclaimer: AG Account Switcher is an independent, unofficial open-source extension and is not affiliated with, sponsored, or endorsed by Google.*
