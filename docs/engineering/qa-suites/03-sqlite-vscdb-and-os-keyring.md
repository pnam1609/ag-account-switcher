# QA Suite 03 — Offline SQLite `state.vscdb`, `prost` Codec & Cross-OS Keyring (`TC-SQL-*`, `TC-KEY-*`)

Covers `core/src/targets/{vscdb_store,keyring_store}.rs`, `core/src/codec/mod.rs`, `core/src/spec/mod.rs`, `core/tests/{proptest_invariants,vscdb_and_keyring_targets,domain_spec_codec_and_targets}.rs`, and `.github/workflows/ci.yml`.

---

## `TC-SQL-001` — Offline-Only `state.vscdb` Backup, Stale Jetski Cleanup & Key Preservation
- **Tier:** `[AI-AUTO]` · **OS:** Windows, Linux, macOS
- **Automated In:** `core/tests/vscdb_and_keyring_targets.rs::offline_vscdb_creates_exact_backup_clears_stale_jetski_and_preserves_custom_keys`
- **Preconditions:** SQLite `ItemTable` inside a Unicode + whitespace directory (`Nguyễn Văn A - IDE Profile`) pre-populated with `workbench.sideBar.location = "left"` and stale `jetskiStateSync.agentManagerInitState`.
- **Trigger:** Run `stage_profile_in_vscdb_path` -> `read_grant_from_vscdb_path`.
- **Expected Invariants:**
  1. `state.vscdb.backup` is created prior to write and matches original DB bytes 100%.
  2. `jetskiStateSync.agentManagerInitState` is deleted, `workbench.sideBar.location` survives untouched, and OAuth + onboarding keys roundtrip cleanly.

## `TC-SQL-002` — Locked `state.vscdb` (`SQLITE_BUSY`) Non-Corruption Guard (Chaos Tour 2.4)
- **Tier:** `[AI-AUTO]` · **OS:** Windows, Linux, macOS
- **Automated In:** `core/tests/vscdb_and_keyring_targets.rs::offline_vscdb_handles_sqlite_busy_exclusive_lock_gracefully`
- **Preconditions:** Second `rusqlite::Connection` holds an uncommitted `TransactionBehavior::Exclusive` lock on `state.vscdb`.
- **Trigger:** Attempt `stage_profile_in_vscdb_path` past `busy_timeout(2000ms)`.
- **Expected Invariants:** Returns `Err` cleanly after bounded timeout; once exclusive lock commits, `ItemTable` integrity is 100% preserved.

## `TC-SQL-003` — Personal Consumer Domain GCP ToS Override & Suffix-Spoof Defense (Chaos Tour 4.3)
- **Tier:** `[AI-AUTO]` (`proptest` 128 cases + spoof matrix) · **OS:** Windows, Linux, macOS
- **Automated In:** `core/tests/proptest_invariants.rs::prop_prost_unified_state_roundtrip_and_consumer_tos_guard` & `core/tests/domain_spec_codec_and_targets.rs::spec_consumer_email_classifier_resists_case_whitespace_and_suffix_spoofing`
- **Trigger:** Encode unified state with `is_gcp_tos = true` across consumer emails (`@GMAIL.COM`, `@googlemail.com`, `@outlook.com`, `@hotmail.com`, `@live.com`, `@icloud.com`, `@yahoo.com`) vs. enterprise/spoof domains (`@acme.io`, `@notgmail.com`, `gmail.com@enterprise.io`).
- **Expected Invariants:** Consumer domains always force `is_gcp_tos == false` (preventing stuck GCP ToS prompts), while enterprise domains honor `is_gcp_tos` and `agy.onboarding.lastLoginStrategy = "gcp"`.

