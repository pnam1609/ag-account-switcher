//! Clean-room Cloud Code Quota & Subscription Tier Telemetry Client.

use crate::auth::ensure_fresh_grants;
use crate::domain::{
    fraction_to_pct, sanitize_google_action_url, AccountProfile, GrantTrack, ModelQuotaEntry,
    OAuthGrant, QuotaBucket, QuotaGroup, QuotaSnapshot,
};
use crate::spec::{
    build_hub_user_agent, CLOUDCODE_LOAD_ENDPOINTS, CLOUDCODE_MODELS_ENDPOINTS,
    CLOUDCODE_QUOTA_SUMMARY_ENDPOINTS, CONSUMER_DEFAULT_PROJECT, CONSUMER_TRACK_HEADER,
    CONSUMER_TRACK_VALUE,
};
use crate::vault::Vault;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::time::Duration;
use thiserror::Error;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccountQuotaRefreshResult {
    pub account_id: String,
    pub email: String,
    pub ok: bool,
    pub claude_pct: Option<i32>,
    pub gemini_pct: Option<i32>,
    pub subscription_tier: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub validation_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub appeal_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QuotaRefreshReport {
    pub results: Vec<AccountQuotaRefreshResult>,
}

#[derive(Debug, Error)]
enum QuotaQueryError {
    #[error("Quota endpoint rejected access token (401 Unauthorized)")]
    Unauthorized,
    #[error("Account requires identity verification: {reason}")]
    ValidationBlocked {
        reason: String,
        validation_url: Option<String>,
    },
    #[error("Account access suspended or forbidden: {reason}")]
    Suspended {
        reason: String,
        appeal_url: Option<String>,
    },
    #[error("Account quota access forbidden: {reason}")]
    Forbidden { reason: String },
    #[error("Quota endpoint unavailable")]
    Unavailable,
}

#[derive(Debug, Deserialize)]
struct WireQuotaSummary {
    #[serde(default)]
    groups: Vec<WireQuotaGroup>,
}

#[derive(Debug, Deserialize)]
struct WireQuotaGroup {
    #[serde(rename = "displayName")]
    display_name: Option<String>,
    #[serde(default)]
    buckets: Vec<WireQuotaBucket>,
}

#[derive(Debug, Deserialize)]
struct WireQuotaBucket {
    #[serde(rename = "bucketId")]
    bucket_id: Option<String>,
    window: Option<String>,
    #[serde(rename = "remainingFraction")]
    remaining_fraction: Option<f64>,
    #[serde(rename = "resetTime")]
    reset_time: Option<String>,
    #[serde(rename = "displayName")]
    display_name: Option<String>,
}

#[derive(Debug, Clone, Copy)]
pub struct CloudCodeEndpoints<'a> {
    pub load: &'a [&'a str],
    pub quota_summary: &'a [&'a str],
    pub available_models: &'a [&'a str],
}

impl Default for CloudCodeEndpoints<'static> {
    fn default() -> Self {
        Self {
            load: &CLOUDCODE_LOAD_ENDPOINTS,
            quota_summary: &CLOUDCODE_QUOTA_SUMMARY_ENDPOINTS,
            available_models: &CLOUDCODE_MODELS_ENDPOINTS,
        }
    }
}

pub async fn refresh_vault_quotas(
    vault: &Vault,
    only_account_id: Option<&str>,
) -> Result<QuotaRefreshReport, String> {
    if crate::sandbox::loopback_test_google_base_url().is_some() {
        let load_owned = crate::sandbox::cloudcode_load_endpoints();
        let sum_owned = crate::sandbox::cloudcode_quota_summary_endpoints();
        let mod_owned = crate::sandbox::cloudcode_models_endpoints();
        let load_refs: Vec<&str> = load_owned.iter().map(String::as_str).collect();
        let sum_refs: Vec<&str> = sum_owned.iter().map(String::as_str).collect();
        let mod_refs: Vec<&str> = mod_owned.iter().map(String::as_str).collect();
        let overrides = CloudCodeEndpoints {
            load: &load_refs,
            quota_summary: &sum_refs,
            available_models: &mod_refs,
        };
        return refresh_vault_quotas_with_endpoints(vault, only_account_id, &overrides).await;
    }
    refresh_vault_quotas_with_endpoints(vault, only_account_id, &CloudCodeEndpoints::default())
        .await
}

