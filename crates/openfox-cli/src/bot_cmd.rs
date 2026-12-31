use std::io::Read;
use std::path::PathBuf;

use openfox_forge::{Forge, ForgeError, REVIEW_MARKER, RepoRef};
use serde::Deserialize;

use crate::CmdOutcome;
use crate::error::CliError;

pub const BOT_USAGE: &str = "usage: /openfox review|describe|ask <question>|fix|help";

#[derive(Debug, Clone, clap::Args)]
pub struct BotArgs {
    /// Repository as owner/name (or set `repo` in the event JSON).
    #[arg(long)]
    pub repo: Option<String>,
    /// Read normalized event JSON from this file instead of stdin.
    #[arg(long)]
    pub event: Option<PathBuf>,
    /// Forge API base URL override (tests/enterprise). Env OPENFOX_FORGE_API_BASE also works.
    #[arg(long)]
    pub api_base: Option<String>,
    /// Review lens (senior|socratic|security|performance|scope-guard).
    #[arg(long)]
    pub lens: Option<String>,
    /// Tone (balanced|direct|supportive).
    #[arg(long)]
    pub tone: Option<String>,
    /// Debias first pass (redact title/body).
    #[arg(long)]
    pub debias: bool,
}

/// Normalized comment event (forge webhook/Action translates to this).
#[derive(Debug, Clone, Deserialize)]
pub struct BotEvent {
    pub forge: String,
    pub pr: u64,
    pub comment_body: String,
    #[allow(dead_code)]
    pub author: String,
    pub head_sha: String,
    #[serde(default)]
    pub repo: Option<String>,
    #[serde(default)]
    pub fork: bool,
    #[serde(default)]
    pub author_collaborator: Option<bool>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub body: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BotCommand {
    Review,
    Describe,
    Ask(String),
    Fix,
    Help,
}

impl BotCommand {
    pub fn name(&self) -> &'static str {
        match self {
            Self::Review => "review",
            Self::Describe => "describe",
            Self::Ask(_) => "ask",
            Self::Fix => "fix",
            Self::Help => "help",
        }
    }
    pub fn requires_write(&self) -> bool {
        // All bot replies are comment posts (write). We keep this explicit.
        true
    }
}

pub fn parse_command(comment_body: &str) -> Result<BotCommand, CliError> {
    let line = comment_body
        .lines()
        .map(str::trim)
        .find(|l| l.to_ascii_lowercase().starts_with("/openfox"))
        .ok_or_else(|| CliError::InvalidArgs(format!("no /openfox command found; {BOT_USAGE}")))?;
    let mut parts = line.split_whitespace();
    let _prefix = parts.next(); // /openfox
    let Some(sub) = parts.next() else {
        return Ok(BotCommand::Help);
    };
    match sub.to_ascii_lowercase().as_str() {
        "review" => Ok(BotCommand::Review),
        "describe" => Ok(BotCommand::Describe),
        "ask" => {
            let q = parts.collect::<Vec<_>>().join(" ");
            if q.trim().is_empty() {
                return Err(CliError::InvalidArgs(
                    "usage: /openfox ask <question>".to_owned(),
                ));
            }
            Ok(BotCommand::Ask(q))
        }
        "fix" => Ok(BotCommand::Fix),
        "help" => Ok(BotCommand::Help),
        other => Err(CliError::InvalidArgs(format!(
            "unknown /openfox command '{other}'; {BOT_USAGE}"
        ))),
    }
}

fn parse_repo(repo: &str) -> Result<RepoRef, CliError> {
    let (owner, name) = repo.split_once('/').ok_or_else(|| {
        CliError::InvalidArgs(format!("invalid --repo '{repo}': expected owner/name"))
    })?;
    if owner.is_empty() || name.is_empty() || name.contains('/') {
        return Err(CliError::InvalidArgs(format!(
            "invalid --repo '{repo}': expected owner/name"
        )));
    }
    Ok(RepoRef {
        owner: owner.to_owned(),
        name: name.to_owned(),
    })
}

fn read_event(args: &BotArgs) -> Result<BotEvent, CliError> {
    let text = match &args.event {
        Some(path) => std::fs::read_to_string(path).map_err(|e| CliError::InputUnreadable {
            path: path.clone(),
            reason: e.to_string(),
        })?,
        None => {
            let mut buf = String::new();
            std::io::stdin()
                .read_to_string(&mut buf)
                .map_err(|e| CliError::General(format!("reading stdin: {e}")))?;
            buf
        }
    };
    serde_json::from_str(&text)
        .map_err(|e| CliError::InvalidArgs(format!("invalid event JSON: {e}")))
}

