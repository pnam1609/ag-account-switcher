//! Property-Based Invariant Fuzzing Suite (`proptest`) for `ag-switcher-core`.
//!
//! Covers 6 high-risk invariants across randomized inputs:
//!   1. `agsv3:` HKDF-AEAD cipher roundtrip, fresh CSPRNG nonces, and cross-profile AAD tamper rejection.
//!   2. Secret redaction (`redact_secrets`) guaranteeing zero raw OAuth/JWT/Bearer/API-key leakage.
//!   3. `prost` Protobuf unified state sync roundtrip, unrelated entry preservation, & consumer domain ToS guard.
//!   4. Total IEEE-754 safety on `fraction_to_pct` (`NaN`, `+-Inf`, subnormals, negatives, `> 1.0`).
//!   5. Auto-Switch failover policy safety & monotonicity across arbitrary multi-account pools.
//!   6. Cross-OS `go-keyring` wire format & macOS `go-keyring-base64:` cross-slot isolation.

use ag_switcher_core::codec::{
    decode_unified_oauth_state_b64, encode_unified_oauth_state_b64, ProtoNestedPayload,
    ProtoStateMapEntry, ProtoUnifiedStateEnvelope,
};
use ag_switcher_core::domain::{
    fraction_to_pct, sanitize_google_action_url, AccountProfile, GrantTrack, ModelQuotaEntry,
    OAuthGrant, QuotaBucket, QuotaGroup, QuotaSnapshot,
};
use ag_switcher_core::policy::{
    select_failover_candidate, select_failover_candidate_with_live_pct, MonitoredQuotaPool,
};
use ag_switcher_core::targets::keyring_store::{
    build_standard_slot_wire, build_unified_slot_wire, parse_stored_grant_wire,
};
use ag_switcher_core::utils::redact::redact_secrets;
use ag_switcher_core::vault::cipher::{
    is_sealed, open_portable_payload_fast_for_test, open_secret,
    seal_portable_payload_fast_for_test, seal_secret, BackupPassphrase, PortableCipherError,
    PORTABLE_CIPHER_HEADER,
};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use proptest::prelude::*;
use prost::Message;
use std::collections::BTreeMap;

