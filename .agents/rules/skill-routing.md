---
description: >-
  Strict skill-routing and progressive-disclosure budget for Antigravity Account
  Switcher. Ensures each agent role loads only 1-2 relevant skills and loads
  reference files strictly on demand.
---

# Skill Routing & Context Budget Rules

This repository ships **5 pure-Markdown local skills** under `.agents/skills/` (0 executable scripts). To keep context sharp and prevent token bloat, every agent role MUST follow this routing table and load **at most `1–2` skills per task**.

## Role -> Skill Matrix

| Agent Role / Task | Primary Skill (Required) | Optional 2nd Skill (Only If Needed) | Do NOT Load |
| :--- | :--- | :--- | :--- |
| **UX / Figma Designer / UI & Webview Author** (2-Tab `Accounts` & `Activity` Webview, Activity Explorer, Status Bar, QuickPick, Hover, Menus, CSS/Theming) | `ag-switcher-ux-webview` | `ag-switcher-architecture` *(ONLY when wiring Webview CSP/`postMessage`/`getState`)* | `ag-switcher-rust-core`, `ag-switcher-qa-and-review` |
| **Extension Host & IPC Engineer** (`extension.ts`, `coreClient.ts`, `externalSyncWatcher.ts`, `esbuild`, packaging, `Disposable`, `SecretStorage`) | `ag-switcher-architecture` | `ag-switcher-rust-core` *(if changing `protocol.rs` / IPC)* **OR** `ag-switcher-ux-webview` *(if editing `package.json` UI/menus)* | `ag-switcher-qa-and-review` |
| **Rust Core & Systems Engineer** (`core/src/**`: Clean IDE Restart `relaunch` / `cascade_resume`, 3-Tier `hub_rpc`, `vault`, `targets/*`, `codec`, `auth`, `telemetry`) | `ag-switcher-rust-core` | `ag-switcher-architecture` *(ONLY when synchronizing `protocol.rs` <-> `extension/src/core/types.ts`)* | `ag-switcher-ux-webview`, `ag-switcher-qa-and-review` |
| **Bug Fixer / Debugger** (diagnosing runtime errors, leaks, race conditions, or switch failures) | `ag-switcher-qa-and-review` *(Systematic Debugging)* | Pick **1** matching domain skill: `ag-switcher-rust-core`, `ag-switcher-architecture`, **OR** `ag-switcher-ux-webview` | `>= 2` domain skills at once |
| **QA / Adversarial Tester & CI/Release Auditor** (`extension/test/run-qa.mjs`, Headless Chromium stress checks, Dirty Stress Fixtures, `.github/workflows/*.yml`, `scripts/*.mjs`, VSIX packaging) | `ag-switcher-qa-and-review` | `ag-switcher-ux-webview` *(ONLY for 240px/theme/A11y)* **OR** `ag-switcher-rust-core` *(ONLY for Rust sidecar integration)* | Unrelated domain skills |
| **Dev Leader / Internal Code Reviewer** (internal diff audit, security & memory gate, CI/VSIX review) | `ag-switcher-qa-and-review` | Load **1** targeted reference file from the domain skill matching the diff | Unrelated references |
| **Community PR Reviewer & Local Flow Verifier** (`PR #ID` / GitHub PR URL triage, malware pre-flight, claim-to-test E2E sandbox verification) | `ag-switcher-pr-review` | Pick **1** matching domain skill (`ag-switcher-rust-core`, `ag-switcher-architecture`, **OR** `ag-switcher-ux-webview`) | `>= 2` domain skills at once |

## File-Scope -> On-Demand Reference Triggers (Load Only What Matches)

Avoid loading a 2nd skill when a single reference file or built-in guardrail already covers the file you are editing:

| Files / Subtask Touched | Required Skill (1 Only) | Load This Reference On Demand | Do NOT Load |
| :--- | :--- | :--- | :--- |
| `.github/workflows/*.yml`, `scripts/*.mjs`, cross-OS CI failures | `ag-switcher-qa-and-review` | `references/cross-os-ci-and-release-guardrails.md` | `ag-switcher-ux-webview`, `ag-switcher-architecture`, `ag-switcher-pr-review` |
| `extension/test/run-qa.mjs` (Chromium CDP, Ubuntu AppArmor, 4-theme matrix, Dirty Stress) | `ag-switcher-qa-and-review` | `references/dirty-stress-fixtures.md` + `references/cross-os-ci-and-release-guardrails.md` | `ag-switcher-rust-core`, `ag-switcher-pr-review` |
| `core/src/**` with `#[cfg(target_os = ...)]` (Windows/macOS/Linux platform code) | `ag-switcher-rust-core` *(cross-OS Clippy rule is built into `SKILL.md`)* | `references/vault-sqlite-and-systems-security.md` *(if touching Keyring/SQLite/Vault)* | `ag-switcher-qa-and-review`, `ag-switcher-ux-webview` |
| `extension/media/*.css` (`@container`, `@property`, Dark/Light/HC themes) | `ag-switcher-ux-webview` *(HC `@container`/`@property` rule is built into `SKILL.md`)* | `references/narrow-webview-and-theming.md` | `ag-switcher-qa-and-review`, `ag-switcher-rust-core` |
| `CHANGELOG.md`, `extension/CHANGELOG.md`, user-facing `feat`/`fix` notes, or release prep | *(No extra skill required — follow rule)* | [changelog-and-release-governance.md](./changelog-and-release-governance.md) | `ag-switcher-pr-review` *(unless reviewing a PR)* |

## Progressive Disclosure & Supply-Chain Discipline

1. **Read `SKILL.md` first (`<= 150` lines).** Do NOT pre-load all `references/*.md` upfront — open only the specific reference file listed in the skill's routing table when your subtask requires its deep checklist or fixture.
2. **Never exceed 2 skills simultaneously.** For multi-stage tasks (Design -> Implement -> QA/Review), finish one phase or hand off to a role-scoped subagent rather than stacking 3–4 skills in one context.
3. **Zero Third-Party Script Execution:** Never run `npx skills add` or install unvetted skills from `skills.sh` (especially lookalike `-kit` repositories or skills running install scripts). All skills in `.agents/skills/` MUST remain **100% Pure Markdown (`.md` only)** with zero executable `.sh`, `.ps1`, `.py`, `.js`, or binary files.
