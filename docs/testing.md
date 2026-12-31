# Testing

This document lists the checks that prove OpenFox v1 behaves as specified in `docs/spec.md`. Tests are local and hermetic: they use fake executables and fixture files, never a live model account, a hosted service, or a network call. One exception is noted under browser tests, where the renderer runs in a real headless browser against a local file.

## 🧪 Unit and crate tests

```bash
cargo test --workspace
```

- `openfox-schema` tests pin the Review IR v4 and feedback shapes, deny unknown fields, reject unknown schema versions, migrate v1, v2, and v3 documents to v4 (prologue string to `outcome`, validated segment `risk`; absent later-version fields defaulted, v2 fixture fields exercised), and accept the local identity defaults (repository owner empty, name `local`, ID `0`; pull request number `0`, URL empty); and reject `segments` nested inside `summary` with a hint naming the nesting mistake in both v1 and v2 arms (ADR-0021).
- `openfox-diff` tests cover base and head resolution, the `-z` inventory format, patch parsing, empty-diff handling against temporary Git repositories created inside the test, default-ignore plus `.openfoxignore` marking (negation re-includes, anchored and parent patterns), and snapshot serde round-trip with legacy sidecars defaulting `ignored` to false.
- `openfox-core` tests pin stable ID determinism: the same input yields the same ID across runs and machines.
- `openfox-feedback` tests cover schema validation and stale rejection by generation and by head SHA.
- `openfox-render` tests cover escaping of untrusted text, refusal of credential-shaped input, single-file output with no external references, guided prologue and segment rendering, hidden empty chrome, header minimalism with degraded marking, embedded diff rendering, the Markdown XSS corpus, structural validation of rendered documents (leftover injection tokens, run-data block presence and JSON parse, raw `</script` breakout in any case, app mount, document termination), and an `html-conform` conformance check of the rendered fixture with a documented allowlist for three pre-existing finding classes (mermaid-bundle control character, runtime-filled logo `src`, unevaluated hash CSP).
- `openfox-review` tests cover empty-diff short-circuit (no agent call), segment coverage against the snapshot, post-validation identity mismatches as schema errors, dangling `hunk_refs` as hard failures, and quality-tier degradation (substantive segment without content, empty review, unreferenced hunks) with the pipeline overwriting model-supplied `quality`.

## 🤖 Agent adapter tests

The OpenCode adapter in `openfox-agent` is tested against a fake `opencode` executable: a small script in a temporary directory that records its argv, reads stdin, and emits canned NDJSON. No test requires a real OpenCode install or a real model.

