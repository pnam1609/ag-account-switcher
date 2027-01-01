use crate::codec;
use rusqlite::{params, Connection, OpenFlags, OptionalExtension, TransactionBehavior};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant, UNIX_EPOCH};
use uuid::Uuid;

const SUMMARIES_PROTO_FILE: &str = "agyhub_summaries_proto.pb";
pub const CLI_SUMMARIES_PROTO_FILE: &str = "jetbox_summaries_proto.pb";
const SUMMARIES_SQLITE_FILE: &str = "conversation_summaries.db";
const CONVERSATIONS_DIR: &str = "conversations";
const DAEMON_DIR: &str = "daemon";
const GUARD_POLL_INTERVAL_MS: u64 = 35;
const GUARD_POST_HUB_SETTLE_MS: u64 = 320;

/// `CascadeRunStatus::CASCADE_RUN_STATUS_IDLE = 1`
const CASCADE_RUN_STATUS_IDLE: u64 = 1;
/// `CascadeRunStatus::CASCADE_RUN_STATUS_RUNNING = 2`
const CASCADE_RUN_STATUS_RUNNING: u64 = 2;
/// `ExecutorTerminationReason::EXECUTOR_TERMINATION_REASON_USER_CANCELED = 2`
const EXECUTOR_TERMINATION_REASON_USER_CANCELED: u64 = 2;
/// `ExecutorTerminationReason::EXECUTOR_TERMINATION_REASON_NO_TOOL_CALL = 4`
const EXECUTOR_TERMINATION_REASON_NO_TOOL_CALL: u64 = 4;

fn default_antigravity_data_dir() -> Option<PathBuf> {
    crate::targets::keyring_store::resolve_gemini_root_dir().map(|g| g.join("antigravity"))
}

fn default_antigravity_cli_data_dir() -> Option<PathBuf> {
    crate::targets::keyring_store::resolve_gemini_root_dir().map(|g| g.join("antigravity-cli"))
}

/// Strictly accept canonical UUID-like or safe ASCII cascade identifiers (`[a-zA-Z0-9_-]{1,128}`)
/// so handoff specs can never traverse paths (`PATHJOIN` invariant).
pub fn is_valid_cascade_id(raw: &str) -> bool {
    let trimmed = raw.trim();
    !trimmed.is_empty()
        && trimmed.len() <= 128
        && trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Read a varint safely without arithmetic overflow or out-of-bounds panics (`<= 10` bytes).
fn read_varint_checked(data: &[u8], offset: usize) -> Result<(u64, usize), String> {
    let mut result = 0u64;
    let mut shift = 0u32;
    let mut pos = offset;

    loop {
        let &byte = data
            .get(pos)
            .ok_or_else(|| "Unexpected EOF reading protobuf varint".to_string())?;
        if shift >= 64 || (shift == 63 && (byte & 0x7F) > 1) {
            return Err("Protobuf varint overflow".to_string());
        }
        result |= u64::from(byte & 0x7F) << shift;
        pos = pos
            .checked_add(1)
            .ok_or_else(|| "Offset overflow reading protobuf varint".to_string())?;
        if byte & 0x80 == 0 {
            return Ok((result, pos));
        }
        shift += 7;
    }
}

/// Skip a single protobuf field using checked arithmetic and slice bounds verification.
fn skip_field_checked(data: &[u8], offset: usize, wire_type: u8) -> Result<usize, String> {
    match wire_type {
        0 => {
            let (_, next) = read_varint_checked(data, offset)?;
            Ok(next)
        }
        1 => {
            let next = offset
                .checked_add(8)
                .ok_or_else(|| "Offset overflow skipping fixed64".to_string())?;
            if next > data.len() {
                return Err("Truncated fixed64 field".to_string());
            }
            Ok(next)
        }
        2 => {
            let (len_u64, content_start) = read_varint_checked(data, offset)?;
            let len = usize::try_from(len_u64)
                .map_err(|_| "Length-delimited field exceeds usize".to_string())?;
            let next = content_start
                .checked_add(len)
                .ok_or_else(|| "Offset overflow skipping length-delimited field".to_string())?;
            if next > data.len() {
                return Err("Truncated length-delimited field".to_string());
            }
            Ok(next)
        }
        5 => {
            let next = offset
                .checked_add(4)
                .ok_or_else(|| "Offset overflow skipping fixed32".to_string())?;
            if next > data.len() {
                return Err("Truncated fixed32 field".to_string());
            }
            Ok(next)
        }
        other => Err(format!("Unsupported protobuf wire type {}", other)),
    }
}

/// Rewrite a `CascadeTrajectorySummary` protobuf blob so `agy --hub` recognizes it as an
/// interrupted active turn (`status = RUNNING (2)`, `not_fully_idle = true`, `killed = false`,
/// and clearing any stale `USER_CANCELED` termination reason).
pub fn patch_summary_proto_as_interrupted_running(raw: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(raw.len().saturating_add(16));
    let mut offset = 0usize;

    while offset < raw.len() {
        let field_start = offset;
        let (tag, after_tag) = read_varint_checked(raw, offset)?;
        let wire_type = (tag & 7) as u8;
        let field_num = u32::try_from(tag >> 3).unwrap_or(u32::MAX);
        let field_end = skip_field_checked(raw, after_tag, wire_type)?;

        match (field_num, wire_type) {
            // Strip existing `status` (5), `not_fully_idle` (21), `killed` (23), `interrupted` (25);
            // we re-emit canonical active values at the end.
            (5 | 21 | 23 | 25, 0) => {}
            // If `latest_executor_termination_reason` (28) was `USER_CANCELED (2)` from an earlier
            // aborted turn, normalize it to `NO_TOOL_CALL (4)`; preserve any other reason verbatim.
            (28, 0) => {
                let (reason, _) = read_varint_checked(raw, after_tag)?;
                let normalized = if reason == EXECUTOR_TERMINATION_REASON_USER_CANCELED {
                    EXECUTOR_TERMINATION_REASON_NO_TOOL_CALL
                } else {
                    reason
                };
                out.extend_from_slice(&codec::encode_varint_tag(28, normalized));
            }
            _ => {
                if let Some(slice) = raw.get(field_start..field_end) {
                    out.extend_from_slice(slice);
                }
            }
        }

        offset = field_end;
    }

    // Emit active running markers required by `jetbox_summaries_store.collectInterruptedConversationsLocked`:
    // - field 5 (`status`) = `CASCADE_RUN_STATUS_RUNNING` (2)
    // - field 21 (`not_fully_idle`) = `true` (1)
    // - field 25 (`interrupted`) = `true` (1)
    out.extend_from_slice(&codec::encode_varint_tag(5, CASCADE_RUN_STATUS_RUNNING));
    out.extend_from_slice(&codec::encode_varint_tag(21, 1));
    out.extend_from_slice(&codec::encode_varint_tag(25, 1));

    Ok(out)
}

/// Temporarily mark a `CascadeTrajectorySummary` blob as `IDLE (1)` (clearing `not_fully_idle`,
/// `killed`, and `interrupted` while preserving title, `step_count`, `trajectory_id`, and all
/// workspace metadata losslessly) so an earlier-booting sibling IDE's `Store.Init()` does NOT
/// hijack a cascade owned by a later-booting IDE during staggered multi-IDE relaunch.
pub fn patch_summary_proto_as_temporarily_idle(raw: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(raw.len().saturating_add(8));
    let mut offset = 0usize;

    while offset < raw.len() {
        let field_start = offset;
        let (tag, after_tag) = read_varint_checked(raw, offset)?;
        let wire_type = (tag & 7) as u8;
        let field_num = u32::try_from(tag >> 3).unwrap_or(u32::MAX);
        let field_end = skip_field_checked(raw, after_tag, wire_type)?;

        match (field_num, wire_type) {
            (5 | 21 | 23 | 25, 0) => {}
            (28, 0) => {
                let (reason, _) = read_varint_checked(raw, after_tag)?;
                let normalized = if reason == EXECUTOR_TERMINATION_REASON_USER_CANCELED {
                    EXECUTOR_TERMINATION_REASON_NO_TOOL_CALL
                } else {
                    reason
                };
                out.extend_from_slice(&codec::encode_varint_tag(28, normalized));
            }
            _ => {
                if let Some(slice) = raw.get(field_start..field_end) {
                    out.extend_from_slice(slice);
                }
            }
        }

        offset = field_end;
    }

    out.extend_from_slice(&codec::encode_varint_tag(5, CASCADE_RUN_STATUS_IDLE));
    Ok(out)
}

fn build_minimal_summary_proto(cascade_id: &str, title: &str, step_count: i64) -> Vec<u8> {
    let mut buf = Vec::new();
    if !title.is_empty() {
        buf.extend_from_slice(&codec::encode_string_tag(1, title));
    }
    if step_count > 0 {
        if let Ok(sc) = u64::try_from(step_count) {
            buf.extend_from_slice(&codec::encode_varint_tag(2, sc));
        }
    }
    buf.extend_from_slice(&codec::encode_string_tag(4, cascade_id));
    buf.extend_from_slice(&codec::encode_varint_tag(5, CASCADE_RUN_STATUS_RUNNING));
    buf.extend_from_slice(&codec::encode_varint_tag(21, 1));
    buf.extend_from_slice(&codec::encode_varint_tag(22, 4));
    buf.extend_from_slice(&codec::encode_varint_tag(25, 1));
    buf
}

fn read_authoritative_trajectory_meta(ag_dir: &Path, cascade_id: &str) -> Option<(String, i64)> {
    let db_file = ag_dir
        .join(CONVERSATIONS_DIR)
        .join(format!("{}.db", cascade_id));
    if !db_file.exists() {
        return None;
    }
    let conn = Connection::open_with_flags(
        db_file,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .ok()?;
    let _ = conn.busy_timeout(Duration::from_millis(500));
    let traj_id: Option<String> = conn
        .query_row(
            "SELECT trajectory_id FROM trajectory_meta LIMIT 1",
            [],
            |r| r.get(0),
        )
        .optional()
        .ok()
        .flatten()
        .filter(|s: &String| !s.trim().is_empty());
    let step_count: i64 = conn
        .query_row("SELECT COUNT(*) FROM steps", [], |r| r.get(0))
        .unwrap_or(0);
    traj_id.map(|tid| (tid, step_count))
}

/// Patch a `CascadeTrajectorySummary` blob as `RUNNING` + `not_fully_idle = true`, optionally
/// synchronizing `step_count` (field 2) and `trajectory_id` (field 4) from `conversations/<id>.db`
/// in case a sibling open IDE had overwritten the summary with an older revert branch.
pub fn patch_summary_proto_with_meta(
    raw: &[u8],
    authoritative_traj_id: Option<&str>,
    authoritative_steps: Option<i64>,
) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(raw.len().saturating_add(64));
    let mut offset = 0usize;
    let mut wrote_step_count = false;
    let mut wrote_traj_id = false;

    while offset < raw.len() {
        let field_start = offset;
        let (tag, after_tag) = read_varint_checked(raw, offset)?;
        let wire_type = (tag & 7) as u8;
        let field_num = u32::try_from(tag >> 3).unwrap_or(u32::MAX);
        let field_end = skip_field_checked(raw, after_tag, wire_type)?;

        match (field_num, wire_type) {
            (2, 0) => {
                if let Some(steps) = authoritative_steps.filter(|&s| s > 0) {
                    if let Ok(sc) = u64::try_from(steps) {
                        out.extend_from_slice(&codec::encode_varint_tag(2, sc));
                        wrote_step_count = true;
                        offset = field_end;
                        continue;
                    }
                }
                if let Some(slice) = raw.get(field_start..field_end) {
                    out.extend_from_slice(slice);
                }
                wrote_step_count = true;
            }
            (4, 2) => {
                if let Some(tid) = authoritative_traj_id.filter(|s| !s.is_empty()) {
                    out.extend_from_slice(&codec::encode_string_tag(4, tid));
                    wrote_traj_id = true;
                    offset = field_end;
                    continue;
                }
                if let Some(slice) = raw.get(field_start..field_end) {
                    out.extend_from_slice(slice);
                }
                wrote_traj_id = true;
            }
            (5 | 21 | 23 | 25, 0) => {}
            (28, 0) => {
                let (reason, _) = read_varint_checked(raw, after_tag)?;
                let normalized = if reason == EXECUTOR_TERMINATION_REASON_USER_CANCELED {
                    EXECUTOR_TERMINATION_REASON_NO_TOOL_CALL
                } else {
                    reason
                };
                out.extend_from_slice(&codec::encode_varint_tag(28, normalized));
            }
            _ => {
                if let Some(slice) = raw.get(field_start..field_end) {
                    out.extend_from_slice(slice);
                }
            }
        }

        offset = field_end;
    }

    if !wrote_step_count {
        if let Some(steps) = authoritative_steps.filter(|&s| s > 0) {
            if let Ok(sc) = u64::try_from(steps) {
                out.extend_from_slice(&codec::encode_varint_tag(2, sc));
            }
        }
    }
    if !wrote_traj_id {
        if let Some(tid) = authoritative_traj_id.filter(|s| !s.is_empty()) {
            out.extend_from_slice(&codec::encode_string_tag(4, tid));
        }
    }

    out.extend_from_slice(&codec::encode_varint_tag(5, CASCADE_RUN_STATUS_RUNNING));
    out.extend_from_slice(&codec::encode_varint_tag(21, 1));
    out.extend_from_slice(&codec::encode_varint_tag(25, 1));

    Ok(out)
}

fn parse_map_entry_string_bytes(entry: &[u8]) -> Result<(String, Vec<u8>), String> {
    let mut key: Option<String> = None;
    let mut val: Option<Vec<u8>> = None;
    let mut offset = 0usize;

    while offset < entry.len() {
        let (tag, after_tag) = read_varint_checked(entry, offset)?;
        let wire_type = (tag & 7) as u8;
        let field_num = u32::try_from(tag >> 3).unwrap_or(u32::MAX);
        let field_end = skip_field_checked(entry, after_tag, wire_type)?;

        if wire_type == 2 {
            let (len_u64, content_start) = read_varint_checked(entry, after_tag)?;
            let len = usize::try_from(len_u64)
                .map_err(|_| "Map entry value exceeds usize".to_string())?;
            let end = content_start
                .checked_add(len)
                .ok_or_else(|| "Map entry slice overflow".to_string())?;
            let slice = entry
                .get(content_start..end)
                .ok_or_else(|| "Truncated map entry value".to_string())?;
            if field_num == 1 {
                key = std::str::from_utf8(slice).ok().map(str::to_string);
            } else if field_num == 2 {
                val = Some(slice.to_vec());
            }
        }
        offset = field_end;
    }

    Ok((key.unwrap_or_default(), val.unwrap_or_default()))
}

fn parse_map_entry_string_varint(entry: &[u8]) -> Result<(String, u64), String> {
    let mut key: Option<String> = None;
    let mut val = 0u64;
    let mut offset = 0usize;

    while offset < entry.len() {
        let (tag, after_tag) = read_varint_checked(entry, offset)?;
        let wire_type = (tag & 7) as u8;
        let field_num = u32::try_from(tag >> 3).unwrap_or(u32::MAX);
        let field_end = skip_field_checked(entry, after_tag, wire_type)?;

        if field_num == 1 && wire_type == 2 {
            let (len_u64, content_start) = read_varint_checked(entry, after_tag)?;
            let len =
                usize::try_from(len_u64).map_err(|_| "Map entry key exceeds usize".to_string())?;
            let end = content_start
                .checked_add(len)
                .ok_or_else(|| "Map entry key overflow".to_string())?;
            if let Some(slice) = entry.get(content_start..end) {
                key = std::str::from_utf8(slice).ok().map(str::to_string);
            }
        } else if field_num == 2 && wire_type == 0 {
            let (v, _) = read_varint_checked(entry, after_tag)?;
            val = v;
        }
        offset = field_end;
    }

    Ok((key.unwrap_or_default(), val))
}

fn encode_summaries_map_entry(cascade_id: &str, summary_proto: &[u8]) -> Vec<u8> {
    let mut entry = codec::encode_string_tag(1, cascade_id);
    entry.extend_from_slice(&codec::encode_bytes_tag(2, summary_proto));
    codec::encode_bytes_tag(1, &entry)
}

fn encode_file_mtime_map_entry(cascade_id: &str, mtime_secs: u64) -> Vec<u8> {
    let mut entry = codec::encode_string_tag(1, cascade_id);
    entry.extend_from_slice(&codec::encode_varint_tag(2, mtime_secs));
    codec::encode_bytes_tag(2, &entry)
}

fn conversation_file_mtime_secs(ag_dir: &Path, cascade_id: &str) -> Option<u64> {
    let db_file = ag_dir
        .join(CONVERSATIONS_DIR)
        .join(format!("{}.db", cascade_id));
    let meta = fs::metadata(db_file).ok()?;
    let modified = meta.modified().ok()?;
    modified
        .duration_since(UNIX_EPOCH)
        .ok()
        .map(|d| d.as_secs())
}

fn write_file_atomic(target: &Path, bytes: &[u8]) -> Result<(), String> {
    let Some(parent) = target.parent() else {
        return Err("Checkpoint target has no parent directory".to_string());
    };
    fs::create_dir_all(parent)
        .map_err(|e| format!("Failed creating checkpoint directory: {}", e))?;
    let fname = target
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "checkpoint.pb".to_string());
    let tmp_path = parent.join(format!(".{}.tmp.{}", fname, Uuid::new_v4().simple()));
    fs::write(&tmp_path, bytes)
        .map_err(|e| format!("Failed writing temporary summary checkpoint: {}", e))?;
    if let Err(rename_err) = fs::rename(&tmp_path, target) {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!(
            "Failed atomically replacing summary checkpoint: {}",
            rename_err
        ));
    }
    Ok(())
}

