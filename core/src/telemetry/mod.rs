//! Clean-room Cloud Code Quota & Subscription Tier Telemetry Client.

use crate::auth::ensure_fresh_grants;
use crate::domain::{
    fraction_to_pct, is_claude_pool_signature, is_gemini_pool_signature,
    sanitize_google_action_url, AccountProfile, GrantTrack, ModelQuotaEntry, OAuthGrant,
    QuotaBucket, QuotaGroup, QuotaSnapshot,
};
use crate::spec::{
    build_hub_user_agent_async, CLOUDCODE_LOAD_ENDPOINTS, CLOUDCODE_MODELS_ENDPOINTS,
    CLOUDCODE_QUOTA_SUMMARY_ENDPOINTS, CONSUMER_DEFAULT_PROJECT, CONSUMER_TRACK_HEADER,
    CONSUMER_TRACK_VALUE,
};
use crate::vault::Vault;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use thiserror::Error;
use tokio::sync::Semaphore;
use tokio::task::JoinSet;

const QUOTA_POLL_LEASE_FILENAME: &str = ".quota-poll-lease.json";
const MAX_QUOTA_REFRESH_CONCURRENCY: usize = 3;
const TIER_CACHE_TTL_SECS: i64 = 24 * 60 * 60;
const STANDBY_NORMAL_POLL_INTERVAL_SECS: i64 = 15 * 60;
const STANDBY_FULL_UNUSED_POLL_INTERVAL_SECS: i64 = 30 * 60;
const MIN_RETRY_AFTER_SECS: u64 = 30;
const MAX_RETRY_AFTER_SECS: u64 = 900;
const DEFAULT_RETRY_AFTER_SECS: u64 = 60;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccountQuotaRefreshResult {
    pub account_id: String,
    pub email: String,
    pub ok: bool,
    pub claude_pct: Option<i32>,
    pub gemini_pct: Option<i32>,
    pub subscription_tier: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subscription_tier_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub validation_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub appeal_url: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cached: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_after_secs: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QuotaRefreshReport {
    pub results: Vec<AccountQuotaRefreshResult>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub skipped_by_lease: bool,
}

#[derive(Debug, Clone)]
pub struct QuotaRefreshOptions {
    pub passive: bool,
    pub poll_interval_secs: u64,
    pub active_account_id: Option<String>,
    pub failover_threshold_pct: i32,
}

impl Default for QuotaRefreshOptions {
    fn default() -> Self {
        Self {
            passive: false,
            poll_interval_secs: 60,
            active_account_id: None,
            failover_threshold_pct: 5,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct QuotaPollLeaseState {
    #[serde(default)]
    last_passive_poll_ms: i64,
    #[serde(default)]
    leader_pid: u32,
    #[serde(default)]
    account_backoff_until: BTreeMap<String, i64>,
}

enum PassiveLeaseAttempt {
    Acquired(BTreeMap<String, i64>),
    Skipped(BTreeMap<String, i64>),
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
    #[error(
        "Quota endpoint rate-limited (429 Too Many Requests); retry after {retry_after_secs}s"
    )]
    RateLimited { retry_after_secs: u64 },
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
    #[serde(default, rename = "modelIds")]
    model_ids: Vec<String>,
    #[serde(default)]
    models: Vec<String>,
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
    #[serde(default, rename = "modelIds")]
    model_ids: Vec<String>,
    #[serde(default)]
    models: Vec<String>,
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

#[derive(Debug, Clone)]
struct OwnedCloudCodeEndpoints {
    load: Vec<String>,
    quota_summary: Vec<String>,
    available_models: Vec<String>,
}

impl OwnedCloudCodeEndpoints {
    fn from_borrowed(ep: &CloudCodeEndpoints<'_>) -> Self {
        Self {
            load: ep.load.iter().map(|&s| s.to_string()).collect(),
            quota_summary: ep.quota_summary.iter().map(|&s| s.to_string()).collect(),
            available_models: ep.available_models.iter().map(|&s| s.to_string()).collect(),
        }
    }

    fn load_refs(&self) -> Vec<&str> {
        self.load.iter().map(String::as_str).collect()
    }

    fn summary_refs(&self) -> Vec<&str> {
        self.quota_summary.iter().map(String::as_str).collect()
    }

    fn models_refs(&self) -> Vec<&str> {
        self.available_models.iter().map(String::as_str).collect()
    }
}

struct SingleRefreshOutcome {
    result: AccountQuotaRefreshResult,
    profile: AccountProfile,
    backoff_until: Option<i64>,
    clear_backoff: bool,
}

pub async fn refresh_vault_quotas(
    vault: &Vault,
    only_account_id: Option<&str>,
) -> Result<QuotaRefreshReport, String> {
    refresh_vault_quotas_with_options(vault, only_account_id, &QuotaRefreshOptions::default()).await
}

pub async fn refresh_vault_quotas_with_options(
    vault: &Vault,
    only_account_id: Option<&str>,
    options: &QuotaRefreshOptions,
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
        return refresh_vault_quotas_with_endpoints_and_options(
            vault,
            only_account_id,
            &overrides,
            options,
        )
        .await;
    }
    refresh_vault_quotas_with_endpoints_and_options(
        vault,
        only_account_id,
        &CloudCodeEndpoints::default(),
        options,
    )
    .await
}

pub async fn refresh_vault_quotas_with_endpoints(
    vault: &Vault,
    only_account_id: Option<&str>,
    endpoints: &CloudCodeEndpoints<'_>,
) -> Result<QuotaRefreshReport, String> {
    refresh_vault_quotas_with_endpoints_and_options(
        vault,
        only_account_id,
        endpoints,
        &QuotaRefreshOptions::default(),
    )
    .await
}

pub async fn refresh_vault_quotas_with_endpoints_and_options(
    vault: &Vault,
    only_account_id: Option<&str>,
    endpoints: &CloudCodeEndpoints<'_>,
    options: &QuotaRefreshOptions,
) -> Result<QuotaRefreshReport, String> {
    enum RefreshPrep {
        Empty,
        SkippedByLease {
            profiles: Vec<AccountProfile>,
            backoffs: BTreeMap<String, i64>,
        },
        Ready {
            profiles: Vec<AccountProfile>,
            active_ids: HashSet<String>,
            backoff_map: BTreeMap<String, i64>,
        },
    }

    let now_dt = chrono::Utc::now();
    let now_ms = now_dt.timestamp_millis();
    let now_secs = now_dt.timestamp();

    let vault_root = vault.root().to_path_buf();
    let only_id = only_account_id.map(str::to_string);
    let passive = options.passive;
    let interval_secs = options.poll_interval_secs;
    let explicit_active_id = options.active_account_id.clone();

    let prep = tokio::task::spawn_blocking(move || -> Result<RefreshPrep, String> {
        let blocking_vault = Vault::open_at(vault_root.clone())?;
        let list = match only_id.as_deref() {
            Some(id) => vec![blocking_vault.load_account(id)?],
            None => blocking_vault.list_accounts()?,
        };
        if list.is_empty() {
            return Ok(RefreshPrep::Empty);
        }

        // Acquire/check cross-window passive poll lease BEFORE expensive client probing
        // (`sysinfo`, OS Keyring, SQLite reads) so skipped sibling windows stay O(1) lightweight.
        let backoff_map = if passive && only_id.is_none() {
            match try_acquire_passive_poll_lease(vault_root, now_ms, interval_secs)? {
                PassiveLeaseAttempt::Skipped(backoffs) => {
                    return Ok(RefreshPrep::SkippedByLease {
                        profiles: list,
                        backoffs,
                    });
                }
                PassiveLeaseAttempt::Acquired(backoffs) => backoffs,
            }
        } else if passive {
            load_backoff_map(vault_root, now_secs)?
        } else {
            BTreeMap::new()
        };

        let mut active_set = HashSet::new();
        if let Some(id) = explicit_active_id {
            active_set.insert(id);
        }
        if passive {
            if let Ok(manifest) = blocking_vault.load_manifest() {
                if let Some(last_id) = manifest.last_active_id {
                    active_set.insert(last_id);
                }
                let tombstones: HashSet<String> = manifest.tombstone_digests.into_iter().collect();
                let clients =
                    crate::targets::detect_clients_status_with_profiles(&list, &tombstones);
                for client in [&clients.ide, &clients.classic, &clients.agy] {
                    if let Some(ref cid) = client.active_account_id {
                        active_set.insert(cid.clone());
                    } else if let Some(ref email) = client.active_email {
                        if let Some(matched) = list
                            .iter()
                            .find(|p| p.email.trim().eq_ignore_ascii_case(email.trim()))
                        {
                            active_set.insert(matched.id.clone());
                        }
                    }
                }
            }
        }
        Ok(RefreshPrep::Ready {
            profiles: list,
            active_ids: active_set,
            backoff_map,
        })
    })
    .await
    .map_err(|e| format!("Vault read worker task failed: {}", e))??;

    let (profiles, active_ids, backoff_map) = match prep {
        RefreshPrep::Empty => {
            return Ok(QuotaRefreshReport {
                results: Vec::new(),
                skipped_by_lease: false,
            });
        }
        RefreshPrep::SkippedByLease { profiles, backoffs } => {
            let cached_results = profiles
                .iter()
                .map(|p| cached_result_for_profile(p, backoffs.get(&p.id).copied(), now_secs))
                .collect();
            return Ok(QuotaRefreshReport {
                results: cached_results,
                skipped_by_lease: true,
            });
        }
        RefreshPrep::Ready {
            profiles,
            active_ids,
            backoff_map,
        } => (profiles, active_ids, backoff_map),
    };

    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(18))
        .build()
        .map_err(|e| format!("Failed creating HTTP client: {}", e))?;

    let owned_endpoints = Arc::new(OwnedCloudCodeEndpoints::from_borrowed(endpoints));
    let semaphore = Arc::new(Semaphore::new(MAX_QUOTA_REFRESH_CONCURRENCY));
    let mut results_by_idx: Vec<Option<AccountQuotaRefreshResult>> = vec![None; profiles.len()];
    let mut backoff_updates: Vec<(String, i64)> = Vec::new();
    let mut backoff_clears: Vec<String> = Vec::new();

    if !options.passive {
        let batch: Vec<(usize, AccountProfile)> = profiles.into_iter().enumerate().collect();
        let outcomes = run_bounded_profile_refreshes(
            &http,
            vault.root().to_path_buf(),
            Arc::clone(&owned_endpoints),
            Arc::clone(&semaphore),
            batch,
            false,
        )
        .await;
        for (idx, outcome) in outcomes {
            if let Some(until) = outcome.backoff_until {
                backoff_updates.push((outcome.result.account_id.clone(), until));
            } else if outcome.clear_backoff {
                backoff_clears.push(outcome.result.account_id.clone());
            }
            results_by_idx[idx] = Some(outcome.result);
        }
    } else {
        // Phase 1: Always poll active account(s) first (unless under active HTTP 429 cooldown).
        let mut active_batch: Vec<(usize, AccountProfile)> = Vec::new();
        let mut standby_profiles: Vec<(usize, AccountProfile)> = Vec::new();
        let mut active_states: Vec<AccountProfile> = Vec::new();

        for (idx, profile) in profiles.into_iter().enumerate() {
            if active_ids.contains(&profile.id) || only_account_id.is_some() {
                if let Some(&until) = backoff_map.get(&profile.id).filter(|&&u| u > now_secs) {
                    active_states.push(profile.clone());
                    results_by_idx[idx] =
                        Some(cached_result_for_profile(&profile, Some(until), now_secs));
                } else {
                    active_batch.push((idx, profile));
                }
            } else {
                standby_profiles.push((idx, profile));
            }
        }

        if !active_batch.is_empty() {
            let active_outcomes = run_bounded_profile_refreshes(
                &http,
                vault.root().to_path_buf(),
                Arc::clone(&owned_endpoints),
                Arc::clone(&semaphore),
                active_batch,
                true,
            )
            .await;
            for (idx, outcome) in active_outcomes {
                if let Some(until) = outcome.backoff_until {
                    backoff_updates.push((outcome.result.account_id.clone(), until));
                } else if outcome.clear_backoff {
                    backoff_clears.push(outcome.result.account_id.clone());
                }
                active_states.push(outcome.profile);
                results_by_idx[idx] = Some(outcome.result);
            }
        }

        let need_pre_failover_standby_refresh = active_states.iter().any(|p| {
            is_account_pre_failover_urgent(p, options.failover_threshold_pct.clamp(0, 99))
        });

        // Phase 2: Evaluate standby accounts under tiered cadence & pre-failover urgency.
        let mut standby_batch: Vec<(usize, AccountProfile)> = Vec::new();
        let phase2_now = chrono::Utc::now().timestamp();
        for (idx, profile) in standby_profiles {
            let backoff_until = backoff_map.get(&profile.id).copied();
            if should_poll_standby_in_passive(
                &profile,
                phase2_now,
                options.poll_interval_secs,
                need_pre_failover_standby_refresh,
                backoff_until,
            ) {
                standby_batch.push((idx, profile));
            } else {
                results_by_idx[idx] = Some(cached_result_for_profile(
                    &profile,
                    backoff_until,
                    phase2_now,
                ));
            }
        }

        if !standby_batch.is_empty() {
            let standby_outcomes = run_bounded_profile_refreshes(
                &http,
                vault.root().to_path_buf(),
                Arc::clone(&owned_endpoints),
                Arc::clone(&semaphore),
                standby_batch,
                true,
            )
            .await;
            for (idx, outcome) in standby_outcomes {
                if let Some(until) = outcome.backoff_until {
                    backoff_updates.push((outcome.result.account_id.clone(), until));
                } else if outcome.clear_backoff {
                    backoff_clears.push(outcome.result.account_id.clone());
                }
                results_by_idx[idx] = Some(outcome.result);
            }
        }
    }

    if !backoff_updates.is_empty() || !backoff_clears.is_empty() {
        let lease_root = vault.root().to_path_buf();
        let finish_secs = chrono::Utc::now().timestamp();
        let _ = tokio::task::spawn_blocking(move || {
            update_account_backoffs(lease_root, &backoff_updates, &backoff_clears, finish_secs)
        })
        .await;
    }

    let results: Vec<AccountQuotaRefreshResult> = results_by_idx.into_iter().flatten().collect();
    Ok(QuotaRefreshReport {
        results,
        skipped_by_lease: false,
    })
}

async fn run_bounded_profile_refreshes(
    http: &reqwest::Client,
    vault_root: PathBuf,
    endpoints: Arc<OwnedCloudCodeEndpoints>,
    semaphore: Arc<Semaphore>,
    batch: Vec<(usize, AccountProfile)>,
    passive: bool,
) -> Vec<(usize, SingleRefreshOutcome)> {
    let mut join_set: JoinSet<(usize, SingleRefreshOutcome)> = JoinSet::new();
    for (idx, mut profile) in batch {
        let http_clone = http.clone();
        let root_clone = vault_root.clone();
        let ep_clone = Arc::clone(&endpoints);
        let sem_clone = Arc::clone(&semaphore);
        join_set.spawn(async move {
            let _permit = sem_clone.acquire_owned().await;
            let outcome =
                refresh_single_profile(&http_clone, &root_clone, &mut profile, &ep_clone, passive)
                    .await;
            (idx, outcome)
        });
    }

    let mut collected = Vec::new();
    while let Some(res) = join_set.join_next().await {
        if let Ok(pair) = res {
            collected.push(pair);
        }
    }
    collected.sort_by_key(|(idx, _)| *idx);
    collected
}

fn parse_lease_state(raw: Option<Vec<u8>>) -> QuotaPollLeaseState {
    raw.and_then(|bytes| serde_json::from_slice::<QuotaPollLeaseState>(&bytes).ok())
        .unwrap_or_default()
}

fn try_acquire_passive_poll_lease(
    vault_root: PathBuf,
    now_ms: i64,
    poll_interval_secs: u64,
) -> Result<PassiveLeaseAttempt, String> {
    let vault = Vault::open_at(vault_root)?;
    let now_secs = now_ms / 1000;
    let clamped_secs = poll_interval_secs.clamp(1, 3600) as i64;
    let min_gap_ms = (clamped_secs * 1000 * 4) / 5;

    vault.with_locked_aux_file(QUOTA_POLL_LEASE_FILENAME, |existing| {
        let mut state = parse_lease_state(existing);
        state
            .account_backoff_until
            .retain(|_, &mut until| until > now_secs);

        let within_lease = state.last_passive_poll_ms > 0
            && now_ms >= state.last_passive_poll_ms
            && (now_ms - state.last_passive_poll_ms) < min_gap_ms;
        if within_lease {
            return Ok((
                None,
                PassiveLeaseAttempt::Skipped(state.account_backoff_until),
            ));
        }

        state.last_passive_poll_ms = now_ms;
        state.leader_pid = std::process::id();
        let bytes = serde_json::to_vec(&state)
            .map_err(|e| format!("Failed serializing poll lease state: {}", e))?;
        Ok((
            Some(bytes),
            PassiveLeaseAttempt::Acquired(state.account_backoff_until),
        ))
    })
}

fn load_backoff_map(vault_root: PathBuf, now_secs: i64) -> Result<BTreeMap<String, i64>, String> {
    let vault = Vault::open_at(vault_root)?;
    let raw = vault.read_aux_file_locked(QUOTA_POLL_LEASE_FILENAME)?;
    let mut state = parse_lease_state(raw);
    state
        .account_backoff_until
        .retain(|_, &mut until| until > now_secs);
    Ok(state.account_backoff_until)
}

fn update_account_backoffs(
    vault_root: PathBuf,
    updates: &[(String, i64)],
    clears: &[String],
    now_secs: i64,
) -> Result<(), String> {
    let vault = Vault::open_at(vault_root)?;
    vault.with_locked_aux_file(QUOTA_POLL_LEASE_FILENAME, |existing| {
        let mut state = parse_lease_state(existing);
        state
            .account_backoff_until
            .retain(|_, &mut until| until > now_secs);
        for id in clears {
            state.account_backoff_until.remove(id);
        }
        for (id, until) in updates {
            if *until > now_secs {
                state
                    .account_backoff_until
                    .entry(id.clone())
                    .and_modify(|cur| *cur = (*cur).max(*until))
                    .or_insert(*until);
            }
        }
        let bytes = serde_json::to_vec(&state)
            .map_err(|e| format!("Failed serializing poll backoff state: {}", e))?;
        Ok((Some(bytes), ()))
    })
}

fn is_account_pre_failover_urgent(profile: &AccountProfile, threshold_pct: i32) -> bool {
    if profile.disabled || profile.banned || profile.validation_blocked {
        return true;
    }
    let Some(ref snap) = profile.quota else {
        return false;
    };
    if snap.is_forbidden {
        return true;
    }
    let (claude_pct, gemini_pct) = snap.summary_percentages();
    let min_pct = match (claude_pct, gemini_pct) {
        (Some(c), Some(g)) => Some(c.min(g)),
        (Some(c), None) => Some(c),
        (None, Some(g)) => Some(g),
        (None, None) => None,
    };
    min_pct.is_some_and(|pct| pct <= threshold_pct)
}

fn is_healthy_full_unused_standby(profile: &AccountProfile, snap: &QuotaSnapshot) -> bool {
    if snap.is_forbidden || profile.last_used > snap.last_updated {
        return false;
    }
    let mut non_weekly_found = false;
    let mut all_non_weekly_full = true;
    let mut any_bucket = false;
    let mut all_buckets_full = true;

    for group in &snap.groups {
        for bucket in &group.buckets {
            any_bucket = true;
            let is_full = bucket.remaining_fraction >= 0.995;
            all_buckets_full &= is_full;
            let win_tag = format!("{} {}", bucket.window, bucket.bucket_id).to_ascii_lowercase();
            if !win_tag.contains("week") && !win_tag.contains("7d") {
                non_weekly_found = true;
                all_non_weekly_full &= is_full;
            }
        }
    }

    if non_weekly_found {
        return all_non_weekly_full;
    }
    if any_bucket {
        return all_buckets_full;
    }
    if !snap.models.is_empty() {
        return snap.models.iter().all(|m| m.remaining_pct >= 100);
    }
    false
}

fn needs_legacy_tier_id_backfill(profile: &AccountProfile) -> bool {
    if profile.tier_id_checked {
        return false;
    }
    let cached_tier = profile
        .quota
        .as_ref()
        .and_then(|q| q.subscription_tier.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let has_tier_id = profile
        .quota
        .as_ref()
        .and_then(|q| q.subscription_tier_id.as_deref())
        .is_some_and(|s| !s.trim().is_empty());
    !has_tier_id
        && cached_tier.is_some_and(|t| crate::policy::plan_tier_priority(Some(t), None) == 0)
}

fn should_poll_standby_in_passive(
    profile: &AccountProfile,
    now_secs: i64,
    poll_interval_secs: u64,
    need_pre_failover_refresh: bool,
    backoff_until: Option<i64>,
) -> bool {
    if backoff_until.is_some_and(|until| until > now_secs) {
        return false;
    }
    if profile.disabled
        || profile.banned
        || profile.validation_blocked
        || profile.quota.as_ref().is_some_and(|q| q.is_forbidden)
    {
        return false;
    }

    let Some(ref snap) = profile.quota else {
        return true;
    };

    if needs_legacy_tier_id_backfill(profile) {
        return true;
    }

    let age_secs = now_secs.saturating_sub(snap.last_updated);
    if need_pre_failover_refresh {
        return age_secs >= (poll_interval_secs.max(60) as i64);
    }

    if is_healthy_full_unused_standby(profile, snap) {
        age_secs >= STANDBY_FULL_UNUSED_POLL_INTERVAL_SECS
    } else {
        age_secs >= STANDBY_NORMAL_POLL_INTERVAL_SECS
    }
}

fn cached_result_for_profile(
    profile: &AccountProfile,
    backoff_until: Option<i64>,
    now_secs: i64,
) -> AccountQuotaRefreshResult {
    let (claude_pct, gemini_pct) = profile
        .quota
        .as_ref()
        .map(QuotaSnapshot::summary_percentages)
        .unwrap_or((None, None));
    let subscription_tier = profile
        .quota
        .as_ref()
        .and_then(|q| q.subscription_tier.clone());
    let subscription_tier_id = profile
        .quota
        .as_ref()
        .and_then(|q| q.subscription_tier_id.clone());
    let is_blocked = profile.disabled
        || profile.banned
        || profile.validation_blocked
        || profile.quota.as_ref().is_some_and(|q| q.is_forbidden);
    let remaining_backoff = backoff_until
        .filter(|&u| u > now_secs)
        .map(|u| (u - now_secs) as u64);

    let error = if let Some(secs) = remaining_backoff {
        Some(format!(
            "Rate-limit cooldown active ({}s remaining); using cached quota",
            secs
        ))
    } else if is_blocked {
        profile
            .quota
            .as_ref()
            .and_then(|q| q.forbidden_reason.clone())
    } else {
        None
    };

    AccountQuotaRefreshResult {
        account_id: profile.id.clone(),
        email: profile.email.clone(),
        ok: !is_blocked && remaining_backoff.is_none(),
        claude_pct,
        gemini_pct,
        subscription_tier,
        subscription_tier_id,
        error,
        validation_url: if profile.validation_blocked {
            profile.validation_url.clone()
        } else {
            None
        },
        appeal_url: if profile.banned {
            profile.appeal_url.clone()
        } else {
            None
        },
        cached: true,
        retry_after_secs: remaining_backoff,
    }
}

/// Returns `true` when `v1internal:loadCodeAssist` should be queried for this profile.
/// Explicit manual refreshes always re-probe; passive polls reuse cached `project_id` +
/// `subscription_tier` for up to 24 hours, with a one-time backfill for legacy vaults that
/// cached a generic/unranked display label (e.g. `"Antigravity Starter Quota"`) before
/// `subscription_tier_id` persistence was introduced.
pub fn should_probe_code_assist_tier(
    profile: &AccountProfile,
    passive: bool,
    now_secs: i64,
) -> bool {
    if !passive || profile.validation_blocked || profile.banned {
        return true;
    }
    let has_project = profile
        .project_id
        .as_deref()
        .is_some_and(|s| !s.trim().is_empty());
    let has_tier = profile
        .quota
        .as_ref()
        .and_then(|q| q.subscription_tier.as_deref())
        .is_some_and(|s| !s.trim().is_empty());
    let fresh = profile
        .tier_checked_at
        .is_some_and(|ts| now_secs >= ts && now_secs - ts < TIER_CACHE_TTL_SECS);
    !(has_project && has_tier && fresh && !needs_legacy_tier_id_backfill(profile))
}

/// Parses an HTTP `Retry-After` header (integer seconds or HTTP-date) and clamps it to `[30, 900]` seconds.
pub fn parse_retry_after_secs(
    headers: &reqwest::header::HeaderMap,
    now: chrono::DateTime<chrono::Utc>,
) -> u64 {
    let Some(raw) = headers
        .get(reqwest::header::RETRY_AFTER)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return DEFAULT_RETRY_AFTER_SECS;
    };

    if let Ok(secs) = raw.parse::<u64>() {
        return secs.clamp(MIN_RETRY_AFTER_SECS, MAX_RETRY_AFTER_SECS);
    }
    if let Ok(dt) = chrono::DateTime::parse_from_rfc2822(raw) {
        let delta = dt.timestamp().saturating_sub(now.timestamp()).max(0) as u64;
        return delta.clamp(MIN_RETRY_AFTER_SECS, MAX_RETRY_AFTER_SECS);
    }
    DEFAULT_RETRY_AFTER_SECS
}

async fn persist_profile_if_exists(vault_root: &Path, profile: &AccountProfile) {
    let root = vault_root.to_path_buf();
    let snapshot = profile.clone();
    let account_id = snapshot.id.clone();
    match tokio::task::spawn_blocking(move || {
        let blocking_vault = Vault::open_at(root)?;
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
    vault_root: &Path,
    profile: &mut AccountProfile,
    refresh_err: &str,
    profile_dirty: bool,
) -> SingleRefreshOutcome {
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
                    subscription_tier_id: None,
                    last_updated: now,
                    is_forbidden: true,
                    forbidden_reason: Some(safe_err.clone()),
                });
            }
        }
        persist_profile_if_exists(vault_root, profile).await;
    } else if profile_dirty {
        persist_profile_if_exists(vault_root, profile).await;
    }
    SingleRefreshOutcome {
        result: AccountQuotaRefreshResult {
            account_id: profile.id.clone(),
            email: profile.email.clone(),
            ok: false,
            claude_pct: None,
            gemini_pct: None,
            subscription_tier: profile
                .quota
                .as_ref()
                .and_then(|q| q.subscription_tier.clone()),
            subscription_tier_id: profile
                .quota
                .as_ref()
                .and_then(|q| q.subscription_tier_id.clone()),
            error: Some(safe_err),
            validation_url: None,
            appeal_url: None,
            cached: false,
            retry_after_secs: None,
        },
        profile: profile.clone(),
        backoff_until: None,
        clear_backoff: false,
    }
}

