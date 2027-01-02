//! Process inspection, client runtime classification, version reading (`windows-sys`), and child hub lifecycle helpers.

use std::cmp::Ordering;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant};
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

#[cfg(unix)]
use std::os::unix::process::CommandExt as UnixCommandExt;
#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;

#[cfg(target_os = "windows")]
const WIN_DETACHED_PROCESS: u32 = 0x0000_0008;
#[cfg(target_os = "windows")]
const WIN_CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
#[cfg(target_os = "windows")]
const WIN_CREATE_UNICODE_ENV: u32 = 0x0000_0400;
#[cfg(target_os = "windows")]
const WIN_CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
#[cfg(target_os = "windows")]
const WIN_CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Exit code recognized by `Antigravity Desktop` (`AG App`, `dist/languageServer.js`) as an
/// intentional `isSelfRestart` (`code === 42 && signal === null`), bypassing `RESTART_COOLDOWN_MS`
/// (`2000ms` -> `0ms` immediate respawn) and avoiding `_restartCount` (`MAX_RESTARTS = 3`) increments.
pub const LS_SELF_RESTART_EXIT_CODE: u32 = 42;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DetectedBinaryRole {
    AntigravityIde,
    DesktopApp,
    SwitcherSidecar,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HubHostKind {
    IdeWindow,
    DesktopApp,
    Standalone,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgyProcessRole {
    IdeOrDesktopHub,
    CliSharedServerDaemon,
    CliSharedServerClient,
    CliManagementCommand,
    CliStandaloneEmbedded,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessEntrySnapshot {
    pub pid: u32,
    pub ppid: Option<u32>,
    pub name: String,
    pub exe_path: PathBuf,
    pub args: Vec<String>,
}

/// Reusable single-pass OS process table snapshot shared across client-running probes,
/// standalone `agy` CLI detection, offline `state.vscdb` editor guards, and hub host-tree
/// classification so one switch / status pass never triggers redundant `ProcessesToUpdate::All` scans.
#[derive(Debug, Clone, Default)]
pub struct ProcessEntriesSnapshot {
    entries: Vec<ProcessEntrySnapshot>,
}

impl ProcessEntriesSnapshot {
    pub fn capture() -> Self {
        Self {
            entries: capture_process_entries_snapshot(),
        }
    }

    pub fn from_entries(entries: Vec<ProcessEntrySnapshot>) -> Self {
        Self { entries }
    }

    pub fn entries(&self) -> &[ProcessEntrySnapshot] {
        &self.entries
    }

    pub fn into_entries(self) -> Vec<ProcessEntrySnapshot> {
        self.entries
    }

    pub fn find(&self, pid: u32) -> Option<&ProcessEntrySnapshot> {
        self.entries.iter().find(|e| e.pid == pid)
    }
}

/// Capture targeted `sysinfo` metadata (`exe` + `cmd`) strictly for `candidate_pids` using
/// `ProcessesToUpdate::Some`, avoiding full-OS process scans when validating PIDs read from
/// `hub_*.json` or `cli-server.json`.
pub fn refresh_targeted_pids(candidate_pids: &[u32]) -> System {
    let mut sys = System::new();
    let pids: Vec<Pid> = candidate_pids
        .iter()
        .copied()
        .filter(|&pid| pid > 0)
        .map(Pid::from_u32)
        .collect();
    if pids.is_empty() {
        return sys;
    }
    sys.refresh_processes_specifics(
        ProcessesToUpdate::Some(&pids),
        ProcessRefreshKind::new()
            .with_exe(UpdateKind::OnlyIfNotSet)
            .with_cmd(UpdateKind::OnlyIfNotSet),
    );
    sys
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedHostProcess {
    pub root_pid: u32,
    pub host_kind: &'static str,
    pub exe_path: PathBuf,
    pub relaunch_args: Vec<String>,
}

fn capture_system_full() -> System {
    let mut sys = System::new();
    sys.refresh_processes_specifics(
        ProcessesToUpdate::All,
        ProcessRefreshKind::new()
            .with_exe(UpdateKind::OnlyIfNotSet)
            .with_cmd(UpdateKind::OnlyIfNotSet),
    );
    sys
}

fn capture_system_exe_only() -> System {
    let mut sys = System::new();
    sys.refresh_processes_specifics(
        ProcessesToUpdate::All,
        ProcessRefreshKind::new().with_exe(UpdateKind::OnlyIfNotSet),
    );
    sys
}

/// Classify a running process strictly from its executable path & binary stem so Microsoft VS Code,
/// Cursor, Windsurf, or `ag-switcher-core` are never misclassified as Antigravity Desktop / IDE.
pub fn identify_binary_role(name: &str, exe_display: &str) -> DetectedBinaryRole {
    let norm_path = exe_display.replace('\\', "/").to_ascii_lowercase();
    let stem = Path::new(name)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(name)
        .to_ascii_lowercase();

    if stem.contains("ag-switcher-core") || norm_path.contains("ag-switcher-core") {
        return DetectedBinaryRole::SwitcherSidecar;
    }

    let exe_stem = portable_file_stem_lower(exe_display);
    if is_hub_or_language_server_binary(name, exe_display)
        || matches!(
            stem.as_str(),
            "chrome_crashpad_handler" | "crashpad_handler" | "chrome_crashpad"
        )
        || matches!(
            exe_stem.as_str(),
            "chrome_crashpad_handler" | "crashpad_handler"
        )
    {
        return DetectedBinaryRole::Other;
    }

    if norm_path.contains("microsoft vs code")
        || norm_path.contains("/cursor/")
        || norm_path.contains("/windsurf/")
        || norm_path.contains("/vscodium/")
        || matches!(
            stem.as_str(),
            "code" | "code - insiders" | "cursor" | "windsurf" | "codium"
        )
    {
        return DetectedBinaryRole::Other;
    }

    if norm_path.contains("antigravity ide")
        || norm_path.contains("antigravity-ide")
        || norm_path.contains("antigravity_ide")
        || stem == "antigravity ide"
        || stem == "antigravity-ide"
    {
        return DetectedBinaryRole::AntigravityIde;
    }

    if stem == "antigravity"
        || norm_path.ends_with("/antigravity.exe")
        || norm_path.contains("/antigravity.app/")
        || norm_path.ends_with("/programs/antigravity/antigravity")
    {
        return DetectedBinaryRole::DesktopApp;
    }

    DetectedBinaryRole::Other
}

fn is_hub_or_language_server_binary(proc_name: &str, exe_display: &str) -> bool {
    let lower_name = proc_name.to_ascii_lowercase();
    let lower_exe = exe_display.replace('\\', "/").to_ascii_lowercase();
    let exe_name = portable_file_name(&lower_exe);
    lower_name.starts_with("language_server")
        || lower_name == "agy"
        || lower_name == "agy.exe"
        || exe_name.starts_with("language_server")
        || exe_name == "agy"
        || exe_name == "agy.exe"
}

fn find_top_level_client_pids_from_entries(
    entries: &[ProcessEntrySnapshot],
    role: DetectedBinaryRole,
) -> Vec<u32> {
    let matching: HashSet<u32> = entries
        .iter()
        .filter_map(|entry| {
            if entry.args.iter().any(|a| a.starts_with("--type=")) {
                return None;
            }
            let exe = entry.exe_path.to_string_lossy();
            (identify_binary_role(&entry.name, &exe) == role).then_some(entry.pid)
        })
        .collect();

    let mut roots: Vec<u32> = entries
        .iter()
        .filter(|entry| matching.contains(&entry.pid))
        .filter(|entry| match entry.ppid {
            Some(ppid) => !matching.contains(&ppid),
            None => true,
        })
        .map(|entry| entry.pid)
        .collect();
    roots.sort_unstable();
    roots
}

fn find_top_level_client_pids(sys: &System, role: DetectedBinaryRole) -> Vec<u32> {
    let entries: Vec<ProcessEntrySnapshot> = sys
        .processes()
        .iter()
        .map(|(pid, proc_)| ProcessEntrySnapshot {
            pid: pid.as_u32(),
            ppid: proc_.parent().map(|p| p.as_u32()),
            name: proc_.name().to_string_lossy().into_owned(),
            exe_path: proc_.exe().map(Path::to_path_buf).unwrap_or_default(),
            args: proc_
                .cmd()
                .iter()
                .skip(1)
                .map(|a| a.to_string_lossy().into_owned())
                .collect(),
        })
        .collect();
    find_top_level_client_pids_from_entries(&entries, role)
}

pub fn is_client_running_in_snapshot(
    snapshot: &ProcessEntriesSnapshot,
    role: DetectedBinaryRole,
) -> bool {
    if let Some(st) = crate::sandbox::read_runtime_state() {
        return match role {
            DetectedBinaryRole::AntigravityIde => st.ide_running,
            DetectedBinaryRole::DesktopApp => st.classic_running,
            _ => false,
        };
    }
    !find_top_level_client_pids_from_entries(snapshot.entries(), role).is_empty()
}

pub fn is_client_running(role: DetectedBinaryRole) -> bool {
    if let Some(st) = crate::sandbox::read_runtime_state() {
        return match role {
            DetectedBinaryRole::AntigravityIde => st.ide_running,
            DetectedBinaryRole::DesktopApp => st.classic_running,
            _ => false,
        };
    }
    let snapshot = ProcessEntriesSnapshot::capture();
    is_client_running_in_snapshot(&snapshot, role)
}

fn is_cli_server_log_path(val: &str) -> bool {
    val == "cli-server.log" || val.ends_with("/cli-server.log") || val.ends_with("\\cli-server.log")
}

fn is_exact_hub_flag(tok: &str) -> bool {
    matches!(
        tok,
        "--hub"
            | "--hub-port"
            | "--standalone"
            | "--subclient_type"
            | "--lsp"
            | "--language_server"
            | "--language-server"
    ) || tok.starts_with("--hub=")
        || tok.starts_with("--hub-port=")
        || tok.starts_with("--standalone=")
        || tok.starts_with("--subclient_type=")
        || tok.starts_with("--lsp=")
        || tok.starts_with("--language_server=")
        || tok.starts_with("--language-server=")
}

/// Pure classifier for a single `agy` process's command-line arguments (`args` excludes `argv[0]`).
pub fn classify_agy_cli_args(
    args: &[String],
    cli_shared_server_alive: bool,
    cli_auto_start_configured: bool,
) -> AgyProcessRole {
    let lower_args: Vec<String> = args.iter().map(|a| a.trim().to_ascii_lowercase()).collect();
    let opt_end = lower_args
        .iter()
        .position(|a| a == "--")
        .unwrap_or(lower_args.len());
    let opt_args = &lower_args[..opt_end];

    // 1. Fail-closed: `--no-server` / `--no-server=*` ALWAYS forces standalone embedded mode,
    //    even if combined with hub/server/help tokens or prompts mentioning `language_server`.
    if opt_args
        .iter()
        .any(|a| a == "--no-server" || a.starts_with("--no-server="))
    {
        return AgyProcessRole::CliStandaloneEmbedded;
    }

    // 2. Hub / language-server daemon detection strictly via exact flag tokens or `argv[1] == "language_server"`.
    if opt_args.iter().any(|a| is_exact_hub_flag(a))
        || opt_args.first().is_some_and(|a| a == "language_server")
    {
        return AgyProcessRole::IdeOrDesktopHub;
    }

    // 3. Scan option tokens strictly before `--` to find the first two non-flag positional
    //    subcommands and any explicit `--log-file=...cli-server.log` / `--server` flags.
    let mut has_cli_server_log = false;
    let mut explicit_shared_attach = false;
    let mut first_pos_idx: Option<usize> = None;
    let mut second_pos_idx: Option<usize> = None;
    let mut idx = 0usize;
    while idx < opt_end {
        let tok = opt_args[idx].as_str();
        if tok == "--log-file" {
            if let Some(val) = opt_args.get(idx + 1) {
                if is_cli_server_log_path(val) {
                    has_cli_server_log = true;
                }
            }
            idx += 2;
            continue;
        }
        if let Some(val) = tok.strip_prefix("--log-file=") {
            if is_cli_server_log_path(val) {
                has_cli_server_log = true;
            }
            idx += 1;
            continue;
        }
        if tok == "--server" || tok.starts_with("--server=") {
            explicit_shared_attach = true;
            idx += 1;
            continue;
        }
        if matches!(
            tok,
            "-p" | "--prompt"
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
        if tok.starts_with('-') {
            idx += 1;
            continue;
        }
        if first_pos_idx.is_none() {
            first_pos_idx = Some(idx);
        } else if second_pos_idx.is_none() {
            second_pos_idx = Some(idx);
        }
        idx += 1;
    }

    let first_pos = first_pos_idx.map(|i| opt_args[i].as_str());
    let second_pos = second_pos_idx.map(|i| opt_args[i].as_str());

    if first_pos == Some("server") {
        if matches!(second_pos, Some("start" | "stop" | "status" | "restart")) {
            return AgyProcessRole::CliManagementCommand;
        }
        if matches!(second_pos, Some("run") | None) {
            return AgyProcessRole::CliSharedServerDaemon;
        }
    }

    // Official `agy` (`v1.6.0+`) `remote-control` managed shared daemon parity:
    // `start|run|serve` (or bare `remote-control`) runs as a managed shared daemon alongside
    // `cli-server.json`, while `stop|status|restart` are one-shot management commands.
    if first_pos == Some("remote-control") {
        if matches!(second_pos, Some("stop" | "status" | "restart")) {
            return AgyProcessRole::CliManagementCommand;
        }
        if matches!(second_pos, Some("start" | "run" | "serve") | None) {
            return AgyProcessRole::CliSharedServerDaemon;
        }
    }

    if has_cli_server_log {
        return AgyProcessRole::CliSharedServerDaemon;
    }

    if opt_args.first().is_some_and(|first| {
        matches!(
            first.as_str(),
            "help" | "--help" | "-h" | "--version" | "-v"
        )
    }) {
        return AgyProcessRole::CliManagementCommand;
    }

    if first_pos == Some("agentview") {
        explicit_shared_attach = true;
    }

    if cli_shared_server_alive && (explicit_shared_attach || cli_auto_start_configured) {
        return AgyProcessRole::CliSharedServerClient;
    }

    AgyProcessRole::CliStandaloneEmbedded
}

fn read_live_cli_server_pid_from_entries(entries: &[ProcessEntrySnapshot]) -> Option<u32> {
    let gemini_root = crate::targets::keyring_store::resolve_gemini_root_dir()?;
    let path = gemini_root
        .join("antigravity-cli")
        .join("daemon")
        .join("cli-server.json");
    let raw = std::fs::read_to_string(path).ok()?;
    let val: serde_json::Value = serde_json::from_str(&raw).ok()?;
    let pid = u32::try_from(val.get("pid")?.as_u64()?).ok()?;
    if pid == 0 {
        return None;
    }
    let entry = entries.iter().find(|e| e.pid == pid)?;
    let is_fake_sandbox_cli =
        crate::sandbox::is_sandboxed() && entry.args.iter().any(|a| a == "--ag-fake-cli-server");
    let stem = Path::new(&entry.name)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    (stem == "agy" || is_fake_sandbox_cli).then_some(pid)
}

pub fn is_any_agy_cli_running_in_snapshot(snapshot: &ProcessEntriesSnapshot) -> bool {
    let entries = snapshot.entries();
    let shared_alive = read_live_cli_server_pid_from_entries(entries).is_some();
    if shared_alive {
        return true;
    }
    if let Some(st) = crate::sandbox::read_runtime_state() {
        return st.agy_cli_active;
    }
    if crate::sandbox::is_sandboxed() {
        return false;
    }
    let auto_start = crate::targets::keyring_store::is_cli_shared_server_auto_start_configured();
    for entry in entries {
        let stem = Path::new(&entry.name)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        if stem != "agy" {
            continue;
        }
        if matches!(
            classify_agy_cli_args(&entry.args, shared_alive, auto_start),
            AgyProcessRole::CliSharedServerDaemon
                | AgyProcessRole::CliSharedServerClient
                | AgyProcessRole::CliStandaloneEmbedded
        ) {
            return true;
        }
    }
    false
}

/// Returns `true` when any `agy` CLI process (shared `agy server` daemon, shared-server-attached
/// TUI client, or standalone embedded CLI session) is currently running, excluding IDE `--hub` daemons.
pub fn is_any_agy_cli_running() -> bool {
    let snapshot = ProcessEntriesSnapshot::capture();
    is_any_agy_cli_running_in_snapshot(&snapshot)
}

pub fn is_unmanaged_standalone_agy_cli_active_in_snapshot(
    snapshot: &ProcessEntriesSnapshot,
) -> bool {
    if let Some(st) = crate::sandbox::read_runtime_state() {
        return st.agy_cli_active;
    }
    if crate::sandbox::is_sandboxed() {
        return false;
    }
    let entries = snapshot.entries();
    let shared_alive = read_live_cli_server_pid_from_entries(entries).is_some();
    let auto_start = crate::targets::keyring_store::is_cli_shared_server_auto_start_configured();
    for entry in entries {
        let stem = Path::new(&entry.name)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        if stem != "agy" {
            continue;
        }
        if classify_agy_cli_args(&entry.args, shared_alive, auto_start)
            == AgyProcessRole::CliStandaloneEmbedded
        {
            return true;
        }
    }
    false
}

/// Returns `true` ONLY when an unmanaged standalone embedded `agy` CLI session (e.g. `--no-server`
/// or `sharedServer = off` without a live `cli-server.json` daemon) is running.
/// Shared-server `agy` sessions (`cli-server.json` + `tryRediscover`) support Zero-Interrupt
/// Auto-Resume and therefore do NOT block Auto-Switch.
pub fn is_unmanaged_standalone_agy_cli_active() -> bool {
    if let Some(st) = crate::sandbox::read_runtime_state() {
        return st.agy_cli_active;
    }
    if crate::sandbox::is_sandboxed() {
        return false;
    }
    let snapshot = ProcessEntriesSnapshot::capture();
    is_unmanaged_standalone_agy_cli_active_in_snapshot(&snapshot)
}

/// Backwards-compatible alias for `is_unmanaged_standalone_agy_cli_active`.
pub fn is_standalone_agy_cli_active() -> bool {
    is_unmanaged_standalone_agy_cli_active()
}

fn resolve_sandboxed_agy_cli_binary(
    sandbox_root: &Path,
    preferred_exe: Option<&Path>,
) -> Option<PathBuf> {
    let p = preferred_exe?;
    if !p.is_file() {
        return None;
    }
    let canon_root = std::fs::canonicalize(sandbox_root).ok()?;
    let canon_exe = std::fs::canonicalize(p).ok()?;
    canon_exe.starts_with(&canon_root).then(|| p.to_path_buf())
}

/// Locate the installed `agy` CLI executable for respawning `agy server start`, preferring the
/// `exePath` recorded in `cli-server.json` before checking standard per-OS install locations and `PATH`.
pub fn locate_default_agy_cli_binary(preferred_exe: Option<&Path>) -> Option<PathBuf> {
    if let Some(sandbox_root) = crate::sandbox::sandbox_root() {
        return resolve_sandboxed_agy_cli_binary(&sandbox_root, preferred_exe);
    }

    if let Some(p) = preferred_exe {
        if p.is_file() {
            return Some(p.to_path_buf());
        }
    }

    let bin_name = if cfg!(target_os = "windows") {
        "agy.exe"
    } else {
        "agy"
    };

    let mut candidates: Vec<PathBuf> = Vec::new();
    #[cfg(target_os = "windows")]
    if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
        candidates.push(
            PathBuf::from(local_app_data)
                .join("agy")
                .join("bin")
                .join(bin_name),
        );
    }
    if let Some(home) = dirs::home_dir() {
        candidates.push(home.join(".gemini").join("bin").join(bin_name));
        candidates.push(home.join(".local").join("bin").join(bin_name));
    }
    #[cfg(not(target_os = "windows"))]
    {
        candidates.push(PathBuf::from("/opt/homebrew/bin/agy"));
        candidates.push(PathBuf::from("/usr/local/bin/agy"));
        candidates.push(PathBuf::from("/usr/bin/agy"));
    }

    if let Some(path_os) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_os) {
            candidates.push(dir.join(bin_name));
        }
    }

    candidates.into_iter().find(|p| p.is_file())
}

/// Spawn `agy server start` (or `agy remote-control start`) with sanitized environment variables,
/// hidden console window, and non-inheritable stdio handles so neither the launcher nor its
/// detached background daemon can inherit `ag-switcher-core`'s stdout/stderr IPC pipes (which
/// would otherwise hang `CoreClient.execJson` on Windows until the 45s timeout).
pub fn spawn_agy_cli_server_start(agy_exe: &Path) -> Result<(), String> {
    spawn_agy_cli_server_start_with_args(agy_exe, &["server", "start"])
}

pub fn spawn_agy_cli_server_start_with_args(
    agy_exe: &Path,
    launch_args: &[&str],
) -> Result<(), String> {
    if !agy_exe.is_file() {
        return Err(format!("agy CLI executable not found at {:?}", agy_exe));
    }
    let effective_args: &[&str] = if launch_args.is_empty() {
        &["server", "start"]
    } else {
        launch_args
    };

    #[cfg(target_os = "windows")]
    {
        run_win32_no_inherit_and_wait(agy_exe, effective_args, 8_000)
    }

    #[cfg(not(target_os = "windows"))]
    {
        use std::process::Stdio;

        let mut cmd = Command::new(agy_exe);
        sanitize_ide_relaunch_env(&mut cmd);
        cmd.args(effective_args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(unix)]
        {
            cmd.process_group(0);
        }

        let mut child = cmd.spawn().map_err(|e| {
            format!(
                "Failed starting agy shared CLI server ({:?}): {}",
                agy_exe, e
            )
        })?;

        let deadline = Instant::now() + Duration::from_secs(8);
        loop {
            match child.try_wait() {
                Ok(Some(status)) => {
                    if !status.success() {
                        return Err(format!(
                            "agy {} exited with non-zero status {:?}",
                            effective_args.join(" "),
                            status.code()
                        ));
                    }
                    return Ok(());
                }
                Ok(None) => {
                    if Instant::now() >= deadline {
                        // The launcher may still be initializing its detached background daemon;
                        // let `wait_for_new_cli_server` poll `cli-server.json` without hanging IPC.
                        return Ok(());
                    }
                    thread::sleep(Duration::from_millis(25));
                }
                Err(e) => {
                    return Err(format!(
                        "Failed waiting for agy {} ({:?}): {}",
                        effective_args.join(" "),
                        agy_exe,
                        e
                    ));
                }
            }
        }
    }
}

pub fn snapshot_client_launch_command_in_snapshot(
    snapshot: &ProcessEntriesSnapshot,
    role: DetectedBinaryRole,
) -> (Option<PathBuf>, Vec<String>) {
    let entries = snapshot.entries();
    for root_pid in find_top_level_client_pids_from_entries(entries, role) {
        if let Some(entry) = entries.iter().find(|e| e.pid == root_pid) {
            let exe = (!entry.exe_path.as_os_str().is_empty()).then(|| entry.exe_path.clone());
            return (exe, extract_safe_profile_relaunch_args(&entry.args));
        }
    }
    (None, Vec::new())
}

pub fn snapshot_client_launch_command(role: DetectedBinaryRole) -> (Option<PathBuf>, Vec<String>) {
    let snapshot = ProcessEntriesSnapshot::capture();
    snapshot_client_launch_command_in_snapshot(&snapshot, role)
}

pub fn locate_default_client_binary_in_snapshot(
    snapshot: Option<&ProcessEntriesSnapshot>,
    role: DetectedBinaryRole,
) -> Option<PathBuf> {
    if crate::sandbox::is_sandboxed() {
        return None;
    }
    let live_exe = match snapshot {
        Some(snap) => snapshot_client_launch_command_in_snapshot(snap, role).0,
        None => snapshot_client_launch_command(role).0,
    };
    if let Some(live_exe) = live_exe {
        if live_exe.exists() {
            return Some(live_exe);
        }
    }

    #[cfg(target_os = "windows")]
    {
        let progs = PathBuf::from(std::env::var("LOCALAPPDATA").ok()?).join("Programs");
        let list = match role {
            DetectedBinaryRole::AntigravityIde => vec![
                progs.join("Antigravity IDE").join("Antigravity IDE.exe"),
                progs.join("antigravity-ide").join("Antigravity IDE.exe"),
            ],
            DetectedBinaryRole::DesktopApp => {
                vec![progs.join("Antigravity").join("Antigravity.exe")]
            }
            _ => Vec::new(),
        };
        list.into_iter().find(|p| p.exists())
    }

    #[cfg(target_os = "macos")]
    {
        let list = match role {
            DetectedBinaryRole::AntigravityIde => {
                vec![PathBuf::from("/Applications/Antigravity IDE.app")]
            }
            DetectedBinaryRole::DesktopApp => {
                vec![PathBuf::from("/Applications/Antigravity.app")]
            }
            _ => Vec::new(),
        };
        list.into_iter().find(|p| p.exists())
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let list = match role {
            DetectedBinaryRole::AntigravityIde => vec![
                PathBuf::from("/usr/bin/antigravity-ide"),
                PathBuf::from("/usr/local/bin/antigravity-ide"),
                PathBuf::from("/usr/share/antigravity-ide/antigravity-ide"),
            ],
            DetectedBinaryRole::DesktopApp => vec![
                PathBuf::from("/usr/bin/antigravity"),
                PathBuf::from("/usr/local/bin/antigravity"),
                PathBuf::from("/usr/share/antigravity/antigravity"),
            ],
            _ => Vec::new(),
        };
        list.into_iter().find(|p| p.exists())
    }
}

pub fn locate_default_client_binary(role: DetectedBinaryRole) -> Option<PathBuf> {
    locate_default_client_binary_in_snapshot(None, role)
}

pub fn compare_version_tuples(left: &str, right: &str) -> Ordering {
    let split_nums = |s: &str| -> Vec<u32> {
        s.split(|c: char| !c.is_ascii_digit())
            .filter(|part| !part.is_empty())
            .filter_map(|part| part.parse::<u32>().ok())
            .collect()
    };
    let a = split_nums(left);
    let b = split_nums(right);
    for idx in 0..a.len().max(b.len()) {
        let av = a.get(idx).copied().unwrap_or(0);
        let bv = b.get(idx).copied().unwrap_or(0);
        if av != bv {
            return av.cmp(&bv);
        }
    }
    Ordering::Equal
}

pub fn query_client_semver_in_snapshot(
    snapshot: Option<&ProcessEntriesSnapshot>,
    role: DetectedBinaryRole,
    preferred_exe: Option<&Path>,
) -> Option<String> {
    let target_exe = preferred_exe
        .map(Path::to_path_buf)
        .or_else(|| locate_default_client_binary_in_snapshot(snapshot, role))?;
    read_binary_version(&target_exe)
}

pub fn query_client_semver(
    role: DetectedBinaryRole,
    preferred_exe: Option<&Path>,
) -> Option<String> {
    query_client_semver_in_snapshot(None, role, preferred_exe)
}

/// Read `"version"` from `<install_dir>/resources/app/package.json` adjacent to `exe_path`
/// (resolving symlinks and supporting both `<install_dir>/<bin>` and `<install_dir>/bin/<bin>`
/// layouts on Linux / Electron installations).
pub(crate) fn read_package_json_version_near_binary(exe_path: &Path) -> Option<String> {
    let resolved = std::fs::canonicalize(exe_path).unwrap_or_else(|_| exe_path.to_path_buf());
    let mut candidate_roots: Vec<PathBuf> = Vec::new();
    if let Some(parent) = resolved.parent() {
        candidate_roots.push(parent.to_path_buf());
        if let Some(grandparent) = parent.parent() {
            candidate_roots.push(grandparent.to_path_buf());
        }
    }
    if resolved != exe_path {
        if let Some(parent) = exe_path.parent() {
            if !candidate_roots.iter().any(|p| p == parent) {
                candidate_roots.push(parent.to_path_buf());
            }
            if let Some(grandparent) = parent.parent() {
                if !candidate_roots.iter().any(|p| p == grandparent) {
                    candidate_roots.push(grandparent.to_path_buf());
                }
            }
        }
    }

    for root in candidate_roots {
        let pkg_path = root.join("resources").join("app").join("package.json");
        let Ok(raw) = std::fs::read_to_string(&pkg_path) else {
            continue;
        };
        let Ok(doc) = serde_json::from_str::<serde_json::Value>(&raw) else {
            continue;
        };
        if let Some(ver) = doc
            .get("version")
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|v| !v.is_empty())
        {
            return Some(ver.to_string());
        }
    }
    None
}

#[cfg(target_os = "windows")]
fn read_binary_version(exe_path: &Path) -> Option<String> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW, VS_FIXEDFILEINFO,
    };

    let wide_path: Vec<u16> = exe_path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut unused_handle = 0u32;
    let blob_len = unsafe { GetFileVersionInfoSizeW(wide_path.as_ptr(), &mut unused_handle) };
    if blob_len == 0 {
        return read_package_json_version_near_binary(exe_path);
    }

    let mut buffer = vec![0u8; blob_len as usize];
    let ok = unsafe {
        GetFileVersionInfoW(
            wide_path.as_ptr(),
            0,
            blob_len,
            buffer.as_mut_ptr() as *mut _,
        )
    };
    if ok == 0 {
        return read_package_json_version_near_binary(exe_path);
    }

    let root_subblock: Vec<u16> = OsStr::new("\\").encode_wide().chain(Some(0)).collect();
    let mut info_ptr: *mut std::ffi::c_void = std::ptr::null_mut();
    let mut info_len = 0u32;
    let q_ok = unsafe {
        VerQueryValueW(
            buffer.as_ptr() as *const _,
            root_subblock.as_ptr(),
            &mut info_ptr,
            &mut info_len,
        )
    };
    if q_ok == 0
        || info_ptr.is_null()
        || (info_len as usize) < std::mem::size_of::<VS_FIXEDFILEINFO>()
    {
        return read_package_json_version_near_binary(exe_path);
    }

    let fixed = unsafe { &*(info_ptr as *const VS_FIXEDFILEINFO) };
    let major = (fixed.dwFileVersionMS >> 16) & 0xffff;
    let minor = fixed.dwFileVersionMS & 0xffff;
    let patch = (fixed.dwFileVersionLS >> 16) & 0xffff;
    Some(format!("{}.{}.{}", major, minor, patch))
}

