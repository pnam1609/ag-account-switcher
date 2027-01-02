# Dev Leader Code Review & Systematic Debugging Runbook

Distilled from `getsentry/skills/{code-review,find-bugs,security-review}`, `microsoft/vscode/.github/skills/{code-review,memory-leak-audit}`, and `obra/superpowers/{systematic-debugging,requesting-code-review}`.

---

## 1. Dev Leader 5-Phase Adversarial Code Review

Perform reviews **read-only** on the checkout (never mutate `HEAD` or working tree during review).

### Phase 1 — Complete Scope, Transitive Seam Closure & 5-Shard Partition
1. **Audit Before Locking In Tests:** Perform the clean-room code audit **before** authoring or locking in new E2E/UT assertions so tests never codify subtle production bugs.
2. **Scoped Diff Mode (`Diff + Transitive Seam Closure`):** Inspect the full diff (`git diff <base>..HEAD`) and read **100% of every modified file** (never hunk-only). Then read the **Transitive Seam Closure** of every modified state field, error producer/consumer, controller policy, external browser/wire boundary, or UI state (`M1–M5` below). Flag unrelated cleanups, speculative refactors, or parent-repo (`../`) leakage for removal.
3. **Full-Codebase / Post-Merge / Release Mode (`5 Bounded Shards`, Zero Attention Truncation):** Never assign the entire codebase (`56+` files / `~28k` LOC) to a single monolithic pass. Spawn **5 parallel clean-room read-only subagents** (one per shard below, `100%` file ownership, zero unowned production files). Each subagent MUST read **every line** of every file in its shard plus its listed cross-seam contract files, evaluate Phase 2–3 + `M1–M5`, and return findings sorted by `file:line`:

| Shard | Primary Owned Files (`100%` Read Mandatory) | Cross-Seam Contract Read (Read-Only Seam Check) | Primary Domain Focus |
| :--- | :--- | :--- | :--- |
| **Shard 1 — Rust Vault, Auth, Telemetry & Wire** | `core/src/{lib.rs, main.rs, protocol.rs, sandbox.rs}`, `core/src/{domain,spec,auth,telemetry}/mod.rs`, `core/src/vault/{mod.rs, cipher.rs}`, `core/src/utils/{mod.rs, redact.rs, clipboard.rs}` | `extension/src/core/types.ts` *(DTO parity)* | `agsv3:` HKDF+AES-GCM AAD, `.vault.lock` & tombstones, PKCE `127.0.0.1` + `stdin` secrets, CloudCode/OAuth telemetry & coupled state-tuples (`M1`), `Holder->Sink` redaction (`M2`), `AG_SWITCHER_SANDBOX_ROOT`. |
| **Shard 2 — Rust Switcher, Resume, Policy & Activity** | `core/src/switcher/*.rs` (`mod.rs`, `hub_rpc.rs`, `cascade_resume.rs`, `cli_server.rs`), `core/src/{policy,codec,activity}/mod.rs` | `core/src/{domain/mod.rs, protocol.rs}` | Per-window `Case 1` active-hub kill + staggered `RUNNING` proto/SQLite resume vs `Case 2` idle `GetAuthStatus` (zero `GetAuthStatus` on active hubs; zero window closes), Desktop exit-code `42` & CLI Shared Server auto-resume, fallback policy math, protobuf/UTF-8 bounds. |
| **Shard 3 — Rust Client Targets, Keyring, SQLite & WSL** | `core/src/targets/*.rs` (`mod.rs`, `runtime_probe.rs`, `keyring_store.rs`, `vscdb_store.rs`, `wsl_bridge.rs`) | `core/src/switcher/hub_rpc.rs` *(host PID & Desktop handoff)* | Stopped clients `credentials_only` (never auto-launch; zero Desktop double-kill), `Unified` (`"token": null` for Standard-only) + `Standard` Keyring & `*-unified-session`, offline-only `state.vscdb` (`busy_timeout` + `.vscdb.backup` + `IMMEDIATE` tx), `spawn_blocking` fail-closed WSL `/proc` probe. |
| **Shard 4 — Extension Host, IPC, Controllers & Services** | `extension/src/{extension.ts, constants.ts}`, `extension/src/commands/*.ts`, `extension/src/core/*.ts`, `extension/src/controllers/*.ts`, `extension/src/services/*.ts`, `extension/src/shared/*.ts`, `extension/src/utils/*.ts` | `core/src/{protocol.rs, main.rs, auth/mod.rs, telemetry/mod.rs}` *(exact producer error literals & DTOs)* | Lazy activation & `Disposable` hygiene, `execFile`/`spawn` + `stdin` IPC, `Producer<->Consumer` error classification (`M2`), `ON/OFF` branches + `inFlight`/`pending` re-evaluation + `60s` cooldown + `ExternalSyncWatcher` suppression & atomic temp-seq symmetry (`M3`), sandbox offline safety. |
| **Shard 5 — Native UI Surfaces, 2-Tab Webview & CSS** | `extension/src/ui/*.ts`, `extension/src/webview/**/*.ts`, `extension/media/*.css` | `extension/src/{services/accountCardBuilder.ts, shared/helpers.ts, core/types.ts}` | 2-Tab `240px–360px` zero horizontal scroll, CSP `nonce` (zero inline `style=` / XSS), 4-Theme `--vscode-*` parity (HC `contrastBorder` & `:focus-visible`), `<= 3–4` + `+N` caps, `150+` char ellipsis, A11y, and 5-Surface (`Hero`, `Standby`, `StatusBar`, `Hover SVG`, `QuickPick`) copy + `.is-*` CSS modifier parity (`M4`). |

