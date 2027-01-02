use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use uuid::Uuid;

/// Supported Antigravity OAuth authorization tracks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GrantTrack {
    Standard,
    Unified,
    #[serde(rename = "gcp")]
    EnterpriseGcp,
}

impl GrantTrack {
    pub fn as_label(self) -> &'static str {
        match self {
            Self::Standard => "standard",
            Self::Unified => "unified",
            Self::EnterpriseGcp => "gcp",
        }
    }

    pub fn parse_flexible(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            ""
            | "standard"
            | "personal"
            | "antigravity"
            | "antigravity_personal"
            | "antigravity_enterprise" => Ok(Self::Standard),
            "unified" | "antigravity_unified" | "2.40" => Ok(Self::Unified),
            "gcp" | "enterprise" | "vertex" | "antigravity_gcp" => Ok(Self::EnterpriseGcp),
            other => Err(format!(
                "Unsupported OAuth channel '{}'. Valid values: standard | unified | gcp",
                other
            )),
        }
    }

    pub fn is_enterprise_gcp(self) -> bool {
        matches!(self, Self::EnterpriseGcp)
    }
}

/// Single OAuth2 grant bound to a specific `GrantTrack`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OAuthGrant {
    pub access_token: String,
    pub refresh_token: String,
    pub expires_in: i64,
    pub expires_at: i64,
    #[serde(default = "default_bearer_kind")]
    pub token_type: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id_token: Option<String>,
}

impl std::fmt::Debug for OAuthGrant {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OAuthGrant")
            .field(
                "access_token",
                &if self.access_token.is_empty() {
                    "<empty>"
                } else {
                    "[REDACTED]"
                },
            )
            .field(
                "refresh_token",
                &if self.refresh_token.is_empty() {
                    "<empty>"
                } else {
                    "[REDACTED]"
                },
            )
            .field("expires_in", &self.expires_in)
            .field("expires_at", &self.expires_at)
            .field("token_type", &self.token_type)
            .field("id_token", &self.id_token.as_ref().map(|_| "[REDACTED]"))
            .finish()
    }
}

fn default_bearer_kind() -> String {
    "Bearer".to_string()
}

/// Per-account synthetic telemetry identifiers written to Desktop/IDE `storage.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TelemetryIds {
    pub machine_id: String,
    pub mac_machine_id: String,
    pub dev_device_id: String,
    pub sqm_id: String,
}

impl TelemetryIds {
    pub fn generate_random() -> Self {
        let seed_a = Uuid::new_v4();
        let seed_b = Uuid::new_v4();
        let digest_a = Sha256::digest(seed_a.as_bytes());
        let digest_b = Sha256::digest(seed_b.as_bytes());

        Self {
            machine_id: hex_lower(&digest_a),
            mac_machine_id: hex_lower(&digest_b),
            dev_device_id: Uuid::new_v4().to_string(),
            sqm_id: format!("{{{}}}", Uuid::new_v4().to_string().to_ascii_uppercase()),
        }
    }
}

fn hex_lower(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{:02x}", b);
    }
    out
}

