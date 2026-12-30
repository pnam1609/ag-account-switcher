use crate::protocol::{ClientSwitchOutcome, HubInfo, HubStatusResponse, RunningCascadeInfo};
use reqwest::Client;
use serde::Deserialize;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

const LS_SERVICE_PATH: &str = "/exa.language_server_pb.LanguageServerService";
const RPC_TIMEOUT_MS: u64 = 2_500;
const IN_PLACE_RELOAD_MAX_WAIT_MS: u64 = 6_000;
const IN_PLACE_POLL_INTERVAL_MS: u64 = 350;
const RESTART_VERIFY_MAX_WAIT_MS: u64 = 8_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SwitchStrategy {
    /// Prefer in-place `GetAuthStatus` reload; if a restart is required while any chat cascade is
    /// `CASCADE_RUN_STATUS_RUNNING`, defer instead of killing the active thread.
    Safe,
    /// Prefer in-place `GetAuthStatus` reload; if still unchanged, issue `Restart` RPC even when
    /// cascades are running (explicit user override).
    Force,
}

impl SwitchStrategy {
    pub fn parse(raw: Option<&str>) -> Self {
        match raw.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
            Some("force") | Some("instant") => Self::Force,
            _ => Self::Safe,
        }
    }
}

#[derive(Debug, Clone)]
pub struct DiscoveredHub {
    pub pid: u32,
    pub ppid: Option<u32>,
    pub http_port: u16,
    pub https_port: u16,
    pub csrf_token: String,
    pub ls_version: Option<String>,
    pub workspace_dir: Option<String>,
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

#[derive(Debug, Deserialize)]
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

fn daemon_dir() -> Option<PathBuf> {
    dirs::home_dir().map(|h| h.join(".gemini").join("antigravity").join("daemon"))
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

fn is_hub_process_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower == "agy" || lower == "agy.exe" || lower.contains("language_server")
}

/// Discover all live `agy --hub` instances by reading `~/.gemini/antigravity/daemon/hub_*.json`
/// and verifying each PID against a single `sysinfo` snapshot (zero PowerShell / zero netstat).
pub fn discover_live_hubs() -> Vec<DiscoveredHub> {
    let Some(dir) = daemon_dir() else {
        return Vec::new();
    };
    discover_live_hubs_in_dir(&dir)
}

pub fn discover_live_hubs_in_dir(dir: &Path) -> Vec<DiscoveredHub> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };

    let mut sys = System::new();
    sys.refresh_processes_specifics(
        ProcessesToUpdate::All,
        ProcessRefreshKind::new()
            .with_exe(UpdateKind::OnlyIfNotSet)
            .with_cmd(UpdateKind::OnlyIfNotSet),
    );

    let mut by_pid: HashMap<u32, DiscoveredHub> = HashMap::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let fname = entry.file_name();
        let fname_str = fname.to_string_lossy();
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
        let Some(proc_) = sys.process(Pid::from_u32(doc.pid)) else {
            continue;
        };
        let proc_name = proc_.name().to_string_lossy();
        if !is_hub_process_name(&proc_name) {
            continue;
        }

        let ppid = proc_.parent().map(|p| p.as_u32());
        let workspace_dir = extract_workspace_dir(proc_.cmd());
        by_pid.insert(
            doc.pid,
            DiscoveredHub {
                pid: doc.pid,
                ppid,
                http_port: doc.http_port,
                https_port: doc.https_port,
                csrf_token: doc.csrf_token,
                ls_version: doc.ls_version,
                workspace_dir,
            },
        );
    }

    let mut hubs: Vec<DiscoveredHub> = by_pid.into_values().collect();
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

