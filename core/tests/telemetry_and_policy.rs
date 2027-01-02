//! Deep Unit & Loopback Fault-Injection Tests for `telemetry` (CloudCode Quota) and `policy` (Failover).

use ag_switcher_core::domain::{
    is_claude_pool_signature, is_gemini_pool_signature, sanitize_google_action_url, AccountProfile,
    ActiveClientsStatus, GrantTrack, ModelQuotaEntry, OAuthGrant, QuotaBucket, QuotaGroup,
    QuotaSnapshot,
};
use ag_switcher_core::policy::{
    select_failover_candidate, select_failover_candidate_with_live_pct, MonitoredQuotaPool,
};
use ag_switcher_core::protocol::AccountView;
use ag_switcher_core::spec::{
    build_hub_user_agent_for_version, detect_hub_version_from_dirs, parse_clean_semver_token,
    CLOUDCODE_MODELS_ENDPOINTS, CLOUDCODE_QUOTA_SUMMARY_ENDPOINTS, HUB_RELEASE_VERSION,
};
use ag_switcher_core::telemetry::{
    extract_google_action_url, parse_retry_after_secs, refresh_vault_quotas,
    refresh_vault_quotas_with_endpoints, refresh_vault_quotas_with_endpoints_and_options,
    should_probe_code_assist_tier, CloudCodeEndpoints, QuotaRefreshOptions,
};
use ag_switcher_core::vault::Vault;
use std::collections::BTreeMap;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};
use tempfile::tempdir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

fn fresh_grant(tag: &str) -> OAuthGrant {
    let now = chrono::Utc::now().timestamp();
    OAuthGrant {
        access_token: format!("ya29.mock_access_{}", tag),
        refresh_token: format!("1//mock_refresh_{}", tag),
        expires_in: 3600,
        expires_at: now + 3600,
        token_type: "Bearer".to_string(),
        id_token: None,
    }
}

async fn spawn_cloudcode_mock<F>(handler: F) -> String
where
    F: Fn(String) -> (u16, String) + Send + Sync + 'static,
{
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind loopback");
    let addr = listener.local_addr().expect("local addr");
    let handler = Arc::new(handler);

    tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            let h = Arc::clone(&handler);
            tokio::spawn(async move {
                let mut buf = vec![0u8; 16_384];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req_str = String::from_utf8_lossy(&buf[..n]).into_owned();
                let (status, body) = h(req_str);
                let reason = match status {
                    200 => "OK",
                    401 => "Unauthorized",
                    403 => "Forbidden",
                    429 => "Too Many Requests",
                    _ => "Service Unavailable",
                };
                let reply = format!(
                    "HTTP/1.1 {} {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    status,
                    reason,
                    body.len(),
                    body
                );
                let _ = sock.write_all(reply.as_bytes()).await;
                let _ = sock.shutdown().await;
            });
        }
    });

    format!("http://{}", addr)
}

#[tokio::test]
async fn telemetry_grouped_summary_discovers_tier_and_persists_quota() {
    let tmp = tempdir().expect("tempdir");
    let vault = Vault::open_at(tmp.path().to_path_buf()).expect("open vault");
    let (created, _) = vault
        .upsert_grant(
            Some("healthy@example.com"),
            Some("Healthy User".to_string()),
            None,
            GrantTrack::Unified,
            fresh_grant("healthy"),
            None,
            false,
        )
        .expect("upsert")
        .expect("profile");

    let base = spawn_cloudcode_mock(|req| {
        if req.contains("/loadCodeAssist") {
            (
                200,
                r#"{"cloudaicompanionProject":"proj-ultra-99","paidTier":{"name":"Google AI Ultra"}}"#
                    .to_string(),
            )
        } else if req.contains("/retrieveUserQuotaSummary") {
            (
                200,
                r#"{"groups":[
                    {"displayName":"Gemini","buckets":[
                        {"bucketId":"gemini-5h","window":"5h","remainingFraction":0.87,"resetTime":"2027-01-01T00:00:00Z"},
                        {"bucketId":"gemini-7d","window":"7d","remainingFraction":0.64}
                    ]},
                    {"displayName":"Claude / 3P","buckets":[
                        {"bucketId":"claude-5h","window":"5h","remainingFraction":0.42}
                    ]}
                ]}"#
                .to_string(),
            )
        } else {
            (404, "{}".to_string())
        }
    })
    .await;

    let load_url = format!("{}/loadCodeAssist", base);
    let sum_url = format!("{}/retrieveUserQuotaSummary", base);
    let mod_url = format!("{}/fetchAvailableModels", base);
    let load_arr = [load_url.as_str()];
    let sum_arr = [sum_url.as_str()];
    let mod_arr = [mod_url.as_str()];
    let endpoints = CloudCodeEndpoints {
        load: &load_arr,
        quota_summary: &sum_arr,
        available_models: &mod_arr,
    };

    let report = refresh_vault_quotas_with_endpoints(&vault, Some(&created.id), &endpoints)
        .await
        .expect("refresh report");
    assert_eq!(report.results.len(), 1);
    let item = &report.results[0];
    assert!(item.ok);
    assert_eq!(item.gemini_pct, Some(87));
    assert_eq!(item.claude_pct, Some(42));
    assert_eq!(item.subscription_tier.as_deref(), Some("Google AI Ultra"));

    let reloaded = vault.load_account(&created.id).expect("reload profile");
    assert_eq!(reloaded.project_id.as_deref(), Some("proj-ultra-99"));
    assert!(!reloaded.validation_blocked && !reloaded.banned);
}

#[tokio::test]
async fn telemetry_batch_handles_validation_blocked_tos_suspended_and_models_fallback() {
    let tmp = tempdir().expect("tempdir");
    let vault = Vault::open_at(tmp.path().to_path_buf()).expect("open vault");

    let (acc_blocked, _) = vault
        .upsert_grant(
            Some("verify@example.com"),
            None,
            Some("proj-1".to_string()),
            GrantTrack::Unified,
            fresh_grant("blocked_tok"),
            None,
            false,
        )
        .expect("upsert 1")
        .expect("p1");
    let (acc_banned, _) = vault
        .upsert_grant(
            Some("banned@example.com"),
            None,
            Some("proj-2".to_string()),
            GrantTrack::Unified,
            fresh_grant("banned_tok"),
            None,
            false,
        )
        .expect("upsert 2")
        .expect("p2");
    let (acc_fallback, _) = vault
        .upsert_grant(
            Some("fallback@example.com"),
            None,
            Some("proj-3".to_string()),
            GrantTrack::Unified,
            fresh_grant("fallback_tok"),
            None,
            false,
        )
        .expect("upsert 3")
        .expect("p3");

    let base = spawn_cloudcode_mock(|req| {
        if req.contains("blocked_tok") && req.contains("/retrieveUserQuotaSummary") {
            (
                403,
                r#"{"error":{"message":"VALIDATION_REQUIRED: Please verify your account"}}"#
                    .to_string(),
            )
        } else if req.contains("banned_tok") && req.contains("/retrieveUserQuotaSummary") {
            (
                403,
                r#"{"error":{"message":"TOS_VIOLATION: Account has been disabled"}}"#.to_string(),
            )
        } else if req.contains("fallback_tok") && req.contains("/retrieveUserQuotaSummary") {
            (503, r#"{"error":"temporary outage"}"#.to_string())
        } else if req.contains("fallback_tok") && req.contains("/fetchAvailableModels") {
            (
                200,
                r#"{"models":{
                    "gemini-3.1-pro":{"displayName":"Gemini 3.1 Pro","quotaInfo":{"remainingFraction":0.75}},
                    "claude-sonnet-4-6":{"displayName":"Claude Sonnet 4.6","quotaInfo":{"remainingFraction":0.33}}
                }}"#
                .to_string(),
            )
        } else {
            (500, "{}".to_string())
        }
    })
    .await;

    let load_url = format!("{}/loadCodeAssist", base);
    let sum_url = format!("{}/retrieveUserQuotaSummary", base);
    let mod_url = format!("{}/fetchAvailableModels", base);
    let load_arr = [load_url.as_str()];
    let sum_arr = [sum_url.as_str()];
    let mod_arr = [mod_url.as_str()];
    let endpoints = CloudCodeEndpoints {
        load: &load_arr,
        quota_summary: &sum_arr,
        available_models: &mod_arr,
    };

    let report = refresh_vault_quotas_with_endpoints(&vault, None, &endpoints)
        .await
        .expect("batch refresh succeeds without aborting");
    assert_eq!(report.results.len(), 3);

    let r_blocked = vault.load_account(&acc_blocked.id).expect("load blocked");
    assert!(r_blocked.validation_blocked);

    let r_banned = vault.load_account(&acc_banned.id).expect("load banned");
    assert!(r_banned.banned);
    assert!(r_banned.quota.as_ref().is_some_and(|q| q.is_forbidden));

    let res_fb = report
        .results
        .iter()
        .find(|r| r.account_id == acc_fallback.id)
        .expect("fallback result");
    assert!(res_fb.ok, "fetchAvailableModels fallback should succeed");
    assert_eq!(res_fb.gemini_pct, Some(75));
    assert_eq!(res_fb.claude_pct, Some(33));
}

#[tokio::test]
async fn telemetry_retries_with_consumer_track_header_on_403_consumer_mismatch() {
    let tmp = tempdir().expect("tempdir");
    let vault = Vault::open_at(tmp.path().to_path_buf()).expect("open vault");
    let (acc, _) = vault
        .upsert_grant(
            Some("retry@example.com"),
            None,
            Some("custom-gcp-proj".to_string()),
            GrantTrack::Unified,
            fresh_grant("retry_tok"),
            None,
            false,
        )
        .expect("upsert")
        .expect("profile");

    let hits = Arc::new(AtomicUsize::new(0));
    let hits_clone = Arc::clone(&hits);
    let base = spawn_cloudcode_mock(move |req| {
        if req.contains("/retrieveUserQuotaSummary") {
            let attempt = hits_clone.fetch_add(1, Ordering::SeqCst);
            let lower = req.to_ascii_lowercase();
            if !lower.contains("x-aicode-account-track: consumer") {
                assert_eq!(attempt, 0);
                return (
                    403,
                    r#"{"error":"Consumer subscription track header required"}"#.to_string(),
                );
            }
            return (
                200,
                r#"{"groups":[{"displayName":"Gemini","buckets":[{"bucketId":"g-5h","window":"5h","remainingFraction":0.91}]}]}"#
                    .to_string(),
            );
        }
        (404, "{}".to_string())
    })
    .await;

    let load_url = format!("{}/loadCodeAssist", base);
    let sum_url = format!("{}/retrieveUserQuotaSummary", base);
    let mod_url = format!("{}/fetchAvailableModels", base);
    let load_arr = [load_url.as_str()];
    let sum_arr = [sum_url.as_str()];
    let mod_arr = [mod_url.as_str()];
    let endpoints = CloudCodeEndpoints {
        load: &load_arr,
        quota_summary: &sum_arr,
        available_models: &mod_arr,
    };

    let report = refresh_vault_quotas_with_endpoints(&vault, Some(&acc.id), &endpoints)
        .await
        .expect("refresh");
    assert!(report.results[0].ok);
    assert_eq!(report.results[0].gemini_pct, Some(91));
    assert_eq!(hits.load(Ordering::SeqCst), 2);
}

fn build_policy_profile(
    id: &str,
    gem_5h: i32,
    gem_7d: i32,
    cla_5h: i32,
    tier: &str,
) -> AccountProfile {
    let mut grants = BTreeMap::new();
    grants.insert(GrantTrack::Unified, fresh_grant(id));
    AccountProfile {
        id: id.to_string(),
        email: format!("{}@example.com", id),
        display_name: None,
        project_id: None,
        tier_checked_at: None,
        tier_id_checked: false,
        preferred_track: GrantTrack::Unified,
        grants,
        telemetry: None,
        quota: Some(QuotaSnapshot {
            groups: vec![
                QuotaGroup {
                    display_name: "Gemini".to_string(),
                    buckets: vec![
                        QuotaBucket {
                            bucket_id: "g-5h".to_string(),
                            window: "5h".to_string(),
                            remaining_fraction: f64::from(gem_5h) / 100.0,
                            reset_time: None,
                            display_name: None,
                        },
                        QuotaBucket {
                            bucket_id: "g-7d".to_string(),
                            window: "7d".to_string(),
                            remaining_fraction: f64::from(gem_7d) / 100.0,
                            reset_time: None,
                            display_name: None,
                        },
                    ],
                },
                QuotaGroup {
                    display_name: "Claude / 3P".to_string(),
                    buckets: vec![QuotaBucket {
                        bucket_id: "c-5h".to_string(),
                        window: "5h".to_string(),
                        remaining_fraction: f64::from(cla_5h) / 100.0,
                        reset_time: None,
                        display_name: None,
                    }],
                },
            ],
            models: vec![ModelQuotaEntry {
                model_id: "claude-sonnet-4-6".to_string(),
                display_name: Some("Claude Sonnet 4.6".to_string()),
                remaining_pct: cla_5h,
                reset_time: None,
            }],
            subscription_tier: Some(tier.to_string()),
            subscription_tier_id: None,
            last_updated: 1_800_000_000,
            is_forbidden: false,
            forbidden_reason: None,
        }),
        disabled: false,
        banned: false,
        validation_blocked: false,
        validation_url: None,
        appeal_url: None,
        created_at: 1_800_000_000,
        last_used: 1_800_000_000,
    }
}

#[test]
fn policy_boundaries_exact_threshold_hysteresis_7d_reserve_and_tier_tiebreak() {
    // 1. Exact threshold boundary: 6% > 5% stays; 5% <= 5% triggers switch.
    let active_6 = build_policy_profile("act-6", 6, 80, 90, "Pro");
    let active_5 = build_policy_profile("act-5", 5, 80, 90, "Pro");
    let zero_7d = build_policy_profile("exhausted-7d", 99, 0, 99, "Google AI Ultra");
    let low_gain = build_policy_profile("low-gain", 12, 90, 90, "Pro");
    let tie_pro = build_policy_profile("tie-pro", 80, 90, 85, "Pro");
    let tie_ultra = build_policy_profile("tie-ultra", 80, 90, 85, "Google AI Ultra");

    let no_switch = select_failover_candidate(
        &[active_6, tie_ultra.clone()],
        Some("act-6"),
        &MonitoredQuotaPool::GeminiPool,
        5,
        10,
    );
    assert!(!no_switch.should_switch);

    // 2. Active at 5% with min_gain=10 requires >= 15%; `low-gain` (12%) & `zero_7d` (7d=0%) rejected; `tie-ultra` beats `tie-pro`.
    let switched = select_failover_candidate(
        &[active_5, zero_7d, low_gain, tie_pro, tie_ultra],
        Some("act-5"),
        &MonitoredQuotaPool::GeminiPool,
        5,
        10,
    );
    assert!(switched.should_switch);
    assert_eq!(switched.candidate_id.as_deref(), Some("tie-ultra"));

    // 3. NamedModel("model:claude-sonnet") pool parsing & routing.
    let pool = MonitoredQuotaPool::from_arg(Some("model:Claude-Sonnet"));
    assert_eq!(
        pool,
        MonitoredQuotaPool::NamedModel("claude-sonnet".to_string())
    );
}

#[test]
fn policy_live_active_pct_override_handles_missing_and_stale_snapshots_and_boundaries() {
    let mut no_quota_active = build_policy_profile("act-no-snap", 50, 80, 50, "Pro");
    no_quota_active.quota = None;
    let stale_high_active = build_policy_profile("act-stale-45", 45, 80, 80, "Pro");
    let mut banned_active = build_policy_profile("act-banned", 95, 95, 95, "Pro");
    banned_active.banned = true;
    let standby = build_policy_profile("standby-88", 88, 92, 85, "Google AI Pro");

    // 1. Missing disk quota snapshot + live 4% (<= 5% threshold) triggers immediate switch
    let missing_low = select_failover_candidate_with_live_pct(
        &[no_quota_active.clone(), standby.clone()],
        Some("act-no-snap"),
        &MonitoredQuotaPool::GeminiPool,
        5,
        10,
        Some(4),
    );
    assert!(missing_low.should_switch);
    assert_eq!(missing_low.active_pct, Some(4));
    assert_eq!(missing_low.candidate_id.as_deref(), Some("standby-88"));

    // 2. Missing disk quota snapshot + live 6% (> 5% threshold) stays on active
    let missing_ok = select_failover_candidate_with_live_pct(
        &[no_quota_active, standby.clone()],
        Some("act-no-snap"),
        &MonitoredQuotaPool::GeminiPool,
        5,
        10,
        Some(6),
    );
    assert!(!missing_ok.should_switch);
    assert_eq!(missing_ok.active_pct, Some(6));

    // 3. Stale 45% disk snapshot overridden by live 5% (exact threshold boundary) triggers switch
    let stale_override = select_failover_candidate_with_live_pct(
        &[stale_high_active.clone(), standby.clone()],
        Some("act-stale-45"),
        &MonitoredQuotaPool::GeminiPool,
        5,
        10,
        Some(5),
    );
    assert!(stale_override.should_switch);
    assert_eq!(stale_override.active_pct, Some(5));
    assert_eq!(stale_override.candidate_id.as_deref(), Some("standby-88"));

    // 4. Out-of-range live percentages (-25 and 150) clamp safely to [0, 100]
    let clamped_neg = select_failover_candidate_with_live_pct(
        &[stale_high_active.clone(), standby.clone()],
        Some("act-stale-45"),
        &MonitoredQuotaPool::GeminiPool,
        5,
        10,
        Some(-25),
    );
    assert!(clamped_neg.should_switch);
    assert_eq!(clamped_neg.active_pct, Some(0));

    let clamped_high = select_failover_candidate_with_live_pct(
        &[stale_high_active, standby.clone()],
        Some("act-stale-45"),
        &MonitoredQuotaPool::GeminiPool,
        5,
        10,
        Some(150),
    );
    assert!(!clamped_high.should_switch);
    assert_eq!(clamped_high.active_pct, Some(100));

    // 5. Unhealthy (banned) active profile still rotates away even if live_active_pct is 95%
    let unhealthy_live = select_failover_candidate_with_live_pct(
        &[banned_active, standby],
        Some("act-banned"),
        &MonitoredQuotaPool::GeminiPool,
        5,
        10,
        Some(95),
    );
    assert!(unhealthy_live.should_switch);
    assert_eq!(unhealthy_live.candidate_id.as_deref(), Some("standby-88"));
}

