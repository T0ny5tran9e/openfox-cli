use openfox_schema::{DiffSide, Finding, Review, Severity};

use crate::diff_html::slugify_path;
use crate::escaping::escape_html;

const FOX_ICON: &str = include_str!("../assets/icons/fox.svg");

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
    let mut rows: Vec<(&str, String)> = vec![
        (
            "Repository",
            format!("{}/{}", escape_html(&repo.owner), escape_html(&repo.name)),
        ),
        ("Repository ID", repo.id.to_string()),
        ("Pull request", format!("#{}", pr.number)),
        ("Pull request URL", escape_html(&pr.url)),
        ("Base SHA", escape_html(&review.base_sha)),
        ("Head SHA", escape_html(&review.head_sha)),
    ];
    if let Some(generation) = generation {
        rows.push(("Generation", generation.to_string()));
    }
    rows.push(("Generated at", escape_html(&review.generated_at)));
    for (label, value) in &rows {
        out.push_str(&format!(
            "<dt class=\"meta-label\">{label}</dt><dd class=\"meta-value\">{value}</dd>\n"
        ));
    }
    out.push_str("</dl>\n");
    out.push_str(&format!(
        "<p hidden data-review-id=\"{}\"></p>\n",
        escape_html(&review.review_id)
    ));
    out.push_str("</header>\n");
}

pub(crate) fn push_summary(out: &mut String, review: &Review) {
    out.push_str("<section class=\"summary-section\" id=\"summary\">\n");
    out.push_str(&format!(
        "<h2>Prologue</h2>\n<p>{}</p>\n",
        escape_html(&review.summary.prologue)
    ));
    out.push_str("</section>\n");
    out.push_str("<section class=\"risk-section\" id=\"risk-overview\">\n");
    out.push_str(&format!(
        "<h2>Risk overview</h2>\n<p>{}</p>\n",
        escape_html(&review.summary.risk_context)
    ));
    out.push_str("</section>\n");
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
        "<p class=\"finding-body\">{}</p>\n",
        escape_html(&finding.body)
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
