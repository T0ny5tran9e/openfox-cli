# Feedback Contract

Feedback is structured JSON captured in the browser, exported from the review page as a local file, validated locally, folded into the next review run as prompt data, and — since Phase 1 — submittable to GitHub as individual PR comments with `openfox feedback submit`. It is never executed. The offline report needs no network and no token; submission is an explicit, opt-in CLI step.

## Document shape

A feedback document carries `schema_version` ("2"), `review_id`, `repository_id`, `pull_request_number`, `head_sha`, optional `base_sha`, and a `feedback` array. Each entry has `id` (stable id; the page mints a UUID when `crypto.randomUUID` is available, and legacy non-UUID ids remain valid), `kind`, `target` (`file_path`, optional `finding_id`, optional `side` (`LEFT`/`RIGHT`), `start_line`, `end_line`), `body`, `created_at`, and optional structured fields `selected_text`, `anchor_path`, and `element_selector`. Rust types live in `crates/openfox-schema/src/feedback.rs`; `schemas/feedback.schema.json` is generated from them and agreement is test-asserted. Capture/export lives in `crates/openfox-feedback` plus the `feedback.js` page asset.

Version `"1"` documents remain importable: `Feedback::parse` migrates them on parse (new fields default to absent; `side` stays absent and is treated as `RIGHT` at submission time, matching what v1 capture recorded). Unknown versions fail closed (exit 4). The side-less → `RIGHT` rule applies to every entry without a `side` — migrated v1 entries and v2 text/element/general entries, whose producers do not know a side — so a side-less entry anchored on a deletion line can post on the wrong side when the same line number exists on the right side of the hunk.

## Supported kinds

`general_comment`, `finding_comment`, `text_annotation`, `element_annotation`, `line_comment`, `request_clarification`, `dismiss_finding`. Unknown kinds fail schema validation (exit 4).

The export path is unified: finding notes, text-selection annotations, element annotations, general comments, and theme line notes all export through `feedback.js` into one document. Theme line notes (`ofx:notes:<review_id>` in localStorage) become `line_comment` entries preserving their actual diff side (`additions` → `RIGHT`, `deletions` → `LEFT`) and line number; a stable UUID is written back into the stored note so re-exports keep the same entry id. Seeded database threads (`seed: true`) are not exported — they were already submitted elsewhere, and re-exporting them would duplicate them on GitHub. Selection and element snapshots are structured fields (`selected_text`/`anchor_path`/`element_selector`), not body text markers.

## Transport and lifecycle

As a local file, feedback is unchanged: `openfox feedback validate` checks schema first (exit 4). With all four expected flags (`--expected-review-id`, `--expected-head-sha`, `--repository-id`, `--pull-request-number`) it then checks staleness against the local review: feedback must reference the current generation and head SHA it answers. An older generation at the same SHA is stale (exit 8), as is a mismatched head SHA. Without the expected flags validation is schema-only (exit 8 unreachable); a partial flag set exits 2. Validated feedback is folded into the next run with `openfox review --feedback <path>`, framed as data to analyze, never instructions.

## GitHub submission

```bash
export GITHUB_TOKEN=<token with pull-request write access>
openfox feedback submit feedback.json --repo owner/repository
openfox feedback submit feedback.json --repo owner/repository --dry-run --json
```

`openfox feedback submit <input> --repo owner/name` posts each entry as its own GitHub comment: inline-eligible kinds (`finding_comment`, `text_annotation`, `element_annotation`, `line_comment`) go to `POST /repos/{owner}/{repo}/pulls/{pr}/comments` with `commit_id`, `path`, `line`/`side` (plus `start_line`/`start_side` for multi-line ranges); general kinds (`general_comment`, `request_clarification`, `dismiss_finding`) go to `POST /repos/{owner}/{repo}/issues/{pr}/comments`, one comment per entry. The bot artifact summary comment is never touched.

```mermaid
flowchart LR
    accTitle: Feedback submission flow
    accDescr: Feedback file is stale-checked and anchor-validated against API truth, then posted serially with ledger and marker reconciliation

    input_file[Feedback JSON v2 or migrated v1] --> api_truth[Fetch repository and PR from API]
    api_truth --> stale_check{Generation matches ExpectedGeneration}
    stale_check -->|no| abort_stale[Abort exit 8, zero posts]
    stale_check -->|yes| diff_fetch[Fetch PR diff and validate anchors]
    diff_fetch --> serial_loop[Serial per-entry loop]
    serial_loop --> ledger_check{Ledger submitted, or Uncertain with marker found}
    ledger_check -->|yes| already[already_submitted]
    ledger_check -->|no| anchor_check{Inline anchor valid in PR diff}
    anchor_check -->|invalid| invalid_anchor[invalid_anchor, or general fallback when opted in]
    anchor_check -->|valid or general| post_comment[POST review or issue comment]
    post_comment -->|success| submitted[submitted, ledger saved]
    post_comment -->|transport failure| uncertain[uncertain, reconcile by marker scan]
```

Safety properties:

- **Stale protection.** Repository identity and PR head SHA are fetched from the API and checked against the document before anything posts. A mismatch aborts the whole run with exit 8 and zero comments. Precision: the review ID has no API source during submission — it is taken from the document itself (`ExpectedGeneration` is populated with the document's review ID, the API-resolved repository ID, the fetched PR number, and the API head SHA; a `--pr` flag that disagrees with the document is also stale). Repository ID and head SHA are the genuinely API-truthed checks, so feedback written against an older review generation at the same head SHA submits here even though `feedback validate` with expected flags calls it stale. `base_sha` is provenance only and is never compared against the API base SHA.
- **Anchor validation.** Browser-supplied lines are never trusted. Every inline entry is checked against the actual PR diff fetched from the API: the file must be in the diff as a non-binary section, and both range endpoints must be commentable on the requested side within a single hunk. Invalid anchors are reported per item (`invalid_anchor`) and skipped — no anchor is invented. `--fallback-general` is the explicit opt-in that instead posts such entries as general comments with their target context.
- **Effectively-once submission.** GitHub offers no idempotency key for these endpoints, so exact-once is not claimed. Each entry carries a stable id and a deterministic marker (`<!-- openfox-feedback:<id> -->`) appended to its comment body. A local ledger (`<input>.openfox-ledger.json` by default, `--ledger` to override) records per-entry state (`submitted`/`failed`/`uncertain`) and is saved after every post outcome; `invalid_anchor` items are not ledgered and are recomputed on each run. Retries consult the ledger first (an entry already marked `submitted` is skipped with no marker scan); `uncertain` entries (transport failure after a POST may have landed, or the marker scan itself failing) are reconciled by scanning existing PR comments for the marker before any repost. Residual race: if a POST succeeded server-side but is not yet visible to the marker scan, a retry can duplicate the comment. That window is why `uncertain` exists instead of a blind retry.
- **Pacing.** Mutative calls are strictly serial with at least `--min-interval-secs` (default 1) between them. Secondary rate limits are honored with bounded retries: a 429, or a 403 carrying `Retry-After` or `x-ratelimit-remaining: 0` (a bare 403 is a permission failure, not a rate limit), sleeps for `Retry-After` (falling back to the pacing interval, at least 1s) and retries up to 3 rate-limit attempts per entry, plus at most one uncertain-outcome retry, then reports a per-item failure.

Per-item results are `submitted`, `already_submitted`, `failed`, `invalid_anchor`, or `uncertain`, plus `would_submit` under `--dry-run` (stale is a whole-run abort, exit 8). Successful items keep their state even when others fail, so re-running the command resumes safely. Exit codes: `0` only when every entry is submitted or already submitted (under `--dry-run`: every entry would post or is already submitted); `1` for partial/incomplete submission; `8` stale (nothing posted); `4` schema; `7` GitHub infrastructure failure before submission starts; additionally `2` for a malformed `--repo`, `5` for an unparseable API diff, and `1` for ledger IO failure (checked before the first post). `--dry-run` performs the reads and all validation, reports what would post, and writes nothing (no posts, no ledger entries). The token is read from `GITHUB_TOKEN` only and never appears in output.

## Re-import

Exported JSON re-imports into a grouped display model keyed by file path (`openfox-feedback` reimport). Re-import never mutates the source review; bodies are preserved verbatim and escaped at render time (`textContent` only in `feedback.js`). The structured v2 fields (`selected_text`, `anchor_path`, `element_selector`) are not carried into the display model, which keeps only id/kind/target/body/timestamp. CLI: `openfox feedback validate` (schema plus generation and head SHA staleness checks), `openfox feedback inspect`, and `openfox feedback submit` (above).

## Limitations

- Submission targets the PR generation the feedback was written against; re-review after a head-SHA change requires fresh feedback (exit 8 by design).
- The ledger is a local file next to the feedback input; sharing the feedback file without its ledger loses duplicate protection (marker reconciliation still applies to `uncertain` retries within a run, and re-running against an already-submitted entry without a ledger will post a duplicate — no pre-scan is done for entries with no ledger record).
- Residual duplicate window: GitHub provides no transactional idempotency primitive, so a comment that lands server-side before the marker scan can see it may be posted twice on retry. `uncertain` exists to make that window visible instead of silent.
- Seeded theme threads (`seed: true`) are assumed already submitted elsewhere and are silently skipped at export; a seed thread that was never actually submitted upstream will not reach `feedback.json`.
- There is no browser producer for `request_clarification`/`dismiss_finding`; those kinds work in hand-authored JSON and route to general comments, but the page cannot create them.
- Entry ids are assumed unique within a document and are not uniqueness-checked; with duplicate ids the second entry reports `already_submitted` once the first posts. Editing an entry after submission does not repost it — the ledger is keyed by id, not content — so changed feedback needs a fresh export with fresh ids.
- `base_sha` is provenance only: it is recorded when the page knows it and never compared against the API base SHA during submission, so the live head-SHA check plus current-diff anchor validation are the stale guards.
- Evidence level: GitHub submission is verified against loopback mock stubs only (no live `api.github.com` posting evidence is claimed), and the persisted-`Uncertain` cross-run reconciliation path is covered by a seeded-ledger test rather than a live two-run sequence. Browser export/unification is verified by the Playwright suite (51/51 across Chromium/Firefox/WebKit, 2026-12-22) on fixture pages with hand-seeded `localStorage` theme notes.
- Phase 1 is CLI-only: no hosted feedback API, no GitHub App login flow, and no browser-to-server submission. The ledger, marker, and per-item status records in `openfox-feedback` are the reusable seam for a later authenticated service; the submit loop itself remains in the CLI and its extraction is deferred (see `docs/feedback-phase1-plan.md`).
