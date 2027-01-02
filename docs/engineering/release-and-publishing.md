# Release & Publishing Guide

**AG Account Switcher** ships precompiled native `ag-switcher-core` binaries across **6 platform targets** — packaged as platform-specific `.vsix` extensions, a **Universal `.vsix`** bundle for offline or cross-platform installs, and **6 standalone CLI archives** (`ag-switcher-cli-<target>-<version>.zip` / `.tar.gz`) for CLI/Desktop-only workflows — backed by `SHA256SUMS.txt` checksums, **Sigstore / SLSA Build L3 provenance attestations**, and decoupled publishing to **GitHub Releases**, **VS Code Marketplace**, and **Open VSX**.

---

## 1. Supported Build Targets (6 Platforms + Universal + Standalone CLI)

| Target | Rust Target Triple | GitHub Actions Runner | Staged Extension Binary | Standalone CLI Archive |
| :--- | :--- | :--- | :--- | :--- |
| `win32-x64` | `x86_64-pc-windows-msvc` | `windows-latest` | `extension/bin/ag-switcher-core.exe` | `ag-switcher-cli-win32-x64-<ver>.zip` |
| `win32-arm64` | `aarch64-pc-windows-msvc` | `windows-latest` | `extension/bin/ag-switcher-core.exe` | `ag-switcher-cli-win32-arm64-<ver>.zip` |
| `darwin-arm64` | `aarch64-apple-darwin` | `macos-15` (shared single runner) | `extension/bin/ag-switcher-core` | `ag-switcher-cli-darwin-arm64-<ver>.tar.gz` |
| `darwin-x64` | `x86_64-apple-darwin` | `macos-15` (shared single runner, cross-target) | `extension/bin/ag-switcher-core` | `ag-switcher-cli-darwin-x64-<ver>.tar.gz` |
| `linux-x64` | `x86_64-unknown-linux-gnu` | `ubuntu-latest` | `extension/bin/ag-switcher-core` | `ag-switcher-cli-linux-x64-<ver>.tar.gz` |
| `linux-arm64` | `aarch64-unknown-linux-gnu` | `ubuntu-latest` + `gcc-aarch64-linux-gnu` | `extension/bin/ag-switcher-core` | `ag-switcher-cli-linux-arm64-<ver>.tar.gz` |
| `universal` *(fallback)* | All 6 triples combined | `ubuntu-latest` | `extension/bin/<platform>-<arch>/ag-switcher-core(.exe)` | — |

### Why Platform-Specific, Universal, and Standalone CLI Artifacts?
- **Platform-specific `.vsix` files** (~2–3 MB each) are published to **VS Code Marketplace** and **Open VSX** so editors download only the binary matching the user's OS and CPU architecture.
- The **Universal `.vsix`** contains all 6 binaries under `extension/bin/<platform>-<arch>/` and is attached to every **GitHub Release** for air-gapped or shared portable installations. `CoreClient.resolveBinaryPath()` checks `bin/<platform>-<arch>/` first, then `bin/`.
- **Standalone CLI archives (`ag-switcher-cli-*`)** package the same locked release binaries directly (with zero extra CI compile time) for headless servers, Antigravity Desktop (`AG App`), or `agy` CLI users who want `ag-switcher-core` without installing the VS Code extension.

---

## 2. Local Packaging & Verification

`@vscode/vsce` and `ovsx` are pinned in `extension/package.json` (`devDependencies`) and locked in `extension/package-lock.json` so packaging never downloads floating binaries at release time.

To build and package a platform-specific `.vsix` locally:

```bash
cd extension && npm ci --ignore-scripts && cd ..
node scripts/build-local.mjs --package
```

Verify the packaged archive contents before publishing (using the lockfile-pinned local `vsce`):

```bash
cd extension
npx --no-install vsce ls --no-dependencies
```

Confirm that:
- Only the 16 allowlisted runtime files are packaged: `package.json`, `package.nls.json`, `README.md`, `CHANGELOG.md`, `LICENSE`, `dist/extension.js`, `dist/webview.js`, `media/icon.png`, `media/icon.svg`, `media/ag-icons.woff`, `media/sidebar.css`, `media/explorer.css`, `media/walkthrough/01-connect-accounts.svg`, `media/walkthrough/02-proactive-autoswitch.svg`, `media/walkthrough/03-zero-interrupt-resume.svg`, and `bin/ag-switcher-core(.exe)` (or `bin/<platform>-<arch>/ag-switcher-core(.exe)` in Universal `.vsix`).
- `src/`, `test/`, `e2e/`, `node_modules/`, `.env*`, and `*.map` are excluded (enforced by default-deny `extension/.vscodeignore`).