pub async fn refresh_vault_quotas_with_endpoints(
    vault: &Vault,
    only_account_id: Option<&str>,
    endpoints: &CloudCodeEndpoints<'_>,
) -> Result<QuotaRefreshReport, String> {
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(18))
        .build()
        .map_err(|e| format!("Failed creating HTTP client: {}", e))?;

    let vault_root = vault.root().to_path_buf();
    let only_id = only_account_id.map(str::to_string);
    let profiles = tokio::task::spawn_blocking(move || {
        let blocking_vault = Vault::open_at(vault_root)?;
        match only_id.as_deref() {
            Some(id) => Ok(vec![blocking_vault.load_account(id)?]),
            None => blocking_vault.list_accounts(),
        }
    })
    .await
    .map_err(|e| format!("Vault read worker task failed: {}", e))??;

    let mut results = Vec::with_capacity(profiles.len());
    for mut profile in profiles {
        let item = refresh_single_profile(&http, vault, &mut profile, endpoints).await;
        results.push(item);
    }

    Ok(QuotaRefreshReport { results })
}

async fn persist_profile_if_exists(vault: &Vault, profile: &AccountProfile) {
    let vault_root = vault.root().to_path_buf();
    let snapshot = profile.clone();
    let account_id = snapshot.id.clone();
    match tokio::task::spawn_blocking(move || {
        let blocking_vault = Vault::open_at(vault_root)?;
        blocking_vault.save_account_if_exists(&snapshot)
    })
    .await
    {
        Ok(Ok(_saved)) => {}
        Ok(Err(err)) => {
            let safe_err = crate::utils::redact::redact_secrets(&err);
            tracing::warn!(
                account_id = %account_id,
                error = %safe_err,
                "Failed persisting refreshed account quota to vault"
            );
        }
        Err(join_err) => {
            tracing::warn!(
                account_id = %account_id,
                error = %join_err,
                "Vault persistence worker task failed"
            );
        }
    }
}

fn select_fresh_quota_grant(
    profile: &AccountProfile,
    now: i64,
) -> Option<(GrantTrack, OAuthGrant)> {
    let is_fresh = |g: &OAuthGrant| !g.access_token.trim().is_empty() && g.expires_at > now;

    if let Some(g) = profile
        .grants
        .get(&profile.preferred_track)
        .filter(|g| is_fresh(g))
    {
        return Some((profile.preferred_track, g.clone()));
    }
    for candidate in [
        GrantTrack::Unified,
        GrantTrack::Standard,
        GrantTrack::EnterpriseGcp,
    ] {
        if candidate == profile.preferred_track {
            continue;
        }
        if let Some(g) = profile.grants.get(&candidate).filter(|g| is_fresh(g)) {
            return Some((candidate, g.clone()));
        }
    }
    None
}

fn is_terminal_oauth_refresh_error(lower_err: &str) -> bool {
    lower_err.contains("invalid_grant")
        || lower_err.contains("token has been expired or revoked")
        || lower_err.contains("unauthorized_client")
        || lower_err.contains("invalid_client")
        || lower_err.contains("token endpoint rejected grant (400)")
        || lower_err.contains("token endpoint rejected grant (401)")
}

