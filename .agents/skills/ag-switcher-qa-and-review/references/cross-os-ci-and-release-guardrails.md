# Cross-OS CI, Portability, Headless QA & Release Guardrails

Proactive 6-category cross-platform engineering rules for **Windows (`windows-latest`), Linux (`ubuntu-latest`), and macOS (`macos-15`)** across GitHub Actions, Node/TS scripts, Rust `#[cfg]` builds, Headless Chromium CDP tests, and 6-target + Universal VSIX releases. Load **only** when editing `.github/workflows/*.yml`, `scripts/*.mjs`, `extension/test/run-qa.mjs`, or diagnosing cross-OS CI failures.

---

## 1. GitHub Actions Runner Lifecycle, Shell Portability, macOS Slots & Deduplication

- **Never pin retired runners or deprecated Node 20 actions:** Verify GitHub Actions runner retirement dates before keeping pinned labels (`macos-12`, `macos-13`, `macos-14`, `ubuntu-20.04`, `windows-2019` are banned -> use `macos-15`, `ubuntu-latest`, `windows-latest`), pin **every** non-local GitHub Actions `uses:` (including `actions/*`) to a full **40-character commit SHA** on official `using: node24` releases, and set `package-manager-cache: false` on privileged `actions/setup-node` jobs that do not need npm caching.
- **Always set `shell: bash` for POSIX syntax on Windows-capable jobs:** `windows-latest` defaults to PowerShell (`pwsh`), where POSIX `${VAR}` (`"${VSCE_CLI}"`), `set -euo pipefail`, `chmod`, `rm -rf`, `mkdir -p`, `export VAR=`, `VAR=...`, and `shopt` fail at runtime (`The variable '$VSCE_CLI' cannot be retrieved`). Any `run:` step on a Windows-capable job using POSIX syntax MUST declare `shell: bash` (or job-level `defaults.run.shell: bash`).
- **Zero untrusted expression injection in `run:`:** Never interpolate `${{ github.event.*.(title|body|name|email|message) }}` or `${{ github.head_ref }}` directly inside `run:` blocks; always bind values via `env:` and double-quote `"${VAR}"` inside `shell: bash`.
- **Eliminate wasted macOS runner slots (15-min queue timeout protection):**
  - GitHub cancels queued macOS jobs after **15 minutes** without a runner, and Free/Pro/Team accounts are capped at **5 concurrent macOS jobs** account-wide.
  - Keep `Extension & QA` strictly on `[ubuntu-latest, windows-latest]` (never consume a macOS runner for a job that skips macOS browser tests).
  - In `release-vsix.yml`, build both `darwin-arm64` (`aarch64-apple-darwin`) and `darwin-x64` (`x86_64-apple-darwin`) sequentially inside **one shared `build-macos-vsix` job** on a single `macos-15` runner (`targets: aarch64-apple-darwin,x86_64-apple-darwin`).
- **Safe `concurrency` isolation + `preflight` Push/PR deduplication:**
  - In `ci.yml`, keep `- develop` under `on.push.branches` (so direct pushes without an open PR still run CI), isolate PR checks via `group: ${{ github.workflow }}-${{ github.event.pull_request.number || github.ref }}` (`cancel-in-progress: ${{ github.ref != 'refs/heads/main' }}`), and gate `rust` & `extension` on a lightweight `preflight` job (`ubuntu-latest`, no checkout, `pull-requests: read`) that sets `should_run=false` when `EVENT_NAME=push`, `REF_NAME=develop`, and an open PR already exists for `${OWNER}:develop` (failing open to `should_run=true` on transient API error).
  - In `release-vsix.yml`, set `concurrency: { group: release-${{ github.ref }}, cancel-in-progress: false }` so tag publishes never abort midway.

---

## 2. Paths, Case-Sensitivity, Filenames & Line Endings (Windows vs POSIX)

