//! Provider contract (spec §9.2) and the bounded-execution wrapper.
//!
//! Adapters implement [`ReviewProvider::generate_review`] raw. Callers
//! must go through [`ReviewProvider::generate_review_bounded`] (or the
//! free [`run_bounded`] function), which applies the per-request
//! timeout and `max_output_bytes` cap centrally, sanitizes diagnostics
//! and error strings against the supplied secrets, and stamps the
//! wrapper-measured duration. Timeouts and output caps are enforced
//! here, not per adapter (Todo 9 acceptance).

use std::time::{Duration, Instant};

use thiserror::Error;

use crate::secret::{SecretString, sanitize_diagnostics, sanitize_with_secrets};

/// A normalized review request: the explicitly configured model and
/// the prompt built upstream by the generation pipeline (spec §10).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewRequest {
    /// Model ID chosen in config (D5: explicit, never a default).
    pub model_id: String,
    /// Prompt text for the provider.
    pub prompt: String,
}

/// Token usage reported by a provider, when available (spec §9.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TokenUsage {
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    pub total_tokens: u64,
}

/// What a provider can do (spec §9.1A/§9.2). Direct providers report
/// structured-output support honestly; subprocess adapters report the
/// same model so the pipeline never silently downgrades.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderCapabilities {
    /// The provider can return structured (schema-shaped) output.
    pub structured_output: bool,
    /// The provider supports streaming incremental output.
    pub streaming: bool,
    /// Maximum context size in tokens, if the provider bounds it.
    pub max_context_tokens: Option<u64>,
    /// Maximum output size in tokens, if the provider bounds it.
    pub max_output_tokens: Option<u64>,
}

/// Normalized provider result (spec §9.2). `diagnostics` must already
/// be non-sensitive; the bounded wrapper re-sanitizes them against the
/// caller's secrets before returning.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderResponse {
    /// Normalized response text or structured data.
    pub text: String,
    /// Provider that generated the review.
    pub provider_id: String,
    /// Model that generated the review, if available.
    pub model_id: Option<String>,
    /// Time the provider call took (wrapper-measured when bounded).
    pub duration: Duration,
    /// Token usage, if the provider reports it.
    pub token_usage: Option<TokenUsage>,
    /// Subprocess exit status, for headless CLI agent providers.
    pub subprocess_exit: Option<i32>,
    /// Non-sensitive diagnostics, sanitized by the bounded wrapper.
    pub diagnostics: Vec<String>,
}

/// Typed provider failures. The variants line up with the spec §9.5
/// conformance list (timeout, oversized output, missing executable,
/// unsupported model, authentication failure, non-zero exit, empty
/// response, invalid response) so every adapter test asserts a named
/// variant. `Authentication` carries no message text on purpose: an
/// adapter maps 401/403-style failures to it, so credential material
/// has no path into the error string.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ProviderError {
    #[error("provider timed out after {timeout:?}")]
    Timeout { timeout: Duration },
    #[error("provider output exceeded {limit_bytes} bytes (observed {observed_bytes})")]
    OutputTooLarge {
        limit_bytes: usize,
        observed_bytes: usize,
    },
    #[error("provider authentication failed")]
    Authentication,
    #[error("unsupported model: {model}")]
    UnsupportedModel { model: String },
    #[error("provider executable not found: {executable}")]
    MissingExecutable { executable: String },
    #[error("provider exited with status {status}")]
    NonZeroExit { status: i32 },
    #[error("provider returned an empty response")]
    EmptyResponse,
    #[error("invalid provider response: {reason}")]
    InvalidResponse { reason: String },
    #[error("provider unavailable: {reason}")]
    Unavailable { reason: String },
}

impl ProviderError {
    /// §14.2 maps every provider failure to exit code 3.
    pub const fn exit_code(&self) -> u8 {
        match self {
            ProviderError::Timeout { .. }
            | ProviderError::OutputTooLarge { .. }
            | ProviderError::Authentication
            | ProviderError::UnsupportedModel { .. }
            | ProviderError::MissingExecutable { .. }
            | ProviderError::NonZeroExit { .. }
            | ProviderError::EmptyResponse
            | ProviderError::InvalidResponse { .. }
            | ProviderError::Unavailable { .. } => 3,
        }
    }
}

