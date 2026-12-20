//! HTML escaping, JSON data-block neutralization, and CSP hash helpers.

use base64::{Engine as _, engine::general_purpose::STANDARD};
use sha2::{Digest, Sha256};

/// Escape text for HTML content and double-quoted attribute values.
/// This is the audited equivalent of the spec §6 `html-escape` row: the
/// five markup-significant characters are escaped, `&` first.
pub(crate) fn escape_html(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

/// Neutralize a serialized JSON document for embedding in a script data
/// block. Every `<`, `>`, and `&` in serialized JSON occurs inside a string
/// literal, so unicode-escaping them keeps the JSON valid and decodable to
/// the identical value while making `</script>` breakouts impossible.
pub(crate) fn neutralize_json(json: &str) -> String {
    json.replace('<', "\\u003c")
        .replace('>', "\\u003e")
        .replace('&', "\\u0026")
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029")
}

pub(crate) fn sha256_base64(bytes: &str) -> String {
    STANDARD.encode(Sha256::digest(bytes.as_bytes()))
}
