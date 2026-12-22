//! Typed schema errors. Every variant belongs to the exit-code-4 class defined
//! by spec §14.2; `openfox-cli` maps `SchemaError` to that code in Todo 6.

use thiserror::Error;

/// A failure to parse or validate a versioned IR document.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum SchemaError {
    /// The document declares a schema version this build does not understand.
    #[error("unsupported schema_version {found:?}; expected {expected:?}")]
    UnsupportedVersion { found: String, expected: String },

    /// A JSON object carried a field the IR does not declare.
    #[error("unknown field `{field}`")]
    UnknownField { field: String },

    /// The input was not well-formed JSON, or violated a serde-level contract.
    #[error("malformed JSON: {0}")]
    MalformedJson(String),

    /// A path was not a normalized repository-relative path.
    #[error("invalid repository-relative path {path:?}: {reason}")]
    InvalidPath { path: String, reason: &'static str },

    /// A finding or target carried an impossible line range.
    #[error("invalid line range for {path:?}: start={start}, end={end}")]
    InvalidLineRange { path: String, start: u64, end: u64 },

    /// A finding referenced a file absent from the IR files inventory.
    #[error("finding {id:?} references file {path:?} absent from the files inventory")]
    UnknownFile { id: String, path: String },

    /// A mandatory string field was present but empty.
    #[error("empty required field: {field}")]
    EmptyField { field: &'static str },

    /// A feedback entry ID appeared more than once in the document.
    #[error("duplicate feedback entry id {id:?}")]
    DuplicateId { id: String },
}

impl SchemaError {
    /// Classify a serde failure into a named variant so callers can match on it.
    /// Unknown-field detection runs on the raw message before reformatting;
    /// malformed messages gain `line X column Y [eof|syntax|data]`
    /// diagnostics (line/column omitted when serde reports line 0).
    pub(crate) fn from_serde(err: serde_json::Error) -> Self {
        let message = err.to_string();
        if let Some(field) = unknown_field(&message) {
            return Self::UnknownField { field };
        }
        let class = if err.is_eof() {
            Some("eof")
        } else if err.is_syntax() {
            Some("syntax")
        } else if err.is_data() {
            Some("data")
        } else {
            None
        };
        let mut message = message;
        if err.line() > 0 {
            message.push_str(&format!(" line {} column {}", err.line(), err.column()));
        }
        if let Some(class) = class {
            message.push_str(&format!(" [{class}]"));
        }
        Self::MalformedJson(message)
    }
}

/// Extract the field name from serde's `unknown field \`x\`, expected ...` text.
fn unknown_field(message: &str) -> Option<String> {
    let rest = message.strip_prefix("unknown field `")?;
    let end = rest.find('`')?;
    Some(rest[..end].to_owned())
}
