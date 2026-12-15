//! Review orchestration (spec §10 pipeline).
//!
//! Deterministic outside the LLM call: acquire the diff via
//! `fox_diff`, build the prompt, call the provider only through
//! the bounded wrapper (`generate_review_bounded`), then parse and
//! post-validate the untrusted output before emitting a Review IR.
//! An empty diff never reaches the provider: it produces a
//! deterministic empty review directly.
//!
//! Identity invariants: repository, PR, SHAs, review ID, and
//! timestamp come only from [`OrchestrationInput`] and the
//! acquired snapshot. Model output that disagrees is rejected as
//! `SchemaClass`; it is never silently corrected or rendered.

use std::path::PathBuf;

use fox_diff::DiffSnapshot;
use fox_llm::{BoundedExecution, ProviderResponse, ReviewProvider, ReviewRequest};
use fox_schema::{Feedback, FileEntry, PullRequest, Repository, Review, Summary};

use crate::error::ReviewError;
use crate::normalize::{ExpectedIdentity, validate_against_snapshot};
use crate::prompt::{PromptContext, build_prompt};
use crate::state::ReviewState;

/// Title of the deterministic empty-diff review.
pub const EMPTY_REVIEW_TITLE: &str = "No changes";
/// Prologue of the deterministic empty-diff review.
pub const EMPTY_REVIEW_PROLOGUE: &str =
    "No changes were found between the base and head revisions.";
/// Risk context of the deterministic empty-diff review.
pub const EMPTY_REVIEW_RISK_CONTEXT: &str = "No changes were found between the base and head revisions, so there is no change risk to assess.";

/// Everything `run_review` needs besides the provider itself.
///
/// All identity values are caller-supplied plain values (later
/// sourced from fox-github by Todo 21/22); the model never
/// supplies them. `generated_at` is the caller's clock string —
/// this crate never reads the system clock.
#[derive(Debug, Clone, PartialEq)]
pub struct OrchestrationInput {
    /// Repository worktree path passed to `fox_diff::acquire`.
    pub repo: PathBuf,
    /// Base ref (branch, SHA, …) resolved by fox-diff.
    pub base_ref: String,
    /// Head ref (branch, SHA, …) resolved by fox-diff.
    pub head_ref: String,
    /// Explicitly configured model ID (never defaulted here).
    pub model_id: String,
    /// Caller-supplied timestamp string for `generated_at` and
    /// review-state timestamps.
    pub generated_at: String,
    /// Review generation; `None` (or `Some(0)`) means generation 1.
    pub generation: Option<u64>,
    /// Immutable GitHub repository ID.
    pub repository_id: u64,
    /// Repository owner login.
    pub repository_owner: String,
    /// Repository name.
    pub repository_name: String,
    /// Pull-request number.
    pub pull_request_number: u64,
    /// Pull-request URL.
    pub pull_request_url: String,
    /// Timeout/output bounds for the provider call.
    pub bounds: BoundedExecution,
    /// Optional prior feedback context, framed as data in the
    /// prompt (Todo 22 passes it; `None` until then).
    pub feedback: Option<Feedback>,
}

/// Successful pipeline output: the validated IR, its §8.2 state,
/// the acquired snapshot, and the provider response when a
/// provider call happened (`None` on the empty-diff path).
#[derive(Debug, Clone, PartialEq)]
pub struct ReviewOutcome {
    /// Validated Review IR.
    pub review: Review,
    /// Review state with status `Complete`.
    pub state: ReviewState,
    /// Diff snapshot the review was validated against.
    pub snapshot: DiffSnapshot,
    /// Bounded provider response, when the provider was called.
    pub provider_response: Option<ProviderResponse>,
}

/// Deterministic review ID from caller/snapshot values only:
/// `stable_id("review", [repository_id, pull_request_number,
/// base_sha, head_sha, generation, provider_id, model_id])`.
#[must_use]
pub fn compute_review_id(
    repository_id: u64,
    pull_request_number: u64,
    base_sha: &str,
    head_sha: &str,
    generation: u64,
    provider_id: &str,
    model_id: &str,
) -> String {
    fox_core::ids::stable_id(
        "review",
        &[
            &repository_id.to_string(),
            &pull_request_number.to_string(),
            base_sha,
            head_sha,
            &generation.to_string(),
            provider_id,
            model_id,
        ],
    )
}

fn generation_or_default(input: &OrchestrationInput) -> u64 {
    match input.generation {
        Some(generation) if generation > 0 => generation,
        _ => 1,
    }
}

