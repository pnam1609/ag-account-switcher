# Black-Box Interoperability & Sidecar Protocol Specification

This document defines the purely factual external protocols, storage formats, and JSON IPC contracts that `ag-switcher-core` implements to interoperate with official Google Antigravity clients (`agy` CLI/Hub, Antigravity Desktop, Antigravity IDE, and the `google.google-antigravity` VS Code extension) and the `ag-account-switcher` TypeScript Extension Host.

---

## 1. Google OAuth2 & Cloud Code Upstream Endpoints

### 1.1 OAuth2 Endpoints & Public Client Tracks
- Authorization endpoint: `https://accounts.google.com/o/oauth2/v2/auth` (with `code_challenge_method=S256` PKCE, `access_type=offline`, `prompt=consent`, loopback redirect `http://127.0.0.1:<ephemeral_port>/oauth-callback`).
- Token exchange / refresh endpoint: `https://oauth2.googleapis.com/token`.
- User profile endpoint: `https://www.googleapis.com/oauth2/v2/userinfo`.
- Supported official Antigravity OAuth tracks:
  1. **`standard`**: Public Antigravity IDE/CLI consumer OAuth client (`1071006060591-...`), standard Google Cloud + userinfo + `aicode` consumer scopes, `is_gcp_tos = false`.
  2. **`unified`**: Antigravity 2.40+ / `agy` 1.6.5+ unified personal client (`884354919052-...`), consumer scopes (including `https://www.googleapis.com/auth/aicode`), `is_gcp_tos = false`.
  3. **`gcp`**: Enterprise / Vertex AI client (`884354919052-...`), `https://www.googleapis.com/auth/flexible-api` + cloud-platform scopes, `is_gcp_tos = true`.

### 1.2 Quota & Project Discovery Endpoints
- Project / subscription tier lookup (`POST`):
  - `https://daily-cloudcode-pa.googleapis.com/v1internal:loadCodeAssist`
  - `https://daily-cloudcode-pa.sandbox.googleapis.com/v1internal:loadCodeAssist`
  - `https://cloudcode-pa.googleapis.com/v1internal:loadCodeAssist`
  - Payload: `{"metadata": {"ideType": "ANTIGRAVITY"}}` -> returns `cloudaicompanionProject`, `paidTier.name` / `currentTier.name`.
  - **24h Tier/Project Cache:** Passive polls reuse cached `project_id` + `subscription_tier` when `tier_checked_at` is `< 24h` old (explicit manual `quota` refreshes always re-probe).
- Grouped 5h & weekly quota summary (`POST`):
  - `https://daily-cloudcode-pa.googleapis.com/v1internal:retrieveUserQuotaSummary`
  - `https://daily-cloudcode-pa.sandbox.googleapis.com/v1internal:retrieveUserQuotaSummary`
  - `https://cloudcode-pa.googleapis.com/v1internal:retrieveUserQuotaSummary`
  - Payload: `{"project": "<project_id | aicode-consumers>"}`, optional header `X-Aicode-Account-Track: consumer`.
  - Preserves/synthesizes per-model `ModelQuotaEntry` records (including wire `modelIds` and refreshed cached entries) so `MonitoredQuotaPool::NamedModel` works reliably after grouped summary refreshes.
- Per-model quota fallback (`POST`):
  - `https://daily-cloudcode-pa.googleapis.com/v1internal:fetchAvailableModels`
  - `https://daily-cloudcode-pa.sandbox.googleapis.com/v1internal:fetchAvailableModels`
  - `https://cloudcode-pa.googleapis.com/v1internal:fetchAvailableModels`
- **Upstream Rate-Limit Shield, Tiered Passive Polling & Bounded Concurrency:**
  - **Cross-Window Single-Leader Poll Lease:** Background `quota --passive` ticks coordinate via `~/.antigravity-switcher/.quota-poll-lease.json` under `.vault.lock` (paired with `±15%` Extension Host timer jitter) so multiple open IDE windows emit at most one passive poll cycle per `0.8 * pollIntervalSeconds` window (`skipped_by_lease: true`, `0` upstream HTTP calls on sibling windows).
  - **Tiered Standby Cadence (`--passive`):** Always polls active account(s); skips `banned`, `validation_blocked`, and `is_forbidden` standbys until manual refresh/verify; throttles healthy `100%` (`>= 99.5%`) unused standbys to `>= 30m` and other healthy standbys to `>= 15m`, while refreshing stale standbys on-demand whenever active quota drops to `<= threshold` (pre-failover).
  - **Strict `HTTP 429` `Retry-After` Backoff (Zero Endpoint Amplification):** On `429 Too Many Requests` from `loadCodeAssist`, `retrieveUserQuotaSummary`, or `fetchAvailableModels`, stops immediately without cascading across fallback/sandbox endpoints, parses & clamps `Retry-After` (`30s..=900s`, default `60s`), persists per-account cooldown in `.quota-poll-lease.json`, and preserves existing cached quota percentages without marking `is_forbidden = true`.
  - **Bounded Concurrency & Dynamic `User-Agent`:** Multi-account quota refreshes run with bounded concurrency (`<= 3` simultaneous in-flight requests) and dynamically resolve the locally installed `agy` / Antigravity release version (cached per process, falling back to `HUB_RELEASE_VERSION`).

