//! Provider fallback policy (decision D6, spec §9.4).
//!
//! Fallback is disabled by default and its ordered provider list is
//! inert until enabled. OpenFox never silently switches accounts,
//! models, endpoints, or cost tiers.

use async_trait::async_trait;

use crate::config::{ConfigError, LlmConfig};
use crate::provider::{
    BoundedExecution, ProviderCapabilities, ProviderError, ProviderResponse, ReviewProvider,
    ReviewRequest, should_fallback_on,
};
use crate::secret::sanitize_with_secrets;

/// Ordered fallback policy (D6: disabled unless explicitly enabled).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FallbackPolicy {
    pub enabled: bool,
    /// Provider IDs in TOML order; inert while `enabled` is false.
    pub providers: Vec<String>,
}

/// Ordered provider candidates for one review (D6, spec §9.4).
///
/// Disabled: exactly `[primary]`, and a primary absent from
/// `available` is an error — never substitution. Enabled: primary
/// (when available) followed by the configured fallback providers in
/// TOML order, skipping unavailable or duplicate entries; if nothing
/// is available, an error naming the primary.
pub fn resolve_candidates(
    config: &LlmConfig,
    available: &[&str],
) -> Result<Vec<String>, ConfigError> {
    let mut candidates: Vec<String> = Vec::new();
    if available.contains(&config.provider.as_str()) {
        candidates.push(config.provider.clone());
    }
    if config.fallback.enabled {
        for candidate in &config.fallback.providers {
            if available.contains(&candidate.as_str()) && !candidates.contains(candidate) {
                candidates.push(candidate.clone());
            }
        }
    }
    if candidates.is_empty() {
        return Err(ConfigError::PrimaryUnavailable {
            provider: config.provider.clone(),
        });
    }
    Ok(candidates)
}

/// One fallback candidate: a borrowed provider plus the explicit
/// model to request from it. The model travels with the candidate
/// (Todo 14) because a fallback provider rarely serves the primary's
/// model ID; `should_fallback_on` decides whether a failure may move
/// to the next candidate.
pub struct ProviderCandidate<'a> {
    pub provider: &'a dyn ReviewProvider,
    pub model_id: String,
}

/// Stable snake_case label for a [`ProviderError`] variant, recorded
/// in the attempt chain. Exhaustive: a new variant forces an update.
fn error_kind(error: &ProviderError) -> &'static str {
    match error {
        ProviderError::Timeout { .. } => "timeout",
        ProviderError::OutputTooLarge { .. } => "output_too_large",
        ProviderError::Authentication => "authentication",
        ProviderError::UnsupportedModel { .. } => "unsupported_model",
        ProviderError::MissingExecutable { .. } => "missing_executable",
        ProviderError::NonZeroExit { .. } => "nonzero_exit",
        ProviderError::EmptyResponse => "empty_response",
        ProviderError::InvalidResponse { .. } => "invalid_response",
        ProviderError::Unavailable { .. } => "unavailable",
    }
}

/// Try candidates in exact configured order through the bounded path
/// (Todo 14, spec §9.4/§18.3), substituting each candidate's model
/// into the request. Disabled (`enabled=false`, decision D6): only
/// the first candidate is ever invoked — zero substitution. Enabled:
/// a failure moves to the next candidate only when
/// [`should_fallback_on`] allows it; [`ProviderError::Authentication`]
/// stops the loop immediately. On success the sanitized attempt
/// chain (`attempts: opencode(model=x) failed:nonzero_exit; pi(model=y) ok`)
/// is appended as one diagnostics entry on the winning response; on
/// total failure the last typed error is returned (the chain exists
/// only on a `ProviderResponse`, per §9.2).
pub async fn generate_with_fallback(
    candidates: &[ProviderCandidate<'_>],
    request: &ReviewRequest,
    bounds: &BoundedExecution,
    enabled: bool,
) -> Result<ProviderResponse, ProviderError> {
    if candidates.is_empty() {
        return Err(ProviderError::Unavailable {
            reason: "no provider candidates configured".to_owned(),
        });
    };
    let limit = if enabled { candidates.len() } else { 1 };
    let mut chain: Vec<String> = Vec::new();
    let mut last_error: Option<ProviderError> = None;
    for candidate in &candidates[..limit] {
        let attempt = ReviewRequest {
            model_id: candidate.model_id.clone(),
            prompt: request.prompt.clone(),
        };
        match candidate
            .provider
            .generate_review_bounded(attempt, bounds)
            .await
        {
            Ok(mut response) => {
                chain.push(format!(
                    "{}(model={}) ok",
                    candidate.provider.id(),
                    candidate.model_id
                ));
                let attempts = format!("attempts: {}", chain.join("; "));
                response
                    .diagnostics
                    .push(sanitize_with_secrets(&attempts, &bounds.secrets));
                return Ok(response);
            }
            Err(error) => {
                chain.push(format!(
                    "{}(model={}) failed:{}",
                    candidate.provider.id(),
                    candidate.model_id,
                    error_kind(&error)
                ));
                if !should_fallback_on(&error) {
                    return Err(error);
                }
                last_error = Some(error);
            }
        }
    }
    // ponytail: unreachable-by-construction guard — `candidates[..limit]`
    // is non-empty (first exists, limit >= 1), so the loop always sets
    // last_error before exhausting. Kept as a typed error, never a panic.
    Err(last_error.unwrap_or_else(|| ProviderError::Unavailable {
        reason: "no provider candidates configured".to_owned(),
    }))
}

/// [`ReviewProvider`] adapter that runs [`generate_with_fallback`]
/// over owned candidates, so single-provider pipelines (Todo 8
/// `run_review`) get the fallback loop unchanged. `id()` is the
/// primary candidate's ID (the review identity is computed from it);
/// each candidate keeps its own model for the attempt chain.
pub struct FallbackProvider {
    candidates: Vec<(Box<dyn ReviewProvider>, String)>,
    bounds: BoundedExecution,
    enabled: bool,
}

impl FallbackProvider {
    /// Owned candidates in configured order, each with its model.
    pub fn new(
        candidates: Vec<(Box<dyn ReviewProvider>, String)>,
        bounds: BoundedExecution,
        enabled: bool,
    ) -> Self {
        Self {
            candidates,
            bounds,
            enabled,
        }
    }
}

#[async_trait]
impl ReviewProvider for FallbackProvider {
    fn id(&self) -> &'static str {
        self.candidates
            .first()
            .map_or("none", |(provider, _model)| provider.id())
    }

    async fn capabilities(&self) -> Result<ProviderCapabilities, ProviderError> {
        match self.candidates.first() {
            Some((primary, _model)) => primary.capabilities().await,
            None => Err(ProviderError::Unavailable {
                reason: "no provider candidates configured".to_owned(),
            }),
        }
    }

    async fn generate_review(
        &self,
        request: ReviewRequest,
    ) -> Result<ProviderResponse, ProviderError> {
        let borrowed: Vec<ProviderCandidate<'_>> = self
            .candidates
            .iter()
            .map(|(provider, model_id)| ProviderCandidate {
                provider: provider.as_ref(),
                model_id: model_id.clone(),
            })
            .collect();
        generate_with_fallback(&borrowed, &request, &self.bounds, self.enabled).await
    }
}
