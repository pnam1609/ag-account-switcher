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

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SlotReadState {
    Found(DiscoveredExternalGrant),
    ExplicitlyCleared,
    MissingOrUnreadable,
}

/// Abstract OS secret storage backend enabling clean cross-platform drivers and deterministic unit tests.
pub trait SecretStoreBackend {
    fn get_secret(&self, service: &str, account: &str) -> Result<Option<String>, String>;
    fn put_secret(&self, service: &str, account: &str, value: &str) -> Result<(), String>;
}

pub struct NativeOsSecretStore;

impl SecretStoreBackend for NativeOsSecretStore {
    fn get_secret(&self, service: &str, account: &str) -> Result<Option<String>, String> {
        if crate::sandbox::use_sandbox_keyring() {
            return crate::sandbox::sandbox_get_secret(service, account);
        }
        os_driver::fetch_secret(service, account)
    }

    fn put_secret(&self, service: &str, account: &str, value: &str) -> Result<(), String> {
        if crate::sandbox::use_sandbox_keyring() {
            return crate::sandbox::sandbox_put_secret(service, account, value);
        }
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

const MAX_MACOS_B64_WIRE_BYTES: usize = 3_750;
const MAX_WINDOWS_CRED_BLOB_BYTES: usize = 2_560;
const MAX_MACOS_SECURITY_INTERACTIVE_CMD_BYTES: usize = 3_900;

fn uses_go_keyring_base64_wrapper() -> bool {
    cfg!(target_os = "macos")
}

fn os_keyring_max_wire_bytes() -> Option<usize> {
    if cfg!(target_os = "macos") {
        Some(MAX_MACOS_B64_WIRE_BYTES)
    } else if cfg!(target_os = "windows") {
        Some(MAX_WINDOWS_CRED_BLOB_BYTES)
    } else {
        None
    }
}

fn serialize_go_keyring_record_bounded(
    mut record: GoKeyringRecord,
    encode_b64: bool,
    max_wire_bytes: Option<usize>,
    context_label: &str,
) -> Result<String, String> {
    let json = serde_json::to_string(&record)
        .map_err(|e| format!("Failed serializing {} record: {}", context_label, e))?;
    let wrapped = wrap_go_keyring_wire(&json, encode_b64);
    let Some(limit) = max_wire_bytes else {
        return Ok(wrapped);
    };
    if wrapped.len() <= limit {
        return Ok(wrapped);
    }

    // Both macOS `/usr/bin/security -i` (4096-byte `fgets` line buffer) and Windows
    // Credential Manager (`CRED_MAX_CREDENTIAL_BLOB_SIZE = 2560` bytes) enforce strict wire
    // payload limits. If oversized enterprise `id_token` JWTs or passthrough metadata push the
    // wire payload past `limit`, drop non-essential `passthrough` first and raw `id_token` second
    // (preserving `token`, `id_token_email`, `unified`, `auth_method`, and
    // `aicode_scope_sign_out_attempted_at`; the encrypted Vault and disk files retain the full JWT).
    record.passthrough.clear();
    let trimmed_json = serde_json::to_string(&record)
        .map_err(|e| format!("Failed serializing trimmed {} record: {}", context_label, e))?;
    let trimmed_wrapped = wrap_go_keyring_wire(&trimmed_json, encode_b64);
    if trimmed_wrapped.len() <= limit {
        return Ok(trimmed_wrapped);
    }

    record.id_token = None;
    let compact_json = serde_json::to_string(&record)
        .map_err(|e| format!("Failed serializing compact {} record: {}", context_label, e))?;
    Ok(wrap_go_keyring_wire(&compact_json, encode_b64))
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn is_linux_secret_service_unavailable_stderr(stderr: &str) -> bool {
    let lower = stderr.to_ascii_lowercase();
    lower.contains("cannot autolaunch d-bus")
        || lower.contains("failed to execute child process \"dbus-launch\"")
        || lower.contains("not provided by any .service files")
        || lower.contains("org.freedesktop.secrets")
        || lower.contains("no such interface")
        || lower.contains("dbus")
        || lower.contains("d-bus")
        || lower.contains("secret service")
        || (lower.contains("keyring") && lower.contains("locked"))
        || lower.contains("cannot create an item in a locked collection")
        || lower.contains("collection is locked")
        || (lower.contains("unlock") && lower.contains("prompt"))
        || (lower.contains("display") && lower.contains("cannot open"))
}

/// Fault-tolerant handler for Linux `secret-tool store` non-zero exit statuses.
/// Because `0600` `~/.gemini/*` disk credentials are committed first via `sync_shared_host_credentials`,
/// any Linux keyring backend failure (D-Bus unavailable, KWallet, KeePassXC, Wayland portal,
/// locked collection, or non-English localized stderr) degrades gracefully with a redacted warning
/// instead of aborting the account switch.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn handle_linux_secret_tool_store_exit(
    service: &str,
    account: &str,
    exit_code: Option<i32>,
    stderr: &str,
) -> Result<(), String> {
    let redacted = crate::utils::redact::redact_secrets(stderr.trim());
    if is_linux_secret_service_unavailable_stderr(stderr) {
        tracing::warn!(
            service,
            account,
            exit_code = ?exit_code,
            error = %redacted,
            "Linux D-Bus secret service unavailable or locked; relying on 0600 ~/.gemini files"
        );
    } else {
        tracing::warn!(
            service,
            account,
            exit_code = ?exit_code,
            error = %redacted,
            "Linux secret-tool store exited non-zero (e.g. KWallet/Wayland-portal/localized error); degrading gracefully to 0600 ~/.gemini files"
        );
    }
    Ok(())
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn escape_security_interactive_arg(raw: &str) -> Option<String> {
    if raw.bytes().any(|b| matches!(b, b'\n' | b'\r' | b'\0')) {
        return None;
    }
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        if matches!(ch, '\\' | '"') {
            out.push('\\');
        }
        out.push(ch);
    }
    Some(out)
}

/// Format a zero-`argv` interactive command line for `/usr/bin/security -i` (`stdin`),
/// enforcing `-A` (unrestricted local app read ACL under `apple-tool:` partition) and
/// staying strictly below Apple's 4096-byte `fgets` line buffer.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn format_macos_security_add_cmd(
    service: &str,
    account: &str,
    value: &str,
) -> Option<String> {
    if service.is_empty() || account.is_empty() {
        return None;
    }
    let esc_service = escape_security_interactive_arg(service)?;
    let esc_account = escape_security_interactive_arg(account)?;
    let esc_value = escape_security_interactive_arg(value)?;
    let cmd = format!(
        "add-generic-password -s \"{}\" -a \"{}\" -w \"{}\" -A\n",
        esc_service, esc_account, esc_value
    );
    (cmd.len() <= MAX_MACOS_SECURITY_INTERACTIVE_CMD_BYTES).then_some(cmd)
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn decode_ascii_hex_bytes(raw: &str) -> Option<Vec<u8>> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() % 2 != 0 {
        return None;
    }
    let bytes = trimmed.as_bytes();
    let mut out = Vec::with_capacity(bytes.len() / 2);
    let hex_val = |b: u8| -> Option<u8> {
        match b {
            b'0'..=b'9' => Some(b - b'0'),
            b'a'..=b'f' => Some(b - b'a' + 10),
            b'A'..=b'F' => Some(b - b'A' + 10),
            _ => None,
        }
    };
    let mut idx = 0;
    while idx < bytes.len() {
        let hi = hex_val(bytes[idx])?;
        let lo = hex_val(bytes[idx + 1])?;
        out.push((hi << 4) | lo);
        idx += 2;
    }
    Some(out)
}

/// Inspect a macOS `ACLAuthorizationPartitionID` description (which macOS stores either as
/// hex-encoded XML plist bytes or plain XML/text) and check whether `apple-tool:` is trusted.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn partition_description_allows_apple_tool(raw_desc: &str) -> bool {
    let trimmed = raw_desc.trim();
    if trimmed.is_empty() {
        return false;
    }
    if trimmed.to_ascii_lowercase().contains("apple-tool:") {
        return true;
    }
    if let Some(decoded_bytes) = decode_ascii_hex_bytes(trimmed) {
        let decoded = String::from_utf8_lossy(&decoded_bytes);
        if decoded.to_ascii_lowercase().contains("apple-tool:") {
            return true;
        }
    }
    false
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
    resolve_gemini_root_dir().map(|g| g.join("antigravity-unified-session"))
}

pub fn has_unified_environment_markers() -> bool {
    let marker = unified_session_marker_file().is_some_and(|p| p.is_file());
    if crate::sandbox::is_sandboxed() {
        return marker;
    }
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
    let max_wire_bytes = encode_b64.then_some(MAX_MACOS_B64_WIRE_BYTES);
    build_unified_slot_wire_bounded(existing_wire, profile, encode_b64, max_wire_bytes)
}

pub fn build_unified_slot_wire_bounded(
    existing_wire: Option<&str>,
    profile: &AccountProfile,
    encode_b64: bool,
    max_wire_bytes: Option<usize>,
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

    serialize_go_keyring_record_bounded(populated, encode_b64, max_wire_bytes, "unified")
}

pub fn build_standard_slot_wire(
    existing_wire: Option<&str>,
    profile: &AccountProfile,
    encode_b64: bool,
) -> Result<String, String> {
    let max_wire_bytes = encode_b64.then_some(MAX_MACOS_B64_WIRE_BYTES);
    build_standard_slot_wire_bounded(existing_wire, profile, encode_b64, max_wire_bytes)
}

pub fn build_standard_slot_wire_bounded(
    existing_wire: Option<&str>,
    profile: &AccountProfile,
    encode_b64: bool,
    max_wire_bytes: Option<usize>,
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
    serialize_go_keyring_record_bounded(record, encode_b64, max_wire_bytes, "standard")
}

