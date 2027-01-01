//! End-to-End JSON CLI Contract, Secret Redaction & PKCE Loopback Tests (`ag-switcher-core`).
//!
//! Exercises the real compiled `ag-switcher-core` binary via `std::process::Command` (`shell: false`)
//! against isolated temporary vaults (`AG_SWITCHER_VAULT_DIR`).

use ag_switcher_core::domain::{GrantTrack, OAuthGrant};
use ag_switcher_core::vault::Vault;
use serde_json::Value;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::process::{Command, Output, Stdio};
use tempfile::tempdir;

fn core_bin() -> &'static str {
    env!("CARGO_BIN_EXE_ag-switcher-core")
}

fn run_cli(vault_dir: &Path, args: &[&str], stdin_data: Option<&str>) -> Output {
    let isolated_gemini = vault_dir.join("__isolated_gemini");
    let mut cmd = Command::new(core_bin());
    cmd.args(args)
        .env("AG_SWITCHER_VAULT_DIR", vault_dir)
        .env("AG_SWITCHER_GEMINI_DIR", &isolated_gemini)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    if stdin_data.is_some() {
        cmd.stdin(Stdio::piped());
    } else {
        cmd.stdin(Stdio::null());
    }

    let mut child = cmd.spawn().expect("spawn ag-switcher-core");
    if let Some(input) = stdin_data {
        if let Some(mut pipe) = child.stdin.take() {
            pipe.write_all(input.as_bytes()).expect("write stdin");
        }
    }
    child.wait_with_output().expect("wait ag-switcher-core")
}

