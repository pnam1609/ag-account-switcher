//! Clean-room `trait ClientTarget` architecture for Antigravity IDE, Desktop App, `agy` CLI, and WSL.

pub mod keyring_store;
pub mod runtime_probe;
pub mod vscdb_store;
pub mod wsl_bridge;

use crate::auth::{ensure_fresh_grants, refresh_and_verify_token};
use crate::domain::{
    token_digest_hex, AccountProfile, ActiveClientsStatus, ClientRuntimeStatus, OAuthGrant,
};
use crate::protocol::{ClientSwitchOutcome, RunningCascadeInfo, SwitchResponse};
use crate::switcher::hub_rpc::{self, SwitchStrategy};
use crate::targets::keyring_store::{
    has_unified_environment_markers, read_standard_slot, read_unified_slot,
    write_gemini_fallback_files, write_standard_slot, write_unified_slot, DiscoveredExternalGrant,
    GeminiFileScope,
};
use crate::targets::runtime_probe::{
    await_language_server_respawn, compare_version_tuples, is_client_running,
    is_standalone_agy_cli_active, query_client_semver, relaunch_client, shutdown_sibling_client,
    snapshot_client_launch_command, terminate_client_language_servers, DetectedBinaryRole,
};
use crate::targets::vscdb_store::{
    read_grant_from_client_vscdb, stage_profile_in_vscdb, sync_offline_onboarding_stores,
    sync_telemetry_storage_json, StorageClientKind,
};
use crate::targets::wsl_bridge::{
    check_wsl_agy_safety_async, sync_credentials_to_wsl_async, WslCliSafety,
};
use crate::vault::Vault;
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::collections::HashSet;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CapturedSessionEntry {
    pub account_id: String,
    pub email: String,
    pub channel: String,
    pub source: String,
    pub created: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CaptureSummary {
    pub captured: Vec<CapturedSessionEntry>,
    pub warnings: Vec<String>,
}

/// Polymorphic adapter contract for each local Antigravity client target.
pub trait ClientTarget {
    fn target_key(&self) -> &'static str;
    fn stage_credentials(
        &self,
        profile: &AccountProfile,
        force_unified: bool,
    ) -> Result<(), String>;
    fn apply_switch(
        &self,
        profile: &AccountProfile,
        hub_handled: bool,
        defer_restart: bool,
    ) -> Result<ClientSwitchOutcome, String>;
}

pub struct IdeClientAdapter;
pub struct DesktopClientAdapter;
pub struct AgyCliAdapter;

impl ClientTarget for IdeClientAdapter {
    fn target_key(&self) -> &'static str {
        "ide"
    }

    fn stage_credentials(
        &self,
        profile: &AccountProfile,
        force_unified: bool,
    ) -> Result<(), String> {
        if let Some(ref ids) = profile.telemetry {
            let _ = sync_telemetry_storage_json(StorageClientKind::AntigravityIde, ids);
        }
        let _ = stage_profile_in_vscdb(StorageClientKind::AntigravityIde, profile);
        sync_offline_onboarding_stores(&profile.email, profile.uses_gcp_tos());
        let _ = write_unified_slot(profile, force_unified);
        let _ = write_standard_slot(profile);
        let _ = write_gemini_fallback_files(profile, GeminiFileScope::AllLocal);
        Ok(())
    }

    fn apply_switch(
        &self,
        profile: &AccountProfile,
        hub_handled: bool,
        _defer_restart: bool,
    ) -> Result<ClientSwitchOutcome, String> {
        let running = is_client_running(DetectedBinaryRole::AntigravityIde);

        if !running {
            self.stage_credentials(profile, false)?;
            return Ok(ClientSwitchOutcome {
                target: "ide".to_string(),
                mode: "credentials_only".to_string(),
                detail: "Antigravity IDE is closed; credentials staged without launching."
                    .to_string(),
            });
        }

        // Offline-only state.vscdb invariant: NEVER touch `state.vscdb` while an IDE is running
        // and holding `BaseStorageMain` in RAM, and NEVER close any IDE window.
        let _ = write_unified_slot(profile, false);
        let _ = write_standard_slot(profile);
        let _ = write_gemini_fallback_files(profile, GeminiFileScope::AllLocal);

        if hub_handled {
            return Ok(ClientSwitchOutcome {
                target: "ide".to_string(),
                mode: "credentials_only".to_string(),
                detail:
                    "Updated OS Keyring & shared credentials; delegated reload to live agy hub."
                        .to_string(),
            });
        }

        let terminated = terminate_client_language_servers(DetectedBinaryRole::AntigravityIde);
        if !terminated.is_empty()
            && await_language_server_respawn(DetectedBinaryRole::AntigravityIde, 15, &terminated)
        {
            return Ok(ClientSwitchOutcome {
                target: "ide".to_string(),
                mode: "hot_switch".to_string(),
                detail: format!(
                    "Respawned {} IDE language_server process(es).",
                    terminated.len()
                ),
            });
        }

        Ok(ClientSwitchOutcome {
            target: "ide".to_string(),
            mode: "credentials_only".to_string(),
            detail: "Antigravity IDE is running without a live agy hub; updated OS Keyring & shared credentials in-place without closing IDE window.".to_string(),
        })
    }
}

