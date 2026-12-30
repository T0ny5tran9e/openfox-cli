//! Direct OpenAI-compatible HTTP provider (spec §9.1A, decision D3):
//! `POST {base_url}/chat/completions` with Bearer auth and strict
//! `response_format` JSON Schema carrying the Review IR schema.
//!
//! Capability honesty: [`OpenAiCompatibleProvider::probe_capabilities`]
//! performs a minimal live chat request with a strict schema and
//! reports `structured_output` only on affirmative evidence (HTTP 200
//! whose content parses as a JSON object); an endpoint rejecting
//! `json_schema` (HTTP 400 naming `response_format`/`json_schema`)
//! reports unsupported and is cached. [`ReviewProvider::generate_review`]
//! never downgrades to prose parsing: when the cache says strict is
//! unsupported, or the endpoint rejects the strict request, it fails
//! with the typed capability error [`ProviderError::InvalidResponse`]
//! carrying [`STRUCTURED_OUTPUT_UNSUPPORTED`]. The caller-side IR
//! validator decides whether returned content is a valid review;
//! this adapter returns raw content text.
//!
//! Bounds are NOT enforced here: production callers go through
//! `generate_review_bounded`, which owns timeout/output-cap/sanitize.
//! The API key crosses into the request only as the `Authorization`
//! header; it is never formatted into URLs, bodies, errors, or
//! `Debug` output. TLS verification stays on (reqwest defaults).

mod http;

use std::fmt;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU8, AtomicU32, Ordering};
use std::time::Duration;

use http::{ChatMessage, strict_request};

use crate::config::DEFAULT_TIMEOUT_SECS;
use crate::direct_schema::{
    PROBE_SCHEMA_NAME, REVIEW_SCHEMA_NAME, probe_strict_schema, review_strict_schema,
};
use crate::pricing::CostCap;
use crate::provider::{
    ProviderCapabilities, ProviderError, ProviderResponse, ReviewProvider, ReviewRequest,
    TokenUsage,
};
use crate::secret::{SecretString, sanitize};

/// Default OpenAI-compatible API base URL (spec §9.1A example shape).
pub const DEFAULT_BASE_URL: &str = "https://api.openai.com/v1";
/// Provider ID reported in responses (wrapper stamps it when empty).
pub const PROVIDER_ID: &str = "openai-compatible";
/// Reason carried by the capability error when the endpoint cannot do
/// strict structured output. No silent prose-parsing downgrade exists.
pub const STRUCTURED_OUTPUT_UNSUPPORTED: &str = "structured output unsupported by endpoint";

const STATE_UNKNOWN: u8 = 0;
const STATE_UNSUPPORTED: u8 = 1;
const STATE_SUPPORTED: u8 = 2;

/// Configuration for [`OpenAiCompatibleProvider`]. `api_key` is the
/// runtime secret (resolved from the config-named env var upstream);
/// config files store only the env var name (§9.1A, §15.3).
#[derive(Debug, Clone)]
pub struct OpenAiCompatibleConfig {
    /// API base URL, e.g. `https://api.openai.com/v1` (trailing `/` trimmed).
    pub base_url: String,
    /// Explicit model ID (D5), used for capability probes and as the
    /// fallback when a request carries no model.
    pub model_id: String,
    /// Bearer credential; redacted by `SecretString` Debug/Display.
    pub api_key: SecretString,
    /// Per-request HTTP timeout handed to reqwest. The bounded
    /// wrapper's timeout is authoritative in production.
    pub timeout: Duration,
    /// Optional hard pre-call cost/call/token ceiling (fail closed, exit 3).
    pub cost_cap: Option<CostCap>,
}

impl OpenAiCompatibleConfig {
    /// Config with the default base URL and safe-default timeout.
    pub fn new(api_key: SecretString, model_id: impl Into<String>) -> Self {
        Self {
            base_url: DEFAULT_BASE_URL.to_owned(),
            model_id: model_id.into(),
            api_key,
            timeout: Duration::from_secs(DEFAULT_TIMEOUT_SECS),
            cost_cap: None,
        }
    }

    /// Override the API base URL.
    #[must_use]
    pub fn with_base_url(mut self, base_url: impl Into<String>) -> Self {
        self.base_url = base_url.into();
        self
    }

    /// Override the per-request HTTP timeout.
    #[must_use]
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Set a hard pre-call cost/call/token ceiling (fail closed, exit 3).
    #[must_use]
    pub fn with_cost_cap(mut self, cap: CostCap) -> Self {
        self.cost_cap = Some(cap);
        self
    }
}

