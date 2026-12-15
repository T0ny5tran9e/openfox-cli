//! Server-rendered review chrome (Todo 16): skip link, chapter
//! navigation, severity filters, and the finding detail panel.
//!
//! Everything here is plain semantic markup with native controls
//! (links, checkboxes, buttons) so navigation and filtering remain
//! usable before/without script; `assets/review.js` enhances them.
//! Ids are stable hooks for the script and for browser tests:
//! `#chapter-nav`, `#findings-summary`, `#filter-status`,
//! `#finding-detail`, `#finding-detail-close`, plus per-severity
//! `data-severity-filter` / `data-severity-count` attributes.

use std::collections::BTreeSet;

use openfox_schema::{Review, Severity};

use crate::escaping::escape_html;

pub(crate) fn push_skip_link(out: &mut String, review: &Review) {
    let href = if review.findings.is_empty() {
        "#summary"
    } else {
        "#findings-summary"
    };
    out.push_str(&format!(
        "<a class=\"skip-link\" href=\"{href}\">Skip to findings summary</a>\n"
    ));
}

fn severity_counts(review: &Review) -> (usize, usize, usize) {
    let mut critical = 0;
    let mut warning = 0;
    let mut info = 0;
    for finding in &review.findings {
        match finding.severity {
            Severity::Critical => critical += 1,
            Severity::Warning => warning += 1,
            Severity::Info => info += 1,
        }
    }
    (critical, warning, info)
}

pub(crate) fn push_nav(out: &mut String, review: &Review, has_diff: bool) {
    out.push_str(
        "<nav class=\"chapter-nav\" id=\"chapter-nav\" aria-label=\"Review navigation\">\n",
    );
    out.push_str("<h2 class=\"chapter-nav-title\">Chapters</h2>\n");
    out.push_str("<ul class=\"chapter-nav-list\">\n");
    out.push_str("<li><a href=\"#summary\">Prologue</a></li>\n");
    if !review.summary.risk_context.trim().is_empty() {
        out.push_str("<li><a href=\"#risk-overview\">Risk overview</a></li>\n");
    }
    out.push_str("<li><a href=\"#files\">Files</a></li>\n");
    if has_diff {
        out.push_str("<li><a href=\"#diff-viewer\">Diff viewer</a></li>\n");
    }
    if !review.findings.is_empty() {
        out.push_str("<li><a href=\"#findings-summary\">Findings summary</a></li>\n");
    }
    for chapter in &review.chapters {
        out.push_str(&format!(
            "<li><a href=\"#chapter-{}\"><span class=\"chapter-nav-label\">{}</span> \
             <span class=\"chapter-nav-count\" data-chapter-count=\"{}\">{}</span></a></li>\n",
            escape_html(&chapter.id),
            escape_html(&chapter.title),
            escape_html(&chapter.id),
            chapter.finding_ids.len(),
        ));
    }
    let referenced: BTreeSet<&str> = review
        .chapters
        .iter()
        .flat_map(|chapter| chapter.finding_ids.iter().map(String::as_str))
        .collect();
    let orphans = review
        .findings
        .iter()
        .filter(|finding| !referenced.contains(finding.id.as_str()))
        .count();
    if orphans > 0 {
        out.push_str(&format!(
            "<li><a href=\"#orphan-findings\"><span class=\"chapter-nav-label\">Other findings</span> \
             <span class=\"chapter-nav-count\" data-chapter-count=\"orphan-findings\">{orphans}</span></a></li>\n"
        ));
    }
    out.push_str("</ul>\n");
    let file_total: usize = review
        .chapters
        .iter()
        .map(|chapter| chapter.file_paths.len())
        .sum();
    out.push_str(&format!(
        "<p class=\"review-progress\" id=\"review-progress\" aria-live=\"polite\">\
         0/{} chapters \u{00b7} 0/{file_total} files</p>\n",
        review.chapters.len(),
    ));
    out.push_str(
        "<p class=\"review-progress-actions\">\
         <button type=\"button\" class=\"next-unreviewed\" id=\"next-unreviewed\">Next unreviewed</button> \
         <button type=\"button\" class=\"reset-viewed\" id=\"reset-viewed\">Reset progress</button></p>\n",
    );
    // Discoverable keyboard scheme (Todo 18 drives exactly this).
    out.push_str(
        "<p class=\"keyboard-help\" id=\"keyboard-help\">Keyboard: Tab reaches every \
         control. On a finding, ArrowDown and ArrowUp move between findings, Enter or \
         Space opens its detail, and Escape closes the detail panel.</p>\n",
    );
    out.push_str("</nav>\n");
}

pub(crate) fn push_filters_and_detail(out: &mut String, review: &Review) {
    if review.findings.is_empty() {
        return;
    }
    let (critical, warning, info) = severity_counts(review);
    let total = critical + warning + info;
    out.push_str("<section class=\"findings-summary\" id=\"findings-summary\" aria-label=\"Findings summary and severity filters\">\n");
    out.push_str("<h2>Findings summary</h2>\n");
    out.push_str(&format!(
        "<p class=\"findings-count\" id=\"findings-count\">{total} findings: \
         {critical} critical, {warning} warning, {info} info</p>\n"
    ));
    out.push_str("<fieldset class=\"severity-filters\" aria-describedby=\"filter-status\">\n");
    out.push_str("<legend>Show findings by severity</legend>\n");
    for (value, label, count) in [
        ("critical", "Critical", critical),
        ("warning", "Warning", warning),
        ("info", "Info", info),
    ] {
        out.push_str(&format!(
            "<label class=\"severity-filter\"><input type=\"checkbox\" \
             data-severity-filter=\"{value}\" checked> {label} \
             (<span data-severity-count=\"{value}\">{count}</span>)</label>\n"
        ));
    }
    out.push_str("<button type=\"button\" class=\"filter-reset\" id=\"filter-reset\">Show all severities</button>\n");
    out.push_str("</fieldset>\n");
    out.push_str(&format!(
        "<p class=\"filter-status\" id=\"filter-status\" aria-live=\"polite\">\
         Showing {total} of {total} findings.</p>\n"
    ));
    out.push_str("</section>\n");

    out.push_str("<aside class=\"finding-detail\" id=\"finding-detail\" hidden aria-label=\"Finding detail\">\n");
    out.push_str("<p class=\"finding-detail-empty\" id=\"finding-detail-empty\">Select a finding to see its detail here.</p>\n");
    out.push_str("<div class=\"finding-detail-body\" id=\"finding-detail-body\" hidden>\n");
    out.push_str(
        "<h2 class=\"finding-detail-title\" id=\"finding-detail-title\" tabindex=\"-1\"></h2>\n",
    );
    out.push_str("<p class=\"finding-detail-location\" id=\"finding-detail-location\"></p>\n");
    out.push_str("<p class=\"finding-detail-severity\" id=\"finding-detail-severity\"></p>\n");
    out.push_str("<p class=\"finding-detail-confidence\" id=\"finding-detail-confidence\"></p>\n");
    out.push_str("<p class=\"finding-detail-text\" id=\"finding-detail-text\"></p>\n");
    out.push_str("<ul class=\"finding-detail-evidence\" id=\"finding-detail-evidence\"></ul>\n");
    out.push_str("<a class=\"finding-detail-source\" id=\"finding-detail-source\" href=\"#diff-viewer\">View in diff</a>\n");
    out.push_str("</div>\n");
    out.push_str("<button type=\"button\" class=\"finding-detail-close\" id=\"finding-detail-close\">Close detail</button>\n");
    out.push_str("</aside>\n");
}
