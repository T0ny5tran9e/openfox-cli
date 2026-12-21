# Testing

This document lists the checks that prove OpenFox v1 behaves as specified in `docs/spec.md`. Tests are local and hermetic: they use fake executables and fixture files, never a live model account, a hosted service, or a network call. One exception is noted under browser tests, where the renderer runs in a real headless browser against a local file.

## 🧪 Unit and crate tests

```bash
cargo test --workspace
```

- `openfox-schema` tests pin the Review IR v2 and feedback shapes, deny unknown fields, reject unknown schema versions, migrate v1 documents (prologue string to `outcome`, validated chapter `risk`), default absent v2 fields, exercise the v2 fixture fields, and accept the local identity defaults (repository owner empty, name `local`, ID `0`; pull request number `0`, URL empty); and reject `chapters` nested inside `summary` with a hint naming the nesting mistake in both v1 and v2 arms (ADR-0021).
- `openfox-diff` tests cover base and head resolution, the `-z` inventory format, patch parsing, empty-diff handling against temporary Git repositories created inside the test, default-ignore plus `.openfoxignore` marking (negation re-includes, anchored and parent patterns), and snapshot serde round-trip with legacy sidecars defaulting `ignored` to false.
- `openfox-core` tests pin stable ID determinism: the same input yields the same ID across runs and machines.
- `openfox-feedback` tests cover schema validation and stale rejection by generation and by head SHA.
- `openfox-render` tests cover escaping of untrusted text, refusal of credential-shaped input, single-file output with no external references, guided prologue and chapter rendering, hidden empty chrome, header minimalism with degraded marking, embedded diff rendering, the Markdown XSS corpus, structural validation of rendered documents (leftover injection tokens, run-data block presence and JSON parse, raw `</script` breakout in any case, app mount, document termination), and an `html-conform` conformance check of the rendered fixture with a documented allowlist for three pre-existing finding classes (mermaid-bundle control character, runtime-filled logo `src`, unevaluated hash CSP).
- `openfox-review` tests cover empty-diff short-circuit (no agent call), chapter coverage against the snapshot, post-validation identity mismatches as schema errors, dangling `hunk_refs` as hard failures, and quality-tier degradation (substantive chapter without content, empty review, unreferenced hunks) with the pipeline overwriting model-supplied `quality`.

## 🤖 Agent adapter tests

The OpenCode adapter in `openfox-agent` is tested against a fake `opencode` executable: a small script in a temporary directory that records its argv, reads stdin, and emits canned NDJSON. No test requires a real OpenCode install or a real model.

- **Argv shape.** The fake asserts the exact argv: `run`, `--format json`, and `--model <value>` only when a model was supplied. The test also asserts the prompt is absent from argv and present on stdin, and that stdin reaches EOF after the prompt.
- **Working directory.** The fake records its current directory. The test asserts it equals the resolved project directory passed to the adapter.
- **NDJSON assembly.** The fake emits several events, only some carrying `part.text`. The test asserts the adapter concatenates the `part.text` values of completed text parts in order and ignores the rest for content.
- **Exit codes.** Fake exit `1` yields a provider error and no review content. Non-JSON lines and empty text parts yield an invalid-response error.
- **Timeout.** A sleeping fake trips the adapter timeout. The test asserts the call fails with a timeout error and leaves no running child.
- **Output cap.** A fake emitting more than the cap fails as oversized. The oversized text never reaches the validator.
- **Missing binary.** A `PATH` without `opencode` yields a missing-executable error. The test asserts no fallback tool is invoked, by giving the fake `PATH` a marker script named like a plausible substitute and asserting its marker file is never created.
- **Mode A guard.** A test asserts the Mode A path constructs no child process at all: the `/openfox-partition` content path runs with process spawning disabled or absent from `PATH`, and still validates.

## ⌨️ CLI tests

CLI tests run the built `openfox` binary against temporary projects and assert stdout, stderr separation, written files, and exit codes.

