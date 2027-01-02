# AG Account Switcher — Project Agent Rules

Standalone repository rules for **AG Account Switcher** (`ag-account-switcher` — VS Code & Antigravity IDE Extension).

---

## 1. Architecture & Non-Negotiable Invariants

- **Hybrid Architecture:** Thin Node.js VS Code Extension (`extension/`) communicating via `--json` `execFile`/`spawn` IPC (`extension/src/core/coreClient.ts` <-> `core/src/protocol.rs`, with `stdin` secret delivery) with a lean Rust sidecar (`core/` -> `ag-switcher-core(.exe)`). No Tauri GUI, no native `.node` addons, no background daemons.
- **Quiet Operate Minimalism & Native-First Surfaces:** Pair native VS Code surfaces (**1 Status Bar item + Markdown Hover, QuickPick, `view/title` Menu, Native Settings, Notifications**) with the minimalist Vanilla TS/CSS **2-Tab Sidebar `WebviewView` (`Accounts` & `Activity`, single-row Auto-Switch Control Pod, `[⋯]` card overflow menu with suppressed in-webview right-click popups)** and on-demand **Activity & Cost Explorer** panel (`docs/architecture/ui-design-system.md`). Never use Webviews for Settings, command wizards, or promotions.
- **Core Switcher Invariants:**
  1. **Never auto-launch stopped apps** during Sync All (write credentials silently as `credentials_only`; reload/restart only running processes).
  2. **Per-Window Adaptive Switch & Active-Cascade Auto-Resume (Zero Window Closes):** Switching inside VS Code, VS Code forks, Antigravity IDE, and Antigravity Desktop NEVER closes application windows or interrupts integrated terminals, tasks, or debug sessions. On both manual switch and Auto-Switch, `ag-switcher-core` partitions open IDE project windows independently by `window_host_pid`, writes OS Keyring (`Unified` + `Standard`) + `~/.gemini/*` (including per-slot `*-unified-session` markers), switches **idle windows (`Case 2`)** in-place via `GetAuthStatus` (`0` hub kills, `0` AG extension restarts), and hot-reconnects **only active-thread windows (`Case 1`)** by terminating their child `agy --hub` subprocesses directly (never calling `GetAuthStatus` on an active-thread hub), guarding staggered `RUNNING` resume checkpoints across `agyhub_summaries_proto.pb` and `conversation_summaries.db` via `cascade_resume.rs`, and triggering `antigravity.reconnect` (`initiator_reconnect_required` + per-window zero-secret `.reconnect-peers.json`) for `0ms`-backoff `1–2s` reconnection and automatic chat turn continuation.
  3. **Zero-Interrupt Desktop (`classic`) & `agy` CLI (`Shared Server`) Auto-Resume:** Running standalone Antigravity Desktop (`AG App` `v2.42+`, `HubHostKind::DesktopApp`) participates in `hub_rpc.rs` without closing `Antigravity.exe` — switching idle windows in-place via `GetAuthStatus` (`Case 2`) and hot-restarting active-thread child `language_server` processes with self-restart exit code `42` (`0ms` respawn, `0` crash-counter increments, coordinated `agyhub_summaries_proto.pb` / `conversation_summaries.db` checkpoints, excluded from IDE `.reconnect-peers.json`, and zero redundant `DesktopClientAdapter` double-kill). Running `agy` CLI in `Shared Server` mode (`~/.gemini/antigravity-cli/daemon/cli-server.json`, non-destructively provisioned via `antigravitySwitcher.cliAutoEnableSharedServer`) switches idle `agy server` daemons via `GetAuthStatus` (`Case 2`) and hot-restarts active-turn daemons via `cli_server.rs` (`jetbox_summaries_proto.pb` + `conversation_summaries.db` + `agy server start`) so open terminal TUIs auto-reconnect and continue active turns.
  4. **SQLite & Vault safety:** offline-only `state.vscdb` mutation (exclusively when the target client is stopped — never while an IDE or Desktop client holds `state.vscdb` in RAM); `busy_timeout(2000ms)` + `.vscdb.backup` + `IMMEDIATE` transactions before injecting `state.vscdb`; preserve onboarding/ToS flags and clear stale `jetskiStateSync.agentManagerInitState`; serialize `~/.antigravity-switcher/` mutations under `.vault.lock` with anti-resurrection tombstone digests.
  5. **Auto-Switch safety:** seamlessly switches & auto-resumes `agy` CLI sessions backed by a live `Shared Server` (`cli-server.json`), while failing closed when any unmanaged `agy --no-server` / embedded standalone CLI process is running on host or WSL (`/proc` probe ignoring Remote-WSL `--hub` daemons and shared-server CLI clients, or when WSL probing returns `Unverifiable`) + 60s cooldown; never close any IDE or Desktop window.
  6. **Zero secret leakage:** OAuth tokens stay encrypted (`agsv3:` HKDF-SHA256 + AES-256-GCM with profile-bound AAD in `~/.antigravity-switcher/` + OS Keyring); never emit raw secrets in `protocol.rs`, `.reconnect-peers.json`, `argv`, `stdout`, `OutputChannel`, `globalState`, or UI tooltips.