/// After the host IDE exits (and BEFORE relaunching it), ensure every `cascade_id` that was
/// actively `CASCADE_RUN_STATUS_RUNNING` on the host's `agy --hub` at quit time is persisted as
/// `RUNNING` + `not_fully_idle = true` in both `conversation_summaries.db` and
/// `agyhub_summaries_proto.pb`.
///
/// Why this is necessary on Windows:
/// `google.google-antigravity` stops `agy.exe` via `child.kill("SIGTERM")`, which Node/libuv
/// translates on Windows into immediate `TerminateProcess(agy.exe, 1)` — skipping `CascadeManager.Shutdown`
/// and losing any debounced in-memory `RUNNING` checkpoint flush to `agyhub_summaries_proto.pb`.
pub fn preserve_interrupted_cascades_for_auto_resume(
    cascade_ids: &[String],
) -> Result<usize, String> {
    let Some(ag_dir) = default_antigravity_data_dir() else {
        return Ok(0);
    };
    preserve_interrupted_cascades_in_dir(&ag_dir, cascade_ids)
}

pub fn preserve_interrupted_cascades_in_dir(
    ag_dir: &Path,
    cascade_ids: &[String],
) -> Result<usize, String> {
    apply_staggered_cascade_checkpoint_in_dir(ag_dir, cascade_ids, &[])
}

/// Preserve active `RUNNING` conversations in `~/.gemini/antigravity-cli/` (`conversation_summaries.db`
/// and `jetbox_summaries_proto.pb`, plus `agyhub_summaries_proto.pb` if present) right before the
/// shared local CLI server (`agy server`) restarts so `collectInterruptedConversationsLocked`
/// resumes in-flight CLI turns automatically on the new account.
pub fn preserve_cli_interrupted_cascades(cascade_ids: &[String]) -> Result<usize, String> {
    let Some(cli_dir) = default_antigravity_cli_data_dir() else {
        return Ok(0);
    };
    preserve_cli_interrupted_cascades_in_dir(&cli_dir, cascade_ids)
}

pub fn preserve_cli_interrupted_cascades_in_dir(
    cli_dir: &Path,
    cascade_ids: &[String],
) -> Result<usize, String> {
    let count = apply_staggered_cascade_checkpoint_in_dir_with_proto(
        cli_dir,
        CLI_SUMMARIES_PROTO_FILE,
        cascade_ids,
        &[],
    )?;
    if cli_dir.join(SUMMARIES_PROTO_FILE).exists() {
        let _ = apply_staggered_cascade_checkpoint_in_dir_with_proto(
            cli_dir,
            SUMMARIES_PROTO_FILE,
            cascade_ids,
            &[],
        );
    }
    Ok(count)
}

/// Atomically stamp `active_ids` as `CASCADE_RUN_STATUS_RUNNING` (`not_fully_idle = true`) while
/// temporarily holding `demoted_idle_ids` at `CASCADE_RUN_STATUS_IDLE` (`not_fully_idle = false`)
/// across both `conversation_summaries.db` and `agyhub_summaries_proto.pb`.
///
/// Used by Per-Host Staggered Checkpoint Handoff during Multi-IDE Clean Restart: because `agy.exe`'s
/// `jetbox_summaries_store.(*Store).Init()` reads `agyhub_summaries_proto.pb` without `--add-dir`
/// workspace filtering, each IDE is launched with ONLY its own cascades marked `RUNNING` until its
/// `daemon/hub_<port>.json` registration confirms `Store.Init()` has completed.
pub fn apply_staggered_cascade_checkpoint(
    active_ids: &[String],
    demoted_idle_ids: &[String],
) -> Result<usize, String> {
    let Some(ag_dir) = default_antigravity_data_dir() else {
        return Ok(0);
    };
    apply_staggered_cascade_checkpoint_in_dir(&ag_dir, active_ids, demoted_idle_ids)
}

pub fn apply_staggered_cascade_checkpoint_in_dir(
    ag_dir: &Path,
    active_ids: &[String],
    demoted_idle_ids: &[String],
) -> Result<usize, String> {
    apply_staggered_cascade_checkpoint_in_dir_with_proto(
        ag_dir,
        SUMMARIES_PROTO_FILE,
        active_ids,
        demoted_idle_ids,
    )
}

struct SqliteStaggeredBlobs {
    patched: Vec<(String, Vec<u8>)>,
    demoted: Vec<(String, Vec<u8>)>,
}

