//! Async `tokio::process`-backed WSL (`wsl.exe`) safety probe and credential forwarder.

use crate::domain::AccountProfile;
use crate::targets::keyring_store::{build_standard_slot_wire, build_unified_slot_wire};
use std::collections::HashSet;
#[cfg(target_os = "windows")]
use std::time::Duration;

#[cfg(target_os = "windows")]
const NO_CONSOLE_WINDOW_FLAG: u32 = 0x0800_0000;

#[cfg(target_os = "windows")]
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
for entry in /proc/[0-9]*; do
  [ "$entry" = "/proc/$$" ] && continue
  comm_val=$(cat "$entry/comm" 2>/dev/null) || continue
  cmdline_flat=$(tr '\0' ' ' < "$entry/cmdline" 2>/dev/null) || continue
  is_agy=0
  if [ "$comm_val" = "agy" ]; then
    is_agy=1
  else
    argv0=$(tr '\0' '\n' < "$entry/cmdline" 2>/dev/null | head -n 1)
    case "$argv0" in
      agy|*/agy) is_agy=1 ;;
    esac
  fi
  if [ "$is_agy" = "1" ]; then
    case "$cmdline_flat" in
      *--hub*|*--hub-port*|*--standalone*|*--subclient_type*|*--lsp*|*language_server*|*cli-server.log*) continue ;;
      *" server run"*|*" server start"*|*" server stop"*|*" server status"*|*" server restart"*) continue ;;
      *" --help"*|*" -h"*|*" --version"*) continue ;;
    esac
    case "$cmdline_flat" in
      *--no-server*) exit 10 ;;
    esac
    if [ "$cli_srv_alive" = "1" ]; then
      case "$cmdline_flat" in
        *--server*|*" agentview"*) continue ;;
      esac
      if [ "$cli_auto_start" = "1" ]; then
        continue
      fi
    fi
    exit 10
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
        GeminiFileScope,
    };
    let wsl_gemini = root.join("wsl-home").join(".gemini");
    write_gemini_fallback_files_in_dir(&wsl_gemini, profile, GeminiFileScope::AllLocal)?;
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

    let payload = WslSyncBundle::from_profile_with_options(profile, auto_enable_cli_shared_server)?
        .to_stdin_payload();

    let mut synced_count = 0usize;
    for distro in distros {
        let ok = exec_wsl_async(
            &["-d", &distro, "--", "sh", "-c", WSL_ATOMIC_SYNC_SH],
            Some(&payload),
            Duration::from_secs(4),
        )
        .await
        .is_ok_and(|o| o.status.success());

        if ok {
            synced_count += 1;
        }
    }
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
}
