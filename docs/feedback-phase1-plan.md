# OpenFox Phase 1 — Feedback-to-GitHub Submission: Implementation Plan

Status: implemented (schema v2, unified capture, GitHub comment APIs, diff
anchor validation, ledger-backed CLI submit; see `docs/feedback-contract.md`
for the shipped contract). GitHub posting is verified against loopback mocks
only — no live `api.github.com` evidence is claimed.

Phase 1.1 (2026-12-22) superseded parts of the Decisions below: migrated-v1
entries now carry an explicit stamped `side: RIGHT` (native v2 side-less
entries fail `missing_side` instead of defaulting), ledger records bind
repository/PR/head SHA plus a versioned `v1:` content fingerprint,
`--expected-review-id` verifies the review independently, a recorded
`base_sha` is compared against the live PR, and CI derives its toolchain
channel from `rust-toolchain.toml`. Where this plan and
`docs/feedback-contract.md` differ, the contract wins.

Ground truth verified 2026-12-22 against current source (Wave 0 inventory).
GitHub semantics verified via Context7 (GitHub REST docs): inline comments use
`line`/`side`/`start_line`/`start_side` (the `position` parameter is closing
down — never send it); multi-line requires both `start_line` and `start_side`;
issues-comments endpoint is for general PR conversation comments; both
endpoints are secondary-rate-limit sensitive on rapid creation (403/429 with
`Retry-After`).

## Verified pre-implementation state (Wave 0 snapshot — superseded)

- Feedback IR is v1-only (`FEEDBACK_SCHEMA_VERSION = "1"`,
  `crates/openfox-schema/src/validate.rs:8`). `Target` has no `side`;
  `Feedback` has no `base_sha`. Review IR is v3 with `DiffSide` (`LEFT`/`RIGHT`)
  on `Finding`, and a migrate-on-parse precedent (`Review::parse` peeks
  `schema_version`, migrates v1/v2 → v3).
- `feedback.js` captures finding/text/element/general entries in memory;
  export emits snake_case v1, drops `submitted`, drops the theme line-note
  store (`ofx:notes:<review_id>`, camelCase `{id,filePath,line,side:
  additions|deletions,body,author,local,dbId?,seed?}`) entirely, and loses
  `Finding.side` and structured selection/element snapshot fields (they ride
  in `body` text markers). Drafts never persist across reload.
- `openfox-github` has repo/PR/diff GETs and issue-comment list/upsert, but no
  `POST /pulls/{n}/comments`, no pull-review-comment list, and no
  pacing/retry (single-send `execute`; `RateLimited{retry_after_secs}` is
  surfaced but ignored). Marker constants exist (`REVIEW_MARKER`,
  `FEEDBACK_MARKER`).
- `openfox-diff` parses patches internally (`parse_patch` is `pub(crate)`,
  `PatchSection` carries only a path hint); `Hunk::contains_new/contains_old`
  are public.
- CLI has `feedback validate|inspect`; `ExpectedGeneration{review_id,
  head_sha, repository_id, pull_request_number}` is the stale tuple
  (exit 8). Token comes from `GITHUB_TOKEN` via `deploy_cmd/common.rs:
  github_client`, `--github-base-url` is per-subcommand.

## Decisions (frozen interfaces for Wave 2 agents)

### Schema v2 (track A: openfox-schema + openfox-feedback)

- Evolve `Feedback` in place (no parallel `FeedbackV2` type). Bump
  `FEEDBACK_SCHEMA_VERSION` to `"2"`; keep private v1 structs verbatim.
- Wire stays snake_case (current convention; the spec's camelCase names are
  descriptive, not wire names).
- `Feedback.base_sha: Option<String>` (`default`, skip-serializing when
  `None`); validated non-empty when `Some`. Migrated v1 docs get `None`
  (v1 never recorded it — the one lossy field, documented).
- `Target.side: Option<DiffSide>` (`default`, skip when `None`). Migrated v1
  entries get `None`; submission treats `None` as `RIGHT` (v1 JS captured
  new-side line numbers) and documents it.
- `FeedbackEntry` gains optional `selected_text`, `anchor_path`,
  `element_selector` (all `default`, skip when `None`); validated non-empty
  when `Some`.
- New kind `FeedbackKind::LineComment` → `"line_comment"`.
- `id` stays `String` (JS already emits `crypto.randomUUID()`; no new `uuid`
  dependency — ponytail). No UUID-format validation (legacy ids migrate).