async fn handle_refresh_grant_error(
    vault: &Vault,
    profile: &mut AccountProfile,
    refresh_err: &str,
    profile_dirty: bool,
) -> AccountQuotaRefreshResult {
    let safe_err = crate::utils::redact::redact_secrets(refresh_err);
    let lower_err = safe_err.to_ascii_lowercase();
    if is_terminal_oauth_refresh_error(&lower_err) {
        let now = chrono::Utc::now().timestamp();
        profile.validation_blocked = false;
        profile.banned = false;
        profile.validation_url = None;
        profile.appeal_url = None;
        match profile.quota {
            Some(ref mut q) => {
                q.is_forbidden = true;
                q.forbidden_reason = Some(safe_err.clone());
                q.last_updated = now;
            }
            None => {
                profile.quota = Some(QuotaSnapshot {
                    groups: Vec::new(),
                    models: Vec::new(),
                    subscription_tier: None,
                    last_updated: now,
                    is_forbidden: true,
                    forbidden_reason: Some(safe_err.clone()),
                });
            }
        }
        persist_profile_if_exists(vault, profile).await;
    } else if profile_dirty {
        persist_profile_if_exists(vault, profile).await;
    }
    AccountQuotaRefreshResult {
        account_id: profile.id.clone(),
        email: profile.email.clone(),
        ok: false,
        claude_pct: None,
        gemini_pct: None,
        subscription_tier: profile
            .quota
            .as_ref()
            .and_then(|q| q.subscription_tier.clone()),
        error: Some(safe_err),
        validation_url: None,
        appeal_url: None,
    }
}

