# Review IR Contract

The Review IR is the versioned boundary between agents, the review engine, and the renderer. Rust types live in `crates/openfox-schema/src/review.rs`; `schemas/review-ir.schema.json` is generated from them with `schemars` and the test suite asserts exact agreement. Locally, `repository` and `pull_request` carry the local defaults in `docs/spec.md` Section 5 (owner `local`, name = repo directory name with `local` fallback, ID `0`, number `0`, URL `local://<repo name>`).

## 📄 Document shape

A review carries `schema_version` ("4" when written by this build), `review_id`, `repository` (owner, name, immutable numeric `id`), `pull_request` (number, URL), `base_sha`, `head_sha`, `generated_at`, `summary` (title, structured `prologue` object, `risk_context`, plus `requirement_coverage` rows of `{criterion, status, evidence}` with status `satisfied`/`missing`/`unclear`), `segments`, `files` (path, status, additions, deletions), `findings` (stable id, severity, title, body, file_path, line range, side, confidence, evidence, plus v4 `category`, `suggestion`, `fingerprint`, `source`), `quality` (`status` of `full` or `degraded`, plus `warnings`; absent defaults to full with no warnings), and optional pipeline-stamped `blast_radius` (`{level, reasons}` with level `small`/`medium`/`large`) and `effort` (`{mode, estimated_calls, estimated_tokens}`).

The prologue object carries `motivation`, `root_cause`, `outcome`, and `diagram` (each optional), `key_changes` (list of `{summary, description}`), `focus_areas` (list of `{type, severity, title, description, locations}`), and `complexity` (optional `{level, reasoning}`). Focus area types are a closed kebab-case enum (`security`, `breaking-change`, `complexity-risk`, `data-integrity`, `unfamiliar-approach`, `architecture`, `performance`, `missing-test-coverage`), focus severities are `critical`, `high`, `medium`, or `info`, and complexity levels are `low`, `medium`, `high`, or `very-high`.

Each segment carries `id`, `title`, `summary`, `file_paths`, `hunk_refs` (list of `{file_path, old_start}`), `key_changes` (list of `{content, line_refs}`, where each line ref is `{file_path, side, start_line, end_line}` with side `additions` or `deletions`), `risk` (optional closed level `low`, `medium`, or `high`), `risk_reasons` (free-form model strings), `finding_ids`, and `clearance_note` (optional note-only field; does not satisfy the floor). All new vector and optional fields default when absent.

## 🔁 v1 migration and quality tiers

- `"4"` parses natively. `"3"` migrates by re-stamping the version (v4 is additive, so `blast_radius`, `effort`, `requirement_coverage`, and the four finding fields default). `"2"` migrates by renaming spellings (`chapters`→`segments`, `checked_clear`→`clearance_note`, three focus-area enum values) and is then chained through the v3 migration. `"1"` migrates in `Review::parse`: the v1 prologue string becomes `prologue.outcome`, segment `risk` strings map onto the closed enum (unknown values are schema errors), and new fields default. Migration quality is `degraded` (not full) with the warning "migrated from schema v1; quality not assessed". Migrated documents re-emit as v4. Any other major version is rejected.
- Hard tier (identity, inventory, segment coverage, dangling `hunk_refs`, finding locations) fails closed with no IR emitted, CLI exit `4`.
- Quality tier never rejects. Post-validation overwrites the model-supplied `quality` with the computed outcome: `degraded` plus warnings when a substantive segment (at least 20 changed lines across distinct non-ignored files, or at least 3 distinct non-ignored files) has no linked finding and no counting key change (`clearance_note` is note-only and does not satisfy the floor, ADR-0015), or when the review has no findings and no counting key changes anywhere (Mode B global floor; `show` applies only the per-segment floor). Unreferenced hunks reject hard (ADR-0014), never degrade. Degraded runs exit `6` after outputs are written. There is no repair-prompt loop this pass.

## 🛡 Validation rules (fail closed)

- Unknown `schema_version` majors are rejected (`"2"` and `"1"` migrate, see above); unknown fields are denied (`deny_unknown_fields`).
- Base and head SHA are mandatory; repository identity uses the immutable numeric ID, never the PR number alone.
- File paths must be repository-relative and normalized, including `hunk_refs` and key-change line-ref paths, which must form valid line ranges; finding lines must fall inside the corresponding diff side's hunks; findings may not reference unknown or binary files; IDs are unique and stable.
- Severity is a closed enum (`info`, `warning`, `critical`); segment `risk` is a closed enum (`low`, `medium`, `high`) in v3, while `risk_reasons` stay free-form model strings.
- Post-validation (`openfox-review` normalize) additionally requires the IR file inventory to equal the diff snapshot exactly, segments to cover every changed file at least once with every `hunk_ref` naming a real hunk (dangling refs are hard failures), `prologue.outcome` to be non-empty, and identity fields (SHAs, review ID, repository, PR) to match caller-stamped values. Mismatches are schema-class errors (CLI exit 4), never silently overwritten. Quality-tier shortfalls are the exception: they downgrade `quality` instead of failing (see above).

## 💾 Review state

A written review document is immutable; a new run creates a new generation in a new local file when one is written (`review --output <path>`, or `.openfox/review.json` by default for `segments`/`segment`; stdout `review` writes no file), with a regenerable `diff.json` snapshot cache written next to a written review file. Local state is `review_id`, `repository_id`, `pull_request_number`, `base_sha`, `head_sha`, `generation`, `created_at`, `updated_at`. There is no artifact URL or deployment record in v1. Feedback is accepted only for the current generation at the expected head SHA (see the feedback contract[^feedback]).

## 🧪 Fixture

`fixtures/reviews/valid-review.json` is the canonical valid v3 document used by schema tests, the render example, and browser fixtures. The v1 and v2 migration paths are exercised by schema tests that build older values in code (`v1_migrates_to_v3_preserving_prologue_and_risk`, `v2_document_migrates_to_v3`, and `v1_unknown_risk_fails_closed` in `crates/openfox-schema/tests/ir.rs`) rather than by separate older fixture files.

[^feedback]: [Feedback Contract](feedback-contract.md)
