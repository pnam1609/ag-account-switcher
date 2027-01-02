//! Zero-Interrupt Adaptive Switch & Active-Conversation Auto-Resume for `agy` CLI Shared Server
//! (`~/.gemini/antigravity-cli/daemon/cli-server.json` + `jetbox_summaries_proto.pb` + `conversation_summaries.db`).

use crate::domain::AccountProfile;
use crate::protocol::ClientSwitchOutcome;
use crate::switcher::{cascade_resume, hub_rpc};
use crate::targets::keyring_store::sync_shared_host_credentials;
use crate::targets::runtime_probe;
use reqwest::Client;
use serde::Deserialize;
use serde_json::Value;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use sysinfo::Pid;

const LS_SERVICE_PATH: &str = "/exa.language_server_pb.LanguageServerService";
const CLI_RPC_TIMEOUT_MS: u64 = 2_500;
const CLI_CASE2_ADOPT_WAIT_MS: u64 = 1_200;
const CLI_CASE2_POLL_INTERVAL_MS: u64 = 120;
const CLI_RESPAWN_DISCOVERY_WAIT_MS: u64 = 4_000;

#[derive(Clone, PartialEq, Eq)]
pub struct DiscoveredCliServer {
    pub pid: u32,
    pub http_port: u16,
    pub https_port: u16,
    pub csrf_token: String,
    pub version: Option<String>,
    pub exe_path: Option<PathBuf>,
    pub is_remote_control: bool,
}

impl fmt::Debug for DiscoveredCliServer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DiscoveredCliServer")
            .field("pid", &self.pid)
            .field("http_port", &self.http_port)
            .field("https_port", &self.https_port)
            .field("csrf_token", &"[REDACTED]")
            .field("version", &self.version)
            .field("exe_path", &self.exe_path)
            .field("is_remote_control", &self.is_remote_control)
            .finish()
    }
}

impl DiscoveredCliServer {
    pub fn respawn_args(&self) -> &'static [&'static str] {
        if self.is_remote_control {
            &["remote-control", "start"]
        } else {
            &["server", "start"]
        }
    }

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
}

#[derive(Deserialize)]
struct CliServerJsonDoc {
    pid: u32,
    #[serde(default)]
    port: u16,
    #[serde(rename = "httpPort", default)]
    http_port: u16,
    #[serde(rename = "httpsPort", default)]
    https_port: u16,
    #[serde(rename = "csrfToken", default)]
    csrf_token: String,
    #[serde(default)]
    version: Option<String>,
    #[serde(rename = "lsVersion", default)]
    ls_version: Option<String>,
    #[serde(rename = "exePath", default)]
    exe_path: Option<String>,
}

impl fmt::Debug for CliServerJsonDoc {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CliServerJsonDoc")
            .field("pid", &self.pid)
            .field("port", &self.port)
            .field("http_port", &self.http_port)
            .field("https_port", &self.https_port)
            .field("csrf_token", &"[REDACTED]")
            .field("version", &self.version)
            .field("ls_version", &self.ls_version)
            .field("exe_path", &self.exe_path)
            .finish()
    }
}

fn cli_daemon_dir() -> Option<PathBuf> {
    crate::targets::keyring_store::resolve_gemini_root_dir()
        .map(|g| g.join("antigravity-cli").join("daemon"))
}

fn is_agy_binary_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower == "agy" || lower == "agy.exe"
}

fn is_verified_cli_server_process(proc_name: &str, cmd: &[String], is_sandboxed: bool) -> bool {
    let is_fake_sandbox_cli = is_sandboxed && cmd.iter().any(|a| a == "--ag-fake-cli-server");
    if is_fake_sandbox_cli {
        return true;
    }
    if !is_agy_binary_name(proc_name) {
        return false;
    }
    if cmd.is_empty() {
        return true;
    }
    let args = &cmd[1..];
    runtime_probe::classify_agy_cli_args(args, false, false)
        == runtime_probe::AgyProcessRole::CliSharedServerDaemon
}

/// Returns `true` when a live CLI daemon's command line (`cmd` includes `argv[0]`) was started
/// in `agy remote-control` mode so `Case 1` daemon restarts preserve `remote-control start`
/// instead of downgrading to plain `server start`.
pub fn is_remote_control_cli_server_cmd(cmd: &[String], is_sandboxed: bool) -> bool {
    let args = cmd.get(1..).unwrap_or(&[]);
    if is_sandboxed
        && args.iter().any(|a| a == "--ag-fake-cli-server")
        && args
            .iter()
            .any(|a| a == "--ag-fake-remote-control" || a.eq_ignore_ascii_case("remote-control"))
    {
        return true;
    }

    let opt_end = args.iter().position(|a| a == "--").unwrap_or(args.len());
    let mut idx = 0usize;
    while idx < opt_end {
        let lower = args[idx].trim().to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "--log-file"
                | "-p"
                | "--prompt"
                | "-m"
                | "--model"
                | "--config"
                | "--workspace"
                | "--cwd"
                | "--dir"
                | "--profile"
                | "--file"
                | "-f"
                | "--port"
                | "--host"
        ) {
            idx += 2;
            continue;
        }
        if lower.starts_with('-') {
            idx += 1;
            continue;
        }
        return lower == "remote-control";
    }
    false
}

