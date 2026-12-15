//! Surge CLI spawning: argv-only, token via child env only, child
//! output token-redacted before it can enter a diagnostic.

use std::process::{Command, Stdio};

use crate::error::{DeployError, redact, trim_message};
use crate::registry::RegistryStore;
use crate::surge::{SURGE_TOKEN_ENV_VAR, SurgeProvider};

impl<S: RegistryStore + Sync> SurgeProvider<S> {
    pub(crate) fn run_surge(&self, args: &[String], operation: &str) -> Result<(), DeployError> {
        let token = self.resolve_token();
        if self.require_token() && token.is_none() {
            return Err(DeployError::MissingSurgeToken);
        }
        let secrets: Vec<String> = token.iter().cloned().collect();
        let mut command = Command::new(self.executable());
        command.args(args).stdin(Stdio::null());
        if let Some(dir) = self.working_dir() {
            command.current_dir(dir);
        }
        if let Some(token) = &token {
            command.env(SURGE_TOKEN_ENV_VAR, token);
        }
        // ponytail: blocking spawn inside the async trait. Trusted jobs
        // are short-lived single publishes; the CI job timeout bounds a
        // hung CLI. Add an async process + timeout if a caller ever
        // publishes concurrently.
        let output = command.output().map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                DeployError::MissingExecutable {
                    executable: self.executable().display().to_string(),
                }
            } else {
                DeployError::SurgeCommand {
                    operation: operation.to_owned(),
                    status: "spawn-failed".to_owned(),
                    stderr: trim_message(&redact(&e.to_string(), &secrets)),
                }
            }
        })?;
        if output.status.success() {
            return Ok(());
        }
        Err(DeployError::SurgeCommand {
            operation: operation.to_owned(),
            status: output
                .status
                .code()
                .map_or_else(|| "terminated-by-signal".to_owned(), |c| c.to_string()),
            stderr: trim_message(&redact(&String::from_utf8_lossy(&output.stderr), &secrets)),
        })
    }
}