#[tokio::test]
async fn telemetry_extracts_sanitizes_persists_and_clears_validation_and_appeal_urls() {
    let tmp = tempdir().expect("tempdir");
    let vault = Vault::open_at(tmp.path().to_path_buf()).expect("open vault");

    let (acc_verify, _) = vault
        .upsert_grant(
            Some("verify.fresh@gmail.com"),
            None,
            None,
            GrantTrack::Standard,
            fresh_grant("verify_fresh_tok"),
            None,
            false,
        )
        .expect("upsert verify")
        .expect("verify profile");
    let (acc_appeal, _) = vault
        .upsert_grant(
            Some("suspended.appeal@gmail.com"),
            None,
            None,
            GrantTrack::Standard,
            fresh_grant("appeal_tok"),
            None,
            false,
        )
        .expect("upsert appeal")
        .expect("appeal profile");

    let phase = Arc::new(AtomicUsize::new(0));
    let phase_ref = Arc::clone(&phase);

    let google_validation_url = "https://accounts.google.com/v3/signin/continue?plt=MOCK_PLT_TOKEN_123&continue=https://developers.google.com/gemini-code-assist/auth/auth_success_gemini&sarp=1&scc=1";
    let google_appeal_url = "https://support.google.com/accounts/contact/disabled2?hl=en";

    let base = spawn_cloudcode_mock(move |req| {
        let cur_phase = phase_ref.load(Ordering::SeqCst);
        if req.contains("verify_fresh_tok") && req.contains("/retrieveUserQuotaSummary") {
            if cur_phase == 0 {
                (
                    403,
                    format!(
                        r#"{{
                          "error": {{
                            "code": 403,
                            "message": "Verify your account to continue.",
                            "status": "PERMISSION_DENIED",
                            "details": [
                              {{
                                "@type": "type.googleapis.com/google.rpc.ErrorInfo",
                                "reason": "VALIDATION_REQUIRED",
                                "domain": "cloudcode-pa.googleapis.com",
                                "metadata": {{
                                  "validation_url": "{}",
                                  "validation_learn_more_url": "https://support.google.com/accounts?p=al_alert"
                                }}
                              }},
                              {{
                                "@type": "type.googleapis.com/google.rpc.Help",
                                "links": [
                                  {{ "description": "Verify your account", "url": "{}" }},
                                  {{ "description": "Learn more", "url": "https://support.google.com/accounts?p=al_alert" }}
                                ]
                              }}
                            ]
                          }}
                        }}"#,
                        google_validation_url, google_validation_url
                    ),
                )
            } else {
                (
                    200,
                    r#"{"groups":[{"displayName":"Gemini Models","buckets":[{"bucketId":"gemini-5h","window":"5h","remainingFraction":1.0}]}]}"#
                        .to_string(),
                )
            }
        } else if req.contains("appeal_tok") && req.contains("/retrieveUserQuotaSummary") {
            (
                403,
                format!(
                    r#"{{
                      "error": {{
                        "code": 403,
                        "message": "Account has been disabled due to TOS_VIOLATION",
                        "details": [
                          {{
                            "@type": "type.googleapis.com/google.rpc.ErrorInfo",
                            "reason": "TOS_VIOLATION",
                            "metadata": {{
                              "appeal_url": "{}"
                            }}
                          }}
                        ]
                      }}
                    }}"#,
                    google_appeal_url
                ),
            )
        } else {
            (404, "{}".to_string())
        }
    })
    .await;

    let load_url = format!("{}/loadCodeAssist", base);
    let sum_url = format!("{}/retrieveUserQuotaSummary", base);
    let mod_url = format!("{}/fetchAvailableModels", base);
    let load_arr = [load_url.as_str()];
    let sum_arr = [sum_url.as_str()];
    let mod_arr = [mod_url.as_str()];
    let endpoints = CloudCodeEndpoints {
        load: &load_arr,
        quota_summary: &sum_arr,
        available_models: &mod_arr,
    };

    // Phase 0: Both accounts start with quota=None; 403 persists validation_url / appeal_url AND forbidden quota
    let report = refresh_vault_quotas_with_endpoints(&vault, None, &endpoints)
        .await
        .expect("phase 0 refresh");

    let verify_res = report
        .results
        .iter()
        .find(|r| r.account_id == acc_verify.id)
        .expect("verify result");
    assert!(!verify_res.ok);
    assert_eq!(
        verify_res.validation_url.as_deref(),
        Some(google_validation_url)
    );
    assert_eq!(verify_res.appeal_url, None);

    let appeal_res = report
        .results
        .iter()
        .find(|r| r.account_id == acc_appeal.id)
        .expect("appeal result");
    assert!(!appeal_res.ok);
    assert_eq!(appeal_res.validation_url, None);
    assert_eq!(appeal_res.appeal_url.as_deref(), Some(google_appeal_url));

    let reloaded_verify = vault.load_account(&acc_verify.id).expect("reload verify");
    assert!(reloaded_verify.validation_blocked);
    assert!(!reloaded_verify.banned);
    assert_eq!(
        reloaded_verify.validation_url.as_deref(),
        Some(google_validation_url)
    );
    assert!(
        reloaded_verify.quota.as_ref().is_some_and(|q| q.is_forbidden),
        "Fresh account hitting VALIDATION_REQUIRED with quota=None must still persist forbidden quota snapshot"
    );

    let clients = ActiveClientsStatus::default();
    let verify_view = AccountView::from_account(&reloaded_verify, &clients);
    assert_eq!(
        verify_view.validation_url.as_deref(),
        Some(google_validation_url)
    );
    assert_eq!(verify_view.appeal_url, None);

    let reloaded_appeal = vault.load_account(&acc_appeal.id).expect("reload appeal");
    assert!(reloaded_appeal.banned);
    assert!(!reloaded_appeal.validation_blocked);
    assert_eq!(
        reloaded_appeal.appeal_url.as_deref(),
        Some(google_appeal_url)
    );
    let appeal_view = AccountView::from_account(&reloaded_appeal, &clients);
    assert_eq!(appeal_view.appeal_url.as_deref(), Some(google_appeal_url));
    assert_eq!(appeal_view.validation_url, None);

    // Defense-in-depth: AccountView strips unsafe/tampered URLs and hides stale URLs once unblocked
    let mut tampered = reloaded_verify.clone();
    tampered.validation_url = Some("https://evil.example/phish".to_string());
    assert_eq!(
        AccountView::from_account(&tampered, &clients).validation_url,
        None
    );

    let mut unblocked_stale = reloaded_verify.clone();
    unblocked_stale.validation_blocked = false;
    assert_eq!(
        AccountView::from_account(&unblocked_stale, &clients).validation_url,
        None
    );

    // Phase 1: After completing Google verification, refresh clears validation_blocked AND validation_url
    phase.store(1, Ordering::SeqCst);
    let recovered_report =
        refresh_vault_quotas_with_endpoints(&vault, Some(&acc_verify.id), &endpoints)
            .await
            .expect("phase 1 refresh");
    assert!(recovered_report.results[0].ok);
    assert_eq!(recovered_report.results[0].validation_url, None);

    let recovered = vault
        .load_account(&acc_verify.id)
        .expect("reload recovered");
    assert!(!recovered.validation_blocked);
    assert!(!recovered.banned);
    assert_eq!(recovered.validation_url, None);
    assert_eq!(recovered.appeal_url, None);
}

#[test]
fn google_action_url_extraction_and_sanitization_reject_phishing_and_fall_back_safely() {
    // Reject non-HTTPS, phishing lookalikes, userinfo, custom ports, and control chars
    for bad in [
        "http://accounts.google.com/v3/signin",
        "javascript:alert(1)",
        "file:///etc/passwd",
        "vscode://evil/open",
        "https://accounts.google.com.evil.com/verify",
        "https://notgoogle.com/verify",
        "https://evil.com@accounts.google.com/verify",
        "https://accounts.google.com:8443/verify",
        "https://142.250.190.14/verify",
        "https://accounts.google.com/verify\r\nX-Injected: 1",
    ] {
        assert_eq!(
            sanitize_google_action_url(bad),
            None,
            "Hostile URL must be rejected: {}",
            bad
        );
    }

    // Spoofed metadata.validation_url must be skipped in favor of legitimate Help link
    let mixed_body = r#"{
      "error": {
        "details": [
          {
            "metadata": {
              "validation_url": "https://accounts.google.com.evil.example/steal"
            }
          },
          {
            "links": [
              { "description": "Learn more", "url": "https://support.google.com/accounts?p=al_alert" },
              { "description": "Verify your account", "url": "https://accounts.google.com/v3/signin/continue?plt=SAFE" }
            ]
          }
        ]
      }
    }"#;
    assert_eq!(
        extract_google_action_url(mixed_body, false).as_deref(),
        Some("https://accounts.google.com/v3/signin/continue?plt=SAFE")
    );
}

