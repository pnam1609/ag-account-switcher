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
    extract_google_action_url, refresh_vault_quotas_with_endpoints, CloudCodeEndpoints,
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
