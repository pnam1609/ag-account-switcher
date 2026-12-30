use crate::protocol::{
    InspectRelaunchInterruptsResponse, PrepareRelaunchResponse, RelaunchInterruptItem,
};
use crate::switcher::{cascade_resume, hub_rpc};
use crate::targets::keyring_store::{
    write_gemini_fallback_files, write_standard_slot, write_unified_slot, GeminiFileScope,
};
use crate::targets::runtime_probe::DetectedBinaryRole;
use crate::targets::vscdb_store::sync_offline_onboarding_stores;
use crate::targets::wsl_bridge::sync_credentials_to_wsl_blocking;
use crate::targets::{
    parse_targets_spec, prepare_account_for_switch, runtime_probe, AgyCliAdapter, ClientTarget,
    DesktopClientAdapter, IdeClientAdapter,
};
use crate::utils::redact::redact_secrets;
use crate::vault::Vault;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;
use std::thread;
use std::time::{Duration, Instant};
use uuid::Uuid;

const RELAUNCH_SPEC_FILE: &str = ".relaunch.json";
const RELAUNCH_PEERS_FILE: &str = ".relaunch-peers.json";
const RELAUNCH_LOG_FILE: &str = "relaunch.log";
const RELAUNCH_TTL_SECS: i64 = 300;
const HOST_EXIT_TIMEOUT_SECS: u64 = 120;
const PEER_EXIT_TIMEOUT_SECS: u64 = 25;
const HOST_POLL_INTERVAL_MS: u64 = 80;
const INITIATOR_CONFIRM_QUIT_GRACE_MS: u64 = 180;
const PEER_GRACEFUL_OS_FALLBACK_MS: u64 = 900;
const HUB_RELEASE_AFTER_WINDOW_CLOSE_MS: u64 = 800;
const HUB_RELEASE_CHECK_INTERVAL_MS: u64 = 400;
const SAME_APP_CHILD_GRACE_MS: u64 = 1_500;
const POST_EXIT_SETTLE_MS: u64 = 180;
const POST_RELAUNCH_CASCADE_GUARD_SECS: u64 = 14;

fn default_expected_hub_count() -> usize {
    1
}

/// Participating IDE / Desktop host entry in a Coordinated Multi-IDE Clean Restart.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RelaunchHostEntry {
    pub host_root_pid: u32,
    pub host_kind: String, // "vscode" | "classic" | "ide"
    pub exe_path: PathBuf,
    #[serde(default)]
    pub relaunch_args: Vec<String>,
    #[serde(default)]
    pub running_cascade_ids: Vec<String>,
    #[serde(default = "default_expected_hub_count")]
    pub expected_hub_count: usize,
    #[serde(default)]
    pub is_initiator: bool,
}

/// Ephemeral broadcast written to `~/.antigravity-switcher/.relaunch-peers.json` after the
/// Initiator IDE closes its window, allowing peer IDEs running `AG Account Switcher` to quit
/// via official `workbench.action.quit` (preserving Hot Exit & multi-window layouts).
/// Strictly contains ZERO secrets.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PeerQuitSignal {
    pub nonce: String,
    pub created_at_unix: i64,
    pub peer_root_pids: Vec<u32>,
    #[serde(default)]
    pub peer_tree_pids: Vec<u32>,
}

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
    #[serde(default)]
    pub hosts: Vec<RelaunchHostEntry>,
    pub created_at_unix: i64,
}

impl RelaunchSpec {
    pub fn effective_hosts(&self) -> Vec<RelaunchHostEntry> {
        if !self.hosts.is_empty() {
            return self.hosts.clone();
        }
        vec![RelaunchHostEntry {
            host_root_pid: self.host_root_pid,
            host_kind: self.host_kind.clone(),
            exe_path: self.exe_path.clone(),
            relaunch_args: self.relaunch_args.clone(),
            running_cascade_ids: self.running_cascade_ids.clone(),
            expected_hub_count: 1,
            is_initiator: true,
        }]
    }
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
    clear_peer_quit_signal_if_matching(vault, expected_nonce);
}

