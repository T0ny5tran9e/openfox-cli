# Review IR Contract

The Review IR is the versioned boundary between agents, the review engine, and the renderer. Rust types live in `crates/openfox-schema/src/review.rs`; `schemas/review-ir.schema.json` is generated from them with `schemars` and the test suite asserts exact agreement. Locally, `repository` and `pull_request` carry the zeroed defaults in `docs/spec.md` Section 5 (owner empty, name `local`, ID `0`, number `0`, URL empty).

## Document shape

A review carries `schema_version` ("1"), `review_id`, `repository` (owner, name, immutable numeric `id`), `pull_request` (number, URL), `base_sha`, `head_sha`, `generated_at`, `summary` (title, prologue, risk_context), `chapters` (id, title, summary, file_paths, risk, finding_ids), `files` (path, status, additions, deletions), and `findings` (stable id, severity, title, body, file_path, line range, side, confidence, evidence).

## Validation rules (fail closed)

- Unknown `schema_version` is rejected; unknown fields are denied (`deny_unknown_fields`).
- Base and head SHA are mandatory; repository identity uses the immutable numeric ID, never the PR number alone.
- File paths must be repository-relative and normalized; finding lines must fall inside the corresponding diff side's hunks; findings may not reference unknown or binary files; IDs are unique and stable.
- Severity is a closed enum (`info`, `warning`, `critical`); the chapter `risk` field is free-form text (no closed enum).
- Post-validation (`openfox-review` normalize) additionally requires the IR file inventory to equal the diff snapshot exactly, chapters to cover every changed file, and identity fields (SHAs, review ID, repository, PR) to match caller-stamped values. Mismatches are schema-class errors (CLI exit 4), never silently overwritten.

## Review state

A written review document is immutable; a new run creates a new generation in a new local file (`.openfox/review.json` by default). Local state is `review_id`, `repository_id`, `pull_request_number`, `base_sha`, `head_sha`, `generation`, `created_at`, `updated_at`. There is no artifact URL or deployment record in v1. Feedback is accepted only for the current generation at the expected head SHA (see the feedback contract[^feedback]).

## Fixture

`fixtures/reviews/valid-review.json` is the canonical valid document used by schema tests, the render example, and browser fixtures.

[^feedback]: [Feedback Contract](feedback-contract.md)
