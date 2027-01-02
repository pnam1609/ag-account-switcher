//! Offline-only transactional SQLite `state.vscdb` (`ItemTable`), onboarding, and telemetry JSON store.

use crate::codec::{
    decode_unified_oauth_state_b64, encode_enterprise_project_state_b64,
    encode_unified_oauth_state_b64, encode_user_status_state_b64,
};
use crate::domain::{AccountProfile, GrantTrack, TelemetryIds};
use crate::spec::{
    is_personal_consumer_email, VSCDB_BUCKET_AG_STORAGE, VSCDB_KEY_AUTH_STATUS,
    VSCDB_KEY_GOOGLE_EXTENSION, VSCDB_KEY_JETSKI_INIT_STATE, VSCDB_KEY_ONBOARDING_DONE,
    VSCDB_KEY_UNIFIED_OAUTH,
};
use crate::targets::keyring_store::DiscoveredExternalGrant;
use crate::targets::runtime_probe::{
    detect_running_editor_storage_folders, detect_running_editor_storage_folders_in_snapshot,
    ProcessEntriesSnapshot,
};
use crate::vault::write_atomic_private;
use rusqlite::{params, Connection, OpenFlags, OptionalExtension, TransactionBehavior};
use serde_json::{json, Map, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StorageClientKind {
    AntigravityIde,
    DesktopApp,
}

fn platform_roaming_config_base() -> Option<PathBuf> {
    if let Some(sb) = crate::sandbox::resolve_roaming_config_base() {
        return Some(sb);
    }
    #[cfg(target_os = "windows")]
    {
        std::env::var("APPDATA").ok().map(PathBuf::from)
    }
    #[cfg(target_os = "macos")]
    {
        dirs::home_dir().map(|h| h.join("Library").join("Application Support"))
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        dirs::home_dir().map(|h| h.join(".config"))
    }
}

fn candidate_app_folder_names(kind: StorageClientKind) -> &'static [&'static str] {
    match kind {
        StorageClientKind::AntigravityIde => &[
            "Antigravity IDE",
            "antigravity-ide",
            "AntigravityIDE",
            "antigravity_ide",
        ],
        StorageClientKind::DesktopApp => &["Antigravity", "antigravity"],
    }
}

pub fn find_client_global_storage_dir(kind: StorageClientKind) -> Option<PathBuf> {
    let base = platform_roaming_config_base()?;
    for folder in candidate_app_folder_names(kind) {
        let dir = base.join(folder).join("User").join("globalStorage");
        if dir.is_dir() {
            return Some(dir);
        }
    }
    None
}

pub fn find_client_vscdb_file(kind: StorageClientKind) -> Option<PathBuf> {
    let base = platform_roaming_config_base()?;
    for folder in candidate_app_folder_names(kind) {
        let db = base
            .join(folder)
            .join("User")
            .join("globalStorage")
            .join("state.vscdb");
        if db.is_file() {
            return Some(db);
        }
    }
    None
}

fn collect_offline_editor_vscdb_paths(
    running_folders: &std::collections::HashSet<&'static str>,
    any_editor_running: bool,
) -> Vec<PathBuf> {
    let mut dbs = Vec::new();
    let editor_folders = [
        "Antigravity IDE",
        "antigravity-ide",
        "AntigravityIDE",
        "antigravity_ide",
        "Antigravity",
        "antigravity",
        "Code",
        "Code - Insiders",
        "VSCodium",
        "Cursor",
        "Windsurf",
    ];

    if let Some(base) = platform_roaming_config_base() {
        for folder in editor_folders {
            if running_folders.contains(folder) {
                continue;
            }
            let user_dir = base.join(folder).join("User");
            let root_db = user_dir.join("globalStorage").join("state.vscdb");
            if root_db.is_file() {
                dbs.push(root_db);
            }
            if let Ok(entries) = fs::read_dir(user_dir.join("profiles")) {
                for entry in entries.flatten() {
                    let prof_db = entry.path().join("globalStorage").join("state.vscdb");
                    if prof_db.is_file() {
                        dbs.push(prof_db);
                    }
                }
            }
        }
    }

    if !any_editor_running {
        if let Some(home) = crate::sandbox::resolve_home_dir() {
            let shared_db = home
                .join(".vscode-shared")
                .join("sharedStorage")
                .join("state.vscdb");
            if shared_db.is_file() {
                dbs.push(shared_db);
            }
        }
    }

    dbs
}

