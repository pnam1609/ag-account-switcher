//! Clean-room `trait ClientTarget` architecture for Antigravity IDE, Desktop App, `agy` CLI, and WSL.

pub mod keyring_store;
pub mod runtime_probe;
pub mod vscdb_store;
pub mod wsl_bridge;

use crate::auth::{ensure_fresh_grants, refresh_and_verify_token};
use crate::domain::{
    token_digest_hex, AccountProfile, ActiveClientsStatus, ClientRuntimeStatus, OAuthGrant,
};
use crate::protocol::{ClientSwitchOutcome, SwitchResponse};
use crate::switcher::{cli_server, hub_rpc};
use crate::targets::keyring_store::{
    ensure_cli_shared_server_auto_start, read_gemini_file_grant, read_gemini_unified_file_grant,
    read_standard_slot, read_standard_slot_for_capture, read_unified_slot,
    read_unified_slot_for_capture, write_gemini_fallback_files, write_standard_slot,
    write_unified_slot, DiscoveredExternalGrant, GeminiFileScope,
};
use crate::targets::runtime_probe::{
    await_language_server_respawn, is_any_agy_cli_running, is_client_running,
    is_standalone_agy_cli_active, is_unmanaged_standalone_agy_cli_active, query_client_semver,
    terminate_client_language_servers, DetectedBinaryRole,
};
use crate::targets::vscdb_store::{
    read_grant_from_client_vscdb, stage_profile_in_vscdb, sync_offline_onboarding_stores,
    sync_telemetry_storage_json, StorageClientKind,
};
use crate::targets::wsl_bridge::{
    check_wsl_agy_safety_async, sync_credentials_to_wsl_with_options_async, WslCliSafety,
};
use crate::vault::Vault;
use serde::{Deserialize, Serialize};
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
    ) -> Result<ClientSwitchOutcome, String>;
}

pub struct IdeClientAdapter;
pub struct DesktopClientAdapter;
pub struct AgyCliAdapter;

fn sync_shared_host_credentials(
    profile: &AccountProfile,
    scope: GeminiFileScope,
) -> Result<(), String> {
    write_unified_slot(profile, true)?;
    write_standard_slot(profile)?;
    write_gemini_fallback_files(profile, scope)
}

fn combined_gemini_scope(wants_ide: bool, wants_classic: bool, wants_agy: bool) -> GeminiFileScope {
    if wants_ide || (wants_classic && wants_agy) {
        GeminiFileScope::AllLocal
    } else if wants_classic {
        GeminiFileScope::DesktopAndHub
    } else {
        GeminiFileScope::CliOnly
    }
}

impl IdeClientAdapter {
    fn stage_offline_client_storage(&self, profile: &AccountProfile) {
        if let Some(ref ids) = profile.telemetry {
            if let Err(err) = sync_telemetry_storage_json(StorageClientKind::AntigravityIde, ids) {
                tracing::warn!(
                    error = %crate::utils::redact::redact_secrets(&err),
                    "Failed syncing offline IDE telemetry storage.json"
                );
            }
        }
        if let Err(err) = stage_profile_in_vscdb(StorageClientKind::AntigravityIde, profile) {
            tracing::warn!(
                error = %crate::utils::redact::redact_secrets(&err),
                "Failed staging offline IDE state.vscdb"
            );
        }
        sync_offline_onboarding_stores(&profile.email, profile.uses_gcp_tos());
    }