impl ClientTarget for DesktopClientAdapter {
    fn target_key(&self) -> &'static str {
        "classic"
    }

    fn stage_credentials(
        &self,
        profile: &AccountProfile,
        force_unified: bool,
    ) -> Result<(), String> {
        if let Some(ref ids) = profile.telemetry {
            let _ = sync_telemetry_storage_json(StorageClientKind::DesktopApp, ids);
        }
        let _ = stage_profile_in_vscdb(StorageClientKind::DesktopApp, profile);
        sync_offline_onboarding_stores(&profile.email, profile.uses_gcp_tos());
        let _ = write_unified_slot(profile, force_unified);
        let _ = write_standard_slot(profile);
        let _ = write_gemini_fallback_files(profile, GeminiFileScope::DesktopAndHub);
        Ok(())
    }

    fn apply_switch(
        &self,
        profile: &AccountProfile,
        _hub_handled: bool,
        defer_restart: bool,
    ) -> Result<ClientSwitchOutcome, String> {
        let running = is_client_running(DetectedBinaryRole::DesktopApp);
        let (snap_exe, snap_args) = if running {
            snapshot_client_launch_command(DetectedBinaryRole::DesktopApp)
        } else {
            (None, Vec::new())
        };
        let detected_ver = query_client_semver(DetectedBinaryRole::DesktopApp, snap_exe.as_deref());
        let needs_full_restart = detected_ver
            .as_deref()
            .map(|v| compare_version_tuples(v, "2.40.0") != Ordering::Less)
            .unwrap_or_else(has_unified_environment_markers);

        if !running {
            self.stage_credentials(profile, needs_full_restart)?;
            return Ok(ClientSwitchOutcome {
                target: "classic".to_string(),
                mode: "credentials_only".to_string(),
                detail: "Antigravity Desktop is closed; credentials staged without launching."
                    .to_string(),
            });
        }

        if defer_restart {
            let _ = write_unified_slot(profile, needs_full_restart);
            let _ = write_standard_slot(profile);
            let _ = write_gemini_fallback_files(profile, GeminiFileScope::DesktopAndHub);
            return Ok(ClientSwitchOutcome {
                target: "classic".to_string(),
                mode: "deferred_active_thread".to_string(),
                detail:
                    "Desktop credentials staged; restart deferred while an active thread is streaming."
                        .to_string(),
            });
        }

        if !needs_full_restart {
            let _ = write_unified_slot(profile, false);
            let _ = write_standard_slot(profile);
            let _ = write_gemini_fallback_files(profile, GeminiFileScope::DesktopAndHub);
            let terminated = terminate_client_language_servers(DetectedBinaryRole::DesktopApp);
            if !terminated.is_empty()
                && await_language_server_respawn(DetectedBinaryRole::DesktopApp, 15, &terminated)
            {
                return Ok(ClientSwitchOutcome {
                    target: "classic".to_string(),
                    mode: "hot_switch".to_string(),
                    detail: format!(
                        "Hot-reloaded {} Desktop language_server process(es).",
                        terminated.len()
                    ),
                });
            }
        } else {
            write_unified_slot(profile, true)?;
        }

        shutdown_sibling_client(DetectedBinaryRole::DesktopApp, 20)?;
        self.stage_credentials(profile, needs_full_restart)?;
        relaunch_client(
            DetectedBinaryRole::DesktopApp,
            snap_exe.as_deref(),
            &snap_args,
        )?;
        Ok(ClientSwitchOutcome {
            target: "classic".to_string(),
            mode: "restarted".to_string(),
            detail: format!(
                "Restarted running Antigravity Desktop{} cleanly.",
                detected_ver
                    .as_deref()
                    .map(|v| format!(" v{}", v))
                    .unwrap_or_default()
            ),
        })
    }
}