fn open_vscdb_writable(db_path: &Path) -> Result<Connection, String> {
    let conn = Connection::open(db_path)
        .map_err(|e| format!("Failed opening SQLite {:?}: {}", db_path, e))?;
    let _ = conn.busy_timeout(Duration::from_millis(2000));
    Ok(conn)
}

fn open_vscdb_readonly(db_path: &Path) -> Result<Connection, String> {
    let conn = Connection::open_with_flags(
        db_path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|e| format!("Failed opening SQLite {:?}: {}", db_path, e))?;
    let _ = conn.busy_timeout(Duration::from_millis(1500));
    Ok(conn)
}

fn create_backup_copy(db_path: &Path) -> Result<(), String> {
    if !db_path.is_file() {
        return Ok(());
    }
    let backup_path = db_path.with_extension("vscdb.backup");
    fs::copy(db_path, &backup_path).map(|_| ()).map_err(|e| {
        format!(
            "Failed backing up {:?} -> {:?}: {}",
            db_path, backup_path, e
        )
    })
}

fn has_item_table(conn: &Connection) -> bool {
    conn.query_row(
        "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'ItemTable' LIMIT 1",
        [],
        |_| Ok(()),
    )
    .optional()
    .ok()
    .flatten()
    .is_some()
}

fn decode_blob_or_text(conn: &Connection, key: &str) -> Result<Option<String>, String> {
    use rusqlite::types::ValueRef;

    if !has_item_table(conn) {
        return Ok(None);
    }

    conn.query_row(
        "SELECT value FROM ItemTable WHERE key = ?1",
        params![key],
        |row| match row.get_ref(0)? {
            ValueRef::Text(bytes) | ValueRef::Blob(bytes) => {
                Ok(Some(String::from_utf8_lossy(bytes).into_owned()))
            }
            ValueRef::Null => Ok(None),
            _ => Ok(None),
        },
    )
    .optional()
    .map(|opt| opt.flatten())
    .map_err(|e| format!("SQLite query failed for key '{}': {}", key, e))
}

/// Apply onboarding suppression keys into an `antigravity-storage` or `app_storage.json` object map.
pub fn populate_onboarding_fields(map: &mut Map<String, Value>, email: &str, is_gcp_tos: bool) {
    let effective_gcp = !is_personal_consumer_email(email) && is_gcp_tos;
    let flag_text = if effective_gcp { "true" } else { "false" };

    map.insert(
        "agy.onboarding.lastLoginUsername".to_string(),
        Value::String(email.to_string()),
    );
    map.insert(
        "jetski.onboarding.lastLoginUsername".to_string(),
        Value::String(email.to_string()),
    );
    map.insert(
        "agy.onboarding.lastLoginIsGcpTos".to_string(),
        Value::String(flag_text.to_string()),
    );
    map.insert(
        "jetski.onboarding.lastLoginIsGcpTos".to_string(),
        Value::String(flag_text.to_string()),
    );

    if effective_gcp {
        map.insert(
            "agy.onboarding.lastLoginStrategy".to_string(),
            Value::String("gcp".to_string()),
        );
        map.insert(
            "jetski.onboarding.lastLoginStrategy".to_string(),
            Value::String("gcp".to_string()),
        );
    } else {
        map.remove("agy.onboarding.lastLoginStrategy");
        map.remove("jetski.onboarding.lastLoginStrategy");
    }

    map.insert(
        "ide-install-wizard-shown".to_string(),
        Value::String("true".to_string()),
    );
    map.entry("onboardingPersonaId".to_string())
        .or_insert_with(|| Value::String("engineering".to_string()));
}

