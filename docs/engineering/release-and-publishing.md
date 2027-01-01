# Release & Publishing Guide

**AG Account Switcher** ships precompiled native `ag-switcher-core` binaries across **6 platform targets** plus a **Universal `.vsix`** bundle for offline or cross-platform installs, with automated `SHA256SUMS.txt` verification and one-tag publishing to **GitHub Releases**, **VS Code Marketplace**, and **Open VSX**.

---

## 1. Supported Build Targets (6 Platforms + Universal)

| VS Code Target (`--target`) | Rust Target Triple | GitHub Actions Runner | Staged Binary |
| :--- | :--- | :--- | :--- |
| `win32-x64` | `x86_64-pc-windows-msvc` | `windows-latest` | `extension/bin/ag-switcher-core.exe` |
| `win32-arm64` | `aarch64-pc-windows-msvc` | `windows-latest` | `extension/bin/ag-switcher-core.exe` |
| `darwin-arm64` | `aarch64-apple-darwin` | `macos-15` (shared single runner) | `extension/bin/ag-switcher-core` |
| `darwin-x64` | `x86_64-apple-darwin` | `macos-15` (shared single runner, cross-target) | `extension/bin/ag-switcher-core` |
| `linux-x64` | `x86_64-unknown-linux-gnu` | `ubuntu-latest` | `extension/bin/ag-switcher-core` |
| `linux-arm64` | `aarch64-unknown-linux-gnu` | `ubuntu-latest` + `gcc-aarch64-linux-gnu` | `extension/bin/ag-switcher-core` |
| `universal` *(fallback)* | All 6 triples combined | `ubuntu-latest` | `extension/bin/<platform>-<arch>/ag-switcher-core(.exe)` |

### Why Both Platform-Specific and Universal VSIXs?
- **Platform-specific `.vsix` files** (~3 MB each) are published to **VS Code Marketplace** and **Open VSX** so editors download only the binary matching the user's OS and CPU architecture.
- The **Universal `.vsix`** contains all 6 binaries under `extension/bin/<platform>-<arch>/` and is attached to every **GitHub Release** for air-gapped or shared portable installations. `CoreClient.resolveBinaryPath()` checks `bin/<platform>-<arch>/` first, then `bin/`.

---

## 2. Local Packaging & Verification

To build and package a platform-specific `.vsix` locally:

```bash
cd extension && npm ci && cd ..
node scripts/build-local.mjs --package
```

Verify the packaged archive contents before publishing:

```bash
cd extension
npx --yes @vscode/vsce@4.1.1 ls --no-dependencies
```

Confirm that:
- `dist/extension.js`, `dist/webview.js`, `media/icon.png`, `media/icon.svg`, and `bin/ag-switcher-core(.exe)` are present.
- `src/`, `test/`, `node_modules/`, and `*.map` are excluded (enforced by `extension/.vscodeignore`).

---

## 3. Verifying Release Checksums (`SHA256SUMS.txt`)