/// Short non-reversible 16-hex-character SHA-256 digest of a refresh token for matching & tombstones.
pub fn token_digest_hex(refresh_token: &str) -> String {
    let trimmed = refresh_token.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let full = Sha256::digest(trimmed.as_bytes());
    hex_lower(&full[..8])
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QuotaBucket {
    pub bucket_id: String,
    pub window: String,
    pub remaining_fraction: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reset_time: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QuotaGroup {
    pub display_name: String,
    #[serde(default)]
    pub buckets: Vec<QuotaBucket>,
}

pub(crate) fn contains_standalone_token(lower: &str, token: &str) -> bool {
    let bytes = lower.as_bytes();
    let tok_len = token.len();
    let mut start = 0;
    while let Some(rel) = lower[start..].find(token) {
        let idx = start + rel;
        let end = idx + tok_len;
        let left_ok = idx == 0 || !bytes[idx - 1].is_ascii_alphanumeric();
        let right_ok = end == bytes.len() || !bytes[end].is_ascii_alphanumeric();
        if left_ok && right_ok {
            return true;
        }
        start = idx + 1;
    }
    false
}

/// Returns `true` when a model or quota group signature belongs to the Claude / 3P / GPT pool.
pub fn is_claude_pool_signature(sig: &str) -> bool {
    let lower = sig.to_ascii_lowercase();
    lower.contains("claude")
        || lower.contains("anthropic")
        || contains_standalone_token(&lower, "3p")
        || lower.contains("third")
        || lower.contains("sonnet")
        || lower.contains("opus")
        || lower.contains("haiku")
        || lower.contains("gpt")
}

/// Returns `true` when a model or quota group signature belongs to the Gemini / Elemental pool
/// (`gemini`, `orchestrator`, `neon`, `carbon`, `helium`, `hydrogen`, `argon`).
pub fn is_gemini_pool_signature(sig: &str) -> bool {
    let lower = sig.to_ascii_lowercase();
    if is_claude_pool_signature(&lower) {
        return false;
    }
    lower.contains("gemini")
        || lower.contains("orchestrator")
        || lower.contains("neon")
        || lower.contains("carbon")
        || lower.contains("helium")
        || lower.contains("hydrogen")
        || lower.contains("argon")
}

impl QuotaGroup {
    pub fn belongs_to_claude_pool(&self) -> bool {
        is_claude_pool_signature(&self.display_name)
            || self.buckets.iter().any(|b| {
                is_claude_pool_signature(&b.bucket_id)
                    || b.display_name
                        .as_deref()
                        .is_some_and(is_claude_pool_signature)
            })
    }

    pub fn belongs_to_gemini_pool(&self) -> bool {
        if self.belongs_to_claude_pool() {
            return false;
        }
        is_gemini_pool_signature(&self.display_name)
            || self.buckets.iter().any(|b| {
                is_gemini_pool_signature(&b.bucket_id)
                    || b.display_name
                        .as_deref()
                        .is_some_and(is_gemini_pool_signature)
            })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelQuotaEntry {
    pub model_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    pub remaining_pct: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reset_time: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QuotaSnapshot {
    #[serde(default)]
    pub groups: Vec<QuotaGroup>,
    #[serde(default)]
    pub models: Vec<ModelQuotaEntry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subscription_tier: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subscription_tier_id: Option<String>,
    pub last_updated: i64,
    #[serde(default)]
    pub is_forbidden: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub forbidden_reason: Option<String>,
}

impl QuotaSnapshot {
    /// Compute `(claude_5h_pct, gemini_5h_pct)` across grouped buckets with per-model fallback.
    pub fn summary_percentages(&self) -> (Option<i32>, Option<i32>) {
        let mut claude_pct: Option<i32> = None;
        let mut gemini_pct: Option<i32> = None;

        for group in &self.groups {
            let is_claude = group.belongs_to_claude_pool();
            let mut pool_min: Option<i32> = None;
            for b in &group.buckets {
                let win_tag = format!("{} {}", b.window, b.bucket_id).to_ascii_lowercase();
                if win_tag.contains("week") || win_tag.contains("7d") {
                    continue;
                }
                let pct = fraction_to_pct(b.remaining_fraction);
                pool_min = Some(pool_min.map_or(pct, |cur| cur.min(pct)));
            }
            if pool_min.is_none() {
                for b in &group.buckets {
                    let pct = fraction_to_pct(b.remaining_fraction);
                    pool_min = Some(pool_min.map_or(pct, |cur| cur.min(pct)));
                }
            }
            if let Some(p) = pool_min {
                if is_claude {
                    claude_pct = Some(claude_pct.map_or(p, |cur| cur.min(p)));
                } else {
                    gemini_pct = Some(gemini_pct.map_or(p, |cur| cur.min(p)));
                }
            }
        }

        if claude_pct.is_none() || gemini_pct.is_none() {
            let mut model_claude_min: Option<i32> = None;
            let mut model_gemini_min: Option<i32> = None;

            for m in &self.models {
                let sig = format!(
                    "{} {}",
                    m.model_id,
                    m.display_name.as_deref().unwrap_or_default()
                )
                .to_ascii_lowercase();
                let pct = m.remaining_pct.clamp(0, 100);
                if is_claude_pool_signature(&sig) {
                    model_claude_min = Some(model_claude_min.map_or(pct, |cur| cur.min(pct)));
                } else if is_gemini_pool_signature(&sig) {
                    model_gemini_min = Some(model_gemini_min.map_or(pct, |cur| cur.min(pct)));
                }
            }

            if claude_pct.is_none() {
                claude_pct = model_claude_min;
            }
            if gemini_pct.is_none() {
                gemini_pct = model_gemini_min;
            }
        }

        (claude_pct, gemini_pct)
    }
}

pub fn fraction_to_pct(fraction: f64) -> i32 {
    ((fraction * 100.0) + 1e-6).floor().clamp(0.0, 100.0) as i32
}

/// Clean-room Vault v2 account profile record.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AccountProfile {
    pub id: String,
    pub email: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tier_checked_at: Option<i64>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub tier_id_checked: bool,
    pub preferred_track: GrantTrack,
    pub grants: BTreeMap<GrantTrack, OAuthGrant>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub telemetry: Option<TelemetryIds>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quota: Option<QuotaSnapshot>,
    #[serde(default)]
    pub disabled: bool,
    #[serde(default)]
    pub banned: bool,
    #[serde(default)]
    pub validation_blocked: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub validation_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub appeal_url: Option<String>,
    pub created_at: i64,
    pub last_used: i64,
}

const MAX_ACTION_URL_LEN: usize = 4096;

/// Validate and normalize a Google account verification or appeal URL.
/// Enforces `https://`, zero userinfo/custom ports/control characters, and a `google.com` host.
pub fn sanitize_google_action_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.len() > MAX_ACTION_URL_LEN
        || trimmed
            .bytes()
            .any(|b| b.is_ascii_control() || b.is_ascii_whitespace())
    {
        return None;
    }

    let parsed = url::Url::parse(trimmed).ok()?;
    if parsed.scheme() != "https" {
        return None;
    }
    if !parsed.username().is_empty() || parsed.password().is_some() || parsed.port().is_some() {
        return None;
    }

    let domain = match parsed.host()? {
        url::Host::Domain(host) => host.to_ascii_lowercase(),
        _ => return None,
    };
    if domain.is_empty() || domain.starts_with('.') || domain.contains("..") {
        return None;
    }
    if domain != "google.com" && !domain.ends_with(".google.com") {
        return None;
    }

    Some(parsed.to_string())
}

impl AccountProfile {
    pub fn grant(&self, track: GrantTrack) -> Option<&OAuthGrant> {
        self.grants
            .get(&track)
            .filter(|g| !g.refresh_token.trim().is_empty())
    }

    pub fn grant_mut(&mut self, track: GrantTrack) -> Option<&mut OAuthGrant> {
        self.grants.get_mut(&track)
    }

    pub fn unified_grant(&self) -> Option<&OAuthGrant> {
        self.grant(GrantTrack::Unified)
    }

    /// Returns the Standard or Enterprise GCP grant suitable for `gemini:antigravity` & `oauth_creds.json`.
    pub fn standard_slot_grant(&self) -> Option<(GrantTrack, &OAuthGrant)> {
        if self.preferred_track == GrantTrack::EnterpriseGcp {
            if let Some(g) = self.grant(GrantTrack::EnterpriseGcp) {
                return Some((GrantTrack::EnterpriseGcp, g));
            }
        }
        if let Some(g) = self.grant(GrantTrack::Standard) {
            return Some((GrantTrack::Standard, g));
        }
        if let Some(g) = self.grant(GrantTrack::EnterpriseGcp) {
            return Some((GrantTrack::EnterpriseGcp, g));
        }
        None
    }

    /// Returns the primary active `(GrantTrack, &OAuthGrant)` for quota queries or clipboard export.
    pub fn primary_grant(&self) -> Option<(GrantTrack, &OAuthGrant)> {
        if let Some(g) = self.grant(self.preferred_track) {
            return Some((self.preferred_track, g));
        }
        for candidate in [
            GrantTrack::Unified,
            GrantTrack::Standard,
            GrantTrack::EnterpriseGcp,
        ] {
            if let Some(g) = self.grant(candidate) {
                return Some((candidate, g));
            }
        }
        None
    }

    pub fn uses_gcp_tos(&self) -> bool {
        if crate::spec::is_personal_consumer_email(&self.email) {
            return false;
        }
        self.preferred_track == GrantTrack::EnterpriseGcp
            || (self.grant(GrantTrack::EnterpriseGcp).is_some()
                && self.grant(GrantTrack::Standard).is_none()
                && self.grant(GrantTrack::Unified).is_none())
    }

    pub fn track_labels(&self) -> Vec<String> {
        let mut labels = Vec::new();
        for track in [
            GrantTrack::Standard,
            GrantTrack::Unified,
            GrantTrack::EnterpriseGcp,
        ] {
            if self.grant(track).is_some() {
                labels.push(track.as_label().to_string());
            }
        }
        labels
    }

    pub fn all_token_digests(&self) -> Vec<String> {
        let mut out = Vec::new();
        for g in self.grants.values() {
            let d = token_digest_hex(&g.refresh_token);
            if !d.is_empty() && !out.contains(&d) {
                out.push(d);
            }
        }
        out
    }

    pub fn owns_refresh_token(&self, candidate_rt: &str) -> bool {
        let trimmed = candidate_rt.trim();
        if trimmed.is_empty() {
            return false;
        }
        self.grants
            .values()
            .any(|g| g.refresh_token.trim() == trimmed)
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ClientRuntimeStatus {
    pub running: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_account_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_email: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub token_fingerprint: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub suppressed: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ActiveClientsStatus {
    pub ide: ClientRuntimeStatus,
    pub classic: ClientRuntimeStatus,
    pub agy: ClientRuntimeStatus,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "RawVaultManifest")]
pub struct VaultManifest {
    pub schema_version: u32,
    pub version: u32,
    #[serde(default)]
    pub profile_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_active_id: Option<String>,
    #[serde(default)]
    pub tombstone_digests: Vec<String>,
}

impl Default for VaultManifest {
    fn default() -> Self {
        Self {
            schema_version: 2,
            version: 2,
            profile_ids: Vec::new(),
            last_active_id: None,
            tombstone_digests: Vec::new(),
        }
    }
}

#[derive(Deserialize)]
struct RawVaultManifest {
    #[serde(default)]
    schema_version: Option<u32>,
    #[serde(default)]
    version: Option<u32>,
    #[serde(default)]
    profile_ids: Vec<String>,
    #[serde(default)]
    account_ids: Vec<String>,
    #[serde(default)]
    last_active_id: Option<String>,
    #[serde(default)]
    last_active_account_id: Option<String>,
    #[serde(default)]
    tombstone_digests: Vec<String>,
    #[serde(default)]
    suppressed_fingerprints: Vec<String>,
}

impl From<RawVaultManifest> for VaultManifest {
    fn from(raw: RawVaultManifest) -> Self {
        let mut merged_ids = Vec::with_capacity(raw.profile_ids.len() + raw.account_ids.len());
        for id in raw.profile_ids.into_iter().chain(raw.account_ids) {
            let trimmed = id.trim();
            if !trimmed.is_empty() && !merged_ids.iter().any(|existing| existing == trimmed) {
                merged_ids.push(trimmed.to_string());
            }
        }

        let mut merged_tombstones =
            Vec::with_capacity(raw.tombstone_digests.len() + raw.suppressed_fingerprints.len());
        for fp in raw
            .tombstone_digests
            .into_iter()
            .chain(raw.suppressed_fingerprints)
        {
            let trimmed = fp.trim().to_ascii_lowercase();
            if !trimmed.is_empty() && !merged_tombstones.contains(&trimmed) {
                merged_tombstones.push(trimmed);
            }
        }

        let resolved_schema = raw.schema_version.or(raw.version).unwrap_or(2);
        let resolved_version = raw.version.unwrap_or(0);

        Self {
            schema_version: resolved_schema,
            version: resolved_version,
            profile_ids: merged_ids,
            last_active_id: raw.last_active_id.or(raw.last_active_account_id),
            tombstone_digests: merged_tombstones,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oauth_grant_debug_redacts_secrets_while_preserving_serde() {
        let grant = OAuthGrant {
            access_token: "ya29.super_secret_access_123".to_string(),
            refresh_token: "1//0g_super_secret_refresh_456".to_string(),
            expires_in: 3600,
            expires_at: 1_900_000_000,
            token_type: "Bearer".to_string(),
            id_token: Some("eyJhbGciOiJSUzI1NiJ9.payload.sig789".to_string()),
        };

        let dbg = format!("{:?}", grant);
        assert!(!dbg.contains("ya29.super_secret_access_123"));
        assert!(!dbg.contains("1//0g_super_secret_refresh_456"));
        assert!(!dbg.contains("eyJhbGciOiJSUzI1NiJ9"));
        assert!(dbg.contains("[REDACTED]"));

        // Serde wire representation must remain 100% intact
        let json = serde_json::to_string(&grant).unwrap();
        let roundtrip: OAuthGrant = serde_json::from_str(&json).unwrap();
        assert_eq!(roundtrip, grant);
    }

    #[test]
    fn quota_summary_percentages_computes_clamped_min_across_models_and_preserves_groups() {
        let models_only = QuotaSnapshot {
            groups: Vec::new(),
            models: vec![
                ModelQuotaEntry {
                    model_id: "claude-sonnet-4".to_string(),
                    display_name: None,
                    remaining_pct: 80,
                    reset_time: None,
                },
                ModelQuotaEntry {
                    model_id: "claude-haiku-4".to_string(),
                    display_name: None,
                    remaining_pct: 25,
                    reset_time: None,
                },
                ModelQuotaEntry {
                    model_id: "partner-model-1".to_string(),
                    display_name: Some("GPT-5 Pro".to_string()),
                    remaining_pct: -12,
                    reset_time: None,
                },
                ModelQuotaEntry {
                    model_id: "gemini-2.5-flash".to_string(),
                    display_name: None,
                    remaining_pct: 145,
                    reset_time: None,
                },
                ModelQuotaEntry {
                    model_id: "custom-model-2".to_string(),
                    display_name: Some("Gemini 3 Pro".to_string()),
                    remaining_pct: 37,
                    reset_time: None,
                },
            ],
            subscription_tier: None,
            subscription_tier_id: None,
            last_updated: 1_900_000_000,
            is_forbidden: false,
            forbidden_reason: None,
        };
        assert_eq!(models_only.summary_percentages(), (Some(0), Some(37)));

        // Positive clamping check (> 100 clamped to 100) and non-overwrite when group already set
        let group_plus_models = QuotaSnapshot {
            groups: vec![QuotaGroup {
                display_name: "Claude / 3P".to_string(),
                buckets: vec![QuotaBucket {
                    bucket_id: "claude-5h".to_string(),
                    window: "5h".to_string(),
                    remaining_fraction: 0.62,
                    reset_time: None,
                    display_name: None,
                }],
            }],
            models: vec![
                ModelQuotaEntry {
                    model_id: "claude-haiku".to_string(),
                    display_name: None,
                    remaining_pct: 5,
                    reset_time: None,
                },
                ModelQuotaEntry {
                    model_id: "gemini-3-pro".to_string(),
                    display_name: None,
                    remaining_pct: 130,
                    reset_time: None,
                },
            ],
            subscription_tier: None,
            subscription_tier_id: None,
            last_updated: 1_900_000_000,
            is_forbidden: false,
            forbidden_reason: None,
        };
        assert_eq!(
            group_plus_models.summary_percentages(),
            (Some(62), Some(100))
        );
    }

    #[test]
    fn quota_group_haiku_and_gpt_belong_to_claude_pool_not_gemini() {
        let gpt_group = QuotaGroup {
            display_name: "GPT-OSS".to_string(),
            buckets: vec![QuotaBucket {
                bucket_id: "gpt-oss-5h".to_string(),
                window: "5h".to_string(),
                remaining_fraction: 0.45,
                reset_time: None,
                display_name: None,
            }],
        };
        let haiku_group = QuotaGroup {
            display_name: "Haiku Models".to_string(),
            buckets: vec![QuotaBucket {
                bucket_id: "haiku-5h".to_string(),
                window: "5h".to_string(),
                remaining_fraction: 0.72,
                reset_time: None,
                display_name: None,
            }],
        };

        assert!(gpt_group.belongs_to_claude_pool());
        assert!(haiku_group.belongs_to_claude_pool());

        let gpt_only = QuotaSnapshot {
            groups: vec![gpt_group.clone()],
            models: Vec::new(),
            subscription_tier: None,
            subscription_tier_id: None,
            last_updated: 1_900_000_000,
            is_forbidden: false,
            forbidden_reason: None,
        };
        assert_eq!(gpt_only.summary_percentages(), (Some(45), None));

        let haiku_only = QuotaSnapshot {
            groups: vec![haiku_group.clone()],
            models: Vec::new(),
            subscription_tier: None,
            subscription_tier_id: None,
            last_updated: 1_900_000_000,
            is_forbidden: false,
            forbidden_reason: None,
        };
        assert_eq!(haiku_only.summary_percentages(), (Some(72), None));

        let combined = QuotaSnapshot {
            groups: vec![gpt_group, haiku_group],
            models: Vec::new(),
            subscription_tier: None,
            subscription_tier_id: None,
            last_updated: 1_900_000_000,
            is_forbidden: false,
            forbidden_reason: None,
        };
        assert_eq!(combined.summary_percentages(), (Some(45), None));
    }
}