4. **Convergence Rule:** After fixing findings, re-run fresh clean-room subagents on the touched shard(s) + cross-seam sibling shard(s) until a pass returns **`0` `Critical` and `0` `Important` (`High`/`Medium`)** findings. Remember: **the spec is a vision document** — judge silent edge cases by what a reasonable user expects.

### Phase 2 — Attack Surface & Invariant Mapping
Trace every boundary touched by the diff:
- **Extension Host inputs:** VS Code settings, `QuickPick`/`InputBox` values, file open/save paths, `postMessage` payloads, OAuth callback URLs.
- **IPC boundary (`coreClient.ts` <-> `protocol.rs`):** `execFile` args (zero shell interpolation), timeout/buffer caps, strict `ResponseEnvelope<T>` parsing, zero raw secrets in DTO/stdout/OutputChannel.
- **Rust Core boundaries (`core/`):** Offline-only SQLite `state.vscdb` (`busy_timeout` + `.vscdb.backup`), OS Keyring FFI, AES-256-GCM vault atomicity, `sysinfo` process termination (only verified child `agy --hub` / `language_server` daemons; never close IDE or standalone Desktop windows or auto-launch stopped apps), WSL path handling.
- **Lifecycle & Memory:** `context.subscriptions`, `EventEmitter.dispose()`, `MutableDisposable` in repeated handlers, `setInterval`/`setTimeout` cleanup, `onDidDispose` cleanup.

### Phase 3 — High-Confidence Security & Bug Checklist
Report ONLY **HIGH-CONFIDENCE** issues traced through actual data flow (skip theoretical noise and stylistic nitpicks):
- [ ] **Command / SQL / HTML / Markdown Injection:** `exec()` shell calls, unparameterized SQL, unescaped Webview `innerHTML`, `MarkdownString.isTrusted = true` with dynamic strings.
- [ ] **Webview CSP & Isolation:** missing per-render `nonce`, `unsafe-inline`, broad `localResourceRoots`, leaked `acquireVsCodeApi()` on `window`, unvalidated `postMessage`.
- [ ] **Secrets Disclosure:** raw tokens in `protocol.rs`, `.reconnect-peers.json`, error strings, `OutputChannel`, `globalState`, or tooltips.
- [ ] **Concurrency & Race Conditions:** concurrent `switch` clicks, overlapping quota polls, exit write-back race on `state.vscdb`, stale async refresh overwriting newer switch state.
- [ ] **Resource Leaks:** undisposed emitters, listeners pushed in repeated commands, dangling intervals, `retainContextWhenHidden: true` without justification.
- [ ] **Macro-UX & Theme Regressions:** horizontal tablist scroll at `240px`, hardcoded hex colors, broken Light/HC themes, unbounded badge `.map()`, notification spam.

