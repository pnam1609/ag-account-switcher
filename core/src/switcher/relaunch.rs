use crate::protocol::PrepareRelaunchResponse;
use crate::switcher::{cascade_resume, hub_rpc};
use crate::targets::keyring_store::{
    write_gemini_fallback_files, write_standard_slot, write_unified_slot, GeminiFileScope,
};
use crate::targets::vscdb_store::sync_offline_onboarding_stores;
use crate::targets::wsl_bridge::sync_credentials_to_wsl_blocking;
use crate::targets::{
    parse_targets_spec, prepare_account_for_switch, runtime_probe, AgyCliAdapter, ClientTarget,
    DesktopClientAdapter, IdeClientAdapter,
};
use crate::utils::redact::redact_secrets;
use crate::vault::Vault;
use serde::{Deserialize, Serialize};
use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;
use std::thread;
use std::time::{Duration, Instant};
use uuid::Uuid;

const RELAUNCH_SPEC_FILE: &str = ".relaunch.json";
const RELAUNCH_LOG_FILE: &str = "relaunch.log";
const RELAUNCH_TTL_SECS: i64 = 300;
const HOST_EXIT_TIMEOUT_SECS: u64 = 120;
const HOST_POLL_INTERVAL_MS: u64 = 80;
const HUB_RELEASE_AFTER_WINDOW_CLOSE_MS: u64 = 800;
const HUB_RELEASE_CHECK_INTERVAL_MS: u64 = 400;
const SAME_APP_CHILD_GRACE_MS: u64 = 1_500;
const POST_EXIT_SETTLE_MS: u64 = 180;
const POST_RELAUNCH_CASCADE_GUARD_SECS: u64 = 14;

/// Short-lived handoff payload stored at `~/.antigravity-switcher/.relaunch.json` under `.vault.lock`.
/// Strictly contains ZERO raw OAuth tokens or secrets.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RelaunchSpec {
    pub nonce: String,
    pub account_id: String,
    pub host_root_pid: u32,
    pub host_kind: String, // "vscode" | "classic" | "ide"
    pub exe_path: PathBuf,
    pub relaunch_args: Vec<String>,
    pub targets: Vec<String>,
    pub sync_wsl: bool,
    #[serde(default)]
    pub running_cascade_ids: Vec<String>,
    pub created_at_unix: i64,
}

fn append_relaunch_log(vault: &Vault, message: &str) {
    let safe = redact_secrets(message);
    let log_path = vault.root().join(RELAUNCH_LOG_FILE);
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(log_path) {
        let ts = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        let _ = writeln!(f, "[{}] {}", ts, safe);
    }
}

pub fn write_relaunch_spec(vault: &Vault, spec: &RelaunchSpec) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(spec)
        .map_err(|e| format!("Failed serializing relaunch spec: {}", e))?;
    vault.write_aux_file_locked(RELAUNCH_SPEC_FILE, &bytes)?;
    Ok(())
}

pub fn read_validated_relaunch_spec(
    vault: &Vault,
    expected_nonce: &str,
    now_unix: i64,
) -> Result<RelaunchSpec, String> {
    let Some(bytes) = vault.read_aux_file_locked(RELAUNCH_SPEC_FILE)? else {
        return Err("Relaunch handoff file not found".to_string());
    };
    let spec: RelaunchSpec = serde_json::from_slice(&bytes)
        .map_err(|e| format!("Invalid relaunch handoff JSON: {}", e))?;
    if spec.nonce != expected_nonce {
        return Err("Relaunch handoff nonce mismatch (superseded by newer request)".to_string());
    }
    let age = now_unix.saturating_sub(spec.created_at_unix);
    if !(-5..=RELAUNCH_TTL_SECS).contains(&age) {
        vault.remove_aux_file_locked(RELAUNCH_SPEC_FILE);
        return Err(format!(
            "Relaunch handoff expired (age={}s > {}s)",
            age, RELAUNCH_TTL_SECS
        ));
    }
    Ok(spec)
}

pub fn read_matching_relaunch_spec_post_exit(
    vault: &Vault,
    expected_nonce: &str,
) -> Result<RelaunchSpec, String> {
    let Some(bytes) = vault.read_aux_file_locked(RELAUNCH_SPEC_FILE)? else {
        return Err("Relaunch handoff file not found after host exit".to_string());
    };
    let spec: RelaunchSpec = serde_json::from_slice(&bytes)
        .map_err(|e| format!("Invalid relaunch handoff JSON: {}", e))?;
    if spec.nonce != expected_nonce {
        return Err("Relaunch handoff nonce mismatch (superseded by newer request)".to_string());
    }
    Ok(spec)
}

pub fn clear_relaunch_spec_if_matching(vault: &Vault, expected_nonce: &str) {
    if let Ok(Some(bytes)) = vault.read_aux_file_locked(RELAUNCH_SPEC_FILE) {
        if let Ok(spec) = serde_json::from_slice::<RelaunchSpec>(&bytes) {
            if spec.nonce == expected_nonce {
                vault.remove_aux_file_locked(RELAUNCH_SPEC_FILE);
            }
        }
    }
}

