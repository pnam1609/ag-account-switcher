# QA Suite 01 — Vault Cryptography, Concurrency, Sabotage & Portable Backups (`TC-VLT-*`)

Covers `core/src/vault/{mod,cipher}.rs`, `core/tests/{proptest_invariants,domain_spec_codec_and_targets,cli_contract}.rs`, and `extension/test/run-qa.mjs`.

---

## `TC-VLT-001` — `agsv3:` HKDF-AEAD Roundtrip & Nonce Uniqueness
- **Tier:** `[AI-AUTO]` (`proptest` 128 cases) · **OS:** Windows, Linux, macOS
- **Automated In:** `core/tests/proptest_invariants.rs::prop_vault_cipher_roundtrip_and_aad_isolation`
- **Preconditions:** Randomized ASCII, CJK, Arabic, and emoji secret strings (`1..256` bytes) + arbitrary `profile_id` context.
- **Trigger:** Encrypt the same secret twice consecutively with `seal_secret(secret, profile_id)` and decrypt with `open_secret`.
- **Expected Invariants:**
  1. Both ciphertexts carry the `agsv3:` prefix and differ (`c1 != c2` — fresh 96-bit `OsRng` nonce).
  2. Decrypting with the matching `profile_id` returns the exact UTF-8 plaintext.

## `TC-VLT-002` — Cross-Profile AAD Ciphertext Substitution Sabotage (Chaos Tour 2.2)
- **Tier:** `[AI-AUTO]` (`proptest` 128 cases) · **OS:** Windows, Linux, macOS
- **Automated In:** `core/tests/proptest_invariants.rs::prop_vault_cipher_roundtrip_and_aad_isolation`
- **Preconditions:** Valid ciphertext sealed under `profile_a`, attacker copies ciphertext into `profile_b` (`profile_a != profile_b`).
- **Trigger:** Call `open_secret(&sealed_for_a, &profile_b)`.
- **Expected Invariants:** Returns `Err("Vault AEAD authentication failed ...")` with zero partial plaintext exposure.

## `TC-VLT-003` — Corrupt / Truncated `index.json` Self-Healing (Chaos Tour 2.1)
- **Tier:** `[AI-AUTO]` · **OS:** Windows, Linux, macOS
- **Automated In:** `core/tests/domain_spec_codec_and_targets.rs::vault_sabotage_corrupt_manifest_path_traversal_and_200_tombstone_fifo_cap`
- **Preconditions:** Isolated vault containing `>= 1` valid `accounts/<id>.json` profile; `index.json` overwritten with truncated/corrupt JSON (`{corrupt-json-truncated`).
- **Trigger:** Invoke `vault.list_accounts()`.
- **Expected Invariants:** Zero panics (`0 unwrap()`); Vault discovers surviving `accounts/*.json` files on disk and reconciles `AccountProfile` entries cleanly.

## `TC-VLT-004` — Path-Traversal & Null-Byte Account ID Rejection (`VLT-001`)
- **Tier:** `[AI-AUTO]` · **OS:** Windows, Linux, macOS
- **Automated In:** `core/tests/domain_spec_codec_and_targets.rs::vault_sabotage_corrupt_manifest_path_traversal_and_200_tombstone_fifo_cap`
- **Trigger:** Pass `"../outside"`, `"..\\outside"`, `"sub/dir"`, `""`, `"bad\0id"`, and `".dot"` to `vault.load_account(...)`.
- **Expected Invariants:** Rejected strictly by `ensure_safe_identifier` prior to `Path::join`, preventing out-of-vault file reads or deletions.

