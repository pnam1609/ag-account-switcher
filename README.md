<p align="center">
  <img src="./extension/media/icon.png" width="96" height="96" alt="AG Account Switcher Logo" />
</p>

<h1 align="center">Antigravity Account Switcher (AG) — Zero-Interrupt Auto-Switch &amp; Quota</h1>

<p align="center">
  <a href="./LICENSE"><img src="https://img.shields.io/badge/License-MIT-blue.svg" alt="License: MIT" /></a>
  <a href="./.github/workflows/ci.yml"><img src="https://img.shields.io/badge/CI-Rust%20%2B%20TypeScript-brightgreen.svg" alt="CI" /></a>
  <a href="https://marketplace.visualstudio.com/items?itemName=pnam1609.ag-account-switcher"><img src="https://img.shields.io/badge/VS%20Code-Marketplace-007ACC.svg" alt="VS Code Marketplace" /></a>
  <a href="https://open-vsx.org/extension/pnam1609/ag-account-switcher"><img src="https://img.shields.io/badge/Open%20VSX-Registry-c160ef.svg" alt="Open VSX" /></a>
  <a href="https://www.rust-lang.org/"><img src="https://img.shields.io/badge/Rust-1.80%2B-orange.svg" alt="Rust 1.80+" /></a>
</p>

<p align="center">
  <strong>Switch Antigravity accounts mid-conversation without closing windows, killing terminals, or breaking active AI chats.</strong><br />
  Works across <strong>VS Code, Antigravity IDE, Antigravity Desktop (<code>AG App</code>), and <code>agy</code> CLI</strong> (Windows + WSL2, macOS, Linux) — with automatic low-quota failover and a built-in token/cost explorer.
</p>

<p align="center">
  <em>Zero Local API Proxy · Safe Native Local Auth · 100% Open Source (MIT) · Local Encrypted Vault (HKDF + AES-256-GCM) · <code>0 MB</code> Idle Rust Sidecar</em>
</p>

<p align="center">
  <img src="./docs/images/demo-zero-interrupt-switch.gif" width="100%" alt="AG Account Switcher — Zero-Interrupt Mid-Chat Switch & Active-Thread Auto-Resume Demo" />
</p>
<p align="center">
  <em>Switching accounts mid-task in Antigravity IDE: 0 window closes, live terminal PID untouched, active thread auto-resumes right where it left off.</em>
</p>

---

## Why AG Account Switcher?

Most account switchers handle credential swapping by forcing a window reload or killing the active chat session. **AG Account Switcher** keeps your workflow running continuously:

| Scenario | Typical Account Switchers | AG Account Switcher |
| :--- | :--- | :--- |
| **Switching during an active AI chat** | Aborts/breaks the running thread or forces a reload | **Hot-reconnects in 1–2s and auto-resumes the active turn** |
| **Open editor windows, terminals & debuggers** | Closes or restarts editor windows | **Zero window closes** — terminals, tasks & debug sessions stay untouched |
| **Switching while IDE is idle** | Restarts the extension or language server | **Instant in-place switch (`< 300ms`, 0 restarts)** |
| **Desktop (`AG App`), `agy` CLI & WSL2** | IDE-only or requires manual restarts | **Zero-interrupt sync + auto-resume** across IDE, Desktop, CLI & WSL2 |
| **Stopped apps** | May unexpectedly launch closed apps | **Silent credential update** — stopped apps stay closed |
| **API proxy & Google ToS safety** | Routes traffic through a local reverse proxy / MITM | **Zero Local API Proxy · Safe Native Local Auth** — updates official local client credentials directly |
| **Token storage & backups** | Plaintext JSON or background daemon | **HKDF + AES-256-GCM local vault, Argon2id encrypted portable backups & OS Keyring**, `0 MB` idle Rust core |

---

## Install

No Rust or build tools are required to use **AG Account Switcher** — prebuilt native sidecars are bundled for all 6 platforms.

