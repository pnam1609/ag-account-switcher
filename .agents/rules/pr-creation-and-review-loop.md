---
trigger: model_decision
description: >-
  Use ONLY when the user asks to create, open, submit, or update a Pull Request
  (PR) in ag-account-switcher. Orchestrates pre-PR governance, PR creation,
  pure non-code/docs fast-path (skipping AI subagent review), or isolated
  fresh-subagent review via ag-switcher-pr-review (model-agnostic), parent-thread
  finding adjudication, iterative re-review until merge-ready, and posting final
  verification evidence on the PR.
---

# On-Demand PR Creation & Subagent Review Loop Rule

> **Strict On-Demand Rule (`trigger: model_decision`):** Load this rule **ONLY** when the user asks to create, open, submit, or update a Pull Request. Never load this rule during normal feature coding, UI work, debugging, or standalone test runs.

---

## 1. Progressive Disclosure & Role-Separated Skill Routing

To prevent context bloat and self-review bias, strictly partition context loading between the **Parent Thread (`PR Author & Adjudicator`)** and the **Fresh Review Subagent (`Independent Reviewer`)**:

| Workflow Stage & Actor | Load Now (Strictly Scoped) | Load On Demand Only | Do NOT Load |
| :--- | :--- | :--- | :--- |
| **Stage 1 — Pre-PR & Create PR (`Parent Thread`)** | This rule + [`changelog-and-release-governance.md`](./changelog-and-release-governance.md) + [`.github/PULL_REQUEST_TEMPLATE.md`](../../.github/PULL_REQUEST_TEMPLATE.md) | Active machine-local verification rule (if present in conditional rules) | `ag-switcher-pr-review`, unrelated domain skills |
| **Stage 2 / 4 — PR Audit (`Fresh Review Subagent`)** | [`ag-switcher-pr-review/SKILL.md`](../skills/ag-switcher-pr-review/SKILL.md) | `references/knowledge-rules-catalog.md` (Step 3), `references/local-flow-verification-playbooks.md` (Step 1/4/5), + **at most `1` companion skill** from [`skill-routing.md`](./skill-routing.md) matching the PR diff | `>= 2` companion skills, authoring history from Parent Thread |
| **Stage 3 — Adjudicate & Fix (`Parent Thread`)** | Direct source reads (`read_file` / search) on cited `file:line` & callers + [`AGENTS.md`](../../AGENTS.md) invariants | **At most `1` matching domain or test skill** from [`skill-routing.md`](./skill-routing.md) *only* when editing code/tests to fix a confirmed finding | `ag-switcher-pr-review`, skills for untouched subsystems |

---

## 2. Stage 1 — Pre-PR Governance & Opening the PR (`Parent Thread`)

1. **Branch & Dual-Changelog Hygiene ([`changelog-and-release-governance.md`](./changelog-and-release-governance.md)):**
   - Ensure work sits on a scoped topic branch targeting **`develop`** (`feat/*`, `fix/*`, `docs/*`, `chore/*`, `ci/*`), or `main` exclusively for intentional `release/*` / hotfix PRs.
   - Verify zero `"version"` bumps on `develop` PRs, and verify `CHANGELOG.md` === `extension/CHANGELOG.md` under `## [Unreleased]` for user-facing changes (omitted for internal-only changes).
2. **Fresh Local Verification Before Push:**
   - **Code / Config / CI / Packaging PRs:** Confirm mandatory local verification passes on the current `HEAD` (`node scripts/verify-pre-push.mjs --full` + Playwright E2E when user-facing UI, commands, settings, or switch flows changed, honoring any conditional machine-local verification runner rule active in the workspace).
   - **Pure Non-Code / Docs & Markdown PRs (see Section 3 Gate below):** Running `node scripts/verify-docs-fast-gate.mjs` (< 1s zero-dependency static link, Dual-Changelog, Dual-License, anti-symlink, and `.agents/` pure-Markdown audit — matching CI `preflight` `Docs Fast-Gate` and diff-aware `verify-pre-push.mjs`) is sufficient; skip Rust/Playwright rebuilds unless requested.
