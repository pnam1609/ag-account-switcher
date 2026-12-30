//! Async `tokio::process`-backed WSL (`wsl.exe`) safety probe and credential forwarder.

use crate::domain::AccountProfile;
#[cfg(target_os = "windows")]
use crate::targets::keyring_store::build_standard_slot_wire;
use std::collections::HashSet;
#[cfg(target_os = "windows")]
use std::time::Duration;

#[cfg(target_os = "windows")]
const NO_CONSOLE_WINDOW_FLAG: u32 = 0x0800_0000;

#[cfg(target_os = "windows")]
const PROC_SCAN_SH: &str = r#"
for entry in /proc/[0-9]*; do
  [ "$entry" = "/proc/$$" ] && continue
  comm_val=$(cat "$entry/comm" 2>/dev/null) || continue
  if [ "$comm_val" = "agy" ]; then exit 10; fi
  argv0=$(tr '\0' '\n' < "$entry/cmdline" 2>/dev/null | head -n 1)
  case "$argv0" in
    agy|*/agy) exit 10 ;;
  esac
done
exit 0
"#;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WslCliSafety {
    Idle,
    ActiveSession(String),
    Unverifiable(String),
}

/// Decode `wsl.exe` console output (which Windows emits as UTF-16LE with null padding or UTF-8).
pub fn parse_wsl_distro_lines(raw_bytes: &[u8]) -> Vec<String> {
    let decoded = if raw_bytes.len() >= 2 && raw_bytes.contains(&0) && raw_bytes.len() % 2 == 0 {
        let code_units: Vec<u16> = raw_bytes
            .chunks_exact(2)
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
            .collect();
        String::from_utf16_lossy(&code_units)
    } else {
        String::from_utf8_lossy(raw_bytes).into_owned()
    };

    let mut seen = HashSet::new();
    let mut distros = Vec::new();
    for line in decoded.trim_start_matches('\u{feff}').lines() {
        let clean = line.trim_matches(|c: char| c.is_whitespace() || c == '\0');
        if clean.is_empty()
            || clean.eq_ignore_ascii_case("docker-desktop")
            || clean.eq_ignore_ascii_case("docker-desktop-data")
        {
            continue;
        }
        if seen.insert(clean.to_ascii_lowercase()) {
            distros.push(clean.to_string());
        }
    }
    distros
}

#[cfg(target_os = "windows")]
async fn exec_wsl_async(
    args: &[&str],
    stdin_payload: Option<&[u8]>,
    budget: Duration,
) -> Result<std::process::Output, String> {
    use std::process::Stdio;
    use tokio::io::AsyncWriteExt;
    use tokio::process::Command;

    let mut cmd = Command::new("wsl.exe");
    cmd.args(args)
        .creation_flags(NO_CONSOLE_WINDOW_FLAG)
        .kill_on_drop(true)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .stdin(if stdin_payload.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        });

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Failed spawning wsl.exe: {}", e))?;

    if let Some(bytes) = stdin_payload {
        if let Some(mut writer) = child.stdin.take() {
            let _ = writer.write_all(bytes).await;
            let _ = writer.shutdown().await;
        }
    }

    tokio::time::timeout(budget, child.wait_with_output())
        .await
        .map_err(|_| format!("wsl.exe exceeded {:?} timeout", budget))?
        .map_err(|e| format!("wsl.exe execution error: {}", e))
}

#[cfg(target_os = "windows")]
pub async fn list_active_distros_async() -> Result<Vec<String>, String> {
    let out = exec_wsl_async(
        &["--list", "--running", "--quiet"],
        None,
        Duration::from_secs(2),
    )
    .await?;
    if !out.status.success() {
        return Err(format!("wsl.exe exited with {:?}", out.status.code()));
    }
    Ok(parse_wsl_distro_lines(&out.stdout))
}

#[cfg(not(target_os = "windows"))]
pub async fn list_active_distros_async() -> Result<Vec<String>, String> {
    Ok(Vec::new())
}

