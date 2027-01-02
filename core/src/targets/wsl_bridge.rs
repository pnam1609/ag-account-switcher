//! Async `tokio::process`-backed WSL (`wsl.exe`) safety probe and credential forwarder.

use crate::domain::AccountProfile;
use crate::targets::keyring_store::{build_standard_slot_wire, build_unified_slot_wire};
use std::collections::HashSet;
use std::future::Future;
use std::sync::Arc;
#[cfg(any(target_os = "windows", test))]
use std::time::Duration;

#[cfg(target_os = "windows")]
const NO_CONSOLE_WINDOW_FLAG: u32 = 0x0800_0000;

#[cfg(any(target_os = "windows", test))]
const PROC_SCAN_SH: &str = r#"
cli_srv_alive=0
cli_srv_json="$HOME/.gemini/antigravity-cli/daemon/cli-server.json"
if [ -f "$cli_srv_json" ]; then
  srv_pid=$(sed -n 's/.*"pid"[[:space:]]*:[[:space:]]*\([0-9][0-9]*\).*/\1/p' "$cli_srv_json" | head -n 1)
  if [ -n "$srv_pid" ] && [ -d "/proc/$srv_pid" ] && [ "$(cat "/proc/$srv_pid/comm" 2>/dev/null)" = "agy" ]; then
    cli_srv_alive=1
  fi
fi
cli_auto_start=0
cli_settings="$HOME/.gemini/antigravity-cli/settings.json"
if [ -f "$cli_settings" ] && grep -Eq '"shared_?[sS]erver"[[:space:]]*:[[:space:]]*"auto-start"' "$cli_settings" 2>/dev/null; then
  cli_auto_start=1
fi
classify_agy_cmdline() {
  arg_idx=0
  after_dd=0
  skip_next=0
  expect_log_val=0
  is_hub=0
  has_cli_log=0
  is_mgmt_first=0
  explicit_srv=0
  first_pos=""
  second_pos=""
  has_first_pos=0
  has_second_pos=0

  while IFS= read -r tok || [ -n "$tok" ]; do
    arg_idx=$((arg_idx + 1))
    if [ "$arg_idx" -eq 1 ]; then
      continue
    fi
    if [ "$expect_log_val" = "1" ]; then
      expect_log_val=0
      case "$tok" in
        cli-server.log|*/cli-server.log) has_cli_log=1 ;;
      esac
      continue
    fi
    if [ "$skip_next" = "1" ]; then
      skip_next=0
      continue
    fi
    if [ "$after_dd" = "0" ]; then
      if [ "$tok" = "--" ]; then
        after_dd=1
        continue
      fi
      case "$tok" in
        --no-server|--no-server=*)
          return 10
          ;;
        --hub|--hub=*|--hub-port|--hub-port=*|--standalone|--standalone=*|--subclient_type|--subclient_type=*|--lsp|--lsp=*|--language_server|--language_server=*|--language-server|--language-server=*)
          is_hub=1
          continue
          ;;
        --log-file)
          expect_log_val=1
          continue
          ;;
        --log-file=cli-server.log|--log-file=*/cli-server.log)
          has_cli_log=1
          continue
          ;;
        --server|--server=*)
          explicit_srv=1
          continue
          ;;
        -p|--prompt|-m|--model|--config|--workspace|--cwd|--dir|--profile|--file|-f|--port|--host)
          skip_next=1
          continue
          ;;
      esac
      if [ "$arg_idx" -eq 2 ]; then
        case "$tok" in
          language_server) is_hub=1 ;;
          help|--help|-h|--version|-v) is_mgmt_first=1 ;;
        esac
      fi
      case "$tok" in
        -*) continue ;;
      esac
      if [ "$has_first_pos" = "0" ]; then
        first_pos="$tok"
        has_first_pos=1
      elif [ "$has_second_pos" = "0" ]; then
        second_pos="$tok"
        has_second_pos=1
      fi
    fi
  done

  if [ "$arg_idx" -eq 0 ]; then
    return 0
  fi
  if [ "$is_hub" = "1" ]; then
    return 0
  fi
  if [ "$first_pos" = "server" ]; then
    case "$second_pos" in
      ""|run|start|stop|status|restart) return 0 ;;
    esac
  fi
  if [ "$first_pos" = "remote-control" ]; then
    case "$second_pos" in
      ""|start|run|serve|stop|status|restart) return 0 ;;
    esac
  fi
  if [ "$has_cli_log" = "1" ] || [ "$is_mgmt_first" = "1" ]; then
    return 0
  fi
  if [ "$cli_srv_alive" = "1" ]; then
    if [ "$explicit_srv" = "1" ] || [ "$first_pos" = "agentview" ] || [ "$cli_auto_start" = "1" ]; then
      return 0
    fi
  fi
  return 10
}
for entry in /proc/[0-9]*; do
  [ "$entry" = "/proc/$$" ] && continue
  comm_val=$(cat "$entry/comm" 2>/dev/null) || continue
  is_agy=0
  if [ "$comm_val" = "agy" ]; then
    is_agy=1
  else
    argv0=$(tr '\n' ' ' < "$entry/cmdline" 2>/dev/null | tr '\0' '\n' | head -n 1)
    case "$argv0" in
      agy|*/agy) is_agy=1 ;;
    esac
  fi
  if [ "$is_agy" = "1" ]; then
    if tr '\n' ' ' < "$entry/cmdline" 2>/dev/null | tr '\0' '\n' | classify_agy_cmdline; then
      :
    else
      [ "$?" -eq 10 ] && exit 10
    fi
  fi