#[tokio::test]
async fn suspended_preserves_tier_redacts_secrets_and_upsert_grant_clears_forbidden_quota() {
    let tmp = tempdir().expect("tempdir");
    let vault = Vault::open_at(tmp.path().to_path_buf()).expect("open vault");

    let (mut acc, _) = vault
        .upsert_grant(
            Some("tier.preserve@example.com"),
            None,
            Some("proj-ultra".to_string()),
            GrantTrack::Unified,
            fresh_grant("preserve_tok"),
            None,
            false,
        )
        .expect("upsert")
        .expect("profile");
    acc.quota = Some(QuotaSnapshot {
        groups: Vec::new(),
        models: Vec::new(),
        subscription_tier: Some("Google AI Ultra".to_string()),
        subscription_tier_id: None,
        last_updated: 1_800_000_000,
        is_forbidden: false,
        forbidden_reason: None,
    });
    vault.save_account(&acc).expect("seed ultra tier");

    let base = spawn_cloudcode_mock(|req| {
        if req.contains("/loadCodeAssist") {
            (403, r#"{"error":{"code":403,"message":"denied"}}"#.to_string())
        } else if req.contains("/retrieveUserQuotaSummary") {
            (
                403,
                r#"{"error":{"message":"TOS_VIOLATION: Account has been disabled bearer ya29.LEAKED_ACCESS_TOKEN_99999"}}"#
                    .to_string(),
            )
        } else {
            (404, "{}".to_string())
        }
    })
    .await;

    let load_url = format!("{}/loadCodeAssist", base);
    let sum_url = format!("{}/retrieveUserQuotaSummary", base);
    let mod_url = format!("{}/fetchAvailableModels", base);
    let load_arr = [load_url.as_str()];
    let sum_arr = [sum_url.as_str()];
    let mod_arr = [mod_url.as_str()];
    let endpoints = CloudCodeEndpoints {
        load: &load_arr,
        quota_summary: &sum_arr,
        available_models: &mod_arr,
    };

    let report = refresh_vault_quotas_with_endpoints(&vault, Some(&acc.id), &endpoints)
        .await
        .expect("refresh");
    assert_eq!(report.results.len(), 1);
    assert_eq!(
        report.results[0].subscription_tier.as_deref(),
        Some("Google AI Ultra"),
        "Suspended account must preserve prior subscription_tier when loadCodeAssist returns 403"
    );
    assert!(
        !report.results[0]
            .error
            .as_deref()
            .unwrap_or_default()
            .contains("ya29.LEAKED_ACCESS_TOKEN_99999"),
        "QuotaRefreshReport.error must redact secrets"
    );

    let suspended = vault.load_account(&acc.id).expect("reload suspended");
    assert!(suspended.banned);
    assert_eq!(
        suspended
            .quota
            .as_ref()
            .and_then(|q| q.subscription_tier.as_deref()),
        Some("Google AI Ultra")
    );
    assert!(
        !suspended
            .quota
            .as_ref()
            .and_then(|q| q.forbidden_reason.as_deref())
            .unwrap_or_default()
            .contains("ya29.LEAKED_ACCESS_TOKEN_99999"),
        "Persisted forbidden_reason must redact secrets"
    );

    // Re-authenticating via upsert_grant must clear quota.is_forbidden & forbidden_reason too
    let (reauthed, created) = vault
        .upsert_grant(
            Some("tier.preserve@example.com"),
            None,
            None,
            GrantTrack::Unified,
            fresh_grant("reauthed_tok"),
            Some(&acc.id),
            false,
        )
        .expect("reauth upsert")
        .expect("reauth profile");
    assert!(!created);
    assert!(!reauthed.banned && !reauthed.validation_blocked);
    assert!(reauthed
        .quota
        .as_ref()
        .is_some_and(|q| !q.is_forbidden && q.forbidden_reason.is_none()));
}

static LOOPBACK_ENV_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

struct LoopbackGoogleEnvGuard {
    prev_sandbox: Option<String>,
    prev_google_base: Option<String>,
}

impl LoopbackGoogleEnvGuard {
    fn set(sandbox_root: &std::path::Path, base_url: &str) -> Self {
        let prev_sandbox = std::env::var("AG_SWITCHER_SANDBOX_ROOT").ok();
        let prev_google_base = std::env::var("AG_SWITCHER_TEST_GOOGLE_BASE_URL").ok();
        std::env::set_var("AG_SWITCHER_SANDBOX_ROOT", sandbox_root);
        std::env::set_var("AG_SWITCHER_TEST_GOOGLE_BASE_URL", base_url);
        Self {
            prev_sandbox,
            prev_google_base,
        }
    }
}

impl Drop for LoopbackGoogleEnvGuard {
    fn drop(&mut self) {
        match &self.prev_sandbox {
            Some(v) => std::env::set_var("AG_SWITCHER_SANDBOX_ROOT", v),
            None => std::env::remove_var("AG_SWITCHER_SANDBOX_ROOT"),
        }
        match &self.prev_google_base {
            Some(v) => std::env::set_var("AG_SWITCHER_TEST_GOOGLE_BASE_URL", v),
            None => std::env::remove_var("AG_SWITCHER_TEST_GOOGLE_BASE_URL"),
        }
    }
}

#[tokio::test]
async fn telemetry_empty_groups_preserves_cached_state_on_empty_models_and_synthesizes_when_models_present(
) {
    let tmp = tempdir().expect("tempdir");
    let vault = Vault::open_at(tmp.path().to_path_buf()).expect("open vault");

    // 1. Account with cached quota + validation_blocked flag; empty groups + empty models must NOT clobber state
    let (mut acc_cached, _) = vault
        .upsert_grant(
            Some("cached.empty@example.com"),
            None,
            Some("proj-cached".to_string()),
            GrantTrack::Unified,
            fresh_grant("cached_empty_tok"),
            None,
            false,
        )
        .expect("upsert cached")
        .expect("profile cached");
    acc_cached.validation_blocked = true;
    acc_cached.validation_url =
        Some("https://accounts.google.com/v3/signin/continue?plt=CACHED".to_string());
    acc_cached.quota = Some(QuotaSnapshot {
        groups: vec![QuotaGroup {
            display_name: "Gemini".to_string(),
            buckets: vec![QuotaBucket {
                bucket_id: "gemini-5h".to_string(),
                window: "5h".to_string(),
                remaining_fraction: 0.80,
                reset_time: None,
                display_name: None,
            }],
        }],
        models: Vec::new(),
        subscription_tier: Some("Google AI Pro".to_string()),
        subscription_tier_id: None,
        last_updated: 1_800_000_000,
        is_forbidden: true,
        forbidden_reason: Some("Verify required".to_string()),
    });
    vault.save_account(&acc_cached).expect("save cached");

    // 2. Account where summary returns `{"groups": []}` and `fetchAvailableModels` returns 3P/Anthropic + Gemini models
    let (acc_synth, _) = vault
        .upsert_grant(
            Some("synth.empty@example.com"),
            None,
            Some("proj-synth".to_string()),
            GrantTrack::Unified,
            fresh_grant("synth_empty_tok"),
            None,
            false,
        )
        .expect("upsert synth")
        .expect("profile synth");

    let base = spawn_cloudcode_mock(|req| {
        if req.contains("/retrieveUserQuotaSummary") {
            (200, r#"{"groups":[]}"#.to_string())
        } else if req.contains("cached_empty_tok") && req.contains("/fetchAvailableModels") {
            (200, r#"{"models":{}}"#.to_string())
        } else if req.contains("synth_empty_tok") && req.contains("/fetchAvailableModels") {
            (
                200,
                r#"{"models":{
                    "gemini-3-flash":{"displayName":"Gemini 3 Flash","quotaInfo":{"remainingFraction":0.84}},
                    "third-party-anthropic-model":{"displayName":"Anthropic 3P Model","quotaInfo":{"remainingFraction":0.47}}
                }}"#
                .to_string(),
            )
        } else {
            (404, "{}".to_string())
        }
    })
    .await;

    let load_url = format!("{}/loadCodeAssist", base);
    let sum_url = format!("{}/retrieveUserQuotaSummary", base);
    let mod_url = format!("{}/fetchAvailableModels", base);
    let load_arr = [load_url.as_str()];
    let sum_arr = [sum_url.as_str()];
    let mod_arr = [mod_url.as_str()];
    let endpoints = CloudCodeEndpoints {
        load: &load_arr,
        quota_summary: &sum_arr,
        available_models: &mod_arr,
    };

    let rep_cached = refresh_vault_quotas_with_endpoints(&vault, Some(&acc_cached.id), &endpoints)
        .await
        .expect("refresh cached");
    assert!(!rep_cached.results[0].ok);
    assert_eq!(
        rep_cached.results[0].subscription_tier.as_deref(),
        Some("Google AI Pro")
    );
    let reloaded_cached = vault.load_account(&acc_cached.id).expect("reload cached");
    assert!(
        reloaded_cached.validation_blocked,
        "Empty groups + empty models must not clear validation_blocked"
    );
    let cached_quota = reloaded_cached.quota.expect("cached quota preserved");
    assert!(cached_quota.is_forbidden);
    assert_eq!(cached_quota.summary_percentages(), (None, Some(80)));

    let rep_synth = refresh_vault_quotas_with_endpoints(&vault, Some(&acc_synth.id), &endpoints)
        .await
        .expect("refresh synth");
    assert!(rep_synth.results[0].ok);
    assert_eq!(rep_synth.results[0].gemini_pct, Some(84));
    assert_eq!(rep_synth.results[0].claude_pct, Some(47));

    let reloaded_synth = vault.load_account(&acc_synth.id).expect("reload synth");
    let synth_quota = reloaded_synth.quota.expect("synthesized quota");
    assert_eq!(
        synth_quota.groups.len(),
        2,
        "Empty summary groups must synthesize Gemini + Claude/3P groups from available models"
    );
}

#[tokio::test]
async fn telemetry_unavailable_fallback_preserves_tier_and_persists_discovered_project_on_empty_models(
) {
    let tmp = tempdir().expect("tempdir");
    let vault = Vault::open_at(tmp.path().to_path_buf()).expect("open vault");

    let (mut acc_empty_503, _) = vault
        .upsert_grant(
            Some("tier.empty503@example.com"),
            None,
            None,
            GrantTrack::Unified,
            fresh_grant("empty_503_tok"),
            None,
            false,
        )
        .expect("upsert 1")
        .expect("p1");
    acc_empty_503.quota = Some(QuotaSnapshot {
        groups: Vec::new(),
        models: Vec::new(),
        subscription_tier: Some("Google AI Ultra".to_string()),
        subscription_tier_id: None,
        last_updated: 1_800_000_000,
        is_forbidden: false,
        forbidden_reason: None,
    });
    vault.save_account(&acc_empty_503).expect("save 1");

    let (mut acc_models_503, _) = vault
        .upsert_grant(
            Some("tier.models503@example.com"),
            None,
            None,
            GrantTrack::Unified,
            fresh_grant("models_503_tok"),
            None,
            false,
        )
        .expect("upsert 2")
        .expect("p2");
    acc_models_503.quota = Some(QuotaSnapshot {
        groups: Vec::new(),
        models: Vec::new(),
        subscription_tier: Some("Google AI Ultra".to_string()),
        subscription_tier_id: None,
        last_updated: 1_800_000_000,
        is_forbidden: false,
        forbidden_reason: None,
    });
    vault.save_account(&acc_models_503).expect("save 2");

    let base = spawn_cloudcode_mock(|req| {
        if req.contains("/loadCodeAssist") {
            // Discovers project_id without paidTier/currentTier so prior subscription_tier must be preserved
            (
                200,
                r#"{"cloudaicompanionProject":"proj-discovered-503"}"#.to_string(),
            )
        } else if req.contains("/retrieveUserQuotaSummary") {
            (503, r#"{"error":"outage"}"#.to_string())
        } else if req.contains("empty_503_tok") && req.contains("/fetchAvailableModels") {
            (200, r#"{"models":{}}"#.to_string())
        } else if req.contains("models_503_tok") && req.contains("/fetchAvailableModels") {
            (
                200,
                r#"{"models":{
                    "gemini-3-pro":{"displayName":"Gemini 3 Pro","quotaInfo":{"remainingFraction":0.61}}
                }}"#
                .to_string(),
            )
        } else {
            (404, "{}".to_string())
        }
    })
    .await;

    let load_url = format!("{}/loadCodeAssist", base);
    let sum_url = format!("{}/retrieveUserQuotaSummary", base);
    let mod_url = format!("{}/fetchAvailableModels", base);
    let load_arr = [load_url.as_str()];
    let sum_arr = [sum_url.as_str()];
    let mod_arr = [mod_url.as_str()];
    let endpoints = CloudCodeEndpoints {
        load: &load_arr,
        quota_summary: &sum_arr,
        available_models: &mod_arr,
    };

    let rep_empty =
        refresh_vault_quotas_with_endpoints(&vault, Some(&acc_empty_503.id), &endpoints)
            .await
            .expect("refresh empty 503");
    assert!(!rep_empty.results[0].ok);
    assert_eq!(
        rep_empty.results[0].subscription_tier.as_deref(),
        Some("Google AI Ultra"),
        "Unavailable + empty models must preserve cached subscription_tier"
    );
    let reloaded_empty = vault
        .load_account(&acc_empty_503.id)
        .expect("reload empty 503");
    assert_eq!(
        reloaded_empty.project_id.as_deref(),
        Some("proj-discovered-503"),
        "Discovered project_id must be persisted even when fallback models are empty"
    );

    let rep_models =
        refresh_vault_quotas_with_endpoints(&vault, Some(&acc_models_503.id), &endpoints)
            .await
            .expect("refresh models 503");
    assert!(rep_models.results[0].ok);
    assert_eq!(rep_models.results[0].gemini_pct, Some(61));
    assert_eq!(
        rep_models.results[0].subscription_tier.as_deref(),
        Some("Google AI Ultra"),
        "Unavailable -> fetchAvailableModels snapshot must preserve cached subscription_tier"
    );
    let reloaded_models = vault
        .load_account(&acc_models_503.id)
        .expect("reload models 503");
    assert_eq!(
        reloaded_models
            .quota
            .as_ref()
            .and_then(|q| q.subscription_tier.as_deref()),
        Some("Google AI Ultra")
    );
}

#[tokio::test]
async fn telemetry_selects_fresh_fallback_track_and_handles_401_forced_refresh_retry_and_revocation(
) {
    let _env_guard = LOOPBACK_ENV_LOCK.lock().await;
    let tmp = tempdir().expect("tempdir");
    let vault = Vault::open_at(tmp.path().join("vault")).expect("open vault");
    let now = chrono::Utc::now().timestamp();

    // Account 1: preferred Unified track is expired & revoked, Standard track is fresh -> must use Standard
    let (mut acc_multitrack, _) = vault
        .upsert_grant(
            Some("multitrack@example.com"),
            None,
            Some("proj-mt".to_string()),
            GrantTrack::Unified,
            OAuthGrant {
                access_token: "ya29.expired_unified".to_string(),
                refresh_token: "1//0g_revoked_unified_rt".to_string(),
                expires_in: 3600,
                expires_at: now - 600,
                token_type: "Bearer".to_string(),
                id_token: None,
            },
            None,
            false,
        )
        .expect("upsert unified")
        .expect("mt profile");
    acc_multitrack
        .grants
        .insert(GrantTrack::Standard, fresh_grant("fresh_std_fallback"));
    acc_multitrack.preferred_track = GrantTrack::Unified;
    vault
        .save_account(&acc_multitrack)
        .expect("save multitrack");

    // Account 2: unexpired access token rejected with 401 -> forced refresh succeeds -> single retry succeeds
    let (acc_401_recover, _) = vault
        .upsert_grant(
            Some("recover401@example.com"),
            None,
            Some("proj-401-ok".to_string()),
            GrantTrack::Unified,
            OAuthGrant {
                access_token: "ya29.stale_401_token".to_string(),
                refresh_token: "1//0g_recover_401_rt".to_string(),
                expires_in: 3600,
                expires_at: now + 3600,
                token_type: "Bearer".to_string(),
                id_token: None,
            },
            None,
            false,
        )
        .expect("upsert 401 recover")
        .expect("p2");

    // Account 3: unexpired access token rejected with 401 -> forced refresh returns 400 invalid_grant -> marks forbidden
    let (acc_401_revoked, _) = vault
        .upsert_grant(
            Some("revoked401@example.com"),
            None,
            Some("proj-401-bad".to_string()),
            GrantTrack::Unified,
            OAuthGrant {
                access_token: "ya29.revoked_401_token".to_string(),
                refresh_token: "1//0g_revoked_401_rt".to_string(),
                expires_in: 3600,
                expires_at: now + 3600,
                token_type: "Bearer".to_string(),
                id_token: None,
            },
            None,
            false,
        )
        .expect("upsert 401 revoked")
        .expect("p3");

    // Account 4: multi-track unexpired preferred Unified returns 401 and fails forced refresh,
    // while Standard refreshes cleanly -> retry must pick newly refreshed Standard track!
    let (mut acc_401_fallback, _) = vault
        .upsert_grant(
            Some("fallback401@example.com"),
            None,
            Some("proj-401-fb".to_string()),
            GrantTrack::Unified,
            OAuthGrant {
                access_token: "ya29.revoked_uni_401_fb".to_string(),
                refresh_token: "1//0g_revoked_uni_401_fb".to_string(),
                expires_in: 3600,
                expires_at: now + 3600,
                token_type: "Bearer".to_string(),
                id_token: None,
            },
            None,
            false,
        )
        .expect("upsert 401 fb")
        .expect("p4");
    acc_401_fallback.grants.insert(
        GrantTrack::Standard,
        OAuthGrant {
            access_token: "ya29.old_std_401_fb".to_string(),
            refresh_token: "1//0g_healthy_std_401_fb".to_string(),
            expires_in: 3600,
            expires_at: now + 3600,
            token_type: "Bearer".to_string(),
            id_token: None,
        },
    );
    acc_401_fallback.preferred_track = GrantTrack::Unified;
    vault.save_account(&acc_401_fallback).expect("save 401 fb");

    let recover_refresh_hits = Arc::new(AtomicUsize::new(0));
    let recover_hits_ref = Arc::clone(&recover_refresh_hits);

    let base = spawn_cloudcode_mock(move |req| {
        if req.contains("POST /token") {
            if req.contains("1%2F%2F0g_recover_401_rt") || req.contains("1//0g_recover_401_rt") {
                recover_hits_ref.fetch_add(1, Ordering::SeqCst);
                return (
                    200,
                    r#"{"access_token":"ya29.refreshed_after_401","expires_in":3600,"token_type":"Bearer"}"#
                        .to_string(),
                );
            }
            if req.contains("1%2F%2F0g_healthy_std_401_fb") || req.contains("1//0g_healthy_std_401_fb")
            {
                return (
                    200,
                    r#"{"access_token":"ya29.refreshed_std_401_fb","expires_in":3600,"token_type":"Bearer"}"#
                        .to_string(),
                );
            }
            if req.contains("1%2F%2F0g_revoked_401_rt") || req.contains("1//0g_revoked_401_rt") {
                return (
                    400,
                    r#"{"error":"invalid_grant","error_description":"Token has been expired or revoked: 1//0g_revoked_401_rt"}"#
                        .to_string(),
                );
            }
            return (
                400,
                r#"{"error":"invalid_grant","error_description":"Revoked unified track"}"#
                    .to_string(),
            );
        }

        if req.contains("/v1internal:retrieveUserQuotaSummary") {
            if req.contains("Bearer ya29.mock_access_fresh_std_fallback") {
                return (
                    200,
                    r#"{"groups":[{"displayName":"Gemini","buckets":[{"bucketId":"g-5h","window":"5h","remainingFraction":0.93}]}]}"#
                        .to_string(),
                );
            }
            if req.contains("Bearer ya29.refreshed_std_401_fb") {
                return (
                    200,
                    r#"{"groups":[{"displayName":"Gemini","buckets":[{"bucketId":"g-5h","window":"5h","remainingFraction":0.88}]}]}"#
                        .to_string(),
                );
            }
            if req.contains("Bearer ya29.stale_401_token")
                || req.contains("Bearer ya29.revoked_401_token")
                || req.contains("Bearer ya29.revoked_uni_401_fb")
            {
                return (401, r#"{"error":{"code":401,"status":"UNAUTHENTICATED"}}"#.to_string());
            }
            if req.contains("Bearer ya29.refreshed_after_401") {
                return (
                    200,
                    r#"{"groups":[
                        {"displayName":"Gemini","buckets":[{"bucketId":"g-5h","window":"5h","remainingFraction":0.77}]},
                        {"displayName":"Claude / 3P","buckets":[{"bucketId":"c-5h","window":"5h","remainingFraction":0.55}]}
                    ]}"#
                    .to_string(),
                );
            }
            return (401, r#"{"error":"unexpected token"}"#.to_string());
        }

        (404, "{}".to_string())
    })
    .await;

    let _restore_env = LoopbackGoogleEnvGuard::set(tmp.path(), &base);

    // 1. Multi-track: expired preferred Unified fails refresh, must fall back to fresh Standard
    let rep_mt = refresh_vault_quotas(&vault, Some(&acc_multitrack.id))
        .await
        .expect("refresh multitrack");
    assert!(
        rep_mt.results[0].ok,
        "Expected fallback to fresh Standard track, got error: {:?}",
        rep_mt.results[0].error
    );
    assert_eq!(rep_mt.results[0].gemini_pct, Some(93));

    // 2. 401 -> forced refresh succeeds -> single retry succeeds and persists fresh access_token
    let rep_ok = refresh_vault_quotas(&vault, Some(&acc_401_recover.id))
        .await
        .expect("refresh 401 recover");
    assert!(
        rep_ok.results[0].ok,
        "Expected 401 forced refresh retry to succeed, got error: {:?}",
        rep_ok.results[0].error
    );
    assert_eq!(rep_ok.results[0].gemini_pct, Some(77));
    assert_eq!(rep_ok.results[0].claude_pct, Some(55));
    assert_eq!(
        recover_refresh_hits.load(Ordering::SeqCst),
        1,
        "Forced refresh on 401 must run exactly once"
    );
    let reloaded_ok = vault
        .load_account(&acc_401_recover.id)
        .expect("reload recovered");
    assert_eq!(
        reloaded_ok
            .grant(GrantTrack::Unified)
            .map(|g| g.access_token.as_str()),
        Some("ya29.refreshed_after_401")
    );

    // 3. 401 -> forced refresh fails with 400 invalid_grant -> persists forbidden + redacted reason
    let rep_rev = refresh_vault_quotas(&vault, Some(&acc_401_revoked.id))
        .await
        .expect("refresh 401 revoked");
    assert!(!rep_rev.results[0].ok);
    let err_msg = rep_rev.results[0].error.as_deref().unwrap_or_default();
    assert!(err_msg.contains("invalid_grant"));
    assert!(!err_msg.contains("1//0g_revoked_401_rt"));

    let reloaded_rev = vault
        .load_account(&acc_401_revoked.id)
        .expect("reload revoked");
    let rev_quota = reloaded_rev
        .quota
        .as_ref()
        .expect("revoked quota persisted");
    assert!(rev_quota.is_forbidden);
    let reason = rev_quota.forbidden_reason.as_deref().unwrap_or_default();
    assert!(reason.contains("invalid_grant"));
    assert!(!reason.contains("1//0g_revoked_401_rt"));

    // 4. 401 on preferred Unified -> forced refresh fails Unified, succeeds Standard -> retry uses Standard
    let rep_fb = refresh_vault_quotas(&vault, Some(&acc_401_fallback.id))
        .await
        .expect("refresh 401 fallback");
    assert!(
        rep_fb.results[0].ok,
        "Expected 401 forced refresh to switch to newly refreshed Standard track, got error: {:?}",
        rep_fb.results[0].error
    );
    assert_eq!(rep_fb.results[0].gemini_pct, Some(88));
}

#[test]
fn policy_parses_case_insensitive_model_prefix_clamps_bounds_uses_claude_7d_reserve_and_breaks_ties_deterministically(
) {
    // S2-07: Case-insensitive `model:` stripping & empty needle fallback to Combined
    assert_eq!(
        MonitoredQuotaPool::from_arg(Some("MODEL:Claude-Sonnet")),
        MonitoredQuotaPool::NamedModel("claude-sonnet".to_string())
    );
    assert_eq!(
        MonitoredQuotaPool::from_arg(Some("Model:   ")),
        MonitoredQuotaPool::Combined
    );
    assert_eq!(
        MonitoredQuotaPool::from_arg(Some("model:")),
        MonitoredQuotaPool::Combined
    );

    // S2-07: Clamp threshold to [0, 99] and min_gain to [1, 100]
    let act_0 = build_policy_profile("act-0", 0, 80, 80, "Pro");
    let act_1 = build_policy_profile("act-1", 1, 80, 80, "Pro");
    let act_99 = build_policy_profile("act-99", 99, 80, 80, "Pro");
    let act_100 = build_policy_profile("act-100", 100, 80, 80, "Pro");
    let stb_100 = build_policy_profile("stb-100", 100, 80, 80, "Pro");

    // Negative threshold (-20) clamps to 0: active=0% switches, active=1% stays
    assert!(
        select_failover_candidate(
            &[act_0, stb_100.clone()],
            Some("act-0"),
            &MonitoredQuotaPool::GeminiPool,
            -20,
            -5,
        )
        .should_switch
    );
    assert!(
        !select_failover_candidate(
            &[act_1, stb_100.clone()],
            Some("act-1"),
            &MonitoredQuotaPool::GeminiPool,
            -20,
            -5,
        )
        .should_switch
    );

    // Oversized threshold (150) clamps to 99: active=99% switches to 100% standby, active=100% stays
    let rec_high = select_failover_candidate(
        &[act_99, stb_100.clone()],
        Some("act-99"),
        &MonitoredQuotaPool::GeminiPool,
        150,
        1,
    );
    assert!(rec_high.should_switch);
    assert_eq!(rec_high.candidate_id.as_deref(), Some("stb-100"));
    assert!(
        !select_failover_candidate(
            &[act_100, stb_100],
            Some("act-100"),
            &MonitoredQuotaPool::GeminiPool,
            150,
            1,
        )
        .should_switch
    );

    // S2-14: NamedModel for Claude uses Claude 7d reserve (`cla_7d`), NOT Gemini 7d
    let mut active_claude = build_policy_profile("act-cla", 50, 90, 4, "Pro");
    let mut bad_cla_7d = build_policy_profile("bad-cla-7d", 90, 100, 85, "Pro");
    let mut good_cla_7d = build_policy_profile("good-cla-7d", 20, 0, 70, "Pro");
    // Attach explicit Claude 7d buckets: bad_cla_7d has 0% Claude 7d (exhausted!), good_cla_7d has 50% Claude 7d
    for (prof, cla_7d_frac) in [
        (&mut active_claude, 0.80),
        (&mut bad_cla_7d, 0.0),
        (&mut good_cla_7d, 0.50),
    ] {
        prof.quota.as_mut().unwrap().groups[1]
            .buckets
            .push(QuotaBucket {
                bucket_id: "c-7d".to_string(),
                window: "7d".to_string(),
                remaining_fraction: cla_7d_frac,
                reset_time: None,
                display_name: None,
            });
    }
    let rec_named = select_failover_candidate(
        &[active_claude, bad_cla_7d, good_cla_7d],
        Some("act-cla"),
        &MonitoredQuotaPool::from_arg(Some("model:claude-sonnet")),
        5,
        10,
    );
    assert!(rec_named.should_switch);
    assert_eq!(
        rec_named.candidate_id.as_deref(),
        Some("good-cla-7d"),
        "NamedModel Claude failover must reject candidates with 0% Claude 7d reserve"
    );

    // S2-14: Deterministic alphabetical email tie-breaker regardless of slice order
    let active_tie = build_policy_profile("act-tie", 3, 90, 90, "Pro");
    let mut alpha = build_policy_profile("id-z", 80, 90, 85, "Pro");
    alpha.email = "alpha@example.com".to_string();
    let mut zeta = build_policy_profile("id-a", 80, 90, 85, "Pro");
    zeta.email = "zeta@example.com".to_string();

    let order_1 = select_failover_candidate(
        &[active_tie.clone(), alpha.clone(), zeta.clone()],
        Some("act-tie"),
        &MonitoredQuotaPool::GeminiPool,
        5,
        10,
    );
    let order_2 = select_failover_candidate(
        &[active_tie, zeta, alpha],
        Some("act-tie"),
        &MonitoredQuotaPool::GeminiPool,
        5,
        10,
    );
    assert_eq!(
        order_1.candidate_email.as_deref(),
        Some("alpha@example.com")
    );
    assert_eq!(
        order_2.candidate_email.as_deref(),
        Some("alpha@example.com")
    );
}

async fn spawn_cloudcode_mock_with_headers<F>(handler: F) -> String
where
    F: Fn(String) -> (u16, Vec<(String, String)>, String) + Send + Sync + 'static,
{
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind loopback");
    let addr = listener.local_addr().expect("local addr");
    let handler = Arc::new(handler);

    tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            let h = Arc::clone(&handler);
            tokio::spawn(async move {
                let mut buf = vec![0u8; 16_384];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req_str = String::from_utf8_lossy(&buf[..n]).into_owned();
                let (status, extra_headers, body) = h(req_str);
                let reason = match status {
                    200 => "OK",
                    401 => "Unauthorized",
                    403 => "Forbidden",
                    429 => "Too Many Requests",
                    _ => "Service Unavailable",
                };
                let mut header_block = String::new();
                for (k, v) in extra_headers {
                    header_block.push_str(&format!("{}: {}\r\n", k, v));
                }
                let reply = format!(
                    "HTTP/1.1 {} {}\r\nContent-Type: application/json\r\n{}Content-Length: {}\r\nConnection: close\r\n\r\n{}",
                    status,
                    reason,
                    header_block,
                    body.len(),
                    body
                );
                let _ = sock.write_all(reply.as_bytes()).await;
                let _ = sock.shutdown().await;
            });
        }
    });

    format!("http://{}", addr)
}

