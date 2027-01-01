//! Deep Offline SQLite `state.vscdb`, Lock Contention, and Cross-OS `~/.gemini` Slot Isolation Tests.

use ag_switcher_core::domain::{AccountProfile, GrantTrack, OAuthGrant, TelemetryIds};
use ag_switcher_core::spec::{
    VSCDB_KEY_AUTH_STATUS, VSCDB_KEY_GOOGLE_EXTENSION, VSCDB_KEY_JETSKI_INIT_STATE,
    VSCDB_KEY_ONBOARDING_DONE,
};
use ag_switcher_core::targets::keyring_store::{
    build_standard_slot_wire_bounded, parse_stored_grant_state, parse_stored_grant_wire,
    read_standard_slot_with_fallback, read_unified_slot_with, read_unified_slot_with_fallback,
    write_gemini_fallback_files_in_dir, write_standard_slot_with, write_unified_slot_with,
    GeminiFileScope, SecretStoreBackend, SlotReadState,
};
use ag_switcher_core::targets::vscdb_store::{
    read_grant_from_vscdb_path, stage_profile_in_vscdb_path, sync_telemetry_storage_json_path,
    StorageClientKind,
};
use rusqlite::{params, Connection, TransactionBehavior};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::sync::Mutex;
use tempfile::tempdir;

#[derive(Default)]
struct InMemoryKeyring {
    entries: Mutex<HashMap<(String, String), String>>,
}

impl SecretStoreBackend for InMemoryKeyring {
    fn get_secret(&self, service: &str, account: &str) -> Result<Option<String>, String> {
        let guard = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        Ok(guard
            .get(&(service.to_string(), account.to_string()))
            .cloned())
    }

    fn put_secret(&self, service: &str, account: &str, value: &str) -> Result<(), String> {
        let mut guard = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        guard.insert(
            (service.to_string(), account.to_string()),
            value.to_string(),
        );
        Ok(())
    }
}

fn build_profile(
    id: &str,
    email: &str,
    track: GrantTrack,
    project: Option<&str>,
) -> AccountProfile {
    let mut grants = BTreeMap::new();
    grants.insert(
        track,
        OAuthGrant {
            access_token: format!("ya29.access_{}_{}", track.as_label(), id),
            refresh_token: format!("1//refresh_{}_{}", track.as_label(), id),
            expires_in: 3600,
            expires_at: 1_900_000_000,
            token_type: "Bearer".to_string(),
            id_token: None,
        },
    );
    AccountProfile {
        id: id.to_string(),
        email: email.to_string(),
        display_name: Some("Nguyễn Văn A — QA".to_string()),
        project_id: project.map(str::to_string),
        preferred_track: track,
        grants,
        telemetry: Some(TelemetryIds::generate_random()),
        quota: None,
        disabled: false,
        banned: false,
        validation_blocked: false,
        validation_url: None,
        appeal_url: None,
        created_at: 1_800_000_000,
        last_used: 1_800_000_000,
    }
}

