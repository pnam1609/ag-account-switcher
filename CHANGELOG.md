# Changelog

All notable changes to **AG Account Switcher** (`ag-account-switcher`) will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Fixed

- **Account Verification URL Fidelity, Window-Focus Auto-Recheck & Cloud Code Fallback Hardening:**
  - Fixed external browser launches for Google account verification, appeal, and OAuth links so pre-encoded query parameters (`continue=` and `plt=`) are forwarded verbatim to the browser without `vscode.Uri.parse` re-encoding corruption.
  - Added automatic account status re-checking when the editor window regains focus after opening a browser verification or appeal page (with a bounded follow-up retry for Google IAM propagation delay), and updated verification confirmation notifications to distinguish Standby accounts (**`Switch to Account`** CTA) from the currently active account.
  - Hardened Cloud Code quota and tier probing to detect `VALIDATION_REQUIRED` and `TOS_VIOLATION` returned via `loadCodeAssist` (`ineligibleTiers` and `HTTP 403`) or `fetchAvailableModels`, prioritized production `cloudcode-pa.googleapis.com` ahead of `.sandbox.googleapis.com`, and prevented generic `HTTP 403` responses on intermediate fallback endpoints from short-circuiting healthy fallback hosts.

## [1.2.0] - 2027-01-02

### Added

- **Native VS Code First-Run Onboarding Walkthrough (`contributes.walkthroughs`):**
  - Added a 3-step *Get Started with AG Account Switcher* walkthrough (`agSwitcher.welcome`) in VS Code's native Welcome editor covering account connection (`Capture Current`, `Google OAuth`, `Import Backup…`), proactive `5h`/`7d` Auto-Switch setup, and zero-interrupt IDE, Desktop (`AG App`), and `agy` CLI resume, backed by 100% `var(--vscode-*)` theme-adaptive SVG illustrations under `extension/media/walkthrough/`.
- **Empty-State `Import Backup…` Shortcut:**
  - Added an inline **Import Backup…** link alongside **Add by Token…** in the Empty State (`importBackup` webview action -> `antigravitySwitcher.importBackup`), allowing fresh installs to restore an existing archive directly from the sidebar.
- **Passphrase-Encrypted Cross-Machine Portable Backups (`Argon2id` + `AES-256-GCM`):**
  - Upgraded `AG Switcher: Export Account Backup…` (`export-backup`) to encrypt the entire backup archive (`ag-account-switcher-archive-v3-encrypted` / `agsv3p:`) using **Argon2id** (`64 MiB`, `t=3`, `p=1`, fresh 16-byte `OsRng` salt) + **AES-256-GCM** (fresh 12-byte nonce and canonical KDF-header AAD) with atomic `0600` file permissions — eliminating plaintext OAuth tokens in backup files while enabling safe cross-machine restore.
  - Added native VS Code password InputBox prompts (passphrase + confirmation on export, minimum `8` characters; passphrase prompt with **Try Again** retry on encrypted import) delivering passphrases strictly over `stdin` (`{"passphrase":"..."}`, zero secrets in CLI `argv`, zeroized in Rust memory), while preserving seamless zero-prompt restore for legacy `ag-account-switcher-archive-v2` backups.
- **Remote-SSH, Dev Containers & GitHub Codespaces Multi-Window Hot-Reconnect & `agy remote-control` (`v1.6.0+`) Parity:**
  - Classified headless Linux remote Extension Host `node` processes (`~/.vscode-server`, `~/.antigravity-server`, `~/.cursor-server`, `~/.windsurf-server`, `~/.vscodium-server`, `/vscode/vscode-server` with `--type=extensionHost` or `bootstrap-fork`, excluding `ptyHost` / `fileWatcher` / shared `server-main.js`) as independent per-window `HubHostKind::IdeWindow` hosts (`window_host_pid` scoped strictly to each remote Extension Host PID), enabling isolated `Case 1` / `Case 2` switching and scoped `.reconnect-peers.json` peer hot-reconnect across multiple Remote-SSH / DevContainer windows.
  - Added full `agy remote-control` (`v1.6.0+`) managed daemon parity across Host and WSL2 `/proc` guards (`start|run|serve` daemons and `stop|status|restart` management commands no longer falsely abort `--auto` switches while `--no-server` and interactive standalone sessions remain fail-closed) and preserved `remote-control start` respawn mode across `Case 1` CLI daemon restarts.
  - Added ergonomic standalone CLI `switch` shortcuts: `ag-switcher-core [--json] switch <email-or-id>` (resolving exact profile ID first, then exact case-insensitive email match) and `ag-switcher-core [--json] switch --auto` (without `--id`, evaluating failover policy to rotate directly to the healthiest standby account in one command).