async fn refresh_single_profile(
    http: &reqwest::Client,
    vault: &Vault,
    profile: &mut AccountProfile,
    endpoints: &CloudCodeEndpoints<'_>,
) -> AccountQuotaRefreshResult {
    let mut grants_mutated = match ensure_fresh_grants(profile, false).await {
        Ok(mutated) => mutated,
        Err(refresh_err) => {
            return handle_refresh_grant_error(vault, profile, &refresh_err, false).await;
        }
    };

    let now = chrono::Utc::now().timestamp();
    let Some((_, mut grant)) = select_fresh_quota_grant(profile, now) else {
        if grants_mutated {
            persist_profile_if_exists(vault, profile).await;
        }
        return AccountQuotaRefreshResult {
            account_id: profile.id.clone(),
            email: profile.email.clone(),
            ok: false,
            claude_pct: None,
            gemini_pct: None,
            subscription_tier: profile
                .quota
                .as_ref()
                .and_then(|q| q.subscription_tier.clone()),
            error: Some("No active OAuth grant available".to_string()),
            validation_url: None,
            appeal_url: None,
        };
    };

    let ua = build_hub_user_agent();
    let (mut discovered_proj, mut tier) =
        probe_code_assist_tier(http, &grant.access_token, &ua, endpoints.load).await;
    if let Some(ref pid) = discovered_proj {
        profile.project_id = Some(pid.clone());
    }
    let mut effective_project = profile
        .project_id
        .as_deref()
        .unwrap_or(CONSUMER_DEFAULT_PROJECT)
        .to_string();

    let mut summary_res = query_grouped_summary(
        http,
        &grant.access_token,
        &ua,
        &effective_project,
        endpoints.quota_summary,
    )
    .await;

    if matches!(summary_res, Err(QuotaQueryError::Unauthorized)) {
        match ensure_fresh_grants(profile, true).await {
            Ok(mutated) => {
                grants_mutated |= mutated;
                let retry_now = chrono::Utc::now().timestamp();
                let Some((_, refreshed_grant)) = select_fresh_quota_grant(profile, retry_now)
                else {
                    if grants_mutated || discovered_proj.is_some() {
                        persist_profile_if_exists(vault, profile).await;
                    }
                    return AccountQuotaRefreshResult {
                        account_id: profile.id.clone(),
                        email: profile.email.clone(),
                        ok: false,
                        claude_pct: None,
                        gemini_pct: None,
                        subscription_tier: tier.clone().or_else(|| {
                            profile
                                .quota
                                .as_ref()
                                .and_then(|q| q.subscription_tier.clone())
                        }),
                        error: Some("No active OAuth grant available".to_string()),
                        validation_url: None,
                        appeal_url: None,
                    };
                };
                grant = refreshed_grant;
                if discovered_proj.is_none() && tier.is_none() {
                    let (retry_proj, retry_tier) =
                        probe_code_assist_tier(http, &grant.access_token, &ua, endpoints.load)
                            .await;
                    if let Some(ref pid) = retry_proj {
                        profile.project_id = Some(pid.clone());
                    }
                    discovered_proj = retry_proj;
                    tier = retry_tier;
                }
                effective_project = profile
                    .project_id
                    .as_deref()
                    .unwrap_or(CONSUMER_DEFAULT_PROJECT)
                    .to_string();
                summary_res = query_grouped_summary(
                    http,
                    &grant.access_token,
                    &ua,
                    &effective_project,
                    endpoints.quota_summary,
                )
                .await;
            }
            Err(refresh_err) => {
                return handle_refresh_grant_error(
                    vault,
                    profile,
                    &refresh_err,
                    grants_mutated || discovered_proj.is_some(),
                )
                .await;
            }
        }
    }

    let now = chrono::Utc::now().timestamp();
    let profile_dirty = grants_mutated || discovered_proj.is_some();
    let preserved_tier = tier.clone().or_else(|| {
        profile
            .quota
            .as_ref()
            .and_then(|q| q.subscription_tier.clone())
    });

    match summary_res {
        Ok(groups) => {
            let (effective_groups, models) = if groups.is_empty() {
                let models = query_available_models(
                    http,
                    &grant.access_token,
                    &ua,
                    &effective_project,
                    endpoints.available_models,
                )
                .await;
                if models.is_empty() {
                    if profile_dirty {
                        persist_profile_if_exists(vault, profile).await;
                    }
                    return AccountQuotaRefreshResult {
                        account_id: profile.id.clone(),
                        email: profile.email.clone(),
                        ok: false,
                        claude_pct: None,
                        gemini_pct: None,
                        subscription_tier: preserved_tier,
                        error: Some(
                            "Cloud Code quota service returned no quota buckets".to_string(),
                        ),
                        validation_url: None,
                        appeal_url: None,
                    };
                }
                (synthesize_groups_from_models(&models), models)
            } else {
                (groups, Vec::new())
            };
            let snapshot = QuotaSnapshot {
                groups: effective_groups,
                models,
                subscription_tier: preserved_tier,
                last_updated: now,
                is_forbidden: false,
                forbidden_reason: None,
            };
            let (claude_pct, gemini_pct) = snapshot.summary_percentages();
            let sub_tier = snapshot.subscription_tier.clone();
            profile.validation_blocked = false;
            profile.banned = false;
            profile.validation_url = None;
            profile.appeal_url = None;
            profile.quota = Some(snapshot);
            persist_profile_if_exists(vault, profile).await;

            AccountQuotaRefreshResult {
                account_id: profile.id.clone(),
                email: profile.email.clone(),
                ok: true,
                claude_pct,
                gemini_pct,
                subscription_tier: sub_tier,
                error: None,
                validation_url: None,
                appeal_url: None,
            }
        }
        Err(QuotaQueryError::ValidationBlocked {
            reason,
            validation_url,
        }) => {
            let safe_reason = crate::utils::redact::redact_secrets(&reason);
            profile.validation_blocked = true;
            profile.banned = false;
            profile.validation_url = validation_url.clone();
            profile.appeal_url = None;
            match profile.quota {
                Some(ref mut q) => {
                    q.is_forbidden = true;
                    q.forbidden_reason = Some(safe_reason.clone());
                    q.last_updated = now;
                    if q.subscription_tier.is_none() {
                        q.subscription_tier = tier.clone();
                    }
                }
                None => {
                    profile.quota = Some(QuotaSnapshot {
                        groups: Vec::new(),
                        models: Vec::new(),
                        subscription_tier: tier.clone(),
                        last_updated: now,
                        is_forbidden: true,
                        forbidden_reason: Some(safe_reason.clone()),
                    });
                }
            }
            persist_profile_if_exists(vault, profile).await;
            AccountQuotaRefreshResult {
                account_id: profile.id.clone(),
                email: profile.email.clone(),
                ok: false,
                claude_pct: None,
                gemini_pct: None,
                subscription_tier: profile
                    .quota
                    .as_ref()
                    .and_then(|q| q.subscription_tier.clone())
                    .or(tier),
                error: Some(safe_reason),
                validation_url,
                appeal_url: None,
            }
        }
        Err(QuotaQueryError::Suspended { reason, appeal_url }) => {
            let safe_reason = crate::utils::redact::redact_secrets(&reason);
            profile.banned = true;
            profile.validation_blocked = false;
            profile.validation_url = None;
            profile.appeal_url = appeal_url.clone();
            profile.quota = Some(QuotaSnapshot {
                groups: Vec::new(),
                models: Vec::new(),
                subscription_tier: preserved_tier.clone(),
                last_updated: now,
                is_forbidden: true,
                forbidden_reason: Some(safe_reason.clone()),
            });
            persist_profile_if_exists(vault, profile).await;
            AccountQuotaRefreshResult {
                account_id: profile.id.clone(),
                email: profile.email.clone(),
                ok: false,
                claude_pct: None,
                gemini_pct: None,
                subscription_tier: preserved_tier,
                error: Some(safe_reason),
                validation_url: None,
                appeal_url,
            }
        }
        Err(QuotaQueryError::Forbidden { reason }) => {
            profile.validation_blocked = false;
            profile.banned = false;
            profile.validation_url = None;
            profile.appeal_url = None;
            let safe_reason = crate::utils::redact::redact_secrets(&reason);
            match profile.quota {
                Some(ref mut q) => {
                    q.is_forbidden = true;
                    q.forbidden_reason = Some(safe_reason.clone());
                    q.last_updated = now;
                    if q.subscription_tier.is_none() {
                        q.subscription_tier = tier.clone();
                    }
                }
                None => {
                    profile.quota = Some(QuotaSnapshot {
                        groups: Vec::new(),
                        models: Vec::new(),
                        subscription_tier: tier.clone(),
                        last_updated: now,
                        is_forbidden: true,
                        forbidden_reason: Some(safe_reason.clone()),
                    });
                }
            }
            persist_profile_if_exists(vault, profile).await;
            AccountQuotaRefreshResult {
                account_id: profile.id.clone(),
                email: profile.email.clone(),
                ok: false,
                claude_pct: None,
                gemini_pct: None,
                subscription_tier: profile
                    .quota
                    .as_ref()
                    .and_then(|q| q.subscription_tier.clone())
                    .or(tier),
                error: Some(safe_reason),
                validation_url: None,
                appeal_url: None,
            }
        }
        Err(QuotaQueryError::Unauthorized) => {
            if profile_dirty {
                persist_profile_if_exists(vault, profile).await;
            }
            AccountQuotaRefreshResult {
                account_id: profile.id.clone(),
                email: profile.email.clone(),
                ok: false,
                claude_pct: None,
                gemini_pct: None,
                subscription_tier: preserved_tier,
                error: Some(
                    "Cloud Code quota endpoint rejected access token (HTTP 401 Unauthorized)"
                        .to_string(),
                ),
                validation_url: None,
                appeal_url: None,
            }
        }
        Err(QuotaQueryError::Unavailable) => {
            let models = query_available_models(
                http,
                &grant.access_token,
                &ua,
                &effective_project,
                endpoints.available_models,
            )
            .await;
            if models.is_empty() {
                if profile_dirty {
                    persist_profile_if_exists(vault, profile).await;
                }
                return AccountQuotaRefreshResult {
                    account_id: profile.id.clone(),
                    email: profile.email.clone(),
                    ok: false,
                    claude_pct: None,
                    gemini_pct: None,
                    subscription_tier: preserved_tier,
                    error: Some("Cloud Code quota service returned no quota buckets".to_string()),
                    validation_url: None,
                    appeal_url: None,
                };
            }
            let synthesized_groups = synthesize_groups_from_models(&models);
            let snapshot = QuotaSnapshot {
                groups: synthesized_groups,
                models,
                subscription_tier: preserved_tier,
                last_updated: now,
                is_forbidden: false,
                forbidden_reason: None,
            };
            let (claude_pct, gemini_pct) = snapshot.summary_percentages();
            let sub_tier = snapshot.subscription_tier.clone();
            profile.validation_blocked = false;
            profile.banned = false;
            profile.validation_url = None;
            profile.appeal_url = None;
            profile.quota = Some(snapshot);
            persist_profile_if_exists(vault, profile).await;
            AccountQuotaRefreshResult {
                account_id: profile.id.clone(),
                email: profile.email.clone(),
                ok: true,
                claude_pct,
                gemini_pct,
                subscription_tier: sub_tier,
                error: None,
                validation_url: None,
                appeal_url: None,
            }
        }
    }
}

