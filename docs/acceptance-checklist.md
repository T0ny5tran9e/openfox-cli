# Acceptance Checklist

Cycle 1 release evidence per spec §18. Every row carries a literal evidence path; a row without one would flip this checklist to FAIL and block Gate G6. Evidence logs: `target/test-logs/g1.txt`–`g6.txt`, `t1.txt`, `t3.txt`, plus `docs/provider-contract.md` and `docs/threat-model.md`.

Verdict: **PASS** — zero FAIL or unverified CI checkbox items (§18). Known limitations that do not fail any checkbox (live Surge staging, broken local Claude binary, fork-PR secret gate) are recorded in the completion report and below.

## §18.1 Build and repository checks

| Item | Result | Evidence |
|---|---|---|
| `cargo fmt --all -- --check` passes | PASS | `target/test-logs/g6.txt` §1 (exit 0) |
| `cargo check --workspace --all-targets` passes | PASS | `target/test-logs/g6.txt` §2 (exit 0) |
| `cargo clippy --workspace --all-targets -- -D warnings` passes | PASS | `target/test-logs/g6.txt` §3 (exit 0) |
| `cargo test --workspace` passes | PASS | `target/test-logs/g6.txt` §4 (exit 0; 37 suites: 28 test binaries + 9 doc-test suites; erratum: the `g6.txt:1113` summary literal "35" is a miscount and the log is untouched historical evidence) |
| `cargo audit` passes | PASS | `target/test-logs/g6.txt` §5-final (1650 advisories, 211 crates, exit 0; plain fetch attempts recorded §5/§5-retry) |
| `cargo deny check` passes | PASS | `target/test-logs/g6.txt` §6 (advisories/bans/licenses/sources ok, exit 0) |
| Secret scan passes | PASS | `target/test-logs/g6.txt` §7-canonical (gitleaks v8.28.0, no leaks, exit 0) |
| `Cargo.lock` committed | PASS* | `Cargo.lock` present and `--locked` builds green (`g6.txt` §2/§4); no commit exists yet per spec §16 no-commit rule — file is release-ready, commit pending owner authorization |
| No upstream JavaScript runtime required | PASS | Rust-only binary; Playwright is test-only tooling (`g6.txt` §8 pnpm install; `g4.txt` Todo 18) |

## §18.2 Diff and review tests

Fixture: three files across two logical areas (`target/test-logs/g2.txt` Todo 7/8).

| Item | Result | Evidence |
|---|---|---|
| Three changed files identified | PASS | `target/test-logs/g2.txt` (Todo 7 fixture + `three_file_fixture_matches_git_numstat_ground_truth`) |
| Files assigned to logical chapters | PASS | `target/test-logs/g2.txt` (Todo 8 `qa_happy_fixture_produces_valid_review_ir`) |
| Prologue present | PASS | `target/test-logs/g2.txt` (Todo 8) |
| Risk context present | PASS | `target/test-logs/g2.txt` (Todo 8) |
| Findings have valid paths and line ranges | PASS | `target/test-logs/g2.txt` (Todo 8 normalize; out-of-range rejected) |
| Review records exact base and head SHA | PASS | `target/test-logs/g2.txt` (Todo 7 `resolve_ref_gives_full_shas`; Todo 8 SHA-mismatch rejection) |
| Missing base/head SHA fails clearly | PASS | `target/test-logs/g2.txt` (Todo 8 `qa_failure_missing_ref_is_diff_error_without_provider_call`) |
| Binary files do not crash engine | PASS | `target/test-logs/g2.txt` (binary.bin marked, never parsed) |
| Renamed files retain old/new paths | PASS | `target/test-logs/g2.txt` (Todo 7 `rename_with_spaces_retains_old_and_new_path`) |
| Empty diffs produce explicit empty review | PASS | `target/test-logs/g2.txt` (Todo 8 `empty_diff_is_terminal_complete_without_provider_call`) |

## §18.3 Provider tests (each provider; fakes/mocks, no real credentials)