    fn apply_switch_with_shared_sync(
        &self,
        profile: &AccountProfile,
        hub_handled: bool,
        shared_creds_synced: bool,
    ) -> Result<ClientSwitchOutcome, String> {
        let running = is_client_running(DetectedBinaryRole::AntigravityIde);

        if !running {
            self.stage_offline_client_storage(profile);
            if !shared_creds_synced {
                sync_shared_host_credentials(profile, GeminiFileScope::AllLocal)?;
            }
            return Ok(ClientSwitchOutcome {
                target: "ide".to_string(),
                mode: "credentials_only".to_string(),
                detail: "Antigravity IDE is closed; credentials staged without launching."
                    .to_string(),
            });
        }

        // Offline-only state.vscdb invariant: NEVER touch `state.vscdb` while an IDE is running
        // and holding `BaseStorageMain` in RAM, and NEVER close any IDE window.
        if hub_handled {
            return Ok(ClientSwitchOutcome {
                target: "ide".to_string(),
                mode: "credentials_only".to_string(),
                detail:
                    "Updated OS Keyring & shared credentials; delegated reload to live agy hub."
                        .to_string(),
            });
        }

        if !shared_creds_synced {
            sync_shared_host_credentials(profile, GeminiFileScope::AllLocal)?;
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

impl ClientTarget for IdeClientAdapter {
    fn target_key(&self) -> &'static str {
        "ide"
    }

    fn stage_credentials(
        &self,
        profile: &AccountProfile,
        _force_unified: bool,
    ) -> Result<(), String> {
        if !is_client_running(DetectedBinaryRole::AntigravityIde) {
            self.stage_offline_client_storage(profile);
        }
        sync_shared_host_credentials(profile, GeminiFileScope::AllLocal)
    }

    fn apply_switch(
        &self,
        profile: &AccountProfile,
        hub_handled: bool,
    ) -> Result<ClientSwitchOutcome, String> {
        self.apply_switch_with_shared_sync(profile, hub_handled, hub_handled)
    }
}

impl DesktopClientAdapter {
    fn stage_offline_client_storage(&self, profile: &AccountProfile) {
        if let Some(ref ids) = profile.telemetry {
            if let Err(err) = sync_telemetry_storage_json(StorageClientKind::DesktopApp, ids) {
                tracing::warn!(
                    error = %crate::utils::redact::redact_secrets(&err),
                    "Failed syncing offline Desktop telemetry storage.json"
                );
            }
        }
        if let Err(err) = stage_profile_in_vscdb(StorageClientKind::DesktopApp, profile) {
            tracing::warn!(
                error = %crate::utils::redact::redact_secrets(&err),
                "Failed staging offline Desktop state.vscdb"
            );
        }
        sync_offline_onboarding_stores(&profile.email, profile.uses_gcp_tos());
    }

    fn apply_switch_with_shared_sync(
        &self,
        profile: &AccountProfile,
        shared_creds_synced: bool,
    ) -> Result<ClientSwitchOutcome, String> {
        let running = is_client_running(DetectedBinaryRole::DesktopApp);

        if !running {
            self.stage_offline_client_storage(profile);
            if !shared_creds_synced {
                sync_shared_host_credentials(profile, GeminiFileScope::DesktopAndHub)?;
            }
            return Ok(ClientSwitchOutcome {
                target: "classic".to_string(),
                mode: "credentials_only".to_string(),
                detail: "Antigravity Desktop is closed; credentials staged without launching."
                    .to_string(),
            });
        }

        // Non-closing AG App switch: NEVER close or relaunch the running `Antigravity.exe` window
        // (and never mutate `state.vscdb` while Electron holds `BaseStorageMain` in RAM). Write
        // OS Keyring + `~/.gemini/*` (if not already written once for this switch) and recycle
        // child `language_server` subprocesses in-place so the open Desktop window respawns its
        // language server on the new account (interrupting any in-progress Desktop chat turns).
        if !shared_creds_synced {
            sync_shared_host_credentials(profile, GeminiFileScope::DesktopAndHub)?;
        }
        let terminated = terminate_client_language_servers(DetectedBinaryRole::DesktopApp);
        if !terminated.is_empty()
            && await_language_server_respawn(DetectedBinaryRole::DesktopApp, 15, &terminated)
        {
            return Ok(ClientSwitchOutcome {
                target: "classic".to_string(),
                mode: "hot_switch".to_string(),
                detail: format!(
                    "Hot-reloaded {} Desktop language_server process(es) without closing AG App.",
                    terminated.len()
                ),
            });
        }

        Ok(ClientSwitchOutcome {
            target: "classic".to_string(),
            mode: "credentials_only".to_string(),
            detail: "Updated OS Keyring & shared credentials for running Antigravity Desktop without closing window.".to_string(),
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
        _force_unified: bool,
    ) -> Result<(), String> {
        if !is_client_running(DetectedBinaryRole::DesktopApp) {
            self.stage_offline_client_storage(profile);
        }
        sync_shared_host_credentials(profile, GeminiFileScope::DesktopAndHub)
    }

    fn apply_switch(
        &self,
        profile: &AccountProfile,
        _hub_handled: bool,
    ) -> Result<ClientSwitchOutcome, String> {
        self.apply_switch_with_shared_sync(profile, false)
    }
}

impl AgyCliAdapter {
    fn apply_switch_with_shared_sync(
        &self,
        profile: &AccountProfile,
        shared_creds_synced: bool,
    ) -> Result<ClientSwitchOutcome, String> {
        if !shared_creds_synced {
            self.stage_credentials(profile, false)?;
        }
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

impl ClientTarget for AgyCliAdapter {
    fn target_key(&self) -> &'static str {
        "agy"
    }

    fn stage_credentials(
        &self,
        profile: &AccountProfile,
        _force_unified: bool,
    ) -> Result<(), String> {
        sync_shared_host_credentials(profile, GeminiFileScope::CliOnly)
    }

    fn apply_switch(
        &self,
        profile: &AccountProfile,
        _hub_handled: bool,
    ) -> Result<ClientSwitchOutcome, String> {
        self.apply_switch_with_shared_sync(profile, false)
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

#[allow(clippy::too_many_arguments)]
fn resolve_clients_status_from_grants(
    profiles: &[AccountProfile],
    tombstones: &HashSet<String>,
    ide_running: bool,
    classic_running: bool,
    agy_running: bool,
    ide_ver: Option<String>,
    classic_ver: Option<String>,
    uni_grant: Option<DiscoveredExternalGrant>,
    std_grant: Option<DiscoveredExternalGrant>,
    ide_db: Option<DiscoveredExternalGrant>,
    classic_db: Option<DiscoveredExternalGrant>,
) -> ActiveClientsStatus {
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

    // Live OS Keyring slots (`uni_grant`, `std_grant`) take precedence over offline-only
    // `state.vscdb` so an active IDE window switched in-place never appears stale.
    let (ide_id, ide_email, ide_fp) =
        resolve_from_chain(&[uni_grant.clone(), std_grant.clone(), ide_db]);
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

pub fn detect_clients_status_with_profiles(
    profiles: &[AccountProfile],
    tombstones: &HashSet<String>,
) -> ActiveClientsStatus {
    let ide_running = is_client_running(DetectedBinaryRole::AntigravityIde);
    let classic_running = is_client_running(DetectedBinaryRole::DesktopApp);
    let agy_running = is_any_agy_cli_running();

    let ide_ver = query_client_semver(DetectedBinaryRole::AntigravityIde, None);
    let classic_ver = query_client_semver(DetectedBinaryRole::DesktopApp, None);

    let uni_grant = read_unified_slot().ok().flatten();
    let std_grant = read_standard_slot(true).ok().flatten();
    let ide_db = read_grant_from_client_vscdb(StorageClientKind::AntigravityIde)
        .ok()
        .flatten();
    let classic_db = read_grant_from_client_vscdb(StorageClientKind::DesktopApp)
        .ok()
        .flatten();

    resolve_clients_status_from_grants(
        profiles,
        tombstones,
        ide_running,
        classic_running,
        agy_running,
        ide_ver,
        classic_ver,
        uni_grant,
        std_grant,
        ide_db,
        classic_db,
    )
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
    let vault_root = vault.root().to_path_buf();
    let acc_id = account_id.to_string();
    let mut profile = tokio::task::spawn_blocking(move || {
        let v = Vault::open_at(vault_root)?;
        v.load_account(&acc_id)
    })
    .await
    .map_err(|e| format!("Vault load worker join error: {}", e))??;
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
        let vault_root = vault.root().to_path_buf();
        let profile_to_save = profile.clone();
        let _ = tokio::task::spawn_blocking(move || {
            if let Ok(v) = Vault::open_at(vault_root) {
                let _ = v.save_account_if_exists(&profile_to_save);
            }
        })
        .await;
    }
    Ok(profile)
}

/// Enforce fail-closed standalone `agy` CLI safety on host and WSL before an automatic switch.
/// Manual switches (`is_auto_switch == false`) always proceed uninterrupted.
pub async fn verify_auto_switch_cli_safety_with<H, W, Fut>(
    is_auto_switch: bool,
    sync_wsl: bool,
    host_cli_probe: H,
    wsl_cli_probe: W,
) -> Result<(), String>
where
    H: FnOnce() -> bool + Send + 'static,
    W: FnOnce() -> Fut,
    Fut: std::future::Future<Output = WslCliSafety>,
{
    if !is_auto_switch {
        return Ok(());
    }
    let cli_active = tokio::task::spawn_blocking(host_cli_probe)
        .await
        .map_err(|e| format!("CLI probe worker join error: {}", e))?;
    if cli_active {
        return Err("Auto-switch aborted: active standalone agy CLI session detected.".to_string());
    }
    if sync_wsl {
        match wsl_cli_probe().await {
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
    Ok(())
}

/// Execute multi-target account switch using Per-Window Adaptive Hub Switch (`Case 1` active
/// hot-reconnect + `cascade_resume` vs `Case 2` idle `GetAuthStatus` in-place) across VS Code,
/// Antigravity IDE, and Antigravity Desktop (`AG App`, exit code `42` self-restart), plus
/// Zero-Interrupt `agy` CLI Shared Server switching (`cli-server.json` + `jetbox_summaries_proto.pb`),
/// fail-closed Auto-Switch guards for unmanaged standalone `--no-server` CLI sessions, and stopped-app invariants.
pub async fn execute_account_switch(
    vault: &Vault,
    account_id: &str,
    targets_spec: &str,
    sync_wsl: bool,
    is_auto_switch: bool,
    initiator_host_pid: Option<u32>,
) -> Result<SwitchResponse, String> {
    execute_account_switch_with_options(
        vault,
        account_id,
        targets_spec,
        sync_wsl,
        is_auto_switch,
        initiator_host_pid,
        true,
    )
    .await
}

pub async fn execute_account_switch_with_options(
    vault: &Vault,
    account_id: &str,
    targets_spec: &str,
    sync_wsl: bool,
    is_auto_switch: bool,
    initiator_host_pid: Option<u32>,
    cli_auto_shared_server: bool,
) -> Result<SwitchResponse, String> {
    verify_auto_switch_cli_safety_with(
        is_auto_switch,
        sync_wsl,
        is_unmanaged_standalone_agy_cli_active,
        check_wsl_agy_safety_async,
    )
    .await?;

    let targets = parse_targets_spec(targets_spec)?;
    let profile = prepare_account_for_switch(vault, account_id).await?;

    let wants_ide = targets.contains(&"ide");
    let wants_classic = targets.contains(&"classic");
    let wants_agy = targets.contains(&"agy");

    if wants_agy && cli_auto_shared_server {
        let _ = tokio::task::spawn_blocking(ensure_cli_shared_server_auto_start).await;
    }

    let live_hubs = if wants_ide || wants_classic {
        tokio::task::spawn_blocking(hub_rpc::discover_live_hubs)
            .await
            .map_err(|e| format!("Hub discovery worker join error: {}", e))?
    } else {
        Vec::new()
    };

    let hub_filter = match (wants_ide, wants_classic) {
        (true, true) => hub_rpc::HubTargetFilter::All,
        (true, false) => hub_rpc::HubTargetFilter::IdeOnly,
        (false, true) => hub_rpc::HubTargetFilter::DesktopOnly,
        (false, false) => hub_rpc::HubTargetFilter::All,
    };

    let mut outcomes = Vec::new();
    let mut initiator_reconnect_required = false;
    let mut desktop_hub_outcome: Option<ClientSwitchOutcome> = None;

    // Deduplicate OS Keyring (`Unified` + `Standard`) + `~/.gemini/*` writes to 1 shared sync
    // across all requested host targets (`ide`, `classic`, `agy`):
    // - When `(wants_ide || wants_classic) && !live_hubs.is_empty()`, `hot_reconnect_hubs_filtered`
    //   evaluates matching open IDE windows AND running Antigravity Desktop (`AG App`) hubs in one
    //   coordinated pass (`Case 2` idle `GetAuthStatus` vs `Case 1` staggered `cascade_resume`).
    // - If no matching hub was alive (`mode == "credentials_only"`) or neither IDE nor Desktop
    //   had a hub, write OS Keyring + the combined `GeminiFileScope` once upfront.
    let (ide_hub_handled, shared_creds_synced) = if (wants_ide || wants_classic)
        && !live_hubs.is_empty()
    {
        let scope = combined_gemini_scope(wants_ide, wants_classic, wants_agy);
        let report = hub_rpc::hot_reconnect_hubs_filtered_with_scope(
            vault,
            &profile,
            &live_hubs,
            initiator_host_pid,
            hub_filter,
            scope,
        )
        .await?;

        if report.outcome.mode == "credentials_only" {
            let profile_creds = profile.clone();
            tokio::task::spawn_blocking(move || {
                sync_shared_host_credentials(&profile_creds, scope)
            })
            .await
            .map_err(|e| format!("Credential write worker join error: {}", e))??;
            (false, true)
        } else {
            initiator_reconnect_required = report.initiator_reconnect_required;
            desktop_hub_outcome = report.desktop_outcome;
            let ide_handled = wants_ide && report.ide_hubs_handled;
            if ide_handled {
                outcomes.push(report.outcome);
            }
            (ide_handled, true)
        }
    } else if wants_ide || wants_classic || wants_agy {
        let scope = combined_gemini_scope(wants_ide, wants_classic, wants_agy);
        let profile_creds = profile.clone();
        tokio::task::spawn_blocking(move || sync_shared_host_credentials(&profile_creds, scope))
            .await
            .map_err(|e| format!("Credential write worker join error: {}", e))??;
        (false, true)
    } else {
        (false, false)
    };

    if wants_ide {
        let profile_clone = profile.clone();
        let outcome = tokio::task::spawn_blocking(move || {
            IdeClientAdapter.apply_switch_with_shared_sync(
                &profile_clone,
                ide_hub_handled,
                shared_creds_synced,
            )
        })
        .await
        .map_err(|e| format!("IDE worker join error: {}", e))??;
        outcomes.push(outcome);
    }

    if wants_classic {
        if let Some(handled_desktop) = desktop_hub_outcome {
            outcomes.push(handled_desktop);
        } else {
            let profile_clone = profile.clone();
            let outcome = tokio::task::spawn_blocking(move || {
                DesktopClientAdapter
                    .apply_switch_with_shared_sync(&profile_clone, shared_creds_synced)
            })
            .await
            .map_err(|e| format!("Desktop worker join error: {}", e))??;
            outcomes.push(outcome);
        }
    }

    if wants_agy {
        let live_cli_server = tokio::task::spawn_blocking(cli_server::discover_live_cli_server)
            .await
            .map_err(|e| format!("CLI server discovery worker join error: {}", e))?;
        let outcome = if let Some(server) = live_cli_server {
            cli_server::hot_switch_cli_server(&profile, &server, shared_creds_synced).await?
        } else {
            let profile_clone = profile.clone();
            tokio::task::spawn_blocking(move || {
                AgyCliAdapter.apply_switch_with_shared_sync(&profile_clone, shared_creds_synced)
            })
            .await
            .map_err(|e| format!("agy worker join error: {}", e))??
        };
        outcomes.push(outcome);
    }

    if sync_wsl && wants_agy {
        if let Ok(count) =
            sync_credentials_to_wsl_with_options_async(&profile, cli_auto_shared_server).await
        {
            if count > 0 {
                outcomes.push(ClientSwitchOutcome {
                    target: "wsl".to_string(),
                    mode: "synced".to_string(),
                    detail: format!("Synced credentials to {} running WSL distro(s).", count),
                });
            }
        }
    }

    let vault_root = vault.root().to_path_buf();
    let active_id = profile.id.clone();
    let _ = tokio::task::spawn_blocking(move || {
        if let Ok(v) = Vault::open_at(vault_root) {
            let _ = v.set_last_active_account(&active_id);
        }
    })
    .await;

    Ok(SwitchResponse {
        account_id: profile.id,
        email: profile.email,
        initiator_reconnect_required,
        outcomes,
    })
}

fn format_capture_warning(source: &str, err: &str) -> String {
    format!(
        "Skipped {} credential ({})",
        source,
        crate::utils::redact::redact_secrets(err)
    )
}

/// Discover and capture active local Antigravity sessions from OS Keyring, `~/.gemini`, and `state.vscdb`.
pub async fn capture_local_sessions(
    vault: &Vault,
    honor_tombstones: bool,
) -> Result<CaptureSummary, String> {
    let vault_root = vault.root().to_path_buf();
    let (candidates, suppressed_fingerprints) = tokio::task::spawn_blocking(move || {
        let mut found: Vec<(&'static str, DiscoveredExternalGrant)> = Vec::new();

        if let Ok(Some(g)) = read_unified_slot_for_capture() {
            found.push(("os_keyring_unified", g));
        }
        if let Ok(Some(g)) = read_standard_slot_for_capture() {
            found.push(("os_keyring_standard", g));
        }
        // Explicitly probe `~/.gemini/*` disk fallback files even when an OS Keyring slot holds
        // `{"token": null}` (`ExplicitlyCleared`), so external CLI/Desktop logins writing disk
        // token files are still captured while passive status detection remains strictly gated.
        if let Ok(Some(g)) = read_gemini_unified_file_grant() {
            found.push(("gemini_unified_file", g));
        }
        if let Ok(Some(g)) = read_gemini_file_grant() {
            found.push(("gemini_standard_file", g));
        }
        if let Ok(Some(g)) = read_grant_from_client_vscdb(StorageClientKind::AntigravityIde) {
            found.push(("ide_vscdb", g));
        }
        if let Ok(Some(g)) = read_grant_from_client_vscdb(StorageClientKind::DesktopApp) {
            found.push(("desktop_vscdb", g));
        }

        let tombstones = if honor_tombstones {
            Vault::open_at(vault_root)
                .map(|v| v.suppressed_fingerprints())
                .unwrap_or_default()
        } else {
            HashSet::new()
        };
        (found, tombstones)
    })
    .await
    .map_err(|e| format!("Capture probe worker join error: {}", e))?;

    let mut warnings = Vec::new();
    let mut seen_tokens = HashSet::new();
    let mut captured = Vec::new();

    for (source, ext) in candidates {
        let rt = ext.refresh_token.trim().to_string();
        if rt.is_empty() || !seen_tokens.insert(rt.clone()) {
            continue;
        }
        if honor_tombstones {
            let fp = token_digest_hex(&rt);
            if !fp.is_empty() && suppressed_fingerprints.contains(&fp) {
                continue;
            }
        }

        let verified = match refresh_and_verify_token(&rt, Some(ext.track)).await {
            Ok(v) => v,
            Err(err) => {
                warnings.push(format_capture_warning(source, &err));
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

        let vault_root_upsert = vault.root().to_path_buf();
        let email_clone = email.clone();
        let display_name = verified.display_name;
        let project_id = verified.project_id;
        let track = verified.track;
        let upserted = tokio::task::spawn_blocking(move || {
            let v = Vault::open_at(vault_root_upsert)?;
            v.upsert_grant(
                Some(&email_clone),
                display_name,
                project_id,
                track,
                grant,
                None,
                honor_tombstones,
            )
        })
        .await
        .map_err(|e| format!("Vault upsert worker join error: {}", e))??;

        if let Some((profile, created)) = upserted {
            captured.push(CapturedSessionEntry {
                account_id: profile.id,
                email: profile.email,
                channel: track.as_label().to_string(),
                source: source.to_string(),
                created,
            });
        }
    }

    Ok(CaptureSummary { captured, warnings })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::GrantTrack;
    use std::collections::BTreeMap;

    fn make_profile(id: &str, email: &str, track: GrantTrack, rt: &str) -> AccountProfile {
        let mut grants = BTreeMap::new();
        grants.insert(
            track,
            OAuthGrant {
                access_token: format!("ya29.{}", id),
                refresh_token: rt.to_string(),
                expires_in: 3600,
                expires_at: 1_900_000_000,
                token_type: "Bearer".to_string(),
                id_token: None,
            },
        );
        AccountProfile {
            id: id.to_string(),
            email: email.to_string(),
            display_name: None,
            project_id: None,
            preferred_track: track,
            grants,
            telemetry: None,
            quota: None,
            disabled: false,
            banned: false,
            validation_blocked: false,
            validation_url: None,
            appeal_url: None,
            created_at: 1_800_000_000,
            last_used: 1_800_000_000,
        }
    }

    #[test]
    fn capture_warning_formatter_redacts_oauth_secrets_and_bearer_headers() {
        let raw_err = "OAuth refresh failed: refresh_token=1//0g_SECRET_RT_999 access_token=ya29.a0SECRET_ACCESS Authorization: Bearer ya29.b1BEARER_TOKEN";
        let warning = format_capture_warning("os_keyring_unified", raw_err);
        assert!(warning.starts_with("Skipped os_keyring_unified credential ("));
        assert!(!warning.contains("1//0g_SECRET_RT_999"));
        assert!(!warning.contains("ya29.a0SECRET_ACCESS"));
        assert!(!warning.contains("ya29.b1BEARER_TOKEN"));
        assert!(warning.contains("[REDACTED]"));
    }

    #[test]
    fn ide_status_prefers_live_standard_keyring_over_stale_offline_vscdb() {
        let acc_old = make_profile(
            "acc-old",
            "stale.db@gmail.com",
            GrantTrack::Standard,
            "1//0g_stale_db_rt",
        );
        let acc_live = make_profile(
            "acc-live",
            "live.keyring@gmail.com",
            GrantTrack::Standard,
            "1//0g_live_std_rt",
        );
        let profiles = vec![acc_old, acc_live];
        let tombstones = HashSet::new();

        let std_grant = Some(DiscoveredExternalGrant {
            track: GrantTrack::Standard,
            access_token: Some("ya29.live".into()),
            refresh_token: "1//0g_live_std_rt".into(),
            expires_at: 1_900_000_000,
            email: Some("live.keyring@gmail.com".into()),
            id_token: None,
            is_gcp_tos: false,
        });
        let stale_ide_db = Some(DiscoveredExternalGrant {
            track: GrantTrack::Standard,
            access_token: Some("ya29.stale".into()),
            refresh_token: "1//0g_stale_db_rt".into(),
            expires_at: 1_900_000_000,
            email: Some("stale.db@gmail.com".into()),
            id_token: None,
            is_gcp_tos: false,
        });

        let status = resolve_clients_status_from_grants(
            &profiles,
            &tombstones,
            true,
            false,
            false,
            None,
            None,
            None,
            std_grant,
            stale_ide_db.clone(),
            stale_ide_db,
        );

        assert_eq!(status.ide.active_account_id.as_deref(), Some("acc-live"));
        assert_eq!(
            status.ide.active_email.as_deref(),
            Some("live.keyring@gmail.com")
        );
        assert_eq!(
            status.classic.active_account_id.as_deref(),
            Some("acc-live")
        );
        assert_eq!(status.agy.active_account_id.as_deref(), Some("acc-live"));

        // When both OS Keyring slots are empty, IDE still falls back to offline state.vscdb.
        let fallback_status = resolve_clients_status_from_grants(
            &profiles,
            &tombstones,
            false,
            false,
            false,
            None,
            None,
            None,
            None,
            Some(DiscoveredExternalGrant {
                track: GrantTrack::Standard,
                access_token: Some("ya29.stale".into()),
                refresh_token: "1//0g_stale_db_rt".into(),
                expires_at: 1_900_000_000,
                email: Some("stale.db@gmail.com".into()),
                id_token: None,
                is_gcp_tos: false,
            }),
            None,
        );
        assert_eq!(
            fallback_status.ide.active_account_id.as_deref(),
            Some("acc-old")
        );
    }
}