fn parse_single_json_envelope(out: &Output) -> Value {
    let stdout = String::from_utf8_lossy(&out.stdout);
    let trimmed = stdout.trim();
    let lines: Vec<&str> = trimmed.lines().collect();
    assert_eq!(
        lines.len(),
        1,
        "Expected single-line JSON envelope on stdout, got {} lines: {:?} (stderr: {})",
        lines.len(),
        stdout,
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_str(lines[0]).expect("valid JSON ResponseEnvelope")
}

#[test]
fn cli_ping_list_backup_remove_and_redacted_account_views() {
    let tmp = tempdir().expect("tempdir");
    let vault_dir = tmp.path().join("Nguyễn Nam Vault");

    // 1. `ping --json` creates/reports the isolated vault path
    let ping_out = run_cli(&vault_dir, &["--json", "ping"], None);
    assert!(ping_out.status.success());
    let ping_json = parse_single_json_envelope(&ping_out);
    assert_eq!(ping_json["ok"], true);
    assert_eq!(ping_json["data"]["account_count"], 0);

    // 2. Seed 2 accounts directly in the isolated vault, then test `list`, `export-backup`, `remove`, `import-backup`
    let raw_refresh_a = "1//0gSUPER_SECRET_REFRESH_TOKEN_ALPHA_1234567890";
    let raw_access_a = "ya29.a0SUPER_SECRET_ACCESS_TOKEN_ALPHA_1234567890";
    let vault = Vault::open_at(vault_dir.clone()).expect("open vault");
    let (acc_a, _) = vault
        .upsert_grant(
            Some("alpha@example.com"),
            Some("Alpha Team".to_string()),
            Some("proj-alpha".to_string()),
            GrantTrack::Unified,
            OAuthGrant {
                access_token: raw_access_a.to_string(),
                refresh_token: raw_refresh_a.to_string(),
                expires_in: 3600,
                expires_at: 1_950_000_000,
                token_type: "Bearer".to_string(),
                id_token: None,
            },
            None,
            false,
        )
        .expect("seed alpha")
        .expect("alpha created");

    let list_out = run_cli(&vault_dir, &["--json", "list"], None);
    assert!(list_out.status.success());
    let list_raw = String::from_utf8_lossy(&list_out.stdout);
    assert!(
        !list_raw.contains(raw_refresh_a) && !list_raw.contains(raw_access_a),
        "ZERO-SECRET INVARIANT VIOLATION: list --json leaked raw OAuth token"
    );
    let list_json = parse_single_json_envelope(&list_out);
    assert_eq!(list_json["ok"], true);
    assert_eq!(
        list_json["data"]["accounts"].as_array().map(Vec::len),
        Some(1)
    );
    assert_eq!(
        list_json["data"]["accounts"][0]["email"],
        "alpha@example.com"
    );

    // 3. `recommend-fallback --json` & `conv-catalog --json` return valid single-line envelopes
    let rec_out = run_cli(
        &vault_dir,
        &[
            "--json",
            "recommend-fallback",
            "--pool",
            "gemini",
            "--threshold",
            "5",
        ],
        None,
    );
    assert!(rec_out.status.success());
    let rec_json = parse_single_json_envelope(&rec_out);
    assert_eq!(rec_json["ok"], true);
    assert_eq!(rec_json["data"]["should_switch"], false);

    // 4. `export-backup --json --out <path>` -> `remove --json --id <id>` -> `import-backup --json --in <path>`
    let backup_file = tmp.path().join("backups").join("portable-vault.json");
    let backup_str = backup_file.to_string_lossy().into_owned();
    let exp_out = run_cli(
        &vault_dir,
        &["--json", "export-backup", "--out", &backup_str],
        None,
    );
    assert!(exp_out.status.success());
    let exp_json = parse_single_json_envelope(&exp_out);
    assert_eq!(exp_json["ok"], true);
    assert_eq!(exp_json["data"]["count"], 1);
    assert!(backup_file.is_file());

    let rem_out = run_cli(&vault_dir, &["--json", "remove", "--id", &acc_a.id], None);
    assert!(rem_out.status.success());
    assert_eq!(
        parse_single_json_envelope(&rem_out)["data"]["removed"],
        true
    );
    assert!(
        !vault.suppressed_fingerprints().is_empty(),
        "Tombstone digest must be recorded on remove"
    );

    let vault_dir_restored = tmp.path().join("restored-vault");
    let imp_out = run_cli(
        &vault_dir_restored,
        &["--json", "import-backup", "--in", &backup_str],
        None,
    );
    assert!(imp_out.status.success());
    let imp_json = parse_single_json_envelope(&imp_out);
    assert_eq!(imp_json["ok"], true);
    assert_eq!(imp_json["data"]["imported"], 1);
}

#[test]
fn cli_error_envelopes_and_stdin_secret_redaction_never_leak_credentials() {
    let tmp = tempdir().expect("tempdir");
    let vault_dir = tmp.path().join("err-vault");

    // 1. Unknown command -> structured UNKNOWN_COMMAND envelope + non-zero exit
    let unk = run_cli(&vault_dir, &["--json", "non-existent-subcommand"], None);
    assert!(!unk.status.success());
    let unk_json = parse_single_json_envelope(&unk);
    assert_eq!(unk_json["ok"], false);
    assert_eq!(unk_json["error"]["code"], "UNKNOWN_COMMAND");

    // 2. Missing account on `copy-token` -> ACCOUNT_NOT_FOUND
    let miss = run_cli(
        &vault_dir,
        &["--json", "copy-token", "--id", "missing-id-01"],
        None,
    );
    assert!(!miss.status.success());
    let miss_json = parse_single_json_envelope(&miss);
    assert_eq!(miss_json["ok"], false);
    assert_eq!(miss_json["error"]["code"], "ACCOUNT_NOT_FOUND");

    // 3. `add-token` over stdin with a short-lived `ya29.` access token -> rejected offline with redacted error!
    let embedded_secret = "ya29.a0AfH6SMC_SENSITIVE_LEAK_PROBE_9876543210abcdef";
    let bad_stdin = format!("{{\"token_input\":\"{}\"}}", embedded_secret);
    let add_out = run_cli(&vault_dir, &["--json", "add-token"], Some(&bad_stdin));
    assert!(!add_out.status.success());
    let stdout_str = String::from_utf8_lossy(&add_out.stdout);
    let stderr_str = String::from_utf8_lossy(&add_out.stderr);
    assert!(!stdout_str.contains(embedded_secret));
    assert!(!stderr_str.contains(embedded_secret));
    let add_json = parse_single_json_envelope(&add_out);
    assert_eq!(add_json["ok"], false);
    assert_eq!(add_json["error"]["code"], "INVALID_TOKEN");
}

#[test]
fn cli_oauth_login_streams_ndjson_pkce_auth_url_and_rejects_csrf_state_mismatch() {
    let tmp = tempdir().expect("tempdir");
    let vault_dir = tmp.path().join("oauth-vault");
    let gemini_dir = tmp.path().join("oauth-gemini");

    let mut child = Command::new(core_bin())
        .args(["--json", "oauth-login", "--channel", "unified"])
        .env("AG_SWITCHER_VAULT_DIR", &vault_dir)
        .env("AG_SWITCHER_GEMINI_DIR", &gemini_dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn oauth-login");

    let stdout = child.stdout.take().expect("child stdout");
    let mut reader = BufReader::new(stdout);

    // Line 1 MUST be immediate NDJSON `auth_url` event bound strictly to 127.0.0.1 with PKCE S256
    let mut line_1 = String::new();
    reader.read_line(&mut line_1).expect("read auth_url event");
    let evt: Value = serde_json::from_str(line_1.trim()).expect("parse auth_url event");
    assert_eq!(evt["event"], "auth_url");
    assert_eq!(evt["channel"], "unified");
    let auth_url = evt["auth_url"].as_str().expect("auth_url string");
    let redirect_uri = evt["redirect_uri"].as_str().expect("redirect_uri string");
    let state = evt["state"].as_str().expect("csrf state string");

    assert!(
        auth_url.contains("code_challenge_method=S256"),
        "PKCE S256 required"
    );
    assert!(
        redirect_uri.starts_with("http://127.0.0.1:"),
        "OAuth loopback listener must bind strictly to 127.0.0.1, got {}",
        redirect_uri
    );
    assert!(state.len() >= 16);

    // Hit loopback listener directly with a mismatched CSRF `state` -> 400 Bad Request + OAUTH_FAILED envelope!
    let host_port = redirect_uri
        .trim_start_matches("http://")
        .split('/')
        .next()
        .expect("127.0.0.1:port");
    let mut stream = TcpStream::connect(host_port).expect("connect oauth loopback");
    write!(
        stream,
        "GET /oauth-callback?code=fake_code_123&state=wrong_tampered_state HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n\r\n",
        host_port
    )
    .expect("send forged callback");
    let mut http_resp = String::new();
    let _ = stream.read_to_string(&mut http_resp);
    assert!(
        http_resp.starts_with("HTTP/1.1 400"),
        "Expected HTTP 400 on CSRF state mismatch, got: {}",
        http_resp
    );

    let mut line_2 = String::new();
    reader
        .read_line(&mut line_2)
        .expect("read final error envelope");
    let status = child.wait().expect("wait oauth-login exit");
    assert!(!status.success());

    let final_env: Value = serde_json::from_str(line_2.trim()).expect("parse final envelope");
    assert_eq!(final_env["ok"], false);
    assert_eq!(final_env["error"]["code"], "OAUTH_FAILED");
}

#[test]
fn cli_recommend_fallback_supports_live_active_pct_and_rejects_malformed_arg() {
    let tmp = tempdir().expect("tempdir");
    let vault_dir = tmp.path().join("policy-cli-vault");
    let archive_path = tmp.path().join("policy-seed.json");
    let now = chrono::Utc::now().timestamp();

    let archive = serde_json::json!({
        "magic": "ag-account-switcher-archive-v2",
        "exported_at": now,
        "profiles": [
            {
                "id": "acc-active",
                "email": "active@example.com",
                "preferred_track": "unified",
                "grants": {
                    "unified": {
                        "access_token": "ya29.mock_act",
                        "refresh_token": "1//0gMockRefreshActive1111111111",
                        "expires_in": 3600,
                        "expires_at": now + 3600,
                        "token_type": "Bearer"
                    }
                },
                "quota": {
                    "subscription_tier": "Google AI Pro",
                    "last_updated": now - 120,
                    "is_forbidden": false,
                    "models": [],
                    "groups": [{
                        "display_name": "Gemini",
                        "buckets": [
                            { "bucket_id": "g-5h", "window": "5h", "remaining_fraction": 0.42 },
                            { "bucket_id": "g-7d", "window": "7d", "remaining_fraction": 0.85 }
                        ]
                    }]
                },
                "disabled": false,
                "banned": false,
                "validation_blocked": false,
                "created_at": now,
                "last_used": now
            },
            {
                "id": "acc-standby",
                "email": "standby@example.com",
                "preferred_track": "unified",
                "grants": {
                    "unified": {
                        "access_token": "ya29.mock_stb",
                        "refresh_token": "1//0gMockRefreshStandby222222222",
                        "expires_in": 3600,
                        "expires_at": now + 3600,
                        "token_type": "Bearer"
                    }
                },
                "quota": {
                    "subscription_tier": "Google AI Ultra",
                    "last_updated": now - 30,
                    "is_forbidden": false,
                    "models": [],
                    "groups": [{
                        "display_name": "Gemini",
                        "buckets": [
                            { "bucket_id": "g-5h", "window": "5h", "remaining_fraction": 0.88 },
                            { "bucket_id": "g-7d", "window": "7d", "remaining_fraction": 0.92 }
                        ]
                    }]
                },
                "disabled": false,
                "banned": false,
                "validation_blocked": false,
                "created_at": now,
                "last_used": now
            }
        ]
    });
    std::fs::write(&archive_path, serde_json::to_vec_pretty(&archive).unwrap()).unwrap();

    let imp = run_cli(
        &vault_dir,
        &[
            "--json",
            "import-backup",
            "--in",
            archive_path.to_str().unwrap(),
        ],
        None,
    );
    assert!(imp.status.success());

    // 1. Without --active-pct: cached 42% > 10% threshold -> should_switch = false
    let stale_res = run_cli(
        &vault_dir,
        &[
            "--json",
            "recommend-fallback",
            "--exclude",
            "acc-active",
            "--pool",
            "gemini",
            "--threshold",
            "10",
            "--min-gain",
            "10",
        ],
        None,
    );
    assert!(stale_res.status.success());
    let stale_env = parse_single_json_envelope(&stale_res);
    assert_eq!(stale_env["ok"], true);
    assert_eq!(stale_env["data"]["should_switch"], false);
    assert_eq!(stale_env["data"]["active_pct"], 42);

    // 2. With --active-pct 4: overrides stale 42% disk snapshot -> recommends acc-standby (88%)
    let live_res = run_cli(
        &vault_dir,
        &[
            "--json",
            "recommend-fallback",
            "--exclude",
            "acc-active",
            "--pool",
            "gemini",
            "--threshold",
            "10",
            "--min-gain",
            "10",
            "--active-pct",
            "4",
        ],
        None,
    );
    assert!(live_res.status.success());
    let live_env = parse_single_json_envelope(&live_res);
    assert_eq!(live_env["ok"], true);
    assert_eq!(live_env["data"]["should_switch"], true);
    assert_eq!(live_env["data"]["active_pct"], 4);
    assert_eq!(live_env["data"]["candidate_id"], "acc-standby");
    assert_eq!(live_env["data"]["candidate_pct"], 88);

    // 3. Malformed --active-pct -> structured INVALID_ARGS envelope
    let bad_res = run_cli(
        &vault_dir,
        &[
            "--json",
            "recommend-fallback",
            "--active-pct",
            "not_a_number",
        ],
        None,
    );
    assert!(!bad_res.status.success());
    let bad_env = parse_single_json_envelope(&bad_res);
    assert_eq!(bad_env["ok"], false);
    assert_eq!(bad_env["error"]["code"], "INVALID_ARGS");
}

#[test]
fn cli_ping_ensure_cli_shared_server_provisions_isolated_home_without_clobbering_user_choice() {
    let tmp = tempdir().expect("tempdir");
    let fake_gemini = tmp.path().join("isolated-gemini");
    let vault_dir = tmp.path().join("isolated-vault");
    std::fs::create_dir_all(&fake_gemini).expect("create fake_gemini");

    let run_isolated_ping = |extra_args: &[&str]| -> Output {
        let mut cmd = Command::new(core_bin());
        cmd.arg("--json")
            .arg("ping")
            .args(extra_args)
            .env("AG_SWITCHER_VAULT_DIR", &vault_dir)
            .env("AG_SWITCHER_GEMINI_DIR", &fake_gemini)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        cmd.output().expect("run isolated ping")
    };

    let settings_file = fake_gemini.join("antigravity-cli").join("settings.json");

    // 1. Plain `ping` does NOT touch `.gemini/antigravity-cli/settings.json`
    let plain_out = run_isolated_ping(&[]);
    assert!(plain_out.status.success());
    assert!(!settings_file.exists());

    // 2. `ping --ensure-cli-shared-server` provisions `{"sharedServer": "auto-start"}` cleanly
    let ensure_out = run_isolated_ping(&["--ensure-cli-shared-server"]);
    assert!(ensure_out.status.success());
    let env = parse_single_json_envelope(&ensure_out);
    assert_eq!(env["ok"], true);
    let doc: Value =
        serde_json::from_str(&std::fs::read_to_string(&settings_file).expect("read settings"))
            .expect("valid settings json");
    assert_eq!(doc["sharedServer"], "auto-start");

    // 3. Explicit user `"sharedServer": "off"` is never overwritten
    std::fs::write(
        &settings_file,
        r#"{"sharedServer":"off","colorScheme":"dark"}"#,
    )
    .expect("seed user override");
    let ensure_again = run_isolated_ping(&["--ensure-cli-shared-server"]);
    assert!(ensure_again.status.success());
    let doc_after: Value =
        serde_json::from_str(&std::fs::read_to_string(&settings_file).expect("read settings"))
            .expect("valid settings json");
    assert_eq!(doc_after["sharedServer"], "off");
    assert_eq!(doc_after["colorScheme"], "dark");
}