---

## 2. Local Agent Rules & Strict Skill Routing (1–2 Skills Max)

Always follow both repository rule files under `.agents/rules/` before starting work:
- **Skill Routing & Context Budget:** [`.agents/rules/skill-routing.md`](./.agents/rules/skill-routing.md) — **load only the `1–2` skills matching your role** and open `references/*.md` strictly on demand.
- **Branching, Dual-Changelog & Release Governance:** [`.agents/rules/changelog-and-release-governance.md`](./.agents/rules/changelog-and-release-governance.md) — branch from `develop` via PRs (no direct pushes to `develop`/`main`), record user-facing `feat`/`fix`/`security` changes under `## [Unreleased]` keeping `CHANGELOG.md` === `extension/CHANGELOG.md` (skip internal `ci`/`test`/`chore`/`.agents/` noise), and bump versions exclusively via `node scripts/release.mjs <version>` during release promotion.
- **On-Demand PR Creation & Subagent Review Loop (Load ONLY When Creating/Updating a PR):** [`.agents/rules/pr-creation-and-review-loop.md`](./.agents/rules/pr-creation-and-review-loop.md) — **do NOT load during normal coding, debugging, or testing**; read strictly on demand when opening or updating a Pull Request (fast-paths pure non-code/docs PRs, or runs fresh-subagent `ag-switcher-pr-review` verification, parent-thread finding adjudication, and iterative fix/re-review convergence on code/config PRs).

Skill catalog (8 pure-Markdown skills):

- **UI/UX, Figma & Native/Webview Surfaces** -> `.agents/skills/ag-switcher-ux-webview/SKILL.md`
  - Enforces Macro-UX/IA before Micro-UI, *Quiet Operate Minimalism* 2-Tab design, Narrow Sidebar `240px–360px` budget (zero horizontal tablist scroll), dynamic collection caps (`<= 3–4` + `+N`), 100% VS Code Theme Parity (`Dark/Light/HC`), and Accessibility.
- **Extension Host, Sidecar IPC, Lifecycle & Webview Security** -> `.agents/skills/ag-switcher-architecture/SKILL.md`
  - Enforces lazy activation (no `"*"`), slim `esbuild` + `tsc --noEmit`, zero `Disposable` / timer leaks, `execFile`/`spawn` + `stdin` IPC contract, strict Webview CSP (`nonce` + `localResourceRoots` + typed `postMessage` + `getState`/`setState`), and `SecretStorage` hygiene.
- **Rust Core Sidecar, Hub Hot-Reconnect, Vault & Systems Security** -> `.agents/skills/ag-switcher-rust-core/SKILL.md`
  - Enforces Per-Window Adaptive Hub Switch & Staggered Active-Cascade Resume (`hub_rpc`, `cascade_resume`), `agsv3:` HKDF + AES-256-GCM AAD + `.vault.lock` anti-resurrection, bundled `rusqlite`/`prost`/Keyring safety, `spawn_blocking` isolation, and zero-panic/zero-secret Rust discipline.