- **Argv shape.** The fake asserts the exact argv: `run`, `--format json`, and `--model <value>` only when a model was supplied. The test also asserts the prompt is absent from argv and present on stdin, and that stdin reaches EOF after the prompt.
- **Working directory.** The fake records its current directory. The test asserts it equals the resolved project directory passed to the adapter.
- **NDJSON assembly.** The fake emits several events, only some carrying `part.text`. The test asserts the adapter keeps only the last text event's `part.text` and ignores the rest for content.
- **Exit codes.** Fake exit `1` yields a provider error and no review content. Non-JSON lines are skipped as noise; an event stream with no text parts yields an invalid-response error.
- **Timeout.** A sleeping fake trips the adapter timeout. The test asserts the call fails with a timeout error and leaves no running child.
- **Output cap.** A fake emitting more than the cap fails as oversized. The oversized text never reaches the validator.
- **Bounded streaming.** A fake spewing more than the adapter's 16 MiB stdout hard cap fails with `OutputTooLarge` at the cap; a fake spewing more than the 1 MiB retained-stderr cap still succeeds, with excess drained and discarded and diagnostics bounded.
- **Stdin timeout.** A fake that never reads stdin, given a prompt larger than the pipe buffer, times out promptly: the adapter timeout covers the stdin write, not just the wait.
- **Probe precision and model metadata.** Help text with `--format` and `json` on different lines reports no JSON-format support. An empty requested model yields a response with no model recorded (`None`), not an empty string.
- **Standalone opt-in.** With the opt-in set, a fake records exact argv `run --standalone --format json --model provider/model`; a v1-style fake rejecting `--standalone` fails as `NonZeroExit`. Default argv is unchanged (existing exact-argv tests pass unmodified).
- **Segmented generation (hermetic + live).** A prompt-aware fake on a two-large-file fixture proves the segmented path end to end: 2 chunk calls + 1 consolidation call merge into a validated IR (unique remapped IDs), and a deliberately broken consolidation is recovered by exactly one repair round carrying the validator error. The size gate is mutation-checked (disabling it turns the segmented test red). Live polar fixture (2026-12-23): `opencode/big-pickle` single-shot was refused (`Free usage limit reached`, 12s) but segmented passed clean (118s, quality full, render ok); `opencode/muse-ember-1.1-free` segmented passed clean (43s, quality full).
- **Probe capability reporting.** Probe tests pin parsed major version and `--standalone` detection for v1/v2-shaped help. Config tests pin tri-state `opencode_standalone` resolution (unset/`true`/`false`, flag > env > project > user, invalid env value exit-2 without echoing it).
- **OpenCode v2 shape (hermetic).** A fake emitting the shape captured from real v2.4.4 (text event plus `step_finish` tokens without `total`) extracts text and reports no token usage. The captured streams live in `openfox-opencode-v2-spike/fixtures/`.
- **Live binary smoke (opt-in).** `live_opencode_binary_smoke` runs the real adapter against a real binary only when `OPENFOX_TEST_OPENCODE_BIN` and `OPENFOX_TEST_OPENCODE_MODEL` are both set; otherwise it passes trivially. Latest host check (2026-12-23): installed OpenCode v2.6.7 at `/WORK/TEST_AREA/prototypes/polar-testArea/polar-openfox-testArea/` with `opencode/muse-ember-1.1-free` passed both the exact stdin invocation and this Rust live smoke (4.63s; fixture `openfox-opencode-v2-spike/fixtures/v2-2.6.7-host-exact.jsonl`). Earlier extracted-v2.4.4 and round-2 clean-container reliability caveats remain — see the spike verdict in `docs/agent-integration.md`. Set `OPENFOX_TEST_OPENCODE_STANDALONE=true` to run the live smoke through the standalone opt-in instead. Never gate CI on it.
- **Missing binary.** A `PATH` without `opencode` yields a missing-executable error. The test asserts no fallback tool is invoked, by giving the fake `PATH` a marker script named like a plausible substitute and asserting its marker file is never created.
- **Mode A artifact.** Install tests assert the shipped `/openfox-partition` command artifact exists and is non-empty (`crates/openfox-cli/tests/install.rs`). No test asserts that the in-session Mode A path spawns no child process; that property follows from Mode A starting no nested process (see `docs/agent-integration.md`).

## ⌨️ CLI tests

CLI tests run the built `openfox` binary against temporary projects and assert stdout, stderr separation, written files, and exit codes.

- `openfox segments --opencode ./project` and `openfox segments --agent opencode --project ./p` both write a validated review covering every changed file.
- `openfox segment --id x` runs a fresh review filtered to the named segment. An unknown ID exits non-zero and writes nothing.
- `openfox review` prints the validated IR JSON to stdout by default (no file, no sidecar) and, with `--output <path>`, writes the IR file plus a sibling `diff.json`, with the local identity defaults in both modes; it refuses invalid agent output with exit `4`.
- `openfox diff --project ./p --base <ref> --head <ref> --json` emits exactly one JSON object and makes no agent call, proven by running it with no agent on `PATH`.
- `openfox render --input .openfox/review.json --output .openfox/review.html` writes one HTML file containing no external references. Credential-shaped input exits `9` and writes nothing. `review` with file output writes the sibling `diff.json` sidecar, `render` resolution prefers `--diff` over the sibling over `--project` re-acquisition, and a degraded-quality render exits `6` after writing in both human and `--json` modes.
- `openfox prep` writes the dual-number artifact and prints only its path (human mode); `openfox show` hard-fails coverage gaps (exit `4`, nothing stored, prior export untouched), sanitizes key-change refs, synthesizes the supporting segment, stores the run in SQLite, validates the rendered HTML structurally before writing it, and exports one HTML file; `openfox serve` answers the HTML, segments, diff.patch, and viewer-state routes over loopback. See `crates/openfox-cli/tests/show_prep.rs` and `crates/openfox-diff/tests/scope_prep.rs`.
- `openfox feedback inspect` prints per-file entry counts without modifying files. `openfox feedback validate` with all four expected flags exits `8` on stale generation or head SHA, `4` on schema failure, and `0` on a current, well-formed file; without them it is schema-only and a partial flag set exits `2`.
- `openfox doctor` exits `0` with tools present and reports missing tools as findings when they are absent. It creates and modifies no files.
- `openfox install` tests cover per-agent and per-scope artifact paths and contents, `--dry-run` writing nothing with exit `0`, unknown agent/skill exiting `2`, an existing target without `--force` exiting `1`, `--force` overwriting, and preflight refusing before any write. See `crates/openfox-cli/tests/install.rs`.
- Global `--json` on every command yields exactly one JSON object on stdout, with diagnostics confined to stderr.

