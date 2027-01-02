use crate::domain::AccountProfile;
use std::io::Write;
use std::process::{Command, Stdio};

#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x08000000;

/// Resolves the primary OAuth refresh token to copy for a given vault account.
/// Returns `(refresh_token, channel_label)` without logging or exposing the token.
pub fn resolve_account_refresh_token(profile: &AccountProfile) -> Result<(String, String), String> {
    if let Some((track, grant)) = profile.primary_grant() {
        let rt = grant.refresh_token.trim();
        if !rt.is_empty() {
            return Ok((rt.to_string(), track.as_label().to_string()));
        }
    }
    Err(format!(
        "Account '{}' does not have a stored refresh token.",
        profile.email
    ))
}

fn pipe_to_command(program: &str, args: &[&str], text: &str) -> Result<(), std::io::Error> {
    let mut cmd = Command::new(program);
    cmd.args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null());

    #[cfg(target_os = "windows")]
    {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let mut child = cmd.spawn()?;
    let write_res = if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(text.as_bytes())
    } else {
        Ok(())
    };
    let wait_res = child.wait();
    write_res?;
    let status = wait_res?;
    if status.success() {
        Ok(())
    } else {
        Err(std::io::Error::other(format!(
            "{} exited with status {}",
            program, status
        )))
    }
}

fn copy_text_to_sandbox_dir(sb: &std::path::Path, text: &str) -> Result<(), String> {
    std::fs::create_dir_all(sb)
        .map_err(|e| format!("Failed creating sandbox directory {:?}: {}", sb, e))?;
    crate::vault::write_atomic_private(&sb.join("clipboard.txt"), text.as_bytes())
}

/// Copies a secret string directly into the OS clipboard via child stdin so the secret
/// never appears in process argv, stdout, IPC JSON envelopes, or logs.
pub fn copy_text_to_clipboard(text: &str) -> Result<(), String> {
    if let Some(sb) = crate::sandbox::sandbox_root() {
        return copy_text_to_sandbox_dir(&sb, text);
    }

    #[cfg(target_os = "windows")]
    {
        pipe_to_command("clip.exe", &[], text)
            .map_err(|e| format!("Failed writing to Windows clipboard via clip.exe: {}", e))
    }

    #[cfg(target_os = "macos")]
    {
        pipe_to_command("pbcopy", &[], text)
            .map_err(|e| format!("Failed writing to macOS clipboard via pbcopy: {}", e))
    }

    #[cfg(target_os = "linux")]
    {
        let candidates: &[(&str, &[&str])] = &[
            ("wl-copy", &[]),
            ("xclip", &["-selection", "clipboard"]),
            ("xsel", &["--clipboard", "--input"]),
        ];
        let mut last_err = String::new();
        for (prog, args) in candidates {
            match pipe_to_command(prog, args, text) {
                Ok(()) => return Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => last_err = format!("{}: {}", prog, e),
            }
        }
        if !last_err.is_empty() {
            return Err(format!("Failed writing to Linux clipboard ({})", last_err));
        }
        Err("Clipboard utility (wl-copy, xclip, or xsel) not found. Use 'Export Account Backup…' in headless/SSH environments.".to_string())
    }

    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    {
        let _ = text;
        Err("Clipboard copy is unsupported on this platform.".to_string())
    }
}

pub fn copy_account_token_with_sink<F>(
    profile: &AccountProfile,
    write_sink: F,
) -> Result<String, String>
where
    F: FnOnce(&str) -> Result<(), String>,
{
    let (token, channel) = resolve_account_refresh_token(profile)?;
    write_sink(&token)?;
    Ok(channel)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{GrantTrack, OAuthGrant};
    use std::collections::BTreeMap;

    fn sample_profile(track: GrantTrack, refresh: &str) -> AccountProfile {
        let mut grants = BTreeMap::new();
        if !refresh.trim().is_empty() {
            grants.insert(
                track,
                OAuthGrant {
                    access_token: "ya29.fake".into(),
                    refresh_token: refresh.into(),
                    expires_in: 3600,
                    expires_at: 0,
                    token_type: "Bearer".into(),
                    id_token: None,
                },
            );
        }
        AccountProfile {
            id: "acc-1".into(),
            email: "bob@studio.dev".into(),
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
            created_at: 0,
            last_used: 0,
        }
    }

    #[test]
    fn resolves_primary_refresh_token_and_invokes_sink() {
        let acc = sample_profile(GrantTrack::Standard, "1//0g_primary_rt");
        let mut captured = String::new();
        let ch = copy_account_token_with_sink(&acc, |secret| {
            captured = secret.to_string();
            Ok(())
        })
        .unwrap();
        assert_eq!(ch, "standard");
        assert_eq!(captured, "1//0g_primary_rt");
    }

    #[test]
    fn returns_error_when_no_refresh_token_stored() {
        let acc = sample_profile(GrantTrack::Unified, "   ");
        let err = resolve_account_refresh_token(&acc).unwrap_err();
        assert!(err.contains("bob@studio.dev"));
    }

    #[test]
    fn copy_text_to_sandbox_dir_creates_missing_directory() {
        let tmp = tempfile::tempdir().unwrap();
        let nested_sb = tmp.path().join("deep").join("missing-sandbox");
        assert!(!nested_sb.exists());
        copy_text_to_sandbox_dir(&nested_sb, "1//0g_sandbox_clip_secret").unwrap();
        let content = std::fs::read_to_string(nested_sb.join("clipboard.txt")).unwrap();
        assert_eq!(content, "1//0g_sandbox_clip_secret");
    }

    #[test]
    fn pipe_to_command_reaps_child_even_when_write_or_exit_fails() {
        let large_payload = "x".repeat(256 * 1024);
        #[cfg(target_os = "windows")]
        let res = pipe_to_command("cmd.exe", &["/C", "exit", "1"], &large_payload);
        #[cfg(not(target_os = "windows"))]
        let res = pipe_to_command("sh", &["-c", "exit 1"], &large_payload);
        assert!(res.is_err());
    }
}
