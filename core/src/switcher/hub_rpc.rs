use crate::domain::AccountProfile;
use crate::protocol::{ClientSwitchOutcome, HubInfo, HubStatusResponse, RunningCascadeInfo};
use crate::switcher::cascade_resume;
use crate::targets::keyring_store::sync_shared_host_credentials;
use crate::targets::runtime_probe::{
    self, HubHostKind, ProcessEntriesSnapshot, ProcessEntrySnapshot,
};
use crate::vault::Vault;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};
use sysinfo::Pid;
use uuid::Uuid;

const LS_SERVICE_PATH: &str = "/exa.language_server_pb.LanguageServerService";
const RPC_TIMEOUT_MS: u64 = 2_500;
const CASE2_IN_PLACE_ADOPT_WAIT_MS: u64 = 1_500;
const CASE2_IN_PLACE_POLL_INTERVAL_MS: u64 = 120;
const STAGGERED_HOST_HUB_BOOT_WAIT_MS: u64 = 4_500;

/// Zero-secret broadcast written to `~/.antigravity-switcher/.reconnect-peers.json` when peer IDE
/// `agy --hub` subprocesses are recycled, triggering `antigravity.reconnect` at `0ms` backoff.
pub const RECONNECT_PEERS_FILE: &str = ".reconnect-peers.json";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PeerReconnectSignal {
    pub nonce: String,
    pub created_at_unix: i64,
    pub peer_root_pids: Vec<u32>,
    #[serde(default)]
    pub peer_tree_pids: Vec<u32>,
}

pub fn write_peer_reconnect_signal(
    vault: &Vault,
    mut peer_root_pids: Vec<u32>,
    mut peer_tree_pids: Vec<u32>,
) -> Result<PeerReconnectSignal, String> {
    peer_root_pids.sort_unstable();
    peer_root_pids.dedup();
    peer_tree_pids.sort_unstable();
    peer_tree_pids.dedup();

    let signal = PeerReconnectSignal {
        nonce: Uuid::new_v4().simple().to_string(),
        created_at_unix: chrono::Utc::now().timestamp(),
        peer_root_pids,
        peer_tree_pids,
    };
    let bytes = serde_json::to_vec(&signal)
        .map_err(|e| format!("Failed serializing peer reconnect signal: {}", e))?;
    vault.write_aux_file_locked(RECONNECT_PEERS_FILE, &bytes)?;
    Ok(signal)
}

#[derive(Clone)]
pub struct DiscoveredHub {
    pub pid: u32,
    pub ppid: Option<u32>,
    pub http_port: u16,
    pub https_port: u16,
    pub csrf_token: String,
    pub ls_version: Option<String>,
    pub workspace_dir: Option<String>,
}

impl fmt::Debug for DiscoveredHub {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DiscoveredHub")
            .field("pid", &self.pid)
            .field("ppid", &self.ppid)
            .field("http_port", &self.http_port)
            .field("https_port", &self.https_port)
            .field("csrf_token", &"[REDACTED]")
            .field("ls_version", &self.ls_version)
            .field("workspace_dir", &self.workspace_dir)
            .finish()
    }
}

impl DiscoveredHub {
    pub fn endpoint_url(&self, method: &str) -> Option<String> {
        if self.http_port > 0 {
            Some(format!(
                "http://127.0.0.1:{}{}/{}",
                self.http_port, LS_SERVICE_PATH, method
            ))
        } else if self.https_port > 0 {
            Some(format!(
                "https://127.0.0.1:{}{}/{}",
                self.https_port, LS_SERVICE_PATH, method
            ))
        } else {
            None
        }
    }

    pub fn protocol(&self) -> &'static str {
        if self.http_port > 0 {
            "http"
        } else {
            "https"
        }
    }

    pub fn active_port(&self) -> u16 {
        if self.http_port > 0 {
            self.http_port
        } else {
            self.https_port
        }
    }
}

#[derive(Debug, Clone)]
pub struct PendingHostGroup {
    pub host_root_pid: u32,
    pub window_host_pid: u32,
    pub signal_root_pid: u32,
    pub host_kind: HubHostKind,
    pub tree_pids: Vec<u32>,
    pub is_initiator: bool,
    pub is_peer: bool,
    pub hubs: Vec<DiscoveredHub>,
    pub running_cascade_ids: Vec<String>,
    pub cascade_probe_ok: bool,
    pub expected_hub_count: usize,
}

fn is_ancestor_in_entries(
    entries: &[ProcessEntrySnapshot],
    possible_ancestor: u32,
    mut leaf_pid: u32,
) -> bool {
    if possible_ancestor == leaf_pid {
        return true;
    }
    let mut visited = HashSet::from([leaf_pid]);
    while let Some(entry) = entries.iter().find(|e| e.pid == leaf_pid) {
        let Some(ppid) = entry.ppid else {
            break;
        };
        if ppid == possible_ancestor {
            return true;
        }
        if !visited.insert(ppid) {
            break;
        }
        leaf_pid = ppid;
    }
    false
}

/// Group pending `DiscoveredHub` instances per individual IDE window (`window_host_pid`, e.g. each
/// open VS Code or Antigravity IDE project window's Extension Host process) from a single `sysinfo`
/// snapshot, ordering the Initiator window FIRST (`index 0`) and scoping `signal_root_pid` +
/// `tree_pids` to that exact window whenever multiple windows share one Electron `host_root_pid`.
pub fn group_pending_hubs_by_host_from_entries(
    entries: &[ProcessEntrySnapshot],
    pending_hubs: &[DiscoveredHub],
    initiator_host_pid: Option<u32>,
) -> Vec<PendingHostGroup> {
    group_pending_hubs_by_host_with_siblings_from_entries(
        entries,
        pending_hubs,
        &[],
        initiator_host_pid,
    )
}

pub fn group_pending_hubs_by_host_with_siblings_from_entries(
    entries: &[ProcessEntrySnapshot],
    pending_hubs: &[DiscoveredHub],
    already_on_target_hubs: &[DiscoveredHub],
    initiator_host_pid: Option<u32>,
) -> Vec<PendingHostGroup> {
    let initiator_resolved = initiator_host_pid.map(|hpid| {
        runtime_probe::resolve_ide_window_host_from_entries(entries, hpid)
            .or_else(|| {
                runtime_probe::resolve_host_root_from_entries(entries, hpid)
                    .ok()
                    .map(|r| (r.root_pid, hpid))
            })
            .unwrap_or((hpid, hpid))
    });

    // Keyed by `window_host_pid` so 3 open VS Code windows (sharing one `Code.exe` `root_pid`)
    // AND standalone `Antigravity Desktop` (`AG App`, `HubHostKind::DesktopApp`) become independent groups!
    let mut by_window: HashMap<u32, (u32, HubHostKind, Vec<DiscoveredHub>)> = HashMap::new();
    for hub in pending_hubs {
        let (elec_root_pid, win_host_pid, host_kind) =
            match runtime_probe::classify_hub_host_from_entries(entries, hub.pid) {
                (Some((root_pid, win_pid)), kind) => (root_pid, win_pid, kind),
                (None, _) => (hub.pid, hub.pid, HubHostKind::Standalone),
            };
        let slot = by_window
            .entry(win_host_pid)
            .or_insert_with(|| (elec_root_pid, host_kind, Vec::new()));
        if slot.1 == HubHostKind::Standalone && host_kind != HubHostKind::Standalone {
            slot.1 = host_kind;
        }
        slot.2.push(hub.clone());
    }

    let mut all_windows_by_electron_root: HashMap<u32, HashSet<u32>> = HashMap::new();
    for (win_host_pid, (elec_root_pid, host_kind, _)) in &by_window {
        if *host_kind == HubHostKind::IdeWindow {
            all_windows_by_electron_root
                .entry(*elec_root_pid)
                .or_default()
                .insert(*win_host_pid);
        }
    }
    // Seed sibling `IdeWindow` hubs that are already on `target_email` so a pending peer window
    // sharing the same Electron root scopes `signal_root_pid` strictly to its own Extension Host.
    for hub in already_on_target_hubs {
        if let (Some((elec_root_pid, win_host_pid)), HubHostKind::IdeWindow) =
            runtime_probe::classify_hub_host_from_entries(entries, hub.pid)
        {
            all_windows_by_electron_root
                .entry(elec_root_pid)
                .or_default()
                .insert(win_host_pid);
        }
    }
    if let Some((init_root, init_win)) = initiator_resolved {
        if init_win != init_root {
            all_windows_by_electron_root
                .entry(init_root)
                .or_default()
                .insert(init_win);
        }
    }
    // Also detect sibling IDE Extension Host processes sharing the same Electron root even if
    // their hub has not spawned yet, excluding generic `NodeService` utility processes
    // (PtyHost, FileWatcher, SharedProcess) that do not represent separate editor windows.
    for entry in entries {
        let is_remote_ext = runtime_probe::is_remote_ide_extension_host_entry(entry);
        if !is_remote_ext
            && !runtime_probe::is_supported_ide_host_executable(&entry.name, &entry.exe_path)
        {
            continue;
        }
        let is_ext_host = is_remote_ext
            || entry.args.iter().any(|a| {
                let lower = a.to_ascii_lowercase();
                lower == "--type=extensionhost"
                    || (lower.contains("extensionhost")
                        && !lower.starts_with("--add-dir")
                        && !lower.starts_with("--workspace"))
            });
        if is_ext_host {
            if let (Some((root_pid, win_pid)), HubHostKind::IdeWindow) =
                runtime_probe::classify_hub_host_from_entries(entries, entry.pid)
            {
                if win_pid != root_pid {
                    all_windows_by_electron_root
                        .entry(root_pid)
                        .or_default()
                        .insert(win_pid);
                }
            }
        }
    }

    let mut groups: Vec<PendingHostGroup> = by_window
        .into_iter()
        .map(|(win_host_pid, (elec_root_pid, host_kind, mut hubs))| {
            hubs.sort_by_key(|h| h.pid);
            let is_ide_window = host_kind == HubHostKind::IdeWindow;
            let shared_electron_root = is_ide_window
                && all_windows_by_electron_root
                    .get(&elec_root_pid)
                    .is_some_and(|ws| ws.len() > 1);
            let is_initiator = if is_ide_window {
                match initiator_resolved {
                    Some((_, init_win)) if init_win == win_host_pid => true,
                    Some((init_root, init_win))
                        if init_root == elec_root_pid
                            && (win_host_pid == elec_root_pid
                                || (!shared_electron_root && init_win == elec_root_pid)) =>
                    {
                        true
                    }
                    _ => false,
                }
            } else if host_kind == HubHostKind::Standalone {
                initiator_host_pid.is_some_and(|init_pid| {
                    hubs.iter().any(|h| {
                        is_ancestor_in_entries(entries, init_pid, h.pid)
                            || h.ppid
                                .is_some_and(|ppid| is_ancestor_in_entries(entries, init_pid, ppid))
                    })
                })
            } else {
                false
            };
            // `DesktopApp` (`AG App`) natively monitors child `language_server` exits and reloads
            // `/c/<id>` via `onPortChanged` + `buildLsRestartWindowUrl`, so it is never a VS Code peer.
            let is_peer = is_ide_window && !is_initiator;
            let signal_root_pid = if shared_electron_root {
                win_host_pid
            } else {
                elec_root_pid
            };
            let tree_pids = if is_ide_window {
                runtime_probe::collect_process_tree_pids_from_entries(entries, &[signal_root_pid])
            } else {
                Vec::new()
            };
            PendingHostGroup {
                host_root_pid: elec_root_pid,
                window_host_pid: win_host_pid,
                signal_root_pid,
                host_kind,
                tree_pids,
                is_initiator,
                is_peer,
                hubs,
                running_cascade_ids: Vec::new(),
                cascade_probe_ok: true,
                expected_hub_count: 1,
            }
        })
        .collect();

    groups.sort_by_key(|g| (!g.is_initiator, g.host_root_pid, g.window_host_pid));
    groups
}

#[derive(Deserialize)]
struct HubDiscoveryFile {
    pid: u32,
    #[serde(rename = "httpPort", default)]
    http_port: u16,
    #[serde(rename = "httpsPort", default)]
    https_port: u16,
    #[serde(rename = "csrfToken", default)]
    csrf_token: String,
    #[serde(rename = "lsVersion", default)]
    ls_version: Option<String>,
}

impl fmt::Debug for HubDiscoveryFile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HubDiscoveryFile")
            .field("pid", &self.pid)
            .field("http_port", &self.http_port)
            .field("https_port", &self.https_port)
            .field("csrf_token", &"[REDACTED]")
            .field("ls_version", &self.ls_version)
            .finish()
    }
}

fn daemon_dir() -> Option<PathBuf> {
    crate::targets::keyring_store::resolve_gemini_root_dir()
        .map(|g| g.join("antigravity").join("daemon"))
}

fn extract_workspace_dir(cmd: &[std::ffi::OsString]) -> Option<String> {
    for (idx, raw) in cmd.iter().enumerate() {
        let s = raw.to_string_lossy();
        if let Some(rest) = s.strip_prefix("--add-dir=") {
            if !rest.trim().is_empty() {
                return Some(rest.trim_matches('"').to_string());
            }
        } else if s == "--add-dir" {
            if let Some(next) = cmd.get(idx + 1) {
                let val = next.to_string_lossy();
                if !val.trim().is_empty() {
                    return Some(val.trim_matches('"').to_string());
                }
            }
        } else if let Some(rest) = s.strip_prefix("--workspace_id=") {
            if !rest.trim().is_empty() {
                return Some(rest.trim_matches('"').to_string());
            }
        }
    }
    None
}

fn is_verified_hub_process(proc_name: &str, cmd: &[String], is_sandboxed: bool) -> bool {
    let is_fake_sandbox_hub = is_sandboxed && cmd.iter().any(|a| a == "--ag-fake-hub");
    if is_fake_sandbox_hub {
        return true;
    }
    let lower_name = proc_name.to_ascii_lowercase();
    if lower_name.contains("language_server") {
        return true;
    }
    if lower_name != "agy" && lower_name != "agy.exe" {
        return false;
    }
    if cmd.is_empty() {
        return true;
    }
    let args = &cmd[1..];
    runtime_probe::classify_agy_cli_args(args, false, false)
        == runtime_probe::AgyProcessRole::IdeOrDesktopHub
}

fn is_newer_hub_entry(
    cand_mtime: Option<SystemTime>,
    cand_name: &str,
    prev_mtime: Option<SystemTime>,
    prev_name: &str,
) -> bool {
    match (cand_mtime, prev_mtime) {
        (Some(c), Some(p)) => c > p || (c == p && cand_name > prev_name),
        (Some(_), None) => true,
        (None, Some(_)) => false,
        (None, None) => cand_name > prev_name,
    }
}

struct ParsedHubCandidate {
    fname: String,
    mtime: Option<SystemTime>,
    doc: HubDiscoveryFile,
}

fn read_hub_discovery_candidates(dir: &Path) -> Vec<ParsedHubCandidate> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut candidates = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let fname = entry.file_name();
        let fname_str = fname.to_string_lossy().into_owned();
        if !fname_str.starts_with("hub_") || !fname_str.ends_with(".json") {
            continue;
        }
        let Ok(raw) = fs::read_to_string(&path) else {
            continue;
        };
        let Ok(doc) = serde_json::from_str::<HubDiscoveryFile>(&raw) else {
            continue;
        };
        if doc.pid == 0
            || doc.csrf_token.trim().is_empty()
            || (doc.http_port == 0 && doc.https_port == 0)
        {
            continue;
        }
        let mtime = entry.metadata().ok().and_then(|m| m.modified().ok());
        candidates.push(ParsedHubCandidate {
            fname: fname_str,
            mtime,
            doc,
        });
    }
    candidates
}

