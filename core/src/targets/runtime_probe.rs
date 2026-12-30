//! Process inspection, client runtime classification, version reading (`windows-sys`), and Electron host relaunch supervisor.

use std::cmp::Ordering;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant};
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

#[cfg(all(unix, not(target_os = "macos")))]
use std::os::unix::process::CommandExt as UnixCommandExt;
#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;

#[cfg(target_os = "windows")]
const WIN_CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
#[cfg(target_os = "windows")]
const WIN_CREATE_UNICODE_ENV: u32 = 0x0000_0400;
#[cfg(target_os = "windows")]
const WIN_CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
#[cfg(target_os = "windows")]
const WIN_CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DetectedBinaryRole {
    AntigravityIde,
    DesktopApp,
    SwitcherSidecar,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessEntrySnapshot {
    pub pid: u32,
    pub ppid: Option<u32>,
    pub name: String,
    pub exe_path: PathBuf,
    pub args: Vec<String>,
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
    lower_name.starts_with("language_server")
        || lower_name == "agy"
        || lower_name == "agy.exe"
        || lower_exe.contains("language_server")
        || lower_exe.ends_with("/agy")
        || lower_exe.ends_with("/agy.exe")
}

fn find_top_level_client_pids(sys: &System, role: DetectedBinaryRole) -> Vec<u32> {
    let matching: HashSet<u32> = sys
        .processes()
        .iter()
        .filter_map(|(pid, proc_)| {
            let exe = proc_
                .exe()
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_default();
            let args_has_subproc = proc_
                .cmd()
                .iter()
                .any(|a| a.to_string_lossy().starts_with("--type="));
            if args_has_subproc {
                return None;
            }
            (identify_binary_role(&proc_.name().to_string_lossy(), &exe) == role)
                .then_some(pid.as_u32())
        })
        .collect();

    let mut roots: Vec<u32> = matching
        .iter()
        .copied()
        .filter(|&pid| {
            let parent = sys
                .process(Pid::from_u32(pid))
                .and_then(|p| p.parent())
                .map(|pp| pp.as_u32());
            match parent {
                Some(ppid) => !matching.contains(&ppid),
                None => true,
            }
        })
        .collect();
    roots.sort_unstable();
    roots
}

pub fn is_client_running(role: DetectedBinaryRole) -> bool {
    let sys = capture_system_full();
    !find_top_level_client_pids(&sys, role).is_empty()
}

/// Returns `true` ONLY when a standalone terminal `agy` CLI session is running (excluding IDE-embedded `--hub` daemons).
pub fn is_standalone_agy_cli_active() -> bool {
    let sys = capture_system_full();
    for proc_ in sys.processes().values() {
        let stem = Path::new(&*proc_.name().to_string_lossy())
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        if stem != "agy" {
            continue;
        }
        let joined_args = proc_
            .cmd()
            .iter()
            .skip(1)
            .map(|a| a.to_string_lossy().to_ascii_lowercase())
            .collect::<Vec<_>>()
            .join(" ");
        let is_daemon = [
            "--hub",
            "--hub-port",
            "--standalone",
            "--subclient_type",
            "--lsp",
            "language_server",
        ]
        .iter()
        .any(|flag| joined_args.contains(flag));
        if !is_daemon {
            return true;
        }
    }
    false
}

pub fn snapshot_client_launch_command(role: DetectedBinaryRole) -> (Option<PathBuf>, Vec<String>) {
    let sys = capture_system_full();
    for root_pid in find_top_level_client_pids(&sys, role) {
        if let Some(proc_) = sys.process(Pid::from_u32(root_pid)) {
            let exe = proc_.exe().map(Path::to_path_buf);
            let raw_args: Vec<String> = proc_
                .cmd()
                .iter()
                .skip(1)
                .map(|a| a.to_string_lossy().into_owned())
                .collect();
            return (exe, extract_safe_profile_relaunch_args(&raw_args));
        }
    }
    (None, Vec::new())
}

pub fn locate_default_client_binary(role: DetectedBinaryRole) -> Option<PathBuf> {
    if let (Some(live_exe), _) = snapshot_client_launch_command(role) {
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
            ],
            DetectedBinaryRole::DesktopApp => vec![
                PathBuf::from("/usr/bin/antigravity"),
                PathBuf::from("/usr/local/bin/antigravity"),
            ],
            _ => Vec::new(),
        };
        list.into_iter().find(|p| p.exists())
    }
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