---

## 3. Verifying Release Checksums (`SHA256SUMS.txt`) & SLSA Build Provenance

Every workflow run generates `SHA256SUMS.txt` covering all 6 platform `.vsix` files, the Universal `.vsix`, and all 6 standalone CLI archives (`ag-switcher-cli-*`). Tagged releases (`v*`) additionally publish cryptographic **Sigstore / SLSA Build L3 provenance attestations** via `actions/attest-build-provenance`.

### Verify Cryptographic SLSA Build Provenance (Recommended)

Using the [GitHub CLI (`gh`)](https://cli.github.com/):

```bash
gh attestation verify ag-account-switcher-linux-x64-1.1.0.vsix --owner pnam1609
gh attestation verify ag-switcher-cli-linux-x64-1.1.0.tar.gz --owner pnam1609
gh attestation verify SHA256SUMS.txt --owner pnam1609
```

### Verify SHA-256 Checksums

**Linux:**

```bash
sha256sum -c SHA256SUMS.txt --ignore-missing
```

**macOS:**

```bash
shasum -a 256 -c SHA256SUMS.txt
```

**Windows (PowerShell):**

```powershell
Get-FileHash .\*.vsix, .\ag-switcher-cli-* -Algorithm SHA256 | Format-Table Algorithm, Hash, Path -AutoSize
```

Compare each hash with the matching entry in `SHA256SUMS.txt`.

---

## 4. Automated CI/CD Release & Marketplace Publishing Pipelines

Building/releasing artifacts on GitHub and publishing to external marketplaces are cleanly decoupled into **two independent workflows** so a marketplace outage or expired token never breaks a GitHub Release or forces a 6-OS rebuild:

### Workflow 1 — Build & Create GitHub Release ([`.github/workflows/release-vsix.yml`](../../.github/workflows/release-vsix.yml))
Triggers on:
- Pushing a SemVer tag matching `v*` (e.g. `v1.0.0`, `v1.1.0`), or
- Manual `workflow_dispatch` (dry-run build producing all 7 VSIXs, 6 standalone CLI archives, and `SHA256SUMS.txt` as workflow artifacts without creating a GitHub Release or triggering marketplace publishing).

#### Stages
1. **`validate-tag` (Version & Changelog Preflight):** Verifies that the Git tag, `extension/package.json`, `core/Cargo.toml`, and `core/Cargo.lock` share the exact same SemVer version, confirms `CHANGELOG.md` === `extension/CHANGELOG.md`, and checks that `CHANGELOG.md` contains a non-empty `## [<version>]` section before any 6-platform build starts. Does **not** require `VSCE_PAT` or `OVSX_PAT`.
2. **`build-platform-vsix` (4 Windows/Linux jobs) + `build-macos-vsix` (1 shared `macos-15` job for `darwin-arm64` & `darwin-x64`):** Compiles `ag-switcher-core` with `cargo build --locked --release` (`opt-level = "s"`, `lto = true`, `codegen-units = 1`, `strip = true`, `panic = "abort"`), cleans `extension/bin/` before staging each target binary, runs `npm ci --ignore-scripts && npm run typecheck && npm run compile -- --production`, packages `--target <vsce_target>` via lockfile-pinned `npx --no-install vsce` (including `--pre-release` automatically for `-beta`/`-rc` tags), and uploads both the `.vsix` and raw binary.
3. **`build-universal-vsix`:** Downloads all 6 raw binaries into a clean `extension/bin/<target>/` layout, bundles the extension, and packages `<name>-universal-<version>.vsix` via `npx --no-install vsce`.
4. **`github-release` (`Checksums, Provenance & GitHub Release`):**
   - Downloads all 6 platform `.vsix` packages, the universal `.vsix`, and all 6 raw `core-bin-*` binaries.
   - Packages the 6 standalone CLI archives (`ag-switcher-cli-<target>-<version>.zip` for Windows and `.tar.gz` for macOS/Linux) into `release-assets/`.
   - Generates `SHA256SUMS.txt` covering all 7 `.vsix` packages and 6 standalone CLI archives.
   - Extracts the matching `## [<version>]` section from `CHANGELOG.md` into `release-assets/RELEASE_NOTES.md`.
   - Uploads the complete `release-bundle` artifact (`.vsix` files, `ag-switcher-cli-*`, `SHA256SUMS.txt`, and `RELEASE_NOTES.md`).
   - On `refs/tags/v*`:
     1. Generates **Sigstore / SLSA Build L3 provenance attestations** (`actions/attest-build-provenance`, scoped with job-level `id-token: write` and `attestations: write`) over every `.vsix`, `ag-switcher-cli-*`, and `SHA256SUMS.txt`.
     2. Creates the **GitHub Release** with extracted changelog notes, attaching all 7 `.vsix` files, all 6 standalone CLI archives, and `SHA256SUMS.txt`.

### Workflow 2 — Publish Marketplaces ([`.github/workflows/publish-marketplaces.yml`](../../.github/workflows/publish-marketplaces.yml))
Triggers via:
- **Automatic (`workflow_run`):** Fires immediately after `Build & Release Multi-OS VSIX` succeeds on a same-repo `v*` tag push. *(GitHub Actions evaluates `workflow_run` workflows from the default branch `main`, matching our `develop -> main` release promotion order.)*
- **Manual (`workflow_dispatch`):** Run anytime from **GitHub Actions → Publish Marketplaces → Run workflow** with optional `tag` (e.g. `v1.1.0`; defaults to the latest non-draft GitHub Release) and independent `publish_vscode` / `publish_openvsx` checkboxes.

#### Stages
1. **`resolve-release`:** Resolves and SemVer-validates the target GitHub Release tag and confirms it is not a draft.
2. **`publish-vscode` (Independent Job — VS Code Marketplace):** Checks out the immutable release tag, installs lockfile-pinned `vsce` via `npm ci --ignore-scripts` (with zero marketplace secrets in that step's `env:`), downloads the `.vsix` assets and `SHA256SUMS.txt` directly from the GitHub Release, verifies `sha256sum -c SHA256SUMS.txt --ignore-missing` and confirms every selected `.vsix` is listed in `SHA256SUMS.txt`, and publishes all 6 platform `.vsix` files via `npx --prefix extension --no-install vsce publish` using `VSCE_PAT` from `env:` (zero `--pat` argv flags) with `--skip-duplicate` and 3x transient-error retries (failing immediately on anchored HTTP `401`/`403` auth errors or VS Code Marketplace pre-release manifest constraints).
3. **`publish-openvsx` (Independent Job — Open VSX / Antigravity):** Checks out the immutable release tag, installs lockfile-pinned `ovsx` via `npm ci --ignore-scripts` (without secrets in `env:`), checks Open VSX `/api/-/settings` for active maintenance notices (sanitized single-line `::warning::`), downloads and verifies `SHA256SUMS.txt` from the GitHub Release, and publishes all 6 platform `.vsix` files **sequentially per VSIX** via `npx --prefix extension --no-install ovsx publish` using `OVSX_PAT` from `env:` (zero `-p` argv flags) with `--skip-duplicate` and 3x transient-error retries (failing immediately on token, publisher-agreement, or maintenance errors).

> **Zero-Rebuild Recovery:** Because `publish-vscode` and `publish-openvsx` are separate jobs reading directly from the GitHub Release with `--skip-duplicate`, if one registry has an outage (e.g. Eclipse maintenance on Open VSX) or an expired token, simply click **Re-run failed jobs** (or dispatch `Publish Marketplaces` with only that marketplace checked) once resolved — no 6-OS rebuild and no manual local downloads required.

---

## 5. Configuring Marketplace Secrets

Add these repository secrets under **GitHub → Settings → Secrets and variables → Actions**:

| Secret Name | Marketplace | Required Permissions |
| :--- | :--- | :--- |
| **`VSCE_PAT`** | Visual Studio Code Marketplace | Azure DevOps Personal Access Token with **Organization: All accessible organizations** and **Marketplace → Manage** scope |
| **`OVSX_PAT`** | Open VSX Registry (Antigravity IDE, VSCodium, Cursor) | Open VSX Personal Access Token created at [open-vsx.org](https://open-vsx.org/user-settings/tokens) for a verified publisher namespace |

> Because `publish-vscode` and `publish-openvsx` are independent jobs in [`.github/workflows/publish-marketplaces.yml`](../../.github/workflows/publish-marketplaces.yml), a missing or expired secret for one marketplace fails only that job while leaving the GitHub Release, standalone CLI archives, SLSA attestations, and the other marketplace unaffected.

---

## 6. One-Command Release & Publisher Configuration (`scripts/release.mjs`)

You do **not** need to maintain two separate GitHub repositories for VS Code Marketplace and Antigravity IDE (Open VSX). One single GitHub repository builds and publishes all 6 platform `.vsix` bundles to **both** marketplaces simultaneously whenever you push a `v*` Git tag.

### First-Time Publisher & Repository Setup (Once Registered)
As soon as you register your Publisher ID (recommended: use the **exact same Publisher ID** on both `marketplace.visualstudio.com` and `open-vsx.org`) and create your public GitHub repository, run:

```bash
node scripts/release.mjs --publisher <your-publisher-id> --repo <your-github-user>/ag-account-switcher
```

This automatically updates `"publisher"`, `"repository"`, `"homepage"`, and `"bugs"` across `extension/package.json` and `core/Cargo.toml`.

### Cutting a New Update (`v1.0.1`, `v1.1.0`, or Pre-Release)

1. Ensure `main` passes all checks in [`.github/workflows/ci.yml`](../../.github/workflows/ci.yml).
2. Add the new version notes to `CHANGELOG.md`, then run the atomic release helper:
   ```bash
   node scripts/release.mjs 1.1.0
   ```
   *(Automatically syncs `extension/package.json`, `extension/package-lock.json`, `core/Cargo.toml`, `core/Cargo.lock`, and `CHANGELOG.md` → `extension/CHANGELOG.md`.)*
3. Commit and push with the `v*` tag:
   ```bash
   git add -A && git commit -m "chore(release): prepare v1.1.0"
   git tag -a v1.1.0 -m "Release v1.1.0"
   git push origin main --follow-tags
   ```
4. [`.github/workflows/release-vsix.yml`](../../.github/workflows/release-vsix.yml) automatically validates that the tag matches `package.json`, `Cargo.toml`, `Cargo.lock`, and `CHANGELOG.md`, builds all 6 platform targets + Universal `.vsix` + 6 standalone CLI archives, publishes Sigstore SLSA build provenance attestations, and creates the GitHub Release + `SHA256SUMS.txt`. Once the GitHub Release completes, [`.github/workflows/publish-marketplaces.yml`](../../.github/workflows/publish-marketplaces.yml) automatically downloads and verifies `SHA256SUMS.txt` and publishes all 6 platform `.vsix` files to **VS Code Marketplace** and **Open VSX (Antigravity IDE)** in two independent jobs. Users on both IDEs receive the auto-update automatically.

> **Pre-Release Note (VS Code Marketplace vs. Open VSX):** VS Code Marketplace only accepts numeric `MAJOR.MINOR.PATCH` versions (it rejects hyphenated SemVer suffixes like `1.2.0-beta.1` and reads `Microsoft.VisualStudio.Code.PreRelease` from `extension.vsixmanifest` inside the `.vsix`). Hyphenated SemVer tags (`v1.2.0-beta.1`) are packaged with `--pre-release` for GitHub Releases and Open VSX, while `publish-vscode` fails fast with instructions to dispatch with `publish_vscode=false` or use a numeric `MAJOR.MINOR.PATCH` version.

---

## 7. Manual Publishing Fallback

Prefer re-running via **GitHub Actions → Publish Marketplaces → Run workflow** (`tag`, `publish_vscode`, `publish_openvsx`). If you need to publish prebuilt `.vsix` artifacts downloaded from a GitHub Release locally, install the lockfile-pinned CLIs once and pass tokens exclusively via environment variables (never `--pat` or `-p` CLI flags):

```bash
(cd extension && npm ci --ignore-scripts)

# VS Code Marketplace (reads VSCE_PAT from environment)
export VSCE_PAT="<your-vsce-pat>"
npx --prefix extension --no-install vsce publish --no-dependencies --skip-duplicate --packagePath release-assets/*-win32-*.vsix release-assets/*-darwin-*.vsix release-assets/*-linux-*.vsix

# Open VSX Registry (reads OVSX_PAT from environment; publish sequentially per target platform)
export OVSX_PAT="<your-ovsx-pat>"
for vsix in release-assets/*-win32-*.vsix release-assets/*-darwin-*.vsix release-assets/*-linux-*.vsix; do
  npx --prefix extension --no-install ovsx publish --skip-duplicate --packagePath "$vsix"
done
```
