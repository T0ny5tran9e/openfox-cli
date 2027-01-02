//! Markdown rendering of a Review IR document through the markdown
//! skeleton (`assets/review-template.md`), from the same run-data
//! document the HTML template renders from (`run_data::build`).
//!
//! The skeleton carries `@@TOKEN@@` placeholders filled in a single
//! scanning pass (inserted values are never rescanned), mirroring the
//! HTML renderer's token injection in `lib.rs` without a template
//! engine. Per-section builders below encode the style rules recorded
//! in the skeleton header and `docs/md-export-experiment.md`:
//! GitHub-flavored alerts/details/task lists/aligned tables, mermaid
//! accessibility lines, adaptive code fences, and no emoji anywhere.

use std::collections::{HashMap, HashSet};

use serde_json::Value;

use crate::RenderError;

const TOKENS: &[&str] = &[
    "@@TITLE@@",
    "@@REVIEW_ID@@",
    "@@REPO@@",
    "@@BASE_SHA@@",
    "@@HEAD_SHA@@",
    "@@GENERATED_AT@@",
    "@@SCHEMA_VERSION@@",
    "@@QUALITY@@",
    "@@FILE_COUNT@@",
    "@@SEGMENT_COUNT@@",
    "@@ADDITIONS@@",
    "@@DELETIONS@@",
    "@@TOC@@",
    "@@OVERVIEW@@",
    "@@SEGMENTS@@",
    "@@FINDINGS@@",
    "@@FILES@@",
    "@@RAW_DIFF@@",
];

const EXT_LANG: &[(&str, &str)] = &[
    (".py", "python"),
    (".ts", "typescript"),
    (".tsx", "tsx"),
    (".js", "javascript"),
    (".jsx", "jsx"),
    (".rs", "rust"),
    (".go", "go"),
    (".md", "markdown"),
    (".toml", "toml"),
    (".json", "json"),
    (".yml", "yaml"),
    (".yaml", "yaml"),
    (".sh", "bash"),
    (".rb", "ruby"),
    (".java", "java"),
    (".kt", "kotlin"),
    (".php", "php"),
    (".c", "c"),
    (".h", "c"),
    (".cpp", "cpp"),
    (".cs", "csharp"),
    (".swift", "swift"),
    (".sql", "sql"),
    (".html", "html"),
    (".css", "css"),
    (".diff", "diff"),
    (".patch", "diff"),
];

pub(crate) fn render_markdown(
    run_data: &Value,
    skeleton: &str,
    policy: crate::RenderPolicy,
) -> Result<String, RenderError> {
    let skeleton = strip_skeleton_comment(skeleton);
    for token in TOKENS {
        if !skeleton.contains(token) {
            return Err(RenderError::TemplateMissing(token));
        }
    }
    let b = Builder::new(run_data, policy);
    let replacements: Vec<(&str, String)> = vec![
        ("@@TITLE@@", b.title().to_owned()),
        ("@@REVIEW_ID@@", b.review_id()),
        ("@@REPO@@", b.repo()),
        ("@@BASE_SHA@@", b.ir_str("base_sha")),
        ("@@HEAD_SHA@@", b.ir_str("head_sha")),
        ("@@GENERATED_AT@@", b.ir_str("generated_at")),
        ("@@SCHEMA_VERSION@@", b.ir_str("schema_version")),
        ("@@QUALITY@@", b.quality()),
        ("@@FILE_COUNT@@", b.total_u64("files", b.files().len())),
        (
            "@@SEGMENT_COUNT@@",
            b.total_u64("segments", b.segments().len()),
        ),
        ("@@ADDITIONS@@", b.total_u64("additions", 0)),
        ("@@DELETIONS@@", b.total_u64("deletions", 0)),
        ("@@TOC@@", b.toc()),
        ("@@OVERVIEW@@", b.overview()),
        ("@@SEGMENTS@@", b.segments_md()),
        ("@@FINDINGS@@", b.findings_md()),
        ("@@FILES@@", b.files_table()),
        ("@@RAW_DIFF@@", b.raw_diff()),
    ];
    let out = fill_tokens(skeleton, &replacements)?;
    Ok(format!("{}\n", out.trim_end()))
}

