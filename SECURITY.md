# Security Policy

## Supported Versions

Security updates are provided for the latest minor release on `main`:

| Version | Supported |
| :--- | :--- |
| `1.x` | Yes |
| `< 1.0.0` | No |

## Reporting a Vulnerability

**Please do not report security vulnerabilities through public GitHub issues.**

Instead, please report suspected vulnerabilities privately using **GitHub Security Advisories** (`Security` → `Report a vulnerability` in this repository). Include:

- A clear description of the issue and potential impact (token leakage, privilege escalation, XSS/CSP bypass, SQLite corruption).
- Minimal reproduction steps or a proof-of-concept.
- OS, VS Code / Antigravity IDE version, and `ag-switcher-core --version` output.

We aim to acknowledge reports within **48 hours** and provide a coordinated remediation plan within **7 days**.

---

## Security Architecture & Threat Model

**AG Account Switcher** handles sensitive Google OAuth refresh tokens and access tokens. The following security invariants are enforced by design across both the Rust sidecar (`core/`) and the VS Code Extension Host (`extension/`):

### 1. Encrypted Local Account Vault (`~/.antigravity-switcher/`) & Portable Backups
- **Cipher & Profile-Bound AAD (`agsv3:`):** Every OAuth `access_token`, `refresh_token`, and `id_token` (across `Standard`, `Unified 2.40+`, and `Enterprise GCP` tracks) is encrypted at rest using **AES-256-GCM** (`core/src/vault/cipher.rs`) with a fresh 96-bit CSPRNG nonce (`OsRng`) per write and Authenticated Associated Data (**AAD**) binding each ciphertext to its owning `profile_id`.
- **Key Derivation (RFC 5869 HKDF-SHA256) & Per-Vault Headless Seed:** The 256-bit AEAD key is derived via **HKDF-SHA256** (`salt = "ag-account-switcher.vault.salt.v3"`, `info = "ag-account-switcher.vault.aead.v3"`) over the local hardware identifier. In containers or VMs where `machine_uid::get()` is unavailable or empty, `Vault` reads or creates a unique per-vault 32-byte CSPRNG hex seed at `<vault_root>/.machine-seed` (`write_atomic_private`, `0600` on Unix) under `.vault.lock` instead of sharing a global static seed, while transparently migrating existing profiles encrypted with the legacy static seed on read.
- **Passphrase-Encrypted Cross-Machine Backups (`ag-account-switcher-archive-v3-encrypted` / `agsv3p:`):** `export-backup` encrypts the entire account payload (`exported_at`, `profiles`) using **Argon2id** (`v0x13`, `m_cost = 65536 KiB` [64 MiB], `t_cost = 3`, `p_cost = 1`, fresh 16-byte `OsRng` salt) + **AES-256-GCM** (fresh 12-byte `OsRng` nonce) with canonical KDF-header **AAD** (`magic`, `kdf`, `m_cost`, `t_cost`, `p_cost`, `salt`) so any parameter or ciphertext tampering fails AEAD authentication. Passphrases (`>= 8` characters, exact UTF-8 preserved) are delivered exclusively over `stdin` (`{"passphrase":"..."}`), never CLI `argv` (which rejects `--passphrase`), zeroized in RAM via `zeroize::Zeroizing`, and written atomically with `0600` permissions.
- **Atomic File Writes, Lock Integrity & Cross-Machine Import Guard:** Profile, manifest, and backup writes use unique temporary files with restricted `0600` permissions on Unix and atomically rename into place under a bounded cross-process advisory lockfile (`.vault.lock`, `3s` wait timeout that never deletes live locks `< 15s` old). `import-backup` enforces safe Argon2id parameter bounds (`19 MiB–256 MiB`), decrypts `v3` encrypted archives (or pre-validates legacy `ag-account-switcher-archive-v2` `agsv3:` envelopes for backward compatibility) **before** acquiring `.vault.lock` or mutating local files, and re-seals imported grants into the destination machine's local `agsv3:` key.
- **Deletion Hygiene & Explicit Re-Import:** Removing an account deletes its encrypted file immediately and records only irreversible SHA-256 **token digests** (`tombstone_digests`, never raw tokens) in `index.json` so background auto-capture cannot resurrect deleted accounts; explicitly re-adding or importing that account clears its matching tombstone digest.