pub fn parse_stored_grant_state(
    raw_wire: &str,
    fallback_track: GrantTrack,
) -> Result<SlotReadState, String> {
    let trimmed = raw_wire.trim();
    if trimmed.is_empty() {
        return Ok(SlotReadState::MissingOrUnreadable);
    }
    let decoded_json = unwrap_go_keyring_wire(trimmed)?;
    let val: Value = serde_json::from_str(&decoded_json)
        .map_err(|e| format!("Credential JSON parse error: {}", e))?;

    if val.get("token").is_some_and(Value::is_null) {
        return Ok(SlotReadState::ExplicitlyCleared);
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

    Ok(SlotReadState::Found(DiscoveredExternalGrant {
        track,
        access_token,
        refresh_token,
        expires_at,
        email,
        id_token,
        is_gcp_tos: track == GrantTrack::EnterpriseGcp,
    }))
}

pub fn parse_stored_grant_wire(
    raw_wire: &str,
    fallback_track: GrantTrack,
) -> Result<Option<DiscoveredExternalGrant>, String> {
    match parse_stored_grant_state(raw_wire, fallback_track)? {
        SlotReadState::Found(grant) => Ok(Some(grant)),
        SlotReadState::ExplicitlyCleared | SlotReadState::MissingOrUnreadable => Ok(None),
    }
}

fn read_existing_gemini_unified_wire_in_dir(gemini_root: &Path) -> Option<String> {
    [
        gemini_root.join("jetski-standalone-oauth-token-unified"),
        gemini_root
            .join("antigravity-cli")
            .join("antigravity-oauth-token-unified"),
        gemini_root
            .join("antigravity")
            .join("antigravity-oauth-token-unified"),
    ]
    .into_iter()
    .find_map(|p| fs::read_to_string(p).ok())
    .filter(|s| !s.trim().is_empty())
}

fn read_existing_gemini_unified_wire() -> Option<String> {
    let gemini_root = resolve_gemini_root_dir()?;
    read_existing_gemini_unified_wire_in_dir(&gemini_root)
}

fn read_existing_gemini_standard_wire_in_dir(gemini_root: &Path) -> Option<String> {
    [
        gemini_root.join("jetski-standalone-oauth-token"),
        gemini_root
            .join("antigravity-cli")
            .join("antigravity-oauth-token"),
        gemini_root
            .join("antigravity")
            .join("antigravity-oauth-token"),
    ]
    .into_iter()
    .find_map(|p| fs::read_to_string(p).ok())
    .filter(|s| !s.trim().is_empty())
}

fn read_existing_gemini_standard_wire() -> Option<String> {
    let gemini_root = resolve_gemini_root_dir()?;
    read_existing_gemini_standard_wire_in_dir(&gemini_root)
}

pub fn read_unified_slot_state_with(
    backend: &dyn SecretStoreBackend,
) -> Result<SlotReadState, String> {
    let Some(wire) = backend.get_secret(KEYRING_SERVICE_GEMINI, KEYRING_USER_UNIFIED)? else {
        return Ok(SlotReadState::MissingOrUnreadable);
    };
    parse_stored_grant_state(&wire, GrantTrack::Unified)
}

pub fn read_standard_slot_state_with(
    backend: &dyn SecretStoreBackend,
) -> Result<SlotReadState, String> {
    let Some(wire) = backend.get_secret(KEYRING_SERVICE_GEMINI, KEYRING_USER_STANDARD)? else {
        return Ok(SlotReadState::MissingOrUnreadable);
    };
    parse_stored_grant_state(&wire, GrantTrack::Standard)
}

pub fn read_unified_slot_with_fallback(
    backend: &dyn SecretStoreBackend,
    gemini_root: Option<&Path>,
    allow_file_fallback: bool,
) -> Result<Option<DiscoveredExternalGrant>, String> {
    match read_unified_slot_state_with(backend) {
        Ok(SlotReadState::Found(grant)) => return Ok(Some(grant)),
        Ok(SlotReadState::ExplicitlyCleared) => return Ok(None),
        Ok(SlotReadState::MissingOrUnreadable) | Err(_) => {}
    }
    if allow_file_fallback {
        if let Some(root) = gemini_root {
            return read_gemini_unified_file_grant_in_dir(root);
        }
    }
    Ok(None)
}

pub fn read_standard_slot_with_fallback(
    backend: &dyn SecretStoreBackend,
    gemini_root: Option<&Path>,
    allow_file_fallback: bool,
) -> Result<Option<DiscoveredExternalGrant>, String> {
    match read_standard_slot_state_with(backend) {
        Ok(SlotReadState::Found(grant)) => return Ok(Some(grant)),
        Ok(SlotReadState::ExplicitlyCleared) => return Ok(None),
        Ok(SlotReadState::MissingOrUnreadable) | Err(_) => {}
    }
    if allow_file_fallback {
        if let Some(root) = gemini_root {
            return read_gemini_file_grant_in_dir(root);
        }
    }
    Ok(None)
}

/// Passive/silent Unified slot lookup (`0` UI prompts, `0` `/usr/bin/security` subprocesses on macOS).
pub fn read_unified_slot() -> Result<Option<DiscoveredExternalGrant>, String> {
    let allow_files = cfg!(any(target_os = "linux", target_os = "macos"));
    let gemini_root = allow_files.then(resolve_gemini_root_dir).flatten();
    read_unified_slot_with_fallback(&NativeOsSecretStore, gemini_root.as_deref(), allow_files)
}

/// Capture-path Unified slot lookup: tries silent OS Keyring first, then (on macOS outside
/// sandboxed keyring mode) a preflight-verified zero-popup `/usr/bin/security` lookup for
/// untouched `apple-tool:` Keychain items, and finally `~/.gemini/*-unified` fallback files.
/// Never falls back past an authoritative `SlotReadState::ExplicitlyCleared` (`"token": null`).
pub fn read_unified_slot_for_capture() -> Result<Option<DiscoveredExternalGrant>, String> {
    match read_unified_slot_state_with(&NativeOsSecretStore) {
        Ok(SlotReadState::Found(grant)) => return Ok(Some(grant)),
        Ok(SlotReadState::ExplicitlyCleared) => return Ok(None),
        Ok(SlotReadState::MissingOrUnreadable) | Err(_) => {}
    }
    #[cfg(target_os = "macos")]
    {
        if !crate::sandbox::use_sandbox_keyring() {
            if let Ok(Some(wire)) =
                os_driver::fetch_secret_for_capture(KEYRING_SERVICE_GEMINI, KEYRING_USER_UNIFIED)
            {
                match parse_stored_grant_state(&wire, GrantTrack::Unified) {
                    Ok(SlotReadState::Found(grant)) => return Ok(Some(grant)),
                    Ok(SlotReadState::ExplicitlyCleared) => return Ok(None),
                    Ok(SlotReadState::MissingOrUnreadable) | Err(_) => {}
                }
            }
        }
    }
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        if let Some(gemini_root) = resolve_gemini_root_dir() {
            match read_gemini_unified_file_grant_state_in_dir(&gemini_root)? {
                SlotReadState::Found(grant) => return Ok(Some(grant)),
                SlotReadState::ExplicitlyCleared | SlotReadState::MissingOrUnreadable => {}
            }
        }
    }
    Ok(None)
}

pub fn read_unified_slot_with(
    backend: &dyn SecretStoreBackend,
) -> Result<Option<DiscoveredExternalGrant>, String> {
    match read_unified_slot_state_with(backend)? {
        SlotReadState::Found(grant) => Ok(Some(grant)),
        SlotReadState::ExplicitlyCleared | SlotReadState::MissingOrUnreadable => Ok(None),
    }
}

/// Passive/silent Standard slot lookup (`0` UI prompts, `0` `/usr/bin/security` subprocesses on macOS).
pub fn read_standard_slot(
    allow_file_fallback: bool,
) -> Result<Option<DiscoveredExternalGrant>, String> {
    let gemini_root = allow_file_fallback.then(resolve_gemini_root_dir).flatten();
    read_standard_slot_with_fallback(
        &NativeOsSecretStore,
        gemini_root.as_deref(),
        allow_file_fallback,
    )
}

/// Capture-path Standard slot lookup: tries silent OS Keyring first, then (on macOS outside
/// sandboxed keyring mode) a preflight-verified zero-popup `/usr/bin/security` lookup for
/// untouched `apple-tool:` Keychain items, and finally `~/.gemini/*` fallback files.
/// Never falls back past an authoritative `SlotReadState::ExplicitlyCleared` (`"token": null`).
pub fn read_standard_slot_for_capture() -> Result<Option<DiscoveredExternalGrant>, String> {
    match read_standard_slot_state_with(&NativeOsSecretStore) {
        Ok(SlotReadState::Found(grant)) => return Ok(Some(grant)),
        Ok(SlotReadState::ExplicitlyCleared) => return Ok(None),
        Ok(SlotReadState::MissingOrUnreadable) | Err(_) => {}
    }
    #[cfg(target_os = "macos")]
    {
        if !crate::sandbox::use_sandbox_keyring() {
            if let Ok(Some(wire)) =
                os_driver::fetch_secret_for_capture(KEYRING_SERVICE_GEMINI, KEYRING_USER_STANDARD)
            {
                match parse_stored_grant_state(&wire, GrantTrack::Standard) {
                    Ok(SlotReadState::Found(grant)) => return Ok(Some(grant)),
                    Ok(SlotReadState::ExplicitlyCleared) => return Ok(None),
                    Ok(SlotReadState::MissingOrUnreadable) | Err(_) => {}
                }
            }
        }
    }
    if let Some(gemini_root) = resolve_gemini_root_dir() {
        match read_gemini_file_grant_state_in_dir(&gemini_root)? {
            SlotReadState::Found(grant) => return Ok(Some(grant)),
            SlotReadState::ExplicitlyCleared | SlotReadState::MissingOrUnreadable => {}
        }
    }
    Ok(None)
}

pub fn write_unified_slot(profile: &AccountProfile, force_write: bool) -> Result<bool, String> {
    let fallback_meta = read_existing_gemini_unified_wire();
    let has_uni = write_unified_slot_with_fallback(
        &NativeOsSecretStore,
        profile,
        force_write,
        fallback_meta.as_deref(),
    )?;
    let _ = sync_unified_marker_file(has_uni);
    Ok(has_uni)
}

pub fn write_unified_slot_with(
    backend: &dyn SecretStoreBackend,
    profile: &AccountProfile,
    force_write: bool,
) -> Result<bool, String> {
    write_unified_slot_with_fallback(backend, profile, force_write, None)
}

fn write_unified_slot_with_fallback(
    backend: &dyn SecretStoreBackend,
    profile: &AccountProfile,
    force_write: bool,
    fallback_existing_wire: Option<&str>,
) -> Result<bool, String> {
    let existing = backend
        .get_secret(KEYRING_SERVICE_GEMINI, KEYRING_USER_UNIFIED)
        .ok()
        .flatten();
    let metadata_wire = existing.as_deref().or(fallback_existing_wire);
    let has_uni = profile.unified_grant().is_some();

    if !force_write && !has_uni && metadata_wire.is_none() && !has_unified_environment_markers() {
        return Ok(false);
    }

    let payload = build_unified_slot_wire_bounded(
        metadata_wire,
        profile,
        uses_go_keyring_base64_wrapper(),
        os_keyring_max_wire_bytes(),
    )?;
    backend.put_secret(KEYRING_SERVICE_GEMINI, KEYRING_USER_UNIFIED, &payload)?;
    Ok(has_uni)
}

pub fn write_standard_slot(profile: &AccountProfile) -> Result<bool, String> {
    let fallback_meta = read_existing_gemini_standard_wire();
    write_standard_slot_with_fallback(&NativeOsSecretStore, profile, fallback_meta.as_deref())
}

pub fn write_standard_slot_with(
    backend: &dyn SecretStoreBackend,
    profile: &AccountProfile,
) -> Result<bool, String> {
    write_standard_slot_with_fallback(backend, profile, None)
}

fn write_standard_slot_with_fallback(
    backend: &dyn SecretStoreBackend,
    profile: &AccountProfile,
    fallback_existing_wire: Option<&str>,
) -> Result<bool, String> {
    let existing = backend
        .get_secret(KEYRING_SERVICE_GEMINI, KEYRING_USER_STANDARD)
        .ok()
        .flatten();
    let metadata_wire = existing.as_deref().or(fallback_existing_wire);
    let has_std = profile.standard_slot_grant().is_some();
    let payload = build_standard_slot_wire_bounded(
        metadata_wire,
        profile,
        uses_go_keyring_base64_wrapper(),
        os_keyring_max_wire_bytes(),
    )?;
    backend.put_secret(KEYRING_SERVICE_GEMINI, KEYRING_USER_STANDARD, &payload)?;
    Ok(has_std)
}