async fn handle_rate_limited_outcome(
    vault_root: &Path,
    profile: &mut AccountProfile,
    retry_after_secs: u64,
    profile_dirty: bool,
    preserved_tier: Option<String>,
    preserved_tier_id: Option<String>,
) -> SingleRefreshOutcome {
    if profile_dirty {
        persist_profile_if_exists(vault_root, profile).await;
    }
    let now = chrono::Utc::now().timestamp();
    let backoff_until = now.saturating_add(retry_after_secs as i64);
    let (cached_claude, cached_gemini) = profile
        .quota
        .as_ref()
        .map(QuotaSnapshot::summary_percentages)
        .unwrap_or((None, None));
    tracing::warn!(
        account_id = %profile.id,
        retry_after_secs,
        "Cloud Code quota endpoint rate-limited (HTTP 429); preserving cached quota and backing off"
    );
    SingleRefreshOutcome {
        result: AccountQuotaRefreshResult {
            account_id: profile.id.clone(),
            email: profile.email.clone(),
            ok: false,
            claude_pct: cached_claude,
            gemini_pct: cached_gemini,
            subscription_tier: preserved_tier,
            subscription_tier_id: preserved_tier_id,
            error: Some(format!(
                "Cloud Code quota endpoint rate-limited (HTTP 429); backing off for {}s",
                retry_after_secs
            )),
            validation_url: None,
            appeal_url: None,
            cached: true,
            retry_after_secs: Some(retry_after_secs),
        },
        profile: profile.clone(),
        backoff_until: Some(backoff_until),
        clear_backoff: false,
    }
}

