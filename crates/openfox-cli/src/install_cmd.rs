use std::path::{Path, PathBuf};

use crate::error::CliError;
use crate::{CmdOutcome, InstallArgs};

const STAGE_SEGMENT: &str =
    include_str!("../../../integrations/opencode/commands/openfox-partition.md");
const STAGE_RESOLVE: &str =
    include_str!("../../../integrations/opencode/commands/openfox-resolve.md");
const OPENFOX_REVIEW_SKILL: &str =
    include_str!("../../../integrations/agent-skills/openfox-review/SKILL.md");

struct Target {
    path: PathBuf,
    source: &'static str,
    content: String,
}

fn non_empty(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.trim().is_empty())
}

fn home_dir() -> Option<PathBuf> {
    non_empty("HOME").map(PathBuf::from)
}

fn require_home() -> Result<PathBuf, CliError> {
    home_dir().ok_or_else(|| {
        CliError::InvalidArgs(
            "HOME is not set; cannot resolve global install paths (pass --scope project or set HOME)"
                .to_string(),
        )
    })
}

fn config_home(home: &Path) -> PathBuf {
    non_empty("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".config"))
}

fn resolve_project_root(project: &Path) -> Result<PathBuf, CliError> {
    if project.is_absolute() {
        Ok(project.to_path_buf())
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(project))
            .map_err(|err| CliError::General(format!("failed to resolve current directory: {err}")))
    }
}

// ponytail: line-based frontmatter strip; a YAML parser is overkill for one known skill shape
fn cursor_rule(skill: &str) -> String {
    let lines: Vec<&str> = skill.lines().collect();
    let mut description = String::new();
    let mut body_start = 0;
    if lines.first().is_some_and(|line| line.trim() == "---")
        && let Some(close) = lines
            .iter()
            .skip(1)
            .position(|line| line.trim() == "---")
            .map(|index| index + 1)
    {
        for line in &lines[1..close] {
            if let Some(value) = line.strip_prefix("description:") {
                let value = value.trim();
                description = if value.len() >= 2 && value.starts_with('"') && value.ends_with('"')
                {
                    value[1..value.len() - 1].to_owned()
                } else {
                    value.to_owned()
                };
                break;
            }
        }
        body_start = close + 1;
    }
    if description.is_empty() {
        description = "OpenFox review skill".to_owned();
    }
    let escaped = description.replace('\\', "\\\\").replace('"', "\\\"");
    let mut body = lines[body_start..].join("\n");
    while body.ends_with('\n') {
        body.pop();
    }
    body.push('\n');
    // MCP tool references (Todo 23): Cursor can use the OpenFox MCP server.
    let mcp = "\
\n## OpenFox MCP tools\n\
When the `openfox` MCP server is available (`openfox mcp` stdio), prefer these read-only tools:\n\
- `openfox_graph_query` — query graph nodes by name/pattern (repo, pattern, limit)\n\
- `openfox_graph_impact` — call-graph blast radius for a symbol (repo, symbol, max_depth)\n\
- `openfox_graph_context` — budgeted graph context pack for a query (repo, query, budget)\n\
- `openfox_review_local` — local prep/diff pipeline (read-only) (repo, scope/base/head)\n\
- `openfox_explore_symbol` — find symbols and caller/callee counts (repo, name, limit)\n";
    format!("---\ndescription: \"{escaped}\"\nglobs:\nalwaysApply: false\n---\n{body}{mcp}")
}