/// Disk-first shared credential commit for all local Antigravity clients (`ide`, `classic`, `agy`):
/// 1. Atomically commits `0600` `~/.gemini/*` token & per-slot `*-unified-session` marker files FIRST.
/// 2. Updates OS Keyring (`Unified` + `Standard` with `aicode_scope_sign_out_attempted_at`).
/// 3. On Linux (`tolerate_keyring_errors = true`), any OS Keyring failure after the `0600` disk commit
///    degrades gracefully with a redacted warning instead of aborting the account switch.
pub fn sync_shared_host_credentials(profile: &AccountProfile) -> Result<(), String> {
    let gemini_root =
        resolve_gemini_root_dir().ok_or_else(|| "Unable to locate home directory".to_string())?;
    let tolerate_keyring_errors = cfg!(target_os = "linux");
    sync_shared_host_credentials_with(
        &gemini_root,
        &NativeOsSecretStore,
        profile,
        tolerate_keyring_errors,
    )
}

pub fn sync_shared_host_credentials_with(
    gemini_root: &Path,
    backend: &dyn SecretStoreBackend,
    profile: &AccountProfile,
    tolerate_keyring_errors: bool,
) -> Result<(), String> {
    // 1. Disk-first commit (`0600` atomic files + all 4 `*-unified-session` markers).
    write_gemini_fallback_files_in_dir(gemini_root, profile)?;

    // 2. OS Keyring sync (`Unified` + `Standard`).
    let fallback_uni = read_existing_gemini_unified_wire_in_dir(gemini_root);
    let fallback_std = read_existing_gemini_standard_wire_in_dir(gemini_root);

    if let Err(err) =
        write_unified_slot_with_fallback(backend, profile, true, fallback_uni.as_deref())
    {
        if tolerate_keyring_errors {
            tracing::warn!(
                error = %crate::utils::redact::redact_secrets(&err),
                "OS Keyring Unified slot write failed after 0600 ~/.gemini disk commit; continuing with disk fallback"
            );
        } else {
            return Err(err);
        }
    }

    if let Err(err) = write_standard_slot_with_fallback(backend, profile, fallback_std.as_deref()) {
        if tolerate_keyring_errors {
            tracing::warn!(
                error = %crate::utils::redact::redact_secrets(&err),
                "OS Keyring Standard slot write failed after 0600 ~/.gemini disk commit; continuing with disk fallback"
            );
        } else {
            return Err(err);
        }
    }

    Ok(())
}

/// Resolve the active `~/.gemini` root directory, honoring `AG_SWITCHER_GEMINI_DIR` and
/// `AG_SWITCHER_SANDBOX_ROOT` for isolated CLI/E2E sandboxes across Windows, macOS, and Linux (`Zero Host Pollution`).
pub fn resolve_gemini_root_dir() -> Option<PathBuf> {
    if let Some(override_dir) = std::env::var_os("AG_SWITCHER_GEMINI_DIR") {
        let p = PathBuf::from(override_dir);
        if !p.as_os_str().is_empty() {
            return Some(p);
        }
    }
    crate::sandbox::resolve_home_dir().map(|h| h.join(".gemini"))
}

pub fn write_gemini_fallback_files(profile: &AccountProfile) -> Result<(), String> {
    let gemini_root =
        resolve_gemini_root_dir().ok_or_else(|| "Unable to locate home directory".to_string())?;
    write_gemini_fallback_files_in_dir(&gemini_root, profile)
}

pub fn write_gemini_fallback_files_in_dir(
    gemini_root: &Path,
    profile: &AccountProfile,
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

    let unified_json =
        build_unified_slot_wire_bounded(existing_unified.as_deref(), profile, false, None)?;
    let standard_json =
        build_standard_slot_wire_bounded(existing_standard.as_deref(), profile, false, None)?;
    let has_uni = profile.unified_grant().is_some();

    fs::create_dir_all(&cli_dir).map_err(|e| format!("Failed creating {:?}: {}", cli_dir, e))?;
    write_atomic_private(
        &cli_dir.join("antigravity-oauth-token"),
        standard_json.as_bytes(),
    )?;
    write_atomic_private(
        &cli_dir.join("antigravity-oauth-token-unified"),
        unified_json.as_bytes(),
    )?;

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

    // Keep `~/.gemini/antigravity-unified-session` and per-slot `*-unified-session` markers
    // strictly aligned with Unified grant presence so neither `agy --hub`, `AG App`, nor
    // `agy server` (`antigravity-cli`) retains a stale unified session latch on Standard-only switches.
    let unified_markers = [
        gemini_root.join("antigravity-unified-session"),
        cli_dir.join("antigravity-oauth-token-unified-session"),
        gemini_root.join("jetski-standalone-oauth-token-unified-session"),
        ag_dir.join("antigravity-oauth-token-unified-session"),
    ];
    if has_uni {
        for marker in unified_markers {
            write_atomic_private(&marker, b"1\n")?;
        }
    } else {
        for marker in unified_markers {
            if let Err(err) = fs::remove_file(&marker) {
                if err.kind() != std::io::ErrorKind::NotFound {
                    tracing::warn!(
                        path = ?marker,
                        error = %err,
                        "Failed removing stale unified session marker"
                    );
                }
            }
        }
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
        match serde_json::to_vec_pretty(&legacy_oauth_creds) {
            Ok(bytes) => {
                if let Err(err) = write_atomic_private(&oauth_creds_path, &bytes) {
                    tracing::warn!(
                        path = ?oauth_creds_path,
                        error = %err,
                        "Failed writing legacy oauth_creds.json"
                    );
                }
            }
            Err(err) => {
                tracing::warn!(error = %err, "Failed serializing legacy oauth_creds.json");
            }
        }
    } else if let Err(err) = fs::remove_file(&oauth_creds_path) {
        if err.kind() != std::io::ErrorKind::NotFound {
            tracing::warn!(
                path = ?oauth_creds_path,
                error = %err,
                "Failed removing stale legacy oauth_creds.json"
            );
        }
    }

    let accounts_meta = serde_json::json!({
        "active": profile.email,
        "old": []
    });
    let accounts_path = gemini_root.join("google_accounts.json");
    match serde_json::to_vec_pretty(&accounts_meta) {
        Ok(bytes) => {
            if let Err(err) = write_atomic_private(&accounts_path, &bytes) {
                tracing::warn!(
                    path = ?accounts_path,
                    error = %err,
                    "Failed writing google_accounts.json"
                );
            }
        }
        Err(err) => {
            tracing::warn!(error = %err, "Failed serializing google_accounts.json");
        }
    }

    Ok(())
}

/// Ensure `~/.gemini/antigravity-cli/settings.json` enables `"sharedServer": "auto-start"` ONLY
/// when the user has not explicitly configured `sharedServer` / `shared_server` yet.
/// Preserves all existing user settings verbatim and never clobbers malformed JSON files.
pub fn ensure_cli_shared_server_auto_start() -> Result<bool, String> {
    let gemini_root =
        resolve_gemini_root_dir().ok_or_else(|| "Unable to locate home directory".to_string())?;
    ensure_cli_shared_server_auto_start_in_dir(&gemini_root)
}

pub fn ensure_cli_shared_server_auto_start_in_dir(gemini_root: &Path) -> Result<bool, String> {
    let cli_dir = gemini_root.join("antigravity-cli");
    let settings_path = cli_dir.join("settings.json");

    if !settings_path.exists() {
        fs::create_dir_all(&cli_dir)
            .map_err(|e| format!("Failed creating {:?}: {}", cli_dir, e))?;
        let initial = serde_json::json!({
            "sharedServer": "auto-start"
        });
        let mut bytes = serde_json::to_vec_pretty(&initial)
            .map_err(|e| format!("Failed serializing agy CLI settings.json: {}", e))?;
        bytes.push(b'\n');
        write_atomic_private(&settings_path, &bytes)?;
        return Ok(true);
    }

    let raw = fs::read_to_string(&settings_path)
        .map_err(|e| format!("Failed reading {:?}: {}", settings_path, e))?;
    if raw.trim().is_empty() {
        let initial = serde_json::json!({
            "sharedServer": "auto-start"
        });
        let mut bytes = serde_json::to_vec_pretty(&initial)
            .map_err(|e| format!("Failed serializing agy CLI settings.json: {}", e))?;
        bytes.push(b'\n');
        write_atomic_private(&settings_path, &bytes)?;
        return Ok(true);
    }

    let Ok(mut doc) = serde_json::from_str::<Value>(&raw) else {
        tracing::warn!(
            path = ?settings_path,
            "Skipping sharedServer auto-start provisioning because existing settings.json is not valid JSON"
        );
        return Ok(false);
    };

    let Some(obj) = doc.as_object_mut() else {
        return Ok(false);
    };
    if obj.contains_key("sharedServer") || obj.contains_key("shared_server") {
        return Ok(false);
    }

    obj.insert(
        "sharedServer".to_string(),
        Value::String("auto-start".to_string()),
    );
    let mut bytes = serde_json::to_vec_pretty(&doc)
        .map_err(|e| format!("Failed serializing updated agy CLI settings.json: {}", e))?;
    bytes.push(b'\n');
    write_atomic_private(&settings_path, &bytes)?;
    Ok(true)
}

/// Returns `true` when `<gemini_root>/antigravity-cli/settings.json` explicitly configures
/// `"sharedServer": "auto-start"`.
pub fn is_cli_shared_server_auto_start_configured() -> bool {
    resolve_gemini_root_dir()
        .map(|g| is_cli_shared_server_auto_start_configured_in_dir(&g))
        .unwrap_or(false)
}

pub fn is_cli_shared_server_auto_start_configured_in_dir(gemini_root: &Path) -> bool {
    let settings_path = gemini_root.join("antigravity-cli").join("settings.json");
    let Ok(raw) = fs::read_to_string(settings_path) else {
        return false;
    };
    let Ok(doc) = serde_json::from_str::<Value>(&raw) else {
        return false;
    };
    doc.get("sharedServer")
        .or_else(|| doc.get("shared_server"))
        .and_then(Value::as_str)
        .is_some_and(|v| v.trim().eq_ignore_ascii_case("auto-start"))
}

fn read_gemini_unified_file_grant_state_in_dir(root: &Path) -> Result<SlotReadState, String> {
    let candidates = [
        root.join("antigravity-cli")
            .join("antigravity-oauth-token-unified"),
        root.join("jetski-standalone-oauth-token-unified"),
        root.join("antigravity")
            .join("antigravity-oauth-token-unified"),
    ];

    let mut saw_explicitly_cleared = false;
    for file in candidates {
        if let Ok(raw) = fs::read_to_string(&file) {
            match parse_stored_grant_state(&raw, GrantTrack::Unified) {
                Ok(SlotReadState::Found(grant)) => return Ok(SlotReadState::Found(grant)),
                Ok(SlotReadState::ExplicitlyCleared) => {
                    saw_explicitly_cleared = true;
                }
                Ok(SlotReadState::MissingOrUnreadable) | Err(_) => {}
            }
        }
    }
    if saw_explicitly_cleared {
        Ok(SlotReadState::ExplicitlyCleared)
    } else {
        Ok(SlotReadState::MissingOrUnreadable)
    }
}

