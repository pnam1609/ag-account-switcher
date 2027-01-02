//! Clean-room OAuth2 Authorization Code + PKCE (`S256`) & Multi-Track Grant Refresh engine.

use crate::codec::extract_email_from_jwt;
use crate::domain::{AccountProfile, GrantTrack, OAuthGrant};
use crate::spec::{
    build_hub_user_agent_async, CONSUMER_OAUTH_SCOPES, ENTERPRISE_FLEXIBLE_SCOPES,
    GO_KEYRING_B64_PREFIX, OAUTH_EXPIRY_SAFETY_MARGIN_SECS, PUBLIC_STANDARD_CLIENT_ID,
    PUBLIC_STANDARD_CLIENT_SECRET, PUBLIC_UNIFIED_GCP_CLIENT_ID, PUBLIC_UNIFIED_GCP_CLIENT_SECRET,
};
use crate::utils::redact::redact_secrets;
use base64::{
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
    Engine as _,
};
use rand::{rngs::OsRng, RngCore};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::fmt;
use std::time::Duration;
use thiserror::Error;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;
use url::Url;

#[derive(Debug, Error)]
pub enum AuthError {
    #[error("HTTP client initialization failed: {0}")]
    ClientInit(String),
    #[error("OAuth state mismatch or missing authorization code: {0}")]
    CallbackValidation(String),
    #[error("OAuth authorization timed out waiting for browser redirect")]
    TimedOut,
    #[error("Token endpoint rejected grant ({status}): {detail}")]
    TokenRejected { status: u16, detail: String },
    #[error("Network request failed: {0}")]
    Transport(String),
}

#[derive(Clone)]
pub struct TrackClientCredentials {
    pub track: GrantTrack,
    pub client_id: String,
    pub client_secret: String,
    pub scopes: &'static [&'static str],
}

impl fmt::Debug for TrackClientCredentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TrackClientCredentials")
            .field("track", &self.track)
            .field("client_id", &self.client_id)
            .field("client_secret", &"[REDACTED]")
            .field("scopes", &self.scopes)
            .finish()
    }
}

pub fn resolve_track_credentials(track: GrantTrack) -> TrackClientCredentials {
    let read_env = |key: &str| -> Option<String> {
        std::env::var(key)
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
    };

    match track {
        GrantTrack::Standard => TrackClientCredentials {
            track,
            client_id: read_env("AG_SWITCHER_OAUTH_CLIENT_ID")
                .unwrap_or_else(|| PUBLIC_STANDARD_CLIENT_ID.to_string()),
            client_secret: read_env("AG_SWITCHER_OAUTH_CLIENT_SECRET")
                .unwrap_or_else(|| PUBLIC_STANDARD_CLIENT_SECRET.to_string()),
            scopes: CONSUMER_OAUTH_SCOPES,
        },
        GrantTrack::Unified => TrackClientCredentials {
            track,
            client_id: read_env("AG_SWITCHER_GCP_OAUTH_CLIENT_ID")
                .unwrap_or_else(|| PUBLIC_UNIFIED_GCP_CLIENT_ID.to_string()),
            client_secret: read_env("AG_SWITCHER_GCP_OAUTH_CLIENT_SECRET")
                .unwrap_or_else(|| PUBLIC_UNIFIED_GCP_CLIENT_SECRET.to_string()),
            scopes: CONSUMER_OAUTH_SCOPES,
        },
        GrantTrack::EnterpriseGcp => TrackClientCredentials {
            track,
            client_id: read_env("AG_SWITCHER_GCP_OAUTH_CLIENT_ID")
                .unwrap_or_else(|| PUBLIC_UNIFIED_GCP_CLIENT_ID.to_string()),
            client_secret: read_env("AG_SWITCHER_GCP_OAUTH_CLIENT_SECRET")
                .unwrap_or_else(|| PUBLIC_UNIFIED_GCP_CLIENT_SECRET.to_string()),
            scopes: ENTERPRISE_FLEXIBLE_SCOPES,
        },
    }
}

#[derive(Clone)]
pub struct VerifiedAuthorization {
    pub track: GrantTrack,
    pub grant: OAuthGrant,
    pub email: Option<String>,
    pub display_name: Option<String>,
    pub project_id: Option<String>,
}

impl fmt::Debug for VerifiedAuthorization {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VerifiedAuthorization")
            .field("track", &self.track)
            .field("grant", &"[REDACTED]")
            .field("email", &self.email)
            .field("display_name", &self.display_name)
            .field("project_id", &self.project_id)
            .finish()
    }
}

#[derive(Deserialize)]
struct GoogleTokenPayload {
    access_token: String,
    #[serde(default = "default_expiry_secs")]
    expires_in: i64,
    #[serde(default = "default_bearer")]
    token_type: String,
    #[serde(default)]
    refresh_token: Option<String>,
    #[serde(default)]
    id_token: Option<String>,
}

impl fmt::Debug for GoogleTokenPayload {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GoogleTokenPayload")
            .field("access_token", &"[REDACTED]")
            .field("expires_in", &self.expires_in)
            .field("token_type", &self.token_type)
            .field(
                "refresh_token",
                &self.refresh_token.as_ref().map(|_| "[REDACTED]"),
            )
            .field("id_token", &self.id_token.as_ref().map(|_| "[REDACTED]"))
            .finish()
    }
}

fn default_expiry_secs() -> i64 {
    3599
}

fn default_bearer() -> String {
    "Bearer".to_string()
}

#[derive(Debug, Deserialize)]
struct GoogleProfilePayload {
    email: Option<String>,
    name: Option<String>,
    given_name: Option<String>,
    family_name: Option<String>,
}

fn generate_pkce_pair() -> (String, String) {
    let mut entropy = [0u8; 32];
    OsRng.fill_bytes(&mut entropy);
    let verifier = URL_SAFE_NO_PAD.encode(entropy);
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    (verifier, challenge)
}

fn generate_csrf_nonce() -> String {
    let mut raw = [0u8; 18];
    OsRng.fill_bytes(&mut raw);
    URL_SAFE_NO_PAD.encode(raw)
}