async fn probe_code_assist_tier(
    http: &reqwest::Client,
    token: &str,
    ua: &str,
    load_endpoints: &[&str],
) -> (Option<String>, Option<String>) {
    let req_body = json!({ "metadata": { "ideType": "ANTIGRAVITY" } });
    for &url in load_endpoints {
        let Ok(resp) = http
            .post(url)
            .bearer_auth(token)
            .header(reqwest::header::USER_AGENT, ua)
            .json(&req_body)
            .send()
            .await
        else {
            continue;
        };
        if !resp.status().is_success() {
            continue;
        }
        let Ok(doc) = resp.json::<Value>().await else {
            continue;
        };
        let proj = doc
            .get("cloudaicompanionProject")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let tier = doc
            .get("paidTier")
            .or_else(|| doc.get("currentTier"))
            .and_then(|node| node.get("name").or_else(|| node.get("id")))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        return (proj, tier);
    }
    (None, None)
}

async fn query_grouped_summary(
    http: &reqwest::Client,
    token: &str,
    ua: &str,
    project_id: &str,
    summary_endpoints: &[&str],
) -> Result<Vec<QuotaGroup>, QuotaQueryError> {
    let body = json!({ "project": project_id });
    let mut attach_consumer_header = project_id == CONSUMER_DEFAULT_PROJECT;

    for &endpoint in summary_endpoints {
        for pass in 0..2 {
            let mut builder = http
                .post(endpoint)
                .bearer_auth(token)
                .header(reqwest::header::USER_AGENT, ua);
            if attach_consumer_header {
                builder = builder.header(CONSUMER_TRACK_HEADER, CONSUMER_TRACK_VALUE);
            }

            let Ok(resp) = builder.json(&body).send().await else {
                break;
            };
            let code = resp.status();
            if code == reqwest::StatusCode::UNAUTHORIZED {
                return Err(QuotaQueryError::Unauthorized);
            }
            if code == reqwest::StatusCode::FORBIDDEN {
                let err_text = resp.text().await.unwrap_or_default();
                let lower = err_text.to_ascii_lowercase();
                if lower.contains("validation_required")
                    || lower.contains("verify your account")
                    || lower.contains("validation_url")
                {
                    let validation_url = extract_google_action_url(&err_text, false);
                    return Err(QuotaQueryError::ValidationBlocked {
                        reason: err_text,
                        validation_url,
                    });
                }
                if lower.contains("tos_violation")
                    || lower.contains("account has been disabled")
                    || lower.contains("appeal_url")
                {
                    let appeal_url = extract_google_action_url(&err_text, true);
                    return Err(QuotaQueryError::Suspended {
                        reason: err_text,
                        appeal_url,
                    });
                }
                if !attach_consumer_header
                    && pass == 0
                    && lower.contains("consumer")
                    && (lower.contains("track") || lower.contains("subscription"))
                {
                    attach_consumer_header = true;
                    continue;
                }
                return Err(QuotaQueryError::Forbidden { reason: err_text });
            }
            if !code.is_success() {
                break;
            }
            let Ok(parsed) = resp.json::<WireQuotaSummary>().await else {
                break;
            };
            let groups: Vec<QuotaGroup> = parsed
                .groups
                .into_iter()
                .filter_map(|g| {
                    let buckets: Vec<QuotaBucket> = g
                        .buckets
                        .into_iter()
                        .filter_map(|b| {
                            let fraction = b.remaining_fraction?;
                            let id = b.bucket_id.unwrap_or_default();
                            let win = b.window.unwrap_or_else(|| {
                                let l = id.to_ascii_lowercase();
                                if l.contains("week") || l.contains("7d") {
                                    "weekly".to_string()
                                } else {
                                    "5h".to_string()
                                }
                            });
                            Some(QuotaBucket {
                                bucket_id: id,
                                window: win,
                                remaining_fraction: fraction.clamp(0.0, 1.0),
                                reset_time: b.reset_time,
                                display_name: b.display_name,
                            })
                        })
                        .collect();
                    (!buckets.is_empty()).then(|| QuotaGroup {
                        display_name: g.display_name.unwrap_or_else(|| "Models".to_string()),
                        buckets,
                    })
                })
                .collect();
            return Ok(groups);
        }
    }

    Err(QuotaQueryError::Unavailable)
}

