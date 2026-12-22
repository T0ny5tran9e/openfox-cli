//! Explicit-domain Surge publishing (`--host-html` on `render`/`show`).
//!
//! Surge is invoked as a subprocess (`surge <dir> <domain>`), the
//! complete non-interactive workflow from <https://surge.sh/docs/agents.md>:
//! credentials come from the `SURGE_TOKEN` environment variable or a
//! saved surge login (both inherited through the child environment, so
//! the token never appears in argv or transcripts), stdin is null so
//! surge aborts instead of prompting when credentials are missing, and
//! child output is captured and token-redacted before it can enter a
//! diagnostic. A `surge` binary on PATH is preferred; when it is absent
//! the fallback is `npx --yes surge@latest`.
//!
//! The HTML file is staged as `index.html` in a fresh temp directory:
//! surge publishes a directory, writes its `CNAME` file into the
//! published directory, and serves `index.html` at the domain root, so
//! staging keeps the operator's output directory untouched. Nothing
//! here runs unless the caller passes an explicit domain; the published
//! page is public at `https://<domain>`.

use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::error::{DeployError, redact};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Shared bare-host validation core. On error returns the reason; the
/// public wrappers format it with their own context prefix. When
/// `strip_trailing_dot` is set, exactly one trailing dot is removed
/// before validation (FQDN root dot for configured base domains).
fn validate_bare_host(
    raw: &str,
    strip_trailing_dot: bool,
    no_dot_reason: &'static str,
) -> Result<String, &'static str> {
    let mut normalized = raw.trim().to_ascii_lowercase();
    if strip_trailing_dot && let Some(stripped) = normalized.strip_suffix('.') {
        normalized = stripped.to_owned();
    }
    if normalized.is_empty() {
        return Err("domain is empty");
    }
    if normalized.contains("://")
        || normalized.contains('/')
        || normalized.contains('\\')
        || normalized.contains('@')
        || normalized.contains(':')
        || normalized.contains('*')
        || normalized
            .chars()
            .any(|c| c.is_whitespace() || c.is_control())
    {
        return Err("pass only the host name, without scheme, path, port, userinfo, or wildcard");
    }
    if !normalized
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
    {
        return Err("domain may only contain letters, digits, '.', and '-'");
    }
    if !normalized.contains('.') {
        return Err(no_dot_reason);
    }
    if normalized.len() > 253 {
        return Err("domain exceeds 253 characters");
    }
    for label in normalized.split('.') {
        if label.len() > 63 {
            return Err("each label must be at most 63 characters");
        }
        let valid_label = !label.is_empty()
            && label
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphanumeric())
            && label
                .chars()
                .last()
                .is_some_and(|c| c.is_ascii_alphanumeric());
        if !valid_label {
            return Err("each dot-separated label must start and end with a letter or digit");
        }
    }
    Ok(normalized)
}

/// Validate and normalize an explicit publish domain: a bare host name
/// such as `my-review.surge.sh` (no scheme, path, userinfo, or port),
/// lowercased. A malformed domain is invalid input (CLI exit 2), raised
/// before any rendering, storing, or subprocess work by the callers.
pub fn validate_host_domain(domain: &str) -> Result<String, DeployError> {
    validate_bare_host(
        domain,
        false,
        "domain must contain a dot, e.g. my-review.surge.sh",
    )
    .map_err(|why| {
        DeployError::InvalidInput(format!(
            "--host-html expects a bare domain like my-review.surge.sh ({why}): '{domain}'"
        ))
    })
}

