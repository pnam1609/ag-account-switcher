use crate::domain::{sanitize_google_action_url, AccountProfile, ActiveClientsStatus, QuotaGroup};
use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize, Deserialize)]
pub struct ResponseEnvelope<T: Serialize> {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<T>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<ErrorPayload>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ErrorPayload {
    pub code: String,
    pub message: String,
}

impl<T: Serialize> ResponseEnvelope<T> {
    pub fn ok(data: T) -> Self {
        Self {
            ok: true,
            data: Some(data),
            error: None,
        }
    }

    pub fn err(code: impl Into<String>, message: impl Into<String>) -> ResponseEnvelope<()> {
        let raw_message = message.into();
        ResponseEnvelope {
            ok: false,
            data: None,
            error: Some(ErrorPayload {
                code: code.into(),
                message: crate::utils::redact::redact_secrets(&raw_message),
            }),
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct PingResponse {
    pub version: String,
    pub os: String,
    pub arch: String,
    pub vault_dir: String,
    pub account_count: usize,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct QuotaView {
    pub claude_pct: Option<i32>,
    pub gemini_pct: Option<i32>,
    pub subscription_tier: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subscription_tier_id: Option<String>,
    pub last_updated: i64,
    pub is_forbidden: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub forbidden_reason: Option<String>,
    pub groups: Vec<QuotaGroup>,
}

/// Redacted account DTO sent to VS Code extension (never exposes raw OAuth tokens).
#[derive(Debug, Serialize, Deserialize)]
pub struct AccountView {
    pub id: String,
    pub email: String,
    pub name: Option<String>,
    pub channels: Vec<String>,
    pub has_device_profile: bool,
    pub disabled: bool,
    pub banned: bool,
    pub validation_blocked: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub validation_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub appeal_url: Option<String>,
    pub active_on: Vec<String>,
    pub quota: Option<QuotaView>,
    pub last_used: i64,
}

impl AccountView {
    pub fn from_account(account: &AccountProfile, active: &ActiveClientsStatus) -> Self {
        let mut active_on = Vec::new();
        if active.ide.active_account_id.as_deref() == Some(account.id.as_str())
            || active
                .ide
                .active_email
                .as_deref()
                .is_some_and(|e| e.eq_ignore_ascii_case(&account.email))
        {
            active_on.push("ide".to_string());
        }
        if active.classic.active_account_id.as_deref() == Some(account.id.as_str())
            || active
                .classic
                .active_email
                .as_deref()
                .is_some_and(|e| e.eq_ignore_ascii_case(&account.email))
        {
            active_on.push("classic".to_string());
        }
        if active.agy.active_account_id.as_deref() == Some(account.id.as_str())
            || active
                .agy
                .active_email
                .as_deref()
                .is_some_and(|e| e.eq_ignore_ascii_case(&account.email))
        {
            active_on.push("agy".to_string());
        }

        let quota = account.quota.as_ref().map(|q| {
            let (claude_pct, gemini_pct) = q.summary_percentages();
            QuotaView {
                claude_pct,
                gemini_pct,
                subscription_tier: q.subscription_tier.clone(),
                subscription_tier_id: q.subscription_tier_id.clone(),
                last_updated: q.last_updated,
                is_forbidden: q.is_forbidden,
                forbidden_reason: if q.is_forbidden {
                    q.forbidden_reason
                        .as_deref()
                        .map(crate::utils::redact::redact_secrets)
                } else {
                    None
                },
                groups: q.groups.clone(),
            }
        });

        Self {
            id: account.id.clone(),
            email: account.email.clone(),
            name: account.display_name.clone(),
            channels: account.track_labels(),
            has_device_profile: account.telemetry.is_some(),
            disabled: account.disabled,
            banned: account.banned,
            validation_blocked: account.validation_blocked,
            validation_url: if account.validation_blocked {
                account
                    .validation_url
                    .as_deref()
                    .and_then(sanitize_google_action_url)
            } else {
                None
            },
            appeal_url: if account.banned {
                account
                    .appeal_url
                    .as_deref()
                    .and_then(sanitize_google_action_url)
            } else {
                None
            },
            active_on,
            quota,
            last_used: account.last_used,
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ListResponse {
    pub accounts: Vec<AccountView>,
    pub clients: ActiveClientsStatus,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunningCascadeInfo {
    pub cascade_id: String,
    pub summary: String,
    pub status: String,
    pub hub_pid: u32,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct HubInfo {
    pub pid: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ppid: Option<u32>,
    pub port: u16,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub https_port: Option<u16>,
    pub protocol: String,
    pub csrf_token: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ls_version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workspace_dir: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_email: Option<String>,
    pub running_cascades: usize,
}

impl std::fmt::Debug for HubInfo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HubInfo")
            .field("pid", &self.pid)
            .field("ppid", &self.ppid)
            .field("port", &self.port)
            .field("https_port", &self.https_port)
            .field("protocol", &self.protocol)
            .field(
                "csrf_token",
                &if self.csrf_token.is_empty() {
                    "<empty>"
                } else {
                    "[REDACTED]"
                },
            )
            .field("ls_version", &self.ls_version)
            .field("workspace_dir", &self.workspace_dir)
            .field("active_email", &self.active_email)
            .field("running_cascades", &self.running_cascades)
            .finish()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HubStatusResponse {
    pub hubs: Vec<HubInfo>,
    pub running_cascades: Vec<RunningCascadeInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub primary_user_status: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FallbackRecommendation {
    pub should_switch: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_pct: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub candidate_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub candidate_email: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub candidate_pct: Option<i32>,
    pub reason: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ClientSwitchOutcome {
    pub target: String,
    pub mode: String, // "hot_switch_in_place" | "hub_reconnected" | "hot_switch" | "restarted" | "credentials_only" | "skipped" | "synced"
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConversationCatalogItem {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub mtime_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConversationCatalogResponse {
    pub items: Vec<ConversationCatalogItem>,
}

/// Redacted response returned after copying an account refresh token directly to the OS clipboard.
/// Never emits the raw secret over stdout or JSON IPC.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CopyTokenResponse {
    pub account_id: String,
    pub email: String,
    pub copied: bool,
    pub channel: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct SwitchResponse {
    pub account_id: String,
    pub email: String,
    #[serde(default)]
    pub initiator_reconnect_required: bool,
    pub outcomes: Vec<ClientSwitchOutcome>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn response_envelope_err_redacts_secrets() {
        let env = ResponseEnvelope::<()>::err(
            "OAUTH_FAILED",
            "Failed with ya29.secret_tok and 1//0g_refresh and client_secret=GOCSPX-xyz",
        );
        assert!(!env.ok);
        let msg = env.error.unwrap().message;
        assert!(!msg.contains("ya29."));
        assert!(!msg.contains("1//"));
        assert!(!msg.contains("GOCSPX-"));
        assert!(msg.contains("[REDACTED]"));
    }

    #[test]
    fn hub_info_debug_redacts_csrf_token_while_preserving_serde() {
        let info = HubInfo {
            pid: 4242,
            ppid: Some(1000),
            port: 51234,
            https_port: None,
            protocol: "http".to_string(),
            csrf_token: "super_secret_csrf_token_987654".to_string(),
            ls_version: Some("2.42.0".to_string()),
            workspace_dir: Some("/work".to_string()),
            active_email: Some("dev@example.com".to_string()),
            running_cascades: 1,
        };

        let dbg = format!("{:?}", info);
        assert!(!dbg.contains("super_secret_csrf_token_987654"));
        assert!(dbg.contains("[REDACTED]"));

        // Serde wire representation must remain 100% intact for IPC consumers
        let json = serde_json::to_string(&info).unwrap();
        let roundtrip: HubInfo = serde_json::from_str(&json).unwrap();
        assert_eq!(roundtrip.csrf_token, "super_secret_csrf_token_987654");
        assert_eq!(roundtrip.pid, 4242);
    }
}