/// OpenAI-compatible chat-completions provider. Inject `base_url` +
/// `SecretString` via [`OpenAiCompatibleConfig`] in tests to point at
/// a loopback stub.
pub struct OpenAiCompatibleProvider {
    pub(crate) config: OpenAiCompatibleConfig,
    pub(crate) http: reqwest::Client,
    pub(crate) structured_state: AtomicU8,
    pub(crate) call_count: AtomicU32,
    pub(crate) spent_usd_micros: Mutex<u64>,
}

impl fmt::Debug for OpenAiCompatibleProvider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OpenAiCompatibleProvider")
            .field("base_url", &self.config.base_url)
            .field("model_id", &self.config.model_id)
            .field("timeout", &self.config.timeout)
            .field(
                "structured_output_state",
                &self.structured_state.load(Ordering::SeqCst),
            )
            .finish_non_exhaustive()
    }
}

impl OpenAiCompatibleProvider {
    /// Build the HTTP client (rustls, TLS verification on) after
    /// validating config. The key is only checked for emptiness; its
    /// value is never included in errors.
    pub fn new(mut config: OpenAiCompatibleConfig) -> Result<Self, ProviderError> {
        config.base_url = config.base_url.trim().trim_end_matches('/').to_owned();
        if !(config.base_url.starts_with("https://") || config.base_url.starts_with("http://")) {
            return Err(ProviderError::InvalidResponse {
                reason: "invalid base URL: must start with http:// or https://".to_owned(),
            });
        }
        if config.api_key.expose().is_empty() {
            return Err(ProviderError::InvalidResponse {
                reason: "missing API key: api key must not be empty".to_owned(),
            });
        }
        if config.model_id.trim().is_empty() {
            return Err(ProviderError::InvalidResponse {
                reason: "missing model id: model must be configured explicitly".to_owned(),
            });
        }
        if config.timeout.is_zero() {
            return Err(ProviderError::InvalidResponse {
                reason: "invalid timeout: must be greater than zero".to_owned(),
            });
        }
        let http = reqwest::Client::builder()
            .user_agent("openfox")
            .timeout(config.timeout)
            .build()
            .map_err(|error| ProviderError::Unavailable {
                reason: format!("failed to build HTTP client: {error}"),
            })?;
        Ok(Self {
            config,
            http,
            structured_state: AtomicU8::new(STATE_UNKNOWN),
            call_count: AtomicU32::new(0),
            spent_usd_micros: Mutex::new(0),
        })
    }

    /// The effective configuration (key stays redacted in Debug).
    pub fn config(&self) -> &OpenAiCompatibleConfig {
        &self.config
    }

    pub(crate) fn redact(&self, text: &str) -> String {
        sanitize(text, &[self.config.api_key.expose()])
    }

    pub(crate) fn endpoint(&self, path: &str) -> String {
        format!("{}/{path}", self.config.base_url.trim_end_matches('/'))
    }

    fn capabilities_with(structured_output: bool) -> ProviderCapabilities {
        ProviderCapabilities {
            structured_output,
            streaming: false,
            max_context_tokens: None,
            max_output_tokens: None,
        }
    }

    /// Minimal live check of strict structured-output support: one
    /// tiny chat request against the configured model/base URL with
    /// the strict probe schema. `true` only on HTTP 200 with a
    /// JSON-object reply; HTTP 400 rejecting `json_schema` yields
    /// `false` (cached); auth/transport failures are typed errors.
    pub async fn probe_capabilities(&self) -> Result<ProviderCapabilities, ProviderError> {
        let messages = vec![ChatMessage {
            role: "user",
            content: "Respond with the JSON object requested by the schema.".to_owned(),
        }];
        let outcome = self
            .send_chat(strict_request(
                &self.config.model_id,
                messages,
                PROBE_SCHEMA_NAME,
                probe_strict_schema(),
            ))
            .await;
        match outcome {
            Ok(completion) => {
                let supported = completion
                    .choices
                    .first()
                    .and_then(|choice| choice.message.content.as_deref())
                    .is_some_and(|content| {
                        serde_json::from_str::<serde_json::Value>(content)
                            .is_ok_and(|value| value.is_object())
                    });
                if supported {
                    self.structured_state
                        .store(STATE_SUPPORTED, Ordering::SeqCst);
                }
                Ok(Self::capabilities_with(supported))
            }
            Err(ProviderError::InvalidResponse { reason })
                if reason == STRUCTURED_OUTPUT_UNSUPPORTED =>
            {
                Ok(Self::capabilities_with(false))
            }
            Err(error) => Err(error),
        }
    }
}

