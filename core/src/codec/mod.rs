//! Declarative `prost`-based Protobuf codec for Antigravity SQLite state synchronization.

use crate::spec::{is_personal_consumer_email, PROTO_SENTINEL_OAUTH_KEY};
use base64::{
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
    Engine as _,
};
use prost::bytes::BufMut;
use prost::Message;
use serde_json::{json, Value};
use std::fmt;

const SENTINEL_AUTH_CONTEXT_KEY: &str = "authStateWithContextSentinelKey";
const SENTINEL_USER_STATUS_KEY: &str = "userStatusSentinelKey";
const SENTINEL_ENTERPRISE_PROJECT_KEY: &str = "enterpriseGcpProjectId";

#[derive(Clone, PartialEq, Message)]
pub struct ProtoTimestamp {
    #[prost(int64, tag = "1")]
    pub seconds: i64,
    #[prost(int32, tag = "2")]
    pub nanos: i32,
}

#[derive(Clone, PartialEq, Message)]
pub struct ProtoOAuthToken {
    #[prost(string, tag = "1")]
    pub access_token: String,
    #[prost(string, tag = "2")]
    pub token_type: String,
    #[prost(string, tag = "3")]
    pub refresh_token: String,
    #[prost(message, optional, tag = "4")]
    pub expiry: Option<ProtoTimestamp>,
    #[prost(bool, tag = "5")]
    pub is_gcp_tos: bool,
    #[prost(string, optional, tag = "6")]
    pub id_token: Option<String>,
}

#[derive(Clone, PartialEq, Message)]
pub struct ProtoMinimalUserStatus {
    #[prost(string, tag = "7")]
    pub email: String,
}

#[derive(Clone, PartialEq, Message)]
pub struct ProtoStringBox {
    #[prost(string, tag = "1")]
    pub value: String,
}

#[derive(Clone, PartialEq, Message)]
pub struct ProtoNestedPayload {
    #[prost(bytes = "vec", tag = "1")]
    pub raw_or_b64: Vec<u8>,
}

#[derive(Clone, PartialEq, Message)]
pub struct ProtoStateMapEntry {
    #[prost(string, tag = "1")]
    pub key: String,
    #[prost(message, optional, tag = "2")]
    pub payload: Option<ProtoNestedPayload>,
}

#[derive(Clone, PartialEq, Message)]
pub struct ProtoUnifiedStateEnvelope {
    #[prost(message, repeated, tag = "1")]
    pub entries: Vec<ProtoStateMapEntry>,
    #[prost(message, optional, tag = "6")]
    pub legacy_direct_token: Option<ProtoOAuthToken>,
}

#[derive(Clone, PartialEq, Eq)]
pub struct DecodedStateToken {
    pub access_token: Option<String>,
    pub refresh_token: String,
    pub expiry_unix: i64,
    pub is_gcp_tos: bool,
    pub id_token: Option<String>,
    pub email: Option<String>,
}

impl fmt::Debug for DecodedStateToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DecodedStateToken")
            .field(
                "access_token",
                &self.access_token.as_ref().map(|_| "[REDACTED]"),
            )
            .field("refresh_token", &"[REDACTED]")
            .field("expiry_unix", &self.expiry_unix)
            .field("is_gcp_tos", &self.is_gcp_tos)
            .field("id_token", &self.id_token.as_ref().map(|_| "[REDACTED]"))
            .field("email", &self.email)
            .finish()
    }
}