#[cfg(target_os = "macos")]
fn parse_macos_info_plist_version(plist_text: &str) -> Option<String> {
    let marker = plist_text.find("CFBundleShortVersionString")?;
    let tail = plist_text.get(marker..)?;
    let open = tail.find("<string>")? + "<string>".len();
    let inner = tail.get(open..)?;
    let close = inner.find("</string>")?;
    let trimmed = inner.get(..close)?.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

#[cfg(target_os = "macos")]
fn read_binary_version(exe_path: &Path) -> Option<String> {
    let raw = exe_path.to_string_lossy();
    let bundle_dir = match raw.find(".app") {
        Some(idx) => PathBuf::from(raw.get(..idx + 4)?),
        None => exe_path.to_path_buf(),
    };
    if let Ok(plist_text) = std::fs::read_to_string(bundle_dir.join("Contents/Info.plist")) {
        if let Some(ver) = parse_macos_info_plist_version(&plist_text) {
            return Some(ver);
        }
    }
    read_package_json_version_near_binary(exe_path)
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
fn read_binary_version(exe_path: &Path) -> Option<String> {
    read_package_json_version_near_binary(exe_path)
}

fn collect_descendant_hub_pids_from_entries(
    entries: &[ProcessEntrySnapshot],
    root_pids: &[u32],
) -> Vec<u32> {
    if root_pids.is_empty() {
        return Vec::new();
    }
    let mut visited: HashSet<u32> = root_pids.iter().copied().collect();
    let mut stack = root_pids.to_vec();
    let mut children = Vec::new();

    while let Some(curr) = stack.pop() {
        for entry in entries {
            if entry.ppid == Some(curr) && visited.insert(entry.pid) {
                children.push(entry.pid);
                stack.push(entry.pid);
            }
        }
    }

    let mut hubs: Vec<u32> = children
        .into_iter()
        .filter(|&pid| {
            entries.iter().find(|e| e.pid == pid).is_some_and(|e| {
                let exe = e.exe_path.to_string_lossy();
                is_hub_or_language_server_binary(&e.name, &exe)
            })
        })
        .collect();
    hubs.sort_unstable();
    hubs
}

fn collect_descendant_hub_pids(sys: &System, root_pids: &[u32]) -> Vec<u32> {
    if root_pids.is_empty() {
        return Vec::new();
    }
    let entries: Vec<ProcessEntrySnapshot> = sys
        .processes()
        .iter()
        .map(|(pid, proc_)| ProcessEntrySnapshot {
            pid: pid.as_u32(),
            ppid: proc_.parent().map(|p| p.as_u32()),
            name: proc_.name().to_string_lossy().into_owned(),
            exe_path: proc_.exe().map(Path::to_path_buf).unwrap_or_default(),
            args: Vec::new(),
        })
        .collect();
    collect_descendant_hub_pids_from_entries(&entries, root_pids)
}

pub fn terminate_client_language_servers(role: DetectedBinaryRole) -> Vec<u32> {
    if let Some(sb) = crate::sandbox::read_runtime_state() {
        if matches!(role, DetectedBinaryRole::DesktopApp) && sb.classic_running {
            return if sb.classic_ls_pids.is_empty() {
                vec![99_001]
            } else {
                sb.classic_ls_pids
            };
        }
        return Vec::new();
    }
    let sys = capture_system_full();
    let roots = find_top_level_client_pids(&sys, role);
    let pids = collect_descendant_hub_pids(&sys, &roots);
    let exit_code = if role == DetectedBinaryRole::DesktopApp {
        LS_SELF_RESTART_EXIT_CODE
    } else {
        0
    };
    for &pid in &pids {
        let _ = force_terminate_pid_with_exit_code(pid, exit_code);
    }
    pids
}

pub fn await_language_server_respawn(
    role: DetectedBinaryRole,
    max_wait_secs: u64,
    previous_pids: &[u32],
) -> bool {
    if let Some(sb) = crate::sandbox::read_runtime_state() {
        return matches!(role, DetectedBinaryRole::DesktopApp) && sb.classic_running;
    }
    let deadline = Instant::now() + Duration::from_secs(max_wait_secs);
    while Instant::now() < deadline {
        thread::sleep(Duration::from_millis(120));
        let sys = capture_system_exe_only();
        let roots = find_top_level_client_pids(&sys, role);
        let live = collect_descendant_hub_pids(&sys, &roots);
        if live.iter().any(|p| !previous_pids.contains(p)) {
            return true;
        }
    }
    false
}

pub fn is_ancestor_pid(sys: &System, possible_ancestor: u32, mut leaf_pid: u32) -> bool {
    if possible_ancestor == leaf_pid {
        return true;
    }
    let mut seen = HashSet::new();
    seen.insert(leaf_pid);
    while let Some(proc_) = sys.process(Pid::from_u32(leaf_pid)) {
        let Some(ppid) = proc_.parent().map(|p| p.as_u32()) else {
            break;
        };
        if ppid == possible_ancestor {
            return true;
        }
        if !seen.insert(ppid) {
            break;
        }
        leaf_pid = ppid;
    }
    false
}

fn is_allowed_force_terminate_target(
    name: &str,
    exe_display: &str,
    args: &[String],
    sandboxed: bool,
) -> bool {
    if is_supported_ide_host_executable(name, Path::new(exe_display)) {
        return false;
    }
    if is_hub_or_language_server_binary(name, exe_display) {
        return true;
    }
    sandboxed
        && args
            .iter()
            .any(|a| a == "--ag-fake-hub" || a == "--ag-fake-cli-server")
}

fn should_allow_force_terminate_from_entries_with_sandbox(
    entries: &[ProcessEntrySnapshot],
    target_pid: u32,
    self_pid: u32,
    sandboxed: bool,
) -> bool {
    if target_pid == 0 || target_pid == self_pid {
        return false;
    }

    let lookup = |pid: u32| entries.iter().find(|e| e.pid == pid);
    let mut curr = self_pid;
    let mut seen = HashSet::from([self_pid]);
    while let Some(entry) = lookup(curr) {
        let Some(ppid) = entry.ppid else {
            break;
        };
        if ppid == target_pid {
            return false;
        }
        if !seen.insert(ppid) {
            break;
        }
        curr = ppid;
    }

    let Some(target) = lookup(target_pid) else {
        return false;
    };
    let exe_display = target.exe_path.to_string_lossy();
    is_allowed_force_terminate_target(&target.name, &exe_display, &target.args, sandboxed)
}

/// Pure ancestor & positive hub-binary allowlist check ensuring `force_terminate_pid` NEVER
/// terminates `ag-switcher-core`, any ancestor process in its chain, missing PIDs, IDE hosts,
/// or unrelated processes (only verified `agy` / `language_server` or sandbox fake daemons).
pub fn should_allow_force_terminate_from_entries(
    entries: &[ProcessEntrySnapshot],
    target_pid: u32,
    self_pid: u32,
) -> bool {
    should_allow_force_terminate_from_entries_with_sandbox(
        entries,
        target_pid,
        self_pid,
        crate::sandbox::is_sandboxed(),
    )
}

/// Force-terminate a specific child `agy --hub` / `language_server` process PID without touching
/// IDE windows or any ancestor of the current `ag-switcher-core` process.
pub fn force_terminate_pid(pid: u32) -> bool {
    force_terminate_pid_with_exit_code(pid, 0)
}

/// Force-terminate a specific child hub / `language_server` PID with a custom Win32 exit code
/// (e.g. `LS_SELF_RESTART_EXIT_CODE = 42` for `Antigravity Desktop` `0ms` self-restart).
pub fn force_terminate_pid_with_exit_code(pid: u32, exit_code: u32) -> bool {
    let self_pid = std::process::id();
    if pid == 0 || pid == self_pid {
        return false;
    }

    let sandboxed = crate::sandbox::is_sandboxed();
    let mut sys = capture_system_exe_only();
    if sandboxed {
        sys.refresh_processes_specifics(
            ProcessesToUpdate::Some(&[Pid::from_u32(pid)]),
            ProcessRefreshKind::new()
                .with_exe(UpdateKind::OnlyIfNotSet)
                .with_cmd(UpdateKind::Always),
        );
    }

    if is_ancestor_pid(&sys, pid, self_pid) {
        tracing::warn!(
            pid,
            self_pid,
            "Refusing to force-terminate ancestor process of ag-switcher-core"
        );
        return false;
    }

    let Some(proc_) = sys.process(Pid::from_u32(pid)) else {
        tracing::warn!(
            pid,
            "Refusing to force-terminate missing or already-exited PID"
        );
        return false;
    };
    let proc_name = proc_.name().to_string_lossy();
    let exe_path = proc_.exe().unwrap_or_else(|| Path::new(""));
    let exe_display = exe_path.to_string_lossy();
    let proc_args: Vec<String> = proc_
        .cmd()
        .iter()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    if !is_allowed_force_terminate_target(&proc_name, &exe_display, &proc_args, sandboxed) {
        tracing::warn!(
            pid,
            proc_name = %proc_name,
            "Refusing to force-terminate non-hub/non-language-server process"
        );
        return false;
    }

    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
        use windows_sys::Win32::System::Threading::{
            OpenProcess, TerminateProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE,
            PROCESS_TERMINATE,
        };

        unsafe {
            let handle = OpenProcess(PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, 0, pid);
            if handle.is_null() {
                return Command::new("taskkill")
                    .args(["/F", "/PID", &pid.to_string()])
                    .creation_flags(WIN_CREATE_NO_WINDOW)
                    .output()
                    .is_ok_and(|o| o.status.success());
            }
            let terminated = TerminateProcess(handle, exit_code) != 0;
            if terminated {
                let _ = WaitForSingleObject(handle, 1_500);
            } else {
                let already_exited = WaitForSingleObject(handle, 0) == WAIT_OBJECT_0;
                CloseHandle(handle);
                return already_exited;
            }
            CloseHandle(handle);
            true
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = exit_code;
        terminate_unix_pid_graceful_then_kill(pid)
    }
}

/// Unix (`macOS` / `Linux`) graceful-then-forced termination helper: sends `SIGTERM` first with a
/// bounded `400ms` exit poll (treating `None`, `Zombie`, and `Dead` as exited) so signal traps
/// and sockets/SQLite flush cleanly before escalating to `SIGKILL` (`kill -9`).
/// Callers in production MUST invoke this exclusively through `force_terminate_pid_with_exit_code`
/// after passing its ancestor & positive hub-binary allowlist checks.
#[cfg(not(target_os = "windows"))]
fn terminate_unix_pid_graceful_then_kill(pid: u32) -> bool {
    // Instantiate a fresh `System::new()` on every poll tick: in `sysinfo 0.31.4`, reusing a
    // `System` across `ProcessesToUpdate::Some(&[sys_pid])` sets `remove_processes = false` on
    // macOS and skips `clear_procs()` on Linux (leaving already-reaped PIDs cached indefinitely
    // and preventing macOS `update_process` from refreshing `process_status` to `Zombie`).
    let is_unix_pid_exited = || -> bool {
        let mut check_sys = System::new();
        let sys_pid = Pid::from_u32(pid);
        check_sys.refresh_processes_specifics(
            ProcessesToUpdate::Some(&[sys_pid]),
            ProcessRefreshKind::new(),
        );
        match check_sys.process(sys_pid) {
            None => true,
            Some(p) => matches!(
                p.status(),
                sysinfo::ProcessStatus::Zombie | sysinfo::ProcessStatus::Dead
            ),
        }
    };

    let pid_str = pid.to_string();
    let term_ok = Command::new("kill")
        .args(["-TERM", &pid_str])
        .output()
        .is_ok_and(|o| o.status.success());

    if term_ok {
        let term_deadline = Instant::now() + Duration::from_millis(400);
        while Instant::now() < term_deadline {
            if is_unix_pid_exited() {
                return true;
            }
            thread::sleep(Duration::from_millis(20));
        }
        if is_unix_pid_exited() {
            return true;
        }
    }

    // Process ignored SIGTERM or exceeded the 400ms graceful window -> escalate to SIGKILL.
    let kill_ok = Command::new("kill")
        .args(["-9", &pid_str])
        .output()
        .is_ok_and(|o| o.status.success());
    if !kill_ok {
        return is_unix_pid_exited();
    }

    let kill_deadline = Instant::now() + Duration::from_millis(1_100);
    while Instant::now() < kill_deadline {
        if is_unix_pid_exited() {
            break;
        }
        thread::sleep(Duration::from_millis(20));
    }
    true
}

fn is_stripped_relaunch_env_key(key: &std::ffi::OsStr) -> bool {
    let raw = key.to_string_lossy();
    let upper = raw.to_ascii_uppercase();
    matches!(
        upper.as_str(),
        "ELECTRON_RUN_AS_NODE" | "ELECTRON_NO_ATTACH_CONSOLE" | "CHROME_CRASHPAD_PIPE_NAME"
    ) || upper.starts_with("VSCODE_")
        || upper.starts_with("ANTIGRAVITY_IPC_")
}

pub fn sanitize_ide_relaunch_env(cmd: &mut Command) {
    for (k, _) in std::env::vars_os() {
        if is_stripped_relaunch_env_key(&k) {
            cmd.env_remove(&k);
        }
    }
}

#[cfg(target_os = "windows")]
fn build_sanitized_win32_env_block() -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;

    let mut pairs: Vec<(String, Vec<u16>, Vec<u16>)> = std::env::vars_os()
        .filter(|(k, _)| !k.is_empty() && !is_stripped_relaunch_env_key(k))
        .map(|(k, v)| {
            let sort_key = k.to_string_lossy().to_ascii_uppercase();
            let kw: Vec<u16> = k.encode_wide().filter(|&c| c != 0).collect();
            let vw: Vec<u16> = v.encode_wide().filter(|&c| c != 0).collect();
            (sort_key, kw, vw)
        })
        .filter(|(_, kw, _)| !kw.is_empty())
        .collect();
    pairs.sort_by(|a, b| a.0.cmp(&b.0));

    if pairs.is_empty() {
        return vec![0, 0];
    }

    let mut block = Vec::with_capacity(pairs.len() * 48 + 2);
    for (_, kw, vw) in pairs {
        block.extend_from_slice(&kw);
        block.push(u16::from(b'='));
        block.extend_from_slice(&vw);
        block.push(0);
    }
    block.push(0);
    block
}

pub fn start_executable_detached(exe: &Path, args: &[String]) -> Result<(), String> {
    if !exe.exists() {
        return Err(format!("Executable path does not exist: {:?}", exe));
    }

    #[cfg(target_os = "macos")]
    {
        use std::process::Stdio;

        let raw = exe.to_string_lossy();
        if let Some(idx) = raw.find(".app") {
            let app_bundle = raw.get(..idx + 4).unwrap_or(&raw);
            let mut cmd = Command::new("open");
            sanitize_ide_relaunch_env(&mut cmd);
            cmd.arg("-a").arg(app_bundle);
            if !args.is_empty() {
                cmd.arg("--args").args(args);
            }
            return cmd
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .process_group(0)
                .spawn()
                .map(|_| ())
                .map_err(|e| format!("Failed launching {:?}: {}", exe, e));
        }

        let mut cmd = Command::new(exe);
        sanitize_ide_relaunch_env(&mut cmd);
        if let Some(dir) = exe.parent() {
            cmd.current_dir(dir);
        }
        cmd.args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0)
            .spawn()
            .map(|_| ())
            .map_err(|e| format!("Failed launching {:?}: {}", exe, e))
    }

    #[cfg(target_os = "windows")]
    {
        // Use direct Win32 CreateProcessW with `bInheritHandles = FALSE` and Job-Breakaway so
        // relaunched GUI clients (`Antigravity.exe`, `Code.exe`, `Antigravity IDE.exe`) NEVER
        // inherit `CoreClient.execJson` stdout/stderr pipes (eliminating 45s IPC hangs when
        // Desktop restarts in-place) and never attach to the dying Extension Host Job Object.
        let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
        let env_block = build_sanitized_win32_env_block();
        let work_dir = exe.parent();
        let primary_flags =
            WIN_CREATE_BREAKAWAY_FROM_JOB | WIN_DETACHED_PROCESS | WIN_CREATE_NEW_PROCESS_GROUP;
        match spawn_win32_no_inherit_with_env(
            exe,
            &arg_refs,
            primary_flags,
            Some(&env_block),
            work_dir,
        ) {
            Ok(()) => Ok(()),
            Err(5) => spawn_win32_no_inherit_with_env(
                exe,
                &arg_refs,
                WIN_DETACHED_PROCESS | WIN_CREATE_NEW_PROCESS_GROUP,
                Some(&env_block),
                work_dir,
            )
            .map_err(|code| format!("Failed launching {:?} (Win32 error {})", exe, code)),
            Err(code) => Err(format!("Failed launching {:?} (Win32 error {})", exe, code)),
        }
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        use std::process::Stdio;

        let mut cmd = Command::new(exe);
        sanitize_ide_relaunch_env(&mut cmd);
        if let Some(dir) = exe.parent() {
            cmd.current_dir(dir);
        }
        cmd.args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0)
            .spawn()
            .map(|_| ())
            .map_err(|e| format!("Failed launching {:?}: {}", exe, e))
    }
}