/// Whether trying the next fallback candidate is allowed after
/// `error` (spec §9.4): never fall back on authentication errors.
pub fn should_fallback_on(error: &ProviderError) -> bool {
    match error {
        ProviderError::Authentication => false,
        ProviderError::Timeout { .. }
        | ProviderError::OutputTooLarge { .. }
        | ProviderError::UnsupportedModel { .. }
        | ProviderError::MissingExecutable { .. }
        | ProviderError::NonZeroExit { .. }
        | ProviderError::EmptyResponse
        | ProviderError::InvalidResponse { .. }
        | ProviderError::Unavailable { .. } => true,
    }
}

/// Bounds the wrapper applies around any [`ReviewProvider`] impl.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoundedExecution {
    /// Per-request timeout.
    pub timeout: Duration,
    /// Maximum accepted response text size in bytes.
    pub max_output_bytes: usize,
    /// Known secret values stripped from diagnostics and errors.
    pub secrets: Vec<SecretString>,
}

impl BoundedExecution {
    /// Bounds with no known secrets to sanitize against.
    pub fn new(timeout: Duration, max_output_bytes: usize) -> Self {
        Self {
            timeout,
            max_output_bytes,
            secrets: Vec::new(),
        }
    }
}

/// The provider contract (spec §9.2). Implementations stay raw;
/// production callers use [`ReviewProvider::generate_review_bounded`]
/// so timeout, output cap, and sanitization cannot be bypassed.
#[async_trait::async_trait]
pub trait ReviewProvider: Send + Sync {
    fn id(&self) -> &'static str;

    async fn capabilities(&self) -> Result<ProviderCapabilities, ProviderError>;

    async fn generate_review(
        &self,
        request: ReviewRequest,
    ) -> Result<ProviderResponse, ProviderError>;

    /// Bounded call: delegates to [`run_bounded`] with this provider.
    async fn generate_review_bounded(
        &self,
        request: ReviewRequest,
        bounds: &BoundedExecution,
    ) -> Result<ProviderResponse, ProviderError> {
        run_bounded(self, request, bounds).await
    }
}

/// Run `provider` under `bounds`: timeout, output cap, sanitized
/// diagnostics/errors, wrapper-measured duration, and the provider ID
/// filled in from [`ReviewProvider::id`] when the adapter left it empty.
pub async fn run_bounded<T: ReviewProvider + ?Sized>(
    provider: &T,
    request: ReviewRequest,
    bounds: &BoundedExecution,
) -> Result<ProviderResponse, ProviderError> {
    let started = Instant::now();
    let outcome = tokio::time::timeout(bounds.timeout, provider.generate_review(request)).await;
    let mut response = match outcome {
        Err(_elapsed) => {
            return Err(ProviderError::Timeout {
                timeout: bounds.timeout,
            });
        }
        Ok(Err(error)) => return Err(sanitize_error(&error, &bounds.secrets)),
        Ok(Ok(response)) => response,
    };
    if response.text.len() > bounds.max_output_bytes {
        return Err(ProviderError::OutputTooLarge {
            limit_bytes: bounds.max_output_bytes,
            observed_bytes: response.text.len(),
        });
    }
    response.duration = started.elapsed();
    if response.provider_id.is_empty() {
        response.provider_id = provider.id().to_owned();
    }
    response.diagnostics = sanitize_diagnostics(
        &response.diagnostics,
        &crate::secret::secret_refs(&bounds.secrets),
    );
    Ok(response)
}

/// Strip every known secret from an error's string fields. Exhaustive
/// match: a new variant with text forces an update here.
fn sanitize_error(error: &ProviderError, secrets: &[SecretString]) -> ProviderError {
    match error {
        ProviderError::Timeout { timeout } => ProviderError::Timeout { timeout: *timeout },
        ProviderError::OutputTooLarge {
            limit_bytes,
            observed_bytes,
        } => ProviderError::OutputTooLarge {
            limit_bytes: *limit_bytes,
            observed_bytes: *observed_bytes,
        },
        ProviderError::Authentication => ProviderError::Authentication,
        ProviderError::UnsupportedModel { model } => ProviderError::UnsupportedModel {
            model: sanitize_with_secrets(model, secrets),
        },
        ProviderError::MissingExecutable { executable } => ProviderError::MissingExecutable {
            executable: sanitize_with_secrets(executable, secrets),
        },
        ProviderError::NonZeroExit { status } => ProviderError::NonZeroExit { status: *status },
        ProviderError::EmptyResponse => ProviderError::EmptyResponse,
        ProviderError::InvalidResponse { reason } => ProviderError::InvalidResponse {
            reason: sanitize_with_secrets(reason, secrets),
        },
        ProviderError::Unavailable { reason } => ProviderError::Unavailable {
            reason: sanitize_with_secrets(reason, secrets),
        },
    }
}