- **Standalone 6-Platform CLI Release Archives & Sigstore SLSA Build Provenance:**
  - GitHub Releases now include prebuilt standalone CLI archives (`ag-switcher-cli-<target>-<version>.zip` for Windows and `.tar.gz` for macOS/Linux) alongside the 6 platform-specific `.vsix` bundles and Universal `.vsix`, all covered by `SHA256SUMS.txt`.
  - Added cryptographic Sigstore / SLSA Build L3 provenance attestations (`actions/attest-build-provenance`) on tagged releases so users can verify downloaded `.vsix` bundles, CLI archives, and `SHA256SUMS.txt` via `gh attestation verify <file> --owner pnam1609`.
- **Configurable Pool-Aware Status Bar (`antigravitySwitcher.statusBarPool`) & Hover Burn-Rate Pace Indicator:**
  - Added `antigravitySwitcher.statusBarPool` (`"auto"`, `"gemini"`, `"claude"`, `"both"`, `"iconOnly"`, default `"auto"`): `"auto"` follows `autoSwitchPool` and automatically surfaces low/depleted Claude (`C 5h: xx% · 7d: xx%`) with warning/error backgrounds when monitoring `"any"`; `"both"` displays a compact dual-pool `G xx% · C xx%` readout; `"iconOnly"` shows only the custom logo with pool-driven alert state.
  - Added a calm, single-line burn-rate pace indicator (`~Xm left at current pace`) inside the read-only 4-theme Status Bar Hover Tooltip whenever an active `5h` pool is projected to exhaust before its rolling reset window (`elapsed >= 5m`).