fn strip_skeleton_comment(skeleton: &str) -> &str {
    match skeleton.find("-->") {
        Some(end) if skeleton.starts_with("<!--") => skeleton[end + 3..].trim_start_matches('\n'),
        _ => skeleton,
    }
}

fn fill_tokens(skeleton: &str, replacements: &[(&str, String)]) -> Result<String, RenderError> {
    let mut out = String::with_capacity(skeleton.len() + 4096);
    let mut rest = skeleton;
    loop {
        let Some(start) = rest.find("@@") else {
            out.push_str(rest);
            break;
        };
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let Some(end) = after.find("@@") else {
            return Err(RenderError::TemplateMissing("@@UNKNOWN@@"));
        };
        let token = &rest[start..start + 2 + end + 2];
        let Some((_, value)) = replacements.iter().find(|(name, _)| *name == token) else {
            return Err(RenderError::TemplateMissing("@@UNKNOWN@@"));
        };
        if token == "@@TITLE@@" && out.ends_with("title: ") {
            out.push_str(&yaml_scalar(value));
        } else {
            out.push_str(value);
        }
        rest = &after[end + 2..];
    }
    Ok(out)
}

fn yaml_scalar(value: &str) -> String {
    let plain = !value.is_empty()
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_./:@+-".contains(c))
        && !value.starts_with('-')
        && !value.starts_with('?');
    if plain {
        value.to_owned()
    } else {
        serde_json::to_string(value).unwrap_or_else(|_| "\"\"".to_owned())
    }
}

fn single_line(text: &str) -> String {
    text.chars()
        .map(|c| if c == '\n' || c == '\r' { ' ' } else { c })
        .collect()
}

fn link_text(text: &str) -> String {
    single_line(text).replace('[', "\\[").replace(']', "\\]")
}

fn table_cell(text: &str) -> String {
    single_line(text).replace('|', "\\|")
}

fn fence(lang: &str, body: &str) -> String {
    let mut longest_run = 0usize;
    let mut run = 0usize;
    for c in body.chars() {
        if c == '`' {
            run += 1;
            longest_run = longest_run.max(run);
        } else {
            run = 0;
        }
    }
    let fence = "`".repeat((longest_run + 1).max(3));
    format!("{fence}{lang}\n{}\n{fence}", body.trim_end())
}

fn lang_for(path: &str) -> &'static str {
    EXT_LANG
        .iter()
        .find(|(ext, _)| path.ends_with(ext))
        .map(|(_, lang)| *lang)
        .unwrap_or("")
}

fn alert_block(kind: &str, text: &str) -> String {
    let mut out = format!("> [!{kind}]");
    for line in text.split('\n') {
        out.push('\n');
        if line.is_empty() {
            out.push('>');
        } else {
            out.push_str("> ");
            out.push_str(line);
        }
    }
    out
}

fn severity_alert(severity: &str) -> &'static str {
    match severity.to_ascii_lowercase().as_str() {
        "critical" | "error" => "CAUTION",
        "warning" => "WARNING",
        _ => "NOTE",
    }
}

fn clean_a11y(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace('`', "")
}

fn enhance_mermaid_source(source: &str, acc_title: &str, acc_descr: &str) -> String {
    let mut lines: Vec<String> = source
        .lines()
        .filter(|l| !l.trim_start().starts_with("%%{init}"))
        .map(ToOwned::to_owned)
        .collect();
    if lines.iter().any(|l| l.trim_start().starts_with("accTitle")) {
        return lines.join("\n");
    }
    let at = lines
        .iter()
        .position(|l| !l.trim().is_empty() && !l.trim_start().starts_with("%%"))
        .unwrap_or(0);
    lines.insert(at + 1, format!("    accDescr: {}", clean_a11y(acc_descr)));
    lines.insert(at + 1, format!("    accTitle: {}", clean_a11y(acc_title)));
    lines.join("\n")
}