fn parse_cli_discovery_file(path: &Path) -> Option<DiscoveredCliServer> {
    let raw = fs::read_to_string(path).ok()?;
    let doc: CliServerJsonDoc = serde_json::from_str(&raw).ok()?;
    let http_port = if doc.port > 0 {
        doc.port
    } else {
        doc.http_port
    };
    if doc.pid == 0 || doc.csrf_token.trim().is_empty() || (http_port == 0 && doc.https_port == 0) {
        return None;
    }
    let exe_path = doc
        .exe_path
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);
    Some(DiscoveredCliServer {
        pid: doc.pid,
        http_port,
        https_port: doc.https_port,
        csrf_token: doc.csrf_token,
        version: doc.version.or(doc.ls_version),
        exe_path,
        is_remote_control: false,
    })
}

/// Discover a live `agy server` or `agy remote-control` shared local CLI daemon from
/// `~/.gemini/antigravity-cli/daemon/cli-server.json` (or `cli_*.json`), verifying only the
/// parsed candidate PIDs via targeted `ProcessesToUpdate::Some`.
pub fn discover_live_cli_server() -> Option<DiscoveredCliServer> {
    let dir = cli_daemon_dir()?;
    discover_live_cli_server_in_dir(&dir, true)
}

pub fn discover_live_cli_server_in_dir(
    daemon_dir: &Path,
    verify_pid_alive: bool,
) -> Option<DiscoveredCliServer> {
    if !daemon_dir.exists() {
        return None;
    }

    let mut candidates = Vec::new();
    let primary = daemon_dir.join("cli-server.json");
    if let Some(parsed) = parse_cli_discovery_file(&primary) {
        candidates.push(parsed);
    }

    if let Ok(entries) = fs::read_dir(daemon_dir) {
        for entry in entries.flatten() {
            let fname = entry.file_name();
            let fname_str = fname.to_string_lossy();
            if fname_str.starts_with("cli_") && fname_str.ends_with(".json") {
                if let Some(parsed) = parse_cli_discovery_file(&entry.path()) {
                    if !candidates.iter().any(|c| c.pid == parsed.pid) {
                        candidates.push(parsed);
                    }
                }
            }
        }
    }

    if candidates.is_empty() {
        return None;
    }
    if !verify_pid_alive {
        return candidates.into_iter().next();
    }

    let candidate_pids: Vec<u32> = candidates.iter().map(|c| c.pid).collect();
    let sys = runtime_probe::refresh_targeted_pids(&candidate_pids);

    let is_sandboxed = crate::sandbox::is_sandboxed();
    candidates.into_iter().find_map(|mut cand| {
        let p = sys.process(Pid::from_u32(cand.pid))?;
        let cmd: Vec<String> = p
            .cmd()
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        if !is_verified_cli_server_process(&p.name().to_string_lossy(), &cmd, is_sandboxed) {
            return None;
        }
        cand.is_remote_control = is_remote_control_cli_server_cmd(&cmd, is_sandboxed);
        Some(cand)
    })
}

fn build_rpc_client() -> Result<Client, String> {
    Client::builder()
        .timeout(Duration::from_millis(CLI_RPC_TIMEOUT_MS))
        .danger_accept_invalid_certs(true)
        .build()
        .map_err(|e| format!("Failed creating CLI server RPC client: {}", e))
}

async fn call_cli_server_rpc(
    client: &Client,
    server: &DiscoveredCliServer,
    method: &str,
) -> Result<Value, String> {
    let url = server
        .endpoint_url(method)
        .ok_or_else(|| format!("CLI server pid {} has no reachable port", server.pid))?;
    let resp = client
        .post(&url)
        .header("Content-Type", "application/json")
        .header("x-codeium-csrf-token", &server.csrf_token)
        .body("{}")
        .send()
        .await
        .map_err(|e| format!("CLI RPC {} on pid {} failed: {}", method, server.pid, e))?;

    let status = resp.status();
    let text = resp
        .text()
        .await
        .map_err(|e| format!("CLI RPC {} body read failed: {}", method, e))?;
    if !status.is_success() {
        return Err(format!(
            "CLI RPC {} on pid {} returned HTTP {}",
            method, server.pid, status
        ));
    }
    if text.trim().is_empty() {
        return Ok(Value::Object(serde_json::Map::new()));
    }
    serde_json::from_str::<Value>(&text)
        .map_err(|e| format!("CLI RPC {} JSON parse failed: {}", method, e))
}

/// Side-effect boundary for `agy` CLI Shared Server switching so unit tests can inject
/// deterministic process terminators, `jetbox_summaries_proto.pb` checkpoint writers, and daemon spawners.
pub trait CliServerSwitchOps: Send + Sync {
    fn write_credentials(&self) -> Result<(), String>;
    fn resolve_agy_executable(&self, hint_exe: Option<&Path>) -> Option<PathBuf>;
    fn terminate_cli_server_pid(&self, pid: u32);
    fn preserve_cli_cascades(&self, cascade_ids: &[String]) -> Result<usize, String>;
    fn respawn_cli_server(&self, agy_exe: &Path, launch_args: &[&str]) -> Result<(), String>;
    fn wait_for_new_cli_server(&self, old_pid: u32, max_wait: Duration) -> bool;
}

struct ProductionCliServerSwitchOps {
    profile: AccountProfile,
}

impl CliServerSwitchOps for ProductionCliServerSwitchOps {
    fn write_credentials(&self) -> Result<(), String> {
        sync_shared_host_credentials(&self.profile)
    }

