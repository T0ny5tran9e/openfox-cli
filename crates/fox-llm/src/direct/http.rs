//! Chat-completions round trip and wire types for the direct
//! provider (see `super`): one POST, status-to-typed-error mapping,
//! and the request/response shapes verified against the OpenAI API
//! docs (Context7 `/websites/developers_openai_api`).

use std::sync::atomic::Ordering;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{OpenAiCompatibleProvider, STRUCTURED_OUTPUT_UNSUPPORTED};
use crate::provider::ProviderError;

const STATE_UNSUPPORTED: u8 = 1;

impl OpenAiCompatibleProvider {
    /// One chat-completions round trip. Status mapping: 401/403 →
    /// `Authentication` (no message text by design), 404 →
    /// `UnsupportedModel`, 429/5xx/other → `Unavailable`, 400 naming
    /// the structured-output fields → capability error (cached
    /// unsupported). Response bodies are never echoed into reasons;
    /// the key only ever leaves as the Bearer header.
    pub(crate) async fn send_chat(
        &self,
        request: ChatRequest,
    ) -> Result<ChatCompletion, ProviderError> {
        let model = request.model.clone();
        let sent = self
            .http
            .post(self.endpoint("chat/completions"))
            .bearer_auth(self.config.api_key.expose())
            .json(&request)
            .send()
            .await;
        let response = match sent {
            Ok(response) => response,
            Err(error) if error.is_timeout() => {
                return Err(ProviderError::Timeout {
                    timeout: self.config.timeout,
                });
            }
            Err(error) => {
                return Err(ProviderError::Unavailable {
                    reason: self.redact(&format!("transport error: {error}")),
                });
            }
        };
        let status = response.status();
        if status.is_success() {
            let body = response.text().await.map_err(|error| {
                if error.is_timeout() {
                    ProviderError::Timeout {
                        timeout: self.config.timeout,
                    }
                } else {
                    ProviderError::Unavailable {
                        reason: self.redact(&format!("failed to read response body: {error}")),
                    }
                }
            })?;
            return serde_json::from_str(&body).map_err(|_| ProviderError::InvalidResponse {
                reason: "malformed chat completion response".to_owned(),
            });
        }
        match status.as_u16() {
            401 | 403 => Err(ProviderError::Authentication),
            404 => Err(ProviderError::UnsupportedModel {
                model: model.to_owned(),
            }),
            429 => {
                let retry_after = response
                    .headers()
                    .get(reqwest::header::RETRY_AFTER)
                    .and_then(|value| value.to_str().ok())
                    .and_then(|value| value.trim().parse::<u64>().ok());
                let reason = match retry_after {
                    Some(secs) => format!("provider rate limited (HTTP 429, retry after {secs}s)"),
                    None => "provider rate limited (HTTP 429)".to_owned(),
                };
                Err(ProviderError::Unavailable { reason })
            }
            400 => {
                let body = response.text().await.unwrap_or_default();
                let lowered = body.to_ascii_lowercase();
                if lowered.contains("response_format")
                    || lowered.contains("json_schema")
                    || lowered.contains("structured")
                {
                    self.structured_state
                        .store(STATE_UNSUPPORTED, Ordering::SeqCst);
                    Err(Self::capability_error())
                } else {
                    Err(ProviderError::InvalidResponse {
                        reason: "provider rejected the request (HTTP 400)".to_owned(),
                    })
                }
            }
            code if status.is_server_error() => Err(ProviderError::Unavailable {
                reason: format!("provider server error (HTTP {code})"),
            }),
            code => Err(ProviderError::Unavailable {
                reason: format!("provider returned HTTP {code}"),
            }),
        }
    }

    pub(crate) fn capability_error() -> ProviderError {
        ProviderError::InvalidResponse {
            reason: STRUCTURED_OUTPUT_UNSUPPORTED.to_owned(),
        }
    }
}

/// A strict-structured-output chat request (the only kind this crate sends).
pub(crate) fn strict_request(
    model: &str,
    messages: Vec<ChatMessage>,
    schema_name: &str,
    schema: Value,
) -> ChatRequest {
    ChatRequest {
        model: model.to_owned(),
        messages,
        response_format: ResponseFormat {
            kind: "json_schema",
            json_schema: JsonSchemaFormat {
                name: schema_name.to_owned(),
                strict: true,
                schema,
            },
        },
    }
}

#[derive(Serialize)]
pub(crate) struct ChatRequest {
    pub(crate) model: String,
    pub(crate) messages: Vec<ChatMessage>,
    pub(crate) response_format: ResponseFormat,
}

#[derive(Serialize, Clone)]
pub(crate) struct ChatMessage {
    pub(crate) role: &'static str,
    pub(crate) content: String,
}

#[derive(Serialize)]
pub(crate) struct ResponseFormat {
    #[serde(rename = "type")]
    pub(crate) kind: &'static str,
    pub(crate) json_schema: JsonSchemaFormat,
}

#[derive(Serialize)]
pub(crate) struct JsonSchemaFormat {
    pub(crate) name: String,
    pub(crate) strict: bool,
    pub(crate) schema: Value,
}

#[derive(Deserialize)]
pub(crate) struct ChatCompletion {
    pub(crate) model: Option<String>,
    pub(crate) choices: Vec<Choice>,
    pub(crate) usage: Option<Usage>,
}

#[derive(Deserialize)]
pub(crate) struct Choice {
    pub(crate) message: ChoiceMessage,
}

#[derive(Deserialize)]
pub(crate) struct ChoiceMessage {
    pub(crate) content: Option<String>,
}

#[derive(Deserialize)]
pub(crate) struct Usage {
    pub(crate) prompt_tokens: Option<u64>,
    pub(crate) completion_tokens: Option<u64>,
    pub(crate) total_tokens: Option<u64>,
}