#[async_trait::async_trait]
impl ReviewProvider for OpenAiCompatibleProvider {
    fn id(&self) -> &'static str {
        PROVIDER_ID
    }

    async fn capabilities(&self) -> Result<ProviderCapabilities, ProviderError> {
        match self.structured_state.load(Ordering::SeqCst) {
            STATE_SUPPORTED => Ok(Self::capabilities_with(true)),
            STATE_UNSUPPORTED => Ok(Self::capabilities_with(false)),
            _ => self.probe_capabilities().await,
        }
    }

    async fn generate_review(
        &self,
        request: ReviewRequest,
    ) -> Result<ProviderResponse, ProviderError> {
        if self.structured_state.load(Ordering::SeqCst) == STATE_UNSUPPORTED {
            return Err(Self::capability_error());
        }
        let model = if request.model_id.trim().is_empty() {
            self.config.model_id.clone()
        } else {
            request.model_id.clone()
        };
        // HARD PRE-CALL cost/call/ceiling stop (fail closed, exit 3). No HTTP
        // request is made when this rejects.
        if let Some(cap) = &self.config.cost_cap {
            let calls_so_far = self.call_count.load(Ordering::SeqCst);
            let spent_usd = (*self
                .spent_usd_micros
                .lock()
                .unwrap_or_else(|e| e.into_inner()) as f64)
                / 1_000_000.0;
            cap.check_pre_call(&model, calls_so_far, spent_usd, request.prompt.len())?;
        }
        let messages = vec![
            ChatMessage {
                role: "system",
                content: "You are a code review generator. Respond only with a JSON object matching the supplied schema.".to_owned(),
            },
            ChatMessage {
                role: "user",
                content: request.prompt.clone(),
            },
        ];
        let completion = self
            .send_chat(strict_request(
                &model,
                messages,
                REVIEW_SCHEMA_NAME,
                review_strict_schema(),
            ))
            .await?;
        // Count the call only after a completed HTTP round trip (a dispatched call).
        self.call_count.fetch_add(1, Ordering::SeqCst);
        let content = completion
            .choices
            .first()
            .and_then(|choice| choice.message.content.as_deref())
            .ok_or_else(|| ProviderError::InvalidResponse {
                reason: "chat completion response has no message content".to_owned(),
            })?;
        if content.trim().is_empty() {
            return Err(ProviderError::EmptyResponse);
        }
        let token_usage = completion.usage.as_ref().and_then(|usage| {
            match (usage.prompt_tokens, usage.completion_tokens) {
                (Some(prompt), Some(completion_tokens)) => Some(TokenUsage {
                    prompt_tokens: prompt,
                    completion_tokens,
                    total_tokens: usage
                        .total_tokens
                        .unwrap_or_else(|| prompt.saturating_add(completion_tokens)),
                }),
                _ => None,
            }
        });
        // Post-call: missing usage with an active cap is fail closed (exit 3).
        if let Some(cap) = &self.config.cost_cap {
            let usage = token_usage.ok_or_else(|| ProviderError::InvalidResponse {
                reason: "cost cap: response missing usage with active cap (fail closed)".to_owned(),
            })?;
            let cost = cap.check_post_call(&model, usage.prompt_tokens, usage.completion_tokens)?;
            let mut spent = self
                .spent_usd_micros
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            *spent = spent.saturating_add((cost * 1_000_000.0).ceil() as u64);
            let spent_usd = (*spent as f64) / 1_000_000.0;
            if spent_usd > cap.max_cost_usd {
                return Err(ProviderError::InvalidResponse {
                    reason: format!(
                        "cost cap: actual spend {spent_usd:.6} USD exceeds cap {:.6} USD",
                        cap.max_cost_usd
                    ),
                });
            }
        }
        let model_id = completion
            .model
            .filter(|value| !value.trim().is_empty())
            .unwrap_or(model);
        Ok(ProviderResponse {
            text: content.to_owned(),
            provider_id: PROVIDER_ID.to_owned(),
            model_id: Some(model_id),
            duration: Duration::ZERO,
            token_usage,
            subprocess_exit: None,
            diagnostics: Vec::new(),
        })
    }
}
