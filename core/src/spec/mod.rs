//! Factual external interoperability constants for Google Antigravity clients.

pub const GOOGLE_AUTH_ENDPOINT: &str = "https://accounts.google.com/o/oauth2/v2/auth";
pub const GOOGLE_TOKEN_ENDPOINT: &str = "https://oauth2.googleapis.com/token";
pub const GOOGLE_USERINFO_ENDPOINT: &str = "https://www.googleapis.com/oauth2/v2/userinfo";

pub const CLOUDCODE_LOAD_ENDPOINTS: [&str; 3] = [
    "https://daily-cloudcode-pa.googleapis.com/v1internal:loadCodeAssist",
    "https://daily-cloudcode-pa.sandbox.googleapis.com/v1internal:loadCodeAssist",
    "https://cloudcode-pa.googleapis.com/v1internal:loadCodeAssist",
];

pub const CLOUDCODE_QUOTA_SUMMARY_ENDPOINTS: [&str; 3] = [
    "https://daily-cloudcode-pa.googleapis.com/v1internal:retrieveUserQuotaSummary",
    "https://daily-cloudcode-pa.sandbox.googleapis.com/v1internal:retrieveUserQuotaSummary",
    "https://cloudcode-pa.googleapis.com/v1internal:retrieveUserQuotaSummary",
];

pub const CLOUDCODE_MODELS_ENDPOINTS: [&str; 3] = [
    "https://daily-cloudcode-pa.googleapis.com/v1internal:fetchAvailableModels",
    "https://daily-cloudcode-pa.sandbox.googleapis.com/v1internal:fetchAvailableModels",
    "https://cloudcode-pa.googleapis.com/v1internal:fetchAvailableModels",
];

pub const CONSUMER_DEFAULT_PROJECT: &str = "aicode-consumers";
pub const CONSUMER_TRACK_HEADER: &str = "X-Aicode-Account-Track";
pub const CONSUMER_TRACK_VALUE: &str = "consumer";

/// Public Google OAuth client credentials shipped inside official Antigravity distributions.
/// Can be overridden via `AG_SWITCHER_OAUTH_CLIENT_ID` / `AG_SWITCHER_GCP_OAUTH_CLIENT_ID`.
pub const PUBLIC_STANDARD_CLIENT_ID: &str =
    "1071006060591-tmhssin2h21lcre235vtolojh4g403ep.apps.googleusercontent.com";
pub const PUBLIC_STANDARD_CLIENT_SECRET: &str = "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";

pub const PUBLIC_UNIFIED_GCP_CLIENT_ID: &str =
    "884354919052-36trc1jjb3tguiac32ov6cod268c5blh.apps.googleusercontent.com";
pub const PUBLIC_UNIFIED_GCP_CLIENT_SECRET: &str = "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";

pub const CONSUMER_OAUTH_SCOPES: &[&str] = &[
    "https://www.googleapis.com/auth/cloud-platform",
    "https://www.googleapis.com/auth/userinfo.email",
    "https://www.googleapis.com/auth/userinfo.profile",
    "https://www.googleapis.com/auth/cclog",
    "https://www.googleapis.com/auth/experimentsandconfigs",
    "https://www.googleapis.com/auth/aicode",
    "openid",
];

pub const ENTERPRISE_FLEXIBLE_SCOPES: &[&str] = &[
    "https://www.googleapis.com/auth/cloud-platform",
    "https://www.googleapis.com/auth/flexible-api",
    "https://www.googleapis.com/auth/userinfo.email",
    "https://www.googleapis.com/auth/userinfo.profile",
    "openid",
];

pub const KEYRING_SERVICE_GEMINI: &str = "gemini";
pub const KEYRING_USER_STANDARD: &str = "antigravity";
pub const KEYRING_USER_UNIFIED: &str = "antigravity-unified";
pub const GO_KEYRING_B64_PREFIX: &str = "go-keyring-base64:";