### Phase 3.5 — Mandatory Mechanical Structural Invariants (`M1`–`M5`)
Evaluate all 5 mechanical matrices explicitly (these eliminate single-pass blind spots, external-seam blind spots, and run-to-run reviewer drift):
- [ ] **`M1` — Coupled State-Tuple Completeness & Metadata Preservation:** For every struct/entity with coupled state fields (e.g., degraded/block flags + action URLs + nested snapshot error flags, active-account pointers, or cached telemetry), trace **all** mutators (refresh `200`/`403`/`503`, OAuth upsert, archive import/merge, duplicate merge, reset/remove). Verify: (1) recovery/upsert/merge paths clear **every** coupled degraded field across both top-level and nested structs (leaving zero sticky error flags behind); and (2) error/degraded transitions preserve previously known durable metadata (such as subscription tier or timestamps) when upstream discovery fails.
- [ ] **`M2` — Cross-Boundary Producer <-> Consumer Contract & `Holder -> Sink` Redaction:** Open producer and consumer sites side-by-side across module/language boundaries (`Rust <-> JSON stdout <-> TypeScript`). Verify: (1) string classifiers, error matchers, and DTO readers match **every** exact `format!` / `#[error]` / HTTP status literal emitted upstream; and (2) every error/reason/diagnostic string in `Ok` and `Err` arms (including per-item report errors and persisted snapshot reasons) passes through secret redaction **before** persistence, serialization, or logging.
- [ ] **`M3` — Exhaustive Branch, In-Flight Re-Evaluation & Wrapper Symmetry:** (1) Check **both** `if` and `else` / all `match` arms (e.g., feature toggle `ON` vs `OFF`, low-quota vs unhealthy/blocked reason) so user notifications and state transitions never assume a single default cause; (2) check async `inFlight` guards so state/config changes arriving mid-flight queue a `pending` re-run and re-read fresh config post-`await` instead of silently dropping; (3) check call-site wrapper symmetry across all vault/file mutators (`ExternalSyncWatcher` suppression/pause, advisory locks, and atomic temp-file naming with `pid + timestamp + monotonic sequence counter`).
- [ ] **`M4` — Cross-Surface State × Presentation, CSS-Selector & Domain-Copy Parity:** Cross-check every finite entity state (healthy, low-quota, expired/forbidden, verification-required, suspended, empty, loading, error) across **all** surfaces rendering it (`Hero`/Active vs `Standby`/Non-Active cards, Sidebar vs Explorer, Status Bar, Hover SVG, QuickPick, Notifications) **plus** its CSS state selectors (`.is-*` modifiers, status indicator dots, HC borders, `:focus-visible`). Flag any surface that retains a healthy visual indicator, drops a modifier class, shows contradictory copy/CTA, or misuses the domain term **`"active"` / `"is now active"`** for a **Standby** account (`active_on.length === 0`) that merely became verified/unlocked on Google.
- [ ] **`M5` — Out-of-Band Browser Return, Passive-Poll Deadlock & External-Boundary Fidelity:** (1) **Focus-Return Convergence:** Whenever a state excluded from passive background polling (`should_poll_standby_in_passive == false`: `validation_blocked`, `banned`, `quota.is_forbidden`) triggers an external browser launch (`openExternalUrl` for `Verify`, `Appeal`, or OAuth), verify the controller tracks pending out-of-band verification and auto-rechecks on IDE window focus return (`vscode.window.onDidChangeWindowState` `focused: true`, with bounded cooldown/expiry) instead of relying solely on an auto-collapsing notification toast button (`Refresh Status`); (2) **Query-Preserving `vscode.Uri` & Zero-Bypass Sandbox Shims:** Never pass complex percent-encoded nested query URLs (`continue=https%3A%2F%2F...`, `plt=...`, `&logs=%0A...`) through naked `vscode.Uri.parse(rawUrl)` into `vscode.env.openExternal` (which decodes `%3D`/`%26`/`%2B`/`%2F` and corrupts nested redirect/challenge parameters), and require every `if (sandbox)` shim (`openExternalUrl`, `sandbox.rs` endpoint resolvers) to execute the **identical production URI serializer and multi-endpoint fallback structure BEFORE recording/intercepting**; (3) **Upstream CloudCode Multi-Endpoint & `loadCodeAssist` Symmetry:** Forbid Googler-only `.sandbox.googleapis.com` URLs in consumer endpoint lists, ensure non-`VALIDATION_REQUIRED` / non-`TOS_VIOLATION` `403` or `5xx`/network errors on non-final fallback endpoints try remaining production endpoints before failing as terminal `Forbidden`, and verify `v1internal:loadCodeAssist` checks `403 VALIDATION_REQUIRED` + `ineligibleTiers[].reasonCode` (`VALIDATION_REQUIRED` / `validationUrl`) symmetrically with `retrieveUserQuotaSummary`.

### Phase 4 — Evidence & Coverage Verification
- Confirm tests actually exercise the real changed entry points (not mocked-away tautologies) and cover Dirty Stress Fixtures.
- Verify fresh build/test output exists for the exact commit under review.

### Phase 5 — Structured Review Report Format