fn enhance_mermaid_in_text(text: &str, acc_title: &str, acc_descr: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut lines = text.lines().peekable();
    while let Some(line) = lines.next() {
        if !line.trim_start().starts_with("```mermaid") {
            out.push(line.to_owned());
            continue;
        }
        let mut body: Vec<&str> = Vec::new();
        let mut closed = false;
        for inner in lines.by_ref() {
            if inner.trim() == "```" {
                closed = true;
                break;
            }
            body.push(inner);
        }
        out.push(line.to_owned());
        out.push(enhance_mermaid_source(
            &body.join("\n"),
            acc_title,
            acc_descr,
        ));
        if closed {
            out.push("```".to_owned());
        }
    }
    out.join("\n")
}

struct Slugger {
    seen: HashSet<String>,
}

impl Slugger {
    fn new() -> Self {
        Self {
            seen: HashSet::new(),
        }
    }

    fn slug(&mut self, text: &str) -> String {
        let trimmed = text.trim();
        let mut base = String::new();
        let mut last_space = false;
        for c in trimmed.chars() {
            if c.is_alphanumeric() || c == '-' || c == '_' {
                for lc in c.to_lowercase() {
                    base.push(lc);
                }
                last_space = false;
            } else if c.is_whitespace() {
                if !base.is_empty() && !last_space {
                    base.push('-');
                }
                last_space = true;
            }
        }
        let mut candidate = base.clone();
        let mut n = 1u32;
        while self.seen.contains(&candidate) {
            candidate = format!("{base}-{n}");
            n += 1;
        }
        self.seen.insert(candidate.clone());
        candidate
    }
}

#[derive(Default)]
struct Anchors {
    overview: String,
    segments: String,
    findings: String,
    files: String,
    raw_diff: String,
    segment: Vec<String>,
    file: Vec<String>,
    file_by_path: HashMap<String, String>,
}

struct Builder<'a> {
    d: &'a Value,
    anchors: Anchors,
    policy: crate::RenderPolicy,
}

impl<'a> Builder<'a> {
    fn new(d: &'a Value, policy: crate::RenderPolicy) -> Self {
        let mut slugger = Slugger::new();
        let mut anchors = Anchors::default();
        let title = d
            .get("ir")
            .and_then(|ir| ir.get("summary"))
            .and_then(|s| s.get("title"))
            .and_then(Value::as_str)
            .unwrap_or("");
        slugger.slug(&single_line(title));
        slugger.slug("Contents");
        anchors.overview = slugger.slug("Overview");
        let p = get_obj(d, "prologue");
        if !get_str(p, "why").is_empty() {
            slugger.slug("Why");
        }
        if !get_str(p, "rootCause").is_empty() {
            slugger.slug("Root cause");
        }
        if !get_str(p, "diagram").is_empty() {
            slugger.slug("Diagram");
        }
        if !get_arr(p, "keyChanges").is_empty() {
            slugger.slug("Key changes");
        }
        if !get_arr(p, "focusAreas").is_empty() {
            slugger.slug("Focus areas");
        }
        if p.get("complexity").is_some_and(|c| !c.is_null()) {
            slugger.slug("Complexity");
        }
        anchors.segments = slugger.slug("Segments");
        for c in get_arr(d, "segments") {
            let heading = format!(
                "{}. {}",
                get_u64(c, "number"),
                single_line(get_str(c, "title"))
            );
            anchors.segment.push(slugger.slug(&heading));
        }
        anchors.findings = slugger.slug("Findings");
        for f in get_arr(d, "findings") {
            slugger.slug(&single_line(get_str(f, "title")));
        }
        anchors.files = slugger.slug("Files");
        anchors.raw_diff = slugger.slug("Raw diff");
        for f in get_arr(d, "files") {
            let path = get_str(f, "path").to_owned();
            let a = slugger.slug(&path);
            anchors.file_by_path.insert(path, a.clone());
            anchors.file.push(a);
        }
        Self { d, anchors, policy }
    }

