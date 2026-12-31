//! Linked-ticket extraction and fetching (PR-Agent port).
//!
//! Ported from PR-Agent `pr_agent/commands/ticket_pr_compliance_check.py`
//! (`BRANCH_ISSUE_PATTERN`, `MAX_SHORTHAND_ISSUE_DIGITS`, `MAX_TICKETS`,
//! `MAX_TICKET_CHARACTERS`, `fit_related_tickets_to_prompt_budget`) and
//! aryanbrite `src/reviewer.ts` `extractLinkedIssueNumbers` (closing-keyword
//! `#(\d+)` pattern, case-insensitive). Deliberate scope cuts versus
//! PR-Agent: no custom `description_issue_regex`/`branch_issue_regex`
//! settings, no HTML-comment or non-reference-hash heuristics (the
//! closing-keyword gate already excludes bare `#123` noise such as
//! `#include`), and no issue-URL extraction (the plan specifies branch
//! regex plus description closing-keywords only).
//!
//! Security: issue bodies are untrusted data. They are truncated and
//! budget-fitted here, never interpreted, and callers must frame them
//! as data in the prompt.

use std::sync::LazyLock;

use regex::Regex;

use crate::{Forge, ForgeError, Issue, RepoRef};

/// Cap on total tickets analysed per PR (PR-Agent `MAX_TICKETS`).
pub const MAX_TICKETS: usize = 5;
/// Upper bound on characters kept from any ticket body
/// (PR-Agent `MAX_TICKET_CHARACTERS`).
pub const MAX_TICKET_CHARACTERS: usize = 10_000;
/// A bare `#12345` is as likely to be an error code as an issue, so a
/// shorthand reference is only followed up to this many digits. The
/// bound matches `BRANCH_ISSUE_PATTERN`: the same number written in a
/// branch name and in the description resolves the same way
/// (PR-Agent `MAX_SHORTHAND_ISSUE_DIGITS`).
const MAX_SHORTHAND_ISSUE_DIGITS: usize = 6;

/// `closes`/`fixed`/`resolves`-style keyword followed by `#N`
/// (aryanbrite `extractLinkedIssueNumbers`, case-insensitive).
static CLOSING_KEYWORD_REF: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?:close[sd]?|fix(?:e[sd])?|resolve[sd]?)\s+#(\d+)\b")
        .expect("closing-keyword pattern is valid")
});

/// Issue number at the start of the branch or after `/`, followed by
/// `-` or the end of the branch (PR-Agent `BRANCH_ISSUE_PATTERN`).
/// Python's negative lookahead for date prefixes is applied afterwards
/// in [`is_date_prefix`] because the `regex` crate has no lookaround.
static BRANCH_SEGMENT_REF: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:^|/)(\d{1,6})(?:-|$)").expect("branch pattern is valid"));

/// Extract linked issue numbers from a PR's branch, title, and body.
///
/// Sources are scanned in title, body, branch order; results preserve
/// first-seen order, deduplicate by numeric value (so `#007` and `#7`
/// are one ticket), and are capped at [`MAX_TICKETS`]. Shorthand `#N`
/// references beyond [`MAX_SHORTHAND_ISSUE_DIGITS`] digits are ignored;
/// a branch segment that is a date prefix (`release/2026-11-15`,
/// `deploy/2025-03`) yields no ticket.
#[must_use]
pub fn extract_ticket_numbers(branch: &str, title: &str, body: &str) -> Vec<u64> {
    let mut numbers: Vec<u64> = Vec::new();
    for text in [title, body] {
        for captures in CLOSING_KEYWORD_REF.captures_iter(text) {
            let Some(digits) = captures.get(1).map(|m| m.as_str()) else {
                continue;
            };
            if digits.len() > MAX_SHORTHAND_ISSUE_DIGITS {
                continue;
            }
            let Ok(number) = digits.parse::<u64>() else {
                continue;
            };
            if !numbers.contains(&number) {
                numbers.push(number);
            }
        }
    }
    for captures in BRANCH_SEGMENT_REF.captures_iter(branch) {
        let Some(digits) = captures.get(1) else {
            continue;
        };
        if is_date_prefix(branch, digits.as_str(), digits.end()) {
            continue;
        }
        let Ok(number) = digits.as_str().parse::<u64>() else {
            continue;
        };
        if !numbers.contains(&number) {
            numbers.push(number);
        }
    }
    numbers.truncate(MAX_TICKETS);
    numbers
}

