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

## `TC-VLT-007` — Portable Backup Roundtrip Across Unicode & Whitespace Paths (Chaos Tour 5.1)
- **Tier:** `[AI-SANDBOX]` · **OS:** Windows, Linux, macOS
- **Automated In:** `core/tests/cli_contract.rs::cli_ping_list_backup_remove_and_redacted_account_views` & `extension/test/run-qa.mjs` (`Real Sidecar IPC E2E Contract`)
- **Preconditions:** Temporary vault path containing spaces and non-ASCII Unicode (`Nguyễn Văn A — E2E Vault`).
- **Trigger:** Execute `import-backup --json` -> `list --json` -> `export-backup --json` -> `remove --json` through both CLI and `CoreClient`.
- **Expected Invariants:** Backup writes atomically (`0600` on POSIX), restores exact account count, and `list --json` `AccountView` contains zero raw `access_token` or `refresh_token` substrings.

## `TC-VLT-008` — Active `.vault.lock` Timeout Preservation & Atomic Foreign-Machine `agsv3:` Import Rejection
- **Tier:** `[AI-AUTO]` · **OS:** Windows, Linux, macOS
- **Automated In:** `core/src/vault/mod.rs::tests::advisory_lock_never_steals_live_lock_on_timeout_but_recovers_stale_lock` & `import_archive_rejects_foreign_agsv3_atomically_and_clears_tombstones_on_reimport`
- **Trigger:**
  1. Hold a live `.vault.lock` (`age < 15s` `STALE_LOCK_AGE`) past the `3s` wait timeout, then test an expired `> 15s` orphan `.vault.lock`.
  2. Call `import_archive` with an archive containing foreign-machine `agsv3:` ciphertexts alongside valid profiles, and separately re-import a previously deleted account.
- **Expected Invariants:**
  1. Timed-out waiters return `Err("Timed out waiting for vault lock...")` without deleting the live `.vault.lock`; `>= 15s` stale locks recover cleanly.
  2. Foreign-machine `agsv3:` archives fail fast under a single `.vault.lock` before mutating existing profiles on disk; valid re-imports clear matching `tombstone_digests` symmetrically.
