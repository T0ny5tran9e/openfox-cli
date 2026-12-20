//! Real `feedback validate` / `feedback inspect` (Todo 22; spec
//! §12.1 feedback.yml responsibilities, §14.2 exits 4/8).
//!
//! Validation modes (exactly one per invocation):
//! - schema-only: parse + `Feedback::validate` (exit 4 on failure).
//! - expected-generation: all four `--expected-*`/`--repository-id`/
//!   `--pull-request-number` flags, checked via
//!   `openfox_feedback::validate_feedback` (exit 4 schema, exit 8 stale).
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use openfox_feedback::{ExpectedGeneration, FeedbackError};
use openfox_schema::Feedback;

use crate::CmdOutcome;
use crate::error::CliError;

#[derive(Debug, Clone, clap::Args)]
pub(crate) struct FeedbackCheckArgs {
    /// Path to a feedback JSON document.
    #[arg(long)]
    pub(crate) input: PathBuf,
    /// Expected current review_id (requires all expected-* flags).
    #[arg(long)]
    pub(crate) expected_review_id: Option<String>,
    /// Expected PR head SHA (requires all expected-* flags).
    #[arg(long)]
    pub(crate) expected_head_sha: Option<String>,
    /// Expected immutable GitHub repository ID.
    #[arg(long)]
    pub(crate) repository_id: Option<u64>,
    /// Expected pull-request number.
    #[arg(long)]
    pub(crate) pull_request_number: Option<u64>,
}

struct Checked {
    feedback: Feedback,
    generation: Option<u64>,
    next_generation: Option<u64>,
}

fn map_feedback_error(err: FeedbackError) -> CliError {
    match err.exit_code() {
        4 => CliError::SchemaClass(err.to_string()),
        8 => CliError::StaleSha(err.to_string()),
        _ => CliError::General(err.to_string()),
    }
}

async fn load_and_validate(args: &FeedbackCheckArgs) -> Result<Checked, CliError> {
    let has_expected = args.expected_review_id.is_some()
        || args.expected_head_sha.is_some()
        || args.repository_id.is_some()
        || args.pull_request_number.is_some();
    let text = fs::read_to_string(&args.input).map_err(|err| CliError::InputUnreadable {
        path: args.input.clone(),
        reason: err.to_string(),
    })?;
    let feedback = Feedback::parse(&text)?;
    if has_expected {
        let (Some(review_id), Some(head_sha), Some(repository_id), Some(pr_number)) = (
            &args.expected_review_id,
            &args.expected_head_sha,
            args.repository_id,
            args.pull_request_number,
        ) else {
            return Err(CliError::InvalidArgs(
                "expected-generation validation requires all of --expected-review-id, \
                 --expected-head-sha, --repository-id, --pull-request-number"
                    .to_owned(),
            ));
        };
        openfox_feedback::validate_feedback(
            &feedback,
            &ExpectedGeneration {
                review_id: review_id.clone(),
                head_sha: head_sha.clone(),
                repository_id,
                pull_request_number: pr_number,
            },
        )
        .map_err(map_feedback_error)?;
    } else {
        feedback
            .validate()
            .map_err(|err| CliError::SchemaClass(err.to_string()))?;
    }
    Ok(Checked {
        feedback,
        generation: None,
        next_generation: None,
    })
}

pub(crate) async fn run_feedback_validate(
    args: &FeedbackCheckArgs,
) -> Result<CmdOutcome, CliError> {
    let checked = load_and_validate(args).await?;
    let f = &checked.feedback;
    Ok(CmdOutcome {
        human: format!(
            "valid feedback: review_id={} head_sha={} entries={} generation={} next_generation={}",
            f.review_id,
            f.head_sha,
            f.feedback.len(),
            checked
                .generation
                .map_or("schema-only".to_owned(), |g| g.to_string()),
            checked
                .next_generation
                .map_or("schema-only".to_owned(), |g| g.to_string()),
        ),
        json: serde_json::json!({
            "status": "ok", "code": 0, "error": "success",
            "message": "valid feedback",
            "review_id": f.review_id,
            "head_sha": f.head_sha,
            "repository_id": f.repository_id,
            "pull_request_number": f.pull_request_number,
            "entries": f.feedback.len(),
            "generation": checked.generation,
            "next_generation": checked.next_generation,
        })
        .to_string(),
        exit_code: 0,
    })
}

pub(crate) async fn run_feedback_inspect(args: &FeedbackCheckArgs) -> Result<CmdOutcome, CliError> {
    let checked = load_and_validate(args).await?;
    let f = &checked.feedback;
    let mut by_file: BTreeMap<&str, usize> = BTreeMap::new();
    for entry in &f.feedback {
        *by_file.entry(entry.target.file_path.as_str()).or_default() += 1;
    }
    let mut human = format!(
        "feedback review_id={} head_sha={} entries={}\n",
        f.review_id,
        f.head_sha,
        f.feedback.len()
    );
    for (path, count) in &by_file {
        human.push_str(&format!("{path}: {count}\n"));
    }
    Ok(CmdOutcome {
        human,
        json: serde_json::json!({
            "status": "ok", "code": 0, "error": "success",
            "message": "valid feedback",
            "review_id": f.review_id,
            "head_sha": f.head_sha,
            "repository_id": f.repository_id,
            "pull_request_number": f.pull_request_number,
            "entries": f.feedback.len(),
            "generation": checked.generation,
            "next_generation": checked.next_generation,
            "files": by_file.iter().map(|(p, c)| serde_json::json!({"file_path": p, "entries": c})).collect::<Vec<_>>(),
        })
        .to_string(),
        exit_code: 0,
    })
}