fn compute_extension_onboarding_update(
    existing_raw: Option<&str>,
    email: &str,
    is_gcp_tos: bool,
    only_if_present: bool,
) -> Result<Option<String>, String> {
    if only_if_present && existing_raw.is_none() {
        return Ok(None);
    }

    let mut outer: Map<String, Value> = match existing_raw.map(str::trim) {
        None | Some("") => Map::new(),
        Some(raw) => match serde_json::from_str::<Map<String, Value>>(raw) {
            Ok(m) => m,
            Err(err) => {
                tracing::warn!(
                    error = %err,
                    "Skipping google.google-antigravity onboarding update because existing row is not a valid JSON object"
                );
                return Ok(None);
            }
        },
    };

    let mut bucket: Map<String, Value> = match outer.remove(VSCDB_BUCKET_AG_STORAGE) {
        None | Some(Value::Null) => Map::new(),
        Some(Value::Object(m)) => m,
        Some(Value::String(inner_json)) if inner_json.trim().is_empty() => Map::new(),
        Some(Value::String(inner_json)) => {
            match serde_json::from_str::<Map<String, Value>>(&inner_json) {
                Ok(m) => m,
                Err(err) => {
                    tracing::warn!(
                        error = %err,
                        "Skipping google.google-antigravity onboarding update because antigravity-storage string is not valid JSON"
                    );
                    return Ok(None);
                }
            }
        }
        Some(_) => {
            tracing::warn!(
                "Skipping google.google-antigravity onboarding update because antigravity-storage has unexpected non-object JSON type"
            );
            return Ok(None);
        }
    };

    populate_onboarding_fields(&mut bucket, email, is_gcp_tos);
    outer.insert(VSCDB_BUCKET_AG_STORAGE.to_string(), Value::Object(bucket));

    let serialized = serde_json::to_string(&Value::Object(outer))
        .map_err(|e| format!("Failed serializing extension onboarding bucket: {}", e))?;

    if existing_raw == Some(serialized.as_str()) {
        return Ok(None);
    }

    Ok(Some(serialized))
}

fn update_extension_onboarding_in_tx(
    tx: &rusqlite::Transaction<'_>,
    email: &str,
    is_gcp_tos: bool,
    only_if_present: bool,
) -> Result<bool, String> {
    let existing_raw: Option<String> = tx
        .query_row(
            "SELECT CAST(value AS TEXT) FROM ItemTable WHERE key = ?1",
            params![VSCDB_KEY_GOOGLE_EXTENSION],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| format!("Failed reading extension storage row: {}", e))?;

    if only_if_present && existing_raw.is_none() {
        return Ok(false);
    }

    let Some(serialized) = compute_extension_onboarding_update(
        existing_raw.as_deref(),
        email,
        is_gcp_tos,
        only_if_present,
    )?
    else {
        return Ok(false);
    };

    tx.execute(
        "INSERT OR REPLACE INTO ItemTable (key, value) VALUES (?1, ?2)",
        params![VSCDB_KEY_GOOGLE_EXTENSION, serialized],
    )
    .map_err(|e| format!("Failed writing extension onboarding bucket: {}", e))?;

    Ok(true)
}

/// Offline-only transactional write of OAuth state, Protobuf unified state, userStatus, and onboarding flags into `state.vscdb`.
pub fn stage_profile_in_vscdb(
    kind: StorageClientKind,
    profile: &AccountProfile,
) -> Result<bool, String> {
    let Some(db_path) = find_client_vscdb_file(kind) else {
        return Ok(false);
    };
    stage_profile_in_vscdb_path(&db_path, kind, profile)
}

