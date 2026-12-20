use openfox_dummy::auth::is_valid_token;

#[test]
fn accepts_exact_token() {
    assert!(is_valid_token("valid-token"));
}

#[test]
fn rejects_other_tokens() {
    assert!(!is_valid_token("wrong-token"));
    assert!(!is_valid_token(""));
}

// This test fails against the feature-branch code in `src/auth.rs` by
// design: a prefix check accepts every token that merely starts with the
// valid token. See README.md.
#[test]
fn rejects_token_with_valid_prefix() {
    assert!(!is_valid_token("valid-token-forged"));
}