## 🧭 Guided-review refinement coverage

Test files for the guided-review refinement exist in the tree. The gate is `cargo test --workspace` and `pnpm exec playwright test  # pnpm-only (never npm)` (see Running everything below); this document records no pass counts or dates, so it cannot go stale when the suites grow. No live-model run is claimed here beyond the recorded live run in `docs/acceptance-checklist.md`.

| Area | Test file | Coverage |
|---|---|---|
| Schema v3, migration, and v2→v3 rename | `crates/openfox-schema/tests/ir.rs` | `fixture_exercises_v2_fields`, `v1_migrates_to_v3_preserving_prologue_and_risk`, `v2_document_migrates_to_v3`, `v1_unknown_risk_fails_closed`, `v2_unknown_enum_values_fail_closed`, `v2_new_fields_default_when_absent`, `unknown_schema_version_fails_closed`, `nested_segments_inside_summary_reports_shape_hint`, `v1_nested_segments_inside_summary_reports_shape_hint` |
| Quality tier and hunk refs | `crates/openfox-review/tests/review.rs` | `qa_failure_dangling_hunk_ref_file_is_rejected_without_ir`, `qa_failure_dangling_hunk_ref_old_start_is_rejected_without_ir`, `qa_degraded_substantive_segment_without_content_warns_but_emits_ir`, `qa_unreferenced_hunks_reject_coverage_hard_fail`, prompt skeleton carrying v2 `quality` full |
| Guided render and Markdown | `crates/openfox-render/tests/render.rs` | `shell_renders_template_chrome_noscript_and_matching_csp_hashes`, `run_data_v2_keys_mermaid_extraction_and_empty_viewer_state`, `file_views_fallback_filters_snapshot_hunks_to_segment`, `malicious_finding_text_cannot_break_out_of_run_data`, `malicious_diff_text_cannot_break_out_of_run_data`, template-v2 viewed-state controls and `localStorage` probe in the browser suite |
| Ignore filtering | `crates/openfox-diff/tests/diff.rs` | `default_patterns_mark_lockfiles_ignored_but_keep_them_in_snapshot`, `openfoxignore_negation_reincludes_a_default_pattern`, `openfoxignore_anchored_and_parent_directory_patterns_match`, `snapshot_serde_round_trips_and_legacy_files_default_ignored_false` |
| Sidecar and render resolution | `crates/openfox-cli/tests/cli.rs`, `crates/openfox-cli/tests/local_e2e.rs` | `review_with_output_writes_sibling_diff_sidecar`, `render_embeds_sibling_diff_sidecar`, `render_diff_flag_wins_over_stale_sibling_and_stale_sibling_falls_through`, `render_project_flag_reacquires_diff_by_ir_shas`, `render_degraded_quality_exits_six_after_writing_in_both_modes` |
| Prep/show/serve/store pipeline | `crates/openfox-cli/tests/show_prep.rs`, `crates/openfox-diff/tests/scope_prep.rs`, `crates/openfox-store/src/lib.rs` (unit) | `prep_committed_writes_dual_number_artifact`, `show_missing_hunk_fails_hard_and_writes_nothing`, `show_success_sanitizes_stores_and_exports_with_other_segment` (incl. serve smoke), `show_degrades_when_substantive_segment_only_clearance_note`, `show_overwrites_authored_file_counts_from_snapshot`, `substantive_segment_with_clearance_note_only_degrades` (review), collapsing/highlighting/feedback-CSS render tests incl. `collapsing_over_twenty_lines_tags_each_hidden_logical_line`, `collapsing_long_context_runs_emit_separators_and_keep_hidden_rows` (two-code emit + keep-4 pins) (ADR-0015/0016/0017), scope resolution per kind + untracked-auto cases, store round-trip/idempotent re-show/viewer-state tests |