## `TC-VLT-005` — Tombstone Anti-Resurrection & `200`-Entry FIFO Eviction Boundary (Chaos Tour 4.2)
- **Tier:** `[AI-AUTO]` · **OS:** Windows, Linux, macOS
- **Automated In:** `core/src/vault/mod.rs::tests::vault_seals_on_disk_merges_tracks_and_enforces_tombstones` & `core/tests/domain_spec_codec_and_targets.rs`
- **Trigger:** Create and `remove_account` `205` distinct profiles sequentially (`min/max+5` around `TOMBSTONE_CAP = 200`), then check `suppressed_fingerprints()` and run `upsert_grant(..., honor_tombstones = true)` for the 205th deleted token.
- **Expected Invariants:**
  1. `suppressed_fingerprints().len() == 200` (bounded manifest size).
  2. The newest 200 SHA-256 16-hex digests remain active and suppress background `capture --auto` resurrection.

## `TC-VLT-006` — Legacy Vault v1 (`ags_enc_v2_`) Auto-Migration & Duplicate Email Track Merging
- **Tier:** `[AI-AUTO]` · **OS:** Windows, Linux, macOS
- **Automated In:** `core/src/vault/mod.rs::tests::vault_auto_migrates_legacy_v1_accounts_merges_duplicates_and_writes_backward_compat_manifest`
- **Trigger:** Open a vault pre-seeded with legacy v1 encrypted tokens and multiple records sharing an email across `standard` and `unified` channels.
- **Expected Invariants:** Transparently re-encrypts grants to `agsv3:` and merges multi-track grants onto one canonical profile.

## `TC-VLT-007` — Portable Encrypted Backup Roundtrip Across Unicode & Whitespace Paths (Chaos Tour 5.1)
- **Tier:** `[AI-SANDBOX]` · **OS:** Windows, Linux, macOS
- **Automated In:** `core/tests/cli_contract.rs::cli_ping_list_backup_remove_and_redacted_account_views` & `extension/test/run-qa.mjs` (`Real Sidecar IPC E2E Contract`)
- **Preconditions:** Temporary vault path containing spaces and non-ASCII Unicode (`Nguyễn Nam Vault`).
- **Trigger:** Execute `export-backup --json` (passphrase via `stdin`) -> `remove --json` -> `import-backup --json` (verifying `PASSPHRASE_REQUIRED` without passphrase, `INVALID_PASSPHRASE` on wrong passphrase, and restore with matching passphrase) through both CLI and `CoreClient`.
- **Expected Invariants:** Backup writes atomically (`0600` on POSIX) as `ag-account-switcher-archive-v3-encrypted` (`agsv3p:`) with zero plaintext `refresh_token` / `access_token` / `1//` / `ya29.` substrings on disk, restores exact account count, and `list --json` `AccountView` contains zero raw tokens.

## `TC-VLT-008` — Active `.vault.lock` Timeout Preservation & Atomic Foreign-Machine `agsv3:` Import Rejection
- **Tier:** `[AI-AUTO]` · **OS:** Windows, Linux, macOS
- **Automated In:** `core/src/vault/mod.rs::tests::advisory_lock_never_steals_live_lock_on_timeout_but_recovers_stale_lock` & `import_archive_rejects_foreign_agsv3_atomically_and_clears_tombstones_on_reimport`
- **Trigger:**
  1. Hold a live `.vault.lock` (`age < 15s` `STALE_LOCK_AGE`) past the `3s` wait timeout, then test an expired `> 15s` orphan `.vault.lock`.
  2. Call `import_archive` with a legacy `v2` archive containing foreign-machine `agsv3:` ciphertexts alongside valid profiles, and separately re-import a previously deleted account from an encrypted `v3` backup.
- **Expected Invariants:**
  1. Timed-out waiters return `Err("Timed out waiting for active vault lock...")` without deleting the live `.vault.lock`; `>= 15s` stale locks recover cleanly.
  2. Foreign-machine `agsv3:` archives fail fast under a single `.vault.lock` before mutating existing profiles on disk; valid re-imports clear matching `tombstone_digests` symmetrically.

