//! `openfox deploy reconcile`: tear down deployments of closed PRs.

use std::collections::BTreeSet;
use std::path::PathBuf;

use openfox_deploy::{DeployProvider, FileStore, RegistryStore, SurgeProvider};

use super::common::{contents_store, github_client, map_deploy, map_github, parse_repo};
use crate::CmdOutcome;
use crate::error::CliError;
use crate::review_cmd::rfc3339_now;

#[derive(Debug, Clone, clap::Args)]
pub(crate) struct ReconcileArgs {
    /// Repository as owner/name.
    #[arg(long)]
    pub(crate) repo: String,
    /// Closed PR numbers, comma-separated or repeated. Mutually
    /// exclusive in effect with `--all-closed` (which wins when set).
    #[arg(long = "closed-pr")]
    pub(crate) closed_pr: Vec<String>,
    /// Discover closed PRs from the GitHub API instead of `--closed-pr`.
    #[arg(long)]
    pub(crate) all_closed: bool,
    /// Numeric repository id. Default: resolved via the GitHub API
    /// (contents-store path) or taken from the registry records
    /// (file-store test seam).
    #[arg(long)]
    pub(crate) repository_id: Option<u64>,
    /// Surge executable spawned by openfox-deploy.
    #[arg(long, default_value = "surge")]
    pub(crate) surge_executable: PathBuf,
    /// TEST/LOCAL ONLY: registry FileStore path (see publish).
    #[arg(long)]
    pub(crate) registry_file: Option<PathBuf>,
    /// Default-branch ref the registry lives on (contents store).
    #[arg(long, default_value = "main")]
    pub(crate) registry_branch: String,
    /// GitHub API base URL (loopback stubs in tests).
    #[arg(long, default_value = "https://api.github.com")]
    pub(crate) github_base_url: String,
    /// Print the reconcile plan; spawn nothing, write nothing.
    #[arg(long)]
    pub(crate) dry_run: bool,
}

fn parse_closed_prs(values: &[String]) -> Result<Vec<u64>, CliError> {
    let mut out: Vec<u64> = Vec::new();
    for value in values {
        for part in value.split(',') {
            let part = part.trim();
            if part.is_empty() {
                continue;
            }
            let number: u64 = part.parse().map_err(|_| {
                CliError::InvalidArgs(format!("--closed-pr must be PR numbers, got '{part}'"))
            })?;
            if number == 0 {
                return Err(CliError::InvalidArgs(
                    "--closed-pr numbers must be positive".to_owned(),
                ));
            }
            if !out.contains(&number) {
                out.push(number);
            }
        }
    }
    Ok(out)
}

pub(crate) async fn run_reconcile(args: &ReconcileArgs) -> Result<CmdOutcome, CliError> {
    let (owner, name) = parse_repo(&args.repo)?;
    if args.repository_id == Some(0) {
        return Err(CliError::InvalidArgs(
            "--repository-id must be positive when given".to_owned(),
        ));
    }
    let explicit = parse_closed_prs(&args.closed_pr)?;
    if !args.all_closed && explicit.is_empty() {
        return Err(CliError::InvalidArgs(
            "deploy reconcile needs --closed-pr or --all-closed".to_owned(),
        ));
    }
    match &args.registry_file {
        Some(path) => {
            let provider = SurgeProvider::new(FileStore::new(path.clone()), &args.surge_executable)
                .with_require_token(!args.dry_run);
            let repo_ids = match args.repository_id {
                Some(id) => vec![id],
                None => {
                    let (records, _) = provider.store().load().await.map_err(map_deploy)?;
                    records
                        .iter()
                        .map(|r| r.repository_id)
                        .collect::<BTreeSet<_>>()
                        .into_iter()
                        .collect::<Vec<_>>()
                }
            };
            let pr_numbers = if args.all_closed {
                closed_from_api(args, &owner, &name).await?
            } else {
                explicit
            };
            reconcile_with(provider, &repo_ids, &pr_numbers, args.dry_run).await
        }
        None => {
            let client = github_client(&args.github_base_url)?;
            let repo_id = match args.repository_id {
                Some(id) => id,
                None => {
                    client
                        .resolve_repository(&owner, &name)
                        .await
                        .map_err(map_github)?
                        .id
                }
            };
            let pr_numbers = if args.all_closed {
                client
                    .list_pull_requests(&owner, &name, "closed")
                    .await
                    .map_err(map_github)?
                    .iter()
                    .map(|p| p.number)
                    .collect()
            } else {
                explicit
            };
            let store =
                contents_store(&owner, &name, &args.registry_branch, &args.github_base_url)?;
            let provider =
                SurgeProvider::new(store, &args.surge_executable).with_require_token(!args.dry_run);
            reconcile_with(provider, &[repo_id], &pr_numbers, args.dry_run).await
        }
    }
}

