const REDACTED: &str = "[REDACTED]";

fn is_token_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-')
}

fn is_key_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')
}

fn is_query_val_char(b: u8) -> bool {
    !matches!(
        b,
        b'&' | b' ' | b'\t' | b'\r' | b'\n' | b'"' | b'\'' | b')' | b'}' | b']' | b',' | b';'
    )
}

fn is_bearer_token_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'~' | b'+' | b'/' | b'=')
}

fn is_word_boundary_before(bytes: &[u8], idx: usize) -> bool {
    if idx == 0 {
        return true;
    }
    let prev = bytes[idx - 1];
    !(prev.is_ascii_alphanumeric() || prev == b'_')
}

fn is_key_boundary_before(bytes: &[u8], idx: usize) -> bool {
    if idx == 0 {
        return true;
    }
    let prev = bytes[idx - 1];
    !(prev.is_ascii_alphanumeric() || prev == b'_' || prev == b'-')
}

fn starts_with_ignore_ascii_case(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.len() >= needle.len() && haystack[..needle.len()].eq_ignore_ascii_case(needle)
}

/// Trim trailing sentence punctuation (`.`) from a matched token span while keeping internal dots.
fn trim_trailing_dots(bytes: &[u8], start: usize, mut end: usize) -> usize {
    while end > start && bytes[end - 1] == b'.' {
        end -= 1;
    }
    end
}

fn try_match_prefix_token(
    bytes: &[u8],
    pos: usize,
    prefix: &[u8],
    char_pred: fn(u8) -> bool,
    require_non_dot_char: bool,
    strict_key_boundary: bool,
) -> Option<usize> {
    let boundary_ok = if strict_key_boundary {
        is_key_boundary_before(bytes, pos)
    } else {
        is_word_boundary_before(bytes, pos)
    };
    if !boundary_ok || !bytes[pos..].starts_with(prefix) {
        return None;
    }
    let suffix_start = pos + prefix.len();
    let mut end = suffix_start;
    while end < bytes.len() && char_pred(bytes[end]) {
        end += 1;
    }
    end = trim_trailing_dots(bytes, suffix_start, end);
    if end <= suffix_start {
        return None;
    }
    if require_non_dot_char && !bytes[suffix_start..end].iter().any(|&b| b != b'.') {
        return None;
    }
    Some(end)
}

fn try_match_jwt(bytes: &[u8], pos: usize) -> Option<usize> {
    if !is_word_boundary_before(bytes, pos) || !bytes[pos..].starts_with(b"eyJ") {
        return None;
    }
    let mut end = pos + 3;
    while end < bytes.len() && is_token_char(bytes[end]) {
        end += 1;
    }
    end = trim_trailing_dots(bytes, pos + 3, end);
    let slice = &bytes[pos..end];
    // Require `eyJ[A-Za-z0-9._-]+\.[A-Za-z0-9._-]+` (at least one dot with non-empty segments).
    let dot_pos = slice.iter().position(|&b| b == b'.')?;
    if dot_pos <= 3 || dot_pos + 1 >= slice.len() {
        return None;
    }
    if !slice[dot_pos + 1..].iter().any(|&b| b != b'.') {
        return None;
    }
    Some(end)
}

const SECRET_KV_KEYS: &[&[u8]] = &[
    b"client_secret",
    b"clientsecret",
    b"x-codeium-csrf-token",
    b"x-ag-admin-token",
    b"refresh_token",
    b"refreshtoken",
    b"access_token",
    b"accesstoken",
    b"admin_token",
    b"admintoken",
    b"csrf_token",
    b"csrf-token",
    b"csrftoken",
    b"id_token",
    b"idtoken",
    b"api_key",
    b"apikey",
    b"passphrase",
];