3. **Push & Create PR Safely (Zero Shell-String Interpolation):**
   - Push the branch (`git push -u origin <head-branch>`).
   - Draft the PR body matching [`.github/PULL_REQUEST_TEMPLATE.md`](../../.github/PULL_REQUEST_TEMPLATE.md) into a temporary UTF-8 file (`<scratch>/pr-body.md`) and open the PR via `gh pr create --base <base-branch> --title "<title>" --body-file <scratch>/pr-body.md` or `github` MCP `create_pull_request` (never pass multi-line Markdown through inline `--body "..."` shell strings), then remove `<scratch>/pr-body.md`.

---

## 3. Pure Non-Code Fast-Path Gate (When to Skip Subagent AI Review)

Before spawning a review subagent, inspect `git diff --name-only origin/<base-branch>...HEAD` (and `git diff --raw` for file modes):

1. **Skip Subagent AI Review (`Pure Non-Code Fast-Path` -> Done After Stage 1):**
   - **Skip Stages 2–4 entirely** (unless the user explicitly asks to run AI PR review anyway) when **100% of changed files** are pure documentation, Markdown rules/skills, community templates, or static doc images, and **zero git symlinks (`120000`)** are introduced — specifically limited to:
     - Markdown & plain-text docs/governance: `README.md`, `CONTRIBUTING.md`, `SECURITY.md`, `CHANGELOG.md`, `AGENTS.md`, `LICENSE`, `extension/CHANGELOG.md`, `extension/README.md`, `extension/LICENSE`, `docs/**/*.md`, `.agents/**/*.md`
     - Non-executable GitHub community templates/metadata: `.github/PULL_REQUEST_TEMPLATE.md`, `.github/ISSUE_TEMPLATE/**`, `.github/FUNDING.yml`, `.github/CODEOWNERS`
     - Static documentation screenshots/diagrams: `docs/**/*.{png,jpg,jpeg,svg,webp,gif}`
   - **Required Parent-Thread Check & Evidence Comment Instead:** Confirm `node scripts/verify-docs-fast-gate.mjs` passed (validates zero symlinks, `.agents/` pure-Markdown rules, `SKILL.md <= 150` lines, exact case-sensitive relative links, Dual-Changelog parity, and Dual-License parity), sanity-check the diff for factual accuracy against current code and zero leaked secrets, post a concise **Verification Evidence** comment on the GitHub PR (via file-backed `gh pr comment <PR_NUMBER> --body-file <scratch>/pr-evidence.md` or `github` MCP `add_issue_comment`, scrubbing local paths/PII), and report the PR URL + evidence comment link to the user.
2. **MUST Run Subagent AI Review (Proceed to Stage 2 Below):**
   - Any PR touching **at least one** source, UI/CSS/icon, test, script, manifest, lockfile, packaging, editor task, or CI workflow file — including `core/**`, `extension/src/**`, `extension/media/**`, `extension/test/**`, `extension/e2e/**`, `scripts/**`, `.github/workflows/**`, `.github/dependabot.yml`, `extension/package*.json`, `core/Cargo.*`, `extension/.vscodeignore`, `extension/tsconfig*.json`, `extension/playwright.config.ts`, or `.vscode/**` — **counts as an executable/config change** (not pure docs) and MUST undergo Stage 2 subagent review.

---

## 4. Stage 2 — Fresh Subagent PR Review (Vendor- & Model-Agnostic)

Immediately after opening (or updating) the PR, delegate an independent review to a **brand-new, clean-context subagent**:

1. **Always Use a Fresh Subagent Context:**
   - Invoke a new subagent (`invoke_subagent` with `TypeName: "self"`, or the host agent harness's equivalent fresh subagent primitive) rather than self-reviewing in the Parent Thread.
2. **Model-Agnostic Selection Policy (Never Hardcode a Model Name):**
   - **Never hardcode** vendor-, provider-, or subscription-specific model identifiers (e.g., proprietary Gemini/Claude/OpenAI tier names) inside rules, skills, or subagent prompts, since contributors use different providers, plans, and harnesses.
   - **Precedence:**
     1. **Explicit User Preference:** If the user explicitly names a review model in their request or session instructions, pass that requested model to the subagent — falling back cleanly to `inherit` (and informing the user) if unavailable.
     2. **Portable Default:** Otherwise use **`Model: "inherit"`** (inheriting the active parent session model), or — in harnesses without `inherit` that expose only generic capability tiers — select the environment's standard high-reasoning tier (e.g., `pro` / primary reasoning model) rather than lightweight fast tiers.
3. **Subagent Review Brief & Sandbox Contract:**
   - Provide `PR_NUMBER`, PR URL, `headRefName -> baseRefName`, and (on re-review rounds `>= 2`) a concise `Prior Adjudicated Rulings` list (`Confirmed False Positives` and `Intentionally Deferred High-Blast-Radius Low Items` with `file:line` justification).
   - Instruct the subagent to load and execute [`ag-switcher-pr-review/SKILL.md`](../skills/ag-switcher-pr-review/SKILL.md) (obeying the `<= 1` companion-skill cap in [`skill-routing.md`](./skill-routing.md)), run post-patch validation strictly inside an isolated temp worktree + `AG_SWITCHER_SANDBOX_ROOT` so the Parent Thread's working tree and live vault/Keyring/`state.vscdb` remain untouched, and clean up temp paths in `finally`.
   - **Return Report to Parent Thread Only (No Intermediate Subagent PR Comments):** During review rounds, the subagent MUST **return the complete `[AI Review]` report** (`Score`, `Verdict`, `CLM-*`, `CHK-001..018`, and itemized findings with severity, `file:line`, data-flow proof, and suggested fix) directly to the Parent Thread, and MUST **NOT** post intermediate `[AI Review]` comments to GitHub itself unless explicitly requested (preventing multi-round draft spam before Parent-Thread false-positive adjudication; the Parent Thread publishes the final consolidated `[AI Review]` & Verification Evidence comment once Stage 4 exits).

---

## 5. Stage 3 — Parent-Thread Critical Adjudication & Severity Triage

The **Parent Thread** is the sole technical adjudicator and code author during fixes. Because AI review output is not 100% infallible, **never apply subagent findings blindly**:

1. **Fact-Check Every Finding (`True Positive` vs. `False Positive`):**
   - Trace the cited `file:line`, surrounding types/guards, transitive callers, and [`AGENTS.md`](../../AGENTS.md) invariants.
   - **If Invalid / False Positive / Contradicts Invariants:** Reject the finding without modifying code, and record a `1–2` line evidence-backed rebuttal (`file:line` + existing guard/invariant) so subsequent review rounds honor it under `Step 1.4` de-duplication.
2. **Apply Severity-Based Fix Policy to Every `Confirmed True Positive`:**

| Confirmed Severity | Parent-Thread Triage & Fix Rule |
| :--- | :--- |
| **`🔴 Critical` / `🟠 High` / `🟡 Medium`** | **Mandatory Fix (`100% Required`).** Must be resolved before finishing. Load at most `1` matching domain/test skill on demand if needed, implement the root-cause fix + non-tautological unit/E2E regression test coverage, re-verify locally, and push. |
| **`🔵 Low` — Simple / Localized / Low Risk** | **Fix.** Apply when the fix is small, clear, and self-contained (e.g., localized edge check, naming/doc/comment accuracy, minor lint/CSS/A11y cleanup, or straightforward test assertion) with negligible ripple effect. |
| **`🔵 Low` — Complex / Invasive / High Blast Radius** | **Skip / Defer (Parent-Thread Judgment).** Do **not** destabilize wide working modules for a minor `Low` nit when fixing it requires multi-file refactoring, cross-layer contract changes, or disproportionate regression blast radius. Record a brief `Deferred Low (high blast radius / complexity trade-off)` rationale. |

---

## 6. Stage 4 — Iterative Fix -> Push -> Re-Review Loop & Exit Gate

1. **When Any Fix Was Applied in Stage 3:**
   - Re-run affected local verification gates (updating `CHANGELOG.md` + `extension/CHANGELOG.md` / PR description if user-facing behavior changed).
   - Commit and `git push` the fix commit(s) to the PR branch.
   - Spawn a **fresh Review Subagent** (Stage 2) against the updated PR `HEAD`, passing `Prior Adjudicated Rulings` (`Rejected False Positives` + `Deferred High-Blast-Radius Low Items`) so settled rulings are not re-litigated.
2. **Convergence / Loop Exit Criteria ("Good AI Review Result"):**
   - Exit the loop and report completion to the user once the latest subagent review confirms:
     - **`0` confirmed-true `🔴 Critical`, `🟠 High`, or `🟡 Medium` findings remain**,
     - All low-cost/localized confirmed `🔵 Low` findings have been fixed (any remaining `🔵 Low` items are explicitly adjudicated as `False Positive` or `Deferred Low — high blast radius`),
     - Verification suite is green and the PR achieves merge-ready quality (`🟢 READY_TO_MERGE` `90–100`, or `🟡 MERGE_WITH_MINOR_FIXES` `75–89` where any remaining score deductions come solely from adjudicated false positives or intentionally deferred high-blast-radius `🔵 Low` items).
3. **Anti-Oscillation Safety Cap:**
   - Cap automatic fix-and-re-review cycles at **`3` fix iterations** (at most `4` subagent review passes total). If two consecutive rounds demand mutually contradictory edits or a genuine `Critical`/`High`/`Medium` architectural trade-off remains disputed after round 3, **stop immediately and escalate to the user** with concise evidence from both sides.
4. **Post Final `[AI Review]` & Verification Evidence Comment on the PR (`Mandatory Before Completion`):**
   - Once the convergence criteria in item `2` are met (and before reporting completion to the user), the **Parent Thread MUST publish one consolidated `[AI Review]` & Verification Evidence comment** on the GitHub PR via file-backed `gh pr comment <PR_NUMBER> --body-file <scratch>/pr-evidence.md` (deleting `<scratch>/pr-evidence.md` afterward) or `github` MCP `add_issue_comment` — never via inline `--body "..."` shell strings.
   - Keep the evidence report **environment- and OS-agnostic** (record the exact verification commands, test counts, `PPV_REACHED` / variant proofs, and CI checks actually executed in the contributor's active environment without assuming multi-OS local setups, and scrub local filesystem paths, usernames, and secrets):
     - Final `[AI Review]` score, verdict (`READY_TO_MERGE` / `MERGE_WITH_MINOR_FIXES`), risk tier, and scoring breakdown,
     - Concise per-round adjudicated fix verification (plus any rejected false-positive rebuttals or deferred high-blast-radius `🔵 Low` rationales),
     - `Spec-to-Code` (`CLM-*`), `Post-Patch Validation` (`PPV_REACHED` / variants), and `CHK-001..018` summary,
     - Verification evidence (`verify-pre-push --full`, Rust/TypeScript unit & QA suites, Playwright E2E specs when applicable, and GitHub CI check status) + trailing machine-readable `[AI Review]` JSON summary block.
5. **Final Summary to User:**
   - Present the PR URL, the posted PR evidence comment link, final `[AI Review]` score & verdict, concise per-round fix summary, and complete transparency on any rejected false positives or skipped high-blast-radius `🔵 Low` findings.
