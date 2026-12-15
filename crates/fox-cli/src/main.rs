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
//! Todo 21 wires the real `deploy publish` / `deploy teardown`
//! (fox-deploy registry + Surge spawn, fox-github comment upsert;
//! see `deploy_cmd.rs`). Todo 22 wires real `feedback validate` /
//! `feedback inspect` and `review --feedback <path>` (see
//! `feedback_cmd.rs`).
//! No code path reads stdin or prompts interactively.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use serde::Serialize;

use crate::error::CliError;
use crate::provider_cmd::{run_doctor, run_provider_check, run_provider_list};
use crate::review_cmd::run_review_cmd;

mod config;
mod deploy_cmd;
mod error;
mod feedback_cmd;
mod probes;
mod provider_cmd;
mod review_cmd;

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
    /// Render a review document to a single HTML file.
    Render(RenderArgs),
    /// Validate or inspect captured feedback.
    Feedback(FeedbackArgs),
    /// Manage LLM providers.
    Provider(ProviderArgs),
    /// Publish or tear down a hosted review deployment.
    Deploy(DeployArgs),
    /// Check the local installation (probed reality, absent = warning).
    Doctor(ProbeArgs),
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
    #[arg(long, default_value = ".")]
    repo: PathBuf,
    /// Write the Review IR JSON to this file instead of stdout.
    #[arg(long)]
    output: Option<PathBuf>,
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
}

#[derive(Debug, clap::Args)]
struct RenderArgs {
    /// Path to a Review IR JSON document.
    #[arg(long)]
    input: PathBuf,
    /// Output path for the single rendered HTML file. Required.
    #[arg(long)]
    output: PathBuf,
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
}

/// The single JSON object printed to stdout in `--json` mode.
#[derive(Serialize)]
struct JsonOutcome<'a> {
    status: &'static str,
    code: u8,
    error: &'static str,
    message: &'a str,
}
/// `render` flow: read `--input` (never stdin), parse as Review IR,
/// render, then write exactly the `--output` file. Unreadable file and
/// parse failure are both exit 4 (see [`CliError::InputUnreadable`]);
/// credential-shaped IR is a security refusal (exit 9, matched secret
/// never echoed); an output write failure is general exit 1. The
/// document is fully rendered in memory first, so a refusal writes no
/// file at all.
fn run_render(input: &Path, output: &Path) -> Result<(), CliError> {
    let text = fs::read_to_string(input).map_err(|err| CliError::InputUnreadable {
        path: input.to_path_buf(),
        reason: err.to_string(),
    })?;
    let review = fox_schema::Review::parse(&text)?;
    let html = fox_render::render(&review).map_err(|err| match err {
        fox_render::RenderError::CredentialLike { .. } => {
            CliError::SecurityRefusal(err.to_string())
        }
        other => CliError::General(other.to_string()),
    })?;
    fs::write(output, html).map_err(|err| {
        CliError::General(format!(
            "failed to write rendered output '{}': {err}",
            output.display()
        ))
    })
}
/// Stdout payload for a successful command in each output mode.
/// `json` is always exactly one JSON object (the Review IR itself
/// for `review` without `--output`); `human` may be empty (render).
pub(crate) struct CmdOutcome {
    pub(crate) human: String,
    pub(crate) json: String,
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

impl CmdOutcome {
    fn silent() -> Self {
        Self {
            human: String::new(),
            json: ok_json_string(),
        }
    }
}
async fn run_async(cli: &Cli) -> Result<CmdOutcome, CliError> {
    match &cli.command {
        Command::Review(args) => run_review_cmd(args).await,
        Command::Render(args) => {
            run_render(&args.input, &args.output)?;
            Ok(CmdOutcome::silent())
        }
        Command::Feedback(args) => match &args.command {
            FeedbackCommand::Validate(check) => {
                crate::feedback_cmd::run_feedback_validate(check).await
            }
            FeedbackCommand::Inspect(check) => {
                crate::feedback_cmd::run_feedback_inspect(check).await
            }
        },
        Command::Provider(args) => match &args.command {
            ProviderCommand::List(probe) => run_provider_list(&probe.repo).await,
            ProviderCommand::Check { provider, probe } => {
                run_provider_check(provider, &probe.repo).await
            }
        },
        Command::Deploy(args) => match &args.command {
            DeployCommand::Publish(publish) => crate::deploy_cmd::run_publish(publish).await,
            DeployCommand::Teardown(teardown) => crate::deploy_cmd::run_teardown(teardown).await,
        },
        Command::Doctor(probe) => run_doctor(&probe.repo).await,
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
    match runtime.block_on(run_async(&cli)) {
        Ok(outcome) => {
            if cli.json {
                println!("{}", outcome.json);
            } else if !outcome.human.is_empty() {
                println!("{}", outcome.human);
            }
            ExitCode::SUCCESS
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
