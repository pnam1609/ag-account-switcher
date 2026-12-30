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

**`ag-account-switcher`** is a lightweight, open-source (**MIT**) VS Code & Antigravity IDE extension powered by a lean cross-platform Rust sidecar (`ag-switcher-core`). It delivers **Clean IDE Restart** & **Zero-Interrupt** multi-account switching, proactive **Auto-Switch on Low Quota**, and a minimalist **2-Tab UI (`Accounts` & `Activity`)**.

<p align="center">
  <img src="./docs/images/marketplace-hero-2tab.png" width="100%" alt="AG Account Switcher — 2-Tab Minimal Sidebar (Dark & Light Themes)" />
</p>

---

## Highlights

- **Minimalist 2-Tab UI (`Accounts` & `Activity`)**: Designed around *Quiet Operate Minimalism* (`92%` architectural neutrals paired with eye-friendly **v2.3 Soft Semantic Colors** — sky blue for Gemini, warm orange for Claude, pastel tier pills, and color-by-exception signals) with 100% `var(--vscode-*)` token parity across all 4 VS Code themes (**Dark Modern**, **Light Modern**, **High Contrast Dark**, **High Contrast Light**) and a verified `240px` narrow sidebar layout.
- **Glanceable Status Bar & Streamlined Hover Tooltip**: Single right-aligned Status Bar item using the custom app logo (`$(ag-switcher-logo)`) and compact email-free Gemini quota format (`5h: 94% · 7d: 88%`). Hovering opens a read-only, 4-theme tooltip with active account identity, tier badge, vector `5h`/`7d` progress bars for **Gemini** and **Claude / 3P** with reset timers, and a 1-line status summary (`Auto-Switch · Restart · Clients`).
- **Clean IDE Restart & 3-Tier Zero-Interrupt Account Switching**:
  1. **Clean IDE Restart on Manual Switch (`Restart IDE` toggle, Single & Multi-IDE):** Pre-verifies OAuth refresh tokens, checks for active terminal commands, tasks, or debug sessions across open IDEs (prompting with **Restart Anyway** / **Switch Without Restart** / **Cancel** only when a process would be interrupted), snapshots active `agy --hub` chat cascades per open IDE (`VS Code` + `Antigravity IDE` / Desktop), quits all participating editors cleanly via official `workbench.action.quit` (preserving unsaved Hot Exit files and multi-window layouts), synchronizes offline `state.vscdb` onboarding & OS Keyring while RAM cache is clear (**0% Welcome modals** across all open IDEs), and executes **Per-Host Staggered Checkpoint Handoff** via a Job-Breakaway detached Rust worker so running AI tasks continue automatically inside their owning IDE.
  2. **Pre-Mutation Active-Thread Guard (`Safe` mode):** Inspects `GetAllCascadeTrajectories` *before* mutating OS Keyring or calling `GetAuthStatus`, queueing background switches whenever an AI thread is actively streaming.
  3. **In-Place & Hub Restart RPC (`Restart IDE` OFF / Auto-Switch):** When `Restart IDE` is toggled off (or during background Auto-Switch), reloads live `agy --hub` instances via `GetAuthStatus` / `Restart` RPC without closing editor windows (note: Antigravity may prompt once to confirm the account change due to VS Code's in-memory `globalState` cache) while keeping stopped apps closed.
- **Auto-Switch on Low Quota**: Automatically rotates to the healthiest standby account when remaining quota drops to or below your threshold (`0–50%`, monitoring `any`, `gemini`, or `claude`), protected by a fail-closed host/WSL `agy` CLI guard and 60-second cooldown.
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
    RELAUNCH["Detached Relaunch Worker\n(Job-Breakaway Clean IDE Restart)"]
    VAULT["Encrypted Vault\n(~/.antigravity-switcher/ HKDF + AES-256-GCM AAD)"]
    CLIENTS["Local Antigravity Clients\n(state.vscdb + OS Keyring + Hub RPC + WSL)"]

    UI <-->|"Typed postMessage (Strict CSP)"| HOST
    HOST <-->|"execFile --json / stdin secrets"| CORE
    CORE -->|"prepare-relaunch -> finish-relaunch"| RELAUNCH
    CORE <--> VAULT
    RELAUNCH <--> VAULT
    CORE <--> CLIENTS
    RELAUNCH --> CLIENTS
```

- **Zero native `.node` addons & zero background daemons:** Extension Host stays slim (`esbuild` bundle) and spawns short-lived `ag-switcher-core --json` invocations (`0 MB` idle sidecar RAM).
- **Zero raw secrets in IPC or UI:** OAuth tokens remain encrypted at rest in `~/.antigravity-switcher/` and never appear in `protocol.rs`, `stdout`, `OutputChannel`, tooltips, or Webview DOM.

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
# Rust formatting, lints, and unit/integration tests
cd core && cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test

# Extension typecheck, production bundle, and adversarial QA stress suite
cd ../extension && npm run typecheck && npm run compile -- --production && npm test
```

---

## Documentation Index

| Document | Description |
| :--- | :--- |
| [docs/ARCHITECTURE.md](./docs/ARCHITECTURE.md) | Deep dive into Extension Host ↔ Rust Sidecar IPC, Clean IDE Restart (`prepare-relaunch` / `finish-relaunch`), 3-Tier Hub RPC, SQLite safety, Cross-Process Vault Lock, and Conversation Catalog |
| [docs/UI_DESIGN.md](./docs/UI_DESIGN.md) | v2 *Quiet Operate Minimalism* 2-Tab Design System, Figma links, `--vscode-*` 4-theme token matrix, `240px` responsive layout, and CSP spec |
| [docs/RELEASE_AND_PUBLISHING.md](./docs/RELEASE_AND_PUBLISHING.md) | 6-target + Universal `.vsix` build pipeline, `SHA256SUMS.txt` verification, and automated VS Code Marketplace & Open VSX publishing |
| [extension/README.md](./extension/README.md) | Marketplace storefront documentation (Quick Start, Commands, and Settings reference) |
| [docs/INTEROP_SPEC.md](./docs/INTEROP_SPEC.md) | Clean-room external interoperability & sidecar CLI JSON specification |
| [CONTRIBUTING.md](./CONTRIBUTING.md) | Development setup, engineering & MIT licensing standards, and PR checklist |
| [SECURITY.md](./SECURITY.md) | Vulnerability reporting policy and complete threat model |
| [CHANGELOG.md](./CHANGELOG.md) | Release history following *Keep a Changelog* |

---

## License

Released under the **[MIT License](./LICENSE)**.

Copyright (c) 2026 **pnam1609** (`AG Account Switcher`) and Contributors.

*Disclaimer: AG Account Switcher is an independent, unofficial open-source extension and is not affiliated with, sponsored, or endorsed by Google.*
