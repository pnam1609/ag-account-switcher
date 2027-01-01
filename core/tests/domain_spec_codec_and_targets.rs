//! Deep Unit & Adversarial Boundary Tests for `domain`, `spec`, `codec`, `targets`, and `vault` resilience.

use ag_switcher_core::codec::{
    decode_unified_oauth_state_b64, encode_enterprise_project_state_b64,
    encode_user_status_state_b64, ProtoNestedPayload, ProtoOAuthToken, ProtoStateMapEntry,
    ProtoTimestamp, ProtoUnifiedStateEnvelope,
};
use ag_switcher_core::domain::{
    token_digest_hex, GrantTrack, ModelQuotaEntry, OAuthGrant, QuotaBucket, QuotaGroup,
    QuotaSnapshot, TelemetryIds,
};
use ag_switcher_core::spec::{build_hub_user_agent, is_personal_consumer_email};
use ag_switcher_core::targets::{
    parse_targets_spec, prepare_account_for_switch,
    runtime_probe::{
        classify_agy_cli_args, identify_binary_role, should_allow_force_terminate_from_entries,
        AgyProcessRole, DetectedBinaryRole, ProcessEntrySnapshot,
    },
    verify_auto_switch_cli_safety_with,
    wsl_bridge::WslCliSafety,
};
use ag_switcher_core::vault::Vault;
use base64::{
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
    Engine as _,
};
use prost::Message;
use std::fs;
use tempfile::tempdir;

fn make_fresh_grant(tag: &str) -> OAuthGrant {
    let now = chrono::Utc::now().timestamp();
    OAuthGrant {
        access_token: format!("ya29.fresh_{}", tag),
        refresh_token: format!("1//fresh_refresh_{}", tag),
        expires_in: 3600,
        expires_at: now + 3600,
        token_type: "Bearer".to_string(),
        id_token: None,
    }
}

#[test]
fn spec_consumer_email_classifier_resists_case_whitespace_and_suffix_spoofing() {
    for consumer in [
        "alice@gmail.com",
        "  BOB@GMAIL.COM  ",
        "legacy@GoogleMail.com",
        "user@outlook.com",
        "user@HOTMAIL.COM",
        "user@live.com",
        "user@icloud.com",
        "user@yahoo.com",
    ] {
        assert!(
            is_personal_consumer_email(consumer),
            "Expected consumer email to return true: {}",
            consumer
        );
    }

    for enterprise_or_spoof in [
        "eng@acme.corp",
        "spoof@notgmail.com",
        "spoof@fake-outlook.com",
        "gmail.com@enterprise.io",
        "",
    ] {
        assert!(
            !is_personal_consumer_email(enterprise_or_spoof),
            "Expected non-consumer/spoofed domain to return false: {}",
            enterprise_or_spoof
        );
    }

    let ua = build_hub_user_agent();
    assert!(ua.starts_with("antigravity/hub/"));
    assert!(ua.contains("aidev_client; os_type="));
}

#[test]
fn domain_grant_tracks_digests_telemetry_ids_and_quota_fallbacks() {
    // 1. All 13 GrantTrack aliases + error on unknown channel
    for std_alias in [
        "",
        "standard",
        "STANDARD",
        "personal",
        "antigravity",
        "antigravity_personal",
        "antigravity_enterprise",
    ] {
        assert_eq!(
            GrantTrack::parse_flexible(std_alias).expect("std alias"),
            GrantTrack::Standard
        );
    }
    for uni_alias in ["unified", "  UNIFIED ", "antigravity_unified", "2.40"] {
        assert_eq!(
            GrantTrack::parse_flexible(uni_alias).expect("uni alias"),
            GrantTrack::Unified
        );
    }
    for gcp_alias in ["gcp", "enterprise", "vertex", "antigravity_gcp"] {
        let parsed = GrantTrack::parse_flexible(gcp_alias).expect("gcp alias");
        assert_eq!(parsed, GrantTrack::EnterpriseGcp);
        assert!(parsed.is_enterprise_gcp());
    }
    assert!(GrantTrack::parse_flexible("oauth1_unknown").is_err());

    // 2. Token fingerprint determinism & whitespace invariance
    assert_eq!(token_digest_hex("   "), "");
    let d1 = token_digest_hex("1//0gTokenAbc123");
    let d2 = token_digest_hex("  1//0gTokenAbc123\n");
    assert_eq!(d1.len(), 16);
    assert_eq!(d1, d2);
    assert_ne!(d1, token_digest_hex("1//0gTokenAbc124"));

    // 3. Synthetic TelemetryIds shape
    let t1 = TelemetryIds::generate_random();
    let t2 = TelemetryIds::generate_random();
    assert_eq!(t1.machine_id.len(), 64);
    assert_eq!(t1.mac_machine_id.len(), 64);
    assert!(t1.sqm_id.starts_with('{') && t1.sqm_id.ends_with('}'));
    assert_ne!(t1.dev_device_id, t2.dev_device_id);

    // 4. QuotaSnapshot summary_percentages: weekly-only bucket fallback & models-only fallback
    let weekly_only = QuotaSnapshot {
        groups: vec![QuotaGroup {
            display_name: "Anthropic 3P Models".to_string(),
            buckets: vec![QuotaBucket {
                bucket_id: "claude-weekly".to_string(),
                window: "7d".to_string(),
                remaining_fraction: 0.55,
                reset_time: None,
                display_name: None,
            }],
        }],
        models: vec![ModelQuotaEntry {
            model_id: "gemini-3.1-pro".to_string(),
            display_name: None,
            remaining_pct: 78,
            reset_time: None,
        }],
        subscription_tier: None,
        last_updated: 0,
        is_forbidden: false,
        forbidden_reason: None,
    };
    assert_eq!(weekly_only.summary_percentages(), (Some(55), Some(78)));
}

