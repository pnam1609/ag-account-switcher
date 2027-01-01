use crate::protocol::{ConversationCatalogItem, ConversationCatalogResponse};
use rusqlite::types::ValueRef;
use rusqlite::Connection;
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const MAX_TITLE_CHARS: usize = 60;
const OVERVIEW_READ_LIMIT: u64 = 8 * 1024;
const MARKDOWN_READ_LIMIT: u64 = 8 * 1024;

const GENERIC_TITLES: &[&str] = &[
    "task",
    "tasks",
    "todo",
    "to do",
    "to-do",
    "untitled",
    "untitled conversation",
    "new chat",
    "new conversation",
    "conversation",
    "chat",
    "implementation plan",
    "walkthrough",
    "summary",
    "overview",
    "plan",
    "notes",
    "artifact",
    "artifacts",
    "checklist",
    "user request",
    "request",
    "none",
    "null",
    "n/a",
];

fn ag_root_dir() -> Option<PathBuf> {
    crate::sandbox::resolve_home_dir().map(|h| h.join(".gemini").join("antigravity"))
}

fn system_time_to_ms(t: SystemTime) -> i64 {
    t.duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn file_mtime_ms(path: &Path) -> Option<i64> {
    fs::metadata(path)
        .ok()
        .and_then(|m| m.modified().ok())
        .map(system_time_to_ms)
}

fn read_prefix_lossy(path: &Path, limit_bytes: u64) -> Option<String> {
    let file = File::open(path).ok()?;
    let mut buf = Vec::with_capacity(limit_bytes.min(8192) as usize);
    file.take(limit_bytes).read_to_end(&mut buf).ok()?;
    Some(String::from_utf8_lossy(&buf).into_owned())
}

fn is_safe_sql_ident(name: &str) -> bool {
    !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    let count = s.chars().count();
    if count <= max_chars {
        return s.to_string();
    }
    let cut: String = s.chars().take(max_chars.saturating_sub(1)).collect();
    format!("{}…", cut.trim_end())
}

fn collapse_whitespace(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev_space = true;
    for ch in raw.chars() {
        if ch.is_control() || ch.is_whitespace() {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        } else {
            out.push(ch);
            prev_space = false;
        }
    }
    out.trim_end().to_string()
}

fn strip_inline_markdown(raw: &str) -> String {
    let mut s = raw.trim();
    // Strip markdown heading prefixes (`#`, `##`, ...), blockquotes, list items, and checkboxes.
    loop {
        let before = s;
        s = s.trim_start();
        if let Some(rest) = s.strip_prefix('#') {
            s = rest.trim_start_matches('#').trim_start();
        } else if let Some(rest) = s.strip_prefix('>') {
            s = rest.trim_start();
        } else if let Some(rest) = s
            .strip_prefix("- [ ] ")
            .or_else(|| s.strip_prefix("- [x] "))
            .or_else(|| s.strip_prefix("- [X] "))
            .or_else(|| s.strip_prefix("- [/] "))
            .or_else(|| s.strip_prefix("* [ ] "))
            .or_else(|| s.strip_prefix("* [x] "))
        {
            s = rest.trim_start();
        } else if let Some(rest) = s.strip_prefix("- ").or_else(|| s.strip_prefix("* ")) {
            s = rest.trim_start();
        }
        if s == before {
            break;
        }
    }

    // Strip common inline formatting markers without destroying content.
    let cleaned = s.replace("**", "").replace("__", "").replace('`', "");
    collapse_whitespace(&cleaned)
}

fn clean_candidate_title(raw: &str, conv_id: &str) -> Option<String> {
    let normalized = strip_inline_markdown(raw);
    let trimmed = normalized.trim_matches(|c: char| matches!(c, '"' | '\'' | ':' | '-' | '—'));
    let trimmed = trimmed.trim();

    if trimmed.chars().count() < 3 {
        return None;
    }
    if trimmed.eq_ignore_ascii_case(conv_id) {
        return None;
    }
    if uuid::Uuid::parse_str(trimmed).is_ok() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    if GENERIC_TITLES.iter().any(|&g| lower == g) {
        return None;
    }
    // Skip pure URLs, markdown table dividers, or horizontal rules
    if lower.starts_with("http://")
        || lower.starts_with("https://")
        || trimmed
            .chars()
            .all(|c| matches!(c, '-' | '*' | '_' | '=' | '|' | ':' | ' '))
    {
        return None;
    }

    let redacted = crate::utils::redact::redact_secrets(trimmed);
    Some(truncate_chars(&redacted, MAX_TITLE_CHARS))
}

fn extract_text_value(val: ValueRef<'_>) -> Option<String> {
    match val {
        ValueRef::Text(bytes) => String::from_utf8(bytes.to_vec()).ok(),
        ValueRef::Blob(bytes) => {
            // Only accept blobs that are clean printable UTF-8 text (never binary protobuf garbage).
            // Protobuf wire field 1 (length-delimited) starts with 0x0a (`\n`) + varint length,
            // so reject any blob starting with a control byte or containing NUL/DEL/control bytes.
            if bytes.first().is_some_and(|&b| b < 0x20 || b == 0x7f) {
                return None;
            }
            let text = std::str::from_utf8(bytes).ok()?;
            if text
                .bytes()
                .any(|b| b == 0 || b == 0x7f || (b < 0x20 && !matches!(b, b'\t' | b'\n' | b'\r')))
            {
                return None;
            }
            Some(text.to_string())
        }
        _ => None,
    }
}

/// Pragmatically inspect `conversation_summaries` via `PRAGMA table_info(conversation_summaries)`
/// and extract any non-generic `title` / `summary` columns keyed by `conversation_id`.
fn load_titles_from_summaries_db(db_path: &Path, target_map: &mut HashMap<String, String>) {
    if !db_path.is_file() {
        return;
    }

    let Ok(conn) = Connection::open_with_flags(
        db_path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    ) else {
        return;
    };
    let _ = conn.busy_timeout(Duration::from_millis(1500));

    let columns: Vec<(String, String)> =
        match conn.prepare("PRAGMA table_info(conversation_summaries)") {
            Ok(mut stmt) => stmt
                .query_map([], |row| {
                    Ok((
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2).unwrap_or_default(),
                    ))
                })
                .ok()
                .into_iter()
                .flatten()
                .flatten()
                .collect(),
            Err(_) => return,
        };

    if columns.is_empty() {
        return;
    }

    let id_col = ["conversation_id", "cascade_id", "id", "uuid"]
        .iter()
        .find_map(|preferred| {
            columns
                .iter()
                .find(|(c, _)| c.eq_ignore_ascii_case(preferred) && is_safe_sql_ident(c))
                .map(|(c, _)| c.clone())
        });
    let Some(id_col) = id_col else {
        return;
    };

    let mut title_cols: Vec<String> = Vec::new();
    for preferred in [
        "title",
        "summary",
        "conversation_title",
        "name",
        "topic",
        "subject",
    ] {
        if let Some((col, col_type)) = columns
            .iter()
            .find(|(c, _)| c.eq_ignore_ascii_case(preferred) && is_safe_sql_ident(c))
        {
            if !col_type.to_ascii_uppercase().contains("BLOB")
                && !title_cols.iter().any(|existing| existing == col)
            {
                title_cols.push(col.clone());
            }
        }
    }
    for (col, col_type) in &columns {
        if !is_safe_sql_ident(col) || col == &id_col || title_cols.contains(col) {
            continue;
        }
        if col_type.to_ascii_uppercase().contains("BLOB") {
            continue;
        }
        let lower = col.to_ascii_lowercase();
        if (lower.contains("title") || lower.contains("summary"))
            && !lower.contains("proto")
            && !lower.contains("bytes")
            && !lower.contains("hash")
            && !lower.contains("time")
            && !lower.starts_with("raw_")
            && !lower.ends_with("_raw")
            && !lower.contains("blob")
        {
            title_cols.push(col.clone());
        }
    }

    if title_cols.is_empty() {
        return;
    }

    let select_list = std::iter::once(format!("\"{}\"", id_col))
        .chain(title_cols.iter().map(|c| format!("\"{}\"", c)))
        .collect::<Vec<_>>()
        .join(", ");
    let query = format!("SELECT {} FROM conversation_summaries", select_list);

    let Ok(mut stmt) = conn.prepare(&query) else {
        return;
    };
    let Ok(mut rows) = stmt.query([]) else {
        return;
    };

    while let Ok(Some(row)) = rows.next() {
        let Ok(id_raw) = row.get::<_, String>(0) else {
            continue;
        };
        let id = id_raw.trim();
        if id.is_empty() || target_map.contains_key(id) {
            continue;
        }
        for col_idx in 1..=title_cols.len() {
            let Ok(val) = row.get_ref(col_idx) else {
                continue;
            };
            if let Some(text) = extract_text_value(val) {
                // Take the first non-empty line if the DB column holds a multi-line summary.
                if let Some(title) = text
                    .lines()
                    .find_map(|line| clean_candidate_title(line, id))
                {
                    target_map.insert(id.to_string(), title);
                    break;
                }
            }
        }
    }
}