/// Scans the delimiter (`=` or `:`) and value span following a matched key name.
/// Supports raw and backslash-escaped quotes (`"..."`, `'...'`, `\"...\"`, `\'...\'`)
/// as well as unquoted query/form/header values.
/// Returns `(val_start, val_end, is_quoted)`.
fn scan_kv_value_span(bytes: &[u8], after_key: usize) -> Option<(usize, usize, bool)> {
    let mut cursor = after_key;
    // Optional closing quote around key in JSON/YAML (`"client_secret": "..."` or `\"client_secret\":\"...\"`)
    if cursor + 1 < bytes.len()
        && bytes[cursor] == b'\\'
        && matches!(bytes[cursor + 1], b'"' | b'\'')
    {
        cursor += 2;
    } else if cursor < bytes.len() && matches!(bytes[cursor], b'"' | b'\'') {
        cursor += 1;
    }
    while cursor < bytes.len() && matches!(bytes[cursor], b' ' | b'\t') {
        cursor += 1;
    }
    if cursor >= bytes.len() || !matches!(bytes[cursor], b'=' | b':') {
        return None;
    }
    cursor += 1;
    while cursor < bytes.len() && matches!(bytes[cursor], b' ' | b'\t') {
        cursor += 1;
    }
    if cursor >= bytes.len() {
        return None;
    }

    // Backslash-escaped quoted value: `\"client_secret\":\"secret-val\"` or `\'client_secret\':\'secret-val\'`
    if cursor + 1 < bytes.len()
        && bytes[cursor] == b'\\'
        && matches!(bytes[cursor + 1], b'"' | b'\'')
    {
        let quote = bytes[cursor + 1];
        let val_start = cursor + 2;
        let mut end = val_start;
        while end < bytes.len() {
            if bytes[end] == b'\\' && end + 1 < bytes.len() && bytes[end + 1].is_ascii() {
                if bytes[end + 1] == quote {
                    break;
                }
                end += 2;
                continue;
            }
            if bytes[end] == quote {
                break;
            }
            end += 1;
        }
        if end == val_start {
            return None;
        }
        return Some((val_start, end, true));
    }

    // Quoted value: `"client_secret": "secret-val"` or `'client_secret': 'secret-val'`
    if matches!(bytes[cursor], b'"' | b'\'') {
        let quote = bytes[cursor];
        let val_start = cursor + 1;
        let mut end = val_start;
        while end < bytes.len() {
            if bytes[end] == b'\\' && end + 1 < bytes.len() && bytes[end + 1].is_ascii() {
                end += 2;
                continue;
            }
            if bytes[end] == quote {
                break;
            }
            end += 1;
        }
        if end == val_start {
            return None;
        }
        return Some((val_start, end, true));
    }

    // Unquoted query/form/kv value: `client_secret=GOCSPX-xxx&foo=bar`
    let val_start = cursor;
    let mut end = val_start;
    if bytes[val_start..].starts_with(REDACTED.as_bytes()) {
        end += REDACTED.len();
    }
    while end < bytes.len() && is_query_val_char(bytes[end]) {
        if bytes[end] == b'\\'
            && end + 1 < bytes.len()
            && matches!(bytes[end + 1], b'"' | b'\'' | b'n' | b'r' | b't')
        {
            break;
        }
        end += 1;
    }
    if end == val_start {
        return None;
    }
    Some((val_start, end, false))
}

fn try_match_secret_kv(bytes: &[u8], pos: usize) -> Option<(usize, usize)> {
    if !is_key_boundary_before(bytes, pos) {
        return None;
    }
    let matched_key = SECRET_KV_KEYS
        .iter()
        .copied()
        .find(|key| starts_with_ignore_ascii_case(&bytes[pos..], key))?;
    let (val_start, val_end, _) = scan_kv_value_span(bytes, pos + matched_key.len())?;
    Some((val_start, val_end))
}

fn try_match_oauth_code_kv(bytes: &[u8], pos: usize) -> Option<(usize, usize)> {
    const KEY: &[u8] = b"code";
    if !is_key_boundary_before(bytes, pos) || !starts_with_ignore_ascii_case(&bytes[pos..], KEY) {
        return None;
    }
    let (val_start, mut val_end, is_quoted) = scan_kv_value_span(bytes, pos + KEY.len())?;
    if !is_quoted {
        val_end = trim_trailing_dots(bytes, val_start, val_end);
    }
    let val = &bytes[val_start..val_end];
    let suffix_start = if val.starts_with(b"4/") {
        2
    } else if starts_with_ignore_ascii_case(val, b"4%2f") {
        4
    } else {
        return None;
    };
    if val.len() <= suffix_start || !val[suffix_start..].iter().any(|&b| b != b'.') {
        return None;
    }
    Some((val_start, val_end))
}