- `Feedback::parse` peeks `schema_version`: `"2"` native, `"1"` →
  `migrate_v1`, else `UnsupportedVersion{expected:"2"}` (mirror
  `Review::parse`). Migrations re-emit as v2 and re-validate.
- `ExpectedGeneration` unchanged (required tuple per spec §7 has no base
  SHA). `export_feedback` sets `base_sha: None`.
- Submission ledger lives in `openfox-feedback` (not the portable schema):
  `SubmissionLedger { entries: BTreeMap<String, SubmissionRecord> }` keyed by
  feedback entry id; `SubmissionRecord{id, status, github_id, html_url,
  error, updated_at}`; `SubmissionStatus::{Submitted, Failed, Uncertain}`
  (`Uncertain` = outcome unknown, e.g. response lost after send; reconcile by
  marker scan before posting again)
  (serde snake_case); `marker_for(id) -> "<!-- openfox-feedback:{id} -->"`;
  `load(path)` (missing file = empty), `save(path)` (JSON). `FeedbackError`
  gains an `Io` variant (exit 1).
- Regenerate `schemas/feedback.schema.json` via
  `crates/openfox-schema/examples/gen_artifacts.rs`; update struct-literal
  call sites and the `"1"` assertion in existing tests.

### Browser capture (track B: `crates/openfox-render/assets/feedback.js`)

- Export emits `schema_version: "2"`, `base_sha` from `review.base_sha`
  (omit/`null` handling: include only when present), and aborts with a status
  message when `repository.id`/`pull_request.number` are missing (schema
  requires them; v1 emitted them unguarded).