fn env_token(forge: &str) -> Result<String, CliError> {
    let candidates: &[&str] = match forge {
        "github" => &["GITHUB_TOKEN", "GH_TOKEN"],
        "gitlab" => &["GITLAB_TOKEN"],
        "bitbucket" => &["BITBUCKET_TOKEN"],
        "azure" => &["AZURE_DEVOPS_TOKEN", "SYSTEM_ACCESSTOKEN"],
        "gitea" | "forgejo" => &["FORGEJO_TOKEN", "GITEA_TOKEN", "GITHUB_TOKEN"],
        _ => &[
            "GITHUB_TOKEN",
            "GITLAB_TOKEN",
            "BITBUCKET_TOKEN",
            "AZURE_DEVOPS_TOKEN",
        ],
    };
    for name in candidates {
        if let Ok(v) = std::env::var(name) {
            let t = v.trim().to_owned();
            if !t.is_empty() {
                return Ok(t);
            }
        }
    }
    Err(CliError::InvalidArgs(format!(
        "missing forge token env (tried: {})",
        candidates.join(", ")
    )))
}

fn forge_base(forge: &str, arg: Option<&str>) -> String {
    if let Some(v) = arg {
        let t = v.trim();
        if !t.is_empty() {
            return t.to_owned();
        }
    }
    if let Ok(v) = std::env::var("OPENFOX_FORGE_API_BASE") {
        let t = v.trim().to_owned();
        if !t.is_empty() {
            return t;
        }
    }
    match forge {
        "github" => "https://api.github.com".to_owned(),
        "gitlab" => "https://gitlab.com/api/v4".to_owned(),
        "bitbucket" => "https://api.bitbucket.org/2.0".to_owned(),
        "azure" => "https://dev.azure.com".to_owned(),
        "gitea" | "forgejo" => std::env::var("GITHUB_API_URL")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .unwrap_or_else(|| "https://api.github.com".to_owned()),
        _ => "https://api.github.com".to_owned(),
    }
}

fn make_forge(event: &BotEvent, args: &BotArgs) -> Result<AnyForge, CliError> {
    let base = forge_base(&event.forge, args.api_base.as_deref());
    let token = env_token(&event.forge)?;
    match event.forge.as_str() {
        "github" | "gitea" | "forgejo" => {
            let f = openfox_forge::github::GithubForge::new(token, base)
                .map_err(|e| CliError::InvalidArgs(format!("forge client: {e}")))?;
            Ok(AnyForge::Github(f))
        }
        "gitlab" => {
            let f = openfox_forge::gitlab::GitlabForge::new(token, base, false)
                .map_err(|e| CliError::InvalidArgs(format!("forge client: {e}")))?;
            Ok(AnyForge::Gitlab(f))
        }
        "bitbucket" => {
            let f = openfox_forge::bitbucket::BitbucketForge::new(token, base)
                .map_err(|e| CliError::InvalidArgs(format!("forge client: {e}")))?;
            Ok(AnyForge::Bitbucket(f))
        }
        "azure" => {
            let repo_str = args
                .repo
                .clone()
                .or_else(|| event.repo.clone())
                .unwrap_or_default();
            let (org, project) = repo_str.split_once('/').unwrap_or(("org", "project"));
            let f = openfox_forge::azure::AzureForge::new(
                token,
                base,
                org.to_owned(),
                project.to_owned(),
            )
            .map_err(|e| CliError::InvalidArgs(format!("forge client: {e}")))?;
            Ok(AnyForge::Azure(f))
        }
        other => Err(CliError::InvalidArgs(format!(
            "unsupported forge '{other}': expected github|gitlab|gitea|forgejo|bitbucket|azure"
        ))),
    }
}

enum AnyForge {
    Github(openfox_forge::github::GithubForge),
    Gitlab(openfox_forge::gitlab::GitlabForge),
    Bitbucket(openfox_forge::bitbucket::BitbucketForge),
    Azure(openfox_forge::azure::AzureForge),
}