pub(crate) fn run_install(args: &InstallArgs) -> Result<CmdOutcome, CliError> {
    if args.skill != "openfox-review" {
        return Err(CliError::InvalidArgs(format!(
            "unknown skill '{}' (available: openfox-review)",
            args.skill
        )));
    }
    let targets = match args.agent.as_str() {
        "opencode" => {
            let base = if args.scope == "global" {
                config_home(&require_home()?).join("opencode")
            } else {
                resolve_project_root(&args.project)?.join(".opencode")
            };
            vec![
                Target {
                    path: base.join("commands").join("openfox-partition.md"),
                    source: "integrations/opencode/commands/openfox-partition.md",
                    content: STAGE_SEGMENT.to_owned(),
                },
                Target {
                    path: base.join("commands").join("openfox-resolve.md"),
                    source: "integrations/opencode/commands/openfox-resolve.md",
                    content: STAGE_RESOLVE.to_owned(),
                },
            ]
        }
        "claude-code" => {
            let base = if args.scope == "global" {
                require_home()?.join(".claude")
            } else {
                resolve_project_root(&args.project)?.join(".claude")
            };
            vec![Target {
                path: base.join("skills").join("openfox-review").join("SKILL.md"),
                source: "integrations/agent-skills/openfox-review/SKILL.md",
                content: OPENFOX_REVIEW_SKILL.to_owned(),
            }]
        }
        "pi" => {
            let base = if args.scope == "global" {
                require_home()?.join(".agents")
            } else {
                resolve_project_root(&args.project)?.join(".agents")
            };
            vec![Target {
                path: base.join("skills").join("openfox-review").join("SKILL.md"),
                source: "integrations/agent-skills/openfox-review/SKILL.md",
                content: OPENFOX_REVIEW_SKILL.to_owned(),
            }]
        }
        "cursor" => {
            let base = if args.scope == "global" {
                require_home()?.join(".cursor")
            } else {
                resolve_project_root(&args.project)?.join(".cursor")
            };
            vec![Target {
                path: base.join("rules").join("openfox-review.mdc"),
                source: "integrations/agent-skills/openfox-review/SKILL.md",
                content: cursor_rule(OPENFOX_REVIEW_SKILL),
            }]
        }
        other => {
            return Err(CliError::InvalidArgs(format!(
                "unknown agent '{other}' (expected one of: opencode, claude-code, pi, cursor)"
            )));
        }
    };
    let existed: Vec<bool> = targets.iter().map(|target| target.path.exists()).collect();
    for (target, existed) in targets.iter().zip(&existed) {
        if *existed && !args.force {
            return Err(CliError::General(format!(
                "refusing to overwrite existing '{}' (pass --force)",
                target.path.display()
            )));
        }
    }
    if !args.dry_run {
        for target in &targets {
            if let Some(parent) = target.path.parent() {
                std::fs::create_dir_all(parent).map_err(|err| {
                    CliError::General(format!(
                        "failed to create directory '{}': {err}",
                        parent.display()
                    ))
                })?;
            }
            std::fs::write(&target.path, &target.content).map_err(|err| {
                CliError::General(format!(
                    "failed to write '{}': {err}",
                    target.path.display()
                ))
            })?;
        }
    }
    let message = if args.dry_run {
        format!(
            "dry run: would install {} file(s) for {} ({} scope)",
            targets.len(),
            args.agent,
            args.scope
        )
    } else {
        format!(
            "installed {} file(s) for {} ({} scope)",
            targets.len(),
            args.agent,
            args.scope
        )
    };
    let human = targets
        .iter()
        .map(|target| {
            if args.dry_run {
                format!(
                    "would install '{}' ({} bytes)",
                    target.path.display(),
                    target.content.len()
                )
            } else {
                format!(
                    "installed '{}' ({} bytes)",
                    target.path.display(),
                    target.content.len()
                )
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    let installed = targets
        .iter()
        .zip(&existed)
        .map(|(target, existed)| {
            serde_json::json!({
                "target": target.path.display().to_string(),
                "source": target.source,
                "bytes": target.content.len(),
                "action": if *existed { "overwrite" } else { "create" },
            })
        })
        .collect::<Vec<_>>();
    let json = serde_json::json!({
        "status": "ok",
        "code": 0,
        "error": "success",
        "message": message,
        "agent": args.agent,
        "scope": args.scope,
        "skill": args.skill,
        "dry_run": args.dry_run,
        "installed": installed,
    })
    .to_string();
    Ok(CmdOutcome {
        human,
        json,
        exit_code: 0,
    })
}
