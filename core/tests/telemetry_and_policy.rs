//! Deep Unit & Loopback Fault-Injection Tests for `telemetry` (CloudCode Quota) and `policy` (Failover).

use ag_switcher_core::domain::{
    sanitize_google_action_url, AccountProfile, ActiveClientsStatus, GrantTrack, ModelQuotaEntry,
    OAuthGrant, QuotaBucket, QuotaGroup, QuotaSnapshot,
};
use ag_switcher_core::policy::{
    select_failover_candidate, select_failover_candidate_with_live_pct, MonitoredQuotaPool,
};
use ag_switcher_core::protocol::AccountView;
use ag_switcher_core::telemetry::{
    extract_google_action_url, refresh_vault_quotas, refresh_vault_quotas_with_endpoints,
    CloudCodeEndpoints,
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
