//! Suggestion validation helpers (pure, no I/O).
//!
//! Relevance gate ported from aryanbrite `reviewer.ts:suggestionLooksRelevant`
//! (verified reference): split suggestion into tokens, keep tokens with len>2,
//! consider first 40; relevant iff any token appears in the (lowercased) file
//! content. No network, no fetch.

/// Returns `true` when `suggestion` looks relevant to `file_content`.
///
/// Rules (ported from aryanbrite `suggestionLooksRelevant`):
/// - tokenize suggestion on non-word chars (`/\\W+/` equivalent)
/// - lowercase tokens, drop tokens with length <= 2
/// - consider only the first 40 kept tokens
/// - relevant if any such token is contained in lowercased `file_content`
/// - no tokens => `false`
#[must_use]
pub fn suggestion_looks_relevant(suggestion: &str, file_content: &str) -> bool {
    let haystack = file_content.to_lowercase();
    suggestion
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .filter(|t| !t.is_empty())
        .map(|t| t.to_lowercase())
        .filter(|t| t.chars().count() > 2)
        .take(40)
        .any(|t| haystack.contains(&t))
}

/// Returns `true` when a suggestion's text is a plausible unified-diff hunk
/// (contains a `@@` hunk header). Plain replacement text returns `false`.
#[must_use]
pub fn looks_like_unified_diff(suggestion: &str) -> bool {
    suggestion.lines().any(|line| line.starts_with("@@"))
}

/// Extract new-side line ranges referenced by unified-diff `@@` headers.
///
/// Each returned range is `(start, end)` inclusive on the new/right side.
/// Malformed headers are ignored (caller decides drop policy).
#[must_use]
pub fn unified_diff_new_ranges(suggestion: &str) -> Vec<(u64, u64)> {
    let mut out = Vec::new();
    for line in suggestion.lines() {
        let Some(rest) = line.strip_prefix("@@") else {
            continue;
        };
        // format: "@@ -old[,len] +new[,len] @@"
        let Some((_, rhs)) = rest.split_once('+') else {
            continue;
        };
        let rhs = rhs.trim_start();
        let num: String = rhs.chars().take_while(|c| c.is_ascii_digit()).collect();
        let Ok(start) = num.parse::<u64>() else {
            continue;
        };
        let after = &rhs[num.len()..];
        let len = if let Some(comma) = after.strip_prefix(',') {
            let len_s: String = comma.chars().take_while(|c| c.is_ascii_digit()).collect();
            len_s.parse::<u64>().unwrap_or(1)
        } else {
            1
        };
        let end = if len == 0 { start } else { start + len - 1 };
        out.push((start, end));
    }
    out
}

/// A suggestion is valid for a finding anchored to `side` in `file_hunks`.
///
/// - blank/whitespace: invalid
/// - unified-diff-like (`@@` headers present): every `@@ +new` range must be
///   fully contained inside some hunk of the finding's file on the RIGHT side
///   (suggestions propose new/right-side replacements). If there are no
///   parseable ranges, invalid.
/// - plain replacement text: valid (the finding anchor itself is already
///   validated to be inside a hunk by normalize).
#[must_use]
pub fn suggestion_inside_hunk(
    suggestion: &str,
    file_hunks: &[openfox_diff::Hunk],
    side: openfox_schema::DiffSide,
) -> bool {
    let suggestion = suggestion.trim();
    if suggestion.is_empty() {
        return false;
    }
    if looks_like_unified_diff(suggestion) {
        let ranges = unified_diff_new_ranges(suggestion);
        if ranges.is_empty() {
            return false;
        }
        return ranges.iter().all(|&(start, end)| match side {
            openfox_schema::DiffSide::Right => {
                file_hunks.iter().any(|h| contains_new_range(h, start, end))
            }
            openfox_schema::DiffSide::Left => {
                file_hunks.iter().any(|h| contains_old_range(h, start, end))
            }
        });
    }
    // Plain replacement text — anchor validity is enforced by finding validation.
    true
}