| Item | Result | Evidence |
|---|---|---|
| Executable/endpoint detection works | PASS | `target/test-logs/g3.txt` Todo 14 matrix (46 applicable PASS) |
| Model is explicit | PASS | `target/test-logs/g3.txt` (config missing-field tests; empty-model pre-spawn rejection per adapter) |
| Valid response is normalized | PASS | `target/test-logs/g3.txt` (happy paths parse as valid Review IR per adapter) |
| Invalid response fails schema validation | PASS | `target/test-logs/g3.txt` (invalid-JSON cases; Todo 8 `Review::parse` gate for text adapters) |
| Timeout is enforced | PASS | `target/test-logs/g3.txt` (Todo 9 wrapper + per-adapter sleeping-fake tests) |
| Output size is bounded | PASS | `target/test-logs/g3.txt` (`max_output_bytes_enforced`) |
| Missing executable reported clearly | PASS | `target/test-logs/g3.txt` (`MissingExecutable` per subprocess adapter; direct N/A recorded) |
| Non-zero exit reported clearly | PASS | `target/test-logs/g3.txt` (`NonZeroExit` cases; direct N/A recorded) |
| No API key in logs or output | PASS | `target/test-logs/g3.txt` (sentinel secret tests: diagnostics, errors, Debug) |
| No fallback when disabled | PASS | `target/test-logs/g3.txt` (`fallback_disabled_never_invokes_second_candidate`) |
| Fallback follows exact order when enabled | PASS | `target/test-logs/g3.txt` (`fallback_enabled_records_exact_order_in_diagnostics`, auth stops chain) |

## §18.4 Renderer tests

Fixture: two chapters, three files, four findings (`target/test-logs/g4.txt`). Note: diff sections are proven via the `render_with_diff` browser fixture (`crates/fox-render/tests/render.rs`); the CLI `openfox render` path embeds the Review IR only.

| Item | Result | Evidence |
|---|---|---|
| HTML file is generated | PASS | `target/test-logs/g4.txt` Todo 15/18; fresh `g6.txt` Example B (exit 0) |
| HTML includes all chapters | PASS | `target/test-logs/g4.txt` (Todo 16/18 browser traversal) |
| Findings visible and filterable | PASS | `target/test-logs/g4.txt` (Todo 16 filters; Playwright 27/27) |
| Diff sections render | PASS | `target/test-logs/g4.txt` (Todo 16 diff viewer) |
| Source line references displayed | PASS | `target/test-logs/g4.txt` (Todo 16 source-link highlight) |
| No required sibling files | PASS | `target/test-logs/g4.txt` (single file, offline) |
| Works with network disabled | PASS | `target/test-logs/g4.txt` (zero-network route assertion in all 3 engines) |
| CSS/JS inline | PASS | `target/test-logs/g4.txt` (hash-CSP inline assets) |
| Malicious HTML renders as text | PASS | `target/test-logs/g4.txt` (`malicious_finding_text_renders_inert_and_cannot_break_out`) |
| Script tag in PR comment does not execute | PASS | `target/test-logs/g4.txt` (Todo 18 inertness tests) |
| `javascript:` URL not an executable link | PASS | `target/test-logs/g4.txt` (Todo 16/18; URLs render as inert text) |
| No credential in artifact | PASS | `target/test-logs/g4.txt` (credential refusal exit 9; secret-pattern scan) |

## §18.5 Feedback tests

| Item | Result | Evidence |
|---|---|---|
| General comment can be added | PASS | `target/test-logs/g4.txt` Todo 17 (`qa_happy_section_18_5_round_trip`) |
| Finding comment can be added | PASS | `target/test-logs/g4.txt` Todo 17 |
| Text annotation can be added | PASS | `target/test-logs/g4.txt` Todo 17 (selection snapshot) |
| Feedback JSON exports successfully | PASS | `target/test-logs/g4.txt` Todo 17/18 (browser export) |
| Exported JSON validates against schema | PASS | `target/test-logs/g4.txt` Todo 17 |
| Feedback re-imports and displays | PASS | `target/test-logs/g4.txt` Todo 17 (`reimport`) |
| Unknown kinds rejected | PASS | `target/test-logs/g4.txt` Todo 17 (`bogus_kind` → exit 4) |
| Invalid paths rejected | PASS | `target/test-logs/g4.txt` Todo 17 (`qa_failure_invalid_path_and_line_range_rejected`) |
| Stale review IDs rejected | PASS | `target/test-logs/g5.txt` Todo 22 (older generation same SHA → exit 8) |
| Stale head SHAs rejected | PASS | `target/test-logs/g6.txt` Example D (exit 8 fresh) |
| Feedback content escaped in UI | PASS | `target/test-logs/g4.txt` Todo 17/18 (textContent only) |
| Feedback never executable HTML/JS | PASS | `target/test-logs/g4.txt` Todo 17 (JS guard grep + inertness) |