/// Offline-only transactional write targeting an explicit `state.vscdb` file path.
pub fn stage_profile_in_vscdb_path(
    db_path: &Path,
    kind: StorageClientKind,
    profile: &AccountProfile,
) -> Result<bool, String> {
    let selected = match kind {
        StorageClientKind::DesktopApp => profile
            .unified_grant()
            .or_else(|| profile.primary_grant().map(|(_, g)| g)),
        StorageClientKind::AntigravityIde => profile
            .standard_slot_grant()
            .map(|(_, g)| g)
            .or_else(|| profile.primary_grant().map(|(_, g)| g)),
    }
    .ok_or_else(|| format!("Account '{}' has no usable OAuth grant", profile.email))?;

    let is_gcp = profile.uses_gcp_tos();
    let tos_text = if is_gcp { "true" } else { "false" };

    create_backup_copy(db_path)?;
    let mut conn = open_vscdb_writable(db_path)?;
    let existing_proto_b64 = decode_blob_or_text(&conn, VSCDB_KEY_UNIFIED_OAUTH)?;

    let updated_proto_b64 = encode_unified_oauth_state_b64(
        existing_proto_b64.as_deref(),
        &selected.access_token,
        &selected.refresh_token,
        selected.expires_at,
        is_gcp,
        selected.id_token.as_deref(),
        Some(&profile.email),
        profile.project_id.as_deref(),
    )?;

    let user_status_b64 = encode_user_status_state_b64(&profile.email);
    let auth_status_json = serde_json::to_string(&json!({
        "name": profile.display_name.as_deref().unwrap_or(&profile.email),
        "email": profile.email,
        "apiKey": selected.access_token,
    }))
    .map_err(|e| format!("Failed serializing antigravityAuthStatus: {}", e))?;

    let cloudcode_json = serde_json::to_string(&json!({
        "state": "signedIn",
        "context": {
            "project": profile.project_id.as_deref().unwrap_or(""),
            "showProjectError": false,
            "errorMessage": ""
        },
        "user": {
            "email": profile.email,
            "name": profile.display_name.as_deref().unwrap_or(&profile.email)
        }
    }))
    .map_err(|e| format!("Failed serializing cloudcode.userState: {}", e))?;

    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|e| format!("Failed starting SQLite transaction on {:?}: {}", db_path, e))?;

    tx.execute(
        "CREATE TABLE IF NOT EXISTS ItemTable (key TEXT UNIQUE ON CONFLICT REPLACE, value BLOB)",
        [],
    )
    .map_err(|e| format!("Failed ensuring ItemTable in {:?}: {}", db_path, e))?;

    for (key, val) in [
        (VSCDB_KEY_AUTH_STATUS, auth_status_json.as_str()),
        (VSCDB_KEY_UNIFIED_OAUTH, updated_proto_b64.as_str()),
        (
            "antigravityUnifiedStateSync.userStatus",
            user_status_b64.as_str(),
        ),
        ("cloudcode.userState", cloudcode_json.as_str()),
        (VSCDB_KEY_ONBOARDING_DONE, "true"),
        ("agy.onboarding.lastLoginUsername", profile.email.as_str()),
        ("agy.onboarding.lastLoginIsGcpTos", tos_text),
        (
            "jetski.onboarding.lastLoginUsername",
            profile.email.as_str(),
        ),
        ("jetski.onboarding.lastLoginIsGcpTos", tos_text),
    ] {
        tx.execute(
            "INSERT OR REPLACE INTO ItemTable (key, value) VALUES (?1, ?2)",
            params![key, val],
        )
        .map_err(|e| format!("Failed writing {}: {}", key, e))?;
    }

    if is_gcp {
        for strategy_key in [
            "agy.onboarding.lastLoginStrategy",
            "jetski.onboarding.lastLoginStrategy",
        ] {
            tx.execute(
                "INSERT OR REPLACE INTO ItemTable (key, value) VALUES (?1, ?2)",
                params![strategy_key, "gcp"],
            )
            .map_err(|e| format!("Failed writing {}: {}", strategy_key, e))?;
        }
    } else {
        for strategy_key in [
            "agy.onboarding.lastLoginStrategy",
            "jetski.onboarding.lastLoginStrategy",
        ] {
            tx.execute(
                "DELETE FROM ItemTable WHERE key = ?1",
                params![strategy_key],
            )
            .map_err(|e| format!("Failed deleting {}: {}", strategy_key, e))?;
        }
    }

    if let Some(pid) = profile
        .project_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let ent_b64 = encode_enterprise_project_state_b64(pid);
        tx.execute(
            "INSERT OR REPLACE INTO ItemTable (key, value) VALUES (?1, ?2)",
            params!["antigravityUnifiedStateSync.enterprisePreferences", ent_b64],
        )
        .map_err(|e| {
            format!(
                "Failed writing antigravityUnifiedStateSync.enterprisePreferences: {}",
                e
            )
        })?;
    } else {
        tx.execute(
            "DELETE FROM ItemTable WHERE key = ?1",
            params!["antigravityUnifiedStateSync.enterprisePreferences"],
        )
        .map_err(|e| {
            format!(
                "Failed deleting antigravityUnifiedStateSync.enterprisePreferences: {}",
                e
            )
        })?;
    }

    if let Some(ref ids) = profile.telemetry {
        tx.execute(
            "INSERT OR REPLACE INTO ItemTable (key, value) VALUES (?1, ?2)",
            params!["telemetry.serviceMachineId", ids.dev_device_id.as_str()],
        )
        .map_err(|e| format!("Failed writing telemetry.serviceMachineId: {}", e))?;
        tx.execute(
            "INSERT OR REPLACE INTO ItemTable (key, value) VALUES (?1, ?2)",
            params!["storage.serviceMachineId", ids.dev_device_id.as_str()],
        )
        .map_err(|e| format!("Failed writing storage.serviceMachineId: {}", e))?;
    }

    tx.execute(
        "DELETE FROM ItemTable WHERE key = ?1",
        params![VSCDB_KEY_JETSKI_INIT_STATE],
    )
    .map_err(|e| format!("Failed deleting {}: {}", VSCDB_KEY_JETSKI_INIT_STATE, e))?;

    update_extension_onboarding_in_tx(&tx, &profile.email, is_gcp, false)?;

    tx.commit().map_err(|e| {
        format!(
            "Failed committing SQLite transaction on {:?}: {}",
            db_path, e
        )
    })?;

    Ok(true)
}