fn collect_brain_markdown_files(conv_brain_dir: &Path) -> Vec<PathBuf> {
    if !conv_brain_dir.is_dir() {
        return Vec::new();
    }
    let preferred = ["task.md", "implementation_plan.md", "walkthrough.md"];
    let mut files: Vec<PathBuf> = preferred
        .iter()
        .map(|name| conv_brain_dir.join(name))
        .filter(|p| p.is_file())
        .collect();

    let mut extras: Vec<PathBuf> = Vec::new();
    if let Ok(entries) = fs::read_dir(conv_brain_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_file()
                && path
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("md"))
                && !files.contains(&path)
            {
                extras.push(path);
            }
        }
    }
    extras.sort();
    files.extend(extras);
    files
}

fn resolve_title_from_brain_markdown(conv_brain_dir: &Path, conv_id: &str) -> Option<String> {
    let md_files = collect_brain_markdown_files(conv_brain_dir);
    if md_files.is_empty() {
        return None;
    }

    let mut contents: Vec<String> = Vec::with_capacity(md_files.len());
    for path in &md_files {
        if let Some(text) = read_prefix_lossy(path, MARKDOWN_READ_LIMIT) {
            contents.push(text);
        }
    }

    // Pass 1: Prefer first non-generic `# Heading` (or `## Heading` if `#` is generic).
    for content in &contents {
        let mut in_code_fence = false;
        let mut in_frontmatter = false;
        for (idx, line) in content.lines().take(40).enumerate() {
            let trimmed = line.trim();
            if idx == 0 && trimmed == "---" {
                in_frontmatter = true;
                continue;
            }
            if in_frontmatter {
                if trimmed == "---" {
                    in_frontmatter = false;
                }
                continue;
            }
            if trimmed.starts_with("```") {
                in_code_fence = !in_code_fence;
                continue;
            }
            if in_code_fence {
                continue;
            }
            if trimmed.starts_with("# ") || trimmed.starts_with("## ") {
                if let Some(title) = clean_candidate_title(trimmed, conv_id) {
                    return Some(title);
                }
            }
        }
    }

    // Pass 2: Fall back to first meaningful non-heading line.
    for content in &contents {
        let mut in_code_fence = false;
        let mut in_frontmatter = false;
        for (idx, line) in content.lines().take(40).enumerate() {
            let trimmed = line.trim();
            if idx == 0 && trimmed == "---" {
                in_frontmatter = true;
                continue;
            }
            if in_frontmatter {
                if trimmed == "---" {
                    in_frontmatter = false;
                }
                continue;
            }
            if trimmed.starts_with("```") {
                in_code_fence = !in_code_fence;
                continue;
            }
            if in_code_fence
                || trimmed.is_empty()
                || trimmed.starts_with("<!--")
                || trimmed.starts_with("-->")
            {
                continue;
            }
            if let Some(title) = clean_candidate_title(trimmed, conv_id) {
                return Some(title);
            }
        }
    }

    None
}

