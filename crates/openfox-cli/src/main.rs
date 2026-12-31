//! `openfox` CLI (spec §14).
//!
//! Todo 6: clap parsing, `--json` output mode, and the §14.2 exit-code
//! contract. `render` (Todo 15) parses its `--input` file as Review IR
//! (garbage/unreadable -> exit 4), credential-shaped IR -> exit 9, and
//! writes exactly one HTML file to `--output` (write failure -> exit 1).
//! Todo 14 wires the real commands: `review` runs the Todo 8
//! orchestration end-to-end (config resolution -> candidate fallback
//! loop -> validated IR JSON on stdout, or `--output` file), and
//! `provider list` / `provider check <provider>` / `doctor` report
//! probed local reality without network or real credentials.
//! Local-first v1: `segments`/`segment`/`diff` run entirely against
//! a local project by default; the hosted surface is opt-in only —
//! `github` PR read/comment/feedback commands, `deploy publish` /
//! `teardown` / `reconcile` (Surge + registry + PR comment), and the
//! `--host-html` upload of generated HTML to surge.sh.
//! No code path reads stdin or prompts interactively.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use serde::Serialize;

use crate::error::CliError;
use crate::provider_cmd::{run_doctor, run_provider_check, run_provider_list};
use crate::review_cmd::run_review_cmd;

mod bot_cmd;
mod config;
mod deploy_cmd;
mod error;
mod feedback_cmd;
mod github_cmd;
mod host_cmd;
mod install_cmd;
mod mcp_cmd;
mod posting;
mod probes;
mod provider_cmd;
mod redact;
mod review_cmd;
mod serve_cmd;
mod session_cmd;
mod show_cmd;

/// Top-level CLI. `--json` is global so `openfox --json review` and
/// `openfox review --json` both work. `--help`/`--version` and usage
/// errors are handled by clap itself: help/version print to stdout and
/// exit 0, usage errors print to stderr and exit 2 (§14.2 code 2).
#[derive(Debug, Parser)]
#[command(name = "openfox", version, about = "OpenFox code review tooling")]
struct Cli {
    /// Machine-readable output: exactly one JSON object on stdout.
    #[arg(long, global = true)]
    json: bool,

    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Create a code review from a git diff.
    Review(Box<ReviewArgs>),
    /// Generate a segment-based review; writes <project>/.openfox/review.json.
    Segments(Box<ReviewArgs>),
    /// Generate a review containing only one segment (--id).
    Segment(Box<SegmentArgs>),
    /// Show the changed-file inventory for a diff (no agent).
    Diff(DiffArgs),
    /// Render a review document to a single HTML or markdown file.
    Render(RenderArgs),
    /// Write the deterministic prep artifact for a diff scope (path only on stdout).
    Prep(PrepArgs),
    /// Validate agent segments against a recomputed scope, store the run in SQLite, and export HTML.
    Show(ShowArgs),
    /// Serve a stored run over loopback HTTP (diffs recomputed per request).
    Serve(ServeArgs),
    /// List/show/compare/export stored review sessions.
    Session(SessionArgs),
    /// Validate or inspect captured feedback.
    Feedback(FeedbackArgs),
    /// Manage LLM providers.
    Provider(ProviderArgs),
    /// Check the local installation (probed reality, absent = warning).
    Doctor(ProbeArgs),
    /// Install agent skills, commands, or rules (project or global scope).
    Install(InstallArgs),
    /// Publish or tear down a hosted review deployment (Surge + registry).
    Deploy(DeployArgs),
    /// Query GitHub repositories and pull requests; post/fetch PR feedback.
    Github(crate::github_cmd::GithubArgs),
    /// Handle /openfox bot comment commands (read-only; reads event JSON from stdin).
    Bot(crate::bot_cmd::BotArgs),
    /// Run the OpenFox MCP server over stdio (read-only graph/review tools).
    Mcp,
}

#[derive(Debug, clap::Args)]
struct DeployArgs {
    #[command(subcommand)]
    command: DeployCommand,
}