// ---------------------------------------------------------------------------
// Electron Host-Root Resolution & Peer Tree Discovery
// ---------------------------------------------------------------------------

pub fn capture_process_entries_snapshot() -> Vec<ProcessEntrySnapshot> {
    let sys = capture_system_full();
    sys.processes()
        .iter()
        .map(|(pid, proc_)| ProcessEntrySnapshot {
            pid: pid.as_u32(),
            ppid: proc_.parent().map(|p| p.as_u32()),
            name: proc_.name().to_string_lossy().into_owned(),
            exe_path: proc_.exe().map(Path::to_path_buf).unwrap_or_default(),
            args: proc_
                .cmd()
                .iter()
                .skip(1)
                .map(|a| a.to_string_lossy().into_owned())
                .collect(),
        })
        .collect()
}

pub fn app_identity_key(exe_path: &Path) -> Option<String> {
    let raw = exe_path.to_string_lossy();
    let cleaned = raw.strip_suffix(" (deleted)").unwrap_or(&raw).trim();
    if cleaned.is_empty() {
        return None;
    }
    let norm = cleaned.replace('\\', "/").to_ascii_lowercase();
    if let Some(app_idx) = norm.find(".app/") {
        if let Some(prefix) = norm.get(..app_idx + 4) {
            return Some(prefix.to_string());
        }
    }
    Some(norm)
}

