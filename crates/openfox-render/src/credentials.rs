//! Credential-shaped string detection for the spec §11.4/§11.5 refusal rule.

/// Length of the token-character run immediately after `prefix` at `start`.
fn token_run_after(text: &str, start: usize, allowed: impl Fn(char) -> bool) -> usize {
    text[start..].chars().take_while(|ch| allowed(*ch)).count()
}

fn has_prefixed_token(text: &str, prefix: &str, min_len: usize) -> bool {
    let mut from = 0;
    while let Some(pos) = text[from..].find(prefix) {
        let after = from + pos + prefix.len();
        if token_run_after(text, after, |ch| ch.is_ascii_alphanumeric() || ch == '_') >= min_len {
            return true;
        }
        from = after;
    }
    false
}

/// Detect credential-shaped strings. Returns a pattern label only; the
/// matched value is never returned or logged.
pub(crate) fn credential_pattern(text: &str) -> Option<&'static str> {
    for prefix in ["ghp_", "gho_", "ghu_", "ghs_", "ghr_", "github_pat_"] {
        if has_prefixed_token(text, prefix, 10) {
            return Some("GitHub token prefix");
        }
    }
    let mut from = 0;
    while let Some(pos) = text[from..].find("AKIA") {
        let after = from + pos + 4;
        if token_run_after(text, after, |ch| {
            ch.is_ascii_uppercase() || ch.is_ascii_digit()
        }) >= 12
        {
            return Some("AWS access key id");
        }
        from = after;
    }
    let lowered = text.to_ascii_lowercase();
    let mut from = 0;
    while let Some(pos) = lowered[from..].find("bearer ") {
        let after = from + pos + 7;
        let len = token_run_after(&lowered, after, |ch| {
            ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '~' | '+' | '/' | '-')
        });
        // Avoid false positives on prose like "Bearer metadata" / "Bearer token":
        // real bearer tokens are long or contain non-alpha token characters.
        let token = &lowered[after..after + len];
        let looks_tokenish =
            len >= 20 || (len >= 8 && token.chars().any(|ch| !ch.is_ascii_alphabetic()));
        if looks_tokenish {
            return Some("Bearer token");
        }
        from = after;
    }
    if has_jwt_shape(text) {
        return Some("JWT-like token");
    }
    None
}

fn has_jwt_shape(text: &str) -> bool {
    let mut from = 0;
    while let Some(pos) = text[from..].find("eyJ") {
        let start = from + pos;
        let mut segments = 0;
        let mut cursor = start;
        loop {
            let len = token_run_after(text, cursor, |ch| {
                ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_')
            });
            if len < 8 {
                break;
            }
            segments += 1;
            cursor += len;
            if text[cursor..].starts_with('.') {
                cursor += 1;
            } else {
                break;
            }
        }
        if segments >= 2 {
            return true;
        }
        from = start + 3;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::credential_pattern;

    #[test]
    fn bearer_prose_does_not_trigger() {
        for s in [
            "sent as gRPC bearer metadata in headers",
            "use a Bearer token for auth",
            "Bearer authentication is required",
            "Bearer credentials are missing",
        ] {
            assert_eq!(credential_pattern(s), None, "{s}");
        }
    }

    #[test]
    fn bearer_token_still_triggers() {
        assert_eq!(
            credential_pattern("Authorization: Bearer abcdefghijklmnopqrstuvwxyz123456"),
            Some("Bearer token")
        );
        assert_eq!(
            credential_pattern("Bearer abc12345"),
            Some("Bearer token")
        );
    }
}