fn contains_new_range(hunk: &openfox_diff::Hunk, start: u64, end: u64) -> bool {
    let Ok(start) = u32::try_from(start) else {
        return false;
    };
    let Ok(end) = u32::try_from(end) else {
        return false;
    };
    hunk.contains_new(start) && hunk.contains_new(end)
}

fn contains_old_range(hunk: &openfox_diff::Hunk, start: u64, end: u64) -> bool {
    let Ok(start) = u32::try_from(start) else {
        return false;
    };
    let Ok(end) = u32::try_from(end) else {
        return false;
    };
    hunk.contains_old(start) && hunk.contains_old(end)
}

#[cfg(test)]
mod tests {
    use super::*;

    // --- suggestion_looks_relevant goldens (ported from aryan suggestionLooksRelevant) ---

    #[test]
    fn relevance_true_when_token_found() {
        let suggestion = "return computeTotal(items);";
        let file = "fn main() {\n  let total = computeTotal(items);\n}\n";
        assert!(suggestion_looks_relevant(suggestion, file));
    }

    #[test]
    fn relevance_case_insensitive() {
        let suggestion = "Use MyService.getData()";
        let file = "class myservice { getdata() {} }";
        assert!(suggestion_looks_relevant(suggestion, file));
    }

    #[test]
    fn relevance_ignores_short_tokens_len_le_2() {
        // tokens: "a", "to", "id" => lengths 1,2,2 => all dropped => false
        let suggestion = "a to id";
        let file = "a to id are everywhere";
        assert!(!suggestion_looks_relevant(suggestion, file));
    }

    #[test]
    fn relevance_only_first_40_tokens_considered() {
        // 40 filler tokens that do NOT appear, then a matching token at position 41 (0-based 40)
        let mut tokens: Vec<String> = (0..40).map(|i| format!("filler{i}x")).collect();
        tokens.push("needleToken".to_owned());
        let suggestion = tokens.join(" ");
        let file = "this file contains needleToken only";
        assert!(!suggestion_looks_relevant(&suggestion, file));
    }

    #[test]
    fn relevance_41st_ignored_but_40th_counted() {
        let mut tokens: Vec<String> = (0..39).map(|i| format!("filler{i}x")).collect();
        tokens.push("presentToken".to_owned()); // 40th kept token (index 39)
        tokens.push("other".to_owned());
        let suggestion = tokens.join(" ");
        let file = "has presentToken here";
        assert!(suggestion_looks_relevant(&suggestion, file));
    }

    #[test]
    fn relevance_empty_suggestion_false() {
        assert!(!suggestion_looks_relevant("", "fn main() {}"));
    }

    #[test]
    fn relevance_no_tokens_after_filter_false() {
        assert!(!suggestion_looks_relevant("++ -- // !!", "fn main() {}"));
    }

    #[test]
    fn relevance_no_match_false() {
        let suggestion = "return calculateSum(values);";
        let file = "fn main() { println!(\"hello\"); }";
        assert!(!suggestion_looks_relevant(suggestion, file));
    }

    #[test]
    fn relevance_underscore_tokens_counted() {
        let suggestion = "use my_helper_fn()";
        let file = "fn my_helper_fn() -> i32 { 1 }";
        assert!(suggestion_looks_relevant(suggestion, file));
    }

    #[test]
    fn unified_diff_new_ranges_parses() {
        let diff = "@@ -1,2 +10,3 @@\n context\n-old\n+new\n";
        assert_eq!(unified_diff_new_ranges(diff), vec![(10, 12)]);
    }

    #[test]
    fn unified_diff_new_ranges_single_line() {
        let diff = "@@ -5 +7 @@\n-old\n+new\n";
        assert_eq!(unified_diff_new_ranges(diff), vec![(7, 7)]);
    }
}