pub fn canonical_launch_path(exe_path: &Path) -> PathBuf {
    let raw = exe_path.to_string_lossy();
    let cleaned = raw.strip_suffix(" (deleted)").unwrap_or(&raw).trim();
    let lower = cleaned.to_ascii_lowercase();
    if let Some(app_idx) = lower.find(".app/") {
        if let Some(prefix) = cleaned.get(..app_idx + 4) {
            return PathBuf::from(prefix);
        }
    }
    PathBuf::from(cleaned)
}

pub fn extract_safe_profile_relaunch_args(args: &[String]) -> Vec<String> {
    let mut kept = Vec::new();
    let mut idx = 0usize;
    while idx < args.len() {
        let arg = args[idx].trim();
        let lower = arg.to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "--user-data-dir" | "--extensions-dir" | "--profile"
        ) {
            if let Some(val) = args.get(idx + 1) {
                if !val.trim().is_empty() {
                    kept.push(arg.to_string());
                    kept.push(val.clone());
                }
                idx += 2;
                continue;
            }
        }
        if lower.starts_with("--user-data-dir=")
            || lower.starts_with("--extensions-dir=")
            || lower.starts_with("--profile=")
        {
            kept.push(arg.to_string());
        }
        idx += 1;
    }
    kept
}

pub fn resolve_host_root_from_entries(
    entries: &[ProcessEntrySnapshot],
    start_pid: u32,
) -> Result<ResolvedHostProcess, String> {
    let lookup = |pid: u32| entries.iter().find(|e| e.pid == pid);
    let mut current = lookup(start_pid)
        .ok_or_else(|| format!("Host process PID {} is not running", start_pid))?;
    let base_key = app_identity_key(&current.exe_path)
        .ok_or_else(|| format!("Host process PID {} has no executable path", start_pid))?;

    let mut visited = HashSet::new();
    visited.insert(current.pid);

    while let Some(ppid) = current.ppid {
        if !visited.insert(ppid) {
            break;
        }
        let Some(parent) = lookup(ppid) else {
            break;
        };
        if app_identity_key(&parent.exe_path).as_deref() == Some(base_key.as_str()) {
            current = parent;
        } else {
            break;
        }
    }

    let launch_path = canonical_launch_path(&current.exe_path);
    let exe_str = current.exe_path.to_string_lossy();
    let host_kind = match identify_binary_role(&current.name, &exe_str) {
        DetectedBinaryRole::AntigravityIde => "ide",
        DetectedBinaryRole::DesktopApp => "classic",
        DetectedBinaryRole::SwitcherSidecar | DetectedBinaryRole::Other => "vscode",
    };

    Ok(ResolvedHostProcess {
        root_pid: current.pid,
        host_kind,
        exe_path: launch_path,
        relaunch_args: extract_safe_profile_relaunch_args(&current.args),
    })
}