async fn refresh_single_profile(
    http: &reqwest::Client,
    vault_root: &Path,
    profile: &mut AccountProfile,
    endpoints: &OwnedCloudCodeEndpoints,
    passive: bool,
) -> SingleRefreshOutcome {
    let mut grants_mutated = match ensure_fresh_grants(profile, false).await {
        Ok(mutated) => mutated,
        Err(refresh_err) => {
            return handle_refresh_grant_error(vault_root, profile, &refresh_err, false).await;
        }
    };

    let now = chrono::Utc::now().timestamp();
    let Some((_, mut grant)) = select_fresh_quota_grant(profile, now) else {
        if grants_mutated {
            persist_profile_if_exists(vault_root, profile).await;
        }
        return SingleRefreshOutcome {
            result: AccountQuotaRefreshResult {
                account_id: profile.id.clone(),
                email: profile.email.clone(),
                ok: false,
                claude_pct: None,
                gemini_pct: None,
                subscription_tier: profile
                    .quota
                    .as_ref()
                    .and_then(|q| q.subscription_tier.clone()),
                subscription_tier_id: profile
                    .quota
                    .as_ref()
                    .and_then(|q| q.subscription_tier_id.clone()),
                error: Some("No active OAuth grant available".to_string()),
                validation_url: None,
                appeal_url: None,
                cached: false,
                retry_after_secs: None,
            },
            profile: profile.clone(),
            backoff_until: None,
            clear_backoff: false,
        };
    };

    let ua = build_hub_user_agent_async().await;
    let load_refs = endpoints.load_refs();
    let summary_refs = endpoints.summary_refs();
    let models_refs = endpoints.models_refs();

    let mut discovered_proj: Option<String> = None;
    let mut tier: Option<String> = None;
    let mut tier_id: Option<String> = None;
    let mut load_account_block: Option<QuotaQueryError> = None;
    let mut tier_probed = false;
    let mut tier_meta_mutated = false;

    if should_probe_code_assist_tier(profile, passive, now) {
        tier_probed = true;
        match probe_code_assist_tier(http, &grant.access_token, &ua, &load_refs).await {
            Ok(probe) => {
                discovered_proj = probe.project_id;
                tier = probe.tier_name;
                tier_id = probe.tier_id;
                load_account_block = probe.account_block;
                if let Some(ref pid) = discovered_proj {
                    profile.project_id = Some(pid.clone());
                    tier_meta_mutated = true;
                }
                if tier.is_some() || tier_id.is_some() {
                    if let Some(ref mut q) = profile.quota {
                        q.subscription_tier = tier.clone();
                        q.subscription_tier_id = tier_id.clone();
                    }
                    tier_meta_mutated = true;
                }
                if load_account_block.is_none()
                    && (discovered_proj.is_some() || tier.is_some() || tier_id.is_some())
                {
                    profile.tier_checked_at = Some(now);
                    profile.tier_id_checked = true;
                    tier_meta_mutated = true;
                }
            }
            Err(retry_after_secs) => {
                let preserved_tier = profile
                    .quota
                    .as_ref()
                    .and_then(|q| q.subscription_tier.clone());
                let preserved_tier_id = profile
                    .quota
                    .as_ref()
                    .and_then(|q| q.subscription_tier_id.clone());
                return handle_rate_limited_outcome(
                    vault_root,
                    profile,
                    retry_after_secs,
                    grants_mutated,
                    preserved_tier,
                    preserved_tier_id,
                )
                .await;
            }
        }
    }

    let mut effective_project = profile
        .project_id
        .as_deref()
        .unwrap_or(CONSUMER_DEFAULT_PROJECT)
        .to_string();

    let mut summary_res =
        if let Some(block) = take_actionable_account_block(&mut load_account_block) {
            Err(block)
        } else {
            query_grouped_summary(
                http,
                &grant.access_token,
                &ua,
                &effective_project,
                &summary_refs,
            )
            .await
        };

    if matches!(summary_res, Err(QuotaQueryError::Unauthorized)) {
        match ensure_fresh_grants(profile, true).await {
            Ok(mutated) => {
                grants_mutated |= mutated;
                let retry_now = chrono::Utc::now().timestamp();
                let Some((_, refreshed_grant)) = select_fresh_quota_grant(profile, retry_now)
                else {
                    if grants_mutated || tier_meta_mutated {
                        persist_profile_if_exists(vault_root, profile).await;
                    }
                    let (fallback_tier, fallback_tier_id) = if tier.is_some() || tier_id.is_some() {
                        (tier.clone(), tier_id.clone())
                    } else {
                        (
                            profile
                                .quota
                                .as_ref()
                                .and_then(|q| q.subscription_tier.clone()),
                            profile
                                .quota
                                .as_ref()
                                .and_then(|q| q.subscription_tier_id.clone()),
                        )
                    };
                    return SingleRefreshOutcome {
                        result: AccountQuotaRefreshResult {
                            account_id: profile.id.clone(),
                            email: profile.email.clone(),
                            ok: false,
                            claude_pct: None,
                            gemini_pct: None,
                            subscription_tier: fallback_tier,
                            subscription_tier_id: fallback_tier_id,
                            error: Some("No active OAuth grant available".to_string()),
                            validation_url: None,
                            appeal_url: None,
                            cached: false,
                            retry_after_secs: None,
                        },
                        profile: profile.clone(),
                        backoff_until: None,
                        clear_backoff: false,
                    };
                };
                grant = refreshed_grant;
                if tier_probed
                    && ((discovered_proj.is_none() && tier.is_none() && tier_id.is_none())
                        || load_account_block.is_some())
                {
                    match probe_code_assist_tier(http, &grant.access_token, &ua, &load_refs).await {
                        Ok(retry_probe) => {
                            if let Some(ref pid) = retry_probe.project_id {
                                profile.project_id = Some(pid.clone());
                                tier_meta_mutated = true;
                            }
                            if retry_probe.tier_name.is_some() || retry_probe.tier_id.is_some() {
                                if let Some(ref mut q) = profile.quota {
                                    q.subscription_tier = retry_probe.tier_name.clone();
                                    q.subscription_tier_id = retry_probe.tier_id.clone();
                                }
                                tier_meta_mutated = true;
                            }
                            if retry_probe.account_block.is_none()
                                && (retry_probe.project_id.is_some()
                                    || retry_probe.tier_name.is_some()
                                    || retry_probe.tier_id.is_some())
                            {
                                profile.tier_checked_at = Some(retry_now);
                                profile.tier_id_checked = true;
                                tier_meta_mutated = true;
                            }
                            tier = retry_probe.tier_name;
                            tier_id = retry_probe.tier_id;
                            load_account_block = retry_probe.account_block;
                        }
                        Err(retry_after_secs) => {
                            let preserved_tier = profile
                                .quota
                                .as_ref()
                                .and_then(|q| q.subscription_tier.clone());
                            let preserved_tier_id = profile
                                .quota
                                .as_ref()
                                .and_then(|q| q.subscription_tier_id.clone());
                            return handle_rate_limited_outcome(
                                vault_root,
                                profile,
                                retry_after_secs,
                                grants_mutated || tier_meta_mutated,
                                preserved_tier,
                                preserved_tier_id,
                            )
                            .await;
                        }
                    }
                }
                effective_project = profile
                    .project_id
                    .as_deref()
                    .unwrap_or(CONSUMER_DEFAULT_PROJECT)
                    .to_string();
                summary_res =
                    if let Some(block) = take_actionable_account_block(&mut load_account_block) {
                        Err(block)
                    } else {
                        query_grouped_summary(
                            http,
                            &grant.access_token,
                            &ua,
                            &effective_project,
                            &summary_refs,
                        )
                        .await
                    };
            }
            Err(refresh_err) => {
                return handle_refresh_grant_error(
                    vault_root,
                    profile,
                    &refresh_err,
                    grants_mutated || tier_meta_mutated,
                )
                .await;
            }
        }
    }

    if let Some(load_block) = load_account_block {
        let keep_summary_err = matches!(
            summary_res,
            Err(QuotaQueryError::RateLimited { .. })
                | Err(QuotaQueryError::ValidationBlocked {
                    validation_url: Some(_),
                    ..
                })
                | Err(QuotaQueryError::Suspended {
                    appeal_url: Some(_),
                    ..
                })
        );
        if !keep_summary_err {
            summary_res = Err(load_block);
        }
    }

    let now = chrono::Utc::now().timestamp();
    let profile_dirty = grants_mutated || tier_meta_mutated;
    let (preserved_tier, preserved_tier_id) = if tier.is_some() || tier_id.is_some() {
        (tier.clone(), tier_id.clone())
    } else {
        (
            profile
                .quota
                .as_ref()
                .and_then(|q| q.subscription_tier.clone()),
            profile
                .quota
                .as_ref()
                .and_then(|q| q.subscription_tier_id.clone()),
        )
    };

    match summary_res {
        Ok((groups, wire_models)) => {
            let (effective_groups, models) = if groups.is_empty() {
                let models = match query_available_models(
                    http,
                    &grant.access_token,
                    &ua,
                    &effective_project,
                    &models_refs,
                )
                .await
                {
                    Ok(m) => m,
                    Err(QuotaQueryError::RateLimited { retry_after_secs }) => {
                        return handle_rate_limited_outcome(
                            vault_root,
                            profile,
                            retry_after_secs,
                            profile_dirty,
                            preserved_tier,
                            preserved_tier_id,
                        )
                        .await;
                    }
                    Err(QuotaQueryError::ValidationBlocked {
                        reason,
                        validation_url,
                    }) => {
                        return handle_validation_blocked_outcome(
                            vault_root,
                            profile,
                            &reason,
                            validation_url,
                            now,
                            preserved_tier,
                            preserved_tier_id,
                        )
                        .await;
                    }
                    Err(QuotaQueryError::Suspended { reason, appeal_url }) => {
                        return handle_suspended_outcome(
                            vault_root,
                            profile,
                            &reason,
                            appeal_url,
                            now,
                            preserved_tier,
                            preserved_tier_id,
                        )
                        .await;
                    }
                    Err(_) => Vec::new(),
                };
                if models.is_empty() {
                    if profile_dirty {
                        persist_profile_if_exists(vault_root, profile).await;
                    }
                    return SingleRefreshOutcome {
                        result: AccountQuotaRefreshResult {
                            account_id: profile.id.clone(),
                            email: profile.email.clone(),
                            ok: false,
                            claude_pct: None,
                            gemini_pct: None,
                            subscription_tier: preserved_tier,
                            subscription_tier_id: preserved_tier_id,
                            error: Some(
                                "Cloud Code quota service returned no quota buckets".to_string(),
                            ),
                            validation_url: None,
                            appeal_url: None,
                            cached: false,
                            retry_after_secs: None,
                        },
                        profile: profile.clone(),
                        backoff_until: None,
                        clear_backoff: false,
                    };
                }
                (synthesize_groups_from_models(&models), models)
            } else {
                let prev_models = profile
                    .quota
                    .as_ref()
                    .map(|q| q.models.as_slice())
                    .unwrap_or(&[]);
                let merged_models = merge_summary_models(&groups, wire_models, prev_models);
                (groups, merged_models)
            };
            let snapshot = QuotaSnapshot {
                groups: effective_groups,
                models,
                subscription_tier: preserved_tier,
                subscription_tier_id: preserved_tier_id,
                last_updated: now,
                is_forbidden: false,
                forbidden_reason: None,
            };
            let (claude_pct, gemini_pct) = snapshot.summary_percentages();
            let sub_tier = snapshot.subscription_tier.clone();
            let sub_tier_id = snapshot.subscription_tier_id.clone();
            profile.validation_blocked = false;
            profile.banned = false;
            profile.validation_url = None;
            profile.appeal_url = None;
            profile.quota = Some(snapshot);
            persist_profile_if_exists(vault_root, profile).await;

            SingleRefreshOutcome {
                result: AccountQuotaRefreshResult {
                    account_id: profile.id.clone(),
                    email: profile.email.clone(),
                    ok: true,
                    claude_pct,
                    gemini_pct,
                    subscription_tier: sub_tier,
                    subscription_tier_id: sub_tier_id,
                    error: None,
                    validation_url: None,
                    appeal_url: None,
                    cached: false,
                    retry_after_secs: None,
                },
                profile: profile.clone(),
                backoff_until: None,
                clear_backoff: true,
            }
        }
        Err(QuotaQueryError::RateLimited { retry_after_secs }) => {
            handle_rate_limited_outcome(
                vault_root,
                profile,
                retry_after_secs,
                profile_dirty,
                preserved_tier,
                preserved_tier_id,
            )
            .await
        }
        Err(QuotaQueryError::ValidationBlocked {
            reason,
            validation_url,
        }) => {
            handle_validation_blocked_outcome(
                vault_root,
                profile,
                &reason,
                validation_url,
                now,
                preserved_tier,
                preserved_tier_id,
            )
            .await
        }
        Err(QuotaQueryError::Suspended { reason, appeal_url }) => {
            handle_suspended_outcome(
                vault_root,
                profile,
                &reason,
                appeal_url,
                now,
                preserved_tier,
                preserved_tier_id,
            )
            .await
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
                    q.subscription_tier = preserved_tier.clone();
                    q.subscription_tier_id = preserved_tier_id.clone();
                }
                None => {
                    profile.quota = Some(QuotaSnapshot {
                        groups: Vec::new(),
                        models: Vec::new(),
                        subscription_tier: preserved_tier.clone(),
                        subscription_tier_id: preserved_tier_id.clone(),
                        last_updated: now,
                        is_forbidden: true,
                        forbidden_reason: Some(safe_reason.clone()),
                    });
                }
            }
            persist_profile_if_exists(vault_root, profile).await;
            SingleRefreshOutcome {
                result: AccountQuotaRefreshResult {
                    account_id: profile.id.clone(),
                    email: profile.email.clone(),
                    ok: false,
                    claude_pct: None,
                    gemini_pct: None,
                    subscription_tier: preserved_tier,
                    subscription_tier_id: preserved_tier_id,
                    error: Some(safe_reason),
                    validation_url: None,
                    appeal_url: None,
                    cached: false,
                    retry_after_secs: None,
                },
                profile: profile.clone(),
                backoff_until: None,
                clear_backoff: false,
            }
        }
        Err(QuotaQueryError::Unauthorized) => {
            if profile_dirty {
                persist_profile_if_exists(vault_root, profile).await;
            }
            SingleRefreshOutcome {
                result: AccountQuotaRefreshResult {
                    account_id: profile.id.clone(),
                    email: profile.email.clone(),
                    ok: false,
                    claude_pct: None,
                    gemini_pct: None,
                    subscription_tier: preserved_tier,
                    subscription_tier_id: preserved_tier_id,
                    error: Some(
                        "Cloud Code quota endpoint rejected access token (HTTP 401 Unauthorized)"
                            .to_string(),
                    ),
                    validation_url: None,
                    appeal_url: None,
                    cached: false,
                    retry_after_secs: None,
                },
                profile: profile.clone(),
                backoff_until: None,
                clear_backoff: false,
            }
        }
        Err(QuotaQueryError::Unavailable) => {
            let models = match query_available_models(
                http,
                &grant.access_token,
                &ua,
                &effective_project,
                &models_refs,
            )
            .await
            {
                Ok(m) => m,
                Err(QuotaQueryError::RateLimited { retry_after_secs }) => {
                    return handle_rate_limited_outcome(
                        vault_root,
                        profile,
                        retry_after_secs,
                        profile_dirty,
                        preserved_tier,
                        preserved_tier_id,
                    )
                    .await;
                }
                Err(QuotaQueryError::ValidationBlocked {
                    reason,
                    validation_url,
                }) => {
                    return handle_validation_blocked_outcome(
                        vault_root,
                        profile,
                        &reason,
                        validation_url,
                        now,
                        preserved_tier,
                        preserved_tier_id,
                    )
                    .await;
                }
                Err(QuotaQueryError::Suspended { reason, appeal_url }) => {
                    return handle_suspended_outcome(
                        vault_root,
                        profile,
                        &reason,
                        appeal_url,
                        now,
                        preserved_tier,
                        preserved_tier_id,
                    )
                    .await;
                }
                Err(_) => Vec::new(),
            };
            if models.is_empty() {
                if profile_dirty {
                    persist_profile_if_exists(vault_root, profile).await;
                }
                return SingleRefreshOutcome {
                    result: AccountQuotaRefreshResult {
                        account_id: profile.id.clone(),
                        email: profile.email.clone(),
                        ok: false,
                        claude_pct: None,
                        gemini_pct: None,
                        subscription_tier: preserved_tier,
                        subscription_tier_id: preserved_tier_id,
                        error: Some(
                            "Cloud Code quota service returned no quota buckets".to_string(),
                        ),
                        validation_url: None,
                        appeal_url: None,
                        cached: false,
                        retry_after_secs: None,
                    },
                    profile: profile.clone(),
                    backoff_until: None,
                    clear_backoff: false,
                };
            }
            let synthesized_groups = synthesize_groups_from_models(&models);
            let snapshot = QuotaSnapshot {
                groups: synthesized_groups,
                models,
                subscription_tier: preserved_tier,
                subscription_tier_id: preserved_tier_id,
                last_updated: now,
                is_forbidden: false,
                forbidden_reason: None,
            };
            let (claude_pct, gemini_pct) = snapshot.summary_percentages();
            let sub_tier = snapshot.subscription_tier.clone();
            let sub_tier_id = snapshot.subscription_tier_id.clone();
            profile.validation_blocked = false;
            profile.banned = false;
            profile.validation_url = None;
            profile.appeal_url = None;
            profile.quota = Some(snapshot);
            persist_profile_if_exists(vault_root, profile).await;
            SingleRefreshOutcome {
                result: AccountQuotaRefreshResult {
                    account_id: profile.id.clone(),
                    email: profile.email.clone(),
                    ok: true,
                    claude_pct,
                    gemini_pct,
                    subscription_tier: sub_tier,
                    subscription_tier_id: sub_tier_id,
                    error: None,
                    validation_url: None,
                    appeal_url: None,
                    cached: false,
                    retry_after_secs: None,
                },
                profile: profile.clone(),
                backoff_until: None,
                clear_backoff: true,
            }
        }
    }
}

