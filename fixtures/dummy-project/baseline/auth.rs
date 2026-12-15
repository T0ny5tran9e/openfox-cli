//! Authentication helpers.

// Baseline (pre-change) version, kept for reference only. This file lives
// outside `src/` and is never compiled.
pub fn is_valid_token(token: &str) -> bool {
    token == "valid-token"
}