fn apply_sqlite_staggered_updates(
    ag_dir: &Path,
    sqlite_path: &Path,
    valid_ids: &[String],
    valid_demoted: &[String],
) -> Result<SqliteStaggeredBlobs, rusqlite::Error> {
    let mut conn = Connection::open_with_flags(
        sqlite_path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    conn.busy_timeout(Duration::from_millis(2_000))?;

    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let mut pending_demoted: Vec<(String, Vec<u8>)> = Vec::new();
    let mut pending_patched: Vec<(String, Vec<u8>)> = Vec::new();

    // Demote sibling cascades FIRST, then promote active cascades within a single IMMEDIATE
    // transaction so no concurrent hub reader can ever observe both windows marked RUNNING.
    for cid in valid_demoted {
        let row: Option<Option<Vec<u8>>> = tx
            .query_row(
                "SELECT raw_summary FROM conversation_summaries WHERE conversation_id = ?1",
                params![cid],
                |r| r.get(0),
            )
            .optional()?;

        if let Some(raw_opt) = row {
            if let Some(ref blob) = raw_opt.filter(|b| !b.is_empty()) {
                if let Ok(idle_blob) = patch_summary_proto_as_temporarily_idle(blob) {
                    tx.execute(
                        "UPDATE conversation_summaries SET status = 'CASCADE_RUN_STATUS_IDLE', not_fully_idle = 0, killed = 0, raw_summary = ?1 WHERE conversation_id = ?2",
                        params![&idle_blob, cid],
                    )?;
                    pending_demoted.push((cid.clone(), idle_blob));
                    continue;
                }
            }
            tx.execute(
                "UPDATE conversation_summaries SET status = 'CASCADE_RUN_STATUS_IDLE', not_fully_idle = 0, killed = 0 WHERE conversation_id = ?1",
                params![cid],
            )?;
        }
    }

    for cid in valid_ids {
        let row: Option<(String, i64, Option<Vec<u8>>)> = tx
            .query_row(
                "SELECT title, step_count, raw_summary FROM conversation_summaries WHERE conversation_id = ?1",
                params![cid],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;

        if let Some((title, step_count, raw_opt)) = row {
            let auth_meta = read_authoritative_trajectory_meta(ag_dir, cid);
            let auth_tid = auth_meta.as_ref().map(|(t, _)| t.as_str());
            let auth_steps = auth_meta.as_ref().map(|(_, s)| *s).or(Some(step_count));
            let effective_steps = auth_steps.unwrap_or(step_count);
            let fallback_tid = auth_tid.unwrap_or(cid);
            let patched_blob = match raw_opt {
                Some(ref blob) if !blob.is_empty() => {
                    patch_summary_proto_with_meta(blob, auth_tid, auth_steps).unwrap_or_else(|_| {
                        build_minimal_summary_proto(fallback_tid, &title, effective_steps)
                    })
                }
                _ => build_minimal_summary_proto(fallback_tid, &title, effective_steps),
            };
            tx.execute(
                "UPDATE conversation_summaries SET step_count = ?1, status = 'CASCADE_RUN_STATUS_RUNNING', not_fully_idle = 1, killed = 0, raw_summary = ?2 WHERE conversation_id = ?3",
                params![effective_steps, &patched_blob, cid],
            )?;
            pending_patched.push((cid.clone(), patched_blob));
        }
    }

    tx.commit()?;
    Ok(SqliteStaggeredBlobs {
        patched: pending_patched,
        demoted: pending_demoted,
    })
}

pub fn apply_staggered_cascade_checkpoint_in_dir_with_proto(
    ag_dir: &Path,
    proto_file_name: &str,
    active_ids: &[String],
    demoted_idle_ids: &[String],
) -> Result<usize, String> {
    let mut valid_ids: Vec<String> = Vec::new();
    let mut seen_active: HashSet<String> = HashSet::new();
    for raw in active_ids {
        let trimmed = raw.trim();
        if is_valid_cascade_id(trimmed) && seen_active.insert(trimmed.to_string()) {
            valid_ids.push(trimmed.to_string());
        }
    }

    let mut valid_demoted: Vec<String> = Vec::new();
    let mut seen_demoted: HashSet<String> = HashSet::new();
    for raw in demoted_idle_ids {
        let trimmed = raw.trim();
        if is_valid_cascade_id(trimmed)
            && !seen_active.contains(trimmed)
            && seen_demoted.insert(trimmed.to_string())
        {
            valid_demoted.push(trimmed.to_string());
        }
    }

    if (valid_ids.is_empty() && valid_demoted.is_empty()) || !ag_dir.exists() {
        return Ok(0);
    }

    // 1. Update `conversation_summaries.db` (if present) inside a single IMMEDIATE transaction
    //    (demotions first, then promotions) and record patched blobs ONLY after commit succeeds
    //    so `agyhub_summaries_proto.pb` stays consistent with committed SQLite state.
    let mut patched_from_sqlite: Vec<(String, Vec<u8>)> = Vec::new();
    let mut demoted_from_sqlite: Vec<(String, Vec<u8>)> = Vec::new();
    let sqlite_path = ag_dir.join(SUMMARIES_SQLITE_FILE);
    if sqlite_path.exists() {
        match apply_sqlite_staggered_updates(ag_dir, &sqlite_path, &valid_ids, &valid_demoted) {
            Ok(blobs) => {
                patched_from_sqlite = blobs.patched;
                demoted_from_sqlite = blobs.demoted;
            }
            Err(err) => {
                tracing::warn!(
                    path = %sqlite_path.display(),
                    error = %err,
                    "Failed applying staggered cascade checkpoint to conversation_summaries.db"
                );
            }
        }
    }

    // 2. Patch (or create if SQLite had the summary) the target summaries protobuf file
    //    (`agyhub_summaries_proto.pb` or `jetbox_summaries_proto.pb`), which
    //    `jetbox_summaries_store.collectInterruptedConversationsLocked` reads on startup.
    let pb_path = ag_dir.join(proto_file_name);
    let existing_pb = if pb_path.exists() {
        fs::read(&pb_path).map_err(|e| format!("Failed reading {}: {}", proto_file_name, e))?
    } else {
        Vec::new()
    };

    let target_set: HashSet<&str> = valid_ids.iter().map(String::as_str).collect();
    let demoted_set: HashSet<&str> = valid_demoted.iter().map(String::as_str).collect();
    let mut out_pb = Vec::with_capacity(existing_pb.len().saturating_add(1024));
    let mut patched_in_pb: HashSet<String> = HashSet::new();
    let mut demoted_in_pb = 0usize;
    let mut mtime_updated_in_pb: HashSet<String> = HashSet::new();

    // Parse existing `SummariesState` losslessly; if corrupt, bail out safely without clobbering.
    let mut offset = 0usize;
    while offset < existing_pb.len() {
        let field_start = offset;
        let (tag, after_tag) = read_varint_checked(&existing_pb, offset)?;
        let wire_type = (tag & 7) as u8;
        let field_num = u32::try_from(tag >> 3).unwrap_or(u32::MAX);
        let field_end = skip_field_checked(&existing_pb, after_tag, wire_type)?;

        if field_num == 1 && wire_type == 2 {
            let (len_u64, content_start) = read_varint_checked(&existing_pb, after_tag)?;
            let len =
                usize::try_from(len_u64).map_err(|_| "SummariesEntry exceeds usize".to_string())?;
            let end = content_start
                .checked_add(len)
                .ok_or_else(|| "SummariesEntry slice overflow".to_string())?;
            let entry_bytes = existing_pb
                .get(content_start..end)
                .ok_or_else(|| "Truncated SummariesEntry".to_string())?;
            let (key, val) = parse_map_entry_string_bytes(entry_bytes)?;
            if target_set.contains(key.as_str()) {
                let patched = if let Some((_, sql_blob)) =
                    patched_from_sqlite.iter().find(|(id, _)| id == &key)
                {
                    sql_blob.clone()
                } else {
                    let auth_meta = read_authoritative_trajectory_meta(ag_dir, &key);
                    patch_summary_proto_with_meta(
                        &val,
                        auth_meta.as_ref().map(|(t, _)| t.as_str()),
                        auth_meta.as_ref().map(|(_, s)| *s),
                    )?
                };
                out_pb.extend_from_slice(&encode_summaries_map_entry(&key, &patched));
                patched_in_pb.insert(key);
            } else if demoted_set.contains(key.as_str()) {
                let idle_blob = if let Some((_, sql_idle)) =
                    demoted_from_sqlite.iter().find(|(id, _)| id == &key)
                {
                    sql_idle.clone()
                } else {
                    patch_summary_proto_as_temporarily_idle(&val)?
                };
                out_pb.extend_from_slice(&encode_summaries_map_entry(&key, &idle_blob));
                demoted_in_pb += 1;
            } else if let Some(raw_slice) = existing_pb.get(field_start..field_end) {
                out_pb.extend_from_slice(raw_slice);
            }
        } else if field_num == 2 && wire_type == 2 {
            let (len_u64, content_start) = read_varint_checked(&existing_pb, after_tag)?;
            let len = usize::try_from(len_u64)
                .map_err(|_| "FileModTimesEntry exceeds usize".to_string())?;
            let end = content_start
                .checked_add(len)
                .ok_or_else(|| "FileModTimesEntry slice overflow".to_string())?;
            let entry_bytes = existing_pb
                .get(content_start..end)
                .ok_or_else(|| "Truncated FileModTimesEntry".to_string())?;
            let (key, old_mtime) = parse_map_entry_string_varint(entry_bytes)?;
            if target_set.contains(key.as_str()) {
                let fresh_mtime = conversation_file_mtime_secs(ag_dir, &key).unwrap_or(old_mtime);
                out_pb.extend_from_slice(&encode_file_mtime_map_entry(&key, fresh_mtime));
                mtime_updated_in_pb.insert(key);
            } else if let Some(raw_slice) = existing_pb.get(field_start..field_end) {
                out_pb.extend_from_slice(raw_slice);
            }
        } else if let Some(raw_slice) = existing_pb.get(field_start..field_end) {
            out_pb.extend_from_slice(raw_slice);
        }

        offset = field_end;
    }

    // Append any active conversation that had flushed to SQLite (or `.db` file on disk)
    // before `agyhub_summaries_proto.pb`'s debounced checkpoint wrote its first entry.
    for cid in &valid_ids {
        if !patched_in_pb.contains(cid) {
            if let Some((_, sql_blob)) = patched_from_sqlite.iter().find(|(id, _)| id == cid) {
                out_pb.extend_from_slice(&encode_summaries_map_entry(cid, sql_blob));
                patched_in_pb.insert(cid.clone());
            } else if conversation_file_mtime_secs(ag_dir, cid).is_some() {
                let auth_meta = read_authoritative_trajectory_meta(ag_dir, cid);
                let auth_tid = auth_meta.as_ref().map(|(t, _)| t.as_str()).unwrap_or(cid);
                let auth_steps = auth_meta.as_ref().map(|(_, s)| *s).unwrap_or(0);
                let minimal = build_minimal_summary_proto(auth_tid, "", auth_steps);
                out_pb.extend_from_slice(&encode_summaries_map_entry(cid, &minimal));
                patched_in_pb.insert(cid.clone());
            }
        }
        if patched_in_pb.contains(cid) && !mtime_updated_in_pb.contains(cid) {
            if let Some(mtime) = conversation_file_mtime_secs(ag_dir, cid) {
                out_pb.extend_from_slice(&encode_file_mtime_map_entry(cid, mtime));
            }
        }
    }

    if !patched_in_pb.is_empty() || demoted_in_pb > 0 {
        write_file_atomic(&pb_path, &out_pb)?;
    }

    Ok(patched_in_pb.len())
}

/// Snapshot current `daemon/hub_*.json` discovery filenames so the post-relaunch guard can detect
/// the exact moment the newly relaunched IDE's `agy --hub` writes its discovery file.
pub fn snapshot_hub_discovery_files() -> HashSet<String> {
    let Some(ag_dir) = default_antigravity_data_dir() else {
        return HashSet::new();
    };
    snapshot_hub_discovery_files_in_dir(&ag_dir)
}

pub fn snapshot_hub_discovery_files_in_dir(ag_dir: &Path) -> HashSet<String> {
    let Ok(entries) = fs::read_dir(ag_dir.join(DAEMON_DIR)) else {
        return HashSet::new();
    };
    entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().to_string();
            if !name.starts_with("hub_") || !name.ends_with(".json") {
                return None;
            }
            let raw = fs::read_to_string(e.path()).ok()?;
            let parsed: Value = serde_json::from_str(raw.trim()).ok()?;
            if let Some(pid) = parsed.get("pid").and_then(Value::as_u64).filter(|&p| p > 0) {
                Some(format!("{}:{}", name, pid))
            } else {
                Some(name)
            }
        })
        .collect()
}