impl ClientTarget for AgyCliAdapter {
    fn target_key(&self) -> &'static str {
        "agy"
    }

    fn stage_credentials(
        &self,
        profile: &AccountProfile,
        _force_unified: bool,
    ) -> Result<(), String> {
        let _ = write_unified_slot(profile, false);
        let _ = write_standard_slot(profile);
        write_gemini_fallback_files(profile, GeminiFileScope::CliOnly)
    }

    fn apply_switch(
        &self,
        profile: &AccountProfile,
        _hub_handled: bool,
        _defer_restart: bool,
    ) -> Result<ClientSwitchOutcome, String> {
        self.stage_credentials(profile, false)?;
        let cli_busy = is_standalone_agy_cli_active();
        Ok(ClientSwitchOutcome {
            target: "agy".to_string(),
            mode: "credentials_only".to_string(),
            detail: if cli_busy {
                "Staged agy CLI credentials for next session (active CLI process kept untouched)."
                    .to_string()
            } else {
                "Staged agy CLI credentials.".to_string()
            },
        })
    }
}

fn match_discovered_grant(
    profiles: &[AccountProfile],
    grant: &DiscoveredExternalGrant,
) -> (Option<String>, Option<String>, Option<String>) {
    let fp = token_digest_hex(&grant.refresh_token);
    let fp_opt = (!fp.is_empty()).then_some(fp);

    if let Some(found) = profiles
        .iter()
        .find(|p| p.owns_refresh_token(&grant.refresh_token))
    {
        return (Some(found.id.clone()), Some(found.email.clone()), fp_opt);
    }
    if let Some(ref em) = grant.email {
        if let Some(found) = profiles.iter().find(|p| p.email.eq_ignore_ascii_case(em)) {
            return (Some(found.id.clone()), Some(found.email.clone()), fp_opt);
        }
        return (None, Some(em.clone()), fp_opt);
    }
    (None, None, fp_opt)
}

pub fn detect_clients_status() -> ActiveClientsStatus {
    let (profiles, tombstones) = Vault::open_default()
        .map(|v| {
            (
                v.list_accounts().unwrap_or_default(),
                v.suppressed_fingerprints(),
            )
        })
        .unwrap_or_default();
    detect_clients_status_with_profiles(&profiles, &tombstones)
}