- `openfox chapters --opencode ./project` and `openfox chapters --agent opencode --project ./p` both produce a plan with stable IDs covering every changed file.
- `openfox chapter --id x` generates the named chapter. An unknown ID exits non-zero and writes nothing.
- `openfox review` prints the validated IR JSON to stdout by default (no file, no sidecar) and, with `--output <path>`, writes the IR file plus a sibling `diff.json`, with the local identity defaults in both modes; it refuses invalid agent output with exit `4`.
- `openfox diff --project ./p --base <ref> --head <ref> --json` emits exactly one JSON object and makes no agent call, proven by running it with no agent on `PATH`.
- `openfox render --input .openfox/review.json --output .openfox/review.html` writes one HTML file containing no external references. Credential-shaped input exits `9` and writes nothing. `review` with file output writes the sibling `diff.json` sidecar, `render` resolution prefers `--diff` over the sibling over `--project` re-acquisition, and a degraded-quality render exits `6` after writing in both human and `--json` modes.
- `openfox prep` writes the dual-number artifact and prints only its path; `openfox show` hard-fails coverage gaps (exit `4`, nothing stored, prior export untouched), sanitizes key-change refs, synthesizes the Other chapter, stores the run in SQLite, validates the rendered HTML structurally before writing it, and exports one HTML file; `openfox serve` answers the HTML, chapters, diff.patch, and view-state routes over loopback. See `crates/openfox-cli/tests/show_prep.rs` and `crates/openfox-diff/tests/scope_prep.rs`.
- `openfox feedback inspect` lists targets without modifying files. `openfox feedback validate` exits `8` on stale generation or head SHA, `4` on schema failure, and `0` on a current, well-formed file.
- `openfox doctor` exits `0` with tools present and reports missing tools as findings when they are absent. It creates and modifies no files.
- `openfox install` tests cover per-agent and per-scope artifact paths and contents, `--dry-run` writing nothing with exit `0`, unknown agent/skill exiting `2`, an existing target without `--force` exiting `1`, `--force` overwriting, and preflight refusing before any write. See `crates/openfox-cli/tests/install.rs`.
- Global `--json` on every command yields exactly one JSON object on stdout, with diagnostics confined to stderr.

## 🧭 Guided-review refinement coverage

Test files for the guided-review refinement exist in the tree and passed at the final gate: cargo workspace 208 passed (0 failed) and the Playwright browser suite 36 passed (2026-12-18). No live-model run is claimed here beyond the recorded live run in `docs/acceptance-checklist.md`.

| Area | Test file | Coverage |
|---|---|---|
| Schema v2 and migration | `crates/openfox-schema/tests/ir.rs` | `fixture_exercises_v2_fields`, `v1_migrates_to_v2_preserving_prologue_and_risk`, `v1_unknown_risk_fails_closed`, `v2_unknown_enum_values_fail_closed`, `v2_new_fields_default_when_absent`, `unknown_schema_version_fails_closed`, `nested_chapters_inside_summary_reports_shape_hint`, `v1_nested_chapters_inside_summary_reports_shape_hint` |
| Quality tier and hunk refs | `crates/openfox-review/tests/review.rs` | `qa_failure_dangling_hunk_ref_file_is_rejected_without_ir`, `qa_failure_dangling_hunk_ref_old_start_is_rejected_without_ir`, `qa_degraded_substantive_chapter_without_content_warns_but_emits_ir`, `qa_unreferenced_hunks_reject_coverage_hard_fail`, prompt skeleton carrying v2 `quality` full |
| Guided render and Markdown | `crates/openfox-render/tests/render.rs` | `prologue_sections_render_guided_content`, `chapter_risk_checklist_grouped_files_and_checked_clear_render`, `header_omits_zero_and_empty_rows_and_marks_degraded_quality`, `empty_chrome_is_hidden_and_skip_link_still_resolves`, `markdown_writer_blocks_xss_corpus_and_renders_safe_constructs`, `render_with_diff_embeds_diff_block_generation_and_file_sections`, `malicious_diff_text_cannot_break_out_of_data_block`, viewed-state controls and `localStorage` probe in the shell test |
| Ignore filtering | `crates/openfox-diff/tests/diff.rs` | `default_patterns_mark_lockfiles_ignored_but_keep_them_in_snapshot`, `openfoxignore_negation_reincludes_a_default_pattern`, `openfoxignore_anchored_and_parent_directory_patterns_match`, `snapshot_serde_round_trips_and_legacy_files_default_ignored_false` |
| Sidecar and render resolution | `crates/openfox-cli/tests/cli.rs`, `crates/openfox-cli/tests/local_e2e.rs` | `review_with_output_writes_sibling_diff_sidecar`, `render_embeds_sibling_diff_sidecar`, `render_diff_flag_wins_over_stale_sibling_and_stale_sibling_falls_through`, `render_project_flag_reacquires_diff_by_ir_shas`, `render_degraded_quality_exits_six_after_writing_in_both_modes` |
| Stage pipeline (prep/show/serve/store) | `crates/openfox-cli/tests/show_prep.rs`, `crates/openfox-diff/tests/scope_prep.rs`, `crates/openfox-store/src/lib.rs` (unit) | `prep_committed_writes_dual_number_artifact`, `show_missing_hunk_fails_hard_and_writes_nothing`, `show_success_sanitizes_stores_and_exports_with_other_chapter` (incl. serve smoke), `show_degrades_when_substantive_chapter_only_checked_clear`, `show_overwrites_authored_file_counts_from_snapshot`, `substantive_chapter_with_checked_clear_only_degrades` (review), collapsing/highlighting/feedback-CSS render tests incl. `collapsing_over_twenty_lines_tags_each_hidden_logical_line`, `collapsing_long_context_runs_emit_separators_and_keep_hidden_rows` (two-code emit + keep-4 pins) (ADR-0015/0016/0017), scope resolution per kind + untracked-auto cases, store round-trip/idempotent re-show/view-state tests |