pub fn write_peer_quit_signal(vault: &Vault, signal: &PeerQuitSignal) -> Result<(), String> {
    let bytes = serde_json::to_vec(signal)
        .map_err(|e| format!("Failed serializing peer quit signal: {}", e))?;
    vault.write_aux_file_locked(RELAUNCH_PEERS_FILE, &bytes)?;
    Ok(())
}

pub fn clear_peer_quit_signal_if_matching(vault: &Vault, expected_nonce: &str) {
    if let Ok(Some(bytes)) = vault.read_aux_file_locked(RELAUNCH_PEERS_FILE) {
        if let Ok(sig) = serde_json::from_slice::<PeerQuitSignal>(&bytes) {
            if sig.nonce == expected_nonce {
                vault.remove_aux_file_locked(RELAUNCH_PEERS_FILE);
            }
        }
    }
}

pub fn inspect_relaunch_interrupts(
    host_pid: u32,
    targets_spec: &str,
) -> Result<InspectRelaunchInterruptsResponse, String> {
    let target_list = parse_targets_spec(targets_spec)?;
    let wants_ide = target_list.contains(&"ide");
    let wants_classic = target_list.contains(&"classic");

    let live_hub_pids: Vec<u32> = hub_rpc::discover_live_hubs()
        .into_iter()
        .map(|h| h.pid)
        .collect();
    let hosts = runtime_probe::discover_participating_hosts(
        host_pid,
        &live_hub_pids,
        wants_ide,
        wants_classic,
    )?;

    let host_count = hosts.len();
    let peer_host_count = host_count.saturating_sub(1);
    let commands = runtime_probe::scan_active_terminal_commands_for_hosts(&hosts);
    let items = commands
        .into_iter()
        .map(|cmd| RelaunchInterruptItem {
            kind: "terminal".to_string(),
            label: cmd.label,
            host_kind: cmd.host_kind,
            host_label: cmd.host_label,
            pid: cmd.pid,
        })
        .collect();

    Ok(InspectRelaunchInterruptsResponse {
        host_count,
        peer_host_count,
        items,
    })
}

pub async fn prepare_host_relaunch(
    vault: &Vault,
    account_id: &str,
    host_pid: u32,
    targets_spec: &str,
    sync_wsl: bool,
) -> Result<PrepareRelaunchResponse, String> {
    let target_list = parse_targets_spec(targets_spec)?;
    let wants_ide = target_list.contains(&"ide");
    let wants_classic = target_list.contains(&"classic");

    let live_hub_pids: Vec<u32> = hub_rpc::discover_live_hubs()
        .into_iter()
        .map(|h| h.pid)
        .collect();
    let discovered_hosts = runtime_probe::discover_participating_hosts(
        host_pid,
        &live_hub_pids,
        wants_ide,
        wants_classic,
    )?;
    let initiator_host = discovered_hosts
        .first()
        .cloned()
        .ok_or_else(|| "Failed resolving initiator IDE host process".to_string())?;

    let profile = prepare_account_for_switch(vault, account_id).await?;

    let mut host_entries = Vec::with_capacity(discovered_hosts.len());
    let mut assigned_cascades: HashSet<String> = HashSet::new();
    for (idx, h) in discovered_hosts.into_iter().enumerate() {
        let (raw_cascades, hub_count) =
            hub_rpc::collect_running_cascades_and_hub_count_for_host_root(h.root_pid).await;
        let unique_cascades: Vec<String> = raw_cascades
            .into_iter()
            .filter(|cid| assigned_cascades.insert(cid.clone()))
            .collect();
        host_entries.push(RelaunchHostEntry {
            host_root_pid: h.root_pid,
            host_kind: h.host_kind.to_string(),
            exe_path: h.exe_path,
            relaunch_args: h.relaunch_args,
            running_cascade_ids: unique_cascades,
            expected_hub_count: hub_count.max(1),
            is_initiator: idx == 0,
        });
    }

    let initiator_cascades = host_entries
        .first()
        .map(|h| h.running_cascade_ids.clone())
        .unwrap_or_default();
    let peer_host_count = host_entries.len().saturating_sub(1);
    let total_cascades: usize = host_entries
        .iter()
        .map(|h| h.running_cascade_ids.len())
        .sum();

    let nonce = Uuid::new_v4().simple().to_string();
    let spec = RelaunchSpec {
        nonce: nonce.clone(),
        account_id: profile.id.clone(),
        host_root_pid: initiator_host.root_pid,
        host_kind: initiator_host.host_kind.to_string(),
        exe_path: initiator_host.exe_path.clone(),
        relaunch_args: initiator_host.relaunch_args,
        targets: target_list.into_iter().map(str::to_string).collect(),
        sync_wsl,
        running_cascade_ids: initiator_cascades,
        hosts: host_entries,
        created_at_unix: chrono::Utc::now().timestamp(),
    };

    vault.remove_aux_file_locked(RELAUNCH_PEERS_FILE);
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
            "Armed clean relaunch for {} (host={} pid={} peers={} total_active_cascades={})",
            profile.email, spec.host_kind, spec.host_root_pid, peer_host_count, total_cascades
        ),
    );

    Ok(PrepareRelaunchResponse {
        account_id: profile.id,
        email: profile.email,
        host_root_pid: spec.host_root_pid,
        host_kind: spec.host_kind,
        exe_path: spec.exe_path.to_string_lossy().to_string(),
        peer_host_count,
        armed: true,
    })
}

