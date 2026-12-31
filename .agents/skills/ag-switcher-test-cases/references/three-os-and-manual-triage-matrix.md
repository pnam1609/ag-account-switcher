# 3-Tier Automation vs. Manual Triage Rubric & 3-OS Coverage Matrix

Every test case produced by `ag-switcher-test-cases` MUST be classified into an explicit execution tier so AI automates `90%+` of verification and minimizes human manual effort to irreducible physical checks.

---

## 1. Deterministic 3-Tier Classification Rubric

| Execution Tag | Target Share | Assign This Tag When... | Required AI Action |
| :--- | :---: | :--- | :--- |
| **`[AI-AUTO]`** | **~75%** | The scenario tests deterministic logic, state machines, cryptography, `.vault.lock`, SQLite `state.vscdb`, `prost` Protobuf encoding, secret redaction, failover policy, loopback HTTP mocks (`telemetry`, `auth`, `hub_rpc`), `ag-switcher-core --json` CLI contracts, pure TS services, or Webview DOM/CSS/A11y in Headless Chromium CDP. | Implement directly as automated tests (`cargo test`, `proptest`, `core/tests/*.rs`, or `extension/test/run-qa.mjs`) using `ag-switcher-unit-testing` and run across `windows-latest`, `ubuntu-latest`, and `macos-15` CI. |
| **`[AI-SANDBOX]`** | **~18%** | The scenario crosses real process/OS boundaries that CAN be isolated in a local or CI sandbox: Node `CoreClient` spawning the real `ag-switcher-core` binary against `AG_SWITCHER_VAULT_DIR`, multi-window mock `hub_<port>.json` + `.pb`/`.db` + `.reconnect-peers.json` coordination, Linux `dbus-run-session` + `gnome-keyring-daemon` vs headless `0600` fallback, or macOS ephemeral Keychain (`security create-keychain`). | Build/run a self-cleaning temp sandbox harness (`os.tmpdir()` / `tempfile::tempdir()`) in local verification or GitHub Actions CI without touching the developer's live `~/.antigravity-switcher/`. |
| **`[HUMAN-MANUAL]`** | **~7%** | The scenario requires an **irreducible external dependency** that mocks cannot 100% prove: (1) real Google OAuth browser login + consent screen against production Google servers; (2) proprietary live `Antigravity IDE` or `Antigravity Desktop (AG App)` binary continuing an active streaming LLM chat turn (`/c/<id>`) after hot-reconnect; (3) physical OS GUI prompts (macOS Keychain ACL dialog, KDE Wallet, Wayland desktop clipboard, real Windows + WSL2 Ubuntu distro). | Never fake a pass. Output concise step-by-step operator instructions paired with `node scripts/qa-manual-doctor.mjs --before` and `--after` so the script automatically audits 12 on-disk/keyring/process invariants around the user's 30-second UI action. |

---

## 2. Standard Test-Case Output Table Schema

Present generated test suites in this exact scannable format (grouping `[AI-AUTO]` & `[AI-SANDBOX]` first, followed by the compact `[HUMAN-MANUAL]` smoke checklist):

| ID | Category / Tour | Scenario & Preconditions | Expected Invariant / Oracle | Target OS | Tier | Automation Target / Verification Command |
| :--- | :--- | :--- | :--- | :---: | :---: | :--- |
| `TC-VLT-001` | Corrupt & Sabotage (T2.2) | Decrypt `profile_A` `agsv3:` token under `profile_B` AAD | Returns `Err`, zero plaintext leak | Win, Linux, macOS | `[AI-AUTO]` | `core/tests/proptest_invariants.rs` (`cargo test`) |
| `TC-TLM-002` | Interrupt & Fault (T1.3) | Batch `quota` where acc1=`401`, acc2=`429`, acc3=`200` | acc1 marked `validation_blocked`, acc3 updated, exit `ok: true` | Win, Linux, macOS | `[AI-AUTO]` | `core/tests/telemetry_and_policy.rs` (`cargo test`) |
| `TC-IPC-003` | Real Sidecar E2E | `CoreClient.addAccountByToken` + `list` + `remove` on temp vault | Secret piped via `stdin`, `AccountView` contains `0` tokens, tombstone blocks `capture --auto` | Win, Linux, macOS | `[AI-SANDBOX]` | `extension/test/run-qa.mjs` (`npm test`) |
| `TC-KEY-004` | Hostile OS (T5.2) | Linux switch with `DBUS_SESSION_BUS_ADDRESS` unset & no `secret-tool` | `~/.gemini/*` written atomically with mode `0600` & cross-slot nulled | Linux | `[AI-SANDBOX]` | `.github/workflows/ci.yml` (`ubuntu-latest` headless step) |
| `TC-MAN-001` | Live App Smoke | Stream a 30s task in live `Antigravity IDE` -> click Switch to Standby Account B | Editor & terminal stay open; chat reconnects in `1–2s` and continues turn on Account B | Win, Linux, macOS | `[HUMAN-MANUAL]` | Run `node scripts/qa-manual-doctor.mjs` before & after click |

---

## 3. Cross-OS Quality Matrix (Windows · Linux · macOS)

When auditing release readiness across all 3 operating systems, ensure every OS-divergent surface has coverage:

| Subsystem | Windows (`win32-x64`, `win32-arm64`) | Linux (`linux-x64`, `linux-arm64`) | macOS (`darwin-arm64`, `darwin-x64`) |
| :--- | :--- | :--- | :--- |
| **OS Keyring (`keyring_store.rs`)** | Win32 `CredReadW` / `CredWriteW` (`gemini:antigravity-unified` & `gemini:antigravity`) | `secret-tool` (`libsecret` via `stdin`) + automatic `0600` `~/.gemini/*` headless fallback | `security-framework` Keychain + `go-keyring-base64:` prefix encode/decode |
| **Clipboard (`clipboard.rs`)** | Win32 / `clip.exe` `stdin` pipe (`CREATE_NO_WINDOW`) | `wl-copy` (Wayland) -> `xclip` / `xsel` (X11) `stdin` fallback; clean error if headless | `pbcopy` via `stdin` (zero `argv` exposure) |
| **Process Tree (`runtime_probe.rs`)** | `.exe` parent-child tree, `WaitForSingleObject`, detached `CreateProcessW` (`bInheritHandles = FALSE`) | `/proc/<pid>/cmdline` & parent PID chain, `Stdio::null()` + `process_group(0)` | `.app/Contents/MacOS/` Electron & Helper PID tree, POSIX signal handling |
| **Filesystem & Binary Packaging** | NTFS case-insensitive, mandatory file locks (`EBUSY`), CRLF `\r\n`, spaces & Unicode in `%APPDATA%`, `.exe` suffix | ext4 case-sensitive imports, `0600` secret files, `0755` binary bit, Ubuntu 24.04 AppArmor flags | APFS default case-insensitive, `0600` secret files, `0755` binary bit across `arm64` + `x86_64` |
| **WSL2 Bridge (`wsl_bridge.rs`)** | Async `wsl.exe` `/proc` CLI guard (ignoring `--hub`) + single-pass `stdin` `WslSyncBundle` | N/A (`#[cfg(target_os = "windows")]` gated / no-op on Linux) | N/A (no-op on macOS) |