struct CodeAssistTierProbe {
    project_id: Option<String>,
    tier_name: Option<String>,
    tier_id: Option<String>,
    account_block: Option<QuotaQueryError>,
}

fn take_actionable_account_block(slot: &mut Option<QuotaQueryError>) -> Option<QuotaQueryError> {
    let has_action_url = matches!(
        slot.as_ref(),
        Some(QuotaQueryError::ValidationBlocked {
            validation_url: Some(_),
            ..
        }) | Some(QuotaQueryError::Suspended {
            appeal_url: Some(_),
            ..
        })
    );
    if has_action_url {
        slot.take()
    } else {
        None
    }
}

fn classify_cloudcode_account_block(err_text: &str) -> Option<QuotaQueryError> {
    let lower = err_text.to_ascii_lowercase();
    if lower.contains("validation_required")
        || lower.contains("verify your account")
        || lower.contains("validation_url")
    {
        let validation_url = extract_google_action_url(err_text, false);
        return Some(QuotaQueryError::ValidationBlocked {
            reason: err_text.to_string(),
            validation_url,
        });
    }
    if lower.contains("tos_violation")
        || lower.contains("account has been disabled")
        || lower.contains("appeal_url")
    {
        let appeal_url = extract_google_action_url(err_text, true);
        return Some(QuotaQueryError::Suspended {
            reason: err_text.to_string(),
            appeal_url,
        });
    }
    None
}

