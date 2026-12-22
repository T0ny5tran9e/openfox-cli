//! `openfox github ...`: GitHub PR read/comment/feedback operations
//! backed by openfox-github. Tokens come from `GITHUB_TOKEN` only,
//! stay inside the client wrapper, and never reach output.

use std::fs;
use std::path::PathBuf;

use clap::Subcommand;

use openfox_github::{feedback_matches, format_artifact_comment, parse_feedback_comment};

use crate::CmdOutcome;
use crate::deploy_cmd::common::{github_client, map_github, parse_repo};
use crate::error::CliError;

#[derive(Debug, Clone, clap::Args)]
pub(crate) struct GithubArgs {
    #[command(subcommand)]
    pub(crate) command: GithubCommand,
}

#[derive(Debug, Clone, Subcommand)]
pub(crate) enum GithubCommand {
    /// Resolve a repository's immutable numeric id via the API.
    Repo(RepoArgs),
    /// Fetch one pull request's identity (and optionally its diff).
    Pr(PrArgs),
    /// Post or update the bot's artifact comment on a PR.
    Comment(CommentArgs),
    /// Fetch validated feedback from PR comments for a local review.
    Feedback(FeedbackFetchArgs),
}

#[derive(Debug, Clone, clap::Args)]
pub(crate) struct RepoArgs {
    /// Repository as owner/name.
    #[arg(long)]
    pub(crate) repo: String,
    /// GitHub API base URL (loopback stubs in tests).
    #[arg(long, default_value = "https://api.github.com")]
    pub(crate) github_base_url: String,
}

#[derive(Debug, Clone, clap::Args)]
pub(crate) struct PrArgs {
    /// Repository as owner/name.
    #[arg(long)]
    pub(crate) repo: String,
    /// Pull-request number.
    #[arg(long)]
    pub(crate) pr: u64,
    /// Also fetch the PR diff (`Accept: application/vnd.github.diff`).
    #[arg(long)]
    pub(crate) diff: bool,
    /// Write the PR diff to this file instead of printing it.
    #[arg(long, conflicts_with = "diff")]
    pub(crate) diff_output: Option<PathBuf>,
    /// GitHub API base URL (loopback stubs in tests).
    #[arg(long, default_value = "https://api.github.com")]
    pub(crate) github_base_url: String,
}

#[derive(Debug, Clone, clap::Args)]
pub(crate) struct CommentArgs {
    /// Repository as owner/name.
    #[arg(long)]
    pub(crate) repo: String,
    /// Pull-request number.
    #[arg(long)]
    pub(crate) pr: u64,
    /// Hosted artifact URL the comment links to.
    #[arg(long = "artifact-url")]
    pub(crate) artifact_url: String,
    /// Review IR JSON the artifact was rendered from (review_id/head_sha).
    #[arg(long)]
    pub(crate) review: PathBuf,
    /// Review generation for the comment. Default 1.
    #[arg(long)]
    pub(crate) generation: Option<u64>,
    /// GitHub API base URL (loopback stubs in tests).
    #[arg(long, default_value = "https://api.github.com")]
    pub(crate) github_base_url: String,
}

#[derive(Debug, Clone, clap::Args)]
pub(crate) struct FeedbackFetchArgs {
    /// Repository as owner/name.
    #[arg(long)]
    pub(crate) repo: String,
    /// Pull-request number.
    #[arg(long)]
    pub(crate) pr: u64,
    /// Local Review IR JSON the feedback must answer (id + head SHA).
    #[arg(long)]
    pub(crate) review: PathBuf,
    /// Write the feedback JSON to this file instead of stdout.
    #[arg(long)]
    pub(crate) output: Option<PathBuf>,
    /// GitHub API base URL (loopback stubs in tests).
    #[arg(long, default_value = "https://api.github.com")]
    pub(crate) github_base_url: String,
}

fn read_review(path: &PathBuf) -> Result<openfox_schema::Review, CliError> {
    let text = fs::read_to_string(path).map_err(|err| CliError::InputUnreadable {
        path: path.clone(),
        reason: err.to_string(),
    })?;
    Ok(openfox_schema::Review::parse(&text)?)
}

fn require_pr(pr: u64) -> Result<(), CliError> {
    if pr == 0 {
        return Err(CliError::InvalidArgs(
            "--pr must be a positive pull-request number".to_owned(),
        ));
    }
    Ok(())
}

pub(crate) async fn run_repo(args: &RepoArgs) -> Result<CmdOutcome, CliError> {
    let (owner, name) = parse_repo(&args.repo)?;
    let repo = github_client(&args.github_base_url)?
        .resolve_repository(&owner, &name)
        .await
        .map_err(map_github)?;
    Ok(CmdOutcome {
        human: format!(
            "repository_id: {}\nowner: {}\nname: {}\nfull_name: {}\nhtml_url: {}",
            repo.id, repo.owner, repo.name, repo.full_name, repo.html_url
        ),
        json: serde_json::json!({
            "status": "ok", "code": 0, "error": "success", "message": "resolved",
            "repository_id": repo.id,
            "owner": repo.owner,
            "name": repo.name,
            "full_name": repo.full_name,
            "html_url": repo.html_url,
        })
        .to_string(),
        exit_code: 0,
    })
}

