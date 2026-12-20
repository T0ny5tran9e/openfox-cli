//! Fail-closed structural validation of a rendered review document.
//!
//! [`validate_html_document`] is a pure string check over HTML already
//! produced by this crate: it needs no parser dependency and allocates
//! only the problem list. A document is valid only when every check
//! passes; callers must refuse to write/export a document with any
//! problem.

/// Injection tokens that must not survive rendering (see the module
/// docs in `lib.rs` for what each token expands to).
const INJECTION_TOKENS: [&str; 5] = [
    "@@OPENFOX_CSP@@",
    "@@OPENFOX_TITLE@@",
    "@@OPENFOX_NOSCRIPT@@",
    "@@OPENFOX_RUN_DATA@@",
    "@@OPENFOX_MERMAID@@",
];

/// Exact opening tag of the JSON data block, attribute order included.
const RUN_DATA_OPEN: &str = "<script type=\"application/json\" id=\"run-data\">";
/// Exact closing tag of the JSON data block.
const RUN_DATA_CLOSE: &str = "</script>";
/// Exact app mount tag the template emits.
const APP_MOUNT: &str = "<main id=\"app\">";
/// Top-level run-data keys the template's renderer consumes; a parsed
/// document missing any of them would render blank sections in the
/// browser even though the JSON itself is valid.
const RUN_DATA_KEYS: [&str; 4] = ["prologue", "chapters", "files", "findings"];

/// Validate a rendered review HTML document structurally.
///
/// Returns human-readable problems; an empty vector means the document
/// satisfies every invariant:
///
/// - no leftover `@@OPENFOX_*@@` injection token anywhere;
/// - exactly one `<script type="application/json" id="run-data">`
///   block whose inner text parses as JSON;
/// - the run-data inner text contains no raw `</script`
///   (case-insensitive), so payload text cannot break out of the block;
/// - exactly one `<main id="app"` occurrence;
/// - the trimmed document ends with `</html>`.
#[must_use]
pub fn validate_html_document(html: &str) -> Vec<String> {
    let mut problems: Vec<String> = Vec::new();

    for token in INJECTION_TOKENS {
        if html.contains(token) {
            problems.push(format!("leftover injection token {token} present"));
        }
    }

    let main_count = html.matches(APP_MOUNT).count();
    if main_count != 1 {
        problems.push(format!(
            "expected exactly one {APP_MOUNT} occurrence, found {main_count}"
        ));
    }

    if !html.trim().ends_with("</html>") {
        problems.push("document does not end with </html>".to_owned());
    }

    problems.extend(validate_run_data_block(html));
    problems
}

/// Checks scoped to the `#run-data` JSON block: exactly one block with
/// the exact attribute order the template emits, inner text that
/// parses as JSON, and no raw `</script` breakout inside it.
fn validate_run_data_block(html: &str) -> Vec<String> {
    let mut problems: Vec<String> = Vec::new();

    let open_count = html.matches(RUN_DATA_OPEN).count();
    let id_count = html.matches("id=\"run-data\"").count();
    if open_count != 1 || id_count != 1 {
        problems.push(format!(
            "expected exactly one {RUN_DATA_OPEN} block, found {open_count} \
             (id=\"run-data\" occurrences: {id_count})"
        ));
        return problems;
    }

    let Some(open_at) = html.find(RUN_DATA_OPEN) else {
        problems.push(format!(
            "expected exactly one {RUN_DATA_OPEN} block, found 0"
        ));
        return problems;
    };
    let content_start = open_at + RUN_DATA_OPEN.len();

    // Exact `</script>` closes at or after the block content. The
    // first is the candidate legitimate close; later ones belong to
    // the scripts that follow the data block in the template.
    let mut closes = Vec::new();
    let mut pos = content_start;
    while let Some(at) = html[pos..].find(RUN_DATA_CLOSE) {
        closes.push(pos + at);
        pos += at + RUN_DATA_CLOSE.len();
    }
    let Some(&first_close) = closes.first() else {
        problems.push("run-data block has no closing </script>".to_owned());
        return problems;
    };
    let first_inner = &html[content_start..first_close];

    // Breakout safety: inner text up to the exact close must not
    // contain a raw `</script` in any case. A variant such as
    // `</SCRIPT>` or `</script >` before the exact close is caught
    // here.
    if contains_ascii_case_insensitive(first_inner, "</script") {
        problems.push(
            "run-data block contains raw </script inside its JSON (script breakout)".to_owned(),
        );
        return problems;
    }

    if let Err(parse_err) = serde_json::from_str::<serde_json::Value>(first_inner) {
        // If a later exact close yields parseable JSON, the bytes
        // before it contain an earlier raw `</script>`: payload text
        // broke out of the block and the real close is the later one.
        let broke_out = closes[1..].iter().any(|&close| {
            serde_json::from_str::<serde_json::Value>(&html[content_start..close]).is_ok()
        });
        if broke_out {
            problems.push(
                "run-data block contains raw </script inside its JSON (script breakout)".to_owned(),
            );
        } else {
            problems.push(format!("run-data block is not valid JSON: {parse_err}"));
        }
        return problems;
    }
    if let Ok(serde_json::Value::Object(map)) =
        serde_json::from_str::<serde_json::Value>(first_inner)
    {
        let missing: Vec<&str> = RUN_DATA_KEYS
            .iter()
            .copied()
            .filter(|key| !map.contains_key(*key))
            .collect();
        if !missing.is_empty() {
            problems.push(format!(
                "run-data block is missing top-level keys: {}",
                missing.join(", ")
            ));
        }
    } else {
        problems.push("run-data block is not a JSON object".to_owned());
    }
    problems
}

