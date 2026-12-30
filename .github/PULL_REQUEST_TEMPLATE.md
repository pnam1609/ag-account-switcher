## Summary

<!-- Briefly describe what this PR changes and why. Link related issues: Closes #123 -->

## Type of Change

- [ ] Bug fix (non-breaking change fixing an issue)
- [ ] Feature (non-breaking change adding functionality)
- [ ] Refactor / Cleanup (no behavioral change)
- [ ] Documentation / CI / Packaging

## Verification (Fresh Output Required)

Paste or confirm the exact commands you ran locally:

- [ ] `cd core && cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test`
- [ ] `cd extension && npm run typecheck && npm run compile -- --production`
- [ ] `cd extension && npm test` *(QA & Dirty Stress Suite)*

## Quality & Security Checklist

- [ ] **License Compliance (`MIT`):** All code, dependencies, and assets are original or permissively licensed (`MIT` / `Apache-2.0` / `BSD` / `ISC`).
- [ ] **Zero Secret Leakage:** No raw OAuth tokens or refresh tokens appear in `argv`, `stdout`, `OutputChannel`, tooltips, or Webview DOM.
- [ ] **Strict IPC & CSP:** Uses `execFile`/`spawn` (`shell: false`), zero `'unsafe-inline'` in Webviews, and `isTrusted = false` on tooltips.
- [ ] **4-Theme & `240px` UI Parity** *(if UI changed)*: Uses 100% `var(--vscode-*)` tokens across Dark, Light, HC Dark, and HC Light with zero horizontal scroll at `240px`.
- [ ] **Lifecycle Hygiene:** All new VS Code listeners, watchers, timers, and child processes are registered as `Disposable`.
- [ ] **Docs & Dual-Changelog Sync:** Targeted `develop` without bumping `"version"` in `extension/package.json` or `core/Cargo.toml`; for user-facing changes, updated `## [Unreleased]` identically in **both** `CHANGELOG.md` and `extension/CHANGELOG.md` (plus `README.md` / `docs/*` if commands or settings changed).
