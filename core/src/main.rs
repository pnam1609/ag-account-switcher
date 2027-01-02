use ag_switcher_core::activity;
use ag_switcher_core::auth;
use ag_switcher_core::domain::{AccountProfile, GrantTrack};
use ag_switcher_core::policy::{
    select_failover_candidate, select_failover_candidate_with_live_pct, MonitoredQuotaPool,
};
use ag_switcher_core::protocol::{
    AccountView, CopyTokenResponse, ListResponse, PingResponse, ResponseEnvelope,
};
use ag_switcher_core::switcher;
use ag_switcher_core::targets;
use ag_switcher_core::telemetry;
use ag_switcher_core::utils::clipboard::{copy_account_token_with_sink, copy_text_to_clipboard};
use ag_switcher_core::utils::redact::redact_secrets;
use ag_switcher_core::vault::cipher::BackupPassphrase;
use ag_switcher_core::vault::{ArchiveError, Vault};
use serde::{Deserialize, Serialize};
use std::io::{IsTerminal, Read, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;
use zeroize::Zeroizing;

fn main() -> ExitCode {
    init_logging();

    let raw_args: Vec<String> = std::env::args().skip(1).collect();
    let json_mode = raw_args.iter().any(|a| a == "--json");

    let rt = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(r) => r,
        Err(e) => {
            return emit_error(
                json_mode,
                "RUNTIME_INIT_FAILED",
                &format!("Failed to initialize Tokio runtime: {}", e),
            );
        }
    };

    let code = rt.block_on(async_main(&raw_args, json_mode));
    let _ = std::io::stdout().flush();
    let _ = std::io::stderr().flush();
    // Prevent Windows Tokio runtime drop from blocking indefinitely on `tokio::io::stdin()`'s
    // un-cancellable Win32 `ReadFile` thread after browser OAuth loopback completes.
    rt.shutdown_background();
    code
}