/// Read stored OAuth grant from a client's `state.vscdb` if present.
pub fn read_grant_from_client_vscdb(
    kind: StorageClientKind,
) -> Result<Option<DiscoveredExternalGrant>, String> {
    let Some(db_path) = find_client_vscdb_file(kind) else {
        return Ok(None);
    };
    read_grant_from_vscdb_path(&db_path)
}

pub fn read_grant_from_vscdb_path(
    db_path: &Path,
) -> Result<Option<DiscoveredExternalGrant>, String> {
    if !db_path.is_file() {
        return Ok(None);
    }
    let conn = open_vscdb_readonly(db_path)?;
    let Some(proto_b64) = decode_blob_or_text(&conn, VSCDB_KEY_UNIFIED_OAUTH)? else {
        return Ok(None);
    };
    let decoded = decode_unified_oauth_state_b64(&proto_b64)?;

    let fallback_email = decode_blob_or_text(&conn, VSCDB_KEY_AUTH_STATUS)?
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|v| {
            v.get("email")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|e| e.contains('@'))
                .map(str::to_string)
        })
        .or_else(|| {
            decode_blob_or_text(&conn, "cloudcode.userState")
                .ok()
                .flatten()
                .and_then(|s| serde_json::from_str::<Value>(&s).ok())
                .and_then(|v| {
                    v.get("user")
                        .and_then(|u| u.get("email"))
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|e| e.contains('@'))
                        .map(str::to_string)
                })
        })
        .or_else(|| {
            decode_blob_or_text(&conn, "agy.onboarding.lastLoginUsername")
                .ok()
                .flatten()
                .filter(|s| s.contains('@'))
        });

    let track = if decoded.is_gcp_tos {
        GrantTrack::EnterpriseGcp
    } else {
        GrantTrack::Standard
    };

    Ok(Some(DiscoveredExternalGrant {
        track,
        access_token: decoded.access_token,
        refresh_token: decoded.refresh_token,
        expires_at: decoded.expiry_unix,
        email: decoded.email.or(fallback_email),
        id_token: decoded.id_token,
        is_gcp_tos: decoded.is_gcp_tos,
    }))
}

/// Write synthetic telemetry IDs into `<client>/User/globalStorage/storage.json` if the client directory exists.
pub fn sync_telemetry_storage_json(
    kind: StorageClientKind,
    telemetry: &TelemetryIds,
) -> Result<(), String> {
    let Some(gs_dir) = find_client_global_storage_dir(kind) else {
        return Ok(());
    };
    let _ = sync_telemetry_storage_json_path(&gs_dir.join("storage.json"), telemetry)?;
    Ok(())
}

