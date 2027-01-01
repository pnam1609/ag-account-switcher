//! Sandboxed Loopback Integration Tests for `capture_local_sessions()` & Passive `ExplicitlyCleared` Isolation.

use ag_switcher_core::domain::{AccountProfile, GrantTrack, OAuthGrant, TelemetryIds};
use ag_switcher_core::targets::keyring_store::{
    read_standard_slot, read_unified_slot, write_gemini_fallback_files, write_standard_slot,
    write_unified_slot, GeminiFileScope,
};
use ag_switcher_core::targets::{capture_local_sessions, detect_clients_status_with_profiles};
use ag_switcher_core::vault::Vault;
use std::collections::{BTreeMap, HashSet};
use std::ffi::OsString;
use std::fs;
use std::path::Path;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};
use tempfile::tempdir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

static SANDBOX_ENV_MUTEX: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

struct SandboxEnvGuard {
    saved: Vec<(&'static str, Option<OsString>)>,
}

impl SandboxEnvGuard {
    fn enter(sandbox_root: &Path, google_base_url: &str) -> Self {
        let keys = [
            "AG_SWITCHER_SANDBOX_ROOT",
            "AG_SWITCHER_GEMINI_DIR",
            "AG_SWITCHER_TEST_GOOGLE_BASE_URL",
            "AG_SWITCHER_SANDBOX_USE_REAL_KEYRING",
        ];
        let saved = keys
            .iter()
            .map(|&key| (key, std::env::var_os(key)))
            .collect();

        std::env::set_var("AG_SWITCHER_SANDBOX_ROOT", sandbox_root);
        std::env::remove_var("AG_SWITCHER_GEMINI_DIR");
        std::env::set_var("AG_SWITCHER_TEST_GOOGLE_BASE_URL", google_base_url);
        std::env::remove_var("AG_SWITCHER_SANDBOX_USE_REAL_KEYRING");

        Self { saved }
    }
}

impl Drop for SandboxEnvGuard {
    fn drop(&mut self) {
        for (key, prev) in self.saved.drain(..) {
            if let Some(val) = prev {
                std::env::set_var(key, val);
            } else {
                std::env::remove_var(key);
            }
        }
    }
}

fn build_profile(
    id: &str,
    email: &str,
    track: GrantTrack,
    project: Option<&str>,
) -> AccountProfile {
    let mut grants = BTreeMap::new();
    grants.insert(
        track,
        OAuthGrant {
            access_token: format!("ya29.access_{}_{}", track.as_label(), id),
            refresh_token: format!("1//refresh_{}_{}", track.as_label(), id),
            expires_in: 3600,
            expires_at: 1_900_000_000,
            token_type: "Bearer".to_string(),
            id_token: None,
        },
    );
    AccountProfile {
        id: id.to_string(),
        email: email.to_string(),
        display_name: Some("Nguyễn Văn A — QA".to_string()),
        project_id: project.map(str::to_string),
        preferred_track: track,
        grants,
        telemetry: Some(TelemetryIds::generate_random()),
        quota: None,
        disabled: false,
        banned: false,
        validation_blocked: false,
        validation_url: None,
        appeal_url: None,
        created_at: 1_800_000_000,
        last_used: 1_800_000_000,
    }
}

async fn read_http_request(sock: &mut tokio::net::TcpStream) -> String {
    let mut buf = Vec::with_capacity(2048);
    let mut chunk = [0u8; 2048];
    let mut header_end: Option<usize> = None;
    let mut content_len: usize = 0;

    loop {
        let n = sock.read(&mut chunk).await.unwrap_or(0);
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);

        if header_end.is_none() {
            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                let end = pos + 4;
                header_end = Some(end);
                let headers = String::from_utf8_lossy(&buf[..pos]);
                for line in headers.lines() {
                    if let Some((name, val)) = line.split_once(':') {
                        if name.trim().eq_ignore_ascii_case("content-length") {
                            content_len = val.trim().parse().unwrap_or(0);
                        }
                    }
                }
            }
        }