/// Discover all live `agy --hub` instances by reading `~/.gemini/antigravity/daemon/hub_*.json`
/// and verifying only the parsed candidate PIDs via targeted `ProcessesToUpdate::Some`
/// (zero full-OS scans, zero PowerShell / zero netstat).
pub fn discover_live_hubs() -> Vec<DiscoveredHub> {
    let Some(dir) = daemon_dir() else {
        return Vec::new();
    };
    discover_live_hubs_in_dir(&dir)
}

pub fn discover_live_hubs_in_dir(dir: &Path) -> Vec<DiscoveredHub> {
    let candidates = read_hub_discovery_candidates(dir);
    if candidates.is_empty() {
        return Vec::new();
    }

    let mut candidate_pids: Vec<u32> = candidates.iter().map(|c| c.doc.pid).collect();
    candidate_pids.sort_unstable();
    candidate_pids.dedup();
    let sys = runtime_probe::refresh_targeted_pids(&candidate_pids);
    let is_sandboxed = crate::sandbox::is_sandboxed();

    resolve_live_hub_candidates(candidates, |pid| {
        let proc_ = sys.process(Pid::from_u32(pid))?;
        let proc_name = proc_.name().to_string_lossy();
        let cmd: Vec<String> = proc_
            .cmd()
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        if !is_verified_hub_process(&proc_name, &cmd, is_sandboxed) {
            return None;
        }
        let ppid = proc_.parent().map(|p| p.as_u32());
        let workspace_dir = extract_workspace_dir(proc_.cmd());
        Some((ppid, workspace_dir))
    })
}

#[cfg(test)]
fn discover_live_hubs_in_dir_with_resolver<F>(
    dir: &Path,
    resolve_live_proc: F,
) -> Vec<DiscoveredHub>
where
    F: FnMut(u32) -> Option<(Option<u32>, Option<String>)>,
{
    let candidates = read_hub_discovery_candidates(dir);
    resolve_live_hub_candidates(candidates, resolve_live_proc)
}

fn resolve_live_hub_candidates<F>(
    candidates: Vec<ParsedHubCandidate>,
    mut resolve_live_proc: F,
) -> Vec<DiscoveredHub>
where
    F: FnMut(u32) -> Option<(Option<u32>, Option<String>)>,
{
    let mut by_pid: HashMap<u32, (Option<SystemTime>, String, DiscoveredHub)> = HashMap::new();
    for cand in candidates {
        let doc = cand.doc;
        let Some((ppid, workspace_dir)) = resolve_live_proc(doc.pid) else {
            continue;
        };

        let should_replace = match by_pid.get(&doc.pid) {
            Some((prev_mtime, prev_name, _)) => {
                is_newer_hub_entry(cand.mtime, &cand.fname, *prev_mtime, prev_name)
            }
            None => true,
        };
        if should_replace {
            by_pid.insert(
                doc.pid,
                (
                    cand.mtime,
                    cand.fname,
                    DiscoveredHub {
                        pid: doc.pid,
                        ppid,
                        http_port: doc.http_port,
                        https_port: doc.https_port,
                        csrf_token: doc.csrf_token,
                        ls_version: doc.ls_version,
                        workspace_dir,
                    },
                ),
            );
        }
    }

    let mut hubs: Vec<DiscoveredHub> = by_pid.into_values().map(|(_, _, h)| h).collect();
    hubs.sort_by_key(|h| h.pid);
    hubs
}

fn build_rpc_client() -> Result<Client, String> {
    Client::builder()
        .timeout(Duration::from_millis(RPC_TIMEOUT_MS))
        .danger_accept_invalid_certs(true)
        .build()
        .map_err(|e| format!("Failed creating Hub RPC HTTP client: {}", e))
}

async fn call_hub_rpc(client: &Client, hub: &DiscoveredHub, method: &str) -> Result<Value, String> {
    let url = hub
        .endpoint_url(method)
        .ok_or_else(|| format!("Hub pid {} has no reachable port", hub.pid))?;
    let resp = client
        .post(&url)
        .header("Content-Type", "application/json")
        .header("x-codeium-csrf-token", &hub.csrf_token)
        .body("{}")
        .send()
        .await
        .map_err(|e| format!("RPC {} on hub {} failed: {}", method, hub.pid, e))?;

    let status = resp.status();
    let text = resp
        .text()
        .await
        .map_err(|e| format!("RPC {} body read failed on hub {}: {}", method, hub.pid, e))?;

    if !status.is_success() {
        return Err(format!(
            "RPC {} on hub {} returned HTTP {}",
            method, hub.pid, status
        ));
    }

    if text.trim().is_empty() {
        return Ok(Value::Object(serde_json::Map::new()));
    }
    serde_json::from_str::<Value>(&text)
        .map_err(|e| format!("RPC {} JSON parse failed on hub {}: {}", method, hub.pid, e))
}