async fn closed_from_api(
    args: &ReconcileArgs,
    owner: &str,
    name: &str,
) -> Result<Vec<u64>, CliError> {
    let client = github_client(&args.github_base_url)?;
    let rows = client
        .list_pull_requests(owner, name, "closed")
        .await
        .map_err(map_github)?;
    Ok(rows.iter().map(|p| p.number).collect())
}

async fn reconcile_with<S: RegistryStore + Sync>(
    provider: SurgeProvider<S>,
    repo_ids: &[u64],
    pr_numbers: &[u64],
    dry_run: bool,
) -> Result<CmdOutcome, CliError> {
    let pairs: Vec<(u64, u64)> = repo_ids
        .iter()
        .flat_map(|id| pr_numbers.iter().map(move |n| (*id, *n)))
        .collect();
    if dry_run {
        let (records, _) = provider.store().load().await.map_err(map_deploy)?;
        let mut would_teardown: Vec<String> = Vec::new();
        let mut already_cleaned: Vec<String> = Vec::new();
        for record in &records {
            if !pairs.contains(&(record.repository_id, record.pr_number)) {
                continue;
            }
            if record.status == openfox_deploy::DeploymentStatus::Cleaned {
                already_cleaned.push(record.domain.clone());
            } else {
                would_teardown.push(record.domain.clone());
            }
        }
        let mut human = format!("reconcile plan (dry-run): closed_prs={pr_numbers:?}\n");
        for domain in &would_teardown {
            human.push_str(&format!("would tear down {domain}\n"));
        }
        for domain in &already_cleaned {
            human.push_str(&format!("already cleaned {domain}\n"));
        }
        human.push_str("no changes made; no surge spawned");
        return Ok(CmdOutcome {
            human,
            json: serde_json::json!({
                "status": "ok", "code": 0, "error": "success",
                "message": "dry-run: no changes made",
                "dry_run": true,
                "closed_prs": pr_numbers,
                "would_teardown": would_teardown,
                "already_cleaned": already_cleaned,
                "torn_down": [],
                "failed": [],
            })
            .to_string(),
            exit_code: 0,
        });
    }
    let report = provider
        .reconcile(&pairs, &rfc3339_now())
        .await
        .map_err(map_deploy)?;
    let mut human = String::new();
    for domain in &report.torn_down {
        human.push_str(&format!("tore down {domain}\n"));
    }
    for domain in &report.already_cleaned {
        human.push_str(&format!("already cleaned {domain}\n"));
    }
    for domain in &report.failed {
        human.push_str(&format!("failed {domain}\n"));
    }
    if human.is_empty() {
        human.push_str("no deployments for closed PRs");
    }
    Ok(CmdOutcome {
        human: human.trim_end_matches('\n').to_owned(),
        json: serde_json::json!({
            "status": "ok", "code": 0, "error": "success",
            "message": "reconciled",
            "dry_run": false,
            "closed_prs": pr_numbers,
            "torn_down": report.torn_down,
            "already_cleaned": report.already_cleaned,
            "failed": report.failed,
        })
        .to_string(),
        exit_code: 0,
    })
}
