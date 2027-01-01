//! Hermetic E2E Sandbox & Loopback Endpoint Isolation (`AG_SWITCHER_SANDBOX_ROOT`).
//!
//! When `AG_SWITCHER_SANDBOX_ROOT` is unset (100% of end-user production runs), every resolver
//! delegates transparently to native OS directories, OS Keyring, process probes, and Google HTTPS
//! endpoints with zero overhead.
//!
//! When `AG_SWITCHER_SANDBOX_ROOT=<dir>` is set (local or CI automated E2E testing), all mutable
//! host boundaries (`vault/`, `home/.gemini/*`, `appdata/.../state.vscdb`, file-backed keyring,
//! runtime process/WSL state, and optional `http://127.0.0.1:<port>` OAuth/CloudCode mock URLs)
//! are strictly confined inside `<dir>` so automated E2E suites never touch the developer's active
//! Antigravity / VS Code credentials or windows.

use crate::spec::{
    CLOUDCODE_LOAD_ENDPOINTS, CLOUDCODE_MODELS_ENDPOINTS, CLOUDCODE_QUOTA_SUMMARY_ENDPOINTS,
    GOOGLE_AUTH_ENDPOINT, GOOGLE_TOKEN_ENDPOINT, GOOGLE_USERINFO_ENDPOINT,
};
use crate::vault::write_atomic_private;
use serde::Deserialize;
use std::fs;
use std::path::PathBuf;
use url::Url;

#[derive(Debug, Clone, Default, Deserialize)]
pub struct SandboxRuntimeState {
    #[serde(default)]
    pub ide_running: bool,
    #[serde(default)]
    pub classic_running: bool,
    #[serde(default)]
    pub classic_ls_pids: Vec<u32>,
    #[serde(default)]
    pub agy_cli_active: bool,
    #[serde(default)]
    pub wsl_active_distro: Option<String>,
    #[serde(default)]
    pub wsl_unverifiable_reason: Option<String>,
}