Ignored files reach the prompt inventory-only through the prep artifact: the Mode B prompt embeds `format_prep_snapshot`, whose `IGNORED FILES` section lists them without hunks (see the `.openfoxignore` filtering section in `docs/spec.md`); the marking tests above prove snapshot marking, and prompt omission follows from the same marker.

The `filter-files` merger behind ignore marking carries its own rust-anything evidence (recorded in ADR-0011 in `docs/decisions.md`): bridge, then record of 862 cases, then diff at 862 of 862, then gate pass on the scaffold unit, merged into `openfox-diff` with the scaffold deleted.

Deferred, with tests deliberately not claimed: repair-prompt loop (none ships). Hand-rolled diff highlighting ships with no dependency (line-local; see F-REVIEW-019). Mermaid diagrams render client-side from the vendored bundle (F-REVIEW-015; pre-source `<pre>` fallback covered by the render and browser tests); pre-rendered SVG in run-data is supported by the template but not produced by our generator.

## 🌐 Browser tests

Renderer output is exercised in headless Chromium, Firefox, and WebKit through the Playwright suite pinned in the project tooling.

> Gate: `pnpm exec playwright test` runs the Playwright browser suite across chromium, firefox, and webkit, including guided-review selectors, viewed-state interaction, and the zero-external-requests offline check on the refined render in `tests/browser/review.spec.ts`. This document records no pass counts or dates.

- The rendered file loads from a local path with network access blocked at the browser level, and the test asserts zero outbound requests.
- Segment navigation, finding display, and feedback export controls respond to scripted interaction.
- Feedback exported from the page validates through `openfox feedback validate` without conversion.

## 🔒 Security and hygiene checks

- `cargo audit` and `cargo deny check` bans/licenses/sources pass locally; `deny.toml` allows MIT/Apache-2.0 only, with narrow per-crate exceptions (ISC, BSD-3-Clause, MIT-0, Unicode-3.0, etc.) each carrying a stated rationale; the project itself is Apache-2.0 only (see ADR-0006 in `docs/decisions.md`).
- Test fixtures use planted fake secrets only, fingerprinted as fixtures, never real credentials.
- The default pipeline requires no hosting token and no GitHub API token; only the opt-in `github`/`deploy` commands and `--host-html` read `GITHUB_TOKEN`/`SURGE_TOKEN` from the environment (ADR-0028, `docs/spec.md` Section 3).
- GitHub/Surge API code is confined to `openfox-github`/`openfox-deploy` and their `github`/`deploy` CLI wiring; no other crate may call those APIs, and the old `fox-github`/`fox-deploy` names must not reappear (grep guards, checked by hand).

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
openfox segments --agent opencode --project ./demo
openfox review --project ./demo --base main --head HEAD --output .openfox/review.json
openfox render --input .openfox/review.json --output .openfox/review.html
openfox feedback validate --input .openfox/feedback.json --json
```

A green run means: the diff inventory is correct, the segment plan covers the change, the review validates with local identity defaults, the HTML renders offline, and feedback validation accepts current input and rejects stale input.

## Eval harness (Task 25, nightly only)

- `cargo test -p openfox-cli --test eval_benchmark -- --ignored` — replays deterministic fixture PR findings (fake LLM / stub forge stand-in), computes F1-style precision/recall + token totals, and writes `.omo/evidence/openfox-ci-pr-review-expansion/eval.json`. **Never gates PR CI** (ADR-0029).
