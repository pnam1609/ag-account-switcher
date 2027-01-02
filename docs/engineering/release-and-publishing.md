# Release & Publishing Guide

**AG Account Switcher** ships precompiled native `ag-switcher-core` binaries across **6 platform targets** — packaged as platform-specific `.vsix` extensions, a **Universal `.vsix`** bundle for offline or cross-platform installs, and **6 standalone CLI archives** (`ag-switcher-cli-<target>-<version>.zip` / `.tar.gz`) for CLI/Desktop-only workflows — backed by `SHA256SUMS.txt` checksums, **Sigstore / SLSA Build L3 provenance attestations**, and one-tag publishing to **GitHub Releases**, **VS Code Marketplace**, and **Open VSX**.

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
- `dist/extension.js`, `dist/webview.js`, `media/icon.png`, `media/icon.svg`, `media/ag-icons.woff`, `package.nls.json`, `README.md`, `CHANGELOG.md`, `LICENSE`, and `bin/ag-switcher-core(.exe)` are present.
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

## 4. Automated CI/CD Release Pipeline

The release pipeline is defined in [`.github/workflows/release-vsix.yml`](../../.github/workflows/release-vsix.yml) and triggers on:
- Pushing a SemVer tag matching `v*` (e.g. `v1.0.0`, `v1.1.0`), or
- Manual `workflow_dispatch` (builds all 7 VSIXs, 6 standalone CLI archives, and `SHA256SUMS.txt` as downloadable artifacts without publishing; supports `verify_tokens` and `skip_build: true` to test rotated marketplace tokens in ~15 seconds without building).