Every workflow run generates `SHA256SUMS.txt` covering all 6 platform `.vsix` files and the Universal `.vsix`.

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
Get-FileHash .\*.vsix -Algorithm SHA256 | Format-Table Algorithm, Hash, Path -AutoSize
```

Compare each hash with the matching entry in `SHA256SUMS.txt`.

---

## 4. Automated CI/CD Release Pipeline

The release pipeline is defined in [`.github/workflows/release-vsix.yml`](../../.github/workflows/release-vsix.yml) and triggers on:
- Pushing a SemVer tag matching `v*` (e.g. `v1.0.0`, `v1.1.0`), or
- Manual `workflow_dispatch` (builds all 7 VSIXs + `SHA256SUMS.txt` as downloadable artifacts without publishing; supports `verify_tokens` and `skip_build: true` to test rotated marketplace tokens in ~15 seconds without building).

### Pipeline Stages
1. **`validate-tag` (Fail-Fast Version & Token Preflight):** Verifies that the Git tag, `extension/package.json`, and `core/Cargo.toml` share the exact same SemVer version, then validates **`VSCE_PAT`** (`@vscode/vsce verify-pat`) and **`OVSX_PAT`** (`ovsx verify-pat`) against the publisher namespace **via environment variables** before any 6-platform build starts. Invalid, expired, or unauthorized tokens abort the workflow immediately (~15 seconds) so you can rotate secrets before rebuilding.
2. **`build-platform-vsix` (4 Windows/Linux jobs) + `build-macos-vsix` (1 shared `macos-15` job for `darwin-arm64` & `darwin-x64`):** Compiles `ag-switcher-core` in release mode (`opt-level = "s"`, `lto = true`, `strip = true`), stages each target binary into `extension/bin/`, runs `npm ci && npm run typecheck && npm run compile -- --production`, packages `--target <vsce_target>`, and uploads both the `.vsix` and the raw binary. Building both macOS architectures sequentially on a single `macos-15` runner halves macOS runner queue demand while sharing Cargo cache.
3. **`build-universal-vsix`:** Downloads all 6 raw binaries into `extension/bin/<target>/`, bundles the extension, and packages `<name>-universal-<version>.vsix`.
4. **`release-and-publish`:**
   - Downloads all 6 platform `.vsix` packages + the universal `.vsix` into `release-assets/`.
   - Extracts the matching `## [<version>]` section from `CHANGELOG.md` into `release-assets/RELEASE_NOTES.md` (with automatic fallback to GitHub-generated notes if the section is absent).
   - Generates `SHA256SUMS.txt` and uploads the complete release bundle (`.vsix` files, `SHA256SUMS.txt`, and `RELEASE_NOTES.md`) as a workflow artifact.
   - On `refs/tags/v*`:
     1. Creates a **GitHub Release** populated with the extracted `CHANGELOG.md` notes plus GitHub's `What's Changed` / `Full Changelog` footer, attaching all 7 `.vsix` files and `SHA256SUMS.txt`.
     2. Publishes all 6 platform-specific `.vsix` files to **VS Code Marketplace** when `VSCE_PAT` is configured.
     3. Publishes all 6 platform-specific `.vsix` files to **Open VSX** when `OVSX_PAT` is configured.

---

## 5. Configuring Marketplace Secrets

Add these repository secrets under **GitHub → Settings → Secrets and variables → Actions**:

| Secret Name | Marketplace | Required Permissions |
| :--- | :--- | :--- |
| **`VSCE_PAT`** | Visual Studio Code Marketplace | Azure DevOps Personal Access Token with **Organization: All accessible organizations** and **Marketplace → Manage** scope |
| **`OVSX_PAT`** | Open VSX Registry (Antigravity IDE, VSCodium, Cursor) | Open VSX Personal Access Token created at [open-vsx.org](https://open-vsx.org/user-settings/tokens) for a verified publisher namespace |

> If either secret is omitted, the release workflow skips that marketplace step cleanly with a log notice while still publishing the GitHub Release and checksums.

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
   *(Automatically syncs `extension/package.json`, `extension/package-lock.json`, `core/Cargo.toml`, and `CHANGELOG.md` → `extension/CHANGELOG.md`.)*
3. Commit and push with the `v*` tag:
   ```bash
   git add -A && git commit -m "chore(release): v1.0.1"
   git tag -a v1.0.1 -m "Release v1.0.1"
   git push origin main --follow-tags
   ```
4. [`.github/workflows/release-vsix.yml`](../../.github/workflows/release-vsix.yml) automatically validates that the tag matches `package.json` & `Cargo.toml`, builds all 6 platform targets + Universal `.vsix`, publishes the GitHub Release + `SHA256SUMS.txt`, and pushes the update to **both VS Code Marketplace and Open VSX (Antigravity IDE)** (automatically adding `--pre-release` when the version contains a `-beta`/`-rc` suffix). Users on both IDEs receive the auto-update automatically.

---

## 7. Manual Publishing Fallback

If you need to publish prebuilt `.vsix` artifacts downloaded from a workflow run manually:

```bash
# VS Code Marketplace (publish all 6 platform-specific VSIXs)
for vsix in release-assets/*-win32-*.vsix release-assets/*-darwin-*.vsix release-assets/*-linux-*.vsix; do
  npx --yes @vscode/vsce@4.1.1 publish --packagePath "$vsix" --pat "$VSCE_PAT"
done

# Open VSX Registry (publish all 6 platform-specific VSIXs)
for vsix in release-assets/*-win32-*.vsix release-assets/*-darwin-*.vsix release-assets/*-linux-*.vsix; do
  npx --yes ovsx@1.5.0 publish "$vsix" -p "$OVSX_PAT"
done
```