fn parse_summary_proto_flags(raw: &[u8]) -> Option<(bool, bool, bool)> {
    let mut offset = 0usize;
    let mut is_running = false;
    let mut not_fully_idle = false;
    let mut killed = false;

    while offset < raw.len() {
        let (tag, after_tag) = read_varint_checked(raw, offset).ok()?;
        let wire_type = (tag & 7) as u8;
        let field_num = u32::try_from(tag >> 3).unwrap_or(u32::MAX);
        let field_end = skip_field_checked(raw, after_tag, wire_type).ok()?;
        if wire_type == 0 {
            let (v, _) = read_varint_checked(raw, after_tag).ok()?;
            match field_num {
                5 => is_running = v == CASCADE_RUN_STATUS_RUNNING,
                21 => not_fully_idle = v != 0,
                23 => killed = v != 0,
                _ => {}
            }
        }
        offset = field_end;
    }

    Some((is_running, not_fully_idle, killed))
}

fn summary_proto_has_active_running_flags(raw: &[u8]) -> bool {
    parse_summary_proto_flags(raw)
        .is_some_and(|(is_running, not_fully_idle, killed)| is_running && not_fully_idle && !killed)
}

fn summary_proto_has_any_active_flag(raw: &[u8]) -> bool {
    match parse_summary_proto_flags(raw) {
        Some((is_running, not_fully_idle, _killed)) => is_running || not_fully_idle,
        None => true,
    }
}

/// Fast check verifying whether every target `cascade_id` in `agyhub_summaries_proto.pb` still
/// carries `status = RUNNING (2)`, `not_fully_idle = true`, and `killed = false` (i.e. was NOT
/// overwritten back to `IDLE` by a sibling open IDE's `agy --hub` periodic flush while the
/// restarted IDE is booting).
pub fn all_cascades_marked_running_in_pb(ag_dir: &Path, cascade_ids: &[String]) -> bool {
    all_cascades_marked_running_in_proto_file(ag_dir, SUMMARIES_PROTO_FILE, cascade_ids)
}

pub fn all_cascades_marked_running_in_proto_file(
    ag_dir: &Path,
    proto_file_name: &str,
    cascade_ids: &[String],
) -> bool {
    let pb_path = ag_dir.join(proto_file_name);
    let Ok(pb) = fs::read(pb_path) else {
        return false;
    };

    let targets: HashSet<&str> = cascade_ids
        .iter()
        .map(|s| s.trim())
        .filter(|s| is_valid_cascade_id(s))
        .collect();
    if targets.is_empty() {
        return true;
    }

    let mut state_by_key: HashMap<String, bool> = HashMap::new();
    let mut offset = 0usize;
    while offset < pb.len() {
        let Ok((tag, after_tag)) = read_varint_checked(&pb, offset) else {
            return false;
        };
        let wire_type = (tag & 7) as u8;
        let field_num = u32::try_from(tag >> 3).unwrap_or(u32::MAX);
        let Ok(field_end) = skip_field_checked(&pb, after_tag, wire_type) else {
            return false;
        };

        if field_num == 1 && wire_type == 2 {
            let Ok((len_u64, content_start)) = read_varint_checked(&pb, after_tag) else {
                return false;
            };
            let Ok(len) = usize::try_from(len_u64) else {
                return false;
            };
            let Some(end) = content_start.checked_add(len) else {
                return false;
            };
            let Some(entry_bytes) = pb.get(content_start..end) else {
                return false;
            };
            let Ok((key, val)) = parse_map_entry_string_bytes(entry_bytes) else {
                return false;
            };
            if targets.contains(key.as_str()) {
                state_by_key.insert(key, summary_proto_has_active_running_flags(&val));
            }
        }
        offset = field_end;
    }

    targets
        .iter()
        .all(|t| state_by_key.get(*t).copied().unwrap_or(false))
}

/// Fast check verifying that NONE of `demoted_ids` in `agyhub_summaries_proto.pb` carries active
/// `RUNNING` or `not_fully_idle` flags (preventing an already-booted IDE's periodic flush from
/// re-exposing its cascade as active while the next IDE in a staggered multi-IDE relaunch is booting).
pub fn no_cascades_marked_running_in_pb(ag_dir: &Path, demoted_ids: &[String]) -> bool {
    let demoted: HashSet<&str> = demoted_ids
        .iter()
        .map(|s| s.trim())
        .filter(|s| is_valid_cascade_id(s))
        .collect();
    if demoted.is_empty() {
        return true;
    }

    let pb_path = ag_dir.join(SUMMARIES_PROTO_FILE);
    let Ok(pb) = fs::read(pb_path) else {
        return true;
    };

    let mut active_by_key: HashMap<String, bool> = HashMap::new();
    let mut offset = 0usize;
    while offset < pb.len() {
        let Ok((tag, after_tag)) = read_varint_checked(&pb, offset) else {
            return false;
        };
        let wire_type = (tag & 7) as u8;
        let field_num = u32::try_from(tag >> 3).unwrap_or(u32::MAX);
        let Ok(field_end) = skip_field_checked(&pb, after_tag, wire_type) else {
            return false;
        };

        if field_num == 1 && wire_type == 2 {
            let Ok((len_u64, content_start)) = read_varint_checked(&pb, after_tag) else {
                return false;
            };
            let Ok(len) = usize::try_from(len_u64) else {
                return false;
            };
            let Some(end) = content_start.checked_add(len) else {
                return false;
            };
            let Some(entry_bytes) = pb.get(content_start..end) else {
                return false;
            };
            let Ok((key, val)) = parse_map_entry_string_bytes(entry_bytes) else {
                return false;
            };
            if demoted.contains(key.as_str()) {
                active_by_key.insert(key, summary_proto_has_any_active_flag(&val));
            }
        }
        offset = field_end;
    }

    !active_by_key.values().any(|&has_active| has_active)
}

/// Verify that every target `cascade_id` present in `conversation_summaries.db` still carries
/// `status = 'CASCADE_RUN_STATUS_RUNNING'`, `not_fully_idle = 1`, `killed = 0`, and active flags
/// in `raw_summary` (protecting `agy 2.43+` `isSQLiteFirstEnabled` startup reads).
pub fn all_cascades_marked_running_in_sqlite(ag_dir: &Path, cascade_ids: &[String]) -> bool {
    let targets: Vec<&str> = cascade_ids
        .iter()
        .map(|s| s.trim())
        .filter(|s| is_valid_cascade_id(s))
        .collect();
    if targets.is_empty() {
        return true;
    }

    let sqlite_path = ag_dir.join(SUMMARIES_SQLITE_FILE);
    if !sqlite_path.exists() {
        return true;
    }

    let Ok(conn) = Connection::open_with_flags(&sqlite_path, OpenFlags::SQLITE_OPEN_READ_ONLY)
    else {
        return false;
    };
    let _ = conn.busy_timeout(Duration::from_millis(200));

    for cid in targets {
        struct SqliteActiveRow {
            status: String,
            not_fully_idle: i64,
            killed: i64,
            raw_summary: Option<Vec<u8>>,
        }
        let row = conn
            .query_row(
                "SELECT status, not_fully_idle, killed, raw_summary FROM conversation_summaries WHERE conversation_id = ?1",
                params![cid],
                |r| {
                    Ok(SqliteActiveRow {
                        status: r.get(0)?,
                        not_fully_idle: r.get(1)?,
                        killed: r.get(2)?,
                        raw_summary: r.get(3)?,
                    })
                },
            )
            .optional();
        match row {
            Ok(Some(row)) => {
                if row.status != "CASCADE_RUN_STATUS_RUNNING"
                    || row.not_fully_idle == 0
                    || row.killed != 0
                {
                    return false;
                }
                if let Some(blob) = row.raw_summary.filter(|b| !b.is_empty()) {
                    if !summary_proto_has_active_running_flags(&blob) {
                        return false;
                    }
                }
            }
            Ok(None) => {}
            Err(_) => return false,
        }
    }

    true
}

/// Verify that NONE of `demoted_ids` in `conversation_summaries.db` carries active `RUNNING` flags.
pub fn no_cascades_marked_running_in_sqlite(ag_dir: &Path, demoted_ids: &[String]) -> bool {
    let demoted: Vec<&str> = demoted_ids
        .iter()
        .map(|s| s.trim())
        .filter(|s| is_valid_cascade_id(s))
        .collect();
    if demoted.is_empty() {
        return true;
    }

    let sqlite_path = ag_dir.join(SUMMARIES_SQLITE_FILE);
    if !sqlite_path.exists() {
        return true;
    }

    let Ok(conn) = Connection::open_with_flags(&sqlite_path, OpenFlags::SQLITE_OPEN_READ_ONLY)
    else {
        return false;
    };
    let _ = conn.busy_timeout(Duration::from_millis(200));

    for cid in demoted {
        struct SqliteDemotedRow {
            status: String,
            not_fully_idle: i64,
            raw_summary: Option<Vec<u8>>,
        }
        let row = conn
            .query_row(
                "SELECT status, not_fully_idle, raw_summary FROM conversation_summaries WHERE conversation_id = ?1",
                params![cid],
                |r| {
                    Ok(SqliteDemotedRow {
                        status: r.get(0)?,
                        not_fully_idle: r.get(1)?,
                        raw_summary: r.get(2)?,
                    })
                },
            )
            .optional();
        match row {
            Ok(Some(row)) => {
                if row.status == "CASCADE_RUN_STATUS_RUNNING"
                    || row.status == "CASCADE_RUN_STATUS_BUSY"
                    || row.status == "CASCADE_RUN_STATUS_CANCELING"
                    || row.not_fully_idle != 0
                {
                    return false;
                }
                if let Some(blob) = row.raw_summary.filter(|b| !b.is_empty()) {
                    if summary_proto_has_any_active_flag(&blob) {
                        return false;
                    }
                }
            }
            Ok(None) => {}
            Err(_) => return false,
        }
    }

    true
}

