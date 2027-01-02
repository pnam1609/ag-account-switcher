---
description: >-
  Strict skill-routing and progressive-disclosure budget for Antigravity Account
  Switcher. Ensures each agent role loads only 1-2 relevant skills and loads
  reference files strictly on demand.
---

# Skill Routing & Context Budget Rules

This repository ships **8 pure-Markdown local skills** under `.agents/skills/` (0 executable scripts). To keep context sharp and prevent token bloat, every agent role MUST follow this routing table and load **at most `1–2` skills per task**.

## Role -> Skill Matrix

| Agent Role / Task | Primary Skill (Required) | Optional 2nd Skill (Only If Needed) | Do NOT Load |
| :--- | :--- | :--- | :--- |
| **UX / Figma Designer / UI & Webview Author** (2-Tab `Accounts` & `Activity` Webview, Activity Explorer, Status Bar, QuickPick, Hover, Menus, CSS/Theming) | `ag-switcher-ux-webview` | `ag-switcher-architecture` *(if wiring CSP/`postMessage`)* **OR** `ag-switcher-unit-testing` *(when writing UI/host tests after coding)* | `ag-switcher-rust-core`, `ag-switcher-pr-review` |
| **Extension Host & IPC Engineer** (`extension.ts`, `coreClient.ts`, `externalSyncWatcher.ts`, `esbuild`, packaging, `Disposable`, `SecretStorage`) | `ag-switcher-architecture` | `ag-switcher-unit-testing` *(post-code UT/IPC tests)*, `ag-switcher-rust-core` *(if changing `protocol.rs`)*, **OR** `ag-switcher-ux-webview` *(if editing menus)* | `ag-switcher-qa-and-review`, `ag-switcher-pr-review` |
| **Rust Core & Systems Engineer** (`core/src/**`: In-Place Hub Hot-Reconnect `hub_rpc` / `cascade_resume`, `vault`, `targets/*`, `codec`, `auth`, `telemetry`) | `ag-switcher-rust-core` | `ag-switcher-unit-testing` *(post-code Rust UT / `proptest` / CLI tests)* **OR** `ag-switcher-architecture` *(if syncing `protocol.rs` <-> `types.ts`)* | `ag-switcher-ux-webview`, `ag-switcher-pr-review` |
| **Post-Code Unit & Property Test Engineer** (writing new UTs, `proptest` invariants, loopback HTTP/SQLite/CLI contract tests, or safely updating broken UTs after logic changes) | `ag-switcher-unit-testing` | Pick **1** matching domain skill: `ag-switcher-rust-core` **OR** `ag-switcher-architecture` | `>= 2` domain skills at once |
| **Real-VS-Code Playwright E2E & 3-OS Sandbox Engineer** (`extension/e2e/**`, `playwright.config.ts`, `AG_SWITCHER_SANDBOX_ROOT`, `FakeAgyHub` hot-reconnect E2E, or Live Free-Google-Account E2E) | `ag-switcher-e2e-testing` | Pick **1** matching domain skill (`ag-switcher-ux-webview`, `ag-switcher-architecture`, **OR** `ag-switcher-rust-core`) if editing production surfaces/sandbox | `ag-switcher-pr-review` |
| **Test-Case, Ad-Hoc Chaos & 3-OS Triage Architect** (generating test plans, Stage 0 100% Finite Surface/State Inventory + SFDPOT + 8 Ad-hoc Chaos Tours incl. Closed-Loop Recovery, Windows/Linux/macOS coverage matrices, and 4-Tier `[AI-UNIT-PROPTEST]` / `[AI-E2E-IDE]` / `[AI-E2E-LIVE]` / `[HUMAN-MANUAL]` triage) | `ag-switcher-test-cases` | Pick **1** matching domain skill (`ag-switcher-rust-core`, `ag-switcher-architecture`, **OR** `ag-switcher-ux-webview`) if deep module context is needed | `ag-switcher-pr-review` |
| **Bug Fixer / Debugger** (diagnosing runtime errors, leaks, race conditions, or switch failures) | `ag-switcher-qa-and-review` *(Systematic Debugging)* | Pick **1** matching domain skill (`ag-switcher-rust-core`, `ag-switcher-architecture`, **OR** `ag-switcher-ux-webview`), then `ag-switcher-unit-testing` for regression UT | `>= 2` domain skills at once |
| **QA / Adversarial UI Tester & CI/Release Auditor** (`extension/test/run-qa.mjs`, Headless Chromium stress checks, Dirty Stress Fixtures, `.github/workflows/*.yml`, `scripts/*.mjs`, VSIX packaging) | `ag-switcher-qa-and-review` | `ag-switcher-ux-webview` *(ONLY for 240px/theme/A11y)* **OR** `ag-switcher-unit-testing` *(ONLY when adding `CoreClient` / service UTs)* | Unrelated domain skills |
| **Dev Leader / Internal Code Reviewer** (internal diff audit, security & memory gate, CI/VSIX review) | `ag-switcher-qa-and-review` | Load **1** targeted reference file from the domain skill matching the diff | Unrelated references |
| **PR Author Opening / Updating a PR** (creating a PR, pure non-code fast-path or delegating fresh-subagent review, adjudicating findings, & running the fix/re-review loop) | *(Follow conditional rule [pr-creation-and-review-loop.md](./pr-creation-and-review-loop.md) — **0 extra skills upfront in Parent Thread**)* | Load **at most `1`** matching domain/test skill in Parent Thread *only if* fixing a confirmed finding; spawn a **fresh subagent** to load `ag-switcher-pr-review` for code/config PRs | `ag-switcher-pr-review` inside Parent Thread |
| **Community PR Reviewer & Local Flow Verifier** (`PR #ID` / GitHub PR URL triage, malware pre-flight, `TST-001..007` UT & Playwright E2E adequacy/seam/failure audit, claim-to-test E2E sandbox verification) | `ag-switcher-pr-review` | Pick **1** matching domain or test skill (`ag-switcher-rust-core`, `ag-switcher-architecture`, `ag-switcher-ux-webview`, `ag-switcher-unit-testing`, **OR** `ag-switcher-e2e-testing`) | `>= 2` companion skills at once |