pub fn query_client_semver(
    role: DetectedBinaryRole,
    preferred_exe: Option<&Path>,
) -> Option<String> {
    let target_exe = preferred_exe
        .map(Path::to_path_buf)
        .or_else(|| locate_default_client_binary(role))?;
    read_binary_version(&target_exe)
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
        return None;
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
        return None;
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
        return None;
    }

    let fixed = unsafe { &*(info_ptr as *const VS_FIXEDFILEINFO) };
    let major = (fixed.dwFileVersionMS >> 16) & 0xffff;
    let minor = fixed.dwFileVersionMS & 0xffff;
    let patch = (fixed.dwFileVersionLS >> 16) & 0xffff;
    Some(format!("{}.{}.{}", major, minor, patch))
}

#[cfg(target_os = "macos")]
fn read_binary_version(exe_path: &Path) -> Option<String> {
    let raw = exe_path.to_string_lossy();
    let bundle_dir = match raw.find(".app") {
        Some(idx) => PathBuf::from(raw.get(..idx + 4)?),
        None => exe_path.to_path_buf(),
    };
    let plist_text = std::fs::read_to_string(bundle_dir.join("Contents/Info.plist")).ok()?;
    let marker = plist_text.find("CFBundleShortVersionString")?;
    let tail = plist_text.get(marker..)?;
    let open = tail.find("<string>")? + "<string>".len();
    let inner = tail.get(open..)?;
    let close = inner.find("</string>")?;
    Some(inner.get(..close)?.trim().to_string())
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
fn read_binary_version(_exe_path: &Path) -> Option<String> {
    None
}

fn collect_descendant_hub_pids(sys: &System, root_pids: &[u32]) -> Vec<u32> {
    if root_pids.is_empty() {
        return Vec::new();
    }
    let mut visited: HashSet<u32> = root_pids.iter().copied().collect();
    let mut stack = root_pids.to_vec();
    let mut children = Vec::new();

    while let Some(curr) = stack.pop() {
        for (pid, proc_) in sys.processes() {
            if proc_.parent().map(|p| p.as_u32()) == Some(curr) {
                let child_u32 = pid.as_u32();
                if visited.insert(child_u32) {
                    children.push(child_u32);
                    stack.push(child_u32);
                }
            }
        }
    }

    children
        .into_iter()
        .filter(|&pid| {
            sys.process(Pid::from_u32(pid)).is_some_and(|p| {
                let exe = p
                    .exe()
                    .map(|e| e.to_string_lossy().into_owned())
                    .unwrap_or_default();
                is_hub_or_language_server_binary(&p.name().to_string_lossy(), &exe)
            })
        })
        .collect()
}

fn kill_process_tree(pid: u32) {
    #[cfg(target_os = "windows")]
    {
        let _ = Command::new("taskkill")
            .args(["/F", "/T", "/PID", &pid.to_string()])
            .creation_flags(WIN_CREATE_NO_WINDOW)
            .output();
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = Command::new("kill").args(["-9", &pid.to_string()]).output();
    }
}

pub fn terminate_descendant_language_servers_for_pid(root_pid: u32) -> Vec<u32> {
    let sys = capture_system_exe_only();
    let pids = collect_descendant_hub_pids(&sys, &[root_pid]);
    for &pid in &pids {
        kill_process_tree(pid);
    }
    pids
}

pub fn terminate_client_language_servers(role: DetectedBinaryRole) -> Vec<u32> {
    let sys = capture_system_full();
    let roots = find_top_level_client_pids(&sys, role);
    let pids = collect_descendant_hub_pids(&sys, &roots);
    for &pid in &pids {
        kill_process_tree(pid);
    }
    pids
}

pub fn await_language_server_respawn(
    role: DetectedBinaryRole,
    max_wait_secs: u64,
    previous_pids: &[u32],
) -> bool {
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

/// Shut down a sibling Antigravity client gracefully first, falling back to process-tree termination if stuck.
/// Never self-terminates an ancestor of the running `ag-switcher-core` process.
pub fn shutdown_sibling_client(role: DetectedBinaryRole, budget_secs: u64) -> Result<(), String> {
    let sys = capture_system_full();
    let self_pid = std::process::id();
    let roots = find_top_level_client_pids(&sys, role);
    if roots.is_empty() {
        return Ok(());
    }
    if roots.iter().any(|&r| is_ancestor_pid(&sys, r, self_pid)) {
        return Err(
            "Refusing to terminate own host IDE process directly; use detached prepare-relaunch."
                .to_string(),
        );
    }

    #[cfg(target_os = "windows")]
    {
        for pid in &roots {
            let _ = Command::new("taskkill")
                .args(["/PID", &pid.to_string()])
                .creation_flags(WIN_CREATE_NO_WINDOW)
                .output();
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        for pid in &roots {
            let _ = Command::new("kill")
                .args(["-15", &pid.to_string()])
                .output();
        }
    }

    let soft_wait = Duration::from_secs(((budget_secs * 6) / 10).clamp(2, 8));
    let soft_deadline = Instant::now() + soft_wait;
    while Instant::now() < soft_deadline {
        if !is_client_running(role) {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(200));
    }

    let sys_retry = capture_system_full();
    for pid in find_top_level_client_pids(&sys_retry, role) {
        if !is_ancestor_pid(&sys_retry, pid, self_pid) {
            kill_process_tree(pid);
        }
    }

    let hard_deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < hard_deadline {
        if !is_client_running(role) {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(150));
    }

    if is_client_running(role) {
        Err("Timed out waiting for sibling Antigravity client to exit".to_string())
    } else {
        Ok(())
    }
}

pub fn sanitize_ide_relaunch_env(cmd: &mut Command) {
    const EXACT_STRIP: &[&str] = &[
        "ELECTRON_RUN_AS_NODE",
        "ELECTRON_NO_ATTACH_CONSOLE",
        "CHROME_CRASHPAD_PIPE_NAME",
    ];
    for key in EXACT_STRIP {
        cmd.env_remove(key);
    }
    for (k, _) in std::env::vars_os() {
        let upper = k.to_string_lossy().to_ascii_uppercase();
        if upper.starts_with("VSCODE_") || upper.starts_with("ANTIGRAVITY_IPC_") {
            cmd.env_remove(&k);
        }
    }
}

pub fn start_executable_detached(exe: &Path, args: &[String]) -> Result<(), String> {
    use std::process::Stdio;

    if !exe.exists() {
        return Err(format!("Executable path does not exist: {:?}", exe));
    }

    #[cfg(target_os = "macos")]
    {
        let raw = exe.to_string_lossy();
        let app_bundle = match raw.find(".app") {
            Some(idx) => raw.get(..idx + 4).unwrap_or(&raw),
            None => &raw,
        };
        let mut cmd = Command::new("open");
        sanitize_ide_relaunch_env(&mut cmd);
        cmd.arg("-a").arg(app_bundle);
        if !args.is_empty() {
            cmd.arg("--args").args(args);
        }
        cmd.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map(|_| ())
            .map_err(|e| format!("Failed launching {:?}: {}", exe, e))
    }

    #[cfg(target_os = "windows")]
    {
        let mut cmd = Command::new(exe);
        sanitize_ide_relaunch_env(&mut cmd);
        if let Some(dir) = exe.parent() {
            cmd.current_dir(dir);
        }
        cmd.args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(WIN_CREATE_NEW_PROCESS_GROUP)
            .spawn()
            .map(|_| ())
            .map_err(|e| format!("Failed launching {:?}: {}", exe, e))
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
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

pub fn relaunch_client(
    role: DetectedBinaryRole,
    preferred_exe: Option<&Path>,
    args: &[String],
) -> Result<(), String> {
    let exe = preferred_exe
        .filter(|p| p.exists())
        .map(Path::to_path_buf)
        .or_else(|| locate_default_client_binary(role))
        .ok_or_else(|| "Unable to locate Antigravity client executable".to_string())?;
    start_executable_detached(&exe, args)
}

// ---------------------------------------------------------------------------
// Electron Host-Root Resolution & Job-Breakaway Relaunch Supervisor
// ---------------------------------------------------------------------------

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

pub fn is_host_root_pid_alive(root_pid: u32) -> bool {
    let target = Pid::from_u32(root_pid);
    let mut sys = System::new();
    sys.refresh_processes_specifics(
        ProcessesToUpdate::Some(&[target]),
        ProcessRefreshKind::new(),
    );
    sys.process(target).is_some()
}

pub fn has_live_renderer_children(root_pid: u32) -> bool {
    let mut sys = capture_system_exe_only();
    let direct_children: Vec<Pid> = sys
        .processes()
        .iter()
        .filter_map(|(&pid, proc_)| {
            (proc_.parent().map(|p| p.as_u32()) == Some(root_pid)).then_some(pid)
        })
        .collect();
    if direct_children.is_empty() {
        return false;
    }
    sys.refresh_processes_specifics(
        ProcessesToUpdate::Some(&direct_children),
        ProcessRefreshKind::new().with_cmd(UpdateKind::Always),
    );
    direct_children.into_iter().any(|pid| {
        sys.process(pid).is_some_and(|p| {
            p.cmd()
                .iter()
                .any(|arg| arg.to_string_lossy().contains("--type=renderer"))
        })
    })
}

pub fn has_direct_same_app_children(root_pid: u32, host_exe_path: &Path) -> bool {
    let Some(host_key) = app_identity_key(host_exe_path) else {
        return false;
    };
    let self_pid = std::process::id();
    let sys = capture_system_exe_only();
    sys.processes().iter().any(|(&pid, proc_)| {
        pid.as_u32() != self_pid
            && proc_.parent().map(|p| p.as_u32()) == Some(root_pid)
            && proc_.exe().and_then(app_identity_key).as_deref() == Some(host_key.as_str())
    })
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
fn spawn_win32_no_inherit(exe: &Path, args: &[&str], creation_flags: u32) -> Result<(), u32> {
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
            std::ptr::null(),
            std::ptr::null(),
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

pub fn spawn_detached_self_worker(worker_args: &[&str]) -> Result<(), String> {
    let self_exe = std::env::current_exe()
        .map_err(|e| format!("Failed resolving ag-switcher-core executable path: {}", e))?;

    #[cfg(target_os = "windows")]
    {
        let primary_flags =
            WIN_CREATE_BREAKAWAY_FROM_JOB | WIN_CREATE_NEW_PROCESS_GROUP | WIN_CREATE_NO_WINDOW;
        match spawn_win32_no_inherit(&self_exe, worker_args, primary_flags) {
            Ok(()) => Ok(()),
            Err(5) => {
                let fallback_flags = WIN_CREATE_NEW_PROCESS_GROUP | WIN_CREATE_NO_WINDOW;
                spawn_win32_no_inherit(&self_exe, worker_args, fallback_flags).map_err(|code| {
                    format!(
                        "Failed spawning detached relaunch worker (Win32 error {})",
                        code
                    )
                })
            }
            Err(code) => Err(format!(
                "Failed spawning detached relaunch worker (Win32 error {})",
                code
            )),
        }
    }

    #[cfg(unix)]
    {
        use std::process::Stdio;
        let mut cmd = Command::new(&self_exe);
        cmd.args(worker_args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(not(target_os = "macos"))]
        {
            cmd.process_group(0);
        }
        cmd.spawn()
            .map(|_| ())
            .map_err(|e| format!("Failed spawning detached relaunch worker: {}", e))
    }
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
}