fn build_http_client() -> Result<reqwest::Client, AuthError> {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|e| AuthError::ClientInit(redact_secrets(&e.to_string())))
}

/// Run an interactive loopback PKCE OAuth2 login session on `127.0.0.1:<ephemeral>`.
pub async fn authorize_interactive_pkce<F>(
    track: GrantTrack,
    allow_stdin_paste: bool,
    max_wait: Duration,
    on_url_ready: F,
) -> Result<VerifiedAuthorization, String>
where
    F: FnOnce(&str, &str, &str),
{
    let creds = resolve_track_credentials(track);
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|e| format!("Failed binding loopback OAuth listener: {}", e))?;
    let port = listener
        .local_addr()
        .map_err(|e| format!("Failed reading loopback listener port: {}", e))?
        .port();

    let redirect_uri = format!("http://127.0.0.1:{}/oauth-callback", port);
    let csrf_state = generate_csrf_nonce();
    let (pkce_verifier, pkce_challenge) = generate_pkce_pair();

    let auth_endpoint = crate::sandbox::google_auth_endpoint();
    let mut auth_url =
        Url::parse(&auth_endpoint).map_err(|e| format!("Invalid Google Auth URL: {}", e))?;
    auth_url
        .query_pairs_mut()
        .append_pair("client_id", &creds.client_id)
        .append_pair("redirect_uri", &redirect_uri)
        .append_pair("response_type", "code")
        .append_pair("scope", &creds.scopes.join(" "))
        .append_pair("access_type", "offline")
        .append_pair("prompt", "consent")
        .append_pair("include_granted_scopes", "true")
        .append_pair("state", &csrf_state)
        .append_pair("code_challenge", &pkce_challenge)
        .append_pair("code_challenge_method", "S256");

    on_url_ready(auth_url.as_str(), &redirect_uri, &csrf_state);

    let auth_code = wait_for_authorization_code(listener, &csrf_state, allow_stdin_paste, max_wait)
        .await
        .map_err(|e| e.to_string())?;

    let http = build_http_client().map_err(|e| redact_secrets(&e.to_string()))?;
    let token_endpoint = crate::sandbox::google_token_endpoint();
    let grant = exchange_authorization_code_at(
        &http,
        &token_endpoint,
        &creds,
        &auth_code,
        &redirect_uri,
        &pkce_verifier,
    )
    .await?;

    let (email, display_name) =
        resolve_identity(&http, &grant.access_token, grant.id_token.as_deref()).await;
    let project_id = discover_cloudcode_project(&http, &grant.access_token).await;

    Ok(VerifiedAuthorization {
        track,
        grant,
        email,
        display_name,
        project_id,
    })
}

async fn exchange_authorization_code_at(
    http: &reqwest::Client,
    token_endpoint: &str,
    creds: &TrackClientCredentials,
    auth_code: &str,
    redirect_uri: &str,
    pkce_verifier: &str,
) -> Result<OAuthGrant, String> {
    let form = [
        ("code", auth_code),
        ("client_id", creds.client_id.as_str()),
        ("client_secret", creds.client_secret.as_str()),
        ("redirect_uri", redirect_uri),
        ("grant_type", "authorization_code"),
        ("code_verifier", pkce_verifier),
    ];

    let ua = build_hub_user_agent_async().await;
    let resp = http
        .post(token_endpoint)
        .header(reqwest::header::USER_AGENT, ua)
        .form(&form)
        .send()
        .await
        .map_err(|e| {
            format!(
                "OAuth code exchange failed: {}",
                redact_secrets(&e.to_string())
            )
        })?;

    let status = resp.status();
    if !status.is_success() {
        let body = resp.text().await.unwrap_or_default();
        return Err(format!(
            "Google token endpoint rejected code ({}): {}",
            status.as_u16(),
            redact_secrets(&body)
        ));
    }

    let token_body: GoogleTokenPayload = resp.json().await.map_err(|e| {
        format!(
            "Invalid token JSON from Google: {}",
            redact_secrets(&e.to_string())
        )
    })?;

    let refresh_token = token_body
        .refresh_token
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| {
            "Google did not issue a refresh_token; please re-authorize with consent.".to_string()
        })?;

    let now = chrono::Utc::now().timestamp();
    Ok(OAuthGrant {
        access_token: token_body.access_token,
        refresh_token,
        expires_in: token_body.expires_in,
        expires_at: now.saturating_add(token_body.expires_in),
        token_type: token_body.token_type,
        id_token: token_body.id_token,
    })
}