fn validate_input(input: &OrchestrationInput) -> Result<(), ReviewError> {
    for (field, value) in [
        ("model_id", &input.model_id),
        ("generated_at", &input.generated_at),
        ("repository_owner", &input.repository_owner),
        ("repository_name", &input.repository_name),
        ("pull_request_url", &input.pull_request_url),
    ] {
        if value.trim().is_empty() {
            return Err(ReviewError::schema_class(format!(
                "input field {field} must not be empty"
            )));
        }
    }
    Ok(())
}

/// Build the deterministic empty-diff Review IR (zero chapters,
/// zero findings, status handled by the caller).
fn empty_review(input: &OrchestrationInput, snapshot: &DiffSnapshot, review_id: &str) -> Review {
    Review {
        schema_version: fox_schema::SCHEMA_VERSION.to_owned(),
        review_id: review_id.to_owned(),
        repository: Repository {
            owner: input.repository_owner.clone(),
            name: input.repository_name.clone(),
            id: input.repository_id,
        },
        pull_request: PullRequest {
            number: input.pull_request_number,
            url: input.pull_request_url.clone(),
        },
        base_sha: snapshot.base_sha.clone(),
        head_sha: snapshot.head_sha.clone(),
        generated_at: input.generated_at.clone(),
        summary: Summary {
            title: EMPTY_REVIEW_TITLE.to_owned(),
            prologue: EMPTY_REVIEW_PROLOGUE.to_owned(),
            risk_context: EMPTY_REVIEW_RISK_CONTEXT.to_owned(),
        },
        chapters: Vec::new(),
        files: Vec::<FileEntry>::new(),
        findings: Vec::new(),
    }
}

/// Run the full review pipeline for `input` against `provider`.
///
/// # Errors
/// - [`ReviewError::Diff`] when the diff cannot be acquired (exit 5).
/// - [`ReviewError::Provider`] when the bounded provider call fails (exit 3).
/// - [`ReviewError::SchemaClass`] when model output fails parsing or
///   post-validation (exit 4); no IR is emitted on this path.
///
/// An empty diff is terminal and deterministic: no provider call is
/// made, and a valid IR with zero chapters/findings and `Complete`
/// state is returned.
pub async fn run_review<P: ReviewProvider + ?Sized>(
    provider: &P,
    input: &OrchestrationInput,
) -> Result<ReviewOutcome, ReviewError> {
    validate_input(input)?;

    let snapshot = fox_diff::acquire(&input.repo, &input.base_ref, &input.head_ref)?;
    let generation = generation_or_default(input);
    let review_id = compute_review_id(
        input.repository_id,
        input.pull_request_number,
        &snapshot.base_sha,
        &snapshot.head_sha,
        generation,
        provider.id(),
        &input.model_id,
    );
    let mut state = ReviewState::running(
        review_id.clone(),
        input.repository_id,
        input.pull_request_number,
        snapshot.base_sha.clone(),
        snapshot.head_sha.clone(),
        generation,
        &input.generated_at,
    );

    if snapshot.is_empty() {
        let review = empty_review(input, &snapshot, &review_id);
        review.validate().map_err(|error| {
            ReviewError::schema_class(format!("empty-diff review failed validation: {error}"))
        })?;
        state.mark_complete(&input.generated_at);
        return Ok(ReviewOutcome {
            review,
            state,
            snapshot,
            provider_response: None,
        });
    }

    let context = PromptContext {
        base_sha: &snapshot.base_sha,
        head_sha: &snapshot.head_sha,
        review_id: &review_id,
        generated_at: &input.generated_at,
        repository_owner: &input.repository_owner,
        repository_name: &input.repository_name,
        repository_id: input.repository_id,
        pull_request_number: input.pull_request_number,
        pull_request_url: &input.pull_request_url,
    };
    let prompt = build_prompt(&snapshot, &context, input.feedback.as_ref());
    let request = ReviewRequest {
        model_id: input.model_id.clone(),
        prompt,
    };
    let response = provider
        .generate_review_bounded(request, &input.bounds)
        .await?;

    let review = Review::parse(&response.text)
        .map_err(|error| ReviewError::schema_class(error.to_string()))?;
    let expected = ExpectedIdentity {
        review_id: &review_id,
        generated_at: &input.generated_at,
        repository_owner: &input.repository_owner,
        repository_name: &input.repository_name,
        repository_id: input.repository_id,
        pull_request_number: input.pull_request_number,
        pull_request_url: &input.pull_request_url,
    };
    if let Err(error) = validate_against_snapshot(&review, &snapshot, &expected) {
        state.mark_failed(&input.generated_at);
        return Err(error);
    }

    state.mark_complete(&input.generated_at);
    Ok(ReviewOutcome {
        review,
        state,
        snapshot,
        provider_response: Some(response),
    })
}