/// Encode or update the base64 `antigravityUnifiedStateSync.oauthToken` envelope using `prost`,
/// updating both `authStateWithContextSentinelKey` (frontend JSON state) and
/// `oauthTokenInfoSentinelKey` (Protobuf token state) while preserving unrelated entries.
#[expect(
    clippy::too_many_arguments,
    reason = "Explicit OAuth token and state envelope fields keep codec calls clear without a single-use wrapper struct"
)]
pub fn encode_unified_oauth_state_b64(
    existing_b64: Option<&str>,
    access_token: &str,
    refresh_token: &str,
    expiry_unix: i64,
    is_gcp_tos: bool,
    id_token: Option<&str>,
    email: Option<&str>,
    project_id: Option<&str>,
) -> Result<String, String> {
    let effective_gcp_tos = if email.is_some_and(is_personal_consumer_email) {
        false
    } else {
        is_gcp_tos
    };

    let expiry_secs = if expiry_unix > 10_000_000_000 {
        expiry_unix / 1000
    } else {
        expiry_unix
    };
    let expiry_ms = expiry_secs.saturating_mul(1000);

    let token_msg = ProtoOAuthToken {
        access_token: access_token.to_string(),
        token_type: "Bearer".to_string(),
        refresh_token: refresh_token.to_string(),
        expiry: Some(ProtoTimestamp {
            seconds: expiry_secs,
            nanos: 0,
        }),
        is_gcp_tos: effective_gcp_tos,
        id_token: id_token
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string),
    };

    let encoded_token_b64 = STANDARD.encode(token_msg.encode_to_vec());
    let auth_context_json = serde_json::to_vec(&json!({
        "state": "signedIn",
        "context": {
            "project": project_id.unwrap_or("aicode-consumers"),
            "showProjectError": false,
            "errorMessage": "",
            "ineligibleMessage": ""
        },
        "token": {
            "accessToken": access_token,
            "refreshToken": refresh_token,
            "expiry": expiry_ms
        }
    }))
    .map_err(|e| format!("Failed encoding authStateWithContext JSON: {}", e))?;

    let mut envelope = existing_b64
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|b64| STANDARD.decode(b64).ok())
        .and_then(|bytes| ProtoUnifiedStateEnvelope::decode(bytes.as_slice()).ok())
        .unwrap_or_default();

    envelope
        .entries
        .retain(|e| e.key != PROTO_SENTINEL_OAUTH_KEY && e.key != SENTINEL_AUTH_CONTEXT_KEY);
    envelope.legacy_direct_token = None;

    envelope.entries.push(ProtoStateMapEntry {
        key: SENTINEL_AUTH_CONTEXT_KEY.to_string(),
        payload: Some(ProtoNestedPayload {
            raw_or_b64: auth_context_json,
        }),
    });
    envelope.entries.push(ProtoStateMapEntry {
        key: PROTO_SENTINEL_OAUTH_KEY.to_string(),
        payload: Some(ProtoNestedPayload {
            raw_or_b64: encoded_token_b64.into_bytes(),
        }),
    });

    Ok(STANDARD.encode(envelope.encode_to_vec()))
}

pub fn encode_user_status_state_b64(email: &str) -> String {
    let inner_b64 = STANDARD.encode(
        ProtoMinimalUserStatus {
            email: email.to_string(),
        }
        .encode_to_vec(),
    );
    let env = ProtoUnifiedStateEnvelope {
        entries: vec![ProtoStateMapEntry {
            key: SENTINEL_USER_STATUS_KEY.to_string(),
            payload: Some(ProtoNestedPayload {
                raw_or_b64: inner_b64.into_bytes(),
            }),
        }],
        legacy_direct_token: None,
    };
    STANDARD.encode(env.encode_to_vec())
}

pub fn encode_enterprise_project_state_b64(project_id: &str) -> String {
    let inner_b64 = STANDARD.encode(
        ProtoStringBox {
            value: project_id.to_string(),
        }
        .encode_to_vec(),
    );
    let env = ProtoUnifiedStateEnvelope {
        entries: vec![ProtoStateMapEntry {
            key: SENTINEL_ENTERPRISE_PROJECT_KEY.to_string(),
            payload: Some(ProtoNestedPayload {
                raw_or_b64: inner_b64.into_bytes(),
            }),
        }],
        legacy_direct_token: None,
    };
    STANDARD.encode(env.encode_to_vec())
}