#[derive(Debug, Subcommand)]
enum DeployCommand {
    /// Publish a rendered review (Surge + registry + PR comment).
    Publish(crate::deploy_cmd::PublishArgs),
    /// Tear down a deployment (registry identity only).
    Teardown(crate::deploy_cmd::TeardownArgs),
    /// Tear down deployments belonging to closed PRs.
    Reconcile(crate::deploy_cmd::ReconcileArgs),
}

#[derive(Debug, clap::Args)]
struct SegmentArgs {
    /// Segment id to keep.
    #[arg(long)]
    id: String,
    #[command(flatten)]
    review: ReviewArgs,
}

#[derive(Debug, clap::Args)]
struct DiffArgs {
    /// Repository worktree path. Default: current directory.
    #[arg(long, alias = "project", default_value = ".")]
    repo: PathBuf,
    /// Base git ref. Default: HEAD~1.
    #[arg(long)]
    base: Option<String>,
    /// Head git ref. Default: HEAD.
    #[arg(long)]
    head: Option<String>,
}

#[derive(Debug, clap::Args)]
struct ReviewArgs {
    /// Base git ref to diff against (spec §14). Default: HEAD~1.
    #[arg(long)]
    base: Option<String>,
    /// Head git ref to review (spec §14). Default: HEAD.
    #[arg(long)]
    head: Option<String>,
    /// Repository worktree path. Default: current directory.
    #[arg(long, alias = "project", default_value = ".")]
    repo: PathBuf,
    /// Project path as a positional argument (e.g. `segments --opencode ./p`).
    #[arg(value_name = "PROJECT")]
    project_positional: Option<PathBuf>,
    /// Write the Review IR JSON to this file instead of stdout.
    #[arg(long)]
    output: Option<PathBuf>,
    /// Allow overwriting an existing output file.
    #[arg(long)]
    force: bool,
    /// Select the headless `opencode` agent (shorthand for --agent opencode).
    #[arg(long)]
    opencode: bool,
    /// Agent/provider name: opencode, claude-code, pi, or direct.
    #[arg(long)]
    agent: Option<String>,
    /// LLM provider name (overrides env/config; see `provider list`).
    #[arg(long)]
    provider: Option<String>,
    /// Explicit LLM model ID (overrides env/config). No default (D5).
    #[arg(long)]
    model: Option<String>,
    /// Direct-provider API base URL (overrides env/config).
    #[arg(long)]
    base_url: Option<String>,
    /// Repository owner login recorded in the Review IR. The direct
    /// CLI has no GitHub PR context until the workflow surface
    /// (Todo 21/22); default "local" marks that honestly.
    #[arg(long, default_value = "local")]
    repository_owner: String,
    /// Repository name recorded in the Review IR. Default: the repo
    /// directory name.
    #[arg(long)]
    repository_name: Option<String>,
    /// Immutable GitHub repository ID recorded in the Review IR.
    #[arg(long, default_value_t = 0)]
    repository_id: u64,
    /// Pull-request number recorded in the Review IR.
    #[arg(long, default_value_t = 0)]
    pr_number: u64,
    /// Pull-request URL recorded in the Review IR.
    #[arg(long)]
    pr_url: Option<String>,
    /// Review generation (state field; 0 means 1 downstream).
    #[arg(long, default_value_t = 1)]
    generation: u64,
    /// Feedback IR JSON attached as untrusted prompt context
    /// (Todo 22 regeneration; parsed before any provider call).
    #[arg(long)]
    feedback: Option<PathBuf>,
    /// Gate the run: exit 1 when any emitted finding severity >= [ci].gate_min_severity.
    #[arg(long)]
    gate: bool,
    /// Forge kind for CI posting (github, gitea, forgejo). Env-only tokens.
    #[arg(long)]
    forge: Option<String>,
    /// Expected PR head SHA; mismatch aborts with exit 8 before any POST.
    #[arg(long)]
    expected_head_sha: Option<String>,
    /// Preview mode: list files + exclude reasons, zero LLM calls, no SARIF. Emits coverage_manifest in --json.
    #[arg(long)]
    preview: bool,
    /// Redaction config TOML/JSON path (regex rules) applied pre-render/prompt as <<REDACTED>>; never disables exit-9 credential scan.
    #[arg(long)]
    redact_config: Option<PathBuf>,
}