fn strip_fenced_code_and_xml_tags(raw: &str) -> String {
    // 1. Drop fenced code blocks (``` ... ```).
    let mut without_fences = String::with_capacity(raw.len());
    let mut in_fence = false;
    for line in raw.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if !in_fence {
            without_fences.push_str(line);
            without_fences.push('\n');
        }
    }

    // 2. Strip XML/HTML tags (`<...>`).
    let mut out = String::with_capacity(without_fences.len());
    let mut in_tag = false;
    for ch in without_fences.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => {
                in_tag = false;
                out.push(' ');
            }
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out
}

fn find_ascii_case_insensitive(haystack: &str, needle: &str) -> Option<usize> {
    if needle.is_empty() || needle.len() > haystack.len() {
        return None;
    }
    let h = haystack.as_bytes();
    let n = needle.as_bytes();
    h.windows(n.len()).position(|w| w.eq_ignore_ascii_case(n))
}

fn resolve_title_from_overview(conv_brain_dir: &Path, conv_id: &str) -> Option<String> {
    let overview_path = conv_brain_dir
        .join(".system_generated")
        .join("logs")
        .join("overview.txt");
    if !overview_path.is_file() {
        return None;
    }

    let raw = read_prefix_lossy(&overview_path, OVERVIEW_READ_LIMIT)?;
    let open_tag = "<USER_REQUEST>";
    let start_idx = find_ascii_case_insensitive(&raw, open_tag)?;
    let after_open = &raw[start_idx + open_tag.len()..];
    let body = match find_ascii_case_insensitive(after_open, "</USER_REQUEST>") {
        Some(end_idx) => &after_open[..end_idx],
        None => after_open,
    };

    let stripped = strip_fenced_code_and_xml_tags(body);
    stripped
        .lines()
        .find_map(|line| clean_candidate_title(line, conv_id))
}