### Pipeline Stages
1. **`validate-tag` (Fail-Fast Version & Token Preflight):** Verifies that the Git tag, `extension/package.json`, `core/Cargo.toml`, and `core/Cargo.lock` share the exact same SemVer version, installs lockfile-pinned `vsce`/`ovsx` via `npm ci --ignore-scripts`, and validates **`VSCE_PAT`** (`npx --no-install vsce verify-pat`) and **`OVSX_PAT`** (`npx --no-install ovsx verify-pat`) against the publisher namespace **via environment variables** (never CLI `argv` flags) before any 6-platform build starts. Invalid, expired, or unauthorized tokens abort the workflow immediately (~15 seconds) so you can rotate secrets before rebuilding.
2. **`build-platform-vsix` (4 Windows/Linux jobs) + `build-macos-vsix` (1 shared `macos-15` job for `darwin-arm64` & `darwin-x64`):** Compiles `ag-switcher-core` with `cargo build --locked --release` (`opt-level = "s"`, `lto = true`, `codegen-units = 1`, `strip = true`, `panic = "abort"`), cleans `extension/bin/` before staging each target binary, runs `npm ci --ignore-scripts && npm run typecheck && npm run compile -- --production`, packages `--target <vsce_target>` via `npx --no-install vsce`, and uploads both the `.vsix` and the raw binary. Building both macOS architectures sequentially on a single `macos-15` runner halves macOS runner queue demand while sharing Cargo cache.
3. **`build-universal-vsix`:** Downloads all 6 raw binaries into a clean `extension/bin/<target>/` layout, bundles the extension, and packages `<name>-universal-<version>.vsix` via `npx --no-install vsce`.
4. **`release-and-publish`:**
   - Downloads all 6 platform `.vsix` packages + the universal `.vsix` + all 6 raw `core-bin-*` binaries.
   - Packages the 6 standalone CLI archives (`ag-switcher-cli-<target>-<version>.zip` for Windows and `.tar.gz` for macOS/Linux) into `release-assets/`.
   - Generates `SHA256SUMS.txt` covering all 7 `.vsix` packages and 6 standalone CLI archives.
   - Extracts the matching `## [<version>]` section from `CHANGELOG.md` into `release-assets/RELEASE_NOTES.md` (with automatic fallback to GitHub-generated notes if the section is absent).
   - Uploads the complete release bundle (`.vsix` files, `ag-switcher-cli-*`, `SHA256SUMS.txt`, and `RELEASE_NOTES.md`) as a workflow artifact.
   - On `refs/tags/v*`:
     1. Generates **Sigstore / SLSA Build L3 provenance attestations** (`actions/attest-build-provenance`, scoped with job-level `id-token: write` and `attestations: write`) over every `.vsix`, `ag-switcher-cli-*`, and `SHA256SUMS.txt`.
     2. Creates a **GitHub Release** populated with the extracted `CHANGELOG.md` notes plus GitHub's `What's Changed` / `Full Changelog` footer, attaching all 7 `.vsix` files, all 6 standalone CLI archives, and `SHA256SUMS.txt`.
     3. Installs lockfile-pinned `vsce`/`ovsx` via `npm ci --ignore-scripts` and publishes all 6 platform-specific `.vsix` files to **VS Code Marketplace** (`VSCE_PAT` via `env:`, zero `--pat` argv) and **Open VSX** (`OVSX_PAT` via `env:`, zero `-p` argv) when the corresponding secrets are configured.

---

## 5. Configuring Marketplace Secrets

Add these repository secrets under **GitHub → Settings → Secrets and variables → Actions**:

| Secret Name | Marketplace | Required Permissions |
| :--- | :--- | :--- |
| **`VSCE_PAT`** | Visual Studio Code Marketplace | Azure DevOps Personal Access Token with **Organization: All accessible organizations** and **Marketplace → Manage** scope |
| **`OVSX_PAT`** | Open VSX Registry (Antigravity IDE, VSCodium, Cursor) | Open VSX Personal Access Token created at [open-vsx.org](https://open-vsx.org/user-settings/tokens) for a verified publisher namespace |

> If either secret is omitted, the release workflow skips that marketplace step cleanly with a log notice while still publishing the GitHub Release, standalone CLI archives, checksums, and SLSA attestations.

---

## 6. One-Command Release & Publisher Configuration (`scripts/release.mjs`)

You do **not** need to maintain two separate GitHub repositories for VS Code Marketplace and Antigravity IDE (Open VSX). One single GitHub repository builds and publishes all 6 platform `.vsix` bundles to **both** marketplaces simultaneously whenever you push a `v*` Git tag.

### First-Time Publisher & Repository Setup (Once Registered)
As soon as you register your Publisher ID (recommended: use the **exact same Publisher ID** on both `marketplace.visualstudio.com` and `open-vsx.org`) and create your public GitHub repository, run:

```bash
node scripts/release.mjs --publisher <your-publisher-id> --repo <your-github-user>/ag-account-switcher
```

This automatically updates `"publisher"`, `"repository"`, `"homepage"`, and `"bugs"` across `extension/package.json` and `core/Cargo.toml`.

### Cutting a New Update (`v1.0.1`, `v1.1.0`, or Pre-Release `v1.1.0-beta.1`)

1. Ensure `main` passes all checks in [`.github/workflows/ci.yml`](../../.github/workflows/ci.yml).
2. Add the new version notes to `CHANGELOG.md`, then run the atomic release helper:
   ```bash
   node scripts/release.mjs 1.0.1
   ```
   *(Automatically syncs `extension/package.json`, `extension/package-lock.json`, `core/Cargo.toml`, `core/Cargo.lock`, and `CHANGELOG.md` → `extension/CHANGELOG.md`.)*
3. Commit and push with the `v*` tag:
   ```bash
   git add -A && git commit -m "chore(release): v1.0.1"
   git tag -a v1.0.1 -m "Release v1.0.1"
   git push origin main --follow-tags
   ```
4. [`.github/workflows/release-vsix.yml`](../../.github/workflows/release-vsix.yml) automatically validates that the tag matches `package.json`, `Cargo.toml`, & `Cargo.lock`, builds all 6 platform targets + Universal `.vsix` + 6 standalone CLI archives, publishes Sigstore SLSA build provenance attestations, creates the GitHub Release + `SHA256SUMS.txt`, and pushes the update to **both VS Code Marketplace and Open VSX (Antigravity IDE)** (automatically adding `--pre-release` when the version contains a `-beta`/`-rc` suffix). Users on both IDEs receive the auto-update automatically.

---

## 7. Manual Publishing Fallback

If you need to publish prebuilt `.vsix` artifacts downloaded from a workflow run manually, install the lockfile-pinned CLIs once (`cd extension && npm ci --ignore-scripts`) and pass tokens exclusively via environment variables (never `--pat` or `-p` CLI flags):

```bash
cd extension
npm ci --ignore-scripts

# VS Code Marketplace (reads VSCE_PAT from environment)
export VSCE_PAT="<your-vsce-pat>"
for vsix in ../release-assets/*-win32-*.vsix ../release-assets/*-darwin-*.vsix ../release-assets/*-linux-*.vsix; do
  npx --no-install vsce publish --packagePath "$vsix"
done

# Open VSX Registry (reads OVSX_PAT from environment)
export OVSX_PAT="<your-ovsx-pat>"
for vsix in ../release-assets/*-win32-*.vsix ../release-assets/*-darwin-*.vsix ../release-assets/*-linux-*.vsix; do
  npx --no-install ovsx publish "$vsix"
done
```