- **VS Code:** Install from the [VS Code Marketplace](https://marketplace.visualstudio.com/items?itemName=pnam1609.ag-account-switcher)
- **Antigravity IDE / VSCodium / Forks:** Install from the [Open VSX Registry](https://open-vsx.org/extension/pnam1609/ag-account-switcher)
- **Offline `.vsix` & Standalone CLI Archives:** Download platform-specific `.vsix`, Universal `.vsix`, or standalone CLI archives (`ag-switcher-cli-<target>-<version>.zip` / `.tar.gz`) from [GitHub Releases](https://github.com/pnam1609/ag-account-switcher/releases), verifiable with both `SHA256SUMS.txt` and Sigstore SLSA Build L3 provenance (`gh attestation verify <file> --owner pnam1609`)

### 3-Step Quick Start

1. **Connect accounts:** Open **AG Account Switcher** in the Activity Bar (or the native **Get Started with AG Account Switcher** walkthrough) and click **Add Account (Google OAuth)** or **Capture Current Account** (you can also use **Add by Token…** or **Import Backup…**).
2. **Switch mid-chat in 1 click:** Click **`⇄`** on any standby card or click the Status Bar quota item (`5h: 94% · 7d: 88%`). Idle windows switch silently (`< 300ms`); active AI turns hot-reconnect in `1–2s` and auto-resume without closing windows or terminals.
3. **Enable Auto-Switch:** Toggle **Auto-Switch** in the Control Pod to rotate automatically on `5h`/`7d` low quota (`0–50%`, monitoring `Any`, `Gemini`, or `Claude`).

---

## Highlights

- **Zero-Interrupt Switching & Active-Chat Auto-Resume (IDE, `AG App` & `agy` CLI)**:
  - **VS Code, Antigravity IDE & Remote-SSH / Dev Containers / Codespaces:** Switches accounts across all open local and headless remote editor windows **without closing windows or interrupting integrated terminals, tasks, or debug sessions**. Idle windows switch silently in-place (`< 300ms`, `0` restarts), while windows running an active AI turn hot-reconnect in `1–2s` and automatically continue streaming on the new account.
  - **Antigravity Desktop (`AG App`):** Open Desktop (`v2.42+`) windows switch cleanly without closing — idle hubs update silently, active threads hot-reconnect and resume right inside `/c/<id>` (Win32 exit code `42` / Unix graceful `SIGTERM`), and stopped apps receive silent credential updates without launching.
  - **`agy` CLI (`Shared Server` & `remote-control` Mode):** Automatically configures `"sharedServer": "auto-start"` (when unset) and supports both `agy server` and `agy remote-control start` (`v1.6.0+`) daemons so open `agy` terminal sessions reconnect automatically and continue active turns instead of exiting to your shell prompt.

  <details>
  <summary>How Zero-Interrupt Switching Works Under the Hood</summary>

  - **Single-Pass Snapshot & Per-Window Partitioning (Local & Remote-SSH / Dev Containers / Codespaces):** `ag-switcher-core` captures a single OS process snapshot, validates `hub_*.json` / `cli-server.json` via targeted PID refresh, partitions open local Electron and headless remote server Extension Host windows (`~/.vscode-server`, `~/.antigravity-server`, `~/.cursor-server`, `~/.windsurf-server`, `~/.vscodium-server`, `/vscode/vscode-server`) independently by `window_host_pid`, and commits atomic `0600` `~/.gemini/*` files before OS Keyring (`Unified 2.40+` & `Standard`, with fault-tolerant Linux Keyring degradation).
  - **Idle Windows (`Case 2`):** Switched silently in-place via `GetAuthStatus` (`0` hub kills, `0` Antigravity extension restarts).
  - **Active-Thread Windows (`Case 1`):** Recycles only that window's child `agy --hub` daemon (Win32 zero-crash exit `0` / Unix graceful `SIGTERM` with bounded `400ms` wait before `SIGKILL`), stamps staggered `RUNNING` resume checkpoints via `cascade_resume.rs` across `agyhub_summaries_proto.pb` and `conversation_summaries.db`, and triggers `antigravity.reconnect` at `0ms` backoff so open chat threads (`/c/<id>`) resume automatically on the new account.
  - **Antigravity Desktop (`AG App` `v2.42+`):** Uses the same adaptive pipeline (`HubHostKind::DesktopApp`) — idle Desktop hubs update via `GetAuthStatus`, while active-thread child `language_server` processes self-restart with exit code `42` on Windows (`0ms` respawn, `0` crash-counter increments) or graceful `SIGTERM` on macOS/Linux plus staggered `cascade_resume` checkpoints. Stopped IDE/Desktop apps receive offline `credentials_only` updates without launching.
  - **`agy` CLI (`Shared Server` & `remote-control`) & Concurrent WSL2:** Hot-switches running `agy server` and `agy remote-control` daemons (`cli-server.json`) — idle servers via `GetAuthStatus`, and active turns checkpointed across `jetbox_summaries_proto.pb` and `conversation_summaries.db` before daemon restart (preserving `remote-control start` mode) — while fanning out WSL2 probes and credential sync concurrently across running distros.
  </details>

- **Proactive Auto-Switch on Low Quota**: Automatically rotates to the healthiest standby account when remaining quota drops to or below your threshold (`0–50%`, monitoring `any`, `gemini`, or `claude`). Seamlessly resumes IDE, `AG App`, and shared-server `agy` CLI sessions while failing closed on unmanaged standalone `agy --no-server` sessions, with a 60-second cooldown.
- **Minimalist 2-Tab UI (`Accounts` & `Activity`)**: Designed around *Quiet Operate Minimalism* (`92%` architectural neutrals paired with eye-friendly **Soft Semantic Colors** — sky blue for Gemini, warm orange for Claude, right-aligned pastel tier pills, optional short **Account Labels** (`<= 24` chars) + inline standby filter for `6+` standby accounts, compact `[⋯]` card overflow menus for `Add OAuth Channel` (`Unified 2.40+ · Enterprise`), `Set Label…`, `Copy Refresh Token` & `Delete Account`, and color-by-exception signals) with 100% `var(--vscode-*)` token parity across all 4 VS Code themes (**Dark Modern**, **Light Modern**, **High Contrast Dark**, **High Contrast Light**) and a verified `240px` narrow sidebar layout.

<p align="center">
  <img src="./docs/images/marketplace-hero-2tab.png" width="100%" alt="AG Account Switcher — 2-Tab Minimal Sidebar (Dark & Light Themes)" />
</p>

- **Pool-Aware Status Bar, Burn-Rate Hover & 1-Keystroke Failover**: Single right-aligned Status Bar item using the custom app logo (`$(ag-switcher-logo)`), configurable via `antigravitySwitcher.statusBarPool` (`auto`, `gemini`, `claude`, `both`, or `iconOnly` — automatically surfacing low/depleted Claude in `auto` + `any` mode so Claude-primary users never miss `0%`). Hovering opens a read-only 4-theme tooltip with vector `5h`/`7d` progress bars for **Gemini** and **Claude / 3P**, reset timers, and a subtle burn-rate ETA (`~42m left at current pace`) when a window is pacing to exhaust before reset. Rotate to the healthiest standby account in 1 keystroke (`Ctrl+Alt+Shift+A` / `Cmd+Alt+Shift+A`) or share safe bug reports via **`Copy Redacted Diagnostic Report`** / **`Report Issue (Redacted Diagnostics)…`**.
- **Activity & Cost Explorer**: Inspect token volume, estimated cost (with Elemental model pricing parity & offline LiteLLM cache), cache hit ratio, daily rhythm charts, model-family distribution, and **CSV/JSON export** (`24h` / `7d` / `30d` / `All`) inside the `Activity` tab or full-width Editor Explorer.
- **Cross-Platform Native Rust Core (6 Targets + Standalone CLI Archives)**: Prebuilt zero-dependency sidecars (with bundled `rusqlite`, `rustls-tls`, single-threaded Tokio runtime, and `panic = "abort"` release optimization) for `win32-x64`, `win32-arm64`, `darwin-arm64`, `darwin-x64`, `linux-x64`, and `linux-arm64`, shipped as platform `.vsix` bundles, a Universal `.vsix`, and standalone CLI archives with `SHA256SUMS.txt` and Sigstore SLSA provenance attestations.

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
- **Zero raw secrets in IPC, backups, or UI:** OAuth tokens remain encrypted at rest in `~/.antigravity-switcher/` (with passphrase-protected **Argon2id + AES-256-GCM** cross-machine backups) and never appear in `protocol.rs`, `stdout`, `OutputChannel`, tooltips, or Webview DOM.

---

## Zero-Interrupt `agy` CLI Setup (`Shared Server` Mode)

`agy` CLI (`v1.6.7+`) supports two runtime modes: **Standalone Embedded** (`sharedServer: "off"` / `--no-server`, where the terminal UI and OAuth token cache share a single process) and **Shared Local CLI Server** (`sharedServer: "auto-start"`, where terminal sessions attach as thin clients to a background `agy server` daemon that auto-reconnects on restart).

- **Enabled Out of the Box:** When `antigravitySwitcher.cliAutoEnableSharedServer` is `true` (the default), **AG Account Switcher** non-destructively sets `"sharedServer": "auto-start"` in `~/.gemini/antigravity-cli/settings.json` (on Host and running WSL2 distros whenever `sharedServer` has not been configured yet, never overwriting an explicit `"off"` / `"attach"` user preference). Any `agy` terminal session opened afterward (including `agy remote-control start` `v1.6.0+` daemons) automatically preserves its screen and resumes in-progress turns during account switches. *(If an `agy` terminal was already open in standalone mode before installing the extension, open a new `agy` session once for `auto-start` to take effect. Standalone terminal users can also invoke `ag-switcher-core switch <email>` or `ag-switcher-core switch --auto` directly.)*

<details>
<summary>Manual <code>agy</code> CLI configuration (optional)</summary>

- **Inside `agy` TUI:** Launch `agy` -> run `/config` -> set **`Shared Server`** to **`auto-start`**.
- **One-line CLI command (macOS / Linux / WSL2):**
  ```bash
  python3 -c 'import json,os; p=os.path.expanduser("~/.gemini/antigravity-cli/settings.json"); os.makedirs(os.path.dirname(p),exist_ok=True); d=json.load(open(p)) if os.path.exists(p) else {}; d["sharedServer"]="auto-start"; json.dump(d,open(p,"w"),indent=2)'
  ```
- **One-line CLI command (Windows PowerShell):**
  ```powershell
  $p="$HOME\.gemini\antigravity-cli\settings.json"; New-Item -ItemType Directory -Force (Split-Path $p) | Out-Null; $d=if(Test-Path $p){Get-Content $p -Raw|ConvertFrom-Json -AsHashtable}else{@{}}; $d['sharedServer']='auto-start'; $d|ConvertTo-Json -Depth 10|Set-Content $p -Encoding UTF8
  ```

</details>

---

## Build from Source & Verification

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
| [docs/architecture/ui-design-system.md](./docs/architecture/ui-design-system.md) | *Quiet Operate Minimalism* 2-Tab Design System, Figma links, `--vscode-*` 4-theme token matrix, `240px` layout, and CSP spec |
| [docs/architecture/interop-protocol.md](./docs/architecture/interop-protocol.md) | Clean-room external interoperability, OAuth tracks, `go-keyring` slots, `prost` schema, and sidecar CLI JSON specification |
| [docs/architecture/adr/README.md](./docs/architecture/adr/README.md) | Architecture Decision Records (`ADR-0001`..`ADR-0003`) explaining key system design trade-offs |
| [docs/engineering/testing-and-qa.md](./docs/engineering/testing-and-qa.md) | 6-layer verification pyramid, 6 modular QA test-case suites (`TC-*`), pre-push gate, and 3-OS release smoke runbook |
| [docs/engineering/release-and-publishing.md](./docs/engineering/release-and-publishing.md) | 6-target + Universal `.vsix` & standalone CLI release pipeline, `SHA256SUMS.txt` + SLSA provenance verification, and automated VS Code Marketplace & Open VSX publishing |
| [extension/README.md](./extension/README.md) | Marketplace storefront documentation (Quick Start, Commands, and Settings reference) |
| [CONTRIBUTING.md](./CONTRIBUTING.md) | Development setup, engineering & MIT licensing standards, and PR checklist |
| [SECURITY.md](./SECURITY.md) | Vulnerability reporting policy and complete threat model |
| [CHANGELOG.md](./CHANGELOG.md) | Release history following *Keep a Changelog* |

---

## Feedback & Community

Enjoying zero-interrupt switching? Support the project with a [GitHub Star](https://github.com/pnam1609/ag-account-switcher), or leave a review on the [VS Code Marketplace](https://marketplace.visualstudio.com/items?itemName=pnam1609.ag-account-switcher&ssr=false#review-details) or [Open VSX Registry](https://open-vsx.org/extension/pnam1609/ag-account-switcher/reviews).  
Questions, workflow tips, or feature ideas? Join [GitHub Discussions](https://github.com/pnam1609/ag-account-switcher/discussions).

---

## License

Released under the **[MIT License](./LICENSE)**.

Copyright (c) 2026 **pnam1609** (`AG Account Switcher`) and Contributors.

*Disclaimer: AG Account Switcher is an independent, unofficial open-source extension and is not affiliated with, sponsored, or endorsed by Google.*