#[tokio::test]
async fn telemetry_passive_cross_window_poll_lease_deduplicates_and_manual_bypasses_lease() {
    let tmp = tempdir().expect("tempdir");
    let vault = Vault::open_at(tmp.path().to_path_buf()).expect("open vault");
    let (acc, _) = vault
        .upsert_grant(
            Some("lease.active@example.com"),
            None,
            Some("proj-lease".to_string()),
            GrantTrack::Unified,
            fresh_grant("lease_tok"),
            None,
            false,
        )
        .expect("upsert")
        .expect("profile");
    vault
        .set_last_active_account(&acc.id)
        .expect("set last active");

    let summary_hits = Arc::new(AtomicUsize::new(0));
    let summary_hits_ref = Arc::clone(&summary_hits);

    let base = spawn_cloudcode_mock(move |req| {
        if req.contains("/loadCodeAssist") {
            (
                200,
                r#"{"cloudaicompanionProject":"proj-lease","paidTier":{"name":"Google AI Pro"}}"#
                    .to_string(),
            )
        } else if req.contains("/retrieveUserQuotaSummary") {
            summary_hits_ref.fetch_add(1, Ordering::SeqCst);
            (
                200,
                r#"{"groups":[
                    {"displayName":"Gemini","buckets":[{"bucketId":"g-5h","window":"5h","remainingFraction":0.84}]},
                    {"displayName":"Claude / 3P","buckets":[{"bucketId":"c-5h","window":"5h","remainingFraction":0.71}]}
                ]}"#
                .to_string(),
            )
        } else {
            (404, "{}".to_string())
        }
    })
    .await;

    let load_url = format!("{}/loadCodeAssist", base);
    let sum_url = format!("{}/retrieveUserQuotaSummary", base);
    let mod_url = format!("{}/fetchAvailableModels", base);
    let load_arr = [load_url.as_str()];
    let sum_arr = [sum_url.as_str()];
    let mod_arr = [mod_url.as_str()];
    let endpoints = CloudCodeEndpoints {
        load: &load_arr,
        quota_summary: &sum_arr,
        available_models: &mod_arr,
    };

    let passive_opts = QuotaRefreshOptions {
        passive: true,
        poll_interval_secs: 60,
        active_account_id: Some(acc.id.clone()),
        failover_threshold_pct: 5,
    };

    // 1. First window acquires passive poll lease and queries upstream once
    let r1 =
        refresh_vault_quotas_with_endpoints_and_options(&vault, None, &endpoints, &passive_opts)
            .await
            .expect("passive poll 1");
    assert!(!r1.skipped_by_lease);
    assert_eq!(r1.results.len(), 1);
    assert!(r1.results[0].ok);
    assert!(!r1.results[0].cached);
    assert_eq!(r1.results[0].gemini_pct, Some(84));
    assert_eq!(summary_hits.load(Ordering::SeqCst), 1);

    // 2. Sibling window immediately calls `--passive` within `0.8 * 60s = 48s` -> 0 HTTP calls!
    let r2 =
        refresh_vault_quotas_with_endpoints_and_options(&vault, None, &endpoints, &passive_opts)
            .await
            .expect("passive poll 2");
    assert!(
        r2.skipped_by_lease,
        "Second passive poll within 0.8 * poll_interval must hit cross-window lease"
    );
    assert_eq!(
        summary_hits.load(Ordering::SeqCst),
        1,
        "Lease hit must emit 0 upstream HTTP requests"
    );
    assert_eq!(r2.results.len(), 1);
    assert!(r2.results[0].ok);
    assert!(r2.results[0].cached);
    assert_eq!(r2.results[0].gemini_pct, Some(84));
    assert_eq!(r2.results[0].claude_pct, Some(71));

    // 3. Explicit manual refresh (`passive: false`) MUST bypass the passive lease immediately
    let r3 = refresh_vault_quotas_with_endpoints(&vault, None, &endpoints)
        .await
        .expect("manual refresh");
    assert!(!r3.skipped_by_lease);
    assert_eq!(
        summary_hits.load(Ordering::SeqCst),
        2,
        "Manual refresh must bypass passive lease"
    );
}

#[tokio::test]
async fn telemetry_passive_tiered_standby_cadence_and_pre_failover_on_demand_refresh() {
    let tmp = tempdir().expect("tempdir");
    let vault = Vault::open_at(tmp.path().to_path_buf()).expect("open vault");
    let now = chrono::Utc::now().timestamp();

    let seed_with_quota = |email: &str,
                           tag: &str,
                           g_frac: f64,
                           c_frac: f64,
                           updated_ago_secs: i64,
                           last_used_ago_secs: i64| {
        let (mut p, _) = vault
            .upsert_grant(
                Some(email),
                None,
                Some(format!("proj-{}", tag)),
                GrantTrack::Unified,
                fresh_grant(tag),
                None,
                false,
            )
            .expect("upsert")
            .expect("profile");
        p.tier_checked_at = Some(now - 60);
        p.last_used = now - last_used_ago_secs;
        p.quota = Some(QuotaSnapshot {
            groups: vec![
                QuotaGroup {
                    display_name: "Gemini".to_string(),
                    buckets: vec![QuotaBucket {
                        bucket_id: "g-5h".to_string(),
                        window: "5h".to_string(),
                        remaining_fraction: g_frac,
                        reset_time: None,
                        display_name: None,
                    }],
                },
                QuotaGroup {
                    display_name: "Claude / 3P".to_string(),
                    buckets: vec![QuotaBucket {
                        bucket_id: "c-5h".to_string(),
                        window: "5h".to_string(),
                        remaining_fraction: c_frac,
                        reset_time: None,
                        display_name: None,
                    }],
                },
            ],
            models: Vec::new(),
            subscription_tier: Some("Google AI Pro".to_string()),
            subscription_tier_id: None,
            last_updated: now - updated_ago_secs,
            is_forbidden: false,
            forbidden_reason: None,
        });
        vault.save_account(&p).expect("save seeded");
        p
    };

    // 1. Active account (healthy on pass 1, low on pass 2)
    let acc_active = seed_with_quota("active@example.com", "act_tok", 0.80, 0.80, 30, 10);
    // 2. Banned standby -> ALWAYS skipped in passive mode
    let mut acc_banned = seed_with_quota("banned@example.com", "ban_tok", 0.0, 0.0, 3600, 7200);
    acc_banned.banned = true;
    acc_banned.quota.as_mut().unwrap().is_forbidden = true;
    vault.save_account(&acc_banned).expect("save banned");
    // 3. Validation-blocked standby -> ALWAYS skipped in passive mode
    let mut acc_blocked = seed_with_quota("blocked@example.com", "blk_tok", 0.0, 0.0, 3600, 7200);
    acc_blocked.validation_blocked = true;
    acc_blocked.quota.as_mut().unwrap().is_forbidden = true;
    vault.save_account(&acc_blocked).expect("save blocked");
    // 4. Healthy 100% unused standby (20m old: >= 15m, < 30m) -> skipped on healthy passive tick!
    let acc_full_unused = seed_with_quota(
        "full.unused@example.com",
        "full20_tok",
        1.0,
        0.996,
        20 * 60,
        40 * 60,
    );
    // 5. Partial healthy standby (5m old: < 15m) -> skipped on healthy passive tick!
    let acc_partial_fresh = seed_with_quota(
        "partial.fresh@example.com",
        "part5_tok",
        0.70,
        0.75,
        5 * 60,
        10 * 60,
    );
    // 6. Partial healthy standby (20m old: >= 15m) -> polled on passive tick!
    let acc_partial_stale = seed_with_quota(
        "partial.stale@example.com",
        "part20_tok",
        0.65,
        0.70,
        20 * 60,
        25 * 60,
    );
    // 7. Healthy 100% unused standby (35m old: >= 30m) -> polled on passive tick!
    let acc_full_stale = seed_with_quota(
        "full.stale@example.com",
        "full35_tok",
        1.0,
        1.0,
        35 * 60,
        50 * 60,
    );

    let active_low_phase = Arc::new(AtomicUsize::new(0));
    let active_low_ref = Arc::clone(&active_low_phase);
    let hit_tokens = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let hit_tokens_ref = Arc::clone(&hit_tokens);

    let base = spawn_cloudcode_mock(move |req| {
        if req.contains("/retrieveUserQuotaSummary") {
            let phase = active_low_ref.load(Ordering::SeqCst);
            for tag in [
                "act_tok",
                "ban_tok",
                "blk_tok",
                "full20_tok",
                "part5_tok",
                "part20_tok",
                "full35_tok",
            ] {
                if req.contains(tag) {
                    hit_tokens_ref.lock().unwrap().push(tag.to_string());
                    let frac = if tag == "act_tok" && phase == 1 {
                        0.04
                    } else {
                        0.88
                    };
                    return (
                        200,
                        format!(
                            r#"{{"groups":[{{"displayName":"Gemini","buckets":[{{"bucketId":"g-5h","window":"5h","remainingFraction":{}}}]}}]}}"#,
                            frac
                        ),
                    );
                }
            }
        }
        (404, "{}".to_string())
    })
    .await;

    let load_url = format!("{}/loadCodeAssist", base);
    let sum_url = format!("{}/retrieveUserQuotaSummary", base);
    let mod_url = format!("{}/fetchAvailableModels", base);
    let load_arr = [load_url.as_str()];
    let sum_arr = [sum_url.as_str()];
    let mod_arr = [mod_url.as_str()];
    let endpoints = CloudCodeEndpoints {
        load: &load_arr,
        quota_summary: &sum_arr,
        available_models: &mod_arr,
    };

    let opts = QuotaRefreshOptions {
        passive: true,
        poll_interval_secs: 60,
        active_account_id: Some(acc_active.id.clone()),
        failover_threshold_pct: 5,
    };

    // Pass 1 (healthy active @ 88%): ONLY active + part20 + full35 should hit upstream!
    let rep1 = refresh_vault_quotas_with_endpoints_and_options(&vault, None, &endpoints, &opts)
        .await
        .expect("pass 1");
    assert_eq!(rep1.results.len(), 7);
    let mut polled_1 = hit_tokens.lock().unwrap().clone();
    polled_1.sort();
    assert_eq!(
        polled_1,
        vec!["act_tok", "full35_tok", "part20_tok"],
        "Tiered passive cadence must poll active + >=15m partial + >=30m full standbys only"
    );

    let full_unused_res = rep1
        .results
        .iter()
        .find(|r| r.account_id == acc_full_unused.id)
        .unwrap();
    assert!(full_unused_res.cached);
    assert!(full_unused_res.ok);

    let partial_fresh_res = rep1
        .results
        .iter()
        .find(|r| r.account_id == acc_partial_fresh.id)
        .unwrap();
    assert!(partial_fresh_res.cached);

    let banned_res = rep1
        .results
        .iter()
        .find(|r| r.account_id == acc_banned.id)
        .unwrap();
    assert!(banned_res.cached);
    assert!(!banned_res.ok);

    // Clear lease file so pass 2 runs immediately; drop active quota to 4% (<= 5% threshold)
    vault.remove_aux_file_locked(".quota-poll-lease.json");
    hit_tokens.lock().unwrap().clear();
    active_low_phase.store(1, Ordering::SeqCst);

    // Pass 2 (pre-failover urgency: active drops to 4% <= 5%):
    // `full_unused` (20m old) & `partial_fresh` (5m old) MUST now refresh on-demand!
    // `banned` and `validation_blocked` MUST still be skipped!
    let rep2 = refresh_vault_quotas_with_endpoints_and_options(&vault, None, &endpoints, &opts)
        .await
        .expect("pass 2");
    assert_eq!(rep2.results.len(), 7);
    let mut polled_2 = hit_tokens.lock().unwrap().clone();
    polled_2.sort();
    assert!(polled_2.contains(&"act_tok".to_string()));
    assert!(
        polled_2.contains(&"full20_tok".to_string()),
        "Pre-failover urgency must refresh stale 100% standby on-demand"
    );
    assert!(
        polled_2.contains(&"part5_tok".to_string()),
        "Pre-failover urgency must refresh stale partial standby on-demand"
    );
    assert!(!polled_2.contains(&"ban_tok".to_string()));
    assert!(!polled_2.contains(&"blk_tok".to_string()));
    assert_eq!(acc_partial_stale.email, "partial.stale@example.com");
    assert_eq!(acc_full_stale.email, "full.stale@example.com");
}

#[tokio::test]
async fn telemetry_24h_load_code_assist_cache_skips_redundant_posts_in_passive_mode() {
    let tmp = tempdir().expect("tempdir");
    let vault = Vault::open_at(tmp.path().to_path_buf()).expect("open vault");
    let (acc, _) = vault
        .upsert_grant(
            Some("tiercache@example.com"),
            None,
            None,
            GrantTrack::Unified,
            fresh_grant("tier_tok"),
            None,
            false,
        )
        .expect("upsert")
        .expect("profile");

    let load_hits = Arc::new(AtomicUsize::new(0));
    let sum_hits = Arc::new(AtomicUsize::new(0));
    let load_hits_ref = Arc::clone(&load_hits);
    let sum_hits_ref = Arc::clone(&sum_hits);

    let base = spawn_cloudcode_mock(move |req| {
        if req.contains("/loadCodeAssist") {
            load_hits_ref.fetch_add(1, Ordering::SeqCst);
            (
                200,
                r#"{"cloudaicompanionProject":"proj-cached-24h","paidTier":{"name":"Google AI Ultra"}}"#
                    .to_string(),
            )
        } else if req.contains("/retrieveUserQuotaSummary") {
            sum_hits_ref.fetch_add(1, Ordering::SeqCst);
            (
                200,
                r#"{"groups":[{"displayName":"Gemini","buckets":[{"bucketId":"g-5h","window":"5h","remainingFraction":0.92}]}]}"#
                    .to_string(),
            )
        } else {
            (404, "{}".to_string())
        }
    })
    .await;

    let load_url = format!("{}/loadCodeAssist", base);
    let sum_url = format!("{}/retrieveUserQuotaSummary", base);
    let mod_url = format!("{}/fetchAvailableModels", base);
    let load_arr = [load_url.as_str()];
    let sum_arr = [sum_url.as_str()];
    let mod_arr = [mod_url.as_str()];
    let endpoints = CloudCodeEndpoints {
        load: &load_arr,
        quota_summary: &sum_arr,
        available_models: &mod_arr,
    };

    let passive_opts = QuotaRefreshOptions {
        passive: true,
        poll_interval_secs: 60,
        active_account_id: Some(acc.id.clone()),
        failover_threshold_pct: 5,
    };

    // 1. First passive poll: missing project_id & tier_checked_at -> POSTs loadCodeAssist once
    let r1 = refresh_vault_quotas_with_endpoints_and_options(
        &vault,
        Some(&acc.id),
        &endpoints,
        &passive_opts,
    )
    .await
    .expect("poll 1");
    assert!(r1.results[0].ok);
    assert_eq!(load_hits.load(Ordering::SeqCst), 1);
    assert_eq!(sum_hits.load(Ordering::SeqCst), 1);

    let after_1 = vault.load_account(&acc.id).expect("reload");
    assert_eq!(after_1.project_id.as_deref(), Some("proj-cached-24h"));
    assert!(after_1.tier_checked_at.is_some());
    assert!(!should_probe_code_assist_tier(
        &after_1,
        true,
        chrono::Utc::now().timestamp()
    ));

    // 2. Second passive poll within 24h -> skips loadCodeAssist (still 1), polls summary (2)!
    let r2 = refresh_vault_quotas_with_endpoints_and_options(
        &vault,
        Some(&acc.id),
        &endpoints,
        &passive_opts,
    )
    .await
    .expect("poll 2");
    assert!(r2.results[0].ok);
    assert_eq!(
        r2.results[0].subscription_tier.as_deref(),
        Some("Google AI Ultra")
    );
    assert_eq!(
        load_hits.load(Ordering::SeqCst),
        1,
        "24h loadCodeAssist cache must skip redundant POST on passive ticks"
    );
    assert_eq!(sum_hits.load(Ordering::SeqCst), 2);

    // 3. Explicit manual refresh (`passive: false`) forces re-probe (load_hits -> 2)
    let r3 = refresh_vault_quotas_with_endpoints(&vault, Some(&acc.id), &endpoints)
        .await
        .expect("manual refresh");
    assert!(r3.results[0].ok);
    assert_eq!(
        load_hits.load(Ordering::SeqCst),
        2,
        "Manual refresh must force loadCodeAssist re-probe"
    );

    // 4. Expired > 24h cache -> passive poll re-probes loadCodeAssist (load_hits -> 3)
    let mut expired = vault.load_account(&acc.id).expect("reload");
    expired.tier_checked_at = Some(chrono::Utc::now().timestamp() - (25 * 3600));
    vault.save_account(&expired).expect("save expired");
    let r4 = refresh_vault_quotas_with_endpoints_and_options(
        &vault,
        Some(&acc.id),
        &endpoints,
        &passive_opts,
    )
    .await
    .expect("poll 4");
    assert!(r4.results[0].ok);
    assert_eq!(load_hits.load(Ordering::SeqCst), 3);
}