done
exit 0
"#;

#[cfg(target_os = "windows")]
const WSL_ATOMIC_SYNC_SH: &str = r#"
umask 077
IFS= read -r uni_line || exit 1
IFS= read -r std_line || exit 1
IFS= read -r acc_line || exit 1
IFS= read -r uni_flag || exit 1
IFS= read -r legacy_line || true
IFS= read -r cli_auto_flag || cli_auto_flag="0"
mkdir -p "$HOME/.gemini/antigravity-cli" "$HOME/.gemini/antigravity" || exit 1
write_atom() {
  tmp="$1.tmp.$$"
  printf '%s\n' "$2" > "$tmp" && mv -f "$tmp" "$1"
}
write_atom "$HOME/.gemini/jetski-standalone-oauth-token-unified" "$uni_line" || exit 1
write_atom "$HOME/.gemini/antigravity-cli/antigravity-oauth-token-unified" "$uni_line" || exit 1
write_atom "$HOME/.gemini/antigravity/antigravity-oauth-token-unified" "$uni_line" || exit 1
write_atom "$HOME/.gemini/jetski-standalone-oauth-token" "$std_line" || exit 1
write_atom "$HOME/.gemini/antigravity-cli/antigravity-oauth-token" "$std_line" || exit 1
write_atom "$HOME/.gemini/antigravity/antigravity-oauth-token" "$std_line" || exit 1
write_atom "$HOME/.gemini/google_accounts.json" "$acc_line" || exit 1
if [ "$uni_flag" = "1" ]; then
  write_atom "$HOME/.gemini/antigravity-unified-session" "1" || exit 1
  write_atom "$HOME/.gemini/jetski-standalone-oauth-token-unified-session" "1" || exit 1
  write_atom "$HOME/.gemini/antigravity-cli/antigravity-oauth-token-unified-session" "1" || exit 1
  write_atom "$HOME/.gemini/antigravity/antigravity-oauth-token-unified-session" "1" || exit 1
else
  rm -f \
    "$HOME/.gemini/antigravity-unified-session" \
    "$HOME/.gemini/jetski-standalone-oauth-token-unified-session" \
    "$HOME/.gemini/antigravity-cli/antigravity-oauth-token-unified-session" \
    "$HOME/.gemini/antigravity/antigravity-oauth-token-unified-session"
fi
if [ -n "$legacy_line" ]; then
  write_atom "$HOME/.gemini/oauth_creds.json" "$legacy_line" || exit 1
else
  rm -f "$HOME/.gemini/oauth_creds.json"