fn extract_load_code_assist_ineligible_block(
    doc: &Value,
    has_current_tier: bool,
) -> Option<QuotaQueryError> {
    if has_current_tier {
        return None;
    }
    let tiers = doc.get("ineligibleTiers")?.as_array()?;
    for entry in tiers {
        let reason_code = entry
            .get("reasonCode")
            .or_else(|| entry.get("reason_code"))
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default();
        let reason_msg = entry
            .get("validationErrorMessage")
            .or_else(|| entry.get("validation_error_message"))
            .or_else(|| entry.get("reasonMessage"))
            .or_else(|| entry.get("reason_message"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let raw_validation_url = entry
            .get("validationUrl")
            .or_else(|| entry.get("validation_url"))
            .and_then(Value::as_str)
            .and_then(sanitize_google_action_url)
            .or_else(|| {
                entry
                    .get("validationLearnMoreUrl")
                    .or_else(|| entry.get("validation_learn_more_url"))
                    .and_then(Value::as_str)
                    .and_then(sanitize_google_action_url)
            });

        let code_lower = reason_code.to_ascii_lowercase();
        let msg_lower = reason_msg.unwrap_or_default().to_ascii_lowercase();
        if code_lower == "validation_required"
            || msg_lower.contains("validation_required")
            || msg_lower.contains("verify your account")
            || (raw_validation_url.is_some() && code_lower.contains("validation"))
        {
            let reason = match (reason_code.is_empty(), reason_msg) {
                (false, Some(msg)) => format!("{}: {}", reason_code, msg),
                (false, None) => reason_code.to_string(),
                (true, Some(msg)) => msg.to_string(),
                (true, None) => "VALIDATION_REQUIRED".to_string(),
            };
            return Some(QuotaQueryError::ValidationBlocked {
                reason,
                validation_url: raw_validation_url,
            });
        }

        if code_lower == "tos_violation" || msg_lower.contains("account has been disabled") {
            let appeal_url = entry
                .get("appealUrl")
                .or_else(|| entry.get("appeal_url"))
                .and_then(Value::as_str)
                .and_then(sanitize_google_action_url);
            let reason = reason_msg
                .map(str::to_string)
                .unwrap_or_else(|| "TOS_VIOLATION".to_string());
            return Some(QuotaQueryError::Suspended { reason, appeal_url });
        }
    }
    None
}

async fn handle_validation_blocked_outcome(
    vault_root: &Path,
    profile: &mut AccountProfile,
    reason: &str,
    validation_url: Option<String>,
    now: i64,
    preserved_tier: Option<String>,
    preserved_tier_id: Option<String>,
) -> SingleRefreshOutcome {
    let safe_reason = crate::utils::redact::redact_secrets(reason);
    profile.validation_blocked = true;
    profile.banned = false;
    profile.validation_url = validation_url.clone();
    profile.appeal_url = None;
    profile.tier_checked_at = None;
    match profile.quota {
        Some(ref mut q) => {
            q.is_forbidden = true;
            q.forbidden_reason = Some(safe_reason.clone());
            q.last_updated = now;
            q.subscription_tier = preserved_tier.clone();
            q.subscription_tier_id = preserved_tier_id.clone();
        }
        None => {
            profile.quota = Some(QuotaSnapshot {
                groups: Vec::new(),
                models: Vec::new(),
                subscription_tier: preserved_tier.clone(),
                subscription_tier_id: preserved_tier_id.clone(),
                last_updated: now,
                is_forbidden: true,
                forbidden_reason: Some(safe_reason.clone()),
            });
        }
    }
    persist_profile_if_exists(vault_root, profile).await;
    SingleRefreshOutcome {
        result: AccountQuotaRefreshResult {
            account_id: profile.id.clone(),
            email: profile.email.clone(),
            ok: false,
            claude_pct: None,
            gemini_pct: None,
            subscription_tier: preserved_tier,
            subscription_tier_id: preserved_tier_id,
            error: Some(safe_reason),
            validation_url,
            appeal_url: None,
            cached: false,
            retry_after_secs: None,
        },
        profile: profile.clone(),
        backoff_until: None,
        clear_backoff: false,
    }
}

async fn handle_suspended_outcome(
    vault_root: &Path,
    profile: &mut AccountProfile,
    reason: &str,
    appeal_url: Option<String>,
    now: i64,
    preserved_tier: Option<String>,
    preserved_tier_id: Option<String>,
) -> SingleRefreshOutcome {
    let safe_reason = crate::utils::redact::redact_secrets(reason);
    profile.banned = true;
    profile.validation_blocked = false;
    profile.validation_url = None;
    profile.appeal_url = appeal_url.clone();
    profile.tier_checked_at = None;
    profile.quota = Some(QuotaSnapshot {
        groups: Vec::new(),
        models: Vec::new(),
        subscription_tier: preserved_tier.clone(),
        subscription_tier_id: preserved_tier_id.clone(),
        last_updated: now,
        is_forbidden: true,
        forbidden_reason: Some(safe_reason.clone()),
    });
    persist_profile_if_exists(vault_root, profile).await;
    SingleRefreshOutcome {
        result: AccountQuotaRefreshResult {
            account_id: profile.id.clone(),
            email: profile.email.clone(),
            ok: false,
            claude_pct: None,
            gemini_pct: None,
            subscription_tier: preserved_tier,
            subscription_tier_id: preserved_tier_id,
            error: Some(safe_reason),
            validation_url: None,
            appeal_url,
            cached: false,
            retry_after_secs: None,
        },
        profile: profile.clone(),
        backoff_until: None,
        clear_backoff: false,
    }
}

async fn probe_code_assist_tier(
    http: &reqwest::Client,
    token: &str,
    ua: &str,
    load_endpoints: &[&str],
) -> Result<CodeAssistTierProbe, u64> {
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
        if resp.status() == reqwest::StatusCode::TOO_MANY_REQUESTS {
            let retry_after = parse_retry_after_secs(resp.headers(), chrono::Utc::now());
            return Err(retry_after);
        }
        if resp.status() == reqwest::StatusCode::FORBIDDEN {
            let err_text = resp.text().await.unwrap_or_default();
            if let Some(account_block) = classify_cloudcode_account_block(&err_text) {
                return Ok(CodeAssistTierProbe {
                    project_id: None,
                    tier_name: None,
                    tier_id: None,
                    account_block: Some(account_block),
                });
            }
            continue;
        }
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
        let extract_tier = |node: &Value| -> (Option<String>, Option<String>) {
            let clean = |key: &str| {
                node.get(key)
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
            };
            let name = clean("name");
            let id = clean("id");
            (name.or_else(|| id.clone()), id)
        };
        let current_tier = doc
            .get("currentTier")
            .map(extract_tier)
            .unwrap_or((None, None));
        let has_current_tier = current_tier.0.is_some() || current_tier.1.is_some();
        let paid_tier = doc
            .get("paidTier")
            .map(extract_tier)
            .unwrap_or((None, None));
        let (tier_name, tier_id) = if paid_tier.0.is_some() || paid_tier.1.is_some() {
            paid_tier
        } else {
            current_tier
        };
        let account_block = extract_load_code_assist_ineligible_block(&doc, has_current_tier);
        return Ok(CodeAssistTierProbe {
            project_id: proj,
            tier_name,
            tier_id,
            account_block,
        });
    }
    Ok(CodeAssistTierProbe {
        project_id: None,
        tier_name: None,
        tier_id: None,
        account_block: None,
    })
}

fn is_internal_google_sandbox_endpoint(endpoint: &str) -> bool {
    let Ok(parsed) = url::Url::parse(endpoint) else {
        return false;
    };
    let Some(host) = parsed.host_str() else {
        return false;
    };
    if host.eq_ignore_ascii_case("sandbox.googleapis.com")
        || host
            .to_ascii_lowercase()
            .ends_with(".sandbox.googleapis.com")
    {
        return true;
    }
    (host == "127.0.0.1" || host.eq_ignore_ascii_case("localhost") || host == "[::1]")
        && parsed.path().starts_with("/__internal_sandbox__/")
}

async fn query_grouped_summary(
    http: &reqwest::Client,
    token: &str,
    ua: &str,
    project_id: &str,
    summary_endpoints: &[&str],
) -> Result<(Vec<QuotaGroup>, Vec<ModelQuotaEntry>), QuotaQueryError> {
    let body = json!({ "project": project_id });
    let mut attach_consumer_header = project_id == CONSUMER_DEFAULT_PROJECT;
    let mut last_generic_forbidden: Option<String> = None;
    let all_endpoints_are_sandbox = !summary_endpoints.is_empty()
        && summary_endpoints
            .iter()
            .all(|ep| is_internal_google_sandbox_endpoint(ep));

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
            if code == reqwest::StatusCode::TOO_MANY_REQUESTS {
                let retry_after_secs = parse_retry_after_secs(resp.headers(), chrono::Utc::now());
                return Err(QuotaQueryError::RateLimited { retry_after_secs });
            }
            if code == reqwest::StatusCode::UNAUTHORIZED {
                return Err(QuotaQueryError::Unauthorized);
            }
            if code == reqwest::StatusCode::FORBIDDEN {
                let err_text = resp.text().await.unwrap_or_default();
                if let Some(account_block) = classify_cloudcode_account_block(&err_text) {
                    return Err(account_block);
                }
                let lower = err_text.to_ascii_lowercase();
                if !attach_consumer_header
                    && pass == 0
                    && lower.contains("consumer")
                    && (lower.contains("track") || lower.contains("subscription"))
                {
                    attach_consumer_header = true;
                    continue;
                }
                if (!is_internal_google_sandbox_endpoint(endpoint) || all_endpoints_are_sandbox)
                    && last_generic_forbidden.is_none()
                {
                    last_generic_forbidden = Some(err_text);
                }
                break;
            }
            if !code.is_success() {
                break;
            }
            let Ok(parsed) = resp.json::<WireQuotaSummary>().await else {
                break;
            };

            let mut groups: Vec<QuotaGroup> = Vec::new();
            let mut wire_models: Vec<ModelQuotaEntry> = Vec::new();

            for g in parsed.groups {
                let group_name = g.display_name.unwrap_or_else(|| "Models".to_string());
                let group_model_ids: Vec<String> = g
                    .model_ids
                    .into_iter()
                    .chain(g.models)
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect();

                let mut buckets: Vec<QuotaBucket> = Vec::new();
                let mut primary_bucket_pct: Option<(i32, Option<String>)> = None;

                for b in g.buckets {
                    let Some(fraction) = b.remaining_fraction else {
                        continue;
                    };
                    let id = b.bucket_id.unwrap_or_default();
                    let win = b.window.unwrap_or_else(|| {
                        let l = id.to_ascii_lowercase();
                        if l.contains("week") || l.contains("7d") {
                            "weekly".to_string()
                        } else {
                            "5h".to_string()
                        }
                    });
                    let clamped = fraction.clamp(0.0, 1.0);
                    let pct = fraction_to_pct(clamped);
                    let is_weekly = {
                        let tag = format!("{} {}", win, id).to_ascii_lowercase();
                        tag.contains("week") || tag.contains("7d")
                    };

                    if !is_weekly
                        && primary_bucket_pct
                            .as_ref()
                            .map_or(true, |(cur, _)| pct < *cur)
                    {
                        primary_bucket_pct = Some((pct, b.reset_time.clone()));
                    }

                    for mid in b.model_ids.into_iter().chain(b.models) {
                        let clean = mid.trim();
                        if !clean.is_empty() && !is_weekly {
                            wire_models.push(ModelQuotaEntry {
                                model_id: clean.to_string(),
                                display_name: b
                                    .display_name
                                    .clone()
                                    .or_else(|| Some(group_name.clone())),
                                remaining_pct: pct,
                                reset_time: b.reset_time.clone(),
                            });
                        }
                    }

                    buckets.push(QuotaBucket {
                        bucket_id: id,
                        window: win,
                        remaining_fraction: clamped,
                        reset_time: b.reset_time,
                        display_name: b.display_name,
                    });
                }

                if buckets.is_empty() {
                    continue;
                }

                if !group_model_ids.is_empty() {
                    let (pct, reset_time) = primary_bucket_pct.unwrap_or_else(|| {
                        let first = &buckets[0];
                        (
                            fraction_to_pct(first.remaining_fraction),
                            first.reset_time.clone(),
                        )
                    });
                    for mid in group_model_ids {
                        wire_models.push(ModelQuotaEntry {
                            model_id: mid,
                            display_name: Some(group_name.clone()),
                            remaining_pct: pct,
                            reset_time: reset_time.clone(),
                        });
                    }
                }

                groups.push(QuotaGroup {
                    display_name: group_name,
                    buckets,
                });
            }

            return Ok((groups, wire_models));
        }
    }

    if let Some(reason) = last_generic_forbidden {
        return Err(QuotaQueryError::Forbidden { reason });
    }
    Err(QuotaQueryError::Unavailable)
}