    fn resolve_agy_executable(&self, hint_exe: Option<&Path>) -> Option<PathBuf> {
        runtime_probe::locate_default_agy_cli_binary(hint_exe)
    }

    fn terminate_cli_server_pid(&self, pid: u32) {
        let _ = runtime_probe::force_terminate_pid(pid);
    }

    fn preserve_cli_cascades(&self, cascade_ids: &[String]) -> Result<usize, String> {
        cascade_resume::preserve_cli_interrupted_cascades(cascade_ids)
    }

    fn respawn_cli_server(&self, agy_exe: &Path, launch_args: &[&str]) -> Result<(), String> {
        runtime_probe::spawn_agy_cli_server_start_with_args(agy_exe, launch_args)
    }

    fn wait_for_new_cli_server(&self, old_pid: u32, max_wait: Duration) -> bool {
        let deadline = Instant::now() + max_wait;
        while Instant::now() < deadline {
            if let Some(found) = discover_live_cli_server() {
                if found.pid != old_pid {
                    return true;
                }
            }
            std::thread::sleep(Duration::from_millis(80));
        }
        false
    }
}

/// Execute Adaptive Zero-Interrupt Account Switch on a running `agy` Shared Local CLI Server:
/// - **Same-Email Refresh:** Calls `GetAuthStatus` with `0` restarts (`mode: "hot_switch_in_place"`).
/// - **Case 2 (Idle `agy server` — `0` running cascades):** Attempts in-place `GetAuthStatus` adoption
///   first (`0` restarts); if `GetUserStatus` retains cached identity, promotes cleanly to daemon hot-restart.
/// - **Case 1 (Active-Turn `agy server` — `>= 1` running cascades):** Force-terminates old daemon PID
///   (preventing graceful `IDLE` overwrite), re-asserts credentials, stamps `RUNNING` checkpoints in
///   `~/.gemini/antigravity-cli/jetbox_summaries_proto.pb` & `conversation_summaries.db`, and spawns
///   `agy server start` so open terminal TUIs auto-reconnect (`tryRediscover`) and resume streaming turns.
pub async fn hot_switch_cli_server(
    profile: &AccountProfile,
    server: &DiscoveredCliServer,
    shared_creds_synced: bool,
) -> Result<ClientSwitchOutcome, String> {
    let ops: Arc<dyn CliServerSwitchOps> = Arc::new(ProductionCliServerSwitchOps {
        profile: profile.clone(),
    });
    hot_switch_cli_server_with_ops(
        server,
        &profile.email,
        shared_creds_synced,
        Duration::from_millis(CLI_CASE2_ADOPT_WAIT_MS),
        ops,
    )
    .await
}