fi
if [ "$cli_auto_flag" = "1" ]; then
  st="$HOME/.gemini/antigravity-cli/settings.json"
  if [ ! -s "$st" ]; then
    write_atom "$st" '{"sharedServer":"auto-start"}' || true
  elif ! grep -Eq '"shared_?[sS]erver"[[:space:]]*:' "$st" 2>/dev/null; then
    if command -v python3 >/dev/null 2>&1; then
      python3 -c 'import json,os,sys
p=sys.argv[1]
try:
  with open(p,"r",encoding="utf-8") as f: d=json.load(f)
  if isinstance(d,dict) and "sharedServer" not in d and "shared_server" not in d:
    d["sharedServer"]="auto-start"
    t=p+".tmp."+str(os.getpid())
    with open(t,"w",encoding="utf-8") as out: json.dump(d,out,indent=2); out.write("\n")
    os.replace(t,p)
except Exception:
  pass' "$st" 2>/dev/null || true
    fi
  fi
fi
"#;

/// Complete single-line-framed credential bundle piped over `stdin` into running WSL distros
/// so headless Linux `agy` CLI (`v1.6.5+` `compositeTokenStorage`) sees synchronized Unified +
/// Standard + `antigravity-cli` file-fallback slots with zero secrets in `argv`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WslSyncBundle {
    pub unified_json: String,
    pub standard_json: String,
    pub accounts_json: String,
    pub has_unified: bool,
    pub oauth_creds_json: Option<String>,
    pub auto_enable_cli_shared_server: bool,
}

impl WslSyncBundle {
    pub fn from_profile(profile: &AccountProfile) -> Result<Self, String> {
        Self::from_profile_with_options(profile, true)
    }

    pub fn from_profile_with_options(
        profile: &AccountProfile,
        auto_enable_cli_shared_server: bool,
    ) -> Result<Self, String> {
        let unified_json = build_unified_slot_wire(None, profile, false)?;
        let standard_json = build_standard_slot_wire(None, profile, false)?;
        let has_unified = profile.unified_grant().is_some();
        let accounts_json = serde_json::to_string(&serde_json::json!({
            "active": profile.email,
            "old": []
        }))
        .map_err(|e| format!("Failed serializing WSL google_accounts.json: {}", e))?;

        let oauth_creds_json = if let Some((_, std_grant)) = profile.standard_slot_grant() {
            let expiry_ms = if std_grant.expires_at > 10_000_000_000 {
                std_grant.expires_at
            } else {
                std_grant.expires_at.saturating_mul(1000)
            };
            Some(
                serde_json::to_string(&serde_json::json!({
                    "access_token": std_grant.access_token,
                    "refresh_token": std_grant.refresh_token,
                    "token_type": "Bearer",
                    "expiry_date": expiry_ms,
                    "id_token": std_grant.id_token,
                }))
                .map_err(|e| format!("Failed serializing WSL oauth_creds.json: {}", e))?,
            )
        } else {
            None
        };

        Ok(Self {
            unified_json,
            standard_json,
            accounts_json,
            has_unified,
            oauth_creds_json,
            auto_enable_cli_shared_server,
        })
    }

    pub fn to_stdin_payload(&self) -> Vec<u8> {
        let flag = if self.has_unified { "1" } else { "0" };
        let legacy = self.oauth_creds_json.as_deref().unwrap_or("");
        let cli_auto = if self.auto_enable_cli_shared_server {
            "1"
        } else {
            "0"
        };
        format!(
            "{}\n{}\n{}\n{}\n{}\n{}\n",
            self.unified_json, self.standard_json, self.accounts_json, flag, legacy, cli_auto
        )
        .into_bytes()
    }
}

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