fn merge_summary_models(
    groups: &[QuotaGroup],
    wire_models: Vec<ModelQuotaEntry>,
    previous_models: &[ModelQuotaEntry],
) -> Vec<ModelQuotaEntry> {
    let temp_snap = QuotaSnapshot {
        groups: groups.to_vec(),
        models: Vec::new(),
        subscription_tier: None,
        subscription_tier_id: None,
        last_updated: 0,
        is_forbidden: false,
        forbidden_reason: None,
    };
    let (fresh_claude_pct, fresh_gemini_pct) = temp_snap.summary_percentages();

    let mut out: Vec<ModelQuotaEntry> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    for entry in wire_models {
        let key = entry.model_id.trim().to_ascii_lowercase();
        if !key.is_empty() && seen.insert(key) {
            out.push(entry);
        }
    }

    // Synthesize primary bucket entries from groups so `NamedModel` works reliably even
    // when upstream `retrieveUserQuotaSummary` only returns grouped buckets.
    for group in groups {
        let mut added_non_weekly = false;
        for bucket in &group.buckets {
            let win_tag = format!("{} {}", bucket.window, bucket.bucket_id).to_ascii_lowercase();
            if win_tag.contains("week") || win_tag.contains("7d") {
                continue;
            }
            added_non_weekly = true;
            let model_id = if bucket.bucket_id.trim().is_empty() {
                group.display_name.clone()
            } else {
                bucket.bucket_id.clone()
            };
            let key = model_id.trim().to_ascii_lowercase();
            if !key.is_empty() && seen.insert(key) {
                out.push(ModelQuotaEntry {
                    model_id,
                    display_name: bucket
                        .display_name
                        .clone()
                        .or_else(|| Some(group.display_name.clone())),
                    remaining_pct: fraction_to_pct(bucket.remaining_fraction),
                    reset_time: bucket.reset_time.clone(),
                });
            }
        }
        if !added_non_weekly {
            if let Some(bucket) = group.buckets.first() {
                let model_id = if bucket.bucket_id.trim().is_empty() {
                    group.display_name.clone()
                } else {
                    bucket.bucket_id.clone()
                };
                let key = model_id.trim().to_ascii_lowercase();
                if !key.is_empty() && seen.insert(key) {
                    out.push(ModelQuotaEntry {
                        model_id,
                        display_name: bucket
                            .display_name
                            .clone()
                            .or_else(|| Some(group.display_name.clone())),
                        remaining_pct: fraction_to_pct(bucket.remaining_fraction),
                        reset_time: bucket.reset_time.clone(),
                    });
                }
            }
        }
    }

    // Retain previously discovered per-model entries (e.g. from `fetchAvailableModels` or prior
    // snapshots) and refresh their percentages from the latest matching pool summary.
    for prev in previous_models {
        let key = prev.model_id.trim().to_ascii_lowercase();
        if key.is_empty() || !seen.insert(key) {
            continue;
        }
        let sig = format!(
            "{} {}",
            prev.model_id,
            prev.display_name.as_deref().unwrap_or_default()
        );
        let refreshed_pct = if is_claude_pool_signature(&sig) {
            fresh_claude_pct.unwrap_or(prev.remaining_pct)
        } else if is_gemini_pool_signature(&sig) {
            fresh_gemini_pct.unwrap_or(prev.remaining_pct)
        } else {
            prev.remaining_pct
        };
        out.push(ModelQuotaEntry {
            model_id: prev.model_id.clone(),
            display_name: prev.display_name.clone(),
            remaining_pct: refreshed_pct.clamp(0, 100),
            reset_time: prev.reset_time.clone(),
        });
    }

    out
}