fn synthesize_groups_from_models(models: &[ModelQuotaEntry]) -> Vec<QuotaGroup> {
    let mut best_gemini: Option<&ModelQuotaEntry> = None;
    let mut best_claude: Option<&ModelQuotaEntry> = None;

    for m in models {
        let sig = format!(
            "{} {}",
            m.model_id,
            m.display_name.as_deref().unwrap_or_default()
        )
        .to_ascii_lowercase();
        if (sig.contains("claude")
            || sig.contains("anthropic")
            || sig.contains("3p")
            || sig.contains("third")
            || sig.contains("sonnet")
            || sig.contains("opus")
            || sig.contains("haiku")
            || sig.contains("gpt"))
            && best_claude.map_or(true, |cur| m.remaining_pct < cur.remaining_pct)
        {
            best_claude = Some(m);
        } else if sig.contains("gemini")
            && best_gemini.map_or(true, |cur| m.remaining_pct < cur.remaining_pct)
        {
            best_gemini = Some(m);
        }
    }

    let mut groups = Vec::new();
    if let Some(g) = best_gemini {
        groups.push(QuotaGroup {
            display_name: "Gemini".to_string(),
            buckets: vec![QuotaBucket {
                bucket_id: "gemini-5h".to_string(),
                window: "5h".to_string(),
                remaining_fraction: (f64::from(g.remaining_pct) / 100.0).clamp(0.0, 1.0),
                reset_time: g.reset_time.clone(),
                display_name: g.display_name.clone(),
            }],
        });
    }
    if let Some(c) = best_claude {
        groups.push(QuotaGroup {
            display_name: "Claude / 3P".to_string(),
            buckets: vec![QuotaBucket {
                bucket_id: "claude-5h".to_string(),
                window: "5h".to_string(),
                remaining_fraction: (f64::from(c.remaining_pct) / 100.0).clamp(0.0, 1.0),
                reset_time: c.reset_time.clone(),
                display_name: c.display_name.clone(),
            }],
        });
    }
    groups
}