fn contains_ascii_case_insensitive(haystack: &str, needle: &str) -> bool {
    find_ascii_case_insensitive(haystack, needle, 0).is_some()
}

/// First index at or after `from` where `needle` matches `haystack`
/// ignoring ASCII case. Both inputs are ASCII here, so byte windows
/// are exact and never split a multi-byte character.
fn find_ascii_case_insensitive(haystack: &str, needle: &str, from: usize) -> Option<usize> {
    let hay = haystack.as_bytes();
    let need = needle.as_bytes();
    if need.is_empty() || hay.len() < need.len() || from > hay.len() - need.len() {
        if need.is_empty() {
            return Some(from);
        }
        return None;
    }
    hay[from..]
        .windows(need.len())
        .position(|window| window.eq_ignore_ascii_case(need))
        .map(|offset| from + offset)
}

#[cfg(test)]
mod tests {
    use super::validate_html_document;

    const RUN_DATA_OPEN: &str = "<script type=\"application/json\" id=\"run-data\">";

    /// Smallest document satisfying every invariant.
    fn good_document() -> String {
        format!(
            "<!DOCTYPE html>\n<html lang=\"en\">\n<body>\n\
             <main id=\"app\"><div class=\"loading\">loading</div></main>\n\
             {RUN_DATA_OPEN}{{\"prologue\": {{}}, \"chapters\": [], \"files\": [], \"findings\": []}}</script>\n\
             </body>\n</html>\n"
        )
    }

    fn assert_problem(html: &str, needle: &str) {
        let problems = validate_html_document(html);
        assert!(
            problems.iter().any(|problem| problem.contains(needle)),
            "expected a problem containing {needle:?}, got {problems:?} for {html:?}"
        );
    }

    #[test]
    fn good_document_has_no_problems() {
        assert_eq!(
            validate_html_document(&good_document()),
            Vec::<String>::new()
        );
    }

    #[test]
    fn leftover_injection_token_is_flagged() {
        for token in [
            "@@OPENFOX_CSP@@",
            "@@OPENFOX_TITLE@@",
            "@@OPENFOX_NOSCRIPT@@",
            "@@OPENFOX_RUN_DATA@@",
            "@@OPENFOX_MERMAID@@",
        ] {
            let html = good_document().replacen("</body>", &format!("{token}</body>"), 1);
            assert_problem(&html, token);
        }
    }

    #[test]
    fn missing_or_duplicate_run_data_block_is_flagged() {
        let missing = good_document().replace(RUN_DATA_OPEN, "<script type=\"application/json\">");
        assert_problem(&missing, "exactly one");

        let duplicate = good_document().replacen(
            "</body>",
            &format!("{RUN_DATA_OPEN}{{}}</script></body>"),
            1,
        );
        assert_problem(&duplicate, "exactly one");
    }

    #[test]
    fn broken_json_in_run_data_block_is_flagged() {
        let html = good_document().replace(
            "{\"prologue\": {}, \"chapters\": [], \"files\": [], \"findings\": []}",
            "{not json}",
        );
        assert_problem(&html, "not valid JSON");
    }

    #[test]
    fn missing_run_data_keys_are_flagged() {
        let html = good_document().replace(
            "{\"prologue\": {}, \"chapters\": [], \"files\": [], \"findings\": []}",
            "{\"prologue\": {}, \"chapters\": []}",
        );
        assert_problem(&html, "missing top-level keys: files, findings");

        let not_object = good_document().replace(
            "{\"prologue\": {}, \"chapters\": [], \"files\": [], \"findings\": []}",
            "[1, 2, 3]",
        );
        assert_problem(&not_object, "not a JSON object");
    }

    #[test]
    fn raw_script_close_inside_run_data_is_flagged_as_breakout() {
        for payload in ["x</script>y", "x</SCRIPT>y", "x</script >y"] {
            let html = good_document().replace(
                "\"findings\": []",
                &format!("\"findings\": [\"{payload}\"]"),
            );
            assert_problem(&html, "breakout");
        }
    }

    #[test]
    fn missing_main_is_flagged() {
        let html = good_document().replace("<main id=\"app\">", "<main id=\"other\">");
        assert_problem(&html, "<main id=\"app\"");
    }

    #[test]
    fn truncated_document_is_flagged() {
        let good = good_document();
        let html = &good[..good.len() - "</html>\n".len()];
        assert_problem(html, "</html>");
    }
}