async fn wait_for_authorization_code(
    listener: TcpListener,
    expected_state: &str,
    allow_stdin: bool,
    max_wait: Duration,
) -> Result<String, AuthError> {
    let state_copy = expected_state.to_string();
    let loopback_task = async move {
        let (tx, mut rx) = tokio::sync::mpsc::channel::<Result<String, AuthError>>(1);
        let mut conns = tokio::task::JoinSet::new();

        loop {
            tokio::select! {
                biased;
                maybe_res = rx.recv() => {
                    return match maybe_res {
                        Some(res) => res,
                        None => Err(AuthError::Transport(
                            "OAuth callback listener channel closed unexpectedly".to_string(),
                        )),
                    };
                }
                accept_res = listener.accept() => {
                    let (mut socket, _) = accept_res
                        .map_err(|e| AuthError::Transport(redact_secrets(&e.to_string())))?;
                    while conns.try_join_next().is_some() {}
                    if conns.len() >= 64 {
                        drop(socket);
                        continue;
                    }
                    let tx_conn = tx.clone();
                    let state_conn = state_copy.clone();
                    conns.spawn(async move {
                        let mut buf = vec![0u8; 8192];
                        let n = match tokio::time::timeout(Duration::from_secs(3), async {
                            let mut total = 0;
                            while total < buf.len() {
                                let read_n = socket.read(&mut buf[total..]).await?;
                                if read_n == 0 {
                                    break;
                                }
                                total += read_n;
                                if buf[..total].contains(&b'\n') {
                                    break;
                                }
                            }
                            Ok::<usize, std::io::Error>(total)
                        })
                        .await
                        {
                            Ok(Ok(n)) if n > 0 => n,
                            _ => return,
                        };
                        let req_head = String::from_utf8_lossy(&buf[..n]);
                        let Some(first_line) = req_head.lines().next() else {
                            return;
                        };
                        let Some(path_and_query) = first_line.split_whitespace().nth(1) else {
                            return;
                        };
                        if !path_and_query.starts_with("/oauth-callback")
                            && !path_and_query.starts_with("/?")
                            && !path_and_query.contains("code=")
                        {
                            let not_found = b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                            let _ = tokio::time::timeout(Duration::from_secs(2), async {
                                let _ = socket.write_all(not_found).await;
                                let _ = socket.shutdown().await;
                            })
                            .await;
                            return;
                        }

                        let synthetic = format!("http://127.0.0.1{}", path_and_query);
                        match extract_code_from_callback_url(&synthetic, &state_conn) {
                            Ok(code) => {
                                let html = "<!doctype html><html><head><meta charset=\"utf-8\"><title>Authorized</title></head><body style=\"font-family:system-ui,sans-serif;padding:40px;text-align:center\"><h2>Authorization Complete</h2><p>You may close this tab and return to your editor.</p></body></html>";
                                let reply = format!(
                                    "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                                    html.len(),
                                    html
                                );
                                let _ = tokio::time::timeout(Duration::from_secs(2), async {
                                    let _ = socket.write_all(reply.as_bytes()).await;
                                    let _ = socket.shutdown().await;
                                })
                                .await;
                                let _ = tx_conn.try_send(Ok(code));
                            }
                            Err(err) => {
                                let body = "Authorization failed or cancelled. Please return to your editor.";
                                let reply = format!(
                                    "HTTP/1.1 400 Bad Request\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                                    body.len(),
                                    body
                                );
                                let _ = tokio::time::timeout(Duration::from_secs(2), async {
                                    let _ = socket.write_all(reply.as_bytes()).await;
                                    let _ = socket.shutdown().await;
                                })
                                .await;
                                let _ = tx_conn.try_send(Err(err));
                            }
                        }
                    });
                }
            }
        }
    };

    let state_stdin = expected_state.to_string();
    let stdin_task = async move {
        if !allow_stdin {
            std::future::pending::<Result<String, AuthError>>().await
        } else {
            let mut reader = BufReader::new(tokio::io::stdin()).lines();
            while let Ok(Some(line)) = reader.next_line().await {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                return parse_manual_oauth_stdin_line(trimmed, &state_stdin);
            }
            std::future::pending::<Result<String, AuthError>>().await
        }
    };

    tokio::time::timeout(max_wait, async {
        tokio::select! {
            res = loopback_task => res,
            res = stdin_task => res,
        }
    })
    .await
    .map_err(|_| AuthError::TimedOut)?
}

pub fn extract_code_from_callback_url(
    raw_url: &str,
    expected_state: &str,
) -> Result<String, AuthError> {
    let parsed = Url::parse(raw_url)
        .map_err(|e| AuthError::CallbackValidation(format!("Malformed callback URL: {}", e)))?;

    let mut code_opt: Option<String> = None;
    let mut state_opt: Option<String> = None;
    let mut err_opt: Option<String> = None;

    for (k, v) in parsed.query_pairs() {
        match k.as_ref() {
            "code" if !v.trim().is_empty() => code_opt = Some(v.trim().to_string()),
            "state" if !v.trim().is_empty() => state_opt = Some(v.trim().to_string()),
            "error" if !v.trim().is_empty() => err_opt = Some(v.trim().to_string()),
            _ => {}
        }
    }

    if let Some(oauth_err) = err_opt {
        return Err(AuthError::CallbackValidation(format!(
            "Google OAuth returned error '{}'",
            redact_secrets(&oauth_err)
        )));
    }

    if !expected_state.is_empty() {
        match state_opt {
            Some(ref s) if s == expected_state => {}
            _ => {
                return Err(AuthError::CallbackValidation(
                    "CSRF state parameter mismatch on OAuth callback".to_string(),
                ));
            }
        }
    }

    code_opt.ok_or_else(|| {
        AuthError::CallbackValidation("Missing 'code' query parameter in callback URL".to_string())
    })
}

pub fn parse_manual_oauth_stdin_line(
    raw_line: &str,
    expected_state: &str,
) -> Result<String, AuthError> {
    let trimmed = raw_line.trim();
    if trimmed.is_empty() {
        return Err(AuthError::CallbackValidation(
            "Manual OAuth callback input is empty".to_string(),
        ));
    }

    let extracted = if trimmed.starts_with('{') {
        let parsed: Value = serde_json::from_str(trimmed).map_err(|e| {
            AuthError::CallbackValidation(format!("Malformed manual OAuth JSON payload: {}", e))
        })?;
        parsed
            .get("manual_input")
            .or_else(|| parsed.get("callback_url"))
            .or_else(|| parsed.get("input"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                AuthError::CallbackValidation(
                    "Missing 'manual_input' or 'callback_url' in manual OAuth JSON payload"
                        .to_string(),
                )
            })?
            .to_string()
    } else {
        trimmed.to_string()
    };

    extract_code_from_manual_paste(&extracted, expected_state)
}

fn extract_code_from_manual_paste(raw: &str, expected_state: &str) -> Result<String, AuthError> {
    let trimmed = raw.trim();
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        return extract_code_from_callback_url(trimmed, expected_state);
    }
    if trimmed.starts_with("127.0.0.1:") || trimmed.starts_with("localhost:") {
        let synthetic = format!("http://{}", trimmed);
        return extract_code_from_callback_url(&synthetic, expected_state);
    }
    if trimmed.starts_with("/oauth-callback")
        || trimmed.starts_with("/?")
        || trimmed.starts_with('?')
    {
        let suffix = trimmed.trim_start_matches('/');
        let synthetic = format!("http://127.0.0.1/{}", suffix);
        return extract_code_from_callback_url(&synthetic, expected_state);
    }
    if expected_state.is_empty()
        && !trimmed.starts_with('{')
        && (trimmed.starts_with("4/") || trimmed.len() >= 16)
    {
        return Ok(trimmed.to_string());
    }
    Err(AuthError::CallbackValidation(
        "Expected full http://127.0.0.1:<port>/oauth-callback?code=...&state=... URL so CSRF state can be verified"
            .to_string(),
    ))
}

