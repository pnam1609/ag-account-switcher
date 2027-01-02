# ADR-0003: Profile-Bound HKDF + AES-256-GCM Vault (`agsv3:`) & Strict `go-keyring` Unified/Standard Slot Isolation

- **Status:** Accepted
- **Date:** 2026-12

## Context
The switcher stores multiple long-lived Google OAuth refresh tokens across 3 official tracks (`standard` `1071006060591-...`, `unified` `884354919052-...`, `gcp` `884354919052-...`). Official `agy` (`1.6.5+`) and Antigravity (`2.40+`) prioritize `gemini:antigravity-unified` whenever `"token"` is non-null and refresh it strictly against the `884354919052` OAuth client.

## Decision
1. **Authenticated At-Rest Encryption (`agsv3:`) & Per-Vault Headless Seed:** Seal every token in `~/.antigravity-switcher/accounts/<id>.json` with **RFC 5869 HKDF-SHA256 + AES-256-GCM**, fresh 96-bit `OsRng` nonces, and **AAD bound to `profile.id`**, serialized under `.vault.lock` + atomic `0600` temp-file renames and irreversible 16-hex SHA-256 `tombstone_digests` (`<= 200`). When `machine_uid` is unavailable in containers/VMs, generate a unique per-vault 32-byte random `.machine-seed` (`0600`) under `.vault.lock` with transparent read migration from legacy static seeds.
2. **Portable Passphrase-Encrypted Backups (`ag-account-switcher-archive-v3-encrypted` / `agsv3p:`):** Pair the hardware-bound local `agsv3:` vault with portable cross-machine backups encrypted via **Argon2id** (`64 MiB`, `t=3`, `p=1`, fresh 16-byte `OsRng` salt) + **AES-256-GCM** (fresh 12-byte nonce + canonical KDF-header AAD), keeping zero plaintext OAuth tokens on disk while seamlessly re-sealing imported accounts into the destination machine's local `agsv3:` vault (with backward-compatible read support for legacy `v2` backups).
3. **Zero-Secret IPC:** Never pass tokens or backup passphrases via CLI `argv`, `AccountView` JSON DTOs, `.reconnect-peers.json`, `OutputChannel`, or Webviews; stream secrets exclusively over `stdin` pipes and zeroize passphrase/key buffers via `zeroize::Zeroizing`.
4. **Strict Cross-Slot Nulling:** Switching to a `standard`-only account writes `{"token": null, "aicode_scope_sign_out_attempted_at": <ts>}` into `gemini:antigravity-unified` and deletes `~/.gemini/antigravity-unified-session` (across Host & WSL); switching to a `unified`-only account nulls `gemini:antigravity` and deletes `~/.gemini/oauth_creds.json`.

## Consequences
- **Positive:** Prevents cross-profile ciphertext substitution, plaintext backup token exposure, container static-seed sharing, deleted-account auto-resurrection, process-list `argv` leaks, and `401 unauthorized_client` loops caused by stale Unified/Standard slot cross-contamination, while enabling safe cross-machine vault migration.
