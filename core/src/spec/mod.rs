//! Factual external interoperability constants for Google Antigravity clients.

pub const GOOGLE_AUTH_ENDPOINT: &str = "https://accounts.google.com/o/oauth2/v2/auth";
pub const GOOGLE_TOKEN_ENDPOINT: &str = "https://oauth2.googleapis.com/token";
pub const GOOGLE_USERINFO_ENDPOINT: &str = "https://www.googleapis.com/oauth2/v2/userinfo";

pub const CLOUDCODE_LOAD_ENDPOINTS: [&str; 3] = [
    "https://daily-cloudcode-pa.googleapis.com/v1internal:loadCodeAssist",
    "https://daily-cloudcode-pa.sandbox.googleapis.com/v1internal:loadCodeAssist",
    "https://cloudcode-pa.googleapis.com/v1internal:loadCodeAssist",
];

pub const CLOUDCODE_QUOTA_SUMMARY_ENDPOINTS: [&str; 2] = [
    "https://daily-cloudcode-pa.googleapis.com/v1internal:retrieveUserQuotaSummary",
    "https://daily-cloudcode-pa.sandbox.googleapis.com/v1internal:retrieveUserQuotaSummary",
];

pub const CLOUDCODE_MODELS_ENDPOINTS: [&str; 2] = [
    "https://daily-cloudcode-pa.googleapis.com/v1internal:fetchAvailableModels",
    "https://daily-cloudcode-pa.sandbox.googleapis.com/v1internal:fetchAvailableModels",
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

pub fn build_hub_user_agent() -> String {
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
        HUB_RELEASE_VERSION, platform, cpu, HUB_RELEASE_CHANGELIST
    )
}