fn latest_brain_dir_mtime_ms(conv_brain_dir: &Path) -> i64 {
    let mut best = file_mtime_ms(conv_brain_dir).unwrap_or(0);

    if let Ok(entries) = fs::read_dir(conv_brain_dir) {
        for entry in entries.flatten() {
            if let Ok(meta) = entry.metadata() {
                if let Ok(mtime) = meta.modified() {
                    best = best.max(system_time_to_ms(mtime));
                }
            }
        }
    }

    let overview = conv_brain_dir
        .join(".system_generated")
        .join("logs")
        .join("overview.txt");
    if let Some(ms) = file_mtime_ms(&overview) {
        best = best.max(ms);
    }

    best
}

/// Discover conversations across `<root>/brain/<uuid>` and `<root>/conversations/<uuid>.{db,pb}`,
/// resolve human-readable titles purely in Rust, and sort newest-first (`mtime_ms` descending).
pub fn build_conversation_catalog_in(
    antigravity_root: &Path,
) -> Result<ConversationCatalogResponse, String> {
    let brain_dir = antigravity_root.join("brain");
    let conversations_dir = antigravity_root.join("conversations");

    let mut mtimes: HashMap<String, i64> = HashMap::new();
    let mut brain_ids: HashSet<String> = HashSet::new();

    // 1. Discover from `conversations/<uuid>.{db,pb}`
    if conversations_dir.is_dir() {
        if let Ok(entries) = fs::read_dir(&conversations_dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if !path.is_file() {
                    continue;
                }
                let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
                    continue;
                };
                if !ext.eq_ignore_ascii_case("db") && !ext.eq_ignore_ascii_case("pb") {
                    continue;
                }
                let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                    continue;
                };
                let id = stem.trim();
                if id.is_empty()
                    || id.starts_with('.')
                    || id.eq_ignore_ascii_case("conversation_summaries")
                {
                    continue;
                }
                let mtime_ms = entry
                    .metadata()
                    .ok()
                    .and_then(|m| m.modified().ok())
                    .map(system_time_to_ms)
                    .unwrap_or(0);
                mtimes
                    .entry(id.to_string())
                    .and_modify(|cur| *cur = (*cur).max(mtime_ms))
                    .or_insert(mtime_ms);
            }
        }
    }

    // 2. Discover from `brain/<uuid>`
    if brain_dir.is_dir() {
        if let Ok(entries) = fs::read_dir(&brain_dir) {
            for entry in entries.flatten() {
                let Ok(ft) = entry.file_type() else {
                    continue;
                };
                if !ft.is_dir() {
                    continue;
                }
                let name = entry.file_name().to_string_lossy().trim().to_string();
                if name.is_empty() || name.starts_with('.') {
                    continue;
                }
                let mtime_ms = latest_brain_dir_mtime_ms(&entry.path());
                brain_ids.insert(name.clone());
                mtimes
                    .entry(name)
                    .and_modify(|cur| *cur = (*cur).max(mtime_ms))
                    .or_insert(mtime_ms);
            }
        }
    }

    if mtimes.is_empty() {
        return Ok(ConversationCatalogResponse { items: Vec::new() });
    }

    // 3. Query summary databases (support both `conversations/conversation_summaries.db` and root `conversation_summaries.db`)
    let mut db_titles: HashMap<String, String> = HashMap::new();
    load_titles_from_summaries_db(
        &conversations_dir.join("conversation_summaries.db"),
        &mut db_titles,
    );
    load_titles_from_summaries_db(
        &antigravity_root.join("conversation_summaries.db"),
        &mut db_titles,
    );

    // 4. Assemble catalog with fallback resolution
    let mut items: Vec<ConversationCatalogItem> = mtimes
        .into_iter()
        .map(|(id, mtime_ms)| {
            let title = db_titles.get(&id).cloned().or_else(|| {
                if !brain_ids.contains(&id) {
                    return None;
                }
                let conv_brain = brain_dir.join(&id);
                resolve_title_from_brain_markdown(&conv_brain, &id)
                    .or_else(|| resolve_title_from_overview(&conv_brain, &id))
            });
            ConversationCatalogItem {
                id,
                title,
                mtime_ms,
            }
        })
        .collect();

    items.sort_by(|a, b| b.mtime_ms.cmp(&a.mtime_ms).then_with(|| a.id.cmp(&b.id)));
    Ok(ConversationCatalogResponse { items })
}