#[test]
fn offline_vscdb_creates_exact_backup_clears_stale_jetski_and_preserves_custom_keys() {
    let tmp = tempdir().expect("tempdir");
    // Exercise non-ASCII Unicode + whitespace directory name across Windows/Linux/macOS
    let nested = tmp.path().join("Nguyễn Văn A - IDE Profile");
    fs::create_dir_all(&nested).expect("create unicode dir");
    let db_path = nested.join("state.vscdb");

    {
        let conn = Connection::open(&db_path).expect("seed sqlite");
        conn.execute(
            "CREATE TABLE ItemTable (key TEXT UNIQUE ON CONFLICT REPLACE, value BLOB)",
            [],
        )
        .expect("create ItemTable");
        conn.execute(
            "INSERT INTO ItemTable (key, value) VALUES (?1, ?2)",
            params!["workbench.sideBar.location", "left"],
        )
        .expect("insert custom key");
        conn.execute(
            "INSERT INTO ItemTable (key, value) VALUES (?1, ?2)",
            params![VSCDB_KEY_JETSKI_INIT_STATE, "stale-session-pointer"],
        )
        .expect("insert stale jetski state");
    }
    let original_bytes = fs::read(&db_path).expect("read original db");

    // 1. Consumer Gmail account (even on EnterpriseGcp track, ToS flag MUST be forced false!)
    let consumer = build_profile(
        "p-gmail",
        "dev.user@gmail.com",
        GrantTrack::EnterpriseGcp,
        None,
    );
    let staged = stage_profile_in_vscdb_path(&db_path, StorageClientKind::DesktopApp, &consumer)
        .expect("stage consumer");
    assert!(staged);

    let backup_path = nested.join("state.vscdb.backup");
    assert!(
        backup_path.is_file(),
        ".vscdb.backup must be created before mutation"
    );
    assert_eq!(
        fs::read(&backup_path).expect("read backup"),
        original_bytes,
        ".vscdb.backup must match pre-mutation bytes exactly"
    );

    let discovered = read_grant_from_vscdb_path(&db_path)
        .expect("read grant")
        .expect("grant exists");
    assert_eq!(discovered.email.as_deref(), Some("dev.user@gmail.com"));
    assert_eq!(discovered.refresh_token, "1//refresh_gcp_p-gmail");
    assert!(
        !discovered.is_gcp_tos,
        "Personal @gmail.com must force is_gcp_tos=false"
    );

    {
        let verify_conn = Connection::open(&db_path).expect("open verify");
        let preserved: String = verify_conn
            .query_row(
                "SELECT CAST(value AS TEXT) FROM ItemTable WHERE key = 'workbench.sideBar.location'",
                [],
                |r| r.get(0),
            )
            .expect("custom key preserved");
        assert_eq!(preserved, "left");

        let stale_count: i64 = verify_conn
            .query_row(
                "SELECT COUNT(*) FROM ItemTable WHERE key = ?1",
                params![VSCDB_KEY_JETSKI_INIT_STATE],
                |r| r.get(0),
            )
            .expect("count stale");
        assert_eq!(
            stale_count, 0,
            "Stale jetskiStateSync.agentManagerInitState must be deleted"
        );

        let onboarding: String = verify_conn
            .query_row(
                "SELECT CAST(value AS TEXT) FROM ItemTable WHERE key = ?1",
                params![VSCDB_KEY_ONBOARDING_DONE],
                |r| r.get(0),
            )
            .expect("onboarding flag");
        assert_eq!(onboarding, "true");
    }

    // 2. Corporate Enterprise GCP account sets lastLoginStrategy = "gcp" & enterprisePreferences
    let enterprise = build_profile(
        "p-corp",
        "staff@acme-enterprise.io",
        GrantTrack::EnterpriseGcp,
        Some("acme-vertex-prod"),
    );
    stage_profile_in_vscdb_path(&db_path, StorageClientKind::AntigravityIde, &enterprise)
        .expect("stage enterprise");

    let verify_conn = Connection::open(&db_path).expect("open verify 2");
    let ext_json: String = verify_conn
        .query_row(
            "SELECT CAST(value AS TEXT) FROM ItemTable WHERE key = ?1",
            params![VSCDB_KEY_GOOGLE_EXTENSION],
            |r| r.get(0),
        )
        .expect("google extension bucket");
    let parsed_ext: Value = serde_json::from_str(&ext_json).expect("valid json");
    let ag_bucket = &parsed_ext["antigravity-storage"];
    assert_eq!(ag_bucket["agy.onboarding.lastLoginIsGcpTos"], "true");
    assert_eq!(ag_bucket["agy.onboarding.lastLoginStrategy"], "gcp");

    let auth_status: String = verify_conn
        .query_row(
            "SELECT CAST(value AS TEXT) FROM ItemTable WHERE key = ?1",
            params![VSCDB_KEY_AUTH_STATUS],
            |r| r.get(0),
        )
        .expect("auth status");
    assert!(auth_status.contains("staff@acme-enterprise.io"));
}

#[test]
fn offline_vscdb_handles_sqlite_busy_exclusive_lock_gracefully() {
    let tmp = tempdir().expect("tempdir");
    let db_path = tmp.path().join("locked_state.vscdb");

    let mut blocker = Connection::open(&db_path).expect("open blocker");
    blocker
        .execute(
            "CREATE TABLE ItemTable (key TEXT UNIQUE ON CONFLICT REPLACE, value BLOB)",
            [],
        )
        .expect("create table");
    blocker
        .execute(
            "INSERT INTO ItemTable (key, value) VALUES ('sentinel', 'untouched')",
            [],
        )
        .expect("seed sentinel");

    // Hold an EXCLUSIVE write transaction on `blocker` while attempting `stage_profile_in_vscdb_path`.
    let exclusive_tx = blocker
        .transaction_with_behavior(TransactionBehavior::Exclusive)
        .expect("acquire exclusive lock");
    exclusive_tx
        .execute(
            "INSERT OR REPLACE INTO ItemTable (key, value) VALUES ('sentinel', 'locked-by-ide')",
            [],
        )
        .expect("write inside exclusive tx");

    let profile = build_profile("p-lock", "busy@example.com", GrantTrack::Unified, None);
    let err_res = stage_profile_in_vscdb_path(&db_path, StorageClientKind::DesktopApp, &profile);
    assert!(
        err_res.is_err(),
        "Locked state.vscdb must fail cleanly after busy_timeout instead of corrupting DB"
    );

    exclusive_tx.commit().expect("release exclusive tx");
    let check: String = blocker
        .query_row(
            "SELECT CAST(value AS TEXT) FROM ItemTable WHERE key = 'sentinel'",
            [],
            |r| r.get(0),
        )
        .expect("query after lock release");
    assert_eq!(check, "locked-by-ide");
}