## `TC-VLT-009` — Argon2id + AES-256-GCM Portable Backup Cross-Machine Restore, AAD Tamper & Passphrase Security (`VLT-001` / `SEC-002` / `SEC-003`)
- **Tier:** `[AI-AUTO]` + `[AI-E2E-IDE]` (`proptest` 128 cases + Rust UT + CLI Contract + Suite A + Playwright E2E) · **OS:** Windows, Linux, macOS
- **Automated In:**
  - `core/src/vault/cipher.rs::tests::portable_argon2id_archive_roundtrip_aad_tamper_and_dos_bounds`
  - `core/src/vault/mod.rs::tests::encrypted_v3_backup_is_portable_across_machines_rejects_bad_passphrase_and_tampered_aad`
  - `core/tests/proptest_invariants.rs::prop_portable_argon2id_archive_roundtrip_aad_binding_and_wrong_passphrase_rejection`
  - `core/tests/cli_contract.rs::cli_encrypted_backup_passphrase_security_contracts_and_aad_tamper_rejection`
  - `extension/e2e/specs/10-oauth-pkce-multichannel-backup-and-settings.e2e.ts` & `01-onboarding-and-vault.e2e.ts`
- **Trigger:**
  1. Export from Machine Seed A (`m_cost = 65536`, `t_cost = 3`, `p_cost = 1`) with an `>= 8`-char UTF-8 passphrase (including intentional spaces) via `stdin`; verify `< 8`-char passphrases fail with `WEAK_PASSPHRASE` (`0` files written) and `--passphrase` on CLI `argv` fails with `INVALID_ARGS` (`0` secret echo).
  2. Attempt import into Machine Seed B with no passphrase (`PASSPHRASE_REQUIRED`), wrong/trimmed passphrase (`INVALID_PASSPHRASE`), tampered KDF metadata (`m_cost` / `t_cost` / `p_cost` / `salt` -> `INVALID_PASSPHRASE`), and DoS-inflated KDF bounds (`m_cost = 4 GiB` -> `IMPORT_FAILED`).
  3. Import into Machine Seed B with the exact passphrase, and separately import a legacy `ag-account-switcher-archive-v2` archive with zero passphrase prompt.
- **Expected Invariants:**
  1. Exported archive on disk contains zero raw `refresh_token` / `access_token` / `id_token` / email substrings; every export uses a fresh 16-byte `OsRng` salt and 12-byte `OsRng` nonce.
  2. Failed decryptions and AAD tampering never mutate existing profiles in Machine B's vault, and never echo passphrases in `stdout`, `stderr`, `OutputChannel`, or notifications.
  3. Valid cross-machine import re-seals all grants to Machine B's local `agsv3:` key (undecryptable by Machine A), while legacy `v2` archives remain backward-compatible.

## `TC-VLT-010` — Per-Vault `.machine-seed` Container Fallback & Legacy Static-Seed Auto-Migration
- **Tier:** `[AI-AUTO]` · **OS:** Windows, Linux, macOS
- **Automated In:** `core/src/vault/cipher.rs::tests::container_fallback_seed_migrates_legacy_static_ciphertext_read_only` & `core/src/vault/mod.rs::tests::headless_container_empty_machine_uid_generates_unique_per_vault_seed_and_migrates_legacy_static`
- **Trigger:** Open two separate vaults with `hw_uid = None` / whitespace (simulating containers/VMs without `machine_uid`), with Vault 1 pre-seeded with an account encrypted under the legacy static `"ag-local-workstation-seed"`.
- **Expected Invariants:**
  1. Each vault atomically creates a distinct 64-hex-char (`32`-byte `OsRng`) `<vault_root>/.machine-seed` (`0600` on POSIX), redacted in `Debug` output.
  2. Vault 1 transparently decrypts and auto-migrates the legacy static-seed record onto its per-vault `.machine-seed` on `list_accounts()`, after which neither the static seed nor Vault 2 can decrypt Vault 1's on-disk ciphertext.