## File-Scope -> On-Demand Reference Triggers (Load Only What Matches)

Avoid loading a 2nd skill when a single reference file or built-in guardrail already covers the file you are editing:

| Files / Subtask Touched | Required Skill (1 Only) | Load This Reference On Demand | Do NOT Load |
| :--- | :--- | :--- | :--- |
| `.github/workflows/*.yml`, `scripts/*.mjs`, cross-OS CI failures | `ag-switcher-qa-and-review` | `references/cross-os-ci-and-release-guardrails.md` | `ag-switcher-ux-webview`, `ag-switcher-architecture`, `ag-switcher-pr-review` |
| `extension/test/run-qa.mjs` (Chromium CDP, Ubuntu AppArmor, 4-theme matrix, Dirty Stress) | `ag-switcher-qa-and-review` | `references/dirty-stress-fixtures.md` + `references/cross-os-ci-and-release-guardrails.md` | `ag-switcher-rust-core`, `ag-switcher-pr-review` |
| `extension/e2e/**`, `extension/playwright.config.ts`, `core/src/sandbox.rs` (Real-VS-Code Electron Playwright E2E) | `ag-switcher-e2e-testing` | `references/playwright-vscode-sandbox-patterns.md` | `ag-switcher-pr-review`, `ag-switcher-test-cases` |
| `core/src/**` with `#[cfg(target_os = ...)]` (Windows/macOS/Linux platform code) | `ag-switcher-rust-core` *(cross-OS Clippy rule is built into `SKILL.md`)* | `references/vault-sqlite-and-systems-security.md` *(if touching Keyring/SQLite/Vault)* | `ag-switcher-qa-and-review`, `ag-switcher-ux-webview` |
| `extension/media/*.css` (`@container`, forbid `@property`, Dark/Light/HC themes) | `ag-switcher-ux-webview` *(HC `@container` & `body.ag-theme-recalc` rule is built into `SKILL.md`)* | `references/narrow-webview-and-theming.md` | `ag-switcher-qa-and-review`, `ag-switcher-rust-core` |
| `core/tests/**` or `#[cfg(test)]` in `core/src/**` (writing/updating Rust UTs or `proptest`) | `ag-switcher-unit-testing` | `references/rust-ut-proptest-and-mock-patterns.md` | `ag-switcher-ux-webview`, `ag-switcher-pr-review` |
| Test plans, exploratory/ad-hoc charters, or 4-tier `[AI-UNIT-PROPTEST]` / `[AI-E2E-IDE]` / `[AI-E2E-LIVE]` / `[HUMAN-MANUAL]` release matrices | `ag-switcher-test-cases` | `references/sfdpot-and-adhoc-chaos-tours.md` + `references/three-os-and-manual-triage-matrix.md` | `ag-switcher-pr-review` |
| `CHANGELOG.md`, `extension/CHANGELOG.md`, user-facing `feat`/`fix` notes, or release prep | *(No extra skill required — follow rule)* | [changelog-and-release-governance.md](./changelog-and-release-governance.md) | `ag-switcher-pr-review` *(unless reviewing a PR)* |
| Creating, opening, submitting, or updating a GitHub Pull Request (`gh pr create` / PR review-fix loop) | *(No extra skill upfront in Parent Thread — load conditional rule ONLY now)* | [pr-creation-and-review-loop.md](./pr-creation-and-review-loop.md) *(skips subagent review on pure non-code PRs; delegates `ag-switcher-pr-review` to a fresh subagent on code/config PRs)* | Loading `pr-creation-and-review-loop.md` during normal coding/testing, or loading `ag-switcher-pr-review` in Parent Thread |

## Progressive Disclosure & Supply-Chain Discipline

1. **Read `SKILL.md` first (`<= 150` lines).** Do NOT pre-load all `references/*.md` upfront — open only the specific reference file listed in the skill's routing table when your subtask requires its deep checklist or fixture.
2. **Never exceed 2 skills simultaneously.** For multi-stage tasks (Design -> Implement -> QA/Review), finish one phase or hand off to a role-scoped subagent rather than stacking 3–4 skills in one context.
3. **Zero Third-Party Script Execution:** Never run `npx skills add` or install unvetted skills from `skills.sh` (especially lookalike `-kit` repositories or skills running install scripts). All skills in `.agents/skills/` MUST remain **100% Pure Markdown (`.md` only)** with zero executable `.sh`, `.ps1`, `.py`, `.js`, or binary files.