#[cfg(any(target_os = "windows", test))]
async fn run_command_with_stdin_timeout(
    mut cmd: tokio::process::Command,
    stdin_payload: Option<&[u8]>,
    budget: Duration,
    label: &str,
) -> Result<std::process::Output, String> {
    use std::process::Stdio;
    use tokio::io::AsyncWriteExt;

    cmd.kill_on_drop(true)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .stdin(if stdin_payload.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        });

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Failed spawning {}: {}", label, e))?;

    let stdin_writer = child.stdin.take();
    tokio::time::timeout(budget, async {
        let write_fut = async move {
            if let (Some(bytes), Some(mut writer)) = (stdin_payload, stdin_writer) {
                if let Err(err) = writer.write_all(bytes).await {
                    if err.kind() == std::io::ErrorKind::BrokenPipe {
                        return Ok(Some(err));
                    }
                    return Err(format!("Failed writing {} stdin: {}", label, err));
                }
                if let Err(err) = writer.shutdown().await {
                    if err.kind() == std::io::ErrorKind::BrokenPipe {
                        return Ok(Some(err));
                    }
                    return Err(format!("Failed closing {} stdin: {}", label, err));
                }
            }
            Ok(None)
        };
        let wait_fut = async move {
            child
                .wait_with_output()
                .await
                .map_err(|e| format!("{} execution error: {}", label, e))
        };

        let (broken_pipe, output) = tokio::try_join!(write_fut, wait_fut)?;
        if let Some(err) = broken_pipe {
            if output.status.success() {
                return Err(format!(
                    "{} closed stdin before reading payload: {}",
                    label, err
                ));
            }
        }
        Ok(output)
    })
    .await
    .map_err(|_| format!("{} exceeded {:?} timeout", label, budget))?
}