impl AnyForge {
    async fn get_pr_meta(
        &self,
        repo: &RepoRef,
        number: u64,
    ) -> Result<openfox_forge::PrMeta, ForgeError> {
        match self {
            Self::Github(f) => f.get_pr_meta(repo, number).await,
            Self::Gitlab(f) => f.get_pr_meta(repo, number).await,
            Self::Bitbucket(f) => f.get_pr_meta(repo, number).await,
            Self::Azure(f) => f.get_pr_meta(repo, number).await,
        }
    }
    async fn get_pr_diff(&self, repo: &RepoRef, number: u64) -> Result<String, ForgeError> {
        match self {
            Self::Github(f) => f.get_pr_diff(repo, number).await,
            Self::Gitlab(f) => f.get_pr_diff(repo, number).await,
            Self::Bitbucket(f) => f.get_pr_diff(repo, number).await,
            Self::Azure(f) => f.get_pr_diff(repo, number).await,
        }
    }
    async fn list_comments(
        &self,
        repo: &RepoRef,
        number: u64,
    ) -> Result<Vec<openfox_forge::ExistingComment>, ForgeError> {
        match self {
            Self::Github(f) => f.list_comments(repo, number).await,
            Self::Gitlab(f) => f.list_comments(repo, number).await,
            Self::Bitbucket(f) => f.list_comments(repo, number).await,
            Self::Azure(f) => f.list_comments(repo, number).await,
        }
    }
    async fn upsert_summary_comment(
        &self,
        repo: &RepoRef,
        pr_number: u64,
        marker: &str,
        body: &str,
    ) -> Result<openfox_forge::UpsertedComment, ForgeError> {
        match self {
            Self::Github(f) => {
                f.upsert_summary_comment(repo, pr_number, marker, body)
                    .await
            }
            Self::Gitlab(f) => {
                f.upsert_summary_comment(repo, pr_number, marker, body)
                    .await
            }
            Self::Bitbucket(f) => {
                f.upsert_summary_comment(repo, pr_number, marker, body)
                    .await
            }
            Self::Azure(f) => {
                f.upsert_summary_comment(repo, pr_number, marker, body)
                    .await
            }
        }
    }
}

fn is_fork_non_collaborator(event: &BotEvent) -> bool {
    event.fork && !event.author_collaborator.unwrap_or(false)
}

const GUIDANCE: &str = "OpenFox bot: guidance only. This command requires a collaborator on a non-fork PR context. No PR state was changed and no review was submitted.";

fn map_forge_err(e: ForgeError) -> CliError {
    match e {
        ForgeError::StaleHead { expected, actual } => {
            CliError::StaleSha(format!("stale head: expected {expected}, got {actual}"))
        }
        ForgeError::Authentication(msg) => CliError::GitHub(msg),
        ForgeError::Forbidden(msg) => CliError::GitHub(msg),
        ForgeError::InvalidInput(msg) => CliError::InvalidArgs(msg),
        ForgeError::Unsupported(msg) => CliError::General(msg),
        other => CliError::GitHub(other.to_string()),
    }
}

fn history_exchanges(
    comments: &[openfox_forge::ExistingComment],
    budget_chars: usize,
) -> Vec<String> {
    // Keep last 10 exchanges (comment bodies) that look like bot conversation.
    let mut items: Vec<String> = comments
        .iter()
        .filter(|c| c.body.contains("/openfox") || c.body.contains("OpenFox bot:"))
        .map(|c| {
            let mut s = c.body.trim().to_owned();
            if s.len() > 500 {
                s.truncate(500);
                s.push_str("...");
            }
            s
        })
        .collect();
    if items.len() > 10 {
        items = items.split_off(items.len() - 10);
    }
    // token/char budget (rough): keep tail that fits.
    let mut total = 0usize;
    let mut kept_rev: Vec<String> = Vec::new();
    for it in items.iter().rev() {
        if total + it.len() > budget_chars && !kept_rev.is_empty() {
            break;
        }
        total += it.len();
        kept_rev.push(it.clone());
    }
    kept_rev.reverse();
    kept_rev
}

fn render_describe(
    event: &BotEvent,
    diff: &str,
    lens: openfox_review::lens::Lens,
    tone: openfox_review::lens::Tone,
    debias: openfox_review::lens::Debias,
) -> String {
    let files = diff
        .lines()
        .filter(|l| l.starts_with("diff --git "))
        .count();
    let adds = diff
        .lines()
        .filter(|l| l.starts_with('+') && !l.starts_with("+++ "))
        .count();
    let dels = diff
        .lines()
        .filter(|l| l.starts_with('-') && !l.starts_with("--- "))
        .count();
    let (title, _body) = debias.redact(
        event.title.as_deref().unwrap_or("PR"),
        event.body.as_deref(),
    );
    format!(
        "OpenFox bot: describe (read-only)\n\nLens: {} | Tone: {} | Debias: {}\nTitle: {}\nHead: {}\n\nSummary: {} changed file(s), +{} / -{} lines in diff.\n\n{}",
        lens.as_str(),
        tone.as_str(),
        if debias.0 { "on" } else { "off" },
        title,
        event.head_sha,
        files,
        adds,
        dels,
        "No PR state was changed. No review was submitted."
    )
}