/// Guard the preserved `RUNNING` checkpoints in `agyhub_summaries_proto.pb` & `conversation_summaries.db`
/// during the `~3–7s` window while the relaunched IDE boots its Extension Host and spawns its new
/// `agy --hub` subprocess.
pub fn guard_interrupted_cascades_until_new_hub_starts(
    cascade_ids: &[String],
    baseline_hub_files: &HashSet<String>,
    max_wait: Duration,
) -> usize {
    guard_staggered_cascades_until_new_hub_starts(cascade_ids, &[], baseline_hub_files, 1, max_wait)
}

pub fn guard_interrupted_cascades_in_dir(
    ag_dir: &Path,
    cascade_ids: &[String],
    baseline_hub_files: &HashSet<String>,
    max_wait: Duration,
    poll_interval: Duration,
) -> usize {
    guard_staggered_cascades_in_dir(
        ag_dir,
        cascade_ids,
        &[],
        baseline_hub_files,
        1,
        max_wait,
        poll_interval,
    )
}

pub fn guard_staggered_cascades_until_new_hub_starts(
    active_ids: &[String],
    demoted_idle_ids: &[String],
    baseline_hub_files: &HashSet<String>,
    expected_new_hubs: usize,
    max_wait: Duration,
) -> usize {
    let Some(ag_dir) = default_antigravity_data_dir() else {
        return 0;
    };
    guard_staggered_cascades_in_dir(
        &ag_dir,
        active_ids,
        demoted_idle_ids,
        baseline_hub_files,
        expected_new_hubs,
        max_wait,
        Duration::from_millis(GUARD_POLL_INTERVAL_MS),
    )
}

