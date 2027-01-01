# Vault Cryptography, SQLite/`prost` Safety & Redaction Reference

Distilled from `trailofbits/skills/{rust-review,insecure-defaults}`, `getsentry/skills/security-review`, and `core/src/{activity,codec,targets,utils,vault}/`.

---

## 1. HKDF-AEAD Encrypted Vault & Cross-Process Locking (`vault/mod.rs`, `vault/cipher.rs`)

### 1.1 HKDF-SHA256 + AES-256-GCM AAD Contract (`agsv3:`)
- Every persisted `access_token`, `refresh_token`, and `id_token` inside `AccountProfile.grants` MUST be sealed via `cipher::seal_secret(plaintext, &profile.id)` before disk serialization.
- **Key derivation:** Derive the 256-bit key via RFC 5869 `Hkdf::<Sha256>` (`salt = "ag-account-switcher.vault.salt.v3"`, `info = "ag-account-switcher.vault.aead.v3"`).
- **Nonce uniqueness & AAD binding:** Generate a fresh 12-byte (96-bit) nonce from `rand::rngs::OsRng` on **every** write and bind `profile.id` as AES-GCM Associated Data (`Payload { msg, aad }`), encoding as `agsv3:<URL_SAFE_NO_PAD(nonce_12 || ciphertext_and_tag)>`.

