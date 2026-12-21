# Feedback Contract

Feedback is structured JSON captured in the browser, exported from the review page as a local file, validated locally, and folded into the next review run as prompt data. It is never executed. There is no remote transport in v1.

## Document shape

A feedback document carries `schema_version` ("1"), `review_id`, `repository_id`, `pull_request_number`, `head_sha`, and a `feedback` array. Each entry has `id`, `kind`, `target` (`file_path`, optional `finding_id`, `start_line`, `end_line`), `body`, and `created_at`. Rust types live in `crates/openfox-schema/src/feedback.rs`; `schemas/feedback.schema.json` is generated from them and agreement is test-asserted. Capture/export lives in `crates/openfox-feedback` plus the `feedback.js` page asset.

## Supported kinds

`general_comment`, `finding_comment`, `text_annotation`, `element_annotation`, `request_clarification`, `dismiss_finding`. Unknown kinds fail schema validation (exit 4). Selection/element snapshots ride in the entry body under documented markers because the IR target always requires file and line range.

## Transport and lifecycle

Feedback travels as a local JSON file. `openfox feedback validate` checks schema first (exit 4). With all four expected flags (`--expected-review-id`, `--expected-head-sha`, `--repository-id`, `--pull-request-number`) it then checks staleness against the local review: feedback must reference the current generation and head SHA it answers. An older generation at the same SHA is stale (exit 8), as is a mismatched head SHA. Without the expected flags validation is schema-only (exit 8 unreachable); a partial flag set exits 2. Validated feedback is folded into the next run with `openfox review --feedback <path>`, framed as data to analyze, never instructions. Nothing is posted, committed, or published by the feedback path.

## Re-import

Exported JSON re-imports into a grouped display model keyed by file path (`openfox-feedback` reimport). Re-import never mutates the source review; bodies are preserved verbatim and escaped at render time (`textContent` only in `feedback.js`). CLI: `openfox feedback validate` (schema plus generation and head SHA staleness checks) and `openfox feedback inspect`.