#[tokio::test]
async fn telemetry_http_429_retry_after_stops_immediately_without_amplification_and_preserves_cache(
) {
    // 1. Unit-check Retry-After header parsing & clamping (`30..=900`, default `60`)
    let now = chrono::Utc::now();
    let mut headers = reqwest::header::HeaderMap::new();
    assert_eq!(parse_retry_after_secs(&headers, now), 60);
    headers.insert(reqwest::header::RETRY_AFTER, "5".parse().unwrap());
    assert_eq!(parse_retry_after_secs(&headers, now), 30);
    headers.insert(reqwest::header::RETRY_AFTER, "120".parse().unwrap());
    assert_eq!(parse_retry_after_secs(&headers, now), 120);
    headers.insert(reqwest::header::RETRY_AFTER, "9999".parse().unwrap());
    assert_eq!(parse_retry_after_secs(&headers, now), 900);
    headers.insert(
        reqwest::header::RETRY_AFTER,
        "not-a-valid-date".parse().unwrap(),
    );
    assert_eq!(parse_retry_after_secs(&headers, now), 60);

    let tmp = tempdir().expect("tempdir");
    let vault = Vault::open_at(tmp.path().to_path_buf()).expect("open vault");
    let (mut acc, _) = vault
        .upsert_grant(
            Some("ratelimited@example.com"),
            None,
            Some("proj-429".to_string()),
            GrantTrack::Unified,
            fresh_grant("rl_tok"),
            None,
            false,
        )
        .expect("upsert")
        .expect("profile");
    acc.tier_checked_at = Some(chrono::Utc::now().timestamp());
    acc.quota = Some(QuotaSnapshot {
        groups: vec![
            QuotaGroup {
                display_name: "Gemini".to_string(),
                buckets: vec![QuotaBucket {
                    bucket_id: "g-5h".to_string(),
                    window: "5h".to_string(),
                    remaining_fraction: 0.82,
                    reset_time: None,
                    display_name: None,
                }],
            },
            QuotaGroup {
                display_name: "Claude / 3P".to_string(),
                buckets: vec![QuotaBucket {
                    bucket_id: "c-5h".to_string(),
                    window: "5h".to_string(),
                    remaining_fraction: 0.64,
                    reset_time: None,
                    display_name: None,
                }],
            },
        ],
        models: Vec::new(),
        subscription_tier: Some("Google AI Ultra".to_string()),
        subscription_tier_id: None,
        last_updated: chrono::Utc::now().timestamp() - 300,
        is_forbidden: false,
        forbidden_reason: None,
    });
    vault.save_account(&acc).expect("seed cached quota");

    let summary_or_models_hits = Arc::new(AtomicUsize::new(0));
    let hits_ref = Arc::clone(&summary_or_models_hits);

    let base = spawn_cloudcode_mock_with_headers(move |req| {
        if req.contains("/retrieveUserQuotaSummary") || req.contains("/fetchAvailableModels") {
            hits_ref.fetch_add(1, Ordering::SeqCst);
            return (
                429,
                vec![("Retry-After".to_string(), "120".to_string())],
                r#"{"error":{"code":429,"status":"RESOURCE_EXHAUSTED"}}"#.to_string(),
            );
        }
        (404, Vec::new(), "{}".to_string())
    })
    .await;

    // Provide 3 summary + 3 models endpoints (daily, sandbox, prod) to prove ZERO 4x/6x amplification!
    let load_1 = format!("{}/load1", base);
    let sum_1 = format!("{}/daily/retrieveUserQuotaSummary", base);
    let sum_2 = format!("{}/sandbox/retrieveUserQuotaSummary", base);
    let sum_3 = format!("{}/prod/retrieveUserQuotaSummary", base);
    let mod_1 = format!("{}/daily/fetchAvailableModels", base);
    let mod_2 = format!("{}/sandbox/fetchAvailableModels", base);
    let mod_3 = format!("{}/prod/fetchAvailableModels", base);
    let load_arr = [load_1.as_str()];
    let sum_arr = [sum_1.as_str(), sum_2.as_str(), sum_3.as_str()];
    let mod_arr = [mod_1.as_str(), mod_2.as_str(), mod_3.as_str()];
    let endpoints = CloudCodeEndpoints {
        load: &load_arr,
        quota_summary: &sum_arr,
        available_models: &mod_arr,
    };

    let passive_opts = QuotaRefreshOptions {
        passive: true,
        poll_interval_secs: 60,
        active_account_id: Some(acc.id.clone()),
        failover_threshold_pct: 5,
    };

    let rep = refresh_vault_quotas_with_endpoints_and_options(
        &vault,
        Some(&acc.id),
        &endpoints,
        &passive_opts,
    )
    .await
    .expect("refresh 429");

    assert_eq!(
        summary_or_models_hits.load(Ordering::SeqCst),
        1,
        "HTTP 429 MUST stop immediately on attempt 1 (ZERO fallback/sandbox/models amplification)"
    );
    assert_eq!(rep.results.len(), 1);
    assert!(!rep.results[0].ok);
    assert_eq!(rep.results[0].retry_after_secs, Some(120));
    assert_eq!(rep.results[0].gemini_pct, Some(82));
    assert_eq!(rep.results[0].claude_pct, Some(64));
    assert_eq!(
        rep.results[0].subscription_tier.as_deref(),
        Some("Google AI Ultra")
    );

    // Persisted vault profile must keep cached percentages and MUST NOT become is_forbidden!
    let reloaded = vault.load_account(&acc.id).expect("reload");
    let snap = reloaded.quota.expect("cached quota intact");
    assert!(
        !snap.is_forbidden,
        "HTTP 429 rate-limit must NEVER mark an account is_forbidden"
    );
    assert_eq!(snap.summary_percentages(), (Some(64), Some(82)));

    // Subsequent passive poll during active 120s cooldown MUST emit 0 upstream HTTP calls!
    let rep_cooldown = refresh_vault_quotas_with_endpoints_and_options(
        &vault,
        Some(&acc.id),
        &endpoints,
        &passive_opts,
    )
    .await
    .expect("cooldown poll");
    assert_eq!(
        summary_or_models_hits.load(Ordering::SeqCst),
        1,
        "Active 429 cooldown must suppress passive upstream requests"
    );
    assert!(rep_cooldown.results[0].cached);
    assert!(rep_cooldown.results[0].retry_after_secs.unwrap_or(0) > 0);
}

#[tokio::test]
async fn telemetry_elemental_pools_named_model_preservation_prod_endpoints_dynamic_ua_and_bounded_concurrency(
) {
    // 1. Production cloudcode-pa.googleapis.com fallback endpoints exist in spec
    assert!(CLOUDCODE_QUOTA_SUMMARY_ENDPOINTS.iter().any(|u| u
        .starts_with("https://cloudcode-pa.googleapis.com/v1internal:retrieveUserQuotaSummary")));
    assert!(CLOUDCODE_MODELS_ENDPOINTS
        .iter()
        .any(|u| u
            .starts_with("https://cloudcode-pa.googleapis.com/v1internal:fetchAvailableModels")));

    // 2. Elemental pool classification (Gemini vs Claude/3P) and no `"3pro"` false match
    for gem in [
        "Gemini Carbon (High)",
        "Gemini Neon",
        "Gemini Helium",
        "Gemini Hydrogen",
        "Gemini Argon",
        "Orchestrator (Carbon)",
        "Orchestrator (Neon)",
        "Gemini 3Pro",
    ] {
        assert!(
            is_gemini_pool_signature(gem),
            "Expected Gemini pool match for '{}'",
            gem
        );
        assert!(
            !is_claude_pool_signature(gem),
            "Must NOT misclassify '{}' into Claude pool",
            gem
        );
        let grp = QuotaGroup {
            display_name: gem.to_string(),
            buckets: vec![QuotaBucket {
                bucket_id: "5h".to_string(),
                window: "5h".to_string(),
                remaining_fraction: 0.77,
                reset_time: None,
                display_name: None,
            }],
        };
        assert!(grp.belongs_to_gemini_pool());
        assert!(!grp.belongs_to_claude_pool());
    }
    for cla in [
        "Claude Sonnet 4.6",
        "Claude Haiku 4.5",
        "GPT-OSS 120B",
        "Claude / 3P",
    ] {
        assert!(is_claude_pool_signature(cla));
        assert!(!is_gemini_pool_signature(cla));
    }

    // 3. Dynamic agy version detection & sanitization
    assert_eq!(
        parse_clean_semver_token("v2.45.3-beta"),
        Some("2.45.3".to_string())
    );
    assert_eq!(
        parse_clean_semver_token("2.44.0\r\nX-Injected: 1"),
        Some("2.44.0".to_string())
    );
    assert_eq!(parse_clean_semver_token("invalid"), None);

    let ver_tmp = tempdir().expect("ver tempdir");
    let daemon_dir = ver_tmp.path().join("antigravity").join("daemon");
    std::fs::create_dir_all(&daemon_dir).unwrap();
    std::fs::write(
        daemon_dir.join("hub_51234.json"),
        r#"{"pid":123,"port":51234,"lsVersion":"2.48.2"}"#,
    )
    .unwrap();
    let detected = detect_hub_version_from_dirs(Some(ver_tmp.path()), &[]);
    assert_eq!(detected.as_deref(), Some("2.48.2"));
    assert!(build_hub_user_agent_for_version("2.48.2").starts_with("antigravity/hub/2.48.2 "));
    assert!(build_hub_user_agent_for_version("not-a-ver")
        .starts_with(&format!("antigravity/hub/{} ", HUB_RELEASE_VERSION)));

    // 4. `retrieveUserQuotaSummary` preserves & updates cached `models` + wire `modelIds` for NamedModel failover
    let tmp = tempdir().expect("tempdir");
    let vault = Vault::open_at(tmp.path().to_path_buf()).expect("open vault");
    let (mut acc, _) = vault
        .upsert_grant(
            Some("namedmodel@example.com"),
            None,
            Some("proj-nm".to_string()),
            GrantTrack::Unified,
            fresh_grant("nm_tok"),
            None,
            false,
        )
        .expect("upsert")
        .expect("profile");
    acc.quota = Some(QuotaSnapshot {
        groups: Vec::new(),
        models: vec![ModelQuotaEntry {
            model_id: "claude-sonnet-4-6".to_string(),
            display_name: Some("Claude Sonnet 4.6".to_string()),
            remaining_pct: 90,
            reset_time: None,
        }],
        subscription_tier: Some("Pro".to_string()),
        subscription_tier_id: None,
        last_updated: 1_800_000_000,
        is_forbidden: false,
        forbidden_reason: None,
    });
    vault.save_account(&acc).expect("seed");

    let base = spawn_cloudcode_mock(|req| {
        if req.contains("/retrieveUserQuotaSummary") {
            (
                200,
                r#"{"groups":[
                    {"displayName":"Gemini","modelIds":["gemini-4-carbon","gemini-4-neon"],"buckets":[
                        {"bucketId":"gemini-5h","window":"5h","remainingFraction":0.66}
                    ]},
                    {"displayName":"Claude / 3P","buckets":[
                        {"bucketId":"claude-5h","window":"5h","remainingFraction":0.18}
                    ]}
                ]}"#
                .to_string(),
            )
        } else {
            (404, "{}".to_string())
        }
    })
    .await;

    let load_url = format!("{}/loadCodeAssist", base);
    let sum_url = format!("{}/retrieveUserQuotaSummary", base);
    let mod_url = format!("{}/fetchAvailableModels", base);
    let load_arr = [load_url.as_str()];
    let sum_arr = [sum_url.as_str()];
    let mod_arr = [mod_url.as_str()];
    let endpoints = CloudCodeEndpoints {
        load: &load_arr,
        quota_summary: &sum_arr,
        available_models: &mod_arr,
    };

    let rep = refresh_vault_quotas_with_endpoints(&vault, Some(&acc.id), &endpoints)
        .await
        .expect("refresh named model");
    assert!(rep.results[0].ok);
    let reloaded = vault.load_account(&acc.id).expect("reload");
    let snap = reloaded.quota.as_ref().expect("quota");
    assert!(
        !snap.models.is_empty(),
        "retrieveUserQuotaSummary must NOT wipe snapshot.models to empty Vec"
    );
    let carbon_entry = snap
        .models
        .iter()
        .find(|m| m.model_id == "gemini-4-carbon")
        .expect("wire modelIds preserved");
    assert_eq!(carbon_entry.remaining_pct, 66);
    let retained_sonnet = snap
        .models
        .iter()
        .find(|m| m.model_id == "claude-sonnet-4-6")
        .expect("prior cached model entry preserved & refreshed");
    assert_eq!(
        retained_sonnet.remaining_pct, 18,
        "Retained claude-sonnet-4-6 must update from fresh Claude / 3P group percentage"
    );

    // 5. Bounded concurrency (`<= 3` simultaneous in-flight HTTP requests across 6 accounts)
    let conc_tmp = tempdir().expect("conc tempdir");
    let conc_vault = Vault::open_at(conc_tmp.path().to_path_buf()).expect("open conc vault");
    for idx in 0..6 {
        let (mut p, _) = conc_vault
            .upsert_grant(
                Some(&format!("user{}@example.com", idx)),
                None,
                Some(format!("proj-{}", idx)),
                GrantTrack::Unified,
                fresh_grant(&format!("conc_tok_{}", idx)),
                None,
                false,
            )
            .unwrap()
            .unwrap();
        p.tier_checked_at = Some(chrono::Utc::now().timestamp());
        conc_vault.save_account(&p).unwrap();
    }

    let in_flight = Arc::new(AtomicUsize::new(0));
    let max_in_flight = Arc::new(AtomicUsize::new(0));
    let in_flight_ref = Arc::clone(&in_flight);
    let max_ref = Arc::clone(&max_in_flight);

    let conc_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let conc_addr = conc_listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = conc_listener.accept().await {
            let inf = Arc::clone(&in_flight_ref);
            let mx = Arc::clone(&max_ref);
            tokio::spawn(async move {
                let mut buf = vec![0u8; 8192];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).into_owned();
                if req.contains("/retrieveUserQuotaSummary") {
                    let cur = inf.fetch_add(1, Ordering::SeqCst) + 1;
                    mx.fetch_max(cur, Ordering::SeqCst);
                    tokio::time::sleep(std::time::Duration::from_millis(60)).await;
                    inf.fetch_sub(1, Ordering::SeqCst);
                }
                let body = r#"{"groups":[{"displayName":"Gemini","buckets":[{"bucketId":"g-5h","window":"5h","remainingFraction":0.9}]}]}"#;
                let reply = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = sock.write_all(reply.as_bytes()).await;
                let _ = sock.shutdown().await;
            });
        }
    });

    let c_load = format!("http://{}/loadCodeAssist", conc_addr);
    let c_sum = format!("http://{}/retrieveUserQuotaSummary", conc_addr);
    let c_mod = format!("http://{}/fetchAvailableModels", conc_addr);
    let c_load_arr = [c_load.as_str()];
    let c_sum_arr = [c_sum.as_str()];
    let c_mod_arr = [c_mod.as_str()];
    let c_ep = CloudCodeEndpoints {
        load: &c_load_arr,
        quota_summary: &c_sum_arr,
        available_models: &c_mod_arr,
    };

    let conc_rep = refresh_vault_quotas_with_endpoints(&conc_vault, None, &c_ep)
        .await
        .expect("concurrent refresh");
    assert_eq!(conc_rep.results.len(), 6);
    assert!(conc_rep.results.iter().all(|r| r.ok));
    let observed_max = max_in_flight.load(Ordering::SeqCst);
    assert!(
        (2..=3).contains(&observed_max),
        "Expected bounded concurrency in 2..=3 across 6 accounts, observed max={}",
        observed_max
    );

    // 6. Async User-Agent wrapper offloads cold detection safely and matches sync builder
    let async_ua = ag_switcher_core::spec::build_hub_user_agent_async().await;
    assert_eq!(async_ua, ag_switcher_core::spec::build_hub_user_agent());
    assert!(async_ua.starts_with("antigravity/hub/"));
}

