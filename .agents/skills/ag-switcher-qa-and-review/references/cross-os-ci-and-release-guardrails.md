# Cross-OS CI, Portability, Headless QA & Release Guardrails

Proactive 6-category cross-platform engineering rules for **Windows (`windows-latest`), Linux (`ubuntu-latest`), and macOS (`macos-15`)** across GitHub Actions, Node/TS scripts, Rust `#[cfg]` builds, Headless Chromium CDP tests, and 6-target + Universal VSIX releases. Load **only** when editing `.github/workflows/*.yml`, `scripts/*.mjs`, `extension/test/run-qa.mjs`, or diagnosing cross-OS CI failures.

---

## 1. GitHub Actions Runner Lifecycle, Shell Portability, macOS Slots & Deduplication

- **Never pin retired runners or deprecated Node 20 actions:** Verify GitHub Actions runner retirement dates before keeping pinned labels (`macos-12`, `macos-13`, `macos-14`, `ubuntu-20.04`, `windows-2019` are banned -> use `macos-15`, `ubuntu-latest`, `windows-latest`), pin **every** third-party `uses:` to a full **40-character commit SHA** on official `using: node24` releases, and set `package-manager-cache: false` on privileged `actions/setup-node` jobs that do not need npm caching.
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

- **Host Clippy is blind to foreign `#[cfg]` blocks:** Running `cargo clippy --all-targets -- -D warnings` on Windows does **NOT** compile or lint `#[cfg(target_os = "macos")]` or `#[cfg(target_os = "linux")]` modules (`keyring.rs`, `process.rs`, `clipboard.rs`, `wsl.rs`).
- **Mandatory foreign-`#[cfg]` audit before pushing:** Whenever editing code inside any `#[cfg(target_os = "...")]` or `#[cfg(unix)]` / `#[cfg(windows)]` block, explicitly inspect for:
  - `clippy::collapsible_str_replace` (combine `.replace('\r', "").replace('\n', "")` into `.replace(['\r', '\n'], "")`).
  - `clippy::needless_return` (omit trailing `return Ok(());` at block end).
  - `unused_imports`, `dead_code`, and `#[cfg]`-mismatched imports (keep `std::os::windows::process::CommandExt` / `CREATE_NO_WINDOW` strictly `#[cfg(target_os = "windows")]`-gated).
- **6-Target pure-Rust / bundled linking (`win32-{x64,arm64}`, `darwin-{arm64,x64}`, `linux-{x64,arm64}`):**
  - Keep `rusqlite` (`bundled`) and `reqwest` (`rustls-tls`, `default-features = false`) free of system OpenSSL/SQLite dynamic links.
  - Clean `rm -f extension/*.vsix` between sequential platform packages on a shared runner so `upload-artifact` never mixes targets.

---

## 5. Ubuntu 24.04 AppArmor & Windows Headless Chromium `@container` / High Contrast Parity

- **Required Linux CI launch flags:** Always pass `--headless=new`, `--no-sandbox`, `--disable-setuid-sandbox`, `--disable-dev-shm-usage`, `--disable-gpu`, `--disable-extensions`, `--disable-background-networking`, `--disable-sync`, `--mute-audio`, `--force-color-profile=srgb` so Ubuntu 24.04 AppArmor unprivileged user-namespace restrictions and small `/dev/shm` never hang Chrome or leave orphan `chrome_crashpad_handler` processes.
- **Browser discovery & deterministic CDP:** Check `CHROME_BIN` / `CHROME_PATH` first; on Linux prioritize `/usr/bin/google-chrome` and `/usr/bin/google-chrome-stable` **ahead** of snap `/usr/bin/chromium`. Bind an OS-assigned free port (`server.listen(0)`), capture browser `stderr` (up to 4 KB), allow `>= 20s` startup budget with early exit on `proc.exitCode !== null`, fall back to `PUT /json/new?about:blank`, and call `Emulation.setEmulatedMedia({ features: [{ name: 'forced-colors', value: 'none' }] })`.
- **Windows HC `@container` stale border & tint fix:**
  - In `extension/media/sidebar.css`: register ALL dynamic inherited theme color tokens (`--ag-border-subtle`, `--ag-border-strong`, `--ag-focus`, `--ag-hero-*`, `--ag-tier-*-bg`, `--ag-tier-*-border`, `--ag-tier-*-fg`, `--ag-menu-selected-bg`) via typed `@property` (`syntax: '<color>'; inherits: true; initial-value: transparent;`) — zero raw hex/rgb literals — and mirror `body.vscode-*` onto `#app.ag-root` (`syncRootThemeClass()` in `webview/main.ts`) so Blink's `@container` (`container-type: inline-size`) subtree cache always invalidates on live theme switches. Scope HC overrides on `html.vscode-high-contrast` / `body.vscode-high-contrast` / `.ag-root.vscode-high-contrast` (`forced-color-adjust: none`, `var(--vscode-contrastBorder, var(--vscode-widget-border))`).
  - In `extension/test/run-qa.mjs`: update inline `--vscode-*` properties on `document.documentElement.style` (removing stale tokens when leaving HC), flush layout across `documentElement`, `body`, `#app`, `.hero-card` before `waitFrames()`, and assert exact `bodyBg` per theme.

---

## 6. Multi-OS Release Automation & Automated Local Static Gate (`run-qa.mjs` Suite A)

- **Workflow display title (`run-name:`):** Always define top-level `run-name:` in `.github/workflows/release-vsix.yml` (`Release vX.Y.Z` on `refs/tags/v*`, `Dry-Run Build (<ref>) by @<actor>` on `workflow_dispatch`) so release runs never display the last commit message instead of the release tag.
- **Atomic version & dual-changelog parity:** Follow [changelog-and-release-governance.md](../../../rules/changelog-and-release-governance.md) — `extension/package.json`, `core/Cargo.toml`, and Git tag `v<version>` MUST match (`validate-tag` gate); update via `node scripts/release.mjs <version>` and keep `CHANGELOG.md` identical to `extension/CHANGELOG.md`.
- **Exact SemVer section extraction (`scripts/extract-release-notes.mjs`):** Match exact Keep a Changelog headers (`## [<version>]` / `## <version>` followed by whitespace or EOL) so `1.0.0` never matches `1.0.0-beta.1`, emit `notes_path=` (empty when absent) so `softprops/action-gh-release` (`body_path` + `generate_release_notes: true`) falls back safely, and dry-run via `workflow_dispatch` after workflow edits before pushing a `v*` tag.
- **Automated local enforcement (`npm test` -> Suite A):** `extension/test/run-qa.mjs` automatically enforces on every run:
  1. `.github/workflows/*.yml`: 40-char SHA pinning on all `uses:`, zero retired runners, mandatory `shell: bash` on Windows-capable jobs using POSIX syntax, and zero untrusted expression interpolation inside `run:`.
  2. `.agents/`: 100% `.md` files, `<= 5` skills, every `SKILL.md <= 150` lines, and exact case-sensitive verification of every relative `.md` link.
  3. `extension/src/**/*.ts` & `scripts/*.mjs`: exact case-sensitive on-disk resolution of all relative imports.
  4. `scripts/*.mjs`: zero raw `.split('\n')` (must use `/\r?\n/`).
  5. `CHANGELOG.md` === `extension/CHANGELOG.md` parity and presence of the `## [Unreleased]` header.