/// Decode an `antigravityUnifiedStateSync.oauthToken` base64 blob via `prost`.
pub fn decode_unified_oauth_state_b64(raw_b64: &str) -> Result<DecodedStateToken, String> {
    let raw_bytes = STANDARD
        .decode(raw_b64.trim())
        .map_err(|e| format!("Invalid base64 in unified state: {}", e))?;
    let envelope = ProtoUnifiedStateEnvelope::decode(raw_bytes.as_slice())
        .map_err(|e| format!("Failed decoding unified state protobuf: {}", e))?;

    if let Some(sentinel) = envelope
        .entries
        .iter()
        .find(|e| e.key == PROTO_SENTINEL_OAUTH_KEY)
        .and_then(|e| e.payload.as_ref())
    {
        let inner_str = String::from_utf8_lossy(&sentinel.raw_or_b64);
        let inner_bytes = STANDARD
            .decode(inner_str.trim())
            .unwrap_or_else(|_| sentinel.raw_or_b64.clone());
        let token_msg = ProtoOAuthToken::decode(inner_bytes.as_slice())
            .map_err(|e| format!("Failed decoding inner OAuthToken protobuf: {}", e))?;
        if !token_msg.refresh_token.trim().is_empty() {
            let id_tok = token_msg.id_token.filter(|s| !s.trim().is_empty());
            let email = id_tok.as_deref().and_then(extract_email_from_jwt);
            return Ok(DecodedStateToken {
                access_token: (!token_msg.access_token.trim().is_empty())
                    .then_some(token_msg.access_token),
                refresh_token: token_msg.refresh_token,
                expiry_unix: token_msg.expiry.map(|t| t.seconds).unwrap_or(0),
                is_gcp_tos: token_msg.is_gcp_tos,
                id_token: id_tok,
                email,
            });
        }
    }

    if let Some(ctx_entry) = envelope
        .entries
        .iter()
        .find(|e| e.key == SENTINEL_AUTH_CONTEXT_KEY)
        .and_then(|e| e.payload.as_ref())
    {
        if let Ok(doc) = serde_json::from_slice::<Value>(&ctx_entry.raw_or_b64) {
            if let Some(tok) = doc.get("token") {
                if let Some(rt) = tok
                    .get("refreshToken")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    let at = tok
                        .get("accessToken")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string);
                    let exp = tok
                        .get("expiry")
                        .and_then(Value::as_i64)
                        .map(|ms| if ms > 10_000_000_000 { ms / 1000 } else { ms })
                        .unwrap_or(0);
                    return Ok(DecodedStateToken {
                        access_token: at,
                        refresh_token: rt.to_string(),
                        expiry_unix: exp,
                        is_gcp_tos: false,
                        id_token: None,
                        email: None,
                    });
                }
            }
        }
    }

    if let Some(legacy) = envelope.legacy_direct_token {
        if !legacy.refresh_token.trim().is_empty() {
            let id_tok = legacy.id_token.filter(|s| !s.trim().is_empty());
            let email = id_tok.as_deref().and_then(extract_email_from_jwt);
            return Ok(DecodedStateToken {
                access_token: (!legacy.access_token.trim().is_empty())
                    .then_some(legacy.access_token),
                refresh_token: legacy.refresh_token,
                expiry_unix: legacy.expiry.map(|t| t.seconds).unwrap_or(0),
                is_gcp_tos: legacy.is_gcp_tos,
                id_token: id_tok,
                email,
            });
        }
    }

    Err("No OAuth sentinel entry found in unified state".to_string())
}

/// Extract the `"email"` claim from an unverified local JWT `id_token` payload.
pub fn extract_email_from_jwt(jwt: &str) -> Option<String> {
    let payload_part = jwt.trim().split('.').nth(1)?;
    let decoded = URL_SAFE_NO_PAD
        .decode(payload_part)
        .or_else(|_| {
            let mut padded = payload_part.replace('-', "+").replace('_', "/");
            let rem = padded.len() % 4;
            if rem != 0 {
                padded.push_str(&"=".repeat(4 - rem));
            }
            STANDARD.decode(padded)
        })
        .ok()?;
    let claims: Value = serde_json::from_slice(&decoded).ok()?;
    claims
        .get("email")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| s.contains('@'))
        .map(str::to_string)
}

pub fn encode_varint_tag(tag: u32, value: u64) -> Vec<u8> {
    let mut buf = Vec::with_capacity(12);
    prost::encoding::encode_key(tag, prost::encoding::WireType::Varint, &mut buf);
    prost::encoding::encode_varint(value, &mut buf);
    buf
}

