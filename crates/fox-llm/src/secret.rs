//! Secret values and redaction (spec §15.3).
//!
//! A secret is held in [`SecretString`], whose `Debug` and `Display`
//! never reveal the value. Config stores only the *name* of the
//! environment variable to read at runtime; the value itself crosses
//! into this crate only through `resolve_api_key` (see `config`).

use std::fmt;

/// Replacement text substituted for every occurrence of a secret.
pub const REDACTED: &str = "[REDACTED]";

/// An API key or other credential value with redacted formatting.
///
/// The wrapped value is reachable only via the crate-internal
/// [`SecretString::expose`] accessor, so adapters inside this crate can
/// build an `Authorization` header while `Debug`/`Display` output in
/// logs and errors stays safe by construction.
#[derive(Clone, PartialEq, Eq)]
pub struct SecretString(String);

impl SecretString {
    /// Wrap a secret value read from the named environment variable.
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    /// Crate-internal access for adapters that must send the secret
    /// (for example as an `Authorization` header). Never log the result.
    pub(crate) fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for SecretString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "SecretString({REDACTED})")
    }
}

impl fmt::Display for SecretString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(REDACTED)
    }
}

/// Replace every occurrence of each non-empty secret in `text` with
/// [`REDACTED`]. Empty secrets are skipped (replacing "" would corrupt
/// the text).
pub fn sanitize(text: &str, secrets: &[&str]) -> String {
    let mut sanitized = text.to_owned();
    for secret in secrets {
        if !secret.is_empty() {
            sanitized = sanitized.replace(secret, REDACTED);
        }
    }
    sanitized
}

/// [`sanitize`] applied to each diagnostic line.
pub fn sanitize_diagnostics(diagnostics: &[String], secrets: &[&str]) -> Vec<String> {
    diagnostics
        .iter()
        .map(|line| sanitize(line, secrets))
        .collect()
}

/// Borrow the wrapped values of `secrets` for [`sanitize`].
pub(crate) fn secret_refs(secrets: &[SecretString]) -> Vec<&str> {
    secrets.iter().map(SecretString::expose).collect()
}

/// [`sanitize`] with [`SecretString`] values instead of bare strings.
pub(crate) fn sanitize_with_secrets(text: &str, secrets: &[SecretString]) -> String {
    sanitize(text, &secret_refs(secrets))
}