pub async fn prepare_host_relaunch(
    vault: &Vault,
    account_id: &str,
    host_pid: u32,
    targets_spec: &str,
    sync_wsl: bool,
) -> Result<PrepareRelaunchResponse, String> {
    let target_list = parse_targets_spec(targets_spec)?;
    let host = runtime_probe::resolve_host_root_process(host_pid)?;

    let profile = prepare_account_for_switch(vault, account_id).await?;
    let running_cascade_ids =
        hub_rpc::collect_running_cascade_ids_for_host_root(host.root_pid).await;

    let nonce = Uuid::new_v4().simple().to_string();
    let spec = RelaunchSpec {
        nonce: nonce.clone(),
        account_id: profile.id.clone(),
        host_root_pid: host.root_pid,
        host_kind: host.host_kind.to_string(),
        exe_path: host.exe_path.clone(),
        relaunch_args: host.relaunch_args,
        targets: target_list.into_iter().map(str::to_string).collect(),
        sync_wsl,
        running_cascade_ids,
        created_at_unix: chrono::Utc::now().timestamp(),
    };

    write_relaunch_spec(vault, &spec)?;

    if let Err(err) =
        runtime_probe::spawn_detached_self_worker(&["finish-relaunch", "--nonce", &nonce])
    {
        clear_relaunch_spec_if_matching(vault, &nonce);
        return Err(err);
    }

    append_relaunch_log(
        vault,
        &format!(
            "Armed clean relaunch for {} (host={} pid={} active_cascades={})",
            profile.email,
            spec.host_kind,
            spec.host_root_pid,
            spec.running_cascade_ids.len()
        ),
    );

    Ok(PrepareRelaunchResponse {
        account_id: profile.id,
        email: profile.email,
        host_root_pid: spec.host_root_pid,
        host_kind: spec.host_kind,
        exe_path: spec.exe_path.to_string_lossy().to_string(),
        armed: true,
    })
}