/// Snapshot the `cascade_id`s of any chat turns currently `CASCADE_RUN_STATUS_RUNNING` on
/// descendant `agy --hub` instances belonging to `host_root_pid`, alongside the count of
/// descendant hubs on that host that owned those active turns.
/// Uses a tight `800ms` timeout and fails open to `(Vec::new(), 1)` so IDE restart latency stays instant.
pub async fn collect_running_cascades_and_hub_count_for_host_root(
    host_root_pid: u32,
) -> (Vec<String>, usize) {
    let Some(dir) = daemon_dir() else {
        return (Vec::new(), 1);
    };
    let hubs = discover_live_hubs_for_ancestor_in_dir(&dir, host_root_pid);
    collect_running_cascades_and_hub_count_from_hubs(&hubs).await
}

pub async fn collect_running_cascade_ids_for_host_root(host_root_pid: u32) -> Vec<String> {
    collect_running_cascades_and_hub_count_for_host_root(host_root_pid)
        .await
        .0
}

fn discover_live_hubs_for_ancestor_in_dir(dir: &Path, ancestor_pid: u32) -> Vec<DiscoveredHub> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };

    let mut sys = System::new();
    sys.refresh_processes_specifics(
        ProcessesToUpdate::All,
        ProcessRefreshKind::new()
            .with_exe(UpdateKind::OnlyIfNotSet)
            .with_cmd(UpdateKind::OnlyIfNotSet),
    );

    let mut hubs = Vec::new();
    for entry in entries.flatten() {
        let fname = entry.file_name();
        let fname_str = fname.to_string_lossy();
        if !fname_str.starts_with("hub_") || !fname_str.ends_with(".json") {
            continue;
        }
        let Ok(raw) = fs::read_to_string(entry.path()) else {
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
        let Some(proc_) = sys.process(Pid::from_u32(doc.pid)) else {
            continue;
        };
        if !is_hub_process_name(&proc_.name().to_string_lossy()) {
            continue;
        }
        if !crate::targets::runtime_probe::is_ancestor_pid(&sys, ancestor_pid, doc.pid) {
            continue;
        }
        hubs.push(DiscoveredHub {
            pid: doc.pid,
            ppid: proc_.parent().map(|p| p.as_u32()),
            http_port: doc.http_port,
            https_port: doc.https_port,
            csrf_token: doc.csrf_token,
            ls_version: doc.ls_version,
            workspace_dir: extract_workspace_dir(proc_.cmd()),
        });
    }
    hubs.sort_by_key(|h| h.pid);
    hubs
}

