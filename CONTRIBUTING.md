# Contributing to AG Account Switcher

Thank you for your interest in contributing to **AG Account Switcher**! This project is an open-source (**MIT**-licensed) VS Code & Antigravity IDE extension powered by a lean Rust core sidecar.

> **Quiet Operate Minimalism Scope Note:** **AG Account Switcher** stays intentionally lightweight, native-first, and distraction-free. Please open a [GitHub Discussion](https://github.com/pnam1609/ag-account-switcher/discussions) or [Feature Issue](https://github.com/pnam1609/ag-account-switcher/issues/new/choose) before adding new UI controls, tabs, or settings.

---

## 3-Track Contributor Fast-Path

Choose the lightest setup that matches your change — you do **not** need a full Rust toolchain for docs or extension UI contributions:

| Track | Best For | Required Toolchains | Fast Verification Loop |
| :--- | :--- | :--- | :--- |
| **Track 1 — Docs & FAQ** | `README.md`, `extension/README.md`, `docs/guides/*`, typos, troubleshooting | **0 toolchains** (Git / GitHub Web Editor) | Review Markdown links & formatting directly |
| **Track 2 — Extension UI / TS / CSS** | `extension/src/**`, `extension/media/**`, `package.nls.json`, Webview & themes | **Node.js `22+`** (use a prebuilt `ag-switcher-core` from [Releases](https://github.com/pnam1609/ag-account-switcher/releases) or local cache) | `< 15s`: `cd extension && npm run typecheck && npm run compile && npm test` |
| **Track 3 — Full Rust Core + E2E** | `core/src/**`, Hub/Desktop/CLI resume, Vault/Keyring, Playwright E2E | **Rust `1.80+`** + **Node.js `22+`** | `node scripts/verify-pre-push.mjs --full` + `cd extension && npm run typecheck:e2e && npm run test:e2e` |

---

## Prerequisites

| Tool | Minimum Version | Purpose |
| :--- | :--- | :--- |
| **Rust & Cargo** | `1.80+` (with `rustfmt` & `clippy`) | Compiles `core/` (`ag-switcher-core`) |
| **Node.js & npm** | `22.x` | Compiles `extension/`, runs `esbuild`, `tsc`, and QA suites |
| **Chromium / Chrome / Edge** | Any modern build *(optional for Suite B)* | Runs headless CDP visual & stress QA tests |

Verify your environment:

```bash
rustc --version
cargo --version
node --version
```

---

## Repository Layout

```text
ag-account-switcher/
├── core/                      # Lean Rust sidecar (`ag-switcher-core`)
│   ├── Cargo.toml
│   └── src/
│       ├── activity/          # Bundled rusqlite conversation catalog (conv-catalog)
│       ├── auth/              # PKCE S256 Google OAuth & multi-track grant refresh
│       ├── codec/             # Declarative `prost` Protobuf state codec
│       ├── domain/            # AccountProfile, GrantTrack, QuotaSnapshot domain models
│       ├── policy/            # Failover candidate selector with hysteresis
│       ├── spec/              # External interoperability constants
│       ├── switcher/          # Per-Window Adaptive Hub Switch (hub_rpc), CLI Shared Server (cli_server) & Active-Cascade Auto-Resume (cascade_resume)
│       ├── targets/           # ClientTarget adapters, OS Keyring, VscdbStore, async WSL bridge
│       ├── telemetry/         # Cloud Code quota & subscription tier telemetry client
│       ├── vault/             # HKDF-SHA256 + AES-256-GCM AAD vault & cross-process lock
│       ├── protocol.rs        # Redacted JSON IPC DTOs (0 raw secrets)
│       └── main.rs            # CLI entrypoint (`--json` mode)
├── extension/                 # Thin TypeScript VS Code / Antigravity IDE extension
│   ├── media/                 # Activity Bar SVG, Marketplace PNG icon, theme-aware CSS
│   ├── src/
│   │   ├── core/              # execFile CoreClient, ExternalSyncWatcher
│   │   ├── controllers/       # SwitcherController (accounts, adaptive switch, Auto-Switch, Activity) & ConfigStore
│   │   ├── ui/                # 2-Tab Sidebar WebviewView, Activity Explorer, Status Bar, QuickPick
│   │   └── webview/           # Zero-framework Vanilla TS webview client
│   ├── test/                  # Adversarial QA & Dirty Stress test runner (`run-qa.mjs`)
│   └── e2e/                   # Hermetic Real-VS-Code Electron Playwright E2E suites (`01..06-*.e2e.ts`)
├── docs/                      # Structured documentation (guides/, architecture/ + adr/, engineering/ + qa-suites/)
├── .githooks/                 # Native zero-dependency pre-push verification hook (`setup-hooks.mjs`)
├── scripts/
│   ├── build-local.mjs        # One-command Rust + TypeScript build & optional VSIX packager
│   ├── setup-hooks.mjs        # One-time `git config core.hooksPath .githooks` setup
│   ├── verify-pre-push.mjs    # Diff-aware & `--full` Rust + Sidecar + Extension + Chromium QA gate
│   └── qa-manual-doctor.mjs   # Read-only pre/post invariant doctor for pre-release manual smoke checks
└── .github/                   # CI workflows, 6-target Release matrix, Issue & PR templates
```

---

## Build, Test & Local Development

### 1. Install Dependencies & Build Locally

```bash
cd extension && npm ci && cd ..
node scripts/build-local.mjs
```

This builds `core/` in release mode, stages `ag-switcher-core(.exe)` into `extension/bin/`, and bundles `extension/dist/` via `esbuild`.

For fast iterative debug builds:

```bash
node scripts/build-local.mjs --debug
```

### 2. Enable Pre-Push Gate & Run All Verification Suites

Enable the zero-dependency Git pre-push hook once per clone so local pushes automatically verify impacted suites (and block accidental direct pushes to `main`/`develop`):

```bash
node scripts/setup-hooks.mjs
```

Every pull request must pass all checks locally with fresh output (see [docs/engineering/testing-and-qa.md](./docs/engineering/testing-and-qa.md) for the 6 modular feature QA test-case suites):

```bash
# Unified single-command verification (Rust fmt/clippy/test + staged binary + Extension + Chromium QA)
node scripts/verify-pre-push.mjs --full

# Hermetic Real-VS-Code Electron Playwright E2E (runs off-screen in AG_SWITCHER_SANDBOX_ROOT; 0 live credential touch)
cd extension && npm run typecheck:e2e && npm run test:e2e
```

### 3. Debug in Extension Development Host

1. Run `node scripts/build-local.mjs --debug`.
2. Open the repository root in VS Code or Antigravity IDE.
3. Press **`F5`** to launch an Extension Development Host window with the extension active.

---

## Engineering & Licensing Rules

Please ensure every contribution upholds these core standards:

1. **MIT Licensing & Clean-Room Originality:**
   - This project is distributed under the **[MIT License](./LICENSE)**.
   - All contributions must be original clean-room work or compatible with the **MIT License** (`MIT`, `Apache-2.0`, `BSD`, `ISC`).
   - Never copy or port code from copyleft or non-commercial (`GPL`, `AGPL`, `CC-BY-NC-*`) repositories.
2. **Zero Hardcoded UI Colors & Strict Webview CSP:**
   - Every UI surface MUST use VS Code CSS custom properties (`var(--vscode-*)`) and native `ThemeColor` tokens so **Dark Modern, Light Modern, High Contrast Dark, and High Contrast Light** work seamlessly with zero manual overrides.
   - Keep zero `'unsafe-inline'` scripts or styles in Webviews; use cryptographic nonces and external stylesheets.
   - Respect the `240px` narrow sidebar floor (zero horizontal scroll, text ellipsis, `<details>` fold for secondary pools).
3. **Zero Secret Leakage & Zero Shell Injection:**
   - Never emit raw OAuth tokens or refresh tokens in `protocol.rs`, `stdout`, `OutputChannel`, `globalState`, tooltips, or Webview DOM.
   - Always pass secrets to child processes via `stdin` (never `argv`), and invoke binaries exclusively via `execFile` / `spawn` with `shell: false`.
4. **Core Switcher Safety Invariants:**
   - Never auto-launch stopped Antigravity apps during Sync All.
   - Always use `busy_timeout(2000ms)` + `.vscdb.backup` before writing `state.vscdb` (offline-only when target clients are closed).
   - Never close or terminate host VS Code, Antigravity IDE, or standalone Antigravity Desktop windows on switch; switch idle IDE / `AG App` / `agy` Shared Server instances (`Case 2`) in-place via `GetAuthStatus`, recycle only child `agy --hub` + invoke `antigravity.reconnect` for active-thread IDE windows (`Case 1`), recycle only child `language_server` (exit code `42` + staggered `cascade_resume`) for active-thread `AG App` (`v2.42+`), and hot-restart only verified `agy server` daemons (`jetbox_summaries_proto.pb` + `agy server start`) for active-turn `agy` CLI `Shared Server` sessions.
   - Dispose every VS Code listener, watcher, timer, and child process via `context.subscriptions`.
5. **Code Formatting:**
   - Follow `.editorconfig`: UTF-8, LF line endings, 2-space indentation for TS/JS/JSON/YAML/CSS, 4-space indentation for Rust (`cargo fmt`).

---

## Pull Request Checklist

Open pull requests against the **`develop`** integration branch (release version bumps and `v*` tags are cut from `develop` into `main` by maintainers). Before opening a PR, please verify:

- [ ] `cd core && cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test` passes cleanly.
- [ ] `cd extension && npm run typecheck && npm run compile -- --production && npm test` passes cleanly.
- [ ] `cd extension && npm run typecheck:e2e && npm run test:e2e` passes cleanly (and any new/changed UI surface, command, setting, or switch flow includes Playwright E2E coverage under `extension/e2e/specs/`).
- [ ] Any UI changes were verified across `240px` and `320px` widths and all 4 VS Code themes (`Dark`, `Light`, `HC Dark`, `HC Light`).
- [ ] `"version"` fields in `extension/package.json` and `core/Cargo.toml` remain untouched.
- [ ] For user-facing features, fixes, commands, or settings: added a concise end-user entry under `## [Unreleased]` in **both** `CHANGELOG.md` and `extension/CHANGELOG.md` (keep both files identical; omit internal-only test/CI/refactor noise), and updated `README.md` / `docs/*` as needed.
- [ ] Contribution is original work compatible with the `MIT` License.
