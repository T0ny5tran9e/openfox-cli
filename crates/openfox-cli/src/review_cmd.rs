use std::fs;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use openfox_agent::config_file::load_project_config;
use openfox_agent::{
    BoundedExecution, FallbackProvider, FlagValues, ReviewProvider, resolve_api_key_from_env,
    resolve_candidates,
};

use crate::config::{
    build_provider, effective_project_config_path, resolve_required_config, user_config_path,
};
use crate::error::CliError;
use crate::posting::{self, FindingsLocation, PostRequest, SummaryLocation};
use crate::{CmdOutcome, ReviewArgs, degraded_json_string, is_degraded, ok_json_string};
use openfox_forge::Forge;

fn map_review_error(err: openfox_review::ReviewError) -> CliError {
    match err {
        openfox_review::ReviewError::Provider(provider_err) => {
            CliError::Provider(provider_err.to_string())
        }
        openfox_review::ReviewError::SchemaClass { reason } => CliError::SchemaClass(reason),
        openfox_review::ReviewError::Diff(diff_err) => CliError::GitDiff(diff_err.to_string()),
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

fn is_pr_fork() -> bool {
    std::env::var("OPENFOX_PR_IS_FORK")
        .ok()
        .map(|v| {
            let v = v.trim().to_ascii_lowercase();
            v == "1" || v == "true" || v == "yes"
        })
        .unwrap_or(false)
}

fn env_trimmed(name: &str) -> Option<String> {
    std::env::var(name).ok().and_then(|v| {
        let t = v.trim().to_owned();
        if t.is_empty() { None } else { Some(t) }
    })
}

fn fork_skip_outcome() -> CmdOutcome {
    let notice = "## OpenFox review skipped\n\nFork PR detected and `OPENFOX_LLM_API_KEY` is absent. No provider calls were made (exit 0).\nTo enable fork reviews, use the documented opt-in `pull_request_target` variant with base-ref checkout only (never execute PR-head code).\n";
    // Best-effort job summary notice.
    if let Some(path) = env_trimmed("GITHUB_STEP_SUMMARY") {
        let _ = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .and_then(|mut f| std::io::Write::write_all(&mut f, notice.as_bytes()));
    }
    eprintln!(
        "openfox: fork PR + absent OPENFOX_LLM_API_KEY -> deterministic skip (exit 0, no provider calls)"
    );
    CmdOutcome {
        human: "skipped: fork PR without OPENFOX_LLM_API_KEY (no provider calls)".to_owned(),
        json: serde_json::json!({
            "status":"ok","code":0,"error":"success","message":"fork PR skipped (no provider calls)","skipped":true,"reason":"fork_missing_llm_key"
        }).to_string(),
        exit_code: 0,
    }
}

fn resolve_forge_token(forge_kind: &str) -> Result<String, CliError> {
    let candidates: &[&str] = match forge_kind {
        "github" => &["GITHUB_TOKEN", "GH_TOKEN"],
        "gitea" | "forgejo" => &["FORGEJO_TOKEN", "GITEA_TOKEN", "GITHUB_TOKEN"],
        "gitlab" => &["GITLAB_TOKEN"],
        "bitbucket" => &["BITBUCKET_TOKEN"],
        "azure" => &["AZURE_DEVOPS_TOKEN", "SYSTEM_ACCESSTOKEN"],
        _ => &["GITHUB_TOKEN"],
    };
    for name in candidates {
        if let Some(v) = env_trimmed(name) {
            return Ok(v);
        }
    }
    Err(CliError::InvalidArgs(format!(
        "forge '{}' requires an env token (tried: {})",
        forge_kind,
        candidates.join(", ")
    )))
}

fn resolve_forge_base_url(forge_kind: &str) -> String {
    if let Some(v) = env_trimmed("OPENFOX_FORGE_API_BASE") {
        return v;
    }
    match forge_kind {
        "github" => "https://api.github.com".to_owned(),
        "gitea" | "forgejo" => {
            env_trimmed("GITHUB_API_URL").unwrap_or_else(|| "https://api.github.com".to_owned())
        }
        _ => "https://api.github.com".to_owned(),
    }
}

fn build_forge(kind: &str) -> Result<openfox_forge::github::GithubForge, CliError> {
    match kind {
        "github" | "gitea" | "forgejo" => {
            let token = resolve_forge_token(kind)?;
            let base = resolve_forge_base_url(kind);
            openfox_forge::github::GithubForge::new(token, base)
                .map_err(|e| CliError::InvalidArgs(format!("forge client: {e}")))
        }
        other => Err(CliError::InvalidArgs(format!(
            "unsupported --forge kind '{other}': expected github, gitea, or forgejo"
        ))),
    }
}

/// `openfox review` (§14): resolve config (exit 2 naming the field),
/// build the ordered candidate list, run Todo 8 orchestration
/// through the fallback provider, emit validated IR JSON to stdout
/// (both modes) or to `--output`. Provider failures exit 3, schema
/// failures 4, diff failures 5 (Todo 8 error classes).
pub(crate) async fn run_review_cmd(
    args: &ReviewArgs,
    segments_default: bool,
    only_segment: Option<&str>,
) -> Result<CmdOutcome, CliError> {
    // Usage conflict first: exit 2 must not be masked by feedback
    // (exit 4) or later config/provider errors.
    if args.project_positional.is_some() && args.repo != Path::new(".") {
        return Err(CliError::InvalidArgs(
            "positional PROJECT conflicts with --repo/--project: pass only one".to_owned(),
        ));
    }
    // Preview: zero LLM calls, no provider config required. (Todo 25 / GAP-11)
    if args.preview {
        let repo = args
            .project_positional
            .clone()
            .unwrap_or_else(|| args.repo.clone());
        let base_ref = args.base.clone().unwrap_or_else(|| "HEAD~1".to_owned());
        let head_ref = args.head.clone().unwrap_or_else(|| "HEAD".to_owned());
        let snapshot = openfox_diff::acquire(&repo, &base_ref, &head_ref)
            .map_err(|e| CliError::GitDiff(e.to_string()))?;
        let manifest = openfox_review::preview::build_preview_manifest(&snapshot);
        let json = serde_json::json!({
            "status":"ok","code":0,"error":"success","message":"ok",
            "preview": true,
            "provider_calls": 0,
            "base_sha": snapshot.base_sha,
            "head_sha": snapshot.head_sha,
            "coverage_manifest": manifest,
        });
        let human = format!("preview: {} files (provider_calls=0)", manifest.files.len());
        return Ok(CmdOutcome {
            human,
            json: json.to_string(),
            exit_code: 0,
        });
    }
    // FORK RULE (ADR-0034 / Todo 11): fork PRs get no repo secrets, so
    // OPENFOX_LLM_API_KEY is absent. Skip deterministically: exit 0,
    // zero provider calls, job-summary notice.
    if is_pr_fork() && env_trimmed("OPENFOX_LLM_API_KEY").is_none() {
        return Ok(fork_skip_outcome());
    }
    // Feedback is parsed before config/provider work: a malformed
    // feedback file is exit 4 (Todo 22 regeneration seam).
    let feedback = match &args.feedback {
        Some(path) => {
            let text = fs::read_to_string(path).map_err(|err| CliError::InputUnreadable {
                path: path.clone(),
                reason: err.to_string(),
            })?;
            Some(openfox_schema::Feedback::parse(&text)?)
        }
        None => None,
    };
    // Deep effort is research-preview gated (ADR-0035 / Todo 14): fail closed
    // before provider resolution so no LLM call happens.
    let gate_repo = args
        .project_positional
        .clone()
        .unwrap_or_else(|| args.repo.clone());
    let gate_cfg_path = gate_repo.join(".openfox/config.toml");
    let gate_cfg = openfox_agent::config_file::load_project_config(
        if gate_cfg_path.exists() {
            Some(gate_cfg_path.as_path())
        } else {
            None
        },
        None,
    )
    .map_err(|e| CliError::InvalidArgs(e.to_string()))?;
    if gate_cfg.review.effort == openfox_schema::EffortMode::Deep && !gate_cfg.ci.research_preview {
        return Err(CliError::InvalidArgs(
            "effort mode 'deep' requires [ci] research_preview=true (research_preview gate)"
                .to_owned(),
        ));
    }
    let flags = FlagValues {
        provider: if args.opencode {
            Some("opencode".to_owned())
        } else {
            args.agent.clone().or_else(|| args.provider.clone())
        },
        model: args.model.clone(),
        base_url: args.base_url.clone(),
        ..FlagValues::default()
    };
    let repo = args
        .project_positional
        .clone()
        .unwrap_or_else(|| args.repo.clone());
    let config = resolve_required_config(flags, &repo)?;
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
        candidates.push((build_provider(name, &config, &repo)?, config.model.clone()));
    }
    let provider = FallbackProvider::new(candidates, bounds.clone(), config.fallback.enabled);
    let repo_name = args.repository_name.clone().unwrap_or_else(|| {
        repo.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| "local".to_owned())
    });
    let project_cfg_path = repo.join(".openfox/config.toml");
    let project_cfg = openfox_agent::config_file::load_project_config(
        if project_cfg_path.exists() {
            Some(project_cfg_path.as_path())
        } else {
            None
        },
        None,
    )
    .map_err(|e| CliError::InvalidArgs(e.to_string()))?;
    let effort_requested = project_cfg.review.effort;
    let research_preview = project_cfg.ci.research_preview;
    let auto_churn_lines = project_cfg.graph.effort_auto_churn_lines as usize;
    let sensitive_boost = project_cfg.graph.blast_sensitive_boost;
    if effort_requested == openfox_schema::EffortMode::Deep && !research_preview {
        return Err(CliError::InvalidArgs(
            "effort mode 'deep' requires [ci] research_preview=true (research_preview gate)"
                .to_owned(),
        ));
    }
    let input = openfox_review::OrchestrationInput {
        repo: repo.clone(),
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
        linked_specs: Vec::new(),
        emit_no_spec_gap: false,
        blast_radius: None,
        effort: None,
        effort_requested,
        research_preview,
        auto_churn_lines,
        sensitive_boost,
        graph_context: None,
    };
    let output_path = match &args.output {
        Some(path) => Some(path.clone()),
        None if segments_default => Some(repo.join(".openfox").join("review.json")),
        None => None,
    };
    if let Some(path) = &output_path
        && path.exists()
        && !args.force
    {
        return Err(CliError::General(format!(
            "refusing to overwrite existing '{}' (pass --force)",
            path.display()
        )));
    }
    // Forge wiring (Todo 11): build client early so we can stale-check before posting.
    let forge_client = match args.forge.as_deref() {
        Some(kind) => Some(build_forge(kind)?),
        None => None,
    };
    let forge_repo = openfox_forge::RepoRef {
        owner: args.repository_owner.clone(),
        name: repo_name.clone(),
    };
    let expected_head_sha = args
        .expected_head_sha
        .clone()
        .or_else(|| env_trimmed("OPENFOX_EXPECTED_HEAD_SHA"));

    // Stale-head guard (ADR-0034 / Todo 11): compare before any POST. Exit 8, zero POSTs.
    let forge_meta = if let Some(forge) = forge_client.as_ref() {
        let meta = forge
            .get_pr_meta(&forge_repo, args.pr_number)
            .await
            .map_err(|e| CliError::GitHub(e.to_string()))?;
        if let Some(expected) = expected_head_sha.as_deref()
            && meta.head_sha != expected
        {
            return Err(CliError::StaleSha(format!(
                "expected head SHA {expected} but PR head is {} (stale; zero POSTs)",
                meta.head_sha
            )));
        }
        Some(meta)
    } else {
        None
    };

    let outcome = openfox_review::run_review(&provider, &input)
        .await
        .map_err(map_review_error)?;
    let snapshot = outcome.snapshot.clone();
    let mut review = outcome.review;
    // ADR-0032: when forge is used, stamp identity/head from forge API response.
    if let Some(meta) = forge_meta.as_ref() {
        review.head_sha = meta.head_sha.clone();
        review.base_sha = meta.base_sha.clone();
    }
    if let Some(id) = only_segment {
        let Some(segment) = review.segments.iter().find(|c| c.id == id).cloned() else {
            return Err(CliError::InvalidArgs(format!(
                "segment '{id}' not found in generated review"
            )));
        };
        let keep: std::collections::BTreeSet<&str> =
            segment.finding_ids.iter().map(String::as_str).collect();
        review.findings.retain(|f| keep.contains(f.id.as_str()));
        let files: std::collections::BTreeSet<&str> =
            segment.file_paths.iter().map(String::as_str).collect();
        review.files.retain(|f| files.contains(f.path.as_str()));
        review.segments = vec![segment];
        review
            .validate()
            .map_err(|err| CliError::SchemaClass(err.to_string()))?;
    }

    // Posting/gate config (ADR-0034, plan Todo 7). Missing/invalid config
    // is exit 2 (load_project_config uses ConfigError).
    let project_cfg = load_project_config(
        Some(&effective_project_config_path(&repo)),
        user_config_path().as_deref(),
    )
    .map_err(|e| CliError::InvalidArgs(e.to_string()))?;
    let summary_location = SummaryLocation::parse(project_cfg.review.summary_location.as_deref())
        .map_err(CliError::InvalidArgs)?;
    let findings_location =
        FindingsLocation::parse(project_cfg.review.findings_location.as_deref())
            .map_err(CliError::InvalidArgs)?;
    let policy = openfox_review::policy::ReviewPolicy::from(&project_cfg.review);
    let routed = openfox_review::policy::route_findings(&review.findings, &policy);
    let emitted_findings: Vec<openfox_schema::Finding> = routed
        .inline
        .iter()
        .chain(routed.summary_only.iter())
        .cloned()
        .collect();
    let demoted_count = routed.summary_only.len();
    let gate = posting::evaluate_gate(
        &emitted_findings,
        args.gate,
        project_cfg.ci.gate_min_severity,
    );
    let post_req = PostRequest {
        summary_location,
        findings_location,
        gate: gate.clone(),
        review: &review,
        routed_findings: &emitted_findings,
        demoted_count,
        repo: if forge_client.is_some() {
            Some(forge_repo.clone())
        } else {
            None
        },
        pr_number: if forge_client.is_some() {
            Some(args.pr_number)
        } else {
            None
        },
        step_summary_path: None,
        github_output_path: None,
    };
    let posted = posting::apply_posting(&post_req, forge_client.as_ref())
        .await
        .map_err(|e| CliError::GitHub(e.to_string()))?;

    let redactor = match &args.redact_config {
        Some(path) => Some(crate::redact::Redactor::from_path(path)?),
        None => None,
    };
    let mut review_value = serde_json::to_value(&review)
        .map_err(|err| CliError::General(format!("failed to serialize review IR: {err}")))?;
    if let Some(redactor) = &redactor {
        redactor.redact_json_value(&mut review_value);
    }
    let ir_json = serde_json::to_string(&review_value)
        .map_err(|err| CliError::General(format!("failed to serialize review IR: {err}")))?;
    let degraded = is_degraded(&review.quality);
    // ADR-0034: gate failure wins over exit 6; degraded below threshold stays 6.
    let exit_code = posting::exit_code_for(gate.failed, degraded);
    // Cost transparency (Todo 25d): toggle [review] show_run_cost default false.
    let cost = if project_cfg.review.show_run_cost {
        let calls: u32 = if outcome.provider_response.is_some() {
            1
        } else {
            0
        };
        let (model, prompt_toks, completion_toks, total_toks) = outcome
            .provider_response
            .as_ref()
            .map(|r| {
                let usage = r.token_usage;
                let pt = usage.map(|u| u.prompt_tokens).unwrap_or(0);
                let ct = usage.map(|u| u.completion_tokens).unwrap_or(0);
                let tt = usage.map(|u| u.total_tokens).unwrap_or(pt + ct);
                (
                    r.model_id.clone().unwrap_or_else(|| r.provider_id.clone()),
                    pt,
                    ct,
                    tt,
                )
            })
            .unwrap_or_else(|| (config.model.clone(), 0, 0, 0));
        let est_usd = openfox_agent::estimate_cost_usd(&model, prompt_toks, completion_toks);
        Some(serde_json::json!({
            "model": model,
            "calls": calls,
            "tokens": {"prompt": prompt_toks, "completion": completion_toks, "total": total_toks},
            "est_usd": est_usd,
        }))
    } else {
        None
    };
    let json = if output_path.is_some() {
        let mut v: serde_json::Value = serde_json::from_str(&if degraded {
            degraded_json_string(&review.quality)
        } else {
            ok_json_string()
        })
        .unwrap_or_else(
            |_| serde_json::json!({"status":"ok","code":0,"error":"success","message":"ok"}),
        );
        v["posted"] = serde_json::to_value(&posted).unwrap_or(serde_json::json!({}));
        if let Some(cost) = &cost {
            v["cost"] = cost.clone();
        }
        // keep status/code/message consistent with actual exit when gate wins
        if gate.failed {
            v["status"] = serde_json::json!("error");
            v["code"] = serde_json::json!(1);
            v["error"] = serde_json::json!("gate_failed");
            v["message"] = serde_json::json!("gate threshold met");
        }
        v.to_string()
    } else {
        // stdout review --json stays RAW IR (no outcome keys)
        ir_json.clone()
    };
    Ok(match output_path {
        Some(path) => {
            if path.exists() && !args.force {
                return Err(CliError::General(format!(
                    "refusing to overwrite existing '{}' (pass --force)",
                    path.display()
                )));
            }
            if let Some(parent) = path.parent() {
                let _ = fs::create_dir_all(parent);
            }
            // diff.json sidecar next to the review output: a regenerable
            // cache for `render` (decision D4), never required — the
            // diff embedded in the HTML is the source of truth. A write
            // failure is a diff-class error (exit 5), not best-effort.
            let sidecar = path.with_file_name("diff.json");
            let mut sidecar_value = serde_json::to_value(&snapshot).map_err(|err| {
                CliError::GitDiff(format!("failed to serialize diff snapshot: {err}"))
            })?;
            if let Some(redactor) = &redactor {
                redactor.redact_json_value(&mut sidecar_value);
            }
            let sidecar_json = serde_json::to_string_pretty(&sidecar_value).map_err(|err| {
                CliError::GitDiff(format!("failed to serialize diff snapshot: {err}"))
            })?;
            fs::write(&sidecar, sidecar_json).map_err(|err| {
                CliError::GitDiff(format!(
                    "failed to write diff sidecar '{}': {err}",
                    sidecar.display()
                ))
            })?;
            fs::write(&path, &ir_json).map_err(|err| {
                CliError::General(format!(
                    "failed to write review output '{}': {err}",
                    path.display()
                ))
            })?;
            CmdOutcome {
                human: format!("wrote review {} to {}", review.review_id, path.display()),
                json,
                exit_code,
            }
        }
        None => CmdOutcome {
            human: ir_json.clone(),
            json,
            exit_code,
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
