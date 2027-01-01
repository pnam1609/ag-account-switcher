# Testing Architecture, Pre-Push Gate & 3-OS QA Guide

This guide defines the multi-layer verification pyramid, local pre-push enforcement, modular feature test-case suites, and pre-release manual smoke process protecting **AG Account Switcher** across **Windows**, **Linux**, and **macOS**.

---

## 1. Six-Layer Verification Pyramid (98%+ Automated · <= 2% Doctor-Assisted Manual)

```mermaid
flowchart TD
    L1["Layer 1 — Rust Deep Unit Tests & Property-Based Fuzzing (proptest)\n73+ deterministic tests + configurable PROPTEST_CASES randomized fuzz cases across core/src/** & core/tests/*.rs"]
    L2["Layer 2 — Sidecar Binary CLI Contract & Hermetic Sandbox Isolation\ncore/tests/{cli_contract,telemetry_and_policy,vscdb_and_keyring_targets,domain_spec_codec_and_targets}.rs"]
    L3["Layer 3 — Extension Host, All 14 Commands & Real CoreClient <-> Sidecar IPC E2E\nextension/test/run-qa.mjs (Suite A — isolated Unicode temp vaults)"]
    L4["Layer 4 — Real Headless Chromium CDP Dirty Stress Matrix\nextension/test/run-qa.mjs (Suite B — 240px..960px · 4 VS Code Themes · 30+ Dupes · XSS)"]
    L5["Layer 5 — Hermetic Real-VS-Code Electron Playwright E2E & Optional Live Google Free-Account E2E\nextension/e2e/specs/01..06-*.e2e.ts (_electron.launch + AG_SWITCHER_SANDBOX_ROOT + FakeAgyHub Case 1/2)"]
    L6["Layer 6 — 3-OS GitHub Actions CI Evidence + Pre-Release Manual Smoke Doctor\n.github/workflows/{ci,e2e-live-google}.yml (Win · Ubuntu Xvfb · macOS-15) + qa-manual-doctor.mjs"]

    L1 --> L2 --> L3 --> L4 --> L5 --> L6
```

| Layer | Command | Verification Scope |
| :--- | :--- | :--- |
| **Unified Pre-Push Gate** | `node scripts/verify-pre-push.mjs [--full]` | Blocks accidental direct pushes to `main`/`develop`, runs Rust `fmt` + `clippy -D warnings` + `cargo test`, stages `ag-switcher-core`, and runs Extension `typecheck` + production `esbuild` + `npm test`. |
| **Rust Core, `proptest` & CLI** | `cd core && cargo test` | `agsv3:` HKDF-AEAD AAD tampering, secret redaction fuzzing, `prost` consumer-ToS guards, IEEE-754 `NaN`/`Inf` safety, CloudCode `200/403/503` fallback mocks, offline SQLite `SQLITE_BUSY` & `.vscdb.backup`, `Case 1`/`Case 2` Per-Window Adaptive Switch, staggered `cascade_resume`, and real `ag-switcher-core --json` CLI / PKCE loopback contracts. |
| **Extension Host & Chromium CDP** | `cd extension && npm test` | **Suite A:** Pure services, `ConfigStore` `CON-005` clamping, `Logger` redaction, all `14` commands, `extension.ts` `activate`/`deactivate` zero-leak lifecycle, `lsClient`/`litellmPricing`/`activityService`, real `CoreClient` IPC E2E, and static manifest/workflow/skill/doc-link audits.<br>**Suite B:** Headless Chromium CDP across `240px..960px`, 4 VS Code themes, 30+ duplicate accounts, 150-char strings, XSS payloads, and 10× snapshot re-renders. |
| **Real-VS-Code Playwright E2E** | `cd extension && npm run test:e2e` | Launches real VS Code Electron (`_electron.launch`, off-screen locally via `--window-position=-32000,-32000`) isolated strictly inside `AG_SWITCHER_SANDBOX_ROOT`: drives real Workbench DOM (`.statusbar-item`, `.quick-input-widget`, `.notification-list-item`, `.monaco-dialog-box`, `.settings-editor`) + nested `vscode-webview://` `<iframe>`s + `FakeAgyHub` (`Case 2` idle `GetAuthStatus` vs `Case 1` active cascade `agyhub_summaries_proto.pb` `RUNNING` preservation & `antigravity.reconnect`) + optional Live Free-Google-Account rotation (`06-live-google-free-accounts.e2e.ts`). |
| **3-OS GitHub Actions CI & Evidence** | [`.github/workflows/ci.yml`](../../.github/workflows/ci.yml) | Runs full Rust, Extension QA, and Real-VS-Code Playwright E2E across `windows-latest`, `ubuntu-latest` (`xvfb-run -a` + headless no-D-Bus `0600`), and `macos-15` (ephemeral Keychain + Mach-O Suite A + Electron E2E), publishing `$GITHUB_STEP_SUMMARY` Markdown tables and `e2e-evidence-*` screenshot/trace artifacts on every code PR. |
| **Manual Smoke Doctor (`<= 2%`)** | `node scripts/qa-manual-doctor.mjs [--before\|--after]` | Read-only pre/post invariant verifier around physical release boundaries (interactive Google browser consent with anti-bot protection and proprietary live `Antigravity IDE` / `Antigravity Desktop` binaries). |

