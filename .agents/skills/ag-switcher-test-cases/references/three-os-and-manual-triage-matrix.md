# 4-Tier Automation vs. Manual Triage Rubric & 3-OS Coverage Matrix

Every test case produced by `ag-switcher-test-cases` MUST be classified into an explicit execution tier so AI automates `~98%` of verification across unit/property tests and Real-IDE Playwright E2E, leaving `<= 2%` to irreducible physical smoke checks.

---

## 1. Deterministic 4-Tier Classification Rubric

| Execution Tag | Target Share | Assign This Tag When... | Required AI Action |
| :--- | :---: | :--- | :--- |
| **`[AI-UNIT-PROPTEST]`** | **~50%** | The scenario tests internal algorithmic branches, `proptest` cryptographic/codec/redaction/UTF-8 invariants, `.vault.lock` contention, `SQLITE_BUSY` / corrupt DB recovery, OS Keyring wire codecs, pure TS view/aggregator math, static governance (`Suite A`), or `240px`/4-theme Dirty Stress CSS/A11y geometry (`Suite B`). | Implement via `ag-switcher-unit-testing` in `core/` (`cargo test`, `proptest`, `core/tests/*.rs`) or `extension/test/run-qa.mjs` (`npm test`) and run on all 3 OSes in CI. |
| **`[AI-E2E-IDE]`** | **~45%** | **Mandatory for 100% of user-visible behaviors:** any contributed command (`17/17`), configuration setting (`12/12`), Webview `[data-action]` (`25/25` across Sidebar & Activity Explorer), `State × Multi-Surface Parity` (`Hero`, `Standby`, `Activity`, `Explorer`, `StatusBar`, `Hover`, `QuickPick`), **closed-loop error-to-recovery flows**, Argon2id `v3` / legacy `v2` backup/restore commands, or multi-window / concurrent-thread / Cross-App (`VS Code <-> Antigravity IDE`) / `AG App` / `agy` CLI `Shared Server` hot-reconnect. | Implement via `ag-switcher-e2e-testing` in `extension/e2e/specs/*.e2e.ts` inside `AG_SWITCHER_SANDBOX_ROOT` + Hidden Desktop (`scripts/run-e2e-hidden.mjs`) and execute on `windows-latest`, `ubuntu-latest`, and `macos-15` CI. *(Mocked-`vscode` UTs NEVER substitute for `[AI-E2E-IDE]` on user-facing surfaces!)* |
| **`[AI-E2E-LIVE]`** | **~3%** | The scenario verifies live wire compatibility against real production `oauth2.googleapis.com` and `cloudcode-pa.googleapis.com` endpoints (real token refresh, real CloudCode quota schema, live rotation & 3-thread Auto-Switch) to catch unannounced upstream Google API drift. | Implement in `extension/e2e/specs/06-live-google-free-accounts.e2e.ts` (`e2eLiveGoogle` fixture) gated on `.env.e2e.local` / scheduled CI `AG_E2E_REFRESH_TOKEN_1..3` secrets. |
| **`[HUMAN-MANUAL]`** | **<= 2%** | The scenario hits an **irreducible physical boundary** outside headless/sandboxed automation: (1) human clicking Google's live browser consent/2FA/captcha challenge page; (2) proprietary standalone `Antigravity Desktop (AG App)` live LLM stream hot-switch; (3) physical OS GUI prompts (macOS Keychain ACL modal, KDE Wallet, real Windows + WSL2 Ubuntu distro). | Never fake a pass. Pair concise 30-second operator steps with `node scripts/qa-manual-doctor.mjs --before` and `--after` to automatically audit its 5 on-disk/hub/keyring/process invariants (`[INV-01..05]`). |

---

## 2. Standard Test-Case Output Table Schema

Present generated test suites in this exact scannable format (grouping `[AI-E2E-IDE]`, `[AI-UNIT-PROPTEST]`, and `[AI-E2E-LIVE]` first, followed by the compact `[HUMAN-MANUAL]` smoke checklist):