pub fn resolve_host_root_process(host_pid: u32) -> Result<ResolvedHostProcess, String> {
    let mut sys = capture_system_exe_only();
    let prelim_entries: Vec<ProcessEntrySnapshot> = sys
        .processes()
        .iter()
        .map(|(pid, proc_)| ProcessEntrySnapshot {
            pid: pid.as_u32(),
            ppid: proc_.parent().map(|p| p.as_u32()),
            name: proc_.name().to_string_lossy().into_owned(),
            exe_path: proc_.exe().map(Path::to_path_buf).unwrap_or_default(),
            args: Vec::new(),
        })
        .collect();

    let prelim = resolve_host_root_from_entries(&prelim_entries, host_pid)?;
    if !prelim.exe_path.exists() {
        return Err(format!(
            "Resolved host executable {:?} does not exist on disk",
            prelim.exe_path
        ));
    }

    let root_sys_pid = Pid::from_u32(prelim.root_pid);
    sys.refresh_processes_specifics(
        ProcessesToUpdate::Some(&[root_sys_pid]),
        ProcessRefreshKind::new()
            .with_exe(UpdateKind::OnlyIfNotSet)
            .with_cmd(UpdateKind::Always),
    );
    let root_args: Vec<String> = sys
        .process(root_sys_pid)
        .map(|p| {
            p.cmd()
                .iter()
                .skip(1)
                .map(|a| a.to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();

    let entries: Vec<ProcessEntrySnapshot> = prelim_entries
        .into_iter()
        .map(|mut e| {
            if e.pid == prelim.root_pid {
                e.args.clone_from(&root_args);
            }
            e
        })
        .collect();
    resolve_host_root_from_entries(&entries, host_pid)
}

/// Strictly allowlist known VS Code-family & Antigravity IDE/Desktop binaries so peer IDE
/// reconnect discovery can NEVER target shells (`pwsh`, `cmd`, `bash`, `WindowsTerminal`),
/// browsers, or standalone CLI tools even if an `agy` hub was launched manually inside one.
pub fn is_supported_ide_host_executable(name: &str, exe_path: &Path) -> bool {
    !classify_editor_storage_folders_for_process(name, exe_path).is_empty()
}

/// Classify which `%APPDATA%/<Folder>` / `~/Library/Application Support/<Folder>` / `~/.config/<Folder>`
/// storage directories belong to a running editor executable so `sync_offline_onboarding_stores`
/// never mutates `state.vscdb` while an editor holds it in RAM.
pub fn classify_editor_storage_folders_for_process(
    name: &str,
    exe_path: &Path,
) -> &'static [&'static str] {
    let exe_str = exe_path.to_string_lossy();
    if exe_str.trim().is_empty() || is_hub_or_language_server_binary(name, &exe_str) {
        return &[];
    }

    match identify_binary_role(name, &exe_str) {
        DetectedBinaryRole::SwitcherSidecar => return &[],
        DetectedBinaryRole::AntigravityIde => {
            return &[
                "Antigravity IDE",
                "antigravity-ide",
                "AntigravityIDE",
                "antigravity_ide",
            ];
        }
        DetectedBinaryRole::DesktopApp => return &["Antigravity", "antigravity"],
        DetectedBinaryRole::Other => {}
    }

    let norm = exe_str.replace('\\', "/").to_ascii_lowercase();
    let file_stem = binary_stem_lower(name, exe_path);

    if matches!(file_stem.as_str(), "code - insiders" | "code-insiders")
        || norm.contains("code - insiders")
        || norm.contains("/visual studio code - insiders.app/")
        || norm.contains("/usr/share/code-insiders/")
    {
        &["Code - Insiders"]
    } else if file_stem == "code"
        || norm.contains("microsoft vs code")
        || norm.contains("/visual studio code.app/")
        || norm.contains("/usr/share/code/")
    {
        &["Code"]
    } else if matches!(file_stem.as_str(), "codium" | "vscodium")
        || norm.contains("/vscodium.app/")
        || norm.contains("/usr/share/codium/")
    {
        &["VSCodium"]
    } else if file_stem == "cursor" || norm.contains("/cursor.app/") || norm.contains("/cursor/") {
        &["Cursor"]
    } else if file_stem == "windsurf"
        || norm.contains("/windsurf.app/")
        || norm.contains("/windsurf/")
    {
        &["Windsurf"]
    } else {
        &[]
    }
}

fn has_remote_ide_server_path_marker(raw: &str) -> bool {
    let norm = raw.replace('\\', "/").to_ascii_lowercase();
    const MARKERS: &[&str] = &[
        "/.vscode-server/",
        "/.vscode-server-insiders/",
        "/.antigravity-server/",
        "/.cursor-server/",
        "/.windsurf-server/",
        "/.vscodium-server/",
        "/vscode/vscode-server/",
    ];
    MARKERS.iter().any(|m| norm.contains(m))
}

/// Returns `true` when `entry` is a Remote-SSH, Dev Container, or GitHub Codespaces headless
/// Linux server Extension Host (`node` under `~/.vscode-server`, `~/.antigravity-server`,
/// `~/.cursor-server`, `~/.windsurf-server`, `~/.vscodium-server`, or `/vscode/vscode-server`
/// running with `--type=extensionHost` or `bootstrap-fork`, excluding `ptyHost`, `fileWatcher`,
/// and the shared remote multiplexer `server-main.js`).
pub fn is_remote_ide_extension_host_entry(entry: &ProcessEntrySnapshot) -> bool {
    let stem = binary_stem_lower(&entry.name, &entry.exe_path);
    if stem != "node" {
        return false;
    }

    let exe_str = entry.exe_path.to_string_lossy();
    let in_remote_server_dir = has_remote_ide_server_path_marker(&exe_str)
        || entry
            .args
            .iter()
            .any(|a| !a.trim().starts_with('-') && has_remote_ide_server_path_marker(a));
    if !in_remote_server_dir {
        return false;
    }

    let mut has_ext_host_type = false;
    let mut has_other_type = false;
    let mut has_bootstrap_fork = false;
    let mut has_ext_host_entrypoint = false;

    let mut idx = 0usize;
    while idx < entry.args.len() {
        let lower = entry.args[idx].trim().to_ascii_lowercase();
        if lower == "--type" {
            if let Some(next) = entry.args.get(idx + 1) {
                if next.trim().eq_ignore_ascii_case("extensionhost") {
                    has_ext_host_type = true;
                } else {
                    has_other_type = true;
                }
            }
            idx += 2;
            continue;
        }
        if let Some(ty) = lower.strip_prefix("--type=") {
            if ty == "extensionhost" {
                has_ext_host_type = true;
            } else {
                has_other_type = true;
            }
        } else if !lower.starts_with('-') {
            let norm = lower.replace('\\', "/");
            if norm.ends_with("/bootstrap-fork")
                || norm.ends_with("/bootstrap-fork.js")
                || norm == "bootstrap-fork"
                || norm == "bootstrap-fork.js"
            {
                has_bootstrap_fork = true;
            } else if norm.contains("extensionhostprocess") {
                has_ext_host_entrypoint = true;
            }
        }
        idx += 1;
    }

    has_ext_host_type || (!has_other_type && (has_bootstrap_fork || has_ext_host_entrypoint))
}

/// Returns the set of roaming config folder names belonging to currently running IDE/Desktop
/// processes using a pre-captured `ProcessEntriesSnapshot`, plus whether any editor host is open.
pub fn detect_running_editor_storage_folders_in_snapshot(
    snapshot: &ProcessEntriesSnapshot,
) -> (HashSet<&'static str>, bool) {
    if let Some(st) = crate::sandbox::read_runtime_state() {
        let mut folders = HashSet::new();
        if st.ide_running {
            for alias in [
                "Antigravity IDE",
                "antigravity-ide",
                "AntigravityIDE",
                "antigravity_ide",
                "Code",
                "Code - Insiders",
                "VSCodium",
                "Cursor",
                "Windsurf",
            ] {
                folders.insert(alias);
            }
        }
        if st.classic_running {
            folders.insert("Antigravity");
            folders.insert("antigravity");
        }
        let any_open = !folders.is_empty();
        return (folders, any_open);
    }
    let mut folders = HashSet::new();
    for entry in snapshot.entries() {
        for &folder in classify_editor_storage_folders_for_process(&entry.name, &entry.exe_path) {
            folders.insert(folder);
        }
    }
    let any_open = !folders.is_empty();
    (folders, any_open)
}

/// Returns the set of roaming config folder names belonging to currently running IDE/Desktop
/// processes, plus a boolean indicating whether any supported editor host is open.
pub fn detect_running_editor_storage_folders() -> (HashSet<&'static str>, bool) {
    if let Some(st) = crate::sandbox::read_runtime_state() {
        let empty = ProcessEntriesSnapshot::default();
        let _ = st;
        return detect_running_editor_storage_folders_in_snapshot(&empty);
    }
    let sys = capture_system_exe_only();
    let mut folders = HashSet::new();
    for proc_ in sys.processes().values() {
        let exe_path = proc_.exe().unwrap_or_else(|| Path::new(""));
        for &folder in
            classify_editor_storage_folders_for_process(&proc_.name().to_string_lossy(), exe_path)
        {
            folders.insert(folder);
        }
    }
    let any_open = !folders.is_empty();
    (folders, any_open)
}

/// Walk up parent links from a descendant `agy --hub` process to locate its owning Electron IDE
/// Main Process (`root_pid`), returning `None` if the hub was spawned outside a supported IDE.
pub fn resolve_ide_host_for_descendant_from_entries(
    entries: &[ProcessEntrySnapshot],
    descendant_pid: u32,
) -> Option<ResolvedHostProcess> {
    let lookup = |pid: u32| entries.iter().find(|e| e.pid == pid);
    let mut curr = lookup(descendant_pid)?;
    let mut visited = HashSet::new();
    visited.insert(curr.pid);

    let mut matched_ide_pid = None;
    if is_supported_ide_host_executable(&curr.name, &curr.exe_path) {
        matched_ide_pid = Some(curr.pid);
    } else {
        while let Some(ppid) = curr.ppid {
            if !visited.insert(ppid) {
                break;
            }
            let Some(parent) = lookup(ppid) else {
                break;
            };
            if is_supported_ide_host_executable(&parent.name, &parent.exe_path) {
                matched_ide_pid = Some(parent.pid);
                break;
            }
            curr = parent;
        }
    }

    let ide_pid = matched_ide_pid?;
    let resolved = resolve_host_root_from_entries(entries, ide_pid).ok()?;
    let root_entry = lookup(resolved.root_pid)?;
    if root_entry.args.iter().any(|a| a.starts_with("--type=")) {
        return None;
    }
    Some(resolved)
}

/// Resolve both the top-level host `root_pid` AND the per-window host process PID
/// (`window_host_pid`, e.g. that project window's Electron Extension Host utility process OR
/// Remote-SSH / Dev Container / Codespaces headless server Extension Host `node` process) for a
/// descendant `agy --hub` or Extension Host PID so multiple open windows are partitioned independently.
pub fn resolve_ide_window_host_from_entries(
    entries: &[ProcessEntrySnapshot],
    descendant_pid: u32,
) -> Option<(u32, u32)> {
    let lookup = |pid: u32| entries.iter().find(|e| e.pid == pid);
    let mut curr = lookup(descendant_pid)?;
    let mut visited = HashSet::new();
    visited.insert(curr.pid);

    if is_remote_ide_extension_host_entry(curr) {
        return Some((curr.pid, curr.pid));
    }

    let mut nearest_ide_pid = None;
    if is_supported_ide_host_executable(&curr.name, &curr.exe_path) {
        nearest_ide_pid = Some(curr.pid);
    } else {
        while let Some(ppid) = curr.ppid {
            if !visited.insert(ppid) {
                break;
            }
            let Some(parent) = lookup(ppid) else {
                break;
            };
            if is_remote_ide_extension_host_entry(parent) {
                // Scope each Remote-SSH / DevContainer / Codespaces window strictly to its own
                // Extension Host PID (never grouping sibling remote windows under the shared
                // remote server multiplexer PID).
                return Some((parent.pid, parent.pid));
            }
            if is_supported_ide_host_executable(&parent.name, &parent.exe_path) {
                nearest_ide_pid = Some(parent.pid);
                break;
            }
            curr = parent;
        }
    }

    let window_host_pid = nearest_ide_pid?;
    let resolved = resolve_host_root_from_entries(entries, window_host_pid).ok()?;
    let root_entry = lookup(resolved.root_pid)?;
    if root_entry.args.iter().any(|a| a.starts_with("--type=")) {
        return None;
    }
    Some((resolved.root_pid, window_host_pid))
}

/// Classify a discovered hub process into `IdeWindow` (VS Code, Antigravity IDE, Cursor, Windsurf,
/// VSCodium), `DesktopApp` (standalone `Antigravity Desktop` / `AG App`), or `Standalone`,
/// returning `((root_pid, window_host_pid), host_kind)`.
pub fn classify_hub_host_from_entries(
    entries: &[ProcessEntrySnapshot],
    descendant_pid: u32,
) -> (Option<(u32, u32)>, HubHostKind) {
    if crate::sandbox::is_sandboxed() {
        if let Some(leaf) = entries.iter().find(|e| e.pid == descendant_pid) {
            if leaf.args.iter().any(|a| a == "--ag-fake-hub")
                && leaf.args.iter().any(|a| a == "--ag-fake-desktop-hub")
            {
                let root = leaf.ppid.unwrap_or(leaf.pid);
                return (Some((root, root)), HubHostKind::DesktopApp);
            }
        }
    }

    let Some((root_pid, window_host_pid)) =
        resolve_ide_window_host_from_entries(entries, descendant_pid)
    else {
        return (None, HubHostKind::Standalone);
    };

    let is_desktop = entries.iter().find(|e| e.pid == root_pid).is_some_and(|e| {
        identify_binary_role(&e.name, &e.exe_path.to_string_lossy())
            == DetectedBinaryRole::DesktopApp
    });
    if is_desktop {
        (Some((root_pid, window_host_pid)), HubHostKind::DesktopApp)
    } else {
        (Some((root_pid, window_host_pid)), HubHostKind::IdeWindow)
    }
}

/// Collect `root_pids` plus all transitive child/descendant PIDs from a snapshot table.
pub fn collect_process_tree_pids_from_entries(
    entries: &[ProcessEntrySnapshot],
    root_pids: &[u32],
) -> Vec<u32> {
    let mut visited: HashSet<u32> = root_pids.iter().copied().collect();
    let mut stack: Vec<u32> = root_pids.to_vec();

    while let Some(curr) = stack.pop() {
        for entry in entries {
            if entry.ppid == Some(curr) && visited.insert(entry.pid) {
                stack.push(entry.pid);
            }
        }
    }

    let mut all: Vec<u32> = visited.into_iter().collect();
    all.sort_unstable();
    all
}

/// Collect `root_pids` plus all current descendant PIDs so peer Extension Host processes can
/// match their own `process.pid` against `.reconnect-peers.json` in O(1) without spawning helpers.
pub fn collect_process_tree_pids(root_pids: &[u32]) -> Vec<u32> {
    if root_pids.is_empty() {
        return Vec::new();
    }
    let sys = capture_system_exe_only();
    let entries: Vec<ProcessEntrySnapshot> = sys
        .processes()
        .iter()
        .map(|(pid, proc_)| ProcessEntrySnapshot {
            pid: pid.as_u32(),
            ppid: proc_.parent().map(|p| p.as_u32()),
            name: String::new(),
            exe_path: PathBuf::new(),
            args: Vec::new(),
        })
        .collect();
    collect_process_tree_pids_from_entries(&entries, root_pids)
}

fn portable_file_name(raw: &str) -> &str {
    raw.rsplit(['/', '\\'])
        .find(|seg| !seg.is_empty())
        .unwrap_or(raw)
}

fn portable_file_stem_lower(raw: &str) -> String {
    let fname = portable_file_name(raw);
    match fname.rfind('.') {
        Some(dot) if dot > 0 => fname.get(..dot).unwrap_or(fname).to_ascii_lowercase(),
        _ => fname.to_ascii_lowercase(),
    }
}

fn binary_stem_lower(name: &str, exe_path: &Path) -> String {
    let exe_str = exe_path.to_string_lossy();
    let trimmed_exe = exe_str.trim();
    if !trimmed_exe.is_empty() {
        let stem = portable_file_stem_lower(trimmed_exe);
        if !stem.is_empty() {
            return stem;
        }
    }
    portable_file_stem_lower(name.trim())
}

#[cfg(target_os = "windows")]
fn quote_win32_arg(arg: &std::ffi::OsStr) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;

    let wide: Vec<u16> = arg.encode_wide().collect();
    let needs_quotes = wide.is_empty()
        || wide
            .iter()
            .any(|&c| c == u16::from(b' ') || c == u16::from(b'\t') || c == u16::from(b'"'));
    if !needs_quotes {
        return wide;
    }

    let mut out = Vec::with_capacity(wide.len() + 2);
    out.push(u16::from(b'"'));
    let mut backslashes = 0usize;
    for &c in &wide {
        if c == u16::from(b'\\') {
            backslashes += 1;
        } else if c == u16::from(b'"') {
            out.extend(std::iter::repeat(u16::from(b'\\')).take(backslashes * 2 + 1));
            out.push(u16::from(b'"'));
            backslashes = 0;
        } else {
            out.extend(std::iter::repeat(u16::from(b'\\')).take(backslashes));
            out.push(c);
            backslashes = 0;
        }
    }
    out.extend(std::iter::repeat(u16::from(b'\\')).take(backslashes * 2));
    out.push(u16::from(b'"'));
    out
}

#[cfg(target_os = "windows")]
fn spawn_win32_no_inherit_with_env(
    exe: &Path,
    args: &[&str],
    creation_flags: u32,
    env_block: Option<&[u16]>,
    working_dir: Option<&Path>,
) -> Result<(), u32> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError};
    use windows_sys::Win32::System::Threading::{
        CreateProcessW, PROCESS_INFORMATION, STARTUPINFOW,
    };

    let app_wide: Vec<u16> = exe.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut cmd_wide = quote_win32_arg(exe.as_os_str());
    for a in args {
        cmd_wide.push(u16::from(b' '));
        cmd_wide.extend(quote_win32_arg(OsStr::new(a)));
    }
    cmd_wide.push(0);

    let cwd_wide: Option<Vec<u16>> =
        working_dir.map(|d| d.as_os_str().encode_wide().chain(Some(0)).collect());
    let cwd_ptr = cwd_wide
        .as_ref()
        .map(|v| v.as_ptr())
        .unwrap_or(std::ptr::null());
    let env_ptr = env_block
        .map(|b| b.as_ptr() as *const std::ffi::c_void)
        .unwrap_or(std::ptr::null());

    let mut si: STARTUPINFOW = unsafe { std::mem::zeroed() };
    si.cb = std::mem::size_of::<STARTUPINFOW>() as u32;
    let mut pi: PROCESS_INFORMATION = unsafe { std::mem::zeroed() };

    let ok = unsafe {
        CreateProcessW(
            app_wide.as_ptr(),
            cmd_wide.as_mut_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            0, // bInheritHandles = FALSE
            creation_flags | WIN_CREATE_UNICODE_ENV,
            env_ptr,
            cwd_ptr,
            &si,
            &mut pi,
        )
    };
    if ok == 0 {
        return Err(unsafe { GetLastError() });
    }
    unsafe {
        CloseHandle(pi.hThread);
        CloseHandle(pi.hProcess);
    }
    Ok(())
}

#[cfg(target_os = "windows")]
fn is_win32_batch_script(exe: &Path) -> bool {
    exe.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("cmd") || ext.eq_ignore_ascii_case("bat"))
}

#[cfg(target_os = "windows")]
fn has_unsafe_cmd_metachar(s: &str) -> bool {
    s.chars().any(|c| {
        matches!(
            c,
            '&' | '|' | '<' | '>' | '^' | '%' | '!' | '"' | '\r' | '\n'
        )
    })
}