#[derive(Clone)]
pub struct ParsedTokenPaste {
    pub refresh_token: String,
    pub track_hint: Option<GrantTrack>,
    pub email_hint: Option<String>,
    pub project_hint: Option<String>,
    pub id_token_hint: Option<String>,
}

impl fmt::Debug for ParsedTokenPaste {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ParsedTokenPaste")
            .field("refresh_token", &"[REDACTED]")
            .field("track_hint", &self.track_hint)
            .field("email_hint", &self.email_hint)
            .field("project_hint", &self.project_hint)
            .field(
                "id_token_hint",
                &self.id_token_hint.as_ref().map(|_| "[REDACTED]"),
            )
            .finish()
    }
}

fn validate_extracted_refresh_token(raw: &str) -> Result<String, String> {
    let token = raw.trim();
    if token.is_empty() {
        return Err("Credential input does not contain a non-empty refresh_token".to_string());
    }
    if token.starts_with("ya29.") {
        return Err(
            "Short-lived access tokens (ya29...) cannot be persisted; provide a refresh_token (1//...)"
                .to_string(),
        );
    }
    Ok(token.to_string())
}

/// Parse a pasted `1//...` refresh token, `go-keyring-base64:...` wire string, or credential JSON.
pub fn parse_pasted_credential(raw: &str) -> Result<ParsedTokenPaste, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Credential input is empty".to_string());
    }
    if trimmed.starts_with("ya29.") {
        return Err(
            "Short-lived access tokens (ya29...) cannot be persisted; provide a refresh_token (1//...)"
                .to_string(),
        );
    }

    let unwrapped = if let Some(b64) = trimmed.strip_prefix(GO_KEYRING_B64_PREFIX) {
        let bytes = STANDARD
            .decode(b64.trim())
            .map_err(|e| format!("Invalid go-keyring base64 input: {}", e))?;
        String::from_utf8(bytes).map_err(|e| format!("Invalid UTF-8 in credential input: {}", e))?
    } else {
        trimmed.to_string()
    };

    if !unwrapped.trim_start().starts_with('{') {
        let refresh_token = validate_extracted_refresh_token(&unwrapped)?;
        return Ok(ParsedTokenPaste {
            refresh_token,
            track_hint: None,
            email_hint: None,
            project_hint: None,
            id_token_hint: None,
        });
    }

    let doc: Value = serde_json::from_str(&unwrapped)
        .map_err(|e| format!("Malformed credential JSON: {}", e))?;
    let token_node = doc.get("token").filter(|v| v.is_object()).unwrap_or(&doc);

    let raw_refresh = token_node
        .get("refresh_token")
        .and_then(Value::as_str)
        .ok_or_else(|| "JSON payload does not contain a non-empty refresh_token".to_string())?;
    let refresh_token = validate_extracted_refresh_token(raw_refresh)?;

    let id_token_hint = doc
        .get("id_token")
        .or_else(|| token_node.get("id_token"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let email_hint = doc
        .get("id_token_email")
        .or_else(|| doc.get("email"))
        .or_else(|| token_node.get("email"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| s.contains('@'))
        .map(str::to_string)
        .or_else(|| id_token_hint.as_deref().and_then(extract_email_from_jwt));

    let project_hint = doc
        .get("project_id")
        .or_else(|| token_node.get("project_id"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let track_hint = if doc.get("unified").and_then(Value::as_bool) == Some(true) {
        Some(GrantTrack::Unified)
    } else if doc
        .get("auth_method")
        .and_then(Value::as_str)
        .is_some_and(|m| m.eq_ignore_ascii_case("gcp"))
    {
        Some(GrantTrack::EnterpriseGcp)
    } else if let Some(cid) = doc.get("client_id").and_then(Value::as_str) {
        if cid.starts_with("884354919052-") {
            Some(GrantTrack::Unified)
        } else if cid.starts_with("1071006060591-") {
            Some(GrantTrack::Standard)
        } else {
            None
        }
    } else {
        None
    };

    Ok(ParsedTokenPaste {
        refresh_token,
        track_hint,
        email_hint,
        project_hint,
        id_token_hint,
    })
}

/// Refresh a Google `refresh_token`, probing candidate tracks automatically when `preferred_track` is `None`.
pub async fn refresh_and_verify_token(
    refresh_token: &str,
    preferred_track: Option<GrantTrack>,
) -> Result<VerifiedAuthorization, String> {
    let token_endpoint = crate::sandbox::google_token_endpoint();
    let userinfo_endpoint = crate::sandbox::google_userinfo_endpoint();
    let load_endpoints = crate::sandbox::cloudcode_load_endpoints();
    refresh_and_verify_token_with_endpoints(
        refresh_token,
        preferred_track,
        &token_endpoint,
        &userinfo_endpoint,
        &load_endpoints,
    )
    .await
}

async fn refresh_and_verify_token_with_endpoints(
    refresh_token: &str,
    preferred_track: Option<GrantTrack>,
    token_endpoint: &str,
    userinfo_endpoint: &str,
    load_endpoints: &[String],
) -> Result<VerifiedAuthorization, String> {
    let http = build_http_client().map_err(|e| redact_secrets(&e.to_string()))?;
    let probe_order: Vec<GrantTrack> = match preferred_track {
        Some(GrantTrack::Standard) => vec![GrantTrack::Standard, GrantTrack::Unified],
        Some(GrantTrack::Unified) => vec![GrantTrack::Unified, GrantTrack::Standard],
        Some(GrantTrack::EnterpriseGcp) => vec![GrantTrack::EnterpriseGcp, GrantTrack::Standard],
        None => vec![GrantTrack::Unified, GrantTrack::Standard],
    };

    let mut last_failure = String::from("Token refresh failed");
    for candidate_track in probe_order {
        match exchange_refresh_token_once(&http, token_endpoint, refresh_token, candidate_track)
            .await
        {
            Ok((mut grant, resolved_track)) => {
                if grant.refresh_token.trim().is_empty() {
                    grant.refresh_token = refresh_token.trim().to_string();
                }
                let (email, display_name) = resolve_identity_at(
                    &http,
                    userinfo_endpoint,
                    &grant.access_token,
                    grant.id_token.as_deref(),
                )
                .await;
                let project_id =
                    discover_cloudcode_project_at(&http, load_endpoints, &grant.access_token).await;
                return Ok(VerifiedAuthorization {
                    track: resolved_track,
                    grant,
                    email,
                    display_name,
                    project_id,
                });
            }
            Err(AuthError::TokenRejected { status, detail }) => {
                let safe_detail = redact_secrets(&detail);
                last_failure = format!("HTTP {}: {}", status, safe_detail);
                if !safe_detail
                    .to_ascii_lowercase()
                    .contains("unauthorized_client")
                {
                    break;
                }
            }
            Err(other) => {
                last_failure = redact_secrets(&other.to_string());
                break;
            }
        }
    }

    Err(redact_secrets(&last_failure))
}

async fn exchange_refresh_token_once(
    http: &reqwest::Client,
    token_endpoint: &str,
    refresh_token: &str,
    track: GrantTrack,
) -> Result<(OAuthGrant, GrantTrack), AuthError> {
    let creds = resolve_track_credentials(track);
    let params = [
        ("client_id", creds.client_id.as_str()),
        ("client_secret", creds.client_secret.as_str()),
        ("refresh_token", refresh_token.trim()),
        ("grant_type", "refresh_token"),
    ];

    let ua = build_hub_user_agent_async().await;
    let resp = http
        .post(token_endpoint)
        .header(reqwest::header::USER_AGENT, ua)
        .form(&params)
        .send()
        .await
        .map_err(|e| AuthError::Transport(redact_secrets(&e.to_string())))?;

    let status = resp.status();
    if !status.is_success() {
        let body = resp.text().await.unwrap_or_default();
        return Err(AuthError::TokenRejected {
            status: status.as_u16(),
            detail: redact_secrets(&body),
        });
    }

    let payload: GoogleTokenPayload = resp
        .json()
        .await
        .map_err(|e| AuthError::Transport(redact_secrets(&e.to_string())))?;
    let now = chrono::Utc::now().timestamp();

    let grant = OAuthGrant {
        access_token: payload.access_token,
        refresh_token: payload
            .refresh_token
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| refresh_token.trim().to_string()),
        expires_in: payload.expires_in,
        expires_at: now.saturating_add(payload.expires_in),
        token_type: payload.token_type,
        id_token: payload.id_token,
    };
    Ok((grant, track))
}

async fn resolve_identity(
    http: &reqwest::Client,
    access_token: &str,
    id_token: Option<&str>,
) -> (Option<String>, Option<String>) {
    let userinfo_endpoint = crate::sandbox::google_userinfo_endpoint();
    resolve_identity_at(http, &userinfo_endpoint, access_token, id_token).await
}

async fn resolve_identity_at(
    http: &reqwest::Client,
    userinfo_endpoint: &str,
    access_token: &str,
    id_token: Option<&str>,
) -> (Option<String>, Option<String>) {
    let ua = build_hub_user_agent_async().await;
    if let Ok(resp) = http
        .get(userinfo_endpoint)
        .bearer_auth(access_token)
        .header(reqwest::header::USER_AGENT, ua)
        .send()
        .await
    {
        if resp.status().is_success() {
            if let Ok(profile) = resp.json::<GoogleProfilePayload>().await {
                let email = profile
                    .email
                    .map(|e| e.trim().to_string())
                    .filter(|e| e.contains('@'));
                let name = profile.name.filter(|s| !s.trim().is_empty()).or_else(|| {
                    match (profile.given_name, profile.family_name) {
                        (Some(g), Some(f)) => {
                            let joined = format!("{} {}", g.trim(), f.trim());
                            (!joined.trim().is_empty()).then(|| joined.trim().to_string())
                        }
                        (Some(g), None) => (!g.trim().is_empty()).then_some(g),
                        (None, Some(f)) => (!f.trim().is_empty()).then_some(f),
                        (None, None) => None,
                    }
                });
                if email.is_some() {
                    return (email, name);
                }
            }
        }
    }

    let jwt_email = id_token.and_then(extract_email_from_jwt);
    (jwt_email, None)
}

pub async fn discover_cloudcode_project(
    http: &reqwest::Client,
    access_token: &str,
) -> Option<String> {
    let load_endpoints = crate::sandbox::cloudcode_load_endpoints();
    discover_cloudcode_project_at(http, &load_endpoints, access_token).await
}

async fn discover_cloudcode_project_at(
    http: &reqwest::Client,
    load_endpoints: &[String],
    access_token: &str,
) -> Option<String> {
    let payload = json!({ "metadata": { "ideType": "ANTIGRAVITY" } });
    let ua = build_hub_user_agent_async().await;

    for endpoint in load_endpoints {
        let Ok(resp) = http
            .post(endpoint)
            .bearer_auth(access_token)
            .header(reqwest::header::USER_AGENT, &ua)
            .json(&payload)
            .send()
            .await
        else {
            continue;
        };
        if !resp.status().is_success() {
            continue;
        }
        let Ok(body) = resp.json::<Value>().await else {
            continue;
        };
        if let Some(pid) = body
            .get("cloudaicompanionProject")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Some(pid.to_string());
        }
    }
    None
}

/// Ensure every stored grant on `profile` has a fresh non-expired `access_token` before switching or quota checks.
/// Returns `Ok(true)` if any grant was refreshed and modified in-memory.
pub async fn ensure_fresh_grants(
    profile: &mut AccountProfile,
    force_refresh: bool,
) -> Result<bool, String> {
    let token_endpoint = crate::sandbox::google_token_endpoint();
    let load_endpoints = crate::sandbox::cloudcode_load_endpoints();
    ensure_fresh_grants_with_endpoints(profile, force_refresh, &token_endpoint, &load_endpoints)
        .await
}

async fn ensure_fresh_grants_with_endpoints(
    profile: &mut AccountProfile,
    force_refresh: bool,
    token_endpoint: &str,
    load_endpoints: &[String],
) -> Result<bool, String> {
    let http = build_http_client().map_err(|e| redact_secrets(&e.to_string()))?;
    let now = chrono::Utc::now().timestamp();
    let tracks: Vec<GrantTrack> = profile.grants.keys().copied().collect();
    if tracks.is_empty() {
        return Err(format!(
            "Account '{}' has no stored OAuth grants",
            profile.email
        ));
    }

    let mut mutated = false;
    let mut last_err: Option<String> = None;
    let mut any_valid = false;
    let mut failed_tracks: Vec<GrantTrack> = Vec::new();

    for track in tracks {
        let Some(existing) = profile.grants.get(&track).cloned() else {
            continue;
        };
        let needs_refresh = force_refresh
            || existing.access_token.trim().is_empty()
            || existing.expires_at.saturating_sub(now) <= OAUTH_EXPIRY_SAFETY_MARGIN_SECS;

        if !needs_refresh {
            any_valid = true;
            continue;
        }

        if existing.refresh_token.trim().is_empty() {
            last_err = Some("Stored OAuth grant is missing a refresh_token".to_string());
            failed_tracks.push(track);
            continue;
        }

        match exchange_refresh_token_once(&http, token_endpoint, &existing.refresh_token, track)
            .await
        {
            Ok((mut fresh, _)) => {
                if fresh.id_token.is_none() {
                    fresh.id_token = existing.id_token;
                }
                if profile.project_id.is_none() {
                    profile.project_id =
                        discover_cloudcode_project_at(&http, load_endpoints, &fresh.access_token)
                            .await;
                }
                profile.grants.insert(track, fresh);
                mutated = true;
                any_valid = true;
            }
            Err(err) => {
                last_err = Some(redact_secrets(&err.to_string()));
                failed_tracks.push(track);
            }
        }
    }

    if !any_valid {
        return Err(redact_secrets(
            &last_err.unwrap_or_else(|| "Unable to refresh OAuth grant".to_string()),
        ));
    }

    if force_refresh {
        for failed_track in failed_tracks {
            if let Some(grant) = profile.grants.get_mut(&failed_track) {
                grant.access_token.clear();
                grant.expires_at = 0;
            }
        }
    }

    Ok(mutated)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pkce_and_callback_validation_enforce_csrf_state() {
        let (verifier, challenge) = generate_pkce_pair();
        assert!(verifier.len() >= 40);
        assert_ne!(verifier, challenge);

        let code = extract_code_from_callback_url(
            "http://127.0.0.1:54321/oauth-callback?code=4/0AeanS_test&state=csrf123",
            "csrf123",
        )
        .unwrap();
        assert_eq!(code, "4/0AeanS_test");

        assert!(extract_code_from_callback_url(
            "http://127.0.0.1:54321/oauth-callback?code=4/0AeanS_test&state=wrong",
            "csrf123",
        )
        .is_err());
    }

    #[test]
    fn manual_oauth_stdin_parser_accepts_manual_input_key_and_enforces_csrf_state() {
        // 1. Extension Host `submitManualInput` JSON (`{"manual_input": "<url>"}`)
        let json_manual = r#"{"manual_input":"http://127.0.0.1:54321/oauth-callback?code=4/0AeanS_remote_ok&state=csrf-ssh-99"}"#;
        assert_eq!(
            parse_manual_oauth_stdin_line(json_manual, "csrf-ssh-99").unwrap(),
            "4/0AeanS_remote_ok"
        );

        // 2. Alternate `callback_url` / `input` keys & scheme-less localhost address bar copies
        let json_cb = r#"{"callback_url":"http://localhost:54321/oauth-callback?code=4/0AeanS_cb_ok&state=csrf-ssh-99"}"#;
        assert_eq!(
            parse_manual_oauth_stdin_line(json_cb, "csrf-ssh-99").unwrap(),
            "4/0AeanS_cb_ok"
        );
        let json_schemeless =
            r#"{"input":"127.0.0.1:54321/oauth-callback?code=4/0AeanS_host_ok&state=csrf-ssh-99"}"#;
        assert_eq!(
            parse_manual_oauth_stdin_line(json_schemeless, "csrf-ssh-99").unwrap(),
            "4/0AeanS_host_ok"
        );

        // 3. Mismatched CSRF state inside manual_input MUST be rejected
        let bad_state = r#"{"manual_input":"http://127.0.0.1:54321/oauth-callback?code=4/0AeanS_evil&state=wrong-state"}"#;
        assert!(parse_manual_oauth_stdin_line(bad_state, "csrf-ssh-99").is_err());

        // 4. Unknown JSON keys or malformed JSON MUST NEVER fall through as raw OAuth code
        let unknown_key = r#"{"wrong_key":"http://127.0.0.1:54321/oauth-callback?code=4/0AeanS_x&state=csrf-ssh-99"}"#;
        assert!(parse_manual_oauth_stdin_line(unknown_key, "csrf-ssh-99").is_err());
        assert!(
            parse_manual_oauth_stdin_line("{not-valid-json-over-16-chars", "csrf-ssh-99").is_err()
        );

        // 5. Bare authorization code lacking CSRF `state` MUST be rejected when `expected_state` is active
        let bare_code = r#"{"manual_input":"4/0AeanS_bare_code_without_csrf_state"}"#;
        assert!(parse_manual_oauth_stdin_line(bare_code, "csrf-ssh-99").is_err());
    }

    #[test]
    fn credential_parser_supports_raw_refresh_tokens_and_go_keyring_json() {
        let raw = parse_pasted_credential("1//0g_direct_token").unwrap();
        assert_eq!(raw.refresh_token, "1//0g_direct_token");
        assert!(raw.track_hint.is_none());

        let json_payload = r#"{"token":{"access_token":"ya29.a","refresh_token":"1//0g_uni"},"unified":true,"id_token_email":"dev@gmail.com"}"#;
        let wrapped = format!("go-keyring-base64:{}", STANDARD.encode(json_payload));
        let parsed = parse_pasted_credential(&wrapped).unwrap();
        assert_eq!(parsed.refresh_token, "1//0g_uni");
        assert_eq!(parsed.track_hint, Some(GrantTrack::Unified));
        assert_eq!(parsed.email_hint.as_deref(), Some("dev@gmail.com"));

        // S2-12: Wrapped ya29. access tokens & empty base64 payloads must be rejected after unwrapping
        let b64_access = format!(
            "go-keyring-base64:{}",
            STANDARD.encode("ya29.wrapped_access")
        );
        assert!(parse_pasted_credential(&b64_access).is_err());

        let b64_empty = format!("go-keyring-base64:{}", STANDARD.encode("   \t\n  "));
        assert!(parse_pasted_credential(&b64_empty).is_err());

        let json_access = r#"{"token":{"refresh_token":"ya29.inside_json_refresh"}}"#;
        assert!(parse_pasted_credential(json_access).is_err());

        let wrapped_json_access = format!("go-keyring-base64:{}", STANDARD.encode(json_access));
        assert!(parse_pasted_credential(&wrapped_json_access).is_err());
    }

    #[test]
    fn secret_bearing_auth_structs_redact_secrets_in_debug() {
        let creds = TrackClientCredentials {
            track: GrantTrack::Unified,
            client_id: "884354919052-cid".to_string(),
            client_secret: "GOCSPX-TOP_SECRET_CLIENT_VALUE".to_string(),
            scopes: CONSUMER_OAUTH_SCOPES,
        };
        let creds_dbg = format!("{:?}", creds);
        assert!(!creds_dbg.contains("GOCSPX-TOP_SECRET_CLIENT_VALUE"));
        assert!(creds_dbg.contains("[REDACTED]"));

        let verified = VerifiedAuthorization {
            track: GrantTrack::Unified,
            grant: OAuthGrant {
                access_token: "ya29.SECRET_ACCESS_TOKEN_DBG".to_string(),
                refresh_token: "1//0gSECRET_REFRESH_TOKEN_DBG".to_string(),
                expires_in: 3600,
                expires_at: 1_900_000_000,
                token_type: "Bearer".to_string(),
                id_token: Some(
                    "eyJhbGciOiJub25lIn0.eyJlbWFpbCI6ImFAYi5jb20ifQ.sig_dbg".to_string(),
                ),
            },
            email: Some("user@example.com".to_string()),
            display_name: Some("User".to_string()),
            project_id: Some("proj-1".to_string()),
        };
        let verified_dbg = format!("{:?}", verified);
        assert!(!verified_dbg.contains("ya29.SECRET_ACCESS_TOKEN_DBG"));
        assert!(!verified_dbg.contains("1//0gSECRET_REFRESH_TOKEN_DBG"));
        assert!(!verified_dbg.contains("eyJhbGciOiJub25lIn0"));
        assert!(verified_dbg.contains("[REDACTED]"));

        let payload = GoogleTokenPayload {
            access_token: "ya29.PAYLOAD_ACCESS_SECRET".to_string(),
            expires_in: 3600,
            token_type: "Bearer".to_string(),
            refresh_token: Some("1//0gPAYLOAD_REFRESH_SECRET".to_string()),
            id_token: Some("eyJhbGciOiJub25lIn0.eyJzdWIiOiIxIn0.sig_p".to_string()),
        };
        let payload_dbg = format!("{:?}", payload);
        assert!(!payload_dbg.contains("ya29.PAYLOAD_ACCESS_SECRET"));
        assert!(!payload_dbg.contains("1//0gPAYLOAD_REFRESH_SECRET"));
        assert!(!payload_dbg.contains("eyJhbGciOiJub25lIn0"));
        assert!(payload_dbg.contains("[REDACTED]"));

        let paste = ParsedTokenPaste {
            refresh_token: "1//0gPASTE_REFRESH_SECRET".to_string(),
            track_hint: Some(GrantTrack::Unified),
            email_hint: Some("user@example.com".to_string()),
            project_hint: None,
            id_token_hint: Some("eyJhbGciOiJub25lIn0.eyJzdWIiOiIyIn0.sig_q".to_string()),
        };
        let paste_dbg = format!("{:?}", paste);
        assert!(!paste_dbg.contains("1//0gPASTE_REFRESH_SECRET"));
        assert!(!paste_dbg.contains("eyJhbGciOiJub25lIn0"));
        assert!(paste_dbg.contains("[REDACTED]"));
    }

    async fn spawn_mock_token_server(status: u16, body: &'static str) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 8192];
                    let _ = sock.read(&mut buf).await;
                    let reply = format!(
                        "HTTP/1.1 {} Error\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        status,
                        body.len(),
                        body
                    );
                    let _ = sock.write_all(reply.as_bytes()).await;
                    let _ = sock.shutdown().await;
                });
            }
        });
        format!("http://{}/token", addr)
    }

    #[tokio::test]
    async fn oauth_error_paths_redact_secrets_at_producer_boundary() {
        let leaky_body = r#"{"error":"invalid_grant","detail":"rejected ya29.LEAKED_ACCESS_111 and 1//0gLEAKED_REFRESH_222 client_secret=GOCSPX-LEAKED_CLIENT_333"}"#;
        let endpoint = spawn_mock_token_server(400, leaky_body).await;
        let http = build_http_client().unwrap();
        let creds = resolve_track_credentials(GrantTrack::Unified);

        // 1. exchange_refresh_token_once
        let err_once =
            exchange_refresh_token_once(&http, &endpoint, "1//0gRT", GrantTrack::Unified)
                .await
                .unwrap_err()
                .to_string();
        assert!(
            err_once.contains("invalid_grant"),
            "must preserve diagnostic error code"
        );
        assert!(err_once.contains("[REDACTED]"));
        assert!(!err_once.contains("ya29.LEAKED_ACCESS_111"));
        assert!(!err_once.contains("1//0gLEAKED_REFRESH_222"));
        assert!(!err_once.contains("GOCSPX-LEAKED_CLIENT_333"));

        // 2. exchange_authorization_code_at (used by authorize_interactive_pkce)
        let err_code = exchange_authorization_code_at(
            &http,
            &endpoint,
            &creds,
            "4/test_code",
            "http://127.0.0.1:9999/oauth-callback",
            "verifier_123",
        )
        .await
        .unwrap_err();
        assert!(err_code.contains("invalid_grant"));
        assert!(err_code.contains("[REDACTED]"));
        assert!(!err_code.contains("ya29.LEAKED_ACCESS_111"));
        assert!(!err_code.contains("1//0gLEAKED_REFRESH_222"));
        assert!(!err_code.contains("GOCSPX-LEAKED_CLIENT_333"));

        // 3. refresh_and_verify_token_with_endpoints
        let err_refresh = refresh_and_verify_token_with_endpoints(
            "1//0gRT",
            Some(GrantTrack::Unified),
            &endpoint,
            &endpoint,
            &[],
        )
        .await
        .unwrap_err();
        assert!(err_refresh.contains("invalid_grant"));
        assert!(err_refresh.contains("[REDACTED]"));
        assert!(!err_refresh.contains("ya29.LEAKED_ACCESS_111"));
        assert!(!err_refresh.contains("1//0gLEAKED_REFRESH_222"));
        assert!(!err_refresh.contains("GOCSPX-LEAKED_CLIENT_333"));

        // 4. ensure_fresh_grants_with_endpoints
        let mut grants = std::collections::BTreeMap::new();
        grants.insert(
            GrantTrack::Unified,
            OAuthGrant {
                access_token: String::new(),
                refresh_token: "1//0gRT".to_string(),
                expires_in: 3600,
                expires_at: 0,
                token_type: "Bearer".to_string(),
                id_token: None,
            },
        );
        let mut profile = AccountProfile {
            id: "acc-redact".to_string(),
            email: "redact@example.com".to_string(),
            display_name: None,
            project_id: None,
            tier_checked_at: None,
            tier_id_checked: false,
            preferred_track: GrantTrack::Unified,
            grants,
            telemetry: None,
            quota: None,
            disabled: false,
            banned: false,
            validation_blocked: false,
            validation_url: None,
            appeal_url: None,
            created_at: 1,
            last_used: 1,
        };
        let err_ensure = ensure_fresh_grants_with_endpoints(&mut profile, false, &endpoint, &[])
            .await
            .unwrap_err();
        assert!(err_ensure.contains("invalid_grant"));
        assert!(err_ensure.contains("[REDACTED]"));
        assert!(!err_ensure.contains("ya29.LEAKED_ACCESS_111"));
        assert!(!err_ensure.contains("1//0gLEAKED_REFRESH_222"));
        assert!(!err_ensure.contains("GOCSPX-LEAKED_CLIENT_333"));
    }

    #[tokio::test]
    async fn oauth_callback_handles_idle_preconnect_socket_without_blocking() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let wait_handle = tokio::spawn(async move {
            wait_for_authorization_code(
                listener,
                "csrf_preconnect_ok",
                false,
                Duration::from_secs(5),
            )
            .await
        });

        // 1. Open a browser-style speculative preconnect TCP socket that sends zero bytes and stays open
        let _idle_preconnect = tokio::net::TcpStream::connect(addr).await.unwrap();

        // 2. Send a non-callback probe (/favicon.ico) and verify 404 without terminating wait
        let mut favicon_sock = tokio::net::TcpStream::connect(addr).await.unwrap();
        favicon_sock
            .write_all(b"GET /favicon.ico HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n")
            .await
            .unwrap();
        let mut favicon_resp = String::new();
        favicon_sock
            .read_to_string(&mut favicon_resp)
            .await
            .unwrap();
        assert!(favicon_resp.starts_with("HTTP/1.1 404"));

        // 3. Send real OAuth callback on a third concurrent connection -> must complete immediately (< 1.5s)
        let started = std::time::Instant::now();
        let mut cb_sock = tokio::net::TcpStream::connect(addr).await.unwrap();
        cb_sock
            .write_all(
                b"GET /oauth-callback?code=4/valid_after_preconnect&state=csrf_preconnect_ok HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n",
            )
            .await
            .unwrap();
        let mut cb_resp = String::new();
        cb_sock.read_to_string(&mut cb_resp).await.unwrap();
        assert!(cb_resp.starts_with("HTTP/1.1 200"));

        let code = wait_handle.await.unwrap().unwrap();
        assert_eq!(code, "4/valid_after_preconnect");
        assert!(
            started.elapsed() < Duration::from_millis(1500),
            "Speculative preconnect socket must not block real callback (elapsed: {:?})",
            started.elapsed()
        );
    }

    #[tokio::test]
    async fn oauth_callback_rejects_forged_csrf_state_even_with_idle_preconnect() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let wait_handle = tokio::spawn(async move {
            wait_for_authorization_code(
                listener,
                "expected_csrf_state",
                false,
                Duration::from_secs(5),
            )
            .await
        });

        let _idle_preconnect = tokio::net::TcpStream::connect(addr).await.unwrap();

        let mut forged_sock = tokio::net::TcpStream::connect(addr).await.unwrap();
        forged_sock
            .write_all(
                b"GET /oauth-callback?code=4/evil&state=forged_state HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n",
            )
            .await
            .unwrap();
        let mut resp = String::new();
        forged_sock.read_to_string(&mut resp).await.unwrap();
        assert!(resp.starts_with("HTTP/1.1 400"));

        let err = wait_handle.await.unwrap().unwrap_err();
        assert!(matches!(err, AuthError::CallbackValidation(_)));
    }
}
