//! `openfox deploy publish`: Review IR identity checks -> openfox-deploy
//! publish (registry + Surge spawn) -> artifact PR comment upsert.

use std::fs;
use std::path::PathBuf;

use openfox_deploy::{DeployProvider, FileStore, PublishRequest, RegistryStore, SurgeProvider};

use super::common::{
    contents_store, github_client, map_deploy, map_github, parse_repo, surge_base_domain,
};
use crate::CmdOutcome;
use crate::error::CliError;
use crate::review_cmd::rfc3339_now;

#[derive(Debug, Clone, clap::Args)]
pub(crate) struct PublishArgs {
    /// Path to the rendered review HTML (the artifact to publish).
    #[arg(long)]
    pub(crate) input: PathBuf,
    /// Path to the Review IR JSON the HTML was rendered from.
    #[arg(long)]
    pub(crate) review: PathBuf,
    /// Repository as owner/name (cross-checked against the IR).
    #[arg(long)]
    pub(crate) repo: String,
    /// Pull-request number (cross-checked against the IR).
    #[arg(long)]
    pub(crate) pr: u64,
    /// Review generation for the PR comment. Default: next after the
    /// registry records for (repository, PR, head_sha).
    #[arg(long)]
    pub(crate) generation: Option<u64>,
    /// Expected PR head SHA (e.g. from the workflow_run event).
    /// Mismatch against the IR is stale (exit 8), nothing published.
    #[arg(long)]
    pub(crate) expected_head_sha: Option<String>,
    /// Numeric repository id trusted by the caller. Wins over the IR
    /// value and the API lookup; local-default reviews stamp id 0, so
    /// a job that already resolved the id (e.g. via `github repo`)
    /// passes it here instead of spending an API call - including
    /// under `--dry-run`.
    #[arg(long)]
    pub(crate) repository_id: Option<u64>,
    /// Surge executable spawned by openfox-deploy. Workflows install the
    /// pinned surge@0.59.0 via pnpm and pass its binary path here.
    #[arg(long, default_value = "surge")]
    pub(crate) surge_executable: PathBuf,
    /// TEST/LOCAL ONLY: registry FileStore path instead of the
    /// contents API. Trusted workflows never pass this.
    #[arg(long)]
    pub(crate) registry_file: Option<PathBuf>,
    /// Default-branch ref the registry lives on (contents store).
    #[arg(long, default_value = "main")]
    pub(crate) registry_branch: String,
    /// GitHub API base URL (loopback stubs in tests).
    #[arg(long, default_value = "https://api.github.com")]
    pub(crate) github_base_url: String,
    /// Print the publish plan; spawn nothing, write nothing.
    #[arg(long)]
    pub(crate) dry_run: bool,
}

