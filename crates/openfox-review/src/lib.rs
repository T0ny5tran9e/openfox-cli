//! Review generation orchestration (spec §10): deterministic
//! pipeline from diff to validated Review IR.
//!
//! `run_review` coordinates `openfox-diff` acquisition, prompt
//! construction, the bounded `openfox-agent` provider call, and
//! `openfox-schema` parsing plus snapshot post-validation. The LLM
//! never chooses the repository, PR, SHAs, review ID, or
//! timestamp; all model output is untrusted and invalid or
//! incomplete output fails as `ReviewError::SchemaClass` (exit 4)
//! with no IR emitted. An empty diff short-circuits the provider
//! with a deterministic empty review.

pub mod compare;
pub mod cross_repo;
pub mod error;
pub mod lens;
pub mod normalize;
pub mod orchestration;
pub mod policy;
pub mod preview;
pub mod prompt;
pub mod sarif;
pub mod state;
pub mod suggestion;

pub use error::ReviewError;
pub use normalize::{ExpectedIdentity, validate_against_snapshot};
pub use orchestration::{
    EMPTY_REVIEW_PROLOGUE, EMPTY_REVIEW_RISK_CONTEXT, EMPTY_REVIEW_TITLE, OrchestrationInput,
    ReviewOutcome, compute_review_id, run_review,
};
pub use prompt::{
    LinkedSpec, PromptContext, build_prompt, build_prompt_with_linked_specs,
    build_prompt_with_options, build_prompt_with_remediation, parse_acceptance_criteria,
};
pub use state::{ReviewStatus, ReviewerState};