pub fn detect_clients_status_with_profiles(
    profiles: &[AccountProfile],
    tombstones: &HashSet<String>,
) -> ActiveClientsStatus {
    let ide_running = is_client_running(DetectedBinaryRole::AntigravityIde);
    let classic_running = is_client_running(DetectedBinaryRole::DesktopApp);
    let agy_running = is_standalone_agy_cli_active();

    let ide_ver = query_client_semver(DetectedBinaryRole::AntigravityIde, None);
    let classic_ver = query_client_semver(DetectedBinaryRole::DesktopApp, None);

    let uni_grant = read_unified_slot().ok().flatten();
    let std_grant = read_standard_slot(true).ok().flatten();

    let resolve_from_chain =
        |candidates: &[Option<DiscoveredExternalGrant>]| -> (Option<String>, Option<String>, Option<String>) {
            for item in candidates.iter().flatten() {
                let triple = match_discovered_grant(profiles, item);
                if triple.0.is_some() || triple.1.is_some() || triple.2.is_some() {
                    return triple;
                }
            }
            (None, None, None)
        };

    let ide_db = read_grant_from_client_vscdb(StorageClientKind::AntigravityIde)
        .ok()
        .flatten();
    let classic_db = read_grant_from_client_vscdb(StorageClientKind::DesktopApp)
        .ok()
        .flatten();

    let (ide_id, ide_email, ide_fp) =
        resolve_from_chain(&[uni_grant.clone(), ide_db, std_grant.clone()]);
    let (classic_id, classic_email, classic_fp) =
        resolve_from_chain(&[uni_grant.clone(), std_grant.clone(), classic_db]);
    let (agy_id, agy_email, agy_fp) = resolve_from_chain(&[uni_grant, std_grant]);

    let check_suppressed = |id: &Option<String>, fp: &Option<String>| -> bool {
        id.is_none() && fp.as_ref().is_some_and(|d| tombstones.contains(d))
    };

    ActiveClientsStatus {
        ide: ClientRuntimeStatus {
            running: ide_running,
            active_account_id: ide_id.clone(),
            active_email: ide_email,
            token_fingerprint: ide_fp.clone(),
            version: ide_ver,
            suppressed: check_suppressed(&ide_id, &ide_fp),
        },
        classic: ClientRuntimeStatus {
            running: classic_running,
            active_account_id: classic_id.clone(),
            active_email: classic_email,
            token_fingerprint: classic_fp.clone(),
            version: classic_ver,
            suppressed: check_suppressed(&classic_id, &classic_fp),
        },
        agy: ClientRuntimeStatus {
            running: agy_running,
            active_account_id: agy_id.clone(),
            active_email: agy_email,
            token_fingerprint: agy_fp.clone(),
            version: None,
            suppressed: check_suppressed(&agy_id, &agy_fp),
        },
    }
}

pub fn parse_targets_spec(raw_spec: &str) -> Result<Vec<&'static str>, String> {
    let trimmed = raw_spec.trim().to_ascii_lowercase();
    if trimmed.is_empty() || trimmed == "all" {
        return Ok(vec!["ide", "classic", "agy"]);
    }
    let mut out = Vec::new();
    for piece in trimmed.split(',') {
        let key = match piece.trim() {
            "ide" | "vscode" => "ide",
            "classic" | "desktop" => "classic",
            "agy" | "cli" => "agy",
            other => {
                return Err(format!(
                    "Invalid target '{}'. Expected: all | ide | classic | agy",
                    other
                ))
            }
        };
        if !out.contains(&key) {
            out.push(key);
        }
    }
    Ok(out)
}

pub async fn prepare_account_for_switch(
    vault: &Vault,
    account_id: &str,
) -> Result<AccountProfile, String> {
    let mut profile = vault.load_account(account_id)?;
    if profile.disabled {
        return Err(format!("Account '{}' is currently disabled", profile.email));
    }
    if profile.banned {
        return Err(format!(
            "Account '{}' is marked suspended/banned",
            profile.email
        ));
    }
    let changed = ensure_fresh_grants(&mut profile, false).await?;
    profile.last_used = chrono::Utc::now().timestamp();
    if changed {
        let _ = vault.save_account_if_exists(&profile);
    }
    Ok(profile)
}