---

## 2. Local Client Credential & Onboarding Storage Contracts

### 2.1 OS Credential Store (`go-keyring` Compatibility)
Official `agy` (1.6.5+) and Antigravity Desktop (2.40+) use `compositeTokenStorage` backed by OS Keyring entries under service `"gemini"`:
1. **Unified slot** (`service = "gemini"`, `user = "antigravity-unified"`; Windows Generic Credential target `"gemini:antigravity-unified"`):
   - JSON structure:
     ```json
     {
       "token": {
         "access_token": "<string>",
         "refresh_token": "<string>",
         "token_type": "Bearer",
         "expiry": "<RFC3339 timestamp>",
         "expires_in": 3599
       },
       "auth_method": "consumer",
       "unified": true,
       "aicode_scope_sign_out_attempted_at": 1735000000,
       "id_token_email": "user@example.com",
       "id_token": "<optional_jwt>"
     }
     ```
   - **Slot isolation rule:** `agy` strictly refreshes `gemini:antigravity-unified` against the `884354919052-...` client whenever `"token"` is non-null. When activating a `standard`-only profile, `"token"` MUST be set to `null` (preserving `aicode_scope_sign_out_attempted_at`) and `~/.gemini/antigravity-unified-session` removed so `compositeTokenStorage` falls through cleanly to the Standard slot.