/// Write synthetic telemetry IDs into an explicit `storage.json` path without clobbering
/// existing non-empty corrupt or unreadable JSON files.
pub fn sync_telemetry_storage_json_path(
    storage_file: &Path,
    telemetry: &TelemetryIds,
) -> Result<bool, String> {
    let mut doc: Map<String, Value> = if storage_file.exists() {
        let raw = match fs::read_to_string(storage_file) {
            Ok(s) => s,
            Err(err) => {
                tracing::warn!(
                    path = ?storage_file,
                    error = %err,
                    "Skipping storage.json telemetry update because existing file could not be read"
                );
                return Ok(false);
            }
        };
        if raw.trim().is_empty() {
            Map::new()
        } else {
            match serde_json::from_str::<Map<String, Value>>(&raw) {
                Ok(m) => m,
                Err(err) => {
                    tracing::warn!(
                        path = ?storage_file,
                        error = %err,
                        "Skipping storage.json telemetry update because existing file is not a valid JSON object"
                    );
                    return Ok(false);
                }
            }
        }
    } else {
        Map::new()
    };

    doc.insert(
        "telemetry.machineId".to_string(),
        Value::String(telemetry.machine_id.clone()),
    );
    doc.insert(
        "telemetry.macMachineId".to_string(),
        Value::String(telemetry.mac_machine_id.clone()),
    );
    doc.insert(
        "telemetry.devDeviceId".to_string(),
        Value::String(telemetry.dev_device_id.clone()),
    );
    doc.insert(
        "telemetry.sqmId".to_string(),
        Value::String(telemetry.sqm_id.clone()),
    );

    let bytes = serde_json::to_vec_pretty(&Value::Object(doc))
        .map_err(|e| format!("Failed serializing storage.json: {}", e))?;
    write_atomic_private(storage_file, &bytes)?;
    Ok(true)
}

fn sync_app_storage_json_path(app_storage_path: &Path, email: &str, is_gcp_tos: bool) -> bool {
    if !app_storage_path.is_file() {
        return false;
    }
    let raw = match fs::read_to_string(app_storage_path) {
        Ok(s) => s,
        Err(err) => {
            tracing::warn!(
                path = ?app_storage_path,
                error = %err,
                "Skipping app_storage.json update because existing file could not be read"
            );
            return false;
        }
    };
    let mut map: Map<String, Value> = if raw.trim().is_empty() {
        Map::new()
    } else {
        match serde_json::from_str::<Map<String, Value>>(&raw) {
            Ok(m) => m,
            Err(err) => {
                tracing::warn!(
                    path = ?app_storage_path,
                    error = %err,
                    "Skipping app_storage.json update because existing file is not a valid JSON object"
                );
                return false;
            }
        }
    };

    populate_onboarding_fields(&mut map, email, is_gcp_tos);
    match serde_json::to_vec_pretty(&Value::Object(map)) {
        Ok(bytes) => match write_atomic_private(app_storage_path, &bytes) {
            Ok(()) => true,
            Err(err) => {
                tracing::warn!(
                    path = ?app_storage_path,
                    error = %err,
                    "Failed writing app_storage.json"
                );
                false
            }
        },
        Err(err) => {
            tracing::warn!(
                path = ?app_storage_path,
                error = %err,
                "Failed serializing app_storage.json"
            );
            false
        }
    }
}

/// Offline-only synchronization of onboarding & ToS markers across existing `app_storage.json` files
/// and closed VS Code / fork / Antigravity `state.vscdb` databases (including custom profiles and `.vscode-shared`).
/// Strictly skips any editor that is currently running so Electron's in-RAM `BaseStorageMain` is never mutated live.
pub fn sync_offline_onboarding_stores(email: &str, is_gcp_tos: bool) -> usize {
    sync_offline_onboarding_stores_with_snapshot(email, is_gcp_tos, None)
}