### 2. Native OS Keyring Drivers (`core/src/targets/keyring_store.rs`)
- Credentials synchronized to Antigravity IDE, Desktop App `2.40+`, and `agy` CLI use native platform secret stores behind `trait SecretStoreBackend`:
  - **Windows:** Official `windows-sys` Win32 Credential Manager bindings (`CredReadW` / `CredWriteW`).
  - **macOS:** Silent `SecKeychainSetUserInteractionAllowed(0)` FFI reads + `SecItemDelete` pre-purge + `/usr/bin/security -i` (`stdin`, zero secrets in `argv`) with `-A` (`apple-tool:` XARA partition compatibility with `agy --hub`) and `~/.gemini/*-unified` fallback.
  - **Linux:** `secret-tool` (`libsecret`) over `stdin` with restricted `0600` file-store fallback when headless.

### 3. Strict `execFile` `--json` IPC, PKCE OAuth2 & Automatic Secret Redaction
- Interactive browser logins enforce **OAuth2 Authorization Code + PKCE (`S256`)** and CSRF `state` verification on loopback `127.0.0.1:<ephemeral>` (`core/src/auth/mod.rs`).
- The Extension Host invokes `ag-switcher-core` strictly via `child_process.execFile` / `spawn` with explicit argument arrays (`shell: false`, zero shell interpolation).
- **Zero Secrets in OS Process `argv`:** Sensitive inputs (`add-token`, manual OAuth callbacks, `export-backup` / `import-backup` passphrases, `copy-token` clipboard piping) flow exclusively over child `stdin` pipes (with `--refresh-token` and `--passphrase` explicitly rejected on `argv`) so they never appear in `ps`, `Task Manager`, or OS process audit logs.
- **Zero Secrets in Output DTOs & Logs:** `core/src/protocol.rs` exposes only redacted `AccountView` DTOs. Raw OAuth tokens, refresh tokens, and Bearer headers are stripped/redacted via `core/src/utils/redact.rs` before reaching `stdout`, `OutputChannel`, tooltips, or notifications.

### 4. Marketplace-Safe Per-Window Adaptive Switch & Subprocess-Only Hot-Reconnect (`switcher/{hub_rpc,cli_server}.rs`)
- Account switches inside VS Code, VS Code forks, and Antigravity IDE never close or terminate user editor windows, integrated terminals, tasks, or debug sessions. `ag-switcher-core` partitions open windows by `window_host_pid`, switches idle windows (`Case 2`) in-place via `GetAuthStatus` (`0` hub kills), and recycles strictly the child `agy --hub` daemon + triggers official `antigravity.reconnect` only for active-thread windows (`Case 1`), coordinating peer active IDE windows via an ephemeral `~/.antigravity-switcher/.reconnect-peers.json` signal under `.vault.lock` containing zero OAuth secrets.
- Running standalone `Antigravity Desktop` (`AG App`, `classic` `v2.42+`) never closes `Antigravity.exe`; idle `AG App` windows adopt credentials silently via `GetAuthStatus` (`Case 2`), while active-thread `AG App` windows terminate only their verified child `language_server` process with self-restart exit code `42` (`0ms` respawn, coordinated `agyhub_summaries_proto.pb` / `conversation_summaries.db` checkpoints, and automatic `/c/<id>` reload). Running `agy` CLI `Shared Server` daemons (`~/.gemini/antigravity-cli/daemon/cli-server.json`) likewise switch in-place via `GetAuthStatus` when idle or hot-restart verified `agy server` PIDs after preserving `jetbox_summaries_proto.pb` / `conversation_summaries.db` checkpoints, while `--auto` switches fail closed if any unmanaged `agy --no-server` CLI process is active (or if WSL `/proc` probing is `Unverifiable`). Any detached subprocess spawns (`start_executable_detached`, `spawn_agy_cli_server_start`) enforce ancestor self-termination protection and zero handle inheritance via Win32 `CreateProcessW` (`bInheritHandles = FALSE`, `DETACHED_PROCESS | CREATE_BREAKAWAY_FROM_JOB`) or Unix `Stdio::null()` + `process_group(0)`.