/// Validate and normalize a configured Surge base domain
/// (`OPENFOX_SURGE_BASE_DOMAIN`): trim, lowercase, strip one trailing
/// dot, then the same bare-host rules as [`validate_host_domain`]
/// (no scheme/path/port/userinfo/wildcard/whitespace/control, only
/// `[a-z0-9.-]`, must contain a dot, non-empty labels starting and
/// ending alphanumeric, labels at most 63 chars, total at most 253).
/// Errors name `OPENFOX_SURGE_BASE_DOMAIN`.
pub fn validate_base_domain(raw: &str) -> Result<String, DeployError> {
    validate_bare_host(raw, true, "domain must contain a dot, e.g. previews.example.com")
        .map_err(|why| {
            DeployError::InvalidInput(format!(
                "OPENFOX_SURGE_BASE_DOMAIN expects a bare domain like previews.example.com ({why}): '{raw}'"
            ))
        })
}

/// The surge invocations to try, in order, as `(program, args)`: the
/// installed `surge` CLI first, then `npx --yes surge@latest`.
pub(crate) fn surge_attempts(dir: &Path, domain: &str) -> Vec<(String, Vec<String>)> {
    let dir = dir.display().to_string();
    vec![
        ("surge".to_owned(), vec![dir.clone(), domain.to_owned()]),
        (
            "npx".to_owned(),
            vec![
                "--yes".to_owned(),
                "surge@latest".to_owned(),
                dir,
                domain.to_owned(),
            ],
        ),
    ]
}

/// Last few non-empty lines of captured child output, for error messages.
fn tail_lines(bytes: &[u8], max_lines: usize) -> String {
    let text = String::from_utf8_lossy(bytes);
    let lines: Vec<&str> = text
        .lines()
        .filter(|line| !line.trim().is_empty())
        .collect();
    let start = lines.len().saturating_sub(max_lines);
    lines[start.min(lines.len())..].join(" | ")
}

/// Run surge against a staged directory; a missing binary falls through
/// to the next attempt, any other failure is a `SurgeCommand` error
/// with the child's trailing diagnostics (token-redacted).
fn run_surge(dir: &Path, domain: &str) -> Result<(), DeployError> {
    let secrets: Vec<String> = std::env::var(crate::surge::SURGE_TOKEN_ENV_VAR)
        .ok()
        .filter(|v| !v.trim().is_empty())
        .into_iter()
        .collect();
    let mut not_found: Vec<String> = Vec::new();
    for (program, args) in surge_attempts(dir, domain) {
        let child = Command::new(&program)
            .args(&args)
            .stdin(Stdio::null())
            .output();
        match child {
            Ok(output) if output.status.success() => return Ok(()),
            Ok(output) => {
                let mut detail = tail_lines(&output.stderr, 3);
                if detail.is_empty() {
                    detail = tail_lines(&output.stdout, 3);
                }
                let code = output
                    .status
                    .code()
                    .map_or_else(|| "terminated-by-signal".to_owned(), |c| c.to_string());
                return Err(DeployError::SurgeCommand {
                    operation: "publish".to_owned(),
                    status: code,
                    stderr: redact(&detail, &secrets),
                });
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                not_found.push(program);
            }
            Err(err) => {
                return Err(DeployError::SurgeCommand {
                    operation: "publish".to_owned(),
                    status: "spawn-failed".to_owned(),
                    stderr: redact(&err.to_string(), &secrets),
                });
            }
        }
    }
    Err(DeployError::SurgeCliNotFound {
        looked_for: not_found.join(", "),
    })
}

/// Publish the HTML at `html_path` to `domain` on surge.sh and return
/// the public URL. The file is staged as `index.html` in a temp
/// directory, which is removed afterwards; the operator's file is
/// never modified.
pub fn publish_html_file(html_path: &Path, domain: &str) -> Result<String, DeployError> {
    let domain = validate_host_domain(domain)?;
    let sequence = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let stage: PathBuf =
        std::env::temp_dir().join(format!("openfox-host-{}-{sequence}", std::process::id()));
    let staged = stage.join("index.html");
    let result = (|| -> Result<(), DeployError> {
        std::fs::create_dir_all(&stage).map_err(|e| {
            DeployError::Staging(crate::error::trim_message(&format!(
                "create {}: {e}",
                stage.display()
            )))
        })?;
        std::fs::copy(html_path, &staged).map_err(|e| {
            DeployError::Staging(format!("copy of '{}' failed: {e}", html_path.display()))
        })?;
        run_surge(&stage, &domain)
    })();
    let _ = std::fs::remove_dir_all(&stage);
    result.map(|()| format!("https://{domain}"))
}