pub async fn collect_running_cascades_and_hub_count_from_hubs(
    hubs: &[DiscoveredHub],
) -> (Vec<String>, usize) {
    if hubs.is_empty() {
        return (Vec::new(), 1);
    }
    let Ok(client) = Client::builder()
        .timeout(Duration::from_millis(800))
        .danger_accept_invalid_certs(true)
        .build()
    else {
        return (Vec::new(), 1);
    };

    let mut ids = Vec::new();
    let mut seen = HashSet::new();
    let mut hubs_with_running = 0usize;
    for hub in hubs {
        if let Ok(list) = get_hub_running_cascades(&client, hub).await {
            let mut this_hub_had_valid = false;
            for item in list {
                if crate::switcher::cascade_resume::is_valid_cascade_id(&item.cascade_id) {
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
    }
    ids.sort();
    (ids, hubs_with_running.max(1))
}

pub async fn collect_running_cascade_ids_from_hubs(hubs: &[DiscoveredHub]) -> Vec<String> {
    collect_running_cascades_and_hub_count_from_hubs(hubs)
        .await
        .0
}

/// Probe all live hubs and return discovery metadata, active emails, running chat cascades,
/// and the primary hub's full `GetUserStatus` JSON for instant local AccountCard hydration.
pub async fn probe_hub_status(workspace_hint: Option<&str>) -> Result<HubStatusResponse, String> {
    let hubs = discover_live_hubs();
    let client = build_rpc_client()?;

    let mut hub_infos = Vec::with_capacity(hubs.len());
    let mut all_running_cascades = Vec::new();
    let mut seen_cascades: HashSet<String> = HashSet::new();
    let mut primary_user_status: Option<Value> = None;
    let mut preferred_matched = false;

    let hint_norm = workspace_hint
        .map(|s| s.trim().replace('\\', "/").to_ascii_lowercase())
        .filter(|s| !s.is_empty());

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
            (Some(hint), Some(ws)) => {
                let ws_norm = ws.replace('\\', "/").to_ascii_lowercase();
                ws_norm == *hint || ws_norm.starts_with(hint) || hint.starts_with(&ws_norm)
            }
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
    pub deferred: bool,
    pub active_cascades: Vec<RunningCascadeInfo>,
}

/// Fail-closed active-thread check for `SwitchStrategy::Safe`:
/// Probes every live hub that is not already on `target_email`. If ANY cascade is `RUNNING`,
/// or if `GetAllCascadeTrajectories` fails on a live hub, returns non-empty `RunningCascadeInfo`
/// so `switch_account` defers BEFORE mutating OS Keyring, `~/.gemini/*`, or calling `GetAuthStatus`.
pub async fn probe_pending_hubs_for_running_cascades(
    hubs: &[DiscoveredHub],
    target_email: &str,
) -> Result<Vec<RunningCascadeInfo>, String> {
    if hubs.is_empty() {
        return Ok(Vec::new());
    }
    let client = build_rpc_client()?;
    collect_running_cascades_fail_closed(&client, hubs, target_email).await
}

async fn collect_running_cascades_fail_closed(
    client: &Client,
    hubs: &[DiscoveredHub],
    target_email: &str,
) -> Result<Vec<RunningCascadeInfo>, String> {
    let target_lower = target_email.trim().to_ascii_lowercase();
    let mut running_cascades = Vec::new();
    let mut seen_ids: HashSet<String> = HashSet::new();

    for hub in hubs {
        let cur = get_hub_user_status(client, hub)
            .await
            .ok()
            .and_then(|d| extract_email_from_user_status(&d))
            .unwrap_or_default()
            .to_ascii_lowercase();
        if cur == target_lower && !cur.is_empty() {
            continue;
        }

        match get_hub_running_cascades(client, hub).await {
            Ok(list) => {
                for item in list {
                    if seen_ids.insert(item.cascade_id.clone()) {
                        running_cascades.push(item);
                    }
                }
            }
            Err(err) => {
                tracing::warn!(
                    pid = hub.pid,
                    error = %err,
                    "[HubSwitch] Safe-mode cascade probe failed; deferring fail-closed"
                );
                let synth_id = format!("unverified-hub-{}", hub.pid);
                if seen_ids.insert(synth_id.clone()) {
                    running_cascades.push(RunningCascadeInfo {
                        cascade_id: synth_id,
                        summary: "Active hub session (unverified state)".to_string(),
                        status: "CASCADE_RUN_STATUS_RUNNING".to_string(),
                        hub_pid: hub.pid,
                    });
                }
            }
        }
    }

    Ok(running_cascades)
}

/// 3-Tier Zero-Interrupt Hub Adoption:
/// 1. Under `SwitchStrategy::Safe`, check `GetAllCascadeTrajectories` FIRST (fail-closed) BEFORE
///    calling `GetAuthStatus` or `Restart` so active agent turns are never interrupted mid-stream.
/// 2. Try in-place `GetAuthStatus` reload on every pending hub (`<= 6s`, same PID).
/// 3. If still unchanged (all cascades idle, or explicit `SwitchStrategy::Force`), send clean
///    `Restart` RPC and verify the respawned hub picks up `target_email`.
pub async fn adopt_credentials_on_hubs(
    target_email: &str,
    strategy: SwitchStrategy,
) -> Result<HubAdoptionReport, String> {
    let hubs = discover_live_hubs();
    adopt_credentials_on_hub_list(
        &hubs,
        target_email,
        strategy,
        Duration::from_millis(IN_PLACE_RELOAD_MAX_WAIT_MS),
        Duration::from_millis(RESTART_VERIFY_MAX_WAIT_MS),
        discover_live_hubs,
    )
    .await
}

async fn adopt_credentials_on_hub_list<F>(
    initial_hubs: &[DiscoveredHub],
    target_email: &str,
    strategy: SwitchStrategy,
    in_place_wait: Duration,
    restart_wait: Duration,
    rediscover: F,
) -> Result<HubAdoptionReport, String>
where
    F: Fn() -> Vec<DiscoveredHub>,
{
    if initial_hubs.is_empty() {
        return Ok(HubAdoptionReport {
            outcome: ClientSwitchOutcome {
                target: "hub".to_string(),
                mode: "credentials_only".to_string(),
                detail: "No running agy hub detected; credentials synced silently.".to_string(),
            },
            deferred: false,
            active_cascades: Vec::new(),
        });
    }

    let client = build_rpc_client()?;
    let target_lower = target_email.trim().to_ascii_lowercase();

    // Check which hubs are already on target vs need reload
    let mut pending: Vec<DiscoveredHub> = Vec::new();
    for hub in initial_hubs {
        let cur = get_hub_user_status(&client, hub)
            .await
            .ok()
            .and_then(|d| extract_email_from_user_status(&d))
            .unwrap_or_default()
            .to_ascii_lowercase();
        if cur != target_lower {
            pending.push(hub.clone());
        }
    }

    if pending.is_empty() {
        // Still notify running hubs via GetAuthStatus so any updated token/channel in OS Keyring
        // for the currently active email is hydrated immediately into in-memory TokenSource (0 restarts).
        for hub in initial_hubs {
            let _ = call_hub_rpc(&client, hub, "GetAuthStatus").await;
        }
        return Ok(HubAdoptionReport {
            outcome: ClientSwitchOutcome {
                target: "hub".to_string(),
                mode: "hot_switch_in_place".to_string(),
                detail: format!(
                    "All {} running agy hub(s) refreshed auth state on {} (0 restarts).",
                    initial_hubs.len(),
                    target_email
                ),
            },
            deferred: false,
            active_cascades: Vec::new(),
        });
    }

    // Pre-Mutation Safe Guard: under `Safe` mode, NEVER call `GetAuthStatus` or `Restart` while
    // any chat cascade is `CASCADE_RUN_STATUS_RUNNING` (or unverified).
    if strategy == SwitchStrategy::Safe {
        let running_cascades =
            collect_running_cascades_fail_closed(&client, &pending, target_email).await?;
        if !running_cascades.is_empty() {
            return Ok(HubAdoptionReport {
                outcome: ClientSwitchOutcome {
                    target: "hub".to_string(),
                    mode: "deferred_active_thread".to_string(),
                    detail: format!(
                        "Active chat thread(s) running ({}); switch to {} deferred until idle.",
                        running_cascades.len(),
                        target_email
                    ),
                },
                deferred: true,
                active_cascades: running_cascades,
            });
        }
    }

    // Tier 1: In-Place `GetAuthStatus` reload (SAME PID -> zero hub restart when idle or Force)
    for hub in &pending {
        let _ = call_hub_rpc(&client, hub, "GetAuthStatus").await;
    }

    let deadline = Instant::now() + in_place_wait;
    let mut remaining = pending;
    while !remaining.is_empty() && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(IN_PLACE_POLL_INTERVAL_MS)).await;
        let mut still_old = Vec::new();
        for hub in &remaining {
            let cur = get_hub_user_status(&client, hub)
                .await
                .ok()
                .and_then(|d| extract_email_from_user_status(&d))
                .unwrap_or_default()
                .to_ascii_lowercase();
            if cur != target_lower {
                still_old.push(hub.clone());
            }
        }
        remaining = still_old;
    }

    if remaining.is_empty() {
        return Ok(HubAdoptionReport {
            outcome: ClientSwitchOutcome {
                target: "hub".to_string(),
                mode: "hot_switch_in_place".to_string(),
                detail: format!(
                    "Reloaded {} running agy hub(s) in-place via GetAuthStatus (same PID).",
                    initial_hubs.len()
                ),
            },
            deferred: false,
            active_cascades: Vec::new(),
        });
    }

    // Tier 3: Idle (or explicit Force override) -> graceful `Restart` RPC (keeps IDE window open)
    let restarted_pids: HashSet<u32> = remaining.iter().map(|h| h.pid).collect();
    for hub in &remaining {
        tracing::info!(pid = hub.pid, email = %target_email, "[HubSwitch] Requesting clean Restart RPC");
        let _ = call_hub_rpc(&client, hub, "Restart").await;
    }

    let restart_deadline = Instant::now() + restart_wait;
    let mut confirmed_count = 0usize;
    while Instant::now() < restart_deadline {
        tokio::time::sleep(Duration::from_millis(400)).await;
        let fresh = rediscover();
        if fresh.is_empty() {
            continue;
        }
        let mut all_ok = true;
        let mut fresh_seen = false;
        confirmed_count = 0;
        for hub in &fresh {
            if !restarted_pids.contains(&hub.pid) {
                fresh_seen = true;
            }
            let cur = get_hub_user_status(&client, hub)
                .await
                .ok()
                .and_then(|d| extract_email_from_user_status(&d))
                .unwrap_or_default()
                .to_ascii_lowercase();
            if cur == target_lower {
                confirmed_count += 1;
            } else {
                all_ok = false;
            }
        }
        if all_ok && fresh_seen && confirmed_count > 0 {
            return Ok(HubAdoptionReport {
                outcome: ClientSwitchOutcome {
                    target: "hub".to_string(),
                    mode: "hub_restarted".to_string(),
                    detail: format!(
                        "Cleanly restarted {} idle agy hub(s) via Restart RPC -> active on {}.",
                        restarted_pids.len(),
                        target_email
                    ),
                },
                deferred: false,
                active_cascades: Vec::new(),
            });
        }
    }

    Ok(HubAdoptionReport {
        outcome: ClientSwitchOutcome {
            target: "hub".to_string(),
            mode: "hub_restarted".to_string(),
            detail: format!(
                "Requested Restart RPC for {} agy hub(s); {} hub(s) confirmed on {} so far.",
                restarted_pids.len(),
                confirmed_count,
                target_email
            ),
        },
        deferred: false,
        active_cascades: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc,
    };
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    async fn spawn_mock_hub(
        initial_email: &'static str,
        target_email: &'static str,
        reload_in_place: bool,
        has_running_cascade: bool,
    ) -> (u16, Arc<AtomicUsize>, Arc<AtomicUsize>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let auth_calls = Arc::new(AtomicUsize::new(0));
        let restart_calls = Arc::new(AtomicUsize::new(0));
        let switched = Arc::new(AtomicBool::new(false));

        let auth_c = auth_calls.clone();
        let restart_c = restart_calls.clone();
        let switched_c = switched.clone();

        tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let auth_c = auth_c.clone();
                let restart_c = restart_c.clone();
                let switched_c = switched_c.clone();
                tokio::spawn(async move {
                    let mut buf = [0u8; 4096];
                    let n = sock.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let first_line = req.lines().next().unwrap_or("");
                    let body = if first_line.contains("/GetAuthStatus") {
                        auth_c.fetch_add(1, Ordering::SeqCst);
                        if reload_in_place {
                            switched_c.store(true, Ordering::SeqCst);
                        }
                        r#"{"authResult":{"hasValidAuth":true}}"#.to_string()
                    } else if first_line.contains("/GetUserStatus") {
                        let email = if switched_c.load(Ordering::SeqCst) {
                            target_email
                        } else {
                            initial_email
                        };
                        format!(r#"{{"userStatus":{{"email":"{}"}}}}"#, email)
                    } else if first_line.contains("/GetAllCascadeTrajectories") {
                        if has_running_cascade {
                            r#"{"trajectorySummaries":{"cid-1":{"status":"CASCADE_RUN_STATUS_RUNNING","summary":"Long coding agent"}}}"#.to_string()
                        } else {
                            r#"{"trajectorySummaries":{"cid-1":{"status":"CASCADE_RUN_STATUS_IDLE","summary":"Finished chat"}}}"#.to_string()
                        }
                    } else if first_line.contains("/Restart") {
                        restart_c.fetch_add(1, Ordering::SeqCst);
                        switched_c.store(true, Ordering::SeqCst);
                        "{}".to_string()
                    } else {
                        "{}".to_string()
                    };

                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = sock.write_all(resp.as_bytes()).await;
                });
            }
        });

        (port, auth_calls, restart_calls)
    }

    #[tokio::test]
    async fn tier1_in_place_reload_succeeds_with_zero_restarts() {
        let (port, auth_calls, restart_calls) =
            spawn_mock_hub("old@gmail.com", "new@gmail.com", true, false).await;
        let hub = DiscoveredHub {
            pid: 1001,
            ppid: Some(100),
            http_port: port,
            https_port: 0,
            csrf_token: "csrf-test".into(),
            ls_version: Some("2.43.0".into()),
            workspace_dir: None,
        };
        let report = adopt_credentials_on_hub_list(
            &[hub],
            "new@gmail.com",
            SwitchStrategy::Safe,
            Duration::from_millis(1200),
            Duration::from_millis(800),
            Vec::new,
        )
        .await
        .unwrap();

        assert!(!report.deferred);
        assert_eq!(report.outcome.mode, "hot_switch_in_place");
        assert_eq!(auth_calls.load(Ordering::SeqCst), 1);
        assert_eq!(restart_calls.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn tier2_safe_guard_defers_before_get_auth_status_when_chat_thread_is_running() {
        // Even if the hub supports GetAuthStatus in-place reload (`reload_in_place = true`),
        // Safe mode MUST defer BEFORE calling GetAuthStatus so mid-turn auth changes never abort streams.
        let (port, auth_calls, restart_calls) =
            spawn_mock_hub("old@gmail.com", "new@gmail.com", true, true).await;
        let hub = DiscoveredHub {
            pid: 2002,
            ppid: Some(100),
            http_port: port,
            https_port: 0,
            csrf_token: "csrf-test".into(),
            ls_version: Some("2.43.0".into()),
            workspace_dir: None,
        };
        let report = adopt_credentials_on_hub_list(
            &[hub],
            "new@gmail.com",
            SwitchStrategy::Safe,
            Duration::from_millis(500),
            Duration::from_millis(500),
            Vec::new,
        )
        .await
        .unwrap();

        assert!(report.deferred);
        assert_eq!(report.outcome.mode, "deferred_active_thread");
        assert_eq!(report.active_cascades.len(), 1);
        assert_eq!(report.active_cascades[0].summary, "Long coding agent");
        assert_eq!(auth_calls.load(Ordering::SeqCst), 0);
        assert_eq!(restart_calls.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn tier3_idle_or_force_issues_clean_restart_rpc() {
        let (port, _auth_calls, restart_calls) =
            spawn_mock_hub("old@gmail.com", "new@gmail.com", false, false).await;
        let hub = DiscoveredHub {
            pid: 3003,
            ppid: Some(100),
            http_port: port,
            https_port: 0,
            csrf_token: "csrf-test".into(),
            ls_version: Some("2.43.0".into()),
            workspace_dir: None,
        };
        let hub_respawned = DiscoveredHub {
            pid: 3004,
            ..hub.clone()
        };
        let report = adopt_credentials_on_hub_list(
            &[hub],
            "new@gmail.com",
            SwitchStrategy::Safe,
            Duration::from_millis(400),
            Duration::from_millis(1200),
            move || vec![hub_respawned.clone()],
        )
        .await
        .unwrap();

        assert!(!report.deferred);
        assert_eq!(report.outcome.mode, "hub_restarted");
        assert_eq!(restart_calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn collects_running_cascade_ids_from_host_hubs_deduplicated() {
        let (port_active, _, _) =
            spawn_mock_hub("old@gmail.com", "new@gmail.com", false, true).await;
        let (port_idle, _, _) =
            spawn_mock_hub("old@gmail.com", "new@gmail.com", false, false).await;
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
}