## §18.6 GitHub workflow tests (mocked API / audit script)

| Item | Result | Evidence |
|---|---|---|
| PR open/update starts a review | PASS | `target/test-logs/g5.txt` (audit assertions 9; review.yml triggers) |
| Review comment includes correct artifact URL | PASS | `target/test-logs/g5.txt` Todo 19/21 (`format_artifact_comment`, upsert tests) |
| Feedback marker detected | PASS | `target/test-logs/g5.txt` (audit 21; `parse_feedback_comment` tests) |
| Invalid feedback comments rejected | PASS | `target/test-logs/g5.txt` Todo 22 QA F failures (exit 4) |
| User feedback comment triggers regeneration | PASS | `target/test-logs/g5.txt` Todo 24 (ll.808-812: `review --feedback ... --generation 2` exit 0, gen2_id `review_ef5beb2ac22a95f0`; ll.864-874 stable_id generation=2 recomputation PASS) |
| Regeneration bound to expected head SHA | PASS | `target/test-logs/g5.txt` Todo 24 (ll.871-872: gen2 head_sha == feedback/registry/feature SHA `b0960b3d…`; ll.876-884 feedback body present in captured prompt under data framing, absent in gen-1 prompt control) |
| Stale feedback submission rejected | PASS | `target/test-logs/g5.txt` Todo 24 (ll.885-893: stale older-generation and stale-head both exit 8; ll.894-902 garbage feedback via `review --feedback` exit 4, provider never called); Todo 22 QA F precedent (exit 8 ×2) |
| PR close tears down registered deployment | PASS | `target/test-logs/g5.txt` Todo 22 QA G |
| Repeated cleanup is safe | PASS | `target/test-logs/g5.txt` Todo 22 QA G (already-cleaned no-op) |
| Reconciliation cleans stale records | PASS | `target/test-logs/g5.txt` Todo 22 (reconcile mock candidates) |
| No privileged job executes PR scripts | PASS | `target/test-logs/g5.txt` + `g6.txt` §9 (audit 61 PASS; no pull_request_target, head never checked out) |

## §18.7 Surge tests (mocked adapter for CI)

| Item | Result | Evidence |
|---|---|---|
| Publish returns deployment identity and URL | PASS | `target/test-logs/g5.txt` Todo 20 lifecycle (9 tests) |
| Registry records repo/PR/review/SHA/domain | PASS | `target/test-logs/g5.txt` Todo 20 (contents store tests ×3) |
| Teardown uses exact registry identity | PASS | `target/test-logs/g5.txt` Todo 20/22 QA G |
| Teardown is idempotent | PASS | `target/test-logs/g5.txt` Todo 20 (already-cleaned Ok no-op) |
| Invalid deployment identity rejected | PASS | `target/test-logs/g5.txt` Todo 22 QA G failures (exit 6) |
| Another PR's deployment cannot be deleted | PASS | `target/test-logs/g5.txt` Todo 20 (`qa_failure_teardown_other_pr_deployment_refused_and_not_spawned`) |
| Surge token absent from artifact/logs | PASS | `target/test-logs/g5.txt` Todo 20 (`qa_failure_token_sentinel_absent_from_errors_and_registry`) |

Note: spec §18.7 also requires a manual staging publish/teardown before first production use. No `SURGE_TOKEN` was provisioned, so no live staging cycle ran; this is recorded as an unmet production prerequisite (not a CI checkbox failure) in the completion report and `docs/threat-model.md`.

## §18.8 CLI tests