pub const VSCDB_KEY_AUTH_STATUS: &str = "antigravityAuthStatus";
pub const VSCDB_KEY_UNIFIED_OAUTH: &str = "antigravityUnifiedStateSync.oauthToken";
pub const VSCDB_KEY_ONBOARDING_DONE: &str = "antigravityOnboarding";
pub const VSCDB_KEY_JETSKI_INIT_STATE: &str = "jetskiStateSync.agentManagerInitState";
pub const VSCDB_KEY_GOOGLE_EXTENSION: &str = "google.google-antigravity";
pub const VSCDB_BUCKET_AG_STORAGE: &str = "antigravity-storage";
pub const PROTO_SENTINEL_OAUTH_KEY: &str = "oauthTokenInfoSentinelKey";

pub const HUB_RELEASE_VERSION: &str = "2.42.0";
pub const HUB_RELEASE_CHANGELIST: &str = "1047352452";
pub const OAUTH_EXPIRY_SAFETY_MARGIN_SECS: i64 = 900;

/// Returns `true` when an email address belongs to a well-known personal consumer provider
/// that must never be flagged with Enterprise GCP Terms of Service (`is_gcp_tos = true`).
pub fn is_personal_consumer_email(email: &str) -> bool {
    let lower = email.trim().to_ascii_lowercase();
    [
        "@gmail.com",
        "@googlemail.com",
        "@outlook.com",
        "@hotmail.com",
        "@live.com",
        "@icloud.com",
        "@yahoo.com",
    ]
    .iter()
    .any(|suffix| lower.ends_with(suffix))
}

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::SystemTime;

static DETECTED_HUB_VERSION: OnceLock<String> = OnceLock::new();

/// Validates and normalizes a clean numeric semver-like release string (e.g. `2.44.1`)
/// safe for embedding inside an HTTP `User-Agent` header.
pub fn parse_clean_semver_token(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_start_matches('v').trim_start_matches('V');
    let core = trimmed
        .split(|c: char| c == '-' || c == '+' || c.is_ascii_whitespace())
        .next()?
        .trim();
    if core.is_empty() || core.len() > 32 {
        return None;
    }
    let parts: Vec<&str> = core.split('.').collect();
    if parts.len() < 2 || parts.len() > 4 {
        return None;
    }
    if !parts
        .iter()
        .all(|p| !p.is_empty() && p.len() <= 6 && p.bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    Some(core.to_string())
}

fn read_json_version_field(path: &Path) -> Option<String> {
    let raw = fs::read_to_string(path).ok()?;
    let doc: serde_json::Value = serde_json::from_str(&raw).ok()?;
    for key in ["lsVersion", "ls_version", "version"] {
        if let Some(val) = doc.get(key).and_then(serde_json::Value::as_str) {
            if let Some(clean) = parse_clean_semver_token(val) {
                return Some(clean);
            }
        }
    }
    None
}

/// Inspects local Antigravity daemon manifests (`hub_*.json`, `cli-server.json`) and installed
/// `google.google-antigravity-*` extension `package.json` files to discover the active release version.
pub fn detect_hub_version_from_dirs(
    gemini_dir: Option<&Path>,
    extension_roots: &[PathBuf],
) -> Option<String> {
    if let Some(gem) = gemini_dir {
        let daemon_dir = gem.join("antigravity").join("daemon");
        if let Ok(entries) = fs::read_dir(&daemon_dir) {
            let mut candidates: Vec<(SystemTime, PathBuf)> = entries
                .flatten()
                .filter_map(|e| {
                    let name = e.file_name();
                    let name_str = name.to_string_lossy();
                    if name_str.starts_with("hub_") && name_str.ends_with(".json") {
                        let mtime = e
                            .metadata()
                            .ok()
                            .and_then(|m| m.modified().ok())
                            .unwrap_or(SystemTime::UNIX_EPOCH);
                        Some((mtime, e.path()))
                    } else {
                        None
                    }
                })
                .collect();
            candidates.sort_by_key(|a| std::cmp::Reverse(a.0));
            for (_, path) in candidates {
                if let Some(ver) = read_json_version_field(&path) {
                    return Some(ver);
                }
            }
        }

        let cli_manifest = gem
            .join("antigravity-cli")
            .join("daemon")
            .join("cli-server.json");
        if let Some(ver) = read_json_version_field(&cli_manifest) {
            return Some(ver);
        }
    }

    let mut best_ext_ver: Option<String> = None;
    for root in extension_roots {
        let Ok(entries) = fs::read_dir(root) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name_lower = name.to_string_lossy().to_ascii_lowercase();
            if !name_lower.starts_with("google.google-antigravity-") {
                continue;
            }
            let pkg_path = entry.path().join("package.json");
            if let Some(ver) = read_json_version_field(&pkg_path) {
                let is_newer = best_ext_ver.as_deref().map_or(true, |cur| {
                    crate::targets::runtime_probe::compare_version_tuples(&ver, cur)
                        == std::cmp::Ordering::Greater
                });
                if is_newer {
                    best_ext_ver = Some(ver);
                }
            }
        }
    }
    best_ext_ver
}