fn make_grant(access: &str, refresh: &str, expires_at: i64) -> OAuthGrant {
    OAuthGrant {
        access_token: access.to_string(),
        refresh_token: refresh.to_string(),
        expires_in: 3600,
        expires_at,
        token_type: "Bearer".to_string(),
        id_token: None,
    }
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: std::env::var("PROPTEST_CASES")
            .ok()
            .and_then(|v| v.parse::<u32>().ok())
            .unwrap_or(128),
        failure_persistence: None,
        .. ProptestConfig::default()
    })]

    #[test]
    fn prop_vault_cipher_roundtrip_and_aad_isolation(
        secret in "[A-Za-z0-9_./+=-]{1,256}|🔥開発[A-Za-z0-9]{4,40}فريق",
        profile_a in "[a-z0-9]{4,16}-[a-z0-9]{4,16}",
        profile_b in "[a-z0-9]{4,16}-[a-z0-9]{4,16}",
    ) {
        prop_assume!(!secret.starts_with("agsv3:"));

        let sealed_1 = seal_secret(&secret, &profile_a).expect("seal_1 succeeds");
        let sealed_2 = seal_secret(&secret, &profile_a).expect("seal_2 succeeds");

        prop_assert!(is_sealed(&sealed_1));
        prop_assert_ne!(&sealed_1, &sealed_2, "CSPRNG nonce must differ across consecutive encryptions");

        let opened = open_secret(&sealed_1, &profile_a).expect("valid AAD decrypts");
        prop_assert_eq!(opened, secret);

        if profile_a != profile_b {
            let tampered = open_secret(&sealed_1, &profile_b);
            prop_assert!(tampered.is_err(), "Cross-profile AAD swap must fail authentication");
        }
    }

    #[test]
    fn prop_secret_redaction_never_leaks_tokens(
        prefix in "[A-Za-z0-9 _:;,/.-]{0,40}",
        suffix in "[A-Za-z0-9 _:;,/.-]{0,40}",
        access_tail in "[A-Za-z0-9_-]{28,64}",
        refresh_tail in "[A-Za-z0-9_-]{28,64}",
        jwt_mid in "[A-Za-z0-9_-]{16,32}",
        jwt_sig in "[A-Za-z0-9_-]{16,32}",
        api_tail in "[A-Za-z0-9_-]{24,36}",
        sk_tail in "[A-Za-z0-9_-]{20,32}",
        client_sec in "[A-Za-z0-9_-]{20,40}",
    ) {
        let access = format!("ya29.{}", access_tail);
        let refresh = format!("1//{}", refresh_tail);
        let jwt = format!("eyJhbGciOiJSUzI1NiJ9.{}.{}", jwt_mid, jwt_sig);
        let gocspx = format!("GOCSPX-{}", api_tail);
        let sk_key = format!("sk-{}", sk_tail);

        let dirty = format!(
            "{} access={} refresh_token=\"{}\" jwt={} gsec={} sk={} \"client_secret\":\"{}\" Authorization: Bearer {} {}",
            prefix, access, refresh, jwt, gocspx, sk_key, client_sec, refresh, suffix
        );

        let cleaned = redact_secrets(&dirty);
        prop_assert!(!cleaned.contains(&access), "Leaked ya29 access token in: {}", cleaned);
        prop_assert!(!cleaned.contains(&refresh), "Leaked 1// refresh token in: {}", cleaned);
        prop_assert!(!cleaned.contains(&jwt), "Leaked JWT in: {}", cleaned);
        prop_assert!(!cleaned.contains(&gocspx), "Leaked GOCSPX secret in: {}", cleaned);
        prop_assert!(!cleaned.contains(&sk_key), "Leaked sk- key in: {}", cleaned);
        prop_assert!(!cleaned.contains(&client_sec), "Leaked client_secret in: {}", cleaned);
        prop_assert_eq!(redact_secrets(&cleaned), cleaned, "redact_secrets must be idempotent");
    }

    #[test]
    fn prop_secret_redaction_extended_patterns_and_arbitrary_idempotency(
        arbitrary in "[A-Za-z0-9_./:=&?\"'\\\\\\[\\]\\(\\)\\{\\}% -]{0,160}",
        camel_val in "[A-Za-z0-9_-]{12,32}",
        enc_tail in "[A-Za-z0-9_-]{16,32}",
        code_tail in "[A-Za-z0-9_-]{16,32}",
    ) {
        // 1. Arbitrary text idempotency (`redact(redact(x)) == redact(x)`) and zero panics
        let once = redact_secrets(&arbitrary);
        let twice = redact_secrets(&once);
        prop_assert_eq!(twice, once, "redact_secrets must be idempotent on arbitrary input: {:?}", arbitrary);

        // 2. Extended secret families (camelCase, escaped JSON, 1%2f%2f, code=4/ & code=4%2f, passphrase)
        let enc_rt = format!("1%2F%2F{}", enc_tail);
        let raw_code = format!("4/{}", code_tail);
        let enc_code = format!("4%2f{}", code_tail);
        let payload = format!(
            r#"{{\"refreshToken\":\"{}\",\"csrfToken\":\"{}\",\"passphrase\":\"{}\"}} {} code={} code={} clientSecret={}"#,
            camel_val, camel_val, camel_val, enc_rt, raw_code, enc_code, camel_val
        );
        let cleaned = redact_secrets(&payload);
        prop_assert!(!cleaned.contains(&camel_val), "Leaked camelCase/escaped value: {}", cleaned);
        prop_assert!(!cleaned.contains(&enc_tail), "Leaked 1%2F%2F refresh token: {}", cleaned);
        prop_assert!(!cleaned.contains(&code_tail), "Leaked OAuth code: {}", cleaned);
        prop_assert_eq!(redact_secrets(&cleaned), cleaned, "Extended redaction must be idempotent");
    }

    #[test]
    fn prop_portable_argon2id_archive_roundtrip_aad_binding_and_wrong_passphrase_rejection(
        payload in "[A-Za-z0-9_./:+={}\"\\-,\\[\\] ]{1,256}|🔥開発[A-Za-z0-9]{4,40}فريق",
        pass_a in "[A-Za-z0-9 !@#$%^&*_-]{8,32}|mậtkhẩu[0-9]{2,8}",
        pass_b in "[A-Za-z0-9 !@#$%^&*_-]{8,32}|mậtkhẩu[0-9]{2,8}",
    ) {
        let bp_a = BackupPassphrase::new(pass_a.clone());
        let bp_b = BackupPassphrase::new(pass_b.clone());

        let enc_1 = seal_portable_payload_fast_for_test(payload.as_bytes(), &bp_a)
            .expect("seal portable archive 1");
        let enc_2 = seal_portable_payload_fast_for_test(payload.as_bytes(), &bp_a)
            .expect("seal portable archive 2");

        prop_assert!(enc_1.ciphertext.starts_with(PORTABLE_CIPHER_HEADER));
        prop_assert_ne!(&enc_1.salt, &enc_2.salt, "Fresh OsRng salt required per export");
        prop_assert_ne!(&enc_1.ciphertext, &enc_2.ciphertext, "Fresh OsRng nonce required per export");

        let opened = open_portable_payload_fast_for_test(&enc_1, Some(&bp_a))
            .expect("matching passphrase decrypts");
        prop_assert_eq!(opened.as_slice(), payload.as_bytes());

        // Missing passphrase MUST return PassphraseRequired
        prop_assert!(matches!(
            open_portable_payload_fast_for_test(&enc_1, None),
            Err(PortableCipherError::PassphraseRequired(_))
        ));

        // Different passphrase MUST fail AEAD auth
        if pass_a != pass_b {
            prop_assert!(matches!(
                open_portable_payload_fast_for_test(&enc_1, Some(&bp_b)),
                Err(PortableCipherError::AuthenticationFailed(_))
            ));
        }

        // Swapping salt header across two valid archives MUST fail AEAD auth
        let mut tampered = enc_1.clone();
        tampered.salt = enc_2.salt;
        prop_assert!(matches!(
            open_portable_payload_fast_for_test(&tampered, Some(&bp_a)),
            Err(PortableCipherError::AuthenticationFailed(_))
        ));
    }

    #[test]
    fn prop_quota_summary_models_fallback_is_clamped_minimum(
        claude_vals in prop::collection::vec(-50i32..=150i32, 1..8),
        gemini_vals in prop::collection::vec(-50i32..=150i32, 1..8),
    ) {
        let mut models = Vec::new();
        for (i, &pct) in claude_vals.iter().enumerate() {
            let (id, name) = match i % 3 {
                0 => (format!("claude-haiku-{}", i), None),
                1 => (format!("custom-3p-{}", i), Some("GPT-5".to_string())),
                _ => (format!("claude-sonnet-{}", i), None),
            };
            models.push(ModelQuotaEntry {
                model_id: id,
                display_name: name,
                remaining_pct: pct,
                reset_time: None,
            });
        }
        for (i, &pct) in gemini_vals.iter().enumerate() {
            let (id, name) = if i % 2 == 0 {
                (format!("gemini-3-pro-{}", i), None)
            } else {
                (format!("alias-{}", i), Some("Gemini Flash".to_string()))
            };
            models.push(ModelQuotaEntry {
                model_id: id,
                display_name: name,
                remaining_pct: pct,
                reset_time: None,
            });
        }

        let snap = QuotaSnapshot {
            groups: Vec::new(),
            models,
            subscription_tier: None,
            subscription_tier_id: None,
            last_updated: 1_900_000_000,
            is_forbidden: false,
            forbidden_reason: None,
        };
        let (c_pct, g_pct) = snap.summary_percentages();
        let expected_c = claude_vals.iter().map(|v| v.clamp(&0, &100)).copied().min();
        let expected_g = gemini_vals.iter().map(|v| v.clamp(&0, &100)).copied().min();
        prop_assert_eq!(c_pct, expected_c);
        prop_assert_eq!(g_pct, expected_g);
    }

    #[test]
    fn prop_prost_unified_state_roundtrip_and_consumer_tos_guard(
        user in "[a-z0-9._-]{3,24}",
        domain_idx in 0usize..8usize,
        access in "ya29\\.[A-Za-z0-9_-]{20,48}",
        refresh in "1//[A-Za-z0-9_-]{20,48}",
        expiry_secs in 1_700_000_000i64..2_100_000_000i64,
        use_millis in any::<bool>(),
        requested_gcp_tos in any::<bool>(),
        unrelated_val in "[a-z0-9-]{4,24}",
    ) {
        let domains = [
            "gmail.com",
            "googlemail.com",
            "outlook.com",
            "hotmail.com",
            "icloud.com",
            "yahoo.com",
            "enterprise-corp.example",
            "engineering.acme.io",
        ];
        let domain = domains[domain_idx];
        let is_consumer = domain_idx < 6;
        let email = format!("{}@{}", user, domain);
        let input_expiry = if use_millis { expiry_secs * 1000 } else { expiry_secs };

        let pre_env = ProtoUnifiedStateEnvelope {
            entries: vec![ProtoStateMapEntry {
                key: "customUnrelatedSentinelKey".to_string(),
                payload: Some(ProtoNestedPayload {
                    raw_or_b64: unrelated_val.as_bytes().to_vec(),
                }),
            }],
            legacy_direct_token: None,
        };
        let pre_b64 = STANDARD.encode(pre_env.encode_to_vec());

        let encoded = encode_unified_oauth_state_b64(
            Some(&pre_b64),
            &access,
            &refresh,
            input_expiry,
            requested_gcp_tos,
            None,
            Some(&email),
            Some("proj-test-01"),
        )
        .expect("encode succeeds");

        let decoded = decode_unified_oauth_state_b64(&encoded).expect("decode succeeds");
        prop_assert_eq!(decoded.access_token.as_deref(), Some(access.as_str()));
        prop_assert_eq!(decoded.refresh_token, refresh);
        prop_assert_eq!(decoded.expiry_unix, expiry_secs);

        if is_consumer {
            prop_assert!(!decoded.is_gcp_tos, "Consumer domain {} must force is_gcp_tos=false", email);
        } else {
            prop_assert_eq!(decoded.is_gcp_tos, requested_gcp_tos);
        }

        let raw_env = ProtoUnifiedStateEnvelope::decode(
            STANDARD.decode(&encoded).expect("valid b64").as_slice(),
        )
        .expect("valid outer envelope");
        let preserved = raw_env
            .entries
            .iter()
            .any(|e| e.key == "customUnrelatedSentinelKey");
        prop_assert!(preserved, "Unrelated protobuf state entries must survive updates");
    }

    #[test]
    fn prop_fraction_to_pct_total_ieee754_safety(bits in any::<u64>()) {
        let val = f64::from_bits(bits);
        let pct = fraction_to_pct(val);
        prop_assert!((0..=100).contains(&pct), "Out-of-range percentage {} for {}", pct, val);
    }

    #[test]
    fn prop_failover_policy_safety_and_monotonicity(
        threshold in 0i32..=50i32,
        min_gain in 1i32..=25i32,
        active_5h in 0i32..=100i32,
        specs in prop::collection::vec((0i32..=100i32, 0i32..=100i32, any::<bool>(), any::<bool>(), any::<bool>(), any::<bool>()), 1..10),
    ) {
        let mut profiles = Vec::with_capacity(specs.len() + 1);
        let mut grants = BTreeMap::new();
        grants.insert(GrantTrack::Unified, make_grant("ya29.act", "1//act", 1_900_000_000));

        profiles.push(AccountProfile {
            id: "active-0".to_string(),
            email: "active@example.com".to_string(),
            display_name: None,
            project_id: None,
            tier_checked_at: None,
            tier_id_checked: false,
            preferred_track: GrantTrack::Unified,
            grants: grants.clone(),
            telemetry: None,
            quota: Some(QuotaSnapshot {
                groups: vec![QuotaGroup {
                    display_name: "Gemini".to_string(),
                    buckets: vec![
                        QuotaBucket {
                            bucket_id: "g-5h".to_string(),
                            window: "5h".to_string(),
                            remaining_fraction: f64::from(active_5h) / 100.0,
                            reset_time: None,
                            display_name: None,
                        },
                        QuotaBucket {
                            bucket_id: "g-7d".to_string(),
                            window: "7d".to_string(),
                            remaining_fraction: 0.9,
                            reset_time: None,
                            display_name: None,
                        },
                    ],
                }],
                models: Vec::new(),
                subscription_tier: Some("Pro".to_string()),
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
        });

        for (idx, (g5, g7, disabled, banned, blocked, forbidden)) in specs.iter().copied().enumerate() {
            let id = format!("standby-{}", idx + 1);
            profiles.push(AccountProfile {
                id: id.clone(),
                email: format!("{}@example.com", id),
                display_name: None,
                project_id: None,
                tier_checked_at: None,
                tier_id_checked: false,
                preferred_track: GrantTrack::Unified,
                grants: grants.clone(),
                telemetry: None,
                quota: Some(QuotaSnapshot {
                    groups: vec![QuotaGroup {
                        display_name: "Gemini".to_string(),
                        buckets: vec![
                            QuotaBucket {
                                bucket_id: "g-5h".to_string(),
                                window: "5h".to_string(),
                                remaining_fraction: f64::from(g5) / 100.0,
                                reset_time: None,
                                display_name: None,
                            },
                            QuotaBucket {
                                bucket_id: "g-7d".to_string(),
                                window: "7d".to_string(),
                                remaining_fraction: f64::from(g7) / 100.0,
                                reset_time: None,
                                display_name: None,
                            },
                        ],
                    }],
                    models: Vec::new(),
                    subscription_tier: Some("Pro".to_string()),
                    subscription_tier_id: None,
                    last_updated: 1_800_000_000,
                    is_forbidden: forbidden,
                    forbidden_reason: None,
                }),
                disabled,
                banned,
                validation_blocked: blocked,
                validation_url: None,
                appeal_url: None,
                created_at: 1_800_000_000,
                last_used: 1_800_000_000,
            });
        }

        let rec = select_failover_candidate(
            &profiles,
            Some("active-0"),
            &MonitoredQuotaPool::GeminiPool,
            threshold,
            min_gain,
        );

        if active_5h > threshold {
            prop_assert!(!rec.should_switch, "Healthy active account above threshold must never auto-switch");
            prop_assert!(rec.candidate_id.is_none());
        } else if rec.should_switch {
            let cid = rec.candidate_id.as_deref().expect("winner id present");
            prop_assert_ne!(cid, "active-0");
            let chosen = profiles.iter().find(|p| p.id == cid).expect("winner exists");
            prop_assert!(!chosen.disabled && !chosen.banned && !chosen.validation_blocked);
            let snap = chosen.quota.as_ref().expect("quota exists");
            prop_assert!(!snap.is_forbidden);

            let floor = active_5h.saturating_add(min_gain).max(threshold.saturating_add(1));
            let chosen_pct = rec.candidate_pct.expect("candidate_pct present");
            prop_assert!(chosen_pct >= floor, "Chosen {}% < required floor {}%", chosen_pct, floor);

            let reserve_7d = fraction_to_pct(snap.groups[0].buckets[1].remaining_fraction);
            prop_assert!(reserve_7d > 0, "Failover must never pick an account with 0% 7d reserve");
        }

        // Verify live_active_pct override monotonicity & clamping across [-20, 120]
        let live_raw = active_5h.saturating_sub(15);
        let live_clamped = live_raw.clamp(0, 100);
        let rec_live = select_failover_candidate_with_live_pct(
            &profiles,
            Some("active-0"),
            &MonitoredQuotaPool::GeminiPool,
            threshold,
            min_gain,
            Some(live_raw),
        );
        prop_assert_eq!(rec_live.active_pct, Some(live_clamped));
        if live_clamped > threshold {
            prop_assert!(!rec_live.should_switch);
        } else if rec_live.should_switch {
            let live_floor = live_clamped.saturating_add(min_gain).max(threshold.saturating_add(1));
            prop_assert!(rec_live.candidate_pct.unwrap_or(0) >= live_floor);
        }
    }

    #[test]
    fn prop_keyring_cross_slot_wire_and_macos_b64_parity(
        encode_b64 in any::<bool>(),
        mode in 0u8..3u8,
        tok_suffix in "[A-Za-z0-9_-]{16,32}",
    ) {
        let mut grants = BTreeMap::new();
        let track = match mode {
            0 => {
                grants.insert(
                    GrantTrack::Unified,
                    make_grant(&format!("ya29.uni_{}", tok_suffix), &format!("1//uni_{}", tok_suffix), 1_900_000_000),
                );
                GrantTrack::Unified
            }
            1 => {
                grants.insert(
                    GrantTrack::Standard,
                    make_grant(&format!("ya29.std_{}", tok_suffix), &format!("1//std_{}", tok_suffix), 1_900_000_000),
                );
                GrantTrack::Standard
            }
            _ => {
                grants.insert(
                    GrantTrack::EnterpriseGcp,
                    make_grant(&format!("ya29.gcp_{}", tok_suffix), &format!("1//gcp_{}", tok_suffix), 1_900_000_000),
                );
                GrantTrack::EnterpriseGcp
            }
        };

        let profile = AccountProfile {
            id: "slot-prop-1".to_string(),
            email: "slot@corp.example".to_string(),
            display_name: None,
            project_id: None,
            tier_checked_at: None,
            tier_id_checked: false,
            preferred_track: track,
            grants,
            telemetry: None,
            quota: None,
            disabled: false,
            banned: false,
            validation_blocked: false,
            validation_url: None,
            appeal_url: None,
            created_at: 1_800_000_000,
            last_used: 1_800_000_000,
        };

        let uni_wire = build_unified_slot_wire(None, &profile, encode_b64).expect("uni wire");
        let std_wire = build_standard_slot_wire(None, &profile, encode_b64).expect("std wire");

        if encode_b64 {
            prop_assert!(uni_wire.starts_with("go-keyring-base64:"));
            prop_assert!(std_wire.starts_with("go-keyring-base64:"));
        }

        let parsed_uni = parse_stored_grant_wire(&uni_wire, GrantTrack::Unified).expect("parse uni");
        let parsed_std = parse_stored_grant_wire(&std_wire, GrantTrack::Standard).expect("parse std");

        if mode == 0 {
            prop_assert!(parsed_uni.is_some());
            prop_assert!(parsed_std.is_none(), "Standard slot must be nulled when only Unified grant exists");
        } else {
            prop_assert!(parsed_uni.is_none(), "Unified slot must be nulled when only Standard/GCP grant exists");
            let std_grant = parsed_std.expect("Standard/GCP grant present");
            prop_assert_eq!(std_grant.track, track);
        }
    }

    #[test]
    fn prop_google_action_url_sanitizer_allows_only_https_google_domains(
        sub in "[a-z][a-z0-9-]{0,12}",
        path in "[a-zA-Z0-9/_-]{0,24}",
        evil_tld in prop_oneof![
            Just("evil.com"),
            Just("google.com.evil.com"),
            Just("notgoogle.com"),
            Just("localhost"),
        ],
        bad_scheme in prop_oneof![
            Just("http"),
            Just("javascript"),
            Just("file"),
            Just("data"),
            Just("vscode"),
        ],
    ) {
        let valid = format!("https://{}.google.com/{}", sub, path);
        let sanitized = sanitize_google_action_url(&valid);
        prop_assert!(sanitized.is_some(), "Valid Google HTTPS URL must pass: {}", valid);
        prop_assert!(sanitized.unwrap().starts_with("https://"));

        let spoofed = format!("https://{}/{}", evil_tld, path);
        prop_assert_eq!(sanitize_google_action_url(&spoofed), None);

        let bad_proto = format!("{}://{}.google.com/{}", bad_scheme, sub, path);
        prop_assert_eq!(sanitize_google_action_url(&bad_proto), None);

        let with_port = format!("https://{}.google.com:8443/{}", sub, path);
        prop_assert_eq!(sanitize_google_action_url(&with_port), None);

        let with_userinfo = format!("https://attacker@{}.google.com/{}", sub, path);
        prop_assert_eq!(sanitize_google_action_url(&with_userinfo), None);
    }
}