- Finding producer adds `side` from `finding.side` (`LEFT`/`RIGHT`, default
  `RIGHT`). Text producer stores `selected_text` + `anchor_path` structured
  (body becomes the user's text only). Element producer stores
  `element_selector` structured (body user text only). General unchanged.
- Unification: `exportFeedback` also ingests `localStorage
  ["ofx:notes:" + review_id]` (the export gate already requires
  `review_id`, so no fallback key is consulted). Skip `seed:true` notes (DB threads already submitted
  elsewhere — re-exporting would duplicate them; documented). Map each
  local note to `line_comment`: `file_path=filePath`,
  `start_line=end_line=line`, `side: additions→RIGHT, deletions→LEFT`,
  `body` verbatim. Persist a stable UUID back into each exported note as
  `feedbackId` (write the store back) so re-exports keep the same entry id;
  `created_at` from note id timestamp when parseable, else export time.
- No theme-template changes needed (feedback.js reads the same key the
  themes write). Keep CSP/no-network/textContent rules. Update
  `tests/browser/review.spec.ts` expectations to v2 where they assert
  `"1"`/body-marker shapes.

### GitHub client (track C: openfox-github)

- `PullRequestCommentRequest{body, commit_id, path, line, side,
  start_line?, start_side?}` (serde, skip `None`).
- `create_issue_comment(owner, name, pr, body) -> Result<ReviewComment>` —
  `POST /repos/{o}/{r}/issues/{n}/comments`; refactor `upsert_review_comment`
  to reuse it for its create branch.
- `create_pull_request_comment(owner, name, pr, &req) ->
  Result<ReviewComment>` — `POST /repos/{o}/{r}/pulls/{n}/comments`.
- `list_pull_request_comments(owner, name, pr) -> Result<Vec<IssueComment>>`
  — `GET …/pulls/{n}/comments`, paginated like `list_issue_comments`
  (reconciliation source for inline items).
- Reuse `validate_segment`, `execute_json`, `CommentWire`; errors keep the
  existing typed mapping (422 surfaces as `UnexpectedStatus{422}`).

### Diff parsing (track D: openfox-diff)

- Public `parse_unified_diff(text: &str) -> Result<Vec<DiffFileSection>,
  DiffError>` where `DiffFileSection{path: String, hunks: Vec<Hunk>,
  binary: bool}`; `path` is the new-side path (`b/…`, including renames) or
  old-side for deletions; re-export from crate root. Implement by capturing
  the path in `parse_patch` sections (from `+++`/`rename to` hints, falling
  back to the `diff --git a/… b/…` line) — minimal change, no new parser.

### CLI submit (track E: openfox-cli feedback_cmd + main)

- `openfox feedback submit <input>` with `--repo owner/name` (required —
  the feedback doc carries only the numeric repository id),
  `--pr <n>` (default: doc value; mismatch with doc is stale),
  `--github-base-url` (default `https://api.github.com`), `--ledger <path>`
  (default `<input>.openfox-ledger.json`), `--min-interval-secs` (default
  1), `--fallback-general` (explicit opt-in, §6), `--dry-run`.
- Flow: parse doc → resolve repo (`resolve_repository`) → fetch PR
  (`get_pull_request`) → build `ExpectedGeneration` from API truth +
  doc `review_id` → `validate_feedback` (stale aborts whole run, exit 8,
  zero POSTs) → fetch diff + `parse_unified_diff` → per entry, serially:
  1. Ledger `Submitted` → report `already_submitted`, skip.
  2. Ledger `Uncertain` → reconcile by marker scan (`list_issue_comments`
     and/or `list_pull_request_comments` by route); found → record
     `Submitted`, report `already_submitted`; scan failure → keep
     `uncertain`; absent → proceed to post.
  3. Route: `general_comment|request_clarification|dismiss_finding` →
     issue comment. Others → inline; `side = target.side.unwrap_or(RIGHT)`;
     validate file present in diff and both range endpoints commentable on
     that side (RIGHT: `contains_new`, LEFT: `contains_old`); multi-line
     sends `start_line/start_side` equal to the range start (same side).
     Invalid → `invalid_anchor` (or issue-comment fallback only with
     `--fallback-general`, body prefixed with target context).
  4. Body = entry body + context block (`Selected:`/`Selector:` lines when
     structured fields present; target line for fallbacks) + marker line.
  5. POST with pacing: at least `--min-interval-secs` between mutative
     calls. `RateLimited` → sleep `retry_after_secs` (fallback: interval),
     retry up to 3 attempts, then `failed` (rate_limited). Transport/5xx
     on POST → mark `Uncertain`, reconcile by marker scan; absent → one
     retry; still failing → `uncertain`. 422 → `failed` (validation).
     Success → ledger `Submitted` with id/url. Save ledger after every item.
- Report per item: `submitted | already_submitted | failed |
  invalid_anchor | uncertain` (plus `would_submit` under `--dry-run`; stale
  is a whole-run abort, not a per-item status) (human lines + `--json`
  array). Exit 0 only
  when every item is submitted/already (dry-run: would-submit/already);
  partial/incomplete → exit 1;
  stale-generation abort → exit 8; schema → 4; GitHub transport on
  infrastructure fetches → 7. `--dry-run` performs reads + validation only,
  reports what would post, posts nothing, writes no ledger entries.
- Residual race documented: GitHub has no idempotency key; marker
  reconciliation shrinks but cannot eliminate the window where a POST
  succeeded server-side, the scan runs before visibility, and a retry
  duplicates. `uncertain` is the honest state for that window.

## Testing

- Schema/feedback: v1 JSON migrates to v2 (entries, kinds preserved);
  v2 round-trip preserves fields; unknown version `"99"` fails closed; v2
  validation rejects empty `base_sha`/empty structured fields; ledger
  save/load round-trip; marker format.
- GitHub crate: mock-stub tests for inline single-line, multi-line
  (start_line/start_side serialized), general issue comment, pull-comment
  list; assert request bodies/paths and serial order.
- CLI binary tests (loopback stub extended with pulls-comments POST/GET
  and PR/diff arms): happy mixed inline+general; stale head → exit 8 and
  zero POSTs; wrong repo id → stale; invalid anchor → no POST for that
  item, others succeed (partial, exit 1); duplicate run → already_submitted
  with no new POSTs; timeout-then-reconcile (stub records the POST then
  returns 500 → same run reconciles by marker, exactly one POST; plus a
  seeded-ledger cross-run reconcile test); rate-limit 403+
  `Retry-After: 0` then 201 → submitted; credential never in output.
  Not covered by shipped tests (code-verified only): scan-failure →
  terminal `uncertain`, rate-limit exhaustion, 422 → `failed`, pacing
  timing (submit tests pass `--min-interval-secs 0`), exit-7
  infrastructure failure.
- Browser spec updated for v2 export incl. theme-note ingestion.
- Phase 1.1 additions: duplicate-id rejection, golden fingerprint vector,
  missing-side (reject + fallback), base_sha mismatch, expected-review-id
  match/mismatch, ledger conflict + legacy upgrade, spoofed-marker,
  `x-ratelimit-reset` derivation, draft persistence + theme-note
  delete/recreate reconciliation.

## Out of scope (Phase 2 seeds)

Hosted feedback API, GitHub App OAuth, browser-to-server submission,
central backend. Phase 2 seams kept reusable: only the ledger + marker +
per-item status records live in `openfox-feedback` (transport-agnostic);
the submit loop remains in `feedback_cmd.rs` and its extraction into a
service-level function is deferred to Phase 2.