#[derive(Debug, clap::Args)]
struct RenderArgs {
    /// Path to a Review IR JSON document.
    #[arg(long)]
    input: PathBuf,
    /// Output path for the single rendered file. Required.
    #[arg(long)]
    output: PathBuf,
    /// Output format: html (default) or md (GitHub-flavored markdown).
    #[arg(long, value_parser = ["html", "md"], default_value = "html")]
    format: String,
    /// Explicit diff snapshot JSON (a `diff.json` sidecar) to embed.
    /// Takes precedence over the sibling sidecar and --project.
    #[arg(long)]
    diff: Option<PathBuf>,
    /// Repository worktree to re-acquire the diff from, by the IR's
    /// base/head SHAs, when no diff file resolves.
    #[arg(long, alias = "repo")]
    project: Option<PathBuf>,
    /// Publish the rendered HTML to surge.sh at this bare domain
    /// (e.g. my-review.surge.sh); the page becomes public at
    /// https://<domain>. Requires SURGE_TOKEN or a saved surge login.
    /// HTML format only.
    #[arg(long, value_name = "DOMAIN")]
    host_html: Option<String>,
    /// Redaction config path (regex rules) applied pre-render as <<REDACTED>>; never disables exit-9 credential scan.
    #[arg(long)]
    redact_config: Option<PathBuf>,
}

#[derive(Debug, clap::Args)]
pub(crate) struct PrepArgs {
    /// Repository worktree path. Default: current directory.
    #[arg(long, alias = "project", default_value = ".")]
    pub(crate) repo: PathBuf,
    /// Diff scope: auto (dirty tree => work, else committed), committed,
    /// work (vs merge-base incl. untracked), staged, or unstaged.
    #[arg(long, value_parser = ["auto", "committed", "work", "staged", "unstaged"])]
    pub(crate) scope: Option<String>,
    /// Base git ref (scope-dependent; default: detected base ref).
    #[arg(long)]
    pub(crate) base: Option<String>,
    /// Head git ref (committed scope; default: HEAD).
    #[arg(long)]
    pub(crate) head: Option<String>,
    /// Extra instructions appended to the prep artifact (max 1000 chars;
    /// combined with a contained repo-root `.openfoxinstructions` if present).
    #[arg(long)]
    pub(crate) instructions: Option<String>,
    /// Output path for the prep artifact. Default:
    /// `<repo>/.openfox/prep/<scope-hash>.txt`.
    #[arg(long)]
    pub(crate) out: Option<PathBuf>,
}

#[derive(Debug, clap::Args)]
pub(crate) struct ShowArgs {
    /// Agent-authored Review IR JSON (segments/prologue/findings).
    pub(crate) segments: PathBuf,
    /// Repository worktree path. Default: current directory.
    #[arg(long, alias = "project", default_value = ".")]
    pub(crate) repo: PathBuf,
    /// Diff scope to recompute (repeat the exact `prep` scope). Default:
    /// committed pair from the IR's base/head SHAs.
    #[arg(long, value_parser = ["auto", "committed", "work", "staged", "unstaged"])]
    pub(crate) scope: Option<String>,
    /// Base git ref for the recomputed scope.
    #[arg(long)]
    pub(crate) base: Option<String>,
    /// Head git ref for the recomputed scope.
    #[arg(long)]
    pub(crate) head: Option<String>,
    /// Export the single-file HTML here. Default:
    /// `<repo>/.openfox/review.html` (unless --no-export).
    #[arg(long)]
    pub(crate) export: Option<PathBuf>,
    /// Store the run without exporting HTML.
    #[arg(long)]
    pub(crate) no_export: bool,
    /// Publish the exported HTML to surge.sh at this bare domain
    /// (e.g. my-review.surge.sh); the page becomes public at
    /// https://<domain>. Requires SURGE_TOKEN or a saved surge login.
    #[arg(long, value_name = "DOMAIN", conflicts_with = "no_export")]
    pub(crate) host_html: Option<String>,
}