- **Portable path construction:** Never concatenate filesystem paths with hardcoded `/` or `\` in Node/TS (`path.join` / `path.resolve` / `path.relative`) or Rust (`PathBuf::join`). When converting Windows drive/UNC paths (`C:\...`, `\\wsl$\...`) to URIs, always use `pathToFileURL` / `vscode.Uri.file`.
- **Linux case-sensitive imports & asset paths:** Windows (NTFS) and macOS (default APFS) are case-insensitive, so `import './CoreClient'` resolves `coreClient.ts` locally and fails on `ubuntu-latest`. Every relative import across `extension/src/**/*.ts` and `scripts/*.mjs` (and every relative Markdown link inside `.agents/`) MUST match exact on-disk casing.
- **Windows forbidden filename characters:** Never emit `:`, `*`, `?`, `"`, `<`, `>`, `|`, or trailing dots/spaces in generated files, backup names, temp paths, or CI artifacts (e.g., sanitize `:` in ISO timestamps like `2026-01-01T12:00:00Z` before writing to disk).
- **CRLF-safe line parsing:** Windows Git checkouts may use `\r\n`. Always split text files with `.split(/\r?\n/)` in Node/TS (`scripts/*.mjs`, `extension/src/**`) and `.lines()` in Rust — never raw `.split('\n')`, which leaves trailing `\r` and breaks regex anchors (`^...$`) and exact version/header checks.

---

## 3. Processes, File Locking & Executable Permissions

- **Binary extensions & execute bits:** Always branch `.exe` on Windows (`ag-switcher-core.exe`) vs extensionless + `chmod +x` (`0o755`) on Linux/macOS (`ag-switcher-core`), preserving executable permissions before `vsce package`.
- **Windows mandatory file locks (`EBUSY` / `EPERM`):** Open handles (SQLite WAL/SHM, child sidecars, Chromium user-data locks) block `rmSync` / `rename` on Windows while succeeding on POSIX. Always close DB handles and await child exit before cleanup, and pass `{ recursive: true, force: true, maxRetries: 3 }` when deleting temp dirs.
- **Safe cross-OS subprocess spawning:** Always use `execFile`/`spawn` with explicit `argv` arrays (never `exec()` or `shell: true` with user data); set `windowsHide: true` (Node) / `CREATE_NO_WINDOW` under `#[cfg(target_os = "windows")]` (Rust) to prevent console flash; never assume POSIX `SIGTERM` graceful-shutdown behavior on Windows.

---

## 4. Cross-OS Rust `#[cfg(target_os = ...)]` Clippy & 6-Target Bundled Linking

- **Host Clippy is blind to foreign `#[cfg]` blocks:** Running `cargo clippy --all-targets -- -D warnings` on Windows does **NOT** compile or lint `#[cfg(target_os = "macos")]` or `#[cfg(target_os = "linux")]` modules (`targets/keyring_store.rs`, `targets/runtime_probe.rs`, `utils/clipboard.rs`, `targets/wsl_bridge.rs`).
- **Mandatory foreign-`#[cfg]` audit before pushing:** Whenever editing code inside any `#[cfg(target_os = "...")]` or `#[cfg(unix)]` / `#[cfg(windows)]` block, explicitly inspect for:
  - `clippy::collapsible_str_replace` (combine `.replace('\r', "").replace('\n', "")` into `.replace(['\r', '\n'], "")`).
  - `clippy::needless_return` (omit trailing `return Ok(());` at block end).
  - `unused_imports`, `dead_code`, and `#[cfg]`-mismatched imports (keep `std::os::windows::process::CommandExt` / `CREATE_NO_WINDOW` strictly `#[cfg(target_os = "windows")]`-gated).
- **6-Target pure-Rust / bundled linking (`win32-{x64,arm64}`, `darwin-{arm64,x64}`, `linux-{x64,arm64}`):**
  - Keep `rusqlite` (`bundled`) and `reqwest` (`rustls-tls`, `default-features = false`) free of system OpenSSL/SQLite dynamic links.
  - Clean `rm -f extension/*.vsix` between sequential platform packages on a shared runner so `upload-artifact` never mixes targets.

---

## 5. Ubuntu 24.04 AppArmor & Windows Headless Chromium `@container` / High Contrast Parity

- **Required Headless Chromium CI launch flags (Linux AppArmor + Windows Server `WindowOcclusionTrackerWin`):** Always pass `--headless=new`, `--no-sandbox`, `--disable-setuid-sandbox`, `--disable-dev-shm-usage`, `--disable-gpu`, `--disable-extensions`, `--disable-background-networking`, `--disable-renderer-backgrounding`, `--disable-backgrounding-occluded-windows`, `--disable-background-timer-throttling`, `--disable-ipc-flooding-protection`, `--run-all-compositor-stages-before-draw`, `--disable-sync`, `--mute-audio`, `--force-color-profile=srgb`. On Ubuntu 24.04 these prevent AppArmor / `/dev/shm` hangs; on monitorless `windows-latest` Azure VMs they prevent `WindowOcclusionTrackerWin` from marking the off-screen Win32 `HWND` occluded under CPU load and skipping compositor style/layout lifecycle phases across `requestAnimationFrame`.
- **Browser discovery & deterministic CDP:** Check `CHROME_BIN` / `CHROME_PATH` first; on Linux prioritize `/usr/bin/google-chrome` and `/usr/bin/google-chrome-stable` **ahead** of snap `/usr/bin/chromium`. Bind an OS-assigned free port (`server.listen(0)`), capture browser `stderr` (up to 4 KB), allow `>= 20s` startup budget with early exit on `proc.exitCode !== null`, fall back to `PUT /json/new?about:blank`, and call `Emulation.setEmulatedMedia({ features: [{ name: 'forced-colors', value: 'none' }] })`.
- **4-Layer Deterministic Live Theme-Switch Contract (Eliminates Chromium Blink `PropertyRegistry` + `MatchedPropertiesCache` Flakes Forever):**
  1. **FORBID `@property` & Split Per-Theme Rules in `extension/media/sidebar.css`:** **NEVER** add `@property --ag-*` declarations to `media/*.css`! Earlier skill guidance mistakenly recommended `@property`, which actually **caused** the bug: when Blink's `PropertyRegistry` is non-empty, `MatchedPropertiesCache` intermittently reuses cached non-inherited `backgroundColor` (`rgb(37, 37, 38)` / `rgb(0, 0, 0)`) on elements whose matched `CSSStyleRule*` vector (`MatchResult`) is unchanged, even after `InheritedVariables` (`--vscode-sideBar-background: #f3f3f3`) updates on the very same element! Keep 0 `@property` blocks, define 4 separate un-grouped rule blocks (`html.vscode-dark, body.vscode-dark`, `html.vscode-light, body.vscode-light`, `html.vscode-high-contrast, body.vscode-high-contrast`, `html.vscode-high-contrast-light, body.vscode-high-contrast-light`) plus separate HC Dark vs HC Light token blocks so `MatchResult` always changes across themes, and explicitly zero out `.tier-pill.tier-*` backgrounds in HC.
  2. **CSP-Safe `body.ag-theme-recalc` `LayoutObject` Reattach + Live Re-Render (`extension/src/webview/main.ts`):** Empirical DOM diagnostics proved that when `<html>` and `<body>` share root viewport background propagation alongside `#app.ag-root` (`container-type: inline-size`), Chromium Blink updates `getComputedStyle(body).getPropertyValue('--vscode-sideBar-background')` and `getComputedStyle(html).backgroundColor` while leaving `document.body`'s `LayoutBox` `ComputedStyle` holding the previous theme's `BackgroundData` until `document.body`'s `LayoutObject` is detached and reattached! Therefore `webview/main.ts` observes `document.body` (`class` + `data-vscode-theme-kind`) via `MutationObserver`, mirrors `vscode-*` classes onto `<html>` & `#app.ag-root`, toggles `document.body.classList.add('ag-theme-recalc'); void document.documentElement.offsetHeight; document.body.classList.remove('ag-theme-recalc');` (`body.ag-theme-recalc { display: none; }` — zero inline `style`, 100% strict CSP compliant!), calls `renderApp()` under `html.ag-theme-switching`, and restores focus/scroll.
  3. **Atomic `:root` RuleSet Swap in `run-qa.mjs` (`applyThemeInPage`):** Never combine a static `<style>html.<theme>` block with inline `rootStyle`/`bodyStyle.setProperty()` loops. Maintain a single `<style id="vscode-theme-tokens">:root { ... }</style>` tag, update `styleEl.textContent` atomically, set `className` + `dataset.vscodeThemeKind`, **`await Promise.resolve()` so `MutationObserver` (`syncRootThemeClass` + `renderApp()`) runs BEFORE synchronous `offsetHeight`/`getComputedStyle` flushes**, and then await double `requestAnimationFrame`.
  4. **Executable Suite A Gate (`run-qa.mjs`):** Markdown skills are passive and are skipped on Rust-only PRs due to `skill-routing.md` (`1–2` skills max). Suite A statically enforces `0` `@property` declarations, 4 distinct per-theme CSS blocks, anti-occlusion Chromium flags, `#vscode-theme-tokens` atomic `:root` stylesheet, `0` `bodyStyle.setProperty`, `MutationObserver` live `renderApp()`, and HC `.tier-pill.tier-ultra` override — paired with a 20-transition 4-theme Suite B churn test on every `npm test`.

---

## 6. Multi-OS Release Automation & Automated Local Static Gate (`run-qa.mjs` Suite A)

- **Workflow display title (`run-name:`):** Always define top-level `run-name:` in `.github/workflows/release-vsix.yml` (`Release vX.Y.Z` on `refs/tags/v*`, `Dry-Run Build (<ref>) by @<actor>` on `workflow_dispatch`) so release runs never display the last commit message instead of the release tag.
- **Atomic version & dual-changelog parity:** Follow [changelog-and-release-governance.md](../../../rules/changelog-and-release-governance.md) — `extension/package.json`, `core/Cargo.toml`, and Git tag `v<version>` MUST match (`validate-tag` gate); update via `node scripts/release.mjs <version>` and keep `CHANGELOG.md` identical to `extension/CHANGELOG.md`.
- **Exact SemVer section extraction (`scripts/extract-release-notes.mjs`):** Match exact Keep a Changelog headers (`## [<version>]` / `## <version>` followed by whitespace or EOL) so `1.0.0` never matches `1.0.0-beta.1`, emit `notes_path=` (empty when absent) so `softprops/action-gh-release` (`body_path` + `generate_release_notes: true`) falls back safely, and dry-run via `workflow_dispatch` after workflow edits before pushing a `v*` tag.
- **Automated local enforcement (`npm test` -> Suite A):** `extension/test/run-qa.mjs` automatically enforces on every run:
  1. `.github/workflows/*.yml`: 40-char SHA pinning on all `uses:`, zero retired runners, mandatory `shell: bash` on Windows-capable jobs using POSIX syntax, and zero untrusted expression interpolation inside `run:`.
  2. `.agents/`: 100% `.md` files, `<= 8` skills, every `SKILL.md <= 150` lines, and exact case-sensitive verification of every relative `.md` link.
  3. `extension/src/**/*.ts` & `scripts/*.mjs`: exact case-sensitive on-disk resolution of all relative imports.
  4. `scripts/*.mjs`: zero raw `.split('\n')` (must use `/\r?\n/`).
  5. `CHANGELOG.md` === `extension/CHANGELOG.md` parity and presence of the `## [Unreleased]` header.
