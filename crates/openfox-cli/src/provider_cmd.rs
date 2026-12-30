use std::path::Path;

use openfox_agent::{FlagValues, resolve_api_key_from_env};

use crate::CmdOutcome;
use crate::config::{KnownProvider, SoftResolve, resolve_soft_config, unknown_provider_error};
use crate::error::CliError;
use crate::probes::{
    Probe, direct_detail, probe_claude, probe_known, probe_opencode, probe_version_cmd,
};

/// `openfox provider list`: every known provider with its configured
/// role (primary / fallback / not configured) and probed local
/// status. No network. Missing provider/model in config is reported
/// state, not failure; malformed config exits 2.
pub(crate) async fn run_provider_list(repo: &Path) -> Result<CmdOutcome, CliError> {
    let soft = resolve_soft_config(FlagValues::default(), repo);
    let config = match &soft {
        SoftResolve::Ready(config) => Some(config),
        SoftResolve::MissingField(_) => None,
        SoftResolve::Fatal(err) => {
            return Err(match err {
                CliError::InvalidArgs(msg) => CliError::InvalidArgs(msg.clone()),
                other => CliError::General(other.to_string()),
            });
        }
    };
    let mut rows: Vec<serde_json::Value> = Vec::new();
    let mut lines: Vec<String> = Vec::new();
    for kind in KnownProvider::ALL {
        let (role, model): (&str, String) = match config {
            Some(config) if KnownProvider::parse(&config.provider) == Some(kind) => {
                ("primary", config.model.clone())
            }
            Some(config)
                if config.fallback.enabled
                    && config
                        .fallback
                        .providers
                        .iter()
                        .any(|name| KnownProvider::parse(name) == Some(kind)) =>
            {
                ("fallback", config.model.clone())
            }
            _ => ("not-configured", "-".to_owned()),
        };
        let detail = match kind {
            KnownProvider::Direct => direct_detail(config),
            _ => probe_known(kind).await.detail(),
        };
        lines.push(format!(
            "{}: role={role} model={model} status={detail}",
            kind.label()
        ));
        rows.push(serde_json::json!({
            "name": kind.label(),
            "canonical": kind.canonical(),
            "role": role,
            "model": model,
            "detail": detail,
        }));
    }
    if let SoftResolve::MissingField(field) = &soft {
        lines.push(format!(
            "config: missing required field '{field}' (set OPENFOX_LLM_PROVIDER/OPENFOX_LLM_MODEL or .openfox/config.toml)"
        ));
    }
    let json = serde_json::json!({
        "providers": rows,
        "configured_provider": config.map(|c| c.provider.clone()),
        "model": config.map(|c| c.model.clone()),
    });
    Ok(CmdOutcome {
        human: lines.join("\n"),
        json: json.to_string(),
        exit_code: 0,
    })
}

/// `openfox provider check <provider>`: probe exactly one provider.
/// Present -> exit 0 with the probed version/capability; absent or
/// unavailable -> exit 3 (typed provider failure, §14.2); unknown
/// name or malformed config -> exit 2.
pub(crate) async fn run_provider_check(name: &str, repo: &Path) -> Result<CmdOutcome, CliError> {
    let kind = KnownProvider::parse(name).ok_or_else(|| unknown_provider_error(name))?;
    let soft = resolve_soft_config(
        FlagValues {
            provider: Some(kind.canonical().to_owned()),
            ..FlagValues::default()
        },
        repo,
    );
    // A check must work even when the global config lacks provider/
    // model: supply the checked name so only genuinely malformed
    // files (fatal) or a missing model for direct matter below.
    let config = match &soft {
        SoftResolve::Ready(config) => Some(config.clone()),
        SoftResolve::MissingField(_) => None,
        SoftResolve::Fatal(err) => {
            return Err(match err {
                CliError::InvalidArgs(msg) => CliError::InvalidArgs(msg.clone()),
                other => CliError::General(other.to_string()),
            });
        }
    };
    if kind == KnownProvider::Direct {
        let detail = direct_detail(config.as_ref());
        let usable = config
            .as_ref()
            .is_some_and(|c| c.api_key_env.is_some() && resolve_api_key_from_env(c).is_some());
        if !usable {
            return Err(CliError::Provider(format!(
                "provider check direct: {detail}"
            )));
        }
        let json = serde_json::json!({
            "provider": "direct",
            "status": "present",
            "detail": detail,
        });
        return Ok(CmdOutcome {
            human: format!("direct: {detail}"),
            json: json.to_string(),
            exit_code: 0,
        });
    }
    let probe = probe_known(kind).await;
    match &probe {
        Probe::Present(detail) => {
            let json = serde_json::json!({
                "provider": kind.label(),
                "status": "present",
                "detail": detail,
            });
            Ok(CmdOutcome {
                human: format!("{}: {detail}", kind.label()),
                json: json.to_string(),
                exit_code: 0,
            })
        }
        Probe::Absent => Err(CliError::Provider(format!(
            "provider check {}: executable '{}' not found on PATH",
            kind.label(),
            kind.executable().unwrap_or_default()
        ))),
        Probe::Unavailable(reason) => Err(CliError::Provider(format!(
            "provider check {}: {reason}",
            kind.label()
        ))),
    }
}

