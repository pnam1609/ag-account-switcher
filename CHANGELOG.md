# Changelog

All notable changes to **AG Account Switcher** (`ag-account-switcher`) will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- **Coordinated Multi-IDE Clean Restart & Staggered Active-Chat Auto-Resume:** Extended Clean IDE Restart (`Restart IDE` ON) to discover and coordinate graceful Hot-Exit shutdown (`workbench.action.quit` via `0ms` `.relaunch-peers.json` broadcast with non-destructive OS close fallback) across simultaneously open IDEs (`VS Code`, VS Code forks, `Antigravity IDE`, and `Antigravity Desktop`), perform a single offline `state.vscdb` onboarding & Keyring sync so every open IDE restarts with zero Welcome modals, and run **Per-Host Staggered Checkpoint Handoff** so active chat turns automatically resume inside their owning IDE without cross-IDE thread hijacking.
- **Smart Pre-Restart Interrupt Guard:** Added fast pre-restart inspection (`inspect-relaunch-interrupts` + live VS Code Debug, Task, Shell Integration, and Hot-Exit checks) that skips idle shells and shows a native confirmation modal (**Restart Anyway**, **Switch Without Restart**, **Cancel**) only when an active terminal command, task, or debug session across open IDEs would be interrupted.
- **WSL & Headless Linux Unified `2.40+` / `antigravity-cli` File-Fallback Parity:** Synchronized `jetski-standalone-oauth-token-unified`, `antigravity-cli/antigravity-oauth-token-unified`, `antigravity/antigravity-oauth-token-unified`, and `antigravity-unified-session` (with strict cross-slot nulling and stale `oauth_creds.json` cleanup) across both Host `~/.gemini` and running WSL distributions over a single-pass atomic `stdin` bridge, and excluded IDE-embedded `agy --hub` daemons (Remote-WSL) from blocking Auto-Switch `/proc` safety checks.

### Fixed

- **Zero-Handle-Inheritance Desktop Relaunch & Client Target Routing:** Switched Windows GUI client relaunching (`start_executable_detached`) to direct Win32 `CreateProcessW` with `bInheritHandles = FALSE` and Job-Breakaway so restarting `Antigravity.exe` Desktop when `Restart IDE` is OFF never inherits `execFile` stdio pipes or triggers `45s` IPC timeouts, and refined `Switch for Specific Client…` host detection so targeting `Antigravity Desktop` from inside `Antigravity IDE` never closes `Antigravity IDE`.

## [1.0.0] - 2026-12-30

### Added

- **Initial Open-Source MIT Release** of **AG Account Switcher — Auto-Switch for Antigravity** for VS Code and Antigravity IDE.
- **Minimalist 2-Tab UI (`Accounts` & `Activity`) & Soft Semantic Color System (v2.3):**
  - *Quiet Operate Minimalism* (`92%` architectural neutrals) paired with eye-friendly native VS Code chart tokens (`--vscode-charts-blue` for Gemini `5h`/`7d`, `--vscode-charts-orange` for Claude `5h`/`7d`, pastel `Ultra`/`Pro`/`Plus` tier pills, emerald Active Hero lift, and blue/green `Activity` charts).
  - Full 4-theme parity (`Dark Modern`, `Light Modern`, `High Contrast Dark`, `High Contrast Light`) using 100% `var(--vscode-*)` semantic tokens and verified down to a `240px` narrow sidebar floor with `@container` `<details>` folding and zero horizontal scrolling.
  - Custom VS Code-styled accessible Auto-Switch dropdowns (`≤ 5%`, `Any`) alongside uniform `Safe`/`Instant` chips, individual `5h` and `7d` reset countdowns, collapsible Standby cards, and `[🔑]` Copy Refresh Token actions on both Active Hero and Standby cards.
- **Glanceable Status Bar, Streamlined Hover Tooltip & QuickPick Switcher:**
  - Compact email-free Status Bar item using the custom app logo (`$(ag-switcher-logo) 5h: xx% · 7d: xx%`) paired with a read-only 4-theme vector SVG Hover Tooltip and sorted QuickPick switcher (`Active` pinned first, `Standby` sorted by highest Gemini `5h`/`7d` quota).
- **Clean IDE Restart (`Restart IDE ⓘ`) & Pre-Mutation `Safe` 3-Tier Hub RPC:**
  - Added `antigravitySwitcher.cleanRestartOnSwitch` (default `true`) and `antigravitySwitcher.toggleCleanRestart`, combining graceful Hot Exit shutdown (`workbench.action.quit`) with a Job-Breakaway, zero-handle-inheritance detached Rust worker (`prepare-relaunch` / `finish-relaunch`) that snapshots active `agy --hub` cascades, performs offline-only `state.vscdb` onboarding & OS Keyring sync while RAM cache is clear, guards `RUNNING` resume checkpoints against sibling-IDE overwrites, and relaunches with zero Welcome modals and automatic post-restart chat turn resumption.
  - Pre-mutation `Safe` thread guard inspects `GetAllCascadeTrajectories` *before* mutating OS Keyring or calling `GetAuthStatus` during in-place switches and Auto-Switch, queueing switches while chat turns stream and keeping stopped apps closed (`credentials_only`).
- **Proactive Auto-Switch on Low Quota & WSL Sync:**
  - Rotates automatically to the healthiest standby account when remaining quota drops to or below threshold (`0–50%`, monitoring `any`, `gemini`, or `claude`), protected by a fail-closed host/WSL `agy` CLI `/proc` safety probe and 60-second cooldown.
- **Activity & Cost Explorer (`conv-catalog`):**
  - Bundled `rusqlite` conversation indexer powering `24h` / `7d` / `30d` / `All` token volume, cache savings, daily rhythm charts, model-family breakdown, and configurable per-1M-token pricing in both the `Activity` tab and full-width Editor Explorer.
- **HKDF-AEAD Encrypted Vault, PKCE OAuth2 & Cross-Platform 6-Target Sidecar:**
  - HKDF-SHA256 + AES-256-GCM (with profile-bound AAD, `agsv3:`) encrypted vault at `~/.antigravity-switcher/` under cross-process `.vault.lock` with anti-resurrection tombstone digests and portable archive export/import.
  - Interactive Google OAuth2 Authorization Code + PKCE (`S256`) login across `Standard`, `Unified 2.40+`, and `Enterprise GCP` tracks, `stdin`-only token import, zero-leak OS clipboard piping (`copy-token`), and prebuilt binaries for `win32-{x64,arm64}`, `darwin-{arm64,x64}`, `linux-{x64,arm64}`, plus Universal `.vsix`.