fn synthesize_groups_from_models(models: &[ModelQuotaEntry]) -> Vec<QuotaGroup> {
    let mut best_gemini: Option<&ModelQuotaEntry> = None;
    let mut best_claude: Option<&ModelQuotaEntry> = None;

    for m in models {
        let sig = format!(
            "{} {}",
            m.model_id,
            m.display_name.as_deref().unwrap_or_default()
        );
        if is_claude_pool_signature(&sig)
            && best_claude.map_or(true, |cur| m.remaining_pct < cur.remaining_pct)
        {
            best_claude = Some(m);
        } else if is_gemini_pool_signature(&sig)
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
) -> Result<Vec<ModelQuotaEntry>, QuotaQueryError> {
    let body = json!({ "project": project_id });
    let attach_consumer_header = project_id == CONSUMER_DEFAULT_PROJECT;
    for &endpoint in models_endpoints {
        let mut builder = http
            .post(endpoint)
            .bearer_auth(token)
            .header(reqwest::header::USER_AGENT, ua);
        if attach_consumer_header {
            builder = builder.header(CONSUMER_TRACK_HEADER, CONSUMER_TRACK_VALUE);
        }
        let Ok(resp) = builder.json(&body).send().await else {
            continue;
        };
        if resp.status() == reqwest::StatusCode::TOO_MANY_REQUESTS {
            let retry_after_secs = parse_retry_after_secs(resp.headers(), chrono::Utc::now());
            return Err(QuotaQueryError::RateLimited { retry_after_secs });
        }
        if resp.status() == reqwest::StatusCode::FORBIDDEN {
            let err_text = resp.text().await.unwrap_or_default();
            if let Some(account_block) = classify_cloudcode_account_block(&err_text) {
                return Err(account_block);
            }
            continue;
        }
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
            return Ok(entries);
        }
    }
    Ok(Vec::new())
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
