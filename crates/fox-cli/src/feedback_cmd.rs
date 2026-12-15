//! Real `feedback validate` / `feedback inspect` (Todo 22; spec
//! §12.1 feedback.yml responsibilities, §14.2 exits 4/8).
//!
//! Validation modes (exactly one per invocation):
//! - schema-only: parse + `Feedback::validate` (exit 4 on failure).
//! - expected-generation: all four `--expected-*`/`--repository-id`/
//!   `--pull-request-number` flags, checked via
//!   `fox_feedback::validate_feedback` (exit 4 schema, exit 8 stale).
//! - registry (workflow mode): `--registry-file` points at a snapshot
//!   of the default-branch `.openfox/registry.json` fetched as data.
//!   The LATEST record for (repository_id, PR, head_sha from the
//!   feedback itself) must carry the feedback's `review_id`; an older
//!   generation's `review_id` at the same SHA is stale (exit 8). The
//!   success output reports that generation count and
//!   `next_generation` (count + 1) so workflows never fabricate
//!   generation numbers in shell.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use fox_deploy::{FileStore, RegistryStore};
use fox_feedback::{ExpectedGeneration, FeedbackError};
use fox_schema::Feedback;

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
    /// Registry snapshot file for latest-generation validation
    /// (mutually exclusive with the expected-* flags).
    #[arg(long)]
    pub(crate) registry_file: Option<PathBuf>,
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
    if has_expected && args.registry_file.is_some() {
        return Err(CliError::InvalidArgs(
            "--registry-file cannot be combined with --expected-* flags".to_owned(),
        ));
    }
    let text = fs::read_to_string(&args.input).map_err(|err| CliError::InputUnreadable {
        path: args.input.clone(),
        reason: err.to_string(),
    })?;
    let feedback = Feedback::parse(&text)?;
    if let Some(path) = &args.registry_file {
        let (records, _) = FileStore::new(path.clone())
            .load()
            .await
            .map_err(|err| CliError::Deploy(err.to_string()))?;
        let matches: Vec<_> = records
            .iter()
            .filter(|r| {
                r.repository_id == feedback.repository_id
                    && r.pr_number == feedback.pull_request_number
                    && r.head_sha == feedback.head_sha
            })
            .collect();
        let Some(latest) = matches.last() else {
            return Err(CliError::StaleSha(format!(
                "stale feedback: no registry generation for repository {} PR {} head_sha {}",
                feedback.repository_id, feedback.pull_request_number, feedback.head_sha
            )));
        };
        if latest.review_id != feedback.review_id {
            return Err(CliError::StaleSha(format!(
                "stale feedback: review_id is {:?}, expected latest generation review_id {:?}",
                feedback.review_id, latest.review_id
            )));
        }
        let generation = matches.len() as u64;
        return Ok(Checked {
            feedback,
            generation: Some(generation),
            next_generation: Some(generation + 1),
        });
    }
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
        fox_feedback::validate_feedback(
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
    })
}