#[test]
fn keyring_and_gemini_file_fallback_enforce_strict_cross_slot_isolation() {
    let tmp = tempdir().expect("tempdir");
    let gemini_dir = tmp.path().join(".gemini");
    let keyring = InMemoryKeyring::default();

    let uni_profile = build_profile("acc-uni", "uni@example.com", GrantTrack::Unified, None);
    let std_profile = build_profile("acc-std", "std@example.com", GrantTrack::Standard, None);

    // 1. Activate Unified-only profile
    assert!(write_unified_slot_with(&keyring, &uni_profile, true).expect("write uni"));
    assert!(!write_standard_slot_with(&keyring, &uni_profile).expect("null std"));
    write_gemini_fallback_files_in_dir(&gemini_dir, &uni_profile, GeminiFileScope::AllLocal)
        .expect("write gemini files uni");

    assert!(gemini_dir.join("antigravity-unified-session").is_file());
    assert!(
        !gemini_dir.join("oauth_creds.json").exists(),
        "Standard oauth_creds.json must be absent when Unified-only profile is active"
    );
    assert_eq!(
        read_unified_slot_with(&keyring)
            .expect("read uni")
            .expect("present")
            .refresh_token,
        "1//refresh_unified_acc-uni"
    );

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(gemini_dir.join("jetski-standalone-oauth-token-unified"))
            .expect("metadata")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(
            mode, 0o600,
            "Unix fallback credential files must be restricted to 0600"
        );
    }

    // 2. Switch to Standard-only profile -> Unified slot MUST become {"token": null} and session marker deleted!
    assert!(!write_unified_slot_with(&keyring, &std_profile, true).expect("null uni"));
    assert!(write_standard_slot_with(&keyring, &std_profile).expect("write std"));
    write_gemini_fallback_files_in_dir(&gemini_dir, &std_profile, GeminiFileScope::AllLocal)
        .expect("write gemini files std");

    assert!(
        !gemini_dir.join("antigravity-unified-session").exists(),
        "antigravity-unified-session must be deleted when switching to Standard-only profile"
    );
    assert!(gemini_dir.join("oauth_creds.json").is_file());
    assert!(
        read_unified_slot_with(&keyring)
            .expect("read nulled uni")
            .is_none(),
        "Unified keyring slot must resolve to None after switching to Standard-only profile"
    );

    let file_uni_raw =
        fs::read_to_string(gemini_dir.join("jetski-standalone-oauth-token-unified")).expect("read");
    assert!(parse_stored_grant_wire(&file_uni_raw, GrantTrack::Unified)
        .expect("parse nulled file")
        .is_none());
}

#[test]
fn vscdb_symmetrically_sets_and_deletes_top_level_strategy_rows_and_preserves_corrupt_storage_json()
{
    let tmp = tempdir().expect("tempdir");
    let db_path = tmp.path().join("state.vscdb");

    // 1. Enterprise GCP profile sets both top-level `*.onboarding.lastLoginStrategy = "gcp"` rows.
    let enterprise = build_profile(
        "p-corp-strategy",
        "lead@acme-enterprise.io",
        GrantTrack::EnterpriseGcp,
        Some("acme-vertex-1"),
    );
    stage_profile_in_vscdb_path(&db_path, StorageClientKind::AntigravityIde, &enterprise)
        .expect("stage enterprise");

    {
        let conn = Connection::open(&db_path).expect("open verify enterprise");
        for key in [
            "agy.onboarding.lastLoginStrategy",
            "jetski.onboarding.lastLoginStrategy",
        ] {
            let val: String = conn
                .query_row(
                    "SELECT CAST(value AS TEXT) FROM ItemTable WHERE key = ?1",
                    params![key],
                    |r| r.get(0),
                )
                .expect("enterprise strategy row must exist");
            assert_eq!(val, "gcp");
        }
    }

    // 2. Switching back to a consumer Gmail account deletes both top-level strategy rows cleanly.
    let consumer = build_profile(
        "p-consumer-strategy",
        "dev@gmail.com",
        GrantTrack::Standard,
        None,
    );
    stage_profile_in_vscdb_path(&db_path, StorageClientKind::AntigravityIde, &consumer)
        .expect("stage consumer");

    {
        let conn = Connection::open(&db_path).expect("open verify consumer");
        for key in [
            "agy.onboarding.lastLoginStrategy",
            "jetski.onboarding.lastLoginStrategy",
        ] {
            let count: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM ItemTable WHERE key = ?1",
                    params![key],
                    |r| r.get(0),
                )
                .expect("count strategy row");
            assert_eq!(count, 0, "Stale {} row must be deleted for consumer", key);
        }
    }

    // 3. Corrupt storage.json is never clobbered with `{}`.
    let storage_json = tmp.path().join("storage.json");
    fs::write(&storage_json, "{broken-json-sentinel").expect("seed corrupt storage.json");
    let wrote = sync_telemetry_storage_json_path(&storage_json, &TelemetryIds::generate_random())
        .expect("corrupt storage.json skips cleanly");
    assert!(!wrote);
    assert_eq!(
        fs::read_to_string(&storage_json).expect("read back"),
        "{broken-json-sentinel"
    );
}