/// `openfox doctor`: one line per local tool (opencode, pi, claude,
/// git) with probed presence + version or an honest absent /
/// unavailable state, plus config validity. Absences are warnings:
/// doctor exits 0 when it ran. Malformed config (parse/read/invalid
/// value) exits 2; a missing provider/model field is a reported
/// line, not a failure (doctor exists to surface it).
pub(crate) async fn run_doctor(repo: &Path) -> Result<CmdOutcome, CliError> {
    let soft = resolve_soft_config(FlagValues::default(), repo);
    let config_line = match &soft {
        SoftResolve::Ready(config) => format!(
            "config: valid (provider={} model={})",
            config.provider, config.model
        ),
        SoftResolve::MissingField(field) => format!(
            "config: missing required field '{field}' (set OPENFOX_LLM_PROVIDER/OPENFOX_LLM_MODEL or .openfox/config.toml)"
        ),
        SoftResolve::Fatal(err) => {
            return Err(match err {
                CliError::InvalidArgs(msg) => CliError::InvalidArgs(msg.clone()),
                other => CliError::General(other.to_string()),
            });
        }
    };
    // ADR-0033: is the effective project config git-tracked (can it
    // arrive via a same-repo PR)? Only a tracked file setting
    // `[llm] base_url` earns the warning — that value redirects LLM
    // traffic and must be https (enforced at resolve time).
    let config_path = crate::config::effective_project_config_path(repo);
    let tracked = crate::config::config_tracked(repo, &config_path);
    let mut config_warnings: Vec<&str> = Vec::new();
    if tracked && crate::config::project_sets_base_url(&config_path) {
        config_warnings.push("base_url");
    }
    let tracked_label = if tracked {
        "git-tracked"
    } else {
        "not git-tracked"
    };
    let config_file_line = format!("config file: {} ({tracked_label})", config_path.display());
    let standalone_opt_in =
        matches!(&soft, SoftResolve::Ready(c) if c.opencode_standalone == Some(true));
    let tools: [(&str, Probe); 4] = [
        ("opencode", probe_opencode(standalone_opt_in).await),
        ("pi", probe_version_cmd("pi").await),
        ("claude", probe_claude().await),
        ("git", probe_version_cmd("git").await),
    ];
    let mut lines: Vec<String> = vec![
        "openfox doctor".to_owned(),
        config_line.clone(),
        config_file_line,
    ];
    for warning in &config_warnings {
        lines.push(format!(
            "warning: committed config sets [{warning}] — https only (http accepted for loopback); flag/env/user config overrides it"
        ));
    }
    let mut entries: Vec<serde_json::Value> = Vec::new();
    for (name, probe) in &tools {
        lines.push(format!("{name}: {}", probe.detail()));
        entries.push(serde_json::json!({
            "name": name,
            "status": probe.status(),
            "detail": probe.detail(),
        }));
    }
    let json = serde_json::json!({
        "tools": entries,
        "config_tracked": tracked,
        "config_warnings": config_warnings,
        "config": match &soft {
            SoftResolve::Ready(config) => serde_json::json!({
                "status": "valid",
                "provider": config.provider.clone(),
                "model": config.model.clone(),
            }),
            SoftResolve::MissingField(field) => serde_json::json!({
                "status": "missing-field",
                "field": field,
            }),
            SoftResolve::Fatal(_) => serde_json::Value::Null,
        },
    });
    Ok(CmdOutcome {
        human: lines.join("\n"),
        json: json.to_string(),
        exit_code: 0,
    })
}