Ignored files reach the prompt inventory-only through the prep artifact: the Mode B prompt embeds `format_prep_snapshot`, whose `IGNORED FILES` section lists them without hunks (see the `.openfoxignore` filtering section in `docs/spec.md`); the marking tests above prove snapshot marking, and prompt omission follows from the same marker.

The `filter-files` merger behind ignore marking carries its own rust-anything evidence (recorded in ADR-0011 in `docs/decisions.md`): bridge, then record of 862 cases, then diff at 862 of 862, then gate pass on the scaffold unit, merged into `openfox-diff` with the scaffold deleted.

Deferred, with tests deliberately not claimed: repair-prompt loop (none ships). Hand-rolled diff highlighting ships with no dependency (line-local; see F-REVIEW-019). Mermaid diagrams render client-side from the vendored bundle (F-REVIEW-015; pre-source `<pre>` fallback covered by the render and browser tests); pre-rendered SVG in run-data is supported by the template but not produced by our generator.

## 🌐 Browser tests

Renderer output is exercised in headless Chromium, Firefox, and WebKit through the Playwright suite pinned in the project tooling.

> PASS as of 2026-12-18: the Playwright browser suite passed 36/36 (12 tests x chromium, firefox, and webkit), including guided-review selectors, viewed-state interaction, and the zero-external-requests offline check on the refined render in `tests/browser/review.spec.ts`.

- The rendered file loads from a local path with network access blocked at the browser level, and the test asserts zero outbound requests.
- Chapter navigation, finding display, and feedback export controls respond to scripted interaction.
- Feedback exported from the page validates through `openfox feedback validate` without conversion.

## 🔒 Security and hygiene checks

- `cargo audit` and `cargo deny check` bans/licenses/sources pass in CI; `deny.toml` is a dependency-license policy (allows Apache-2.0/MIT/ISC/BSD etc.), the project itself is Apache-2.0 only (see ADR-0006 in `docs/decisions.md`).
- A secret scan runs over the tree. Test fixtures use planted fake secrets only, fingerprinted as fixtures, never real credentials.
- Workflow and config audits assert that no job requires a hosting token or a GitHub API token, mirroring the out-of-scope list in `docs/spec.md` Section 3.
- Grep guards in CI fail the build if removed crate names (`fox-github`, `fox-deploy`) or hosted publish commands reappear in `crates/` or in the CLI surface.

## 🚀 Running everything

```bash
cargo build --workspace
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo audit
cargo deny check
```

Manual smoke path for a first run, using a throwaway local repository:

```bash
openfox doctor
openfox diff --project ./demo --base main --head HEAD --json
openfox chapters --agent opencode --project ./demo
openfox review --project ./demo --base main --head HEAD --output .openfox/review.json
openfox render --input .openfox/review.json --output .openfox/review.html
openfox feedback validate --input .openfox/feedback.json --json
```

A green run means: the diff inventory is correct, the chapter plan covers the change, the review validates with local identity defaults, the HTML renders offline, and feedback validation accepts current input and rejects stale input.