fn try_match_encoded_refresh_token(bytes: &[u8], pos: usize) -> Option<usize> {
    const PREFIX: &[u8] = b"1%2f%2f";
    if !is_word_boundary_before(bytes, pos) || !starts_with_ignore_ascii_case(&bytes[pos..], PREFIX)
    {
        return None;
    }
    let suffix_start = pos + PREFIX.len();
    let mut end = suffix_start;
    while end < bytes.len() {
        if is_token_char(bytes[end]) {
            end += 1;
            continue;
        }
        if bytes[end] == b'%'
            && end + 2 < bytes.len()
            && (bytes[end + 1..end + 3].eq_ignore_ascii_case(b"2f")
                || bytes[end + 1..end + 3].eq_ignore_ascii_case(b"2b")
                || bytes[end + 1..end + 3].eq_ignore_ascii_case(b"3d"))
        {
            end += 3;
            continue;
        }
        break;
    }
    end = trim_trailing_dots(bytes, suffix_start, end);
    if end <= suffix_start || !bytes[suffix_start..end].iter().any(|&b| b != b'.') {
        return None;
    }
    Some(end)
}

fn try_match_bearer_value(bytes: &[u8], pos: usize) -> Option<(usize, usize)> {
    const PREFIX: &[u8] = b"bearer";
    if !is_word_boundary_before(bytes, pos) || !starts_with_ignore_ascii_case(&bytes[pos..], PREFIX)
    {
        return None;
    }
    let mut cursor = pos + PREFIX.len();
    if cursor >= bytes.len() || !matches!(bytes[cursor], b' ' | b'\t') {
        return None;
    }
    while cursor < bytes.len() && matches!(bytes[cursor], b' ' | b'\t') {
        cursor += 1;
    }
    let val_start = cursor;
    let mut end = val_start;
    while end < bytes.len() && is_bearer_token_char(bytes[end]) {
        end += 1;
    }
    end = trim_trailing_dots(bytes, val_start, end);
    let token = &bytes[val_start..end];
    if token.len() < 8 {
        return None;
    }
    // Avoid redacting prose like "Expected Bearer authentication" while always redacting real tokens.
    let looks_like_secret = token.len() >= 16
        || token
            .iter()
            .any(|&b| b.is_ascii_digit() || matches!(b, b'.' | b'_' | b'-' | b'+' | b'/' | b'='));
    if !looks_like_secret {
        return None;
    }
    Some((val_start, end))
}

