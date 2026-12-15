use std::fs;
use std::time::{SystemTime, UNIX_EPOCH};

use fox_llm::{
    BoundedExecution, FallbackProvider, FlagValues, ReviewProvider, resolve_api_key_from_env,
    resolve_candidates,
};

use crate::config::{build_provider, resolve_required_config};
use crate::error::CliError;
use crate::{CmdOutcome, ReviewArgs, ok_json_string};

fn map_review_error(err: fox_review::ReviewError) -> CliError {
    match err {
        fox_review::ReviewError::Provider(provider_err) => {
            CliError::Provider(provider_err.to_string())
        }
        fox_review::ReviewError::SchemaClass { reason } => CliError::SchemaClass(reason),
        fox_review::ReviewError::Diff(diff_err) => CliError::GitDiff(diff_err.to_string()),
    }
}

/// RFC 3339 UTC timestamp for `generated_at` from the system clock.
/// The CLI is the caller-owned clock boundary (Todo 8 libraries
/// never read it); conversion is the standard civil-from-days form.
pub(crate) fn rfc3339_now() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format_rfc3339(secs)
}

fn format_rfc3339(secs_since_epoch: u64) -> String {
    let days = (secs_since_epoch / 86_400) as i64;
    let day_secs = secs_since_epoch % 86_400;
    let (hour, minute, second) = (day_secs / 3600, (day_secs % 3600) / 60, day_secs % 60);
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let mut year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    if month <= 2 {
        year += 1;
    }
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

/// `openfox review` (§14): resolve config (exit 2 naming the field),
/// build the ordered candidate list, run Todo 8 orchestration
/// through the fallback provider, emit validated IR JSON to stdout
/// (both modes) or to `--output`. Provider failures exit 3, schema
/// failures 4, diff failures 5 (Todo 8 error classes).
pub(crate) async fn run_review_cmd(args: &ReviewArgs) -> Result<CmdOutcome, CliError> {
    // Feedback is parsed first: a malformed feedback file is exit 4
    // before config/provider work (Todo 22 regeneration seam).
    let feedback = match &args.feedback {
        Some(path) => {
            let text = fs::read_to_string(path).map_err(|err| CliError::InputUnreadable {
                path: path.clone(),
                reason: err.to_string(),
            })?;
            Some(fox_schema::Feedback::parse(&text)?)
        }
        None => None,
    };
    let flags = FlagValues {
        provider: args.provider.clone(),
        model: args.model.clone(),
        base_url: args.base_url.clone(),
        ..FlagValues::default()
    };
    let config = resolve_required_config(flags, &args.repo)?;
    let mut bounds = BoundedExecution::from_config(&config, Vec::new());
    if let Some(key) = resolve_api_key_from_env(&config) {
        bounds.secrets.push(key);
    }
    let mut pool: Vec<String> = vec![config.provider.clone()];
    for name in &config.fallback.providers {
        if !pool.contains(name) {
            pool.push(name.clone());
        }
    }
    let pool_refs: Vec<&str> = pool.iter().map(String::as_str).collect();
    let candidate_names = resolve_candidates(&config, &pool_refs)
        .map_err(|err| CliError::InvalidArgs(err.to_string()))?;
    let mut candidates: Vec<(Box<dyn ReviewProvider>, String)> = Vec::new();
    for name in &candidate_names {
        candidates.push((build_provider(name, &config)?, config.model.clone()));
    }
    let provider = FallbackProvider::new(candidates, bounds.clone(), config.fallback.enabled);
    let repo_name = args.repository_name.clone().unwrap_or_else(|| {
        args.repo
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| "local".to_owned())
    });
    let input = fox_review::OrchestrationInput {
        repo: args.repo.clone(),
        base_ref: args.base.clone().unwrap_or_else(|| "HEAD~1".to_owned()),
        head_ref: args.head.clone().unwrap_or_else(|| "HEAD".to_owned()),
        model_id: config.model.clone(),
        generated_at: rfc3339_now(),
        generation: Some(args.generation),
        repository_id: args.repository_id,
        repository_owner: args.repository_owner.clone(),
        repository_name: repo_name.clone(),
        pull_request_number: args.pr_number,
        pull_request_url: args
            .pr_url
            .clone()
            .unwrap_or_else(|| format!("local://{repo_name}")),
        bounds,
        feedback,
    };
    let outcome = fox_review::run_review(&provider, &input)
        .await
        .map_err(map_review_error)?;
    let ir_json = serde_json::to_string(&outcome.review)
        .map_err(|err| CliError::General(format!("failed to serialize review IR: {err}")))?;
    Ok(match &args.output {
        Some(path) => {
            fs::write(path, &ir_json).map_err(|err| {
                CliError::General(format!(
                    "failed to write review output '{}': {err}",
                    path.display()
                ))
            })?;
            CmdOutcome {
                human: format!(
                    "wrote review {} to {}",
                    outcome.review.review_id,
                    path.display()
                ),
                json: ok_json_string(),
            }
        }
        None => CmdOutcome {
            human: ir_json.clone(),
            json: ir_json,
        },
    })
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc3339_conversion_matches_known_epochs() {
        assert_eq!(format_rfc3339(0), "1970-01-01T00:00:00Z");
        assert_eq!(format_rfc3339(1_767_225_600), "2026-01-01T00:00:00Z");
        assert_eq!(format_rfc3339(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(format_rfc3339(951_782_400 + 3661), "2000-02-29T01:01:01Z");
    }
}