async fn query_available_models(
    http: &reqwest::Client,
    token: &str,
    ua: &str,
    project_id: &str,
    models_endpoints: &[&str],
) -> Vec<ModelQuotaEntry> {
    let body = json!({ "project": project_id });
    for &endpoint in models_endpoints {
        let Ok(resp) = http
            .post(endpoint)
            .bearer_auth(token)
            .header(reqwest::header::USER_AGENT, ua)
            .json(&body)
            .send()
            .await
        else {
            continue;
        };
        if !resp.status().is_success() {
            continue;
        }
        let Ok(doc) = resp.json::<Value>().await else {
            continue;
        };
        let Some(models_map) = doc.get("models").and_then(Value::as_object) else {
            continue;
        };

        let mut entries = Vec::new();
        for (model_id, info) in models_map {
            let Some(q_node) = info.get("quotaInfo") else {
                continue;
            };
            let Some(frac) = q_node.get("remainingFraction").and_then(Value::as_f64) else {
                continue;
            };
            entries.push(ModelQuotaEntry {
                model_id: model_id.clone(),
                display_name: info
                    .get("displayName")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                remaining_pct: fraction_to_pct(frac),
                reset_time: q_node
                    .get("resetTime")
                    .and_then(Value::as_str)
                    .map(str::to_string),
            });
        }
        if !entries.is_empty() {
            return entries;
        }
    }
    Vec::new()
}