pub(crate) async fn run_publish(args: &PublishArgs) -> Result<CmdOutcome, CliError> {
    let (owner, name) = parse_repo(&args.repo)?;
    if args.pr == 0 {
        return Err(CliError::InvalidArgs(
            "--pr must be a positive pull-request number".to_owned(),
        ));
    }
    if args.generation == Some(0) {
        return Err(CliError::InvalidArgs(
            "--generation must be positive when given".to_owned(),
        ));
    }
    let text = fs::read_to_string(&args.review).map_err(|err| CliError::InputUnreadable {
        path: args.review.clone(),
        reason: err.to_string(),
    })?;
    let review = openfox_schema::Review::parse(&text)?;
    // Identity cross-checks: the IR is the generation-time record, the
    // flags are the trusted job's current view. Any disagreement between
    // *stamped remote* identity and the flags is a stale artifact for
    // this invocation (exit 8), never a guess. A local-default review
    // (owner "local", PR number 0) carries no remote identity to
    // disagree with: the flags (and API resolution below) supply it.
    if review.repository.owner != "local"
        && (review.repository.owner != owner || review.repository.name != name)
    {
        return Err(CliError::StaleSha(format!(
            "repository mismatch: --repo {owner}/{name} != review repository {}/{}",
            review.repository.owner, review.repository.name
        )));
    }
    if review.pull_request.number != 0 && review.pull_request.number != args.pr {
        return Err(CliError::StaleSha(format!(
            "pull-request mismatch: --pr {} != review pull request {}",
            args.pr, review.pull_request.number
        )));
    }
    if let Some(expected) = &args.expected_head_sha
        && expected.trim() != review.head_sha
    {
        return Err(CliError::StaleSha(format!(
            "head_sha mismatch: --expected-head-sha {expected} != review head_sha {}",
            review.head_sha
        )));
    }
    if args.repository_id == Some(0) {
        return Err(CliError::InvalidArgs(
            "--repository-id must be positive when given".to_owned(),
        ));
    }
    // The Surge base domain comes only from the environment (fail
    // closed, no default) and is resolved before any repository-id API
    // call so a misconfigured job fails before spending a request.
    let surge_base_domain = surge_base_domain()?;
    // Trusted repository name for the minted domain: the IR name for a
    // stamped remote review (cross-checked above), else the parsed
    // --repo name. The API path below overrides with the canonical
    // name returned by GitHub; flag/IR ids never trigger an API call
    // just to canonicalize the name.
    let trusted_name = if review.repository.owner != "local" {
        review.repository.name.clone()
    } else {
        name.clone()
    };
    let (repository_id, repository_name) = if let Some(id) = args.repository_id {
        (id, trusted_name)
    } else if review.repository.id != 0 {
        (review.repository.id, trusted_name)
    } else {
        let repo = github_client(&args.github_base_url)?
            .resolve_repository(&owner, &name)
            .await
            .map_err(map_github)?;
        (repo.id, repo.name)
    };
    // Fail on an unslugifiable repository name before provider/store
    // construction and any registry load; the provider re-validates.
    openfox_deploy::repository_slug(&repository_name).map_err(map_deploy)?;
    let request = PublishRequest {
        artifact_path: args.input.clone(),
        repository_id,
        repository_name,
        pr_number: args.pr,
        review_id: review.review_id.clone(),
        head_sha: review.head_sha.clone(),
        now: rfc3339_now(),
    };
    match &args.registry_file {
        Some(path) => {
            let provider = SurgeProvider::new(FileStore::new(path.clone()), &args.surge_executable)
                .with_require_token(!args.dry_run)
                .with_base_domain(surge_base_domain.clone());
            publish_with(provider, args, &owner, &name, &request).await
        }
        None => {
            let store =
                contents_store(&owner, &name, &args.registry_branch, &args.github_base_url)?;
            let provider = SurgeProvider::new(store, &args.surge_executable)
                .with_require_token(!args.dry_run)
                .with_base_domain(surge_base_domain.clone());
            publish_with(provider, args, &owner, &name, &request).await
        }
    }
}

async fn publish_with<S: RegistryStore + Sync>(
    provider: SurgeProvider<S>,
    args: &PublishArgs,
    owner: &str,
    name: &str,
    request: &PublishRequest,
) -> Result<CmdOutcome, CliError> {
    let generation = match args.generation {
        Some(g) => g,
        None => {
            let (records, _) = provider.store().load().await.map_err(map_deploy)?;
            let prior = records
                .iter()
                .filter(|r| {
                    r.repository_id == request.repository_id
                        && r.pr_number == request.pr_number
                        && r.head_sha == request.head_sha
                })
                .count() as u64;
            prior + 1
        }
    };
    if args.dry_run {
        let plan = provider.dry_run(request).map_err(map_deploy)?;
        let url = format!("https://{}", plan.domain);
        return Ok(CmdOutcome {
            human: format!("{plan}\ngeneration: {generation}"),
            json: serde_json::json!({
                "status": "ok", "code": 0, "error": "success",
                "message": "dry-run: no changes made",
                "dry_run": true,
                "domain": plan.domain,
                "deployment_id": plan.deployment_id,
                "generation": generation,
                "review_id": plan.review_id,
                "head_sha": plan.head_sha,
                "url": url,
            })
            .to_string(),
            exit_code: 0,
        });
    }
    let record = provider.publish(request).await.map_err(map_deploy)?;
    let url = format!("https://{}", record.domain);
    let body = openfox_github::format_artifact_comment(
        &url,
        generation,
        &record.review_id,
        &record.head_sha,
    );
    let comment = github_client(&args.github_base_url)?
        .upsert_review_comment(owner, name, request.pr_number, &body)
        .await
        .map_err(map_github)?;
    let action = if comment.created { "posted" } else { "updated" };
    Ok(CmdOutcome {
        human: format!(
            "published {url}\ndomain: {}\ndeployment_id: {}\ngeneration: {generation}\nreview_id: {}\nhead_sha: {}\nregistry: {} updated\ncomment: {action} {}",
            record.domain,
            record.deployment_id,
            record.review_id,
            record.head_sha,
            openfox_deploy::REGISTRY_PATH,
            comment.html_url,
        ),
        json: serde_json::json!({
            "status": "ok", "code": 0, "error": "success",
            "message": "published",
            "dry_run": false,
            "domain": record.domain,
            "deployment_id": record.deployment_id,
            "generation": generation,
            "review_id": record.review_id,
            "head_sha": record.head_sha,
            "url": url,
            "comment_url": comment.html_url,
            "comment_created": comment.created,
        })
        .to_string(),
        exit_code: 0,
    })
}