pub fn guard_staggered_cascades_in_dir(
    ag_dir: &Path,
    active_ids: &[String],
    demoted_idle_ids: &[String],
    baseline_hub_files: &HashSet<String>,
    expected_new_hubs: usize,
    max_wait: Duration,
    poll_interval: Duration,
) -> usize {
    let valid_active: Vec<String> = active_ids
        .iter()
        .map(|s| s.trim().to_string())
        .filter(|s| is_valid_cascade_id(s))
        .collect();
    let valid_demoted: Vec<String> = demoted_idle_ids
        .iter()
        .map(|s| s.trim().to_string())
        .filter(|s| is_valid_cascade_id(s) && !valid_active.contains(s))
        .collect();

    if (valid_active.is_empty() && valid_demoted.is_empty()) || !ag_dir.exists() {
        return 0;
    }

    let required_new_hubs = expected_new_hubs.max(1);
    let deadline = Instant::now() + max_wait;
    let mut reapplied = 0usize;
    let mut target_hubs_seen_at: Option<Instant> = None;

    while Instant::now() < deadline {
        let active_ok = all_cascades_marked_running_in_pb(ag_dir, &valid_active)
            && all_cascades_marked_running_in_sqlite(ag_dir, &valid_active);
        let demoted_ok = no_cascades_marked_running_in_pb(ag_dir, &valid_demoted)
            && no_cascades_marked_running_in_sqlite(ag_dir, &valid_demoted);
        if (!active_ok || !demoted_ok)
            && apply_staggered_cascade_checkpoint_in_dir(ag_dir, &valid_active, &valid_demoted)
                .is_ok()
        {
            reapplied = reapplied.saturating_add(1);
        }

        match target_hubs_seen_at {
            Some(seen_at) => {
                if seen_at.elapsed() >= Duration::from_millis(GUARD_POST_HUB_SETTLE_MS) {
                    break;
                }
            }
            None => {
                let current_hubs = snapshot_hub_discovery_files_in_dir(ag_dir);
                let new_count = current_hubs
                    .iter()
                    .filter(|f| !baseline_hub_files.contains(*f))
                    .count();
                if new_count >= required_new_hubs {
                    target_hubs_seen_at = Some(Instant::now());
                }
            }
        }

        thread::sleep(poll_interval);
    }

    reapplied
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn validates_cascade_ids_strictly_against_path_traversal() {
        assert!(is_valid_cascade_id("e19dfda0-68da-4498-8e9e-4b38646440cf"));
        assert!(is_valid_cascade_id("cascade_123"));
        assert!(!is_valid_cascade_id(""));
        assert!(!is_valid_cascade_id("../etc/passwd"));
        assert!(!is_valid_cascade_id("a/b"));
        assert!(!is_valid_cascade_id("a\\b"));
        assert!(!is_valid_cascade_id(&"x".repeat(129)));
    }

    #[test]
    fn patches_idle_user_canceled_summary_to_interrupted_running_losslessly() {
        let mut idle_summary = Vec::new();
        idle_summary.extend_from_slice(&codec::encode_string_tag(1, "Scan architecture"));
        idle_summary.extend_from_slice(&codec::encode_varint_tag(2, 41));
        idle_summary.extend_from_slice(&codec::encode_string_tag(
            4,
            "bddf76ac-147f-44cf-8ed7-1d5f4cc12804",
        ));
        idle_summary.extend_from_slice(&codec::encode_varint_tag(5, 1)); // IDLE
        idle_summary.extend_from_slice(&codec::encode_varint_tag(22, 4));
        idle_summary.extend_from_slice(&codec::encode_varint_tag(23, 1)); // stale killed
        idle_summary.extend_from_slice(&codec::encode_varint_tag(
            28,
            EXECUTOR_TERMINATION_REASON_USER_CANCELED,
        ));

        let patched = patch_summary_proto_as_interrupted_running(&idle_summary).unwrap();

        // Walk patched wire bytes and assert exact field values
        let mut offset = 0usize;
        let mut status = None;
        let mut not_fully_idle = None;
        let mut killed = None;
        let mut interrupted = None;
        let mut term_reason = None;
        let mut title = None;

        while offset < patched.len() {
            let (tag, after_tag) = read_varint_checked(&patched, offset).unwrap();
            let wt = (tag & 7) as u8;
            let fn_num = (tag >> 3) as u32;
            let next = skip_field_checked(&patched, after_tag, wt).unwrap();
            if wt == 0 {
                let (v, _) = read_varint_checked(&patched, after_tag).unwrap();
                match fn_num {
                    5 => status = Some(v),
                    21 => not_fully_idle = Some(v),
                    23 => killed = Some(v),
                    25 => interrupted = Some(v),
                    28 => term_reason = Some(v),
                    _ => {}
                }
            } else if wt == 2 && fn_num == 1 {
                let (len, start) = read_varint_checked(&patched, after_tag).unwrap();
                title = Some(
                    std::str::from_utf8(&patched[start..start + (len as usize)])
                        .unwrap()
                        .to_string(),
                );
            }
            offset = next;
        }

        assert_eq!(title.as_deref(), Some("Scan architecture"));
        assert_eq!(status, Some(CASCADE_RUN_STATUS_RUNNING));
        assert_eq!(not_fully_idle, Some(1));
        assert_eq!(killed, None);
        assert_eq!(interrupted, Some(1));
        assert_eq!(term_reason, Some(EXECUTOR_TERMINATION_REASON_NO_TOOL_CALL));
    }

    #[test]
    fn preserves_running_cascades_across_both_sqlite_and_proto_checkpoint_without_touching_siblings(
    ) {
        let tmp = TempDir::new().unwrap();
        let ag_dir = tmp.path();
        let conv_dir = ag_dir.join(CONVERSATIONS_DIR);
        fs::create_dir_all(&conv_dir).unwrap();

        let target_cid = "e19dfda0-68da-4498-8e9e-4b38646440cf";
        let sibling_cid = "8937e2f3-8669-452b-b9d5-28e104b95fc1";
        fs::write(conv_dir.join(format!("{}.db", target_cid)), b"sqlite-dummy").unwrap();

        // Seed `conversation_summaries.db` with both target (stale IDLE) and sibling (IDLE)
        let sql_path = ag_dir.join(SUMMARIES_SQLITE_FILE);
        let conn = Connection::open(&sql_path).unwrap();
        conn.execute_batch(
            "CREATE TABLE conversation_summaries (
                conversation_id TEXT PRIMARY KEY,
                title TEXT NOT NULL DEFAULT '',
                step_count INTEGER NOT NULL DEFAULT 0,
                status TEXT NOT NULL DEFAULT '',
                not_fully_idle NUMERIC NOT NULL DEFAULT 0,
                killed NUMERIC NOT NULL DEFAULT 0,
                raw_summary BLOB
            );",
        )
        .unwrap();

        let mut target_idle = codec::encode_string_tag(1, "Target Chat");
        target_idle.extend_from_slice(&codec::encode_varint_tag(5, 1)); // IDLE
        let mut sibling_idle = codec::encode_string_tag(1, "Sibling Chat");
        sibling_idle.extend_from_slice(&codec::encode_varint_tag(5, 1)); // IDLE

        conn.execute(
            "INSERT INTO conversation_summaries VALUES (?1, 'Target Chat', 41, 'CASCADE_RUN_STATUS_IDLE', 0, 0, ?2)",
            params![target_cid, &target_idle],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO conversation_summaries VALUES (?1, 'Sibling Chat', 12, 'CASCADE_RUN_STATUS_IDLE', 0, 0, ?2)",
            params![sibling_cid, &sibling_idle],
        )
        .unwrap();
        drop(conn);

        // Seed `agyhub_summaries_proto.pb` with ONLY sibling_cid initially (simulating un-flushed target_cid!)
        let initial_pb = encode_summaries_map_entry(sibling_cid, &sibling_idle);
        fs::write(ag_dir.join(SUMMARIES_PROTO_FILE), &initial_pb).unwrap();

        let count =
            preserve_interrupted_cascades_in_dir(ag_dir, &[target_cid.to_string()]).unwrap();
        assert_eq!(count, 1);

        // Verify SQLite: target upgraded to RUNNING + not_fully_idle=1; sibling untouched!
        let conn = Connection::open(&sql_path).unwrap();
        let (t_status, t_nfi): (String, i64) = conn
            .query_row(
                "SELECT status, not_fully_idle FROM conversation_summaries WHERE conversation_id = ?",
                params![target_cid],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        let (s_status, s_nfi): (String, i64) = conn
            .query_row(
                "SELECT status, not_fully_idle FROM conversation_summaries WHERE conversation_id = ?",
                params![sibling_cid],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(t_status, "CASCADE_RUN_STATUS_RUNNING");
        assert_eq!(t_nfi, 1);
        assert_eq!(s_status, "CASCADE_RUN_STATUS_IDLE");
        assert_eq!(s_nfi, 0);

        // Verify `agyhub_summaries_proto.pb` now has BOTH entries, with target marked RUNNING and sibling still IDLE
        let updated_pb = fs::read(ag_dir.join(SUMMARIES_PROTO_FILE)).unwrap();
        let summary_entries = codec::collect_tag_bytes(&updated_pb, 1);
        assert_eq!(summary_entries.len(), 2);

        let mut found_target = false;
        let mut found_sibling = false;
        for entry in summary_entries {
            let (k, v) = parse_map_entry_string_bytes(&entry).unwrap();
            if k == target_cid {
                found_target = true;
                // Contains field 5 = 2 (0x28 0x02) and field 21 = 1 (0xa8 0x01 0x01)
                assert!(v.windows(2).any(|w| w == [0x28, 0x02]));
                assert!(v.windows(3).any(|w| w == [0xA8, 0x01, 0x01]));
            } else if k == sibling_cid {
                found_sibling = true;
                assert!(v.windows(2).any(|w| w == [0x28, 0x01]));
                assert!(!v.windows(3).any(|w| w == [0xA8, 0x01, 0x01]));
            }
        }
        assert!(found_target && found_sibling);
    }

    #[test]
    fn guard_reapplies_running_checkpoint_when_sibling_hub_overwrites_pb_and_syncs_authoritative_trajectory_meta(
    ) {
        let tmp = TempDir::new().unwrap();
        let ag_dir = tmp.path();
        let conv_dir = ag_dir.join(CONVERSATIONS_DIR);
        let daemon_dir = ag_dir.join(DAEMON_DIR);
        fs::create_dir_all(&conv_dir).unwrap();
        fs::create_dir_all(&daemon_dir).unwrap();

        let target_cid = "e19dfda0-68da-4498-8e9e-4b38646440cf";
        let real_traj_id = "8028a724-73cb-4e59-a13c-456719a08ef2";
        let stale_traj_id = "dcb2c3ed-7ced-4d9d-81a4-160dc009848c";

        // 1. Create a real SQLite trajectory file `conversations/<cid>.db` with `trajectory_meta` & 33 steps
        let traj_db = conv_dir.join(format!("{}.db", target_cid));
        let tconn = Connection::open(&traj_db).unwrap();
        tconn
            .execute_batch(
                "CREATE TABLE trajectory_meta (trajectory_id TEXT, cascade_id TEXT);
                 CREATE TABLE steps (idx INTEGER PRIMARY KEY);",
            )
            .unwrap();
        tconn
            .execute(
                "INSERT INTO trajectory_meta VALUES (?1, ?2)",
                params![real_traj_id, target_cid],
            )
            .unwrap();
        for idx in 0..33 {
            tconn
                .execute("INSERT INTO steps VALUES (?1)", params![idx])
                .unwrap();
        }
        drop(tconn);

        // 2. Seed `conversation_summaries.db` and `agyhub_summaries_proto.pb` with stale sibling-hub IDLE state
        //    (step_count=45, trajectory_id=stale_traj_id, status=IDLE)
        let sql_path = ag_dir.join(SUMMARIES_SQLITE_FILE);
        let sconn = Connection::open(&sql_path).unwrap();
        sconn
            .execute_batch(
                "CREATE TABLE conversation_summaries (
                    conversation_id TEXT PRIMARY KEY,
                    title TEXT NOT NULL DEFAULT '',
                    step_count INTEGER NOT NULL DEFAULT 0,
                    status TEXT NOT NULL DEFAULT '',
                    not_fully_idle NUMERIC NOT NULL DEFAULT 0,
                    killed NUMERIC NOT NULL DEFAULT 0,
                    raw_summary BLOB
                );",
            )
            .unwrap();

        let mut stale_idle = codec::encode_string_tag(1, "Scan code");
        stale_idle.extend_from_slice(&codec::encode_varint_tag(2, 45));
        stale_idle.extend_from_slice(&codec::encode_string_tag(4, stale_traj_id));
        stale_idle.extend_from_slice(&codec::encode_varint_tag(5, 1)); // IDLE

        sconn
            .execute(
                "INSERT INTO conversation_summaries VALUES (?1, 'Scan code', 45, 'CASCADE_RUN_STATUS_IDLE', 0, 0, ?2)",
                params![target_cid, &stale_idle],
            )
            .unwrap();
        drop(sconn);

        fs::write(daemon_dir.join("hub_53381.json"), b"{}").unwrap();
        let baseline = snapshot_hub_discovery_files_in_dir(ag_dir);
        assert!(baseline.contains("hub_53381.json"));

        // Initial pre-relaunch preservation
        preserve_interrupted_cascades_in_dir(ag_dir, &[target_cid.to_string()]).unwrap();
        assert!(all_cascades_marked_running_in_pb(
            ag_dir,
            &[target_cid.to_string()]
        ));

        // 3. Simulate sibling VS Code hub clobbering `agyhub_summaries_proto.pb` back to stale IDLE
        //    120ms into boot, followed by the newly relaunched IDE writing `hub_51702.json` at 260ms!
        let ag_dir_bg = ag_dir.to_path_buf();
        let stale_pb = encode_summaries_map_entry(target_cid, &stale_idle);
        let bg = thread::spawn(move || {
            thread::sleep(Duration::from_millis(90));
            fs::write(ag_dir_bg.join(SUMMARIES_PROTO_FILE), &stale_pb).unwrap();
            thread::sleep(Duration::from_millis(140));
            fs::write(ag_dir_bg.join(DAEMON_DIR).join("hub_51702.json"), b"{}").unwrap();
        });

        let reapplied = guard_interrupted_cascades_in_dir(
            ag_dir,
            &[target_cid.to_string()],
            &baseline,
            Duration::from_secs(3),
            Duration::from_millis(40),
        );
        bg.join().unwrap();

        assert!(reapplied >= 1);
        assert!(all_cascades_marked_running_in_pb(
            ag_dir,
            &[target_cid.to_string()]
        ));

        // Verify authoritative `trajectory_id` (real_traj_id) and `step_count` (33) were restored!
        let sconn = Connection::open(&sql_path).unwrap();
        let (sc, st, raw): (i64, String, Vec<u8>) = sconn
            .query_row(
                "SELECT step_count, status, raw_summary FROM conversation_summaries WHERE conversation_id = ?",
                params![target_cid],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(sc, 33);
        assert_eq!(st, "CASCADE_RUN_STATUS_RUNNING");
        let decoded_tid = codec::collect_tag_bytes(&raw, 4)
            .into_iter()
            .next()
            .unwrap();
        assert_eq!(std::str::from_utf8(&decoded_tid).unwrap(), real_traj_id);
    }

    #[test]
    fn staggered_handoff_isolates_dual_ide_cascades_and_prevents_cross_ide_hijack() {
        let tmp = TempDir::new().unwrap();
        let ag_dir = tmp.path();
        let conv_dir = ag_dir.join(CONVERSATIONS_DIR);
        let daemon_dir = ag_dir.join(DAEMON_DIR);
        fs::create_dir_all(&conv_dir).unwrap();
        fs::create_dir_all(&daemon_dir).unwrap();

        let vscode_cid = "11111111-2222-3333-4444-555555555555";
        let ag_ide_cid = "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee";
        fs::write(conv_dir.join(format!("{}.db", vscode_cid)), b"db-a").unwrap();
        fs::write(conv_dir.join(format!("{}.db", ag_ide_cid)), b"db-b").unwrap();

        // Seed initial `.pb` where both cascades were RUNNING before multi-IDE quit
        let mut blob_a = codec::encode_string_tag(1, "VS Code Active Thread");
        blob_a.extend_from_slice(&codec::encode_varint_tag(2, 18));
        blob_a.extend_from_slice(&codec::encode_string_tag(4, vscode_cid));
        blob_a.extend_from_slice(&codec::encode_varint_tag(5, CASCADE_RUN_STATUS_RUNNING));
        blob_a.extend_from_slice(&codec::encode_varint_tag(21, 1));

        let mut blob_b = codec::encode_string_tag(1, "Antigravity IDE Active Thread");
        blob_b.extend_from_slice(&codec::encode_varint_tag(2, 27));
        blob_b.extend_from_slice(&codec::encode_string_tag(4, ag_ide_cid));
        blob_b.extend_from_slice(&codec::encode_varint_tag(5, CASCADE_RUN_STATUS_RUNNING));
        blob_b.extend_from_slice(&codec::encode_varint_tag(21, 1));

        let mut initial_pb = encode_summaries_map_entry(vscode_cid, &blob_a);
        initial_pb.extend_from_slice(&encode_summaries_map_entry(ag_ide_cid, &blob_b));
        fs::write(ag_dir.join(SUMMARIES_PROTO_FILE), &initial_pb).unwrap();

        // Stage 1 (Host 0 = VS Code boots): ONLY vscode_cid may be RUNNING; ag_ide_cid MUST be IDLE!
        apply_staggered_cascade_checkpoint_in_dir(
            ag_dir,
            &[vscode_cid.to_string()],
            &[ag_ide_cid.to_string()],
        )
        .unwrap();
        assert!(all_cascades_marked_running_in_pb(
            ag_dir,
            &[vscode_cid.to_string()]
        ));
        assert!(no_cascades_marked_running_in_pb(
            ag_dir,
            &[ag_ide_cid.to_string()]
        ));

        // Simulate VS Code's new hub registering `hub_61001.json`
        fs::write(daemon_dir.join("hub_61001.json"), b"{}").unwrap();

        // Stage 2 (Host 1 = Antigravity IDE boots): promote ag_ide_cid -> RUNNING, demote vscode_cid -> IDLE,
        // and simulate VS Code's live hub flushing `vscode_cid = RUNNING, ag_ide_cid = IDLE` mid-boot!
        let baseline_stage2 = snapshot_hub_discovery_files_in_dir(ag_dir);
        apply_staggered_cascade_checkpoint_in_dir(
            ag_dir,
            &[ag_ide_cid.to_string()],
            &[vscode_cid.to_string()],
        )
        .unwrap();

        let ag_dir_bg = ag_dir.to_path_buf();
        let clobber_a = blob_a.clone();
        let clobber_b_idle = patch_summary_proto_as_temporarily_idle(&blob_b).unwrap();
        let bg = thread::spawn(move || {
            thread::sleep(Duration::from_millis(80));
            let mut vscode_flush = encode_summaries_map_entry(vscode_cid, &clobber_a);
            vscode_flush
                .extend_from_slice(&encode_summaries_map_entry(ag_ide_cid, &clobber_b_idle));
            fs::write(ag_dir_bg.join(SUMMARIES_PROTO_FILE), &vscode_flush).unwrap();
            thread::sleep(Duration::from_millis(120));
            fs::write(ag_dir_bg.join(DAEMON_DIR).join("hub_62002.json"), b"{}").unwrap();
        });

        let reapplied = guard_staggered_cascades_in_dir(
            ag_dir,
            &[ag_ide_cid.to_string()],
            &[vscode_cid.to_string()],
            &baseline_stage2,
            1,
            Duration::from_secs(3),
            Duration::from_millis(35),
        );
        bg.join().unwrap();

        assert!(reapplied >= 1);
        assert!(all_cascades_marked_running_in_pb(
            ag_dir,
            &[ag_ide_cid.to_string()]
        ));
        assert!(no_cascades_marked_running_in_pb(
            ag_dir,
            &[vscode_cid.to_string()]
        ));
    }

    #[test]
    fn guard_heals_sqlite_only_clobber_and_detects_same_port_new_pid_hub_registration() {
        let tmp = TempDir::new().unwrap();
        let ag_dir = tmp.path();
        let conv_dir = ag_dir.join(CONVERSATIONS_DIR);
        let daemon_dir = ag_dir.join(DAEMON_DIR);
        fs::create_dir_all(&conv_dir).unwrap();
        fs::create_dir_all(&daemon_dir).unwrap();

        let peer_cid = "e19dfda0-68da-4498-8e9e-4b38646440cf";
        fs::write(conv_dir.join(format!("{}.db", peer_cid)), b"db-peer").unwrap();

        let sql_path = ag_dir.join(SUMMARIES_SQLITE_FILE);
        let conn = Connection::open(&sql_path).unwrap();
        conn.execute_batch(
            "CREATE TABLE conversation_summaries (
                conversation_id TEXT PRIMARY KEY,
                title TEXT NOT NULL DEFAULT '',
                step_count INTEGER NOT NULL DEFAULT 0,
                status TEXT NOT NULL DEFAULT '',
                not_fully_idle NUMERIC NOT NULL DEFAULT 0,
                killed NUMERIC NOT NULL DEFAULT 0,
                raw_summary BLOB
            );",
        )
        .unwrap();

        let mut blob = codec::encode_string_tag(1, "AG IDE Active Thread");
        blob.extend_from_slice(&codec::encode_varint_tag(2, 9));
        blob.extend_from_slice(&codec::encode_string_tag(4, peer_cid));
        blob.extend_from_slice(&codec::encode_varint_tag(5, CASCADE_RUN_STATUS_RUNNING));
        blob.extend_from_slice(&codec::encode_varint_tag(21, 1));

        conn.execute(
            "INSERT INTO conversation_summaries VALUES (?1, 'AG IDE Active Thread', 9, 'CASCADE_RUN_STATUS_RUNNING', 1, 0, ?2)",
            params![peer_cid, &blob],
        )
        .unwrap();
        drop(conn);

        fs::write(
            daemon_dir.join("hub_56650.json"),
            r#"{"pid":11111,"httpPort":56650,"csrfToken":"old"}"#,
        )
        .unwrap();
        let baseline = snapshot_hub_discovery_files_in_dir(ag_dir);
        assert!(baseline.contains("hub_56650.json:11111"));

        apply_staggered_cascade_checkpoint_in_dir(ag_dir, &[peer_cid.to_string()], &[]).unwrap();

        // Simulate sibling VS Code hub clobbering ONLY SQLite back to IDLE (leaving .pb untouched),
        // then new AG IDE hub registering on the same port 56650 with a NEW PID 22222!
        let ag_dir_bg = ag_dir.to_path_buf();
        let idle_blob = patch_summary_proto_as_temporarily_idle(&blob).unwrap();
        let bg = thread::spawn(move || {
            thread::sleep(Duration::from_millis(70));
            let c = Connection::open(ag_dir_bg.join(SUMMARIES_SQLITE_FILE)).unwrap();
            c.execute(
                "UPDATE conversation_summaries SET status = 'CASCADE_RUN_STATUS_IDLE', not_fully_idle = 0, raw_summary = ?1 WHERE conversation_id = ?2",
                params![&idle_blob, peer_cid],
            )
            .unwrap();
            drop(c);
            thread::sleep(Duration::from_millis(100));
            fs::write(
                ag_dir_bg.join(DAEMON_DIR).join("hub_56650.json"),
                r#"{"pid":22222,"httpPort":56650,"csrfToken":"new"}"#,
            )
            .unwrap();
        });

        let reapplied = guard_staggered_cascades_in_dir(
            ag_dir,
            &[peer_cid.to_string()],
            &[],
            &baseline,
            1,
            Duration::from_secs(3),
            Duration::from_millis(25),
        );
        bg.join().unwrap();

        assert!(reapplied >= 1);
        assert!(all_cascades_marked_running_in_sqlite(
            ag_dir,
            &[peer_cid.to_string()]
        ));
        assert!(all_cascades_marked_running_in_pb(
            ag_dir,
            &[peer_cid.to_string()]
        ));
    }

    #[test]
    fn preserve_cli_interrupted_cascades_in_dir_patches_jetbox_summaries_proto_and_sqlite() {
        let tmp = TempDir::new().unwrap();
        let cli_dir = tmp.path();
        let conv_dir = cli_dir.join(CONVERSATIONS_DIR);
        fs::create_dir_all(&conv_dir).unwrap();

        let cli_cid = "c11c11c1-2222-4444-8888-99990000aaaa";
        fs::write(conv_dir.join(format!("{}.db", cli_cid)), b"cli-conv-db").unwrap();

        let sql_path = cli_dir.join(SUMMARIES_SQLITE_FILE);
        let conn = Connection::open(&sql_path).unwrap();
        conn.execute_batch(
            "CREATE TABLE conversation_summaries (
                conversation_id TEXT PRIMARY KEY,
                title TEXT NOT NULL DEFAULT '',
                step_count INTEGER NOT NULL DEFAULT 0,
                status TEXT NOT NULL DEFAULT '',
                not_fully_idle NUMERIC NOT NULL DEFAULT 0,
                killed NUMERIC NOT NULL DEFAULT 0,
                raw_summary BLOB
            );",
        )
        .unwrap();

        let mut idle_blob = codec::encode_string_tag(1, "Active agy CLI Turn");
        idle_blob.extend_from_slice(&codec::encode_varint_tag(2, 14));
        idle_blob.extend_from_slice(&codec::encode_string_tag(4, cli_cid));
        idle_blob.extend_from_slice(&codec::encode_varint_tag(5, CASCADE_RUN_STATUS_IDLE));
        idle_blob.extend_from_slice(&codec::encode_varint_tag(
            28,
            EXECUTOR_TERMINATION_REASON_USER_CANCELED,
        ));

        conn.execute(
            "INSERT INTO conversation_summaries VALUES (?1, 'Active agy CLI Turn', 14, 'CASCADE_RUN_STATUS_IDLE', 0, 0, ?2)",
            params![cli_cid, &idle_blob],
        )
        .unwrap();
        drop(conn);

        let initial_jb = encode_summaries_map_entry(cli_cid, &idle_blob);
        fs::write(cli_dir.join(CLI_SUMMARIES_PROTO_FILE), &initial_jb).unwrap();

        let count =
            preserve_cli_interrupted_cascades_in_dir(cli_dir, &[cli_cid.to_string()]).unwrap();
        assert_eq!(count, 1);
        assert!(all_cascades_marked_running_in_proto_file(
            cli_dir,
            CLI_SUMMARIES_PROTO_FILE,
            &[cli_cid.to_string()]
        ));
        assert!(all_cascades_marked_running_in_sqlite(
            cli_dir,
            &[cli_cid.to_string()]
        ));
    }

    #[test]
    fn sqlite_staggered_updates_run_demotions_before_promotions_atomically_and_rollback_on_error() {
        let tmp = TempDir::new().unwrap();
        let ag_dir = tmp.path();
        let conv_dir = ag_dir.join(CONVERSATIONS_DIR);
        fs::create_dir_all(&conv_dir).unwrap();

        let active_cid = "aaaa0001-2222-3333-4444-555555555555";
        let demoted_cid = "bbbb0002-2222-3333-4444-555555555555";
        fs::write(conv_dir.join(format!("{}.db", active_cid)), b"a").unwrap();
        fs::write(conv_dir.join(format!("{}.db", demoted_cid)), b"b").unwrap();

        let sql_path = ag_dir.join(SUMMARIES_SQLITE_FILE);
        let conn = Connection::open(&sql_path).unwrap();
        conn.execute_batch(
            "CREATE TABLE conversation_summaries (
                conversation_id TEXT PRIMARY KEY,
                title TEXT NOT NULL DEFAULT '',
                step_count INTEGER NOT NULL DEFAULT 0,
                status TEXT NOT NULL DEFAULT '',
                not_fully_idle NUMERIC NOT NULL DEFAULT 0,
                killed NUMERIC NOT NULL DEFAULT 0,
                raw_summary BLOB
            );
            CREATE TABLE update_audit (
                seq INTEGER PRIMARY KEY AUTOINCREMENT,
                conversation_id TEXT NOT NULL,
                new_status TEXT NOT NULL
            );
            CREATE TRIGGER trg_audit_order
            AFTER UPDATE ON conversation_summaries
            BEGIN
                INSERT INTO update_audit (conversation_id, new_status)
                VALUES (NEW.conversation_id, NEW.status);
            END;",
        )
        .unwrap();

        let mut active_idle_blob = codec::encode_string_tag(1, "Active Thread");
        active_idle_blob.extend_from_slice(&codec::encode_varint_tag(5, CASCADE_RUN_STATUS_IDLE));
        let mut demoted_running_blob = codec::encode_string_tag(1, "Demoted Thread");
        demoted_running_blob
            .extend_from_slice(&codec::encode_varint_tag(5, CASCADE_RUN_STATUS_RUNNING));
        demoted_running_blob.extend_from_slice(&codec::encode_varint_tag(21, 1));

        conn.execute(
            "INSERT INTO conversation_summaries VALUES (?1, 'Active Thread', 10, 'CASCADE_RUN_STATUS_IDLE', 0, 0, ?2)",
            params![active_cid, &active_idle_blob],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO conversation_summaries VALUES (?1, 'Demoted Thread', 20, 'CASCADE_RUN_STATUS_RUNNING', 1, 0, ?2)",
            params![demoted_cid, &demoted_running_blob],
        )
        .unwrap();

        // 1. Simulate failure during promotion AFTER demotion -> single IMMEDIATE tx MUST roll back demotion!
        conn.execute_batch(&format!(
            "CREATE TRIGGER trg_fail_promotion
             BEFORE UPDATE ON conversation_summaries
             WHEN NEW.conversation_id = '{}'
             BEGIN
                 SELECT RAISE(ABORT, 'simulated promotion write failure');
             END;",
            active_cid
        ))
        .unwrap();
        drop(conn);

        let mut initial_pb = encode_summaries_map_entry(active_cid, &active_idle_blob);
        initial_pb.extend_from_slice(&encode_summaries_map_entry(
            demoted_cid,
            &demoted_running_blob,
        ));
        fs::write(ag_dir.join(SUMMARIES_PROTO_FILE), &initial_pb).unwrap();

        let _ = apply_staggered_cascade_checkpoint_in_dir(
            ag_dir,
            &[active_cid.to_string()],
            &[demoted_cid.to_string()],
        )
        .unwrap();

        // Because promotion aborted, the earlier demotion MUST have been rolled back in SQLite!
        let conn = Connection::open(&sql_path).unwrap();
        let (dem_status, dem_nfi): (String, i64) = conn
            .query_row(
                "SELECT status, not_fully_idle FROM conversation_summaries WHERE conversation_id = ?1",
                params![demoted_cid],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        let audit_rows_after_abort: i64 = conn
            .query_row("SELECT COUNT(*) FROM update_audit", [], |r| r.get(0))
            .unwrap();
        assert_eq!(dem_status, "CASCADE_RUN_STATUS_RUNNING");
        assert_eq!(dem_nfi, 1);
        assert_eq!(audit_rows_after_abort, 0);

        // 2. Drop fault trigger and hold brief EXCLUSIVE lock on another thread to test busy_timeout + order!
        conn.execute_batch("DROP TRIGGER trg_fail_promotion;")
            .unwrap();
        drop(conn);

        let lock_path = sql_path.clone();
        let (tx_locked, rx_locked) = std::sync::mpsc::channel();
        let locker = thread::spawn(move || {
            let c = Connection::open(&lock_path).unwrap();
            c.execute_batch("BEGIN EXCLUSIVE;").unwrap();
            tx_locked.send(()).unwrap();
            thread::sleep(Duration::from_millis(120));
            c.execute_batch("COMMIT;").unwrap();
        });
        rx_locked.recv().unwrap();

        apply_staggered_cascade_checkpoint_in_dir(
            ag_dir,
            &[active_cid.to_string()],
            &[demoted_cid.to_string()],
        )
        .unwrap();
        locker.join().unwrap();

        // Verify demotion ran strictly BEFORE promotion in the committed transaction
        let conn = Connection::open(&sql_path).unwrap();
        let mut stmt = conn
            .prepare("SELECT conversation_id, new_status FROM update_audit ORDER BY seq ASC")
            .unwrap();
        let events: Vec<(String, String)> = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .map(|r| r.unwrap())
            .collect();
        assert_eq!(
            events,
            vec![
                (
                    demoted_cid.to_string(),
                    "CASCADE_RUN_STATUS_IDLE".to_string()
                ),
                (
                    active_cid.to_string(),
                    "CASCADE_RUN_STATUS_RUNNING".to_string()
                ),
            ]
        );
    }

    #[test]
    fn summary_proto_flag_verifiers_honor_last_tag_wins_killed_field_and_any_active_flag() {
        // 1. Scalar last-tag-wins + field 23 (killed)
        let mut running_then_idle = codec::encode_varint_tag(5, CASCADE_RUN_STATUS_RUNNING);
        running_then_idle.extend_from_slice(&codec::encode_varint_tag(21, 1));
        running_then_idle.extend_from_slice(&codec::encode_varint_tag(5, CASCADE_RUN_STATUS_IDLE));
        assert!(!summary_proto_has_active_running_flags(&running_then_idle));
        // Still has not_fully_idle=1 -> any_active_flag MUST be true!
        assert!(summary_proto_has_any_active_flag(&running_then_idle));

        let mut running_then_nfi_cleared = codec::encode_varint_tag(5, CASCADE_RUN_STATUS_RUNNING);
        running_then_nfi_cleared.extend_from_slice(&codec::encode_varint_tag(21, 1));
        running_then_nfi_cleared.extend_from_slice(&codec::encode_varint_tag(21, 0));
        assert!(!summary_proto_has_active_running_flags(
            &running_then_nfi_cleared
        ));
        // Still has status=RUNNING -> any_active_flag MUST be true!
        assert!(summary_proto_has_any_active_flag(&running_then_nfi_cleared));

        let mut both_cleared = running_then_idle.clone();
        both_cleared.extend_from_slice(&codec::encode_varint_tag(21, 0));
        assert!(!summary_proto_has_active_running_flags(&both_cleared));
        assert!(!summary_proto_has_any_active_flag(&both_cleared));

        let mut killed_active = codec::encode_varint_tag(5, CASCADE_RUN_STATUS_RUNNING);
        killed_active.extend_from_slice(&codec::encode_varint_tag(21, 1));
        killed_active.extend_from_slice(&codec::encode_varint_tag(23, 1));
        assert!(!summary_proto_has_active_running_flags(&killed_active));

        let mut killed_then_unkilled = killed_active.clone();
        killed_then_unkilled.extend_from_slice(&codec::encode_varint_tag(23, 0));
        assert!(summary_proto_has_active_running_flags(
            &killed_then_unkilled
        ));

        // 2. Map-level last-entry-wins in `all_cascades_marked_running_in_pb` and `no_cascades_marked_running_in_pb`
        let tmp = TempDir::new().unwrap();
        let ag_dir = tmp.path();
        let cid = "cccc0003-2222-3333-4444-555555555555";

        let mut full_running = codec::encode_varint_tag(5, CASCADE_RUN_STATUS_RUNNING);
        full_running.extend_from_slice(&codec::encode_varint_tag(21, 1));
        let running_only = codec::encode_varint_tag(5, CASCADE_RUN_STATUS_RUNNING);
        let nfi_only = codec::encode_varint_tag(21, 1);
        let clean_idle = codec::encode_varint_tag(5, CASCADE_RUN_STATUS_IDLE);

        // Duplicate map key: RUNNING first, IDLE second -> last-entry-wins = IDLE
        let mut pb_run_then_idle = encode_summaries_map_entry(cid, &full_running);
        pb_run_then_idle.extend_from_slice(&encode_summaries_map_entry(cid, &clean_idle));
        fs::write(ag_dir.join(SUMMARIES_PROTO_FILE), &pb_run_then_idle).unwrap();
        assert!(!all_cascades_marked_running_in_pb(ag_dir, &[cid.into()]));
        assert!(no_cascades_marked_running_in_pb(ag_dir, &[cid.into()]));

        // Duplicate map key: IDLE first, RUNNING+NFI second -> last-entry-wins = RUNNING+NFI
        let mut pb_idle_then_run = encode_summaries_map_entry(cid, &clean_idle);
        pb_idle_then_run.extend_from_slice(&encode_summaries_map_entry(cid, &full_running));
        fs::write(ag_dir.join(SUMMARIES_PROTO_FILE), &pb_idle_then_run).unwrap();
        assert!(all_cascades_marked_running_in_pb(ag_dir, &[cid.into()]));
        assert!(!no_cascades_marked_running_in_pb(ag_dir, &[cid.into()]));

        // Partial active flags (status=RUNNING alone OR not_fully_idle=1 alone) MUST fail `no_cascades_marked_running_in_pb`
        fs::write(
            ag_dir.join(SUMMARIES_PROTO_FILE),
            encode_summaries_map_entry(cid, &running_only),
        )
        .unwrap();
        assert!(!no_cascades_marked_running_in_pb(ag_dir, &[cid.into()]));

        fs::write(
            ag_dir.join(SUMMARIES_PROTO_FILE),
            encode_summaries_map_entry(cid, &nfi_only),
        )
        .unwrap();
        assert!(!no_cascades_marked_running_in_pb(ag_dir, &[cid.into()]));
    }

    #[test]
    fn minimal_summary_fallback_uses_authoritative_trajectory_id_and_steps_from_conversation_db() {
        let tmp = TempDir::new().unwrap();
        let ag_dir = tmp.path();
        let conv_dir = ag_dir.join(CONVERSATIONS_DIR);
        fs::create_dir_all(&conv_dir).unwrap();

        let cid = "dddd0004-2222-3333-4444-555555555555";
        let real_traj_id = "99998888-7777-6666-5555-444433332222";
        let traj_db = conv_dir.join(format!("{}.db", cid));
        let conn = Connection::open(&traj_db).unwrap();
        conn.execute_batch(
            "CREATE TABLE trajectory_meta (trajectory_id TEXT, cascade_id TEXT);
             CREATE TABLE steps (idx INTEGER PRIMARY KEY);",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO trajectory_meta VALUES (?1, ?2)",
            params![real_traj_id, cid],
        )
        .unwrap();
        for idx in 0..19 {
            conn.execute("INSERT INTO steps VALUES (?1)", params![idx])
                .unwrap();
        }
        drop(conn);

        // No `conversation_summaries.db` and no pre-existing `.pb` entry -> triggers minimal fallback!
        let count = preserve_interrupted_cascades_in_dir(ag_dir, &[cid.to_string()]).unwrap();
        assert_eq!(count, 1);
        assert!(all_cascades_marked_running_in_pb(
            ag_dir,
            &[cid.to_string()]
        ));

        let written_pb = fs::read(ag_dir.join(SUMMARIES_PROTO_FILE)).unwrap();
        let entries = codec::collect_tag_bytes(&written_pb, 1);
        assert_eq!(entries.len(), 1);
        let (key, val) = parse_map_entry_string_bytes(&entries[0]).unwrap();
        assert_eq!(key, cid);

        let tid_bytes = codec::collect_tag_bytes(&val, 4)
            .into_iter()
            .next()
            .expect("field 4 trajectory_id must exist");
        assert_eq!(std::str::from_utf8(&tid_bytes).unwrap(), real_traj_id);

        // Extract field 2 (step_count) varint
        let mut offset = 0usize;
        let mut step_count = None;
        while offset < val.len() {
            let (tag, after_tag) = read_varint_checked(&val, offset).unwrap();
            let wt = (tag & 7) as u8;
            let fn_num = (tag >> 3) as u32;
            let next = skip_field_checked(&val, after_tag, wt).unwrap();
            if fn_num == 2 && wt == 0 {
                let (v, _) = read_varint_checked(&val, after_tag).unwrap();
                step_count = Some(v);
            }
            offset = next;
        }
        assert_eq!(step_count, Some(19));
    }

    #[test]
    fn protobuf_wire_parsers_and_verifiers_reject_corrupt_truncated_and_overflowing_inputs_without_panicking(
    ) {
        let hostile_blobs: Vec<&[u8]> = vec![
            &[0x80, 0x80],                                                 // unterminated varint
            &[0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x02], // 10-byte overflowing varint
            &[
                0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x01,
            ], // 11-byte varint
            &[0x0B],                   // unsupported wire type 3
            &[0x0C],                   // unsupported wire type 4
            &[0x0E],                   // unsupported wire type 6
            &[0x0F],                   // unsupported wire type 7
            &[0x09, 1, 2, 3],          // truncated fixed64
            &[0x0D, 1, 2],             // truncated fixed32
            &[0x0A, 0x50, b'a', b'b'], // truncated length-delimited
            &[
                0x0A, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x01,
            ], // u64::MAX length-delimited
        ];

        let tmp = TempDir::new().unwrap();
        let ag_dir = tmp.path();
        let cid = "eeee0005-2222-3333-4444-555555555555";

        for blob in &hostile_blobs {
            assert!(patch_summary_proto_as_interrupted_running(blob).is_err());
            assert!(patch_summary_proto_as_temporarily_idle(blob).is_err());
            assert!(patch_summary_proto_with_meta(blob, Some(cid), Some(5)).is_err());
            assert!(!summary_proto_has_active_running_flags(blob));
            // Fail-closed for demotion check so guard detects corruption
            assert!(summary_proto_has_any_active_flag(blob));

            // Write corrupt `.pb` and verify checkpointing fails cleanly without clobbering disk bytes
            let pb_path = ag_dir.join(SUMMARIES_PROTO_FILE);
            fs::write(&pb_path, blob).unwrap();
            assert!(!all_cascades_marked_running_in_pb(ag_dir, &[cid.into()]));
            assert!(!no_cascades_marked_running_in_pb(ag_dir, &[cid.into()]));
            assert!(apply_staggered_cascade_checkpoint_in_dir(ag_dir, &[cid.into()], &[]).is_err());
            assert_eq!(fs::read(&pb_path).unwrap(), *blob);
        }

        // Max valid u64 varint (9x 0xFF + 0x01) decodes cleanly without overflow
        let max_varint = [0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x01];
        assert_eq!(read_varint_checked(&max_varint, 0).unwrap(), (u64::MAX, 10));
    }
}
