use std::collections::BTreeMap;

use openfox_diff::DiffSnapshot;
use openfox_schema::{
    Chapter, ComplexityLevel, DiffSide, FileEntry, Finding, FocusAreaSeverity, KeyChange, Review,
    RiskLevel, Severity,
};

use crate::diff_html::slugify_path;
use crate::escaping::escape_html;
use crate::markdown::render_markdown;

const FOX_ICON: &str = include_str!("../assets/icons/fox.svg");

fn short_sha(sha: &str) -> String {
    sha.chars().take(12).collect()
}

fn date_only(value: &str) -> String {
    value.chars().take(10).collect()
}

fn basename(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// Diagram contract is bare Mermaid source; defensively strip one
/// surrounding ```mermaid fence when a producer emits one anyway.
fn strip_diagram_fence(diagram: &str) -> std::borrow::Cow<'_, str> {
    let trimmed = diagram.trim();
    if trimmed
        .strip_prefix("```mermaid")
        .or_else(|| trimmed.strip_prefix("```Mermaid"))
        .is_none()
    {
        return std::borrow::Cow::Borrowed(trimmed);
    }
    let joined = trimmed.lines().skip(1).collect::<Vec<_>>().join("\n");
    let body = joined.trim_end();
    let stripped = body
        .strip_suffix("```")
        .map_or_else(|| body.to_owned(), |rest| rest.trim_end().to_owned());
    std::borrow::Cow::Owned(stripped)
}

fn dirname(path: &str) -> &str {
    match path.rsplit_once('/') {
        Some((dir, _)) if !dir.is_empty() => dir,
        _ => ".",
    }
}

pub(crate) fn push_header(out: &mut String, review: &Review, generation: Option<u64>) {
    let repo = &review.repository;
    let pr = &review.pull_request;
    out.push_str("<header class=\"review-header\" id=\"review-header\">\n");
    out.push_str(&format!(
        "<div class=\"review-icon\" aria-hidden=\"true\">{FOX_ICON}</div>\n"
    ));
    out.push_str(&format!(
        "<h1 class=\"review-title\">{}</h1>\n",
        escape_html(&review.summary.title)
    ));
    out.push_str("<dl class=\"review-meta\">\n");
    let mut rows: Vec<(&str, String)> = Vec::new();
    if !repo.name.trim().is_empty() {
        let repository = if repo.owner.trim().is_empty() {
            escape_html(&repo.name)
        } else {
            format!("{}/{}", escape_html(&repo.owner), escape_html(&repo.name))
        };
        rows.push(("Repository", repository));
    }
    if repo.id != 0 {
        rows.push(("Repository ID", repo.id.to_string()));
    }
    if pr.number != 0 {
        rows.push(("Pull request", format!("#{}", pr.number)));
    }
    if !pr.url.trim().is_empty() {
        rows.push(("Pull request URL", escape_html(&pr.url)));
    }
    if !review.base_sha.trim().is_empty() {
        rows.push(("Base SHA", escape_html(&short_sha(&review.base_sha))));
    }
    if !review.head_sha.trim().is_empty() {
        rows.push(("Head SHA", escape_html(&short_sha(&review.head_sha))));
    }
    if let Some(generation) = generation {
        rows.push(("Generation", generation.to_string()));
    }
    if !review.generated_at.trim().is_empty() {
        rows.push((
            "Generated at",
            escape_html(&date_only(&review.generated_at)),
        ));
    }
    for (label, value) in &rows {
        out.push_str(&format!(
            "<dt class=\"meta-label\">{label}</dt><dd class=\"meta-value\">{value}</dd>\n"
        ));
    }
    out.push_str("</dl>\n");
    out.push_str(&format!(
        "<p class=\"review-counts\">{} files \u{00b7} {} chapters \u{00b7} {} findings</p>\n",
        review.files.len(),
        review.chapters.len(),
        review.findings.len(),
    ));
    if matches!(
        review.quality.status,
        openfox_schema::QualityStatus::Degraded
    ) {
        out.push_str("<p class=\"quality-badge quality-degraded\">Quality degraded</p>\n");
        if !review.quality.warnings.is_empty() {
            out.push_str("<ul class=\"quality-warnings\">\n");
            for warning in &review.quality.warnings {
                out.push_str(&format!("<li>{}</li>\n", escape_html(warning)));
            }
            out.push_str("</ul>\n");
        }
    }
    out.push_str(&format!(
        "<p hidden data-review-id=\"{}\"></p>\n",
        escape_html(&review.review_id)
    ));
    out.push_str("</header>\n");
}

