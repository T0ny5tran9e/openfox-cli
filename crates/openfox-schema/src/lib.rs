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
    BlastRadius, BlastRadiusLevel, Complexity, ComplexityLevel, CrossRepoConflict, CrossRepoReport,
    DiffSide, EffortMode, FileEntry, Finding, FindingCategory, FindingSource, FocusArea,
    FocusAreaSeverity, FocusAreaType, HunkRef, KeyChange, LineRef, LineRefSide, Prologue,
    PrologueKeyChange, PullRequest, QualityReport, QualityStatus, Repository, RequirementCoverage,
    RequirementStatus, Review, ReviewEffort, RiskLevel, SCHEMA_VERSION, Segment, Severity, Summary,
    finding_fingerprint, stable_finding_id,
};