/// Execute multi-target account switch respecting Safe-mode active cascade guards,
/// In-Place Hub Hot-Reconnect & Active-Cascade Auto-Resume, and stopped-app invariants.
pub async fn execute_account_switch(
    vault: &Vault,
    account_id: &str,
    targets_spec: &str,
    sync_wsl: bool,
    is_auto_switch: bool,
    strategy: SwitchStrategy,
    initiator_host_pid: Option<u32>,
) -> Result<SwitchResponse, String> {
    if is_auto_switch {
        let cli_active = tokio::task::spawn_blocking(is_standalone_agy_cli_active)
            .await
            .map_err(|e| format!("CLI probe worker join error: {}", e))?;
        if cli_active {
            return Err(
                "Auto-switch aborted: active standalone agy CLI session detected.".to_string(),
            );
        }
        if sync_wsl {
            match check_wsl_agy_safety_async().await {
                WslCliSafety::Idle => {}
                WslCliSafety::ActiveSession(distro) => {
                    return Err(format!(
                        "Auto-switch aborted: active agy CLI session detected in WSL '{}'.",
                        distro
                    ));
                }
                WslCliSafety::Unverifiable(reason) => {
                    return Err(format!(
                        "Auto-switch aborted (fail-closed): WSL check failed ({}).",
                        reason
                    ));
                }
            }
        }
    }

    let targets = parse_targets_spec(targets_spec)?;
    let profile = prepare_account_for_switch(vault, account_id).await?;

    let wants_ide = targets.contains(&"ide");
    let wants_classic = targets.contains(&"classic");
    let wants_agy = targets.contains(&"agy");

    let live_hubs = if wants_ide || (strategy == SwitchStrategy::Safe && wants_classic) {
        tokio::task::spawn_blocking(hub_rpc::discover_live_hubs)
            .await
            .map_err(|e| format!("Hub discovery worker join error: {}", e))?
    } else {
        Vec::new()
    };

    // Pre-mutation Safe-mode guard: check active cascades BEFORE mutating shared OS Keyring!
    if strategy == SwitchStrategy::Safe && (wants_ide || wants_classic) && !live_hubs.is_empty() {
        let running_list = match hub_rpc::probe_pending_hubs_for_running_cascades(
            &live_hubs,
            &profile.email,
        )
        .await
        {
            Ok(list) => list,
            Err(err) => {
                tracing::warn!(error = %err, "[HubSwitch] Safe-mode probe client error; deferring fail-closed");
                vec![RunningCascadeInfo {
                    cascade_id: "unverified-hub-client".to_string(),
                    summary: "Active hub session (unverified state)".to_string(),
                    status: "CASCADE_RUN_STATUS_RUNNING".to_string(),
                    hub_pid: live_hubs.first().map(|h| h.pid).unwrap_or(0),
                }]
            }
        };
        if !running_list.is_empty() {
            return Ok(SwitchResponse {
                account_id: profile.id,
                email: profile.email,
                deferred: true,
                active_cascades: running_list,
                outcomes: vec![ClientSwitchOutcome {
                    target: "hub".to_string(),
                    mode: "deferred_active_thread".to_string(),
                    detail: "Active chat thread detected; switch queued until idle.".to_string(),
                }],
            });
        }
    }

    let mut outcomes = Vec::new();
    let deferred = false;
    let active_cascades = Vec::new();

    // When `wants_ide` is true:
    // - Case A (`live_hubs.is_empty()`): write OS Keyring + `~/.gemini/*` and delegate to `IdeClientAdapter`.
    // - Case B & C (`!live_hubs.is_empty()`): snapshot active cascades BEFORE mutating Keyring,
    //   then hot-reconnect child `agy --hub` subprocesses (or in-place refresh if already on email).
    let hub_handled = if wants_ide {
        if live_hubs.is_empty() {
            let profile_creds = profile.clone();
            tokio::task::spawn_blocking(move || {
                let _ = write_unified_slot(&profile_creds, false);
                let _ = write_standard_slot(&profile_creds);
                let _ = write_gemini_fallback_files(&profile_creds, GeminiFileScope::AllLocal);
            })
            .await
            .map_err(|e| format!("Credential write worker join error: {}", e))?;
            false
        } else {
            let report = hub_rpc::hot_reconnect_hubs(
                vault,
                &profile,
                &live_hubs,
                strategy,
                initiator_host_pid,
            )
            .await?;
            if report.deferred {
                return Ok(SwitchResponse {
                    account_id: profile.id,
                    email: profile.email,
                    deferred: true,
                    active_cascades: report.active_cascades,
                    outcomes: vec![report.outcome],
                });
            }
            outcomes.push(report.outcome);
            true
        }
    } else {
        false
    };

    if wants_ide {
        let profile_clone = profile.clone();
        let outcome = tokio::task::spawn_blocking(move || {
            IdeClientAdapter.apply_switch(&profile_clone, hub_handled, deferred)
        })
        .await
        .map_err(|e| format!("IDE worker join error: {}", e))??;
        outcomes.push(outcome);
    }

    if wants_classic {
        let profile_clone = profile.clone();
        let outcome = tokio::task::spawn_blocking(move || {
            DesktopClientAdapter.apply_switch(&profile_clone, false, deferred)
        })
        .await
        .map_err(|e| format!("Desktop worker join error: {}", e))??;
        outcomes.push(outcome);
    }

    if wants_agy {
        let profile_clone = profile.clone();
        let outcome = tokio::task::spawn_blocking(move || {
            AgyCliAdapter.apply_switch(&profile_clone, false, deferred)
        })
        .await
        .map_err(|e| format!("agy worker join error: {}", e))??;
        outcomes.push(outcome);
    }

    if sync_wsl && !deferred {
        if let Ok(count) = sync_credentials_to_wsl_async(&profile).await {
            if count > 0 {
                outcomes.push(ClientSwitchOutcome {
                    target: "wsl".to_string(),
                    mode: "synced".to_string(),
                    detail: format!("Synced credentials to {} running WSL distro(s).", count),
                });
            }
        }
    }

    let _ = vault.set_last_active_account(&profile.id);

    Ok(SwitchResponse {
        account_id: profile.id,
        email: profile.email,
        deferred,
        active_cascades,
        outcomes,
    })
}

