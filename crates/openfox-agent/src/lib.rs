//! LLM provider contract, capability model, config, and fallback
//! policy (spec §9, §15.1; decisions D5/D6).
//!
//! - [`ReviewProvider`] is the spec §9.2 trait: `id`, `capabilities`,
//!   and raw `generate_review` returning a [`ProviderResponse`] with
//!   provider/model IDs, duration, optional token usage, optional
//!   subprocess exit status, and sanitized diagnostics.
//! - Production callers use
//!   [`ReviewProvider::generate_review_bounded`]: the wrapper enforces
//!   the per-request timeout and `max_output_bytes` cap around ANY
//!   provider impl and sanitizes diagnostics/errors, so bounds are
//!   never per-adapter.
//! - [`resolve_config`] implements §15.1 precedence (flag > env >
//!   project `.openfox/config.toml` > user config > safe defaults).
//!   Provider and model are explicit with no default (D5); fallback
//!   is disabled by default with its ordered list inert (D6).
//!   Config files are read, never written.
//! - API keys are read at runtime from the config-named env var only
//!   and held in [`SecretString`] with redacted `Debug`/`Display`.
//!
//! Concrete adapters live in their own modules (Todos 10-13: `direct`, `opencode`, `pi`, `claude`).

pub mod claude;
pub(crate) mod claude_payload;
pub mod config;
pub(crate) mod config_file;
pub mod direct;
pub mod direct_schema;
pub mod fallback;
pub mod opencode;
pub mod pi;
pub mod pricing;
pub mod provider;
pub mod secret;

pub use claude::{ALLOWED_TOOLS, ClaudeCodeProvider, ClaudeProbe};
pub use config::{
    ConfigError, DEFAULT_MAX_OUTPUT_BYTES, DEFAULT_TIMEOUT_SECS, ENV_API_KEY_ENV, ENV_BASE_URL,
    ENV_FALLBACK_ENABLED, ENV_FALLBACK_PROVIDERS, ENV_MAX_OUTPUT_BYTES, ENV_MODEL,
    ENV_OPENCODE_STANDALONE, ENV_PROVIDER, ENV_TIMEOUT_SECONDS, FlagValues, LlmConfig,
    ResolutionInputs, resolve_api_key, resolve_api_key_from_env, resolve_config,
    resolve_config_from_env,
};
pub use config_file::{
    CiSection, DEFAULT_MAX_COST_USD, ForgeSection, GraphSection, IgnoreSection, ProjectConfig,
    RelatedCompareAgainst, RelatedSection, ReviewLens, ReviewProfile, ReviewSection, ReviewTone,
    load_project_config,
};
pub use direct::{
    DEFAULT_BASE_URL, OpenAiCompatibleConfig, OpenAiCompatibleProvider,
    STRUCTURED_OUTPUT_UNSUPPORTED,
};
pub use fallback::{
    FallbackPolicy, FallbackProvider, ProviderCandidate, generate_with_fallback, resolve_candidates,
};
pub use opencode::{
    MAX_DIAGNOSTIC_LINE_CHARS, MAX_DIAGNOSTIC_LINES, MAX_STDOUT_BYTES, OpenCodeProbe,
    OpenCodeProvider,
};
pub use pi::{PI_PROVIDER_ID, PiProvider};
pub use pricing::{CostCap, estimate_cost_usd, lookup_model_pricing, resolve_max_cost_usd};
pub use provider::{
    BoundedExecution, ProviderCapabilities, ProviderError, ProviderResponse, ReviewProvider,
    ReviewRequest, TokenUsage, run_bounded, should_fallback_on,
};
pub use secret::{SecretString, sanitize, sanitize_diagnostics};