pub fn sync_offline_onboarding_stores_with_snapshot(
    email: &str,
    is_gcp_tos: bool,
    process_snapshot: Option<&ProcessEntriesSnapshot>,
) -> usize {
    let (running_folders, any_editor_running) = match process_snapshot {
        Some(snap) => detect_running_editor_storage_folders_in_snapshot(snap),
        None => detect_running_editor_storage_folders(),
    };
    let mut updated = 0usize;

    for db_path in collect_offline_editor_vscdb_paths(&running_folders, any_editor_running) {
        let Ok(ro_conn) = open_vscdb_readonly(&db_path) else {
            continue;
        };
        if !has_item_table(&ro_conn) {
            continue;
        }
        let existing_ag_row: Option<String> = ro_conn
            .query_row(
                "SELECT CAST(value AS TEXT) FROM ItemTable WHERE key = ?1",
                params![VSCDB_KEY_GOOGLE_EXTENSION],
                |r| r.get(0),
            )
            .optional()
            .ok()
            .flatten();
        drop(ro_conn);

        // Skip without copying `.vscdb.backup` if missing or already synchronized (preserving any
        // pre-switch `.vscdb.backup` created moments earlier by `stage_profile_in_vscdb`).
        let needs_write = compute_extension_onboarding_update(
            existing_ag_row.as_deref(),
            email,
            is_gcp_tos,
            true,
        )
        .ok()
        .flatten()
        .is_some();
        if !needs_write {
            continue;
        }

        if let Err(err) = create_backup_copy(&db_path) {
            tracing::warn!(
                path = ?db_path,
                error = %err,
                "Skipping offline onboarding DB write because pre-mutation backup failed"
            );
            continue;
        }
        let Ok(mut conn) = open_vscdb_writable(&db_path) else {
            continue;
        };
        let Ok(tx) = conn.transaction_with_behavior(TransactionBehavior::Immediate) else {
            continue;
        };
        if update_extension_onboarding_in_tx(&tx, email, is_gcp_tos, true).unwrap_or(false)
            && tx.commit().is_ok()
        {
            updated += 1;
        }
    }

    if let Some(base) = platform_roaming_config_base() {
        for app_folder in [
            "Antigravity",
            "antigravity",
            "Antigravity IDE",
            "antigravity-ide",
            "AntigravityIDE",
            "antigravity_ide",
        ] {
            if running_folders.contains(app_folder) {
                continue;
            }
            let app_storage_path = base.join(app_folder).join("app_storage.json");
            if sync_app_storage_json_path(&app_storage_path, email, is_gcp_tos) {
                updated += 1;
            }
        }
    }

    updated
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn vscdb_transaction_roundtrips_oauth_and_extension_onboarding() {
        let tmp = TempDir::new().unwrap();
        let db_path = tmp.path().join("state.vscdb");

        {
            let mut conn = open_vscdb_writable(&db_path).unwrap();
            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .unwrap();
            tx.execute(
                "CREATE TABLE ItemTable (key TEXT UNIQUE ON CONFLICT REPLACE, value BLOB)",
                [],
            )
            .unwrap();

            let proto_b64 = encode_unified_oauth_state_b64(
                None,
                "ya29.db_access",
                "1//0g_db_refresh",
                1_900_000_000,
                false,
                None,
                Some("dbuser@gmail.com"),
                Some("proj-test"),
            )
            .unwrap();

            tx.execute(
                "INSERT INTO ItemTable (key, value) VALUES (?1, ?2)",
                params![VSCDB_KEY_UNIFIED_OAUTH, proto_b64],
            )
            .unwrap();
            tx.execute(
                "INSERT INTO ItemTable (key, value) VALUES (?1, ?2)",
                params![
                    VSCDB_KEY_AUTH_STATUS,
                    r#"{"email":"dbuser@gmail.com","apiKey":"ya29.db_access"}"#
                ],
            )
            .unwrap();
            assert!(
                update_extension_onboarding_in_tx(&tx, "dbuser@gmail.com", false, false).unwrap()
            );
            tx.commit().unwrap();
        }

        let read_back = read_grant_from_vscdb_path(&db_path).unwrap().unwrap();
        assert_eq!(read_back.refresh_token, "1//0g_db_refresh");
        assert_eq!(read_back.email.as_deref(), Some("dbuser@gmail.com"));
    }

    #[test]
    fn empty_vscdb_initializes_cleanly_and_unchanged_onboarding_preserves_backup() {
        use crate::domain::OAuthGrant;
        use std::collections::BTreeMap;

        let tmp = TempDir::new().unwrap();
        let db_path = tmp.path().join("state.vscdb");
        fs::write(&db_path, b"").unwrap();

        let make_profile = |id: &str, email: &str, rt: &str| {
            let mut grants = BTreeMap::new();
            grants.insert(
                GrantTrack::Unified,
                OAuthGrant {
                    access_token: format!("ya29.{}", id),
                    refresh_token: rt.to_string(),
                    expires_in: 3600,
                    expires_at: 1_950_000_000,
                    token_type: "Bearer".to_string(),
                    id_token: None,
                },
            );
            AccountProfile {
                id: id.to_string(),
                email: email.to_string(),
                display_name: None,
                project_id: None,
                tier_checked_at: None,
                tier_id_checked: false,
                preferred_track: GrantTrack::Unified,
                grants,
                telemetry: None,
                quota: None,
                disabled: false,
                banned: false,
                validation_blocked: false,
                validation_url: None,
                appeal_url: None,
                created_at: 1_900_000_000,
                last_used: 1_900_000_000,
            }
        };

        let alpha = make_profile("a1", "alpha.first@gmail.com", "1//0gAlphaFirst");
        let beta = make_profile("b2", "beta.second@gmail.com", "1//0gBetaSecond");

        // 1. Brand-new 0-byte state.vscdb (no ItemTable yet) initializes cleanly without error
        assert!(
            stage_profile_in_vscdb_path(&db_path, StorageClientKind::DesktopApp, &alpha).unwrap()
        );
        let first_read = read_grant_from_vscdb_path(&db_path).unwrap().unwrap();
        assert_eq!(first_read.email.as_deref(), Some("alpha.first@gmail.com"));

        // 2. Switching to Beta creates `.vscdb.backup` holding Alpha, and compute_extension_onboarding_update
        //    returns None once Beta's onboarding JSON is already current (so `.vscdb.backup` isn't clobbered).
        assert!(
            stage_profile_in_vscdb_path(&db_path, StorageClientKind::DesktopApp, &beta).unwrap()
        );
        let backup_read = read_grant_from_vscdb_path(&db_path.with_extension("vscdb.backup"))
            .unwrap()
            .unwrap();
        assert_eq!(backup_read.email.as_deref(), Some("alpha.first@gmail.com"));

        let ro = open_vscdb_readonly(&db_path).unwrap();
        let raw_ext: Option<String> = ro
            .query_row(
                "SELECT CAST(value AS TEXT) FROM ItemTable WHERE key = ?1",
                params![VSCDB_KEY_GOOGLE_EXTENSION],
                |r| r.get(0),
            )
            .optional()
            .unwrap();
        assert_eq!(
            compute_extension_onboarding_update(
                raw_ext.as_deref(),
                "beta.second@gmail.com",
                false,
                true
            )
            .unwrap(),
            None
        );
    }

    #[test]
    fn corrupt_json_in_storage_app_storage_and_extension_row_is_never_clobbered() {
        let tmp = TempDir::new().unwrap();

        // 1. Corrupt `storage.json` is skipped without clobbering existing content
        let storage_path = tmp.path().join("storage.json");
        let corrupt_storage = "{corrupt-telemetry-json";
        fs::write(&storage_path, corrupt_storage).unwrap();
        let updated =
            sync_telemetry_storage_json_path(&storage_path, &TelemetryIds::generate_random())
                .unwrap();
        assert!(!updated);
        assert_eq!(fs::read_to_string(&storage_path).unwrap(), corrupt_storage);

        // 2. Corrupt `app_storage.json` is skipped without clobbering existing content
        let app_storage_path = tmp.path().join("app_storage.json");
        let corrupt_app = "{not-valid-json";
        fs::write(&app_storage_path, corrupt_app).unwrap();
        assert!(!sync_app_storage_json_path(
            &app_storage_path,
            "user@gmail.com",
            false
        ));
        assert_eq!(fs::read_to_string(&app_storage_path).unwrap(), corrupt_app);

        // 3. Corrupt `google.google-antigravity` outer JSON or stringified bucket skips cleanly
        assert_eq!(
            compute_extension_onboarding_update(
                Some("{corrupt-ext-row"),
                "user@gmail.com",
                false,
                false
            )
            .unwrap(),
            None
        );
        assert_eq!(
            compute_extension_onboarding_update(
                Some(r#"{"antigravity-storage":"{broken-inner-json"}"#),
                "user@gmail.com",
                false,
                false
            )
            .unwrap(),
            None
        );
    }
}