/// Whether a branch match is a date prefix rather than an issue
/// number: a 4-digit year `19xx`/`20xx`, `-`, a 2-digit month
/// `01`–`12`, then `-`/`/`/`.`/`_` or the end
/// (PR-Agent `BRANCH_ISSUE_PATTERN` lookahead, evaluated manually).
fn is_date_prefix(branch: &str, digits: &str, digits_end: usize) -> bool {
    if digits.len() != 4 || !(digits.starts_with("19") || digits.starts_with("20")) {
        return false;
    }
    let Some(after_dash) = branch
        .get(digits_end..)
        .and_then(|rest| rest.strip_prefix('-'))
    else {
        return false;
    };
    let Some(month) = after_dash.get(..2) else {
        return false;
    };
    if !matches!(
        month,
        "01" | "02" | "03" | "04" | "05" | "06" | "07" | "08" | "09" | "10" | "11" | "12"
    ) {
        return false;
    }
    matches!(
        after_dash[2..].chars().next(),
        None | Some('-') | Some('/') | Some('.') | Some('_')
    )
}

/// Keep at most [`MAX_TICKET_CHARACTERS`] characters of a ticket body,
/// cut on a `char` boundary (PR-Agent applies `MAX_TICKET_CHARACTERS`
/// to every ticket body and requirements field).
#[must_use]
pub fn truncate_ticket_text(text: &str) -> String {
    text.chars().take(MAX_TICKET_CHARACTERS).collect()
}

/// Largest prefix count whose total length fits `budget`
/// (PR-Agent `fit_related_tickets_to_prompt_budget` binary-search
/// pattern). Returns 0 for an empty input or an unreachable budget;
/// callers that must keep at least one ticket clamp the result.
#[must_use]
pub fn fit_ticket_prefix(lengths: &[usize], budget: usize) -> usize {
    let mut lower = 0usize;
    let mut upper = lengths.len();
    while lower < upper {
        let mid = lower + (upper - lower).div_ceil(2);
        let total: usize = lengths[..mid].iter().sum();
        if total <= budget {
            lower = mid;
        } else {
            upper = mid - 1;
        }
    }
    lower
}

/// Extracted-and-fetched linked issues plus non-fatal warnings.
///
/// Warnings record skipped or omitted issues (404, transport errors,
/// budget drops). They never fail the run: linked-spec context is
/// enrichment, so the review proceeds without it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LinkedIssueFetch {
    /// Issues that were fetched and fitted, in extraction order.
    pub issues: Vec<Issue>,
    /// Non-fatal fetch/budget warnings, in the order they occurred.
    pub warnings: Vec<String>,
}