fn render_fix(event: &BotEvent, prior: &[openfox_forge::ExistingComment]) -> String {
    // Re-post findings with suggestions only, never applies.
    let mut suggestions: Vec<String> = Vec::new();
    for c in prior {
        if !c.body.contains(REVIEW_MARKER) {
            continue;
        }
        for line in c.body.lines() {
            let t = line.trim();
            if t.starts_with("```suggestion")
                || t.starts_with("suggestion:")
                || t.contains("suggestion")
            {
                suggestions.push(t.chars().take(200).collect());
            }
        }
    }
    if suggestions.is_empty() {
        return format!(
            "OpenFox bot: fix (read-only)\n\nHead: {}\nNo suggestion-marked findings found to re-post. No code was applied. No PR state was changed.",
            event.head_sha
        );
    }
    let mut out = format!(
        "OpenFox bot: fix (read-only, re-post suggestions only — never applies)\n\nHead: {}\nSuggestions (re-posted):\n",
        event.head_sha
    );
    for (i, s) in suggestions.iter().take(20).enumerate() {
        out.push_str(&format!("{}. {}\n", i + 1, s));
    }
    out.push_str("\nNo code was applied. No PR state was changed.");
    out
}

fn render_ask(
    event: &BotEvent,
    question: &str,
    history: &[String],
    lens: openfox_review::lens::Lens,
) -> String {
    let mut out = format!(
        "OpenFox bot: ask (read-only)\n\nLens: {}\nHead: {}\nQuestion: {}\n\n",
        lens.as_str(),
        event.head_sha,
        question
    );
    if !history.is_empty() {
        out.push_str(&format!(
            "Conversation history (last {} exchange(s), budgeted):\n",
            history.len()
        ));
        for (i, h) in history.iter().enumerate() {
            out.push_str(&format!(
                "- [{}] {}\n",
                i + 1,
                h.lines().next().unwrap_or("")
            ));
        }
        out.push('\n');
    }
    out.push_str("Answer: provider-backed Q&A is not configured in this bot invocation; no answer was fabricated. No PR state was changed.");
    out
}

fn render_review(
    event: &BotEvent,
    lens: openfox_review::lens::Lens,
    tone: openfox_review::lens::Tone,
    debias: openfox_review::lens::Debias,
) -> String {
    let block = openfox_review::lens::render_prompt_block(lens, tone, debias);
    format!(
        "OpenFox bot: review (read-only)\n\nHead: {}\n{}\nReview execution requires `openfox review` provider config; this bot command recorded the request but did not run/apply changes. No PR state was changed.",
        event.head_sha,
        block.trim_end()
    )
}

