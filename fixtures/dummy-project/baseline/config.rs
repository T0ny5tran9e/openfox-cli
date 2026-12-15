//! Configuration parsing helpers.

// Baseline (pre-change) version, kept for reference only. This file lives
// outside `src/` and is never compiled.
pub fn parse_port(raw: Option<&str>) -> Result<u16, String> {
    let raw = raw.ok_or_else(|| "missing port configuration".to_string())?;
    raw.parse::<u16>()
        .map_err(|err| format!("invalid port configuration: {err}"))
}