### 1.2 Bounded Advisory Lock & Atomic File Commits
- **Path Traversal Guard:** Validate every `account_id` via `ensure_safe_identifier` (non-empty, ASCII alphanumeric + `-`/`_` only, zero `/` or `\`, bounded length) before constructing `accounts/<id>.json`.
- **Advisory Lock (`.vault.lock`):** Acquire `AdvisoryLock` via `OpenOptions::new().write(true).create_new(true)` with `3s` wait budget and `15s` stale-lock recovery.
- **Atomic Restricted Write:** Write JSON to `.<filename>.tmp.<uuid>`, apply `0o600` permissions on Unix, and `fs::rename` over the target path.
- **Anti-Resurrection Invariant (`tombstone_digests`):**
  - `remove_account` records 16-hex-char SHA-256 refresh-token digests (`TOMBSTONE_CAP = 200`).
  - Background `quota` refresh (`save_account_if_exists`) and `capture --auto` (`upsert_grant(..., honor_tombstones = true)`) re-verify existence and tombstone digests **while holding `.vault.lock`**.

---

## 2. Offline-Only SQLite, `prost` Codec & Keyring Invariants (`targets/`, `codec/`, `activity/`)

### 2.1 Offline-Only `state.vscdb` Mutation Discipline (`targets/vscdb_store.rs`, `codec/mod.rs`)
- **Static Portability:** Always keep `rusqlite = { features = ["bundled"] }` so `core` ships zero external `libsqlite3` dependencies.
- **Offline-Only Execution Rule:** Electron Main Process (`BaseStorageMain`) loads `state.vscdb` into RAM at IDE startup and flushes its in-memory state back to disk. Never mutate `state.vscdb` of a running IDE or standalone `Antigravity Desktop` client during `execute_account_switch`; run `sync_offline_onboarding_stores` and `stage_profile_in_vscdb` **exclusively while the target client is closed** (`!running` -> `credentials_only`).
- **Pre-Write Backup & `IMMEDIATE` Transactions:**
  1. Verify `db_path.is_file()` (never create an empty `state.vscdb` for an uninstalled client).
  2. Copy `state.vscdb` -> `state.vscdb.backup` **before** opening a write connection.
  3. Set `conn.busy_timeout(Duration::from_millis(2000))`, open a `TransactionBehavior::Immediate` transaction, and use parameterized SQL (`?1`, `?2`) exclusively.
- **Declarative `prost` State & History Sync:**
  - Encode `antigravityUnifiedStateSync.oauthToken` (`authStateWithContextSentinelKey` + `oauthTokenInfoSentinelKey`), `antigravityUnifiedStateSync.userStatus`, and `antigravityUnifiedStateSync.enterprisePreferences` using `prost::Message` types in `codec/mod.rs`.
  - Delete stale `jetskiStateSync.agentManagerInitState` so existing workspace chat threads re-bind cleanly.
  - Sync offline onboarding/ToS keys across VS Code/forks (including `User/profiles/*` and `~/.vscode-shared/sharedStorage/state.vscdb`), `Antigravity IDE` (`2.10+`), and existing `app_storage.json` files.
- **Read-Only SQLite Inspection (`activity/mod.rs`, `targets/vscdb_store.rs`, `switcher/cascade_resume.rs`):** Open every read-only SQLite probe (`conv-catalog`, `open_vscdb_readonly`, `read_authoritative_trajectory_meta`) strictly with `OpenFlags::SQLITE_OPEN_READ_ONLY` + `busy_timeout` and zero read-write `Connection::open` fallback.

### 2.2 OS Keyring `compositeTokenStorage` Slot-Isolation Invariant (`targets/keyring_store.rs`)
- **Hard Slot-to-Client Binding (`agy 1.6.5+`):**
  - `gemini:antigravity-unified` is **always** refreshed with `884354919052-...` whenever `"token"` is non-null.
  - `gemini:antigravity` is **always** refreshed with Standard `1071006060591-...`, loaded **only** when `gemini:antigravity-unified` has `"token": null` (or is absent).
- **Mandatory Cross-Slot Nulling (OS Keyring + `~/.gemini` + WSL File-Fallback Parity):**
  - When switching to a **Standard-only** account (`profile.unified_grant().is_none()`), write `{"token": null, "aicode_scope_sign_out_attempted_at": <ts>}` to `gemini:antigravity-unified` **and** all `*-oauth-token-unified` fallback files (`jetski-standalone-oauth-token-unified`, `antigravity-cli/antigravity-oauth-token-unified`, `antigravity/antigravity-oauth-token-unified`), and remove `antigravity-unified-session` on both Host and WSL.
  - When switching to a **Unified-only** account (`profile.standard_slot_grant().is_none()`), write `{"token": null}` to `gemini:antigravity` and Standard fallback files (`jetski-standalone-oauth-token`, `antigravity-cli/antigravity-oauth-token`, `antigravity/antigravity-oauth-token`), and remove stale `oauth_creds.json` on both Host and WSL.
- **macOS Zero-Popup Keychain & `fgets` Buffer Contract (`targets/keyring_store.rs`):**
  - Guard passive/write Keychain calls with `ScopedNoKeychainUi` (`SecKeychainSetUserInteractionAllowed(0)` under `KEYCHAIN_UI_MUTEX`), verify metadata-only `apple-tool:` partition access (`partition_description_allows_apple_tool` / `can_read_via_apple_security_cli_without_prompt`) before CLI capture reads, write via `/usr/bin/security -i` `stdin` (`-A`, never `-U` or `-w` in `argv`) strictly bounded by `MAX_MACOS_B64_WIRE_BYTES = 3_750` / `MAX_MACOS_SECURITY_INTERACTIVE_CMD_BYTES = 3_900` (`serialize_go_keyring_record_bounded` + `format_macos_security_add_cmd` below Apple's 4096-byte `fgets` buffer), and skip `/usr/bin/security` silently when `is_default_keychain_unlocked()` is false (relying on `0600` `~/.gemini/*` files over headless SSH).

---

## 3. Binary Parsing, Panic Prevention & Secret Redaction (`trailofbits/rust-review`)

- **Checked Slice Bounds (`switcher/cascade_resume.rs`):** Always use `usize::try_from` + `checked_add` + `.get(start..end)` when patching raw summary `.pb` checkpoints; cap varint shifts at `< 64`.
- **DTO Separation & Redaction (`protocol.rs`, `utils/redact.rs`):** `AccountProfile` MUST NEVER be emitted directly over IPC; convert strictly to `AccountView` (`protocol.rs`), construct errors via `ResponseEnvelope::err`, and configure `tracing_subscriber` on `stderr` only.
