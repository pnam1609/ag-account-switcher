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
    let isolated_sandbox = vault_dir.join("__sandbox");
    let mut cmd = Command::new(core_bin());
    cmd.args(args)
        .env("AG_SWITCHER_VAULT_DIR", vault_dir)
        .env("AG_SWITCHER_GEMINI_DIR", &isolated_gemini)
        .env("AG_SWITCHER_SANDBOX_ROOT", &isolated_sandbox)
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
            // Child may exit early on INVALID_ARGS / >1 MiB limit, causing BrokenPipe.
            let _ = pipe.write_all(input.as_bytes());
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

    // 4. `export-backup --json --out <path>` (passphrase via stdin) -> `remove --json --id <id>` -> `import-backup --json --in <path>`
    let backup_file = tmp.path().join("backups").join("portable-vault.json");
    let backup_str = backup_file.to_string_lossy().into_owned();
    let pass_stdin = r#"{"passphrase":"StrongBackupPassphrase!2027"}"#;
    let exp_out = run_cli(
        &vault_dir,
        &["--json", "export-backup", "--out", &backup_str],
        Some(pass_stdin),
    );
    assert!(
        exp_out.status.success(),
        "export-backup failed: stdout={} stderr={}",
        String::from_utf8_lossy(&exp_out.stdout),
        String::from_utf8_lossy(&exp_out.stderr)
    );
    let exp_json = parse_single_json_envelope(&exp_out);
    assert_eq!(exp_json["ok"], true);
    assert_eq!(exp_json["data"]["count"], 1);
    assert_eq!(exp_json["data"]["encrypted"], true);
    assert!(backup_file.is_file());

    // ZERO plaintext tokens in exported encrypted backup file on disk
    let backup_raw = std::fs::read_to_string(&backup_file).expect("read backup file");
    assert!(backup_raw.contains("ag-account-switcher-archive-v3-encrypted"));
    assert!(backup_raw.contains("agsv3p:"));
    assert!(
        !backup_raw.contains(raw_refresh_a)
            && !backup_raw.contains(raw_access_a)
            && !backup_raw.contains("1//")
            && !backup_raw.contains("ya29."),
        "ZERO-SECRET INVARIANT VIOLATION: export-backup wrote plaintext token to disk!"
    );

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

    // Importing v3 encrypted backup without stdin passphrase -> PASSPHRASE_REQUIRED
    let vault_dir_restored = tmp.path().join("restored-vault");
    let imp_missing_pass = run_cli(
        &vault_dir_restored,
        &["--json", "import-backup", "--in", &backup_str],
        None,
    );
    assert!(!imp_missing_pass.status.success());
    let imp_missing_json = parse_single_json_envelope(&imp_missing_pass);
    assert_eq!(imp_missing_json["ok"], false);
    assert_eq!(imp_missing_json["error"]["code"], "PASSPHRASE_REQUIRED");

    // Importing v3 encrypted backup with matching passphrase over stdin -> restores cleanly!
    let imp_out = run_cli(
        &vault_dir_restored,
        &["--json", "import-backup", "--in", &backup_str],
        Some(pass_stdin),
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
    let sandbox_dir = tmp.path().join("oauth-sandbox");

    let mut child = Command::new(core_bin())
        .args(["--json", "oauth-login", "--channel", "unified"])
        .env("AG_SWITCHER_VAULT_DIR", &vault_dir)
        .env("AG_SWITCHER_GEMINI_DIR", &gemini_dir)
        .env("AG_SWITCHER_SANDBOX_ROOT", &sandbox_dir)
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
    let sandbox_dir = tmp.path().join("isolated-sandbox");
    std::fs::create_dir_all(&fake_gemini).expect("create fake_gemini");

    let run_isolated_ping = |extra_args: &[&str]| -> Output {
        let mut cmd = Command::new(core_bin());
        cmd.arg("--json")
            .arg("ping")
            .args(extra_args)
            .env("AG_SWITCHER_VAULT_DIR", &vault_dir)
            .env("AG_SWITCHER_GEMINI_DIR", &fake_gemini)
            .env("AG_SWITCHER_SANDBOX_ROOT", &sandbox_dir)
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

#[test]
fn cli_sandbox_root_isolates_vault_keyring_clipboard_vscdb_runtime_and_loopback_google() {
    use std::net::TcpListener;
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    };
    use std::thread;
    use std::time::Duration;

    let tmp = tempdir().expect("tempdir");
    let sandbox_root = tmp.path().join("hermetic-e2e-sandbox");
    std::fs::create_dir_all(&sandbox_root).expect("create sandbox root");

    // Spin up a lightweight 127.0.0.1:0 loopback mock Google OAuth + CloudCode HTTP server
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback mock google");
    listener
        .set_nonblocking(true)
        .expect("set nonblocking listener");
    let addr = listener.local_addr().expect("local addr");
    let base_url = format!("http://127.0.0.1:{}", addr.port());
    let stop_flag = Arc::new(AtomicBool::new(false));
    let stop_bg = stop_flag.clone();

    let server_handle = thread::spawn(move || {
        while !stop_bg.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    let _ = stream.set_nonblocking(false);
                    let _ = stream.set_read_timeout(Some(Duration::from_millis(2_000)));
                    let mut raw_bytes = Vec::with_capacity(4096);
                    let mut chunk = [0u8; 2048];
                    let mut expected_total = None;
                    loop {
                        match stream.read(&mut chunk) {
                            Ok(0) => break,
                            Ok(n) => {
                                raw_bytes.extend_from_slice(&chunk[..n]);
                                if expected_total.is_none() {
                                    let text_so_far = String::from_utf8_lossy(&raw_bytes);
                                    if let Some(hdr_end) = text_so_far.find("\r\n\r\n") {
                                        let hdrs = &text_so_far[..hdr_end];
                                        let content_len = hdrs
                                            .lines()
                                            .find_map(|l| {
                                                let lower = l.to_ascii_lowercase();
                                                lower
                                                    .strip_prefix("content-length:")
                                                    .and_then(|v| v.trim().parse::<usize>().ok())
                                            })
                                            .unwrap_or(0);
                                        expected_total = Some(hdr_end + 4 + content_len);
                                    }
                                }
                                if let Some(total) = expected_total {
                                    if raw_bytes.len() >= total {
                                        break;
                                    }
                                }
                            }
                            Err(_) => break,
                        }
                    }
                    let req = String::from_utf8_lossy(&raw_bytes);
                    let first_line = req.lines().next().unwrap_or("");
                    let is_beta = req.contains("1%2F%2F0gSandboxBetaRefresh222222222")
                        || req.contains("1//0gSandboxBetaRefresh222222222")
                        || req.contains("ya29.sb_beta_access");

                    let (status, body) = if first_line.starts_with("POST /token ") {
                        if is_beta {
                            (
                                "200 OK",
                                r#"{"access_token":"ya29.sb_beta_access","refresh_token":"1//0gSandboxBetaRefresh222222222","expires_in":3600,"token_type":"Bearer"}"#.to_string(),
                            )
                        } else {
                            (
                                "200 OK",
                                r#"{"access_token":"ya29.sb_alpha_access","refresh_token":"1//0gSandboxAlphaRefresh111111111","expires_in":3600,"token_type":"Bearer"}"#.to_string(),
                            )
                        }
                    } else if first_line.starts_with("GET /oauth2/v2/userinfo") {
                        if is_beta {
                            (
                                "200 OK",
                                r#"{"email":"sb.beta@corp.example","name":"Sandbox Beta"}"#
                                    .to_string(),
                            )
                        } else {
                            (
                                "200 OK",
                                r#"{"email":"sb.alpha@corp.example","name":"Sandbox Alpha"}"#
                                    .to_string(),
                            )
                        }
                    } else if first_line.starts_with("POST /v1internal:loadCodeAssist") {
                        (
                            "200 OK",
                            r#"{"cloudaicompanionProject":"sb-proj","paidTier":{"name":"Google AI Pro"}}"#
                                .to_string(),
                        )
                    } else if first_line.starts_with("POST /v1internal:retrieveUserQuotaSummary") {
                        (
                            "200 OK",
                            r#"{"groups":[{"displayName":"Gemini","buckets":[{"bucketId":"g-5h","window":"5h","remainingFraction":0.91},{"bucketId":"g-7d","window":"7d","remainingFraction":0.87}]}]}"#
                                .to_string(),
                        )
                    } else {
                        ("200 OK", r#"{"models":[]}"#.to_string())
                    };

                    let resp = format!(
                        "HTTP/1.1 {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        status,
                        body.len(),
                        body
                    );
                    let _ = stream.write_all(resp.as_bytes());
                }
                Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(15));
                }
                Err(_) => break,
            }
        }
    });

    let run_sandboxed = |args: &[&str], stdin_data: Option<&str>| -> Output {
        let mut cmd = Command::new(core_bin());
        cmd.args(args)
            .env_remove("AG_SWITCHER_VAULT_DIR")
            .env("AG_SWITCHER_SANDBOX_ROOT", &sandbox_root)
            .env("AG_SWITCHER_TEST_GOOGLE_BASE_URL", &base_url)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if stdin_data.is_some() {
            cmd.stdin(Stdio::piped());
        } else {
            cmd.stdin(Stdio::null());
        }
        let mut child = cmd.spawn().expect("spawn sandboxed core");
        if let Some(s) = stdin_data {
            if let Some(mut pipe) = child.stdin.take() {
                pipe.write_all(s.as_bytes()).expect("write stdin");
            }
        }
        child.wait_with_output().expect("wait sandboxed core")
    };

    // 1. Add Alpha & Beta via `add-token` against the loopback mock Google server
    let add_alpha = run_sandboxed(
        &["--json", "add-token"],
        Some(r#"{"token_input":"1//0gSandboxAlphaRefresh111111111"}"#),
    );
    assert!(
        add_alpha.status.success(),
        "add-token alpha failed: {}",
        String::from_utf8_lossy(&add_alpha.stdout)
    );
    let alpha_env = parse_single_json_envelope(&add_alpha);
    let alpha_id = alpha_env["data"]["account"]["id"]
        .as_str()
        .expect("alpha id")
        .to_string();
    assert_eq!(
        alpha_env["data"]["account"]["email"],
        "sb.alpha@corp.example"
    );
    assert!(
        sandbox_root.join("vault").join("index.json").is_file(),
        "Vault must be confined under <sandbox>/vault"
    );

    let add_beta = run_sandboxed(
        &["--json", "add-token"],
        Some(r#"{"token_input":"1//0gSandboxBetaRefresh222222222"}"#),
    );
    assert!(add_beta.status.success());
    let beta_id = parse_single_json_envelope(&add_beta)["data"]["account"]["id"]
        .as_str()
        .expect("beta id")
        .to_string();

    // 2. `copy-token` writes exclusively to `<sandbox>/clipboard.txt` (never host OS clipboard)
    let copy_out = run_sandboxed(&["--json", "copy-token", "--id", &alpha_id], None);
    assert!(copy_out.status.success());
    let clip_text =
        std::fs::read_to_string(sandbox_root.join("clipboard.txt")).expect("sandbox clipboard.txt");
    assert_eq!(clip_text, "1//0gSandboxAlphaRefresh111111111");

    // 3. Pre-create empty Desktop & IDE `state.vscdb` files inside `<sandbox>/appdata`, switch to Alpha
    //    while both stopped so bundled `rusqlite` initializes both DBs, then mark IDE running + WSL active
    //    and switch to Beta -> verifies offline-only `state.vscdb` guard + file-keyring + WSL sandbox sync!
    let desktop_db = sandbox_root
        .join("appdata")
        .join("Antigravity")
        .join("User")
        .join("globalStorage")
        .join("state.vscdb");
    let ide_db = sandbox_root
        .join("appdata")
        .join("Antigravity IDE")
        .join("User")
        .join("globalStorage")
        .join("state.vscdb");
    std::fs::create_dir_all(desktop_db.parent().unwrap()).unwrap();
    std::fs::create_dir_all(ide_db.parent().unwrap()).unwrap();
    std::fs::write(&desktop_db, b"").unwrap();
    std::fs::write(&ide_db, b"").unwrap();

    std::fs::write(
        sandbox_root.join("runtime-state.json"),
        r#"{"ide_running":false,"classic_running":false,"agy_cli_active":false}"#,
    )
    .unwrap();
    let sw_alpha = run_sandboxed(&["--json", "switch", "--id", &alpha_id], None);
    assert!(sw_alpha.status.success());
    let _ = std::fs::remove_file(desktop_db.with_extension("vscdb.backup"));
    let _ = std::fs::remove_file(ide_db.with_extension("vscdb.backup"));
    let ide_bytes_before = std::fs::read(&ide_db).expect("read seeded ide state.vscdb");
    assert!(
        String::from_utf8_lossy(&ide_bytes_before).contains("sb.alpha@corp.example"),
        "Initial offline switch must populate IDE state.vscdb"
    );

    // Mark IDE running, Desktop stopped, and WSL distro active -> switch to Beta with `--sync-wsl`
    std::fs::write(
        sandbox_root.join("runtime-state.json"),
        r#"{"ide_running":true,"classic_running":false,"agy_cli_active":false,"wsl_active_distro":"Ubuntu-24.04"}"#,
    )
    .unwrap();
    let sw_beta = run_sandboxed(&["--json", "switch", "--id", &beta_id, "--sync-wsl"], None);
    assert!(sw_beta.status.success());

    // Running IDE state.vscdb MUST remain byte-for-byte untouched while stopped Desktop state.vscdb updates + backs up
    let ide_bytes_after = std::fs::read(&ide_db).unwrap();
    assert_eq!(
        ide_bytes_before, ide_bytes_after,
        "Running IDE state.vscdb must NEVER be mutated while ide_running=true"
    );
    assert!(!ide_db.with_extension("vscdb.backup").exists());
    assert!(desktop_db.with_extension("vscdb.backup").is_file());
    let desktop_bytes_after = std::fs::read(&desktop_db).unwrap();
    assert!(String::from_utf8_lossy(&desktop_bytes_after).contains("sb.beta@corp.example"));

    // File-backed keyring & sandbox WSL home received Beta's credentials
    assert!(sandbox_root.join("keyring").is_dir());
    let wsl_accounts = std::fs::read_to_string(
        sandbox_root
            .join("wsl-home")
            .join(".gemini")
            .join("google_accounts.json"),
    )
    .expect("sandbox wsl google_accounts.json");
    assert!(wsl_accounts.contains("sb.beta@corp.example"));

    // 4. `agy_cli_active: true` MUST fail-close `--auto` switch without changing active account
    std::fs::write(
        sandbox_root.join("runtime-state.json"),
        r#"{"ide_running":true,"classic_running":false,"agy_cli_active":true}"#,
    )
    .unwrap();
    let auto_blocked = run_sandboxed(&["--json", "switch", "--id", &alpha_id, "--auto"], None);
    assert!(!auto_blocked.status.success());
    let blocked_env = parse_single_json_envelope(&auto_blocked);
    assert_eq!(blocked_env["ok"], false);
    assert_eq!(blocked_env["error"]["code"], "SWITCH_FAILED");
    assert!(
        blocked_env["error"]["message"]
            .as_str()
            .unwrap_or_default()
            .contains("Auto-switch aborted"),
        "Expected fail-closed CLI message, got: {:?}",
        blocked_env["error"]
    );

    stop_flag.store(true, Ordering::Relaxed);
    let _ = server_handle.join();
}

#[test]
fn cli_help_documents_all_15_subcommands_and_redacts_all_secret_families() {
    let tmp = tempdir().expect("tempdir");
    let help = run_cli(tmp.path(), &["--help"], None);
    assert!(help.status.success());
    let help_text = String::from_utf8_lossy(&help.stdout);

    for cmd in [
        "ping",
        "status",
        "hub-status",
        "recommend-fallback",
        "conv-catalog",
        "list",
        "remove",
        "copy-token",
        "oauth-login",
        "add-token",
        "capture",
        "switch",
        "quota",
        "export-backup",
        "import-backup",
    ] {
        assert!(
            help_text.contains(cmd),
            "--help output must document subcommand '{}'",
            cmd
        );
    }

    let sample = "err ya29.a0AfH6SMBx1234567890 1//0gRefresh9876543210 eyJhbGciOi.eyJzdWIiOi.sig \
                  GOCSPX-secretClientKey12345 AIzaSyD1234567890abcdefghijklmnop \
                  refresh_token=tok_abc_123 csrf_token=csrf_xyz_999 api_key=key_val_777";
    let redacted = ag_switcher_core::utils::redact::redact_secrets(sample);
    for raw in [
        "a0AfH6SMBx1234567890",
        "0gRefresh9876543210",
        "eyJzdWIiOi",
        "secretClientKey12345",
        "SyD1234567890abcdefghijklmnop",
        "tok_abc_123",
        "csrf_xyz_999",
        "key_val_777",
    ] {
        assert!(
            !redacted.contains(raw),
            "Redacted output leaked '{}': {}",
            raw,
            redacted
        );
    }
}

#[test]
fn cli_rejects_refresh_token_argv_and_oversized_stdin_without_leaking_secret() {
    let tmp = tempdir().expect("tempdir");
    let vault_dir = tmp.path().join("sec-cli-vault");

    // 1. `--refresh-token <secret>` rejected explicitly with INVALID_ARGS and zero secret echo
    let secret_space = "1//0gArgvSecretSpaceProbe999999";
    let out_space = run_cli(
        &vault_dir,
        &["--json", "add-token", "--refresh-token", secret_space],
        None,
    );
    assert!(!out_space.status.success());
    assert!(!String::from_utf8_lossy(&out_space.stdout).contains(secret_space));
    assert!(!String::from_utf8_lossy(&out_space.stderr).contains(secret_space));
    let env_space = parse_single_json_envelope(&out_space);
    assert_eq!(env_space["ok"], false);
    assert_eq!(env_space["error"]["code"], "INVALID_ARGS");
    assert!(env_space["error"]["message"]
        .as_str()
        .unwrap_or_default()
        .contains("stdin"));

    // 2. `--refresh-token=<secret>` rejected explicitly with INVALID_ARGS and zero secret echo
    let secret_eq = "1//0gArgvSecretEqualsProbe888888";
    let eq_arg = format!("--refresh-token={}", secret_eq);
    let out_eq = run_cli(&vault_dir, &["--json", "add-token", &eq_arg], None);
    assert!(!out_eq.status.success());
    assert!(!String::from_utf8_lossy(&out_eq.stdout).contains(secret_eq));
    assert!(!String::from_utf8_lossy(&out_eq.stderr).contains(secret_eq));
    let env_eq = parse_single_json_envelope(&out_eq);
    assert_eq!(env_eq["ok"], false);
    assert_eq!(env_eq["error"]["code"], "INVALID_ARGS");

    // 3. Oversized stdin (> 1 MiB) rejected cleanly with INVALID_ARGS
    let huge_stdin = "a".repeat(1_048_577);
    let out_huge = run_cli(&vault_dir, &["--json", "add-token"], Some(&huge_stdin));
    assert!(!out_huge.status.success());
    let env_huge = parse_single_json_envelope(&out_huge);
    assert_eq!(env_huge["ok"], false);
    assert_eq!(env_huge["error"]["code"], "INVALID_ARGS");
    assert!(env_huge["error"]["message"]
        .as_str()
        .unwrap_or_default()
        .contains("1 MiB"));
}

#[test]
fn cli_flag_parsing_prevents_flag_swallowing_validates_bounds_and_creates_sandbox_clipboard_dir() {
    let tmp = tempdir().expect("tempdir");
    let vault_dir = tmp.path().join("flags-vault");

    // 1. Missing flag values must NEVER be treated as positional IDs or file paths
    for args in [
        vec!["--json", "remove", "--id"],
        vec!["--json", "remove", "--id="],
        vec!["--json", "switch", "--id"],
        vec!["--json", "switch", "--id", "acc-1", "--targets", "ide"],
        vec!["--json", "switch", "--id", "acc-1", "--targets=classic"],
        vec!["--json", "copy-token", "--id"],
        vec!["--json", "export-backup", "--out"],
        vec!["--json", "import-backup", "--in"],
        vec!["--json", "quota", "--id"],
        vec!["--json", "oauth-login", "--account-id"],
        vec!["--json", "add-token", "--account-id"],
        vec!["--json", "add-token", "--email"],
        vec!["--json", "hub-status", "--workspace"],
        vec!["--json", "recommend-fallback", "--exclude"],
        vec!["--json", "recommend-fallback", "--pool"],
        vec!["--json", "recommend-fallback", "--threshold", "abc"],
        vec!["--json", "recommend-fallback", "--min-gain", "xyz"],
        vec![
            "--json",
            "recommend-fallback",
            "--threshold",
            "--min-gain",
            "10",
        ],
        vec![
            "--json",
            "recommend-fallback",
            "--active-pct",
            "--pool",
            "gemini",
        ],
    ] {
        let out = run_cli(&vault_dir, &args, None);
        assert!(!out.status.success(), "Expected failure for {:?}", args);
        let env = parse_single_json_envelope(&out);
        assert_eq!(env["ok"], false, "Expected ok=false for {:?}", args);
        assert_eq!(
            env["error"]["code"], "INVALID_ARGS",
            "Expected INVALID_ARGS for {:?}, got {:?}",
            args, env
        );
    }

    // 2. Clamped negative / >100 `--threshold` and `--min-gain` with `--flag=value` syntax succeed
    let clamped = run_cli(
        &vault_dir,
        &[
            "--json",
            "recommend-fallback",
            "--threshold=-5",
            "--min-gain=250",
        ],
        None,
    );
    assert!(clamped.status.success());
    assert_eq!(parse_single_json_envelope(&clamped)["ok"], true);

    // 3. Seed an account -> `copy-token` creates missing sandbox root dir -> `remove --id=<id>` succeeds
    let vault = Vault::open_at(vault_dir.clone()).expect("open vault");
    let (acc, _) = vault
        .upsert_grant(
            Some("flags@example.com"),
            None,
            None,
            GrantTrack::Unified,
            OAuthGrant {
                access_token: "ya29.flags_acc".to_string(),
                refresh_token: "1//0g_flags_refresh_secret".to_string(),
                expires_in: 3600,
                expires_at: 1_950_000_000,
                token_type: "Bearer".to_string(),
                id_token: None,
            },
            None,
            false,
        )
        .expect("seed")
        .expect("created");

    let uncreated_sandbox = vault_dir.join("__sandbox");
    assert!(!uncreated_sandbox.exists());
    let copy_out = run_cli(&vault_dir, &["--json", "copy-token", "--id", &acc.id], None);
    assert!(copy_out.status.success());
    assert_eq!(
        std::fs::read_to_string(uncreated_sandbox.join("clipboard.txt")).unwrap(),
        "1//0g_flags_refresh_secret"
    );

    let id_eq = format!("--id={}", acc.id);
    let rem_out = run_cli(&vault_dir, &["--json", "remove", &id_eq], None);
    assert!(rem_out.status.success());
    assert_eq!(
        parse_single_json_envelope(&rem_out)["data"]["removed"],
        true
    );

    // 4. `quota --passive` flag validation & empty-vault success
    let q_passive = run_cli(
        &vault_dir,
        &[
            "--json",
            "quota",
            "--passive",
            "--poll-interval",
            "60",
            "--threshold",
            "10",
        ],
        None,
    );
    assert!(q_passive.status.success());
    let q_env = parse_single_json_envelope(&q_passive);
    assert_eq!(q_env["ok"], true);
    assert_eq!(q_env["data"]["results"].as_array().map(Vec::len), Some(0));

    for bad_quota_args in [
        vec!["--json", "quota", "--unknown-flag"],
        vec!["--json", "quota", "--poll-interval", "not-a-num"],
        vec!["--json", "quota", "--threshold", "bad"],
    ] {
        let bad_q = run_cli(&vault_dir, &bad_quota_args, None);
        assert!(!bad_q.status.success());
        let bad_env = parse_single_json_envelope(&bad_q);
        assert_eq!(bad_env["ok"], false);
        assert_eq!(bad_env["error"]["code"], "INVALID_ARGS");
    }
}

#[test]
fn cli_encrypted_backup_passphrase_security_contracts_and_aad_tamper_rejection() {
    let tmp = tempdir().expect("tempdir");
    let vault_dir = tmp.path().join("enc-backup-cli-vault");
    let vault = Vault::open_at(vault_dir.clone()).expect("open vault");
    let (acc, _) = vault
        .upsert_grant(
            Some("sec.backup@example.com"),
            Some("Sec Backup".to_string()),
            None,
            GrantTrack::Unified,
            OAuthGrant {
                access_token: "ya29.a0CLI_SECRET_ACCESS_888888".to_string(),
                refresh_token: "1//0gCLI_SECRET_REFRESH_888888".to_string(),
                expires_in: 3600,
                expires_at: 1_950_000_000,
                token_type: "Bearer".to_string(),
                id_token: None,
            },
            None,
            false,
        )
        .expect("seed")
        .expect("created");

    let backup_path = tmp.path().join("sec-backup.json");
    let backup_str = backup_path.to_string_lossy().into_owned();

    // 1. CLI `--passphrase` / `--passphrase=` rejected on BOTH export-backup and import-backup with zero secret echo
    let secret_probe = "MySuperSecretCliArgvPassphrase99";
    let eq_flag = format!("--passphrase={}", secret_probe);
    for args in [
        vec![
            "--json",
            "export-backup",
            "--out",
            &backup_str,
            "--passphrase",
            secret_probe,
        ],
        vec!["--json", "export-backup", "--out", &backup_str, &eq_flag],
        vec![
            "--json",
            "import-backup",
            "--in",
            &backup_str,
            "--passphrase",
            secret_probe,
        ],
        vec!["--json", "import-backup", "--in", &backup_str, &eq_flag],
    ] {
        let out = run_cli(&vault_dir, &args, None);
        assert!(!out.status.success());
        assert!(!String::from_utf8_lossy(&out.stdout).contains(secret_probe));
        assert!(!String::from_utf8_lossy(&out.stderr).contains(secret_probe));
        let env = parse_single_json_envelope(&out);
        assert_eq!(env["ok"], false);
        assert_eq!(env["error"]["code"], "INVALID_ARGS");
    }

    // 2. Weak (< 8 chars) and missing passphrase rejected with WEAK_PASSPHRASE and zero file written
    for bad_stdin in [
        None,
        Some(r#"{"passphrase":""}"#),
        Some(r#"{"passphrase":"1234567"}"#),
    ] {
        let out = run_cli(
            &vault_dir,
            &["--json", "export-backup", "--out", &backup_str],
            bad_stdin,
        );
        assert!(!out.status.success());
        let env = parse_single_json_envelope(&out);
        assert_eq!(env["ok"], false);
        assert_eq!(env["error"]["code"], "WEAK_PASSPHRASE");
        assert!(!backup_path.exists());
    }

    // 3. Oversized (> 64 KiB) or malformed JSON stdin rejected with INVALID_ARGS without echoing secret
    let huge_pass = format!(r#"{{"passphrase":"{}"}}"#, "X".repeat(70_000));
    let out_huge = run_cli(
        &vault_dir,
        &["--json", "export-backup", "--out", &backup_str],
        Some(&huge_pass),
    );
    assert!(!out_huge.status.success());
    assert_eq!(
        parse_single_json_envelope(&out_huge)["error"]["code"],
        "INVALID_ARGS"
    );

    let out_bad_json = run_cli(
        &vault_dir,
        &["--json", "export-backup", "--out", &backup_str],
        Some("{not-valid-json-SecretPass999"),
    );
    assert!(!out_bad_json.status.success());
    assert!(!String::from_utf8_lossy(&out_bad_json.stdout).contains("SecretPass999"));
    assert_eq!(
        parse_single_json_envelope(&out_bad_json)["error"]["code"],
        "INVALID_ARGS"
    );

    // 4. Valid export with exact 8+ char passphrase
    let good_stdin = r#"{"passphrase":"CorrectPass!2027"}"#;
    let exp_ok = run_cli(
        &vault_dir,
        &["--json", "export-backup", "--out", &backup_str],
        Some(good_stdin),
    );
    assert!(exp_ok.status.success());

    // 5. Wrong passphrase & tampered KDF AAD both fail with INVALID_PASSPHRASE and leave existing target vault untouched
    let target_vault_dir = tmp.path().join("target-vault");
    let target_vault = Vault::open_at(target_vault_dir.clone()).expect("open target vault");
    let (preexisting, _) = target_vault
        .upsert_grant(
            Some("preexisting@example.com"),
            None,
            None,
            GrantTrack::Standard,
            OAuthGrant {
                access_token: "ya29.keep_me".to_string(),
                refresh_token: "1//0gKEEP_ME_INTACT".to_string(),
                expires_in: 3600,
                expires_at: 1_950_000_000,
                token_type: "Bearer".to_string(),
                id_token: None,
            },
            None,
            false,
        )
        .expect("seed target")
        .expect("created");

    let wrong_out = run_cli(
        &target_vault_dir,
        &["--json", "import-backup", "--in", &backup_str],
        Some(r#"{"passphrase":"WrongPassphrase!2027"}"#),
    );
    assert!(!wrong_out.status.success());
    assert!(!String::from_utf8_lossy(&wrong_out.stdout).contains("WrongPassphrase!2027"));
    let wrong_env = parse_single_json_envelope(&wrong_out);
    assert_eq!(wrong_env["ok"], false);
    assert_eq!(wrong_env["error"]["code"], "INVALID_PASSPHRASE");
    assert_eq!(target_vault.list_accounts().unwrap().len(), 1);

    // Tamper `m_cost` in archive JSON -> INVALID_PASSPHRASE, target vault still untouched
    let mut tampered: Value =
        serde_json::from_str(&std::fs::read_to_string(&backup_path).unwrap()).unwrap();
    tampered["m_cost"] = serde_json::json!(65_535);
    let tampered_path = tmp.path().join("tampered-sec-backup.json");
    std::fs::write(
        &tampered_path,
        serde_json::to_vec_pretty(&tampered).unwrap(),
    )
    .unwrap();
    let tampered_str = tampered_path.to_string_lossy().into_owned();

    let tamper_out = run_cli(
        &target_vault_dir,
        &["--json", "import-backup", "--in", &tampered_str],
        Some(good_stdin),
    );
    assert!(!tamper_out.status.success());
    let tamper_env = parse_single_json_envelope(&tamper_out);
    assert_eq!(tamper_env["ok"], false);
    assert_eq!(tamper_env["error"]["code"], "INVALID_PASSPHRASE");
    assert_eq!(target_vault.list_accounts().unwrap().len(), 1);
    assert_eq!(
        target_vault
            .load_account(&preexisting.id)
            .unwrap()
            .grant(GrantTrack::Standard)
            .unwrap()
            .refresh_token,
        "1//0gKEEP_ME_INTACT"
    );

    // 6. Valid passphrase imports into target vault alongside preexisting account
    let restore_ok = run_cli(
        &target_vault_dir,
        &["--json", "import-backup", "--in", &backup_str],
        Some(good_stdin),
    );
    assert!(restore_ok.status.success());
    let restore_env = parse_single_json_envelope(&restore_ok);
    assert_eq!(restore_env["ok"], true);
    assert_eq!(restore_env["data"]["imported"], 1);
    assert_eq!(target_vault.list_accounts().unwrap().len(), 2);
    assert_eq!(
        target_vault
            .load_account(&acc.id)
            .unwrap()
            .grant(GrantTrack::Unified)
            .unwrap()
            .refresh_token,
        "1//0gCLI_SECRET_REFRESH_888888"
    );
}

#[test]
fn cli_switch_supports_positional_or_flag_email_resolution_and_auto_without_id() {
    let tmp = tempdir().expect("tempdir");
    let sandbox_root = tmp.path().join("switch-ergo-sandbox");
    let vault_dir = sandbox_root.join("vault");
    let gemini_dir = sandbox_root.join("home").join(".gemini");
    std::fs::create_dir_all(&vault_dir).unwrap();
    std::fs::create_dir_all(&gemini_dir).unwrap();
    std::fs::write(
        sandbox_root.join("runtime-state.json"),
        r#"{"ide_running":false,"classic_running":false,"agy_cli_active":false}"#,
    )
    .unwrap();

    let now = chrono::Utc::now().timestamp();
    let archive_path = tmp.path().join("ergo-seed.json");
    let archive = serde_json::json!({
        "magic": "ag-account-switcher-archive-v2",
        "exported_at": now,
        "profiles": [
            {
                "id": "acc-low",
                "email": "Low.User@Corp.Example",
                "preferred_track": "unified",
                "grants": {
                    "unified": {
                        "access_token": "ya29.mock_low",
                        "refresh_token": "1//0gMockLowRefresh1111111111",
                        "expires_in": 3600,
                        "expires_at": now + 3600,
                        "token_type": "Bearer"
                    }
                },
                "quota": {
                    "subscription_tier": "Google AI Pro",
                    "last_updated": now,
                    "is_forbidden": false,
                    "models": [],
                    "groups": [{
                        "display_name": "Gemini",
                        "buckets": [
                            { "bucket_id": "g-5h", "window": "5h", "remaining_fraction": 0.03 },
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
                "id": "acc-high",
                "email": "High.Standby@Corp.Example",
                "preferred_track": "unified",
                "grants": {
                    "unified": {
                        "access_token": "ya29.mock_high",
                        "refresh_token": "1//0gMockHighRefresh222222222",
                        "expires_in": 3600,
                        "expires_at": now + 3600,
                        "token_type": "Bearer"
                    }
                },
                "quota": {
                    "subscription_tier": "Google AI Ultra",
                    "last_updated": now,
                    "is_forbidden": false,
                    "models": [],
                    "groups": [{
                        "display_name": "Gemini",
                        "buckets": [
                            { "bucket_id": "g-5h", "window": "5h", "remaining_fraction": 0.92 },
                            { "bucket_id": "g-7d", "window": "7d", "remaining_fraction": 0.95 }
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

    let run_ergo = |args: &[&str]| -> Output {
        Command::new(core_bin())
            .args(args)
            .env_remove("AG_SWITCHER_VAULT_DIR")
            .env("AG_SWITCHER_SANDBOX_ROOT", &sandbox_root)
            .env("AG_SWITCHER_GEMINI_DIR", &gemini_dir)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
            .expect("run ergo cli")
    };

    let imp = run_ergo(&[
        "--json",
        "import-backup",
        "--in",
        archive_path.to_str().unwrap(),
    ]);
    assert!(imp.status.success());

    // 1. Positional case-insensitive email: `switch high.standby@corp.example`
    let sw_pos = run_ergo(&["--json", "switch", "high.standby@corp.example"]);
    assert!(
        sw_pos.status.success(),
        "positional email switch failed: {}",
        String::from_utf8_lossy(&sw_pos.stdout)
    );
    let sw_pos_env = parse_single_json_envelope(&sw_pos);
    assert_eq!(sw_pos_env["ok"], true);
    assert_eq!(sw_pos_env["data"]["account_id"], "acc-high");
    assert_eq!(sw_pos_env["data"]["email"], "High.Standby@Corp.Example");

    // 2. `--id <email>` case-insensitive email: `switch --id LOW.USER@CORP.EXAMPLE`
    let sw_flag = run_ergo(&["--json", "switch", "--id", "LOW.USER@CORP.EXAMPLE"]);
    assert!(sw_flag.status.success());
    let sw_flag_env = parse_single_json_envelope(&sw_flag);
    assert_eq!(sw_flag_env["ok"], true);
    assert_eq!(sw_flag_env["data"]["account_id"], "acc-low");

    // 3. Unknown email/id -> clear SWITCH_FAILED error
    let sw_miss = run_ergo(&["--json", "switch", "nobody@corp.example"]);
    assert!(!sw_miss.status.success());
    let sw_miss_env = parse_single_json_envelope(&sw_miss);
    assert_eq!(sw_miss_env["ok"], false);
    assert_eq!(sw_miss_env["error"]["code"], "SWITCH_FAILED");
    assert!(sw_miss_env["error"]["message"]
        .as_str()
        .unwrap_or_default()
        .contains("not found by ID or email"));

    // 4. Missing both target and `--auto` -> INVALID_ARGS
    let sw_empty = run_ergo(&["--json", "switch"]);
    assert!(!sw_empty.status.success());
    assert_eq!(
        parse_single_json_envelope(&sw_empty)["error"]["code"],
        "INVALID_ARGS"
    );

    // 5. `switch --auto` WITHOUT `--id` while `acc-low` (3% <= 5%) is active -> switches to `acc-high` (92%)!
    let sw_auto = run_ergo(&["--json", "switch", "--auto"]);
    assert!(
        sw_auto.status.success(),
        "switch --auto failed: {}",
        String::from_utf8_lossy(&sw_auto.stdout)
    );
    let sw_auto_env = parse_single_json_envelope(&sw_auto);
    assert_eq!(sw_auto_env["ok"], true);
    assert_eq!(sw_auto_env["data"]["account_id"], "acc-high");
    assert_eq!(sw_auto_env["data"]["email"], "High.Standby@Corp.Example");

    // 6. Running `switch --auto` again while `acc-high` (92% > 5%) is active -> NO_FAILOVER_CANDIDATE
    let sw_auto_noop = run_ergo(&["--json", "switch", "--auto"]);
    assert!(!sw_auto_noop.status.success());
    let noop_env = parse_single_json_envelope(&sw_auto_noop);
    assert_eq!(noop_env["ok"], false);
    assert_eq!(noop_env["error"]["code"], "NO_FAILOVER_CANDIDATE");
    assert!(noop_env["error"]["message"]
        .as_str()
        .unwrap_or_default()
        .contains("above 5% threshold"));

    // 7. Extension Host explicit `--id <id> --auto` keeps exact fail-closed behavior when `agy_cli_active: true`
    std::fs::write(
        sandbox_root.join("runtime-state.json"),
        r#"{"ide_running":false,"classic_running":false,"agy_cli_active":true}"#,
    )
    .unwrap();
    let sw_ext_auto = run_ergo(&["--json", "switch", "--id", "acc-low", "--auto"]);
    assert!(!sw_ext_auto.status.success());
    let ext_env = parse_single_json_envelope(&sw_ext_auto);
    assert_eq!(ext_env["error"]["code"], "SWITCH_FAILED");
    assert!(ext_env["error"]["message"]
        .as_str()
        .unwrap_or_default()
        .contains("Auto-switch aborted"));

    // 8. Standalone `switch --auto` (WITHOUT `--id`) ALSO fails closed when `agy_cli_active: true`!
    //    Switch back to `acc-low` manually (manual switches never abort on CLI guard), then verify
    //    `switch --auto` selects `acc-high` and aborts fail-closed under `agy_cli_active: true`.
    let sw_back_manual = run_ergo(&["--json", "switch", "acc-low"]);
    assert!(sw_back_manual.status.success());
    let sw_auto_blocked = run_ergo(&["--json", "switch", "--auto"]);
    assert!(!sw_auto_blocked.status.success());
    let auto_blocked_env = parse_single_json_envelope(&sw_auto_blocked);
    assert_eq!(auto_blocked_env["ok"], false);
    assert_eq!(auto_blocked_env["error"]["code"], "SWITCH_FAILED");
    assert!(auto_blocked_env["error"]["message"]
        .as_str()
        .unwrap_or_default()
        .contains("Auto-switch aborted"));

    // 9. Malformed or missing values for `--threshold`, `--min-gain`, and `--pool` on `switch --auto` -> INVALID_ARGS
    for bad_args in [
        vec!["--json", "switch", "--auto", "--threshold", "not_a_number"],
        vec!["--json", "switch", "--auto", "--threshold"],
        vec!["--json", "switch", "--auto", "--min-gain", "bad"],
        vec!["--json", "switch", "--auto", "--min-gain"],
        vec!["--json", "switch", "--auto", "--pool"],
    ] {
        let out = run_ergo(&bad_args);
        assert!(
            !out.status.success(),
            "Expected INVALID_ARGS failure for {:?}",
            bad_args
        );
        let env = parse_single_json_envelope(&out);
        assert_eq!(env["ok"], false);
        assert_eq!(
            env["error"]["code"], "INVALID_ARGS",
            "Expected INVALID_ARGS for {:?}, got {:?}",
            bad_args, env
        );
    }
}

#[test]
fn cli_current_thread_runtime_spawn_blocking_and_sysinfo_system_complete_cleanly() {
    let tmp = tempdir().expect("tempdir");
    let vault_dir = tmp.path().join("rt_vault");
    let vault = Vault::open_at(vault_dir.clone()).expect("open vault");
    let (acc, _) = vault
        .upsert_grant(
            Some("rt-user@example.com"),
            Some("Runtime Check".to_string()),
            None,
            GrantTrack::Unified,
            OAuthGrant {
                access_token: "ya29.rt_access_secret".to_string(),
                refresh_token: "1//0g_rt_refresh_secret".to_string(),
                expires_in: 3600,
                expires_at: 1_950_000_000,
                token_type: "Bearer".to_string(),
                id_token: None,
            },
            None,
            false,
        )
        .expect("seed rt account")
        .expect("created");

    // 1. `status --passive` exercises `sysinfo` (`features = ["system"]` only) process scanning.
    let status_out = run_cli(&vault_dir, &["--json", "status", "--passive"], None);
    assert!(
        status_out.status.success(),
        "status --passive failed: {}",
        String::from_utf8_lossy(&status_out.stderr)
    );
    let status_env = parse_single_json_envelope(&status_out);
    assert_eq!(status_env["ok"], true);
    assert!(status_env["data"]["ide"].is_object());

    // 2. `hub-status` exercises `current_thread` Tokio runtime + `spawn_blocking(discover_live_hubs)`.
    let hub_out = run_cli(&vault_dir, &["--json", "hub-status"], None);
    assert!(
        hub_out.status.success(),
        "hub-status failed: {}",
        String::from_utf8_lossy(&hub_out.stderr)
    );
    let hub_env = parse_single_json_envelope(&hub_out);
    assert_eq!(hub_env["ok"], true);
    assert!(hub_env["data"]["hubs"].is_array());

    // 3. `switch` in isolated sandbox exercises chained `spawn_blocking` tasks + `shutdown_background()`
    //    even while the parent holds an open `stdin` pipe.
    let isolated_gemini = vault_dir.join("__isolated_gemini");
    let isolated_sandbox = vault_dir.join("__sandbox");
    let mut child = Command::new(core_bin())
        .args(["--json", "switch", "--id", &acc.id])
        .env("AG_SWITCHER_VAULT_DIR", &vault_dir)
        .env("AG_SWITCHER_GEMINI_DIR", &isolated_gemini)
        .env("AG_SWITCHER_SANDBOX_ROOT", &isolated_sandbox)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn switch");
    // Keep `_open_stdin` alive until after child exits to prove `shutdown_background()` does not hang.
    let _open_stdin = child.stdin.take();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
    let status = loop {
        if let Some(st) = child.try_wait().expect("try_wait") {
            break st;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "ag-switcher-core switch hung on current_thread runtime while stdin was open"
        );
        std::thread::sleep(std::time::Duration::from_millis(25));
    };
    let mut stdout = String::new();
    let mut stderr = String::new();
    if let Some(mut s) = child.stdout.take() {
        let _ = s.read_to_string(&mut stdout);
    }
    if let Some(mut s) = child.stderr.take() {
        let _ = s.read_to_string(&mut stderr);
    }
    assert!(
        status.success(),
        "switch failed (stderr: {}, stdout: {})",
        stderr,
        stdout
    );
    let switch_env: Value = serde_json::from_str(stdout.trim()).expect("valid switch JSON");
    assert_eq!(switch_env["ok"], true);
    assert_eq!(switch_env["data"]["email"], "rt-user@example.com");
}
