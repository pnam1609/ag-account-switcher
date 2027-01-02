---
name: ag-switcher-qa-and-review
description: >-
  Use when running QA validation, adversarial UI/Webview stress testing,
  systematic bug debugging, security auditing, or Dev Leader code review on
  AG Account Switcher (`ag-account-switcher`). Enforces verification-before-completion,
  Dirty Stress Fixtures (240px/600px, Dark/Light/HC, 30+ dupes, 150-char strings),
  and automatic merge rejection on Macro-UX, Disposable leak, or security defects.
---

# AG Account Switcher — Adversarial QA & Dev Leader Review

**Core Principle:** Evidence before claims, always. A "looks good" or screenshot without DOM/state/command evidence is a rejected review.

## 1. Iron Laws (Non-Negotiable)

1. **Verification Before Completion:** NEVER claim "passing", "fixed", or "ready" without running fresh verification commands in the current turn and reading full output (`npm run typecheck`, `npm run typecheck:e2e`, `npm run compile`, `npm test` via `extension/test/run-qa.mjs`, `npm run test:e2e` for UI/command/setting/switch flows, and `cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test`).
2. **Root Cause Before Fix:** Complete 4-phase systematic debugging before editing code (reproduce & trace Extension <-> CoreClient <-> Rust Core -> compare working reference -> single minimal hypothesis -> failing regression test first). **3-Fix Stop Rule:** if `>= 3` fixes fail, STOP and question the architecture.
3. **Complete Diff & High-Confidence Reporting:** Read the entire diff and surrounding files; report only confirmed, actionable findings (`file:line`, trigger, user/engineering impact, concrete fix). List any deferred checks explicitly in `Declined to judge` — never drop silently.
4. **Honest Automation Gaps:** Classify any check that cannot run automatically as `needs: human` (e.g., real OAuth browser login, macOS Keychain ACLs) or `needs: infrastructure` (missing harness) — never weaken an assertion to make a test pass.

## 2. Automatic Merge-Blocking Gates (AUTO-REJECT)

Reject merge immediately if ANY gate fails:

| Gate | Auto-Reject Trigger |
| :--- | :--- |
| **G1 — Macro-UX & Narrow Sidebar** | Horizontal tablist scroll (`overflow-x: auto` on tabs) or `> 2` top-level sidebar tabs at `240px`; Webview duplicating native Settings/wizards; `> 1` StatusBar item; unthrottled notification spam; unbounded `.map()` on badges/channels/tags (`> 4` inline without `+N` fold). |
| **G2 — Theme Parity & A11y** | Hardcoded hex colors in Webview CSS/TS UI code (sole runtime exception: 4-theme `ColorThemeKind` palettes inside isolated `MarkdownString` `data:image/svg+xml` `<img>` tooltips in `statusBarTooltip.ts`); broken legibility or missing contrast borders in Light, HC Dark, or HC Light; missing `:focus-visible`; clipped single-line text without ellipsis + full-text tooltip; icon-only button missing `aria-label`. |
| **G3 — Lifecycle & Memory** | `"*"` activation event; un-disposed `EventEmitter`, `StatusBarItem`, `WebviewViewProvider`, `setInterval`, or `onDidReceiveMessage`; pushing disposables inside repeated commands/handlers; unjustified `retainContextWhenHidden: true`. |
| **G4 — Security & CI Invariants** | Webview CSP missing per-render `nonce` or allowing `unsafe-inline` scripts; `exec()` shell interpolation; secrets in CLI `argv`, `protocol.rs`, `.reconnect-peers.json`, `OutputChannel`, `globalState`, or UI; OAuth callback binding non-loopback (`0.0.0.0`); closing IDE or Desktop windows on switch or auto-launching stopped apps; calling `GetAuthStatus` or `/Restart` RPC on an active-thread live hub (`Case 1`); mutating `state.vscdb` while target client is open in RAM or skipping `.vscdb.backup` / `busy_timeout`; writing a Standard (`1071006060591`) refresh token into `gemini:antigravity-unified` instead of `"token": null`; `.vscodeignore` leaking `src/`/`test/`/`e2e/`/`playwright.config.*`/`test-results/`/`playwright-report/`/`.vscode-test/`/`node_modules/`/`*.map`/`.env*` or non-`.md` files anywhere under `.agents/`. |
| **G5 — Dirty Stress Unverified** | UI, 2-Tab Webview, Activity Explorer, QuickPick, or Status Bar changes submitted without passing the Dirty Stress Fixture matrix (`npm test`). |

## 3. Mandatory Dirty Stress Fixture Gate