- **Test-Case, Ad-Hoc Chaos & 3-OS Auto/Manual Triage Architect** -> `.agents/skills/ag-switcher-test-cases/SKILL.md`
  - Distilled from `qaskills` (`SFDPOT`, `FEW HICCUPPS`, Boundary Value Analysis) & `microsoft/vscode`: generates exhaustive test matrices from a Stage 0 100% Finite Code-Registry & State×Surface Inventory across 8 project-specific Ad-hoc Chaos Tours (incl. Closed-Loop Recovery & Hybrid Seam Parity) on Windows/Linux/macOS, and classifies every case into `[AI-UNIT-PROPTEST]`, `[AI-E2E-IDE]`, `[AI-E2E-LIVE]`, or `[HUMAN-MANUAL]`.
- **Post-Code Deep Unit Testing, Property Fuzzing & Safe Test Migration** -> `.agents/skills/ag-switcher-unit-testing/SKILL.md`
  - Distilled from `trailofbits/skills` (`property-based-testing`, `harness-writing`) & `obra/superpowers`: enforces 100% diff-branch coverage, full-loop Trigger -> Controller -> real Sidecar seam coverage (`Zero Mocked-Middle`), `proptest` invariants, loopback/tempdir sandbox isolation, safe test updates when logic changes (zero assertion weakening), and `RED -> GREEN` anti-tautology proof.
- **Real-VS-Code Sandbox Playwright E2E & 3-OS Evidence Testing** -> `.agents/skills/ag-switcher-e2e-testing/SKILL.md`
  - Distilled from `cline/cline` (`_electron.launch` + `@vscode/test-electron`) & `microsoft/vscode`: drives real off-screen VS Code Electron Workbench + nested `vscode-webview://` iframes + `FakeAgyHub` (`Case 1` active cascade resume & `Case 2` idle `GetAuthStatus`) + optional Live Free-Google-Account rotation strictly isolated under `AG_SWITCHER_SANDBOX_ROOT`.
- **QA, Debugging, CI/VSIX Audit & Dev Leader Code Review** -> `.agents/skills/ag-switcher-qa-and-review/SKILL.md`
  - Enforces Verification-Before-Completion, 4-phase Systematic Debugging (3-fix stop rule), Mandatory Dirty Stress Fixtures (`extension/test/run-qa.mjs` Headless Chromium + Mock Host across `240px`/`600px`, 4 themes, 30+ dupes, 150-char strings), CI/VSIX supply-chain checks, and automatic merge-blocking gates.
- **Community PR Triage, Distilled Knowledge-Rule Audit & Post-Patch Validation** -> `.agents/skills/ag-switcher-pr-review/SKILL.md`
  - Distilled from `trailofbits/skills`, `getsentry/skills`, `github/awesome-copilot`, `microsoft/rust-guidelines`, and `microsoft/vscode`: enforces read-only malware/config-poisoning pre-flight, 57 source-cited Knowledge Rules (including UT failure, assertion-sabotage, fake-green, hybrid-seam & Playwright E2E coverage detection `TST-001..007`, `develop`-branch & dual-changelog governance) + `fp-check`, `spec-to-code-compliance` + `post-patch-validation` (`PPV_REACHED` + cross-branch UT proof + variant E2E sandbox tests), deterministic `100-point` scoring, and `[AI Review]` GitHub commenting.

---

## 3. Supply-Chain & Verification Discipline

- **100% Pure Markdown Skills Only:** Never run `npx skills add` or pull executable scripts/binaries from third-party skill registries (e.g., `skills.sh`). Every skill under `.agents/skills/` must contain `.md` files only (`SKILL.md <= 150` lines).
- **Mandatory Local Verification Commands (Fresh Output Required Before Claims / Pre-Push Gate):**
  - One-Time Local Git Pre-Push Hook Setup (Zero-Dependency, `SUP-001` Safe): `node scripts/setup-hooks.mjs`
  - Unified Pre-Push & Full Verification Gate: `node scripts/verify-pre-push.mjs --full`
  - Extension Typecheck, Bundle & QA Suite: `cd extension && npm run typecheck && npm run compile && npm test`
  - Real-VS-Code Sandbox Playwright E2E Suite: `cd extension && npm run typecheck:e2e && npm run test:e2e`
  - Rust Core Fmt, Clippy & Tests: `cd core && cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test`
  - Full Local Build: `node scripts/build-local.mjs`
