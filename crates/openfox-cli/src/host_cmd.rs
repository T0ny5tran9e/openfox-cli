//! `--host-html` shim: explicit-domain Surge publishing lives in
//! openfox-deploy (`host` module); this module only maps its errors
//! onto the CLI exit-code contract (invalid domain 2, publish
//! failures 1 with the local HTML kept by the callers).

use std::path::Path;

use openfox_deploy::DeployError;

use crate::error::CliError;

fn map_host(err: DeployError) -> CliError {
    let message = err.to_string();
    match err.exit_code() {
        2 => CliError::InvalidArgs(message),
        _ => CliError::General(message),
    }
}

pub(crate) fn validate_host_domain(domain: &str) -> Result<String, CliError> {
    openfox_deploy::validate_host_domain(domain).map_err(map_host)
}

pub(crate) fn host_html(html_path: &Path, domain: &str) -> Result<String, CliError> {
    openfox_deploy::publish_html_file(html_path, domain).map_err(map_host)
}