pub async fn run_bot(args: &BotArgs) -> Result<CmdOutcome, CliError> {
    let event = read_event(args)?;
    let cmd = parse_command(&event.comment_body)?;
    let repo_str = args
        .repo
        .clone()
        .or_else(|| event.repo.clone())
        .ok_or_else(|| CliError::InvalidArgs("missing --repo (or event.repo)".to_owned()))?;
    let repo = parse_repo(&repo_str)?;

    let lens = match &args.lens {
        Some(v) => openfox_review::lens::Lens::parse(v)
            .ok_or_else(|| CliError::InvalidArgs(format!("invalid --lens '{v}'")))?,
        None => openfox_review::lens::Lens::default(),
    };
    let tone = match &args.tone {
        Some(v) => openfox_review::lens::Tone::parse(v)
            .ok_or_else(|| CliError::InvalidArgs(format!("invalid --tone '{v}'")))?,
        None => openfox_review::lens::Tone::default(),
    };
    let debias = openfox_review::lens::Debias(args.debias);

    // Help is local-only.
    if matches!(cmd, BotCommand::Help) {
        let body = format!(
            "OpenFox bot: help (read-only)\n\n{BOT_USAGE}\nCommands: review, describe, ask <question>, fix, help\nLenses: senior, socratic, security, performance, scope-guard\nTones: balanced, direct, supportive\nNo PR state was changed."
        );
        return Ok(CmdOutcome {
            human: body.clone(),
            json: serde_json::json!({"status":"ok","code":0,"error":"success","command":"help","reply":body,"posted":false}).to_string(),
            exit_code: 0,
        });
    }

    // Permission gate: fork + non-collaborator + write-required => guidance only, zero write calls.
    if cmd.requires_write() && is_fork_non_collaborator(&event) {
        let body = GUIDANCE.to_owned();
        return Ok(CmdOutcome {
            human: body.clone(),
            json: serde_json::json!({"status":"ok","code":0,"error":"success","command":cmd.name(),"reply":body,"posted":false,"guidance_only":true}).to_string(),
            exit_code: 0,
        });
    }

    let forge = make_forge(&event, args)?;

    // Stale-head guard: compare event head to live PR head. mismatch => exit 8, zero posts.
    let meta = forge
        .get_pr_meta(&repo, event.pr)
        .await
        .map_err(map_forge_err)?;
    if meta.head_sha != event.head_sha {
        return Err(CliError::StaleSha(format!(
            "stale head: event {} != pr head {} (zero posts)",
            event.head_sha, meta.head_sha
        )));
    }

    let reply = match &cmd {
        BotCommand::Help => unreachable!(),
        BotCommand::Describe => {
            let diff = forge
                .get_pr_diff(&repo, event.pr)
                .await
                .map_err(map_forge_err)?;
            render_describe(&event, &diff, lens, tone, debias)
        }
        BotCommand::Ask(q) => {
            let comments = forge
                .list_comments(&repo, event.pr)
                .await
                .map_err(map_forge_err)?;
            let history = history_exchanges(&comments, 4000); // token-budgeted (char proxy)
            render_ask(&event, q, &history, lens)
        }
        BotCommand::Fix => {
            let comments = forge
                .list_comments(&repo, event.pr)
                .await
                .map_err(map_forge_err)?;
            render_fix(&event, &comments)
        }
        BotCommand::Review => render_review(&event, lens, tone, debias),
    };

    let marker = format!("<!-- openfox:bot:{} -->", cmd.name());
    let posted = forge
        .upsert_summary_comment(&repo, event.pr, &marker, &reply)
        .await
        .map_err(map_forge_err)?;

    Ok(CmdOutcome {
        human: reply.clone(),
        json: serde_json::json!({
            "status":"ok","code":0,"error":"success","command":cmd.name(),
            "posted":true,"comment_id":posted.id,"comment_url":posted.html_url,
            "lens":lens.as_str(),"tone":tone.as_str(),"debias":debias.0
        })
        .to_string(),
        exit_code: 0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bot_parse_commands() {
        assert!(matches!(
            parse_command("/openfox review").unwrap(),
            BotCommand::Review
        ));
        assert!(matches!(
            parse_command("/openfox describe").unwrap(),
            BotCommand::Describe
        ));
        match parse_command("/openfox ask what is this?").unwrap() {
            BotCommand::Ask(q) => assert_eq!(q, "what is this?"),
            other => panic!("expected ask, got {other:?}"),
        }
        assert!(matches!(
            parse_command("/openfox fix").unwrap(),
            BotCommand::Fix
        ));
        assert!(matches!(
            parse_command("/openfox help").unwrap(),
            BotCommand::Help
        ));
    }

    #[test]
    fn bot_parse_unknown_command_exits_2_with_usage() {
        let err = parse_command("/openfox xyz").unwrap_err();
        match err {
            CliError::InvalidArgs(msg) => {
                assert!(msg.contains("unknown /openfox command"));
                assert!(msg.contains(BOT_USAGE));
            }
            other => panic!("expected InvalidArgs, got {other:?}"),
        }
        assert_eq!(parse_command("/openfox xyz").unwrap_err().code(), 2);
    }

    #[test]
    fn bot_history_capped_to_last_10_and_budgeted() {
        let comments: Vec<openfox_forge::ExistingComment> = (0..20)
            .map(|i| openfox_forge::ExistingComment {
                id: i,
                body: format!("/openfox ask q{i}"),
                bot_or_collaborator: true,
                html_url: String::new(),
            })
            .collect();
        let got = history_exchanges(&comments, 10_000);
        assert_eq!(got.len(), 10);
        assert!(got.first().unwrap().contains("q10"));
        assert!(got.last().unwrap().contains("q19"));
    }
}
