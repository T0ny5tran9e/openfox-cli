//! Random deployment labels (spec §13): 128-bit CSPRNG, hex encoded,
//! never derived from caller data.

use std::io::Read;

use crate::error::DeployError;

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

/// Surge domain for one minted label: `pr-<pr_number>-<label>.surge.sh`.
pub fn domain_for(pr_number: u64, label: &str) -> String {
    format!("pr-{pr_number}-{label}.surge.sh")
}