pub(crate) async fn run_pr(args: &PrArgs) -> Result<CmdOutcome, CliError> {
    let (owner, name) = parse_repo(&args.repo)?;
    require_pr(args.pr)?;
    let client = github_client(&args.github_base_url)?;
    let pr = client
        .get_pull_request(&owner, &name, args.pr)
        .await
        .map_err(map_github)?;
    let mut human = format!(
        "pr_number: {}\npr_url: {}\nstate: {}\nbase_sha: {}\nhead_sha: {}\nbase_ref: {}\nhead_ref: {}\nauthor_association: {}",
        pr.number,
        pr.html_url,
        pr.state,
        pr.base_sha,
        pr.head_sha,
        pr.base_ref,
        pr.head_ref,
        pr.author_association
    );
    let mut value = serde_json::json!({
        "status": "ok", "code": 0, "error": "success", "message": "fetched",
        "repository_owner": owner,
        "repository_name": name,
        "pr_number": pr.number,
        "pr_url": pr.html_url,
        "state": pr.state,
        "base_sha": pr.base_sha,
        "head_sha": pr.head_sha,
        "base_ref": pr.base_ref,
        "head_ref": pr.head_ref,
        "author_association": pr.author_association,
    });
    if args.diff || args.diff_output.is_some() {
        let diff = client
            .get_pull_request_diff(&owner, &name, args.pr)
            .await
            .map_err(map_github)?;
        if let Some(path) = &args.diff_output {
            fs::write(path, &diff).map_err(|err| {
                CliError::General(format!(
                    "failed to write diff to '{}': {err}",
                    path.display()
                ))
            })?;
            human.push_str(&format!(
                "\ndiff: wrote {} ({} bytes)",
                path.display(),
                diff.len()
            ));
            value["diff_path"] = serde_json::Value::String(path.display().to_string());
            value["diff_bytes"] = serde_json::json!(diff.len());
        } else {
            human.push_str(&format!("\ndiff:\n{diff}"));
            value["diff"] = serde_json::Value::String(diff);
        }
    }
    Ok(CmdOutcome {
        human,
        json: value.to_string(),
        exit_code: 0,
    })
}

pub(crate) async fn run_comment(args: &CommentArgs) -> Result<CmdOutcome, CliError> {
    let (owner, name) = parse_repo(&args.repo)?;
    require_pr(args.pr)?;
    if args.generation == Some(0) {
        return Err(CliError::InvalidArgs(
            "--generation must be positive when given".to_owned(),
        ));
    }
    let url = args.artifact_url.trim();
    if url.is_empty() {
        return Err(CliError::InvalidArgs(
            "--artifact-url must be non-empty".to_owned(),
        ));
    }
    let review = read_review(&args.review)?;
    if review.pull_request.number != 0 && review.pull_request.number != args.pr {
        return Err(CliError::StaleSha(format!(
            "pull-request mismatch: --pr {} != review pull request {}",
            args.pr, review.pull_request.number
        )));
    }
    let generation = args.generation.unwrap_or(1);
    let body = format_artifact_comment(url, generation, &review.review_id, &review.head_sha);
    let comment = github_client(&args.github_base_url)?
        .upsert_review_comment(&owner, &name, args.pr, &body)
        .await
        .map_err(map_github)?;
    let action = if comment.created { "posted" } else { "updated" };
    Ok(CmdOutcome {
        human: format!("{action} {}", comment.html_url),
        json: serde_json::json!({
            "status": "ok", "code": 0, "error": "success", "message": "comment upserted",
            "comment_id": comment.id,
            "comment_url": comment.html_url,
            "comment_created": comment.created,
            "generation": generation,
            "review_id": review.review_id,
            "head_sha": review.head_sha,
            "pr_number": args.pr,
        })
        .to_string(),
        exit_code: 0,
    })
}

pub(crate) async fn run_feedback_fetch(args: &FeedbackFetchArgs) -> Result<CmdOutcome, CliError> {
    let (owner, name) = parse_repo(&args.repo)?;
    require_pr(args.pr)?;
    let review = read_review(&args.review)?;
    let comments = github_client(&args.github_base_url)?
        .list_issue_comments(&owner, &name, args.pr)
        .await
        .map_err(map_github)?;
    let mut parsed = Vec::new();
    for comment in &comments {
        match parse_feedback_comment(&comment.body) {
            Ok(Some(feedback)) => parsed.push(feedback),
            Ok(None) => {}
            Err(err) => return Err(map_github(err)),
        }
    }
    let matching: Vec<_> = parsed
        .iter()
        .filter(|f| feedback_matches(f, &review.review_id, &review.head_sha))
        .cloned()
        .collect();
    let Some(latest) = matching.last() else {
        if parsed.is_empty() {
            return Err(CliError::General(format!(
                "no feedback comment found on {owner}/{name} PR {}",
                args.pr
            )));
        }
        return Err(CliError::StaleSha(format!(
            "stale feedback: {} feedback comment(s) on {owner}/{name} PR {} do not match review {} head {}",
            parsed.len(),
            args.pr,
            review.review_id,
            review.head_sha
        )));
    };
    let serialized = serde_json::to_string_pretty(latest)
        .map_err(|err| CliError::General(format!("failed to serialize feedback: {err}")))?;
    if let Some(path) = &args.output {
        fs::write(path, format!("{serialized}\n")).map_err(|err| {
            CliError::General(format!(
                "failed to write feedback to '{}': {err}",
                path.display()
            ))
        })?;
        return Ok(CmdOutcome {
            human: format!(
                "wrote {} ({} feedback entries) for review {} head {}",
                path.display(),
                latest.feedback.len(),
                latest.review_id,
                latest.head_sha
            ),
            json: serde_json::json!({
                "status": "ok", "code": 0, "error": "success", "message": "feedback fetched",
                "output": path.display().to_string(),
                "review_id": latest.review_id,
                "head_sha": latest.head_sha,
                "repository_id": latest.repository_id,
                "pr_number": latest.pull_request_number,
                "feedback_entries": latest.feedback.len(),
            })
            .to_string(),
            exit_code: 0,
        });
    }
    Ok(CmdOutcome {
        human: serialized.clone(),
        json: serialized,
        exit_code: 0,
    })
}