pub(crate) fn push_summary(out: &mut String, review: &Review) {
    let prologue = &review.summary.prologue;
    out.push_str("<section class=\"summary-section prologue-section\" id=\"summary\">\n");
    out.push_str("<h2>Prologue</h2>\n");

    let has_why = prologue
        .motivation
        .as_deref()
        .is_some_and(|text| !text.trim().is_empty())
        || prologue
            .root_cause
            .as_deref()
            .is_some_and(|text| !text.trim().is_empty());
    if has_why {
        out.push_str("<div class=\"prologue-why\">\n");
        out.push_str("<h3>Why this change?</h3>\n");
        if let Some(motivation) = &prologue.motivation
            && !motivation.trim().is_empty()
        {
            out.push_str(&format!(
                "<div class=\"prologue-motivation markdown-body\">{}</div>\n",
                render_markdown(motivation)
            ));
        }
        if let Some(root_cause) = &prologue.root_cause
            && !root_cause.trim().is_empty()
        {
            out.push_str("<p class=\"prologue-root-cause-label\">Root cause:</p>\n");
            out.push_str(&format!(
                "<div class=\"prologue-root-cause markdown-body\">{}</div>\n",
                render_markdown(root_cause)
            ));
        }
        out.push_str("</div>\n");
    }

    if let Some(outcome) = &prologue.outcome
        && !outcome.trim().is_empty()
    {
        out.push_str("<div class=\"prologue-what\">\n");
        out.push_str("<h3>What it does</h3>\n");
        out.push_str(&format!(
            "<div class=\"prologue-outcome markdown-body\">{}</div>\n",
            render_markdown(outcome)
        ));
        out.push_str("</div>\n");
    }

    if !prologue.key_changes.is_empty() {
        out.push_str("<div class=\"prologue-key-changes\">\n");
        out.push_str("<h3>Key Changes</h3>\n");
        out.push_str("<ul class=\"prologue-key-change-list\">\n");
        for key_change in &prologue.key_changes {
            out.push_str(&format!(
                "<li class=\"prologue-key-change\">\
                 <strong class=\"prologue-key-change-summary\">{}</strong> \
                 <div class=\"prologue-key-change-description muted markdown-body\">{}</div></li>\n",
                escape_html(&key_change.summary),
                render_markdown(&key_change.description),
            ));
        }
        out.push_str("</ul>\n</div>\n");
    }

    let focus_areas: Vec<_> = prologue
        .focus_areas
        .iter()
        .filter(|area| area.severity != FocusAreaSeverity::Info)
        .collect();
    if !focus_areas.is_empty() {
        out.push_str("<div class=\"review-focus prologue-focus\">\n");
        out.push_str("<h3>Review Focus</h3>\n");
        out.push_str("<ul class=\"focus-areas review-focus-list\">\n");
        for area in focus_areas {
            let (label, glyph) = focus_severity(area.severity);
            out.push_str(&format!(
                "<li class=\"focus-area severity-{label}\" data-severity=\"{label}\">\
                 <span class=\"focus-severity-glyph severity-{label}\" aria-hidden=\"true\">{glyph}</span> \
                 <span class=\"focus-severity severity-{label}\">{label}</span> \
                 <strong class=\"focus-title\">{}</strong> \
                 <span class=\"focus-description\">{}</span>",
                escape_html(&area.title),
                escape_html(&area.description),
            ));
            if let Some(location) = area.locations.first()
                && !location.is_empty()
            {
                out.push_str(&format!(
                    " <span class=\"focus-location\">{}</span>",
                    escape_html(basename(location))
                ));
            }
            out.push_str("</li>\n");
        }
        out.push_str("</ul>\n</div>\n");
    }

    if let Some(complexity) = &prologue.complexity {
        let level = complexity_level_label(complexity.level);
        out.push_str(&format!(
            "<p class=\"complexity-pill complexity-{level}\">\
             <span class=\"complexity-level\">{level}</span> \
             <span class=\"complexity-reasoning\" title=\"{}\">{}</span></p>\n",
            escape_html(&complexity.reasoning),
            escape_html(&complexity.reasoning),
        ));
    }

    if let Some(diagram) = &prologue.diagram
        && !diagram.trim().is_empty()
    {
        out.push_str(&format!(
            "<pre class=\"mermaid-source\" lang=\"mermaid\"><code>{}</code></pre>\n",
            escape_html(&strip_diagram_fence(diagram))
        ));
    }

    out.push_str("</section>\n");

    if !review.summary.risk_context.trim().is_empty() {
        out.push_str("<section class=\"risk-section\" id=\"risk-overview\">\n");
        out.push_str(&format!(
            "<h2>Risk overview</h2>\n<div class=\"risk-context markdown-body\">{}</div>\n",
            render_markdown(&review.summary.risk_context)
        ));
        out.push_str("</section>\n");
    }
}