### 5. Strict Webview Content Security Policy (CSP)
- Both the 2-Tab Sidebar `WebviewView` and the `Activity & Cost Explorer` panel enforce a strict CSP:
  ```text
  default-src 'none';
  style-src ${webview.cspSource};
  script-src 'nonce-${nonce}';
  font-src ${webview.cspSource};
  img-src ${webview.cspSource} data:;
  ```
- **Zero `'unsafe-inline'`** scripts or styles; fresh cryptographic `nonce` per render; `localResourceRoots` restricted strictly to `media/` and `dist/`.
- All dynamic values (emails, workspace titles, conversation titles, error messages) are escaped or rendered via safe DOM APIs (`textContent`) — never raw unescaped `innerHTML`.
- All native Status Bar tooltips enforce `isTrusted = false` (`supportThemeIcons = true`, `supportHtml = true` strictly for a single XML-escaped `<img src="data:image/svg+xml;base64,...">` card rendered inside Chromium's script-disabled image document) to prevent `command:` URI injection or XSS from hostile metadata.

### 6. Offline-Only SQLite Safety (`core/src/targets/vscdb_store.rs`)
- `state.vscdb` mutations (`stage_profile_in_vscdb`, `sync_offline_onboarding_stores`) execute strictly while the target client is closed (`!running` -> `credentials_only`), never while an IDE or standalone `Antigravity Desktop` Electron Main Process caches `state.vscdb` in RAM. Before mutating any `state.vscdb`, the Rust core creates a `.vscdb.backup` snapshot, configures `busy_timeout(2000ms)`, and commits inside an `IMMEDIATE` transaction.

### 7. Supply-Chain Security & SLSA Build Provenance
- **SLSA Build L3 Provenance Attestations:** Every tagged GitHub Release (`v*`) publishes Sigstore-signed build provenance attestations via SHA-pinned `actions/attest-build-provenance` (with job-scoped `id-token: write` and `attestations: write` strictly on `github-release` in `.github/workflows/release-vsix.yml`) covering all 7 `.vsix` packages, all 6 standalone CLI archives (`ag-switcher-cli-*`), and `SHA256SUMS.txt`. Users can verify downloaded artifacts cryptographically with:
  ```bash
  gh attestation verify <downloaded-vsix-or-cli-archive> --owner pnam1609
  ```
- **Deterministic Locked Builds & Zero Live `npx --yes` Downloads:** Every CI and release Cargo build/lint/test runs with `--locked` against committed `core/Cargo.lock` and declarative `rust-toolchain.toml`, and every Node install runs `npm ci --ignore-scripts` against SHA-512 locked `extension/package-lock.json` (which pins `@vscode/vsce` and `ovsx` locally). Packaging (`release-vsix.yml`) and decoupled marketplace publishing (`publish-marketplaces.yml`, checking out the immutable release tag and installing CLIs in a secret-free step) invoke lockfile-pinned `npx --no-install` / `npx --prefix extension --no-install` and pass `VSCE_PAT` / `OVSX_PAT` strictly via environment variables (never CLI `argv`).
- **Default-Deny `.vscodeignore` Packaging:** `extension/.vscodeignore` starts with `**` (default-deny) and allowlists only runtime bundles (`!dist/**/*.js` with `dist/**/*.map` and `**/*.map` excluded), staged sidecar binaries (`!bin/**`), static assets (`!media/**`), and manifest/documentation files (`!package.json`, `!package.nls*.json`, `!README.md`, `!CHANGELOG.md`, `!LICENSE`), preventing accidental leakage of `src/`, `test/`, `e2e/`, sourcemaps, or `.env*` files into published `.vsix` bundles.
- **Dependency Cooldown & License Policy:** `.github/dependabot.yml` covers `cargo` (`/core`), `npm` (`/extension`), and `github-actions` (`/`) targeting `develop` with a **5-day dependency cooldown** (`cooldown.default-days: 5`) to mitigate newly published compromised packages while allowing immediate security updates. `core/deny.toml` enforces crates.io-only sources, zero wildcard dependency versions, and permissive SPDX license compliance.