#[test]
fn codec_handles_corrupt_wire_legacy_direct_token_json_fallback_and_jwt_email() {
    // 1. Corrupt base64 & truncated protobuf wire bytes never panic
    assert!(decode_unified_oauth_state_b64("%%%not-base64%%%").is_err());
    assert!(decode_unified_oauth_state_b64(&STANDARD.encode([0xFF, 0xFF, 0x7F])).is_err());

    // 2. JWT id_token email extraction inside `legacy_direct_token` fallback
    let jwt_header = URL_SAFE_NO_PAD.encode(r#"{"alg":"RS256"}"#);
    let jwt_payload = URL_SAFE_NO_PAD.encode(r#"{"email":"jwt.extracted@corp.example"}"#);
    let fake_jwt = format!("{}.{}.sig_bytes", jwt_header, jwt_payload);

    let legacy_env = ProtoUnifiedStateEnvelope {
        entries: Vec::new(),
        legacy_direct_token: Some(ProtoOAuthToken {
            access_token: "ya29.legacy_acc".to_string(),
            token_type: "Bearer".to_string(),
            refresh_token: "1//legacy_ref".to_string(),
            expiry: Some(ProtoTimestamp {
                seconds: 1_888_000_000,
                nanos: 0,
            }),
            is_gcp_tos: true,
            id_token: Some(fake_jwt),
        }),
    };
    let legacy_b64 = STANDARD.encode(legacy_env.encode_to_vec());
    let dec_legacy = decode_unified_oauth_state_b64(&legacy_b64).expect("decode legacy");
    assert_eq!(dec_legacy.refresh_token, "1//legacy_ref");
    assert_eq!(
        dec_legacy.email.as_deref(),
        Some("jwt.extracted@corp.example")
    );
    assert!(dec_legacy.is_gcp_tos);

    // 3. `authStateWithContextSentinelKey` JSON fallback when `oauthTokenInfoSentinelKey` is absent
    let ctx_only_env = ProtoUnifiedStateEnvelope {
        entries: vec![ProtoStateMapEntry {
            key: "authStateWithContextSentinelKey".to_string(),
            payload: Some(ProtoNestedPayload {
                raw_or_b64: br#"{"state":"signedIn","token":{"accessToken":"ya29.ctx","refreshToken":"1//ctx_only","expiry":1900000000000}}"#.to_vec(),
            }),
        }],
        legacy_direct_token: None,
    };
    let dec_ctx = decode_unified_oauth_state_b64(&STANDARD.encode(ctx_only_env.encode_to_vec()))
        .expect("ctx");
    assert_eq!(dec_ctx.refresh_token, "1//ctx_only");
    assert_eq!(dec_ctx.expiry_unix, 1_900_000_000);

    // 4. UserStatus & EnterpriseProject helper encoders produce valid ProtoUnifiedStateEnvelope blobs
    let us_bytes = STANDARD
        .decode(encode_user_status_state_b64("status@example.com"))
        .expect("b64");
    let us_env = ProtoUnifiedStateEnvelope::decode(us_bytes.as_slice()).expect("proto");
    assert_eq!(us_env.entries[0].key, "userStatusSentinelKey");

    let ep_bytes = STANDARD
        .decode(encode_enterprise_project_state_b64("vertex-proj-01"))
        .expect("b64");
    let ep_env = ProtoUnifiedStateEnvelope::decode(ep_bytes.as_slice()).expect("proto");
    assert_eq!(ep_env.entries[0].key, "enterpriseGcpProjectId");
}

#[tokio::test]
async fn targets_parse_spec_and_prepare_account_blocks_disabled_and_banned_profiles() {
    assert_eq!(
        parse_targets_spec("").expect("empty -> all"),
        vec!["ide", "classic", "agy"]
    );
    assert_eq!(
        parse_targets_spec("vscode, desktop, cli, IDE").expect("aliases + dedupe"),
        vec!["ide", "classic", "agy"]
    );
    assert!(parse_targets_spec("ide,invalid_client").is_err());

    let tmp = tempdir().expect("tempdir");
    let vault = Vault::open_at(tmp.path().to_path_buf()).expect("open vault");

    let (mut acc, _) = vault
        .upsert_grant(
            Some("guard@example.com"),
            None,
            None,
            GrantTrack::Unified,
            make_fresh_grant("guard"),
            None,
            false,
        )
        .expect("upsert")
        .expect("created");

    // Healthy account succeeds
    let ready = prepare_account_for_switch(&vault, &acc.id)
        .await
        .expect("healthy switch prep");
    assert_eq!(ready.email, "guard@example.com");

    // Disabled account rejected
    acc.disabled = true;
    vault
        .save_account_if_exists(&acc)
        .expect("save disabled flag");
    let dis_err = prepare_account_for_switch(&vault, &acc.id)
        .await
        .expect_err("disabled must fail");
    assert!(dis_err.contains("disabled"));

    // Banned account rejected
    acc.disabled = false;
    acc.banned = true;
    vault
        .save_account_if_exists(&acc)
        .expect("save banned flag");
    let ban_err = prepare_account_for_switch(&vault, &acc.id)
        .await
        .expect_err("banned must fail");
    assert!(ban_err.contains("suspended/banned"));

    // Unknown ID rejected
    assert!(prepare_account_for_switch(&vault, "missing-acc")
        .await
        .is_err());
}

#[test]
fn vault_sabotage_corrupt_manifest_path_traversal_and_200_tombstone_fifo_cap() {
    let tmp = tempdir().expect("tempdir");
    let vault = Vault::open_at(tmp.path().to_path_buf()).expect("open vault");

    // 1. Path traversal / unsafe account IDs rejected strictly (`VLT-001`)
    for hostile_id in [
        "../outside",
        "..\\outside",
        "sub/dir",
        "",
        "bad\0id",
        ".dot",
    ] {
        assert!(
            vault.load_account(hostile_id).is_err(),
            "Hostile account_id must be rejected: {:?}",
            hostile_id
        );
    }

    // 2. Corrupt 0-byte / malformed `index.json` reconciles surviving profile files from disk without panic
    let (saved, _) = vault
        .upsert_grant(
            Some("survivor@example.com"),
            None,
            None,
            GrantTrack::Unified,
            make_fresh_grant("surv"),
            None,
            false,
        )
        .expect("seed survivor")
        .expect("created");
    fs::write(tmp.path().join("index.json"), b"{corrupt-json-truncated")
        .expect("sabotage index.json");

    let recovered = vault.list_accounts().expect("reconcile after sabotage");
    assert_eq!(recovered.len(), 1);
    assert_eq!(recovered[0].id, saved.id);
    vault.remove_account(&saved.id).expect("remove survivor");

    // 3. Tombstone FIFO cap at 200 digests (205 removals keep exact 200 most recent digests)
    let mut last_token = String::new();
    for idx in 0..205 {
        let tok = format!("1//tombstone_cap_token_{:03}", idx);
        if idx == 204 {
            last_token = tok.clone();
        }
        let mut grant = make_fresh_grant(&format!("t{}", idx));
        grant.refresh_token = tok;
        let (created, _) = vault
            .upsert_grant(
                Some(&format!("u{:03}@example.com", idx)),
                None,
                None,
                GrantTrack::Standard,
                grant,
                None,
                false,
            )
            .expect("upsert")
            .expect("profile");
        vault.remove_account(&created.id).expect("remove");
    }

    let suppressed = vault.suppressed_fingerprints();
    assert_eq!(
        suppressed.len(),
        200,
        "tombstone_digests must stay bounded at <= 200 entries"
    );
    assert!(
        suppressed.contains(&token_digest_hex(&last_token)),
        "Newest deleted account digest must be retained in FIFO window"
    );
}

#[tokio::test]
async fn auto_switch_cli_safety_enforces_fail_closed_host_and_wsl_guards() {
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    };

    // 1. Manual switch (is_auto_switch = false) bypasses both host & WSL CLI blocks
    let manual_ok = verify_auto_switch_cli_safety_with(
        false,
        true,
        || true,
        || async { WslCliSafety::ActiveSession("Ubuntu-24.04".to_string()) },
    )
    .await;
    assert!(
        manual_ok.is_ok(),
        "Manual switch must never be blocked by CLI guard"
    );

    // 2. Auto-switch aborts when standalone host `agy` CLI is running
    let host_err =
        verify_auto_switch_cli_safety_with(true, true, || true, || async { WslCliSafety::Idle })
            .await
            .expect_err("Host agy CLI must abort auto-switch");
    assert!(host_err.contains("active standalone agy CLI session detected"));

    // 3. Auto-switch aborts when WSL distro has an active standalone `agy` CLI session
    let wsl_active_err = verify_auto_switch_cli_safety_with(
        true,
        true,
        || false,
        || async { WslCliSafety::ActiveSession("Ubuntu-24.04".to_string()) },
    )
    .await
    .expect_err("Active WSL agy CLI must abort auto-switch");
    assert!(wsl_active_err.contains("WSL 'Ubuntu-24.04'"));

    // 4. Auto-switch fails closed when WSL check is unverifiable (e.g. wsl.exe hung or /proc error)
    let wsl_unverifiable_err = verify_auto_switch_cli_safety_with(
        true,
        true,
        || false,
        || async { WslCliSafety::Unverifiable("wsl probe timed out".to_string()) },
    )
    .await
    .expect_err("Unverifiable WSL probe must fail closed");
    assert!(wsl_unverifiable_err.contains("fail-closed"));
    assert!(wsl_unverifiable_err.contains("wsl probe timed out"));

    // 5. Auto-switch skips WSL probe when sync_wsl = false, and succeeds when both host & WSL are idle
    let wsl_probed = Arc::new(AtomicBool::new(false));
    let wsl_probed_clone = Arc::clone(&wsl_probed);
    verify_auto_switch_cli_safety_with(
        true,
        false,
        || false,
        move || async move {
            wsl_probed_clone.store(true, Ordering::SeqCst);
            WslCliSafety::ActiveSession("ShouldNotRun".to_string())
        },
    )
    .await
    .expect("sync_wsl=false skips WSL probe when host CLI is idle");
    assert!(!wsl_probed.load(Ordering::SeqCst));

    verify_auto_switch_cli_safety_with(true, true, || false, || async { WslCliSafety::Idle })
        .await
        .expect("Idle host & WSL allows auto-switch");
}

#[test]
fn runtime_probe_cli_bypass_binary_role_and_force_terminate_allowlist_regressions() {
    use std::path::PathBuf;

    // 1. `--no-server` cannot be bypassed by hub/server/help tokens or `language_server` prompts
    assert_eq!(
        classify_agy_cli_args(
            &[
                "--no-server".into(),
                "--hub".into(),
                "-h".into(),
                "language_server".into()
            ],
            true,
            true
        ),
        AgyProcessRole::CliStandaloneEmbedded
    );
    assert_eq!(
        classify_agy_cli_args(
            &[
                "chat".into(),
                "please fix language_server and server run".into(),
                "-h".into()
            ],
            false,
            false
        ),
        AgyProcessRole::CliStandaloneEmbedded
    );

    // 2. Bundled hub & crashpad helpers under Antigravity install dirs classify as `Other`
    assert_eq!(
        identify_binary_role(
            "agy.exe",
            r"C:\Users\dev\AppData\Local\Programs\Antigravity IDE\resources\app\bin\agy.exe"
        ),
        DetectedBinaryRole::Other
    );
    assert_eq!(
        identify_binary_role(
            "language_server_darwin_arm64",
            "/Applications/Antigravity.app/Contents/Resources/app/bin/language_server_darwin_arm64"
        ),
        DetectedBinaryRole::Other
    );
    assert_eq!(
        identify_binary_role(
            "chrome_crashpad_handler.exe",
            r"C:\Users\dev\AppData\Local\Programs\Antigravity IDE\chrome_crashpad_handler.exe"
        ),
        DetectedBinaryRole::Other
    );

    // 3. `should_allow_force_terminate_from_entries` positively requires a hub/LS binary
    let entries = vec![
        ProcessEntrySnapshot {
            pid: 500,
            ppid: Some(100),
            name: "ag-switcher-core.exe".into(),
            exe_path: PathBuf::from(r"C:\bin\ag-switcher-core.exe"),
            args: vec![],
        },
        ProcessEntrySnapshot {
            pid: 600,
            ppid: Some(4),
            name: "explorer.exe".into(),
            exe_path: PathBuf::from(r"C:\Windows\explorer.exe"),
            args: vec![],
        },
        ProcessEntrySnapshot {
            pid: 700,
            ppid: Some(4),
            name: "agy.exe".into(),
            exe_path: PathBuf::from(r"C:\Users\dev\.gemini\bin\agy.exe"),
            args: vec!["--hub".into()],
        },
    ];
    assert!(!should_allow_force_terminate_from_entries(
        &entries, 600, 500
    ));
    assert!(!should_allow_force_terminate_from_entries(
        &entries, 999, 500
    ));
    assert!(should_allow_force_terminate_from_entries(
        &entries, 700, 500
    ));
}