#[cfg(target_os = "windows")]
fn run_win32_no_inherit_and_wait(exe: &Path, args: &[&str], timeout_ms: u32) -> Result<(), String> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, WAIT_OBJECT_0, WAIT_TIMEOUT};
    use windows_sys::Win32::System::Threading::{
        CreateProcessW, GetExitCodeProcess, WaitForSingleObject, PROCESS_INFORMATION, STARTUPINFOW,
    };

    let (app_path, mut cmd_wide): (PathBuf, Vec<u16>) = if is_win32_batch_script(exe) {
        let exe_str = exe.to_string_lossy();
        if has_unsafe_cmd_metachar(&exe_str) || args.iter().any(|a| has_unsafe_cmd_metachar(a)) {
            return Err(format!(
                "Refusing to execute batch launcher containing cmd.exe metacharacters: {:?}",
                exe
            ));
        }
        let comspec = std::env::var_os("ComSpec")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Windows\System32\cmd.exe"));
        let mut inner = format!("\"{}\"", exe_str);
        for a in args {
            inner.push(' ');
            inner.push_str(a);
        }
        let full_cmd = format!("\"{}\" /d /c \"{}\"", comspec.to_string_lossy(), inner);
        let wide: Vec<u16> = OsStr::new(&full_cmd).encode_wide().chain(Some(0)).collect();
        (comspec, wide)
    } else {
        let mut wide = quote_win32_arg(exe.as_os_str());
        for a in args {
            wide.push(u16::from(b' '));
            wide.extend(quote_win32_arg(OsStr::new(a)));
        }
        wide.push(0);
        (exe.to_path_buf(), wide)
    };

    let app_wide: Vec<u16> = app_path.as_os_str().encode_wide().chain(Some(0)).collect();
    let env_block = build_sanitized_win32_env_block();
    let cwd_wide: Option<Vec<u16>> = exe
        .parent()
        .map(|d| d.as_os_str().encode_wide().chain(Some(0)).collect());
    let cwd_ptr = cwd_wide
        .as_ref()
        .map(|v| v.as_ptr())
        .unwrap_or(std::ptr::null());

    let primary_flags = WIN_CREATE_BREAKAWAY_FROM_JOB
        | WIN_CREATE_NO_WINDOW
        | WIN_CREATE_NEW_PROCESS_GROUP
        | WIN_CREATE_UNICODE_ENV;
    let fallback_flags =
        WIN_CREATE_NO_WINDOW | WIN_CREATE_NEW_PROCESS_GROUP | WIN_CREATE_UNICODE_ENV;

    let mut pi: PROCESS_INFORMATION = unsafe { std::mem::zeroed() };
    let mut spawn_with_flags = |flags: u32| -> Result<(), u32> {
        let mut si: STARTUPINFOW = unsafe { std::mem::zeroed() };
        si.cb = std::mem::size_of::<STARTUPINFOW>() as u32;
        pi = unsafe { std::mem::zeroed() };
        let ok = unsafe {
            CreateProcessW(
                app_wide.as_ptr(),
                cmd_wide.as_mut_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                0, // bInheritHandles = FALSE (prevents background daemon from holding IPC pipes!)
                flags,
                env_block.as_ptr() as *const std::ffi::c_void,
                cwd_ptr,
                &si,
                &mut pi,
            )
        };
        if ok == 0 {
            Err(unsafe { GetLastError() })
        } else {
            Ok(())
        }
    };

    if let Err(code) = spawn_with_flags(primary_flags) {
        if code == 5 {
            spawn_with_flags(fallback_flags).map_err(|err_code| {
                format!(
                    "Failed starting agy shared CLI server ({:?}): Win32 error {}",
                    exe, err_code
                )
            })?;
        } else {
            return Err(format!(
                "Failed starting agy shared CLI server ({:?}): Win32 error {}",
                exe, code
            ));
        }
    }

    let wait_res = unsafe { WaitForSingleObject(pi.hProcess, timeout_ms) };
    let result = if wait_res == WAIT_OBJECT_0 {
        let mut exit_code: u32 = 0;
        let got_code = unsafe { GetExitCodeProcess(pi.hProcess, &mut exit_code) != 0 };
        if got_code && exit_code != 0 {
            Err(format!(
                "agy {} exited with non-zero status Some({})",
                args.join(" "),
                exit_code
            ))
        } else {
            Ok(())
        }
    } else if wait_res == WAIT_TIMEOUT {
        // The launcher may still be initializing its detached background daemon; let
        // `wait_for_new_cli_server` poll `cli-server.json` without hanging Extension Host IPC.
        Ok(())
    } else {
        Err(format!(
            "Failed waiting for agy {} ({:?}): wait status {}",
            args.join(" "),
            exe,
            wait_res
        ))
    };

    unsafe {
        CloseHandle(pi.hThread);
        CloseHandle(pi.hProcess);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn binary_role_classifier_isolates_vscode_from_antigravity_clients() {
        assert_eq!(
            identify_binary_role(
                "Code.exe",
                r"C:\Users\dev\AppData\Local\Programs\Microsoft VS Code\Code.exe"
            ),
            DetectedBinaryRole::Other
        );
        assert_eq!(
            identify_binary_role(
                "Antigravity IDE.exe",
                r"C:\Users\dev\AppData\Local\Programs\Antigravity IDE\Antigravity IDE.exe"
            ),
            DetectedBinaryRole::AntigravityIde
        );
        assert_eq!(
            identify_binary_role(
                "Antigravity.exe",
                r"C:\Users\dev\AppData\Local\Programs\Antigravity\Antigravity.exe"
            ),
            DetectedBinaryRole::DesktopApp
        );
    }

    #[test]
    fn resolves_root_electron_pid_across_utility_children() {
        let table = vec![
            ProcessEntrySnapshot {
                pid: 1000,
                ppid: Some(4),
                name: "Code.exe".into(),
                exe_path: PathBuf::from(r"C:\Program Files\Microsoft VS Code\Code.exe"),
                args: vec!["--profile".into(), "Work".into(), "--reuse-window".into()],
            },
            ProcessEntrySnapshot {
                pid: 2040,
                ppid: Some(1000),
                name: "Code.exe".into(),
                exe_path: PathBuf::from(r"C:\Program Files\Microsoft VS Code\Code.exe"),
                args: vec!["--type=utility".into()],
            },
        ];
        let resolved = resolve_host_root_from_entries(&table, 2040).unwrap();
        assert_eq!(resolved.root_pid, 1000);
        assert_eq!(resolved.host_kind, "vscode");
        assert_eq!(resolved.relaunch_args, vec!["--profile", "Work"]);
    }

    #[test]
    fn resolves_peer_ide_hosts_from_hub_descendants_while_ignoring_terminal_shells() {
        let table = vec![
            // VS Code root + Extension Host + agy --hub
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
            // Antigravity IDE root + Extension Host + agy --hub
            ProcessEntrySnapshot {
                pid: 2000,
                ppid: Some(4),
                name: "Antigravity IDE.exe".into(),
                exe_path: PathBuf::from(
                    r"C:\Users\dev\AppData\Local\Programs\Antigravity IDE\Antigravity IDE.exe",
                ),
                args: vec!["--profile".into(), "Agent".into()],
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
                    r"C:\Users\dev\AppData\Local\Programs\Antigravity IDE\resources\app\extensions\antigravity\bin\agy.exe",
                ),
                args: vec!["--hub".into()],
            },
            // Standalone PowerShell terminal running `agy --hub` manually (MUST NEVER be closed!)
            ProcessEntrySnapshot {
                pid: 3000,
                ppid: Some(4),
                name: "pwsh.exe".into(),
                exe_path: PathBuf::from(r"C:\Program Files\PowerShell\7\pwsh.exe"),
                args: vec![],
            },
            ProcessEntrySnapshot {
                pid: 3099,
                ppid: Some(3000),
                name: "agy.exe".into(),
                exe_path: PathBuf::from(r"C:\Users\dev\bin\agy.exe"),
                args: vec!["--hub".into()],
            },
        ];

        let vscode_host = resolve_ide_host_for_descendant_from_entries(&table, 1099).unwrap();
        assert_eq!(vscode_host.root_pid, 1000);
        assert_eq!(vscode_host.host_kind, "vscode");

        let ag_ide_host = resolve_ide_host_for_descendant_from_entries(&table, 2099).unwrap();
        assert_eq!(ag_ide_host.root_pid, 2000);
        assert_eq!(ag_ide_host.host_kind, "ide");
        assert_eq!(ag_ide_host.relaunch_args, vec!["--profile", "Agent"]);

        assert!(
            resolve_ide_host_for_descendant_from_entries(&table, 3099).is_none(),
            "Terminal shell pwsh.exe must never be classified as an IDE host"
        );

        let tree_pids = collect_process_tree_pids_from_entries(&table, &[2000]);
        assert_eq!(tree_pids, vec![2000, 2050, 2099]);
    }

    #[test]
    fn start_executable_detached_does_not_leak_piped_stdio_handles() {
        use std::process::Stdio;

        if std::env::var_os("AG_TEST_DETACHED_LAUNCH_HELPER").is_some() {
            #[cfg(target_os = "windows")]
            {
                let ping = PathBuf::from(r"C:\Windows\System32\PING.EXE");
                if ping.exists() {
                    start_executable_detached(
                        &ping,
                        &["-n".into(), "8".into(), "127.0.0.1".into()],
                    )
                    .unwrap();
                }
            }
            #[cfg(not(target_os = "windows"))]
            {
                let sleep_bin = PathBuf::from("/bin/sleep");
                if sleep_bin.exists() {
                    start_executable_detached(&sleep_bin, &["6".into()]).unwrap();
                }
            }
            print!("LAUNCH_HELPER_OK");
            return;
        }

        let current_test_bin = std::env::current_exe().unwrap();
        let started = Instant::now();
        let out = Command::new(current_test_bin)
            .args([
                "--exact",
                "targets::runtime_probe::tests::start_executable_detached_does_not_leak_piped_stdio_handles",
                "--nocapture",
            ])
            .env("AG_TEST_DETACHED_LAUNCH_HELPER", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
            .unwrap();

        assert!(out.status.success());
        let stdout_text = String::from_utf8_lossy(&out.stdout);
        assert!(stdout_text.contains("LAUNCH_HELPER_OK"));
        assert!(
            started.elapsed() < Duration::from_secs(4),
            "Piped parent hung for {:?} — start_executable_detached leaked stdio pipe handles!",
            started.elapsed()
        );
    }

    #[test]
    fn force_terminate_guard_protects_self_ancestors_and_ide_hosts_while_allowing_child_hubs() {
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
                pid: 1200,
                ppid: Some(1050),
                name: "ag-switcher-core.exe".into(),
                exe_path: PathBuf::from(r"C:\Users\dev\ag-switcher-core.exe"),
                args: vec!["--json".into(), "switch".into()],
            },
        ];

        assert!(!should_allow_force_terminate_from_entries(
            &entries, 0, 1200
        ));
        assert!(!should_allow_force_terminate_from_entries(
            &entries, 1200, 1200
        ));
        assert!(!should_allow_force_terminate_from_entries(
            &entries, 1050, 1200
        ));
        assert!(!should_allow_force_terminate_from_entries(
            &entries, 1000, 1200
        ));
        assert!(should_allow_force_terminate_from_entries(
            &entries, 1099, 1200
        ));
        assert!(!force_terminate_pid(0));
        assert!(!force_terminate_pid(std::process::id()));
    }

    #[test]
    fn classify_agy_cli_args_and_hub_host_kind_cover_all_topologies() {
        // 1. IDE & Desktop Hub daemons
        assert_eq!(
            classify_agy_cli_args(&["--hub".into(), "--hub-port=51393".into()], false, false),
            AgyProcessRole::IdeOrDesktopHub
        );
        assert_eq!(
            classify_agy_cli_args(
                &[
                    "--standalone".into(),
                    "--subclient_type".into(),
                    "hub".into()
                ],
                false,
                false
            ),
            AgyProcessRole::IdeOrDesktopHub
        );

        // 2. Shared CLI Server daemon & management commands
        assert_eq!(
            classify_agy_cli_args(
                &[
                    "--log-file=C:\\Users\\dev\\.gemini\\antigravity-cli\\daemon\\cli-server.log"
                        .into(),
                    "server".into(),
                    "run".into()
                ],
                true,
                true
            ),
            AgyProcessRole::CliSharedServerDaemon
        );
        assert_eq!(
            classify_agy_cli_args(&["server".into(), "status".into()], false, false),
            AgyProcessRole::CliManagementCommand
        );

        // 3. Shared-server-attached TUI clients vs standalone `--no-server` / embedded sessions
        assert_eq!(
            classify_agy_cli_args(&[], true, true),
            AgyProcessRole::CliSharedServerClient
        );
        assert_eq!(
            classify_agy_cli_args(&["--server".into()], true, false),
            AgyProcessRole::CliSharedServerClient
        );
        assert_eq!(
            classify_agy_cli_args(&["agentview".into()], true, false),
            AgyProcessRole::CliSharedServerClient
        );
        assert_eq!(
            classify_agy_cli_args(&["--no-server".into()], true, true),
            AgyProcessRole::CliStandaloneEmbedded
        );
        assert_eq!(
            classify_agy_cli_args(&[], false, true),
            AgyProcessRole::CliStandaloneEmbedded
        );
        assert_eq!(
            classify_agy_cli_args(&[], true, false),
            AgyProcessRole::CliStandaloneEmbedded
        );

        // 4. `classify_hub_host_from_entries`: VS Code (`IdeWindow`) vs AG App (`DesktopApp`) vs Shell (`Standalone`)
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
            ProcessEntrySnapshot {
                pid: 5000,
                ppid: Some(4),
                name: "pwsh.exe".into(),
                exe_path: PathBuf::from(r"C:\Program Files\PowerShell\7\pwsh.exe"),
                args: vec![],
            },
            ProcessEntrySnapshot {
                pid: 5099,
                ppid: Some(5000),
                name: "agy.exe".into(),
                exe_path: PathBuf::from(r"C:\Users\dev\agy.exe"),
                args: vec!["--hub".into()],
            },
        ];

        assert_eq!(
            classify_hub_host_from_entries(&entries, 1099),
            (Some((1000, 1000)), HubHostKind::IdeWindow)
        );
        assert_eq!(
            classify_hub_host_from_entries(&entries, 4099),
            (Some((4000, 4000)), HubHostKind::DesktopApp)
        );
        assert_eq!(
            classify_hub_host_from_entries(&entries, 5099),
            (None, HubHostKind::Standalone)
        );
    }

    #[test]
    fn sandbox_agy_cli_binary_resolution_rejects_external_and_missing_paths() {
        let sandbox = tempfile::TempDir::new().unwrap();
        let outside = tempfile::TempDir::new().unwrap();

        let inside_bin = sandbox.path().join("bin").join("fake-agy.cmd");
        std::fs::create_dir_all(inside_bin.parent().unwrap()).unwrap();
        std::fs::write(&inside_bin, "@echo off\r\n").unwrap();

        let outside_bin = outside.path().join("host-agy.exe");
        std::fs::write(&outside_bin, "host").unwrap();

        assert_eq!(
            resolve_sandboxed_agy_cli_binary(sandbox.path(), Some(&inside_bin)),
            Some(inside_bin.clone())
        );
        assert_eq!(
            resolve_sandboxed_agy_cli_binary(sandbox.path(), Some(&outside_bin)),
            None
        );
        assert_eq!(resolve_sandboxed_agy_cli_binary(sandbox.path(), None), None);
    }

    #[test]
    fn spawn_agy_cli_server_start_runs_launcher_with_zero_handle_inheritance_and_checks_exit_code()
    {
        let tmp = tempfile::TempDir::new().unwrap();
        let marker = tmp.path().join("spawned.txt");

        #[cfg(target_os = "windows")]
        let (ok_launcher, fail_launcher) = {
            let ok = tmp.path().join("ok-launcher.cmd");
            let fail = tmp.path().join("fail-launcher.cmd");
            std::fs::write(
                &ok,
                format!(
                    "@echo off\r\necho %1-%2>\"{}\"\r\nexit /b 0\r\n",
                    marker.display()
                ),
            )
            .unwrap();
            std::fs::write(&fail, "@echo off\r\nexit /b 7\r\n").unwrap();
            (ok, fail)
        };

        #[cfg(not(target_os = "windows"))]
        let (ok_launcher, fail_launcher) = {
            use std::os::unix::fs::PermissionsExt;
            let ok = tmp.path().join("ok-launcher.sh");
            let fail = tmp.path().join("fail-launcher.sh");
            std::fs::write(
                &ok,
                format!(
                    "#!/bin/sh\necho \"$1-$2\" > \"{}\"\nexit 0\n",
                    marker.display()
                ),
            )
            .unwrap();
            std::fs::write(&fail, "#!/bin/sh\nexit 7\n").unwrap();
            std::fs::set_permissions(&ok, std::fs::Permissions::from_mode(0o755)).unwrap();
            std::fs::set_permissions(&fail, std::fs::Permissions::from_mode(0o755)).unwrap();
            (ok, fail)
        };

        spawn_agy_cli_server_start(&ok_launcher).expect("valid launcher should succeed");
        let recorded = std::fs::read_to_string(&marker).unwrap();
        assert_eq!(recorded.trim(), "server-start");

        let err = spawn_agy_cli_server_start(&fail_launcher).unwrap_err();
        assert!(
            err.contains("non-zero status"),
            "unexpected error for failing launcher: {}",
            err
        );
    }

    #[test]
    fn classify_agy_cli_args_resists_no_server_bypass_and_prompt_substring_spoofing() {
        // 1. `--no-server` / `--no-server=true` ALWAYS wins over hub/server/help tokens
        assert_eq!(
            classify_agy_cli_args(
                &[
                    "--no-server".into(),
                    "--hub".into(),
                    "--prompt".into(),
                    "debug language_server".into()
                ],
                true,
                true
            ),
            AgyProcessRole::CliStandaloneEmbedded
        );
        assert_eq!(
            classify_agy_cli_args(
                &["--no-server=true".into(), "-h".into(), "server".into()],
                true,
                true
            ),
            AgyProcessRole::CliStandaloneEmbedded
        );

        // 2. Prompt text mentioning `language_server`, `--hub`, `-h`, or trailing `server`
        //    must NEVER exempt a standalone session!
        assert_eq!(
            classify_agy_cli_args(
                &["--prompt".into(), "fix language_server crash".into()],
                false,
                false
            ),
            AgyProcessRole::CliStandaloneEmbedded
        );
        assert_eq!(
            classify_agy_cli_args(
                &["explain".into(), "language_server".into(), "server".into()],
                false,
                false
            ),
            AgyProcessRole::CliStandaloneEmbedded
        );
        assert_eq!(
            classify_agy_cli_args(
                &["run".into(), "--".into(), "--hub".into(), "server".into()],
                false,
                false
            ),
            AgyProcessRole::CliStandaloneEmbedded
        );
        assert_eq!(
            classify_agy_cli_args(
                &["ask".into(), "how to start server run".into()],
                false,
                false
            ),
            AgyProcessRole::CliStandaloneEmbedded
        );
        assert_eq!(
            classify_agy_cli_args(&["chat".into(), "-h".into()], false, false),
            AgyProcessRole::CliStandaloneEmbedded
        );

        // 3. Legitimate positional `server` subcommand still recognized even after flags
        assert_eq!(
            classify_agy_cli_args(
                &["--verbose".into(), "server".into(), "run".into()],
                false,
                false
            ),
            AgyProcessRole::CliSharedServerDaemon
        );
        assert_eq!(
            classify_agy_cli_args(
                &["--verbose".into(), "server".into(), "restart".into()],
                false,
                false
            ),
            AgyProcessRole::CliManagementCommand
        );
        assert_eq!(
            classify_agy_cli_args(&["language_server".into()], false, false),
            AgyProcessRole::IdeOrDesktopHub
        );
    }

    #[test]
    fn identify_binary_role_excludes_bundled_hubs_and_crashpad_so_descendant_hub_scan_finds_them() {
        // Bundled `agy.exe`, macOS `language_server_darwin_arm64`, and crashpad helpers MUST be Other
        assert_eq!(
            identify_binary_role(
                "agy.exe",
                r"C:\Users\dev\AppData\Local\Programs\Antigravity IDE\resources\app\extensions\antigravity\bin\agy.exe"
            ),
            DetectedBinaryRole::Other
        );
        assert_eq!(
            identify_binary_role(
                "language_server_darwin_arm64",
                "/Applications/Antigravity.app/Contents/Resources/app/extensions/antigravity/bin/language_server_darwin_arm64"
            ),
            DetectedBinaryRole::Other
        );
        assert_eq!(
            identify_binary_role(
                "chrome_crashpad_handler.exe",
                r"C:\Users\dev\AppData\Local\Programs\Antigravity IDE\chrome_crashpad_handler.exe"
            ),
            DetectedBinaryRole::Other
        );
        assert_eq!(
            identify_binary_role(
                "crashpad_handler",
                "/Applications/Antigravity.app/Contents/Frameworks/crashpad_handler"
            ),
            DetectedBinaryRole::Other
        );

        // Verify `find_top_level_client_pids_from_entries` + `collect_descendant_hub_pids_from_entries`
        // identifies only the IDE/Desktop root and collects bundled hub descendants.
        let entries = vec![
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
                pid: 2010,
                ppid: Some(2000),
                name: "chrome_crashpad_handler.exe".into(),
                exe_path: PathBuf::from(
                    r"C:\Users\dev\AppData\Local\Programs\Antigravity IDE\chrome_crashpad_handler.exe",
                ),
                args: vec![],
            },
            ProcessEntrySnapshot {
                pid: 2050,
                ppid: Some(2000),
                name: "agy.exe".into(),
                exe_path: PathBuf::from(
                    r"C:\Users\dev\AppData\Local\Programs\Antigravity IDE\resources\app\extensions\antigravity\bin\agy.exe",
                ),
                args: vec!["--hub".into()],
            },
            ProcessEntrySnapshot {
                pid: 3000,
                ppid: Some(1),
                name: "Antigravity".into(),
                exe_path: PathBuf::from("/Applications/Antigravity.app/Contents/MacOS/Antigravity"),
                args: vec![],
            },
            ProcessEntrySnapshot {
                pid: 3050,
                ppid: Some(3000),
                name: "language_server_darwin_arm64".into(),
                exe_path: PathBuf::from(
                    "/Applications/Antigravity.app/Contents/Resources/app/bin/language_server_darwin_arm64",
                ),
                args: vec!["--standalone".into()],
            },
        ];

        let ide_roots =
            find_top_level_client_pids_from_entries(&entries, DetectedBinaryRole::AntigravityIde);
        assert_eq!(ide_roots, vec![2000]);
        assert_eq!(
            collect_descendant_hub_pids_from_entries(&entries, &ide_roots),
            vec![2050]
        );

        let desktop_roots =
            find_top_level_client_pids_from_entries(&entries, DetectedBinaryRole::DesktopApp);
        assert_eq!(desktop_roots, vec![3000]);
        assert_eq!(
            collect_descendant_hub_pids_from_entries(&entries, &desktop_roots),
            vec![3050]
        );
    }

    #[test]
    fn force_terminate_requires_positive_hub_binary_or_sandbox_fake_daemon_match() {
        let entries = vec![
            ProcessEntrySnapshot {
                pid: 1200,
                ppid: Some(1000),
                name: "ag-switcher-core.exe".into(),
                exe_path: PathBuf::from(r"C:\bin\ag-switcher-core.exe"),
                args: vec![],
            },
            ProcessEntrySnapshot {
                pid: 2001,
                ppid: Some(4),
                name: "notepad.exe".into(),
                exe_path: PathBuf::from(r"C:\Windows\System32\notepad.exe"),
                args: vec![],
            },
            ProcessEntrySnapshot {
                pid: 2002,
                ppid: Some(4),
                name: "node.exe".into(),
                exe_path: PathBuf::from(r"C:\Program Files\nodejs\node.exe"),
                args: vec!["fake-agy-hub.mjs".into(), "--ag-fake-hub".into()],
            },
            ProcessEntrySnapshot {
                pid: 2003,
                ppid: Some(4),
                name: "node.exe".into(),
                exe_path: PathBuf::from(r"C:\Program Files\nodejs\node.exe"),
                args: vec!["fake-cli-server.mjs".into(), "--ag-fake-cli-server".into()],
            },
            ProcessEntrySnapshot {
                pid: 2004,
                ppid: Some(4),
                name: "language_server_windows_x64.exe".into(),
                exe_path: PathBuf::from(r"C:\Antigravity\bin\language_server_windows_x64.exe"),
                args: vec![],
            },
        ];

        // Missing PID and unrelated processes (notepad, non-sandbox node) MUST be rejected!
        assert!(!should_allow_force_terminate_from_entries_with_sandbox(
            &entries, 9999, 1200, false
        ));
        assert!(!should_allow_force_terminate_from_entries_with_sandbox(
            &entries, 2001, 1200, false
        ));
        assert!(!should_allow_force_terminate_from_entries_with_sandbox(
            &entries, 2002, 1200, false
        ));
        assert!(!should_allow_force_terminate_from_entries_with_sandbox(
            &entries, 2003, 1200, false
        ));

        // Real language_server allowed everywhere; sandbox fake daemons allowed ONLY when sandboxed.
        assert!(should_allow_force_terminate_from_entries_with_sandbox(
            &entries, 2004, 1200, false
        ));
        assert!(should_allow_force_terminate_from_entries_with_sandbox(
            &entries, 2002, 1200, true
        ));
        assert!(should_allow_force_terminate_from_entries_with_sandbox(
            &entries, 2003, 1200, true
        ));
        // Non-existent live PID returns false cleanly without invoking kill/taskkill.
        assert!(!force_terminate_pid(u32::MAX));
    }

    #[test]
    fn process_entries_snapshot_shares_state_and_targeted_pid_refresh_finds_self() {
        let entries = vec![
            ProcessEntrySnapshot {
                pid: 1000,
                ppid: Some(4),
                name: "Antigravity IDE.exe".into(),
                exe_path: PathBuf::from(
                    r"C:\Users\dev\AppData\Local\Programs\Antigravity IDE\Antigravity IDE.exe",
                ),
                args: vec!["--profile".into(), "Work".into()],
            },
            ProcessEntrySnapshot {
                pid: 1010,
                ppid: Some(1000),
                name: "Antigravity IDE.exe".into(),
                exe_path: PathBuf::from(
                    r"C:\Users\dev\AppData\Local\Programs\Antigravity IDE\Antigravity IDE.exe",
                ),
                args: vec!["--type=renderer".into()],
            },
            ProcessEntrySnapshot {
                pid: 2000,
                ppid: Some(4),
                name: "Code.exe".into(),
                exe_path: PathBuf::from(r"C:\Program Files\Microsoft VS Code\Code.exe"),
                args: vec![],
            },
        ];
        let snap = ProcessEntriesSnapshot::from_entries(entries);
        assert!(is_client_running_in_snapshot(
            &snap,
            DetectedBinaryRole::AntigravityIde
        ));
        assert!(!is_client_running_in_snapshot(
            &snap,
            DetectedBinaryRole::DesktopApp
        ));
        let (exe, relaunch) =
            snapshot_client_launch_command_in_snapshot(&snap, DetectedBinaryRole::AntigravityIde);
        assert!(exe
            .as_deref()
            .and_then(|p| p.to_str())
            .is_some_and(|s| s.ends_with("Antigravity IDE.exe")));
        assert_eq!(relaunch, vec!["--profile", "Work"]);

        let (folders, any_open) = detect_running_editor_storage_folders_in_snapshot(&snap);
        assert!(any_open);
        assert!(folders.contains("Antigravity IDE"));
        assert!(folders.contains("Code"));
        assert!(!folders.contains("Antigravity"));

        // Targeted PID refresh finds the live current test process without scanning the full OS.
        let self_pid = std::process::id();
        let targeted = refresh_targeted_pids(&[self_pid]);
        assert!(
            targeted.process(Pid::from_u32(self_pid)).is_some(),
            "ProcessesToUpdate::Some must resolve live self PID"
        );
        let missing = refresh_targeted_pids(&[0, u32::MAX]);
        assert!(missing.process(Pid::from_u32(u32::MAX)).is_none());
    }

    #[test]
    fn classify_agy_cli_args_remote_control_parity_and_fail_closed_boundaries() {
        // Managed `agy remote-control` daemon variants
        for daemon_args in [
            vec!["remote-control".to_string(), "start".to_string()],
            vec!["remote-control".to_string(), "run".to_string()],
            vec!["remote-control".to_string(), "serve".to_string()],
            vec!["remote-control".to_string()],
            vec![
                "--port".to_string(),
                "8080".to_string(),
                "remote-control".to_string(),
                "start".to_string(),
            ],
            vec![
                "remote-control".to_string(),
                "--port".to_string(),
                "8080".to_string(),
                "start".to_string(),
            ],
        ] {
            assert_eq!(
                classify_agy_cli_args(&daemon_args, false, false),
                AgyProcessRole::CliSharedServerDaemon,
                "Expected CliSharedServerDaemon for {:?}",
                daemon_args
            );
        }

        // One-shot `agy remote-control` management commands
        for mgmt_args in [
            vec!["remote-control".to_string(), "stop".to_string()],
            vec!["remote-control".to_string(), "status".to_string()],
            vec!["remote-control".to_string(), "restart".to_string()],
        ] {
            assert_eq!(
                classify_agy_cli_args(&mgmt_args, false, false),
                AgyProcessRole::CliManagementCommand,
                "Expected CliManagementCommand for {:?}",
                mgmt_args
            );
        }

        // Fail-closed: `--no-server`, prompts, and `--` trailing args MUST remain standalone!
        for standalone_args in [
            vec![
                "--no-server".to_string(),
                "remote-control".to_string(),
                "start".to_string(),
            ],
            vec!["--prompt".to_string(), "remote-control start".to_string()],
            vec![
                "ask".to_string(),
                "remote-control".to_string(),
                "start".to_string(),
            ],
            vec![
                "run".to_string(),
                "--".to_string(),
                "remote-control".to_string(),
                "start".to_string(),
            ],
            vec!["remote-control".to_string(), "unknown-subcmd".to_string()],
        ] {
            assert_eq!(
                classify_agy_cli_args(&standalone_args, false, false),
                AgyProcessRole::CliStandaloneEmbedded,
                "Expected fail-closed CliStandaloneEmbedded for {:?}",
                standalone_args
            );
        }
    }

    #[test]
    fn spawn_agy_cli_server_start_with_args_passes_remote_control_start() {
        let tmp = tempfile::TempDir::new().unwrap();
        let marker = tmp.path().join("rc-spawned.txt");

        #[cfg(target_os = "windows")]
        let launcher = {
            let p = tmp.path().join("rc-launcher.cmd");
            std::fs::write(
                &p,
                format!(
                    "@echo off\r\necho %1-%2>\"{}\"\r\nexit /b 0\r\n",
                    marker.display()
                ),
            )
            .unwrap();
            p
        };

        #[cfg(not(target_os = "windows"))]
        let launcher = {
            use std::os::unix::fs::PermissionsExt;
            let p = tmp.path().join("rc-launcher.sh");
            std::fs::write(
                &p,
                format!(
                    "#!/bin/sh\necho \"$1-$2\" > \"{}\"\nexit 0\n",
                    marker.display()
                ),
            )
            .unwrap();
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
            p
        };

        spawn_agy_cli_server_start_with_args(&launcher, &["remote-control", "start"])
            .expect("remote-control launcher should succeed");
        assert_eq!(
            std::fs::read_to_string(&marker).unwrap().trim(),
            "remote-control-start"
        );
    }

    #[test]
    fn remote_ssh_devcontainer_and_codespaces_extension_hosts_partition_per_window() {
        let entries = vec![
            // Shared VS Code Remote-SSH multiplexer (`server-main.js` — MUST NOT be window host!)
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
                    "--host=127.0.0.1".into(),
                ],
            },
            // Remote Window 1 Extension Host (`--type=extensionHost`) + child `agy --hub`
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
            // Remote Window 2 Extension Host (Codespaces `/vscode/vscode-server`, `bootstrap-fork`)
            // parenting `agy --hub` via intermediate shell
            ProcessEntrySnapshot {
                pid: 202,
                ppid: Some(100),
                name: "node".into(),
                exe_path: PathBuf::from("/vscode/vscode-server/bin/linux-x64/commit1/node"),
                args: vec!["/vscode/vscode-server/bin/linux-x64/commit1/out/bootstrap-fork".into()],
            },
            ProcessEntrySnapshot {
                pid: 250,
                ppid: Some(202),
                name: "sh".into(),
                exe_path: PathBuf::from("/bin/sh"),
                args: vec!["-c".into(), "agy --hub".into()],
            },
            ProcessEntrySnapshot {
                pid: 302,
                ppid: Some(250),
                name: "agy".into(),
                exe_path: PathBuf::from("/home/dev/.gemini/bin/agy"),
                args: vec!["--hub".into()],
            },
            // Antigravity Remote Server launched via system `/usr/bin/node`
            ProcessEntrySnapshot {
                pid: 203,
                ppid: Some(1),
                name: "node".into(),
                exe_path: PathBuf::from("/usr/bin/node"),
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
            // Remote `ptyHost` & `fileWatcher` helpers MUST NOT be classified as IDE window hosts!
            ProcessEntrySnapshot {
                pid: 204,
                ppid: Some(100),
                name: "node".into(),
                exe_path: PathBuf::from(
                    "/home/dev/.vscode-server/cli/servers/Stable-abc/server/node",
                ),
                args: vec![
                    "/home/dev/.vscode-server/cli/servers/Stable-abc/server/out/bootstrap-fork"
                        .into(),
                    "--type=ptyHost".into(),
                ],
            },
            ProcessEntrySnapshot {
                pid: 304,
                ppid: Some(204),
                name: "agy".into(),
                exe_path: PathBuf::from("/home/dev/.gemini/bin/agy"),
                args: vec!["--hub".into()],
            },
            // Unrelated user `node` script outside remote server directories
            ProcessEntrySnapshot {
                pid: 205,
                ppid: Some(1),
                name: "node".into(),
                exe_path: PathBuf::from("/usr/bin/node"),
                args: vec!["/srv/myapp/server.js".into(), "--type=extensionHost".into()],
            },
            ProcessEntrySnapshot {
                pid: 305,
                ppid: Some(205),
                name: "agy".into(),
                exe_path: PathBuf::from("/home/dev/.gemini/bin/agy"),
                args: vec!["--hub".into()],
            },
        ];

        assert_eq!(
            classify_hub_host_from_entries(&entries, 301),
            (Some((201, 201)), HubHostKind::IdeWindow)
        );
        assert_eq!(
            classify_hub_host_from_entries(&entries, 302),
            (Some((202, 202)), HubHostKind::IdeWindow)
        );
        assert_eq!(
            classify_hub_host_from_entries(&entries, 303),
            (Some((203, 203)), HubHostKind::IdeWindow)
        );
        assert_eq!(
            classify_hub_host_from_entries(&entries, 304),
            (None, HubHostKind::Standalone),
            "ptyHost terminal child hub must remain Standalone"
        );
        assert_eq!(
            classify_hub_host_from_entries(&entries, 305),
            (None, HubHostKind::Standalone),
            "Non-remote user node process must remain Standalone"
        );

        // Forks (`cursor`, `windsurf`, `vscodium`) also classify cleanly
        for dir in [
            "/home/dev/.cursor-server/bin/c1/node",
            "/home/dev/.windsurf-server/bin/w1/node",
            "/home/dev/.vscodium-server/bin/v1/node",
        ] {
            let entry = ProcessEntrySnapshot {
                pid: 900,
                ppid: Some(1),
                name: "node".into(),
                exe_path: PathBuf::from(dir),
                args: vec!["--type=extensionHost".into()],
            };
            assert!(
                is_remote_ide_extension_host_entry(&entry),
                "Expected remote Extension Host match for {}",
                dir
            );
        }
    }

    #[test]
    fn read_package_json_version_near_binary_supports_direct_bin_subdir_and_corrupt_files() {
        let tmp = tempfile::TempDir::new().unwrap();

        // 1. Direct `<install>/antigravity` + `<install>/resources/app/package.json`
        let direct_install = tmp.path().join("direct-install");
        let direct_bin = direct_install.join("antigravity");
        let direct_pkg = direct_install
            .join("resources")
            .join("app")
            .join("package.json");
        std::fs::create_dir_all(direct_pkg.parent().unwrap()).unwrap();
        std::fs::write(&direct_bin, "elf").unwrap();
        std::fs::write(&direct_pkg, r#"{"name":"antigravity","version":"2.44.1"}"#).unwrap();
        assert_eq!(
            read_package_json_version_near_binary(&direct_bin).as_deref(),
            Some("2.44.1")
        );

        // 2. Wrapper layout `<install>/bin/antigravity` + `<install>/resources/app/package.json`
        let bin_install = tmp.path().join("wrapper-install");
        let bin_exe = bin_install.join("bin").join("antigravity");
        let bin_pkg = bin_install
            .join("resources")
            .join("app")
            .join("package.json");
        std::fs::create_dir_all(bin_exe.parent().unwrap()).unwrap();
        std::fs::create_dir_all(bin_pkg.parent().unwrap()).unwrap();
        std::fs::write(&bin_exe, "sh").unwrap();
        std::fs::write(&bin_pkg, r#"{"version":"  2.45.3  "}"#).unwrap();
        assert_eq!(
            read_package_json_version_near_binary(&bin_exe).as_deref(),
            Some("2.45.3")
        );

        // 3. Corrupt JSON / missing version -> None
        let bad_install = tmp.path().join("bad-install");
        let bad_bin = bad_install.join("antigravity");
        let bad_pkg = bad_install
            .join("resources")
            .join("app")
            .join("package.json");
        std::fs::create_dir_all(bad_pkg.parent().unwrap()).unwrap();
        std::fs::write(&bad_bin, "elf").unwrap();
        std::fs::write(&bad_pkg, "{not-valid-json").unwrap();
        assert_eq!(read_package_json_version_near_binary(&bad_bin), None);

        std::fs::write(&bad_pkg, r#"{"version":"   "}"#).unwrap();
        assert_eq!(read_package_json_version_near_binary(&bad_bin), None);

        #[cfg(unix)]
        {
            let link_dir = tmp.path().join("usr_bin");
            std::fs::create_dir_all(&link_dir).unwrap();
            let symlink = link_dir.join("antigravity");
            std::os::unix::fs::symlink(&direct_bin, &symlink).unwrap();
            assert_eq!(
                read_package_json_version_near_binary(&symlink).as_deref(),
                Some("2.44.1")
            );
        }
    }

    #[cfg(not(target_os = "windows"))]
    #[test]
    fn unix_force_terminate_delivers_sigterm_first_and_escalates_to_sigkill_within_budget() {
        use std::process::{Child, Stdio};

        // RAII guard ensures spawned test children are always killed & reaped even on panic.
        struct ChildCleanupGuard(Option<Child>);
        impl Drop for ChildCleanupGuard {
            fn drop(&mut self) {
                if let Some(mut child) = self.0.take() {
                    let _ = child.kill();
                    let _ = child.wait();
                }
            }
        }

        let tmp = tempfile::TempDir::new().unwrap();
        let marker = tmp.path().join("sigterm_seen.txt");

        // 1. Cooperative child trapping SIGTERM -> exits cleanly well inside the 400ms window
        //    (invoking `terminate_unix_pid_graceful_then_kill` directly avoids BSD/macOS shebang
        //    `proc_pidpath` resolving `#!/bin/sh` scripts to `/bin/sh`, while allowlist tests
        //    separately verify `force_terminate_pid_with_exit_code`'s positive hub gate).
        let coop_script = format!(
            "trap 'echo SIGTERM_CAUGHT > \"{}\"; exit 0' TERM; while true; do sleep 0.05; done",
            marker.display()
        );
        let mut coop_guard = ChildCleanupGuard(Some(
            Command::new("/bin/sh")
                .args(["-c", &coop_script])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap(),
        ));
        let coop_pid = coop_guard.0.as_ref().unwrap().id();
        thread::sleep(Duration::from_millis(80));

        let started = Instant::now();
        assert!(terminate_unix_pid_graceful_then_kill(coop_pid));
        if let Some(mut child) = coop_guard.0.take() {
            let _ = child.wait();
        }
        assert!(
            started.elapsed() < Duration::from_millis(500),
            "Cooperative SIGTERM shutdown took {:?}",
            started.elapsed()
        );
        assert_eq!(
            std::fs::read_to_string(&marker).unwrap().trim(),
            "SIGTERM_CAUGHT",
            "Unix terminate_unix_pid_graceful_then_kill must send SIGTERM before SIGKILL"
        );

        // 2. Parent-reaped cooperative child (mirrors Electron / `AG App` immediately reaping
        //    exited child `language_server` / `agy --hub` via `waitpid`!): verifies fresh
        //    `System::new()` polling detects `None` well under `500ms` without stalling `400ms`
        //    or escalating to `SIGKILL` on both macOS and Linux.
        let reaped_marker = tmp.path().join("sigterm_reaped.txt");
        let reaped_script = format!(
            "trap 'echo SIGTERM_REAPED > \"{}\"; exit 0' TERM; while true; do sleep 0.05; done",
            reaped_marker.display()
        );
        let mut reaped_child = Command::new("/bin/sh")
            .args(["-c", &reaped_script])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let reaped_pid = reaped_child.id();
        let reaper = thread::spawn(move || reaped_child.wait());
        thread::sleep(Duration::from_millis(80));

        let started_reaped = Instant::now();
        let reaped_ok = terminate_unix_pid_graceful_then_kill(reaped_pid);
        let reaped_elapsed = started_reaped.elapsed();
        let reaped_status = reaper
            .join()
            .expect("reaper thread join")
            .expect("reaped child wait");
        assert!(reaped_ok);
        assert!(
            reaped_status.success(),
            "Parent-reaped cooperative child should exit 0 via SIGTERM, got {:?}",
            reaped_status
        );
        assert!(
            reaped_elapsed < Duration::from_millis(500),
            "Parent-reaped cooperative SIGTERM shutdown stalled for {:?} (stale sysinfo cache?)",
            reaped_elapsed
        );
        assert_eq!(
            std::fs::read_to_string(&reaped_marker).unwrap().trim(),
            "SIGTERM_REAPED",
            "Parent-reaped child must receive SIGTERM cleanly before any SIGKILL fallback"
        );

        // 3. Stubborn child ignoring SIGTERM -> must escalate to SIGKILL after ~400ms grace
        let mut stubborn_guard = ChildCleanupGuard(Some(
            Command::new("/bin/sh")
                .args(["-c", "trap '' TERM; while true; do sleep 0.05; done"])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap(),
        ));
        let stubborn_pid = stubborn_guard.0.as_ref().unwrap().id();
        thread::sleep(Duration::from_millis(80));

        let started_stub = Instant::now();
        assert!(terminate_unix_pid_graceful_then_kill(stubborn_pid));
        if let Some(mut child) = stubborn_guard.0.take() {
            let _ = child.wait();
        }
        assert!(
            started_stub.elapsed() >= Duration::from_millis(350)
                && started_stub.elapsed() < Duration::from_secs(2),
            "SIGTERM->SIGKILL escalation took unexpected duration {:?}",
            started_stub.elapsed()
        );
    }
}