fn detect_installed_hub_version() -> String {
    let gemini_dir = std::env::var("AG_SWITCHER_GEMINI_DIR")
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| crate::sandbox::resolve_home_dir().map(|h| h.join(".gemini")));

    let mut ext_roots = Vec::new();
    if !crate::sandbox::is_sandboxed() {
        if let Some(home) = crate::sandbox::resolve_home_dir() {
            for rel in [
                ".vscode/extensions",
                ".vscode-insiders/extensions",
                ".antigravity/extensions",
                ".cursor/extensions",
            ] {
                ext_roots.push(home.join(rel));
            }
        }
    }

    if let Some(ver) = detect_hub_version_from_dirs(gemini_dir.as_deref(), &ext_roots) {
        return ver;
    }

    if !crate::sandbox::is_sandboxed() {
        for role in [
            crate::targets::runtime_probe::DetectedBinaryRole::DesktopApp,
            crate::targets::runtime_probe::DetectedBinaryRole::AntigravityIde,
        ] {
            if let Some(ver) = crate::targets::runtime_probe::query_client_semver(role, None)
                .and_then(|raw| parse_clean_semver_token(&raw))
            {
                return ver;
            }
        }
    }

    HUB_RELEASE_VERSION.to_string()
}

pub fn build_hub_user_agent_for_version(version: &str) -> String {
    let safe_version =
        parse_clean_semver_token(version).unwrap_or_else(|| HUB_RELEASE_VERSION.to_string());
    let platform = match std::env::consts::OS {
        "macos" => "darwin",
        other => other,
    };
    let cpu = match std::env::consts::ARCH {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        other => other,
    };
    format!(
        "antigravity/hub/{} (aidev_client; os_type={}; arch={}; cl={})",
        safe_version, platform, cpu, HUB_RELEASE_CHANGELIST
    )
}

pub fn build_hub_user_agent() -> String {
    let version = DETECTED_HUB_VERSION.get_or_init(detect_installed_hub_version);
    build_hub_user_agent_for_version(version)
}

/// Async-safe User-Agent builder that fast-paths once cached and offloads cold
/// directory scans / Win32 version FFI onto `tokio::task::spawn_blocking` so
/// Tokio worker threads are never blocked.
pub async fn build_hub_user_agent_async() -> String {
    if let Some(version) = DETECTED_HUB_VERSION.get() {
        return build_hub_user_agent_for_version(version);
    }
    let version = tokio::task::spawn_blocking(|| {
        DETECTED_HUB_VERSION
            .get_or_init(detect_installed_hub_version)
            .clone()
    })
    .await
    .unwrap_or_else(|_| HUB_RELEASE_VERSION.to_string());
    build_hub_user_agent_for_version(&version)
}
