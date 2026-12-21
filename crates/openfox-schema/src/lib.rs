//! Versioned Review IR and Feedback IR types with validation.
//!
//! JSON Schemas in `schemas/` are generated from these structs with `schemars`
//! and checked for exact agreement by the test suite.

pub mod error;
pub mod feedback;
pub mod review;
pub mod validate;

pub use error::SchemaError;
pub use feedback::{Feedback, FeedbackEntry, FeedbackKind, Target};
pub use review::{
    Complexity, ComplexityLevel, DiffSide, FileEntry, Finding, FocusArea, FocusAreaSeverity,
    FocusAreaType, HunkRef, KeyChange, LineRef, LineRefSide, Prologue, PrologueKeyChange,
    PullRequest, QualityReport, QualityStatus, Repository, Review, RiskLevel, SCHEMA_VERSION,
    Segment, Severity, Summary, stable_finding_id,
};