pub fn encode_bytes_tag(tag: u32, payload: &[u8]) -> Vec<u8> {
    let mut buf = Vec::with_capacity(payload.len().saturating_add(8));
    prost::encoding::encode_key(tag, prost::encoding::WireType::LengthDelimited, &mut buf);
    prost::encoding::encode_varint(payload.len() as u64, &mut buf);
    buf.put_slice(payload);
    buf
}

pub fn encode_string_tag(tag: u32, value: &str) -> Vec<u8> {
    encode_bytes_tag(tag, value.as_bytes())
}

pub fn collect_tag_bytes(mut slice: &[u8], wanted_tag: u32) -> Vec<Vec<u8>> {
    use prost::bytes::Buf as _;
    let mut found = Vec::new();
    while slice.has_remaining() {
        let Ok((tag, wire_type)) = prost::encoding::decode_key(&mut slice) else {
            break;
        };
        if tag == wanted_tag && wire_type == prost::encoding::WireType::LengthDelimited {
            let Ok(len_u64) = prost::encoding::decode_varint(&mut slice) else {
                break;
            };
            let Ok(len) = usize::try_from(len_u64) else {
                break;
            };
            if slice.remaining() < len {
                break;
            }
            found.push(slice[..len].to_vec());
            slice.advance(len);
        } else if prost::encoding::skip_field(
            wire_type,
            tag,
            &mut slice,
            prost::encoding::DecodeContext::default(),
        )
        .is_err()
        {
            break;
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prost_state_codec_roundtrips_oauth_and_auth_context_preserving_siblings() {
        let seed_env = ProtoUnifiedStateEnvelope {
            entries: vec![ProtoStateMapEntry {
                key: "unrelatedFeatureFlag".into(),
                payload: Some(ProtoNestedPayload {
                    raw_or_b64: b"keep-me".to_vec(),
                }),
            }],
            legacy_direct_token: None,
        };
        let seed_b64 = STANDARD.encode(seed_env.encode_to_vec());

        let updated = encode_unified_oauth_state_b64(
            Some(&seed_b64),
            "ya29.test_access",
            "1//0g_test_refresh",
            1_850_000_000,
            true,
            None,
            Some("alice@gmail.com"),
            Some("proj-123"),
        )
        .unwrap();

        let decoded = decode_unified_oauth_state_b64(&updated).unwrap();
        assert_eq!(decoded.access_token.as_deref(), Some("ya29.test_access"));
        assert_eq!(decoded.refresh_token, "1//0g_test_refresh");
        assert_eq!(decoded.expiry_unix, 1_850_000_000);
        assert!(!decoded.is_gcp_tos);

        let raw_env =
            ProtoUnifiedStateEnvelope::decode(STANDARD.decode(&updated).unwrap().as_slice())
                .unwrap();
        assert!(raw_env
            .entries
            .iter()
            .any(|e| e.key == "unrelatedFeatureFlag"));
        assert!(raw_env
            .entries
            .iter()
            .any(|e| e.key == SENTINEL_AUTH_CONTEXT_KEY));
    }

    #[test]
    fn decoded_state_token_debug_redacts_all_secret_fields() {
        let token = DecodedStateToken {
            access_token: Some("ya29.CODEC_SECRET_ACCESS".to_string()),
            refresh_token: "1//0gCODEC_SECRET_REFRESH".to_string(),
            expiry_unix: 1_850_000_000,
            is_gcp_tos: false,
            id_token: Some("eyJhbGciOiJub25lIn0.eyJlbWFpbCI6ImFAYi5jb20ifQ.sig".to_string()),
            email: Some("alice@gmail.com".to_string()),
        };
        let dbg = format!("{:?}", token);
        assert!(!dbg.contains("ya29.CODEC_SECRET_ACCESS"));
        assert!(!dbg.contains("1//0gCODEC_SECRET_REFRESH"));
        assert!(!dbg.contains("eyJhbGciOiJub25lIn0"));
        assert!(dbg.contains("[REDACTED]"));
        assert!(dbg.contains("alice@gmail.com"));
    }
}
