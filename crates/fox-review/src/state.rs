//! Review state (spec §8.2).
//!
//! A review is immutable once published; a new run creates a new
//! [`generation`](ReviewState::generation). `artifact_url` and
//! `deployment_id` are publication state owned by the deploy step
//! (Todo 17): they stay `None` until a review is deployed and are
//! never supplied by, or derived from, model output.

use serde::{Deserialize, Serialize};

/// Lifecycle status of one review generation (spec §8.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewStatus {
    /// Generation is in flight (diff acquired, provider pending).
    Running,
    /// A validated Review IR was produced.
    Complete,
    /// Generation failed before a validated IR existed.
    Failed,
}

impl ReviewStatus {
    /// Lowercase status string (`"running"`/`"complete"`/`"failed"`).
    #[must_use]
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Complete => "complete",
            Self::Failed => "failed",
        }
    }
}

/// Publication-adjacent state of one review generation (spec §8.2).
///
/// `created_at`/`updated_at` both come from the caller-supplied
/// clock string in `OrchestrationInput::generated_at`; this crate
/// never reads the system clock, which keeps runs deterministic.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewState {
    /// Deterministic review identity (see `orchestration::run_review`).
    pub review_id: String,
    /// Immutable GitHub repository ID (caller-supplied).
    pub repository_id: u64,
    /// Pull-request number (caller-supplied).
    pub pull_request_number: u64,
    /// Exact base commit SHA the review covers.
    pub base_sha: String,
    /// Exact head commit SHA the review covers.
    pub head_sha: String,
    /// Review generation; `1` unless the caller requests otherwise.
    pub generation: u64,
    /// Lifecycle status.
    pub status: ReviewStatus,
    /// Deployment artifact URL; `None` until the deploy step runs.
    pub artifact_url: Option<String>,
    /// Deployment ID; `None` until the deploy step runs.
    pub deployment_id: Option<String>,
    /// Caller-supplied creation timestamp.
    pub created_at: String,
    /// Caller-supplied last-update timestamp.
    pub updated_at: String,
}

impl ReviewState {
    /// Fresh `Running` state for a generation about to execute.
    pub fn running(
        review_id: String,
        repository_id: u64,
        pull_request_number: u64,
        base_sha: String,
        head_sha: String,
        generation: u64,
        clock: &str,
    ) -> Self {
        Self {
            review_id,
            repository_id,
            pull_request_number,
            base_sha,
            head_sha,
            generation,
            status: ReviewStatus::Running,
            artifact_url: None,
            deployment_id: None,
            created_at: clock.to_owned(),
            updated_at: clock.to_owned(),
        }
    }

    /// Transition to `Complete`, stamping `updated_at` from the
    /// caller-supplied clock string.
    pub fn mark_complete(&mut self, clock: &str) {
        self.status = ReviewStatus::Complete;
        self.updated_at = clock.to_owned();
    }

    /// Transition to `Failed`, stamping `updated_at` from the
    /// caller-supplied clock string.
    pub fn mark_failed(&mut self, clock: &str) {
        self.status = ReviewStatus::Failed;
        self.updated_at = clock.to_owned();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_strings_are_stable() {
        assert_eq!(ReviewStatus::Running.as_str(), "running");
        assert_eq!(ReviewStatus::Complete.as_str(), "complete");
        assert_eq!(ReviewStatus::Failed.as_str(), "failed");
    }
}