#[test]
fn scoped_slot_isolation_and_windows_wire_bound_prevent_stale_fallback_resurrection() {
    let tmp = tempdir().expect("tempdir");
    let gemini_dir = tmp.path().join(".gemini");
    let keyring = InMemoryKeyring::default();

    let mut uni_profile = build_profile("acc-u2", "uni2@example.com", GrantTrack::Unified, None);
    uni_profile
        .grants
        .get_mut(&GrantTrack::Unified)
        .expect("uni grant")
        .id_token = Some(format!("eyJhbGciOiJSUzI1NiJ9.{}.sig", "x".repeat(3200)));
    let std_profile = build_profile("acc-s2", "std2@example.com", GrantTrack::Standard, None);

    // 1. Seed Unified across all scopes, then switch to Standard-only with DesktopAndHub scope.
    write_gemini_fallback_files_in_dir(&gemini_dir, &uni_profile, GeminiFileScope::AllLocal)
        .expect("seed uni");
    write_gemini_fallback_files_in_dir(&gemini_dir, &std_profile, GeminiFileScope::DesktopAndHub)
        .expect("switch std desktop scope");

    // Even antigravity-cli unified file & marker MUST be cleared so CLI never resurrects Unified.
    let cli_uni_raw = fs::read_to_string(
        gemini_dir
            .join("antigravity-cli")
            .join("antigravity-oauth-token-unified"),
    )
    .expect("read cli uni");
    assert_eq!(
        parse_stored_grant_state(&cli_uni_raw, GrantTrack::Unified).expect("parse cli uni"),
        SlotReadState::ExplicitlyCleared
    );
    assert!(!gemini_dir
        .join("antigravity-cli")
        .join("antigravity-oauth-token-unified-session")
        .exists());

    // 2. Authoritative Keyring `{"token": null}` blocks stale disk fallback for BOTH slots.
    assert!(!write_unified_slot_with(&keyring, &std_profile, true).expect("clear uni keyring"));
    write_gemini_fallback_files_in_dir(&gemini_dir, &uni_profile, GeminiFileScope::AllLocal)
        .expect("reseed stale uni files on disk");
    assert!(
        read_unified_slot_with_fallback(&keyring, Some(&gemini_dir), true)
            .expect("read uni with fallback")
            .is_none(),
        "ExplicitlyCleared Unified keyring must never fall back to stale disk files"
    );

    assert!(!write_standard_slot_with(&keyring, &uni_profile).expect("clear std keyring"));
    write_gemini_fallback_files_in_dir(&gemini_dir, &std_profile, GeminiFileScope::AllLocal)
        .expect("reseed stale std files on disk");
    assert!(
        read_standard_slot_with_fallback(&keyring, Some(&gemini_dir), true)
            .expect("read std with fallback")
            .is_none(),
        "ExplicitlyCleared Standard keyring must never fall back to stale disk files"
    );

    // 3. Plain-JSON wire bounded to Windows 2560-byte Credential Manager limit compacts cleanly.
    let mut big_std = std_profile.clone();
    big_std
        .grants
        .get_mut(&GrantTrack::Standard)
        .expect("std grant")
        .id_token = Some(format!("eyJhbGciOiJSUzI1NiJ9.{}.sig", "y".repeat(3200)));
    let bounded =
        build_standard_slot_wire_bounded(None, &big_std, false, Some(2_560)).expect("bounded");
    assert!(bounded.len() <= 2_560);
    assert_eq!(
        parse_stored_grant_wire(&bounded, GrantTrack::Standard)
            .expect("parse bounded")
            .expect("grant")
            .refresh_token,
        "1//refresh_standard_acc-s2"
    );
}
