# Changelog

All notable changes to **AG Account Switcher** (`ag-account-switcher`) will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- **Per-Window Adaptive Hub Switch & Active-Chat Auto-Resume:** Partitioned open VS Code, VS Code forks, and Antigravity IDE project windows independently by `window_host_pid` so idle windows (**Case 2**) switch accounts in-place via `GetAuthStatus` (`< 300ms`, `0` hub kills, `0` Antigravity extension restarts), while active-thread windows (**Case 1**) perform a `1–2s` child `agy --hub` hot-reconnect (`antigravity.reconnect` at `0ms` backoff + staggered per-window `cascade_resume` checkpoints + scoped `.reconnect-peers.json` signals) that preserves open conversations and automatically continues in-progress AI turns across multiple simultaneous workspaces, while keeping standalone Antigravity Desktop (`AG App`) windows open via in-place `language_server` hot-reload.
- **WSL & Headless Linux Unified `2.40+` / `antigravity-cli` File-Fallback Parity:** Synchronized `jetski-standalone-oauth-token-unified`, `antigravity-cli/antigravity-oauth-token-unified`, `antigravity/antigravity-oauth-token-unified`, and `antigravity-unified-session` (with strict cross-slot nulling and stale `oauth_creds.json` cleanup) across both Host `~/.gemini` and running WSL distributions over a single-pass atomic `stdin` bridge, and excluded IDE-embedded `agy --hub` daemons (Remote-WSL) from blocking Auto-Switch `/proc` safety checks.

### Removed

- **Removed `Restart IDE` Toggle, `Safe / Instant` Mode & Deferred Queue Clutter:** Removed the `Restart IDE ⓘ` sidebar control (`antigravitySwitcher.cleanRestartOnSwitch`, `antigravitySwitcher.toggleCleanRestart`), the redundant `Safe / Instant` Auto-Switch mode chip (`antigravitySwitcher.threadProtectionMode`, `--strategy`, `DeferredSwitchController`, and queued-switch notice strips), and full-window IDE close/relaunch workers — streamlining the `Accounts` Control Pod to a clean single `Auto-Switch` row (`[≤ 5% ▾]` `[Any ▾]`) now that Per-Window Adaptive Switch switches idle windows silently in-place and automatically resumes active AI turns without closing IDE windows.

### Fixed

- **Dual-IDE Active-Cascade Auto-Resume & Peer Reconnect Race Recovery:** Guarded staggered `RUNNING` resume checkpoints across **both** `agyhub_summaries_proto.pb` and `conversation_summaries.db` (`35ms` healing + PID-aware `hub_<port>.json` boot detection) on **all** active Case 1 window groups — including the final peer IDE (e.g. Antigravity IDE alongside VS Code) — so an earlier-booted streaming hub never overwrites a peer IDE's active turn back to `IDLE` mid-boot; paired with `WaitForSingleObject` zero-crash (`0`) hub exit, immediate `0ms`-backoff staggered `.reconnect-peers.json` signalling (including in-flight initiator deduplication), and `exports.port` exit-drain synchronization to prevent *"Couldn't load this view"* after repeated switches.
- **Standard Keyring `aicode` Scope Sign-Out Guard & Unified Slot Isolation:** Stamped and preserved `aicode_scope_sign_out_attempted_at` on Standard OS Keyring (`gemini:antigravity`), `~/.gemini/*`, and WSL credential records while enforcing `token: null` cross-slot clearing on `gemini:antigravity-unified` before hub recycling, preventing `agy v1.6.5+` (`evaluateAICodeScopeSignOut`) from triggering a forced `authLogout` when switching to Standard-track consumer accounts.
- **Seamless Vault `v1 -> v2` Auto-Migration & Manifest Compatibility:** Added automatic in-place decryption, email deduplication, and `agsv3:` HKDF-AEAD re-sealing for legacy `v1` (`ags_enc_v2_`) vault accounts (preserving multi-channel `Standard`/`Unified` grants, quota snapshots, and tombstones) while emitting backward-compatible `"version": 2` metadata in `~/.antigravity-switcher/index.json`.
- **Zero-Handle-Inheritance Desktop Relaunch:** Switched Windows GUI client relaunching (`start_executable_detached`) for standalone `Antigravity Desktop >= 2.40.0` restarts to direct Win32 `CreateProcessW` with `bInheritHandles = FALSE`, `DETACHED_PROCESS`, and Job-Breakaway so child processes never inherit `execFile` stdio pipes or trigger IPC timeouts.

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