2. **Standard slot** (`service = "gemini"`, `user = "antigravity"`; Windows Generic Credential target `"gemini:antigravity"`):
   - Stores the `standard` or `gcp` grant JSON (or `{"token": null}` when activating a `unified`-only profile).
   - On macOS Keychain, `go-keyring` prefixes stored payloads with `go-keyring-base64:<STANDARD_BASE64>`. To prevent macOS XARA partition (`apple-tool:` vs ad-hoc `cdhash:`) password modals across unsigned sidecar builds and `agy --hub`, `ag-switcher-core` wraps all C API probes in `SecKeychainSetUserInteractionAllowed(0)`, deletes prior entries silently via `SecItemDelete`, recreates entries over `/usr/bin/security -i` (`stdin`, zero secrets in `argv`) with `-A` (`apple-tool:` partition + unrestricted local read ACL, compacting oversized >`3.75 KB` envelopes below Apple's `4 KB` interactive line limit), and falls back seamlessly to `~/.gemini/*-unified` and `~/.gemini/*` files.
3. **Disk-first filesystem fallback & CLI files (`~/.gemini/` on Host, Headless Linux & WSL):**
   - **Write ordering & Linux fault tolerance:** `sync_shared_host_credentials` commits all atomic `0600` `~/.gemini/*` token and per-slot `*-unified-session` marker files *before* updating OS Keyring slots (`gemini:antigravity-unified` and `gemini:antigravity`). On Linux, if `secret-tool store` fails with any non-zero exit code, timeout, D-Bus/KWallet/Wayland-portal error, or non-English localized stderr after the `0600` disk commit succeeds, `ag-switcher-core` logs a redacted warning and completes the switch cleanly using the disk credentials.
   - **Unified file-fallback slots (`884354919052-...`):** `jetski-standalone-oauth-token-unified`, `antigravity-cli/antigravity-oauth-token-unified`, `antigravity/antigravity-oauth-token-unified`, and session markers `antigravity-unified-session`, `jetski-standalone-oauth-token-unified-session`, `antigravity-cli/antigravity-oauth-token-unified-session`, and `antigravity/antigravity-oauth-token-unified-session` (`"1\n"` when a Unified grant is active; all deleted alongside `{"token": null, "aicode_scope_sign_out_attempted_at": ...}` when switching to a Standard-only profile).
   - **Standard file-fallback slots (`1071006060591-...`):** `jetski-standalone-oauth-token`, `antigravity-cli/antigravity-oauth-token`, `antigravity/antigravity-oauth-token`, `oauth_creds.json` (removed when switching to a Unified-only profile so stale Standard tokens cannot leak), and `google_accounts.json` (`{"active": "<email>", "old": []}`). All written atomically (`0600` permissions on Unix/WSL).
   - **`agy` CLI Shared Server & `agy remote-control` (`v1.6.0+`) Configuration & Discovery (`~/.gemini/antigravity-cli/`):** When `cliAutoEnableSharedServer` is enabled, `ag-switcher-core` merges `"sharedServer": "auto-start"` into `antigravity-cli/settings.json` only when `sharedServer` / `shared_server` is absent. Live shared CLI daemons (`agy server` and `agy remote-control start|run|serve`) are discovered via `antigravity-cli/daemon/cli-server.json` (or `cli_<port>.json`) using targeted PID verification (`ProcessesToUpdate::Some`), preserve interrupted active turns across `antigravity-cli/jetbox_summaries_proto.pb` and `antigravity-cli/conversation_summaries.db`, and respawn with `agy remote-control start` when the recycled daemon ran in `remote-control` mode (otherwise `agy server start`).

### 2.2 SQLite `state.vscdb` (`ItemTable`) & Protobuf State Sync
VS Code, Antigravity IDE (`Antigravity IDE/User/globalStorage/state.vscdb`), and Antigravity Desktop (`Antigravity/User/globalStorage/state.vscdb`) store key-value pairs inside `CREATE TABLE ItemTable (key TEXT UNIQUE ON CONFLICT REPLACE, value BLOB)`:
- Before modifying any `state.vscdb`, create a sibling `.vscdb.backup` copy and configure `busy_timeout = 2000ms`.
- Keys updated for Antigravity IDE / Desktop targets:
  - `antigravityAuthStatus`: JSON `{ "name", "email", "apiKey": "<access_token>" }`.
  - `antigravityUnifiedStateSync.oauthToken`: Base64-encoded Protobuf map-list message where entry key `"oauthTokenInfoSentinelKey"` wraps a base64-encoded `OAuthTokenPayload` message:
    - tag `1` (`string`): `access_token`
    - tag `2` (`string`): `token_type` (`"Bearer"`)
    - tag `3` (`string`): `refresh_token`
    - tag `4` (`message`): `ProtobufTimestamp { tag 1 (int64): expiry_unix_seconds }`
    - tag `5` (`bool`): `is_gcp_tos` (forced `false` for personal consumer domains `@gmail.com`, `@googlemail.com`, `@outlook.com`, `@hotmail.com`, `@icloud.com`, `@yahoo.com`)
    - tag `6` (`string`, optional): `id_token`
  - `antigravityOnboarding`: `"true"`.
  - `jetskiStateSync.agentManagerInitState`: Deleted so stale in-memory session pointers do not collide across account switches.
- Onboarding synchronization keys (written both to `%APPDATA%/Antigravity/app_storage.json` and `ItemTable["google.google-antigravity"]["antigravity-storage"]` across installed VS Code / fork / Antigravity IDE profiles):
  - `agy.onboarding.lastLoginUsername` = `<email>`
  - `jetski.onboarding.lastLoginUsername` = `<email>`
  - `agy.onboarding.lastLoginIsGcpTos` = `"true"` | `"false"`
  - `jetski.onboarding.lastLoginIsGcpTos` = `"true"` | `"false"`
  - `agy.onboarding.lastLoginStrategy` / `jetski.onboarding.lastLoginStrategy` = `"gcp"` (present iff `is_gcp_tos == true`)
  - `ide-install-wizard-shown` = `"true"`
  - `onboardingPersonaId` = `"engineering"` (if absent)

---

## 3. Encrypted Vault v2 & Portable Encrypted Backup v3 Specification (`~/.antigravity-switcher/`)

- **Cross-Process Concurrency:** Guarded by RAII advisory lockfile `.vault.lock` (`create_new(true)`, bounded `3s` acquisition timeout preserving live locks `< 15s` old, `15s` stale-orphan recovery) and atomic temp-file-then-rename writes (`0600` permissions on Unix). `import-backup` decrypts and pre-validates archive payloads before acquiring `.vault.lock` or mutating existing profiles.
- **Local At-Rest Encryption (`agsv3:` Envelope):**
  - Master key derived via **HKDF-SHA256 (RFC 5869)** over the machine hardware identifier (or a per-vault `0600` 32-byte random hex `.machine-seed` file when `machine_uid` is empty/unavailable in containers or VMs, with automatic read-only fallback migration from legacy static seeds) with salt `"ag-account-switcher.vault.salt.v3"` and info `"ag-account-switcher.vault.aead.v3"`.
  - Encrypted with **AES-256-GCM** using a fresh CSPRNG 96-bit nonce per encryption and **Associated Data (AAD)** binding the account profile context, serialized as `agsv3:<URL_SAFE_NO_PAD_BASE64(nonce_12 || ciphertext_and_tag)>`.
- **Portable Passphrase-Encrypted Backup (`ag-account-switcher-archive-v3-encrypted` / `agsv3p:`):**
  - JSON envelope fields: `magic` (`"ag-account-switcher-archive-v3-encrypted"`), `kdf` (`"argon2id"`), `m_cost` (`65536` KiB), `t_cost` (`3`), `p_cost` (`1`), `salt` (`URL_SAFE_NO_PAD` 16-byte `OsRng`), and `ciphertext` (`agsv3p:<URL_SAFE_NO_PAD(nonce_12 || ciphertext_and_tag)>`).
  - Derives a 256-bit key via **Argon2id** (`v0x13`) over the exact UTF-8 passphrase (`>= 8` characters, zeroized in memory) and encrypts the serialized `{ exported_at, profiles }` JSON with **AES-256-GCM** using canonical KDF-header AAD (`"{magic}|{kdf}|m={m_cost}|t={t_cost}|p={p_cost}|salt={salt}"`).
  - Legacy `ag-account-switcher-archive-v2` archives remain importable on `import-backup` without requiring a passphrase.
- **Anti-Resurrection Fingerprints:** SHA-256 token digests of explicitly deleted accounts are persisted in `index.json` (`tombstone_digests` / `suppressed_fingerprints`, capped at 200), checked inside `.vault.lock` so background polling or auto-capture never resurrects a deleted account, and cleared when the user explicitly re-adds or imports that account.

---

## 4. Sidecar JSON CLI Contract (`ag-switcher-core --json <cmd>`)

All commands emit a single `ResponseEnvelope<T>` JSON line on `stdout` (`{"ok": true, "data": ...}` or `{"ok": false, "error": {"code": "...", "message": "..."}}` with secret redaction), except `oauth-login --json` which emits an NDJSON `{"event": "auth_url", ...}` line first, accepts optional Remote-SSH manual callback URLs via `stdin` (`{"manual_input": "<callback_url>"}` with strict CSRF `state` verification), and emits the final `ResponseEnvelope` before shutting down background `stdin` readers cleanly. All diagnostics write exclusively to `stderr`.

Supported commands:
- `ping [--ensure-cli-shared-server]`, `status [--passive]`, `hub-status [--workspace <dir>]`, `recommend-fallback [--exclude <id>] [--pool <any|gemini|claude|model:...>] [--threshold <0..50>] [--min-gain <pct>] [--active-pct <0..100>]`, `conv-catalog`, `list`, `remove --id <id>`, `copy-token --id <id>`, `oauth-login [--channel <standard|unified|gcp>] [--account-id <id>]`, `add-token` (secret via `stdin`), `capture [--auto]`, `switch [<id|email> | --id <id|email> | --auto [--pool <any|gemini|claude|model:...>] [--threshold <0..100>] [--min-gain <pct>]] [--sync-wsl] [--host-pid <pid>] [--no-cli-auto-shared-server]`, `quota [--id <id>] [--passive] [--poll-interval <30..3600>] [--threshold <0..50>]`, `export-backup --out <path>` (`{"passphrase":"..."}` via `stdin`; rejects `--passphrase` in `argv` and `< 8`-char passphrases with `WEAK_PASSPHRASE`), `import-backup --in <path>` (optional `{"passphrase":"..."}` via `stdin`; rejects `--passphrase` in `argv`, returns `PASSPHRASE_REQUIRED` / `INVALID_PASSPHRASE` for encrypted `v3` archives, and imports legacy `v2` archives without passphrase).
  - **`switch` resolution rules:** When a positional `<id|email>` or `--id <id|email>` is supplied, `ag-switcher-core` resolves exact profile ID first, then exact case-insensitive email match (returning `SWITCH_FAILED` if ambiguous or not found). When `--auto` is supplied *without* `--id` or positional target, `ag-switcher-core` evaluates `policy::select_failover_candidate` (defaults: `threshold = 5`, `pool = any`, `min_gain = 10`, excluding the current active account) and switches directly to the healthiest standby candidate (or returns `NO_FAILOVER_CANDIDATE` if no failover is needed/available). Passing `--id <id> --auto` (used by the Extension Host) preserves exact explicit-target Auto-Switch behavior.