#[cfg(test)]
mod tests {
    use super::{publish_html_file, surge_attempts, validate_base_domain, validate_host_domain};
    use crate::error::DeployError;
    use std::path::Path;

    #[test]
    fn valid_domains_normalize_to_lowercase() {
        assert_eq!(
            validate_host_domain("my-review.surge.sh").expect("valid"),
            "my-review.surge.sh"
        );
        assert_eq!(
            validate_host_domain("  My-App.Example.COM ").expect("valid"),
            "my-app.example.com"
        );
    }

    #[test]
    fn malformed_domains_are_invalid_input() {
        for domain in [
            "",
            "https://my-app.surge.sh",
            "my-app.surge.sh/review.html",
            "user@my-app.surge.sh",
            "my-app.surge.sh:443",
            "nodot",
            "-bad.surge.sh",
            "bad-.surge.sh",
            "a..surge.sh",
            ".surge.sh",
            "my app.surge.sh",
            "under_score.surge.sh",
        ] {
            let err = validate_host_domain(domain).expect_err(domain);
            assert!(
                matches!(err, DeployError::InvalidInput(_)),
                "{domain:?}: {err:?}"
            );
            assert_eq!(err.exit_code(), 2, "{domain:?}: {err}");
        }
    }

    #[test]
    fn base_domains_strip_one_trailing_dot_and_name_env_var_on_error() {
        assert_eq!(
            validate_base_domain("  Previews.Example.COM. ").expect("valid"),
            "previews.example.com"
        );
        for domain in [
            "",
            ".",
            "previews.example.com..",
            "https://previews.example.com",
            "previews.example.com/x",
            "user@previews.example.com",
            "previews.example.com:443",
            "*.example.com",
            "nodot",
            "-bad.example.com",
            "a..example.com",
            "pre views.example.com",
            "under_score.example.com",
            &format!("{}.example.com", "a".repeat(64)),
        ] {
            let domain: &str = domain;
            let err = validate_base_domain(domain).expect_err(domain);
            assert!(
                matches!(err, DeployError::InvalidInput(_)),
                "{domain:?}: {err:?}"
            );
            assert!(
                err.to_string().contains("OPENFOX_SURGE_BASE_DOMAIN"),
                "{domain:?}: {err}"
            );
        }
        let too_long = format!(
            "{}.{}.{}.{}",
            "a".repeat(63),
            "b".repeat(63),
            "c".repeat(63),
            "d".repeat(63)
        );
        assert!(validate_base_domain(&too_long).is_err());
    }

    #[test]
    fn surge_attempts_prefer_installed_cli_then_npx() {
        let attempts = surge_attempts(Path::new("/tmp/stage"), "my-app.surge.sh");
        assert_eq!(attempts.len(), 2);
        assert_eq!(attempts[0].0, "surge");
        assert_eq!(attempts[0].1, ["/tmp/stage", "my-app.surge.sh"]);
        assert_eq!(attempts[1].0, "npx");
        assert_eq!(
            attempts[1].1,
            ["--yes", "surge@latest", "/tmp/stage", "my-app.surge.sh"]
        );
    }

    #[test]
    fn missing_html_file_is_staging_failure() {
        let missing = Path::new("/definitely/missing/openfox-host-test.html");
        let err = publish_html_file(missing, "my-app.surge.sh").expect_err("copy must fail");
        assert!(matches!(err, DeployError::Staging(_)), "{err:?}");
        assert_eq!(err.exit_code(), 1);
        assert!(err.to_string().contains("staging"), "{err}");
    }
}