/// Mask OAuth access tokens (`ya29.*`), refresh tokens (`1//*`), JWTs (`eyJ*.*`),
/// Bearer/API keys (`sk-*`, `agk_*`, `GOCSPX-*`, `Bearer <secret>`), and `client_secret`
/// query/JSON values before errors are emitted to `ResponseEnvelope::err` or stderr logs.
pub fn redact_secrets(input: &str) -> String {
    if input.is_empty() {
        return String::new();
    }

    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;

    while i < bytes.len() {
        // 1. Secret query, header, or JSON key-value pair (and OAuth `code=4/...` / `code=4%2F...`)
        if matches!(
            bytes[i],
            b'c' | b'C' | b'x' | b'X' | b'r' | b'R' | b'a' | b'A' | b'i' | b'I' | b'p' | b'P'
        ) {
            if let Some((val_start, val_end)) = try_match_secret_kv(bytes, i) {
                out.push_str(&input[i..val_start]);
                out.push_str(REDACTED);
                i = val_end;
                continue;
            }
            if matches!(bytes[i], b'c' | b'C') {
                if let Some((val_start, val_end)) = try_match_oauth_code_kv(bytes, i) {
                    out.push_str(&input[i..val_start]);
                    out.push_str(REDACTED);
                    i = val_end;
                    continue;
                }
            }
        }

        // 2. OAuth access token: `ya29.[A-Za-z0-9._-]+`
        if bytes[i] == b'y' {
            if let Some(end) =
                try_match_prefix_token(bytes, i, b"ya29.", is_token_char, true, false)
            {
                out.push_str(REDACTED);
                i = end;
                continue;
            }
        }

        // 3. OAuth refresh token: `1//[A-Za-z0-9._-]+` or URL-encoded `1%2F%2F...` / `1%2f%2f...`
        if bytes[i] == b'1' {
            if let Some(end) = try_match_prefix_token(bytes, i, b"1//", is_token_char, true, false)
            {
                out.push_str(REDACTED);
                i = end;
                continue;
            }
            if let Some(end) = try_match_encoded_refresh_token(bytes, i) {
                out.push_str(REDACTED);
                i = end;
                continue;
            }
        }

        // 4. JWT: `eyJ[A-Za-z0-9._-]+\.[A-Za-z0-9._-]+`
        if bytes[i] == b'e' {
            if let Some(end) = try_match_jwt(bytes, i) {
                out.push_str(REDACTED);
                i = end;
                continue;
            }
        }

        // 5. API keys: `sk-[A-Za-z0-9_-]+`, `agk_[A-Za-z0-9_-]+`, `GOCSPX-[A-Za-z0-9_-]+`
        if bytes[i] == b's' {
            if let Some(end) = try_match_prefix_token(bytes, i, b"sk-", is_key_char, false, true) {
                out.push_str(REDACTED);
                i = end;
                continue;
            }
        }
        if bytes[i] == b'a' {
            if let Some(end) = try_match_prefix_token(bytes, i, b"agk_", is_key_char, false, true) {
                out.push_str(REDACTED);
                i = end;
                continue;
            }
        }
        if bytes[i] == b'G' {
            if let Some(end) =
                try_match_prefix_token(bytes, i, b"GOCSPX-", is_key_char, false, true)
            {
                out.push_str(REDACTED);
                i = end;
                continue;
            }
        }
        if bytes[i] == b'A' {
            if let Some(end) = try_match_prefix_token(bytes, i, b"AIza", is_key_char, false, true) {
                if end - (i + 4) >= 12 {
                    out.push_str(REDACTED);
                    i = end;
                    continue;
                }
            }
        }

        // 6. `Bearer <secret>` header values
        if matches!(bytes[i], b'b' | b'B') {
            if let Some((val_start, val_end)) = try_match_bearer_value(bytes, i) {
                out.push_str(&input[i..val_start]);
                out.push_str(REDACTED);
                i = val_end;
                continue;
            }
        }

        // Advance safely by one UTF-8 character.
        let Some(ch) = input[i..].chars().next() else {
            break;
        };
        out.push(ch);
        i += ch.len_utf8();
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_oauth_access_and_refresh_tokens() {
        let msg = "Token refresh failed for ya29.a0AfB_byC123.xyz using 1//0gAbC_dEf-456.789.";
        let out = redact_secrets(msg);
        assert_eq!(out, "Token refresh failed for [REDACTED] using [REDACTED].");
        assert!(!out.contains("ya29."));
        assert!(!out.contains("1//"));
    }

    #[test]
    fn redacts_jwts_and_preserves_non_jwt_eyj_prefix() {
        let msg = "id_token=eyJhbGciOiJSUzI1NiIsInR5cCI6IkpXVCJ9.eyJlbWFpbCI6ImFAYi5jb20ifQ.sig_12345 failed";
        let out = redact_secrets(msg);
        assert_eq!(out, "id_token=[REDACTED] failed");
        assert!(!out.contains("eyJhbG"));

        // Single-segment eyJ without a dot is not a JWT
        assert_eq!(redact_secrets("tag eyJonlysegment"), "tag eyJonlysegment");
    }

    #[test]
    fn redacts_api_keys_and_bearer_headers_without_false_positives() {
        let msg = "Auth failed: sk-ant-api03-secret_99, agk_live_abc123, Authorization: Bearer tok_9876543210";
        let out = redact_secrets(msg);
        assert_eq!(
            out,
            "Auth failed: [REDACTED], [REDACTED], Authorization: Bearer [REDACTED]"
        );

        // Must NOT mangle normal words containing "sk-" or prose mentioning Bearer
        let benign = "task-123 on disk-0 requires Bearer header with token_type Bearer";
        assert_eq!(redact_secrets(benign), benign);
    }

    #[test]
    fn redacts_client_secret_in_query_strings_and_json() {
        let query = "POST https://oauth2.googleapis.com/token?client_id=abc&client_secret=superSecret%2F123&grant_type=refresh_token";
        assert_eq!(
            redact_secrets(query),
            "POST https://oauth2.googleapis.com/token?client_id=abc&client_secret=[REDACTED]&grant_type=refresh_token"
        );

        let json = r#"{"client_id":"abc","client_secret":"my-secret-value","ok":false}"#;
        assert_eq!(
            redact_secrets(json),
            r#"{"client_id":"abc","client_secret":"[REDACTED]","ok":false}"#
        );

        let google_secret = "Rejected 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";
        assert_eq!(redact_secrets(google_secret), "Rejected [REDACTED]");
    }

    #[test]
    fn preserves_utf8_and_helpful_validation_hints() {
        let hint = "You pasted a short-lived access_token ('ya29...'). Provide a refresh_token ('1//') — 完了";
        assert_eq!(redact_secrets(hint), hint);
    }

    #[test]
    fn redacts_camelcase_keys_escaped_json_url_encoded_refresh_and_oauth_codes_idempotently() {
        // 1. camelCase keys across JSON & query strings
        let camel = r#"{"clientSecret":"sec1","csrfToken":"csrf2","refreshToken":"rt3","accessToken":"at4","idToken":"id5","apiKey":"key6","adminToken":"adm7"}"#;
        let camel_out = redact_secrets(camel);
        assert_eq!(
            camel_out,
            r#"{"clientSecret":"[REDACTED]","csrfToken":"[REDACTED]","refreshToken":"[REDACTED]","accessToken":"[REDACTED]","idToken":"[REDACTED]","apiKey":"[REDACTED]","adminToken":"[REDACTED]"}"#
        );
        assert_eq!(redact_secrets(&camel_out), camel_out);

        // 2. Backslash-escaped JSON quotes (`\"` and `\'`)
        let escaped = r#"body="{\"refresh_token\":\"1//0gEscapedSecret\",\"clientSecret\":\"mySecretVal\",\"ok\":false}""#;
        let escaped_out = redact_secrets(escaped);
        assert_eq!(
            escaped_out,
            r#"body="{\"refresh_token\":\"[REDACTED]\",\"clientSecret\":\"[REDACTED]\",\"ok\":false}""#
        );
        assert_eq!(redact_secrets(&escaped_out), escaped_out);

        let single_escaped = r#"\'accessToken\': \'ya29.esc_secret_99\'"#;
        let single_out = redact_secrets(single_escaped);
        assert_eq!(single_out, r#"\'accessToken\': \'[REDACTED]\'"#);
        assert_eq!(redact_secrets(&single_out), single_out);

        // 3. URL-encoded `1%2F%2F` / `1%2f%2f` refresh tokens (case-insensitive)
        let encoded_rt =
            "POST /token body=1%2F%2F0gAbC_dEf-456%2Fpart2&alt=1%2f%2f0gLower_789. bare=1%2F%2F";
        let encoded_out = redact_secrets(encoded_rt);
        assert_eq!(
            encoded_out,
            "POST /token body=[REDACTED]&alt=[REDACTED]. bare=1%2F%2F"
        );
        assert_eq!(redact_secrets(&encoded_out), encoded_out);

        // 4. OAuth authorization `code=4/...` and `code=4%2F...` without clobbering normal error codes
        let cb_url =
            "GET /oauth-callback?code=4/0AeaYSH_secret123&state=xyz & code=4%2f0Aea_enc456&ok=1";
        let cb_out = redact_secrets(cb_url);
        assert_eq!(
            cb_out,
            "GET /oauth-callback?code=[REDACTED]&state=xyz & code=[REDACTED]&ok=1"
        );
        assert_eq!(redact_secrets(&cb_out), cb_out);

        let benign_codes = r#"HTTP code=400 error code=403 {"code":"INVALID_ARGS"} code=4/"#;
        assert_eq!(redact_secrets(benign_codes), benign_codes);

        // 5. Strict idempotency on unquoted key=value and bracket-wrapped values
        let unquoted = "err [refresh_token=raw_secret_123] api_key=abc_456&next=1";
        let once = redact_secrets(unquoted);
        assert_eq!(
            once,
            "err [refresh_token=[REDACTED]] api_key=[REDACTED]&next=1"
        );
        assert_eq!(redact_secrets(&once), once);

        // 6. Backup passphrase JSON/query KV redaction without mangling human prose
        let pass_json = r#"{"passphrase":"Correct Horse Battery Staple!"} passphrase=raw_pass_99"#;
        let pass_out = redact_secrets(pass_json);
        assert_eq!(
            pass_out,
            r#"{"passphrase":"[REDACTED]"} passphrase=[REDACTED]"#
        );
        assert_eq!(redact_secrets(&pass_out), pass_out);
        let pass_prose = "Backup passphrase must be at least 8 characters long.";
        assert_eq!(redact_secrets(pass_prose), pass_prose);
    }
}