---

## 2. Local Pre-Push Gate & AI Testing Skills

### 2.1 Zero-Dependency Pre-Push Hook (`SUP-001` Safe)
We use native Git `core.hooksPath` ([`.githooks/pre-push`](../../.githooks/pre-push)) instead of third-party npm lifecycle hooks (`husky`) so `extension/package.json` contains zero auto-executing `prepare` / `postinstall` scripts:

```bash
# Enable once per local clone:
node scripts/setup-hooks.mjs

# Run full verification manually anytime:
node scripts/verify-pre-push.mjs --full
```

### 2.2 AI QA, Unit-Testing & Playwright E2E Skills (`.agents/skills/`)
- **Test-Case & Ad-Hoc Architect:** `.agents/skills/ag-switcher-test-cases/SKILL.md` (SFDPOT + Boundary Value Analysis + 7 Ad-hoc Chaos Tours incl. Hybrid Seam & Entry-Point Parity + 3-Tier Triage).
- **Post-Code Deep UT & Safe Migration:** `.agents/skills/ag-switcher-unit-testing/SKILL.md` (100% diff-branch coverage + Full-Loop Trigger -> Sidecar seam tests + `proptest` + `RED -> GREEN` anti-tautology proof).
- **Real-VS-Code Sandbox Playwright E2E:** `.agents/skills/ag-switcher-e2e-testing/SKILL.md` (6 modular feature E2E suites `01..06-*.e2e.ts`, `AG_SWITCHER_SANDBOX_ROOT` isolation, `FakeAgyHub` `Case 1`/`Case 2`, and `.env.e2e.local` Live Free-Account E2E).
- **PR UT & Playwright E2E Adequacy Gate:** `.agents/skills/ag-switcher-pr-review/SKILL.md` (Knowledge Rules `TST-001..007` & `CHK-018`).

---

## 3. Modular Feature Test-Case Suites

Detailed preconditions, ad-hoc chaos triggers, cross-OS oracles, and automated test function mappings are organized into **6 domain suites** (keeping Git specs clean and conflict-free across parallel feature branches):

