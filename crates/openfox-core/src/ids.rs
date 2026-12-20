//! Deterministic, content-derived identifiers shared across OpenFox crates.
//!
//! IDs produced here depend only on their inputs: no randomness, clock, or
//! machine-specific state. The same components therefore yield the same ID on
//! every run and every host, which is required for stable finding IDs within a
//! review (spec §8.1).

use sha2::{Digest, Sha256};

/// Derive a stable identifier from a prefix and ordered components.
///
/// Each component is length-prefixed before hashing so that distinct component
/// splits cannot collide (e.g. `["ab", "c"]` differs from `["a", "bc"]`).
/// The result is `prefix_` followed by the first 16 hex characters of SHA-256.
pub fn stable_id(prefix: &str, parts: &[&str]) -> String {
    let mut hasher = Sha256::new();
    for part in parts {
        hasher.update((part.len() as u64).to_be_bytes());
        hasher.update(part.as_bytes());
    }
    let digest = hasher.finalize();
    format!("{prefix}_{}", &hex::encode(digest)[..16])
}

#[cfg(test)]
mod tests {
    use super::stable_id;

    #[test]
    fn stable_id_is_deterministic_and_component_sensitive() {
        let a = stable_id("finding", &["src/model.rs", "20", "warning"]);
        let b = stable_id("finding", &["src/model.rs", "20", "warning"]);
        assert_eq!(a, b);
        assert!(a.starts_with("finding_"));
        assert_eq!(a.len(), "finding_".len() + 16);

        let different = stable_id("finding", &["src/model.rs", "21", "warning"]);
        assert_ne!(a, different);

        let split = stable_id("finding", &["src/model.rs", "2", "0warning"]);
        assert_ne!(a, split);
    }
}
