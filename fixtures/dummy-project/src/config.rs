//! Configuration parsing helpers.

// Feature-branch version: the fallible parse was replaced with `unwrap`,
// so a malformed value panics instead of returning an error.
pub fn parse_port(raw: &str) -> u16 {
    raw.parse().unwrap()
}