pub fn execute_finish_relaunch(vault: &Vault, expected_nonce: &str) -> Result<(), String> {
    let now = chrono::Utc::now().timestamp();
    let spec = read_validated_relaunch_spec(vault, expected_nonce, now)?;

    let start = Instant::now();
    let deadline = start + Duration::from_secs(HOST_EXIT_TIMEOUT_SECS);
    let mut hubs_released = false;
    let mut last_renderer_check = start;

    while runtime_probe::is_host_root_pid_alive(spec.host_root_pid) {
        if Instant::now() >= deadline {
            clear_relaunch_spec_if_matching(vault, expected_nonce);
            let msg = format!(
                "Host IDE (pid={}) did not exit within {}s (quit cancelled); aborted relaunch safely.",
                spec.host_root_pid, HOST_EXIT_TIMEOUT_SECS
            );
            append_relaunch_log(vault, &msg);
            return Err(msg);
        }

        if !hubs_released
            && start.elapsed() >= Duration::from_millis(HUB_RELEASE_AFTER_WINDOW_CLOSE_MS)
            && last_renderer_check.elapsed() >= Duration::from_millis(HUB_RELEASE_CHECK_INTERVAL_MS)
        {
            last_renderer_check = Instant::now();
            if !runtime_probe::has_live_renderer_children(spec.host_root_pid) {
                hubs_released = true;
                let killed = runtime_probe::terminate_descendant_language_servers_for_pid(
                    spec.host_root_pid,
                );
                if !killed.is_empty() {
                    append_relaunch_log(
                        vault,
                        &format!(
                            "Released {} descendant agy/language_server hub(s) for host pid={}",
                            killed.len(),
                            spec.host_root_pid
                        ),
                    );
                }
            }
        }

        thread::sleep(Duration::from_millis(HOST_POLL_INTERVAL_MS));
    }

    let child_grace_deadline = Instant::now() + Duration::from_millis(SAME_APP_CHILD_GRACE_MS);
    while Instant::now() < child_grace_deadline
        && runtime_probe::has_direct_same_app_children(spec.host_root_pid, &spec.exe_path)
    {
        thread::sleep(Duration::from_millis(80));
    }

    thread::sleep(Duration::from_millis(POST_EXIT_SETTLE_MS));

    append_relaunch_log(
        vault,
        &format!(
            "Host IDE (pid={}) exited cleanly in {}ms; syncing credentials...",
            spec.host_root_pid,
            start.elapsed().as_millis()
        ),
    );

    let verified_spec = read_matching_relaunch_spec_post_exit(vault, expected_nonce)?;
    let profile = vault.load_account(&verified_spec.account_id)?;

    sync_offline_onboarding_stores(&profile.email, profile.uses_gcp_tos());

    let force_unified = verified_spec.host_kind == "classic";
    let _ = write_unified_slot(&profile, force_unified);
    let _ = write_standard_slot(&profile);
    let _ = write_gemini_fallback_files(&profile, GeminiFileScope::AllLocal);

    let wants_ide = verified_spec.targets.iter().any(|t| t == "ide");
    let wants_classic = verified_spec.targets.iter().any(|t| t == "classic");
    let wants_agy = verified_spec.targets.iter().any(|t| t == "agy");

    if wants_ide && verified_spec.host_kind == "ide" {
        let _ = IdeClientAdapter.stage_credentials(&profile, false);
    }
    if wants_classic && verified_spec.host_kind == "classic" {
        let _ = DesktopClientAdapter.stage_credentials(&profile, true);
    }
    if wants_agy {
        let _ = AgyCliAdapter.apply_switch(&profile, false, false);
    }

    let baseline_hub_files = if !verified_spec.running_cascade_ids.is_empty() {
        let snap = cascade_resume::snapshot_hub_discovery_files();
        match cascade_resume::preserve_interrupted_cascades_for_auto_resume(
            &verified_spec.running_cascade_ids,
        ) {
            Ok(restored) if restored > 0 => {
                append_relaunch_log(
                    vault,
                    &format!(
                        "Preserved {} active cascade checkpoint(s) for automatic post-restart resume",
                        restored
                    ),
                );
            }
            Ok(_) => {}
            Err(err) => {
                append_relaunch_log(
                    vault,
                    &format!("Warning: active cascade checkpoint sync skipped: {}", err),
                );
            }
        }
        snap
    } else {
        std::collections::HashSet::new()
    };

    let _ = vault.set_last_active_account(&profile.id);
    clear_relaunch_spec_if_matching(vault, expected_nonce);

    if let Err(err) = runtime_probe::start_executable_detached(
        &verified_spec.exe_path,
        &verified_spec.relaunch_args,
    ) {
        append_relaunch_log(vault, &format!("Relaunch spawn error: {}", err));
        return Err(err);
    }

    append_relaunch_log(
        vault,
        &format!(
            "Completed clean credential sync & relaunched {} for {}",
            verified_spec.host_kind, profile.email
        ),
    );

    if !verified_spec.running_cascade_ids.is_empty() {
        let reapplied = cascade_resume::guard_interrupted_cascades_until_new_hub_starts(
            &verified_spec.running_cascade_ids,
            &baseline_hub_files,
            Duration::from_secs(POST_RELAUNCH_CASCADE_GUARD_SECS),
        );
        if reapplied > 0 {
            append_relaunch_log(
                vault,
                &format!(
                    "Re-protected active cascade checkpoint {} time(s) against sibling hub overwrite during boot",
                    reapplied
                ),
            );
        }
    }

    if wants_ide && verified_spec.host_kind != "ide" {
        let _ = IdeClientAdapter.apply_switch(&profile, false, false);
    }
    if wants_classic && verified_spec.host_kind != "classic" {
        let _ = DesktopClientAdapter.apply_switch(&profile, false, false);
    }
    if verified_spec.sync_wsl {
        let _ = sync_credentials_to_wsl_blocking(&profile);
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn roundtrip_spec_validates_nonce_expiry_and_cleans_up_handoff_file() {
        let tmp = TempDir::new().unwrap();
        let vault = Vault::open_at(tmp.path().to_path_buf()).unwrap();
        let spec = RelaunchSpec {
            nonce: "nonce-123".into(),
            account_id: "acc-01".into(),
            host_root_pid: 9999,
            host_kind: "vscode".into(),
            exe_path: PathBuf::from("Code.exe"),
            relaunch_args: vec!["--profile".into(), "Default".into()],
            targets: vec!["ide".into(), "classic".into(), "agy".into()],
            sync_wsl: false,
            running_cascade_ids: vec!["e19dfda0-68da-4498-8e9e-4b38646440cf".into()],
            created_at_unix: 1_700_000_000,
        };

        write_relaunch_spec(&vault, &spec).unwrap();

        let raw_text = std::fs::read_to_string(vault.root().join(RELAUNCH_SPEC_FILE)).unwrap();
        assert!(!raw_text.contains("refresh_token"));
        assert!(!raw_text.contains("access_token"));

        let loaded = read_validated_relaunch_spec(&vault, "nonce-123", 1_700_000_020).unwrap();
        assert_eq!(loaded, spec);
        assert_eq!(
            read_matching_relaunch_spec_post_exit(&vault, "nonce-123").unwrap(),
            spec
        );

        assert!(read_validated_relaunch_spec(&vault, "wrong-nonce", 1_700_000_020).is_err());
        assert!(vault.root().join(RELAUNCH_SPEC_FILE).exists());

        assert!(read_validated_relaunch_spec(&vault, "nonce-123", 1_700_000_400).is_err());
        assert!(!vault.root().join(RELAUNCH_SPEC_FILE).exists());
    }
}