| ID | Category / Tour | Scenario & Preconditions | Expected Invariant / Closed-Loop Oracle | Target OS | Tier | Automation Target / Verification Command |
| :--- | :--- | :--- | :--- | :---: | :---: | :--- |
| `TC-VLT-001` | Corrupt & Sabotage (T2.2) | Decrypt `profile_A` `agsv3:` token under `profile_B` AAD | Returns `Err`, zero plaintext leak | Win, Linux, macOS | `[AI-UNIT-PROPTEST]` | `core/tests/proptest_invariants.rs` (`cargo test`) |
| `TC-REC-002` | Closed-Loop Recovery (T8.1/T8.2) | Upstream error state rendered across active & standby surfaces -> user clicks recovery CTA -> upstream resolves -> `refreshAll` | All surfaces render cause-specific copy; CTA triggers exact recovery side-effect; post-refresh clears error with `0` loops | Win, Linux, macOS | `[AI-E2E-IDE]` | `extension/e2e/specs/*.e2e.ts` (`npm run test:e2e`) |
| `TC-SWT-003` | Multi-Window Concurrency (T3.2) | 2 project windows stream active cascades simultaneously -> Auto-Switch triggers | Each Gen-2 hub's `bootProtoRunningIds` holds strictly its own window's cascades; `0` window closes | Win, Linux, macOS | `[AI-E2E-IDE]` | `extension/e2e/specs/07-multi-window-and-concurrent-threads.e2e.ts` |
| `TC-LIV-004` | Live Upstream Watchdog | Real Free Google test accounts refresh token, fetch live CloudCode quota, and Auto-Switch with 3 active threads | Live Google OAuth + CloudCode 200 OK; active cascades resume cleanly | Win, Linux, macOS | `[AI-E2E-LIVE]` | `extension/e2e/specs/06-live-google-free-accounts.e2e.ts` |
| `TC-MAN-001` | Physical App Smoke | Run standalone `Antigravity Desktop` + WSL2 Ubuntu -> trigger switch | Desktop recycles child `language_server` without closing `Antigravity.exe`; WSL `~/.gemini/*` matches active profile | Win, Linux, macOS | `[HUMAN-MANUAL]` | `node scripts/qa-manual-doctor.mjs` before & after |

---

## 3. Cross-OS Quality Matrix (Windows · Linux · macOS)

When auditing release readiness across all 3 operating systems, ensure every OS-divergent surface has automated coverage:

| Subsystem | Windows (`win32-x64`, `win32-arm64`) | Linux (`linux-x64`, `linux-arm64`) | macOS (`darwin-arm64`, `darwin-x64`) |
| :--- | :--- | :--- | :--- |
| **OS Keyring (`keyring_store.rs`)** | Win32 `CredReadW` / `CredWriteW` (`gemini:antigravity-unified` & `gemini:antigravity`) + sandbox `.wire` contract | `secret-tool` (`libsecret` via `stdin`) + automatic `0600` `~/.gemini/*` headless fallback | `security-framework` (`ScopedNoKeychainUi` + `apple-tool:` preflight) + `/usr/bin/security -i` `stdin` (`go-keyring-base64:` bounded `<= 3750B/3900B` `fgets` limit) + locked-keychain `~/.gemini/*` fallback |
| **Clipboard (`clipboard.rs`)** | Win32 / `clip.exe` `stdin` pipe (`CREATE_NO_WINDOW`) | `wl-copy` (Wayland) -> `xclip` / `xsel` (X11) `stdin` fallback; clean redacted error if headless | `pbcopy` via `stdin` (zero `argv` exposure) |
| **Process & E2E Isolation** | `.exe` PID tree, `bInheritHandles = FALSE`, Win32 `CreateDesktopW` zero-focus-steal E2E | `/proc/<pid>/cmdline` tree, `process_group(0)`, `xvfb-run -a` virtual display E2E | `.app/Contents/MacOS/` Helper PID tree, `app.dock.hide()` background E2E |
| **Filesystem & Packaging** | NTFS locks (`EBUSY`/`EPERM` retry), CRLF `\r\n`, spaces & Unicode in `%APPDATA%`, `.exe` suffix | ext4 case-sensitive paths, `0600` secret files, `0755` binary bit, Ubuntu 24.04 AppArmor flags | APFS paths, `0600` secret files, `0755` binary bit across `arm64` + `x86_64` |
| **WSL2 Bridge (`wsl_bridge.rs`)** | Async `wsl.exe` `/proc` CLI guard (ignoring `--hub`) + single-pass `stdin` `WslSyncBundle` | N/A (`#[cfg(target_os = "windows")]` gated / no-op on Linux) | N/A (no-op on macOS) |