pub(crate) fn push_files(out: &mut String, review: &Review) {
    out.push_str("<section class=\"files-section\" id=\"files\">\n");
    out.push_str("<h2>Files</h2>\n<ul class=\"file-list\">\n");
    for file in &review.files {
        out.push_str(&format!(
            "<li class=\"file-entry\" data-file-path=\"{}\">\
             <span class=\"file-path\">{}</span> \
             <span class=\"file-status\">{}</span> \
             <span class=\"file-stats\">+{} -{}</span></li>\n",
            escape_html(&file.path),
            escape_html(&file.path),
            escape_html(&file.status),
            file.additions,
            file.deletions,
        ));
    }
    out.push_str("</ul>\n</section>\n");
}

fn risk_label(level: RiskLevel) -> (&'static str, &'static str) {
    match level {
        RiskLevel::Low => ("low", "Low"),
        RiskLevel::Medium => ("medium", "Medium"),
        RiskLevel::High => ("high", "High"),
    }
}

fn complexity_level_label(level: ComplexityLevel) -> &'static str {
    match level {
        ComplexityLevel::Low => "low",
        ComplexityLevel::Medium => "medium",
        ComplexityLevel::High => "high",
        ComplexityLevel::VeryHigh => "very-high",
    }
}

fn focus_severity(severity: FocusAreaSeverity) -> (&'static str, &'static str) {
    match severity {
        FocusAreaSeverity::Critical => ("critical", "\u{25cf}"),
        FocusAreaSeverity::High => ("high", "\u{25b2}"),
        FocusAreaSeverity::Medium => ("medium", "\u{25c6}"),
        FocusAreaSeverity::Info => ("info", "\u{25cb}"),
    }
}

/// Resolve the `#hunk-<slug>-<old_start>` anchor a key-change question
/// links to: first the hunk in the snapshot that contains a referenced
/// line, then a chapter `hunk_ref` for the same file, then the file
/// anchor. No index-correlated `hunk_refs` fallback.
fn key_change_anchor(
    chapter: &Chapter,
    key_change: &KeyChange,
    diff: Option<&DiffSnapshot>,
) -> String {
    if let Some(snapshot) = diff {
        for line_ref in &key_change.line_refs {
            let Some(file) = snapshot
                .files
                .iter()
                .find(|file| file.path == line_ref.file_path)
            else {
                continue;
            };
            for hunk in &file.hunks {
                let contains = hunk.lines.iter().any(|line| {
                    let number = match line_ref.side {
                        openfox_schema::LineRefSide::Additions => line.new_line,
                        openfox_schema::LineRefSide::Deletions => line.old_line,
                    };
                    number.is_some_and(|n| {
                        u64::from(n) >= line_ref.start_line && u64::from(n) <= line_ref.end_line
                    })
                });
                if contains {
                    return format!(
                        "#hunk-{}-{}",
                        slugify_path(&line_ref.file_path),
                        hunk.old_start
                    );
                }
            }
        }
    }
    if let Some(first_ref) = key_change.line_refs.first()
        && let Some(hunk_ref) = chapter
            .hunk_refs
            .iter()
            .find(|candidate| candidate.file_path == first_ref.file_path)
    {
        return format!(
            "#hunk-{}-{}",
            slugify_path(&hunk_ref.file_path),
            hunk_ref.old_start
        );
    }
    if let Some(first_ref) = key_change.line_refs.first() {
        return format!("#file-{}", slugify_path(&first_ref.file_path));
    }
    "#diff-viewer".to_owned()
}