/// Extract linked issue numbers from `branch`/`title`/`body` and fetch
/// each from `forge`, truncating bodies to [`MAX_TICKET_CHARACTERS`]
/// and fitting the set to the total [`MAX_TICKET_CHARACTERS`] budget
/// via [`fit_ticket_prefix`].
///
/// A missing issue (404) or any other forge error records a warning
/// and continues with the remaining issues; it never fails the run.
pub async fn fetch_linked_issues<F: Forge>(
    forge: &F,
    repo: &RepoRef,
    branch: &str,
    title: &str,
    body: &str,
) -> LinkedIssueFetch {
    let mut out = LinkedIssueFetch::default();
    for number in extract_ticket_numbers(branch, title, body) {
        match forge.fetch_issue(repo, number).await {
            Ok(mut issue) => {
                issue.body = truncate_ticket_text(&issue.body);
                out.issues.push(issue);
            }
            Err(ForgeError::NotFound(_)) => {
                out.warnings.push(format!(
                    "linked issue #{number} not found (404); continuing without it"
                ));
            }
            Err(error) => {
                out.warnings.push(format!(
                    "linked issue #{number} fetch failed: {error}; continuing without it"
                ));
            }
        }
    }
    // Binary-search the largest prefix that fits the total budget;
    // always keep at least one fetched issue so a single near-cap
    // ticket cannot be dropped by its own title length.
    let lengths: Vec<usize> = out
        .issues
        .iter()
        .map(|issue| issue.title.chars().count() + issue.body.chars().count())
        .collect();
    let keep =
        fit_ticket_prefix(&lengths, MAX_TICKET_CHARACTERS).max(usize::from(!out.issues.is_empty()));
    if keep < out.issues.len() {
        let dropped = out.issues.len() - keep;
        out.warnings.push(format!(
            "dropped {dropped} linked issue(s) to fit the prompt budget"
        ));
        out.issues.truncate(keep);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn branch_extracts_segment_prefix_numbers() {
        assert_eq!(
            extract_ticket_numbers("feature/123-fix-bug", "", ""),
            vec![123]
        );
        assert_eq!(extract_ticket_numbers("123-fix", "", ""), vec![123]);
        assert_eq!(extract_ticket_numbers("bugfix/456", "", ""), vec![456]);
        assert_eq!(
            extract_ticket_numbers("feature/foo-bar", "", ""),
            Vec::<u64>::new()
        );
        // Digits not at a segment start are not tickets.
        assert_eq!(
            extract_ticket_numbers("feature/b1-fix", "", ""),
            Vec::<u64>::new()
        );
        // A segment followed by `/` (not `-`/end) is not a ticket.
        assert_eq!(extract_ticket_numbers("feature/123/456", "", ""), vec![456]);
    }

    #[test]
    fn branch_date_prefix_yields_no_ticket() {
        // Plan acceptance: release/2026-11-15 yields no ticket.
        assert_eq!(
            extract_ticket_numbers("release/2026-11-15", "", ""),
            Vec::<u64>::new()
        );
        assert_eq!(
            extract_ticket_numbers("deploy/2025-03", "", ""),
            Vec::<u64>::new()
        );
        assert_eq!(
            extract_ticket_numbers("release/1999-12-31", "", ""),
            Vec::<u64>::new()
        );
        // Same shape with a non-date month stays a ticket (PR-Agent semantics).
        assert_eq!(
            extract_ticket_numbers("feature/2026-13-fix", "", ""),
            vec![2026]
        );
        // A bare year at the end of a branch is still a ticket.
        assert_eq!(extract_ticket_numbers("feature/2026", "", ""), vec![2026]);
    }

    #[test]
    fn branch_digit_bound_is_six() {
        assert_eq!(
            extract_ticket_numbers("feature/123456-x", "", ""),
            vec![123456]
        );
        assert_eq!(
            extract_ticket_numbers("feature/1234567-x", "", ""),
            Vec::<u64>::new()
        );
    }

    #[test]
    fn title_and_body_closing_keywords() {
        assert_eq!(extract_ticket_numbers("", "Closes #7", ""), vec![7]);
        assert_eq!(
            extract_ticket_numbers("", "Fixes #8", "resolve #9 and closes #10"),
            vec![8, 9, 10]
        );
        // Case-insensitive keyword (aryanbrite `/gi`).
        assert_eq!(extract_ticket_numbers("", "fixes #11", ""), vec![11]);
        // `#007` and `#7` are one ticket.
        assert_eq!(
            extract_ticket_numbers("", "closes #007 then fixes #7", ""),
            vec![7]
        );
        // No keyword: bare hashes are not references (plan scope).
        assert_eq!(
            extract_ticket_numbers("", "see #12 and #include", ""),
            Vec::<u64>::new()
        );
        // `#123abc` is not a shorthand reference (`\b` guard).
        assert_eq!(
            extract_ticket_numbers("", "closes #123abc", ""),
            Vec::<u64>::new()
        );
    }

    #[test]
    fn shorthand_seven_digits_rejected_six_kept() {
        assert_eq!(
            extract_ticket_numbers("", "fixes #1234567", ""),
            Vec::<u64>::new()
        );
        assert_eq!(
            extract_ticket_numbers("", "fixes #123456", ""),
            vec![123456]
        );
    }

    #[test]
    fn sources_dedup_in_order_title_body_branch() {
        assert_eq!(
            extract_ticket_numbers("feature/5-x", "closes #5", "fixes #6"),
            vec![5, 6]
        );
        assert_eq!(
            extract_ticket_numbers("feature/9-x", "closes #8", "resolves #8"),
            vec![8, 9]
        );
    }

    #[test]
    fn cap_is_five_tickets() {
        let body = "closes #1 closes #2 closes #3 closes #4 closes #5 closes #6";
        assert_eq!(
            extract_ticket_numbers("feature/7-x", "", body),
            vec![1, 2, 3, 4, 5]
        );
    }

    #[test]
    fn empty_inputs_yield_no_tickets() {
        assert_eq!(extract_ticket_numbers("", "", ""), Vec::<u64>::new());
    }

    #[test]
    fn fit_ticket_prefix_binary_search_golden() {
        assert_eq!(fit_ticket_prefix(&[], 100), 0);
        assert_eq!(fit_ticket_prefix(&[4, 4, 4], 12), 3);
        assert_eq!(fit_ticket_prefix(&[4, 4, 4], 11), 2);
        assert_eq!(fit_ticket_prefix(&[4, 4, 4], 8), 2);
        assert_eq!(fit_ticket_prefix(&[4, 4, 4], 5), 1);
        assert_eq!(fit_ticket_prefix(&[4, 4, 4], 3), 0);
        assert_eq!(fit_ticket_prefix(&[4, 4, 4], 0), 0);
        let ten = [100usize; 10];
        assert_eq!(fit_ticket_prefix(&ten, 450), 4);
        assert_eq!(fit_ticket_prefix(&ten, 1000), 10);
        assert_eq!(fit_ticket_prefix(&ten, 5000), 10);
    }

    #[test]
    fn truncate_ticket_text_caps_at_max_characters() {
        let over = "a".repeat(MAX_TICKET_CHARACTERS + 5);
        assert_eq!(
            truncate_ticket_text(&over).chars().count(),
            MAX_TICKET_CHARACTERS
        );
        // Multibyte input is cut on a char boundary, never a panic.
        let emoji = "🦀".repeat(6_000);
        assert_eq!(truncate_ticket_text(&emoji).chars().count(), 6_000);
        assert_eq!(truncate_ticket_text("short"), "short");
    }
}
