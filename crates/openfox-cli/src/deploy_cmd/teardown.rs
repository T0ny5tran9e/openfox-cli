//! `openfox deploy teardown`: registry-identity-only removal
//! (foreign/mismatched identities refused before any spawn).

use std::path::PathBuf;

use openfox_deploy::{
    DeployError, DeployProvider, DeploymentIdentity, DeploymentStatus, FileStore, RegistryStore,
    SurgeProvider,
};

use super::common::{contents_store, github_client, map_deploy, map_github, parse_repo};
use crate::CmdOutcome;
use crate::error::CliError;
use crate::review_cmd::rfc3339_now;

#[derive(Debug, Clone, clap::Args)]
pub(crate) struct TeardownArgs {
    /// Repository as owner/name.
    #[arg(long)]
    pub(crate) repo: String,
    /// Pull-request number the deployment belongs to.
    #[arg(long)]
    pub(crate) pr: u64,
    /// Deployment id (the registry label minted at publish).
    #[arg(long, alias = "deployment")]
    pub(crate) deployment_id: String,
    /// Exact recorded Surge domain.
    #[arg(long)]
    pub(crate) domain: String,
    /// Numeric repository id. Default: resolved via the GitHub API
    /// (contents-store path) or taken from the registry record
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
    /// Print the teardown plan; spawn nothing, write nothing.
    #[arg(long)]
    pub(crate) dry_run: bool,
}

pub(crate) async fn run_teardown(args: &TeardownArgs) -> Result<CmdOutcome, CliError> {
    let (owner, name) = parse_repo(&args.repo)?;
    if args.pr == 0 {
        return Err(CliError::InvalidArgs(
            "--pr must be a positive pull-request number".to_owned(),
        ));
    }
    // Numeric repository id: explicit flag wins; the contents-store
    // (production) path resolves it via the API so the registry check
    // in teardown_with is meaningful; the file-store test seam falls
    // back to the registry record's own id.
    let repository_id = match args.repository_id {
        Some(id) if id != 0 => Some(id),
        Some(_) => {
            return Err(CliError::InvalidArgs(
                "--repository-id must be positive when given".to_owned(),
            ));
        }
        None if args.registry_file.is_none() => Some(
            github_client(&args.github_base_url)?
                .resolve_repository(&owner, &name)
                .await
                .map_err(map_github)?
                .id,
        ),
        None => None,
    };
    match &args.registry_file {
        Some(path) => {
            let provider = SurgeProvider::new(FileStore::new(path.clone()), &args.surge_executable)
                .with_require_token(!args.dry_run);
            teardown_with(provider, args, repository_id).await
        }
        None => {
            let store =
                contents_store(&owner, &name, &args.registry_branch, &args.github_base_url)?;
            let provider =
                SurgeProvider::new(store, &args.surge_executable).with_require_token(!args.dry_run);
            teardown_with(provider, args, repository_id).await
        }
    }
}

async fn teardown_with<S: RegistryStore + Sync>(
    provider: SurgeProvider<S>,
    args: &TeardownArgs,
    repository_id: Option<u64>,
) -> Result<CmdOutcome, CliError> {
    let (records, _) = provider.store().load().await.map_err(map_deploy)?;
    let deployment_id = args.deployment_id.trim();
    let Some(record) = records.iter().find(|r| r.deployment_id == deployment_id) else {
        return Err(map_deploy(DeployError::UnknownDeployment {
            deployment_id: deployment_id.to_owned(),
        }));
    };
    let effective_id = repository_id.unwrap_or(record.repository_id);
    if effective_id != record.repository_id
        || args.pr != record.pr_number
        || args.domain.trim() != record.domain
    {
        return Err(map_deploy(DeployError::ForeignDeployment {
            reason: format!(
                "deployment {} belongs to repo {} PR {} domain {}, not repo {} PR {} domain {}",
                record.deployment_id,
                record.repository_id,
                record.pr_number,
                record.domain,
                effective_id,
                args.pr,
                args.domain.trim(),
            ),
        }));
    }
    let status = record.status;
    if args.dry_run {
        let cleaned_note = if status == DeploymentStatus::Cleaned {
            "\nstatus: already cleaned; teardown would be a no-op"
        } else {
            ""
        };
        return Ok(CmdOutcome {
            human: format!(
                "teardown plan (dry-run):\ndomain: {}\ndeployment_id: {}\nrepository_id: {}\npr_number: {}\nstatus: {status:?}\nwould run `surge <domain> teardown` and mark the registry record cleaned{cleaned_note}\nno changes made; no token printed",
                record.domain, record.deployment_id, record.repository_id, record.pr_number,
            ),
            json: serde_json::json!({
                "status": "ok", "code": 0, "error": "success",
                "message": "dry-run: no changes made",
                "dry_run": true,
                "domain": record.domain,
                "deployment_id": record.deployment_id,
                "repository_id": record.repository_id,
                "pr_number": record.pr_number,
            })
            .to_string(),
            exit_code: 0,
        });
    }
    let identity = DeploymentIdentity {
        repository_id: effective_id,
        pr_number: args.pr,
        deployment_id: deployment_id.to_owned(),
        domain: args.domain.trim().to_owned(),
    };
    provider
        .teardown(&identity, &rfc3339_now())
        .await
        .map_err(map_deploy)?;
    let message = if status == DeploymentStatus::Cleaned {
        format!(
            "already cleaned: {} ({deployment_id}); no-op",
            record.domain
        )
    } else {
        format!("tore down {} ({deployment_id})", record.domain)
    };
    Ok(CmdOutcome {
        human: message.clone(),
        json: serde_json::json!({
            "status": "ok", "code": 0, "error": "success",
            "message": message,
            "dry_run": false,
            "domain": record.domain,
            "deployment_id": record.deployment_id,
            "repository_id": record.repository_id,
            "pr_number": record.pr_number,
        })
        .to_string(),
        exit_code: 0,
    })
}