#[derive(Debug, clap::Args)]
pub(crate) struct ServeArgs {
    /// Repository worktree path. Default: current directory.
    #[arg(long, alias = "project", default_value = ".")]
    pub(crate) repo: PathBuf,
    /// Loopback port (0 = ephemeral; the URL is printed on stdout).
    #[arg(long, default_value_t = 0)]
    pub(crate) port: u16,
    /// Scope key of the run to serve at `/`. Default: latest stored run.
    #[arg(long)]
    pub(crate) run: Option<String>,
}

#[derive(Debug, clap::Args)]
struct FeedbackArgs {
    #[command(subcommand)]
    command: FeedbackCommand,
}

#[derive(Debug, Subcommand)]
enum FeedbackCommand {
    /// Validate a feedback document (schema; exits 4/8 per §14.2).
    Validate(#[command(flatten)] crate::feedback_cmd::FeedbackCheckArgs),
    /// Inspect a validated feedback document (per-file entry counts).
    Inspect(#[command(flatten)] crate::feedback_cmd::FeedbackCheckArgs),
    /// Submit feedback entries to GitHub as PR comments.
    Submit(#[command(flatten)] crate::feedback_cmd::FeedbackSubmitArgs),
}

#[derive(Debug, clap::Args)]
struct ProviderArgs {
    #[command(subcommand)]
    command: ProviderCommand,
}

/// Which repo the provider/doctor probes resolve config from. The
/// project config is `<repo>/.openfox/config.toml` (cwd by default);
/// no flag exists for it in §14, so cwd is the documented source.
#[derive(Debug, clap::Args)]
struct ProbeArgs {
    /// Repository worktree whose `.openfox/config.toml` is read.
    #[arg(long, default_value = ".")]
    repo: PathBuf,
}

#[derive(Debug, clap::Args)]
pub(crate) struct InstallArgs {
    /// Agent to install for: opencode, claude-code, pi, or cursor.
    pub(crate) agent: String,
    /// Install scope: project (inside --project) or global (user home/config dirs).
    #[arg(long, value_parser = ["project", "global"], default_value = "project")]
    pub(crate) scope: String,
    /// Project directory for project scope. Default: current directory.
    #[arg(long, default_value = ".")]
    pub(crate) project: PathBuf,
    /// Skill to install. Only `openfox-review` ships in v1.
    #[arg(long, default_value = "openfox-review")]
    pub(crate) skill: String,
    /// Overwrite existing target files.
    #[arg(long)]
    pub(crate) force: bool,
    /// Print the planned files and write nothing.
    #[arg(long)]
    pub(crate) dry_run: bool,
}

#[derive(Debug, clap::Args)]
pub(crate) struct SessionArgs {
    /// Repository worktree path. Default: current directory.
    #[arg(long, alias = "project", default_value = ".", global = true)]
    pub(crate) repo: PathBuf,
    /// Write output to this path (export only; default for export: <repo>/.openfox/review.html).
    #[arg(long)]
    pub(crate) output: Option<PathBuf>,
    /// Allow overwriting an existing output file.
    #[arg(long)]
    pub(crate) force: bool,
    #[command(subcommand)]
    pub(crate) command: SessionCommand,
}

#[derive(Debug, Subcommand)]
pub(crate) enum SessionCommand {
    /// List stored review sessions (runs).
    List,
    /// Show one stored session by scope key.
    Show { scope_key: String },
    /// Compare two stored sessions (before/after) using compare buckets.
    Compare { before: String, after: String },
    /// Export one stored session as review HTML.
    Export { scope_key: String },
}

#[derive(Debug, Subcommand)]
enum ProviderCommand {
    /// List known providers with configured role + probed status.
    List(ProbeArgs),
    /// Probe one provider (subprocess: version/capability; direct:
    /// base URL + API-key-env presence boolean, never the value).
    Check {
        /// Provider name: direct, opencode, pi, or claude.
        provider: String,
        #[command(flatten)]
        probe: ProbeArgs,
    },
}

/// The single JSON object printed to stdout in `--json` mode.
#[derive(Serialize)]
struct JsonOutcome<'a> {
    status: &'static str,
    code: u8,
    error: &'static str,
    message: &'a str,
}
/// Resolve the diff snapshot to embed, in priority order: an explicit
/// `--diff` file (read/parse/SHA-mismatch failures are exit-5 errors —
/// the caller named that file), else a sibling `diff.json` of `--input`
/// whose base/head SHAs match the IR (a corrupt or stale sidecar is a
/// regenerable cache and simply falls through), else `--project`
/// re-acquisition by the IR's base/head SHAs (failure falls through),
/// else no diff.
fn resolve_render_diff(
    review: &openfox_schema::Review,
    input: &Path,
    diff: Option<&Path>,
    project: Option<&Path>,
) -> Result<Option<openfox_diff::DiffSnapshot>, CliError> {
    if let Some(path) = diff {
        let text = fs::read_to_string(path).map_err(|err| {
            CliError::GitDiff(format!(
                "failed to read diff snapshot '{}': {err}",
                path.display()
            ))
        })?;
        let snapshot: openfox_diff::DiffSnapshot = serde_json::from_str(&text).map_err(|err| {
            CliError::GitDiff(format!(
                "failed to parse diff snapshot '{}': {err}",
                path.display()
            ))
        })?;
        if snapshot.base_sha != review.base_sha || snapshot.head_sha != review.head_sha {
            return Err(CliError::GitDiff(format!(
                "diff snapshot '{}' does not match the review base/head SHAs",
                path.display()
            )));
        }
        return Ok(Some(snapshot));
    }
    if let Some(parent) = input.parent() {
        let sibling = parent.join("diff.json");
        if sibling.exists()
            && let Ok(text) = fs::read_to_string(&sibling)
            && let Ok(snapshot) = serde_json::from_str::<openfox_diff::DiffSnapshot>(&text)
            && snapshot.base_sha == review.base_sha
            && snapshot.head_sha == review.head_sha
        {
            return Ok(Some(snapshot));
        }
    }
    if let Some(repo) = project
        && let Ok(snapshot) = openfox_diff::acquire(repo, &review.base_sha, &review.head_sha)
    {
        return Ok(Some(snapshot));
    }
    Ok(None)
}

/// `render` flow: read `--input` (never stdin), parse as Review IR,
/// resolve the diff (see [`resolve_render_diff`]), render in the
/// requested `--format` (no-diff when nothing resolvable), then write
/// exactly the `--output` file. Unreadable file and parse failure are
/// both exit 4 (see [`CliError::InputUnreadable`]); credential-shaped
/// IR is a security refusal (exit 9, matched secret never echoed); an
/// output write failure is general exit 1. The document is fully
/// rendered in memory first, so a refusal writes no file at all.
/// Returns the review's quality report so the caller can exit 6 when
/// degraded after the output is written.
fn run_render(
    input: &Path,
    output: &Path,
    format: &str,
    diff: Option<&Path>,
    project: Option<&Path>,
    host_html: Option<&str>,
    redact_config: Option<&Path>,
) -> Result<(openfox_schema::QualityReport, Option<String>), CliError> {
    if let Some(domain) = host_html {
        if format == "md" {
            return Err(CliError::InvalidArgs(
                "--host-html requires --format html (surge.sh serves the rendered HTML); \
                 got --format md"
                    .to_owned(),
            ));
        }
        // Fail fast on a malformed domain, before rendering or writing.
        crate::host_cmd::validate_host_domain(domain)?;
    }
    let text = fs::read_to_string(input).map_err(|err| CliError::InputUnreadable {
        path: input.to_path_buf(),
        reason: err.to_string(),
    })?;
    let redactor = match redact_config {
        Some(path) => Some(crate::redact::Redactor::from_path(path)?),
        None => None,
    };
    let review = if let Some(redactor) = &redactor {
        let mut v: serde_json::Value =
            serde_json::from_str(&text).map_err(|e| CliError::InputUnreadable {
                path: input.to_path_buf(),
                reason: e.to_string(),
            })?;
        redactor.redact_json_value(&mut v);
        openfox_schema::Review::parse(
            &serde_json::to_string(&v).map_err(|e| CliError::General(e.to_string()))?,
        )?
    } else {
        openfox_schema::Review::parse(&text)?
    };
    let snapshot = resolve_render_diff(&review, input, diff, project)?;
    let snapshot = if let Some(redactor) = &redactor {
        if let Some(snap) = snapshot {
            let mut v =
                serde_json::to_value(&snap).map_err(|e| CliError::General(e.to_string()))?;
            redactor.redact_json_value(&mut v);
            Some(serde_json::from_value(v).map_err(|e| CliError::General(e.to_string()))?)
        } else {
            None
        }
    } else {
        snapshot
    };
    let theme = if format == "md" {
        openfox_render::ThemeVersion::default()
    } else {
        let theme_repo = project.map_or_else(
            || {
                let parent = input.parent().unwrap_or_else(|| Path::new("."));
                if parent.file_name().is_some_and(|name| name == ".openfox") {
                    parent.parent().unwrap_or(parent).to_path_buf()
                } else {
                    parent.to_path_buf()
                }
            },
            Path::to_path_buf,
        );
        crate::config::theme_version(&theme_repo)?
    };
    let mut rendered = if format == "md" {
        openfox_render::render_md_with_diff(&review, snapshot.as_ref()).map_err(
            |err| match err {
                openfox_render::RenderError::CredentialLike { .. } => {
                    CliError::SecurityRefusal(err.to_string())
                }
                other => CliError::General(other.to_string()),
            },
        )?
    } else {
        openfox_render::render_with_diff_and_contents(&review, snapshot.as_ref(), None, None, theme)
            .map_err(|err| match err {
                openfox_render::RenderError::CredentialLike { .. } => {
                    CliError::SecurityRefusal(err.to_string())
                }
                other => CliError::General(other.to_string()),
            })?
    };
    // Cost transparency footer (Todo 25d): toggle [review] show_run_cost, default false.
    let show_run_cost = openfox_agent::config_file::load_project_config(
        Some(&crate::config::effective_project_config_path(
            &project.map_or_else(
                || {
                    let parent = input.parent().unwrap_or_else(|| Path::new("."));
                    if parent.file_name().is_some_and(|name| name == ".openfox") {
                        parent.parent().unwrap_or(parent).to_path_buf()
                    } else {
                        parent.to_path_buf()
                    }
                },
                Path::to_path_buf,
            ),
        )),
        crate::config::user_config_path().as_deref(),
    )
    .map(|c| c.review.show_run_cost)
    .unwrap_or(false);
    if show_run_cost {
        let model = std::env::var("OPENFOX_LLM_MODEL").unwrap_or_else(|_| "(unknown)".to_owned());
        let footer = format!(
            "\n\n---\n[review] show_run_cost: model={model} calls=n/a tokens=n/a est_usd=n/a\n"
        );
        if format == "md" {
            rendered.push_str(&footer);
        } else {
            // inject before </body> if present
            if let Some(pos) = rendered.rfind("</body>") {
                rendered.insert_str(
                    pos,
                    &format!(
                        "<footer style=\"margin:16px;font-size:12px;opacity:.7\">{}</footer>",
                        footer.replace('\n', "<br>")
                    ),
                );
            } else {
                rendered.push_str(&footer);
            }
        }
    }
    fs::write(output, rendered).map_err(|err| {
        CliError::General(format!(
            "failed to write rendered output '{}': {err}",
            output.display()
        ))
    })?;
    // Hosting runs only after the local file is written; a publish
    // failure is exit 1 with the local HTML kept.
    let host_url = match host_html {
        Some(domain) => Some(crate::host_cmd::host_html(output, domain)?),
        None => None,
    };
    Ok((review.quality.clone(), host_url))
}

/// Insert `host_url` into a `--json` outcome object rendered by
/// [`ok_json_string`]/[`degraded_json_string`]; a parse failure (which
/// cannot happen for those fixed shapes) keeps the original string.
fn with_host_url(json: String, host_url: &Option<String>) -> String {
    let Some(url) = host_url else {
        return json;
    };
    match serde_json::from_str::<serde_json::Value>(&json) {
        Ok(mut value) => {
            value["host_url"] = serde_json::Value::String(url.clone());
            value.to_string()
        }
        Err(_) => json,
    }
}
/// Stdout payload for a successful command in each output mode.
/// `json` is always exactly one JSON object (the Review IR itself
/// for `review` without `--output`); `human` may be empty (render).
/// `exit_code` is 0 except for degraded-quality successes (6), which
/// are reported after outputs are written.
pub(crate) struct CmdOutcome {
    pub(crate) human: String,
    pub(crate) json: String,
    pub(crate) exit_code: u8,
}

pub(crate) fn ok_json_string() -> String {
    serde_json::to_string(&JsonOutcome {
        status: "ok",
        code: 0,
        error: "success",
        message: "ok",
    })
    .unwrap_or_else(|_| {
        "{\"status\":\"ok\",\"code\":0,\"error\":\"success\",\"message\":\"ok\"}".to_owned()
    })
}

/// `--json` payload for a degraded-quality success (exit 6): the
/// standard outcome keys plus the full `quality` report.
pub(crate) fn degraded_json_string(quality: &openfox_schema::QualityReport) -> String {
    serde_json::json!({
        "status": "degraded",
        "code": 6,
        "error": "degraded_quality",
        "message": "review quality degraded",
        "quality": quality,
    })
    .to_string()
}

/// Whether `quality` is the degraded tier (exit 6 after outputs).
pub(crate) fn is_degraded(quality: &openfox_schema::QualityReport) -> bool {
    quality.status == openfox_schema::QualityStatus::Degraded
}

impl CmdOutcome {
    fn silent() -> Self {
        Self {
            human: String::new(),
            json: ok_json_string(),
            exit_code: 0,
        }
    }
}
fn run_diff(args: &DiffArgs) -> Result<CmdOutcome, CliError> {
    let base = args.base.clone().unwrap_or_else(|| "HEAD~1".to_owned());
    let head = args.head.clone().unwrap_or_else(|| "HEAD".to_owned());
    let snap = openfox_diff::acquire(&args.repo, &base, &head)
        .map_err(|err| CliError::GitDiff(err.to_string()))?;
    let mut human = format!("base {} head {}\n", snap.base_sha, snap.head_sha);
    for f in &snap.files {
        human.push_str(&format!(
            "{} {} +{} -{}{}{}\n",
            f.status.as_str(),
            f.path,
            f.additions,
            f.deletions,
            if f.binary { " (binary)" } else { "" },
            if f.ignored { " (ignored)" } else { "" }
        ));
    }
    Ok(CmdOutcome {
        human,
        json: serde_json::json!({
            "status": "ok", "code": 0, "error": "success",
            "base_sha": snap.base_sha, "head_sha": snap.head_sha,
            "files": snap.files.iter().map(|f| serde_json::json!({
                "path": f.path, "previous_path": f.previous_path,
                "status": f.status.as_str(), "additions": f.additions,
                "deletions": f.deletions, "binary": f.binary,
                "ignored": f.ignored,
            })).collect::<Vec<_>>(),
        })
        .to_string(),
        exit_code: 0,
    })
}

async fn run_async(cli: &Cli) -> Result<CmdOutcome, CliError> {
    match &cli.command {
        Command::Review(args) => run_review_cmd(args, false, None).await,
        Command::Segments(args) => run_review_cmd(args, true, None).await,
        Command::Segment(args) => run_review_cmd(&args.review, true, Some(&args.id)).await,
        Command::Diff(args) => run_diff(args),
        Command::Prep(args) => crate::show_cmd::run_prep(args),
        Command::Show(args) => crate::show_cmd::run_show(args),
        Command::Serve(args) => crate::serve_cmd::run_serve(args, cli.json),
        Command::Session(args) => crate::session_cmd::run_session(args),
        Command::Render(args) => {
            let (quality, host_url) = run_render(
                &args.input,
                &args.output,
                &args.format,
                args.diff.as_deref(),
                args.project.as_deref(),
                args.host_html.as_deref(),
                args.redact_config.as_deref(),
            )?;
            let human = host_url
                .as_ref()
                .map_or_else(String::new, |url| format!("hosted {url}"));
            Ok(if is_degraded(&quality) {
                CmdOutcome {
                    human,
                    json: with_host_url(degraded_json_string(&quality), &host_url),
                    exit_code: 6,
                }
            } else if host_url.is_some() {
                CmdOutcome {
                    human,
                    json: with_host_url(ok_json_string(), &host_url),
                    exit_code: 0,
                }
            } else {
                CmdOutcome::silent()
            })
        }
        Command::Feedback(args) => match &args.command {
            FeedbackCommand::Validate(check) => {
                crate::feedback_cmd::run_feedback_validate(check).await
            }
            FeedbackCommand::Inspect(check) => {
                crate::feedback_cmd::run_feedback_inspect(check).await
            }
            FeedbackCommand::Submit(submit) => {
                crate::feedback_cmd::run_feedback_submit(submit).await
            }
        },
        Command::Provider(args) => match &args.command {
            ProviderCommand::List(probe) => run_provider_list(&probe.repo).await,
            ProviderCommand::Check { provider, probe } => {
                run_provider_check(provider, &probe.repo).await
            }
        },
        Command::Doctor(probe) => run_doctor(&probe.repo).await,
        Command::Install(args) => crate::install_cmd::run_install(args),
        Command::Deploy(args) => match &args.command {
            DeployCommand::Publish(publish) => crate::deploy_cmd::run_publish(publish).await,
            DeployCommand::Teardown(teardown) => crate::deploy_cmd::run_teardown(teardown).await,
            DeployCommand::Reconcile(reconcile) => {
                crate::deploy_cmd::run_reconcile(reconcile).await
            }
        },
        Command::Github(args) => match &args.command {
            crate::github_cmd::GithubCommand::Repo(repo) => crate::github_cmd::run_repo(repo).await,
            crate::github_cmd::GithubCommand::Pr(pr) => crate::github_cmd::run_pr(pr).await,
            crate::github_cmd::GithubCommand::Comment(comment) => {
                crate::github_cmd::run_comment(comment).await
            }
            crate::github_cmd::GithubCommand::Feedback(feedback) => {
                crate::github_cmd::run_feedback_fetch(feedback).await
            }
        },
        Command::Bot(args) => crate::bot_cmd::run_bot(args).await,
        Command::Mcp => {
            crate::mcp_cmd::run_mcp().await?;
            Ok(CmdOutcome {
                human: String::new(),
                json: String::new(),
                exit_code: 0,
            })
        }
    }
}
fn print_json(outcome: &JsonOutcome<'_>) {
    // Serializing a struct of strings cannot fail in practice; fall back to
    // a static error object rather than panicking if it ever did.
    let text = serde_json::to_string(outcome)
        .unwrap_or_else(|_| "{\"status\":\"error\",\"code\":1,\"error\":\"general\",\"message\":\"failed to serialize outcome\"}".to_owned());
    println!("{text}");
}
fn main() -> ExitCode {
    let cli = Cli::parse();
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(err) => {
            eprintln!("error: failed to start async runtime: {err}");
            return ExitCode::from(1);
        }
    };
    // MCP uses stdout as the JSON-RPC transport; never print normal CLI outcomes.
    if matches!(cli.command, Command::Mcp) {
        return match runtime.block_on(crate::mcp_cmd::run_mcp()) {
            Ok(()) => ExitCode::from(0),
            Err(err) => {
                eprintln!("error: {err}");
                ExitCode::from(err.code())
            }
        };
    }
    match runtime.block_on(run_async(&cli)) {
        Ok(outcome) => {
            if cli.json {
                println!("{}", outcome.json);
            } else if !outcome.human.is_empty() {
                println!("{}", outcome.human);
            }
            if outcome.exit_code == 6 {
                eprintln!("warning: review quality degraded (exit 6)");
            }
            ExitCode::from(outcome.exit_code)
        }
        Err(err) => {
            // Diagnostics always go to stderr; stdout stays empty unless
            // `--json` asks for exactly one JSON object.
            eprintln!("error: {err}");
            if cli.json {
                print_json(&JsonOutcome {
                    status: "error",
                    code: err.code(),
                    error: err.kind(),
                    message: &err.to_string(),
                });
            }
            ExitCode::from(err.code())
        }
    }
}