Before signing off ANY UI or state-handling change, exercise **all 6 hostile scenarios**:
1. **Narrow vs. Wide Sidebar (`240px` vs `600px`):** zero horizontal scrollbars, zero clipped action icons, clean ellipsis truncation, layout reflows cleanly both directions.
2. **Theme Switching Matrix (`Dark -> Light -> HC Dark -> HC Light`):** zero stale inline colors, borders visible in HC (`contrastBorder`), `:focus-visible` beats hover/expanded in HC, zero box shadows in HC.
3. **30+ Duplicate / Near-Duplicate Accounts:** `30` accounts sharing identical display names (`"Work Account"`) and overlapping channels (`standard+unified+gcp+enterprise+extra`), verifying deduplication, `<= 3–4` badge cap + `+N` folding, virtualized/smooth scroll, and stable selection by `id` (never by display name).
4. **150-Character Hostile Strings:** 150-char email, 150-char Windows/WSL path in error/backup dialogs, RTL/CJK/emoji account names, verifying `min-width: 0` + ellipsis + full-text hover + no XSS/Markdown injection (`isTrusted = false`).
5. **Empty, Broken & Boundary States:** `0` accounts (Welcome View), `CORE_BINARY_MISSING`, quota `0%` + `banned: true` + `validation_blocked: true`, `quota: undefined`, offline timeout.
6. **Concurrency & Lifecycle Stress:** rapid 5x double-click on Switch, open/close/reopen panel 10x verifying zero leaked listeners or runaway intervals, and verifying stopped clients stay stopped (`credentials_only`).

## 4. Verification Execution Order

1. **Clean-Room Sharded Code Audit (BEFORE Locking In Tests):** Run the read-only code audit **before** enshrining behavior in new UT/E2E assertions:
   - **Scoped Diffs:** Read 100% of every touched file plus its **Transitive Seam Closure** (`M1` coupled state-tuple mutators, `M2` producer<->consumer error/DTO & redaction seams, `M3` `if/else` + `inFlight` re-evaluation + watcher/temp-file wrapper symmetry, `M4` all UI surfaces + `.is-*` CSS state classes + Active-vs-Standby `"active"` copy disambiguation, `M5` out-of-band browser focus-return recovery on passive-poll-excluded states + query-preserving `vscode.Uri` / zero-bypass sandbox shims + multi-endpoint/`loadCodeAssist` upstream wire fidelity).
   - **Full-Codebase / Post-Merge / Release Audits:** Never audit all `56+` source files in a single monolithic pass. Spawn **5 parallel clean-room subagents** across the **5 Bounded Domain Shards** (`100%` file ownership, `<= 6.5k` LOC/shard) defined in [references/dev-leader-review-checklist.md](./references/dev-leader-review-checklist.md), requiring every subagent to read 100% of its shard files and evaluate `G1–G5` + `M1–M5`. Re-audit touched/cross-seam shards with fresh subagents after fixes until `0` `Critical`/`Important` findings remain.
2. **Static & Rust Core Gate:** `cd core && cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test`, then `cd ../extension && npm run typecheck && npm run typecheck:e2e && npm run compile -- --production`.
3. **Adversarial Host & Headless Chromium Suite:** run `cd extension && npm test` (`extension/test/run-qa.mjs` — Suite A mocked Host/CSP/zero-shell-exec audit + Suite B real Headless Chromium CDP asserting DOM/ARIA/computed styles across `240px`/`320px`/`600px`, 4 themes, HC focus precedence, 30+ dupes, 150-char strings, XSS, and 10x re-render disposal).
4. **Real-IDE Sandbox Playwright E2E Suite:** run `cd extension && npm run test:e2e` (`scripts/run-e2e-hidden.mjs` under `AG_SWITCHER_SANDBOX_ROOT`) whenever user-facing UI surfaces, commands, settings, recovery CTAs, or switching/hot-reconnect flows are touched.
5. **Final Merge Verdict:** emit a structured Dev Leader report (`Critical / Important / Minor`) with an explicit `Ready to merge: Yes | No | With fixes` verdict.

## 5. On-Demand References (Load Only What You Need)

| Task | Load Reference |
| :--- | :--- |
| Dirty Stress JSON fixtures, Headless Chromium CDP (`run-qa.mjs`) & `@vscode/test-electron` + Playwright UI assertions, evidence rules | [references/dirty-stress-fixtures.md](./references/dirty-stress-fixtures.md) |
| Dev Leader 5-phase Code & Security Review, 5-Shard Full-Codebase Partition (`M1–M5`), CI/VSIX Audit, Systematic Debugging | [references/dev-leader-review-checklist.md](./references/dev-leader-review-checklist.md) |
| Cross-OS CI (`macos-15` slots, `preflight` dedup, `shell: bash`, SHA pinning), Paths/Case/CRLF/Locks, foreign `#[cfg]` Clippy, Ubuntu/Windows Chromium HC, Release notes | [references/cross-os-ci-and-release-guardrails.md](./references/cross-os-ci-and-release-guardrails.md) |
