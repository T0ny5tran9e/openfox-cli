//! Validation helpers shared by the Review IR and Feedback IR.

use crate::SCHEMA_VERSION;
use crate::error::SchemaError;

/// The Feedback IR version. Feedback stays on its own version line (`"2"`)
/// even though the Review IR moved to `"3"`; the two shapes are independent.
pub const FEEDBACK_SCHEMA_VERSION: &str = "2";

/// Reject any version other than the Review IR version this build understands
/// (fail closed).
pub fn validate_version(found: &str) -> Result<(), SchemaError> {
    validate_version_as(found, SCHEMA_VERSION)
}

/// Reject any version other than `expected` (fail closed).
pub fn validate_version_as(found: &str, expected: &str) -> Result<(), SchemaError> {
    if found == expected {
        Ok(())
    } else {
        Err(SchemaError::UnsupportedVersion {
            found: found.to_owned(),
            expected: expected.to_owned(),
        })
    }
}

/// Reject a present-but-empty mandatory string field.
pub fn validate_non_empty(field: &'static str, value: &str) -> Result<(), SchemaError> {
    if value.is_empty() {
        Err(SchemaError::EmptyField { field })
    } else {
        Ok(())
    }
}

/// Require a normalized, repository-relative POSIX-style path.
pub fn validate_repo_relative_path(path: &str) -> Result<(), SchemaError> {
    let reason = if path.is_empty() {
        Some("path is empty")
    } else if path.starts_with('/') {
        Some("absolute path")
    } else if path.contains('\\') {
        Some("backslash is not allowed")
    } else if path.split('/').any(|segment| segment.is_empty()) {
        Some("empty segment")
    } else if path.split('/').any(|segment| segment == ".") {
        Some("dot segment")
    } else if path.split('/').any(|segment| segment == "..") {
        Some("parent traversal segment")
    } else {
        None
    };

    match reason {
        Some(reason) => Err(SchemaError::InvalidPath {
            path: path.to_owned(),
            reason,
        }),
        None => Ok(()),
    }
}

/// Require a non-zero, ascending line range.
pub fn validate_line_range(path: &str, start: u64, end: u64) -> Result<(), SchemaError> {
    if start == 0 || end == 0 || end < start {
        Err(SchemaError::InvalidLineRange {
            path: path.to_owned(),
            start,
            end,
        })
    } else {
        Ok(())
    }
}