        if let Some(end) = header_end {
            if buf.len() >= end + content_len {
                break;
            }
        }
    }

    String::from_utf8_lossy(&buf).into_owned()
}

async fn spawn_capture_oauth_mock(
    alpha_hits: Arc<AtomicUsize>,
    gamma_hits: Arc<AtomicUsize>,
    beta_hits: Arc<AtomicUsize>,
    delta_hits: Arc<AtomicUsize>,
) -> String {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind loopback oauth mock");
    let addr = listener.local_addr().expect("mock local addr");

    tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            let alpha_hits = Arc::clone(&alpha_hits);
            let gamma_hits = Arc::clone(&gamma_hits);
            let beta_hits = Arc::clone(&beta_hits);
            let delta_hits = Arc::clone(&delta_hits);
            tokio::spawn(async move {
                let req = read_http_request(&mut sock).await;
                let first_line = req.lines().next().unwrap_or_default();
                let (status, body) = if first_line.starts_with("POST /token ") {
                    if req.contains("acc-alpha-capture") {
                        alpha_hits.fetch_add(1, Ordering::SeqCst);
                        (
                            200,
                            r#"{"access_token":"ya29.mock_alpha","expires_in":3600,"token_type":"Bearer"}"#
                                .to_string(),
                        )
                    } else if req.contains("ext-gamma-capture") {
                        gamma_hits.fetch_add(1, Ordering::SeqCst);
                        (
                            200,
                            r#"{"access_token":"ya29.mock_gamma","expires_in":3600,"token_type":"Bearer"}"#
                                .to_string(),
                        )
                    } else if req.contains("acc-beta-capture") {
                        beta_hits.fetch_add(1, Ordering::SeqCst);
                        (
                            200,
                            r#"{"access_token":"ya29.mock_beta","expires_in":3600,"token_type":"Bearer"}"#
                                .to_string(),
                        )
                    } else if req.contains("ext-delta-capture") {
                        delta_hits.fetch_add(1, Ordering::SeqCst);
                        (
                            200,
                            r#"{"access_token":"ya29.mock_delta","expires_in":3600,"token_type":"Bearer"}"#
                                .to_string(),
                        )
                    } else {
                        (400, r#"{"error":"invalid_grant"}"#.to_string())
                    }
                } else if first_line.starts_with("GET /oauth2/v2/userinfo ") {
                    if req.contains("ya29.mock_alpha") {
                        (
                            200,
                            r#"{"email":"alpha@example.com","name":"Alpha User"}"#.to_string(),
                        )
                    } else if req.contains("ya29.mock_gamma") {
                        (
                            200,
                            r#"{"email":"gamma@example.com","name":"Gamma External"}"#.to_string(),
                        )
                    } else if req.contains("ya29.mock_beta") {
                        (
                            200,
                            r#"{"email":"beta@example.com","name":"Beta Standard"}"#.to_string(),
                        )
                    } else if req.contains("ya29.mock_delta") {
                        (
                            200,
                            r#"{"email":"delta@example.com","name":"Delta Unified"}"#.to_string(),
                        )
                    } else {
                        (401, r#"{"error":"unauthorized"}"#.to_string())
                    }
                } else if first_line.starts_with("POST /v1internal:loadCodeAssist ") {
                    (
                        200,
                        r#"{"cloudaicompanionProject":"proj-capture-test"}"#.to_string(),
                    )
                } else {
                    (404, "{}".to_string())
                };

                let reason = match status {
                    200 => "OK",
                    400 => "Bad Request",
                    401 => "Unauthorized",
                    _ => "Not Found",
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
async fn capture_discovers_external_gemini_file_despite_explicitly_cleared_keyring_while_passive_status_stays_strict(
) {
    let tmp = tempdir().expect("tempdir");
    let sandbox_root = tmp.path().join("sandbox");
    let vault_dir = sandbox_root.join("vault");
    let gemini_dir = sandbox_root.join("home").join(".gemini");

    let alpha_hits = Arc::new(AtomicUsize::new(0));
    let gamma_hits = Arc::new(AtomicUsize::new(0));
    let beta_hits = Arc::new(AtomicUsize::new(0));
    let delta_hits = Arc::new(AtomicUsize::new(0));
    let mock_base_url = spawn_capture_oauth_mock(
        Arc::clone(&alpha_hits),
        Arc::clone(&gamma_hits),
        Arc::clone(&beta_hits),
        Arc::clone(&delta_hits),
    )
    .await;

    let _env_lock = SANDBOX_ENV_MUTEX.lock().await;
    let _env_guard = SandboxEnvGuard::enter(&sandbox_root, &mock_base_url);

    // 1. Seed Unified account `alpha` in the vault and switch OS Keyring + `~/.gemini/*` to it.
    //    This writes `alpha` to Unified slot and `{"token": null}` (`ExplicitlyCleared`) to Standard slot.
    let vault = Vault::open_at(vault_dir).expect("open sandbox vault");
    let alpha = build_profile(
        "acc-alpha-capture",
        "alpha@example.com",
        GrantTrack::Unified,
        None,
    );
    let (seeded_alpha, created_alpha) = vault
        .upsert_grant(
            Some(&alpha.email),
            alpha.display_name.clone(),
            None,
            GrantTrack::Unified,
            alpha
                .grants
                .get(&GrantTrack::Unified)
                .expect("alpha grant")
                .clone(),
            None,
            false,
        )
        .expect("seed alpha")
        .expect("alpha profile");
    assert!(created_alpha);

    assert!(write_unified_slot(&alpha, true).expect("write unified alpha"));
    assert!(!write_standard_slot(&alpha).expect("clear standard slot for unified alpha"));
    write_gemini_fallback_files(&alpha, GeminiFileScope::AllLocal)
        .expect("write gemini fallback files for alpha");

    // 2. Simulate an external CLI/Desktop login writing `gamma`'s Standard token to
    //    `~/.gemini/jetski-standalone-oauth-token`, leaving sandbox OS Keyring Standard and
    //    `~/.gemini/antigravity-cli/antigravity-oauth-token` as `{"token": null}`.
    let gamma_rt = "1//refresh_standard_ext-gamma-capture";
    fs::write(
        gemini_dir.join("jetski-standalone-oauth-token"),
        serde_json::json!({
            "token": {
                "access_token": "ya29.external_gamma_seed",
                "refresh_token": gamma_rt,
                "token_type": "Bearer",
                "expiry": "2030-01-01T00:00:00Z"
            },
            "id_token_email": "gamma@example.com"
        })
        .to_string(),
    )
    .expect("write external gamma jetski token");

    // 3. Passive status invariants MUST stay strictly obeyed (`ExplicitlyCleared` suppresses disk fallback).
    assert!(
        read_standard_slot(true)
            .expect("passive standard read")
            .is_none(),
        "Passive read_standard_slot(true) must stay None when OS Keyring Standard is ExplicitlyCleared"
    );
    assert_eq!(
        read_unified_slot()
            .expect("passive unified read")
            .expect("alpha unified present")
            .refresh_token,
        "1//refresh_unified_acc-alpha-capture"
    );
    let passive_status =
        detect_clients_status_with_profiles(std::slice::from_ref(&seeded_alpha), &HashSet::new());
    assert_eq!(
        passive_status.ide.active_email.as_deref(),
        Some("alpha@example.com")
    );
    assert_eq!(
        passive_status.agy.active_email.as_deref(),
        Some("alpha@example.com")
    );

    // 4. Active `capture_local_sessions` MUST discover `gamma` from `~/.gemini/*` while
    //    deduplicating `alpha` across Keyring + disk files (1 OAuth refresh each, 0 warnings).
    let summary = capture_local_sessions(&vault, false)
        .await
        .expect("capture local sessions");
    assert!(
        summary.warnings.is_empty(),
        "Unexpected capture warnings: {:?}",
        summary.warnings
    );
    let gamma_entry = summary
        .captured
        .iter()
        .find(|entry| entry.email == "gamma@example.com")
        .expect("capture_local_sessions must discover gamma from ~/.gemini/jetski-standalone-oauth-token");
    assert_eq!(gamma_entry.source, "gemini_standard_file");
    assert_eq!(gamma_entry.channel, "standard");
    assert!(gamma_entry.created);

    assert_eq!(
        alpha_hits.load(Ordering::SeqCst),
        1,
        "seen_tokens must deduplicate identical alpha refresh_token across keyring and ~/.gemini"
    );
    assert_eq!(gamma_hits.load(Ordering::SeqCst), 1);

    let accounts = vault.list_accounts().expect("list accounts");
    assert_eq!(accounts.len(), 2);
    assert!(accounts.iter().any(|a| a.email == "alpha@example.com"));
    assert!(accounts.iter().any(|a| a.email == "gamma@example.com"));

    // 5. Tombstone protection: deleting `gamma` suppresses resurrection when `honor_tombstones == true`.
    assert!(vault
        .remove_account(&gamma_entry.account_id)
        .expect("remove gamma"));
    let auto_summary = capture_local_sessions(&vault, true)
        .await
        .expect("auto capture honoring tombstones");
    assert!(
        !auto_summary
            .captured
            .iter()
            .any(|entry| entry.email == "gamma@example.com"),
        "Deleted gamma must not resurrect when honor_tombstones == true"
    );
    assert_eq!(
        gamma_hits.load(Ordering::SeqCst),
        1,
        "Tombstoned disk token must be skipped before any OAuth refresh request"
    );
    assert_eq!(vault.list_accounts().expect("list after delete").len(), 1);

    // 6. Symmetric case: Standard-only `beta` clears OS Keyring Unified (`ExplicitlyCleared`),
    //    then an external login writes Unified `delta` to `~/.gemini/jetski-standalone-oauth-token-unified`.
    let beta = build_profile(
        "acc-beta-capture",
        "beta@example.com",
        GrantTrack::Standard,
        None,
    );
    assert!(!write_unified_slot(&beta, true).expect("clear unified slot for beta"));
    assert!(write_standard_slot(&beta).expect("write standard beta"));
    write_gemini_fallback_files(&beta, GeminiFileScope::AllLocal)
        .expect("write gemini fallback files for beta");

    fs::write(
        gemini_dir.join("jetski-standalone-oauth-token-unified"),
        serde_json::json!({
            "token": {
                "access_token": "ya29.external_delta_seed",
                "refresh_token": "1//refresh_unified_ext-delta-capture",
                "token_type": "Bearer",
                "expiry": "2030-01-01T00:00:00Z"
            },
            "unified": true,
            "id_token_email": "delta@example.com"
        })
        .to_string(),
    )
    .expect("write external delta unified token");

    assert!(
        read_unified_slot().expect("passive unified read").is_none(),
        "Passive read_unified_slot() must stay None when OS Keyring Unified is ExplicitlyCleared"
    );
    let sym_summary = capture_local_sessions(&vault, false)
        .await
        .expect("capture symmetric unified disk token");
    assert!(
        sym_summary.warnings.is_empty(),
        "Unexpected symmetric capture warnings: {:?}",
        sym_summary.warnings
    );
    let delta_entry = sym_summary
        .captured
        .iter()
        .find(|entry| entry.email == "delta@example.com")
        .expect("capture_local_sessions must discover delta from ~/.gemini/jetski-standalone-oauth-token-unified");
    assert_eq!(delta_entry.source, "gemini_unified_file");
    assert_eq!(delta_entry.channel, "unified");
    assert!(delta_entry.created);
    assert_eq!(beta_hits.load(Ordering::SeqCst), 1);
    assert_eq!(delta_hits.load(Ordering::SeqCst), 1);
}