struct TrackedHostQuitState {
    entry: RelaunchHostEntry,
    quit_started_at: Option<Instant>,
    hubs_released: bool,
    os_graceful_sent: bool,
    exited: bool,
}

pub fn execute_finish_relaunch(vault: &Vault, expected_nonce: &str) -> Result<(), String> {
    let now = chrono::Utc::now().timestamp();
    let spec = read_validated_relaunch_spec(vault, expected_nonce, now)?;
    let all_hosts = spec.effective_hosts();

    let start = Instant::now();
    let initiator_deadline = start + Duration::from_secs(HOST_EXIT_TIMEOUT_SECS);
    let mut tracked: Vec<TrackedHostQuitState> = all_hosts
        .into_iter()
        .enumerate()
        .map(|(idx, entry)| TrackedHostQuitState {
            entry,
            quit_started_at: (idx == 0).then_some(start),
            hubs_released: false,
            os_graceful_sent: false,
            exited: false,
        })
        .collect();

    let mut peers_broadcast_at: Option<Instant> = None;
    let mut initiator_exited_at: Option<Instant> = None;
    let mut last_renderer_probe = start;

    loop {
        let now_inst = Instant::now();
        let should_probe_renderers =
            last_renderer_probe.elapsed() >= Duration::from_millis(HUB_RELEASE_CHECK_INTERVAL_MS);
        if should_probe_renderers {
            last_renderer_probe = now_inst;
        }

        // 1. Update exit status & release descendant agy hubs once renderer windows close
        for (idx, item) in tracked.iter_mut().enumerate() {
            if item.exited {
                continue;
            }
            if !runtime_probe::is_host_root_pid_alive(item.entry.host_root_pid) {
                item.exited = true;
                if idx == 0 && initiator_exited_at.is_none() {
                    initiator_exited_at = Some(now_inst);
                }
                continue;
            }

            if let Some(q_start) = item.quit_started_at {
                if !item.hubs_released
                    && should_probe_renderers
                    && q_start.elapsed() >= Duration::from_millis(HUB_RELEASE_AFTER_WINDOW_CLOSE_MS)
                    && !runtime_probe::has_live_renderer_children(item.entry.host_root_pid)
                {
                    item.hubs_released = true;
                    let killed = runtime_probe::terminate_descendant_language_servers_for_pid(
                        item.entry.host_root_pid,
                    );
                    if !killed.is_empty() {
                        append_relaunch_log(
                            vault,
                            &format!(
                                "Released {} descendant agy/language_server hub(s) for host {} (pid={})",
                                killed.len(),
                                item.entry.host_kind,
                                item.entry.host_root_pid
                            ),
                        );
                    }
                }
            }
        }

        // 2. Check initiator timeout (user cancelled Save dialog on Initiator -> abort without touching peers)
        let initiator_exited = tracked.first().is_some_and(|h| h.exited);
        if !initiator_exited && now_inst >= initiator_deadline {
            clear_relaunch_spec_if_matching(vault, expected_nonce);
            let msg = format!(
                "Host IDE (pid={}) did not exit within {}s (quit cancelled); aborted relaunch safely.",
                spec.host_root_pid, HOST_EXIT_TIMEOUT_SECS
            );
            append_relaunch_log(vault, &msg);
            return Err(msg);
        }

        // 3. Once Initiator confirms quit (either exited OR renderer window closed), broadcast
        //    Tier A `.relaunch-peers.json` so peer IDEs quit cleanly via `workbench.action.quit`!
        if peers_broadcast_at.is_none() && tracked.len() > 1 {
            let initiator_confirmed = initiator_exited
                || (start.elapsed() >= Duration::from_millis(INITIATOR_CONFIRM_QUIT_GRACE_MS)
                    && should_probe_renderers
                    && !runtime_probe::has_live_renderer_children(spec.host_root_pid));
            if initiator_confirmed {
                let alive_peer_roots: Vec<u32> = tracked
                    .iter()
                    .skip(1)
                    .filter(|h| !h.exited)
                    .map(|h| h.entry.host_root_pid)
                    .collect();
                if !alive_peer_roots.is_empty() {
                    let peer_tree_pids =
                        runtime_probe::collect_process_tree_pids(&alive_peer_roots);
                    let sig = PeerQuitSignal {
                        nonce: expected_nonce.to_string(),
                        created_at_unix: chrono::Utc::now().timestamp(),
                        peer_root_pids: alive_peer_roots.clone(),
                        peer_tree_pids,
                    };
                    let _ = write_peer_quit_signal(vault, &sig);
                    append_relaunch_log(
                        vault,
                        &format!(
                            "Broadcast coordinated peer quit signal to {} peer host(s): {:?}",
                            alive_peer_roots.len(),
                            alive_peer_roots
                        ),
                    );
                }
                peers_broadcast_at = Some(now_inst);
                for peer in tracked.iter_mut().skip(1) {
                    if !peer.exited {
                        peer.quit_started_at = Some(now_inst);
                    }
                }
            }
        }

        // 4. Tier B non-destructive OS graceful fallback (WM_CLOSE / SIGTERM, NEVER /F) for peers
        //    without the switcher extension (e.g. Desktop App or secondary profile) after 900ms
        if let Some(b_at) = peers_broadcast_at {
            if b_at.elapsed() >= Duration::from_millis(PEER_GRACEFUL_OS_FALLBACK_MS) {
                for peer in tracked.iter_mut().skip(1) {
                    if !peer.exited && !peer.os_graceful_sent && !peer.hubs_released {
                        peer.os_graceful_sent = true;
                        if peer.entry.host_kind == "classic"
                            || runtime_probe::has_live_renderer_children(peer.entry.host_root_pid)
                        {
                            runtime_probe::request_graceful_window_close(peer.entry.host_root_pid);
                            append_relaunch_log(
                                vault,
                                &format!(
                                    "Sent graceful OS close request to peer {} (pid={})",
                                    peer.entry.host_kind, peer.entry.host_root_pid
                                ),
                            );
                        }
                    }
                }
            }
        }

        // 5. Exit condition: all tracked hosts exited, OR initiator exited and peer budget elapsed
        if tracked.iter().all(|h| h.exited) {
            break;
        }
        if let Some(init_exit_time) = initiator_exited_at {
            let peer_wait_anchor = peers_broadcast_at.unwrap_or(init_exit_time);
            if peer_wait_anchor.elapsed() >= Duration::from_secs(PEER_EXIT_TIMEOUT_SECS) {
                for peer in tracked.iter().skip(1).filter(|h| !h.exited) {
                    append_relaunch_log(
                        vault,
                        &format!(
                            "Peer host {} (pid={}) remained open after {}s (save prompt active); skipping peer relaunch to protect unsaved work.",
                            peer.entry.host_kind, peer.entry.host_root_pid, PEER_EXIT_TIMEOUT_SECS
                        ),
                    );
                }
                break;
            }
        }

        thread::sleep(Duration::from_millis(HOST_POLL_INTERVAL_MS));
    }

    clear_peer_quit_signal_if_matching(vault, expected_nonce);

    let exited_hosts: Vec<RelaunchHostEntry> = tracked
        .into_iter()
        .filter(|h| h.exited)
        .map(|h| h.entry)
        .collect();

    let child_grace_deadline = Instant::now() + Duration::from_millis(SAME_APP_CHILD_GRACE_MS);
    while Instant::now() < child_grace_deadline
        && exited_hosts
            .iter()
            .any(|h| runtime_probe::has_direct_same_app_children(h.host_root_pid, &h.exe_path))
    {
        thread::sleep(Duration::from_millis(80));
    }

    thread::sleep(Duration::from_millis(POST_EXIT_SETTLE_MS));

    append_relaunch_log(
        vault,
        &format!(
            "{} host(s) exited cleanly in {}ms; running atomic offline credential & onboarding sync...",
            exited_hosts.len(),
            start.elapsed().as_millis()
        ),
    );

    let verified_spec = read_matching_relaunch_spec_post_exit(vault, expected_nonce)?;
    let profile = vault.load_account(&verified_spec.account_id)?;

    // Single atomic offline credential & onboarding sync while ALL exited IDEs are closed out of RAM!
    sync_offline_onboarding_stores(&profile.email, profile.uses_gcp_tos());

    let wants_ide = verified_spec.targets.iter().any(|t| t == "ide");
    let wants_classic = verified_spec.targets.iter().any(|t| t == "classic");
    let wants_agy = verified_spec.targets.iter().any(|t| t == "agy");

    let force_unified = wants_classic || exited_hosts.iter().any(|h| h.host_kind == "classic");
    let _ = write_unified_slot(&profile, force_unified);
    let _ = write_standard_slot(&profile);
    let _ = write_gemini_fallback_files(&profile, GeminiFileScope::AllLocal);

    if wants_ide && !runtime_probe::is_client_running(DetectedBinaryRole::AntigravityIde) {
        let _ = IdeClientAdapter.stage_credentials(&profile, false);
    }
    if wants_classic && !runtime_probe::is_client_running(DetectedBinaryRole::DesktopApp) {
        let _ = DesktopClientAdapter.stage_credentials(&profile, true);
    }
    if wants_agy {
        let _ = AgyCliAdapter.apply_switch(&profile, false, false);
    }

    let _ = vault.set_last_active_account(&profile.id);
    clear_relaunch_spec_if_matching(vault, expected_nonce);

    // Collect union of all running cascades owned by any exited host
    let mut all_tracked_cascades: Vec<String> = Vec::new();
    let mut seen_cids: HashSet<String> = HashSet::new();
    for h in &exited_hosts {
        for cid in &h.running_cascade_ids {
            if seen_cids.insert(cid.clone()) {
                all_tracked_cascades.push(cid.clone());
            }
        }
    }

    if all_tracked_cascades.is_empty() {
        // 0 active cascades -> relaunch ALL exited IDEs immediately in parallel (0ms stagger)!
        for h in &exited_hosts {
            match runtime_probe::start_executable_detached(&h.exe_path, &h.relaunch_args) {
                Ok(()) => append_relaunch_log(
                    vault,
                    &format!(
                        "Relaunched {} (prev_pid={}) for {}",
                        h.host_kind, h.host_root_pid, profile.email
                    ),
                ),
                Err(err) => {
                    append_relaunch_log(
                        vault,
                        &format!("Relaunch spawn error for {}: {}", h.host_kind, err),
                    );
                    if h.is_initiator {
                        return Err(err);
                    }
                }
            }
        }
    } else {
        // Per-Host Staggered Checkpoint Handoff:
        // Launch each host with ONLY its own `running_cascade_ids` marked `RUNNING` (holding sibling
        // cascades at `IDLE`) until its new `daemon/hub_<port>.json` registers, so `Store.Init()`
        // never hijacks an active chat thread across IDEs!
        for (idx, h) in exited_hosts.iter().enumerate() {
            let active_for_host = &h.running_cascade_ids;
            let demoted_for_host: Vec<String> = all_tracked_cascades
                .iter()
                .filter(|cid| !active_for_host.contains(cid))
                .cloned()
                .collect();

            let baseline_hub_files = cascade_resume::snapshot_hub_discovery_files();
            if let Err(err) = cascade_resume::apply_staggered_cascade_checkpoint(
                active_for_host,
                &demoted_for_host,
            ) {
                append_relaunch_log(
                    vault,
                    &format!(
                        "Warning: staggered checkpoint stage {} ({}) skipped: {}",
                        idx, h.host_kind, err
                    ),
                );
            }

            if let Err(err) =
                runtime_probe::start_executable_detached(&h.exe_path, &h.relaunch_args)
            {
                append_relaunch_log(
                    vault,
                    &format!("Relaunch spawn error for {}: {}", h.host_kind, err),
                );
                if h.is_initiator {
                    return Err(err);
                }
                continue;
            }

            append_relaunch_log(
                vault,
                &format!(
                    "Relaunched host {}/{} ({} prev_pid={} active_cascades={} held_idle={}) for {}",
                    idx + 1,
                    exited_hosts.len(),
                    h.host_kind,
                    h.host_root_pid,
                    active_for_host.len(),
                    demoted_for_host.len(),
                    profile.email
                ),
            );

            let reapplied = cascade_resume::guard_staggered_cascades_until_new_hub_starts(
                active_for_host,
                &demoted_for_host,
                &baseline_hub_files,
                h.expected_hub_count.max(1),
                Duration::from_secs(POST_RELAUNCH_CASCADE_GUARD_SECS),
            );
            if reapplied > 0 {
                append_relaunch_log(
                    vault,
                    &format!(
                        "Re-protected staggered checkpoint {} time(s) while {} booted",
                        reapplied, h.host_kind
                    ),
                );
            }
        }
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
            hosts: vec![
                RelaunchHostEntry {
                    host_root_pid: 9999,
                    host_kind: "vscode".into(),
                    exe_path: PathBuf::from("Code.exe"),
                    relaunch_args: vec!["--profile".into(), "Default".into()],
                    running_cascade_ids: vec!["e19dfda0-68da-4498-8e9e-4b38646440cf".into()],
                    expected_hub_count: 1,
                    is_initiator: true,
                },
                RelaunchHostEntry {
                    host_root_pid: 8888,
                    host_kind: "ide".into(),
                    exe_path: PathBuf::from("Antigravity IDE.exe"),
                    relaunch_args: vec![],
                    running_cascade_ids: vec!["8937e2f3-8669-452b-b9d5-28e104b95fc1".into()],
                    expected_hub_count: 1,
                    is_initiator: false,
                },
            ],
            created_at_unix: 1_700_000_000,
        };

        write_relaunch_spec(&vault, &spec).unwrap();
        let peer_sig = PeerQuitSignal {
            nonce: "nonce-123".into(),
            created_at_unix: 1_700_000_001,
            peer_root_pids: vec![8888],
            peer_tree_pids: vec![8888, 8895],
        };
        write_peer_quit_signal(&vault, &peer_sig).unwrap();
        assert!(vault.root().join(RELAUNCH_PEERS_FILE).exists());

        let raw_text = std::fs::read_to_string(vault.root().join(RELAUNCH_SPEC_FILE)).unwrap();
        assert!(!raw_text.contains("refresh_token"));
        assert!(!raw_text.contains("access_token"));

        let loaded = read_validated_relaunch_spec(&vault, "nonce-123", 1_700_000_020).unwrap();
        assert_eq!(loaded, spec);
        assert_eq!(loaded.effective_hosts().len(), 2);
        assert_eq!(
            read_matching_relaunch_spec_post_exit(&vault, "nonce-123").unwrap(),
            spec
        );

        assert!(read_validated_relaunch_spec(&vault, "wrong-nonce", 1_700_000_020).is_err());
        assert!(vault.root().join(RELAUNCH_SPEC_FILE).exists());
        assert!(vault.root().join(RELAUNCH_PEERS_FILE).exists());

        clear_peer_quit_signal_if_matching(&vault, "wrong-nonce");
        assert!(vault.root().join(RELAUNCH_PEERS_FILE).exists());
        clear_peer_quit_signal_if_matching(&vault, "nonce-123");
        assert!(!vault.root().join(RELAUNCH_PEERS_FILE).exists());

        assert!(read_validated_relaunch_spec(&vault, "nonce-123", 1_700_000_400).is_err());
        assert!(!vault.root().join(RELAUNCH_SPEC_FILE).exists());
    }
}
