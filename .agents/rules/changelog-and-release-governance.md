---
description: >-
  Branching, Dual-Changelog (`CHANGELOG.md` === `extension/CHANGELOG.md`), and
  atomic SemVer release governance for AG Account Switcher from v1.0.0 onward.
---

# Changelog, Branching & Release Governance Rules

These rules apply across **all** coding, QA, and review tasks — regardless of which domain skill is loaded.

---

## 1. Branch & PR Flow (Post-`v1.0.0`)

- **Never push directly to `develop` or `main`:** Always cut a scoped topic branch from `develop` (`feat/*`, `fix/*`, `docs/*`, `chore/*`, `ci/*`) and open a Pull Request targeting **`develop`**.
- **Never bump `"version"` on feature/fix PRs targeting `develop`:** `extension/package.json`, `extension/package-lock.json`, and `core/Cargo.toml` version numbers stay untouched until an intentional release PR (`release/*` or `develop -> main`).

---

## 2. Dual-Changelog Rules (`CHANGELOG.md` & `extension/CHANGELOG.md`)

Both root `CHANGELOG.md` (GitHub + automated GitHub Release notes) and `extension/CHANGELOG.md` (packaged `.vsix` Marketplace / Open VSX Changelog tab) MUST follow **Keep a Changelog**:

1. **When to add entries (User-Facing Changes):**
   - Any PR targeting `develop` that changes end-user behavior (`feat`, `fix`, `security`, UI/UX, commands/settings, switching, vault/sync) MUST add concise, user-facing bullet(s) under **`## [Unreleased]`** using standard headings (`### Added`, `### Changed`, `### Deprecated`, `### Removed`, `### Fixed`, `### Security` — omit empty headings).
   - Never invent dated version headers (e.g., `## [1.0.1] - YYYY-MM-DD`) on `develop` PRs.
2. **When to omit entries (Internal-Only Changes):**
   - Purely internal changes (`ci`, `test`, `chore`, `refactor`, `.agents/` skills/rules, internal build tooling) that do **not** alter extension behavior MUST NOT add noise to `CHANGELOG.md` or `extension/CHANGELOG.md`.
3. **100% Dual-File Parity & Quality:**
   - Root `CHANGELOG.md` and `extension/CHANGELOG.md` MUST remain **identical** at all times (automatically enforced by `extension/test/run-qa.mjs` Suite A).
   - Write clear user-visible outcomes grounded in the actual code diff — zero raw commit dumps, internal file paths lists, exaggerated claims, or referral/UTM/self-promotional links.

---

## 3. Atomic Release Promotion (`develop -> main` & `v*` Tags)

When preparing a new release (`vX.Y.Z`):

1. Promote `## [Unreleased]` items into `## [X.Y.Z] - YYYY-MM-DD` (leaving an empty `## [Unreleased]` header at the top).
2. Run `node scripts/release.mjs <X.Y.Z>` to atomically synchronize `extension/package.json`, `extension/package-lock.json`, `core/Cargo.toml`, and `CHANGELOG.md -> extension/CHANGELOG.md`.
3. Merge the release PR (`develop -> main`), verify `main` CI is green, then push annotated tag `vX.Y.Z` so `.github/workflows/release-vsix.yml` (`Release vX.Y.Z`) builds all 6 platform VSIXs + Universal VSIX, extracts `## [X.Y.Z]` via `scripts/extract-release-notes.mjs`, and publishes the GitHub Release cleanly — which automatically triggers `.github/workflows/publish-marketplaces.yml` to verify `SHA256SUMS.txt` and publish independently to VS Code Marketplace (`publish-vscode`) and Open VSX (`publish-openvsx`).