/// Discover and capture active local Antigravity sessions from OS Keyring, `~/.gemini`, and `state.vscdb`.
pub async fn capture_local_sessions(
    vault: &Vault,
    honor_tombstones: bool,
) -> Result<CaptureSummary, String> {
    let mut candidates: Vec<(&'static str, DiscoveredExternalGrant)> = Vec::new();
    let mut warnings = Vec::new();

    if let Ok(Some(g)) = read_unified_slot() {
        candidates.push(("os_keyring_unified", g));
    }
    if let Ok(Some(g)) = read_standard_slot(true) {
        candidates.push(("os_keyring_standard", g));
    }
    if let Ok(Some(g)) = read_grant_from_client_vscdb(StorageClientKind::AntigravityIde) {
        candidates.push(("ide_vscdb", g));
    }
    if let Ok(Some(g)) = read_grant_from_client_vscdb(StorageClientKind::DesktopApp) {
        candidates.push(("desktop_vscdb", g));
    }

    let mut seen_tokens = HashSet::new();
    let mut captured = Vec::new();

    for (source, ext) in candidates {
        let rt = ext.refresh_token.trim().to_string();
        if rt.is_empty() || !seen_tokens.insert(rt.clone()) {
            continue;
        }
        if honor_tombstones {
            let fp = token_digest_hex(&rt);
            if !fp.is_empty() && vault.suppressed_fingerprints().contains(&fp) {
                continue;
            }
        }

        let verified = match refresh_and_verify_token(&rt, Some(ext.track)).await {
            Ok(v) => v,
            Err(err) => {
                warnings.push(format!("Skipped {} credential ({})", source, err));
                continue;
            }
        };

        let resolved_email = verified.email.or(ext.email);
        let Some(email) = resolved_email.filter(|e| e.contains('@')) else {
            warnings.push(format!(
                "Skipped {} credential (unable to determine account email)",
                source
            ));
            continue;
        };

        let grant = OAuthGrant {
            access_token: verified.grant.access_token,
            refresh_token: verified.grant.refresh_token,
            expires_in: verified.grant.expires_in,
            expires_at: verified.grant.expires_at,
            token_type: verified.grant.token_type,
            id_token: verified.grant.id_token.or(ext.id_token),
        };

        if let Some((profile, created)) = vault.upsert_grant(
            Some(&email),
            verified.display_name,
            verified.project_id,
            verified.track,
            grant,
            None,
            honor_tombstones,
        )? {
            captured.push(CapturedSessionEntry {
                account_id: profile.id,
                email: profile.email,
                channel: verified.track.as_label().to_string(),
                source: source.to_string(),
                created,
            });
        }
    }

    Ok(CaptureSummary { captured, warnings })
}