pub fn extract_email_from_user_status(doc: &Value) -> Option<String> {
    doc.get("userStatus")
        .and_then(|us| us.get("email"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| s.contains('@'))
        .map(str::to_string)
}

pub fn extract_running_cascades(doc: &Value, hub_pid: u32) -> Vec<RunningCascadeInfo> {
    let mut running = Vec::new();
    let Some(map) = doc.get("trajectorySummaries").and_then(Value::as_object) else {
        return running;
    };
    for (id, entry) in map {
        let status = entry
            .get("status")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if status.to_ascii_uppercase().contains("RUNNING") {
            let summary = entry
                .get("summary")
                .or_else(|| entry.get("title"))
                .and_then(Value::as_str)
                .unwrap_or("Active conversation")
                .to_string();
            running.push(RunningCascadeInfo {
                cascade_id: id.clone(),
                summary,
                status: status.to_string(),
                hub_pid,
            });
        }
    }
    running.sort_by(|a, b| a.cascade_id.cmp(&b.cascade_id));
    running
}

pub async fn get_hub_user_status(client: &Client, hub: &DiscoveredHub) -> Result<Value, String> {
    call_hub_rpc(client, hub, "GetUserStatus").await
}

pub async fn get_hub_running_cascades(
    client: &Client,
    hub: &DiscoveredHub,
) -> Result<Vec<RunningCascadeInfo>, String> {
    let doc = call_hub_rpc(client, hub, "GetAllCascadeTrajectories").await?;
    Ok(extract_running_cascades(&doc, hub.pid))
}

async fn collect_running_cascades_with_client(
    client: &Client,
    hubs: &[DiscoveredHub],
) -> (Vec<String>, usize, bool) {
    if hubs.is_empty() {
        return (Vec::new(), 1, true);
    }

    let mut ids = Vec::new();
    let mut seen = HashSet::new();
    let mut hubs_with_running = 0usize;
    let mut all_probes_ok = true;
    for hub in hubs {
        match get_hub_running_cascades(client, hub).await {
            Ok(list) => {
                let mut this_hub_had_valid = false;
                for item in list {
                    if cascade_resume::is_valid_cascade_id(&item.cascade_id) {
                        this_hub_had_valid = true;
                        if seen.insert(item.cascade_id.clone()) {
                            ids.push(item.cascade_id);
                        }
                    }
                }
                if this_hub_had_valid {
                    hubs_with_running += 1;
                }
            }
            Err(err) => {
                all_probes_ok = false;
                tracing::warn!(
                    pid = hub.pid,
                    error = %crate::utils::redact::redact_secrets(&err),
                    "Hub GetAllCascadeTrajectories probe failed; failing safe to Case 1 hot-reconnect"
                );
            }
        }
    }
    ids.sort();
    (ids, hubs_with_running.max(1), all_probes_ok)
}

pub async fn collect_running_cascades_and_hub_count_from_hubs(
    hubs: &[DiscoveredHub],
) -> (Vec<String>, usize) {
    if hubs.is_empty() {
        return (Vec::new(), 1);
    }
    let Ok(client) = build_rpc_client() else {
        return (Vec::new(), 1);
    };
    let (ids, hubs_with_running, _) = collect_running_cascades_with_client(&client, hubs).await;
    (ids, hubs_with_running)
}

pub async fn collect_running_cascade_ids_from_hubs(hubs: &[DiscoveredHub]) -> Vec<String> {
    collect_running_cascades_and_hub_count_from_hubs(hubs)
        .await
        .0
}

fn normalize_workspace_path(raw: &str) -> Option<String> {
    let mut norm = raw.trim().replace('\\', "/").to_ascii_lowercase();
    while norm.len() > 1 && norm.ends_with('/') && !norm.ends_with(":/") {
        norm.pop();
    }
    (!norm.is_empty()).then_some(norm)
}

fn workspace_paths_match(hint_norm: &str, ws_raw: &str) -> bool {
    let Some(ws_norm) = normalize_workspace_path(ws_raw) else {
        return false;
    };
    if ws_norm == hint_norm {
        return true;
    }
    let is_path_prefix = |parent: &str, child: &str| -> bool {
        child
            .strip_prefix(parent)
            .is_some_and(|rest| parent.ends_with('/') || rest.starts_with('/'))
    };
    is_path_prefix(hint_norm, &ws_norm) || is_path_prefix(&ws_norm, hint_norm)
}

/// Probe all live hubs and return discovery metadata, active emails, running chat cascades,
/// and the primary hub's full `GetUserStatus` JSON for instant local AccountCard hydration.
pub async fn probe_hub_status(workspace_hint: Option<&str>) -> Result<HubStatusResponse, String> {
    let hubs = tokio::task::spawn_blocking(discover_live_hubs)
        .await
        .map_err(|e| format!("Hub discovery worker join error: {}", e))?;
    let client = build_rpc_client()?;

    let mut hub_infos = Vec::with_capacity(hubs.len());
    let mut all_running_cascades = Vec::new();
    let mut seen_cascades: HashSet<String> = HashSet::new();
    let mut primary_user_status: Option<Value> = None;
    let mut preferred_matched = false;

    let hint_norm = workspace_hint.and_then(normalize_workspace_path);

    for hub in &hubs {
        let user_doc = get_hub_user_status(&client, hub).await.ok();
        let active_email = user_doc.as_ref().and_then(extract_email_from_user_status);

        let running = get_hub_running_cascades(&client, hub)
            .await
            .unwrap_or_default();
        let running_count = running.len();
        for c in running {
            if seen_cascades.insert(c.cascade_id.clone()) {
                all_running_cascades.push(c);
            }
        }

        let ws_matches = match (&hint_norm, &hub.workspace_dir) {
            (Some(hint), Some(ws)) => workspace_paths_match(hint, ws),
            _ => false,
        };

        if let Some(doc) = user_doc {
            if ws_matches || (!preferred_matched && primary_user_status.is_none()) {
                primary_user_status = Some(doc);
                if ws_matches {
                    preferred_matched = true;
                }
            }
        }

        hub_infos.push(HubInfo {
            pid: hub.pid,
            ppid: hub.ppid,
            port: hub.active_port(),
            https_port: (hub.https_port > 0).then_some(hub.https_port),
            protocol: hub.protocol().to_string(),
            csrf_token: hub.csrf_token.clone(),
            ls_version: hub.ls_version.clone(),
            workspace_dir: hub.workspace_dir.clone(),
            active_email,
            running_cascades: running_count,
        });
    }

    Ok(HubStatusResponse {
        hubs: hub_infos,
        running_cascades: all_running_cascades,
        primary_user_status,
    })
}

pub struct HubAdoptionReport {
    pub outcome: ClientSwitchOutcome,
    pub initiator_reconnect_required: bool,
    pub ide_hubs_handled: bool,
    pub desktop_outcome: Option<ClientSwitchOutcome>,
}

/// Side-effect boundary for In-Place Hub Hot-Reconnect so unit tests can inject deterministic
/// process snapshots, process terminators, cascade checkpoint hooks, and peer reconnect sinks.
pub trait HubReconnectOps: Send + Sync {
    fn capture_process_entries(&self) -> Vec<ProcessEntrySnapshot>;
    fn write_credentials(&self) -> Result<(), String>;
    fn terminate_hub_pid(&self, pid: u32);
    fn terminate_desktop_hub_pid(&self, pid: u32) {
        self.terminate_hub_pid(pid);
    }
    fn preserve_fast_cascades(&self, cascade_ids: &[String]) -> Result<usize, String>;
    fn apply_staggered_checkpoint(
        &self,
        active_ids: &[String],
        demoted_ids: &[String],
    ) -> Result<usize, String>;
    fn snapshot_hub_files(&self) -> HashSet<String>;
    fn guard_staggered_cascades(
        &self,
        active_ids: &[String],
        demoted_ids: &[String],
        baseline_files: &HashSet<String>,
        expected_hub_count: usize,
        max_wait: Duration,
    );
    fn notify_peers(
        &self,
        peer_root_pids: Vec<u32>,
        peer_tree_pids: Vec<u32>,
    ) -> Result<(), String>;
}

struct ProductionHubReconnectOps {
    vault_root: PathBuf,
    profile: AccountProfile,
    preflight_snapshot: Option<Arc<ProcessEntriesSnapshot>>,
    expected_hub_pids: Vec<u32>,
}

impl HubReconnectOps for ProductionHubReconnectOps {
    fn capture_process_entries(&self) -> Vec<ProcessEntrySnapshot> {
        if let Some(ref snap) = self.preflight_snapshot {
            if self
                .expected_hub_pids
                .iter()
                .all(|&pid| snap.find(pid).is_some())
            {
                return snap.entries().to_vec();
            }
        }
        runtime_probe::capture_process_entries_snapshot()
    }

    fn write_credentials(&self) -> Result<(), String> {
        sync_shared_host_credentials(&self.profile)
    }

    fn terminate_hub_pid(&self, pid: u32) {
        let _ = runtime_probe::force_terminate_pid(pid);
    }

    fn terminate_desktop_hub_pid(&self, pid: u32) {
        let _ = runtime_probe::force_terminate_pid_with_exit_code(
            pid,
            runtime_probe::LS_SELF_RESTART_EXIT_CODE,
        );
    }

    fn preserve_fast_cascades(&self, cascade_ids: &[String]) -> Result<usize, String> {
        cascade_resume::preserve_interrupted_cascades_for_auto_resume(cascade_ids)
    }

    fn apply_staggered_checkpoint(
        &self,
        active_ids: &[String],
        demoted_ids: &[String],
    ) -> Result<usize, String> {
        cascade_resume::apply_staggered_cascade_checkpoint(active_ids, demoted_ids)
    }

    fn snapshot_hub_files(&self) -> HashSet<String> {
        cascade_resume::snapshot_hub_discovery_files()
    }

    fn guard_staggered_cascades(
        &self,
        active_ids: &[String],
        demoted_ids: &[String],
        baseline_files: &HashSet<String>,
        expected_hub_count: usize,
        max_wait: Duration,
    ) {
        let _ = cascade_resume::guard_staggered_cascades_until_new_hub_starts(
            active_ids,
            demoted_ids,
            baseline_files,
            expected_hub_count,
            max_wait,
        );
    }

    fn notify_peers(
        &self,
        peer_root_pids: Vec<u32>,
        peer_tree_pids: Vec<u32>,
    ) -> Result<(), String> {
        let vault = Vault::open_at(self.vault_root.clone())?;
        write_peer_reconnect_signal(&vault, peer_root_pids, peer_tree_pids).map(|_| ())
    }
}

/// Execute Per-Window Adaptive Account Switch across discovered live hubs:
/// - **Same-Email Refresh (`pending_hubs.is_empty()`):** Writes OS Keyring + `~/.gemini/*` and calls
///   `GetAuthStatus` on `already_on_target` hubs with `0` restarts (`mode: "hot_switch_in_place"`).
/// - **Per-Window Account Change (`!pending_hubs.is_empty()`):** Partitions open IDE windows by
///   `window_host_pid` (each VS Code / Antigravity IDE project window evaluated independently):
///   - **Case 2 (Idle Window — `running_cascade_ids.is_empty()`):** Calls `GetAuthStatus` RPC
///     in-place on the same PID (`0` hub kills, `0` `antigravity.reconnect` for that window; promotes
///     only an unresponsive window to Case 1 if `GetUserStatus` hasn't adopted `target_email` within
///     `case2_adopt_timeout`).
///   - **Case 1 (Active-Thread Window — `!running_cascade_ids.is_empty()`):** Directly recycles only
///     that window's child `agy --hub` subprocess(es), re-asserts Keyring, stamps `cascade_resume`
///     checkpoints (staggered per window when `>= 2` windows run active threads simultaneously), sets
///     `initiator_reconnect_required = true` iff the initiator window ran Case 1, and broadcasts
///     `.reconnect-peers.json` scoped strictly to peer windows that ran Case 1.
pub async fn hot_reconnect_hubs(
    vault: &Vault,
    profile: &AccountProfile,
    live_hubs: &[DiscoveredHub],
    initiator_host_pid: Option<u32>,
) -> Result<HubAdoptionReport, String> {
    hot_reconnect_hubs_with_snapshot(vault, profile, live_hubs, initiator_host_pid, None).await
}

pub async fn hot_reconnect_hubs_with_snapshot(
    vault: &Vault,
    profile: &AccountProfile,
    live_hubs: &[DiscoveredHub],
    initiator_host_pid: Option<u32>,
    preflight_snapshot: Option<Arc<ProcessEntriesSnapshot>>,
) -> Result<HubAdoptionReport, String> {
    let ops: Arc<dyn HubReconnectOps> = Arc::new(ProductionHubReconnectOps {
        vault_root: vault.root().to_path_buf(),
        profile: profile.clone(),
        preflight_snapshot,
        expected_hub_pids: live_hubs.iter().map(|h| h.pid).collect(),
    });
    hot_reconnect_hub_list_with_timeout(
        live_hubs,
        &profile.email,
        initiator_host_pid,
        Duration::from_millis(CASE2_IN_PLACE_ADOPT_WAIT_MS),
        ops,
    )
    .await
}

pub async fn hot_reconnect_hub_list(
    initial_hubs: &[DiscoveredHub],
    target_email: &str,
    initiator_host_pid: Option<u32>,
    ops: Arc<dyn HubReconnectOps>,
) -> Result<HubAdoptionReport, String> {
    hot_reconnect_hub_list_with_timeout(
        initial_hubs,
        target_email,
        initiator_host_pid,
        Duration::from_millis(CASE2_IN_PLACE_ADOPT_WAIT_MS),
        ops,
    )
    .await
}

pub async fn hot_reconnect_hub_list_with_timeout(
    initial_hubs: &[DiscoveredHub],
    target_email: &str,
    initiator_host_pid: Option<u32>,
    case2_adopt_timeout: Duration,
    ops: Arc<dyn HubReconnectOps>,
) -> Result<HubAdoptionReport, String> {
    if initial_hubs.is_empty() {
        return Ok(HubAdoptionReport {
            outcome: ClientSwitchOutcome {
                target: "hub".to_string(),
                mode: "credentials_only".to_string(),
                detail: "No running agy hub detected; credentials synced silently.".to_string(),
            },
            initiator_reconnect_required: false,
            ide_hubs_handled: false,
            desktop_outcome: None,
        });
    }

    let ops_snap = ops.clone();
    let entries = tokio::task::spawn_blocking(move || ops_snap.capture_process_entries())
        .await
        .map_err(|e| format!("Process snapshot worker join error: {}", e))?;

    let mut ide_hub_count = 0usize;
    for hub in initial_hubs {
        let (_, kind) = runtime_probe::classify_hub_host_from_entries(&entries, hub.pid);
        if kind != HubHostKind::DesktopApp {
            ide_hub_count += 1;
        }
    }

    let client = build_rpc_client()?;
    let target_lower = target_email.trim().to_ascii_lowercase();

    // Partition live hubs into `already_on_target` vs `pending_hubs`
    let mut already_on_target: Vec<DiscoveredHub> = Vec::new();
    let mut pending_hubs: Vec<DiscoveredHub> = Vec::new();
    let mut already_desktop_count = 0usize;
    for hub in initial_hubs {
        let (_, kind) = runtime_probe::classify_hub_host_from_entries(&entries, hub.pid);
        let cur = get_hub_user_status(&client, hub)
            .await
            .ok()
            .and_then(|d| extract_email_from_user_status(&d))
            .unwrap_or_default()
            .to_ascii_lowercase();
        if !cur.is_empty() && cur == target_lower {
            if kind == HubHostKind::DesktopApp {
                already_desktop_count += 1;
            }
            already_on_target.push(hub.clone());
        } else {
            pending_hubs.push(hub.clone());
        }
    }

    // All live hubs are ALREADY on `target_email` (0 restarts, safe GetAuthStatus hydrate)
    if pending_hubs.is_empty() {
        let ops_write = ops.clone();
        tokio::task::spawn_blocking(move || ops_write.write_credentials())
            .await
            .map_err(|e| format!("Credential write worker join error: {}", e))??;

        for hub in &already_on_target {
            let _ = call_hub_rpc(&client, hub, "GetAuthStatus").await;
        }
        let desktop_outcome = (already_desktop_count > 0).then(|| ClientSwitchOutcome {
            target: "classic".to_string(),
            mode: "hot_switch_in_place".to_string(),
            detail: format!(
                "Refreshed {} Antigravity Desktop hub(s) in-place on {} (0 restarts).",
                already_desktop_count, target_email
            ),
        });
        return Ok(HubAdoptionReport {
            outcome: ClientSwitchOutcome {
                target: "hub".to_string(),
                mode: "hot_switch_in_place".to_string(),
                detail: format!(
                    "All {} running agy hub(s) refreshed auth state on {} (0 restarts).",
                    already_on_target.len(),
                    target_email
                ),
            },
            initiator_reconnect_required: false,
            ide_hubs_handled: ide_hub_count > 0,
            desktop_outcome,
        });
    }

    // Step 1: Snapshot active cascades per individual IDE window / AG App BEFORE mutating Keyring
    let mut pending_window_groups = group_pending_hubs_by_host_with_siblings_from_entries(
        &entries,
        &pending_hubs,
        &already_on_target,
        initiator_host_pid,
    );

    let mut assigned_cascades: HashSet<String> = HashSet::new();
    let mut total_active_cascades: Vec<String> = Vec::new();
    for group in &mut pending_window_groups {
        let (raw_ids, hub_count, probe_ok) =
            collect_running_cascades_with_client(&client, &group.hubs).await;
        let unique_ids: Vec<String> = raw_ids
            .into_iter()
            .filter(|cid| assigned_cascades.insert(cid.clone()))
            .collect();
        total_active_cascades.extend(unique_ids.iter().cloned());
        group.running_cascade_ids = unique_ids;
        group.cascade_probe_ok = probe_ok;
        group.expected_hub_count = if group.running_cascade_ids.is_empty() && !probe_ok {
            group.hubs.len().max(1)
        } else {
            hub_count.max(1)
        };
    }

    // Step 2: Write new credentials to OS Keyring (`Unified` + `Standard`) + `~/.gemini/*`
    let ops_write = ops.clone();
    tokio::task::spawn_blocking(move || ops_write.write_credentials())
        .await
        .map_err(|e| format!("Credential write worker join error: {}", e))??;

    // Any hubs that were ALREADY on `target_email` can safely refresh tokens via GetAuthStatus
    for hub in &already_on_target {
        let _ = call_hub_rpc(&client, hub, "GetAuthStatus").await;
    }

    // Step 3: Split window groups into Case 2 (Idle -> In-Place GetAuthStatus) vs Case 1 (Active -> Hot-Reconnect).
    // Only groups whose cascade probe succeeded AND confirmed zero running cascades enter Case 2.
    let mut idle_groups: Vec<PendingHostGroup> = Vec::new();
    let mut active_groups: Vec<PendingHostGroup> = Vec::new();
    for group in pending_window_groups {
        if group.cascade_probe_ok && group.running_cascade_ids.is_empty() {
            idle_groups.push(group);
        } else {
            active_groups.push(group);
        }
    }

    let mut in_place_switched_hubs = 0usize;
    let mut in_place_desktop_hubs = already_desktop_count;
    if !idle_groups.is_empty() {
        let mut unconfirmed_hub_pids: HashSet<u32> = HashSet::new();
        for group in &idle_groups {
            for hub in &group.hubs {
                if call_hub_rpc(&client, hub, "GetAuthStatus").await.is_ok() {
                    let adopted_now = get_hub_user_status(&client, hub)
                        .await
                        .ok()
                        .and_then(|d| extract_email_from_user_status(&d))
                        .is_some_and(|em| em.eq_ignore_ascii_case(&target_lower));
                    if !adopted_now {
                        unconfirmed_hub_pids.insert(hub.pid);
                    }
                } else {
                    unconfirmed_hub_pids.insert(hub.pid);
                }
            }
        }

        let deadline = Instant::now() + case2_adopt_timeout;
        let poll_step = Duration::from_millis(CASE2_IN_PLACE_POLL_INTERVAL_MS);
        while !unconfirmed_hub_pids.is_empty() && Instant::now() < deadline {
            let remaining_budget = deadline.saturating_duration_since(Instant::now());
            tokio::time::sleep(poll_step.min(remaining_budget)).await;
            let mut still_unconfirmed = HashSet::new();
            for group in &idle_groups {
                for hub in &group.hubs {
                    if !unconfirmed_hub_pids.contains(&hub.pid) {
                        continue;
                    }
                    let adopted = get_hub_user_status(&client, hub)
                        .await
                        .ok()
                        .and_then(|d| extract_email_from_user_status(&d))
                        .is_some_and(|em| em.eq_ignore_ascii_case(&target_lower));
                    if !adopted {
                        still_unconfirmed.insert(hub.pid);
                    }
                }
            }
            unconfirmed_hub_pids = still_unconfirmed;
        }

        for mut group in idle_groups {
            if group
                .hubs
                .iter()
                .any(|h| unconfirmed_hub_pids.contains(&h.pid))
            {
                // Unresponsive idle hub -> promote only this window group to Case 1 hot-reconnect
                // and wait for every recycled hub in this group during staggered guarding.
                group.expected_hub_count = group.hubs.len().max(1);
                active_groups.push(group);
            } else {
                if group.host_kind == HubHostKind::DesktopApp {
                    in_place_desktop_hubs += group.hubs.len();
                }
                in_place_switched_hubs += group.hubs.len();
            }
        }
    }

    // If every pending window was idle and adopted via Case 2 -> 0 hub restarts, 0 reconnects!
    if active_groups.is_empty() {
        let desktop_outcome = (in_place_desktop_hubs > 0).then(|| ClientSwitchOutcome {
            target: "classic".to_string(),
            mode: "hot_switch_in_place".to_string(),
            detail: format!(
                "Switched {} idle Antigravity Desktop hub(s) in-place via GetAuthStatus on {} (0 restarts).",
                in_place_desktop_hubs, target_email
            ),
        });
        return Ok(HubAdoptionReport {
            outcome: ClientSwitchOutcome {
                target: "hub".to_string(),
                mode: "hot_switch_in_place".to_string(),
                detail: format!(
                    "Switched {} idle agy hub(s) in-place via GetAuthStatus on {} (0 restarts).",
                    in_place_switched_hubs, target_email
                ),
            },
            initiator_reconnect_required: false,
            ide_hubs_handled: ide_hub_count > 0,
            desktop_outcome,
        });
    }

    // Collect live running cascades from untouched `already_on_target` sibling hubs so staggered
    // handoff demotes and guards them against hijack by any newly respawned hub in `active_groups`.
    let external_sibling_cascades = if already_on_target.is_empty() {
        Vec::new()
    } else {
        collect_running_cascades_with_client(&client, &already_on_target)
            .await
            .0
    };

    // Step 4: Case 1 — Direct Subprocess Hot-Reconnect + Cascade Auto-Resume ONLY for `active_groups`!
    active_groups.sort_by_key(|g| {
        (
            !g.is_initiator,
            g.host_kind == HubHostKind::DesktopApp,
            g.host_root_pid,
            g.window_host_pid,
        )
    });
    let initiator_reconnect_required = active_groups.iter().any(|g| g.is_initiator);
    let recycled_desktop_hub_count: usize = active_groups
        .iter()
        .filter(|g| g.host_kind == HubHostKind::DesktopApp)
        .map(|g| g.hubs.len())
        .sum();
    let preserved_desktop_cascades: usize = active_groups
        .iter()
        .filter(|g| g.host_kind == HubHostKind::DesktopApp)
        .map(|g| g.running_cascade_ids.len())
        .sum();
    let recycled_hubs: Vec<(HubHostKind, DiscoveredHub)> = active_groups
        .iter()
        .flat_map(|g| g.hubs.iter().cloned().map(move |h| (g.host_kind, h)))
        .collect();
    let recycled_hub_count = recycled_hubs.len();
    let total_cascade_count = total_active_cascades.len();
    let has_live_sibling_hub =
        active_groups.len() > 1 || in_place_switched_hubs > 0 || !already_on_target.is_empty();
    let ops_recycle = ops.clone();

    tokio::task::spawn_blocking(move || {
        let single_initiator_no_siblings =
            active_groups.len() == 1 && !has_live_sibling_hub && active_groups[0].is_initiator;
        let has_guarded_cascades =
            !total_active_cascades.is_empty() || !external_sibling_cascades.is_empty();

        if single_initiator_no_siblings || !has_guarded_cascades {
            // Fast path: either zero running cascades across all hubs OR strictly 1 open
            // initiator IDE window with zero sibling live hubs anywhere on the machine.
            for (kind, hub) in &recycled_hubs {
                if *kind == HubHostKind::DesktopApp {
                    ops_recycle.terminate_desktop_hub_pid(hub.pid);
                } else {
                    ops_recycle.terminate_hub_pid(hub.pid);
                }
            }
            let _ = ops_recycle.write_credentials();
            if !total_active_cascades.is_empty() {
                let _ = ops_recycle.preserve_fast_cascades(&total_active_cascades);
            }
            let mut peer_root_pids = Vec::new();
            let mut peer_tree_pids = Vec::new();
            for group in active_groups
                .iter()
                .filter(|g| g.host_kind == HubHostKind::IdeWindow && g.is_peer)
            {
                peer_root_pids.push(group.signal_root_pid);
                peer_tree_pids.extend_from_slice(&group.tree_pids);
            }
            if !peer_root_pids.is_empty() {
                let _ = ops_recycle.notify_peers(peer_root_pids, peer_tree_pids);
            }
        } else {
            // Guarded Per-Window Staggered Handoff: runs whenever `>= 2` windows/apps are active,
            // OR a peer window / Antigravity Desktop (`AG App`) is active, OR a sibling `Case 2`
            // idle / `already_on_target` / filtered-out hub is alive!
            for group in &active_groups {
                let baseline_hub_files = ops_recycle.snapshot_hub_files();
                let mut demoted: Vec<String> = Vec::new();
                let mut seen_demoted: HashSet<&str> = HashSet::new();
                for cid in total_active_cascades
                    .iter()
                    .chain(external_sibling_cascades.iter())
                {
                    if !group.running_cascade_ids.contains(cid) && seen_demoted.insert(cid.as_str())
                    {
                        demoted.push(cid.clone());
                    }
                }

                // Antigravity Desktop (`AG App` v2.42+) respawns its child LS at 0ms on exit code 42.
                // Pre-stage this group's staggered checkpoint BEFORE terminating the Desktop LS so
                // a sub-millisecond Gen-2 `Store.Init()` can never observe stale `IDLE` for AG App's
                // threads or `RUNNING` for a sibling IDE's threads while `write_credentials()` runs.
                if group.host_kind == HubHostKind::DesktopApp
                    && (!group.running_cascade_ids.is_empty() || !demoted.is_empty())
                {
                    let _ = ops_recycle
                        .apply_staggered_checkpoint(&group.running_cascade_ids, &demoted);
                }

                for hub in &group.hubs {
                    if group.host_kind == HubHostKind::DesktopApp {
                        ops_recycle.terminate_desktop_hub_pid(hub.pid);
                    } else {
                        ops_recycle.terminate_hub_pid(hub.pid);
                    }
                }
                let _ = ops_recycle.write_credentials();
                let _ =
                    ops_recycle.apply_staggered_checkpoint(&group.running_cascade_ids, &demoted);

                if group.host_kind == HubHostKind::IdeWindow
                    && (!group.tree_pids.is_empty() || group.is_peer)
                {
                    let _ = ops_recycle
                        .notify_peers(vec![group.signal_root_pid], group.tree_pids.clone());
                }

                if !group.running_cascade_ids.is_empty() || !demoted.is_empty() {
                    ops_recycle.guard_staggered_cascades(
                        &group.running_cascade_ids,
                        &demoted,
                        &baseline_hub_files,
                        group.expected_hub_count.max(1),
                        Duration::from_millis(STAGGERED_HOST_HUB_BOOT_WAIT_MS),
                    );
                }
            }
        }
    })
    .await
    .map_err(|e| format!("Hub recycle worker join error: {}", e))?;

    let desktop_outcome = if recycled_desktop_hub_count > 0 {
        let restart_signal = if cfg!(windows) { "exit 42" } else { "SIGTERM" };
        Some(ClientSwitchOutcome {
            target: "classic".to_string(),
            mode: "hub_reconnected".to_string(),
            detail: format!(
                "Hot-restarted {} Antigravity Desktop language_server(s) ({}, preserved {} active thread(s)) on {} without closing AG App.",
                recycled_desktop_hub_count, restart_signal, preserved_desktop_cascades, target_email
            ),
        })
    } else if in_place_desktop_hubs > 0 {
        Some(ClientSwitchOutcome {
            target: "classic".to_string(),
            mode: "hot_switch_in_place".to_string(),
            detail: format!(
                "Switched {} idle Antigravity Desktop hub(s) in-place via GetAuthStatus on {} (0 restarts).",
                in_place_desktop_hubs, target_email
            ),
        })
    } else {
        None
    };

    let detail = if in_place_switched_hubs > 0 {
        format!(
            "Recycled {} active agy hub(s) (preserved {} cascade(s)) and switched {} idle hub(s) in-place on {}.",
            recycled_hub_count, total_cascade_count, in_place_switched_hubs, target_email
        )
    } else {
        format!(
            "Recycled {} agy hub(s) for in-place reconnect on {} (preserved {} active cascade(s)).",
            recycled_hub_count, target_email, total_cascade_count
        )
    };

    Ok(HubAdoptionReport {
        outcome: ClientSwitchOutcome {
            target: "hub".to_string(),
            mode: "hub_reconnected".to_string(),
            detail,
        },
        initiator_reconnect_required,
        ide_hubs_handled: ide_hub_count > 0,
        desktop_outcome,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Mutex,
    };
    use tempfile::TempDir;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    struct MockHubCounters {
        auth_calls: AtomicUsize,
        restart_calls: AtomicUsize,
    }

    async fn spawn_mock_hub(
        initial_email: &'static str,
        running_cascade_id: Option<&'static str>,
    ) -> (u16, Arc<MockHubCounters>) {
        spawn_mock_hub_with_adopt(initial_email, None, running_cascade_id).await
    }

    async fn spawn_mock_hub_with_adopt(
        initial_email: &'static str,
        adopt_on_get_auth_email: Option<&'static str>,
        running_cascade_id: Option<&'static str>,
    ) -> (u16, Arc<MockHubCounters>) {
        spawn_mock_hub_with_fault(
            initial_email,
            adopt_on_get_auth_email,
            running_cascade_id,
            false,
        )
        .await
    }

    async fn spawn_mock_hub_with_fault(
        initial_email: &'static str,
        adopt_on_get_auth_email: Option<&'static str>,
        running_cascade_id: Option<&'static str>,
        fail_cascade_probe_500: bool,
    ) -> (u16, Arc<MockHubCounters>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let counters = Arc::new(MockHubCounters {
            auth_calls: AtomicUsize::new(0),
            restart_calls: AtomicUsize::new(0),
        });
        let current_email = Arc::new(Mutex::new(initial_email));

        let counters_bg = counters.clone();
        tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let counters_conn = counters_bg.clone();
                let email_state = current_email.clone();
                tokio::spawn(async move {
                    let mut buf = [0u8; 4096];
                    let n = sock.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let first_line = req.lines().next().unwrap_or("");
                    let (status_line, body) = if first_line.contains("/GetAuthStatus") {
                        counters_conn.auth_calls.fetch_add(1, Ordering::SeqCst);
                        if let Some(adopted) = adopt_on_get_auth_email {
                            *email_state.lock().unwrap() = adopted;
                        }
                        (
                            "200 OK",
                            r#"{"authResult":{"hasValidAuth":true}}"#.to_string(),
                        )
                    } else if first_line.contains("/GetUserStatus") {
                        let em = *email_state.lock().unwrap();
                        (
                            "200 OK",
                            format!(r#"{{"userStatus":{{"email":"{}"}}}}"#, em),
                        )
                    } else if first_line.contains("/GetAllCascadeTrajectories") {
                        if fail_cascade_probe_500 {
                            (
                                "500 Internal Server Error",
                                r#"{"error":"busy hub probe error"}"#.to_string(),
                            )
                        } else if let Some(cid) = running_cascade_id {
                            (
                                "200 OK",
                                format!(
                                    r#"{{"trajectorySummaries":{{"{}":{{"status":"CASCADE_RUN_STATUS_RUNNING","summary":"Long coding agent"}}}}}}"#,
                                    cid
                                ),
                            )
                        } else {
                            (
                                "200 OK",
                                r#"{"trajectorySummaries":{"cid-idle":{"status":"CASCADE_RUN_STATUS_IDLE","summary":"Finished chat"}}}"#.to_string(),
                            )
                        }
                    } else if first_line.contains("/Restart") {
                        counters_conn.restart_calls.fetch_add(1, Ordering::SeqCst);
                        ("200 OK", "{}".to_string())
                    } else {
                        ("200 OK", "{}".to_string())
                    };

                    let resp = format!(
                        "HTTP/1.1 {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        status_line,
                        body.len(),
                        body
                    );
                    let _ = sock.write_all(resp.as_bytes()).await;
                });
            }
        });

        (port, counters)
    }

    #[derive(Default)]
    struct RecordingReconnectOps {
        entries: Vec<ProcessEntrySnapshot>,
        vault_root: Option<PathBuf>,
        credential_writes: AtomicUsize,
        terminated_pids: Mutex<Vec<u32>>,
        terminated_desktop_pids: Mutex<Vec<u32>>,
        fast_preserved: Mutex<Vec<Vec<String>>>,
        staggered_checkpoints: Mutex<Vec<(Vec<String>, Vec<String>)>>,
        staggered_guards: Mutex<Vec<(Vec<String>, Vec<String>)>>,
        staggered_guard_expected_counts: Mutex<Vec<usize>>,
        peer_notifications: Mutex<Vec<(Vec<u32>, Vec<u32>)>>,
    }

    impl HubReconnectOps for RecordingReconnectOps {
        fn capture_process_entries(&self) -> Vec<ProcessEntrySnapshot> {
            self.entries.clone()
        }

        fn write_credentials(&self) -> Result<(), String> {
            self.credential_writes.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }

        fn terminate_hub_pid(&self, pid: u32) {
            self.terminated_pids.lock().unwrap().push(pid);
        }

        fn terminate_desktop_hub_pid(&self, pid: u32) {
            self.terminated_desktop_pids.lock().unwrap().push(pid);
        }

        fn preserve_fast_cascades(&self, cascade_ids: &[String]) -> Result<usize, String> {
            self.fast_preserved
                .lock()
                .unwrap()
                .push(cascade_ids.to_vec());
            Ok(cascade_ids.len())
        }

        fn apply_staggered_checkpoint(
            &self,
            active_ids: &[String],
            demoted_ids: &[String],
        ) -> Result<usize, String> {
            self.staggered_checkpoints
                .lock()
                .unwrap()
                .push((active_ids.to_vec(), demoted_ids.to_vec()));
            Ok(active_ids.len())
        }

        fn snapshot_hub_files(&self) -> HashSet<String> {
            HashSet::new()
        }

        fn guard_staggered_cascades(
            &self,
            active_ids: &[String],
            demoted_ids: &[String],
            _baseline_files: &HashSet<String>,
            expected_hub_count: usize,
            _max_wait: Duration,
        ) {
            self.staggered_guards
                .lock()
                .unwrap()
                .push((active_ids.to_vec(), demoted_ids.to_vec()));
            self.staggered_guard_expected_counts
                .lock()
                .unwrap()
                .push(expected_hub_count);
        }

        fn notify_peers(
            &self,
            peer_root_pids: Vec<u32>,
            peer_tree_pids: Vec<u32>,
        ) -> Result<(), String> {
            self.peer_notifications
                .lock()
                .unwrap()
                .push((peer_root_pids.clone(), peer_tree_pids.clone()));
            if let Some(ref root) = self.vault_root {
                let vault = Vault::open_at(root.clone())?;
                write_peer_reconnect_signal(&vault, peer_root_pids, peer_tree_pids)?;
            }
            Ok(())
        }
    }

    #[tokio::test]
    async fn same_email_refresh_calls_get_auth_status_with_zero_process_kills() {
        let (port, counters) = spawn_mock_hub("same@gmail.com", Some("cid-running")).await;
        let hub = DiscoveredHub {
            pid: 1001,
            ppid: Some(100),
            http_port: port,
            https_port: 0,
            csrf_token: "csrf-test".into(),
            ls_version: Some("2.43.0".into()),
            workspace_dir: None,
        };
        let ops = Arc::new(RecordingReconnectOps::default());

        let report = hot_reconnect_hub_list(&[hub], "SAME@gmail.com", Some(100), ops.clone())
            .await
            .unwrap();

        assert_eq!(report.outcome.mode, "hot_switch_in_place");
        assert_eq!(ops.credential_writes.load(Ordering::SeqCst), 1);
        assert_eq!(counters.auth_calls.load(Ordering::SeqCst), 1);
        assert_eq!(counters.restart_calls.load(Ordering::SeqCst), 0);
        assert!(ops.terminated_pids.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn account_changing_hot_reconnect_never_calls_get_auth_status_or_restart_and_preserves_cascades(
    ) {
        let cid = "e19dfda0-68da-4498-8e9e-4b38646440cf";
        let (port, counters) = spawn_mock_hub("old@gmail.com", Some(cid)).await;
        let hub = DiscoveredHub {
            pid: 3003,
            ppid: Some(1050),
            http_port: port,
            https_port: 0,
            csrf_token: "csrf-test".into(),
            ls_version: Some("2.43.0".into()),
            workspace_dir: None,
        };
        let entries = vec![
            ProcessEntrySnapshot {
                pid: 1000,
                ppid: Some(4),
                name: "Code.exe".into(),
                exe_path: PathBuf::from(r"C:\Program Files\Microsoft VS Code\Code.exe"),
                args: vec![],
            },
            ProcessEntrySnapshot {
                pid: 1050,
                ppid: Some(1000),
                name: "Code.exe".into(),
                exe_path: PathBuf::from(r"C:\Program Files\Microsoft VS Code\Code.exe"),
                args: vec!["--type=utility".into()],
            },
            ProcessEntrySnapshot {
                pid: 3003,
                ppid: Some(1050),
                name: "agy.exe".into(),
                exe_path: PathBuf::from(r"C:\Users\dev\.vscode\extensions\google\bin\agy.exe"),
                args: vec!["--hub".into()],
            },
        ];
        let ops = Arc::new(RecordingReconnectOps {
            entries,
            ..Default::default()
        });

        let report = hot_reconnect_hub_list(&[hub], "new@gmail.com", Some(1050), ops.clone())
            .await
            .unwrap();

        assert_eq!(report.outcome.mode, "hub_reconnected");
        assert_eq!(counters.auth_calls.load(Ordering::SeqCst), 0);
        assert_eq!(counters.restart_calls.load(Ordering::SeqCst), 0);
        assert_eq!(ops.credential_writes.load(Ordering::SeqCst), 2);
        assert_eq!(*ops.terminated_pids.lock().unwrap(), vec![3003]);
        assert_eq!(
            *ops.fast_preserved.lock().unwrap(),
            vec![vec![cid.to_string()]]
        );
        assert!(ops.peer_notifications.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn staggered_multi_ide_hot_reconnect_orders_initiator_first_and_peer_reconnect_signal_has_zero_secrets(
    ) {
        let peer_cid = "11111111-2222-3333-4444-555555555555";
        let init_cid = "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee";
        let (peer_port, peer_counters) = spawn_mock_hub("old@gmail.com", Some(peer_cid)).await;
        let (init_port, init_counters) = spawn_mock_hub("old@gmail.com", Some(init_cid)).await;

        let peer_hub = DiscoveredHub {
            pid: 1099,
            ppid: Some(1050),
            http_port: peer_port,
            https_port: 0,
            csrf_token: "csrf-peer".into(),
            ls_version: Some("2.43.0".into()),
            workspace_dir: None,
        };
        let init_hub = DiscoveredHub {
            pid: 2099,
            ppid: Some(2050),
            http_port: init_port,
            https_port: 0,
            csrf_token: "csrf-init".into(),
            ls_version: Some("2.43.0".into()),
            workspace_dir: None,
        };

        // Peer IDE has lower root_pid (1000) than Initiator IDE (2000), proving `--host-pid 2050`
        // forces Initiator to index 0!
        let entries = vec![
            ProcessEntrySnapshot {
                pid: 1000,
                ppid: Some(4),
                name: "Code.exe".into(),
                exe_path: PathBuf::from(r"C:\Program Files\Microsoft VS Code\Code.exe"),
                args: vec![],
            },
            ProcessEntrySnapshot {
                pid: 1050,
                ppid: Some(1000),
                name: "Code.exe".into(),
                exe_path: PathBuf::from(r"C:\Program Files\Microsoft VS Code\Code.exe"),
                args: vec!["--type=utility".into()],
            },
            ProcessEntrySnapshot {
                pid: 1099,
                ppid: Some(1050),
                name: "agy.exe".into(),
                exe_path: PathBuf::from(r"C:\Users\dev\.vscode\extensions\google\bin\agy.exe"),
                args: vec!["--hub".into()],
            },
            ProcessEntrySnapshot {
                pid: 2000,
                ppid: Some(4),
                name: "Antigravity IDE.exe".into(),
                exe_path: PathBuf::from(
                    r"C:\Users\dev\AppData\Local\Programs\Antigravity IDE\Antigravity IDE.exe",
                ),
                args: vec![],
            },
            ProcessEntrySnapshot {
                pid: 2050,
                ppid: Some(2000),
                name: "Antigravity IDE.exe".into(),
                exe_path: PathBuf::from(
                    r"C:\Users\dev\AppData\Local\Programs\Antigravity IDE\Antigravity IDE.exe",
                ),
                args: vec!["--type=utility".into()],
            },
            ProcessEntrySnapshot {
                pid: 2099,
                ppid: Some(2050),
                name: "agy.exe".into(),
                exe_path: PathBuf::from(
                    r"C:\Users\dev\AppData\Local\Programs\Antigravity IDE\agy.exe",
                ),
                args: vec!["--hub".into()],
            },
        ];

        let tmp = TempDir::new().unwrap();
        let ops = Arc::new(RecordingReconnectOps {
            entries,
            vault_root: Some(tmp.path().to_path_buf()),
            ..Default::default()
        });

        let report = hot_reconnect_hub_list(
            &[peer_hub, init_hub],
            "new@gmail.com",
            Some(2050),
            ops.clone(),
        )
        .await
        .unwrap();

        assert_eq!(report.outcome.mode, "hub_reconnected");
        assert_eq!(peer_counters.auth_calls.load(Ordering::SeqCst), 0);
        assert_eq!(peer_counters.restart_calls.load(Ordering::SeqCst), 0);
        assert_eq!(init_counters.auth_calls.load(Ordering::SeqCst), 0);
        assert_eq!(init_counters.restart_calls.load(Ordering::SeqCst), 0);

        // Initiator hub (2099) MUST be recycled first, followed by Peer hub (1099)!
        assert_eq!(*ops.terminated_pids.lock().unwrap(), vec![2099, 1099]);
        assert_eq!(
            *ops.staggered_checkpoints.lock().unwrap(),
            vec![
                (vec![init_cid.to_string()], vec![peer_cid.to_string()]),
                (vec![peer_cid.to_string()], vec![init_cid.to_string()]),
            ]
        );
        // Guard MUST run on BOTH host 0 (Initiator) AND host 1 (final Peer) so host 0's newly
        // booted streaming hub never overwrites host 1's RUNNING checkpoint back to IDLE mid-boot!
        assert_eq!(
            *ops.staggered_guards.lock().unwrap(),
            vec![
                (vec![init_cid.to_string()], vec![peer_cid.to_string()]),
                (vec![peer_cid.to_string()], vec![init_cid.to_string()]),
            ]
        );
        // Both Initiator (2000) and Peer (1000) receive immediate 0ms-backoff reconnect signals
        // in staggered order, leaving the final `.reconnect-peers.json` targeting Peer (1000).
        assert_eq!(
            *ops.peer_notifications.lock().unwrap(),
            vec![
                (vec![2000], vec![2000, 2050, 2099]),
                (vec![1000], vec![1000, 1050, 1099]),
            ]
        );

        // Verify `.reconnect-peers.json` roundtrips cleanly and contains ZERO secrets
        let peers_path = tmp.path().join(RECONNECT_PEERS_FILE);
        assert!(peers_path.exists());
        let raw_json = fs::read_to_string(&peers_path).unwrap();
        assert!(!raw_json.contains("refresh_token"));
        assert!(!raw_json.contains("access_token"));
        assert!(!raw_json.contains("ya29."));
        assert!(!raw_json.contains("1//"));
        assert!(!raw_json.contains("agsv3:"));
        assert!(!raw_json.contains("csrf"));
        assert!(!raw_json.contains('@'));

        let parsed_val: Value = serde_json::from_str(&raw_json).unwrap();
        let obj = parsed_val.as_object().unwrap();
        assert_eq!(obj.len(), 4);
        assert!(obj.contains_key("nonce"));
        assert!(obj.contains_key("created_at_unix"));
        assert!(obj.contains_key("peer_root_pids"));
        assert!(obj.contains_key("peer_tree_pids"));

        let decoded: PeerReconnectSignal = serde_json::from_str(&raw_json).unwrap();
        assert!(!decoded.nonce.is_empty());
        assert_eq!(decoded.peer_root_pids, vec![1000]);
        assert_eq!(decoded.peer_tree_pids, vec![1000, 1050, 1099]);
    }

    #[tokio::test]
    async fn collects_running_cascade_ids_from_host_hubs_deduplicated() {
        let (port_active, _) = spawn_mock_hub("old@gmail.com", Some("cid-1")).await;
        let (port_idle, _) = spawn_mock_hub("old@gmail.com", None).await;
        let hubs = vec![
            DiscoveredHub {
                pid: 4001,
                ppid: Some(100),
                http_port: port_active,
                https_port: 0,
                csrf_token: "csrf-test".into(),
                ls_version: Some("2.43.0".into()),
                workspace_dir: None,
            },
            DiscoveredHub {
                pid: 4002,
                ppid: Some(100),
                http_port: port_idle,
                https_port: 0,
                csrf_token: "csrf-test".into(),
                ls_version: Some("2.43.0".into()),
                workspace_dir: None,
            },
        ];

        let ids = collect_running_cascade_ids_from_hubs(&hubs).await;
        assert_eq!(ids, vec!["cid-1".to_string()]);
    }

    #[tokio::test]
    async fn case2_idle_window_switches_in_place_via_get_auth_status_with_zero_kills_and_no_reconnect(
    ) {
        let (port, counters) =
            spawn_mock_hub_with_adopt("old@gmail.com", Some("new@gmail.com"), None).await;
        let hub = DiscoveredHub {
            pid: 5001,
            ppid: Some(1050),
            http_port: port,
            https_port: 0,
            csrf_token: "csrf-idle".into(),
            ls_version: Some("2.43.0".into()),
            workspace_dir: None,
        };
        let entries = vec![
            ProcessEntrySnapshot {
                pid: 1000,
                ppid: Some(4),
                name: "Code.exe".into(),
                exe_path: PathBuf::from(r"C:\Program Files\Microsoft VS Code\Code.exe"),
                args: vec![],
            },
            ProcessEntrySnapshot {
                pid: 1050,
                ppid: Some(1000),
                name: "Code.exe".into(),
                exe_path: PathBuf::from(r"C:\Program Files\Microsoft VS Code\Code.exe"),
                args: vec!["--type=utility".into()],
            },
            ProcessEntrySnapshot {
                pid: 5001,
                ppid: Some(1050),
                name: "agy.exe".into(),
                exe_path: PathBuf::from(r"C:\Users\dev\.vscode\extensions\google\bin\agy.exe"),
                args: vec!["--hub".into()],
            },
        ];
        let ops = Arc::new(RecordingReconnectOps {
            entries,
            ..Default::default()
        });

        let report = hot_reconnect_hub_list(&[hub], "new@gmail.com", Some(1050), ops.clone())
            .await
            .unwrap();

        assert!(!report.initiator_reconnect_required);
        assert_eq!(report.outcome.mode, "hot_switch_in_place");
        assert_eq!(ops.credential_writes.load(Ordering::SeqCst), 1);
        assert_eq!(counters.auth_calls.load(Ordering::SeqCst), 1);
        assert!(ops.terminated_pids.lock().unwrap().is_empty());
        assert!(ops.peer_notifications.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn mixed_active_and_idle_ides_restarts_only_active_ide_while_idle_ide_switches_in_place()
    {
        let active_cid = "22222222-3333-4444-5555-666666666666";

        // Direction A: Initiator AG IDE (2050/2099) has active thread (Case 1), Peer VS Code (1050/1099) is idle (Case 2)
        let (vsc_idle_port, vsc_idle_counters) =
            spawn_mock_hub_with_adopt("old@gmail.com", Some("new@gmail.com"), None).await;
        let (ag_active_port, ag_active_counters) =
            spawn_mock_hub_with_adopt("old@gmail.com", Some("new@gmail.com"), Some(active_cid))
                .await;

        let entries = vec![
            ProcessEntrySnapshot {
                pid: 1000,
                ppid: Some(4),
                name: "Code.exe".into(),
                exe_path: PathBuf::from(r"C:\Program Files\Microsoft VS Code\Code.exe"),
                args: vec![],
            },
            ProcessEntrySnapshot {
                pid: 1050,
                ppid: Some(1000),
                name: "Code.exe".into(),
                exe_path: PathBuf::from(r"C:\Program Files\Microsoft VS Code\Code.exe"),
                args: vec!["--type=utility".into()],
            },
            ProcessEntrySnapshot {
                pid: 1099,
                ppid: Some(1050),
                name: "agy.exe".into(),
                exe_path: PathBuf::from(r"C:\Users\dev\.vscode\extensions\google\bin\agy.exe"),
                args: vec!["--hub".into()],
            },
            ProcessEntrySnapshot {
                pid: 2000,
                ppid: Some(4),
                name: "Antigravity IDE.exe".into(),
                exe_path: PathBuf::from(
                    r"C:\Users\dev\AppData\Local\Programs\Antigravity IDE\Antigravity IDE.exe",
                ),
                args: vec![],
            },
            ProcessEntrySnapshot {
                pid: 2050,
                ppid: Some(2000),
                name: "Antigravity IDE.exe".into(),
                exe_path: PathBuf::from(
                    r"C:\Users\dev\AppData\Local\Programs\Antigravity IDE\Antigravity IDE.exe",
                ),
                args: vec!["--type=utility".into()],
            },
            ProcessEntrySnapshot {
                pid: 2099,
                ppid: Some(2050),
                name: "agy.exe".into(),
                exe_path: PathBuf::from(
                    r"C:\Users\dev\AppData\Local\Programs\Antigravity IDE\agy.exe",
                ),
                args: vec!["--hub".into()],
            },
        ];

        let vsc_hub = DiscoveredHub {
            pid: 1099,
            ppid: Some(1050),
            http_port: vsc_idle_port,
            https_port: 0,
            csrf_token: "csrf-vsc".into(),
            ls_version: Some("2.43.0".into()),
            workspace_dir: None,
        };
        let ag_hub = DiscoveredHub {
            pid: 2099,
            ppid: Some(2050),
            http_port: ag_active_port,
            https_port: 0,
            csrf_token: "csrf-ag".into(),
            ls_version: Some("2.43.0".into()),
            workspace_dir: None,
        };

        let ops_a = Arc::new(RecordingReconnectOps {
            entries: entries.clone(),
            ..Default::default()
        });
        let rep_a = hot_reconnect_hub_list(
            &[vsc_hub, ag_hub],
            "new@gmail.com",
            Some(2050),
            ops_a.clone(),
        )
        .await
        .unwrap();

        assert!(rep_a.initiator_reconnect_required);
        assert_eq!(rep_a.outcome.mode, "hub_reconnected");
        // ONLY AG IDE's hub (2099) is recycled; idle VS Code hub (1099) switches via GetAuthStatus with 0 kills!
        // Because VS Code's live hub (1099) remains running, AG IDE's cascade is guarded and AG IDE (2000)
        // receives an immediate 0ms reconnect signal while idle VS Code (1000) is NEVER signalled!
        assert_eq!(*ops_a.terminated_pids.lock().unwrap(), vec![2099]);
        assert_eq!(ag_active_counters.auth_calls.load(Ordering::SeqCst), 0);
        assert_eq!(vsc_idle_counters.auth_calls.load(Ordering::SeqCst), 1);
        assert_eq!(
            *ops_a.peer_notifications.lock().unwrap(),
            vec![(vec![2000], vec![2000, 2050, 2099])]
        );
        assert_eq!(
            *ops_a.staggered_guards.lock().unwrap(),
            vec![(vec![active_cid.to_string()], Vec::<String>::new())]
        );

        // Direction B: Initiator AG IDE (2050/2099) is IDLE (Case 2), Peer VS Code (1050/1099) has active thread (Case 1)
        let (vsc_active_port, vsc_active_counters) =
            spawn_mock_hub_with_adopt("old@gmail.com", Some("new@gmail.com"), Some(active_cid))
                .await;
        let (ag_idle_port, ag_idle_counters) =
            spawn_mock_hub_with_adopt("old@gmail.com", Some("new@gmail.com"), None).await;

        let vsc_hub_b = DiscoveredHub {
            pid: 1099,
            ppid: Some(1050),
            http_port: vsc_active_port,
            https_port: 0,
            csrf_token: "csrf-vsc".into(),
            ls_version: Some("2.43.0".into()),
            workspace_dir: None,
        };
        let ag_hub_b = DiscoveredHub {
            pid: 2099,
            ppid: Some(2050),
            http_port: ag_idle_port,
            https_port: 0,
            csrf_token: "csrf-ag".into(),
            ls_version: Some("2.43.0".into()),
            workspace_dir: None,
        };

        let ops_b = Arc::new(RecordingReconnectOps {
            entries,
            ..Default::default()
        });
        let rep_b = hot_reconnect_hub_list(
            &[vsc_hub_b, ag_hub_b],
            "new@gmail.com",
            Some(2050),
            ops_b.clone(),
        )
        .await
        .unwrap();

        // Initiator AG IDE ran Case 2 -> MUST NOT reconnect AG in AG IDE!
        assert!(!rep_b.initiator_reconnect_required);
        assert_eq!(*ops_b.terminated_pids.lock().unwrap(), vec![1099]);
        assert_eq!(ag_idle_counters.auth_calls.load(Ordering::SeqCst), 1);
        assert_eq!(vsc_active_counters.auth_calls.load(Ordering::SeqCst), 0);
        assert_eq!(
            *ops_b.peer_notifications.lock().unwrap(),
            vec![(vec![1000], vec![1000, 1050, 1099])]
        );
    }

    #[tokio::test]
    async fn multi_window_vscode_three_projects_isolates_two_active_windows_case1_and_one_idle_window_case2(
    ) {
        let cid_win1 = "aaaa1111-2222-3333-4444-555555555555";
        let cid_win2 = "bbbb1111-2222-3333-4444-555555555555";

        let (port_w1, counters_w1) =
            spawn_mock_hub_with_adopt("old@gmail.com", Some("new@gmail.com"), Some(cid_win1)).await;
        let (port_w2, counters_w2) =
            spawn_mock_hub_with_adopt("old@gmail.com", Some("new@gmail.com"), Some(cid_win2)).await;
        let (port_w3, counters_w3) =
            spawn_mock_hub_with_adopt("old@gmail.com", Some("new@gmail.com"), None).await;

        // 3 VS Code windows sharing ONE Electron root `Code.exe` (pid 1000):
        // - Window 1 (extHost 1050, hub 1099): Initiator, active thread `cid_win1` -> Case 1
        // - Window 2 (extHost 1150, hub 1199): Peer window, active thread `cid_win2` -> Case 1
        // - Window 3 (extHost 1250, hub 1299): Peer window, IDLE -> Case 2
        let entries = vec![
            ProcessEntrySnapshot {
                pid: 1000,
                ppid: Some(4),
                name: "Code.exe".into(),
                exe_path: PathBuf::from(r"C:\Program Files\Microsoft VS Code\Code.exe"),
                args: vec![],
            },
            ProcessEntrySnapshot {
                pid: 1050,
                ppid: Some(1000),
                name: "Code.exe".into(),
                exe_path: PathBuf::from(r"C:\Program Files\Microsoft VS Code\Code.exe"),
                args: vec!["--type=utility".into()],
            },
            ProcessEntrySnapshot {
                pid: 1099,
                ppid: Some(1050),
                name: "agy.exe".into(),
                exe_path: PathBuf::from(r"C:\Users\dev\.vscode\extensions\google\bin\agy.exe"),
                args: vec!["--hub".into(), "--add-dir=F:\\proj-1".into()],
            },
            ProcessEntrySnapshot {
                pid: 1150,
                ppid: Some(1000),
                name: "Code.exe".into(),
                exe_path: PathBuf::from(r"C:\Program Files\Microsoft VS Code\Code.exe"),
                args: vec!["--type=utility".into()],
            },
            ProcessEntrySnapshot {
                pid: 1199,
                ppid: Some(1150),
                name: "agy.exe".into(),
                exe_path: PathBuf::from(r"C:\Users\dev\.vscode\extensions\google\bin\agy.exe"),
                args: vec!["--hub".into(), "--add-dir=F:\\proj-2".into()],
            },
            ProcessEntrySnapshot {
                pid: 1250,
                ppid: Some(1000),
                name: "Code.exe".into(),
                exe_path: PathBuf::from(r"C:\Program Files\Microsoft VS Code\Code.exe"),
                args: vec!["--type=utility".into()],
            },
            ProcessEntrySnapshot {
                pid: 1299,
                ppid: Some(1250),
                name: "agy.exe".into(),
                exe_path: PathBuf::from(r"C:\Users\dev\.vscode\extensions\google\bin\agy.exe"),
                args: vec!["--hub".into(), "--add-dir=F:\\proj-3".into()],
            },
        ];

        let hubs = vec![
            DiscoveredHub {
                pid: 1099,
                ppid: Some(1050),
                http_port: port_w1,
                https_port: 0,
                csrf_token: "csrf-1".into(),
                ls_version: Some("2.43.0".into()),
                workspace_dir: Some(r"F:\proj-1".into()),
            },
            DiscoveredHub {
                pid: 1199,
                ppid: Some(1150),
                http_port: port_w2,
                https_port: 0,
                csrf_token: "csrf-2".into(),
                ls_version: Some("2.43.0".into()),
                workspace_dir: Some(r"F:\proj-2".into()),
            },
            DiscoveredHub {
                pid: 1299,
                ppid: Some(1250),
                http_port: port_w3,
                https_port: 0,
                csrf_token: "csrf-3".into(),
                ls_version: Some("2.43.0".into()),
                workspace_dir: Some(r"F:\proj-3".into()),
            },
        ];

        let tmp = TempDir::new().unwrap();
        let ops = Arc::new(RecordingReconnectOps {
            entries,
            vault_root: Some(tmp.path().to_path_buf()),
            ..Default::default()
        });

        let report = hot_reconnect_hub_list(&hubs, "new@gmail.com", Some(1050), ops.clone())
            .await
            .unwrap();

        assert!(report.initiator_reconnect_required);
        assert_eq!(report.outcome.mode, "hub_reconnected");

        // Window 1 (1099) & Window 2 (1199) run staggered Case 1; Window 3 (1299) runs Case 2 in-place!
        assert_eq!(*ops.terminated_pids.lock().unwrap(), vec![1099, 1199]);
        assert_eq!(counters_w1.auth_calls.load(Ordering::SeqCst), 0);
        assert_eq!(counters_w2.auth_calls.load(Ordering::SeqCst), 0);
        assert_eq!(counters_w3.auth_calls.load(Ordering::SeqCst), 1);

        assert_eq!(
            *ops.staggered_checkpoints.lock().unwrap(),
            vec![
                (vec![cid_win1.to_string()], vec![cid_win2.to_string()]),
                (vec![cid_win2.to_string()], vec![cid_win1.to_string()]),
            ]
        );
        assert_eq!(
            *ops.staggered_guards.lock().unwrap(),
            vec![
                (vec![cid_win1.to_string()], vec![cid_win2.to_string()]),
                (vec![cid_win2.to_string()], vec![cid_win1.to_string()]),
            ]
        );
        assert_eq!(
            *ops.peer_notifications.lock().unwrap(),
            vec![
                (vec![1050], vec![1050, 1099]),
                (vec![1150], vec![1150, 1199]),
            ]
        );

        // Final `.reconnect-peers.json` MUST target ONLY Window 2 (1150/1199) and NEVER touch idle Window 3 (1250)!
        let raw_json = fs::read_to_string(tmp.path().join(RECONNECT_PEERS_FILE)).unwrap();
        let decoded: PeerReconnectSignal = serde_json::from_str(&raw_json).unwrap();
        assert_eq!(decoded.peer_root_pids, vec![1150]);
        assert_eq!(decoded.peer_tree_pids, vec![1150, 1199]);
    }

    #[tokio::test]
    async fn desktop_ag_app_case1_uses_exit42_terminator_staggers_cascades_with_ide_and_emits_zero_desktop_peer_signals(
    ) {
        let cid_vsc = "1111aaaa-2222-3333-4444-555555555555";
        let cid_app = "9999bbbb-2222-3333-4444-555555555555";

        let (port_vsc, counters_vsc) =
            spawn_mock_hub_with_adopt("old@gmail.com", Some("new@gmail.com"), Some(cid_vsc)).await;
        let (port_ag_ide, counters_ag_ide) =
            spawn_mock_hub_with_adopt("old@gmail.com", Some("new@gmail.com"), None).await;
        let (port_app, counters_app) =
            spawn_mock_hub_with_adopt("old@gmail.com", Some("new@gmail.com"), Some(cid_app)).await;

        let entries = vec![
            // Initiator VS Code (active Case 1)
            ProcessEntrySnapshot {
                pid: 1000,
                ppid: Some(4),
                name: "Code.exe".into(),
                exe_path: PathBuf::from(r"C:\Program Files\Microsoft VS Code\Code.exe"),
                args: vec![],
            },
            ProcessEntrySnapshot {
                pid: 1050,
                ppid: Some(1000),
                name: "Code.exe".into(),
                exe_path: PathBuf::from(r"C:\Program Files\Microsoft VS Code\Code.exe"),
                args: vec!["--type=utility".into()],
            },
            ProcessEntrySnapshot {
                pid: 1099,
                ppid: Some(1050),
                name: "agy.exe".into(),
                exe_path: PathBuf::from(r"C:\Users\dev\.gemini\bin\agy.exe"),
                args: vec!["--hub".into()],
            },
            // Peer Antigravity IDE (idle Case 2)
            ProcessEntrySnapshot {
                pid: 2000,
                ppid: Some(4),
                name: "Antigravity IDE.exe".into(),
                exe_path: PathBuf::from(
                    r"C:\Users\dev\AppData\Local\Programs\Antigravity IDE\Antigravity IDE.exe",
                ),
                args: vec![],
            },
            ProcessEntrySnapshot {
                pid: 2050,
                ppid: Some(2000),
                name: "Antigravity IDE.exe".into(),
                exe_path: PathBuf::from(
                    r"C:\Users\dev\AppData\Local\Programs\Antigravity IDE\Antigravity IDE.exe",
                ),
                args: vec!["--type=utility".into()],
            },
            ProcessEntrySnapshot {
                pid: 2099,
                ppid: Some(2050),
                name: "agy.exe".into(),
                exe_path: PathBuf::from(
                    r"C:\Users\dev\AppData\Local\Programs\Antigravity IDE\agy.exe",
                ),
                args: vec!["--hub".into()],
            },
            // Standalone Antigravity Desktop (`AG App`, active Case 1)
            ProcessEntrySnapshot {
                pid: 4000,
                ppid: Some(4),
                name: "Antigravity.exe".into(),
                exe_path: PathBuf::from(
                    r"C:\Users\dev\AppData\Local\Programs\antigravity\Antigravity.exe",
                ),
                args: vec![],
            },
            ProcessEntrySnapshot {
                pid: 4099,
                ppid: Some(4000),
                name: "language_server.exe".into(),
                exe_path: PathBuf::from(
                    r"C:\Users\dev\AppData\Local\Programs\antigravity\resources\bin\language_server.exe",
                ),
                args: vec![
                    "--standalone".into(),
                    "--subclient_type".into(),
                    "hub".into(),
                ],
            },
        ];

        let hubs = vec![
            DiscoveredHub {
                pid: 1099,
                ppid: Some(1050),
                http_port: port_vsc,
                https_port: 0,
                csrf_token: "csrf-vsc".into(),
                ls_version: Some("2.43.0".into()),
                workspace_dir: None,
            },
            DiscoveredHub {
                pid: 2099,
                ppid: Some(2050),
                http_port: port_ag_ide,
                https_port: 0,
                csrf_token: "csrf-ag-ide".into(),
                ls_version: Some("2.43.0".into()),
                workspace_dir: None,
            },
            DiscoveredHub {
                pid: 4099,
                ppid: Some(4000),
                http_port: port_app,
                https_port: 0,
                csrf_token: "csrf-app".into(),
                ls_version: Some("2.43.0".into()),
                workspace_dir: None,
            },
        ];

        let ops = Arc::new(RecordingReconnectOps {
            entries,
            ..Default::default()
        });
        let report = hot_reconnect_hub_list(&hubs, "new@gmail.com", Some(1050), ops.clone())
            .await
            .unwrap();

        assert!(report.initiator_reconnect_required);
        assert!(report.ide_hubs_handled);
        assert_eq!(report.outcome.mode, "hub_reconnected");
        let desk_out = report
            .desktop_outcome
            .expect("AG App desktop_outcome must be reported to prevent double-kill");
        assert_eq!(desk_out.target, "classic");
        assert_eq!(desk_out.mode, "hub_reconnected");

        // VS Code hub (1099) terminated via standard hub terminator; AG App LS (4099) terminated via exit-42 desktop terminator!
        assert_eq!(*ops.terminated_pids.lock().unwrap(), vec![1099]);
        assert_eq!(*ops.terminated_desktop_pids.lock().unwrap(), vec![4099]);
        assert_eq!(counters_vsc.auth_calls.load(Ordering::SeqCst), 0);
        assert_eq!(counters_ag_ide.auth_calls.load(Ordering::SeqCst), 1);
        assert_eq!(counters_app.auth_calls.load(Ordering::SeqCst), 0);

        // Staggered checkpoints isolate VS Code's `cid_vsc` first, then pre-stage + re-assert AG App's `cid_app`
        // (pre-staging BEFORE exit-42 termination closes the 0ms immediate respawn race)!
        assert_eq!(
            *ops.staggered_checkpoints.lock().unwrap(),
            vec![
                (vec![cid_vsc.to_string()], vec![cid_app.to_string()]),
                (vec![cid_app.to_string()], vec![cid_vsc.to_string()]),
                (vec![cid_app.to_string()], vec![cid_vsc.to_string()]),
            ]
        );
        // Peer notifications MUST ONLY target VS Code (1000..1099), NEVER AG App (4000/4099) or idle AG IDE (2000)!
        assert_eq!(
            *ops.peer_notifications.lock().unwrap(),
            vec![(vec![1000], vec![1000, 1050, 1099])]
        );
    }

    #[tokio::test]
    async fn desktop_ag_app_case2_idle_switches_alongside_ide_hubs() {
        let (port_vsc, counters_vsc) =
            spawn_mock_hub_with_adopt("old@gmail.com", Some("new@gmail.com"), None).await;
        let (port_app_idle, counters_app_idle) =
            spawn_mock_hub_with_adopt("old@gmail.com", Some("new@gmail.com"), None).await;

        let entries = vec![
            ProcessEntrySnapshot {
                pid: 1000,
                ppid: Some(4),
                name: "Code.exe".into(),
                exe_path: PathBuf::from(r"C:\Program Files\Microsoft VS Code\Code.exe"),
                args: vec![],
            },
            ProcessEntrySnapshot {
                pid: 1099,
                ppid: Some(1000),
                name: "agy.exe".into(),
                exe_path: PathBuf::from(r"C:\Users\dev\.gemini\bin\agy.exe"),
                args: vec!["--hub".into()],
            },
            ProcessEntrySnapshot {
                pid: 4000,
                ppid: Some(4),
                name: "Antigravity.exe".into(),
                exe_path: PathBuf::from(
                    r"C:\Users\dev\AppData\Local\Programs\antigravity\Antigravity.exe",
                ),
                args: vec![],
            },
            ProcessEntrySnapshot {
                pid: 4099,
                ppid: Some(4000),
                name: "language_server.exe".into(),
                exe_path: PathBuf::from(
                    r"C:\Users\dev\AppData\Local\Programs\antigravity\resources\bin\language_server.exe",
                ),
                args: vec![
                    "--standalone".into(),
                    "--subclient_type".into(),
                    "hub".into(),
                ],
            },
        ];

        let hubs = vec![
            DiscoveredHub {
                pid: 1099,
                ppid: Some(1000),
                http_port: port_vsc,
                https_port: 0,
                csrf_token: "csrf-vsc".into(),
                ls_version: Some("2.43.0".into()),
                workspace_dir: None,
            },
            DiscoveredHub {
                pid: 4099,
                ppid: Some(4000),
                http_port: port_app_idle,
                https_port: 0,
                csrf_token: "csrf-app".into(),
                ls_version: Some("2.43.0".into()),
                workspace_dir: None,
            },
        ];

        // Both VS Code (1099) and idle AG App (4099) switch in-place via Case 2 GetAuthStatus (0 kills)
        let ops_all = Arc::new(RecordingReconnectOps {
            entries,
            ..Default::default()
        });
        let rep_all = hot_reconnect_hub_list_with_timeout(
            &hubs,
            "new@gmail.com",
            Some(1000),
            Duration::from_millis(200),
            ops_all.clone(),
        )
        .await
        .unwrap();
        assert!(!rep_all.initiator_reconnect_required);
        assert!(rep_all.ide_hubs_handled);
        assert_eq!(rep_all.desktop_outcome.unwrap().mode, "hot_switch_in_place");
        assert_eq!(counters_app_idle.auth_calls.load(Ordering::SeqCst), 1);
        assert_eq!(counters_vsc.auth_calls.load(Ordering::SeqCst), 1);
        assert!(ops_all.terminated_desktop_pids.lock().unwrap().is_empty());
        assert!(ops_all.terminated_pids.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn promoted_idle_window_runs_staggered_guard_with_demoted_sibling_cascades_and_expected_hub_count(
    ) {
        let cid_active = "aaaa5555-2222-3333-4444-555555555555";
        let (port_active, _) =
            spawn_mock_hub_with_adopt("old@gmail.com", Some("new@gmail.com"), Some(cid_active))
                .await;
        // Two unresponsive idle hubs in Window 2 (never adopt `new@gmail.com` on GetAuthStatus)
        let (port_idle_1, _) = spawn_mock_hub_with_adopt("old@gmail.com", None, None).await;
        let (port_idle_2, _) = spawn_mock_hub_with_adopt("old@gmail.com", None, None).await;

        let entries = vec![
            ProcessEntrySnapshot {
                pid: 1000,
                ppid: Some(4),
                name: "Code.exe".into(),
                exe_path: PathBuf::from(r"C:\Program Files\Microsoft VS Code\Code.exe"),
                args: vec![],
            },
            ProcessEntrySnapshot {
                pid: 1050,
                ppid: Some(1000),
                name: "Code.exe".into(),
                exe_path: PathBuf::from(r"C:\Program Files\Microsoft VS Code\Code.exe"),
                args: vec!["--type=utility".into()],
            },
            ProcessEntrySnapshot {
                pid: 1099,
                ppid: Some(1050),
                name: "agy.exe".into(),
                exe_path: PathBuf::from(r"C:\Users\dev\.gemini\bin\agy.exe"),
                args: vec!["--hub".into()],
            },
            ProcessEntrySnapshot {
                pid: 1150,
                ppid: Some(1000),
                name: "Code.exe".into(),
                exe_path: PathBuf::from(r"C:\Program Files\Microsoft VS Code\Code.exe"),
                args: vec!["--type=utility".into()],
            },
            ProcessEntrySnapshot {
                pid: 1198,
                ppid: Some(1150),
                name: "agy.exe".into(),
                exe_path: PathBuf::from(r"C:\Users\dev\.gemini\bin\agy.exe"),
                args: vec!["--hub".into()],
            },
            ProcessEntrySnapshot {
                pid: 1199,
                ppid: Some(1150),
                name: "agy.exe".into(),
                exe_path: PathBuf::from(r"C:\Users\dev\.gemini\bin\agy.exe"),
                args: vec!["--hub".into()],
            },
        ];

        let hubs = vec![
            DiscoveredHub {
                pid: 1099,
                ppid: Some(1050),
                http_port: port_active,
                https_port: 0,
                csrf_token: "csrf-act".into(),
                ls_version: Some("2.43.0".into()),
                workspace_dir: None,
            },
            DiscoveredHub {
                pid: 1198,
                ppid: Some(1150),
                http_port: port_idle_1,
                https_port: 0,
                csrf_token: "csrf-idle-1".into(),
                ls_version: Some("2.43.0".into()),
                workspace_dir: None,
            },
            DiscoveredHub {
                pid: 1199,
                ppid: Some(1150),
                http_port: port_idle_2,
                https_port: 0,
                csrf_token: "csrf-idle-2".into(),
                ls_version: Some("2.43.0".into()),
                workspace_dir: None,
            },
        ];

        let ops = Arc::new(RecordingReconnectOps {
            entries,
            ..Default::default()
        });
        let report = hot_reconnect_hub_list_with_timeout(
            &hubs,
            "new@gmail.com",
            Some(1050),
            Duration::from_millis(80),
            ops.clone(),
        )
        .await
        .unwrap();

        assert_eq!(report.outcome.mode, "hub_reconnected");
        // Promoted idle Window 2 MUST also run `guard_staggered_cascades` holding `cid_active` demoted
        // and waiting for BOTH recycled hubs (`expected_hub_count = 2`).
        assert_eq!(
            *ops.staggered_guards.lock().unwrap(),
            vec![
                (vec![cid_active.to_string()], Vec::<String>::new()),
                (Vec::<String>::new(), vec![cid_active.to_string()]),
            ]
        );
        assert_eq!(
            *ops.staggered_guard_expected_counts.lock().unwrap(),
            vec![1, 2]
        );
    }

    #[tokio::test]
    async fn external_sibling_cascades_from_already_on_target_hubs_are_demoted_and_force_staggered_guard(
    ) {
        let cid_vsc = "1111aaaa-2222-3333-4444-555555555555";
        let cid_already = "2222bbbb-2222-3333-4444-555555555555";
        let cid_desktop = "3333cccc-2222-3333-4444-555555555555";

        let entries = vec![
            ProcessEntrySnapshot {
                pid: 1000,
                ppid: Some(4),
                name: "Code.exe".into(),
                exe_path: PathBuf::from(r"C:\Program Files\Microsoft VS Code\Code.exe"),
                args: vec![],
            },
            ProcessEntrySnapshot {
                pid: 1050,
                ppid: Some(1000),
                name: "Code.exe".into(),
                exe_path: PathBuf::from(r"C:\Program Files\Microsoft VS Code\Code.exe"),
                args: vec!["--type=utility".into()],
            },
            ProcessEntrySnapshot {
                pid: 1099,
                ppid: Some(1050),
                name: "agy.exe".into(),
                exe_path: PathBuf::from(r"C:\Users\dev\.gemini\bin\agy.exe"),
                args: vec!["--hub".into()],
            },
            ProcessEntrySnapshot {
                pid: 1150,
                ppid: Some(1000),
                name: "Code.exe".into(),
                exe_path: PathBuf::from(r"C:\Program Files\Microsoft VS Code\Code.exe"),
                args: vec!["--type=utility".into()],
            },
            ProcessEntrySnapshot {
                pid: 1199,
                ppid: Some(1150),
                name: "agy.exe".into(),
                exe_path: PathBuf::from(r"C:\Users\dev\.gemini\bin\agy.exe"),
                args: vec!["--hub".into()],
            },
            ProcessEntrySnapshot {
                pid: 4000,
                ppid: Some(4),
                name: "Antigravity.exe".into(),
                exe_path: PathBuf::from(
                    r"C:\Users\dev\AppData\Local\Programs\antigravity\Antigravity.exe",
                ),
                args: vec![],
            },
            ProcessEntrySnapshot {
                pid: 4099,
                ppid: Some(4000),
                name: "language_server.exe".into(),
                exe_path: PathBuf::from(
                    r"C:\Users\dev\AppData\Local\Programs\antigravity\resources\bin\language_server.exe",
                ),
                args: vec!["--standalone".into()],
            },
        ];

        // Case A: Pending VS Code (cid_vsc) + already_on_target sibling window (cid_already) +
        // pending DesktopApp (cid_desktop). Active IDE + Desktop stagger cleanly while `cid_already` is demoted & guarded!
        let (port_vsc, _) = spawn_mock_hub("old@gmail.com", Some(cid_vsc)).await;
        let (port_already, _) = spawn_mock_hub("new@gmail.com", Some(cid_already)).await;
        let (port_desktop, _) = spawn_mock_hub("old@gmail.com", Some(cid_desktop)).await;

        let hubs_a = vec![
            DiscoveredHub {
                pid: 1099,
                ppid: Some(1050),
                http_port: port_vsc,
                https_port: 0,
                csrf_token: "csrf-vsc".into(),
                ls_version: Some("2.43.0".into()),
                workspace_dir: None,
            },
            DiscoveredHub {
                pid: 1199,
                ppid: Some(1150),
                http_port: port_already,
                https_port: 0,
                csrf_token: "csrf-already".into(),
                ls_version: Some("2.43.0".into()),
                workspace_dir: None,
            },
            DiscoveredHub {
                pid: 4099,
                ppid: Some(4000),
                http_port: port_desktop,
                https_port: 0,
                csrf_token: "csrf-desktop".into(),
                ls_version: Some("2.43.0".into()),
                workspace_dir: None,
            },
        ];
        let ops_a = Arc::new(RecordingReconnectOps {
            entries: entries.clone(),
            ..Default::default()
        });
        let rep_a = hot_reconnect_hub_list_with_timeout(
            &hubs_a,
            "new@gmail.com",
            Some(1050),
            Duration::from_millis(80),
            ops_a.clone(),
        )
        .await
        .unwrap();

        assert_eq!(rep_a.outcome.mode, "hub_reconnected");
        assert_eq!(*ops_a.terminated_pids.lock().unwrap(), vec![1099]);
        assert_eq!(*ops_a.terminated_desktop_pids.lock().unwrap(), vec![4099]);
        assert_eq!(
            *ops_a.staggered_checkpoints.lock().unwrap(),
            vec![
                (
                    vec![cid_vsc.to_string()],
                    vec![cid_desktop.to_string(), cid_already.to_string()],
                ),
                // AG App (exit-42) pre-stages staggered checkpoint before kill and re-applies after write_credentials().
                (
                    vec![cid_desktop.to_string()],
                    vec![cid_vsc.to_string(), cid_already.to_string()],
                ),
                (
                    vec![cid_desktop.to_string()],
                    vec![cid_vsc.to_string(), cid_already.to_string()],
                ),
            ]
        );
        assert_eq!(
            *ops_a.staggered_guards.lock().unwrap(),
            vec![
                (
                    vec![cid_vsc.to_string()],
                    vec![cid_desktop.to_string(), cid_already.to_string()],
                ),
                (
                    vec![cid_desktop.to_string()],
                    vec![cid_vsc.to_string(), cid_already.to_string()],
                ),
            ]
        );

        // Case B: Promoted idle VS Code (0 own running cascades) + already_on_target sibling (cid_already)
        // MUST still force the staggered branch (NOT fast path!) to guard `cid_already` demoted!
        let (port_vsc_prom, _) = spawn_mock_hub_with_adopt("old@gmail.com", None, None).await;
        let hubs_b = vec![
            DiscoveredHub {
                pid: 1099,
                ppid: Some(1050),
                http_port: port_vsc_prom,
                https_port: 0,
                csrf_token: "csrf-prom".into(),
                ls_version: Some("2.43.0".into()),
                workspace_dir: None,
            },
            DiscoveredHub {
                pid: 1199,
                ppid: Some(1150),
                http_port: port_already,
                https_port: 0,
                csrf_token: "csrf-already".into(),
                ls_version: Some("2.43.0".into()),
                workspace_dir: None,
            },
        ];
        let ops_b = Arc::new(RecordingReconnectOps {
            entries,
            ..Default::default()
        });
        let rep_b = hot_reconnect_hub_list_with_timeout(
            &hubs_b,
            "new@gmail.com",
            Some(1050),
            Duration::from_millis(80),
            ops_b.clone(),
        )
        .await
        .unwrap();

        assert_eq!(rep_b.outcome.mode, "hub_reconnected");
        assert!(ops_b.fast_preserved.lock().unwrap().is_empty());
        assert_eq!(
            *ops_b.staggered_guards.lock().unwrap(),
            vec![(Vec::<String>::new(), vec![cid_already.to_string()])]
        );
    }

    #[tokio::test]
    async fn hub_cascade_probe_http_500_fails_safe_to_case1_without_calling_get_auth_status() {
        let (port_err, counters_err) =
            spawn_mock_hub_with_fault("old@gmail.com", Some("new@gmail.com"), None, true).await;
        let hub = DiscoveredHub {
            pid: 6001,
            ppid: Some(1050),
            http_port: port_err,
            https_port: 0,
            csrf_token: "csrf-err".into(),
            ls_version: Some("2.43.0".into()),
            workspace_dir: None,
        };
        let entries = vec![
            ProcessEntrySnapshot {
                pid: 1000,
                ppid: Some(4),
                name: "Code.exe".into(),
                exe_path: PathBuf::from(r"C:\Program Files\Microsoft VS Code\Code.exe"),
                args: vec![],
            },
            ProcessEntrySnapshot {
                pid: 1050,
                ppid: Some(1000),
                name: "Code.exe".into(),
                exe_path: PathBuf::from(r"C:\Program Files\Microsoft VS Code\Code.exe"),
                args: vec!["--type=utility".into()],
            },
            ProcessEntrySnapshot {
                pid: 6001,
                ppid: Some(1050),
                name: "agy.exe".into(),
                exe_path: PathBuf::from(r"C:\Users\dev\.gemini\bin\agy.exe"),
                args: vec!["--hub".into()],
            },
        ];
        let ops = Arc::new(RecordingReconnectOps {
            entries,
            ..Default::default()
        });

        let report = hot_reconnect_hub_list(&[hub], "new@gmail.com", Some(1050), ops.clone())
            .await
            .unwrap();

        assert_eq!(report.outcome.mode, "hub_reconnected");
        assert!(report.initiator_reconnect_required);
        assert_eq!(counters_err.auth_calls.load(Ordering::SeqCst), 0);
        assert_eq!(*ops.terminated_pids.lock().unwrap(), vec![6001]);
    }

    #[test]
    fn hub_pid_verifier_rejects_interactive_agy_cli_tui_and_shared_server_on_pid_reuse() {
        // Legitimate hubs pass
        assert!(is_verified_hub_process(
            "agy.exe",
            &["C:\\bin\\agy.exe".into(), "--hub".into()],
            false
        ));
        assert!(is_verified_hub_process(
            "agy",
            &[
                "/usr/bin/agy".into(),
                "--standalone".into(),
                "--subclient_type".into(),
                "hub".into()
            ],
            false
        ));
        assert!(is_verified_hub_process(
            "language_server_windows_x64.exe",
            &["language_server_windows_x64.exe".into()],
            false
        ));
        // OS-restricted empty cmd falls back gracefully
        assert!(is_verified_hub_process("agy.exe", &[], false));
        // Fake sandbox hub accepted ONLY when sandboxed
        assert!(is_verified_hub_process(
            "node.exe",
            &[
                "node.exe".into(),
                "fake-hub.js".into(),
                "--ag-fake-hub".into()
            ],
            true
        ));
        assert!(!is_verified_hub_process(
            "node.exe",
            &[
                "node.exe".into(),
                "fake-hub.js".into(),
                "--ag-fake-hub".into()
            ],
            false
        ));

        // Interactive TUI shells, CLI shared servers, and unrelated binaries MUST be rejected
        assert!(!is_verified_hub_process(
            "agy.exe",
            &["C:\\bin\\agy.exe".into()],
            false
        ));
        assert!(!is_verified_hub_process(
            "agy.exe",
            &["C:\\bin\\agy.exe".into(), "--no-server".into()],
            false
        ));
        assert!(!is_verified_hub_process(
            "agy",
            &["/usr/bin/agy".into(), "server".into(), "run".into()],
            false
        ));
        assert!(!is_verified_hub_process(
            "pwsh.exe",
            &["pwsh.exe".into(), "--hub".into()],
            false
        ));
    }

    #[test]
    fn grouping_excludes_generic_nodeservice_seeds_already_on_target_and_resolves_root_and_standalone_initiators(
    ) {
        // 1. Single VS Code window with PtyHost / FileWatcher / SharedProcess generic NodeService
        //    utilities MUST NOT trigger `shared_electron_root = true`!
        let single_win_entries = vec![
            ProcessEntrySnapshot {
                pid: 1000,
                ppid: Some(4),
                name: "Code.exe".into(),
                exe_path: PathBuf::from(r"C:\Program Files\Microsoft VS Code\Code.exe"),
                args: vec![],
            },
            ProcessEntrySnapshot {
                pid: 1050,
                ppid: Some(1000),
                name: "Code.exe".into(),
                exe_path: PathBuf::from(r"C:\Program Files\Microsoft VS Code\Code.exe"),
                args: vec![
                    "--type=utility".into(),
                    "--utility-sub-type=node.mojom.NodeService".into(),
                ],
            },
            ProcessEntrySnapshot {
                pid: 1060,
                ppid: Some(1000),
                name: "Code.exe".into(),
                exe_path: PathBuf::from(r"C:\Program Files\Microsoft VS Code\Code.exe"),
                args: vec![
                    "--type=utility".into(),
                    "--utility-sub-type=node.mojom.NodeService".into(),
                    "ptyHost".into(),
                ],
            },
            ProcessEntrySnapshot {
                pid: 1070,
                ppid: Some(1000),
                name: "Code.exe".into(),
                exe_path: PathBuf::from(r"C:\Program Files\Microsoft VS Code\Code.exe"),
                args: vec![
                    "--type=utility".into(),
                    "--utility-sub-type=node.mojom.NodeService".into(),
                    "fileWatcher".into(),
                ],
            },
            ProcessEntrySnapshot {
                pid: 1099,
                ppid: Some(1050),
                name: "agy.exe".into(),
                exe_path: PathBuf::from(r"C:\Users\dev\.gemini\bin\agy.exe"),
                args: vec!["--hub".into()],
            },
        ];
        let hub_w1 = DiscoveredHub {
            pid: 1099,
            ppid: Some(1050),
            http_port: 50001,
            https_port: 0,
            csrf_token: "csrf-1".into(),
            ls_version: None,
            workspace_dir: None,
        };
        let groups_single = group_pending_hubs_by_host_from_entries(
            &single_win_entries,
            std::slice::from_ref(&hub_w1),
            Some(1000),
        );
        assert_eq!(groups_single.len(), 1);
        assert!(groups_single[0].is_initiator);
        assert_eq!(groups_single[0].signal_root_pid, 1000);

        // 2. Sibling `already_on_target` IdeWindow hub sharing `Code.exe` (1000) MUST seed
        //    `all_windows_by_electron_root` so pending Window 2 scopes `signal_root_pid` to `1150`!
        let mut two_win_entries = single_win_entries.clone();
        two_win_entries.push(ProcessEntrySnapshot {
            pid: 1150,
            ppid: Some(1000),
            name: "Code.exe".into(),
            exe_path: PathBuf::from(r"C:\Program Files\Microsoft VS Code\Code.exe"),
            args: vec!["--type=utility".into()],
        });
        two_win_entries.push(ProcessEntrySnapshot {
            pid: 1199,
            ppid: Some(1150),
            name: "agy.exe".into(),
            exe_path: PathBuf::from(r"C:\Users\dev\.gemini\bin\agy.exe"),
            args: vec!["--hub".into()],
        });
        let hub_w2 = DiscoveredHub {
            pid: 1199,
            ppid: Some(1150),
            http_port: 50002,
            https_port: 0,
            csrf_token: "csrf-2".into(),
            ls_version: None,
            workspace_dir: None,
        };
        let groups_seeded = group_pending_hubs_by_host_with_siblings_from_entries(
            &two_win_entries,
            std::slice::from_ref(&hub_w2),
            std::slice::from_ref(&hub_w1),
            None,
        );
        assert_eq!(groups_seeded.len(), 1);
        assert_eq!(groups_seeded[0].signal_root_pid, 1150);
        assert_eq!(groups_seeded[0].tree_pids, vec![1150, 1199]);

        // 3. Hub spawned directly under Electron root (`win_host_pid == elec_root_pid == 1000`)
        //    while `initiator_host_pid` is child Extension Host `1050` -> MUST mark `is_initiator = true`!
        let root_hub_entries = vec![
            ProcessEntrySnapshot {
                pid: 1000,
                ppid: Some(4),
                name: "Code.exe".into(),
                exe_path: PathBuf::from(r"C:\Program Files\Microsoft VS Code\Code.exe"),
                args: vec![],
            },
            ProcessEntrySnapshot {
                pid: 1050,
                ppid: Some(1000),
                name: "Code.exe".into(),
                exe_path: PathBuf::from(r"C:\Program Files\Microsoft VS Code\Code.exe"),
                args: vec!["--type=utility".into()],
            },
            ProcessEntrySnapshot {
                pid: 1099,
                ppid: Some(1000),
                name: "agy.exe".into(),
                exe_path: PathBuf::from(r"C:\Users\dev\.gemini\bin\agy.exe"),
                args: vec!["--hub".into()],
            },
        ];
        let hub_root_child = DiscoveredHub {
            pid: 1099,
            ppid: Some(1000),
            http_port: 50003,
            https_port: 0,
            csrf_token: "csrf-3".into(),
            ls_version: None,
            workspace_dir: None,
        };
        let groups_root_child = group_pending_hubs_by_host_from_entries(
            &root_hub_entries,
            &[hub_root_child],
            Some(1050),
        );
        assert_eq!(groups_root_child.len(), 1);
        assert!(groups_root_child[0].is_initiator);

        // 4. `HubHostKind::Standalone` (unrecognized editor fork) marks `is_initiator = true` iff
        //    `initiator_host_pid` is an ancestor of a hub in the group!
        let standalone_entries = vec![
            ProcessEntrySnapshot {
                pid: 7000,
                ppid: Some(4),
                name: "CustomFork.exe".into(),
                exe_path: PathBuf::from(r"C:\Tools\CustomFork\CustomFork.exe"),
                args: vec![],
            },
            ProcessEntrySnapshot {
                pid: 7050,
                ppid: Some(7000),
                name: "node.exe".into(),
                exe_path: PathBuf::from(r"C:\Tools\CustomFork\node.exe"),
                args: vec![],
            },
            ProcessEntrySnapshot {
                pid: 7099,
                ppid: Some(7050),
                name: "agy.exe".into(),
                exe_path: PathBuf::from(r"C:\Users\dev\.gemini\bin\agy.exe"),
                args: vec!["--hub".into()],
            },
        ];
        let standalone_hub = DiscoveredHub {
            pid: 7099,
            ppid: Some(7050),
            http_port: 50004,
            https_port: 0,
            csrf_token: "csrf-4".into(),
            ls_version: None,
            workspace_dir: None,
        };
        let groups_standalone_match = group_pending_hubs_by_host_from_entries(
            &standalone_entries,
            std::slice::from_ref(&standalone_hub),
            Some(7000),
        );
        assert_eq!(groups_standalone_match.len(), 1);
        assert_eq!(
            groups_standalone_match[0].host_kind,
            HubHostKind::Standalone
        );
        assert!(groups_standalone_match[0].is_initiator);
        assert!(!groups_standalone_match[0].is_peer);

        let groups_standalone_other = group_pending_hubs_by_host_from_entries(
            &standalone_entries,
            &[standalone_hub],
            Some(8888),
        );
        assert!(!groups_standalone_other[0].is_initiator);
    }

    #[test]
    fn hub_debug_impls_redact_csrf_token() {
        let secret = "super-secret-hub-csrf-token-777";
        let hub = DiscoveredHub {
            pid: 31337,
            ppid: Some(100),
            http_port: 55000,
            https_port: 0,
            csrf_token: secret.into(),
            ls_version: Some("2.43.0".into()),
            workspace_dir: Some(r"C:\repo".into()),
        };
        let dbg_hub = format!("{:?}", hub);
        assert!(!dbg_hub.contains(secret));
        assert!(dbg_hub.contains("[REDACTED]"));

        let doc: HubDiscoveryFile = serde_json::from_str(&format!(
            r#"{{"pid":31337,"httpPort":55000,"csrfToken":"{}"}}"#,
            secret
        ))
        .unwrap();
        let dbg_doc = format!("{:?}", doc);
        assert!(!dbg_doc.contains(secret));
        assert!(dbg_doc.contains("[REDACTED]"));
    }

    #[test]
    fn workspace_hint_matching_trims_trailing_slashes_and_enforces_path_boundary() {
        let hint = normalize_workspace_path(r"C:\Users\dev\proj\").unwrap();
        assert_eq!(hint, "c:/users/dev/proj");
        assert!(workspace_paths_match(&hint, r"C:\Users\dev\proj"));
        assert!(workspace_paths_match(&hint, r"C:\Users\dev\proj///"));
        assert!(workspace_paths_match(&hint, r"C:\Users\dev\proj\sub\pkg"));
        assert!(!workspace_paths_match(&hint, r"C:\Users\dev\proj-2"));
        assert!(!workspace_paths_match(&hint, r"C:\Users\dev\proj2"));

        let sub_hint = normalize_workspace_path("/home/dev/app/packages/ui/").unwrap();
        assert!(workspace_paths_match(&sub_hint, "/home/dev/app"));
        assert!(!workspace_paths_match(&sub_hint, "/home/dev/app-old"));

        let root_win = normalize_workspace_path(r"C:\").unwrap();
        assert_eq!(root_win, "c:/");
        assert!(workspace_paths_match(&root_win, r"C:\proj"));
        assert!(!workspace_paths_match(&root_win, r"D:\proj"));

        let root_unix = normalize_workspace_path("/").unwrap();
        assert_eq!(root_unix, "/");
        assert!(workspace_paths_match(&root_unix, "/workspace"));
    }

    #[test]
    fn duplicate_hub_discovery_files_for_same_pid_tie_break_by_newest_mtime() {
        let tmp = TempDir::new().unwrap();
        let f_low = tmp.path().join("hub_10001.json");
        let f_high = tmp.path().join("hub_59999.json");

        fs::write(
            &f_low,
            r#"{"pid":7777,"httpPort":10001,"csrfToken":"csrf-low"}"#,
        )
        .unwrap();
        fs::write(
            &f_high,
            r#"{"pid":7777,"httpPort":59999,"csrfToken":"csrf-high"}"#,
        )
        .unwrap();

        let now = SystemTime::now();
        let older = now.checked_sub(Duration::from_secs(60)).unwrap();

        // Make `hub_10001.json` newer than `hub_59999.json` -> port 10001 MUST win despite smaller filename!
        fs::OpenOptions::new()
            .write(true)
            .open(&f_high)
            .unwrap()
            .set_modified(older)
            .unwrap();
        fs::OpenOptions::new()
            .write(true)
            .open(&f_low)
            .unwrap()
            .set_modified(now)
            .unwrap();

        let hubs_a = discover_live_hubs_in_dir_with_resolver(tmp.path(), |pid| {
            (pid == 7777).then_some((Some(100), None))
        });
        assert_eq!(hubs_a.len(), 1);
        assert_eq!(hubs_a[0].http_port, 10001);
        assert_eq!(hubs_a[0].csrf_token, "csrf-low");

        // Flip mtimes: make `hub_59999.json` newer -> port 59999 MUST win!
        fs::OpenOptions::new()
            .write(true)
            .open(&f_low)
            .unwrap()
            .set_modified(older)
            .unwrap();
        fs::OpenOptions::new()
            .write(true)
            .open(&f_high)
            .unwrap()
            .set_modified(now)
            .unwrap();

        let hubs_b = discover_live_hubs_in_dir_with_resolver(tmp.path(), |pid| {
            (pid == 7777).then_some((Some(100), None))
        });
        assert_eq!(hubs_b.len(), 1);
        assert_eq!(hubs_b[0].http_port, 59999);
        assert_eq!(hubs_b[0].csrf_token, "csrf-high");
    }

    #[test]
    fn discover_live_hubs_in_dir_uses_targeted_pid_refresh_and_skips_empty_or_dead_dirs() {
        let tmp = TempDir::new().unwrap();
        assert!(discover_live_hubs_in_dir(tmp.path()).is_empty());

        // Dead / non-existent candidate PID is filtered cleanly without full-OS scan
        fs::write(
            tmp.path().join("hub_54321.json"),
            r#"{"pid":4294967294,"httpPort":54321,"csrfToken":"csrf-dead"}"#,
        )
        .unwrap();
        assert!(discover_live_hubs_in_dir(tmp.path()).is_empty());
    }

    #[tokio::test]
    async fn remote_ssh_and_antigravity_server_windows_isolate_case1_case2_and_scope_peer_signals()
    {
        let cid_win1 = "remote-1111-2222-3333-444455556661";
        let cid_win3 = "remote-1111-2222-3333-444455556663";
        let (port_1, counters_1) =
            spawn_mock_hub_with_adopt("old@gmail.com", Some("new@gmail.com"), Some(cid_win1)).await;
        let (port_2, counters_2) =
            spawn_mock_hub_with_adopt("old@gmail.com", Some("new@gmail.com"), None).await;
        let (port_3, counters_3) =
            spawn_mock_hub_with_adopt("old@gmail.com", Some("new@gmail.com"), Some(cid_win3)).await;

        let entries = vec![
            // Shared Remote-SSH multiplexer (`server-main.js` — MUST NOT become window_host_pid!)
            ProcessEntrySnapshot {
                pid: 100,
                ppid: Some(1),
                name: "node".into(),
                exe_path: PathBuf::from(
                    "/home/dev/.vscode-server/cli/servers/Stable-abc/server/node",
                ),
                args: vec![
                    "/home/dev/.vscode-server/cli/servers/Stable-abc/server/out/server-main.js"
                        .into(),
                ],
            },
            // Remote Window 1 (Initiator, Case 1 active)
            ProcessEntrySnapshot {
                pid: 201,
                ppid: Some(100),
                name: "node".into(),
                exe_path: PathBuf::from(
                    "/home/dev/.vscode-server/cli/servers/Stable-abc/server/node",
                ),
                args: vec![
                    "/home/dev/.vscode-server/cli/servers/Stable-abc/server/out/bootstrap-fork"
                        .into(),
                    "--type=extensionHost".into(),
                ],
            },
            ProcessEntrySnapshot {
                pid: 301,
                ppid: Some(201),
                name: "agy".into(),
                exe_path: PathBuf::from("/home/dev/.vscode-server/extensions/google/bin/agy"),
                args: vec!["--hub".into()],
            },
            // Remote Window 2 (Peer, Case 2 idle — shares multiplexer 100!)
            ProcessEntrySnapshot {
                pid: 202,
                ppid: Some(100),
                name: "node".into(),
                exe_path: PathBuf::from(
                    "/home/dev/.vscode-server/cli/servers/Stable-abc/server/node",
                ),
                args: vec![
                    "/home/dev/.vscode-server/cli/servers/Stable-abc/server/out/bootstrap-fork"
                        .into(),
                    "--type=extensionHost".into(),
                ],
            },
            ProcessEntrySnapshot {
                pid: 302,
                ppid: Some(202),
                name: "agy".into(),
                exe_path: PathBuf::from("/home/dev/.vscode-server/extensions/google/bin/agy"),
                args: vec!["--hub".into()],
            },
            // Remote Window 3 (`~/.antigravity-server`, Peer, Case 1 active)
            ProcessEntrySnapshot {
                pid: 203,
                ppid: Some(1),
                name: "node".into(),
                exe_path: PathBuf::from("/home/dev/.antigravity-server/bin/rev1/node"),
                args: vec![
                    "/home/dev/.antigravity-server/bin/rev1/out/bootstrap-fork".into(),
                    "--type=extensionHost".into(),
                ],
            },
            ProcessEntrySnapshot {
                pid: 303,
                ppid: Some(203),
                name: "agy".into(),
                exe_path: PathBuf::from("/home/dev/.antigravity-server/extensions/google/bin/agy"),
                args: vec!["--hub".into()],
            },
        ];

        let hubs = vec![
            DiscoveredHub {
                pid: 301,
                ppid: Some(201),
                http_port: port_1,
                https_port: 0,
                csrf_token: "csrf-r1".into(),
                ls_version: Some("1.6.9".into()),
                workspace_dir: None,
            },
            DiscoveredHub {
                pid: 302,
                ppid: Some(202),
                http_port: port_2,
                https_port: 0,
                csrf_token: "csrf-r2".into(),
                ls_version: Some("1.6.9".into()),
                workspace_dir: None,
            },
            DiscoveredHub {
                pid: 303,
                ppid: Some(203),
                http_port: port_3,
                https_port: 0,
                csrf_token: "csrf-r3".into(),
                ls_version: Some("1.6.9".into()),
                workspace_dir: None,
            },
        ];

        let ops = Arc::new(RecordingReconnectOps {
            entries,
            ..Default::default()
        });

        let report = hot_reconnect_hub_list_with_timeout(
            &hubs,
            "new@gmail.com",
            Some(201),
            Duration::from_millis(250),
            ops.clone(),
        )
        .await
        .unwrap();

        assert_eq!(report.outcome.mode, "hub_reconnected");
        assert!(report.initiator_reconnect_required);

        // Idle Remote Window 2 (302) adopted in-place via GetAuthStatus with 0 hub kills!
        assert_eq!(counters_2.auth_calls.load(Ordering::SeqCst), 1);
        assert_eq!(counters_1.auth_calls.load(Ordering::SeqCst), 0);
        assert_eq!(counters_3.auth_calls.load(Ordering::SeqCst), 0);

        let killed = ops.terminated_pids.lock().unwrap().clone();
        assert_eq!(killed, vec![301, 303]);

        // `.reconnect-peers.json` MUST scope strictly to Case 1 remote Extension Host PIDs (201, 203),
        // NEVER leaking multiplexer PID 100 or idle Window 2 PID 202!
        let notifications = ops.peer_notifications.lock().unwrap().clone();
        assert_eq!(notifications.len(), 2);
        assert_eq!(notifications[0], (vec![201], vec![201, 301]));
        assert_eq!(notifications[1], (vec![203], vec![203, 303]));
        for (roots, tree) in &notifications {
            assert!(!roots.contains(&100) && !tree.contains(&100));
            assert!(!roots.contains(&202) && !tree.contains(&202));
        }

        // Staggered checkpoints isolate cid_win1 vs cid_win3 cleanly
        let checkpoints = ops.staggered_checkpoints.lock().unwrap().clone();
        assert_eq!(
            checkpoints,
            vec![
                (vec![cid_win1.to_string()], vec![cid_win3.to_string()]),
                (vec![cid_win3.to_string()], vec![cid_win1.to_string()]),
            ]
        );
    }
}
