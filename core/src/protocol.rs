use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize, Deserialize)]
pub struct ResponseEnvelope<T: Serialize> {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<T>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<ErrorPayload>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ErrorPayload {
    pub code: String,
    pub message: String,
}

impl<T: Serialize> ResponseEnvelope<T> {
    pub fn ok(data: T) -> Self {
        Self {
            ok: true,
            data: Some(data),
            error: None,
        }
    }

    pub fn err(code: impl Into<String>, message: impl Into<String>) -> ResponseEnvelope<()> {
        let raw_message = message.into();
        ResponseEnvelope {
            ok: false,
            data: None,
            error: Some(ErrorPayload {
                code: code.into(),
                message: crate::utils::redact::redact_secrets(&raw_message),
            }),
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct PingResponse {
    pub version: String,
    pub os: String,
    pub arch: String,
    pub vault_dir: String,
    pub account_count: usize,
}
