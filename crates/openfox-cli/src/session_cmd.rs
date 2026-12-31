use std::fs;
use std::path::Path;

use openfox_review::compare::{compare, rename_map, reviewed_paths};
use openfox_schema::Review;
use openfox_store::Store;

use crate::error::CliError;
use crate::{CmdOutcome, SessionArgs, SessionCommand, ok_json_string};

fn store_for(repo: &Path) -> Result<Store, CliError> {
    let db = repo.join(".openfox").join("openfox.sqlite");
    Store::open(&db)
        .map_err(|e| CliError::General(format!("failed to open store {}: {e}", db.display())))
}

fn load_review(store: &Store, scope_key: &str) -> Result<Review, CliError> {
    let run = store
        .get_run(scope_key)
        .map_err(|e| CliError::General(format!("store error: {e}")))?
        .ok_or_else(|| CliError::InvalidArgs(format!("session not found: {scope_key}")))?;
    if run.run.review_json.trim().is_empty() {
        return Err(CliError::InvalidArgs(format!(
            "session {scope_key} has no stored review_json"
        )));
    }
    Review::parse(&run.run.review_json).map_err(|e| CliError::SchemaClass(e.to_string()))
}

pub(crate) fn run_session(args: &SessionArgs) -> Result<CmdOutcome, CliError> {
    let store = store_for(&args.repo)?;
    match &args.command {
        SessionCommand::List => {
            let keys = store
                .list_scope_keys()
                .map_err(|e| CliError::General(format!("store error: {e}")))?;
            let mut items = Vec::new();
            for k in &keys {
                if let Some(run) = store
                    .get_run(k)
                    .map_err(|e| CliError::General(format!("store error: {e}")))?
                {
                    items.push(serde_json::json!({
                        "scope_key": k,
                        "generated_at": run.run.generated_at,
                        "repo_root": run.run.repo_root,
                        "base_sha": run.run.scope.base_sha,
                        "head_sha": run.run.scope.head_sha,
                        "has_review": !run.run.review_json.trim().is_empty(),
                    }));
                }
            }
            let json = serde_json::json!({"status":"ok","code":0,"error":"success","message":"ok","sessions":items});
            let human = if keys.is_empty() {
                "no sessions".to_owned()
            } else {
                keys.join("\n")
            };
            Ok(CmdOutcome {
                human,
                json: json.to_string(),
                exit_code: 0,
            })
        }
        SessionCommand::Show { scope_key } => {
            let run = store
                .get_run(scope_key)
                .map_err(|e| CliError::General(format!("store error: {e}")))?
                .ok_or_else(|| CliError::InvalidArgs(format!("session not found: {scope_key}")))?;
            let json = serde_json::json!({
                "status":"ok","code":0,"error":"success","message":"ok",
                "scope_key": scope_key,
                "run": {
                    "generated_at": run.run.generated_at,
                    "repo_root": run.run.repo_root,
                    "scope": run.run.scope,
                    "patch_sha256": run.run.patch_sha256,
                    "review_json_present": !run.run.review_json.trim().is_empty(),
                    "segments": run.segments.len(),
                }
            });
            let human =
                serde_json::to_string_pretty(&json["run"]).unwrap_or_else(|_| scope_key.clone());
            Ok(CmdOutcome {
                human,
                json: json.to_string(),
                exit_code: 0,
            })
        }
        SessionCommand::Compare { before, after } => {
            let before_review = load_review(&store, before)?;
            let after_review = load_review(&store, after)?;
            // reviewed/rename sets: best-effort from stored run files metadata.
            let after_run = store
                .get_run(after)
                .map_err(|e| CliError::General(format!("store error: {e}")))?
                .unwrap();
            let reviewed = {
                // reconstruct minimal ChangedFile list from files_json paths (status unknown) -> treat as reviewed.
                let files: Vec<openfox_diff::ChangedFile> =
                    serde_json::from_str::<Vec<serde_json::Value>>(&after_run.run.files_json)
                        .unwrap_or_default()
                        .into_iter()
                        .filter_map(|v| {
                            let path = v.get("path").and_then(|p| p.as_str())?.to_owned();
                            Some(openfox_diff::ChangedFile {
                                path,
                                status: openfox_diff::FileStatus::Modified,
                                previous_path: None,
                                binary: false,
                                ignored: false,
                                additions: 0,
                                deletions: 0,
                                hunks: Vec::new(),
                            })
                        })
                        .collect();
                reviewed_paths(&files)
            };
            let renames = rename_map(&[]);
            let result = compare(
                &before_review.findings,
                &after_review.findings,
                Some(&reviewed),
                &renames,
            );
            let json = serde_json::json!({
                "status":"ok","code":0,"error":"success","message":"ok",
                "before": before, "after": after,
                "compare": {
                    "new": result.new.len(),
                    "persisting": result.persisting.len(),
                    "resolved": result.resolved.len(),
                    "not_reviewed": result.not_reviewed.len(),
                    "new_findings": result.new.iter().map(|f| &f.id).collect::<Vec<_>>(),
                    "persisting_findings": result.persisting.iter().map(|f| &f.id).collect::<Vec<_>>(),
                    "resolved_findings": result.resolved.iter().map(|f| &f.id).collect::<Vec<_>>(),
                    "not_reviewed_findings": result.not_reviewed.iter().map(|f| &f.id).collect::<Vec<_>>(),
                }
            });
            let human = format!(
                "new={} persisting={} resolved={} not_reviewed={}",
                result.new.len(),
                result.persisting.len(),
                result.resolved.len(),
                result.not_reviewed.len()
            );
            Ok(CmdOutcome {
                human,
                json: json.to_string(),
                exit_code: 0,
            })
        }
        SessionCommand::Export { scope_key } => {
            let review = load_review(&store, scope_key)?;
            let out = args
                .output
                .clone()
                .unwrap_or_else(|| args.repo.join(".openfox").join("review.html"));
            if out.exists() && !args.force {
                return Err(CliError::General(format!(
                    "refusing to overwrite existing '{}' (pass --force)",
                    out.display()
                )));
            }
            if let Some(parent) = out.parent() {
                let _ = fs::create_dir_all(parent);
            }
            let html = openfox_render::render(&review)
                .map_err(|e| CliError::General(format!("render failed: {e}")))?;
            fs::write(&out, html).map_err(|e| {
                CliError::General(format!("failed to write {}: {e}", out.display()))
            })?;
            let mut json: serde_json::Value = serde_json::from_str(&ok_json_string()).unwrap();
            json["exported"] = serde_json::json!(out.display().to_string());
            Ok(CmdOutcome {
                human: format!("exported {}", out.display()),
                json: json.to_string(),
                exit_code: 0,
            })
        }
    }
}
