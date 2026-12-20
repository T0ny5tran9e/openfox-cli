//! Authentication helpers.

// Feature-branch version: the exact token comparison was replaced with a
// prefix check, so any token beginning with the valid token is accepted.
pub fn is_valid_token(token: &str) -> bool {
    token.starts_with("valid-token")
}