#[cfg(target_os = "windows")]
async fn exec_wsl_async(
    args: &[&str],
    stdin_payload: Option<&[u8]>,
    budget: Duration,
) -> Result<std::process::Output, String> {
    use tokio::process::Command;

    let mut cmd = Command::new("wsl.exe");
    cmd.args(args).creation_flags(NO_CONSOLE_WINDOW_FLAG);
    run_command_with_stdin_timeout(cmd, stdin_payload, budget, "wsl.exe").await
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

/// Fan out per-distro standalone `agy` CLI safety probes concurrently using `tokio::task::JoinSet`,
/// preserving strict fail-closed aggregation (`ActiveSession` or `Unverifiable` from ANY distro
/// aborts `--auto`) while bounding multi-distro wall-clock latency to `O(max_distro)`.
pub async fn probe_wsl_distros_concurrently<F, Fut>(
    distros: Vec<String>,
    probe_fn: F,
) -> WslCliSafety
where
    F: Fn(String) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = WslCliSafety> + Send + 'static,
{
    if distros.is_empty() {
        return WslCliSafety::Idle;
    }

    let probe_fn = Arc::new(probe_fn);
    let mut join_set = tokio::task::JoinSet::new();
    for distro in distros {
        let f = Arc::clone(&probe_fn);
        join_set.spawn(async move { f(distro).await });
    }

    let mut first_active: Option<String> = None;
    let mut first_unverifiable: Option<String> = None;

    while let Some(joined) = join_set.join_next().await {
        match joined {
            Ok(WslCliSafety::Idle) => {}
            Ok(WslCliSafety::ActiveSession(distro)) => {
                if first_active.is_none() {
                    first_active = Some(distro);
                }
            }
            Ok(WslCliSafety::Unverifiable(reason)) => {
                if first_unverifiable.is_none() {
                    first_unverifiable = Some(reason);
                }
            }
            Err(err) => {
                if first_unverifiable.is_none() {
                    first_unverifiable = Some(format!("WSL probe worker join error: {}", err));
                }
            }
        }
    }

    if let Some(distro) = first_active {
        return WslCliSafety::ActiveSession(distro);
    }
    if let Some(reason) = first_unverifiable {
        return WslCliSafety::Unverifiable(reason);
    }
    WslCliSafety::Idle
}

/// Fan out per-distro credential sync calls concurrently via `tokio::task::JoinSet` and count
/// how many running WSL distros synced cleanly.
pub async fn sync_wsl_distros_concurrently<F, Fut>(distros: Vec<String>, sync_fn: F) -> usize
where
    F: Fn(String) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = bool> + Send + 'static,
{
    if distros.is_empty() {
        return 0;
    }

    let sync_fn = Arc::new(sync_fn);
    let mut join_set = tokio::task::JoinSet::new();
    for distro in distros {
        let f = Arc::clone(&sync_fn);
        join_set.spawn(async move { f(distro).await });
    }

    let mut synced_count = 0usize;
    while let Some(joined) = join_set.join_next().await {
        if matches!(joined, Ok(true)) {
            synced_count += 1;
        }
    }
    synced_count
}

#[cfg(target_os = "windows")]
async fn probe_wsl_standalone_agy_async(distro: String) -> WslCliSafety {
    match exec_wsl_async(
        &["-d", &distro, "--", "sh", "-s"],
        Some(PROC_SCAN_SH.as_bytes()),
        Duration::from_secs(2),
    )
    .await
    {
        Ok(out) if out.status.code() == Some(10) => WslCliSafety::ActiveSession(distro),
        Ok(out) if out.status.code() == Some(0) => WslCliSafety::Idle,
        Ok(out) => WslCliSafety::Unverifiable(format!(
            "unexpected probe code {:?} in '{}'",
            out.status.code(),
            distro
        )),
        Err(err) => WslCliSafety::Unverifiable(err),
    }
}

/// Fail-closed async `/proc` check across all running WSL distributions before an automatic switch.
/// Fans out across running distros concurrently (`--running` only; never boots stopped distros).
#[cfg(target_os = "windows")]
pub async fn check_wsl_agy_safety_async() -> WslCliSafety {
    if let Some(st) = crate::sandbox::read_runtime_state() {
        if let Some(reason) = st.wsl_unverifiable_reason {
            return WslCliSafety::Unverifiable(reason);
        }
        if let Some(distro) = st.wsl_active_distro {
            return WslCliSafety::ActiveSession(distro);
        }
        return WslCliSafety::Idle;
    }
    let distros = match list_active_distros_async().await {
        Ok(list) => list,
        Err(err) => return WslCliSafety::Unverifiable(err),
    };

    probe_wsl_distros_concurrently(distros, probe_wsl_standalone_agy_async).await
}

#[cfg(not(target_os = "windows"))]
pub async fn check_wsl_agy_safety_async() -> WslCliSafety {
    if let Some(st) = crate::sandbox::read_runtime_state() {
        if let Some(reason) = st.wsl_unverifiable_reason {
            return WslCliSafety::Unverifiable(reason);
        }
        if let Some(distro) = st.wsl_active_distro {
            return WslCliSafety::ActiveSession(distro);
        }
    }
    WslCliSafety::Idle
}

fn sync_wsl_bundle_into_sandbox(
    root: &std::path::Path,
    profile: &AccountProfile,
    auto_enable_cli_shared_server: bool,
) -> Result<usize, String> {
    use crate::targets::keyring_store::{
        ensure_cli_shared_server_auto_start_in_dir, write_gemini_fallback_files_in_dir,
    };
    let wsl_gemini = root.join("wsl-home").join(".gemini");
    write_gemini_fallback_files_in_dir(&wsl_gemini, profile)?;
    if auto_enable_cli_shared_server {
        let _ = ensure_cli_shared_server_auto_start_in_dir(&wsl_gemini);
    }
    Ok(1)
}

/// Synchronize `~/.gemini` Unified + Standard + `antigravity-cli` fallback files into any
/// **already running** WSL distribution (never boots stopped distros).
pub async fn sync_credentials_to_wsl_async(profile: &AccountProfile) -> Result<usize, String> {
    sync_credentials_to_wsl_with_options_async(profile, true).await
}

#[cfg(target_os = "windows")]
async fn sync_wsl_credentials_async(distro: String, payload: Arc<Vec<u8>>) -> bool {
    exec_wsl_async(
        &["-d", &distro, "--", "sh", "-c", WSL_ATOMIC_SYNC_SH],
        Some(payload.as_slice()),
        Duration::from_secs(4),
    )
    .await
    .is_ok_and(|o| o.status.success())
}

#[cfg(target_os = "windows")]
pub async fn sync_credentials_to_wsl_with_options_async(
    profile: &AccountProfile,
    auto_enable_cli_shared_server: bool,
) -> Result<usize, String> {
    if let Some(root) = crate::sandbox::sandbox_root() {
        return sync_wsl_bundle_into_sandbox(&root, profile, auto_enable_cli_shared_server);
    }
    let distros = list_active_distros_async().await.unwrap_or_default();
    if distros.is_empty() {
        return Ok(0);
    }

    let payload = Arc::new(
        WslSyncBundle::from_profile_with_options(profile, auto_enable_cli_shared_server)?
            .to_stdin_payload(),
    );

    let synced_count = sync_wsl_distros_concurrently(distros, move |distro| {
        let payload_clone = Arc::clone(&payload);
        sync_wsl_credentials_async(distro, payload_clone)
    })
    .await;
    Ok(synced_count)
}

#[cfg(not(target_os = "windows"))]
pub async fn sync_credentials_to_wsl_with_options_async(
    profile: &AccountProfile,
    auto_enable_cli_shared_server: bool,
) -> Result<usize, String> {
    if let Some(root) = crate::sandbox::sandbox_root() {
        return sync_wsl_bundle_into_sandbox(&root, profile, auto_enable_cli_shared_server);
    }
    Ok(0)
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

    #[test]
    fn builds_complete_wsl_sync_bundle_across_standard_unified_and_dual_accounts() {
        use crate::domain::{GrantTrack, OAuthGrant};
        use crate::targets::keyring_store::parse_stored_grant_wire;
        use std::collections::BTreeMap;

        let mk_grant = |rt: &str| OAuthGrant {
            access_token: "ya29.test_access".into(),
            refresh_token: rt.into(),
            expires_in: 3600,
            expires_at: 1_900_000_000,
            token_type: "Bearer".into(),
            id_token: None,
        };

        // 1. Standard-only -> unified slot MUST be `token: null`, has_unified = false
        let mut std_grants = BTreeMap::new();
        std_grants.insert(GrantTrack::Standard, mk_grant("1//0g_std"));
        let std_profile = AccountProfile {
            id: "acc-std".into(),
            email: "std@gmail.com".into(),
            display_name: None,
            project_id: None,
            tier_checked_at: None,
            tier_id_checked: false,
            preferred_track: GrantTrack::Standard,
            grants: std_grants,
            telemetry: None,
            quota: None,
            disabled: false,
            banned: false,
            validation_blocked: false,
            validation_url: None,
            appeal_url: None,
            created_at: 1,
            last_used: 1,
        };
        let b_std = WslSyncBundle::from_profile(&std_profile).unwrap();
        assert!(!b_std.has_unified);
        assert!(b_std.oauth_creds_json.is_some());
        assert!(b_std
            .standard_json
            .contains("\"aicode_scope_sign_out_attempted_at\":"));
        assert!(
            parse_stored_grant_wire(&b_std.unified_json, GrantTrack::Unified)
                .unwrap()
                .is_none()
        );
        assert_eq!(
            parse_stored_grant_wire(&b_std.standard_json, GrantTrack::Standard)
                .unwrap()
                .unwrap()
                .refresh_token,
            "1//0g_std"
        );

        // 2. Unified-only -> unified slot populated, standard slot `token: null`, oauth_creds_json = None
        let mut uni_grants = BTreeMap::new();
        uni_grants.insert(GrantTrack::Unified, mk_grant("1//0g_uni"));
        let uni_profile = AccountProfile {
            preferred_track: GrantTrack::Unified,
            grants: uni_grants,
            email: "uni@gmail.com".into(),
            ..std_profile.clone()
        };
        let b_uni = WslSyncBundle::from_profile(&uni_profile).unwrap();
        assert!(b_uni.has_unified);
        assert!(b_uni.oauth_creds_json.is_none());
        assert_eq!(
            parse_stored_grant_wire(&b_uni.unified_json, GrantTrack::Unified)
                .unwrap()
                .unwrap()
                .refresh_token,
            "1//0g_uni"
        );
        assert!(
            parse_stored_grant_wire(&b_uni.standard_json, GrantTrack::Standard)
                .unwrap()
                .is_none()
        );

        // 3. Dual-channel -> both Unified and Standard populated, single-line framing intact
        let mut dual_grants = BTreeMap::new();
        dual_grants.insert(GrantTrack::Standard, mk_grant("1//0g_dual_std"));
        dual_grants.insert(GrantTrack::Unified, mk_grant("1//0g_dual_uni"));
        let dual_profile = AccountProfile {
            preferred_track: GrantTrack::Unified,
            grants: dual_grants,
            email: "dual@gmail.com".into(),
            ..std_profile
        };
        let b_dual = WslSyncBundle::from_profile(&dual_profile).unwrap();
        assert!(b_dual.has_unified);
        let payload = String::from_utf8(b_dual.to_stdin_payload()).unwrap();
        let lines: Vec<&str> = payload.lines().collect();
        assert_eq!(
            lines.len(),
            6,
            "WSL stdin bundle must emit exactly 6 single-line records"
        );
        assert_eq!(lines[3], "1");
        assert_eq!(lines[5], "1");
    }

    #[tokio::test]
    async fn run_command_with_stdin_timeout_bounds_blocked_stdin_writer() {
        use tokio::process::Command;

        // Spawn a child that sleeps without reading stdin and pipe a large payload that exceeds
        // OS pipe buffer capacity (~64KB), proving `write_all` is bounded by `budget` instead of
        // hanging before `tokio::time::timeout`.
        let payload = vec![b'A'; 512 * 1024];
        #[cfg(target_os = "windows")]
        let cmd = {
            let mut c = Command::new("cmd.exe");
            c.args(["/d", "/c", "ping -n 6 127.0.0.1 >nul"])
                .creation_flags(NO_CONSOLE_WINDOW_FLAG);
            c
        };
        #[cfg(not(target_os = "windows"))]
        let cmd = {
            let mut c = Command::new("/bin/sleep");
            c.arg("5");
            c
        };

        let started = std::time::Instant::now();
        let err = run_command_with_stdin_timeout(
            cmd,
            Some(&payload),
            Duration::from_millis(250),
            "test-child",
        )
        .await
        .expect_err("Hung child must hit stdin+wait timeout");
        assert!(
            err.contains("exceeded"),
            "Expected timeout error, got: {}",
            err
        );
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "Timeout helper took {:?}, suggesting stdin write was not bounded!",
            started.elapsed()
        );
    }

    #[test]
    fn wsl_proc_scan_script_checks_no_server_before_exemptions_and_handles_remote_control_parity() {
        // 1. Structural invariants (cross-OS):
        assert!(!PROC_SCAN_SH.contains("*language_server*"));
        assert!(!PROC_SCAN_SH.contains("*\" -h\"*"));
        let no_server_pos = PROC_SCAN_SH
            .find("--no-server|--no-server=*)")
            .expect("missing exact --no-server match");
        let hub_pos = PROC_SCAN_SH
            .find("--hub|--hub=*")
            .expect("missing exact --hub match");
        let rc_pos = PROC_SCAN_SH
            .find("if [ \"$first_pos\" = \"remote-control\" ]; then")
            .expect("missing remote-control parity block in PROC_SCAN_SH");
        assert!(no_server_pos < hub_pos);
        assert!(no_server_pos < rc_pos);

        // 2. Live POSIX `/bin/sh` execution on Unix proving real shell tokenization parity!
        #[cfg(unix)]
        {
            use std::io::Write;
            use std::process::{Command, Stdio};

            // Extract `classify_agy_cmdline()` definition from `PROC_SCAN_SH`
            let fn_start = PROC_SCAN_SH
                .find("classify_agy_cmdline()")
                .expect("classify_agy_cmdline fn");
            let loop_start = PROC_SCAN_SH
                .find("for entry in /proc/[0-9]*;")
                .expect("proc loop");
            let fn_body = &PROC_SCAN_SH[fn_start..loop_start];
            let harness = format!(
                "cli_srv_alive=0\ncli_auto_start=0\n{}\ntr '\\n' ' ' | tr '\\0' '\\n' | classify_agy_cmdline\nexit $?\n",
                fn_body
            );

            let eval_cmdline = |argv: &[&str]| -> i32 {
                let mut child = Command::new("/bin/sh")
                    .args(["-c", &harness])
                    .stdin(Stdio::piped())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                    .expect("spawn /bin/sh");
                if let Some(mut stdin) = child.stdin.take() {
                    let mut payload = Vec::new();
                    for tok in argv {
                        payload.extend_from_slice(tok.as_bytes());
                        payload.push(0);
                    }
                    let _ = stdin.write_all(&payload);
                }
                child.wait().expect("wait /bin/sh").code().unwrap_or(-1)
            };

            // Managed `remote-control` daemon & admin commands -> exit 0 (safe)
            assert_eq!(eval_cmdline(&["agy", "remote-control", "start"]), 0);
            assert_eq!(eval_cmdline(&["agy", "remote-control", "run"]), 0);
            assert_eq!(eval_cmdline(&["agy", "remote-control", "serve"]), 0);
            assert_eq!(eval_cmdline(&["agy", "remote-control", "stop"]), 0);
            assert_eq!(eval_cmdline(&["agy", "remote-control", "status"]), 0);
            assert_eq!(
                eval_cmdline(&["agy", "--port", "9090", "remote-control", "start"]),
                0
            );

            // Fail-closed standalone `--no-server` / prompt / `--` trailing args -> exit 10
            assert_eq!(
                eval_cmdline(&["agy", "--no-server", "remote-control", "start"]),
                10
            );
            assert_eq!(
                eval_cmdline(&["agy", "--prompt", "remote-control start"]),
                10
            );
            assert_eq!(
                eval_cmdline(&["agy", "run", "--", "remote-control", "start"]),
                10
            );
        }
    }

    #[tokio::test]
    async fn concurrent_wsl_probe_and_sync_fanout_aggregates_fail_closed_in_parallel() {
        // 1. 1 Active + 2 Idle -> ActiveSession, executing concurrently (`O(max_distro)`)
        let started = std::time::Instant::now();
        let active_res = probe_wsl_distros_concurrently(
            vec![
                "Ubuntu-Idle-1".into(),
                "Ubuntu-Active".into(),
                "Debian-Idle-2".into(),
            ],
            |distro| async move {
                tokio::time::sleep(Duration::from_millis(120)).await;
                if distro == "Ubuntu-Active" {
                    WslCliSafety::ActiveSession(distro)
                } else {
                    WslCliSafety::Idle
                }
            },
        )
        .await;
        assert_eq!(
            active_res,
            WslCliSafety::ActiveSession("Ubuntu-Active".into())
        );
        assert!(
            started.elapsed() < Duration::from_millis(320),
            "Concurrent 3-distro probe took {:?}; expected parallel O(max_distro) execution",
            started.elapsed()
        );

        // 2. 1 Unverifiable + 2 Idle -> Unverifiable (fail-closed)
        let unv_res = probe_wsl_distros_concurrently(
            vec!["Ubuntu-1".into(), "Fedora-Hung".into(), "Alpine-3".into()],
            |distro| async move {
                if distro == "Fedora-Hung" {
                    WslCliSafety::Unverifiable("timed out".into())
                } else {
                    WslCliSafety::Idle
                }
            },
        )
        .await;
        assert_eq!(unv_res, WslCliSafety::Unverifiable("timed out".into()));

        // 3. All Idle -> Idle; Empty -> Idle
        assert_eq!(
            probe_wsl_distros_concurrently(vec!["U1".into(), "U2".into()], |_| async {
                WslCliSafety::Idle
            })
            .await,
            WslCliSafety::Idle
        );
        assert_eq!(
            probe_wsl_distros_concurrently(Vec::new(), |_| async {
                WslCliSafety::ActiveSession("never".into())
            })
            .await,
            WslCliSafety::Idle
        );

        // 4. Concurrent sync counts successes cleanly in parallel
        let sync_started = std::time::Instant::now();
        let synced = sync_wsl_distros_concurrently(
            vec!["U1".into(), "U2-fail".into(), "U3".into()],
            |distro| async move {
                tokio::time::sleep(Duration::from_millis(120)).await;
                distro != "U2-fail"
            },
        )
        .await;
        assert_eq!(synced, 2);
        assert!(
            sync_started.elapsed() < Duration::from_millis(320),
            "Concurrent 3-distro sync took {:?}",
            sync_started.elapsed()
        );
    }
}