## `TC-SQL-004` — Corrupt Protobuf Resilience, Legacy Token Envelope & JWT Email Extraction
- **Tier:** `[AI-AUTO]` · **OS:** Windows, Linux, macOS
- **Automated In:** `core/tests/domain_spec_codec_and_targets.rs::codec_handles_corrupt_wire_legacy_direct_token_json_fallback_and_jwt_email`
- **Trigger:** Pass invalid base64, truncated `[0xFF, 0xFF, 0x7F]` Protobuf wire bytes, `legacy_direct_token`-only envelopes (carrying an `id_token` JWT), and `authStateWithContextSentinelKey`-only JSON envelopes into `decode_unified_oauth_state_b64`.
- **Expected Invariants:** Malformed bytes return `Err` with zero panics; legacy and JSON fallback envelopes decode refresh tokens, millisecond-normalized expiry, and JWT email claims accurately.

## `TC-KEY-001` — `go-keyring` Unified (`2.40+`) vs. Standard Cross-Slot Nulling & macOS Base64 Parity (Chaos Tour 4.1)
- **Tier:** `[AI-AUTO]` (`proptest` 128 cases + file-store roundtrip) · **OS:** Windows, Linux, macOS
- **Automated In:** `core/tests/proptest_invariants.rs::prop_keyring_cross_slot_wire_and_macos_b64_parity` & `core/tests/vscdb_and_keyring_targets.rs::keyring_and_gemini_file_fallback_enforce_strict_cross_slot_isolation`
- **Trigger:** Activate a `Unified`-only profile, then switch to a `Standard`-only profile across `InMemoryKeyring`, `go-keyring-base64:` wire mode, and `write_gemini_fallback_files_in_dir`.
- **Expected Invariants:**
  1. Switching to `Standard`-only writes `{"token": null, "aicode_scope_sign_out_attempted_at": ...}` to `gemini:antigravity-unified` and deletes `~/.gemini/antigravity-unified-session`.
  2. Switching to `Unified`-only nulls `gemini:antigravity` and deletes `~/.gemini/oauth_creds.json`.

## `TC-KEY-002` — Disk-First `0600` Credential Commit & Fault-Tolerant Linux Keyring Fallback Without D-Bus / KWallet / Localized `secret-tool` Errors (Chaos Tour 5.2)
- **Tier:** `[AI-AUTO]` / `[AI-SANDBOX]` · **OS:** Linux (`ubuntu-latest`) + Cross-OS unit tests
- **Automated In:** `core/src/targets/keyring_store.rs::tests`, `.github/workflows/ci.yml` (`Verify headless Linux file-fallback & 0600 permissions without D-Bus`)
- **Trigger:** Execute `sync_shared_host_credentials_with` against a failing `SecretStoreBackend` (simulating KWallet, Wayland portal, or non-English localized `secret-tool` stderr with embedded tokens), plus `vscdb_and_keyring_targets` and `cli_contract` with `DBUS_SESSION_BUS_ADDRESS`, `DISPLAY`, and `WAYLAND_DISPLAY` unset.
- **Expected Invariants:** Atomic `0600` `~/.gemini/*` token and per-slot `*-unified-session` files are committed *before* OS Keyring writes; on Linux, any non-zero `secret-tool` failure degrades gracefully with a redacted warning instead of aborting the switch; fallback files under `~/.gemini/*` enforce exact `0o600` Unix mode bits.

## `TC-KEY-003` — macOS Ephemeral Keychain & Mach-O Sidecar IPC Verification (Chaos Tour 5.3)
- **Tier:** `[AI-SANDBOX]` · **OS:** macOS (`macos-15`)
- **Automated In:** `.github/workflows/ci.yml` (`Verify macOS ephemeral Keychain & Mach-O Sidecar IPC`)
- **Trigger:** Create and unlock an ephemeral Keychain (`security create-keychain`) in CI, run `targets::keyring_store` unit tests, and run Node `CoreClient` Suite A against the compiled macOS `ag-switcher-core` binary.
- **Expected Invariants:** Native `security-framework` reads/writes succeed without interactive modal hangs; temporary Keychain is deleted and user search list restored on exit.