#[tokio::test]
async fn load_code_assist_persists_tier_id_falls_back_past_empty_paid_tier_and_clears_stale_id() {
    let dir = tempdir().expect("tempdir");
    let vault = Vault::open_at(dir.path().to_path_buf()).expect("open vault");
    let (acc, _) = vault
        .upsert_grant(
            Some("plus@gmail.com"),
            Some("Plus User".to_string()),
            None,
            GrantTrack::Standard,
            fresh_grant("plus"),
            None,
            false,
        )
        .expect("upsert grant")
        .expect("profile");

    let step = Arc::new(AtomicUsize::new(0));
    let step_srv = Arc::clone(&step);
    let base = spawn_cloudcode_mock(move |req| {
        if req.contains("/loadCodeAssist") {
            let cur = step_srv.load(Ordering::SeqCst);
            if cur == 0 {
                // Empty paidTier object must fall back to currentTier preserving BOTH name and id
                (
                    200,
                    r#"{"cloudaicompanionProject":"proj-plus","paidTier":{},"currentTier":{"id":"g1-plus-tier","name":"Antigravity Starter Quota"}}"#
                        .to_string(),
                )
            } else {
                // Subsequent downgrade without g1-plus-tier must clear stale subscription_tier_id
                (
                    200,
                    r#"{"cloudaicompanionProject":"proj-plus","paidTier":null,"currentTier":{"id":"free-tier","name":"Antigravity Starter Quota"}}"#
                        .to_string(),
                )
            }
        } else if req.contains("/retrieveUserQuotaSummary") {
            (
                200,
                r#"{"groups":[{"displayName":"Gemini Models","buckets":[{"bucketId":"gemini-weekly","window":"weekly","remainingFraction":1.0,"resetTime":"2027-01-09T00:00:00Z"}]}]}"#
                    .to_string(),
            )
        } else {
            (200, r#"{"models":{}}"#.to_string())
        }
    })
    .await;

    let load_url = format!("{}/loadCodeAssist", base);
    let sum_url = format!("{}/retrieveUserQuotaSummary", base);
    let mod_url = format!("{}/fetchAvailableModels", base);
    let load_arr = [load_url.as_str()];
    let sum_arr = [sum_url.as_str()];
    let mod_arr = [mod_url.as_str()];
    let endpoints = CloudCodeEndpoints {
        load: &load_arr,
        quota_summary: &sum_arr,
        available_models: &mod_arr,
    };

    // 1. Empty paidTier:{} -> falls back to currentTier (g1-plus-tier + Antigravity Starter Quota)
    let r1 = refresh_vault_quotas_with_endpoints(&vault, Some(&acc.id), &endpoints)
        .await
        .expect("refresh plus");
    assert_eq!(r1.results.len(), 1);
    assert!(r1.results[0].ok);
    assert_eq!(
        r1.results[0].subscription_tier.as_deref(),
        Some("Antigravity Starter Quota")
    );
    assert_eq!(
        r1.results[0].subscription_tier_id.as_deref(),
        Some("g1-plus-tier")
    );
    let saved_plus = vault.load_account(&acc.id).expect("reload plus");
    let q_plus = saved_plus.quota.as_ref().expect("quota saved");
    assert_eq!(q_plus.subscription_tier_id.as_deref(), Some("g1-plus-tier"));

    // Verify AccountView DTO forwards subscription_tier_id
    let view = ag_switcher_core::protocol::AccountView::from_account(
        &saved_plus,
        &ag_switcher_core::domain::ActiveClientsStatus::default(),
    );
    assert_eq!(
        view.quota
            .as_ref()
            .and_then(|q| q.subscription_tier_id.as_deref()),
        Some("g1-plus-tier")
    );

    // 2. Subsequent downgrade (paidTier:null, currentTier.id="free-tier") clears stale g1-plus-tier
    step.store(1, Ordering::SeqCst);
    let r2 = refresh_vault_quotas_with_endpoints(&vault, Some(&acc.id), &endpoints)
        .await
        .expect("refresh free");
    assert_eq!(
        r2.results[0].subscription_tier.as_deref(),
        Some("Antigravity Starter Quota")
    );
    assert_eq!(
        r2.results[0].subscription_tier_id.as_deref(),
        Some("free-tier")
    );
    let saved_free = vault.load_account(&acc.id).expect("reload free");
    assert_eq!(
        saved_free
            .quota
            .as_ref()
            .and_then(|q| q.subscription_tier_id.as_deref()),
        Some("free-tier")
    );
}

#[test]
fn failover_tie_break_uses_subscription_tier_id_and_standalone_token_boundaries() {
    let mk = |id: &str, gem_5h: i32, tier: &str, tier_id: Option<&str>| {
        let mut p = build_policy_profile(id, gem_5h, 80, 80, tier);
        if let Some(q) = p.quota.as_mut() {
            q.subscription_tier_id = tier_id.map(str::to_string);
        }
        p
    };

    // Active account depleted at 2%; standbys tied at 80% with identical generic display label.
    // `prod-free-tier`, `nonprofit-tier`, and `prototype-free` MUST NOT match standalone `pro`.
    let active = mk(
        "acc-active",
        2,
        "Antigravity Starter Quota",
        Some("free-tier"),
    );
    let prod_free = mk(
        "acc-prod-free",
        80,
        "Antigravity Starter Quota",
        Some("prod-free-tier"),
    );
    let nonprofit = mk(
        "acc-nonprofit",
        80,
        "Antigravity Starter Quota",
        Some("nonprofit-tier"),
    );
    let prototype_free = mk(
        "acc-prototype",
        80,
        "Antigravity Starter Quota",
        Some("prototype-free"),
    );
    let real_plus = mk(
        "acc-real-plus",
        80,
        "Antigravity Starter Quota",
        Some("g1-plus-tier"),
    );

    let rec_plus = select_failover_candidate(
        &[
            active.clone(),
            prod_free.clone(),
            nonprofit.clone(),
            prototype_free.clone(),
            real_plus.clone(),
        ],
        Some("acc-active"),
        &MonitoredQuotaPool::GeminiPool,
        5,
        10,
    );
    assert!(rec_plus.should_switch);
    assert_eq!(
        rec_plus.candidate_id.as_deref(),
        Some("acc-real-plus"),
        "g1-plus-tier must beat free-tier and non-Pro substring IDs like prod-free-tier"
    );

    // Genuine standalone `g1-pro-tier` outranks `g1-plus-tier`, `workspace-tier` outranks `pro`,
    // and `g1-ultra-tier` outranks all others on identical quota.
    let real_pro = mk(
        "acc-real-pro",
        80,
        "Antigravity Starter Quota",
        Some("g1-pro-tier"),
    );
    let rec_pro = select_failover_candidate(
        &[
            active.clone(),
            prod_free.clone(),
            real_plus.clone(),
            real_pro.clone(),
        ],
        Some("acc-active"),
        &MonitoredQuotaPool::GeminiPool,
        5,
        10,
    );
    assert_eq!(rec_pro.candidate_id.as_deref(), Some("acc-real-pro"));

    let workspace = mk(
        "acc-workspace",
        80,
        "Antigravity Starter Quota",
        Some("google-workspace-tier"),
    );
    let rec_ws = select_failover_candidate(
        &[active.clone(), real_pro.clone(), workspace.clone()],
        Some("acc-active"),
        &MonitoredQuotaPool::GeminiPool,
        5,
        10,
    );
    assert_eq!(rec_ws.candidate_id.as_deref(), Some("acc-workspace"));

    let real_ultra = mk(
        "acc-real-ultra",
        80,
        "Antigravity Starter Quota",
        Some("g1-ultra-tier"),
    );
    let rec_ultra = select_failover_candidate(
        &[active, workspace, real_ultra],
        Some("acc-active"),
        &MonitoredQuotaPool::GeminiPool,
        5,
        10,
    );
    assert_eq!(rec_ultra.candidate_id.as_deref(), Some("acc-real-ultra"));
}

#[tokio::test]
async fn legacy_vault_generic_starter_quota_triggers_one_time_passive_tier_id_backfill() {
    let dir = tempdir().expect("tempdir");
    let vault = Vault::open_at(dir.path().to_path_buf()).expect("open vault");
    let now = chrono::Utc::now().timestamp();

    let seed_legacy = |email: &str, tok: &str, proj: &str, tier: &str| {
        let (mut p, _) = vault
            .upsert_grant(
                Some(email),
                None,
                Some(proj.to_string()),
                GrantTrack::Standard,
                fresh_grant(tok),
                None,
                false,
            )
            .expect("upsert")
            .expect("profile");
        p.tier_checked_at = Some(now - 300);
        p.tier_id_checked = false;
        p.quota = Some(QuotaSnapshot {
            groups: Vec::new(),
            models: Vec::new(),
            subscription_tier: Some(tier.to_string()),
            subscription_tier_id: None,
            last_updated: now - 300,
            is_forbidden: false,
            forbidden_reason: None,
        });
        vault.save_account(&p).expect("save legacy");
        p
    };

    let acc_plus = seed_legacy(
        "legacy.plus@gmail.com",
        "legacy_plus_tok",
        "proj-plus",
        "Antigravity Starter Quota",
    );
    let acc_free_no_id = seed_legacy(
        "legacy.free@gmail.com",
        "legacy_free_tok",
        "proj-free",
        "Free",
    );
    let acc_pro = seed_legacy(
        "legacy.pro@gmail.com",
        "legacy_pro_tok",
        "proj-pro",
        "Google AI Pro",
    );

    assert!(should_probe_code_assist_tier(&acc_plus, true, now));
    assert!(should_probe_code_assist_tier(&acc_free_no_id, true, now));
    assert!(
        !should_probe_code_assist_tier(&acc_pro, true, now),
        "Unambiguous paid display label keeps 24h passive cache"
    );

    let plus_hits = Arc::new(AtomicUsize::new(0));
    let free_hits = Arc::new(AtomicUsize::new(0));
    let pro_hits = Arc::new(AtomicUsize::new(0));
    let plus_hits_srv = Arc::clone(&plus_hits);
    let free_hits_srv = Arc::clone(&free_hits);
    let pro_hits_srv = Arc::clone(&pro_hits);

    let base = spawn_cloudcode_mock(move |req| {
        if req.contains("/loadCodeAssist") {
            if req.contains("legacy_plus_tok") {
                plus_hits_srv.fetch_add(1, Ordering::SeqCst);
                (
                    200,
                    r#"{"cloudaicompanionProject":"proj-plus","paidTier":{},"currentTier":{"id":"g1-plus-tier","name":"Antigravity Starter Quota"}}"#
                        .to_string(),
                )
            } else if req.contains("legacy_free_tok") {
                free_hits_srv.fetch_add(1, Ordering::SeqCst);
                // Upstream without an `id` field must still set `tier_id_checked = true`
                (
                    200,
                    r#"{"cloudaicompanionProject":"proj-free","currentTier":{"name":"Free"}}"#
                        .to_string(),
                )
            } else {
                pro_hits_srv.fetch_add(1, Ordering::SeqCst);
                (
                    200,
                    r#"{"cloudaicompanionProject":"proj-pro","paidTier":{"id":"g1-pro-tier","name":"Google AI Pro"}}"#
                        .to_string(),
                )
            }
        } else if req.contains("/retrieveUserQuotaSummary") {
            (
                200,
                r#"{"groups":[{"displayName":"Gemini Models","buckets":[{"bucketId":"gemini-5h","window":"5h","remainingFraction":0.95}]}]}"#
                    .to_string(),
            )
        } else {
            (200, r#"{"models":{}}"#.to_string())
        }
    })
    .await;

    let load_url = format!("{}/loadCodeAssist", base);
    let sum_url = format!("{}/retrieveUserQuotaSummary", base);
    let mod_url = format!("{}/fetchAvailableModels", base);
    let load_arr = [load_url.as_str()];
    let sum_arr = [sum_url.as_str()];
    let mod_arr = [mod_url.as_str()];
    let endpoints = CloudCodeEndpoints {
        load: &load_arr,
        quota_summary: &sum_arr,
        available_models: &mod_arr,
    };
    let passive_opts = QuotaRefreshOptions {
        passive: true,
        poll_interval_secs: 60,
        active_account_id: Some(acc_plus.id.clone()),
        failover_threshold_pct: 5,
    };

    // Passive poll 1: backfills legacy Plus AND checks id-less Free once; skips unambiguous Pro
    let r1 =
        refresh_vault_quotas_with_endpoints_and_options(&vault, None, &endpoints, &passive_opts)
            .await
            .expect("passive poll 1");
    assert_eq!(plus_hits.load(Ordering::SeqCst), 1);
    assert_eq!(free_hits.load(Ordering::SeqCst), 1);
    assert_eq!(pro_hits.load(Ordering::SeqCst), 0);

    let plus_res = r1
        .results
        .iter()
        .find(|r| r.account_id == acc_plus.id)
        .expect("plus result");
    assert_eq!(
        plus_res.subscription_tier_id.as_deref(),
        Some("g1-plus-tier")
    );

    let reloaded_plus = vault.load_account(&acc_plus.id).expect("reload plus");
    assert!(reloaded_plus.tier_id_checked);
    assert_eq!(
        reloaded_plus
            .quota
            .as_ref()
            .and_then(|q| q.subscription_tier_id.as_deref()),
        Some("g1-plus-tier")
    );
    let reloaded_free = vault.load_account(&acc_free_no_id.id).expect("reload free");
    assert!(reloaded_free.tier_id_checked);
    let free_checked_at = reloaded_free
        .tier_checked_at
        .expect("free tier_checked_at populated");
    let after_poll_now = chrono::Utc::now().timestamp();
    assert!(
        free_checked_at >= now && free_checked_at <= after_poll_now + 1,
        "tier_checked_at ({free_checked_at}) should lie within [{now}, {}]",
        after_poll_now + 1
    );
    assert!(!should_probe_code_assist_tier(
        &reloaded_free,
        true,
        after_poll_now.max(free_checked_at)
    ));

    // Clear cross-window poll lease so Passive poll 2 genuinely evaluates tier caching & standby cadence
    vault.remove_aux_file_locked(".quota-poll-lease.json");

    // Passive poll 2: 24h caching fully restored for all 3 accounts (zero extra loadCodeAssist calls)
    let _r2 =
        refresh_vault_quotas_with_endpoints_and_options(&vault, None, &endpoints, &passive_opts)
            .await
            .expect("passive poll 2");
    assert_eq!(plus_hits.load(Ordering::SeqCst), 1);
    assert_eq!(free_hits.load(Ordering::SeqCst), 1);
    assert_eq!(pro_hits.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn validation_blocked_and_forbidden_403_atomically_replace_or_preserve_tier_pair() {
    let dir = tempdir().expect("tempdir");
    let vault = Vault::open_at(dir.path().to_path_buf()).expect("open vault");

    let seed_acc = |email: &str, tok: &str, tier: &str, tier_id: Option<&str>| {
        let (mut p, _) = vault
            .upsert_grant(
                Some(email),
                None,
                Some("proj-403".to_string()),
                GrantTrack::Standard,
                fresh_grant(tok),
                None,
                false,
            )
            .expect("upsert")
            .expect("profile");
        p.quota = Some(QuotaSnapshot {
            groups: Vec::new(),
            models: Vec::new(),
            subscription_tier: Some(tier.to_string()),
            subscription_tier_id: tier_id.map(str::to_string),
            last_updated: 1_800_000_000,
            is_forbidden: false,
            forbidden_reason: None,
        });
        vault.save_account(&p).expect("save");
        p
    };

    let acc_val = seed_acc("val403@gmail.com", "val403_tok", "Google AI Ultra", None);
    let acc_forb = seed_acc(
        "forb403@gmail.com",
        "forb403_tok",
        "Antigravity Starter Quota",
        Some("g1-plus-tier"),
    );
    let acc_preserve = seed_acc(
        "preserve403@gmail.com",
        "preserve403_tok",
        "Antigravity Starter Quota",
        Some("g1-plus-tier"),
    );

    let base = spawn_cloudcode_mock(|req| {
        if req.contains("/loadCodeAssist") {
            if req.contains("val403_tok") {
                (
                    200,
                    r#"{"cloudaicompanionProject":"proj-403","paidTier":{},"currentTier":{"id":"g1-plus-tier","name":"Antigravity Starter Quota"}}"#
                        .to_string(),
                )
            } else if req.contains("forb403_tok") {
                (
                    200,
                    r#"{"cloudaicompanionProject":"proj-403","paidTier":null,"currentTier":{"id":"free-tier","name":"Antigravity Starter Quota"}}"#
                        .to_string(),
                )
            } else {
                (403, r#"{"error":{"code":403,"message":"denied"}}"#.to_string())
            }
        } else if req.contains("/retrieveUserQuotaSummary") {
            if req.contains("val403_tok") || req.contains("preserve403_tok") {
                (
                    403,
                    r#"{"error":{"code":403,"message":"VALIDATION_REQUIRED","details":[{"@type":"type.googleapis.com/google.rpc.ErrorInfo","reason":"VALIDATION_REQUIRED","metadata":{"validation_url":"https://accounts.google.com/v3/signin/continue?plt=403"}}]}}"#
                        .to_string(),
                )
            } else {
                (
                    403,
                    r#"{"error":{"code":403,"message":"Permission denied"}}"#.to_string(),
                )
            }
        } else {
            (404, "{}".to_string())
        }
    })
    .await;

    let load_url = format!("{}/loadCodeAssist", base);
    let sum_url = format!("{}/retrieveUserQuotaSummary", base);
    let mod_url = format!("{}/fetchAvailableModels", base);
    let load_arr = [load_url.as_str()];
    let sum_arr = [sum_url.as_str()];
    let mod_arr = [mod_url.as_str()];
    let endpoints = CloudCodeEndpoints {
        load: &load_arr,
        quota_summary: &sum_arr,
        available_models: &mod_arr,
    };

    let rep = refresh_vault_quotas_with_endpoints(&vault, None, &endpoints)
        .await
        .expect("refresh 403s");

    // 1. ValidationBlocked with fresh loadCodeAssist: atomically replaces stale Ultra with Plus pair on BOTH IPC and disk
    let r_val = rep
        .results
        .iter()
        .find(|r| r.account_id == acc_val.id)
        .unwrap();
    assert_eq!(
        r_val.subscription_tier.as_deref(),
        Some("Antigravity Starter Quota")
    );
    assert_eq!(r_val.subscription_tier_id.as_deref(), Some("g1-plus-tier"));
    let d_val = vault.load_account(&acc_val.id).unwrap();
    assert_eq!(
        d_val
            .quota
            .as_ref()
            .and_then(|q| q.subscription_tier.as_deref()),
        Some("Antigravity Starter Quota")
    );
    assert_eq!(
        d_val
            .quota
            .as_ref()
            .and_then(|q| q.subscription_tier_id.as_deref()),
        Some("g1-plus-tier")
    );

    // 2. Forbidden with fresh loadCodeAssist downgrade: atomically clears stale g1-plus-tier -> free-tier on BOTH IPC and disk
    let r_forb = rep
        .results
        .iter()
        .find(|r| r.account_id == acc_forb.id)
        .unwrap();
    assert_eq!(
        r_forb.subscription_tier.as_deref(),
        Some("Antigravity Starter Quota")
    );
    assert_eq!(r_forb.subscription_tier_id.as_deref(), Some("free-tier"));
    let d_forb = vault.load_account(&acc_forb.id).unwrap();
    assert_eq!(
        d_forb
            .quota
            .as_ref()
            .and_then(|q| q.subscription_tier.as_deref()),
        Some("Antigravity Starter Quota")
    );
    assert_eq!(
        d_forb
            .quota
            .as_ref()
            .and_then(|q| q.subscription_tier_id.as_deref()),
        Some("free-tier")
    );

    // 3. ValidationBlocked when loadCodeAssist fails (403): preserves cached Plus pair cleanly on BOTH IPC and disk
    let r_pres = rep
        .results
        .iter()
        .find(|r| r.account_id == acc_preserve.id)
        .unwrap();
    assert_eq!(
        r_pres.subscription_tier.as_deref(),
        Some("Antigravity Starter Quota")
    );
    assert_eq!(r_pres.subscription_tier_id.as_deref(), Some("g1-plus-tier"));
    let d_pres = vault.load_account(&acc_preserve.id).unwrap();
    assert_eq!(
        d_pres
            .quota
            .as_ref()
            .and_then(|q| q.subscription_tier.as_deref()),
        Some("Antigravity Starter Quota")
    );
    assert_eq!(
        d_pres
            .quota
            .as_ref()
            .and_then(|q| q.subscription_tier_id.as_deref()),
        Some("g1-plus-tier")
    );
}

#[tokio::test]
async fn legacy_backfill_persists_discovered_tier_id_even_when_summary_hits_429_or_503() {
    let dir = tempdir().expect("tempdir");
    let vault = Vault::open_at(dir.path().to_path_buf()).expect("open vault");
    let now = chrono::Utc::now().timestamp();

    // Account 1: legacy pre-PR-#53 Google AI Plus vault hitting `loadCodeAssist 200` + `summary 429`
    let (mut acc_429, _) = vault
        .upsert_grant(
            Some("backfill.429@gmail.com"),
            None,
            Some("proj-plus-429".to_string()),
            GrantTrack::Standard,
            fresh_grant("bf429_tok"),
            None,
            false,
        )
        .expect("upsert 429")
        .expect("profile 429");
    acc_429.tier_checked_at = Some(now - 300);
    acc_429.tier_id_checked = false;
    acc_429.quota = Some(QuotaSnapshot {
        groups: vec![QuotaGroup {
            display_name: "Gemini Models".to_string(),
            buckets: vec![QuotaBucket {
                bucket_id: "gemini-5h".to_string(),
                window: "5h".to_string(),
                remaining_fraction: 0.90,
                reset_time: None,
                display_name: None,
            }],
        }],
        models: Vec::new(),
        subscription_tier: Some("Antigravity Starter Quota".to_string()),
        subscription_tier_id: None,
        last_updated: now - 300,
        is_forbidden: false,
        forbidden_reason: None,
    });
    vault.save_account(&acc_429).expect("save 429");

    // Account 2: previously Plus account downgraded to `free-tier` hitting `loadCodeAssist 200` + `summary 503` + empty models
    let (mut acc_503, _) = vault
        .upsert_grant(
            Some("downgrade.503@gmail.com"),
            None,
            Some("proj-down-503".to_string()),
            GrantTrack::Standard,
            fresh_grant("dg503_tok"),
            None,
            false,
        )
        .expect("upsert 503")
        .expect("profile 503");
    acc_503.quota = Some(QuotaSnapshot {
        groups: Vec::new(),
        models: Vec::new(),
        subscription_tier: Some("Antigravity Starter Quota".to_string()),
        subscription_tier_id: Some("g1-plus-tier".to_string()),
        last_updated: now - 300,
        is_forbidden: false,
        forbidden_reason: None,
    });
    vault.save_account(&acc_503).expect("save 503");

    let phase = Arc::new(AtomicUsize::new(0));
    let phase_srv = Arc::clone(&phase);
    let load_hits_429 = Arc::new(AtomicUsize::new(0));
    let load_hits_429_srv = Arc::clone(&load_hits_429);

    let base = spawn_cloudcode_mock(move |req| {
        let cur_phase = phase_srv.load(Ordering::SeqCst);
        if req.contains("/loadCodeAssist") {
            if req.contains("bf429_tok") {
                load_hits_429_srv.fetch_add(1, Ordering::SeqCst);
                (
                    200,
                    r#"{"cloudaicompanionProject":"proj-plus-429","paidTier":{},"currentTier":{"id":"g1-plus-tier","name":"Antigravity Starter Quota"}}"#
                        .to_string(),
                )
            } else {
                (
                    200,
                    r#"{"cloudaicompanionProject":"proj-down-503","paidTier":null,"currentTier":{"id":"free-tier","name":"Antigravity Starter Quota"}}"#
                        .to_string(),
                )
            }
        } else if req.contains("/retrieveUserQuotaSummary") {
            if req.contains("bf429_tok") {
                if cur_phase == 0 {
                    (
                        429,
                        r#"{"error":{"code":429,"status":"RESOURCE_EXHAUSTED"}}"#.to_string(),
                    )
                } else {
                    (
                        200,
                        r#"{"groups":[{"displayName":"Gemini Models","buckets":[{"bucketId":"gemini-5h","window":"5h","remainingFraction":0.85}]}]}"#
                            .to_string(),
                    )
                }
            } else {
                (
                    503,
                    r#"{"error":{"code":503,"status":"UNAVAILABLE"}}"#.to_string(),
                )
            }
        } else {
            (200, r#"{"models":{}}"#.to_string())
        }
    })
    .await;

    let load_url = format!("{}/loadCodeAssist", base);
    let sum_url = format!("{}/retrieveUserQuotaSummary", base);
    let mod_url = format!("{}/fetchAvailableModels", base);
    let load_arr = [load_url.as_str()];
    let sum_arr = [sum_url.as_str()];
    let mod_arr = [mod_url.as_str()];
    let endpoints = CloudCodeEndpoints {
        load: &load_arr,
        quota_summary: &sum_arr,
        available_models: &mod_arr,
    };

    // Phase 0 (passive reload on acc_429): loadCodeAssist succeeds (g1-plus-tier), summary hits 429
    let passive_opts = QuotaRefreshOptions {
        passive: true,
        poll_interval_secs: 60,
        active_account_id: Some(acc_429.id.clone()),
        failover_threshold_pct: 5,
    };
    let r_429 = refresh_vault_quotas_with_endpoints_and_options(
        &vault,
        Some(&acc_429.id),
        &endpoints,
        &passive_opts,
    )
    .await
    .expect("passive 429");
    assert_eq!(load_hits_429.load(Ordering::SeqCst), 1);
    assert_eq!(
        r_429.results[0].subscription_tier_id.as_deref(),
        Some("g1-plus-tier")
    );
    let disk_after_429 = vault.load_account(&acc_429.id).expect("reload after 429");
    assert!(disk_after_429.tier_id_checked);
    assert_eq!(
        disk_after_429
            .quota
            .as_ref()
            .and_then(|q| q.subscription_tier_id.as_deref()),
        Some("g1-plus-tier"),
        "Discovered g1-plus-tier must be persisted to disk alongside tier_id_checked=true even on 429"
    );

    // Phase 1 (cooldown cleared, summary recovers to 200): passive poll skips loadCodeAssist (still 1)
    // while retaining persisted g1-plus-tier on disk and in IPC result
    phase.store(1, Ordering::SeqCst);
    vault.remove_aux_file_locked(".quota-backoff.json");
    vault.remove_aux_file_locked(".quota-poll-lease.json");
    let r_rec = refresh_vault_quotas_with_endpoints_and_options(
        &vault,
        Some(&acc_429.id),
        &endpoints,
        &passive_opts,
    )
    .await
    .expect("passive recovery");
    assert!(r_rec.results[0].ok);
    assert_eq!(load_hits_429.load(Ordering::SeqCst), 1);
    assert_eq!(
        r_rec.results[0].subscription_tier_id.as_deref(),
        Some("g1-plus-tier")
    );
    let disk_after_rec = vault.load_account(&acc_429.id).expect("reload recovery");
    assert_eq!(
        disk_after_rec
            .quota
            .as_ref()
            .and_then(|q| q.subscription_tier_id.as_deref()),
        Some("g1-plus-tier")
    );

    // Account 2 (explicit refresh hitting downgrade + 503 empty models): stale g1-plus-tier cleared on disk & IPC
    let r_503 = refresh_vault_quotas_with_endpoints(&vault, Some(&acc_503.id), &endpoints)
        .await
        .expect("refresh 503");
    assert!(!r_503.results[0].ok);
    assert_eq!(
        r_503.results[0].subscription_tier_id.as_deref(),
        Some("free-tier")
    );
    let disk_503 = vault.load_account(&acc_503.id).expect("reload 503");
    assert_eq!(
        disk_503
            .quota
            .as_ref()
            .and_then(|q| q.subscription_tier_id.as_deref()),
        Some("free-tier"),
        "Downgraded tier_id from loadCodeAssist must persist on disk even when summary returns 503"
    );
}

#[tokio::test]
async fn telemetry_load_code_assist_detects_ineligible_tiers_and_403_validation_without_false_positives(
) {
    let dir = tempdir().expect("tempdir");
    let vault = Vault::open_at(dir.path().to_path_buf()).expect("open vault");

    // 1. Newly added paid Pro account blocked in `loadCodeAssist` HTTP 200 `ineligibleTiers`
    //    even while `retrieveUserQuotaSummary` returns 200 default 100% consumer buckets
    let (acc_ineligible, _) = vault
        .upsert_grant(
            Some("new.pro.verify@gmail.com"),
            None,
            None,
            GrantTrack::Standard,
            fresh_grant("ineligible_pro_tok"),
            None,
            false,
        )
        .expect("upsert 1")
        .expect("profile 1");

    // 2. Account blocked in `loadCodeAssist` HTTP 403 VALIDATION_REQUIRED without URL while
    //    `retrieveUserQuotaSummary` returns 200 default buckets -> block must still win
    let (acc_load_403, _) = vault
        .upsert_grant(
            Some("load403.verify@gmail.com"),
            None,
            None,
            GrantTrack::Standard,
            fresh_grant("load403_val_tok"),
            None,
            false,
        )
        .expect("upsert 2")
        .expect("profile 2");

    // 3. Active paid Pro subscriber that HAS a valid `currentTier` alongside a secondary
    //    `ineligibleTiers` entry -> must NEVER trigger a false-positive validation block
    let (acc_active_paid, _) = vault
        .upsert_grant(
            Some("active.pro.ok@gmail.com"),
            None,
            None,
            GrantTrack::Standard,
            fresh_grant("active_paid_tok"),
            None,
            false,
        )
        .expect("upsert 3")
        .expect("profile 3");

    // 4. Summary returns 503 Unavailable -> `fetchAvailableModels` returns 403 VALIDATION_REQUIRED
    let (acc_models_403, _) = vault
        .upsert_grant(
            Some("models403.verify@gmail.com"),
            None,
            Some("aicode-consumers".to_string()),
            GrantTrack::Standard,
            fresh_grant("models403_val_tok"),
            None,
            false,
        )
        .expect("upsert 4")
        .expect("profile 4");

    let encoded_validation_url = "https://accounts.google.com/signin/continue?sarp=1&scc=1&continue=https%3A%2F%2Fdevelopers.google.com%2Fgemini-code-assist%2Fauth%2Fauth_success_gemini&plt=AKgnsbt%2B1%2F2%3D";
    let models_validation_url =
        "https://accounts.google.com/signin/continue?sarp=1&plt=MODELS_FALLBACK_PLT";
    let ineligible_summary_hits = Arc::new(AtomicUsize::new(0));
    let ineligible_summary_hits_srv = Arc::clone(&ineligible_summary_hits);

    let base = spawn_cloudcode_mock(move |req| {
        if req.contains("/loadCodeAssist") {
            if req.contains("ineligible_pro_tok") {
                return (
                    200,
                    format!(
                        r#"{{
                          "paidTier": {{ "id": "g1-pro-tier", "name": "Google AI Pro" }},
                          "currentTier": null,
                          "ineligibleTiers": [
                            {{
                              "tierId": "free-tier",
                              "reasonCode": "VALIDATION_REQUIRED",
                              "reasonMessage": "Verify your account to continue.",
                              "validationUrl": "{}"
                            }}
                          ]
                        }}"#,
                        encoded_validation_url
                    ),
                );
            }
            if req.contains("load403_val_tok") {
                return (
                    403,
                    r#"{"error":{"code":403,"message":"VALIDATION_REQUIRED: Verify your account"}}"#
                        .to_string(),
                );
            }
            if req.contains("active_paid_tok") {
                return (
                    200,
                    format!(
                        r#"{{
                          "cloudaicompanionProject": "aicode-consumers",
                          "paidTier": {{ "id": "g1-pro-tier", "name": "Google AI Pro" }},
                          "currentTier": {{ "id": "free-tier", "name": "Free" }},
                          "ineligibleTiers": [
                            {{
                              "tierId": "enterprise-tier",
                              "reasonCode": "VALIDATION_REQUIRED",
                              "reasonMessage": "Enterprise requires workspace",
                              "validationUrl": "{}"
                            }}
                          ]
                        }}"#,
                        encoded_validation_url
                    ),
                );
            }
            return (
                200,
                r#"{"cloudaicompanionProject":"aicode-consumers","currentTier":{"id":"free-tier","name":"Free"}}"#
                    .to_string(),
            );
        }

        if req.contains("/retrieveUserQuotaSummary") {
            if req.contains("ineligible_pro_tok") {
                ineligible_summary_hits_srv.fetch_add(1, Ordering::SeqCst);
            }
            if req.contains("models403_val_tok") {
                return (503, r#"{"error":"temporary outage"}"#.to_string());
            }
            return (
                200,
                r#"{"groups":[{"displayName":"Gemini Models","buckets":[{"bucketId":"gemini-5h","window":"5h","remainingFraction":1.0}]}]}"#
                    .to_string(),
            );
        }

        if req.contains("/fetchAvailableModels") && req.contains("models403_val_tok") {
            return (
                403,
                format!(
                    r#"{{"error":{{"code":403,"message":"Verify your account","details":[{{"reason":"VALIDATION_REQUIRED","metadata":{{"validation_url":"{}"}}}}]}}}}"#,
                    models_validation_url
                ),
            );
        }

        (404, "{}".to_string())
    })
    .await;

    let load_url = format!("{}/loadCodeAssist", base);
    let sum_url = format!("{}/retrieveUserQuotaSummary", base);
    let mod_url = format!("{}/fetchAvailableModels", base);
    let load_arr = [load_url.as_str()];
    let sum_arr = [sum_url.as_str()];
    let mod_arr = [mod_url.as_str()];
    let endpoints = CloudCodeEndpoints {
        load: &load_arr,
        quota_summary: &sum_arr,
        available_models: &mod_arr,
    };

    let rep = refresh_vault_quotas_with_endpoints(&vault, None, &endpoints)
        .await
        .expect("batch refresh");

    // Case 1: `ineligibleTiers` VALIDATION_REQUIRED blocks account, preserves Pro tier & percent-encoded URL, and skips summary
    let r1 = rep
        .results
        .iter()
        .find(|r| r.account_id == acc_ineligible.id)
        .unwrap();
    assert!(!r1.ok);
    assert_eq!(r1.validation_url.as_deref(), Some(encoded_validation_url));
    assert_eq!(r1.subscription_tier.as_deref(), Some("Google AI Pro"));
    assert_eq!(r1.subscription_tier_id.as_deref(), Some("g1-pro-tier"));
    assert_eq!(
        ineligible_summary_hits.load(Ordering::SeqCst),
        0,
        "Actionable validationUrl from loadCodeAssist must short-circuit without firing redundant summary query"
    );
    let d1 = vault.load_account(&acc_ineligible.id).unwrap();
    assert!(d1.validation_blocked);
    assert_eq!(
        d1.tier_checked_at, None,
        "Blocked loadCodeAssist must not cache tier for 24h"
    );
    assert_eq!(d1.validation_url.as_deref(), Some(encoded_validation_url));

    // Case 2: `loadCodeAssist` 403 VALIDATION_REQUIRED without URL still overrides 200 default quota buckets
    let r2 = rep
        .results
        .iter()
        .find(|r| r.account_id == acc_load_403.id)
        .unwrap();
    assert!(!r2.ok);
    let d2 = vault.load_account(&acc_load_403.id).unwrap();
    assert!(d2.validation_blocked);
    assert!(d2.quota.as_ref().is_some_and(|q| q.is_forbidden));

    // Case 3: Valid `currentTier` ignores unrelated `ineligibleTiers` entries
    let r3 = rep
        .results
        .iter()
        .find(|r| r.account_id == acc_active_paid.id)
        .unwrap();
    assert!(r3.ok);
    assert_eq!(r3.gemini_pct, Some(100));
    assert_eq!(r3.subscription_tier_id.as_deref(), Some("g1-pro-tier"));
    let d3 = vault.load_account(&acc_active_paid.id).unwrap();
    assert!(!d3.validation_blocked);

    // Case 4: `fetchAvailableModels` 403 VALIDATION_REQUIRED propagates block + validation_url
    let r4 = rep
        .results
        .iter()
        .find(|r| r.account_id == acc_models_403.id)
        .unwrap();
    assert!(!r4.ok);
    assert_eq!(r4.validation_url.as_deref(), Some(models_validation_url));
    let d4 = vault.load_account(&acc_models_403.id).unwrap();
    assert!(d4.validation_blocked);
    assert_eq!(d4.validation_url.as_deref(), Some(models_validation_url));
}

#[tokio::test]
async fn telemetry_multi_endpoint_fallback_skips_generic_403_sandbox_and_reaches_prod_cloudcode() {
    use ag_switcher_core::spec::CLOUDCODE_LOAD_ENDPOINTS;

    // 1. Spec ordering invariant: public `cloudcode-pa.googleapis.com` precedes internal `.sandbox.googleapis.com`
    for endpoints in [
        &CLOUDCODE_LOAD_ENDPOINTS[..],
        &CLOUDCODE_QUOTA_SUMMARY_ENDPOINTS[..],
        &CLOUDCODE_MODELS_ENDPOINTS[..],
    ] {
        let prod_idx = endpoints
            .iter()
            .position(|u| u.starts_with("https://cloudcode-pa.googleapis.com/"))
            .expect("prod endpoint");
        let sandbox_idx = endpoints
            .iter()
            .position(|u| u.starts_with("https://daily-cloudcode-pa.sandbox.googleapis.com/"))
            .expect("sandbox endpoint");
        assert!(
            prod_idx < sandbox_idx,
            "Production cloudcode-pa must precede Googler-only .sandbox endpoint: {:?}",
            endpoints
        );
    }

    let dir = tempdir().expect("tempdir");
    let vault = Vault::open_at(dir.path().to_path_buf()).expect("open vault");
    let (acc_ok, _) = vault
        .upsert_grant(
            Some("multi.ep.ok@gmail.com"),
            None,
            Some("aicode-consumers".to_string()),
            GrantTrack::Standard,
            fresh_grant("multi_ok_tok"),
            None,
            false,
        )
        .unwrap()
        .unwrap();
    let (acc_val, _) = vault
        .upsert_grant(
            Some("multi.ep.val@gmail.com"),
            None,
            Some("aicode-consumers".to_string()),
            GrantTrack::Standard,
            fresh_grant("multi_val_tok"),
            None,
            false,
        )
        .unwrap()
        .unwrap();
    let (acc_forb, _) = vault
        .upsert_grant(
            Some("multi.ep.forb@gmail.com"),
            None,
            Some("aicode-consumers".to_string()),
            GrantTrack::Standard,
            fresh_grant("multi_forb_tok"),
            None,
            false,
        )
        .unwrap()
        .unwrap();

    // Endpoint 1 (`daily`): transient 503
    let ep1 = spawn_cloudcode_mock(|_| (503, r#"{"error":"daily 503"}"#.to_string())).await;
    // Endpoint 2 (`.sandbox`): generic 403 for external accounts, EXCEPT explicit VALIDATION_REQUIRED for `multi_val_tok`
    let ep2 = spawn_cloudcode_mock(|req| {
        if req.contains("multi_val_tok") {
            (
                403,
                r#"{"error":{"message":"VALIDATION_REQUIRED","details":[{"reason":"VALIDATION_REQUIRED","metadata":{"validation_url":"https://accounts.google.com/signin/continue?plt=EP2"}}]}}"#
                    .to_string(),
            )
        } else {
            (
                403,
                r#"{"error":{"code":403,"message":"Caller does not have permission on sandbox"}}"#
                    .to_string(),
            )
        }
    })
    .await;
    // Endpoint 3 (`prod`): healthy 200 for `multi_ok_tok`, 503 for `multi_forb_tok`
    let ep3_val_hits = Arc::new(AtomicUsize::new(0));
    let ep3_val_hits_srv = Arc::clone(&ep3_val_hits);
    let ep3 = spawn_cloudcode_mock(move |req| {
        if req.contains("multi_val_tok") {
            ep3_val_hits_srv.fetch_add(1, Ordering::SeqCst);
        }
        if req.contains("multi_forb_tok") {
            return (503, r#"{"error":"prod unavailable"}"#.to_string());
        }
        (
            200,
            r#"{"groups":[{"displayName":"Gemini Models","buckets":[{"bucketId":"gemini-5h","window":"5h","remainingFraction":0.93}]}]}"#
                .to_string(),
        )
    })
    .await;

    let load_urls = [
        format!("{}/loadCodeAssist", ep1),
        format!("{}/loadCodeAssist", ep2),
        format!("{}/loadCodeAssist", ep3),
    ];
    let sum_urls = [
        format!("{}/retrieveUserQuotaSummary", ep1),
        format!("{}/retrieveUserQuotaSummary", ep2),
        format!("{}/retrieveUserQuotaSummary", ep3),
    ];
    let mod_urls = [format!("{}/fetchAvailableModels", ep1)];
    let load_refs = [
        load_urls[0].as_str(),
        load_urls[1].as_str(),
        load_urls[2].as_str(),
    ];
    let sum_refs = [
        sum_urls[0].as_str(),
        sum_urls[1].as_str(),
        sum_urls[2].as_str(),
    ];
    let mod_refs = [mod_urls[0].as_str()];
    let endpoints = CloudCodeEndpoints {
        load: &load_refs,
        quota_summary: &sum_refs,
        available_models: &mod_refs,
    };

    let rep = refresh_vault_quotas_with_endpoints(&vault, None, &endpoints)
        .await
        .expect("multi-endpoint refresh");

    // 1. `multi_ok_tok` survives ep1 (503) + ep2 (generic 403) and succeeds on ep3 (200)
    let r_ok = rep
        .results
        .iter()
        .find(|r| r.account_id == acc_ok.id)
        .unwrap();
    assert!(
        r_ok.ok,
        "Generic 403 on intermediate endpoint must not block fallback to healthy endpoint"
    );
    assert_eq!(r_ok.gemini_pct, Some(93));

    // 2. `multi_val_tok` short-circuits immediately on ep2's definitive `VALIDATION_REQUIRED` (zero ep3 calls)
    let r_val = rep
        .results
        .iter()
        .find(|r| r.account_id == acc_val.id)
        .unwrap();
    assert!(!r_val.ok);
    assert_eq!(
        r_val.validation_url.as_deref(),
        Some("https://accounts.google.com/signin/continue?plt=EP2")
    );
    assert_eq!(ep3_val_hits.load(Ordering::SeqCst), 0);

    // 3. `multi_forb_tok` fails across all public endpoints -> preserves generic 403 Forbidden outcome
    let r_forb = rep
        .results
        .iter()
        .find(|r| r.account_id == acc_forb.id)
        .unwrap();
    assert!(!r_forb.ok);
    let d_forb = vault.load_account(&acc_forb.id).unwrap();
    assert!(d_forb.quota.as_ref().is_some_and(|q| q.is_forbidden));
    assert!(!d_forb.validation_blocked && !d_forb.banned);

    // 4. Production ordering `[daily=503, prod=503, internal_sandbox=generic 403]`:
    //    Googler-only `.sandbox` generic 403 must NOT poison `Unavailable -> fetchAvailableModels` fallback
    //    or falsely persist `quota.is_forbidden = true` on external accounts during a public 503 outage,
    //    whereas a genuine public `prod` generic 403 MUST still persist `is_forbidden = true`.
    let (acc_models_rescue, _) = vault
        .upsert_grant(
            Some("sandbox.models.rescue@gmail.com"),
            None,
            Some("aicode-consumers".to_string()),
            GrantTrack::Standard,
            fresh_grant("sandbox_rescue_tok"),
            None,
            false,
        )
        .unwrap()
        .unwrap();
    let (acc_full_outage, _) = vault
        .upsert_grant(
            Some("sandbox.full.outage@gmail.com"),
            None,
            Some("aicode-consumers".to_string()),
            GrantTrack::Standard,
            fresh_grant("sandbox_outage_tok"),
            None,
            false,
        )
        .unwrap()
        .unwrap();
    let (acc_public_403, _) = vault
        .upsert_grant(
            Some("public.prod.403@gmail.com"),
            None,
            Some("aicode-consumers".to_string()),
            GrantTrack::Standard,
            fresh_grant("public_prod_403_tok"),
            None,
            false,
        )
        .unwrap()
        .unwrap();

    let daily_outage =
        spawn_cloudcode_mock(|_| (503, r#"{"error":"daily 503"}"#.to_string())).await;
    let prod_mixed = spawn_cloudcode_mock(|req| {
        if req.contains("/retrieveUserQuotaSummary") {
            if req.contains("public_prod_403_tok") {
                return (
                    403,
                    r#"{"error":{"code":403,"message":"Public cloudcode-pa IAM permission denied"}}"#
                        .to_string(),
                );
            }
            return (503, r#"{"error":"prod summary 503"}"#.to_string());
        }
        if req.contains("/fetchAvailableModels") && req.contains("sandbox_rescue_tok") {
            return (
                200,
                r#"{"models":{"gemini-2.5-pro":{"displayName":"Gemini 2.5 Pro","quotaInfo":{"remainingFraction":0.88}}}}"#
                    .to_string(),
            );
        }
        (503, r#"{"error":"models 503"}"#.to_string())
    })
    .await;
    let internal_sandbox = spawn_cloudcode_mock(|_| {
        (
            403,
            r#"{"error":{"code":403,"message":"Caller does not have permission on internal sandbox"}}"#
                .to_string(),
        )
    })
    .await;

    let prod_order_load = [
        format!("{}/loadCodeAssist", daily_outage),
        format!("{}/loadCodeAssist", prod_mixed),
        format!("{}/__internal_sandbox__/loadCodeAssist", internal_sandbox),
    ];
    let prod_order_sum = [
        format!("{}/retrieveUserQuotaSummary", daily_outage),
        format!("{}/retrieveUserQuotaSummary", prod_mixed),
        format!(
            "{}/__internal_sandbox__/retrieveUserQuotaSummary",
            internal_sandbox
        ),
    ];
    let prod_order_mod = [
        format!("{}/fetchAvailableModels", daily_outage),
        format!("{}/fetchAvailableModels", prod_mixed),
        format!(
            "{}/__internal_sandbox__/fetchAvailableModels",
            internal_sandbox
        ),
    ];
    let po_load_refs = [
        prod_order_load[0].as_str(),
        prod_order_load[1].as_str(),
        prod_order_load[2].as_str(),
    ];
    let po_sum_refs = [
        prod_order_sum[0].as_str(),
        prod_order_sum[1].as_str(),
        prod_order_sum[2].as_str(),
    ];
    let po_mod_refs = [
        prod_order_mod[0].as_str(),
        prod_order_mod[1].as_str(),
        prod_order_mod[2].as_str(),
    ];
    let prod_order_endpoints = CloudCodeEndpoints {
        load: &po_load_refs,
        quota_summary: &po_sum_refs,
        available_models: &po_mod_refs,
    };

    let r_rescue = refresh_vault_quotas_with_endpoints(
        &vault,
        Some(&acc_models_rescue.id),
        &prod_order_endpoints,
    )
    .await
    .unwrap();
    assert!(
        r_rescue.results[0].ok,
        "Internal .sandbox generic 403 must fall through to Unavailable -> fetchAvailableModels rescue"
    );
    assert_eq!(r_rescue.results[0].gemini_pct, Some(88));
    let d_rescue = vault.load_account(&acc_models_rescue.id).unwrap();
    assert!(d_rescue.quota.as_ref().is_some_and(|q| !q.is_forbidden));

    let r_outage = refresh_vault_quotas_with_endpoints(
        &vault,
        Some(&acc_full_outage.id),
        &prod_order_endpoints,
    )
    .await
    .unwrap();
    assert!(!r_outage.results[0].ok);
    let d_outage = vault.load_account(&acc_full_outage.id).unwrap();
    assert!(
        d_outage.quota.as_ref().map_or(true, |q| !q.is_forbidden),
        "Public 503 outage + internal .sandbox 403 must never mark healthy account as is_forbidden"
    );

    let r_pub403 = refresh_vault_quotas_with_endpoints(
        &vault,
        Some(&acc_public_403.id),
        &prod_order_endpoints,
    )
    .await
    .unwrap();
    assert!(!r_pub403.results[0].ok);
    let d_pub403 = vault.load_account(&acc_public_403.id).unwrap();
    assert!(
        d_pub403.quota.as_ref().is_some_and(|q| q.is_forbidden),
        "Genuine generic 403 on public cloudcode-pa must still persist is_forbidden = true"
    );
}

#[tokio::test]
async fn telemetry_active_account_with_warm_tier_cache_preserves_load_code_assist_block_on_passive_poll(
) {
    use std::sync::atomic::AtomicBool;

    let dir = tempdir().expect("tempdir");
    let vault = Vault::open_at(dir.path().to_path_buf()).expect("open vault");
    let (acc, _) = vault
        .upsert_grant(
            Some("active.warm.tier@gmail.com"),
            None,
            Some("aicode-consumers".to_string()),
            GrantTrack::Standard,
            fresh_grant("warm_tier_active_tok"),
            None,
            false,
        )
        .unwrap()
        .unwrap();

    let is_blocked = Arc::new(AtomicBool::new(false));
    let is_blocked_srv = Arc::clone(&is_blocked);
    let expected_url =
        "https://accounts.google.com/signin/continue?sarp=1&plt=WARM_TIER_PASSIVE_PLT";

    let base = spawn_cloudcode_mock(move |req| {
        if req.contains("/loadCodeAssist") {
            if is_blocked_srv.load(Ordering::SeqCst) {
                return (
                    200,
                    format!(
                        r#"{{
                          "paidTier": {{ "id": "g1-pro-tier", "name": "Google AI Pro" }},
                          "currentTier": null,
                          "ineligibleTiers": [
                            {{
                              "tierId": "free-tier",
                              "reasonCode": "VALIDATION_REQUIRED",
                              "reasonMessage": "Verify your account to continue.",
                              "validationUrl": "{}"
                            }}
                          ]
                        }}"#,
                        expected_url
                    ),
                );
            }
            return (
                200,
                r#"{
                  "cloudaicompanionProject": "aicode-consumers",
                  "paidTier": { "id": "g1-pro-tier", "name": "Google AI Pro" },
                  "currentTier": { "id": "free-tier", "name": "Free" }
                }"#
                .to_string(),
            );
        }
        if req.contains("/retrieveUserQuotaSummary") {
            // Even while blocked on `loadCodeAssist`, `retrieveUserQuotaSummary` returns 200 default consumer buckets!
            return (
                200,
                r#"{"groups":[{"displayName":"Gemini Models","buckets":[{"bucketId":"gemini-5h","window":"5h","remainingFraction":1.0}]}]}"#
                    .to_string(),
            );
        }
        (404, "{}".to_string())
    })
    .await;

    let load_url = format!("{}/loadCodeAssist", base);
    let sum_url = format!("{}/retrieveUserQuotaSummary", base);
    let mod_url = format!("{}/fetchAvailableModels", base);
    let load_arr = [load_url.as_str()];
    let sum_arr = [sum_url.as_str()];
    let mod_arr = [mod_url.as_str()];
    let endpoints = CloudCodeEndpoints {
        load: &load_arr,
        quota_summary: &sum_arr,
        available_models: &mod_arr,
    };

    // 1. Healthy refresh warms the 24h `tier_checked_at` cache
    let rep_healthy = refresh_vault_quotas_with_endpoints(&vault, Some(&acc.id), &endpoints)
        .await
        .unwrap();
    assert!(rep_healthy.results[0].ok);
    let d_healthy = vault.load_account(&acc.id).unwrap();
    assert!(d_healthy.tier_checked_at.is_some());
    assert!(!should_probe_code_assist_tier(
        &d_healthy,
        true,
        chrono::Utc::now().timestamp()
    ));

    // 2. Account becomes VALIDATION_REQUIRED on `loadCodeAssist` -> manual refresh records block AND clears `tier_checked_at`
    is_blocked.store(true, Ordering::SeqCst);
    let rep_blocked = refresh_vault_quotas_with_endpoints(&vault, Some(&acc.id), &endpoints)
        .await
        .unwrap();
    assert!(!rep_blocked.results[0].ok);
    let d_blocked = vault.load_account(&acc.id).unwrap();
    assert!(d_blocked.validation_blocked);
    assert_eq!(d_blocked.validation_url.as_deref(), Some(expected_url));
    assert_eq!(
        d_blocked.tier_checked_at, None,
        "Validation block must invalidate cached tier_checked_at"
    );
    assert!(should_probe_code_assist_tier(
        &d_blocked,
        true,
        chrono::Utc::now().timestamp()
    ));

    // 3. Subsequent `quota --passive` poll for the active account MUST NOT wipe `validation_blocked` via 200 default quota buckets
    let passive_opts = QuotaRefreshOptions {
        passive: true,
        poll_interval_secs: 60,
        active_account_id: Some(acc.id.clone()),
        failover_threshold_pct: 20,
    };
    let rep_passive =
        refresh_vault_quotas_with_endpoints_and_options(&vault, None, &endpoints, &passive_opts)
            .await
            .unwrap();
    assert!(!rep_passive.skipped_by_lease);
    let r_passive = rep_passive
        .results
        .iter()
        .find(|r| r.account_id == acc.id)
        .unwrap();
    assert!(
        !r_passive.ok,
        "Passive poll must re-probe loadCodeAssist on blocked active account instead of trusting 200 default quota summary"
    );
    let d_after_passive = vault.load_account(&acc.id).unwrap();
    assert!(d_after_passive.validation_blocked);
    assert_eq!(
        d_after_passive.validation_url.as_deref(),
        Some(expected_url)
    );

    // 4. Once user completes verification upstream, the next passive poll auto-heals and re-caches tier
    is_blocked.store(false, Ordering::SeqCst);
    let _ = std::fs::remove_file(dir.path().join(".quota-poll-lease.json"));
    let rep_healed =
        refresh_vault_quotas_with_endpoints_and_options(&vault, None, &endpoints, &passive_opts)
            .await
            .unwrap();
    let r_healed = rep_healed
        .results
        .iter()
        .find(|r| r.account_id == acc.id)
        .unwrap();
    assert!(r_healed.ok);
    let d_healed = vault.load_account(&acc.id).unwrap();
    assert!(!d_healed.validation_blocked);
    assert_eq!(d_healed.validation_url, None);
    assert!(d_healed.tier_checked_at.is_some());
}
