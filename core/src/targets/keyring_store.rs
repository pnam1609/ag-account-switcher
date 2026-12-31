//! Trait-based OS Credential Store (`go-keyring` compatible) and `~/.gemini` file store.

use crate::codec::extract_email_from_jwt;
use crate::domain::{AccountProfile, GrantTrack};
use crate::spec::{
    GO_KEYRING_B64_PREFIX, KEYRING_SERVICE_GEMINI, KEYRING_USER_STANDARD, KEYRING_USER_UNIFIED,
};
use crate::vault::write_atomic_private;
use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GeminiFileScope {
    AllLocal,
    DesktopAndHub,
    CliOnly,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveredExternalGrant {
    pub track: GrantTrack,
    pub access_token: Option<String>,
    pub refresh_token: String,
    pub expires_at: i64,
    pub email: Option<String>,
    pub id_token: Option<String>,
    pub is_gcp_tos: bool,
}

/// Abstract OS secret storage backend enabling clean cross-platform drivers and deterministic unit tests.
pub trait SecretStoreBackend {
    fn get_secret(&self, service: &str, account: &str) -> Result<Option<String>, String>;
    fn put_secret(&self, service: &str, account: &str, value: &str) -> Result<(), String>;
}

pub struct NativeOsSecretStore;

impl SecretStoreBackend for NativeOsSecretStore {
    fn get_secret(&self, service: &str, account: &str) -> Result<Option<String>, String> {
        os_driver::fetch_secret(service, account)
    }

    fn put_secret(&self, service: &str, account: &str, value: &str) -> Result<(), String> {
        os_driver::store_secret(service, account, value)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct GoKeyringTokenObject {
    access_token: String,
    refresh_token: String,
    #[serde(default = "default_bearer")]
    token_type: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    expiry: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    expires_in: Option<i64>,
}

fn default_bearer() -> String {
    "Bearer".to_string()
}

/// Typed `go-keyring` JSON envelope read by `agy` and Antigravity Desktop (`2.40+`).
#[derive(Debug, Clone, Serialize, Deserialize)]
struct GoKeyringRecord {
    token: Option<GoKeyringTokenObject>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    auth_method: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    unified: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    aicode_scope_sign_out_attempted_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    id_token_email: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    id_token: Option<String>,
    #[serde(flatten)]
    passthrough: Map<String, Value>,
}

fn uses_go_keyring_base64_wrapper() -> bool {
    cfg!(target_os = "macos")
}

fn unwrap_go_keyring_wire(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if let Some(b64) = trimmed.strip_prefix(GO_KEYRING_B64_PREFIX) {
        let bytes = STANDARD
            .decode(b64.trim())
            .map_err(|e| format!("Invalid go-keyring base64 payload: {}", e))?;
        String::from_utf8(bytes).map_err(|e| format!("Invalid UTF-8 in go-keyring payload: {}", e))
    } else {
        Ok(trimmed.to_string())
    }
}

fn wrap_go_keyring_wire(json_str: &str, encode_b64: bool) -> String {
    if encode_b64 {
        format!("{}{}", GO_KEYRING_B64_PREFIX, STANDARD.encode(json_str))
    } else {
        json_str.to_string()
    }
}

fn unix_to_rfc3339(ts_raw: i64) -> String {
    let secs = if ts_raw > 10_000_000_000 {
        ts_raw / 1000
    } else {
        ts_raw
    };
    chrono::DateTime::from_timestamp(secs, 0)
        .unwrap_or_else(chrono::Utc::now)
        .to_rfc3339_opts(chrono::SecondsFormat::Micros, true)
}

pub fn unified_session_marker_file() -> Option<PathBuf> {
    dirs::home_dir().map(|h| h.join(".gemini").join("antigravity-unified-session"))
}

pub fn has_unified_environment_markers() -> bool {
    let marker = unified_session_marker_file().is_some_and(|p| p.is_file());
    let scope_file = dirs::data_dir()
        .is_some_and(|d| d.join("Antigravity").join("credential-user-scope").exists());
    marker || scope_file
}

fn sync_unified_marker_file(present: bool) -> Result<(), String> {
    let Some(path) = unified_session_marker_file() else {
        return Ok(());
    };
    if present {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir).map_err(|e| format!("Failed creating {:?}: {}", dir, e))?;
        }
        write_atomic_private(&path, b"1\n")?;
    } else if path.exists() {
        let _ = fs::remove_file(path);
    }
    Ok(())
}

pub fn build_unified_slot_wire(
    existing_wire: Option<&str>,
    profile: &AccountProfile,
    encode_b64: bool,
) -> Result<String, String> {
    let now_unix = chrono::Utc::now().timestamp();
    let prev_record = existing_wire
        .filter(|s| !s.trim().is_empty())
        .and_then(|w| unwrap_go_keyring_wire(w).ok())
        .and_then(|j| serde_json::from_str::<GoKeyringRecord>(&j).ok());

    let guard_ts = prev_record
        .as_ref()
        .and_then(|r| r.aicode_scope_sign_out_attempted_at)
        .filter(|&ts| ts > 0)
        .unwrap_or(now_unix);

    let Some(uni) = profile.unified_grant() else {
        let cleared = GoKeyringRecord {
            token: None,
            auth_method: None,
            unified: None,
            aicode_scope_sign_out_attempted_at: Some(guard_ts),
            id_token_email: None,
            id_token: None,
            passthrough: Map::new(),
        };
        let json = serde_json::to_string(&cleared)
            .map_err(|e| format!("Failed serializing cleared unified record: {}", e))?;
        return Ok(wrap_go_keyring_wire(&json, encode_b64));
    };

    let passthrough = prev_record.map(|r| r.passthrough).unwrap_or_default();
    let populated = GoKeyringRecord {
        token: Some(GoKeyringTokenObject {
            access_token: uni.access_token.clone(),
            refresh_token: uni.refresh_token.clone(),
            token_type: "Bearer".to_string(),
            expiry: Some(unix_to_rfc3339(uni.expires_at)),
            expires_in: Some(uni.expires_in),
        }),
        auth_method: Some("consumer".to_string()),
        unified: Some(true),
        aicode_scope_sign_out_attempted_at: Some(guard_ts),
        id_token_email: Some(profile.email.clone()),
        id_token: uni.id_token.clone(),
        passthrough,
    };

    let json = serde_json::to_string(&populated)
        .map_err(|e| format!("Failed serializing unified record: {}", e))?;
    Ok(wrap_go_keyring_wire(&json, encode_b64))
}

pub fn build_standard_slot_wire(
    existing_wire: Option<&str>,
    profile: &AccountProfile,
    encode_b64: bool,
) -> Result<String, String> {
    let now_unix = chrono::Utc::now().timestamp();
    let prev_record = existing_wire
        .filter(|s| !s.trim().is_empty())
        .and_then(|w| unwrap_go_keyring_wire(w).ok())
        .and_then(|j| serde_json::from_str::<GoKeyringRecord>(&j).ok());

    let guard_ts = prev_record
        .as_ref()
        .and_then(|r| r.aicode_scope_sign_out_attempted_at)
        .filter(|&ts| ts > 0)
        .unwrap_or(now_unix);

    let Some((track, grant)) = profile.standard_slot_grant() else {
        let cleared = GoKeyringRecord {
            token: None,
            auth_method: None,
            unified: None,
            aicode_scope_sign_out_attempted_at: Some(guard_ts),
            id_token_email: None,
            id_token: None,
            passthrough: Map::new(),
        };
        let json = serde_json::to_string(&cleared)
            .map_err(|e| format!("Failed serializing cleared standard record: {}", e))?;
        return Ok(wrap_go_keyring_wire(&json, encode_b64));
    };

    let passthrough = prev_record.map(|r| r.passthrough).unwrap_or_default();
    let auth_method = if track == GrantTrack::EnterpriseGcp {
        "gcp"
    } else {
        "consumer"
    };
    let record = GoKeyringRecord {
        token: Some(GoKeyringTokenObject {
            access_token: grant.access_token.clone(),
            refresh_token: grant.refresh_token.clone(),
            token_type: "Bearer".to_string(),
            expiry: Some(unix_to_rfc3339(grant.expires_at)),
            expires_in: Some(grant.expires_in),
        }),
        auth_method: Some(auth_method.to_string()),
        unified: None,
        aicode_scope_sign_out_attempted_at: Some(guard_ts),
        id_token_email: Some(profile.email.clone()),
        id_token: grant.id_token.clone(),
        passthrough,
    };
    let json = serde_json::to_string(&record)
        .map_err(|e| format!("Failed serializing standard record: {}", e))?;
    Ok(wrap_go_keyring_wire(&json, encode_b64))
}

pub fn parse_stored_grant_wire(
    raw_wire: &str,
    fallback_track: GrantTrack,
) -> Result<Option<DiscoveredExternalGrant>, String> {
    let trimmed = raw_wire.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let decoded_json = unwrap_go_keyring_wire(trimmed)?;
    let val: Value = serde_json::from_str(&decoded_json)
        .map_err(|e| format!("Credential JSON parse error: {}", e))?;

    if val.get("token").is_some_and(Value::is_null) {
        return Ok(None);
    }

    let inner = val.get("token").filter(|v| v.is_object()).unwrap_or(&val);
    let refresh_token = inner
        .get("refresh_token")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "Missing refresh_token in credential payload".to_string())?
        .to_string();

    let access_token = inner
        .get("access_token")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let id_token = val
        .get("id_token")
        .or_else(|| inner.get("id_token"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let email = val
        .get("id_token_email")
        .or_else(|| val.get("email"))
        .or_else(|| inner.get("email"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| s.contains('@'))
        .map(str::to_string)
        .or_else(|| id_token.as_deref().and_then(extract_email_from_jwt));

    let expires_at = inner
        .get("expiry")
        .and_then(Value::as_str)
        .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
        .map(|dt| dt.timestamp())
        .or_else(|| {
            inner.get("expiry_date").and_then(Value::as_i64).map(|ms| {
                if ms > 10_000_000_000 {
                    ms / 1000
                } else {
                    ms
                }
            })
        })
        .unwrap_or(0);

    let auth_method = val
        .get("auth_method")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let is_unified_flag = val.get("unified").and_then(Value::as_bool).unwrap_or(false);

    let track = if is_unified_flag {
        GrantTrack::Unified
    } else if auth_method.eq_ignore_ascii_case("gcp") {
        GrantTrack::EnterpriseGcp
    } else {
        fallback_track
    };

    Ok(Some(DiscoveredExternalGrant {
        track,
        access_token,
        refresh_token,
        expires_at,
        email,
        id_token,
        is_gcp_tos: track == GrantTrack::EnterpriseGcp,
    }))
}

pub fn read_unified_slot() -> Result<Option<DiscoveredExternalGrant>, String> {
    if let Some(grant) = read_unified_slot_with(&NativeOsSecretStore)? {
        return Ok(Some(grant));
    }
    #[cfg(target_os = "linux")]
    {
        read_gemini_unified_file_grant()
    }
    #[cfg(not(target_os = "linux"))]
    {
        Ok(None)
    }
}

pub fn read_unified_slot_with(
    backend: &dyn SecretStoreBackend,
) -> Result<Option<DiscoveredExternalGrant>, String> {
    let Some(wire) = backend.get_secret(KEYRING_SERVICE_GEMINI, KEYRING_USER_UNIFIED)? else {
        return Ok(None);
    };
    parse_stored_grant_wire(&wire, GrantTrack::Unified)
}

pub fn read_standard_slot(
    allow_file_fallback: bool,
) -> Result<Option<DiscoveredExternalGrant>, String> {
    if let Ok(Some(wire)) =
        NativeOsSecretStore.get_secret(KEYRING_SERVICE_GEMINI, KEYRING_USER_STANDARD)
    {
        if let Ok(Some(grant)) = parse_stored_grant_wire(&wire, GrantTrack::Standard) {
            return Ok(Some(grant));
        }
    }
    if allow_file_fallback {
        return read_gemini_file_grant();
    }
    Ok(None)
}

pub fn write_unified_slot(profile: &AccountProfile, force_write: bool) -> Result<bool, String> {
    let has_uni = write_unified_slot_with(&NativeOsSecretStore, profile, force_write)?;
    let _ = sync_unified_marker_file(has_uni);
    Ok(has_uni)
}

pub fn write_unified_slot_with(
    backend: &dyn SecretStoreBackend,
    profile: &AccountProfile,
    force_write: bool,
) -> Result<bool, String> {
    let existing = backend.get_secret(KEYRING_SERVICE_GEMINI, KEYRING_USER_UNIFIED)?;
    let has_uni = profile.unified_grant().is_some();

    if !force_write && !has_uni && existing.is_none() && !has_unified_environment_markers() {
        return Ok(false);
    }

    let payload = build_unified_slot_wire(
        existing.as_deref(),
        profile,
        uses_go_keyring_base64_wrapper(),
    )?;
    backend.put_secret(KEYRING_SERVICE_GEMINI, KEYRING_USER_UNIFIED, &payload)?;
    Ok(has_uni)
}

pub fn write_standard_slot(profile: &AccountProfile) -> Result<bool, String> {
    write_standard_slot_with(&NativeOsSecretStore, profile)
}

pub fn write_standard_slot_with(
    backend: &dyn SecretStoreBackend,
    profile: &AccountProfile,
) -> Result<bool, String> {
    let existing = backend.get_secret(KEYRING_SERVICE_GEMINI, KEYRING_USER_STANDARD)?;
    let has_std = profile.standard_slot_grant().is_some();
    let payload = build_standard_slot_wire(
        existing.as_deref(),
        profile,
        uses_go_keyring_base64_wrapper(),
    )?;
    backend.put_secret(KEYRING_SERVICE_GEMINI, KEYRING_USER_STANDARD, &payload)?;
    Ok(has_std)
}

pub fn write_gemini_fallback_files(
    profile: &AccountProfile,
    scope: GeminiFileScope,
) -> Result<(), String> {
    let home = dirs::home_dir().ok_or_else(|| "Unable to locate home directory".to_string())?;
    let gemini_root = home.join(".gemini");
    write_gemini_fallback_files_in_dir(&gemini_root, profile, scope)
}

pub fn write_gemini_fallback_files_in_dir(
    gemini_root: &Path,
    profile: &AccountProfile,
    scope: GeminiFileScope,
) -> Result<(), String> {
    fs::create_dir_all(gemini_root)
        .map_err(|e| format!("Failed creating {:?}: {}", gemini_root, e))?;

    let cli_dir = gemini_root.join("antigravity-cli");
    let ag_dir = gemini_root.join("antigravity");

    let existing_unified = [
        gemini_root.join("jetski-standalone-oauth-token-unified"),
        cli_dir.join("antigravity-oauth-token-unified"),
        ag_dir.join("antigravity-oauth-token-unified"),
    ]
    .into_iter()
    .find_map(|p| fs::read_to_string(p).ok())
    .filter(|s| !s.trim().is_empty());

    let existing_standard = [
        gemini_root.join("jetski-standalone-oauth-token"),
        cli_dir.join("antigravity-oauth-token"),
        ag_dir.join("antigravity-oauth-token"),
    ]
    .into_iter()
    .find_map(|p| fs::read_to_string(p).ok())
    .filter(|s| !s.trim().is_empty());

    let unified_json = build_unified_slot_wire(existing_unified.as_deref(), profile, false)?;
    let standard_json = build_standard_slot_wire(existing_standard.as_deref(), profile, false)?;
    let has_uni = profile.unified_grant().is_some();

    if matches!(scope, GeminiFileScope::AllLocal | GeminiFileScope::CliOnly) {
        fs::create_dir_all(&cli_dir)
            .map_err(|e| format!("Failed creating {:?}: {}", cli_dir, e))?;
        write_atomic_private(
            &cli_dir.join("antigravity-oauth-token"),
            standard_json.as_bytes(),
        )?;
        write_atomic_private(
            &cli_dir.join("antigravity-oauth-token-unified"),
            unified_json.as_bytes(),
        )?;
    }
    if matches!(
        scope,
        GeminiFileScope::AllLocal | GeminiFileScope::DesktopAndHub
    ) {
        fs::create_dir_all(&ag_dir).map_err(|e| format!("Failed creating {:?}: {}", ag_dir, e))?;
        write_atomic_private(
            &gemini_root.join("jetski-standalone-oauth-token"),
            standard_json.as_bytes(),
        )?;
        write_atomic_private(
            &gemini_root.join("jetski-standalone-oauth-token-unified"),
            unified_json.as_bytes(),
        )?;
        write_atomic_private(
            &ag_dir.join("antigravity-oauth-token"),
            standard_json.as_bytes(),
        )?;
        write_atomic_private(
            &ag_dir.join("antigravity-oauth-token-unified"),
            unified_json.as_bytes(),
        )?;
    }

    // Keep `~/.gemini/antigravity-unified-session` strictly aligned with Unified grant presence
    let unified_marker = gemini_root.join("antigravity-unified-session");
    if has_uni {
        let _ = write_atomic_private(&unified_marker, b"1\n");
    } else if unified_marker.exists() {
        let _ = fs::remove_file(&unified_marker);
    }

    let oauth_creds_path = gemini_root.join("oauth_creds.json");
    if let Some((_, std_grant)) = profile.standard_slot_grant() {
        let expiry_ms = if std_grant.expires_at > 10_000_000_000 {
            std_grant.expires_at
        } else {
            std_grant.expires_at.saturating_mul(1000)
        };
        let legacy_oauth_creds = serde_json::json!({
            "access_token": std_grant.access_token,
            "refresh_token": std_grant.refresh_token,
            "token_type": "Bearer",
            "expiry_date": expiry_ms,
            "id_token": std_grant.id_token,
        });
        if let Ok(bytes) = serde_json::to_vec_pretty(&legacy_oauth_creds) {
            let _ = write_atomic_private(&oauth_creds_path, &bytes);
        }
    } else if oauth_creds_path.exists() {
        let _ = fs::remove_file(&oauth_creds_path);
    }

    let accounts_meta = serde_json::json!({
        "active": profile.email,
        "old": []
    });
    if let Ok(bytes) = serde_json::to_vec_pretty(&accounts_meta) {
        let _ = write_atomic_private(&gemini_root.join("google_accounts.json"), &bytes);
    }

    Ok(())
}

pub fn read_gemini_unified_file_grant() -> Result<Option<DiscoveredExternalGrant>, String> {
    let Some(home) = dirs::home_dir() else {
        return Ok(None);
    };
    read_gemini_unified_file_grant_in_dir(&home.join(".gemini"))
}

pub fn read_gemini_unified_file_grant_in_dir(
    root: &Path,
) -> Result<Option<DiscoveredExternalGrant>, String> {
    let candidates = [
        root.join("antigravity-cli")
            .join("antigravity-oauth-token-unified"),
        root.join("jetski-standalone-oauth-token-unified"),
        root.join("antigravity")
            .join("antigravity-oauth-token-unified"),
    ];

    for file in candidates {
        if let Ok(raw) = fs::read_to_string(&file) {
            if let Ok(Some(grant)) = parse_stored_grant_wire(&raw, GrantTrack::Unified) {
                return Ok(Some(grant));
            }
        }
    }
    Ok(None)
}

pub fn read_gemini_file_grant() -> Result<Option<DiscoveredExternalGrant>, String> {
    let Some(home) = dirs::home_dir() else {
        return Ok(None);
    };
    read_gemini_file_grant_in_dir(&home.join(".gemini"))
}

pub fn read_gemini_file_grant_in_dir(
    root: &Path,
) -> Result<Option<DiscoveredExternalGrant>, String> {
    let candidates = [
        root.join("antigravity-cli").join("antigravity-oauth-token"),
        root.join("jetski-standalone-oauth-token"),
        root.join("antigravity").join("antigravity-oauth-token"),
        root.join("oauth_creds.json"),
    ];

    for file in candidates {
        if let Ok(raw) = fs::read_to_string(&file) {
            if let Ok(Some(grant)) = parse_stored_grant_wire(&raw, GrantTrack::Standard) {
                return Ok(Some(grant));
            }
        }
    }
    Ok(None)
}

mod os_driver {
    #[cfg(target_os = "windows")]
    pub fn fetch_secret(service: &str, account: &str) -> Result<Option<String>, String> {
        use std::ffi::OsStr;
        use std::os::windows::ffi::OsStrExt;
        use std::ptr;
        use windows_sys::Win32::Foundation::ERROR_NOT_FOUND;
        use windows_sys::Win32::Security::Credentials::{
            CredFree, CredReadW, CREDENTIALW, CRED_TYPE_GENERIC,
        };

        let target_label = format!("{}:{}", service, account);
        let wide_target: Vec<u16> = OsStr::new(&target_label)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();

        let mut cred_ptr: *mut CREDENTIALW = ptr::null_mut();
        let status =
            unsafe { CredReadW(wide_target.as_ptr(), CRED_TYPE_GENERIC, 0, &mut cred_ptr) };
        if status == 0 {
            let os_err = std::io::Error::last_os_error();
            if os_err.raw_os_error() == Some(ERROR_NOT_FOUND as i32) {
                return Ok(None);
            }
            return Err(format!(
                "Credential Manager read failed for '{}': {}",
                target_label, os_err
            ));
        }
        if cred_ptr.is_null() {
            return Ok(None);
        }

        let extracted = unsafe {
            let record = &*cred_ptr;
            let slice = if record.CredentialBlob.is_null() || record.CredentialBlobSize == 0 {
                &[]
            } else {
                std::slice::from_raw_parts(
                    record.CredentialBlob,
                    record.CredentialBlobSize as usize,
                )
            };
            String::from_utf8(slice.to_vec()).map_err(|e| {
                format!(
                    "Credential '{}' contains non-UTF8 bytes: {}",
                    target_label, e
                )
            })
        };
        unsafe {
            CredFree(cred_ptr as *const _);
        }
        extracted.map(Some)
    }

    #[cfg(target_os = "windows")]
    pub fn store_secret(service: &str, account: &str, value: &str) -> Result<(), String> {
        use std::ffi::OsStr;
        use std::os::windows::ffi::OsStrExt;
        use std::ptr;
        use windows_sys::Win32::Foundation::FILETIME;
        use windows_sys::Win32::Security::Credentials::{
            CredWriteW, CREDENTIALW, CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC,
        };

        let target_label = format!("{}:{}", service, account);
        let wide_target: Vec<u16> = OsStr::new(&target_label)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let wide_user: Vec<u16> = OsStr::new(account)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let mut blob = value.as_bytes().to_vec();

        let entry = CREDENTIALW {
            Flags: 0,
            Type: CRED_TYPE_GENERIC,
            TargetName: wide_target.as_ptr() as *mut u16,
            Comment: ptr::null_mut(),
            LastWritten: FILETIME {
                dwLowDateTime: 0,
                dwHighDateTime: 0,
            },
            CredentialBlobSize: u32::try_from(blob.len())
                .map_err(|_| "Credential payload exceeds Win32 limit".to_string())?,
            CredentialBlob: blob.as_mut_ptr(),
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            AttributeCount: 0,
            Attributes: ptr::null_mut(),
            TargetAlias: ptr::null_mut(),
            UserName: wide_user.as_ptr() as *mut u16,
        };

        let ok = unsafe { CredWriteW(&entry, 0) };
        if ok == 0 {
            return Err(format!(
                "Credential Manager write failed for '{}': {}",
                target_label,
                std::io::Error::last_os_error()
            ));
        }
        Ok(())
    }

    #[cfg(target_os = "macos")]
    pub fn fetch_secret(service: &str, account: &str) -> Result<Option<String>, String> {
        use security_framework::passwords::get_generic_password;

        match get_generic_password(service, account) {
            Ok(bytes) => String::from_utf8(bytes)
                .map(Some)
                .map_err(|e| format!("Keychain item {}:{} is not UTF-8: {}", service, account, e)),
            Err(err) if err.code() == -25300 => Ok(None), // errSecItemNotFound
            Err(err) => Err(format!(
                "macOS Keychain lookup failed ({}:{}): {}",
                service, account, err
            )),
        }
    }

    #[cfg(target_os = "macos")]
    pub fn store_secret(service: &str, account: &str, value: &str) -> Result<(), String> {
        use security_framework::passwords::set_generic_password;

        set_generic_password(service, account, value.as_bytes()).map_err(|e| {
            format!(
                "macOS Keychain store failed ({}:{}): {}",
                service, account, e
            )
        })
    }

    #[cfg(target_os = "linux")]
    pub fn fetch_secret(service: &str, account: &str) -> Result<Option<String>, String> {
        use std::process::{Command, Stdio};

        let output = match Command::new("secret-tool")
            .args(["lookup", "service", service, "username", account])
            .stdin(Stdio::null())
            .output()
        {
            Ok(o) => o,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(format!("secret-tool lookup error: {}", e)),
        };
        if !output.status.success() {
            return Ok(None);
        }
        let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
        Ok((!text.is_empty()).then_some(text))
    }

    #[cfg(target_os = "linux")]
    pub fn store_secret(service: &str, account: &str, value: &str) -> Result<(), String> {
        use std::io::Write;
        use std::process::{Command, Stdio};

        let mut proc = match Command::new("secret-tool")
            .args([
                "store",
                &format!("--label={}:{}", service, account),
                "service",
                service,
                "username",
                account,
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
        {
            Ok(c) => c,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                tracing::warn!("secret-tool binary not installed; relying on ~/.gemini files");
                return Ok(());
            }
            Err(e) => return Err(format!("secret-tool store spawn error: {}", e)),
        };

        if let Some(mut pipe) = proc.stdin.take() {
            let _ = pipe.write_all(value.as_bytes());
        }
        let res = proc
            .wait_with_output()
            .map_err(|e| format!("secret-tool wait error: {}", e))?;
        if !res.status.success() {
            return Err(format!(
                "secret-tool store failed: {}",
                String::from_utf8_lossy(&res.stderr).trim()
            ));
        }
        Ok(())
    }

    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    pub fn fetch_secret(_service: &str, _account: &str) -> Result<Option<String>, String> {
        Ok(None)
    }

    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    pub fn store_secret(_service: &str, _account: &str, _value: &str) -> Result<(), String> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::OAuthGrant;
    use std::cell::RefCell;
    use std::collections::{BTreeMap, HashMap};

    #[derive(Default)]
    struct MockSecretStore {
        items: RefCell<HashMap<(String, String), String>>,
    }

    impl SecretStoreBackend for MockSecretStore {
        fn get_secret(&self, service: &str, account: &str) -> Result<Option<String>, String> {
            Ok(self
                .items
                .borrow()
                .get(&(service.to_string(), account.to_string()))
                .cloned())
        }

        fn put_secret(&self, service: &str, account: &str, value: &str) -> Result<(), String> {
            self.items.borrow_mut().insert(
                (service.to_string(), account.to_string()),
                value.to_string(),
            );
            Ok(())
        }
    }

    fn make_profile(track: GrantTrack, rt: &str) -> AccountProfile {
        let mut grants = BTreeMap::new();
        grants.insert(
            track,
            OAuthGrant {
                access_token: "ya29.access".into(),
                refresh_token: rt.into(),
                expires_in: 3600,
                expires_at: 1_900_000_000,
                token_type: "Bearer".into(),
                id_token: None,
            },
        );
        AccountProfile {
            id: "prof-1".into(),
            email: "user@gmail.com".into(),
            display_name: None,
            project_id: None,
            preferred_track: track,
            grants,
            telemetry: None,
            quota: None,
            disabled: false,
            banned: false,
            validation_blocked: false,
            created_at: 1_700_000_000,
            last_used: 1_700_000_000,
        }
    }

    #[test]
    fn unified_and_standard_slots_isolate_grants_via_null_token_envelopes() {
        let store = MockSecretStore::default();
        let uni_prof = make_profile(GrantTrack::Unified, "1//0g_uni_rt");

        assert!(write_unified_slot_with(&store, &uni_prof, true).unwrap());
        let read_uni = read_unified_slot_with(&store).unwrap().unwrap();
        assert_eq!(read_uni.refresh_token, "1//0g_uni_rt");
        assert_eq!(read_uni.track, GrantTrack::Unified);

        // Switching to Standard-only MUST write `token: null` into unified slot
        let std_prof = make_profile(GrantTrack::Standard, "1//0g_std_rt");
        assert!(!write_unified_slot_with(&store, &std_prof, false).unwrap());
        assert!(read_unified_slot_with(&store).unwrap().is_none());

        // Standard wire for Unified-only MUST also emit `token: null`
        let std_wire_for_uni = build_standard_slot_wire(None, &uni_prof, true).unwrap();
        assert!(std_wire_for_uni.starts_with("go-keyring-base64:"));
        assert!(
            parse_stored_grant_wire(&std_wire_for_uni, GrantTrack::Standard)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn standard_slot_stamps_and_preserves_aicode_scope_sign_out_guard_preventing_forced_logout() {
        let store = MockSecretStore::default();
        let std_prof = make_profile(GrantTrack::Standard, "1//0g_std_guard_rt");

        // 1. Fresh write to `gemini:antigravity` MUST include `aicode_scope_sign_out_attempted_at > 0`
        // so `agy 1.6.5+` `evaluateAICodeScopeSignOut` never triggers `authLogout()`.
        assert!(write_standard_slot_with(&store, &std_prof).unwrap());
        let first_wire = store
            .get_secret(KEYRING_SERVICE_GEMINI, KEYRING_USER_STANDARD)
            .unwrap()
            .unwrap();
        let first_json = unwrap_go_keyring_wire(&first_wire).unwrap();
        let first_val: Value = serde_json::from_str(&first_json).unwrap();
        let stamped_ts = first_val["aicode_scope_sign_out_attempted_at"]
            .as_i64()
            .expect("Standard slot record must stamp aicode_scope_sign_out_attempted_at");
        assert!(stamped_ts > 0);

        // 2. Subsequent write preserves existing `aicode_scope_sign_out_attempted_at` and passthrough metadata
        store
            .put_secret(
                KEYRING_SERVICE_GEMINI,
                KEYRING_USER_STANDARD,
                &wrap_go_keyring_wire(
                    r#"{"token":null,"aicode_scope_sign_out_attempted_at":1798000123,"writer_id":"agy-test"}"#,
                    uses_go_keyring_base64_wrapper(),
                ),
            )
            .unwrap();
        assert!(write_standard_slot_with(&store, &std_prof).unwrap());
        let second_wire = store
            .get_secret(KEYRING_SERVICE_GEMINI, KEYRING_USER_STANDARD)
            .unwrap()
            .unwrap();
        let second_json = unwrap_go_keyring_wire(&second_wire).unwrap();
        let second_val: Value = serde_json::from_str(&second_json).unwrap();
        assert_eq!(
            second_val["aicode_scope_sign_out_attempted_at"].as_i64(),
            Some(1_798_000_123)
        );
        assert_eq!(second_val["writer_id"].as_str(), Some("agy-test"));
        assert_eq!(
            second_val["token"]["refresh_token"].as_str(),
            Some("1//0g_std_guard_rt")
        );

        // 3. Forced Unified clear (`force_write = true`) writes `token: null` even when previously empty
        let empty_store = MockSecretStore::default();
        assert!(!write_unified_slot_with(&empty_store, &std_prof, true).unwrap());
        let cleared_uni_wire = empty_store
            .get_secret(KEYRING_SERVICE_GEMINI, KEYRING_USER_UNIFIED)
            .unwrap()
            .unwrap();
        let cleared_uni_json = unwrap_go_keyring_wire(&cleared_uni_wire).unwrap();
        let cleared_uni_val: Value = serde_json::from_str(&cleared_uni_json).unwrap();
        assert!(cleared_uni_val["token"].is_null());
        assert!(
            cleared_uni_val["aicode_scope_sign_out_attempted_at"]
                .as_i64()
                .unwrap_or(0)
                > 0
        );
    }

    #[test]
    fn gemini_fallback_files_sync_unified_and_standard_slots_across_all_three_grant_modes() {
        let tmp = tempfile::TempDir::new().unwrap();
        let gemini_dir = tmp.path().join(".gemini");

        // 1. Unified-only account -> writes Unified files + session marker, nulls Standard files, omits oauth_creds.json
        let uni_prof = make_profile(GrantTrack::Unified, "1//0g_unified_only");
        write_gemini_fallback_files_in_dir(&gemini_dir, &uni_prof, GeminiFileScope::AllLocal)
            .unwrap();

        assert!(gemini_dir.join("antigravity-unified-session").is_file());
        assert!(!gemini_dir.join("oauth_creds.json").exists());
        assert!(read_gemini_file_grant_in_dir(&gemini_dir)
            .unwrap()
            .is_none());
        let read_uni = read_gemini_unified_file_grant_in_dir(&gemini_dir)
            .unwrap()
            .unwrap();
        assert_eq!(read_uni.refresh_token, "1//0g_unified_only");
        assert_eq!(read_uni.track, GrantTrack::Unified);

        // 2. Switch to Standard-only account -> removes unified marker, nulls *-oauth-token-unified, populates Standard + antigravity-cli + oauth_creds.json
        let std_prof = make_profile(GrantTrack::Standard, "1//0g_standard_only");
        write_gemini_fallback_files_in_dir(&gemini_dir, &std_prof, GeminiFileScope::AllLocal)
            .unwrap();

        assert!(
            !gemini_dir.join("antigravity-unified-session").exists(),
            "Standard-only switch must clear antigravity-unified-session marker"
        );
        assert!(
            read_gemini_unified_file_grant_in_dir(&gemini_dir)
                .unwrap()
                .is_none(),
            "Standard-only switch must null all *-oauth-token-unified fallback files"
        );
        assert!(gemini_dir.join("oauth_creds.json").is_file());
        let read_std = read_gemini_file_grant_in_dir(&gemini_dir).unwrap().unwrap();
        assert_eq!(read_std.refresh_token, "1//0g_standard_only");

        // 3. Switch back to Unified-only -> stale oauth_creds.json must be removed!
        write_gemini_fallback_files_in_dir(&gemini_dir, &uni_prof, GeminiFileScope::AllLocal)
            .unwrap();
        assert!(!gemini_dir.join("oauth_creds.json").exists());
        assert!(gemini_dir.join("antigravity-unified-session").is_file());
    }
}
