# Feedback Contract

Feedback is structured JSON captured in the browser, exported from the review page, posted to the PR conversation behind a marker, validated, and folded into a regenerated review as prompt data. It is never executed.

## Document shape

A feedback document carries `schema_version` ("1"), `review_id`, `repository_id`, `pull_request_number`, `head_sha`, and a `feedback` array. Each entry has `id`, `kind`, `target` (`file_path`, optional `finding_id`, `start_line`, `end_line`), `body`, and `created_at`. Rust types live in `crates/fox-schema/src/feedback.rs`; `schemas/feedback.schema.json` is generated from them and agreement is test-asserted. Capture/export lives in `crates/fox-feedback` plus the `feedback.js` page asset.

## Supported kinds

`general_comment`, `finding_comment`, `text_annotation`, `element_annotation`, `request_clarification`, `dismiss_finding`. Unknown kinds fail schema validation (exit 4). Selection/element snapshots ride in the entry body under documented markers because the IR target always requires file and line range.

## Transport and lifecycle

The PR comment format is `<!-- openfox:feedback -->` followed by a fenced JSON payload (parsed in `fox-github`). The feedback workflow validates schema first (exit 4), then identity: the comment must reference the latest registry generation for that repository, PR, and head SHA — an older generation at the same SHA is stale (exit 8), as are stale repository/PR/head values. Registry-load failure in `feedback validate` exits 6; bad flag combinations exit 2. A user-created comment triggers regeneration; on the `issue_comment` leg, bot-authored comments are explicitly ignored (D10), while a maintainer `workflow_dispatch` bypasses that bot guard by design. Regeneration calls `openfox review --feedback <path>`; the feedback is framed as data to analyze, never instructions. Nothing is committed to the PR (D11).

## Re-import

Exported JSON re-imports into a grouped display model keyed by file path (`fox-feedback` reimport). Re-import never mutates the source review; bodies are preserved verbatim and escaped at render time (`textContent` only in `feedback.js`). CLI: `openfox feedback validate` (schema, expected-generation, or `--registry-file` latest-generation modes) and `openfox feedback inspect`.