async fn async_main(raw_args: &[String], json_mode: bool) -> ExitCode {
    let positional: Vec<&str> = raw_args
        .iter()
        .map(String::as_str)
        .filter(|a| *a != "--json")
        .collect();

    let Some(&command) = positional.first() else {
        print_help();
        return ExitCode::SUCCESS;
    };

    let cmd_args = &positional[1..];
    match command {
        "-h" | "--help" | "help" => {
            print_help();
            ExitCode::SUCCESS
        }
        "-V" | "--version" => {
            println!("ag-switcher-core {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        "ping" => handle_ping(cmd_args, json_mode),
        "status" => handle_status(cmd_args, json_mode),
        "hub-status" => handle_hub_status(cmd_args, json_mode).await,
        "recommend-fallback" => handle_recommend_fallback(cmd_args, json_mode),
        "conv-catalog" => handle_conv_catalog(json_mode),
        "list" => handle_list(json_mode),
        "remove" => handle_remove(cmd_args, json_mode),
        "copy-token" => handle_copy_token(cmd_args, json_mode),
        "oauth-login" => handle_oauth_login(cmd_args, json_mode).await,
        "add-token" => handle_add_token(cmd_args, json_mode).await,
        "capture" => handle_capture(cmd_args, json_mode).await,
        "switch" => handle_switch(cmd_args, json_mode).await,
        "quota" => handle_quota(cmd_args, json_mode).await,
        "export-backup" => handle_export_backup(cmd_args, json_mode).await,
        "import-backup" => handle_import_backup(cmd_args, json_mode).await,
        other => emit_error(
            json_mode,
            "UNKNOWN_COMMAND",
            &format!("Unknown command '{}'. Run with --help for usage.", other),
        ),
    }
}

fn init_logging() {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn"));
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .without_time()
        .try_init();
}

fn handle_ping(args: &[&str], json_mode: bool) -> ExitCode {
    if args.contains(&"--ensure-cli-shared-server") {
        let _ = targets::keyring_store::ensure_cli_shared_server_auto_start();
    }
    match Vault::open_default() {
        Ok(vault) => {
            let payload = PingResponse {
                version: env!("CARGO_PKG_VERSION").to_string(),
                os: std::env::consts::OS.to_string(),
                arch: std::env::consts::ARCH.to_string(),
                vault_dir: vault.root().to_string_lossy().to_string(),
                account_count: vault.account_count(),
            };
            emit_ok(json_mode, &payload, |p| {
                format!(
                    "ag-switcher-core v{} ({}/{}) | vault: {} | accounts: {}",
                    p.version, p.os, p.arch, p.vault_dir, p.account_count
                )
            })
        }
        Err(e) => emit_error(json_mode, "VAULT_ERROR", &e),
    }
}

fn handle_status(args: &[&str], json_mode: bool) -> ExitCode {
    for &arg in args {
        if arg != "--passive" {
            return emit_error(
                json_mode,
                "INVALID_ARGS",
                &format!("Unknown status option '{}'. Supported: --passive", arg),
            );
        }
    }
    let status = targets::detect_clients_status();
    emit_ok(json_mode, &status, |s| {
        format!(
            "IDE: {} ({}) | Desktop: {} ({}) | agy CLI: {} ({})",
            if s.ide.running { "running" } else { "stopped" },
            s.ide.active_email.as_deref().unwrap_or("none"),
            if s.classic.running {
                "running"
            } else {
                "stopped"
            },
            s.classic.active_email.as_deref().unwrap_or("none"),
            if s.agy.running { "running" } else { "stopped" },
            s.agy.active_email.as_deref().unwrap_or("none"),
        )
    })
}

fn handle_list(json_mode: bool) -> ExitCode {
    let vault = match Vault::open_default() {
        Ok(v) => v,
        Err(e) => return emit_error(json_mode, "VAULT_ERROR", &e),
    };
    let profiles = match vault.list_accounts() {
        Ok(list) => list,
        Err(e) => return emit_error(json_mode, "VAULT_ERROR", &e),
    };
    let tombstones = vault.suppressed_fingerprints();
    let clients = targets::detect_clients_status_with_profiles(&profiles, &tombstones);
    let views: Vec<AccountView> = profiles
        .iter()
        .map(|a| AccountView::from_account(a, &clients))
        .collect();
    let resp = ListResponse {
        accounts: views,
        clients,
    };

    emit_ok(json_mode, &resp, |r| {
        if r.accounts.is_empty() {
            "No accounts stored in ~/.antigravity-switcher/ yet.".to_string()
        } else {
            r.accounts
                .iter()
                .map(|a| {
                    let active = if a.active_on.is_empty() {
                        String::new()
                    } else {
                        format!(" [active: {}]", a.active_on.join(","))
                    };
                    format!("- {} ({}){}", a.email, a.channels.join("+"), active)
                })
                .collect::<Vec<_>>()
                .join("\n")
        }
    })
}

fn handle_remove(args: &[&str], json_mode: bool) -> ExitCode {
    let id = match required_flag_or_positional(args, "--id", "<account_id>") {
        Ok(id) => id,
        Err(msg) => return emit_error(json_mode, "INVALID_ARGS", &msg),
    };
    let vault = match Vault::open_default() {
        Ok(v) => v,
        Err(e) => return emit_error(json_mode, "VAULT_ERROR", &e),
    };
    match vault.remove_account(id) {
        Ok(removed) => emit_ok(
            json_mode,
            &serde_json::json!({ "id": id, "removed": removed }),
            |_| {
                if removed {
                    format!("Removed account '{}'.", id)
                } else {
                    format!("Account '{}' was not found.", id)
                }
            },
        ),
        Err(e) => emit_error(json_mode, "VAULT_ERROR", &e),
    }
}

async fn handle_oauth_login(args: &[&str], json_mode: bool) -> ExitCode {
    let raw_track = match lookup_flag_value(args, "--channel") {
        FlagValue::Absent => "unified",
        FlagValue::Present(v) => v,
        FlagValue::MissingValue => {
            return emit_error(
                json_mode,
                "INVALID_ARGS",
                "Missing value for --channel (valid: standard | unified | gcp)",
            );
        }
    };
    let track = match GrantTrack::parse_flexible(raw_track) {
        Ok(t) => t,
        Err(e) => return emit_error(json_mode, "INVALID_ARGS", &e),
    };
    let target_account_id = match optional_flag_value(args, "--account-id") {
        Ok(v) => v,
        Err(msg) => return emit_error(json_mode, "INVALID_ARGS", &msg),
    };

    let authorized = match auth::authorize_interactive_pkce(
        track,
        true,
        Duration::from_secs(600),
        |auth_url, redirect_uri, state| {
            if json_mode {
                let evt = serde_json::json!({
                    "event": "auth_url",
                    "auth_url": auth_url,
                    "redirect_uri": redirect_uri,
                    "state": state,
                    "channel": track.as_label(),
                });
                println!("{}", evt);
                let _ = std::io::stdout().flush();
            } else {
                println!(
                    "Open this URL in your browser to authorize:\n{}\n",
                    auth_url
                );
                println!("Waiting for callback (or paste the redirected URL here)...");
            }
        },
    )
    .await
    {
        Ok(res) => res,
        Err(e) => return emit_error(json_mode, "OAUTH_FAILED", &e),
    };

    let vault = match Vault::open_default() {
        Ok(v) => v,
        Err(e) => return emit_error(json_mode, "VAULT_ERROR", &e),
    };

    let (profile, created) = match vault.upsert_grant(
        authorized.email.as_deref(),
        authorized.display_name,
        authorized.project_id,
        authorized.track,
        authorized.grant,
        target_account_id,
        false,
    ) {
        Ok(Some(pair)) => pair,
        Ok(None) => return emit_error(json_mode, "VAULT_ERROR", "Account upsert skipped"),
        Err(e) => return emit_error(json_mode, "VAULT_ERROR", &e),
    };

    let clients = targets::detect_clients_status();
    let view = AccountView::from_account(&profile, &clients);
    let payload = serde_json::json!({
        "created": created,
        "account": view,
    });

    emit_ok(json_mode, &payload, |_| {
        format!(
            "{} account {} (channels: {})",
            if created { "Added" } else { "Updated" },
            profile.email,
            profile.track_labels().join("+")
        )
    })
}

async fn handle_add_token(args: &[&str], json_mode: bool) -> ExitCode {
    if args
        .iter()
        .any(|&a| a == "--refresh-token" || a.starts_with("--refresh-token="))
    {
        return emit_error(
            json_mode,
            "INVALID_ARGS",
            "Passing --refresh-token via CLI arguments is disallowed for security; pass {\"token_input\":\"...\"} via stdin instead.",
        );
    }

    let channel_raw = match lookup_flag_value(args, "--channel") {
        FlagValue::Absent => "auto",
        FlagValue::Present(v) => v,
        FlagValue::MissingValue => {
            return emit_error(
                json_mode,
                "INVALID_ARGS",
                "Missing value for --channel (valid: auto | standard | unified | gcp)",
            );
        }
    };
    let explicit_track = if channel_raw.eq_ignore_ascii_case("auto") {
        None
    } else {
        match GrantTrack::parse_flexible(channel_raw) {
            Ok(t) => Some(t),
            Err(e) => return emit_error(json_mode, "INVALID_ARGS", &e),
        }
    };
    let target_account_id = match optional_flag_value(args, "--account-id") {
        Ok(v) => v,
        Err(msg) => return emit_error(json_mode, "INVALID_ARGS", &msg),
    };
    let email_override = match optional_flag_value(args, "--email") {
        Ok(v) => v
            .map(str::trim)
            .filter(|s| s.contains('@'))
            .map(str::to_string),
        Err(msg) => return emit_error(json_mode, "INVALID_ARGS", &msg),
    };

    const MAX_STDIN_TOKEN_BYTES: u64 = 1_048_576;
    let mut raw_bytes = Vec::new();
    if let Err(e) = std::io::stdin()
        .take(MAX_STDIN_TOKEN_BYTES + 1)
        .read_to_end(&mut raw_bytes)
    {
        return emit_error(
            json_mode,
            "INVALID_ARGS",
            &format!("Failed reading token from stdin: {}", e),
        );
    }
    if raw_bytes.len() as u64 > MAX_STDIN_TOKEN_BYTES {
        return emit_error(
            json_mode,
            "INVALID_ARGS",
            "Token payload on stdin exceeds maximum allowed size (1 MiB).",
        );
    }
    let buf = match String::from_utf8(raw_bytes) {
        Ok(s) => s,
        Err(_) => {
            return emit_error(
                json_mode,
                "INVALID_ARGS",
                "Token payload on stdin is not valid UTF-8.",
            );
        }
    };
    let trimmed = buf.trim();
    let raw_input = if trimmed.starts_with('{') {
        serde_json::from_str::<serde_json::Value>(trimmed)
            .ok()
            .and_then(|v| {
                v.get("token_input")
                    .and_then(|t| t.as_str())
                    .map(str::to_string)
            })
            .unwrap_or_else(|| trimmed.to_string())
    } else {
        trimmed.to_string()
    };

    let parsed = match auth::parse_pasted_credential(&raw_input) {
        Ok(p) => p,
        Err(e) => return emit_error(json_mode, "INVALID_TOKEN", &e),
    };

    let verified = match auth::refresh_and_verify_token(
        &parsed.refresh_token,
        explicit_track.or(parsed.track_hint),
    )
    .await
    {
        Ok(v) => v,
        Err(e) => return emit_error(json_mode, "TOKEN_REFRESH_FAILED", &e),
    };

    let final_email = verified.email.or(email_override).or(parsed.email_hint);
    if final_email.is_none() && target_account_id.is_none() {
        return emit_error(
            json_mode,
            "EMAIL_REQUIRED",
            "Token is valid, but Google did not return an email address for this OAuth channel. Please provide the account email or attach it to an existing account.",
        );
    }

    let vault = match Vault::open_default() {
        Ok(v) => v,
        Err(e) => return emit_error(json_mode, "VAULT_ERROR", &e),
    };

    let mut grant = verified.grant;
    if grant.id_token.is_none() {
        grant.id_token = parsed.id_token_hint;
    }

    let (profile, created) = match vault.upsert_grant(
        final_email.as_deref(),
        verified.display_name,
        parsed.project_hint.or(verified.project_id),
        verified.track,
        grant,
        target_account_id,
        false,
    ) {
        Ok(Some(pair)) => pair,
        Ok(None) => return emit_error(json_mode, "VAULT_ERROR", "Account upsert skipped"),
        Err(e) => return emit_error(json_mode, "VAULT_ERROR", &e),
    };

    let clients = targets::detect_clients_status();
    let view = AccountView::from_account(&profile, &clients);
    let payload = serde_json::json!({
        "created": created,
        "account": view,
    });

    emit_ok(json_mode, &payload, |_| {
        format!(
            "{} account {} via token (channels: {})",
            if created { "Added" } else { "Updated" },
            profile.email,
            profile.track_labels().join("+")
        )
    })
}

async fn handle_capture(args: &[&str], json_mode: bool) -> ExitCode {
    let honor_tombstones = args.contains(&"--auto");
    let vault = match Vault::open_default() {
        Ok(v) => v,
        Err(e) => return emit_error(json_mode, "VAULT_ERROR", &e),
    };
    match targets::capture_local_sessions(&vault, honor_tombstones).await {
        Ok(summary) => emit_ok(json_mode, &summary, |s| {
            if s.captured.is_empty() {
                format!(
                    "No active local Antigravity accounts captured.{}",
                    if s.warnings.is_empty() {
                        String::new()
                    } else {
                        format!(" Warnings: {}", s.warnings.join("; "))
                    }
                )
            } else {
                s.captured
                    .iter()
                    .map(|c| {
                        format!(
                            "{} {} ({} via {})",
                            if c.created { "Captured" } else { "Merged" },
                            c.email,
                            c.channel,
                            c.source
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            }
        }),
        Err(e) => emit_error(json_mode, "CAPTURE_FAILED", &e),
    }
}

async fn handle_hub_status(args: &[&str], json_mode: bool) -> ExitCode {
    let workspace = match optional_flag_value(args, "--workspace") {
        Ok(v) => v,
        Err(msg) => return emit_error(json_mode, "INVALID_ARGS", &msg),
    };
    match switcher::hub_rpc::probe_hub_status(workspace).await {
        Ok(resp) => emit_ok(json_mode, &resp, |r| {
            format!(
                "Live hubs: {} | Running cascades: {}",
                r.hubs.len(),
                r.running_cascades.len()
            )
        }),
        Err(e) => emit_error(json_mode, "HUB_STATUS_FAILED", &e),
    }
}

fn handle_recommend_fallback(args: &[&str], json_mode: bool) -> ExitCode {
    let exclude = match optional_flag_value(args, "--exclude") {
        Ok(v) => v,
        Err(msg) => return emit_error(json_mode, "INVALID_ARGS", &msg),
    };
    let pool_arg = match optional_flag_value(args, "--pool") {
        Ok(v) => v,
        Err(msg) => return emit_error(json_mode, "INVALID_ARGS", &msg),
    };
    let pool = MonitoredQuotaPool::from_arg(pool_arg);
    let threshold: i32 = match lookup_flag_value(args, "--threshold") {
        FlagValue::Absent => 5,
        FlagValue::Present(raw) => match raw.parse::<i32>() {
            Ok(val) => val.clamp(0, 100),
            Err(_) => {
                return emit_error(
                    json_mode,
                    "INVALID_ARGS",
                    "Invalid --threshold (expected integer 0..100)",
                );
            }
        },
        FlagValue::MissingValue => {
            return emit_error(
                json_mode,
                "INVALID_ARGS",
                "Missing value for --threshold (expected integer 0..100)",
            );
        }
    };
    let min_gain: i32 = match lookup_flag_value(args, "--min-gain") {
        FlagValue::Absent => 10,
        FlagValue::Present(raw) => match raw.parse::<i32>() {
            Ok(val) => val.clamp(0, 100),
            Err(_) => {
                return emit_error(
                    json_mode,
                    "INVALID_ARGS",
                    "Invalid --min-gain (expected integer 0..100)",
                );
            }
        },
        FlagValue::MissingValue => {
            return emit_error(
                json_mode,
                "INVALID_ARGS",
                "Missing value for --min-gain (expected integer 0..100)",
            );
        }
    };
    let live_active_pct: Option<i32> = match lookup_flag_value(args, "--active-pct") {
        FlagValue::Absent => None,
        FlagValue::Present(raw) => match raw.parse::<i32>() {
            Ok(pct) => Some(pct.clamp(0, 100)),
            Err(_) => {
                return emit_error(
                    json_mode,
                    "INVALID_ARGS",
                    "Invalid --active-pct (expected integer 0..100)",
                );
            }
        },
        FlagValue::MissingValue => {
            return emit_error(
                json_mode,
                "INVALID_ARGS",
                "Missing value for --active-pct (expected integer 0..100)",
            );
        }
    };

    let vault = match Vault::open_default() {
        Ok(v) => v,
        Err(e) => return emit_error(json_mode, "VAULT_ERROR", &e),
    };
    let profiles = match vault.list_accounts() {
        Ok(list) => list,
        Err(e) => return emit_error(json_mode, "VAULT_ERROR", &e),
    };

    let rec = select_failover_candidate_with_live_pct(
        &profiles,
        exclude,
        &pool,
        threshold,
        min_gain,
        live_active_pct,
    );
    emit_ok(json_mode, &rec, |r| {
        if r.should_switch {
            format!(
                "Recommend switch -> {} ({}%): {}",
                r.candidate_email.as_deref().unwrap_or("?"),
                r.candidate_pct.unwrap_or(0),
                r.reason
            )
        } else {
            format!("No switch recommended: {}", r.reason)
        }
    })
}

fn handle_conv_catalog(json_mode: bool) -> ExitCode {
    match activity::build_conversation_catalog() {
        Ok(resp) => emit_ok(json_mode, &resp, |r| {
            if r.items.is_empty() {
                "No conversations found in ~/.gemini/antigravity.".to_string()
            } else {
                r.items
                    .iter()
                    .map(|item| {
                        format!(
                            "- {} | {} ({})",
                            item.id,
                            item.title.as_deref().unwrap_or("(untitled)"),
                            item.mtime_ms
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            }
        }),
        Err(e) => emit_error(json_mode, "CONV_CATALOG_FAILED", &e),
    }
}

fn extract_switch_target_selector<'a>(args: &'a [&'a str]) -> Result<Option<&'a str>, String> {
    match lookup_flag_value(args, "--id") {
        FlagValue::Present(val) => return Ok(Some(val)),
        FlagValue::MissingValue => {
            return Err("Missing value for --id <account_id|email>".to_string());
        }
        FlagValue::Absent => {}
    }

    let mut idx = 0usize;
    while idx < args.len() {
        let arg = args[idx];
        if matches!(arg, "--host-pid" | "--threshold" | "--pool" | "--min-gain") {
            idx += 2;
            continue;
        }
        if arg.starts_with('-') {
            idx += 1;
            continue;
        }
        return Ok(Some(arg));
    }
    Ok(None)
}

fn resolve_switch_account_id(
    profiles: &[AccountProfile],
    selector: &str,
) -> Result<String, String> {
    let trimmed = selector.trim();
    if trimmed.is_empty() {
        return Err("Missing account ID or email.".to_string());
    }
    if let Some(exact_id) = profiles.iter().find(|p| p.id == trimmed) {
        return Ok(exact_id.id.clone());
    }
    let email_matches: Vec<&AccountProfile> = profiles
        .iter()
        .filter(|p| p.email.eq_ignore_ascii_case(trimmed))
        .collect();
    match email_matches.as_slice() {
        [single] => Ok(single.id.clone()),
        [] => Err(format!("Account '{}' not found by ID or email.", trimmed)),
        many => {
            let ids: Vec<&str> = many.iter().map(|p| p.id.as_str()).collect();
            Err(format!(
                "Ambiguous email '{}': matched {} accounts ({}). Specify the exact account ID instead.",
                trimmed,
                many.len(),
                ids.join(", ")
            ))
        }
    }
}

async fn handle_switch(args: &[&str], json_mode: bool) -> ExitCode {
    if args
        .iter()
        .any(|&a| a == "--targets" || a.starts_with("--targets="))
    {
        return emit_error(
            json_mode,
            "INVALID_ARGS",
            "The --targets flag was removed; `switch` now always synchronizes all clients together.",
        );
    }
    let sync_wsl = args.contains(&"--sync-wsl");
    let is_auto = args.contains(&"--auto");
    let cli_auto_shared_server = !args.contains(&"--no-cli-auto-shared-server");
    let initiator_host_pid = match lookup_flag_value(args, "--host-pid") {
        FlagValue::Absent => None,
        FlagValue::Present(raw) => match raw.parse::<u32>() {
            Ok(pid) if pid > 0 => Some(pid),
            _ => {
                return emit_error(
                    json_mode,
                    "INVALID_ARGS",
                    "Invalid --host-pid (expected positive integer)",
                );
            }
        },
        FlagValue::MissingValue => {
            return emit_error(
                json_mode,
                "INVALID_ARGS",
                "Missing value for --host-pid (expected positive integer)",
            );
        }
    };
    let pool_arg = match optional_flag_value(args, "--pool") {
        Ok(v) => v,
        Err(msg) => return emit_error(json_mode, "INVALID_ARGS", &msg),
    };
    let threshold: i32 = match lookup_flag_value(args, "--threshold") {
        FlagValue::Absent => 5,
        FlagValue::Present(raw) => match raw.parse::<i32>() {
            Ok(val) => val.clamp(0, 100),
            Err(_) => {
                return emit_error(
                    json_mode,
                    "INVALID_ARGS",
                    "Invalid --threshold (expected integer 0..100)",
                );
            }
        },
        FlagValue::MissingValue => {
            return emit_error(
                json_mode,
                "INVALID_ARGS",
                "Missing value for --threshold (expected integer 0..100)",
            );
        }
    };
    let min_gain: i32 = match lookup_flag_value(args, "--min-gain") {
        FlagValue::Absent => 10,
        FlagValue::Present(raw) => match raw.parse::<i32>() {
            Ok(val) => val.clamp(0, 100),
            Err(_) => {
                return emit_error(
                    json_mode,
                    "INVALID_ARGS",
                    "Invalid --min-gain (expected integer 0..100)",
                );
            }
        },
        FlagValue::MissingValue => {
            return emit_error(
                json_mode,
                "INVALID_ARGS",
                "Missing value for --min-gain (expected integer 0..100)",
            );
        }
    };

    let target_selector = match extract_switch_target_selector(args) {
        Ok(sel) => sel,
        Err(msg) => return emit_error(json_mode, "INVALID_ARGS", &msg),
    };
    if target_selector.is_none() && !is_auto {
        return emit_error(
            json_mode,
            "INVALID_ARGS",
            "Missing required --id <account_id|email> (or pass --auto)",
        );
    }

    let vault = match Vault::open_default() {
        Ok(v) => v,
        Err(e) => return emit_error(json_mode, "VAULT_ERROR", &e),
    };

    let resolved_id = if let Some(selector) = target_selector {
        let profiles = match vault.list_accounts() {
            Ok(list) => list,
            Err(e) => return emit_error(json_mode, "VAULT_ERROR", &e),
        };
        // Exact profile ID matches go straight through (keeping Extension Host `--id <id> --auto`
        // semantics 100% unchanged); otherwise resolve exact case-insensitive email match.
        match resolve_switch_account_id(&profiles, selector) {
            Ok(id) => id,
            Err(msg) => return emit_error(json_mode, "SWITCH_FAILED", &msg),
        }
    } else {
        // Standalone `ag-switcher-core switch --auto` (without `--id`): evaluate failover policy
        // (defaults: threshold 5, pool Any, min_gain 10, excluding current active account).
        let profiles = match vault.list_accounts() {
            Ok(list) => list,
            Err(e) => return emit_error(json_mode, "VAULT_ERROR", &e),
        };
        let tombstones = vault.suppressed_fingerprints();
        let clients = targets::detect_clients_status_with_profiles(&profiles, &tombstones);
        let active_id = clients
            .ide
            .active_account_id
            .or(clients.classic.active_account_id)
            .or(clients.agy.active_account_id)
            .or_else(|| vault.last_active_account_id());
        let pool = MonitoredQuotaPool::from_arg(pool_arg);
        let rec =
            select_failover_candidate(&profiles, active_id.as_deref(), &pool, threshold, min_gain);
        match (rec.should_switch, rec.candidate_id) {
            (true, Some(cand_id)) => cand_id,
            _ => {
                return emit_error(
                    json_mode,
                    "NO_FAILOVER_CANDIDATE",
                    &format!("Auto-switch skipped: {}", rec.reason),
                );
            }
        }
    };

    match targets::execute_account_switch_with_options(
        &vault,
        &resolved_id,
        sync_wsl,
        is_auto,
        initiator_host_pid,
        cli_auto_shared_server,
    )
    .await
    {
        Ok(resp) => emit_ok(json_mode, &resp, |r| {
            let summary = r
                .outcomes
                .iter()
                .map(|o| format!("{}: {} ({})", o.target, o.mode, o.detail))
                .collect::<Vec<_>>()
                .join("\n  ");
            format!("Switched to {}:\n  {}", r.email, summary)
        }),
        Err(e) => emit_error(json_mode, "SWITCH_FAILED", &e),
    }
}

async fn handle_quota(args: &[&str], json_mode: bool) -> ExitCode {
    let target_id = match optional_flag_value(args, "--id") {
        Ok(v) => v,
        Err(msg) => return emit_error(json_mode, "INVALID_ARGS", &msg),
    };
    let passive = args.contains(&"--passive");
    let poll_interval_secs: u64 = match lookup_flag_value(args, "--poll-interval") {
        FlagValue::Absent => 60,
        FlagValue::Present(raw) => match raw.parse::<u64>() {
            Ok(val) => val.clamp(30, 3600),
            Err(_) => {
                return emit_error(
                    json_mode,
                    "INVALID_ARGS",
                    "Invalid --poll-interval (expected integer 30..3600)",
                );
            }
        },
        FlagValue::MissingValue => {
            return emit_error(
                json_mode,
                "INVALID_ARGS",
                "Missing value for --poll-interval (expected integer 30..3600)",
            );
        }
    };
    let failover_threshold_pct: i32 = match lookup_flag_value(args, "--threshold") {
        FlagValue::Absent => 5,
        FlagValue::Present(raw) => match raw.parse::<i32>() {
            Ok(val) => val.clamp(0, 50),
            Err(_) => {
                return emit_error(
                    json_mode,
                    "INVALID_ARGS",
                    "Invalid --threshold (expected integer 0..50)",
                );
            }
        },
        FlagValue::MissingValue => {
            return emit_error(
                json_mode,
                "INVALID_ARGS",
                "Missing value for --threshold (expected integer 0..50)",
            );
        }
    };

    // Reject unknown flags on `quota`
    let mut skip_next = false;
    for &arg in args {
        if skip_next {
            skip_next = false;
            continue;
        }
        if matches!(arg, "--id" | "--poll-interval" | "--threshold") {
            skip_next = true;
            continue;
        }
        if arg == "--passive"
            || arg.starts_with("--id=")
            || arg.starts_with("--poll-interval=")
            || arg.starts_with("--threshold=")
        {
            continue;
        }
        return emit_error(
            json_mode,
            "INVALID_ARGS",
            &format!(
                "Unknown quota option '{}'. Supported: --id <id> --passive --poll-interval <secs> --threshold <pct>",
                arg
            ),
        );
    }

    let vault = match Vault::open_default() {
        Ok(v) => v,
        Err(e) => return emit_error(json_mode, "VAULT_ERROR", &e),
    };
    let options = telemetry::QuotaRefreshOptions {
        passive,
        poll_interval_secs,
        active_account_id: None,
        failover_threshold_pct,
    };
    match telemetry::refresh_vault_quotas_with_options(&vault, target_id, &options).await {
        Ok(report) => emit_ok(json_mode, &report, |r| {
            if r.results.is_empty() {
                "No accounts to refresh.".to_string()
            } else {
                r.results
                    .iter()
                    .map(|item| {
                        let cached_suffix = if item.cached { " [cached]" } else { "" };
                        if item.ok {
                            format!(
                                "- {}: Claude {}% | Gemini {}%{}{}",
                                item.email,
                                item.claude_pct
                                    .map(|v| v.to_string())
                                    .unwrap_or_else(|| "-".into()),
                                item.gemini_pct
                                    .map(|v| v.to_string())
                                    .unwrap_or_else(|| "-".into()),
                                item.subscription_tier
                                    .as_deref()
                                    .map(|t| format!(" ({})", t))
                                    .unwrap_or_default(),
                                cached_suffix
                            )
                        } else {
                            format!(
                                "- {}: ERROR ({}){}",
                                item.email,
                                item.error.as_deref().unwrap_or("unknown"),
                                cached_suffix
                            )
                        }
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            }
        }),
        Err(e) => emit_error(json_mode, "QUOTA_FAILED", &e),
    }
}

fn handle_copy_token(args: &[&str], json_mode: bool) -> ExitCode {
    let id = match required_flag_or_positional(args, "--id", "<account_id>") {
        Ok(id) => id,
        Err(msg) => return emit_error(json_mode, "INVALID_ARGS", &msg),
    };
    let vault = match Vault::open_default() {
        Ok(v) => v,
        Err(e) => return emit_error(json_mode, "VAULT_ERROR", &e),
    };
    let profile = match vault.load_account(id) {
        Ok(acc) => acc,
        Err(e) => return emit_error(json_mode, "ACCOUNT_NOT_FOUND", &e),
    };
    match copy_account_token_with_sink(&profile, copy_text_to_clipboard) {
        Ok(channel) => {
            let payload = CopyTokenResponse {
                account_id: profile.id,
                email: profile.email,
                copied: true,
                channel,
            };
            emit_ok(json_mode, &payload, |p| {
                format!(
                    "Copied {} refresh token for {} to clipboard.",
                    p.channel, p.email
                )
            })
        }
        Err(e) => emit_error(json_mode, "CLIPBOARD_FAILED", &e),
    }
}

#[derive(Deserialize)]
struct StdinPassphrasePayload {
    passphrase: Option<String>,
}

fn read_passphrase_from_stdin() -> Result<Option<BackupPassphrase>, String> {
    if std::io::stdin().is_terminal() {
        return Ok(None);
    }
    const MAX_STDIN_PASSPHRASE_BYTES: u64 = 64 * 1024;
    let mut raw_bytes = Zeroizing::new(Vec::new());
    std::io::stdin()
        .take(MAX_STDIN_PASSPHRASE_BYTES + 1)
        .read_to_end(&mut raw_bytes)
        .map_err(|e| format!("Failed reading passphrase from stdin: {}", e))?;
    if raw_bytes.len() as u64 > MAX_STDIN_PASSPHRASE_BYTES {
        return Err("Passphrase payload on stdin exceeds maximum allowed size (64 KiB).".into());
    }
    let text = Zeroizing::new(
        String::from_utf8(std::mem::take(&mut *raw_bytes))
            .map_err(|_| "Passphrase payload on stdin is not valid UTF-8.".to_string())?,
    );
    if text.trim().is_empty() {
        return Ok(None);
    }
    let parsed: StdinPassphrasePayload = serde_json::from_str(text.trim()).map_err(|_| {
        "Invalid JSON passphrase payload on stdin (expected {\"passphrase\":\"...\"}).".to_string()
    })?;
    Ok(parsed.passphrase.map(BackupPassphrase::new))
}

enum BackupOpError {
    InvalidArgs(String),
    Vault(String),
    Archive(ArchiveError),
}

async fn handle_export_backup(args: &[&str], json_mode: bool) -> ExitCode {
    if args
        .iter()
        .any(|&a| a == "--passphrase" || a.starts_with("--passphrase="))
    {
        return emit_error(
            json_mode,
            "INVALID_ARGS",
            "Passing --passphrase via CLI arguments is disallowed for security; pass {\"passphrase\":\"...\"} via stdin instead.",
        );
    }
    let out_path = match required_flag_or_positional(args, "--out", "<path>") {
        Ok(p) => PathBuf::from(p),
        Err(msg) => return emit_error(json_mode, "INVALID_ARGS", &msg),
    };
    let result = tokio::task::spawn_blocking(move || {
        let passphrase = match read_passphrase_from_stdin().map_err(BackupOpError::InvalidArgs)? {
            Some(pass) => pass,
            None => BackupPassphrase::new(String::new()),
        };
        let vault = Vault::open_default().map_err(BackupOpError::Vault)?;
        vault
            .export_archive(&out_path, &passphrase)
            .map_err(BackupOpError::Archive)
    })
    .await
    .map_err(|e| {
        BackupOpError::Archive(ArchiveError::IoOrFormat(format!(
            "Export task failed: {}",
            e
        )))
    })
    .and_then(|inner| inner);
    match result {
        Ok(summary) => emit_ok(json_mode, &summary, |s| {
            format!("Exported {} encrypted account(s) to {}", s.count, s.path)
        }),
        Err(BackupOpError::InvalidArgs(msg)) => emit_error(json_mode, "INVALID_ARGS", &msg),
        Err(BackupOpError::Vault(msg)) => emit_error(json_mode, "VAULT_ERROR", &msg),
        Err(BackupOpError::Archive(ArchiveError::WeakPassphrase(msg))) => {
            emit_error(json_mode, "WEAK_PASSPHRASE", &msg)
        }
        Err(BackupOpError::Archive(e)) => emit_error(json_mode, "EXPORT_FAILED", e.message()),
    }
}

async fn handle_import_backup(args: &[&str], json_mode: bool) -> ExitCode {
    if args
        .iter()
        .any(|&a| a == "--passphrase" || a.starts_with("--passphrase="))
    {
        return emit_error(
            json_mode,
            "INVALID_ARGS",
            "Passing --passphrase via CLI arguments is disallowed for security; pass {\"passphrase\":\"...\"} via stdin instead.",
        );
    }
    let in_path = match required_flag_or_positional(args, "--in", "<path>") {
        Ok(p) => PathBuf::from(p),
        Err(msg) => return emit_error(json_mode, "INVALID_ARGS", &msg),
    };
    let result = tokio::task::spawn_blocking(move || {
        let passphrase_opt = read_passphrase_from_stdin().map_err(BackupOpError::InvalidArgs)?;
        let vault = Vault::open_default().map_err(BackupOpError::Vault)?;
        vault
            .import_archive(&in_path, passphrase_opt.as_ref())
            .map_err(BackupOpError::Archive)
    })
    .await
    .map_err(|e| {
        BackupOpError::Archive(ArchiveError::IoOrFormat(format!(
            "Import task failed: {}",
            e
        )))
    })
    .and_then(|inner| inner);
    match result {
        Ok(summary) => emit_ok(json_mode, &summary, |s| {
            format!(
                "Restored {} new, merged {} existing, skipped {} from backup",
                s.imported, s.merged, s.skipped
            )
        }),
        Err(BackupOpError::InvalidArgs(msg)) => emit_error(json_mode, "INVALID_ARGS", &msg),
        Err(BackupOpError::Vault(msg)) => emit_error(json_mode, "VAULT_ERROR", &msg),
        Err(BackupOpError::Archive(ArchiveError::PassphraseRequired(msg))) => {
            emit_error(json_mode, "PASSPHRASE_REQUIRED", &msg)
        }
        Err(BackupOpError::Archive(ArchiveError::InvalidPassphrase(msg))) => {
            emit_error(json_mode, "INVALID_PASSPHRASE", &msg)
        }
        Err(BackupOpError::Archive(ArchiveError::WeakPassphrase(msg))) => {
            emit_error(json_mode, "WEAK_PASSPHRASE", &msg)
        }
        Err(BackupOpError::Archive(e)) => emit_error(json_mode, "IMPORT_FAILED", e.message()),
    }
}

enum FlagValue<'a> {
    Absent,
    Present(&'a str),
    MissingValue,
}

fn lookup_flag_value<'a>(args: &'a [&'a str], flag: &str) -> FlagValue<'a> {
    let prefix = format!("{}=", flag);
    for (idx, &arg) in args.iter().enumerate() {
        if arg == flag {
            return match args.get(idx + 1).copied() {
                Some(val) if !val.starts_with("--") => FlagValue::Present(val),
                _ => FlagValue::MissingValue,
            };
        }
        if let Some(val) = arg.strip_prefix(&prefix) {
            return if val.is_empty() {
                FlagValue::MissingValue
            } else {
                FlagValue::Present(val)
            };
        }
    }
    FlagValue::Absent
}

fn optional_flag_value<'a>(args: &'a [&'a str], flag: &str) -> Result<Option<&'a str>, String> {
    match lookup_flag_value(args, flag) {
        FlagValue::Absent => Ok(None),
        FlagValue::Present(val) => Ok(Some(val)),
        FlagValue::MissingValue => Err(format!("Missing value for {}", flag)),
    }
}

fn required_flag_or_positional<'a>(
    args: &'a [&'a str],
    flag: &str,
    placeholder: &str,
) -> Result<&'a str, String> {
    match lookup_flag_value(args, flag) {
        FlagValue::Present(val) => Ok(val),
        FlagValue::MissingValue => Err(format!("Missing value for {} {}", flag, placeholder)),
        FlagValue::Absent => first_positional_arg(args)
            .ok_or_else(|| format!("Missing required {} {}", flag, placeholder)),
    }
}

fn first_positional_arg<'a>(args: &'a [&'a str]) -> Option<&'a str> {
    args.first().copied().filter(|a| !a.starts_with('-'))
}

fn emit_ok<T: Serialize>(
    json_mode: bool,
    data: &T,
    format_human: impl FnOnce(&T) -> String,
) -> ExitCode {
    if json_mode {
        match serde_json::to_string(&ResponseEnvelope::ok(data)) {
            Ok(line) => println!("{}", line),
            Err(e) => {
                eprintln!("Failed to serialize response: {}", e);
                return ExitCode::FAILURE;
            }
        }
    } else {
        println!("{}", format_human(data));
    }
    ExitCode::SUCCESS
}

fn emit_error(json_mode: bool, code: &str, message: &str) -> ExitCode {
    let safe_message = redact_secrets(message);
    if json_mode {
        let env = ResponseEnvelope::<()>::err(code, &safe_message);
        if let Ok(line) = serde_json::to_string(&env) {
            println!("{}", line);
        }
    } else {
        eprintln!("[{}] {}", code, safe_message);
    }
    ExitCode::FAILURE
}

fn print_help() {
    println!(
        "ag-switcher-core {} — Core engine for Antigravity Account Switcher\n\
         \n\
         USAGE:\n\
           ag-switcher-core [--json] <COMMAND> [ARGS]\n\
         \n\
         COMMANDS:\n\
           ping               Verify core health and vault path\n\
           status             Detect active accounts & running clients (--passive for silent watcher polls)\n\
           hub-status         Inspect running Antigravity Hub daemons and active cascade trajectories\n\
           recommend-fallback Evaluate Auto-Switch failover candidate against monitored quota threshold\n\
           list               List accounts in ~/.antigravity-switcher/\n\
           capture            Capture active account(s) from local IDE / Desktop / Keyring\n\
           oauth-login        Authenticate via Google OAuth PKCE (Standard / Unified / GCP)\n\
           add-token          Add or merge an account using a refresh_token or JSON payload (stdin)\n\
           switch             1-Click Sync All (<id|email>, --id <id|email>, or --auto failover; Hub Hot-Reconnect & WSL)\n\
           quota              Fetch fresh Claude & Gemini quota percentages (--passive for tiered background polling)\n\
           conv-catalog       List local conversations and resolved titles from SQLite / brain artifacts\n\
           copy-token         Copy an account's refresh token directly to the OS clipboard (--id <id>)\n\
           remove             Remove an account from the vault (--id <id>)\n\
           export-backup      Export Argon2id + AES-256-GCM encrypted backup (--out <path>, passphrase via stdin)\n\
           import-backup      Import encrypted v3 or legacy v2 backup (--in <path>, passphrase via stdin)",
        env!("CARGO_PKG_VERSION")
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use ag_switcher_core::domain::OAuthGrant;
    use std::collections::BTreeMap;

    fn mk_prof(id: &str, email: &str) -> AccountProfile {
        let mut grants = BTreeMap::new();
        grants.insert(
            GrantTrack::Unified,
            OAuthGrant {
                access_token: "ya29.test".into(),
                refresh_token: format!("1//0g_{}", id),
                expires_in: 3600,
                expires_at: 1_950_000_000,
                token_type: "Bearer".into(),
                id_token: None,
            },
        );
        AccountProfile {
            id: id.into(),
            email: email.into(),
            display_name: None,
            project_id: None,
            preferred_track: GrantTrack::Unified,
            grants,
            telemetry: None,
            quota: None,
            disabled: false,
            banned: false,
            validation_blocked: false,
            validation_url: None,
            appeal_url: None,
            tier_checked_at: None,
            tier_id_checked: false,
            created_at: 1,
            last_used: 1,
        }
    }

    #[test]
    fn extract_switch_target_selector_handles_flag_positional_and_auto_modes() {
        assert_eq!(
            extract_switch_target_selector(&["--id", "acc-1", "--auto"]).unwrap(),
            Some("acc-1")
        );
        assert_eq!(
            extract_switch_target_selector(&["--id=alice@example.com"]).unwrap(),
            Some("alice@example.com")
        );
        assert_eq!(
            extract_switch_target_selector(&["--sync-wsl", "alice@example.com"]).unwrap(),
            Some("alice@example.com")
        );
        assert_eq!(
            extract_switch_target_selector(&["--host-pid", "4242", "alice@example.com"]).unwrap(),
            Some("alice@example.com")
        );
        assert_eq!(
            extract_switch_target_selector(&["--auto", "--sync-wsl"]).unwrap(),
            None
        );
        assert_eq!(
            extract_switch_target_selector(&["--auto", "--threshold", "10", "--pool", "gemini"])
                .unwrap(),
            None
        );
        assert!(extract_switch_target_selector(&["--id"]).is_err());
    }

    #[test]
    fn resolve_switch_account_id_prefers_exact_id_then_unique_email_and_rejects_ambiguous() {
        let profiles = vec![
            mk_prof("acc-1", "alice@example.com"),
            mk_prof("acc-2", "dup@example.com"),
            mk_prof("acc-3", "DUP@example.com"),
        ];

        assert_eq!(
            resolve_switch_account_id(&profiles, "acc-2").unwrap(),
            "acc-2"
        );
        assert_eq!(
            resolve_switch_account_id(&profiles, "ALICE@EXAMPLE.COM").unwrap(),
            "acc-1"
        );

        let amb = resolve_switch_account_id(&profiles, "dup@example.com").unwrap_err();
        assert!(amb.contains("Ambiguous email"));
        assert!(amb.contains("acc-2") && amb.contains("acc-3"));

        let miss = resolve_switch_account_id(&profiles, "missing@example.com").unwrap_err();
        assert!(miss.contains("not found by ID or email"));
    }
}