pub(crate) fn push_chapter(
    out: &mut String,
    review: &Review,
    chapter: &Chapter,
    index: usize,
    by_id: &BTreeMap<&str, &Finding>,
    has_diff: bool,
    diff: Option<&DiffSnapshot>,
) {
    out.push_str(&format!(
        "<section class=\"chapter\" id=\"chapter-{}\">\n",
        escape_html(&chapter.id)
    ));
    out.push_str("<div class=\"chapter-header\">\n");
    out.push_str(&format!(
        "<span class=\"chapter-index\">{}</span>\n",
        index + 1
    ));
    out.push_str(&format!(
        "<h2 class=\"chapter-title\">{}</h2>\n",
        escape_html(&chapter.title)
    ));
    out.push_str(&format!(
        "<label class=\"viewed-control chapter-viewed\">\
         <input type=\"checkbox\" class=\"viewed-checkbox chapter-viewed-checkbox\" \
         data-viewed-kind=\"chapter\" data-viewed-id=\"chapter:{}\" \
         data-chapter-id=\"{}\"> Viewed</label>\n",
        escape_html(&chapter.id),
        escape_html(&chapter.id),
    ));
    out.push_str("</div>\n");

    if let Some(level) = chapter.risk {
        let (label, display) = risk_label(level);
        out.push_str(&format!(
            "<p class=\"chapter-risk\"><span class=\"risk-pill risk-{label}\" \
             data-risk=\"{label}\" aria-label=\"Risk: {label}\">Risk: {display}</span></p>\n"
        ));
    }
    if !chapter.risk_reasons.is_empty() {
        out.push_str("<ul class=\"risk-reasons\">\n");
        for reason in &chapter.risk_reasons {
            out.push_str(&format!("<li>{}</li>\n", escape_html(reason)));
        }
        out.push_str("</ul>\n");
    }

    if !chapter.summary.trim().is_empty() {
        out.push_str(&format!(
            "<div class=\"chapter-summary markdown-body\">{}</div>\n",
            render_markdown(&chapter.summary)
        ));
    }

    if !chapter.key_changes.is_empty() {
        out.push_str("<div class=\"what-to-review review-checklist\">\n");
        out.push_str("<h3>What to Review</h3>\n");
        out.push_str("<ul class=\"what-to-review-list key-change-list\">\n");
        for (key_index, key_change) in chapter.key_changes.iter().enumerate() {
            let anchor = key_change_anchor(chapter, key_change, diff);
            out.push_str(&format!(
                "<li class=\"key-change review-question\">\
                 <input type=\"checkbox\" class=\"viewed-checkbox keychange-viewed-checkbox\" \
                 data-viewed-kind=\"keychange\" \
                 data-viewed-id=\"keychange:{}:{key_index}\" data-chapter-id=\"{}\" \
                 aria-label=\"Mark key change reviewed\"> \
                 <a class=\"key-change-link\" href=\"{}\">{}</a></li>\n",
                escape_html(&chapter.id),
                escape_html(&chapter.id),
                escape_html(&anchor),
                escape_html(&key_change.content),
            ));
        }
        out.push_str("</ul>\n</div>\n");
    }

    for finding_id in &chapter.finding_ids {
        if let Some(finding) = by_id.get(finding_id.as_str()) {
            out.push_str(&finding_html(finding, has_diff));
        }
    }

    if !chapter.file_paths.is_empty() {
        let entries: BTreeMap<&str, &FileEntry> = review
            .files
            .iter()
            .map(|file| (file.path.as_str(), file))
            .collect();
        let mut groups: BTreeMap<String, Vec<&str>> = BTreeMap::new();
        for path in &chapter.file_paths {
            groups
                .entry(dirname(path).to_owned())
                .or_default()
                .push(path);
        }
        out.push_str("<div class=\"chapter-files-grouped files-tree\">\n");
        out.push_str("<h3 class=\"chapter-files-title\">Files</h3>\n");
        out.push_str("<ul class=\"files-tree chapter-files-tree\">\n");
        for (dir, paths) in &groups {
            out.push_str(&format!(
                "<li class=\"file-group\" data-directory=\"{}\">\
                 <span class=\"file-dir-label directory-label\">{}</span>\n",
                escape_html(dir),
                escape_html(dir),
            ));
            out.push_str("<ul class=\"file-group-list\">\n");
            for path in paths {
                out.push_str(&format!(
                    "<li class=\"file-entry chapter-file-entry\" data-file-path=\"{}\">\
                     <input type=\"checkbox\" class=\"viewed-checkbox file-viewed-checkbox\" \
                     data-viewed-kind=\"file\" data-viewed-id=\"file:{}\" \
                     data-file-path=\"{}\" aria-label=\"Mark file reviewed\"> \
                     <span class=\"file-basename\">{}</span>",
                    escape_html(path),
                    escape_html(path),
                    escape_html(path),
                    escape_html(basename(path)),
                ));
                if let Some(entry) = entries.get(*path) {
                    out.push_str(&format!(
                        " <span class=\"file-status\">{}</span> \
                         <span class=\"file-stats\">+{} -{}</span>",
                        escape_html(&entry.status),
                        entry.additions,
                        entry.deletions,
                    ));
                }
                out.push_str("</li>\n");
            }
            out.push_str("</ul></li>\n");
        }
        out.push_str("</ul>\n</div>\n");
    }

    if let Some(checked_clear) = &chapter.checked_clear
        && !checked_clear.trim().is_empty()
    {
        out.push_str(&format!(
            "<p class=\"checked-clear\"><strong>Checked clear:</strong> {}</p>\n",
            escape_html(checked_clear)
        ));
    }

    out.push_str("</section>\n");
}

