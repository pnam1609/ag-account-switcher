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
const WIN_DETACHED_PROCESS: u32 = 0x0000_0008;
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

/// Strictly allowlist known VS Code-family & Antigravity IDE/Desktop binaries so coordinated
/// multi-IDE clean restart can NEVER target shells (`pwsh`, `cmd`, `bash`, `WindowsTerminal`),
/// browsers, or standalone CLI tools even if an `agy` hub was launched manually inside one.
pub fn is_supported_ide_host_executable(name: &str, exe_path: &Path) -> bool {
    let exe_str = exe_path.to_string_lossy();
    if exe_str.trim().is_empty() || is_hub_or_language_server_binary(name, &exe_str) {
        return false;
    }

    match identify_binary_role(name, &exe_str) {
        DetectedBinaryRole::SwitcherSidecar => return false,
        DetectedBinaryRole::AntigravityIde | DetectedBinaryRole::DesktopApp => return true,
        DetectedBinaryRole::Other => {}
    }

    let norm = exe_str.replace('\\', "/").to_ascii_lowercase();
    let file_stem = binary_stem_lower(name, exe_path);

    matches!(
        file_stem.as_str(),
        "code"
            | "code - insiders"
            | "code-insiders"
            | "codium"
            | "vscodium"
            | "cursor"
            | "windsurf"
    ) || norm.contains("microsoft vs code")
        || norm.contains("/visual studio code.app/")
        || norm.contains("/visual studio code - insiders.app/")
        || norm.contains("/vscodium.app/")
        || norm.contains("/cursor.app/")
        || norm.contains("/windsurf.app/")
        || norm.contains("/usr/share/code/")
        || norm.contains("/usr/share/code-insiders/")
        || norm.contains("/usr/share/codium/")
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

/// Discover the Initiator IDE (`index 0`) plus all participating peer IDE / Desktop hosts
/// currently running on the machine so Clean IDE Restart can close, offline-sync, and
/// staggered-relaunch them together without leaving stale RAM `state.vscdb` or killing active turns.
pub fn discover_participating_hosts(
    initiator_pid: u32,
    live_hub_pids: &[u32],
    include_ide_peers: bool,
    include_classic_peers: bool,
) -> Result<Vec<ResolvedHostProcess>, String> {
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

    let initiator_prelim = resolve_host_root_from_entries(&prelim_entries, initiator_pid)?;
    if !initiator_prelim.exe_path.exists() {
        return Err(format!(
            "Resolved host executable {:?} does not exist on disk",
            initiator_prelim.exe_path
        ));
    }

    let mut candidate_root_pids: Vec<u32> = vec![initiator_prelim.root_pid];
    let mut seen_roots: HashSet<u32> = HashSet::from([initiator_prelim.root_pid]);

    if include_ide_peers || include_classic_peers {
        for &hub_pid in live_hub_pids {
            if let Some(peer) =
                resolve_ide_host_for_descendant_from_entries(&prelim_entries, hub_pid)
            {
                let kind_allowed = match peer.host_kind {
                    "classic" => include_classic_peers,
                    _ => include_ide_peers,
                };
                if kind_allowed && peer.exe_path.exists() && seen_roots.insert(peer.root_pid) {
                    candidate_root_pids.push(peer.root_pid);
                }
            }
        }
    }

    // Also include running Antigravity IDE / Desktop windows that haven't spawned an `agy --hub` yet
    if include_ide_peers || include_classic_peers {
        let full_sys = capture_system_full();
        if include_ide_peers {
            for pid in find_top_level_client_pids(&full_sys, DetectedBinaryRole::AntigravityIde) {
                if seen_roots.insert(pid) {
                    candidate_root_pids.push(pid);
                }
            }
        }
        if include_classic_peers {
            for pid in find_top_level_client_pids(&full_sys, DetectedBinaryRole::DesktopApp) {
                if seen_roots.insert(pid) {
                    candidate_root_pids.push(pid);
                }
            }
        }
    }

    let sys_pids: Vec<Pid> = candidate_root_pids
        .iter()
        .copied()
        .map(Pid::from_u32)
        .collect();
    sys.refresh_processes_specifics(
        ProcessesToUpdate::Some(&sys_pids),
        ProcessRefreshKind::new()
            .with_exe(UpdateKind::OnlyIfNotSet)
            .with_cmd(UpdateKind::Always),
    );

    let entries: Vec<ProcessEntrySnapshot> = prelim_entries
        .into_iter()
        .map(|mut e| {
            if seen_roots.contains(&e.pid) {
                if let Some(p) = sys.process(Pid::from_u32(e.pid)) {
                    e.args = p
                        .cmd()
                        .iter()
                        .skip(1)
                        .map(|a| a.to_string_lossy().into_owned())
                        .collect();
                }
            }
            e
        })
        .collect();

    let mut resolved_hosts = Vec::with_capacity(candidate_root_pids.len());
    for (idx, root_pid) in candidate_root_pids.into_iter().enumerate() {
        let start_for_resolve = if idx == 0 { initiator_pid } else { root_pid };
        match resolve_host_root_from_entries(&entries, start_for_resolve) {
            Ok(host) if host.exe_path.exists() => {
                // Skip non-initiator roots that turned out to be `--type=` helper children
                if idx > 0 {
                    let is_subproc = entries
                        .iter()
                        .find(|e| e.pid == host.root_pid)
                        .is_some_and(|e| e.args.iter().any(|a| a.starts_with("--type=")));
                    if is_subproc {
                        continue;
                    }
                }
                if !resolved_hosts
                    .iter()
                    .any(|h: &ResolvedHostProcess| h.root_pid == host.root_pid)
                {
                    resolved_hosts.push(host);
                }
            }
            Ok(_) if idx == 0 => {
                return Err("Initiator IDE executable no longer exists on disk".to_string());
            }
            Err(err) if idx == 0 => return Err(err),
            _ => {}
        }
    }

    Ok(resolved_hosts)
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
/// match their own `process.pid` against `.relaunch-peers.json` in O(1) without spawning helpers.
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

/// Non-destructive graceful OS quit request (WM_CLOSE on Windows, SIGTERM on macOS/Linux)
/// used strictly as a Tier B fallback when a peer IDE / Desktop App does not run the switcher
/// extension's `workbench.action.quit` broadcast. NEVER force-kills (`/F` or `-9`).
pub fn request_graceful_window_close(root_pid: u32) {
    #[cfg(target_os = "windows")]
    {
        let _ = Command::new("taskkill")
            .args(["/PID", &root_pid.to_string()])
            .creation_flags(WIN_CREATE_NO_WINDOW)
            .output();
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = Command::new("kill")
            .args(["-15", &root_pid.to_string()])
            .output();
    }
}

/// Human-friendly display label for a participating IDE host executable (for confirmation dialogs).
pub fn friendly_host_label(host_kind: &str, exe_path: &Path) -> String {
    match host_kind {
        "ide" => return "Antigravity IDE".to_string(),
        "classic" => return "Antigravity Desktop".to_string(),
        _ => {}
    }
    let norm = exe_path
        .to_string_lossy()
        .replace('\\', "/")
        .to_ascii_lowercase();
    if norm.contains("code - insiders") || norm.contains("code-insiders") {
        "VS Code Insiders".to_string()
    } else if norm.contains("/cursor") || norm.ends_with("/cursor.exe") {
        "Cursor".to_string()
    } else if norm.contains("/windsurf") || norm.ends_with("/windsurf.exe") {
        "Windsurf".to_string()
    } else if norm.contains("vscodium") || norm.contains("/codium") {
        "VSCodium".to_string()
    } else {
        "VS Code".to_string()
    }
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

fn is_interactive_shell_stem(stem: &str) -> bool {
    matches!(
        stem,
        "pwsh"
            | "powershell"
            | "cmd"
            | "bash"
            | "zsh"
            | "fish"
            | "sh"
            | "dash"
            | "ash"
            | "ksh"
            | "tcsh"
            | "csh"
            | "nu"
            | "elvish"
            | "xonsh"
            | "git-bash"
    )
}

fn is_benign_terminal_helper_stem(stem: &str) -> bool {
    matches!(
        stem,
        "conhost"
            | "openconsole"
            | "winpty-agent"
            | "wslhost"
            | "wslrelay"
            | "wsl"
            | "ssh-agent"
            | "gpg-agent"
            | "pinentry"
            | "oh-my-posh"
            | "starship"
            | "powerline-go"
            | "gitstatusd"
            | "ag-switcher-core"
            | "agy"
            | "crashpad_handler"
            | "rg"
            | "ripgrep"
            | "code"
            | "code - insiders"
            | "code-insiders"
            | "code helper"
            | "antigravity"
            | "antigravity ide"
            | "cursor"
            | "windsurf"
            | "codium"
            | "vscodium"
            | "env"
            | "id"
            | "uname"
            | "tput"
            | "stty"
            | "tty"
            | "locale"
            | "cygpath"
            | "dircolors"
    ) || stem.starts_with("language_server")
        || stem.starts_with("git-credential-")
        || stem.contains("ag-switcher-core")
}

fn looks_like_sensitive_cli_arg(arg: &str) -> bool {
    let lower = arg.to_ascii_lowercase();
    if let Some((k, _)) = lower.split_once('=') {
        return k.contains("token")
            || k.contains("secret")
            || k.contains("password")
            || k.contains("passwd")
            || k.contains("apikey")
            || k.contains("api_key")
            || k.contains("api-key")
            || k.contains("auth");
    }
    false
}

fn looks_like_sensitive_flag(flag: &str) -> bool {
    let lower = flag.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "-p" | "--password"
            | "--passwd"
            | "--token"
            | "--api-key"
            | "--apikey"
            | "--secret"
            | "--auth"
    )
}

/// Format a concise, redacted, UTF-8-safe display label for an active terminal child process.
pub fn format_active_command_label(name: &str, exe_path: &Path, args: &[String]) -> String {
    let stem = binary_stem_lower(name, exe_path);
    let mut parts: Vec<String> = Vec::with_capacity(4);
    parts.push(if stem.is_empty() {
        name.to_string()
    } else {
        stem.clone()
    });

    let mut mask_next = false;
    let mut added = 0usize;
    for raw_arg in args {
        let trimmed = raw_arg.trim();
        if trimmed.is_empty() {
            continue;
        }
        if mask_next {
            mask_next = false;
            continue;
        }
        if looks_like_sensitive_flag(trimmed) {
            mask_next = true;
            continue;
        }
        if looks_like_sensitive_cli_arg(trimmed) {
            continue;
        }
        // Skip noisy Node/Python/Electron internal flags like `--max-old-space-size=...` or `-u`
        if matches!(
            trimmed,
            "-c" | "/c" | "/C" | "/k" | "/K" | "-e" | "-u" | "-m" | "--"
        ) {
            continue;
        }
        // Condense full script paths (`C:\...\node_modules\.bin\vite.js` -> `vite.js`)
        let display_token = if trimmed.contains('\\') || trimmed.contains('/') {
            portable_file_name(trimmed)
        } else {
            trimmed
        };
        if !display_token.is_empty() && !display_token.eq_ignore_ascii_case(&stem) {
            parts.push(display_token.to_string());
            added += 1;
            if added >= 2 {
                break;
            }
        }
    }

    let joined = crate::utils::redact::redact_secrets(&parts.join(" "));
    let max_chars = 52usize;
    if joined.chars().count() > max_chars {
        let truncated: String = joined.chars().take(max_chars - 1).collect();
        format!("{}…", truncated.trim_end())
    } else {
        joined
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetectedTerminalCommand {
    pub pid: u32,
    pub host_root_pid: u32,
    pub host_kind: String,
    pub host_label: String,
    pub label: String,
}

/// Pure, unit-testable detector of active commands running inside integrated terminals of the
/// given participating IDE hosts. Idle shells (`pwsh`/`cmd`/`bash` with no real child processes)
/// and system helpers (`conhost`, `OpenConsole`, `starship`, `agy`, `ag-switcher-core`) return 0 items.
pub fn find_active_terminal_commands_from_entries(
    entries: &[ProcessEntrySnapshot],
    hosts: &[ResolvedHostProcess],
    self_pid: u32,
) -> Vec<DetectedTerminalCommand> {
    let mut children_by_ppid: std::collections::HashMap<u32, Vec<usize>> =
        std::collections::HashMap::new();
    for (idx, e) in entries.iter().enumerate() {
        if let Some(ppid) = e.ppid {
            children_by_ppid.entry(ppid).or_default().push(idx);
        }
    }

    let mut found = Vec::new();
    let mut seen_pids: HashSet<u32> = HashSet::new();

    for host in hosts {
        let host_label = friendly_host_label(host.host_kind, &host.exe_path);

        // 1. Walk the host's process tree to discover integrated terminal shell roots
        let mut shell_roots: Vec<usize> = Vec::new();
        let mut visited: HashSet<u32> = HashSet::from([host.root_pid]);
        let mut stack: Vec<u32> = vec![host.root_pid];

        while let Some(curr) = stack.pop() {
            if let Some(child_indices) = children_by_ppid.get(&curr) {
                for &cidx in child_indices {
                    let child = &entries[cidx];
                    if child.pid == self_pid || !visited.insert(child.pid) {
                        continue;
                    }
                    let stem = binary_stem_lower(&child.name, &child.exe_path);
                    if is_interactive_shell_stem(&stem) {
                        shell_roots.push(cidx);
                    } else {
                        stack.push(child.pid);
                    }
                }
            }
        }

        // 2. For each shell root, find active non-shell, non-helper child commands (DFS downward;
        //    stop at the first real command node so `npm -> node -> worker` reports 1 clean item).
        for sidx in shell_roots {
            let shell = &entries[sidx];
            let mut sub_stack: Vec<u32> = vec![shell.pid];
            let mut sub_visited: HashSet<u32> = HashSet::from([shell.pid]);

            while let Some(curr) = sub_stack.pop() {
                let Some(child_indices) = children_by_ppid.get(&curr) else {
                    continue;
                };
                for &cidx in child_indices {
                    let child = &entries[cidx];
                    if child.pid == self_pid || !sub_visited.insert(child.pid) {
                        continue;
                    }
                    let stem = binary_stem_lower(&child.name, &child.exe_path);
                    if is_benign_terminal_helper_stem(&stem) {
                        // Still traverse through `conhost.exe` / `OpenConsole.exe` / `winpty-agent`
                        // in case a wrapper attaches children beneath it.
                        if matches!(stem.as_str(), "conhost" | "openconsole" | "winpty-agent") {
                            sub_stack.push(child.pid);
                        }
                        continue;
                    }
                    if is_interactive_shell_stem(&stem) {
                        // Nested shell or `cmd /c ...` wrapper -> keep descending to actual command
                        sub_stack.push(child.pid);
                        continue;
                    }
                    if seen_pids.insert(child.pid) {
                        found.push(DetectedTerminalCommand {
                            pid: child.pid,
                            host_root_pid: host.root_pid,
                            host_kind: host.host_kind.to_string(),
                            host_label: host_label.clone(),
                            label: format_active_command_label(
                                &child.name,
                                &child.exe_path,
                                &child.args,
                            ),
                        });
                    }
                }
            }
        }
    }

    found
}

/// Fast (`~20-40ms`) local process-tree scan for active commands running inside integrated
/// terminals of all participating IDE hosts. Only queries `cmdline` for the few matched child PIDs.
pub fn scan_active_terminal_commands_for_hosts(
    hosts: &[ResolvedHostProcess],
) -> Vec<DetectedTerminalCommand> {
    if hosts.is_empty() {
        return Vec::new();
    }
    let mut sys = capture_system_exe_only();
    let self_pid = std::process::id();

    let mut entries: Vec<ProcessEntrySnapshot> = sys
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

    let prelim = find_active_terminal_commands_from_entries(&entries, hosts, self_pid);
    if prelim.is_empty() {
        return Vec::new();
    }

    // Fetch cmdline arguments ONLY for the 1..N detected command PIDs (keeps scan under ~40ms)
    let matched_sys_pids: Vec<Pid> = prelim.iter().map(|c| Pid::from_u32(c.pid)).collect();
    sys.refresh_processes_specifics(
        ProcessesToUpdate::Some(&matched_sys_pids),
        ProcessRefreshKind::new()
            .with_exe(UpdateKind::OnlyIfNotSet)
            .with_cmd(UpdateKind::Always),
    );

    let matched_set: HashSet<u32> = prelim.iter().map(|c| c.pid).collect();
    for entry in &mut entries {
        if matched_set.contains(&entry.pid) {
            if let Some(proc_) = sys.process(Pid::from_u32(entry.pid)) {
                entry.args = proc_
                    .cmd()
                    .iter()
                    .skip(1)
                    .map(|a| a.to_string_lossy().into_owned())
                    .collect();
            }
        }
    }

    find_active_terminal_commands_from_entries(&entries, hosts, self_pid)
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
fn spawn_win32_no_inherit(exe: &Path, args: &[&str], creation_flags: u32) -> Result<(), u32> {
    spawn_win32_no_inherit_with_env(exe, args, creation_flags, None, None)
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
    fn terminal_interrupt_scanner_ignores_idle_shells_and_helpers_but_detects_active_commands_with_redaction(
    ) {
        let hosts = vec![
            ResolvedHostProcess {
                root_pid: 1000,
                host_kind: "vscode",
                exe_path: PathBuf::from(r"C:\Program Files\Microsoft VS Code\Code.exe"),
                relaunch_args: vec![],
            },
            ResolvedHostProcess {
                root_pid: 2000,
                host_kind: "ide",
                exe_path: PathBuf::from(
                    r"C:\Users\dev\AppData\Local\Programs\Antigravity IDE\Antigravity IDE.exe",
                ),
                relaunch_args: vec![],
            },
        ];

        let entries = vec![
            // VS Code ptyHost + idle pwsh (ONLY conhost helper -> MUST NOT alert!)
            ProcessEntrySnapshot {
                pid: 1040,
                ppid: Some(1000),
                name: "Code.exe".into(),
                exe_path: PathBuf::from(r"C:\Program Files\Microsoft VS Code\Code.exe"),
                args: vec!["--type=utility".into()],
            },
            ProcessEntrySnapshot {
                pid: 1100,
                ppid: Some(1040),
                name: "pwsh.exe".into(),
                exe_path: PathBuf::from(r"C:\Program Files\PowerShell\7\pwsh.exe"),
                args: vec![],
            },
            ProcessEntrySnapshot {
                pid: 1101,
                ppid: Some(1100),
                name: "conhost.exe".into(),
                exe_path: PathBuf::from(r"C:\Windows\System32\conhost.exe"),
                args: vec![],
            },
            // VS Code active terminal: pwsh -> cmd /c npm -> node vite --token=ya29.secret_tok
            ProcessEntrySnapshot {
                pid: 1200,
                ppid: Some(1040),
                name: "pwsh.exe".into(),
                exe_path: PathBuf::from(r"C:\Program Files\PowerShell\7\pwsh.exe"),
                args: vec![],
            },
            ProcessEntrySnapshot {
                pid: 1210,
                ppid: Some(1200),
                name: "cmd.exe".into(),
                exe_path: PathBuf::from(r"C:\Windows\System32\cmd.exe"),
                args: vec!["/c".into(), "npm".into(), "run".into(), "dev".into()],
            },
            ProcessEntrySnapshot {
                pid: 1220,
                ppid: Some(1210),
                name: "node.exe".into(),
                exe_path: PathBuf::from(r"C:\Program Files\nodejs\node.exe"),
                args: vec![
                    r"C:\proj\node_modules\.bin\vite.js".into(),
                    "--token=ya29.secret_should_never_leak".into(),
                    "--port".into(),
                    "3000".into(),
                ],
            },
            // Antigravity IDE active terminal: bash -> cargo build --release
            ProcessEntrySnapshot {
                pid: 2100,
                ppid: Some(2000),
                name: "bash.exe".into(),
                exe_path: PathBuf::from(r"C:\Program Files\Git\usr\bin\bash.exe"),
                args: vec![],
            },
            ProcessEntrySnapshot {
                pid: 2110,
                ppid: Some(2100),
                name: "cargo.exe".into(),
                exe_path: PathBuf::from(r"C:\Users\dev\.cargo\bin\cargo.exe"),
                args: vec!["build".into(), "--release".into()],
            },
            // Benign LSP & agy hub directly under Antigravity IDE -> MUST NOT alert!
            ProcessEntrySnapshot {
                pid: 2200,
                ppid: Some(2000),
                name: "agy.exe".into(),
                exe_path: PathBuf::from(r"C:\Users\dev\agy.exe"),
                args: vec!["--hub".into()],
            },
        ];

        let detected = find_active_terminal_commands_from_entries(&entries, &hosts, 9999);
        assert_eq!(detected.len(), 2);
        assert_eq!(detected[0].host_label, "VS Code");
        assert!(detected[0].label.contains("node"));
        assert!(detected[0].label.contains("vite.js"));
        assert!(
            !detected[0].label.contains("ya29.") && !detected[0].label.contains("secret_should"),
            "Sensitive CLI token flags must never leak into modal labels: {}",
            detected[0].label
        );
        assert_eq!(detected[1].host_label, "Antigravity IDE");
        assert_eq!(detected[1].label, "cargo build --release");
    }
}