pub fn read_gemini_unified_file_grant() -> Result<Option<DiscoveredExternalGrant>, String> {
    let Some(gemini_root) = resolve_gemini_root_dir() else {
        return Ok(None);
    };
    read_gemini_unified_file_grant_in_dir(&gemini_root)
}

pub fn read_gemini_unified_file_grant_in_dir(
    root: &Path,
) -> Result<Option<DiscoveredExternalGrant>, String> {
    match read_gemini_unified_file_grant_state_in_dir(root)? {
        SlotReadState::Found(grant) => Ok(Some(grant)),
        SlotReadState::ExplicitlyCleared | SlotReadState::MissingOrUnreadable => Ok(None),
    }
}

fn read_gemini_file_grant_state_in_dir(root: &Path) -> Result<SlotReadState, String> {
    let candidates = [
        root.join("antigravity-cli").join("antigravity-oauth-token"),
        root.join("jetski-standalone-oauth-token"),
        root.join("antigravity").join("antigravity-oauth-token"),
        root.join("oauth_creds.json"),
    ];

    let mut saw_explicitly_cleared = false;
    for file in candidates {
        if let Ok(raw) = fs::read_to_string(&file) {
            match parse_stored_grant_state(&raw, GrantTrack::Standard) {
                Ok(SlotReadState::Found(grant)) => return Ok(SlotReadState::Found(grant)),
                Ok(SlotReadState::ExplicitlyCleared) => {
                    saw_explicitly_cleared = true;
                }
                Ok(SlotReadState::MissingOrUnreadable) | Err(_) => {}
            }
        }
    }
    if saw_explicitly_cleared {
        Ok(SlotReadState::ExplicitlyCleared)
    } else {
        Ok(SlotReadState::MissingOrUnreadable)
    }
}

pub fn read_gemini_file_grant() -> Result<Option<DiscoveredExternalGrant>, String> {
    let Some(gemini_root) = resolve_gemini_root_dir() else {
        return Ok(None);
    };
    read_gemini_file_grant_in_dir(&gemini_root)
}