pub(crate) fn finding_html(finding: &Finding, has_diff: bool) -> String {
    let severity = severity_label(finding.severity);
    let side = side_label(finding.side);
    let mut html = format!(
        "<article class=\"finding severity-{severity}\" id=\"finding-{}\" tabindex=\"0\" \
         data-finding-id=\"{}\" data-severity=\"{severity}\" data-file-path=\"{}\" \
         data-side=\"{side}\">\n",
        escape_html(&finding.id),
        escape_html(&finding.id),
        escape_html(&finding.file_path),
    );
    html.push_str(&format!(
        "<h3 class=\"finding-title\">{}</h3>\n",
        escape_html(&finding.title)
    ));
    html.push_str(&format!(
        "<div class=\"finding-body markdown-body\">{}</div>\n",
        render_markdown(&finding.body)
    ));
    html.push_str(&format!(
        "<p class=\"finding-meta\">\
         <span class=\"finding-location\">{}:{}-{}</span> \
         <span class=\"finding-side\">{side}</span> \
         <span class=\"finding-severity\">{severity}</span> \
         <span class=\"finding-confidence\">confidence {:.2}</span></p>\n",
        escape_html(&finding.file_path),
        finding.start_line,
        finding.end_line,
        finding.confidence,
    ));
    if !finding.evidence.is_empty() {
        html.push_str("<ul class=\"finding-evidence\">\n");
        for item in &finding.evidence {
            html.push_str(&format!("<li>{}</li>\n", escape_html(item)));
        }
        html.push_str("</ul>\n");
    }
    let source_href = if has_diff {
        format!("#file-{}", slugify_path(&finding.file_path))
    } else {
        "#diff-viewer".to_owned()
    };
    html.push_str(&format!(
        "<p class=\"finding-actions\">\
         <button type=\"button\" class=\"finding-select\" data-finding-id=\"{}\" \
         aria-describedby=\"keyboard-help\">Details</button> \
         <a class=\"finding-source-link\" href=\"{}\" data-file-path=\"{}\" \
         data-start-line=\"{}\" data-end-line=\"{}\" data-side=\"{side}\">\
         {}:{}-{}</a></p>\n",
        escape_html(&finding.id),
        escape_html(&source_href),
        escape_html(&finding.file_path),
        finding.start_line,
        finding.end_line,
        escape_html(&finding.file_path),
        finding.start_line,
        finding.end_line,
    ));
    html.push_str("</article>\n");
    html
}

const fn severity_label(severity: Severity) -> &'static str {
    match severity {
        Severity::Critical => "critical",
        Severity::Warning => "warning",
        Severity::Info => "info",
    }
}

const fn side_label(side: DiffSide) -> &'static str {
    match side {
        DiffSide::Left => "LEFT",
        DiffSide::Right => "RIGHT",
    }
}