    fn arr<'v>(v: &'v Value, key: &str) -> &'v [Value] {
        v.get(key)
            .and_then(Value::as_array)
            .map_or(&[], Vec::as_slice)
    }

    fn files(&self) -> &[Value] {
        Self::arr(self.d, "files")
    }

    fn segments(&self) -> &[Value] {
        Self::arr(self.d, "segments")
    }

    fn findings(&self) -> &[Value] {
        Self::arr(self.d, "findings")
    }

    fn title(&self) -> &str {
        self.d
            .get("ir")
            .and_then(|ir| ir.get("summary"))
            .and_then(|s| s.get("title"))
            .and_then(Value::as_str)
            .unwrap_or("")
    }

    fn review_id(&self) -> String {
        let run_id = self
            .d
            .get("run")
            .and_then(|r| r.get("id"))
            .and_then(Value::as_str);
        match run_id {
            Some(id) if !id.is_empty() => id.to_owned(),
            _ => self.ir_str("review_id"),
        }
    }

    fn repo(&self) -> String {
        let run = self.d.get("run");
        let full = run
            .and_then(|r| r.get("repoFull"))
            .and_then(Value::as_str)
            .unwrap_or("");
        let stripped = full.trim_start_matches('/');
        if !stripped.is_empty() {
            return stripped.to_owned();
        }
        let name = run
            .and_then(|r| r.get("repoName"))
            .and_then(Value::as_str)
            .unwrap_or("");
        if !name.is_empty() {
            return name.to_owned();
        }
        self.d
            .get("ir")
            .and_then(|ir| ir.get("repository"))
            .and_then(|r| r.get("name"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned()
    }

    fn ir_str(&self, key: &str) -> String {
        self.d
            .get("ir")
            .and_then(|ir| ir.get(key))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned()
    }

    fn quality(&self) -> String {
        self.d
            .get("ir")
            .and_then(|ir| ir.get("quality"))
            .and_then(|q| q.get("status"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned()
    }

    fn total_u64(&self, key: &str, fallback: usize) -> String {
        self.d
            .get("run")
            .and_then(|r| r.get("totals"))
            .and_then(|t| t.get(key))
            .and_then(Value::as_u64)
            .map_or_else(|| fallback.to_string(), |n| n.to_string())
    }

    fn toc(&self) -> String {
        let mut lines = vec![
            "## Contents".to_owned(),
            String::new(),
            format!("- [Overview](#{})", self.anchors.overview),
        ];
        for (i, c) in self.segments().iter().enumerate() {
            let anchor = self.anchors.segment.get(i).map_or("", String::as_str);
            lines.push(format!(
                "- [{}. {}](#{})",
                get_u64(c, "number"),
                link_text(get_str(c, "title")),
                anchor
            ));
        }
        lines.push(format!("- [Findings](#{})", self.anchors.findings));
        lines.push(format!("- [Files](#{})", self.anchors.files));
        lines.push(format!("- [Raw diff](#{})", self.anchors.raw_diff));
        lines.join("\n")
    }

    fn overview(&self) -> String {
        let p = get_obj(self.d, "prologue");
        let mut out: Vec<String> = Vec::new();
        if !get_str(p, "what").is_empty() {
            out.push(get_str(p, "what").trim_end().to_owned());
            out.push(String::new());
        }
        if !get_str(p, "why").is_empty() {
            out.push("### Why".to_owned());
            out.push(String::new());
            out.push(get_str(p, "why").trim_end().to_owned());
            out.push(String::new());
        }
        if !get_str(p, "rootCause").is_empty() {
            out.push("### Root cause".to_owned());
            out.push(String::new());
            out.push(get_str(p, "rootCause").trim_end().to_owned());
            out.push(String::new());
        }
        if !get_str(p, "diagram").is_empty() {
            out.push("### Diagram".to_owned());
            out.push(String::new());
            let body = enhance_mermaid_source(
                get_str(p, "diagram"),
                "Overview diagram",
                "Diagram from the review prologue",
            );
            out.push(fence("mermaid", &body));
            out.push(String::new());
        }
        let key_changes = get_arr(p, "keyChanges");
        if !key_changes.is_empty() {
            out.push("### Key changes".to_owned());
            out.push(String::new());
            for kc in key_changes {
                out.push(format!(
                    "- **{}** — {}",
                    single_line(get_str(kc, "summary")),
                    get_str(kc, "description").trim_end()
                ));
            }
            out.push(String::new());
        }
        let focus = get_arr(p, "focusAreas");
        if !focus.is_empty() {
            out.push("### Focus areas".to_owned());
            out.push(String::new());
            for fa in focus {
                out.push(format!(
                    "- **{}** ({}, {})",
                    single_line(get_str(fa, "title")),
                    get_str(fa, "severity"),
                    get_str(fa, "type")
                ));
                out.push(format!("  {}", get_str(fa, "description").trim_end()));
                let locs: Vec<String> = get_arr(fa, "locations")
                    .iter()
                    .filter_map(Value::as_str)
                    .map(|l| format!("`{l}`"))
                    .collect();
                if !locs.is_empty() {
                    out.push(format!("  Locations: {}", locs.join(", ")));
                }
            }
            out.push(String::new());
        }
        if let Some(cx) = p.get("complexity").filter(|c| !c.is_null()) {
            out.push("### Complexity".to_owned());
            out.push(String::new());
            out.push(format!(
                "**{}** — {}",
                get_str(cx, "level"),
                get_str(cx, "reasoning").trim_end()
            ));
            out.push(String::new());
        }
        // v4 pipeline-stamped metadata (absent in v1-v3 documents): rendered
        // only when present/non-empty so older reports stay unchanged.
        if let Some(b) = self.d.get("blastRadius").filter(|b| !b.is_null()) {
            out.push("### Blast radius".to_owned());
            out.push(String::new());
            out.push(format!("**{}**", single_line(get_str(b, "level"))));
            out.push(String::new());
            for reason in get_arr(b, "reasons") {
                if let Some(reason) = reason.as_str() {
                    out.push(format!("- {}", single_line(reason)));
                }
            }
            out.push(String::new());
        }
        if let Some(e) = self.d.get("effort").filter(|e| !e.is_null()) {
            out.push(format!(
                "**Effort:** {} · ~{} calls · ~{} tokens",
                single_line(get_str(e, "mode")),
                get_u64(e, "estimatedCalls"),
                get_u64(e, "estimatedTokens")
            ));
            out.push(String::new());
        }
        let coverage = get_arr(self.d, "requirementCoverage");
        if !coverage.is_empty() {
            out.push("### Requirement coverage".to_owned());
            out.push(String::new());
            for row in coverage {
                out.push(format!(
                    "- **{}** — {}",
                    single_line(get_str(row, "status")),
                    get_str(row, "criterion").trim_end()
                ));
                for ev in get_arr(row, "evidence") {
                    if let Some(ev) = ev.as_str() {
                        out.push(format!("  - {}", single_line(ev)));
                    }
                }
            }
            out.push(String::new());
        }
        if let Some(cr) = self.d.get("crossRepo").filter(|c| !c.is_null()) {
            let conflicts = get_arr(cr, "conflicts");
            if !conflicts.is_empty() {
                out.push("### Cross-repository conflicts".to_owned());
                out.push(String::new());
                for c in conflicts {
                    out.push(format!(
                        "- **{}** (`{}`) in `{}`: {}",
                        single_line(get_str(c, "symbol")),
                        single_line(get_str(c, "repo")),
                        single_line(get_str(c, "primaryPath")),
                        get_str(c, "evidence").trim_end()
                    ));
                }
                out.push(String::new());
            }
        }
        join_trimmed(out)
    }

    fn segment_file_row(&self, path: &str) -> String {
        let anchor = self
            .anchors
            .file_by_path
            .get(path)
            .map_or("", String::as_str);
        let link = format!("[diff](#{anchor})");
        match self.files().iter().find(|f| get_str(f, "path") == path) {
            None => format!("- `{path}` — {link}"),
            Some(f) => format!(
                "- `{path}` ({}, +{}/−{}) — {link}",
                get_str(f, "status"),
                get_u64(f, "additions"),
                get_u64(f, "deletions")
            ),
        }
    }

    fn segments_md(&self) -> String {
        if self.segments().is_empty() {
            return "_No segments._".to_owned();
        }
        let mut blocks: Vec<String> = Vec::new();
        for c in self.segments() {
            let mut out: Vec<String> = Vec::new();
            out.push(format!(
                "### {}. {}",
                get_u64(c, "number"),
                single_line(get_str(c, "title"))
            ));
            out.push(String::new());
            let mut meta: Vec<String> = Vec::new();
            if !get_str(c, "riskLevel").is_empty() {
                meta.push(format!("risk: {}", get_str(c, "riskLevel")));
            }
            meta.push(format!(
                "+{}/−{}",
                get_u64(c, "additions"),
                get_u64(c, "deletions")
            ));
            meta.push(format!("id: `{}`", get_str(c, "id")));
            out.push(meta.join(" · "));
            out.push(String::new());
            if !get_str(c, "summary").is_empty() {
                let summary = enhance_mermaid_in_text(
                    get_str(c, "summary").trim_end(),
                    &format!("Segment {} diagram", get_u64(c, "number")),
                    &format!(
                        "Diagram for segment {}: {}",
                        get_u64(c, "number"),
                        get_str(c, "title")
                    ),
                );
                out.push(summary);
                out.push(String::new());
            }
            if !get_str(c, "clearanceNote").is_empty() {
                out.push(alert_block(
                    "TIP",
                    &format!("Clearance note: {}", get_str(c, "clearanceNote")),
                ));
                out.push(String::new());
            }
            let risks = get_arr(c, "riskReasons");
            if !risks.is_empty() {
                out.push("**Risks**".to_owned());
                out.push(String::new());
                for r in risks {
                    if let Some(r) = r.as_str() {
                        out.push(format!("- {}", r.trim_end()));
                    }
                }
                out.push(String::new());
            }
            let key_changes = get_arr(c, "keyChanges");
            if !key_changes.is_empty() {
                out.push("**Key changes**".to_owned());
                out.push(String::new());
                for kc in key_changes {
                    let refs: Vec<String> = get_arr(kc, "lineRefs")
                        .iter()
                        .map(|r| {
                            let mut s =
                                format!("`{}`:{}", get_str(r, "filePath"), get_u64(r, "startLine"));
                            let end = get_u64(r, "endLine");
                            let start = get_u64(r, "startLine");
                            if end != 0 && end != start {
                                s.push_str(&format!("–{end}"));
                            }
                            if !get_str(r, "side").is_empty() {
                                s.push_str(&format!(" ({})", get_str(r, "side")));
                            }
                            s
                        })
                        .collect();
                    let mut line = format!("- [ ] {}", get_str(kc, "content").trim_end());
                    if !refs.is_empty() {
                        line.push_str(&format!(" — {}", refs.join("; ")));
                    }
                    out.push(line);
                }
                out.push(String::new());
            }
            let files = get_arr(c, "files");
            if !files.is_empty() {
                out.push("**Files**".to_owned());
                out.push(String::new());
                for path in files {
                    if let Some(path) = path.as_str() {
                        out.push(self.segment_file_row(path));
                    }
                }
                out.push(String::new());
            }
            blocks.push(join_trimmed(out));
        }
        blocks.join("\n\n")
    }

    fn findings_md(&self) -> String {
        if self.findings().is_empty() {
            return "_No findings._".to_owned();
        }
        let mut blocks: Vec<String> = Vec::new();
        for f in self.findings() {
            let mut out: Vec<String> = Vec::new();
            out.push(format!("### {}", single_line(get_str(f, "title"))));
            out.push(String::new());
            let mut loc = format!("`{}`", get_str(f, "filePath"));
            let start = get_u64(f, "startLine");
            if start != 0 {
                loc.push_str(&format!(":{start}"));
                let end = get_u64(f, "endLine");
                if end != 0 && end != start {
                    loc.push_str(&format!("–{end}"));
                }
            }
            let severity = get_str(f, "severity");
            let mut meta: Vec<String> = Vec::new();
            if !severity.is_empty() {
                meta.push(format!("severity: {severity}"));
            }
            meta.push(loc);
            if let Some(conf) = f.get("confidence").and_then(Value::as_f64) {
                let pct = if conf <= 1.0 {
                    (conf * 100.0).round() as i64
                } else {
                    conf.round() as i64
                };
                meta.push(format!("confidence {pct}%"));
            }
            // Defaults (`other`/`llm`) are suppressed: only non-default
            // category/source add information to the meta line.
            if !get_str(f, "category").is_empty() && get_str(f, "category") != "other" {
                meta.push(format!("category: {}", get_str(f, "category")));
            }
            if !get_str(f, "source").is_empty() && get_str(f, "source") != "llm" {
                meta.push(format!("source: {}", get_str(f, "source")));
            }
            if !get_str(f, "fingerprint").is_empty() {
                meta.push(format!("fingerprint: `{}`", get_str(f, "fingerprint")));
            }
            if !get_str(f, "id").is_empty() {
                meta.push(format!("id: `{}`", get_str(f, "id")));
            }
            out.push(alert_block(severity_alert(severity), &meta.join(" · ")));
            out.push(String::new());
            if self.policy.shows_finding_body() && !get_str(f, "body").is_empty() {
                out.push(get_str(f, "body").trim_end().to_owned());
                out.push(String::new());
            }
            if !get_str(f, "suggestion").is_empty() {
                out.push("<details>".to_owned());
                out.push("<summary>Suggestion</summary>".to_owned());
                out.push(String::new());
                out.push(fence(
                    lang_for(get_str(f, "filePath")),
                    get_str(f, "suggestion").trim_end(),
                ));
                out.push(String::new());
                out.push("</details>".to_owned());
                out.push(String::new());
            }
            let evidence = get_arr(f, "evidence");
            if self.policy.shows_evidence() && !evidence.is_empty() {
                let body: Vec<&str> = evidence.iter().filter_map(Value::as_str).collect();
                out.push("<details>".to_owned());
                out.push("<summary>Evidence</summary>".to_owned());
                out.push(String::new());
                out.push(fence(lang_for(get_str(f, "filePath")), &body.join("\n")));
                out.push(String::new());
                out.push("</details>".to_owned());
                out.push(String::new());
            }
            blocks.push(join_trimmed(out));
        }
        blocks.join("\n\n")
    }

    fn files_table(&self) -> String {
        if self.files().is_empty() {
            return "_No files._".to_owned();
        }
        let mut lines = vec![
            "| File | Status | + | − |".to_owned(),
            "| :--- | :--- | ---: | ---: |".to_owned(),
        ];
        for (i, f) in self.files().iter().enumerate() {
            let path = get_str(f, "path");
            let anchor = self.anchors.file.get(i).map_or("", String::as_str);
            lines.push(format!(
                "| [`{}`](#{}) | {} | {} | {} |",
                table_cell(path),
                anchor,
                table_cell(get_str(f, "status")),
                get_u64(f, "additions"),
                get_u64(f, "deletions")
            ));
        }
        lines.join("\n")
    }

    fn raw_diff(&self) -> String {
        if self.files().is_empty() {
            return "_No files._".to_owned();
        }
        let mut blocks: Vec<String> = Vec::new();
        for f in self.files() {
            let mut out: Vec<String> = Vec::new();
            out.push(format!("### `{}`", get_str(f, "path")));
            out.push(String::new());
            let mut meta = format!(
                "{} · +{} −{}",
                get_str(f, "status"),
                get_u64(f, "additions"),
                get_u64(f, "deletions")
            );
            if let Some(prev) = f.get("previousPath").and_then(Value::as_str)
                && !prev.is_empty()
            {
                meta.push_str(&format!(" · renamed from `{prev}`"));
            }
            out.push(meta);
            out.push(String::new());
            if f.get("binary").and_then(Value::as_bool).unwrap_or(false) {
                out.push("_Binary file — no patch._".to_owned());
            } else if !get_str(f, "patch").is_empty() {
                out.push(fence("diff", get_str(f, "patch")));
            } else {
                out.push("_No patch available (IR-only render)._".to_owned());
            }
            blocks.push(join_trimmed(out));
        }
        blocks.join("\n\n")
    }
}

fn join_trimmed(lines: Vec<String>) -> String {
    lines.join("\n").trim_end().to_owned()
}

fn get_obj<'v>(v: &'v Value, key: &str) -> &'v Value {
    v.get(key).unwrap_or(&Value::Null)
}

fn get_str<'v>(v: &'v Value, key: &str) -> &'v str {
    v.get(key).and_then(Value::as_str).unwrap_or("")
}

fn get_u64(v: &Value, key: &str) -> u64 {
    v.get(key).and_then(Value::as_u64).unwrap_or(0)
}

fn get_arr<'v>(v: &'v Value, key: &str) -> &'v [Value] {
    v.get(key)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}
