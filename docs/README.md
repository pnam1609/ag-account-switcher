# AG Account Switcher — Documentation Hub

Welcome to the documentation for **AG Account Switcher** (`ag-account-switcher`), an open-source (**MIT**) VS Code & Antigravity IDE extension powered by a cross-platform Rust core sidecar (`ag-switcher-core`).

---

## 1. Documentation Map by Audience

### For End Users (`docs/guides/`)
- **[Troubleshooting, Platform Setup & FAQ](./guides/troubleshooting-and-faq.md)** — Resolving macOS Keychain prompts, Linux `libsecret` vs. headless SSH `0600` fallback, `agy` CLI `Shared Server` zero-interrupt setup, Windows + WSL2 synchronization, re-verifying blocked sessions, portable backups, and safe diagnostic logging.
- **[Marketplace Quick Start & Settings (`extension/README.md`)](../extension/README.md)** — Installing the extension, native VS Code Get Started walkthrough, capturing or signing in to accounts, 1-click Zero-Interrupt switching, Auto-Switch configuration, and all `17` `AG Switcher:` commands + `12` application-scoped settings.

### For Contributors & System Architects (`docs/architecture/`)
- **[System Architecture Overview](./architecture/overview.md)** — Hybrid TypeScript Extension Host ↔ Rust Sidecar IPC (`execFile --json` + `stdin`), Per-Window Adaptive Hub Switch (`Case 1` active cascade auto-resume vs. `Case 2` idle `GetAuthStatus` in-place), offline-only SQLite `state.vscdb` safety, cross-process `.vault.lock`, and conversation catalog indexing.
- **[External Interoperability & Sidecar CLI Protocol](./architecture/interop-protocol.md)** — Google OAuth2 tracks (`standard`, `unified`, `gcp`), CloudCode quota endpoints, `go-keyring` & `~/.gemini/*` slot contracts, `prost` Protobuf `ItemTable` schema, and the 15 `ag-switcher-core --json` CLI commands.
- **[UI / UX Design System (v2.3 Quiet Operate Minimalism)](./architecture/ui-design-system.md)** — Figma master links, 4-theme `var(--vscode-*)` semantic & chart token matrix, `240px` narrow sidebar responsive rules, native VS Code surfaces, and strict nonce CSP.
- **[Architecture Decision Records (`docs/architecture/adr/`)](./architecture/adr/README.md)** — Concise historical records explaining *why* core architectural trade-offs were chosen (`ADR-0001`..`ADR-0003`).

### For QA Engineers & Maintainers (`docs/engineering/`)
- **[Testing, Pre-Push Gate & 3-OS QA Guide](./engineering/testing-and-qa.md)** — 6-layer verification pyramid (`proptest` fuzzing, CLI contracts, real `CoreClient` IPC E2E, Headless Chromium CDP stress, Real-IDE Playwright E2E, 3-OS CI), local `.githooks/pre-push` setup, and the `qa-manual-doctor.mjs` pre-release smoke runbook.
- **[Modular QA Test-Case Suites (`docs/engineering/qa-suites/`)](./engineering/testing-and-qa.md#3-modular-feature-test-case-suites)** — Detailed feature & ad-hoc chaos specifications across 6 domain suites (`01-vault` through `06-webview`).
- **[Release & Publishing Pipeline](./engineering/release-and-publishing.md)** — 6-target + Universal `.vsix` packaging, `SHA256SUMS.txt` verification, atomic `scripts/release.mjs` SemVer promotion, and automated GitHub Releases + VS Code Marketplace + Open VSX publishing.

---

## 2. Community Issue, Feature Request & RFC Workflow

Following open-source best practices (`rust-analyzer`, `astral-sh/uv`, `biome`), dynamic workflow tracking lives on **GitHub** rather than inside Git commits, while permanent engineering knowledge flows into `docs/` and automated tests:

| Workflow Track | Entry Point | Process & Where Permanent Artifacts Land |
| :--- | :--- | :--- |
| **1. Support Questions & Setup Help** | **GitHub Discussions (`Q&A`)** | Consult [Troubleshooting & FAQ](./guides/troubleshooting-and-faq.md) first; recurring community answers are distilled back into `docs/guides/`. |
| **2. Confirmed Bug Reports** | **[Bug Report YAML Form](../.github/ISSUE_TEMPLATE/bug_report.yml)** | Triaged by area & OS (`Windows` / `Linux` / `macOS`) and assigned to a release Milestone -> fixed via PR targeting `develop` (`Fixes #ID`) with a mandatory `RED -> GREEN` regression test in `core/tests/` or `extension/test/run-qa.mjs` + matching entry in `docs/engineering/qa-suites/` and `CHANGELOG.md`. |
| **3. Focused Enhancements** | **[Feature Request YAML Form](../.github/ISSUE_TEMPLATE/feature_request.yml)** | Evaluated against *Quiet Operate Minimalism* and the 6 Core Switcher Invariants -> labeled `accepted` (or `good first issue`) and implemented via PR targeting `develop`. |
| **4. Major Architectural Proposals (RFCs)** | **GitHub Discussions (`Ideas / RFC`)** | Debated openly before writing code -> once accepted and implemented, summarized as an immutable ~35-line ADR under [`docs/architecture/adr/`](./architecture/adr/README.md). |
| **5. Security Vulnerabilities** | **[GitHub Security Advisories](../SECURITY.md)** | Reported privately (never in public Issues), patched with regression + property-based tests, and disclosed responsibly after release. |