```markdown
### Reviewed Files & Audit Coverage
- Files fully read: [list]
- Verification commands run: [exact commands + exit codes]

### Strengths
- [Specific file:line acknowledgments]

### Findings
#### Critical (Merge Blocker)
- `file:line` — **Problem** | **Trigger** | **Impact** | **Concrete Fix**

#### Important (Should Fix Before Merge)
- `file:line` — **Problem** | **Trigger** | **Impact** | **Concrete Fix**

#### Minor (Optional / Follow-up)
- `file:line` — ...

### Declined to Judge / Unverified Gaps
- [Item deferred as out-of-scope or blocked (`needs: human` / `needs: infrastructure`) with reason]

### Verdict
- **Ready to merge?** `Yes` | `No` | `With fixes`
- **Reasoning:** [1–2 sentences]
```

---

## 2. Systematic Debugging Runbook (4 Phases — Zero Guessing)

**Iron Law:** NO fixes without completing Phase 1 Root Cause Investigation.

1. **Phase 1 — Root Cause Investigation:**
   - Read complete error messages, `stderr` from `ag-switcher-core`, and `AG Account Switcher` OutputChannel logs.
   - Reproduce consistently; check `git diff` for recent regressions.
   - In multi-layer bugs (VS Code UI -> `CoreClient` -> `ag-switcher-core` -> SQLite/Keyring/Process), inspect data entering and exiting EACH boundary to pinpoint the exact failing layer before touching code.
2. **Phase 2 — Pattern Analysis:**
   - Compare broken behavior against working sibling commands or tested core modules; list every difference without dismissing small details.
3. **Phase 3 — Single Minimal Hypothesis:**
   - Write down *"Root cause is X because Y"* and test ONE variable at a time. Never bundle speculative edits.
4. **Phase 4 — Regression Test & Single Fix:**
   - Write a failing test reproducing the exact bug first -> apply the minimal root-cause fix -> re-run full verification (`typecheck`, `compile`, `cargo test`, UI stress checks).
   - **3-Fix Stop Rule:** If `>= 3` fix attempts fail or each fix shifts the symptom elsewhere, **STOP immediately** and escalate an architectural review with the maintainer instead of attempting Fix #4.

---

## 3. CI/CD, Multi-OS VSIX & Supply-Chain Audit (`trailofbits/agentic-actions-auditor`)

Run this checklist whenever reviewing `.github/workflows/*.yml`, `scripts/build-local.mjs`, `extension/package.json`, `extension/.vscodeignore`, `core/Cargo.toml`, or `.agents/`:

- [ ] **Pure-Markdown `.agents/` Gate:** Verify every file under `.agents/` ends in `.md`, every `SKILL.md` is `<= 150` lines, and zero `.sh`/`.ps1`/`.py`/`.js`/binary hooks or `npx skills add` calls exist.
- [ ] **GitHub Actions Least Privilege & Injection Safety:**
  - Top-level `permissions: contents: read`; grant `contents: write` strictly on the isolated `release-and-publish` job when `startsWith(github.ref, 'refs/tags/v')`.
  - Never interpolate untrusted GitHub event expressions (`github.event.issue.*`, `github.event.pull_request.*`, `github.head_ref`) directly inside `run:` shell blocks — pass them through `env:` variables.
  - Gate marketplace secrets (`VSCE_PAT`, `OVSX_PAT`) strictly behind `refs/tags/v*` pushes (never expose to `pull_request` workflows).
- [ ] **6-Target + Universal VSIX Packaging Hygiene:**
  - Confirm `chmod +x` is preserved on staged POSIX sidecars (`darwin-arm64`, `darwin-x64`, `linux-x64`, `linux-arm64`) before `vsce package`.
  - Verify `npx @vscode/vsce ls --no-dependencies` includes `dist/extension.js`, `dist/webview.js`, `media/*`, and `bin/.../ag-switcher-core(.exe)` while excluding `src/`, `test/`, `e2e/`, `playwright.config.*`, `test-results/`, `playwright-report/`, `.vscode-test/`, `node_modules/`, `*.map`, `.env*`, and `.agents/`.
  - Confirm `SHA256SUMS.txt` covers all 6 platform `.vsix` archives plus the Universal `.vsix`.
- [ ] **Dependency & Static-Link Audit:** Ensure `core/Cargo.toml` avoids native system OpenSSL/SQLite dynamic links (`rustls-tls`, `rusqlite` `bundled`) and contains zero unvetted/typosquatted crates or `extension/` runtime `dependencies`.
