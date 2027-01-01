# Dev Leader Code Review & Systematic Debugging Runbook

Distilled from `getsentry/skills/{code-review,find-bugs,security-review}`, `microsoft/vscode/.github/skills/{code-review,memory-leak-audit}`, and `obra/superpowers/{systematic-debugging,requesting-code-review}`.

---

## 1. Dev Leader 5-Phase Adversarial Code Review

Perform reviews **read-only** on the checkout (never mutate `HEAD` or working tree during review).

### Phase 1 — Complete Diff & Scope Audit
1. Inspect the full diff (`git diff <base>..HEAD`) and list every modified file. If truncated, read every touched file in full.
2. Verify every file change serves the stated goal. Flag unrelated cleanups, speculative refactors, or parent-repo (`../`) leakage for removal.
3. Remember: **the spec is a vision document.** If the spec is silent on an edge case (e.g., empty vault, narrow sidebar, stopped Desktop App, concurrent click), judge by what a reasonable user expects.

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
