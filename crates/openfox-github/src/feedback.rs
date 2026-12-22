//! Feedback-comment parsing (spec §12.1 `feedback.yml` responsibilities).
//!
//! Documented format: a PR conversation comment whose body contains the
//! hidden marker [`crate::FEEDBACK_MARKER`] followed by a ```json fenced
//! block holding a Feedback IR document (spec §8.3). Spec §12.1 names the
//! marker concept without fixing its literal text, so this crate defines
//! and documents the exact strings (also exported as constants).

use openfox_schema::Feedback;

use crate::error::GithubError;

/// Parse a PR comment body as OpenFox feedback.
///
/// - No marker: `Ok(None)` — "not feedback", never an error.
/// - Marker present, payload missing or malformed: `Err(InvalidFeedback)`
///   — a rejectable classification; callers must not dispatch work.
/// - Marker present, valid Feedback IR: `Ok(Some(feedback))` with
///   `review_id`/`head_sha` intact. Staleness is *not* judged here;
///   use [`crate::feedback_matches`] for that (classification precedes
///   dispatch, per spec §8.2/§12.1).
pub fn parse_feedback_comment(body: &str) -> Result<Option<Feedback>, GithubError> {
    let Some(marker_at) = body.find(crate::FEEDBACK_MARKER) else {
        return Ok(None);
    };
    let rest = &body[marker_at + crate::FEEDBACK_MARKER.len()..];
    let Some(fence_at) = rest.find("```json") else {
        return Err(GithubError::InvalidFeedback(
            "feedback marker without a ```json payload block".to_owned(),
        ));
    };
    let payload_start = fence_at + "```json".len();
    let Some(close_at) = rest[payload_start..].find("```") else {
        return Err(GithubError::InvalidFeedback(
            "unterminated ```json payload block".to_owned(),
        ));
    };
    let payload = &rest[payload_start..payload_start + close_at];
    Feedback::parse(payload.trim())
        .map(Some)
        .map_err(|e| GithubError::InvalidFeedback(e.to_string()))
}