/// Fail-closed async `/proc` check across all running WSL distributions before an automatic switch.
#[cfg(target_os = "windows")]
pub async fn check_wsl_agy_safety_async() -> WslCliSafety {
    let distros = match list_active_distros_async().await {
        Ok(list) => list,
        Err(err) => return WslCliSafety::Unverifiable(err),
    };

    for distro in distros {
        match exec_wsl_async(
            &["-d", &distro, "--", "sh", "-s"],
            Some(PROC_SCAN_SH.as_bytes()),
            Duration::from_secs(2),
        )
        .await
        {
            Ok(out) if out.status.code() == Some(10) => {
                return WslCliSafety::ActiveSession(distro);
            }
            Ok(out) if out.status.code() == Some(0) => {}
            Ok(out) => {
                return WslCliSafety::Unverifiable(format!(
                    "unexpected probe code {:?} in '{}'",
                    out.status.code(),
                    distro
                ));
            }
            Err(err) => return WslCliSafety::Unverifiable(err),
        }
    }

    WslCliSafety::Idle
}

#[cfg(not(target_os = "windows"))]
pub async fn check_wsl_agy_safety_async() -> WslCliSafety {
    WslCliSafety::Idle
}

/// Synchronize `~/.gemini` fallback files into any **already running** WSL distribution (never boots stopped distros).
#[cfg(target_os = "windows")]
pub async fn sync_credentials_to_wsl_async(profile: &AccountProfile) -> Result<usize, String> {
    let distros = list_active_distros_async().await.unwrap_or_default();
    if distros.is_empty() {
        return Ok(0);
    }

    let token_json = build_standard_slot_wire(profile, false)?;
    let accounts_json = serde_json::json!({
        "active": profile.email,
        "old": []
    })
    .to_string();

    let mut synced_count = 0usize;
    for distro in distros {
        let write_token_cmd = "umask 077 && mkdir -p \"$HOME/.gemini/antigravity-cli\" \"$HOME/.gemini/antigravity\" && cat > \"$HOME/.gemini/jetski-standalone-oauth-token\" && cp \"$HOME/.gemini/jetski-standalone-oauth-token\" \"$HOME/.gemini/antigravity-cli/antigravity-oauth-token\" && cp \"$HOME/.gemini/jetski-standalone-oauth-token\" \"$HOME/.gemini/antigravity/antigravity-oauth-token\"";
        let ok_tok = exec_wsl_async(
            &["-d", &distro, "--", "sh", "-c", write_token_cmd],
            Some(token_json.as_bytes()),
            Duration::from_secs(3),
        )
        .await
        .is_ok_and(|o| o.status.success());

        let write_acc_cmd = "umask 077 && mkdir -p \"$HOME/.gemini\" && cat > \"$HOME/.gemini/google_accounts.json\"";
        let _ = exec_wsl_async(
            &["-d", &distro, "--", "sh", "-c", write_acc_cmd],
            Some(accounts_json.as_bytes()),
            Duration::from_secs(2),
        )
        .await;

        if ok_tok {
            synced_count += 1;
        }
    }
    Ok(synced_count)
}

#[cfg(not(target_os = "windows"))]
pub async fn sync_credentials_to_wsl_async(_profile: &AccountProfile) -> Result<usize, String> {
    Ok(0)
}

/// Synchronous bridge for detached post-exit relaunch worker (`execute_finish_relaunch`).
pub fn sync_credentials_to_wsl_blocking(profile: &AccountProfile) -> Result<usize, String> {
    if let Ok(rt) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        rt.block_on(sync_credentials_to_wsl_async(profile))
    } else {
        Ok(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_utf16le_and_filters_docker_distros() {
        let sample = "Ubuntu-24.04\r\ndocker-desktop-data\r\nDebian\r\n";
        let mut utf16_bytes = Vec::new();
        for unit in sample.encode_utf16() {
            utf16_bytes.extend_from_slice(&unit.to_le_bytes());
        }
        assert_eq!(
            parse_wsl_distro_lines(&utf16_bytes),
            vec!["Ubuntu-24.04".to_string(), "Debian".to_string()]
        );
    }
}
