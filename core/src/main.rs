use ag_switcher_core::protocol::{PingResponse, ResponseEnvelope};
use ag_switcher_core::utils::redact::redact_secrets;
use serde::Serialize;
use std::process::ExitCode;

fn main() -> ExitCode {
    let raw_args: Vec<String> = std::env::args().skip(1).collect();
    let json_mode = raw_args.iter().any(|a| a == "--json");
    let positional: Vec<&str> = raw_args
        .iter()
        .map(String::as_str)
        .filter(|a| *a != "--json")
        .collect();

    let Some(&command) = positional.first() else {
        println!(
            "ag-switcher-core {} — run with --help",
            env!("CARGO_PKG_VERSION")
        );
        return ExitCode::SUCCESS;
    };

    match command {
        "-h" | "--help" | "help" => {
            println!(
                "ag-switcher-core {} — Sidecar CLI",
                env!("CARGO_PKG_VERSION")
            );
            ExitCode::SUCCESS
        }
        "-V" | "--version" => {
            println!("ag-switcher-core {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        "ping" => {
            let vault_dir = dirs::home_dir()
                .map(|h| {
                    h.join(".antigravity-switcher")
                        .to_string_lossy()
                        .to_string()
                })
                .unwrap_or_default();
            let payload = PingResponse {
                version: env!("CARGO_PKG_VERSION").to_string(),
                os: std::env::consts::OS.to_string(),
                arch: std::env::consts::ARCH.to_string(),
                vault_dir,
                account_count: 0,
            };
            emit_ok(json_mode, &payload, |p| {
                format!("ag-switcher-core v{} ({}/{})", p.version, p.os, p.arch)
            })
        }
        other => emit_error(
            json_mode,
            "UNKNOWN_COMMAND",
            &format!("Unknown command '{}'.", other),
        ),
    }
}

fn emit_ok<T: Serialize>(
    json_mode: bool,
    data: &T,
    format_human: impl FnOnce(&T) -> String,
) -> ExitCode {
    if json_mode {
        if let Ok(line) = serde_json::to_string(&ResponseEnvelope::ok(data)) {
            println!("{}", line);
        }
    } else {
        println!("{}", format_human(data));
    }
    ExitCode::SUCCESS
}

fn emit_error(json_mode: bool, code: &str, message: &str) -> ExitCode {
    let safe = redact_secrets(message);
    if json_mode {
        if let Ok(line) = serde_json::to_string(&ResponseEnvelope::<()>::err(code, &safe)) {
            println!("{}", line);
        }
    } else {
        eprintln!("[{}] {}", code, safe);
    }
    ExitCode::FAILURE
}