pub fn sandbox_root() -> Option<PathBuf> {
    std::env::var("AG_SWITCHER_SANDBOX_ROOT")
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

pub fn is_sandboxed() -> bool {
    sandbox_root().is_some()
}

pub fn resolve_home_dir() -> Option<PathBuf> {
    if let Some(root) = sandbox_root() {
        return Some(root.join("home"));
    }
    dirs::home_dir()
}

pub fn resolve_roaming_config_base() -> Option<PathBuf> {
    sandbox_root().map(|root| root.join("appdata"))
}

pub fn use_sandbox_keyring() -> bool {
    if !is_sandboxed() {
        return false;
    }
    std::env::var("AG_SWITCHER_SANDBOX_USE_REAL_KEYRING")
        .ok()
        .as_deref()
        != Some("1")
}

fn sanitize_slot_segment(raw: &str) -> String {
    raw.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

fn sandbox_keyring_slot_path(service: &str, account: &str) -> Result<PathBuf, String> {
    let root = sandbox_root().ok_or_else(|| "Sandbox root is not active".to_string())?;
    let dir = root.join("keyring");
    fs::create_dir_all(&dir)
        .map_err(|e| format!("Failed creating sandbox keyring dir {:?}: {}", dir, e))?;
    let file_name = format!(
        "{}__{}.wire",
        sanitize_slot_segment(service),
        sanitize_slot_segment(account)
    );
    Ok(dir.join(file_name))
}

pub fn sandbox_get_secret(service: &str, account: &str) -> Result<Option<String>, String> {
    let slot = sandbox_keyring_slot_path(service, account)?;
    if !slot.is_file() {
        return Ok(None);
    }
    let text = fs::read_to_string(&slot)
        .map_err(|e| format!("Failed reading sandbox keyring {:?}: {}", slot, e))?;
    if text.trim().is_empty() {
        Ok(None)
    } else {
        Ok(Some(text))
    }
}

pub fn sandbox_put_secret(service: &str, account: &str, value: &str) -> Result<(), String> {
    let slot = sandbox_keyring_slot_path(service, account)?;
    write_atomic_private(&slot, value.as_bytes())
}

pub fn read_runtime_state() -> Option<SandboxRuntimeState> {
    let root = sandbox_root()?;
    let state_path = root.join("runtime-state.json");
    let state = fs::read_to_string(&state_path)
        .ok()
        .and_then(|raw| serde_json::from_str::<SandboxRuntimeState>(&raw).ok())
        .unwrap_or_default();
    Some(state)
}

/// Strictly validates `AG_SWITCHER_TEST_GOOGLE_BASE_URL` when `AG_SWITCHER_SANDBOX_ROOT` is set:
/// ONLY `http://127.0.0.1:<port>` or `http://localhost:<port>` is accepted so an environment
/// variable can never exfiltrate OAuth tokens to a remote host (`SEC-002`).
pub fn parse_loopback_base_url(raw: &str, sandbox_active: bool) -> Option<String> {
    if !sandbox_active {
        return None;
    }
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.contains('@') {
        return None;
    }
    let parsed = Url::parse(trimmed).ok()?;
    if parsed.scheme() != "http" {
        return None;
    }
    if !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
    {
        return None;
    }
    match parsed.host_str()? {
        "127.0.0.1" | "localhost" => Some(parsed.as_str().trim_end_matches('/').to_string()),
        _ => None,
    }
}

pub fn loopback_test_google_base_url() -> Option<String> {
    let raw = std::env::var("AG_SWITCHER_TEST_GOOGLE_BASE_URL").ok()?;
    parse_loopback_base_url(&raw, is_sandboxed())
}

pub fn google_auth_endpoint() -> String {
    match loopback_test_google_base_url() {
        Some(base) => format!("{}/o/oauth2/v2/auth", base),
        None => GOOGLE_AUTH_ENDPOINT.to_string(),
    }
}

pub fn google_token_endpoint() -> String {
    match loopback_test_google_base_url() {
        Some(base) => format!("{}/token", base),
        None => GOOGLE_TOKEN_ENDPOINT.to_string(),
    }
}

pub fn google_userinfo_endpoint() -> String {
    match loopback_test_google_base_url() {
        Some(base) => format!("{}/oauth2/v2/userinfo", base),
        None => GOOGLE_USERINFO_ENDPOINT.to_string(),
    }
}

pub fn cloudcode_load_endpoints() -> Vec<String> {
    match loopback_test_google_base_url() {
        Some(base) => vec![format!("{}/v1internal:loadCodeAssist", base)],
        None => CLOUDCODE_LOAD_ENDPOINTS
            .iter()
            .map(|&s| s.to_string())
            .collect(),
    }
}

pub fn cloudcode_quota_summary_endpoints() -> Vec<String> {
    match loopback_test_google_base_url() {
        Some(base) => vec![format!("{}/v1internal:retrieveUserQuotaSummary", base)],
        None => CLOUDCODE_QUOTA_SUMMARY_ENDPOINTS
            .iter()
            .map(|&s| s.to_string())
            .collect(),
    }
}

pub fn cloudcode_models_endpoints() -> Vec<String> {
    match loopback_test_google_base_url() {
        Some(base) => vec![format!("{}/v1internal:fetchAvailableModels", base)],
        None => CLOUDCODE_MODELS_ENDPOINTS
            .iter()
            .map(|&s| s.to_string())
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loopback_url_validator_rejects_remote_hosts_and_requires_active_sandbox() {
        assert_eq!(
            parse_loopback_base_url("http://127.0.0.1:43123/", false),
            None,
            "Must reject override when sandbox is inactive"
        );
        assert_eq!(
            parse_loopback_base_url("http://127.0.0.1:43123/", true),
            Some("http://127.0.0.1:43123".to_string())
        );
        assert_eq!(
            parse_loopback_base_url("http://localhost:8080", true),
            Some("http://localhost:8080".to_string())
        );
        assert_eq!(
            parse_loopback_base_url("https://evil.example.com", true),
            None,
            "Must reject non-loopback domains"
        );
        assert_eq!(
            parse_loopback_base_url("http://192.168.1.50:8080", true),
            None,
            "Must reject LAN IPs"
        );
        for hostile in [
            "http://user:pass@127.0.0.1:8080",
            "http://user@localhost:8080",
            "http://@127.0.0.1:8080",
            "http://127.0.0.1:8080?x=1",
            "http://localhost:8080?",
            "http://127.0.0.1:8080#frag",
            "http://localhost:8080#",
        ] {
            assert_eq!(
                parse_loopback_base_url(hostile, true),
                None,
                "Must reject userinfo/query/fragment URL: {}",
                hostile
            );
        }
    }
}