- **Account Short Labels (`antigravitySwitcher.accountLabels`), Large-Vault Standby Filter & 1-Keystroke Instant Failover:**
  - Added `antigravitySwitcher.accountLabels` (`<= 24` chars per account) and **`AG Switcher: Set Account Label…`** (accessible from each card's **`[⋯]`** overflow menu and the Command Palette), displaying custom aliases cleanly on Active Hero cards, Standby cards, and searchable QuickPick rows.
  - Added an automatic minimalist hairline filter input (`Filter accounts…`, persisted in Webview state) above `STANDBY · N` whenever `6` or more standby accounts are configured, keeping `1–5` account setups clutter-free.
  - Added **`AG Switcher: Switch to Next Healthy Account`** (`antigravitySwitcher.switchNextHealthy`, bound to `Ctrl+Alt+Shift+A` / `Cmd+Alt+Shift+A`) to rotate in one keystroke to the healthiest standby account for your monitored quota pool.
- **1-Click Redacted Diagnostics & Issue Reporting (`copyDiagnostics` & `reportIssue`):**
  - Added **`AG Switcher: Copy Redacted Diagnostic Report`** and **`AG Switcher: Report Issue (Redacted Diagnostics)…`** (registered in Command Palette and VS Code's `issue/reporter` menu) backed by a bounded `50`-entry redacted in-memory log ring buffer and PII/path/token scrubbing (`[EMAIL]`, `~`, `[WORKSPACE]`, `[REDACTED]`), plus a 1-click **`Copy Diagnostics`** button on error notifications.
- **Activity & Cost Explorer CSV/JSON Export & Offline Pricing Cache:**
  - Added minimalist **Export CSV** and **Export JSON** buttons in the **Activity & Cost Explorer** header (backed by native VS Code Save Dialog, secret-redacted conversation titles, and CSV formula-injection neutralization).
  - Persisted the fetched LiteLLM model rate catalog to `globalStorageUri/litellm-pricing-cache.json` for instantaneous cold and offline startup, and added `cacheCreationTokens` (`cacheWrite`) cost accounting.
- **Antigravity Elemental Model Support & Tiered Background Quota Polling:**
  - Mapped Antigravity's Elemental model codenames (`Neon`, `Carbon`, `Argon`, `Orchestrator (Carbon/Neon)`, `Helium`, and `Hydrogen`) across Activity cost aggregation, Rust quota pool classification, and live Hub telemetry (never falling back to `$0` for frontier Elemental models), and updated the default Haiku fallback rate to Claude Haiku 4.5 (`$1 / $5` per 1M tokens).
  - Added `quota --passive` tiered background polling with an atomic cross-window single-leader poll lease (`.quota-poll-lease.json`) paired with `±15%` background timer jitter, tiered standby refresh cadence (skipping blocked/forbidden accounts in passive mode, throttling unused `100%` standbys to `30m` and partial standbys to `15m`, and refreshing stale standbys on-demand pre-failover), a `24h` `loadCodeAssist` tier/project cache, bounded multi-account refresh concurrency (`<= 3`), and dynamic local `agy` release version detection in `User-Agent`.

### Changed

- **Marketplace Metadata, Localization (`package.nls.json`) & Command Category Clarity:**
  - Updated Marketplace categories to `AI`, `Chat`, and `Visualization`, refreshed the 10 search keywords, front-loaded display name and description copy, added GitHub Sponsors metadata (`sponsor` / `.github/FUNDING.yml`), and wired 100% of manifest user-facing strings (`displayName`, `description`, views, commands, walkthroughs, and settings) through `extension/package.nls.json`.
  - Renamed Command Palette command category from `"Antigravity"` to **`"AG Switcher"`** (`AG Switcher: …`) to avoid confusion with built-in Antigravity commands.
- **Refined Empty State & Slim `240px` View Title Header:**
  - Hid the **Auto-Switch** Control Pod when zero accounts are configured, promoted **Add Account (Google OAuth)** as the primary Empty State CTA with **Capture Current Account** as secondary CTA, and added a subtle non-bloating hover/ARIA hint when Auto-Switch is enabled with only 1 account.
  - Slimmed inline `view/title` toolbar icons to **`+`** (`Add Account (Google OAuth)`) and **`↻`** (`Refresh Quotas & Status`) while moving **Add Account by Token…** and **Capture Current Active Account** cleanly into the `⋯` overflow menu so `"AG ACCOUNT SWITCHER"` stays readable at `240px`.
- **Single-Pass Process Snapshot, Targeted PID Refresh, Concurrent WSL2 Fan-Out & Unix Graceful Restart:**
  - Eliminated 5–7 redundant full-OS `sysinfo` process scans per account switch and status poll by sharing a single preflight `ProcessEntriesSnapshot` across client-running probes, standalone CLI checks, offline `state.vscdb` editor guards, and hub host-tree classification, and switched `hub_*.json` / `cli-server.json` validation to targeted `ProcessesToUpdate::Some` PID refreshes.
  - Fanned out per-distro WSL2 `/proc` safety probes and credential sync calls concurrently via `tokio::task::JoinSet` (`--running` distros only), cutting multi-distro latency from `O(N * timeout)` to `O(max_distro)` while preserving strict fail-closed aggregation.
  - Updated Unix (macOS/Linux) child hub / `AG App` `language_server` termination to send graceful `SIGTERM` first (with a bounded `400ms` exit poll before `SIGKILL` fallback) so signal traps and socket/SQLite state flush cleanly, and added Linux client semver detection from adjacent `<install_dir>/resources/app/package.json`.
- **Smaller, Faster-Starting Rust Core Sidecar:**
  - Enabled `panic = "abort"` in `[profile.release]`, trimmed `sysinfo` to `default-features = false, features = ["system"]` (dropping unused disk/network/component/rayon threads), and switched the short-lived CLI Tokio runtime to `current_thread`, reducing compiled sidecar size and cold-start overhead.
- **Pool-Aware QuickPick Ranking & Active-Account Enter No-Op:**
  - Updated `AG Switcher: Switch Account…` QuickPick standby sorting to follow `autoSwitchPool` (`"claude"` ranks by Claude `5h → 7d → Gemini 5h`; `"any"` ranks by `min(Gemini 5h, Claude 5h) → Gemini 5h`; `"gemini"` ranks by Gemini `5h → 7d → Claude 5h`), surfaced Claude reset countdowns alongside Gemini timers, and made pressing Enter on an already-active healthy account close QuickPick cleanly without re-running a switch.

### Fixed

- **Google AI Plus (`g1-plus-tier`) Tier Badge Consistency Across Standby, Reload, QuickPick & Hover:**
  - Persisted `subscription_tier_id` alongside `subscription_tier` from `v1internal:loadCodeAssist` (and fixed empty/null `paidTier: {}` fallback to `currentTier`) in `QuotaSnapshot`, `QuotaView`, and duplicate profile merges so accounts sharing the generic `"Antigravity Starter Quota"` display name (such as Google AI Plus `g1-plus-tier`) consistently display **`Plus`** across Standby cards, Reload, QuickPick, Command Palette pickers, and Status Bar Hover tooltips instead of falling back to **`Free`**.
  - Cleared stale `subscription_tier_id` whenever a fresh `loadCodeAssist` or live Hub response reports a new tier, and included `subscription_tier_id` in failover tie-breaking priority.
- **Disk-First `0600` Credential Sync & Fault-Tolerant Linux Keyring Fallback:**
  - Reordered shared credential synchronization to commit atomic `0600` `~/.gemini/*` token and per-slot `*-unified-session` marker files *before* updating OS Keyring slots, and made Linux `secret-tool store` degrade gracefully with a redacted warning on any non-zero exit (including KWallet, Wayland portals, locked collections, and non-English localized stderr) instead of aborting the switch.
- **Cloud Code `HTTP 429` Rate-Limit Shield, Production Endpoint Fallback, `NamedModel` Preservation & LiteLLM Alias Stability:**
  - Stopped `HTTP 429 Too Many Requests` responses from cascading across fallback/sandbox endpoints (eliminating `4×` request amplification), honoring clamped `Retry-After` cooldowns (`30s–900s`, default `60s`) while preserving cached quota percentages without falsely flagging accounts as forbidden.
  - Added `https://cloudcode-pa.googleapis.com` production fallback endpoints for `retrieveUserQuotaSummary` and `fetchAvailableModels`, preserved and refreshed per-model `ModelQuotaEntry` records across grouped summary refreshes so `MonitoredQuotaPool::NamedModel` stays accurate, aligned `accountCardBuilder.ts` with `argon`, `haiku`, `gpt`, and non-colliding `3p` matching, and prevented `gemini-3.1-pro` aliases from overwriting `gemini-3-pro` in the LiteLLM rate registry.
- **Wave 2 Extension Host, Refresh Concurrency, Pool Parity & UI/Webview Hardening:**
  - Hardened sidecar IPC (`coreClient.ts`) with `stdin` `EPIPE` error handling & cleanup on cancel/timeout/overflow, bounded `4 MiB` stdout / `256 KiB` rolling stderr buffers, and accurate `CORE_BUFFER_EXCEEDED` vs `CORE_TIMEOUT` classification; expanded TypeScript secret redaction parity (`redact.ts`), strict boolean config parsing (`readStrictBoolean` failing closed on non-booleans), nullable DTO alignment (`types.ts`), `lsClient.ts` response caps & pre-slice redaction, and `ExternalSyncWatcher` disposal/re-entry/post-await guards.
  - Eliminated stale-refresh races and overlapping quota storms via centralized `runVaultMutation()` epoch fencing, single-flight coalescing with monotonic snapshot ordering, teardown-safe `isBusy` & ref-counted watcher pausing, ref-counted `beginVaultSuppression()` / `endVaultSuppression(1_500)` vault-event suppression (preventing 65s blind windows under 60s polling), and post-`await` Auto-Switch drift re-validation.
  - Unified pool & OAuth parity (`THIRD_PARTY_RE` with `third|anthropic|sonnet|opus|haiku`, duplicate-pool `.min()` merging, scalar `gemini_pct`/`claude_pct` + complementary `'any'` live Hub fallbacks, full 6-literal terminal OAuth error matching, path-boundary `pickServerInfo`, multi-window atomic `ActivityService` cache writes, mid-flight `forceScan` queueing, normalized `modelPricing` keys, offline pricing refresh backoff, and absolute backup export default URI).
  - Hardened 4-theme UI/Webview & alert parity: added error-tinted `.is-blocked` styling on Hero/Standby cards with High Contrast overrides, filtered `'Reset'` out of Hover SVG countdowns, aligned Status Bar/Hover live Hub fallbacks and startup/`Switching…` spinner preservation, added coral `.is-depleted` styling at `0%` across `5h` and `7d`, dismissed popovers on `Tab`/`focusin` without breaking clicks, capped dense volume charts at `240px` with non-colliding axis ticks (`maxTicks = 3` on sidebar), added Explorer parity (`+N more threads`, `lastUpdatedText`, `.is-loading`), SVG email `<clipPath>` & `alt` sanitization, custom non-preset threshold support, per-pool low-quota mute isolation, and `'Re-auth'` labeling for expired/forbidden cards while preserving `'Verify'` for Google verification.
- **Wave 3 Application-Scoped Settings & Claude/GPT Pool Parity:**
  - Marked all 10 `antigravitySwitcher.*` settings with `"scope": "application"` in `extension/package.json` so untrusted or repository `.vscode/settings.json` files cannot silently enable Auto-Switch, CLI shared-server edits, or diagnostic mode, nor shadow Sidebar Control Pod / Footer updates.
  - Aligned Rust `QuotaGroup::belongs_to_claude_pool` (`core/src/domain/mod.rs`) with `haiku` and `gpt` keywords so `"GPT-OSS"` and `"Haiku Models"` groups match model-level fallback and UI classification.

### Security

- **Per-Vault Container/VM Seed Fallback & Backup Passphrase Hygiene:**
  - Replaced the shared static fallback seed when `machine_uid` is empty or unavailable in containers/VMs with an atomically created per-vault 32-byte random `.machine-seed` (`0600` on Unix) under `.vault.lock`, with transparent read-and-re-seal migration for existing container profiles.
  - Explicitly rejected `--passphrase` flags on CLI `argv`, enforced safe Argon2id parameter bounds (`19 MiB–256 MiB`) and transactional pre-lock decryption validation on import, and extended Rust + TypeScript secret redaction parity to cover `passphrase` key-value pairs.
- **Locked Supply-Chain Packaging, Default-Deny `.vscodeignore` & Zero-`argv` PAT Publishing:**
  - Eliminated live `npx --yes` network downloads from CI/release packaging and publishing by pinning `@vscode/vsce` (`4.1.1`) and `ovsx` (`1.5.0`) in `extension/package.json` / `extension/package-lock.json` (`npm ci --ignore-scripts` + `npx --no-install`), enforcing `--locked` across all Cargo CI/release builds and `Cargo.lock` version sync in `scripts/release.mjs`, and passing `VSCE_PAT` / `OVSX_PAT` strictly via environment variables (zero `--pat` / `-p` CLI `argv` flags).
  - Hardened `extension/.vscodeignore` to a strict default-deny allowlist (`**`), cleaned `extension/bin/` prior to every binary staging step, and added `rust-toolchain.toml`, `core/deny.toml`, and `.github/dependabot.yml` (5-day dependency cooldown across Cargo, npm, and GitHub Actions).

## [1.1.0] - 2027-01-02

### Added

- **Zero-Interrupt Active-Chat Auto-Resume for `Antigravity Desktop` (`AG App` `v2.42+`):**
  - Idle `AG App` windows (`0` active turns) now switch accounts silently in-place via `GetAuthStatus` (`< 300ms`, `0` subprocess kills, `0` UI reloads).
  - Active-thread `AG App` windows (`>= 1` running turn) hot-restart their child `language_server` with self-restart exit code `42` (`0ms` respawn without `2000ms` crash cooldown or `MAX_RESTARTS` counter increments), coordinate staggered `RUNNING` resume checkpoints across `agyhub_summaries_proto.pb` and `conversation_summaries.db` alongside open VS Code / Antigravity IDE windows, eliminate redundant `DesktopClientAdapter` double-kills, and reload directly inside `/c/<id>` to continue streaming turns automatically without closing the window.
- **Zero-Interrupt Active-Chat Auto-Resume for `agy` CLI (`Shared Server` Mode) & `cliAutoEnableSharedServer` Setting:**
  - Added `antigravitySwitcher.cliAutoEnableSharedServer` (default `true`) to non-destructively set `"sharedServer": "auto-start"` in `~/.gemini/antigravity-cli/settings.json` on Host and running WSL2 distros whenever `sharedServer` is not already configured (never overwriting explicit `"off"` or `"attach"` user choices).
  - Added adaptive live `cli-server.json` switching: idle `agy server` daemons switch silently via `GetAuthStatus`, while active-turn `agy server` daemons preserve `RUNNING` checkpoints across `~/.gemini/antigravity-cli/jetbox_summaries_proto.pb` and `conversation_summaries.db` and immediately respawn via `agy server start` so open terminal `agy` TUIs auto-reconnect (`tryRediscover`) and resume streaming turns in-place.
  - Synchronized per-slot `*-unified-session` markers across `~/.gemini/*` and WSL2, and refined Auto-Switch CLI safety guards on Host and WSL2 to seamlessly rotate & resume `Shared Server` CLI sessions while continuing to fail closed on unmanaged `agy --no-server` sessions.

### Changed

- **Cleaner Account Card Headers with `[⋯]` Overflow Menu & Right-Aligned Active Tier Badge:**
  - Removed the standalone `[🔑]` Copy Token button from Active Hero and Standby card headers and replaced it with a compact **`[⋯]` overflow menu** (`Add OAuth Channel` with `Unified 2.40+ · Enterprise` sublabel, `Copy Refresh Token`, and `Delete Account`, with keyboard `ArrowUp`/`ArrowDown`/`Home`/`End`/`Escape` navigation and High Contrast theme parity).
  - Right-aligned the Active Account Hero Card's tier badge directly beside `[⋯]` to match Standby cards (`[Tier] [⇄] [⋯]`), freeing horizontal space for long emails at `240px`.
  - Added a per-row `$(trash)` Delete Account button alongside `$(key)` Copy Refresh Token in the QuickPick switcher, and upgraded the delete confirmation modal for active accounts to name the fallback standby account and automatically switch to it on confirmation.
- **Disabled Redundant In-Webview Right-Click Menus:**
  - Removed `menus["webview/context"]` card right-click items (now consolidated into the card **`[⋯]`** overflow menu) and suppressed VS Code's default in-webview `Cut / Copy / Paste` popup (`data-vscode-context='{"preventDefaultContextMenuItems":true}'` on `<body>` plus `contextmenu` `preventDefault()`), while keeping VS Code's native View Header context menu untouched.

### Removed

- **Specific-Client Switching (`Switch for Specific Client…` / `--targets`):**
  - Removed `antigravitySwitcher.switchAccountTarget` and the sidecar `--targets` CLI flag so every manual and Auto-Switch consistently synchronizes all clients together (`VS Code / Antigravity IDE`, `Antigravity Desktop`, `agy CLI`, and `WSL`).

### Fixed

- **Command Palette Discovery:**
  - Enabled `Antigravity: Remove Account`, `Antigravity: Copy Account Refresh Token`, and `Antigravity: Add Unified 2.40+ / Enterprise OAuth Channel…` in the Command Palette with an interactive account picker when invoked without an argument.
- **Queued Auto-Switch Re-Evaluation During In-Flight Background Quota Checks:**
  - Queued follow-up Auto-Switch policy evaluation (`autoCheckPending`) and re-read the latest `autoSwitchEnabled` configuration after `recommend-fallback` resolves so enabling Auto-Switch or updating threshold/pool during a concurrent background refresh never drops immediate failover.
- **Google Account Verification (`VALIDATION_REQUIRED`) & Suspended Account Action Flow:**
  - Extracted and sanitized Google's `validation_url` and `appeal_url` from HTTP `403` Cloud Code responses (strictly allowing `https://*.google.com` links), persisted forbidden quota metadata even on freshly added accounts without prior quota snapshots, preserved prior `subscription_tier` when `loadCodeAssist` returns `403` for suspended accounts, redacted secrets from quota error/forbidden diagnostics, and cleared cached verification/appeal URLs and `quota.is_forbidden` flags automatically upon recovery, re-authentication, or archive merge.
  - Updated the Sidebar **Verify** / **Appeal** / **Check** button and QuickPick blocked-account action to check live account status first and open Google's verification or appeal URL in the browser (with **Refresh Status**, **Copy Verification URL**, and **Re-authenticate (OAuth)** actions) instead of looping interactive OAuth login, while falling back to OAuth automatically on all `400`/`401` token endpoint rejections (`invalid_grant`, `invalid_client`, `unauthorized_client`).
  - Replaced the hardcoded `"Session expired · Re-authentication required"` text on blocked Hero and Standby cards with accurate account-state messaging (`Validation required · Verify Google account`, `Account suspended`, or `Access forbidden`) and error-dot parity across Sidebar cards, QuickPick, Status Bar, Hover Tooltip, and Auto-Switch-OFF unhealthy-account warning toasts.
- **Revoked OAuth Session Detection, Unhealthy-Active Auto-Switch & `fetchAvailableModels` Fallback Hydration:**
  - Persisted revoked/expired OAuth refresh-token failures (`invalid_grant`) and non-validation Cloud Code `403` responses across Sidebar cards, QuickPick, Status Bar, and Hover Tooltip (`Session expired · Re-authentication required` / `Access forbidden`), allowed Auto-Switch to fail over immediately when the active account becomes blocked/revoked, and synthesized Gemini & Claude quota groups when falling back to `fetchAvailableModels` during primary quota summary outages.
- **Activity Custom Pricing Precedence, Empty/Error Activity States, Stale Hub Status Cleanup & Non-Preset Poll Selector:**
  - Prioritized explicit `antigravitySwitcher.modelPricing` user overrides ahead of the remote LiteLLM rate catalog (ignoring negative or non-finite values), pruned cached conversations when the local catalog becomes empty, surfaced Language Server trajectory failures with **Retry** recovery, cleared stale live-hub `userStatus` metadata when a hub exits or an active account switches/removes, and rendered custom non-preset `pollIntervalSeconds` values in the Sidebar footer selector.
- **Non-Blocking Low-Quota Notification Toast & Auto-Switch Enablement:**
  - Released the Auto-Switch evaluation guard immediately after displaying a non-modal low-quota warning toast so enabling Auto-Switch while an unread low-quota notification remains open in the VS Code Notification Center triggers failover immediately instead of waiting for toast dismissal.
- **Offline `state.vscdb` Empty-Database Initialization & Pre-Switch `.vscdb.backup` Preservation:**
  - Checked `sqlite_master` before reading `ItemTable` so staging credentials into a freshly created offline `state.vscdb` initializes `ItemTable` cleanly without failing on missing-table queries, and skipped redundant onboarding writes on already-synchronized databases so pre-switch `.vscdb.backup` snapshots retain the prior account state.
- **Wave 1 Rust Core Security, Vault, Multi-Window Resume & Client-Target Hardening:**
  - Hardened atomic vault/backup file writes (`0600` creation before writing bytes on Unix, bounded Windows rename retries, owner-token `.vault.lock` protection, corrupt `index.json` recovery snapshot, v2 account-ID integrity check, and trimmed email reconciliation) and stopped `index.json` rewrite loops on unreadable orphan files.
  - Preserved durable `subscription_tier` and cleared sticky `quota.is_forbidden` flags during duplicate merges (including healthy `quota: None` profiles), synthesized quota groups on empty `200 OK` summary fallbacks, clamped `summary_percentages()` model minimums, added HTTP `401` force-refresh retry, fixed `pool = "model:..."` case/empty handling, and offloaded blocking `Vault`/Keyring/SQLite calls onto `spawn_blocking`.
  - Hardened OAuth2 loopback handling (concurrent preconnect-safe reads with 3s per-socket timeouts), rejected CLI `--refresh-token` argv delivery and malformed/missing CLI flag values, expanded secret redaction (camelCase JSON keys, escaped quotes, URL-encoded `1%2F%2F` tokens, OAuth `code=`, `CaptureSummary.warnings`, and `conv-catalog` titles), redacted `Debug` output on secret-bearing structs, and tightened loopback sandbox URL validation.
  - Hardened multi-window adaptive switching: guarded promoted idle windows & sibling `already_on_target` / filtered hubs against cross-window cascade hijacking, failed safe to `Case 1` on `GetAllCascadeTrajectories` errors/timeouts, verified hub/CLI `cmd()` roles before PID termination, executed SQLite staggered checkpoint updates atomically in `IMMEDIATE` transactions, enforced last-tag-wins protobuf flags & authoritative trajectory metadata, and bounded WSL/non-Windows stdin/respawn timeouts.
  - Enforced strict OS Keyring/fallback cross-slot clearing across all target scopes, distinguished authoritative `"token": null` tombstones without blocking multi-client disk discovery or leaking sandboxed macOS Keychain reads, prioritized live Keyring over stale offline `state.vscdb` for running Antigravity IDE status, fixed `--no-server` prompt-keyword bypasses on Host & WSL `/proc` probes, compacted Windows Credential Manager payloads to `<= 2560` bytes, added graceful Linux `secret-tool` timeout/fallback, and prevented corrupt JSON or failed `.vscdb.backup` writes from clobbering `storage.json` / `state.vscdb`.

### Security

- **CLI `argv` Token Prohibition & Producer-Side Secret Redaction:** Disabled passing raw OAuth tokens via `--refresh-token` CLI arguments (requiring `stdin`), redacted upstream HTTP error bodies in OAuth and `capture` warnings, redacted conversation catalog titles, and added custom redacting `Debug` implementations on credential/CSRF structs.

## [1.0.1] - 2027-01-01

### Changed

- **Cleaner Active Account Hero Card Header (Removed Legacy Static `credits` Label):**
  - Removed the deprecated `500 credits` legacy Hub `planStatus` readout from the Active Account Hero Card header so `5h`/`7d` quota meters remain the single authoritative usage signal and long email addresses have full horizontal space beside the Tier Pill and `[🔑]` Copy Refresh Token button.

### Fixed

- **Instant Live-Quota Auto-Switch Evaluation & Settings Trigger Parity:**
  - Fed real-time `agy --hub` model quota telemetry (`--active-pct`) into `recommend-fallback` whenever live Hub status is fresher than (or fills in for a missing) cached vault quota snapshot, eliminating the up-to-60s polling lag when quota drops to or below threshold mid-session.
  - Triggered immediate Auto-Switch policy evaluation and stale-quota refresh when enabling `autoSwitchEnabled` or adjusting `quotaAlertThreshold` / `autoSwitchPool` from either the Sidebar Control Pod or native VS Code Settings, with re-entrancy and 60s cooldown guards preventing duplicate concurrent failover checks.
- **Zero macOS Keychain Password Prompts on Startup, Background Sync & Account Switch:**
  - Eliminated repeated macOS Keychain password modals caused by `apple-tool:` vs ad-hoc `cdhash:` XARA partition mismatches by wrapping all Security.framework C API calls in `SecKeychainSetUserInteractionAllowed(0)`, silently deleting prior entries via `SecItemDelete`, and writing `gemini:antigravity` / `gemini:antigravity-unified` via `/usr/bin/security -i` (`stdin`, zero secrets in `argv`) with `-A` so both `agy --hub` and `ag-switcher-core` read credentials with zero prompts.
  - Added `~/.gemini/*-unified` fallback resolution on macOS, ACL metadata preflight before capture-time Keychain CLI fallback, passive background status polling (`status --passive`), and deduplicated OS Keyring writes across multi-target account switches (`ide`, `classic`, `agy`).
- **Settings Bounds Hardening & Early-Deactivation Timer Cleanup:**
  - Clamped hand-edited `antigravitySwitcher.pollIntervalSeconds` (`30–3600s`), `quotaAlertThreshold` (`0–50%`), and `autoSwitchPool` (`any` | `gemini` | `claude`) values in `ConfigStore` so invalid or `NaN` settings never trigger tight background polling loops, and guarded post-`await` startup continuations in `SwitcherController` so early extension deactivation leaves zero active timers or file watchers.
- **Vault Cross-Process Lock Integrity & Atomic Backup Import Validation:**
  - Fixed a cross-process `.vault.lock` timeout race where waiting past the `3s` lock budget deleted active locks younger than the `15s` stale-orphan threshold.
  - Wrapped `import-backup` under a single transactional `.vault.lock`, rejected undecryptable cross-machine `agsv3:` ciphertexts before mutating existing profiles, and ensured re-imported or explicitly re-added accounts clear matching anti-resurrection tombstone digests.
- **OAuth Sidecar Process Exit on Windows & Remote-SSH Manual Callback Paste:**
  - Closed `child.stdin` and `readline` streams immediately on OAuth completion/cancellation in `CoreClient.startOAuthLogin` and added `Runtime::shutdown_background()` in `ag-switcher-core` so Windows browser OAuth logins never leave background `ag-switcher-core.exe` processes waiting on `stdin`.
  - Fixed Remote-SSH / WSL manual OAuth callback URL pasting by parsing `manual_input` JSON payloads in `auth/mod.rs` and strictly enforcing CSRF `state` verification on pasted callback URLs.
- **Webview Live Color Theme Switching (Dark / Light / High Contrast):**
  - Eliminated stale sidebar background and High Contrast tier-pill colors during live VS Code / Antigravity IDE theme changes by removing Blink `@property` cache triggers, isolating per-theme rule blocks, and performing a CSP-safe `body` layout & `@container` subtree flush on `MutationObserver` theme updates while preserving keyboard focus and scroll state.

## [1.0.0] - 2026-12-31

### Added

- **Initial Open-Source MIT Release** of **AG Account Switcher — Auto-Switch for Antigravity** for VS Code, VS Code forks, and Antigravity IDE.
- **Minimalist 2-Tab UI (`Accounts` & `Activity`) & Soft Semantic Color System (v2.3):**
  - *Quiet Operate Minimalism* (`92%` architectural neutrals) paired with eye-friendly native VS Code chart tokens (`--vscode-charts-blue` for Gemini `5h`/`7d`, `--vscode-charts-orange` for Claude `5h`/`7d`, pastel `Ultra`/`Pro`/`Plus` tier pills, emerald Active Hero lift, and blue/green `Activity` charts).
  - Full 4-theme parity (`Dark Modern`, `Light Modern`, `High Contrast Dark`, `High Contrast Light`) using 100% `var(--vscode-*)` semantic tokens and verified down to a `240px` narrow sidebar floor with `@container` `<details>` folding and zero horizontal scrolling.
  - Single-row accessible Auto-Switch Control Pod (`≤ 5%`, `Any`), individual `5h` and `7d` reset countdowns, collapsible Standby cards, and one-click `[🔑]` Copy Refresh Token actions on both Active Hero and Standby cards.
- **Glanceable Status Bar, Streamlined Hover Tooltip & QuickPick Switcher:**
  - Compact email-free Status Bar item using the custom app logo (`$(ag-switcher-logo) 5h: xx% · 7d: xx%`) paired with a read-only 4-theme vector SVG Hover Tooltip (`Auto-Switch · Clients`) and quota-ranked QuickPick switcher (`Active` pinned first, `Standby` sorted by highest Gemini `5h`/`7d` quota).
- **Per-Window Adaptive Hub Switch, Active-Chat Auto-Resume & Non-Closing Desktop Hot-Switch:**
  - Partitions open VS Code, VS Code forks, and Antigravity IDE project windows independently by `window_host_pid` with **zero editor window closes** (keeping integrated terminals, tasks, debug sessions, and unsaved files untouched).
  - **Case 2 (Idle Windows):** Switches accounts silently in-place via `GetAuthStatus` (`< 300ms`, `0` hub kills, `0` Antigravity extension restarts).
  - **Case 1 (Active-Thread Windows):** Performs a `1–2s` child `agy --hub` hot-reconnect (`WaitForSingleObject` zero-crash exit + `exports.port` drain + `antigravity.reconnect` at `0ms` backoff + scoped zero-secret `.reconnect-peers.json` signals) and guards staggered `RUNNING` resume checkpoints across both `agyhub_summaries_proto.pb` and `conversation_summaries.db` (`35ms` healing + PID-aware `hub_<port>.json` boot detection) so open conversations (`/c/<id>`) and in-progress AI turns resume automatically across multiple simultaneous workspaces.
  - **Standalone Antigravity Desktop (`AG App`) & Stopped Apps:** Hot-switches open `Antigravity Desktop` windows in-place by recycling child `language_server` processes without closing the window, while keeping stopped desktop/IDE apps closed via offline-only `state.vscdb` transactional staging (`busy_timeout(2000ms)` + `.vscdb.backup`).
- **Proactive Auto-Switch on Low Quota & Host/WSL Credential Parity:**
  - Automatically rotates to the healthiest standby account when remaining `5h` quota drops to or below threshold (`0–50%`, monitoring `any`, `gemini`, or `claude`), protected by a fail-closed host/WSL standalone `agy` CLI `/proc` safety probe (ignoring IDE-embedded Remote-WSL `agy --hub` daemons) and 60-second cooldown.
  - Synchronizes `Unified 2.40+` and `Standard` OS Keyring slots (`token: null` cross-slot isolation + `aicode_scope_sign_out_attempted_at` guard preventing forced `agy v1.6.5+` sign-outs) alongside `~/.gemini/*` and running WSL distributions over an atomic `stdin` bridge.
- **Activity & Cost Explorer (`conv-catalog`):**
  - Bundled `rusqlite` conversation indexer powering `24h` / `7d` / `30d` / `All` token volume, cache savings, daily rhythm charts, model-family breakdown, and configurable per-1M-token pricing in both the `Activity` tab and full-width Editor Explorer.
- **HKDF-AEAD Encrypted Vault, PKCE OAuth2 & Cross-Platform 6-Target Sidecar:**
  - HKDF-SHA256 + AES-256-GCM (with profile-bound AAD, `agsv3:`) encrypted vault at `~/.antigravity-switcher/` under cross-process `.vault.lock` with anti-resurrection tombstone digests, seamless legacy `v1` (`ags_enc_v2_`) auto-migration, and portable archive export/import.
  - Interactive Google OAuth2 Authorization Code + PKCE (`S256`) login across `Standard`, `Unified 2.40+`, and `Enterprise GCP` tracks, `stdin`-only token import, zero-leak OS clipboard piping (`copy-token`), and prebuilt binaries for `win32-{x64,arm64}`, `darwin-{arm64,x64}`, `linux-{x64,arm64}`, plus Universal `.vsix`.
