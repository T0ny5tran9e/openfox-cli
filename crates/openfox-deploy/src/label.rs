//! Random deployment labels (spec §13): 128-bit CSPRNG, hex encoded,
//! never derived from caller data.

use std::io::Read;

use crate::error::DeployError;
use crate::host::validate_base_domain;

const LABEL_BYTES: usize = 16;

/// Mint a 128-bit CSPRNG label as 32 lowercase hex chars from
/// `/dev/urandom`. The value is independent of every caller input: it is
/// never derived from PR number, repository, SHA, or artifact content.
pub fn mint_label_hex() -> Result<String, DeployError> {
    let mut buf = [0u8; LABEL_BYTES];
    let mut source = std::fs::File::open("/dev/urandom")
        .map_err(|e| DeployError::LabelGeneration(format!("open /dev/urandom: {e}")))?;
    source
        .read_exact(&mut buf)
        .map_err(|e| DeployError::LabelGeneration(format!("read /dev/urandom: {e}")))?;
    Ok(buf.iter().map(|b| format!("{b:02x}")).collect())
}

/// Normalize a repository name into a DNS-label slug: ASCII only,
/// lowercased; alphanumeric and hyphen are kept, every other ASCII
/// character becomes a hyphen, hyphen runs collapse, and leading/
/// trailing hyphens are trimmed. Empty results are invalid input.
pub fn repository_slug(raw: &str) -> Result<String, DeployError> {
    if !raw.is_ascii() {
        return Err(DeployError::InvalidInput(format!(
            "repository_name must be ASCII: '{raw}'"
        )));
    }
    let mut slug = String::with_capacity(raw.len());
    for c in raw.chars() {
        let mapped = if c.is_ascii_alphanumeric() || c == '-' {
            c.to_ascii_lowercase()
        } else {
            '-'
        };
        if mapped == '-' && slug.ends_with('-') {
            continue;
        }
        slug.push(mapped);
    }
    let slug = slug.trim_matches('-').to_owned();
    if slug.is_empty() {
        return Err(DeployError::InvalidInput(format!(
            "repository_name must contain at least one letter or digit: '{raw}'"
        )));
    }
    Ok(slug)
}

/// Surge domain for one deployment:
/// `pr-{pr_number}-{deployment_id}-{repository_slug}.{base_domain}`,
/// where `deployment_id` is exactly 32 lowercase hex chars (the secret
/// random component) and `base_domain` passes
/// [`validate_base_domain`]. `pr_number`, the repository slug, and the
/// base are public configured naming components. When the slug would
/// overflow the 63-char label it is shortened with a `-r{repository_id}`
/// suffix so the shortened slug still carries the repository identity
/// (full-domain uniqueness rests on the deployment_id, not the slug).
pub fn domain_for(
    pr_number: u64,
    repository_name: &str,
    repository_id: u64,
    deployment_id: &str,
    base_domain: &str,
) -> Result<String, DeployError> {
    if pr_number == 0 {
        return Err(DeployError::InvalidInput(
            "pr_number must be non-zero".to_owned(),
        ));
    }
    if repository_id == 0 {
        return Err(DeployError::InvalidInput(
            "repository_id must be non-zero".to_owned(),
        ));
    }
    if deployment_id.len() != 32
        || !deployment_id
            .chars()
            .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c))
    {
        return Err(DeployError::InvalidInput(format!(
            "deployment_id must be exactly 32 lowercase hex characters: '{deployment_id}'"
        )));
    }
    let base = validate_base_domain(base_domain)?;
    let slug = repository_slug(repository_name)?;
    // "pr-" + pr digits + "-" + 32-char deployment_id + "-" = 37 + digits.
    let budget = 63usize - (37 + pr_number.to_string().len());
    let slug_part = if slug.len() > budget {
        let suffix = format!("-r{repository_id}");
        if suffix.len() >= budget {
            return Err(DeployError::InvalidInput(format!(
                "repository slug cannot be shortened to fit the domain label for repository_id {repository_id}"
            )));
        }
        let prefix_len = budget - suffix.len();
        let prefix = slug[..prefix_len].trim_end_matches('-');
        if prefix.is_empty() {
            return Err(DeployError::InvalidInput(format!(
                "repository slug cannot be shortened to fit the domain label: '{repository_name}'"
            )));
        }
        format!("{prefix}{suffix}")
    } else {
        slug
    };
    let label = format!("pr-{pr_number}-{deployment_id}-{slug_part}");
    if label.len() > 63 {
        return Err(DeployError::InvalidInput(format!(
            "domain label exceeds 63 characters: '{label}'"
        )));
    }
    let domain = format!("{label}.{base}");
    if domain.len() > 253 {
        return Err(DeployError::InvalidInput(format!(
            "domain exceeds 253 characters: '{domain}'"
        )));
    }
    Ok(domain)
}