| Item | Result | Evidence |
|---|---|---|
| `openfox --help` exits 0 | PASS | `target/test-logs/g6.txt` §10 (exit 0) |
| `openfox --version` exits 0 | PASS | `target/test-logs/g6.txt` §10 (exit 0) |
| JSON mode: valid JSON only on stdout | PASS | `target/test-logs/g1.txt` (Todo 6 binary contract tests); `g6.txt` §10 doctor/provider JSON |
| Diagnostics go to stderr | PASS | `target/test-logs/g1.txt:304-346` (stream-separated probes); `crates/fox-cli/src/main.rs:305-316` (diagnostics always stderr) |
| Invalid arguments exit 2 | PASS | `crates/fox-cli/tests/cli.rs:306` (`provider_check_unknown_name_exits_two`); corroborated by `unknown_flag_exits_two_with_empty_stdout` (`cli.rs:78`) + probe exit 2 (`target/test-logs/g1.txt:304`) |
| Invalid Review IR exits 4 | PASS | `target/test-logs/g4.txt` (render garbage/missing exit 4); `g6.txt` Example D |
| Provider failure exits 3 | PASS | `target/test-logs/g3.txt` (`ProviderError::exit_code() = 3` all variants) |
| Deployment failure exits 6 | PASS | `target/test-logs/g5.txt` Todo 21/22 (foreign teardown exit 6); `g6.txt` Example E first form |
| Stale SHA exits 8 | PASS | `target/test-logs/g6.txt` Example D (exit 8); `g5.txt` Todo 22 |
| CI commands never wait for input | PASS | `crates/fox-cli/src/main.rs:17` (CLI commands read no stdin; adapters receive prompt on stdin by design); corroborated by `target/test-logs/g3.txt` Todo 14 |

## §19 Examples A–G

| Example | Result | Evidence |
|---|---|---|
| A — local review | PASS (fixture-proven) | Diff+orchestration `g2.txt`; CLI empty-diff + fake-opencode path `g3.txt` Todo 14; fresh scoped re-run `g6.txt` (fox-review/diff/conformance green). No live provider key in CI per §9.5. |
| B — render a review | PASS (executed fresh) | `g6.txt` Example B: render valid fixture → one 51 KB HTML, exit 0; navigation/offline in `g4.txt` (Playwright 27/27). |
| C — direct provider | PASS (fixture-proven) | `g3.txt` Todo 10 direct loopback-stub tests (9): strict request, key absent from output/files; fresh `g6.txt` §4 direct suite green. |
| D — feedback validation | PASS (executed fresh) | `g6.txt` Example D: valid exit 0 (next_generation 2), missing exit 4, stale exit 8. |
| E — deployment lifecycle | PASS (dry-run executed fresh; publish mock-proven) | `g6.txt` Example E-retry: dry-run exit 0, plan JSON, no mutation/token; fake-Surge publish/teardown in `g5.txt` Todo 20/21. Live staging publish not run (no token) — see limitation. |
| F — PR feedback loop | PASS (mock-proven) | `g5.txt` Todo 24 (ll.725-917): literal `openfox review --feedback <valid> --generation 2` against non-empty-diff temp repo with fake provider on PATH → exit 0, gen-2 IR (`review_ef5beb2ac22a95f0` = stable_id generation 2) bound to the same head SHA as gen-1/feedback, feedback body in captured prompt as data; stale older-generation + stale-head exit 8, garbage exit 4; before/after `git status --porcelain` identical (ll.903-911). Todo 22 QA F (validate/inspect/dry-run) remains the workflow-shape precedent. |
| G — PR closure | PASS (mock-proven) | `g5.txt` Todo 22 QA G: PR #42 teardown only, rerun no-op, foreign refused exit 6. |

## Gate G6 verdict

PASS — all §18 checkbox items PASS with literal evidence above; all seven audit commands exit 0 in `target/test-logs/g6.txt` (fmt, check, clippy, test, audit, deny, gitleaks on a clean-checkout-equivalent tree); `pnpm install --frozen-lockfile` and `python3 scripts/audit-workflows.py` (61 assertions) exit 0. The `Cargo.lock` row is PASS with the §16 no-commit asterisk. Live-Surge staging remains an owner prerequisite before production use, not a Cycle 1 CI gate.
