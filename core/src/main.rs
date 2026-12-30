use ag_switcher_core::activity;
use ag_switcher_core::auth;
use ag_switcher_core::domain::GrantTrack;
use ag_switcher_core::policy::{select_failover_candidate, MonitoredQuotaPool};
use ag_switcher_core::protocol::{
    AccountView, CopyTokenResponse, ListResponse, PingResponse, ResponseEnvelope,
};
use ag_switcher_core::switcher::{self, hub_rpc::SwitchStrategy};
use ag_switcher_core::targets;
use ag_switcher_core::telemetry;
use ag_switcher_core::utils::clipboard::{copy_account_token_with_sink, copy_text_to_clipboard};
use ag_switcher_core::utils::redact::redact_secrets;
use ag_switcher_core::vault::Vault;
use serde::Serialize;
use std::io::{Read, Write};
use std::path::Path;
use std::process::ExitCode;
use std::time::Duration;

#[tokio::main]
async fn main() -> ExitCode {
    init_logging();

    let raw_args: Vec<String> = std::env::args().skip(1).collect();
    let json_mode = raw_args.iter().any(|a| a == "--json");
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
        "ping" => handle_ping(json_mode),
        "status" => handle_status(json_mode),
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
        "inspect-relaunch-interrupts" => handle_inspect_relaunch_interrupts(cmd_args, json_mode),
        "prepare-relaunch" => handle_prepare_relaunch(cmd_args, json_mode).await,
        "finish-relaunch" => handle_finish_relaunch(cmd_args, json_mode),
        "quota" => handle_quota(cmd_args, json_mode).await,
        "export-backup" => handle_export_backup(cmd_args, json_mode),
        "import-backup" => handle_import_backup(cmd_args, json_mode),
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

fn handle_ping(json_mode: bool) -> ExitCode {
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

fn handle_status(json_mode: bool) -> ExitCode {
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
    let Some(id) = find_flag_value(args, "--id").or_else(|| args.first().copied()) else {
        return emit_error(
            json_mode,
            "INVALID_ARGS",
            "Missing required --id <account_id>",
        );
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
    let raw_track = find_flag_value(args, "--channel").unwrap_or("unified");
    let track = match GrantTrack::parse_flexible(raw_track) {
        Ok(t) => t,
        Err(e) => return emit_error(json_mode, "INVALID_ARGS", &e),
    };
    let target_account_id = find_flag_value(args, "--account-id");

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
    let channel_raw = find_flag_value(args, "--channel").unwrap_or("auto");
    let explicit_track = if channel_raw.eq_ignore_ascii_case("auto") {
        None
    } else {
        match GrantTrack::parse_flexible(channel_raw) {
            Ok(t) => Some(t),
            Err(e) => return emit_error(json_mode, "INVALID_ARGS", &e),
        }
    };
    let target_account_id = find_flag_value(args, "--account-id");
    let email_override = find_flag_value(args, "--email")
        .map(str::trim)
        .filter(|s| s.contains('@'))
        .map(str::to_string);

    let raw_input = if let Some(cli_val) = find_flag_value(args, "--refresh-token") {
        cli_val.to_string()
    } else {
        let mut buf = String::new();
        if let Err(e) = std::io::stdin().read_to_string(&mut buf) {
            return emit_error(
                json_mode,
                "INVALID_ARGS",
                &format!("Failed reading token from stdin: {}", e),
            );
        }
        let trimmed = buf.trim();
        if trimmed.starts_with('{') {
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
        }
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
    let workspace = find_flag_value(args, "--workspace");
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
    let exclude = find_flag_value(args, "--exclude");
    let pool = MonitoredQuotaPool::from_arg(find_flag_value(args, "--pool"));
    let threshold: i32 = find_flag_value(args, "--threshold")
        .and_then(|v| v.parse().ok())
        .unwrap_or(5);
    let min_gain: i32 = find_flag_value(args, "--min-gain")
        .and_then(|v| v.parse().ok())
        .unwrap_or(10);

    let vault = match Vault::open_default() {
        Ok(v) => v,
        Err(e) => return emit_error(json_mode, "VAULT_ERROR", &e),
    };
    let profiles = match vault.list_accounts() {
        Ok(list) => list,
        Err(e) => return emit_error(json_mode, "VAULT_ERROR", &e),
    };

    let rec = select_failover_candidate(&profiles, exclude, &pool, threshold, min_gain);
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

fn handle_inspect_relaunch_interrupts(args: &[&str], json_mode: bool) -> ExitCode {
    let Some(host_pid_raw) = find_flag_value(args, "--host-pid") else {
        return emit_error(
            json_mode,
            "INVALID_ARGS",
            "Missing required --host-pid <pid>",
        );
    };
    let Ok(host_pid) = host_pid_raw.parse::<u32>() else {
        return emit_error(
            json_mode,
            "INVALID_ARGS",
            "Invalid --host-pid (expected positive integer)",
        );
    };
    let targets_arg = find_flag_value(args, "--targets").unwrap_or("all");

    match switcher::relaunch::inspect_relaunch_interrupts(host_pid, targets_arg) {
        Ok(resp) => emit_ok(json_mode, &resp, |r| {
            format!(
                "Participating hosts: {} (peers: {}) | Active terminal commands: {}",
                r.host_count,
                r.peer_host_count,
                r.items.len()
            )
        }),
        Err(e) => emit_error(json_mode, "INSPECT_INTERRUPTS_FAILED", &e),
    }
}

async fn handle_prepare_relaunch(args: &[&str], json_mode: bool) -> ExitCode {
    let Some(id) = find_flag_value(args, "--id").or_else(|| args.first().copied()) else {
        return emit_error(
            json_mode,
            "INVALID_ARGS",
            "Missing required --id <account_id>",
        );
    };
    let Some(host_pid_raw) = find_flag_value(args, "--host-pid") else {
        return emit_error(
            json_mode,
            "INVALID_ARGS",
            "Missing required --host-pid <pid>",
        );
    };
    let Ok(host_pid) = host_pid_raw.parse::<u32>() else {
        return emit_error(
            json_mode,
            "INVALID_ARGS",
            "Invalid --host-pid (expected positive integer)",
        );
    };
    let targets_arg = find_flag_value(args, "--targets").unwrap_or("all");
    let sync_wsl = args.contains(&"--sync-wsl");

    let vault = match Vault::open_default() {
        Ok(v) => v,
        Err(e) => return emit_error(json_mode, "VAULT_ERROR", &e),
    };

    match switcher::relaunch::prepare_host_relaunch(&vault, id, host_pid, targets_arg, sync_wsl)
        .await
    {
        Ok(resp) => emit_ok(json_mode, &resp, |r| {
            format!(
                "Armed clean IDE relaunch for {} ({} pid={})",
                r.email, r.host_kind, r.host_root_pid
            )
        }),
        Err(e) => emit_error(json_mode, "PREPARE_RELAUNCH_FAILED", &e),
    }
}

fn handle_finish_relaunch(args: &[&str], json_mode: bool) -> ExitCode {
    let Some(nonce) = find_flag_value(args, "--nonce") else {
        return if json_mode {
            emit_error(true, "INVALID_ARGS", "Missing required --nonce <nonce>")
        } else {
            ExitCode::FAILURE
        };
    };
    let Ok(vault) = Vault::open_default() else {
        return ExitCode::FAILURE;
    };
    match switcher::relaunch::execute_finish_relaunch(&vault, nonce) {
        Ok(()) => {
            if json_mode {
                emit_ok(true, &serde_json::json!({ "ok": true }), |_| String::new())
            } else {
                ExitCode::SUCCESS
            }
        }
        Err(e) => {
            if json_mode {
                emit_error(true, "FINISH_RELAUNCH_FAILED", &e)
            } else {
                ExitCode::FAILURE
            }
        }
    }
}

async fn handle_switch(args: &[&str], json_mode: bool) -> ExitCode {
    let Some(id) = find_flag_value(args, "--id").or_else(|| args.first().copied()) else {
        return emit_error(
            json_mode,
            "INVALID_ARGS",
            "Missing required --id <account_id>",
        );
    };
    let targets_arg = find_flag_value(args, "--targets").unwrap_or("all");
    let sync_wsl = args.contains(&"--sync-wsl");
    let is_auto = args.contains(&"--auto");
    let strategy = SwitchStrategy::parse(find_flag_value(args, "--strategy"));

    let vault = match Vault::open_default() {
        Ok(v) => v,
        Err(e) => return emit_error(json_mode, "VAULT_ERROR", &e),
    };

    match targets::execute_account_switch(&vault, id, targets_arg, sync_wsl, is_auto, strategy)
        .await
    {
        Ok(resp) => emit_ok(json_mode, &resp, |r| {
            let summary = r
                .outcomes
                .iter()
                .map(|o| format!("{}: {} ({})", o.target, o.mode, o.detail))
                .collect::<Vec<_>>()
                .join("\n  ");
            format!(
                "{} {}:\n  {}",
                if r.deferred {
                    "Deferred switch to"
                } else {
                    "Switched to"
                },
                r.email,
                summary
            )
        }),
        Err(e) => emit_error(json_mode, "SWITCH_FAILED", &e),
    }
}

async fn handle_quota(args: &[&str], json_mode: bool) -> ExitCode {
    let target_id = find_flag_value(args, "--id");
    let vault = match Vault::open_default() {
        Ok(v) => v,
        Err(e) => return emit_error(json_mode, "VAULT_ERROR", &e),
    };
    match telemetry::refresh_vault_quotas(&vault, target_id).await {
        Ok(report) => emit_ok(json_mode, &report, |r| {
            if r.results.is_empty() {
                "No accounts to refresh.".to_string()
            } else {
                r.results
                    .iter()
                    .map(|item| {
                        if item.ok {
                            format!(
                                "- {}: Claude {}% | Gemini {}%{}",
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
                                    .unwrap_or_default()
                            )
                        } else {
                            format!(
                                "- {}: ERROR ({})",
                                item.email,
                                item.error.as_deref().unwrap_or("unknown")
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
    let Some(id) = find_flag_value(args, "--id").or_else(|| args.first().copied()) else {
        return emit_error(
            json_mode,
            "INVALID_ARGS",
            "Missing required --id <account_id>",
        );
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

fn handle_export_backup(args: &[&str], json_mode: bool) -> ExitCode {
    let Some(out_path) = find_flag_value(args, "--out").or_else(|| args.first().copied()) else {
        return emit_error(json_mode, "INVALID_ARGS", "Missing required --out <path>");
    };
    let vault = match Vault::open_default() {
        Ok(v) => v,
        Err(e) => return emit_error(json_mode, "VAULT_ERROR", &e),
    };
    match vault.export_archive(Path::new(out_path)) {
        Ok(summary) => emit_ok(json_mode, &summary, |s| {
            format!("Exported {} account(s) to {}", s.count, s.path)
        }),
        Err(e) => emit_error(json_mode, "EXPORT_FAILED", &e),
    }
}

fn handle_import_backup(args: &[&str], json_mode: bool) -> ExitCode {
    let Some(in_path) = find_flag_value(args, "--in").or_else(|| args.first().copied()) else {
        return emit_error(json_mode, "INVALID_ARGS", "Missing required --in <path>");
    };
    let vault = match Vault::open_default() {
        Ok(v) => v,
        Err(e) => return emit_error(json_mode, "VAULT_ERROR", &e),
    };
    match vault.import_archive(Path::new(in_path)) {
        Ok(summary) => emit_ok(json_mode, &summary, |s| {
            format!(
                "Restored {} new, merged {} existing, skipped {} from backup",
                s.imported, s.merged, s.skipped
            )
        }),
        Err(e) => emit_error(json_mode, "IMPORT_FAILED", &e),
    }
}

fn find_flag_value<'a>(args: &'a [&'a str], flag: &str) -> Option<&'a str> {
    args.windows(2)
        .find(|w| w[0] == flag)
        .map(|w| w[1])
        .or_else(|| {
            let prefix = format!("{}=", flag);
            args.iter().find_map(|a| a.strip_prefix(&prefix))
        })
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
           status             Detect active accounts & running clients (IDE / Desktop / agy CLI)\n\
           list               List accounts in ~/.antigravity-switcher/\n\
           capture            Capture active account(s) from local IDE / Desktop / Keyring\n\
           oauth-login        Authenticate via Google OAuth PKCE (Standard / Unified / GCP)\n\
           add-token          Add or merge an account using a refresh_token or JSON payload (stdin)\n\
           switch             1-Click Sync All (in-place Hub RPC, sibling sync & WSL)\n\
           inspect-relaunch-interrupts  Inspect active terminal processes across open IDEs before restart\n\
           prepare-relaunch   Arm graceful IDE restart & detached post-exit credential sync\n\
           quota              Fetch fresh Claude & Gemini quota percentages\n\
           conv-catalog       List local conversations and resolved titles from SQLite / brain artifacts\n\
           copy-token         Copy an account's refresh token directly to the OS clipboard (--id <id>)\n\
           remove             Remove an account from the vault (--id <id>)\n\
           export-backup      Export backup archive\n\
           import-backup      Import backup archive",
        env!("CARGO_PKG_VERSION")
    );
}