pub fn build_conversation_catalog() -> Result<ConversationCatalogResponse, String> {
    let Some(root) = ag_root_dir() else {
        return Ok(ConversationCatalogResponse { items: Vec::new() });
    };
    build_conversation_catalog_in(&root)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;

    #[test]
    fn resolves_titles_across_sqlite_markdown_and_overview_sorted_by_mtime() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let conv_dir = root.join("conversations");
        let brain_dir = root.join("brain");
        fs::create_dir_all(&conv_dir).unwrap();
        fs::create_dir_all(&brain_dir).unwrap();

        // 1. Conversation whose title comes from conversations/conversation_summaries.db
        let id_db = "11111111-1111-4111-8111-111111111111";
        fs::write(conv_dir.join(format!("{}.db", id_db)), b"db").unwrap();
        let summaries_db = conv_dir.join("conversation_summaries.db");
        {
            let conn = Connection::open(&summaries_db).unwrap();
            conn.execute(
                "CREATE TABLE conversation_summaries (conversation_id TEXT PRIMARY KEY, title TEXT, summary TEXT)",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO conversation_summaries (conversation_id, title, summary) VALUES (?1, 'Untitled', 'Implement OAuth PKCE Login Flow')",
                [id_db],
            )
            .unwrap();
        }

        // Brief delay to differentiate mtimes cleanly across filesystems
        thread::sleep(Duration::from_millis(25));

        // 2. Conversation whose title falls back to brain/<uuid>/implementation_plan.md (skipping generic `# Task`)
        let id_md = "22222222-2222-4222-8222-222222222222";
        fs::create_dir_all(brain_dir.join(id_md)).unwrap();
        fs::write(brain_dir.join(id_md).join("task.md"), "# Task\n- [ ] Setup").unwrap();
        fs::write(
            brain_dir.join(id_md).join("implementation_plan.md"),
            "# Migrate SQLite Engine to Bundled Rusqlite\nBody text",
        )
        .unwrap();
        fs::write(conv_dir.join(format!("{}.pb", id_md)), b"pb").unwrap();

        thread::sleep(Duration::from_millis(25));

        // 3. Conversation whose title falls back to `.system_generated/logs/overview.txt` `<USER_REQUEST>`
        let id_ov = "33333333-3333-4333-8333-333333333333";
        let logs_dir = brain_dir.join(id_ov).join(".system_generated").join("logs");
        fs::create_dir_all(&logs_dir).unwrap();
        fs::write(
            logs_dir.join("overview.txt"),
            "header\n<USER_REQUEST>\n<metadata />\n```rust\nfn skip() {}\n```\nFix <b>Activity View</b> truncation bug in narrow sidebar with extra long details that exceed sixty chars\n</USER_REQUEST>\n",
        )
        .unwrap();

        // 4. Conversation with no title source at all -> `title: None`
        let id_none = "44444444-4444-4444-8444-444444444444";
        fs::write(conv_dir.join(format!("{}.pb", id_none)), b"pb").unwrap();

        let catalog = build_conversation_catalog_in(root).unwrap();
        assert_eq!(catalog.items.len(), 4);

        // Must exclude `conversation_summaries` DB file itself
        assert!(!catalog
            .items
            .iter()
            .any(|i| i.id == "conversation_summaries"));

        // Verify descending mtime order
        for pair in catalog.items.windows(2) {
            assert!(pair[0].mtime_ms >= pair[1].mtime_ms);
        }

        let by_id: HashMap<&str, &ConversationCatalogItem> =
            catalog.items.iter().map(|i| (i.id.as_str(), i)).collect();

        // Generic DB `title` ("Untitled") falls through to DB `summary`
        assert_eq!(
            by_id[id_db].title.as_deref(),
            Some("Implement OAuth PKCE Login Flow")
        );
        // Generic `task.md` `# Task` falls through to `implementation_plan.md` heading
        assert_eq!(
            by_id[id_md].title.as_deref(),
            Some("Migrate SQLite Engine to Bundled Rusqlite")
        );
        // Overview `<USER_REQUEST>` strips XML & fenced code and caps at 60 chars
        let ov_title = by_id[id_ov].title.as_deref().unwrap();
        assert!(ov_title.starts_with("Fix Activity View truncation bug"));
        assert!(ov_title.chars().count() <= MAX_TITLE_CHARS);
        assert!(ov_title.ends_with('…'));

        // Missing title serializes cleanly without `"title"` key
        assert!(by_id[id_none].title.is_none());
        let json = serde_json::to_string(by_id[id_none]).unwrap();
        assert!(!json.contains("\"title\""));
    }

    #[test]
    fn empty_root_returns_empty_catalog() {
        let tmp = tempfile::tempdir().unwrap();
        let catalog = build_conversation_catalog_in(tmp.path()).unwrap();
        assert!(catalog.items.is_empty());
    }

    #[test]
    fn supports_root_summaries_db_and_markdown_body_fallback() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let brain_dir = root.join("brain");
        fs::create_dir_all(brain_dir.join("conv-root-db")).unwrap();
        fs::create_dir_all(brain_dir.join("conv-body-line")).unwrap();

        let root_db = root.join("conversation_summaries.db");
        {
            let conn = Connection::open(&root_db).unwrap();
            conn.execute(
                "CREATE TABLE conversation_summaries (conversation_id TEXT PRIMARY KEY, summary TEXT)",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO conversation_summaries (conversation_id, summary) VALUES ('conv-root-db', 'Root DB Summary Title')",
                [],
            )
            .unwrap();
        }

        fs::write(
            brain_dir.join("conv-body-line").join("notes.md"),
            "---\nauthor: test\n---\n<!-- comment -->\n- [ ] Audit keyring fallback on Linux\n",
        )
        .unwrap();

        let catalog = build_conversation_catalog_in(root).unwrap();
        let by_id: HashMap<&str, &ConversationCatalogItem> =
            catalog.items.iter().map(|i| (i.id.as_str(), i)).collect();

        assert_eq!(
            by_id["conv-root-db"].title.as_deref(),
            Some("Root DB Summary Title")
        );
        assert_eq!(
            by_id["conv-body-line"].title.as_deref(),
            Some("Audit keyring fallback on Linux")
        );
    }

    #[test]
    fn excludes_raw_and_blob_summary_columns_and_falls_back_to_markdown() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let conv_dir = root.join("conversations");
        let brain_dir = root.join("brain");
        fs::create_dir_all(&conv_dir).unwrap();
        fs::create_dir_all(brain_dir.join("conv-raw-fallback")).unwrap();

        fs::write(conv_dir.join("conv-raw-fallback.pb"), b"pb").unwrap();
        fs::write(conv_dir.join("conv-raw-only.pb"), b"pb").unwrap();
        fs::write(
            brain_dir
                .join("conv-raw-fallback")
                .join("implementation_plan.md"),
            "# Clean Markdown Fallback Title\nDetails",
        )
        .unwrap();

        let summaries_db = conv_dir.join("conversation_summaries.db");
        {
            let conn = Connection::open(&summaries_db).unwrap();
            // Include real agy 2.43+ `raw_summary BLOB` plus text-typed `summary_raw` & `summary_blob` decoys
            conn.execute(
                "CREATE TABLE conversation_summaries (
                    conversation_id TEXT PRIMARY KEY,
                    title TEXT,
                    raw_summary BLOB,
                    summary_raw TEXT,
                    summary_blob TEXT,
                    raw_title TEXT
                )",
                [],
            )
            .unwrap();
            // Craft a protobuf-like payload whose bytes are all printable ASCII + leading 0x0a (`\n`)
            let proto_like_blob: &[u8] = b"\x0a\x24ProtobufWireHeaderTitleDecoyPayload!";
            conn.execute(
                "INSERT INTO conversation_summaries (conversation_id, title, raw_summary, summary_raw, summary_blob, raw_title)
                 VALUES (?1, 'Untitled', ?2, 'Decoy Suffix Raw', 'Decoy Blob Col', 'Decoy Prefix Raw')",
                rusqlite::params!["conv-raw-fallback", proto_like_blob],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO conversation_summaries (conversation_id, title, raw_summary, summary_raw, summary_blob, raw_title)
                 VALUES (?1, '', ?2, 'Decoy Suffix Raw 2', 'Decoy Blob Col 2', 'Decoy Prefix Raw 2')",
                rusqlite::params!["conv-raw-only", proto_like_blob],
            )
            .unwrap();
        }

        let catalog = build_conversation_catalog_in(root).unwrap();
        let by_id: HashMap<&str, &ConversationCatalogItem> =
            catalog.items.iter().map(|i| (i.id.as_str(), i)).collect();

        assert_eq!(
            by_id["conv-raw-fallback"].title.as_deref(),
            Some("Clean Markdown Fallback Title"),
            "raw_summary/summary_raw/summary_blob/raw_title columns must be skipped"
        );
        assert_eq!(
            by_id["conv-raw-only"].title, None,
            "Without markdown fallback, excluded raw/blob columns must yield None"
        );
    }

    #[test]
    fn redacts_secrets_in_candidate_titles_before_truncation() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let brain_dir = root.join("brain");
        let conv_id = "conv-secret-title";
        let logs_dir = brain_dir
            .join(conv_id)
            .join(".system_generated")
            .join("logs");
        fs::create_dir_all(&logs_dir).unwrap();

        // Place secret straddling the 60-char truncation boundary so naive post-truncation redaction would leak a prefix
        let secret = "ya29.a0SuperSecretTokenThatCrossesTheSixtyCharacterLimit1234567890";
        fs::write(
            logs_dir.join("overview.txt"),
            format!(
                "<USER_REQUEST>\nFix failing OAuth refresh when handling bearer {}\n</USER_REQUEST>",
                secret
            ),
        )
        .unwrap();

        let catalog = build_conversation_catalog_in(root).unwrap();
        assert_eq!(catalog.items.len(), 1);
        let title = catalog.items[0].title.as_deref().unwrap();
        assert!(title.chars().count() <= MAX_TITLE_CHARS);
        assert!(
            title.contains("[REDACTED]"),
            "Expected redacted placeholder in title, got: {}",
            title
        );
        assert!(!title.contains("ya29."));
        assert!(!title.contains("SuperSecret"));
    }
}