| Suite File | ID Prefix | Covered Subsystem & Chaos Tours |
| :--- | :---: | :--- |
| [01-vault-crypto-and-backup.md](./qa-suites/01-vault-crypto-and-backup.md) | `TC-VLT-*` | `agsv3:` HKDF-AEAD AAD tampering, corrupt `index.json` recovery, path-traversal guards, `200`-tombstone FIFO cap, legacy v1 migration, Unicode backup roundtrips |
| [02-adaptive-switch-desktop-wsl.md](./qa-suites/02-adaptive-switch-desktop-wsl.md) | `TC-SWT-*` | `Case 2` idle `GetAuthStatus` (`0` kills), `Case 1` active cascade hot-reconnect & staggered `.pb`/SQLite clobber guards, multi-window isolation, non-closing `AG App`, fail-closed WSL2 bridge |
| [03-sqlite-vscdb-and-os-keyring.md](./qa-suites/03-sqlite-vscdb-and-os-keyring.md) | `TC-SQL-*`, `TC-KEY-*` | Offline-only `state.vscdb` + `.vscdb.backup`, `SQLITE_BUSY` lock safety, consumer-domain GCP ToS guard, corrupt/legacy Protobuf fallbacks, Win/Linux(`0600`)/macOS(`go-keyring-base64:`) slot isolation |
| [04-oauth-telemetry-and-policy.md](./qa-suites/04-oauth-telemetry-and-policy.md) | `TC-TLM-*`, `TC-POL-*`, `TC-SEC-*`, `TC-OAU-*` | CloudCode `200/403/503` partial-outage batch & model fallback, failover hysteresis & `0%` 7d reserve guard, IEEE-754 `NaN` bitspace fuzzing, end-to-end secret redaction, PKCE loopback CSRF |
| [05-extension-host-and-commands.md](./qa-suites/05-extension-host-and-commands.md) | `TC-EXT-*` | `activate()`/`deactivate()` post-`await` zero-leak lifecycle, `ConfigStore` `CON-005` `NaN`/bounds clamping, all `14` VS Code commands & modal prompts, `lsClient` & `litellmPricing` resilience |
| [06-webview-2tab-and-themes.md](./qa-suites/06-webview-2tab-and-themes.md) | `TC-UIX-*` | `240px..960px` responsive reflow, all 4 VS Code themes (`Dark`/`Light`/`HC Dark`/`HC Light`), HC `:focus-visible` precedence, `30+` duplicate accounts, `150`-char ellipsis, XSS, `vscode.getState()` |

---

## 4. Pre-Release Manual Smoke Runbook (`~7%` `[HUMAN-MANUAL]`) & GitHub Release Issue Template

Dynamic release sign-off tracking belongs in a **GitHub Release Tracking Issue / PR Description** (never as mutable progress commits inside `docs/`). Copy the checklist below when cutting a new release (`vX.Y.Z`):

```markdown
### Release QA Sign-Off — vX.Y.Z
- [ ] Local full gate green: `node scripts/verify-pre-push.mjs --full`
- [ ] GitHub Actions CI green on `windows-latest`, `ubuntu-latest` (headless `0600`), and `macos-15` (ephemeral Keychain + Mach-O Suite A)
- [ ] Baseline captured: `node scripts/qa-manual-doctor.mjs --before`
- [ ] `TC-MAN-001` (Live Google OAuth Browser Consent): Unified 2.40+ & Standard sign-in populate tier pill + Gemini/Claude 5h/7d bars with zero lingering `ag-switcher-core` processes
- [ ] `TC-MAN-002` (Live Antigravity IDE Multi-Window Switch): Idle window (`Case 2`) adopts account silently; active streaming AI window (`Case 1`) reconnects in 1-2s inside `/c/<id>` and continues turn without closing editor or terminals
- [ ] `TC-MAN-003` (Live Antigravity Desktop `AG App`): Stopped `AG App` stays closed (`credentials_only`); running `AG App` hot-switches child `language_server` without closing window
- [ ] `TC-MAN-004` (Windows + WSL2 Interop, if on Windows): Auto-Switch fails closed while standalone `agy` runs in WSL; manual switch updates WSL `~/.gemini/*` with `0600` permissions
- [ ] Post-switch invariant audit green: `node scripts/qa-manual-doctor.mjs --after` (`5 passed, 0 failed`)
```