pub async fn hot_switch_cli_server_with_ops(
    server: &DiscoveredCliServer,
    target_email: &str,
    shared_creds_synced: bool,
    case2_adopt_timeout: Duration,
    ops: Arc<dyn CliServerSwitchOps>,
) -> Result<ClientSwitchOutcome, String> {
    let client = build_rpc_client()?;
    let target_lower = target_email.trim().to_ascii_lowercase();

    let current_email = call_cli_server_rpc(&client, server, "GetUserStatus")
        .await
        .ok()
        .and_then(|d| hub_rpc::extract_email_from_user_status(&d))
        .unwrap_or_default()
        .to_ascii_lowercase();

    // Same-email token refresh: 0 daemon restarts
    if !current_email.is_empty() && current_email == target_lower {
        if !shared_creds_synced {
            let ops_w = ops.clone();
            tokio::task::spawn_blocking(move || ops_w.write_credentials())
                .await
                .map_err(|e| format!("CLI credential write worker join error: {}", e))??;
        }
        let _ = call_cli_server_rpc(&client, server, "GetAuthStatus").await;
        return Ok(ClientSwitchOutcome {
            target: "agy".to_string(),
            mode: "hot_switch_in_place".to_string(),
            detail: format!(
                "Refreshed agy CLI shared server auth state in-place on {} (0 restarts).",
                target_email
            ),
        });
    }

    // Snapshot active running CLI conversations BEFORE mutating Keyring or recycling daemon.
    // On probe error/timeout, fail safe into Case 1 (`cascade_probe_ok = false`) without calling
    // `GetAuthStatus` on a potentially busy CLI daemon.
    let (running_cascade_ids, cascade_probe_ok): (Vec<String>, bool) =
        match call_cli_server_rpc(&client, server, "GetAllCascadeTrajectories").await {
            Ok(doc) => (
                hub_rpc::extract_running_cascades(&doc, server.pid)
                    .into_iter()
                    .map(|c| c.cascade_id)
                    .filter(|cid| cascade_resume::is_valid_cascade_id(cid))
                    .collect(),
                true,
            ),
            Err(err) => {
                tracing::warn!(
                    pid = server.pid,
                    error = %crate::utils::redact::redact_secrets(&err),
                    "CLI GetAllCascadeTrajectories probe failed; failing safe to Case 1 hot-restart"
                );
                (Vec::new(), false)
            }
        };

    if !shared_creds_synced {
        let ops_w = ops.clone();
        tokio::task::spawn_blocking(move || ops_w.write_credentials())
            .await
            .map_err(|e| format!("CLI credential write worker join error: {}", e))??;
    }

    // Case 2 (Idle `agy server`): attempt zero-restart in-place `GetAuthStatus` adoption first
    // ONLY when the cascade probe succeeded and confirmed zero running conversations.
    if cascade_probe_ok
        && running_cascade_ids.is_empty()
        && call_cli_server_rpc(&client, server, "GetAuthStatus")
            .await
            .is_ok()
    {
        let mut adopted = call_cli_server_rpc(&client, server, "GetUserStatus")
            .await
            .ok()
            .and_then(|d| hub_rpc::extract_email_from_user_status(&d))
            .is_some_and(|em| em.eq_ignore_ascii_case(&target_lower));

        let deadline = Instant::now() + case2_adopt_timeout;
        let poll_step = Duration::from_millis(CLI_CASE2_POLL_INTERVAL_MS);
        while !adopted && Instant::now() < deadline {
            let rem = deadline.saturating_duration_since(Instant::now());
            tokio::time::sleep(poll_step.min(rem)).await;
            adopted = call_cli_server_rpc(&client, server, "GetUserStatus")
                .await
                .ok()
                .and_then(|d| hub_rpc::extract_email_from_user_status(&d))
                .is_some_and(|em| em.eq_ignore_ascii_case(&target_lower));
        }

        if adopted {
            return Ok(ClientSwitchOutcome {
                target: "agy".to_string(),
                mode: "hot_switch_in_place".to_string(),
                detail: format!(
                    "Switched idle agy CLI shared server in-place via GetAuthStatus on {} (0 restarts).",
                    target_email
                ),
            });
        }
    }

    // Case 1 (Active CLI turns OR promoted unresponsive/cached Case 2 daemon):
    // Verify `agy` binary exists BEFORE terminating the running daemon so we never strand open terminals!
    let old_pid = server.pid;
    let hint_exe = server.exe_path.clone();
    let respawn_args = server.respawn_args();
    let target_email_owned = target_email.to_string();
    let ops_recycle = ops.clone();

    tokio::task::spawn_blocking(move || {
        let Some(agy_exe) = ops_recycle.resolve_agy_executable(hint_exe.as_deref()) else {
            return Ok(ClientSwitchOutcome {
                target: "agy".to_string(),
                mode: "credentials_only".to_string(),
                detail: "Staged agy CLI credentials (shared server binary path unavailable for auto-restart)."
                    .to_string(),
            });
        };

        ops_recycle.terminate_cli_server_pid(old_pid);
        let _ = ops_recycle.write_credentials();

        let preserved = if !running_cascade_ids.is_empty() {
            ops_recycle
                .preserve_cli_cascades(&running_cascade_ids)
                .unwrap_or(0)
        } else {
            0
        };

        ops_recycle.respawn_cli_server(&agy_exe, respawn_args)?;
        let respawn_confirmed = ops_recycle.wait_for_new_cli_server(
            old_pid,
            Duration::from_millis(CLI_RESPAWN_DISCOVERY_WAIT_MS),
        );
        if !respawn_confirmed {
            tracing::warn!(
                old_pid,
                wait_ms = CLI_RESPAWN_DISCOVERY_WAIT_MS,
                "Timed out waiting for respawned agy CLI shared server discovery file"
            );
        }

        let respawn_suffix = if respawn_confirmed {
            ""
        } else {
            " (new daemon discovery still pending)"
        };

        if preserved > 0 {
            Ok(ClientSwitchOutcome {
                target: "agy".to_string(),
                mode: "hub_reconnected".to_string(),
                detail: format!(
                    "Hot-restarted agy CLI shared server on {} (preserved {} active CLI conversation(s); open terminals auto-reconnect){}.",
                    target_email_owned, preserved, respawn_suffix
                ),
            })
        } else {
            Ok(ClientSwitchOutcome {
                target: "agy".to_string(),
                mode: "hot_switch".to_string(),
                detail: format!(
                    "Hot-restarted idle agy CLI shared server on {} (open terminals auto-reconnect){}.",
                    target_email_owned, respawn_suffix
                ),
            })
        }
    })
    .await
    .map_err(|e| format!("CLI server recycle worker join error: {}", e))?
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

    struct MockCliServerCounters {
        auth_calls: AtomicUsize,
    }

    async fn spawn_mock_cli_server(
        initial_email: &'static str,
        adopt_on_get_auth_email: Option<&'static str>,
        running_cascade_id: Option<&'static str>,
    ) -> (u16, Arc<MockCliServerCounters>) {
        spawn_mock_cli_server_with_fault(
            initial_email,
            adopt_on_get_auth_email,
            running_cascade_id,
            false,
        )
        .await
    }

    async fn spawn_mock_cli_server_with_fault(
        initial_email: &'static str,
        adopt_on_get_auth_email: Option<&'static str>,
        running_cascade_id: Option<&'static str>,
        fail_cascade_probe_500: bool,
    ) -> (u16, Arc<MockCliServerCounters>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let counters = Arc::new(MockCliServerCounters {
            auth_calls: AtomicUsize::new(0),
        });
        let email_state = Arc::new(Mutex::new(initial_email));

        let counters_bg = counters.clone();
        tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let c_conn = counters_bg.clone();
                let em_conn = email_state.clone();
                tokio::spawn(async move {
                    let mut buf = [0u8; 4096];
                    let n = sock.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let first_line = req.lines().next().unwrap_or("");
                    let (status_line, body) = if first_line.contains("/GetAuthStatus") {
                        c_conn.auth_calls.fetch_add(1, Ordering::SeqCst);
                        if let Some(adopted) = adopt_on_get_auth_email {
                            *em_conn.lock().unwrap() = adopted;
                        }
                        (
                            "200 OK",
                            r#"{"authResult":{"hasValidAuth":true,"unified":true}}"#.to_string(),
                        )
                    } else if first_line.contains("/GetUserStatus") {
                        let em = *em_conn.lock().unwrap();
                        (
                            "200 OK",
                            format!(r#"{{"userStatus":{{"email":"{}"}}}}"#, em),
                        )
                    } else if first_line.contains("/GetAllCascadeTrajectories") {
                        if fail_cascade_probe_500 {
                            (
                                "500 Internal Server Error",
                                r#"{"error":"busy server probe error"}"#.to_string(),
                            )
                        } else if let Some(cid) = running_cascade_id {
                            (
                                "200 OK",
                                format!(
                                    r#"{{"trajectorySummaries":{{"{}":{{"status":"CASCADE_RUN_STATUS_RUNNING","summary":"CLI coding task"}}}}}}"#,
                                    cid
                                ),
                            )
                        } else {
                            ("200 OK", "{}".to_string())
                        }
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
    struct RecordingCliOps {
        resolved_exe: Option<PathBuf>,
        cred_writes: AtomicUsize,
        terminated_pids: Mutex<Vec<u32>>,
        preserved_cascades: Mutex<Vec<Vec<String>>>,
        preserve_override: Option<usize>,
        respawned_exes: Mutex<Vec<PathBuf>>,
        respawned_args: Mutex<Vec<Vec<String>>>,
        wait_respawn_override: Option<bool>,
    }

    impl CliServerSwitchOps for RecordingCliOps {
        fn write_credentials(&self) -> Result<(), String> {
            self.cred_writes.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }

        fn resolve_agy_executable(&self, _hint_exe: Option<&Path>) -> Option<PathBuf> {
            self.resolved_exe.clone()
        }

        fn terminate_cli_server_pid(&self, pid: u32) {
            self.terminated_pids.lock().unwrap().push(pid);
        }

        fn preserve_cli_cascades(&self, cascade_ids: &[String]) -> Result<usize, String> {
            self.preserved_cascades
                .lock()
                .unwrap()
                .push(cascade_ids.to_vec());
            Ok(self.preserve_override.unwrap_or(cascade_ids.len()))
        }

        fn respawn_cli_server(&self, agy_exe: &Path, launch_args: &[&str]) -> Result<(), String> {
            self.respawned_exes
                .lock()
                .unwrap()
                .push(agy_exe.to_path_buf());
            self.respawned_args
                .lock()
                .unwrap()
                .push(launch_args.iter().map(|s| (*s).to_string()).collect());
            Ok(())
        }

        fn wait_for_new_cli_server(&self, _old_pid: u32, _max_wait: Duration) -> bool {
            self.wait_respawn_override.unwrap_or(true)
        }
    }

    #[test]
    fn cli_discovery_parses_cli_server_json_and_cli_port_fallback_while_rejecting_corrupt_entries()
    {
        let tmp = TempDir::new().unwrap();
        let daemon_dir = tmp.path().join("daemon");
        fs::create_dir_all(&daemon_dir).unwrap();

        // Corrupt / incomplete files are rejected
        fs::write(daemon_dir.join("cli-server.json"), "{corrupt").unwrap();
        assert!(discover_live_cli_server_in_dir(&daemon_dir, false).is_none());

        fs::write(
            daemon_dir.join("cli-server.json"),
            r#"{"pid":0,"port":50748,"csrfToken":"tok"}"#,
        )
        .unwrap();
        assert!(discover_live_cli_server_in_dir(&daemon_dir, false).is_none());

        // Fallback to `cli_<port>.json` when `cli-server.json` is invalid
        fs::write(
            daemon_dir.join("cli_50748.json"),
            r#"{"pid":15424,"httpsPort":0,"httpPort":50748,"lsVersion":"1.6.7","csrfToken":"csrf-fb","subclientType":"cli"}"#,
        )
        .unwrap();
        let fb = discover_live_cli_server_in_dir(&daemon_dir, false).unwrap();
        assert_eq!(fb.pid, 15424);
        assert_eq!(fb.http_port, 50748);
        assert_eq!(fb.version.as_deref(), Some("1.6.7"));

        // Primary `cli-server.json` takes precedence and preserves `exePath`
        fs::write(
            daemon_dir.join("cli-server.json"),
            r#"{"schemaVersion":1,"pid":22304,"port":50768,"csrfToken":"csrf-main","version":"1.6.7","exePath":"/usr/local/bin/agy"}"#,
        )
        .unwrap();
        let main = discover_live_cli_server_in_dir(&daemon_dir, false).unwrap();
        assert_eq!(main.pid, 22304);
        assert_eq!(main.http_port, 50768);
        assert_eq!(main.exe_path, Some(PathBuf::from("/usr/local/bin/agy")));
    }

    #[tokio::test]
    async fn same_email_and_idle_case2_cli_server_switches_in_place_and_promotes_when_cached() {
        // 1. Same-email refresh -> 0 restarts
        let (port_same, counters_same) = spawn_mock_cli_server("same@gmail.com", None, None).await;
        let srv_same = DiscoveredCliServer {
            pid: 9001,
            http_port: port_same,
            https_port: 0,
            csrf_token: "csrf-1".into(),
            version: Some("1.6.7".into()),
            exe_path: None,
            is_remote_control: false,
        };
        let ops_same = Arc::new(RecordingCliOps {
            resolved_exe: Some(PathBuf::from("/usr/bin/agy")),
            ..Default::default()
        });
        let out_same = hot_switch_cli_server_with_ops(
            &srv_same,
            "SAME@gmail.com",
            false,
            Duration::from_millis(150),
            ops_same.clone(),
        )
        .await
        .unwrap();
        assert_eq!(out_same.mode, "hot_switch_in_place");
        assert_eq!(counters_same.auth_calls.load(Ordering::SeqCst), 1);
        assert!(ops_same.terminated_pids.lock().unwrap().is_empty());

        // 2. Idle Case 2 adopts new email on GetAuthStatus -> 0 restarts
        let (port_c2, counters_c2) =
            spawn_mock_cli_server("old@gmail.com", Some("new@gmail.com"), None).await;
        let srv_c2 = DiscoveredCliServer {
            pid: 9002,
            http_port: port_c2,
            ..srv_same.clone()
        };
        let ops_c2 = Arc::new(RecordingCliOps {
            resolved_exe: Some(PathBuf::from("/usr/bin/agy")),
            ..Default::default()
        });
        let out_c2 = hot_switch_cli_server_with_ops(
            &srv_c2,
            "new@gmail.com",
            true,
            Duration::from_millis(150),
            ops_c2.clone(),
        )
        .await
        .unwrap();
        assert_eq!(out_c2.mode, "hot_switch_in_place");
        assert_eq!(counters_c2.auth_calls.load(Ordering::SeqCst), 1);
        assert!(ops_c2.terminated_pids.lock().unwrap().is_empty());

        // 3. Idle Case 2 retains old cached email -> promotes to daemon hot-restart (`hot_switch`)
        let (port_prom, counters_prom) = spawn_mock_cli_server("old@gmail.com", None, None).await;
        let srv_prom = DiscoveredCliServer {
            pid: 9003,
            http_port: port_prom,
            ..srv_same
        };
        let ops_prom = Arc::new(RecordingCliOps {
            resolved_exe: Some(PathBuf::from("/usr/bin/agy")),
            ..Default::default()
        });
        let out_prom = hot_switch_cli_server_with_ops(
            &srv_prom,
            "new@gmail.com",
            true,
            Duration::from_millis(140),
            ops_prom.clone(),
        )
        .await
        .unwrap();
        assert_eq!(out_prom.mode, "hot_switch");
        assert_eq!(counters_prom.auth_calls.load(Ordering::SeqCst), 1);
        assert_eq!(*ops_prom.terminated_pids.lock().unwrap(), vec![9003]);
        assert_eq!(
            *ops_prom.respawned_exes.lock().unwrap(),
            vec![PathBuf::from("/usr/bin/agy")]
        );
    }

    #[tokio::test]
    async fn active_cli_server_case1_preserves_running_conversations_and_fails_safe_when_binary_missing(
    ) {
        let cid = "cli-turn-1111-2222-3333-444455556666";
        let (port_act, counters_act) =
            spawn_mock_cli_server("old@gmail.com", Some("new@gmail.com"), Some(cid)).await;
        let srv_act = DiscoveredCliServer {
            pid: 9100,
            http_port: port_act,
            https_port: 0,
            csrf_token: "csrf-act".into(),
            version: Some("1.6.7".into()),
            exe_path: Some(PathBuf::from("/opt/homebrew/bin/agy")),
            is_remote_control: false,
        };

        // 1. Missing binary -> MUST NOT kill running CLI server PID!
        let ops_missing = Arc::new(RecordingCliOps {
            resolved_exe: None,
            ..Default::default()
        });
        let out_missing = hot_switch_cli_server_with_ops(
            &srv_act,
            "new@gmail.com",
            true,
            Duration::from_millis(150),
            ops_missing.clone(),
        )
        .await
        .unwrap();
        assert_eq!(out_missing.mode, "credentials_only");
        assert!(ops_missing.terminated_pids.lock().unwrap().is_empty());

        // 2. Binary present -> skips GetAuthStatus, terminates old PID, preserves `cid`, respawns `agy server start`!
        let ops_ok = Arc::new(RecordingCliOps {
            resolved_exe: Some(PathBuf::from("/opt/homebrew/bin/agy")),
            ..Default::default()
        });
        let out_ok = hot_switch_cli_server_with_ops(
            &srv_act,
            "new@gmail.com",
            true,
            Duration::from_millis(150),
            ops_ok.clone(),
        )
        .await
        .unwrap();
        assert_eq!(out_ok.mode, "hub_reconnected");
        assert_eq!(counters_act.auth_calls.load(Ordering::SeqCst), 0);
        assert_eq!(*ops_ok.terminated_pids.lock().unwrap(), vec![9100]);
        assert_eq!(
            *ops_ok.preserved_cascades.lock().unwrap(),
            vec![vec![cid.to_string()]]
        );
        assert_eq!(
            *ops_ok.respawned_exes.lock().unwrap(),
            vec![PathBuf::from("/opt/homebrew/bin/agy")]
        );

        // 3. When `preserve_cli_cascades` persists 0 checkpoints, mode MUST NOT falsely report `hub_reconnected`
        let ops_zero = Arc::new(RecordingCliOps {
            resolved_exe: Some(PathBuf::from("/opt/homebrew/bin/agy")),
            preserve_override: Some(0),
            ..Default::default()
        });
        let out_zero = hot_switch_cli_server_with_ops(
            &srv_act,
            "new@gmail.com",
            true,
            Duration::from_millis(150),
            ops_zero.clone(),
        )
        .await
        .unwrap();
        assert_eq!(out_zero.mode, "hot_switch");
    }

    #[tokio::test]
    async fn cli_cascade_probe_http_500_fails_safe_to_case1_without_calling_get_auth_status() {
        let (port_err, counters_err) =
            spawn_mock_cli_server_with_fault("old@gmail.com", Some("new@gmail.com"), None, true)
                .await;
        let srv = DiscoveredCliServer {
            pid: 9200,
            http_port: port_err,
            https_port: 0,
            csrf_token: "csrf-err".into(),
            version: Some("1.6.7".into()),
            exe_path: Some(PathBuf::from("/usr/local/bin/agy")),
            is_remote_control: false,
        };
        let ops = Arc::new(RecordingCliOps {
            resolved_exe: Some(PathBuf::from("/usr/local/bin/agy")),
            ..Default::default()
        });

        let out = hot_switch_cli_server_with_ops(
            &srv,
            "new@gmail.com",
            true,
            Duration::from_millis(150),
            ops.clone(),
        )
        .await
        .unwrap();

        assert_eq!(out.mode, "hot_switch");
        assert_eq!(counters_err.auth_calls.load(Ordering::SeqCst), 0);
        assert_eq!(*ops.terminated_pids.lock().unwrap(), vec![9200]);
        assert_eq!(
            *ops.respawned_exes.lock().unwrap(),
            vec![PathBuf::from("/usr/local/bin/agy")]
        );
    }

    #[tokio::test]
    async fn cli_respawn_timeout_notes_pending_discovery_in_outcome_detail() {
        let cid = "cli-wait-1111-2222-3333-444455556666";
        let (port_act, _) =
            spawn_mock_cli_server("old@gmail.com", Some("new@gmail.com"), Some(cid)).await;
        let srv = DiscoveredCliServer {
            pid: 9300,
            http_port: port_act,
            https_port: 0,
            csrf_token: "csrf-wait".into(),
            version: Some("1.6.7".into()),
            exe_path: Some(PathBuf::from("/usr/local/bin/agy")),
            is_remote_control: false,
        };

        let ops_active_pending = Arc::new(RecordingCliOps {
            resolved_exe: Some(PathBuf::from("/usr/local/bin/agy")),
            wait_respawn_override: Some(false),
            ..Default::default()
        });
        let out_active = hot_switch_cli_server_with_ops(
            &srv,
            "new@gmail.com",
            true,
            Duration::from_millis(120),
            ops_active_pending,
        )
        .await
        .unwrap();
        assert_eq!(out_active.mode, "hub_reconnected");
        assert!(out_active.detail.contains("discovery still pending"));

        let ops_idle_pending = Arc::new(RecordingCliOps {
            resolved_exe: Some(PathBuf::from("/usr/local/bin/agy")),
            preserve_override: Some(0),
            wait_respawn_override: Some(false),
            ..Default::default()
        });
        let out_idle = hot_switch_cli_server_with_ops(
            &srv,
            "new@gmail.com",
            true,
            Duration::from_millis(120),
            ops_idle_pending,
        )
        .await
        .unwrap();
        assert_eq!(out_idle.mode, "hot_switch");
        assert!(out_idle.detail.contains("discovery still pending"));
    }

    #[test]
    fn cli_server_pid_verifier_rejects_interactive_tui_and_ide_hub_on_pid_reuse() {
        // Legitimate shared CLI server daemons pass
        assert!(is_verified_cli_server_process(
            "agy.exe",
            &["C:\\bin\\agy.exe".into(), "server".into()],
            false
        ));
        assert!(is_verified_cli_server_process(
            "agy",
            &["/usr/local/bin/agy".into(), "server".into(), "run".into()],
            false
        ));
        assert!(is_verified_cli_server_process(
            "agy",
            &[
                "/usr/local/bin/agy".into(),
                "--log-file=/home/u/.gemini/antigravity-cli/cli-server.log".into()
            ],
            false
        ));
        // OS-restricted empty cmd falls back gracefully to binary name match
        assert!(is_verified_cli_server_process("agy", &[], false));
        // Fake sandbox CLI accepted ONLY when sandboxed
        assert!(is_verified_cli_server_process(
            "node.exe",
            &[
                "node.exe".into(),
                "fake-cli.js".into(),
                "--ag-fake-cli-server".into()
            ],
            true
        ));
        assert!(!is_verified_cli_server_process(
            "node.exe",
            &[
                "node.exe".into(),
                "fake-cli.js".into(),
                "--ag-fake-cli-server".into()
            ],
            false
        ));

        // Interactive TUI shells, IDE hubs, management subcommands, and other binaries MUST be rejected
        assert!(!is_verified_cli_server_process(
            "agy.exe",
            &["C:\\bin\\agy.exe".into()],
            false
        ));
        assert!(!is_verified_cli_server_process(
            "agy.exe",
            &["C:\\bin\\agy.exe".into(), "--no-server".into()],
            false
        ));
        assert!(!is_verified_cli_server_process(
            "agy.exe",
            &["C:\\bin\\agy.exe".into(), "--hub".into()],
            false
        ));
        assert!(!is_verified_cli_server_process(
            "agy",
            &[
                "/usr/local/bin/agy".into(),
                "server".into(),
                "status".into()
            ],
            false
        ));
        assert!(!is_verified_cli_server_process(
            "pwsh.exe",
            &["pwsh.exe".into(), "server".into()],
            false
        ));
        // `agy remote-control` (`v1.6.0+`) daemon accepted; management & `--no-server` rejected
        assert!(is_verified_cli_server_process(
            "agy",
            &[
                "/usr/local/bin/agy".into(),
                "remote-control".into(),
                "start".into()
            ],
            false
        ));
        assert!(is_verified_cli_server_process(
            "agy",
            &[
                "/usr/local/bin/agy".into(),
                "remote-control".into(),
                "serve".into()
            ],
            false
        ));
        assert!(!is_verified_cli_server_process(
            "agy",
            &[
                "/usr/local/bin/agy".into(),
                "remote-control".into(),
                "status".into()
            ],
            false
        ));
        assert!(!is_verified_cli_server_process(
            "agy",
            &[
                "/usr/local/bin/agy".into(),
                "--no-server".into(),
                "remote-control".into(),
                "start".into()
            ],
            false
        ));
    }

    #[tokio::test]
    async fn remote_control_mode_detection_and_case1_respawn_preserves_remote_control_start() {
        assert!(is_remote_control_cli_server_cmd(
            &[
                "/usr/bin/agy".into(),
                "remote-control".into(),
                "start".into()
            ],
            false
        ));
        assert!(is_remote_control_cli_server_cmd(
            &[
                "/usr/bin/agy".into(),
                "--port".into(),
                "9000".into(),
                "remote-control".into(),
                "run".into()
            ],
            false
        ));
        assert!(!is_remote_control_cli_server_cmd(
            &["/usr/bin/agy".into(), "server".into(), "run".into()],
            false
        ));
        assert!(!is_remote_control_cli_server_cmd(
            &[
                "/usr/bin/agy".into(),
                "--prompt".into(),
                "remote-control".into()
            ],
            false
        ));
        assert!(!is_remote_control_cli_server_cmd(
            &[
                "/usr/bin/agy".into(),
                "run".into(),
                "--".into(),
                "remote-control".into()
            ],
            false
        ));

        let cid = "rc-turn-1111-2222-3333-444455556666";
        let (port_rc, counters_rc) =
            spawn_mock_cli_server("old@gmail.com", Some("new@gmail.com"), Some(cid)).await;
        let srv_rc = DiscoveredCliServer {
            pid: 9401,
            http_port: port_rc,
            https_port: 0,
            csrf_token: "csrf-rc".into(),
            version: Some("1.6.9".into()),
            exe_path: Some(PathBuf::from("/usr/local/bin/agy")),
            is_remote_control: true,
        };
        assert_eq!(srv_rc.respawn_args(), &["remote-control", "start"]);

        let ops_rc = Arc::new(RecordingCliOps {
            resolved_exe: Some(PathBuf::from("/usr/local/bin/agy")),
            ..Default::default()
        });
        let out_rc = hot_switch_cli_server_with_ops(
            &srv_rc,
            "new@gmail.com",
            true,
            Duration::from_millis(120),
            ops_rc.clone(),
        )
        .await
        .unwrap();
        assert_eq!(out_rc.mode, "hub_reconnected");
        assert_eq!(counters_rc.auth_calls.load(Ordering::SeqCst), 0);
        assert_eq!(
            *ops_rc.respawned_args.lock().unwrap(),
            vec![vec!["remote-control".to_string(), "start".to_string()]]
        );

        // Standard `agy server` mode continues respawning with `server start`
        let srv_std = DiscoveredCliServer {
            is_remote_control: false,
            ..srv_rc
        };
        let ops_std = Arc::new(RecordingCliOps {
            resolved_exe: Some(PathBuf::from("/usr/local/bin/agy")),
            ..Default::default()
        });
        let _ = hot_switch_cli_server_with_ops(
            &srv_std,
            "new@gmail.com",
            true,
            Duration::from_millis(120),
            ops_std.clone(),
        )
        .await
        .unwrap();
        assert_eq!(
            *ops_std.respawned_args.lock().unwrap(),
            vec![vec!["server".to_string(), "start".to_string()]]
        );
    }

    #[test]
    fn cli_server_debug_impls_redact_csrf_token() {
        let secret = "super-secret-cli-csrf-token-999";
        let srv = DiscoveredCliServer {
            pid: 4242,
            http_port: 50768,
            https_port: 0,
            csrf_token: secret.into(),
            version: Some("1.6.7".into()),
            exe_path: Some(PathBuf::from("/usr/local/bin/agy")),
            is_remote_control: false,
        };
        let dbg_srv = format!("{:?}", srv);
        assert!(!dbg_srv.contains(secret));
        assert!(dbg_srv.contains("[REDACTED]"));

        let doc: CliServerJsonDoc = serde_json::from_str(&format!(
            r#"{{"pid":4242,"port":50768,"csrfToken":"{}"}}"#,
            secret
        ))
        .unwrap();
        let dbg_doc = format!("{:?}", doc);
        assert!(!dbg_doc.contains(secret));
        assert!(dbg_doc.contains("[REDACTED]"));
    }
}