pub fn read_gemini_file_grant_in_dir(
    root: &Path,
) -> Result<Option<DiscoveredExternalGrant>, String> {
    match read_gemini_file_grant_state_in_dir(root)? {
        SlotReadState::Found(grant) => Ok(Some(grant)),
        SlotReadState::ExplicitlyCleared | SlotReadState::MissingOrUnreadable => Ok(None),
    }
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
    mod macos_keychain {
        use crate::utils::redact::redact_secrets;
        use core_foundation::array::{CFArray, CFArrayRef};
        use core_foundation::base::{CFType, TCFType};
        use core_foundation::boolean::CFBoolean;
        use core_foundation::dictionary::CFDictionary;
        use core_foundation::string::{CFString, CFStringRef};
        use core_foundation_sys::base::{CFGetTypeID, CFRelease, CFTypeRef, OSStatus};
        use security_framework::os::macos::access::SecAccess;
        use security_framework::os::macos::keychain::{KeychainUserInteractionLock, SecKeychain};
        use security_framework::os::macos::keychain_item::SecKeychainItem;
        use security_framework::passwords::{
            delete_generic_password, generic_password, set_generic_password, PasswordOptions,
        };
        use security_framework_sys::base::{
            errSecSuccess, SecAccessRef, SecKeychainItemRef, SecKeychainRef,
        };
        use security_framework_sys::item::{
            kSecAttrAccount, kSecAttrService, kSecClass, kSecClassGenericPassword, kSecReturnRef,
        };
        use security_framework_sys::keychain_item::SecItemCopyMatching;
        use std::io::{Read, Write};
        use std::process::{Child, Command, ExitStatus, Stdio};
        use std::sync::{Mutex, MutexGuard};
        use std::thread;
        use std::time::{Duration, Instant};

        const ERR_SEC_USER_CANCELED: i32 = -128;
        const ERR_SEC_AUTH_FAILED: i32 = -25293;
        const ERR_SEC_ITEM_NOT_FOUND: i32 = -25300;
        const ERR_SEC_INTERACTION_NOT_ALLOWED: i32 = -25308;
        const SEC_UNLOCK_STATE_STATUS: u32 = 1;
        const ACL_PROMPT_REQUIRE_PASSPHRASE: u16 = 0x0001;
        const SECURITY_CLI_PATH: &str = "/usr/bin/security";
        const SECURITY_CLI_TIMEOUT: Duration = Duration::from_secs(5);

        static KEYCHAIN_UI_MUTEX: Mutex<()> = Mutex::new(());

        #[repr(C)]
        #[derive(Default, Copy, Clone)]
        struct SecKeychainPromptSelector {
            version: u16,
            flags: u16,
        }

        type SecACLRef = CFTypeRef;

        extern "C" {
            fn SecKeychainGetStatus(
                keychain: SecKeychainRef,
                keychain_status: *mut u32,
            ) -> OSStatus;
            fn SecKeychainItemCopyAccess(
                item_ref: SecKeychainItemRef,
                access: *mut SecAccessRef,
            ) -> OSStatus;
            fn SecAccessCopyACLList(
                access_ref: SecAccessRef,
                acl_list: *mut CFArrayRef,
            ) -> OSStatus;
            fn SecACLCopyAuthorizations(acl: SecACLRef) -> CFArrayRef;
            fn SecACLCopyContents(
                acl: SecACLRef,
                application_list: *mut CFArrayRef,
                description: *mut CFStringRef,
                prompt_selector: *mut SecKeychainPromptSelector,
            ) -> OSStatus;
        }

        /// Process-wide RAII guard disabling macOS Keychain password/UI dialogs for the scope
        /// of a C API call (`SecKeychainSetUserInteractionAllowed(0)`). Field declaration order
        /// ensures `_interaction_lock` drops *before* `_guard` releases `KEYCHAIN_UI_MUTEX`.
        struct ScopedNoKeychainUi {
            _interaction_lock: Option<KeychainUserInteractionLock>,
            _guard: MutexGuard<'static, ()>,
        }

        impl ScopedNoKeychainUi {
            fn acquire() -> Self {
                let guard = KEYCHAIN_UI_MUTEX
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                let was_allowed = SecKeychain::user_interaction_allowed().unwrap_or(true);
                let interaction_lock = if was_allowed {
                    SecKeychain::disable_user_interaction().ok()
                } else {
                    None
                };
                Self {
                    _interaction_lock: interaction_lock,
                    _guard: guard,
                }
            }
        }

        pub(super) enum SilentReadOutcome {
            Found(String),
            NotFound,
            BlockedByAcl,
        }

        pub(super) fn fetch_secret_silent_outcome(
            service: &str,
            account: &str,
        ) -> Result<SilentReadOutcome, String> {
            let _no_ui = ScopedNoKeychainUi::acquire();
            match generic_password(PasswordOptions::new_generic_password(service, account)) {
                Ok(bytes) => String::from_utf8(bytes)
                    .map(SilentReadOutcome::Found)
                    .map_err(|e| {
                        format!("Keychain item {}:{} is not UTF-8: {}", service, account, e)
                    }),
                Err(err) if err.code() == ERR_SEC_ITEM_NOT_FOUND => Ok(SilentReadOutcome::NotFound),
                Err(err)
                    if matches!(
                        err.code(),
                        ERR_SEC_INTERACTION_NOT_ALLOWED
                            | ERR_SEC_AUTH_FAILED
                            | ERR_SEC_USER_CANCELED
                    ) =>
                {
                    Ok(SilentReadOutcome::BlockedByAcl)
                }
                Err(err) => Err(format!(
                    "macOS Keychain silent lookup failed ({}:{}): {}",
                    service, account, err
                )),
            }
        }

        fn copy_generic_password_item_ref(service: &str, account: &str) -> Option<SecKeychainItem> {
            let pairs: [(CFString, CFType); 4] = [
                (
                    unsafe { CFString::wrap_under_get_rule(kSecClass) },
                    unsafe { CFString::wrap_under_get_rule(kSecClassGenericPassword) }
                        .into_CFType(),
                ),
                (
                    unsafe { CFString::wrap_under_get_rule(kSecAttrService) },
                    CFString::from(service).into_CFType(),
                ),
                (
                    unsafe { CFString::wrap_under_get_rule(kSecAttrAccount) },
                    CFString::from(account).into_CFType(),
                ),
                (
                    unsafe { CFString::wrap_under_get_rule(kSecReturnRef) },
                    CFBoolean::true_value().into_CFType(),
                ),
            ];
            let query = CFDictionary::from_CFType_pairs(&pairs);
            let mut ret: CFTypeRef = std::ptr::null();
            let status = unsafe { SecItemCopyMatching(query.as_concrete_TypeRef(), &mut ret) };
            if status != errSecSuccess || ret.is_null() {
                return None;
            }
            if unsafe { CFGetTypeID(ret) } != SecKeychainItem::type_id() {
                unsafe {
                    CFRelease(ret);
                }
                return None;
            }
            Some(unsafe { SecKeychainItem::wrap_under_create_rule(ret as SecKeychainItemRef) })
        }

        pub(super) fn is_default_keychain_unlocked() -> bool {
            let _no_ui = ScopedNoKeychainUi::acquire();
            let Ok(default_kc) = SecKeychain::default() else {
                return false;
            };
            let mut kc_status: u32 = 0;
            let status =
                unsafe { SecKeychainGetStatus(default_kc.as_concrete_TypeRef(), &mut kc_status) };
            status == errSecSuccess && (kc_status & SEC_UNLOCK_STATE_STATUS) != 0
        }

        /// Metadata-only ACL preflight (`0` secret decryption, `0` UI prompts): returns `true` iff
        /// the default Keychain is currently unlocked AND the item's ACL permits `/usr/bin/security`
        /// (`apple-tool:` partition or unrestricted `-A` decrypt ACL without passphrase prompt).
        pub(super) fn can_read_via_apple_security_cli_without_prompt(
            service: &str,
            account: &str,
        ) -> bool {
            if !is_default_keychain_unlocked() {
                return false;
            }
            let _no_ui = ScopedNoKeychainUi::acquire();

            let Some(item) = copy_generic_password_item_ref(service, account) else {
                return false;
            };

            let mut access_raw: SecAccessRef = std::ptr::null_mut();
            if unsafe { SecKeychainItemCopyAccess(item.as_concrete_TypeRef(), &mut access_raw) }
                != errSecSuccess
                || access_raw.is_null()
            {
                return false;
            }
            let access = unsafe { SecAccess::wrap_under_create_rule(access_raw) };

            let mut acl_list_raw: CFArrayRef = std::ptr::null();
            if unsafe { SecAccessCopyACLList(access.as_concrete_TypeRef(), &mut acl_list_raw) }
                != errSecSuccess
                || acl_list_raw.is_null()
            {
                return false;
            }
            let acl_list: CFArray = unsafe { CFArray::wrap_under_create_rule(acl_list_raw) };

            let mut has_decrypt_acl = false;
            let mut decrypt_unrestricted = false;
            let mut decrypt_has_trusted_apps = false;
            let mut saw_partition_acl = false;
            let mut partition_allows_apple_tool = false;

            for acl_ref in acl_list.get_all_values() {
                if acl_ref.is_null() {
                    continue;
                }
                let auths_raw = unsafe { SecACLCopyAuthorizations(acl_ref) };
                if auths_raw.is_null() {
                    continue;
                }
                let auths: CFArray = unsafe { CFArray::wrap_under_create_rule(auths_raw) };

                let mut is_partition = false;
                let mut is_decrypt = false;
                for auth_ptr in auths.get_all_values() {
                    if auth_ptr.is_null() {
                        continue;
                    }
                    let cf_val = unsafe { CFType::wrap_under_get_rule(auth_ptr) };
                    if let Some(tag) = cf_val.downcast::<CFString>() {
                        let tag_str = tag.to_string();
                        if tag_str == "ACLAuthorizationPartitionID" {
                            is_partition = true;
                        } else if tag_str == "ACLAuthorizationDecrypt"
                            || tag_str == "ACLAuthorizationAny"
                        {
                            is_decrypt = true;
                        }
                    }
                }
                if !is_partition && !is_decrypt {
                    continue;
                }

                let mut app_list_raw: CFArrayRef = std::ptr::null();
                let mut desc_raw: CFStringRef = std::ptr::null();
                let mut prompt = SecKeychainPromptSelector::default();
                if unsafe {
                    SecACLCopyContents(acl_ref, &mut app_list_raw, &mut desc_raw, &mut prompt)
                } != errSecSuccess
                {
                    return false;
                }
                let app_list: Option<CFArray> = (!app_list_raw.is_null())
                    .then(|| unsafe { CFArray::wrap_under_create_rule(app_list_raw) });
                let desc_str: Option<String> = (!desc_raw.is_null())
                    .then(|| unsafe { CFString::wrap_under_create_rule(desc_raw) }.to_string());

                if is_partition {
                    saw_partition_acl = true;
                    if desc_str
                        .as_deref()
                        .is_some_and(super::super::partition_description_allows_apple_tool)
                    {
                        partition_allows_apple_tool = true;
                    }
                }

                if is_decrypt {
                    has_decrypt_acl = true;
                    if (prompt.flags & ACL_PROMPT_REQUIRE_PASSPHRASE) != 0 {
                        return false;
                    }
                    match app_list {
                        None => decrypt_unrestricted = true,
                        Some(list) if !list.is_empty() => decrypt_has_trusted_apps = true,
                        Some(_) => {}
                    }
                }
            }

            has_decrypt_acl
                && (decrypt_unrestricted
                    || (decrypt_has_trusted_apps
                        && (!saw_partition_acl || partition_allows_apple_tool)))
        }

        fn wait_child_with_timeout(
            mut child: Child,
            timeout: Duration,
        ) -> Result<(ExitStatus, String, String), String> {
            let deadline = Instant::now() + timeout;
            let status = loop {
                match child.try_wait() {
                    Ok(Some(st)) => break st,
                    Ok(None) => {
                        if Instant::now() >= deadline {
                            let _ = child.kill();
                            let _ = child.wait();
                            return Err(format!(
                                "macOS {} command timed out after {}s",
                                SECURITY_CLI_PATH,
                                timeout.as_secs()
                            ));
                        }
                        thread::sleep(Duration::from_millis(15));
                    }
                    Err(e) => {
                        return Err(format!("macOS {} wait failed: {}", SECURITY_CLI_PATH, e))
                    }
                }
            };

            let mut stdout_buf = Vec::new();
            if let Some(mut out) = child.stdout.take() {
                let _ = out.read_to_end(&mut stdout_buf);
            }
            let mut stderr_buf = Vec::new();
            if let Some(mut err) = child.stderr.take() {
                let _ = err.read_to_end(&mut stderr_buf);
            }
            Ok((
                status,
                String::from_utf8_lossy(&stdout_buf).into_owned(),
                String::from_utf8_lossy(&stderr_buf).into_owned(),
            ))
        }

        fn run_security_interactive_stdin(cmd_line: &str) -> Result<(), String> {
            let mut child = Command::new(SECURITY_CLI_PATH)
                .arg("-i")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .map_err(|e| format!("Failed spawning {} -i: {}", SECURITY_CLI_PATH, e))?;

            if let Some(mut stdin_pipe) = child.stdin.take() {
                stdin_pipe
                    .write_all(cmd_line.as_bytes())
                    .and_then(|_| stdin_pipe.flush())
                    .map_err(|e| {
                        format!("Failed piping to {} -i stdin: {}", SECURITY_CLI_PATH, e)
                    })?;
            }

            let (status, _stdout, stderr) = wait_child_with_timeout(child, SECURITY_CLI_TIMEOUT)?;
            let trimmed_err = stderr.trim();
            if !status.success() {
                return Err(format!(
                    "macOS {} -i failed ({}): {}",
                    SECURITY_CLI_PATH,
                    status,
                    redact_secrets(trimmed_err)
                ));
            }
            Ok(())
        }

        pub(super) fn fetch_secret(service: &str, account: &str) -> Result<Option<String>, String> {
            match fetch_secret_silent_outcome(service, account)? {
                SilentReadOutcome::Found(val) => Ok(Some(val)),
                SilentReadOutcome::NotFound | SilentReadOutcome::BlockedByAcl => Ok(None),
            }
        }

        pub(super) fn fetch_secret_for_capture(
            service: &str,
            account: &str,
        ) -> Result<Option<String>, String> {
            match fetch_secret_silent_outcome(service, account)? {
                SilentReadOutcome::Found(val) => return Ok(Some(val)),
                SilentReadOutcome::NotFound => return Ok(None),
                SilentReadOutcome::BlockedByAcl => {}
            }

            if !can_read_via_apple_security_cli_without_prompt(service, account) {
                return Ok(None);
            }

            let child = match Command::new(SECURITY_CLI_PATH)
                .args(["find-generic-password", "-w", "-s", service, "-a", account])
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
            {
                Ok(c) => c,
                Err(_) => return Ok(None),
            };

            let Ok((status, stdout, _stderr)) =
                wait_child_with_timeout(child, SECURITY_CLI_TIMEOUT)
            else {
                return Ok(None);
            };
            if !status.success() {
                return Ok(None);
            }
            let trimmed = stdout.trim().to_string();
            Ok((!trimmed.is_empty()).then_some(trimmed))
        }

        pub(super) fn purge_existing_generic_passwords_silently(
            service: &str,
            account: &str,
            allow_security_cli: bool,
        ) {
            {
                let _no_ui = ScopedNoKeychainUi::acquire();
                for _ in 0..4 {
                    if delete_generic_password(service, account).is_err() {
                        if let Some(item) = copy_generic_password_item_ref(service, account) {
                            item.delete();
                        }
                        break;
                    }
                }
            }

            if !allow_security_cli {
                return;
            }

            for _ in 0..4 {
                let still_exists = {
                    let _no_ui = ScopedNoKeychainUi::acquire();
                    copy_generic_password_item_ref(service, account).is_some()
                };
                if !still_exists {
                    break;
                }
                let Ok(child) = Command::new(SECURITY_CLI_PATH)
                    .args(["delete-generic-password", "-s", service, "-a", account])
                    .stdin(Stdio::null())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .spawn()
                else {
                    break;
                };
                let Ok((status, _out, _err)) = wait_child_with_timeout(child, SECURITY_CLI_TIMEOUT)
                else {
                    break;
                };
                if !status.success() {
                    break;
                }
            }
        }

        pub(super) fn store_secret(
            service: &str,
            account: &str,
            value: &str,
        ) -> Result<(), String> {
            // Never spawn `/usr/bin/security` against a locked login keychain (e.g. headless SSH),
            // as `SecKeychainSetUserInteractionAllowed(0)` does not cross process boundaries.
            if !is_default_keychain_unlocked() {
                tracing::warn!(
                    "macOS default Keychain is locked; skipping Keychain write for {}:{} and relying on ~/.gemini files",
                    service,
                    account
                );
                return Ok(());
            }

            // 1. Silent delete of any prior item (`cdhash:` via C API under `ScopedNoKeychainUi`,
            // plus `apple-tool:` entries via `/usr/bin/security delete-generic-password` when
            // macOS 15 XARA blocks unsigned C API `SecItemDelete`). Deleting never decrypts
            // secrets (0 prompts) and avoids `-U` `SSKey::changeAcl` prompts or `-25299` collisions.
            purge_existing_generic_passwords_silently(service, account, true);

            // 2. Recreate via `/usr/bin/security -i` over `stdin` (zero secrets in `argv`) with
            // `-A` so the entry carries `PartitionID = apple-tool:` AND unrestricted local app
            // read access (`0` prompts for `agy --hub` / `/usr/bin/security`, while passive sidecar
            // polls stay strictly silent via `ScopedNoKeychainUi` + `~/.gemini/*` fallback).
            if let Some(cmd_line) =
                super::super::format_macos_security_add_cmd(service, account, value)
            {
                match run_security_interactive_stdin(&cmd_line) {
                    Ok(()) => {
                        let item_present = {
                            let _no_ui = ScopedNoKeychainUi::acquire();
                            copy_generic_password_item_ref(service, account).is_some()
                        };
                        if item_present {
                            return Ok(());
                        }
                        tracing::warn!(
                            service,
                            account,
                            "macOS /usr/bin/security -i succeeded without visible item; falling back to silent C API"
                        );
                    }
                    Err(err) => {
                        tracing::warn!(
                            service,
                            account,
                            error = %redact_secrets(&err),
                            "macOS /usr/bin/security -i failed; falling back to silent C API"
                        );
                    }
                }
            }

            // 3. Fallback when payload exceeds interactive line limit or `/usr/bin/security` fails:
            // write silently with UI strictly disabled so zero password modal can appear.
            let _no_ui = ScopedNoKeychainUi::acquire();
            set_generic_password(service, account, value.as_bytes()).map_err(|e| {
                format!(
                    "macOS Keychain silent store failed ({}:{}): {}",
                    service,
                    account,
                    redact_secrets(&e.to_string())
                )
            })
        }
    }

    #[cfg(target_os = "macos")]
    pub fn fetch_secret(service: &str, account: &str) -> Result<Option<String>, String> {
        macos_keychain::fetch_secret(service, account)
    }

    #[cfg(target_os = "macos")]
    pub fn fetch_secret_for_capture(
        service: &str,
        account: &str,
    ) -> Result<Option<String>, String> {
        macos_keychain::fetch_secret_for_capture(service, account)
    }

    #[cfg(target_os = "macos")]
    pub fn store_secret(service: &str, account: &str, value: &str) -> Result<(), String> {
        macos_keychain::store_secret(service, account, value)
    }

    #[cfg(all(test, target_os = "macos"))]
    pub fn is_default_keychain_unlocked() -> bool {
        macos_keychain::is_default_keychain_unlocked()
    }

    #[cfg(all(test, target_os = "macos"))]
    pub fn purge_test_entry_silently(service: &str, account: &str) {
        let allow_cli = macos_keychain::is_default_keychain_unlocked();
        macos_keychain::purge_existing_generic_passwords_silently(service, account, allow_cli);
    }

    #[cfg(target_os = "linux")]
    mod linux_secret_tool {
        use crate::utils::redact::redact_secrets;
        use std::io::{Read, Write};
        use std::process::{Child, Command, ExitStatus, Stdio};
        use std::thread;
        use std::time::{Duration, Instant};

        const SECRET_TOOL_TIMEOUT: Duration = Duration::from_secs(5);

        enum WaitOutcome {
            Exited {
                status: ExitStatus,
                stdout: String,
                stderr: String,
            },
            TimedOut,
        }

        fn wait_child_with_timeout(
            mut child: Child,
            timeout: Duration,
        ) -> Result<WaitOutcome, String> {
            let deadline = Instant::now() + timeout;
            let status = loop {
                match child.try_wait() {
                    Ok(Some(st)) => break st,
                    Ok(None) => {
                        if Instant::now() >= deadline {
                            let _ = child.kill();
                            let _ = child.wait();
                            return Ok(WaitOutcome::TimedOut);
                        }
                        thread::sleep(Duration::from_millis(15));
                    }
                    Err(e) => return Err(format!("secret-tool wait error: {}", e)),
                }
            };

            let mut stdout_buf = Vec::new();
            if let Some(mut out) = child.stdout.take() {
                let _ = out.read_to_end(&mut stdout_buf);
            }
            let mut stderr_buf = Vec::new();
            if let Some(mut err) = child.stderr.take() {
                let _ = err.read_to_end(&mut stderr_buf);
            }
            Ok(WaitOutcome::Exited {
                status,
                stdout: String::from_utf8_lossy(&stdout_buf).into_owned(),
                stderr: String::from_utf8_lossy(&stderr_buf).into_owned(),
            })
        }

        pub(super) fn fetch_secret(service: &str, account: &str) -> Result<Option<String>, String> {
            let child = match Command::new("secret-tool")
                .args(["lookup", "service", service, "username", account])
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
            {
                Ok(c) => c,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
                Err(e) => return Err(format!("secret-tool lookup error: {}", e)),
            };

            match wait_child_with_timeout(child, SECRET_TOOL_TIMEOUT)? {
                WaitOutcome::TimedOut => {
                    tracing::warn!(
                        service,
                        account,
                        "secret-tool lookup timed out after 5s; falling back to ~/.gemini files"
                    );
                    Ok(None)
                }
                WaitOutcome::Exited {
                    status,
                    stdout,
                    stderr,
                } => {
                    if !status.success() {
                        let trimmed_err = stderr.trim();
                        if !trimmed_err.is_empty()
                            && super::super::is_linux_secret_service_unavailable_stderr(trimmed_err)
                        {
                            tracing::warn!(
                                service,
                                account,
                                error = %redact_secrets(trimmed_err),
                                "Linux D-Bus secret service unavailable or locked during lookup; falling back to ~/.gemini files"
                            );
                        }
                        return Ok(None);
                    }
                    let text = stdout.trim().to_string();
                    Ok((!text.is_empty()).then_some(text))
                }
            }
        }

        pub(super) fn store_secret(
            service: &str,
            account: &str,
            value: &str,
        ) -> Result<(), String> {
            let mut child = match Command::new("secret-tool")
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
                    tracing::warn!(
                        "secret-tool binary not installed; relying on 0600 ~/.gemini files"
                    );
                    return Ok(());
                }
                Err(e) => {
                    tracing::warn!(
                        service,
                        account,
                        error = %redact_secrets(&e.to_string()),
                        "secret-tool store spawn failed; relying on 0600 ~/.gemini files"
                    );
                    return Ok(());
                }
            };

            if let Some(mut pipe) = child.stdin.take() {
                let _ = pipe.write_all(value.as_bytes());
            }

            match wait_child_with_timeout(child, SECRET_TOOL_TIMEOUT) {
                Ok(WaitOutcome::TimedOut) => {
                    tracing::warn!(
                        service,
                        account,
                        "secret-tool store timed out after 5s; relying on 0600 ~/.gemini files"
                    );
                    Ok(())
                }
                Ok(WaitOutcome::Exited { status, stderr, .. }) => {
                    if !status.success() {
                        return super::super::handle_linux_secret_tool_store_exit(
                            service,
                            account,
                            status.code(),
                            &stderr,
                        );
                    }
                    Ok(())
                }
                Err(err) => {
                    tracing::warn!(
                        service,
                        account,
                        error = %redact_secrets(&err),
                        "secret-tool store wait failed; relying on 0600 ~/.gemini files"
                    );
                    Ok(())
                }
            }
        }
    }

    #[cfg(target_os = "linux")]
    pub fn fetch_secret(service: &str, account: &str) -> Result<Option<String>, String> {
        linux_secret_tool::fetch_secret(service, account)
    }

    #[cfg(target_os = "linux")]
    pub fn store_secret(service: &str, account: &str, value: &str) -> Result<(), String> {
        linux_secret_tool::store_secret(service, account, value)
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
            tier_checked_at: None,
            tier_id_checked: false,
            preferred_track: track,
            grants,
            telemetry: None,
            quota: None,
            disabled: false,
            banned: false,
            validation_blocked: false,
            validation_url: None,
            appeal_url: None,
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
        write_gemini_fallback_files_in_dir(&gemini_dir, &uni_prof).unwrap();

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
        write_gemini_fallback_files_in_dir(&gemini_dir, &std_prof).unwrap();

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
        write_gemini_fallback_files_in_dir(&gemini_dir, &uni_prof).unwrap();
        assert!(!gemini_dir.join("oauth_creds.json").exists());
        assert!(gemini_dir.join("antigravity-unified-session").is_file());
    }

    #[test]
    fn macos_security_interactive_cmd_enforces_4kb_buffer_and_compacts_oversized_jwts() {
        let cmd = format_macos_security_add_cmd(
            "gemini",
            "antigravity-unified",
            "go-keyring-base64:eyJ0b2tlbiI6bnVsbH0=",
        )
        .unwrap();
        assert_eq!(
            cmd,
            "add-generic-password -s \"gemini\" -a \"antigravity-unified\" -w \"go-keyring-base64:eyJ0b2tlbiI6bnVsbH0=\" -A\n"
        );

        // Escapes quotes and backslashes safely while rejecting newline / NUL injection
        let escaped = format_macos_security_add_cmd("svc\"1", "acc\\2", "val\"\\3").unwrap();
        assert!(escaped.contains("-s \"svc\\\"1\" -a \"acc\\\\2\" -w \"val\\\"\\\\3\" -A\n"));
        assert!(format_macos_security_add_cmd("gemini", "antigravity", "bad\nline").is_none());
        assert!(format_macos_security_add_cmd("gemini", "antigravity", "bad\rline").is_none());
        assert!(format_macos_security_add_cmd("gemini", "antigravity", "bad\0line").is_none());
        assert!(format_macos_security_add_cmd("", "antigravity", "ok").is_none());
        assert!(
            format_macos_security_add_cmd("gemini", "antigravity", &"x".repeat(4000)).is_none()
        );

        // Oversized enterprise `id_token` JWT (>4KB) auto-compacts under `MAX_MACOS_B64_WIRE_BYTES`
        let mut prof = make_profile(GrantTrack::Unified, "1//0g_huge_enterprise_rt");
        prof.grants.get_mut(&GrantTrack::Unified).unwrap().id_token =
            Some(format!("eyJhbGciOiJSUzI1NiJ9.{}.sig", "a".repeat(4500)));

        let compacted_wire = build_unified_slot_wire(
            Some(r#"{"token":null,"aicode_scope_sign_out_attempted_at":1798123456}"#),
            &prof,
            true,
        )
        .unwrap();
        assert!(compacted_wire.len() <= MAX_MACOS_B64_WIRE_BYTES);
        assert!(
            format_macos_security_add_cmd("gemini", "antigravity-unified", &compacted_wire)
                .is_some()
        );

        let parsed = parse_stored_grant_wire(&compacted_wire, GrantTrack::Unified)
            .unwrap()
            .unwrap();
        assert_eq!(parsed.refresh_token, "1//0g_huge_enterprise_rt");
        assert_eq!(parsed.email.as_deref(), Some("user@gmail.com"));
        let decoded_json: Value =
            serde_json::from_str(&unwrap_go_keyring_wire(&compacted_wire).unwrap()).unwrap();
        assert_eq!(
            decoded_json["aicode_scope_sign_out_attempted_at"].as_i64(),
            Some(1_798_123_456)
        );
    }

    #[test]
    fn partition_description_decoder_handles_hex_and_xml_apple_tool_vs_cdhash() {
        let xml_apple = "<?xml version=\"1.0\"?><plist><dict><key>Partitions</key><array><string>apple-tool:</string></array></dict></plist>";
        let hex_apple: String = xml_apple.bytes().map(|b| format!("{:02x}", b)).collect();
        assert!(partition_description_allows_apple_tool(xml_apple));
        assert!(partition_description_allows_apple_tool(&hex_apple));
        assert!(partition_description_allows_apple_tool(
            &hex_apple.to_ascii_uppercase()
        ));

        let xml_cdhash = "<?xml version=\"1.0\"?><plist><dict><key>Partitions</key><array><string>cdhash:0123456789abcdef</string></array></dict></plist>";
        let hex_cdhash: String = xml_cdhash.bytes().map(|b| format!("{:02x}", b)).collect();
        assert!(!partition_description_allows_apple_tool(xml_cdhash));
        assert!(!partition_description_allows_apple_tool(&hex_cdhash));
        assert!(!partition_description_allows_apple_tool("unsigned:"));
        assert!(!partition_description_allows_apple_tool(""));
    }

    #[test]
    fn fallback_existing_wire_preserves_aicode_guard_when_silent_keyring_read_blocked() {
        struct BlockedReadStore {
            written: RefCell<HashMap<(String, String), String>>,
        }
        impl SecretStoreBackend for BlockedReadStore {
            fn get_secret(&self, _service: &str, _account: &str) -> Result<Option<String>, String> {
                Err("errSecInteractionNotAllowed (-25308)".to_string())
            }
            fn put_secret(&self, service: &str, account: &str, value: &str) -> Result<(), String> {
                self.written.borrow_mut().insert(
                    (service.to_string(), account.to_string()),
                    value.to_string(),
                );
                Ok(())
            }
        }

        let store = BlockedReadStore {
            written: RefCell::new(HashMap::new()),
        };
        let uni_prof = make_profile(GrantTrack::Unified, "1//0g_fallback_meta_rt");
        let disk_fallback = r#"{"token":null,"aicode_scope_sign_out_attempted_at":1798777888}"#;

        assert!(
            write_unified_slot_with_fallback(&store, &uni_prof, true, Some(disk_fallback)).unwrap()
        );
        let stored_uni = store
            .written
            .borrow()
            .get(&(
                KEYRING_SERVICE_GEMINI.to_string(),
                KEYRING_USER_UNIFIED.to_string(),
            ))
            .cloned()
            .unwrap();
        let uni_val: Value =
            serde_json::from_str(&unwrap_go_keyring_wire(&stored_uni).unwrap()).unwrap();
        assert_eq!(
            uni_val["aicode_scope_sign_out_attempted_at"].as_i64(),
            Some(1_798_777_888)
        );
    }

    #[test]
    fn ensure_cli_shared_server_auto_start_merges_non_destructively_and_respects_user_overrides() {
        let tmp = tempfile::tempdir().unwrap();
        let gemini_root = tmp.path();
        let settings_path = gemini_root.join("antigravity-cli").join("settings.json");

        // 1. Missing file -> provisions `{"sharedServer": "auto-start"}`
        assert!(!is_cli_shared_server_auto_start_configured_in_dir(
            gemini_root
        ));
        assert!(ensure_cli_shared_server_auto_start_in_dir(gemini_root).unwrap());
        assert!(is_cli_shared_server_auto_start_configured_in_dir(
            gemini_root
        ));

        // 2. Existing user settings WITHOUT `sharedServer` -> merges cleanly preserving all keys
        fs::write(
            &settings_path,
            r#"{"colorScheme":"dark","model":"Gemini Neon (XHigh)","trustedWorkspaces":["F:\\proj"]}"#,
        )
        .unwrap();
        assert!(ensure_cli_shared_server_auto_start_in_dir(gemini_root).unwrap());
        let merged: Value =
            serde_json::from_str(&fs::read_to_string(&settings_path).unwrap()).unwrap();
        assert_eq!(merged["sharedServer"], "auto-start");
        assert_eq!(merged["colorScheme"], "dark");
        assert_eq!(merged["model"], "Gemini Neon (XHigh)");
        assert_eq!(merged["trustedWorkspaces"][0], "F:\\proj");
        // Idempotent second run returns `Ok(false)` without rewriting
        assert!(!ensure_cli_shared_server_auto_start_in_dir(gemini_root).unwrap());

        // 3. Explicit user `"sharedServer": "off"` -> respected verbatim, never overwritten
        fs::write(
            &settings_path,
            r#"{"sharedServer":"off","colorScheme":"light"}"#,
        )
        .unwrap();
        assert!(!ensure_cli_shared_server_auto_start_in_dir(gemini_root).unwrap());
        assert!(!is_cli_shared_server_auto_start_configured_in_dir(
            gemini_root
        ));
        let preserved: Value =
            serde_json::from_str(&fs::read_to_string(&settings_path).unwrap()).unwrap();
        assert_eq!(preserved["sharedServer"], "off");

        // 4. Malformed JSON -> never clobbers user's file
        let broken = "{corrupt-user-edit";
        fs::write(&settings_path, broken).unwrap();
        assert!(!ensure_cli_shared_server_auto_start_in_dir(gemini_root).unwrap());
        assert_eq!(fs::read_to_string(&settings_path).unwrap(), broken);
    }

    #[test]
    fn write_gemini_fallback_files_syncs_and_cleans_per_slot_unified_session_markers() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();

        let uni_prof = make_profile(GrantTrack::Unified, "1//0g_uni_marker_rt");
        write_gemini_fallback_files_in_dir(root, &uni_prof).unwrap();
        for rel in [
            "antigravity-unified-session",
            "jetski-standalone-oauth-token-unified-session",
            "antigravity-cli/antigravity-oauth-token-unified-session",
            "antigravity/antigravity-oauth-token-unified-session",
        ] {
            assert!(
                root.join(rel).is_file(),
                "Expected unified marker {} to exist",
                rel
            );
        }

        let std_prof = make_profile(GrantTrack::Standard, "1//0g_std_marker_rt");
        write_gemini_fallback_files_in_dir(root, &std_prof).unwrap();
        for rel in [
            "antigravity-unified-session",
            "jetski-standalone-oauth-token-unified-session",
            "antigravity-cli/antigravity-oauth-token-unified-session",
            "antigravity/antigravity-oauth-token-unified-session",
        ] {
            assert!(
                !root.join(rel).exists(),
                "Expected unified marker {} to be removed on Standard-only switch",
                rel
            );
        }
    }

    #[test]
    fn scoped_gemini_fallback_writes_still_clear_all_opposite_slot_files_and_markers() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();

        let uni_prof = make_profile(GrantTrack::Unified, "1//0g_uni_scoped");
        let std_prof = make_profile(GrantTrack::Standard, "1//0g_std_scoped");

        // 1. Populate all Unified files + all 4 markers.
        write_gemini_fallback_files_in_dir(root, &uni_prof).unwrap();
        assert!(read_gemini_unified_file_grant_in_dir(root)
            .unwrap()
            .is_some());

        // 2. Switch to Standard-only: MUST null ALL 3 `*-oauth-token-unified` files and delete ALL 4 markers!
        write_gemini_fallback_files_in_dir(root, &std_prof).unwrap();
        for rel in [
            "jetski-standalone-oauth-token-unified",
            "antigravity-cli/antigravity-oauth-token-unified",
            "antigravity/antigravity-oauth-token-unified",
        ] {
            let raw = fs::read_to_string(root.join(rel)).unwrap();
            assert_eq!(
                parse_stored_grant_state(&raw, GrantTrack::Unified).unwrap(),
                SlotReadState::ExplicitlyCleared,
                "Expected {} to be explicitly nulled even under DesktopAndHub scope",
                rel
            );
        }
        for marker in [
            "antigravity-unified-session",
            "jetski-standalone-oauth-token-unified-session",
            "antigravity-cli/antigravity-oauth-token-unified-session",
            "antigravity/antigravity-oauth-token-unified-session",
        ] {
            assert!(
                !root.join(marker).exists(),
                "Expected {} to be removed on Standard-only switch regardless of scope",
                marker
            );
        }

        // 3. Re-populate Standard files, then switch to Unified-only: MUST symmetrically null ALL 3 Standard files!
        write_gemini_fallback_files_in_dir(root, &std_prof).unwrap();
        write_gemini_fallback_files_in_dir(root, &uni_prof).unwrap();
        for rel in [
            "jetski-standalone-oauth-token",
            "antigravity-cli/antigravity-oauth-token",
            "antigravity/antigravity-oauth-token",
        ] {
            let raw = fs::read_to_string(root.join(rel)).unwrap();
            assert_eq!(
                parse_stored_grant_state(&raw, GrantTrack::Standard).unwrap(),
                SlotReadState::ExplicitlyCleared,
                "Expected {} to be explicitly nulled even under CliOnly scope",
                rel
            );
        }
    }

    #[test]
    fn explicitly_cleared_keyring_or_primary_file_blocks_stale_disk_fallback() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let keyring = MockSecretStore::default();

        let uni_prof = make_profile(GrantTrack::Unified, "1//0g_stale_uni");
        let std_prof = make_profile(GrantTrack::Standard, "1//0g_stale_std");

        // Seed disk files for BOTH slots (Unified + Standard in antigravity/).
        write_gemini_fallback_files_in_dir(root, &uni_prof).unwrap();
        fs::write(
            root.join("antigravity").join("antigravity-oauth-token"),
            build_standard_slot_wire_bounded(None, &std_prof, false, None).unwrap(),
        )
        .unwrap();

        // (a) Authoritative ExplicitlyCleared OS Keyring (`{"token": null}`) MUST NOT fall back to stale disk files!
        let cleared_uni = r#"{"token":null,"aicode_scope_sign_out_attempted_at":1798000000}"#;
        let cleared_std = r#"{"token":null,"aicode_scope_sign_out_attempted_at":1798000000}"#;
        keyring
            .put_secret(KEYRING_SERVICE_GEMINI, KEYRING_USER_UNIFIED, cleared_uni)
            .unwrap();
        keyring
            .put_secret(KEYRING_SERVICE_GEMINI, KEYRING_USER_STANDARD, cleared_std)
            .unwrap();

        assert_eq!(
            read_unified_slot_state_with(&keyring).unwrap(),
            SlotReadState::ExplicitlyCleared
        );
        assert_eq!(
            read_standard_slot_state_with(&keyring).unwrap(),
            SlotReadState::ExplicitlyCleared
        );
        assert!(
            read_unified_slot_with_fallback(&keyring, Some(root), true)
                .unwrap()
                .is_none(),
            "ExplicitlyCleared Unified keyring must suppress stale disk Unified fallback"
        );
        assert!(
            read_standard_slot_with_fallback(&keyring, Some(root), true)
                .unwrap()
                .is_none(),
            "ExplicitlyCleared Standard keyring must suppress stale disk Standard fallback"
        );

        // (b) When OS Keyring is missing/unreadable and `antigravity-cli/*` is `{"token": null}`
        //     while `antigravity/*` holds a valid grant, disk fallback discovers that valid grant.
        let empty_keyring = MockSecretStore::default();
        fs::write(
            root.join("antigravity-cli")
                .join("antigravity-oauth-token-unified"),
            cleared_uni,
        )
        .unwrap();
        fs::write(
            root.join("jetski-standalone-oauth-token-unified"),
            cleared_uni,
        )
        .unwrap();
        fs::write(
            root.join("antigravity-cli").join("antigravity-oauth-token"),
            cleared_std,
        )
        .unwrap();
        fs::write(root.join("jetski-standalone-oauth-token"), cleared_std).unwrap();

        let discovered_uni = read_unified_slot_with_fallback(&empty_keyring, Some(root), true)
            .unwrap()
            .expect(
                "valid grant in antigravity/* must be discovered despite cleared antigravity-cli/*",
            );
        assert_eq!(discovered_uni.refresh_token, "1//0g_stale_uni");
        let discovered_std = read_standard_slot_with_fallback(&empty_keyring, Some(root), true)
            .unwrap()
            .expect("valid Standard grant in antigravity/* must be discovered despite cleared antigravity-cli/*");
        assert_eq!(discovered_std.refresh_token, "1//0g_stale_std");

        // (c) When ALL present disk files are `{"token": null}`, `read_gemini_*_file_grant_state_in_dir`
        //     returns `SlotReadState::ExplicitlyCleared` and `read_*_with_fallback` returns `None`.
        fs::write(
            root.join("antigravity")
                .join("antigravity-oauth-token-unified"),
            cleared_uni,
        )
        .unwrap();
        fs::write(
            root.join("antigravity").join("antigravity-oauth-token"),
            cleared_std,
        )
        .unwrap();
        assert_eq!(
            read_gemini_unified_file_grant_state_in_dir(root).unwrap(),
            SlotReadState::ExplicitlyCleared
        );
        assert_eq!(
            read_gemini_file_grant_state_in_dir(root).unwrap(),
            SlotReadState::ExplicitlyCleared
        );
        assert!(
            read_unified_slot_with_fallback(&empty_keyring, Some(root), true)
                .unwrap()
                .is_none()
        );
        assert!(
            read_standard_slot_with_fallback(&empty_keyring, Some(root), true)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn windows_plain_json_wire_compacts_under_2560_bytes_while_disk_preserves_full_jwt() {
        let mut prof = make_profile(GrantTrack::Standard, "1//0g_win_enterprise_rt");
        let huge_jwt = format!("eyJhbGciOiJSUzI1NiJ9.{}.sig", "b".repeat(3000));
        prof.grants.get_mut(&GrantTrack::Standard).unwrap().id_token = Some(huge_jwt.clone());

        let existing = format!(
            r#"{{"token":null,"aicode_scope_sign_out_attempted_at":1798555666,"extra":"{}"}}"#,
            "z".repeat(400)
        );

        // Windows Credential Manager limit (`MAX_WINDOWS_CRED_BLOB_BYTES = 2560`) compacts plain JSON
        let win_wire = build_standard_slot_wire_bounded(
            Some(&existing),
            &prof,
            false,
            Some(MAX_WINDOWS_CRED_BLOB_BYTES),
        )
        .unwrap();
        assert!(
            win_wire.len() <= MAX_WINDOWS_CRED_BLOB_BYTES,
            "Windows plain-JSON keyring wire {} exceeded {} bytes",
            win_wire.len(),
            MAX_WINDOWS_CRED_BLOB_BYTES
        );
        let parsed = parse_stored_grant_wire(&win_wire, GrantTrack::Standard)
            .unwrap()
            .unwrap();
        assert_eq!(parsed.refresh_token, "1//0g_win_enterprise_rt");
        assert_eq!(parsed.email.as_deref(), Some("user@gmail.com"));
        let decoded: Value = serde_json::from_str(&win_wire).unwrap();
        assert_eq!(
            decoded["aicode_scope_sign_out_attempted_at"].as_i64(),
            Some(1_798_555_666)
        );
        assert!(decoded.get("id_token").is_none());

        // Disk fallback (`max_wire_bytes = None`) preserves the full JWT intact.
        let disk_wire =
            build_standard_slot_wire_bounded(Some(&existing), &prof, false, None).unwrap();
        assert!(disk_wire.len() > MAX_WINDOWS_CRED_BLOB_BYTES);
        assert!(disk_wire.contains(&huge_jwt));
    }

    #[test]
    fn linux_secret_service_unavailable_stderr_classifier_matches_dbus_and_locked_keyring() {
        for benign in [
            "Cannot autolaunch D-Bus without X11 $DISPLAY",
            "The name org.freedesktop.secrets was not provided by any .service files",
            "Cannot create an item in a locked collection",
            "secret-tool: Collection is locked",
        ] {
            assert!(
                is_linux_secret_service_unavailable_stderr(benign),
                "Expected graceful degradation for: {}",
                benign
            );
        }
        assert!(!is_linux_secret_service_unavailable_stderr(
            "invalid command line option --unknown"
        ));
    }

    #[test]
    fn disk_first_sync_commits_gemini_files_before_keyring_and_tolerates_linux_kwallet_or_localized_errors(
    ) {
        struct OrderAssertingFailingStore {
            expected_disk_file: PathBuf,
            expected_rt: String,
            saw_disk_committed_before_keyring: RefCell<bool>,
            put_calls: RefCell<usize>,
        }

        impl SecretStoreBackend for OrderAssertingFailingStore {
            fn get_secret(&self, _service: &str, _account: &str) -> Result<Option<String>, String> {
                Ok(None)
            }

            fn put_secret(
                &self,
                _service: &str,
                _account: &str,
                _value: &str,
            ) -> Result<(), String> {
                *self.put_calls.borrow_mut() += 1;
                if let Ok(raw) = fs::read_to_string(&self.expected_disk_file) {
                    if raw.contains(&self.expected_rt) {
                        *self.saw_disk_committed_before_keyring.borrow_mut() = true;
                    }
                }
                // Localized non-English / KWallet / Wayland-portal error containing a raw secret
                Err(
                    "secret-tool store failed (exit 1): Die Sammlung ist gesperrt (KWallet ya29.SECRET_TOKEN)"
                        .to_string(),
                )
            }
        }

        let tmp = tempfile::tempdir().unwrap();
        let gemini_root = tmp.path().join(".gemini");
        let prof = make_profile(GrantTrack::Unified, "1//0g_disk_first_linux_rt");
        let expected_disk_file = gemini_root
            .join("antigravity-cli")
            .join("antigravity-oauth-token-unified");

        // 1. Linux fault-tolerant mode (`tolerate_keyring_errors = true`):
        //    commits 0600 `~/.gemini/*` FIRST, then degrades gracefully on any keyring failure!
        let backend_linux = OrderAssertingFailingStore {
            expected_disk_file: expected_disk_file.clone(),
            expected_rt: "1//0g_disk_first_linux_rt".to_string(),
            saw_disk_committed_before_keyring: RefCell::new(false),
            put_calls: RefCell::new(0),
        };
        sync_shared_host_credentials_with(&gemini_root, &backend_linux, &prof, true)
            .expect("Linux mode must degrade gracefully after 0600 disk commit");
        assert!(
            *backend_linux.saw_disk_committed_before_keyring.borrow(),
            "~/.gemini/* disk credentials MUST be committed BEFORE OS Keyring writes!"
        );
        assert_eq!(*backend_linux.put_calls.borrow(), 2);
        assert!(gemini_root.join("antigravity-unified-session").is_file());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&expected_disk_file)
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600, "Disk fallback token file must be 0600");
        }

        // 2. Strict mode (`tolerate_keyring_errors = false`): propagates keyring failure while
        //    still having committed disk files first.
        let backend_strict = OrderAssertingFailingStore {
            expected_disk_file,
            expected_rt: "1//0g_disk_first_linux_rt".to_string(),
            saw_disk_committed_before_keyring: RefCell::new(false),
            put_calls: RefCell::new(0),
        };
        assert!(
            sync_shared_host_credentials_with(&gemini_root, &backend_strict, &prof, false).is_err()
        );
        assert!(*backend_strict.saw_disk_committed_before_keyring.borrow());

        // 3. Linux exit-status helper degrades cleanly across non-English / KWallet / empty stderr
        for stderr in [
            "Die Sammlung ist gesperrt",
            "Không thể mở khóa KWallet: refresh_token=1//0gLEAK_PROBE",
            "Wayland portal denied secret write",
            "",
        ] {
            handle_linux_secret_tool_store_exit("gemini", "antigravity-unified", Some(1), stderr)
                .expect("Linux secret-tool non-zero exit must degrade gracefully");
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_keychain_driver_reads_and_overwrites_apple_tool_entries_with_zero_ui_prompts() {
        use security_framework::os::macos::keychain::SecKeychain;
        use std::io::Write;
        use std::process::{Command, Stdio};

        let svc = format!("ag-switcher-ci-test-{}", uuid::Uuid::new_v4());
        let acct = "antigravity-unified";

        struct CleanupGuard {
            service: String,
            account: &'static str,
        }
        impl Drop for CleanupGuard {
            fn drop(&mut self) {
                os_driver::purge_test_entry_silently(&self.service, self.account);
            }
        }
        let _cleanup = CleanupGuard {
            service: svc.clone(),
            account: acct,
        };

        // Keep `SecKeychainSetUserInteractionAllowed(0)` active across the entire test so any
        // operation that would ever trigger a password prompt fails immediately.
        let _outer_no_ui = SecKeychain::disable_user_interaction()
            .expect("SecKeychainSetUserInteractionAllowed(0) must succeed");
        assert_eq!(SecKeychain::user_interaction_allowed().ok(), Some(false));

        assert_eq!(os_driver::fetch_secret(&svc, acct).unwrap(), None);
        if !os_driver::is_default_keychain_unlocked() {
            // Locked login keychain (e.g. headless SSH): `store_secret` degrades gracefully with 0 prompts.
            os_driver::store_secret(&svc, acct, "go-keyring-base64:eyJ0b2tlbiI6bnVsbH0=").unwrap();
            return;
        }

        // 1. Seed an `apple-tool:` item WITHOUT `-A` via `/usr/bin/security -i` (simulating `agy`)
        let wire_v1 = wrap_go_keyring_wire(
            r#"{"token":{"access_token":"ya29.v1","refresh_token":"1//0g_macos_v1","token_type":"Bearer"},"unified":true}"#,
            true,
        );
        let mut seed_child = Command::new("/usr/bin/security")
            .arg("-i")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn /usr/bin/security -i");
        if let Some(mut pipe) = seed_child.stdin.take() {
            let line = format!(
                "add-generic-password -s \"{}\" -a \"{}\" -w \"{}\"\n",
                svc, acct, wire_v1
            );
            pipe.write_all(line.as_bytes()).unwrap();
        }
        let seed_out = seed_child.wait_with_output().unwrap();
        if !seed_out.status.success() {
            return;
        }

        // Inner `ScopedNoKeychainUi` must preserve outer `user_interaction_allowed == false`
        let _ = os_driver::fetch_secret(&svc, acct).unwrap();
        assert_eq!(
            SecKeychain::user_interaction_allowed().ok(),
            Some(false),
            "ScopedNoKeychainUi must preserve outer disabled UI state"
        );

        // 2. Capture path reads `agy`'s `apple-tool:` item cleanly with 0 UI prompts
        let captured = os_driver::fetch_secret_for_capture(&svc, acct).unwrap();
        assert_eq!(captured.as_deref(), Some(wire_v1.as_str()));

        // 3. Overwrite via `store_secret` (silent purge + `/usr/bin/security -i ... -A`)
        let wire_v2 = wrap_go_keyring_wire(
            r#"{"token":{"access_token":"ya29.v2","refresh_token":"1//0g_macos_v2","token_type":"Bearer"},"unified":true}"#,
            true,
        );
        os_driver::store_secret(&svc, acct, &wire_v2).unwrap();

        // Passive `fetch_secret` stays 100% error-free and UI-free (`None` if XARA isolates
        // unsigned binary from `apple-tool:`, or `Some(wire_v2)` when direct decrypt is permitted)
        if let Some(direct_v2) = os_driver::fetch_secret(&svc, acct).unwrap() {
            assert_eq!(direct_v2, wire_v2);
        }

        // Preflight + bounded `/usr/bin/security find-generic-password` (same `apple-tool:` path
        // used by `agy --hub` / `go-keyring`) reads `wire_v2` cleanly with 0 prompts!
        assert_eq!(
            os_driver::fetch_secret_for_capture(&svc, acct)
                .unwrap()
                .as_deref(),
            Some(wire_v2.as_str())
        );

        // 4. Second switch (`wire_v2 -> wire_v3`) overwrites cleanly with 0 prompts or `-25299` collisions
        let wire_v3 = wrap_go_keyring_wire(
            r#"{"token":{"access_token":"ya29.v3","refresh_token":"1//0g_macos_v3","token_type":"Bearer"},"unified":true}"#,
            true,
        );
        os_driver::store_secret(&svc, acct, &wire_v3).unwrap();
        if let Some(direct_v3) = os_driver::fetch_secret(&svc, acct).unwrap() {
            assert_eq!(direct_v3, wire_v3);
        }
        assert_eq!(
            os_driver::fetch_secret_for_capture(&svc, acct)
                .unwrap()
                .as_deref(),
            Some(wire_v3.as_str())
        );
        assert_eq!(SecKeychain::user_interaction_allowed().ok(), Some(false));
    }
}