/// Extract and sanitize Google's account verification (`validation_url`) or suspension appeal
/// (`appeal_url`) URL from a Cloud Code HTTP 403 JSON response body.
pub fn extract_google_action_url(body: &str, is_appeal: bool) -> Option<String> {
    let doc: Value = serde_json::from_str(body).ok()?;
    let err_obj = doc.get("error").unwrap_or(&doc);

    let primary_key = if is_appeal {
        "appeal_url"
    } else {
        "validation_url"
    };

    // 1. Direct metadata field (`error.details[*].metadata.{validation_url,appeal_url}`) or top-level fallback
    if let Some(details) = err_obj.get("details").and_then(Value::as_array) {
        for detail in details {
            if let Some(raw) = detail
                .get("metadata")
                .and_then(|m| m.get(primary_key))
                .and_then(Value::as_str)
            {
                if let Some(safe) = sanitize_google_action_url(raw) {
                    return Some(safe);
                }
            }
        }
    }
    for container in [err_obj, &doc] {
        if let Some(raw) = container.get(primary_key).and_then(Value::as_str) {
            if let Some(safe) = sanitize_google_action_url(raw) {
                return Some(safe);
            }
        }
    }

    // 2. `google.rpc.Help` links matching primary intent ("verify" or "appeal")
    let preferred_keyword = if is_appeal { "appeal" } else { "verify" };
    let mut accounts_host_fallback: Option<String> = None;
    let mut help_fallback: Option<String> = None;

    if let Some(details) = err_obj.get("details").and_then(Value::as_array) {
        for detail in details {
            if let Some(links) = detail.get("links").and_then(Value::as_array) {
                for link in links {
                    let Some(raw_url) = link.get("url").and_then(Value::as_str) else {
                        continue;
                    };
                    let Some(safe) = sanitize_google_action_url(raw_url) else {
                        continue;
                    };
                    let desc = link
                        .get("description")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_ascii_lowercase();
                    if desc.contains(preferred_keyword) {
                        return Some(safe);
                    }
                    if !is_appeal
                        && accounts_host_fallback.is_none()
                        && safe.starts_with("https://accounts.google.com/")
                    {
                        accounts_host_fallback = Some(safe.clone());
                    }
                    if help_fallback.is_none() {
                        help_fallback = Some(safe);
                    }
                }
            }
        }
    }

    if let Some(url) = accounts_host_fallback {
        return Some(url);
    }

    // 3. Secondary `validation_learn_more_url` metadata fallback
    if !is_appeal {
        if let Some(details) = err_obj.get("details").and_then(Value::as_array) {
            for detail in details {
                if let Some(raw) = detail
                    .get("metadata")
                    .and_then(|m| m.get("validation_learn_more_url"))
                    .and_then(Value::as_str)
                {
                    if let Some(safe) = sanitize_google_action_url(raw) {
                        return Some(safe);
                    }
                }
            }
        }
    }

    help_fallback
}
