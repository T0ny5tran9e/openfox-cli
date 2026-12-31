# CLI reference

The `openfox` binary is the standalone Mode B interface defined in `docs/spec.md`. Every command is non-interactive, works on local files by default, and accepts the global `--json` flag. Network use is opt-in only: the `github` and `deploy` commands (ADR-0028) and the `--host-html` publish to surge.sh on `render`/`show`. Exit codes are defined in the specification and repeated at the end of this reference.

## 🌐 Global options

- `--json` may appear on any command. With `--json`, stdout carries exactly one JSON object and all diagnostics go to stderr. Without `--json`, output is plain text for a human reader.
- `--help` prints usage for the binary or for one command. `--version` prints the OpenFox version. Neither touches the project.
- Project paths resolve against the current directory. A relative `--project` is made absolute before any child process starts, so the agent working directory is never ambiguous. See `docs/agent-integration.md`.
- No command prompts. A missing required value is an argument error (exit `2`), never a question.
- Provider timeout and output cap defaults are 600s and 2,000,000 bytes. There is no `--timeout` flag; set `OPENFOX_LLM_TIMEOUT_SECONDS` or the `timeout_seconds` key in `.openfox/config.toml`.
- OpenCode `--standalone` is opt-in only (experimental OpenCode v2 CI escape hatch, not v2 support): set `OPENFOX_LLM_OPENCODE_STANDALONE=true` (only `true`/`false` accepted) or `opencode_standalone` in `.openfox/config.toml` under `[llm]`. Default off. See [docs/agent-integration.md](agent-integration.md).
- Project config: `<repo>/.openfox/config.toml` is the only committable path under `.openfox/` (all other `.openfox/` state is git-ignored; ADR-0033). The CLI reads it, never writes it, and treats it as fail-closed: an unknown key or section anywhere in the file exits `2` naming it. Precedence per key is flag > env (`OPENFOX_LLM_*`) > committed project > user config > defaults, except `[llm] base_url`, whose file order inverts to flag > env > user > committed — and a committed `base_url` that is honored must be `https` (plain `http` only for `127.0.0.1`/`localhost`), else exit `2` naming `base_url`. A non-empty `OPENFOX_CONFIG` env var selects a different config file for every command that reads one.
- Because a tracked `.openfox/config.toml` can change provider and `base_url` from a same-repo PR, add it to `CODEOWNERS` in repositories that run reviews in CI.

## 🗂 `openfox segments`

Runs a full segment-based review: plans segments, generates review content through the agent, validates it, and writes `.openfox/review.json` plus the `diff.json` sidecar.

```bash
openfox segments --opencode ./project
openfox segments --agent opencode --project ./p
```

| Flag | Meaning |
|---|---|
| `--opencode` | Use the OpenCode agent (boolean shorthand for `--agent opencode`); the project path is the separate positional `[PROJECT]` argument or `--repo`/`--project` |
| `--agent <name>` | Agent/provider name: `opencode`, `claude-code`, `pi`, `direct` (aliases: `claude` → `claude-code`, `openai-compatible` → `direct`). claude-code, pi, and direct are unsupported and unclaimed in v1 (may break); the only supported contract is opencode |
| `[PROJECT]` / `--repo <path>` / `--project <path>` | Project directory to review (positional, `--repo`, or its `--project` alias; positional plus `--repo` together is an argument error, exit `2`). Default: current directory |
| `--base <ref>` | Base Git ref for the diff. Default: `HEAD~1` |
| `--head <ref>` | Head Git ref for the diff. Default: `HEAD` |
| `--output <path>` | Review IR destination. Default: `<project>/.openfox/review.json` |
| `--force` | Allow overwriting an existing output file (without it, an existing output file refuses, exit `1`) |
| `--provider <name>`, `--base-url <url>`, `--model <provider/model>`, `--feedback <path>` | Provider/model selection and feedback folding, as in `review` below |
| `--repository-owner <name>`, `--repository-name <name>`, `--repository-id <n>`, `--pr-number <n>`, `--pr-url <url>`, `--generation <n>` | Review identity fields (defaults documented under `review`) |

- Output is the validated Review IR written to `.openfox/review.json` (or `--output`), plus the sibling `diff.json` sidecar. No segment plan is stored for reuse: `segment` and `review` each run a fresh review.
- A `--agent` value outside `opencode`, `claude-code`, `pi`, `direct` (and the aliases above) is an argument error (exit `2`). OpenFox never substitutes a different agent silently, except through an explicitly configured fallback provider pool.
- With `--json`, stdout is the standard ok/degraded outcome object; the review content is in the written file.

## 📖 `openfox segment`

Generates a review containing only the named segment: runs a fresh full review and filters it to that segment (no stored plan is read).

```bash
openfox segment --id x
```

| Flag | Meaning |
|---|---|
| `--id <id>` | Stable segment ID from a prior `openfox segments` run. Required |
| `[PROJECT]` / `--repo <path>` / `--project <path>` | Project directory (positional, `--repo`, or its `--project` alias; both together is exit `2`). Default: current directory |
| `--output <path>` | Where to write the review IR. Default: `<project>/.openfox/review.json` |
| `--force` | Allow overwriting an existing output file |

All other `segments` flags (`--agent`, `--opencode`, `--base`, `--head`, `--provider`, `--model`, `--base-url`, `--feedback`, identity fields) apply as documented there.

- An unknown `--id` fails. The command never guesses the nearest segment.
- Mode A equivalent: `/openfox-partition` inside a current OpenCode session generates the same segment content with no nested process.
- With `--json`, stdout is the standard ok/degraded outcome object; the segment content is in the written file.

## 🔍 `openfox review`

Runs the full pipeline: diff snapshot, segment plan, agent review content, validation, Review IR output.

```bash
openfox review --project ./p --base main --head HEAD
openfox review --project ./p --base main --head HEAD --output .openfox/review.json
openfox review --project ./p --base main --head HEAD --feedback .openfox/feedback.json
```

| Flag | Meaning |
|---|---|
| `--project <path>` | Project directory to review |
| `--base <ref>` | Base Git ref for the diff |
| `--head <ref>` | Head Git ref for the diff |
| `--agent <name>` | --agent also accepts claude-code, pi, and direct from the earlier design; they are unsupported and unclaimed in v1 (may break); the only supported contract is opencode |
| `--model <provider/model>` | Optional model, forwarded to OpenCode only when given |
| `--feedback <path>` | Previously validated feedback file, folded into the prompt as data |
| `--output <path>` | Review IR destination. Without it, `review` prints the IR to stdout and writes no file and no sidecar |
| `--gate` | Enable CI gate (ADR-0034): exit `1` when any emitted finding meets `[ci].gate_min_severity`; writes outputs and sets `openfox_gate=failed` in `$GITHUB_OUTPUT` |
| `--preview` | Zero-LLM preview: diff/coverage manifest only (`provider_calls: 0`), no provider call |
| `--redact-config <path>` | Apply regex redaction rules before output/render (credential scan/exit 9 still active) |
| `--forge <kind>` | Forge adapter for posting/stale-head checks (opt-in) |
| `--expected-head-sha <sha>` | Expected PR head SHA for stale-head guard (exit 8 on mismatch) |

- The written document carries the local identity defaults from `docs/spec.md` Section 5: repository owner `local`, repository name = the repo directory name (`local` fallback), repository ID `0`, pull request number `0`, pull request URL `local://<repo name>`.
- Invalid agent output fails validation (exit `4`) and writes no successful review.
- An empty diff produces a deterministic empty review and makes no agent call.
- When the review is written to a file, the diff snapshot is also written to `diff.json` next to that file (a regenerable cache, see the `render` section). stdout-only review output writes no sidecar. A sidecar write failure is exit `5`. By contrast, `segments` and `segment` default to `.openfox/review.json` plus the sibling `diff.json`.
- A degraded-quality review exits `6` after its outputs are written. With file output, `--json` carries the standard outcome keys plus the full `quality` report with `"error": "degraded_quality"` and a `posted` object (`summary`, `inline_count`, `demoted_count`, `gate`); stdout `review` with `--json` emits the IR itself as the single JSON object (no outcome keys) and still exits `6`.
- Posting locations come from `[review] summary_location` (`pr_comment|review_body|job_summary|none`) and `[review] findings_location` (`inline|summary_only|both`). `job_summary` appends to `$GITHUB_STEP_SUMMARY` (no-op + warning when unset). Remote forge posting is wired by the forge adapter (Todo 11); `show` never posts and gains no `posted` field.

## 🧾 `openfox diff`

Prints the diff snapshot the pipeline would use. Never calls an agent.

```bash
openfox diff --project ./p --base main --head HEAD --json
openfox diff --project ./p --base main --head HEAD
```

| Flag | Meaning |
|---|---|
| `--repo <path>` | Repository worktree to diff (alias: `--project`). Default: current directory |
| `--base <ref>` | Base Git ref. Default: `HEAD~1` |
| `--head <ref>` | Head Git ref. Default: `HEAD` |
| `--json` | Emit the inventory and patch data as one JSON object |

- With `--json`, stdout is one JSON object with `status`, `code`, `error`, `base_sha`, `head_sha`, and a `files` list. Each file object carries `path`, `previous_path`, `status`, `additions`, `deletions`, `binary`, and `ignored`. The `ignored` boolean marks files matched by the default-ignore patterns layered under the repo-root `.openfoxignore` (see `docs/spec.md`).
- Without `--json`, the same information prints as human-readable text, with ` (ignored)` appended to an ignored file line and ` (binary)` to a binary file line.
- A bad ref or a non-Git project is a Git failure (exit `5`).

## 🎨 `openfox render`

Renders a validated review document to one offline HTML file, or — with `--format md` — to a GitHub-flavored markdown file built from the same run-data document (frontmatter, overview, segments, findings, files table, and one `diff` block per file; see `docs/md-export-experiment.md`).

```bash
openfox render --input .openfox/review.json --output .openfox/review.html
openfox render --input .openfox/review.json --output .openfox/review.html --diff .openfox/diff.json
openfox render --input .openfox/review.json --output .openfox/review.html --project ./p
openfox render --input .openfox/review.json --output .openfox/review.md --format md
openfox render --input .openfox/review.json --output .openfox/review.html --host-html my-review.surge.sh
```

| Flag | Meaning |
|---|---|
| `--input <path>` | Review IR JSON to render. Required |
| `--output <path>` | Destination file (HTML or markdown, per `--format`). Required |
| `--format <html\|md>` | Output format. Default: `html` |
| `--host-html <domain>` | After writing the local file, publish the HTML to surge.sh at this bare domain (e.g. `my-review.surge.sh`). HTML format only; see the hosting bullet below |
| `--diff <path>` | Explicit diff snapshot JSON (a `diff.json` sidecar) to embed. Takes precedence over the sibling sidecar and `--project`. Read, parse, or SHA mismatch failures are exit `5` |
| `--project <path>` | Repository worktree to re-acquire the diff from, by the review base and head SHAs, when no diff file resolves. Alias: `--repo` |

- The HTML output file is self-contained: CSS, JavaScript, and assets are inlined, and the page makes no network calls. The markdown output is a single plain-text file with no external references.
- Credential-shaped input is refused before any bytes are written (exit `9`).
- Rendering an invalid document fails validation (exit `4`) and writes nothing.
- Diff resolution order is `--diff`, then a sibling `diff.json` next to `--input` whose base and head SHAs match the review, then `--project` re-acquisition by the review SHAs, then no diff. A corrupt, stale, or mismatched sibling sidecar falls through silently, a failed `--project` re-acquisition falls through to a no-diff render, and only an explicit `--diff` failure is an error (exit `5`). The resolved diff, when any, is embedded in the HTML and is the source of truth; the sidecar is only a cache.
- A degraded-quality review (`quality.status` of `degraded`) still writes the HTML file, then exits `6` with a warning on stderr in human mode. In `--json` mode the single outcome object carries the standard outcome keys plus the full `quality` report, with `"error": "degraded_quality"`.
- Hosting (`--host-html <domain>`) publishes the written HTML to surge.sh as a subprocess (`surge <dir> <domain>`, falling back to `npx --yes surge@latest` when no surge binary is on PATH), per the non-interactive workflow in <https://surge.sh/docs/agents.md>. The page becomes **public** at `https://<domain>` — anyone with the URL can read the review, diff included, so only host reviews you mean to share. Credentials come from the `SURGE_TOKEN` environment variable or a saved surge login, inherited through the child environment (never argv, never printed); stdin is null so surge aborts instead of prompting when credentials are missing. The HTML is staged as `index.html` in a temp directory, which is removed after publishing, so surge's `CNAME` write never touches the output directory. A malformed domain (anything but a bare host name), or `--host-html` with `--format md`, exits `2` before anything is written. A publish failure (missing CLI, missing login, refused domain) exits `1` naming surge's own trailing diagnostics; the local HTML file is kept. On success the human output is `hosted https://<domain>` and the `--json` outcome gains a `host_url` key (also present on a degraded exit-`6` outcome, which still exits `6`).

## 🧪 `openfox prep`

Writes the deterministic prep artifact for a diff scope: the canonical text the agent (Mode A) or provider (Mode B) authors segments against. Prints only the artifact path on stdout in human mode; with `--json` it prints one object carrying `status`, `code`, `error`, `path`, `scope_key`, `kind`, and `files`.

```bash
openfox prep --repo ./p --scope committed --base main --head HEAD
openfox prep --repo ./p            # auto: dirty tree = work scope, clean = committed
openfox prep --repo ./p --scope staged
```

| Flag | Meaning |
|---|---|
| `--repo <path>` | Repository worktree. Default: current directory |
| `--scope <kind>` | `auto`, `committed`, `work`, `staged`, or `unstaged`. Default: `auto` |
| `--base <ref>` | Base ref (default: detected `origin/HEAD`, then `main`, `master`, `origin/main`, `origin/master`) |
| `--head <ref>` | Head ref for committed scope. Default: `HEAD` |
| `--instructions <text>` | Extra instructions appended after any repo-root `.openfoxinstructions` file; the combined text is truncated to 1000 chars and emitted as an `=== ADDITIONAL INSTRUCTIONS ===` section |
| `--out <path>` | Artifact path. Default: `<repo>/.openfox/prep/<scope-hash>.txt` |

- The artifact lists `INVENTORY` (all files, pre-filter), `HISTORY`, `IGNORED FILES` (inventoried paths whose hunks are withheld), and `PATCH` in dual-number format (`old new |content`, blank column for the missing side) with per-file headers carrying `+A/-D` counts (ADR-0016) — line numbers and counts are copied from it, never counted or scripted. Header grammar is `--- <path> [<status>] +A/-D | base line <N> ---`; binary files emit the same header (`+0/-0` when numstat reports `-`) plus a `[binary]` line. Each hunk carries a `--- hunk @<old_start>: @@ … @@ ---` subheader; `IGNORED FILES` is omitted when empty, and the artifact opens with a `Stats: N files, +A/-D lines (…)` line inside `INVENTORY`. Parsers must handle the counts segment in the header shape.
- Scope semantics: committed diffs run from the merge-base (an explicit `--head` forces committed even on a dirty tree under `auto`); `work` diffs the whole worktree against the merge-base including untracked files (synthesized from `/dev/null`, skipped past a 50 MiB aggregate cap); `staged` is index-vs-HEAD; `unstaged` is worktree-vs-index.
- Record the exact scope arguments and pass them unchanged to `openfox show`; do not modify the working tree between `prep` and `show`.
- Git failures exit `5`; over-long instructions exit `2`.

## 🎬 `openfox show`

Validates agent-authored segments against an independently recomputed scope, stores the run in SQLite, and exports the single-file HTML.

```bash
openfox show .openfox/agent-output.json --repo ./p --scope committed --base main --head HEAD
openfox show .openfox/agent-output.json            # committed pair from the IR SHAs
openfox show .openfox/agent-output.json --no-export
```

| Flag | Meaning |
|---|---|
| `<segments>` | Agent-output Review IR JSON (positional). Required |
| `--repo <path>` | Repository worktree. Default: current directory |
| `--scope`, `--base`, `--head` | Scope to recompute; repeat the exact `prep` scope |
| `--export <path>` | HTML export path. Default: `<repo>/.openfox/review.html` |
| `--no-export` | Store only; skip the HTML export |
| `--host-html <domain>` | After writing the export, publish it to surge.sh at this bare domain (e.g. `my-review.surge.sh`); conflicts with `--no-export`. See the hosting bullet under `render` |

- `show` never posts to forges and gains no `posted` field in its JSON outcome.

- Coverage is hard: every non-ignored hunk must be referenced by exactly one segment `hunk_refs` entry. Missing, extra, or duplicate hunks fail with exit `4`, listing each offending `filePath`/`oldStart`; nothing is stored and any prior export is untouched. Malformed or mis-shaped JSON — including `segments`/`files`/`findings`/`quality` nested inside `summary` — fails the same exit-`4` schema class with the nesting mistake named in the message (ADR-0021). The segment id `segment-supporting` is reserved — `show` synthesizes that segment for ignored and zero-hunk files listed in `file_paths`. Files already listed in an authored supporting segment are listed again in the synthetic segment (its file list is snapshot-derived). Authored `files[]` counts/status are advisory: `show` overwrites the inventory from the recomputed snapshot before storing/exporting (ADR-0016; the overwrite is silent — show stdout carries no files/overwritten key).
- Quality floor: after sanitize, a substantive authored segment (at least 20 changed lines across non-ignored files, or at least 3 non-ignored files) with neither a linked finding nor a surviving key change forces `degraded` quality and exit `6` (outputs still written); a `clearance_note` note alone does not satisfy the floor (ADR-0015); docs/config-only segments are floor-exempt (ADR-0023) and the synthetic supporting segment is exempt by construction.
- Key-change line refs outside their segment's hunks are dropped, and a key change left with no surviving refs is dropped whole (counts are reported). Literal `\n` sequences in prologue fields, segment summaries, and key-change content are unescaped outside inline code spans (fenced blocks included); findings, titles, and risk text are not unescaped.
- The run (scope triple, prologue, segments, key changes, findings, file inventory — never the diff) is stored in `<repo>/.openfox/openfox.sqlite` with hashed external ids; re-showing the same scope replaces the run and preserves reviewer view state for surviving ids. Gitignore `.openfox/` so the database is never committed.
- The exported HTML embeds the run-data (per-segment `segmentHtml` via intermediate reconstruction when file contents are available, segment-hunk filtering otherwise; mermaid sources) in the canonical template. Before writing it, `show` validates the document structurally (no leftover injection tokens, exactly one parseable run-data block with the top-level keys the template consumes and no raw `</script` breakout, one exact app mount, terminated document) and exits `1` naming every problem it detects instead of writing a broken export, leaving any prior export untouched; `--no-export` skips this. A degraded-quality review still stores and exports (unless validation fails), then exits `6`. An export/render failure after the store write exits `1` with the run already stored. Note `show` does not re-check agent identity stamps or finding locations against the recomputed scope (Mode B pipeline checks; the file inventory itself is overwritten from the recomputed snapshot above), and otherwise trusts the authored `quality` value apart from the floor override above; all working-tree kinds share one `ofx1:worktree:` scope key and replace each other on re-show.

## 📡 `openfox serve`

Serves a stored run over loopback HTTP, recomputing diffs and file contents per request so working-tree scopes always reflect disk.

```bash
openfox serve --repo ./p                 # latest run at the printed URL
openfox serve --repo ./p --port 0 --run ofx1:committed:<base>:<head>:<merge-base>
```

| Flag | Meaning |
|---|---|
| `--repo <path>` | Repository worktree holding `.openfox/openfox.sqlite` |
| `--port <n>` | Loopback port (0 = ephemeral; URL printed on stdout) |
| `--run <scope_key>` | Run served at `/`. Default: latest stored run |

- Routes: `GET /` and `GET /runs/<scope_key>` (single-file HTML), `GET /api/runs/<scope_key>/segments` (run-data JSON), `GET /api/runs/<scope_key>/diff.patch` (`patch` + `fileContents`), and `POST /api/runs/<scope_key>/viewer-state` (replaces reviewer view state; unknown segment or key-change ids are rejected with `400`).
- Startup prints the served URL, then two hint lines for the served run: `segments: <base>/runs/<scope_key>` (the segments page) and `api segments: <base>/api/runs/<scope_key>/segments` (its run-data JSON). With no run stored, the hint lines are replaced by one no-runs line (no runs stored yet, directing the operator to run `openfox show` first). The scope key in hint URLs is percent-encoded, and hint lines print in human mode only (JSON mode prints only the JSON outcome). With an explicit `--run <key>`, hints print for that key even if it is not stored.
- The server binds `127.0.0.1` only and runs until interrupted. No network beyond loopback is used. Store-open and bind failures exit `1`. `GET /` with no stored run returns `404`; other missing-run GETs (`/runs/<key>` and the API routes) fall through to `500`, and POST viewer-state returns `404`. View-state POST replaces all three sets (omitted fields clear) and validates segment/key-change ids (`400` on unknown ids); file paths are not validated.

```mermaid
flowchart LR
    accTitle: OpenFox prep/show/serve pipeline
    accDescr: Prep writes a deterministic artifact, the agent authors segments against it, and show validates coverage before storing the run in SQLite and exporting one HTML file; serve recomputes diffs per request
    prep[openfox prep] --> artifact[prep artifact]
    artifact --> author[agent authors segments]
    author --> show[openfox show]
    show --> store[(SQLite store)]
    show --> export[review.html]
    store --> serve[openfox serve]
```

## 💬 `openfox feedback inspect`

Shows what a feedback file targets, without applying it.

```bash
openfox feedback inspect --input .openfox/feedback.json
```

| Flag | Meaning |
|---|---|
| `--input <path>` | Feedback JSON file to inspect. Required |

- Human output is a header (`review_id`, `head_sha`, entry count) plus per-file entry counts; it does not list entry bodies. The `--json` object carries the same counts as a `files` list.
- Inspect never modifies the review, the feedback file, or the project.
- With `--json`, the listing is one JSON object on stdout.

## ✅ `openfox feedback validate`

Checks a feedback file against the feedback schema and the current review generation.

```bash
openfox feedback validate --input .openfox/feedback.json --json
```

| Flag | Meaning |
|---|---|
| `--input <path>` | Feedback JSON file to validate. Required |
| `--expected-review-id <id>`, `--expected-head-sha <sha>`, `--repository-id <n>`, `--pull-request-number <n>` | Expected identity/generation the feedback must match. All four or none: a partial set exits `2` |
| `--json` | Emit the verdict as one JSON object |

- Schema failures exit `4`. With all four expected flags set, stale feedback (wrong generation or head SHA) exits `8`; without them validation is schema-only (generation unchecked, exit `8` unreachable).
- Local identity follows the zeroed defaults: repository ID `0`, pull request number `0` are valid locally and are not, by themselves, a failure.
- A passing validation means the file may be passed to `openfox review --feedback`. Validation itself applies nothing.

## 📨 `openfox feedback submit`

Posts each feedback entry to GitHub as its own PR comment: inline-eligible kinds as pull-request review comments, general kinds as issue comments. Opt-in; needs `GITHUB_TOKEN` (env only, never a flag). Full contract in `docs/feedback-contract.md`.

```bash
openfox feedback submit feedback.json --repo owner/repository
openfox feedback submit feedback.json --repo owner/repository --dry-run --json
```

| Flag | Meaning |
|---|---|
| `<input>` (positional) | Feedback JSON file (schema v2; v1 files migrate on parse). Required |
| `--repo <owner/name>` | Repository to comment on. Required (the document carries only the numeric repository id) |
| `--pr <n>` | Pull-request number. Default: the document value; a mismatch is stale, exit `8` |
| `--expected-review-id <id>` | Verify the review identity independently of the document. Mismatch is stale, exit `8`. Without it the review ID is taken from the document and the output says so (`review_id_verified: false` in JSON) |
| `--github-base-url <url>` | GitHub API base URL. Default `https://api.github.com` |
| `--ledger <path>` | Submission ledger path. Default: `<input>.openfox-ledger.json` |
| `--min-interval-secs <n>` | Minimum seconds between mutative GitHub calls. Default `1` |
| `--fallback-general` | Post entries with invalid inline anchors as general comments instead of failing them per item |
| `--dry-run` | Fetch, stale-check, and anchor-validate only; post nothing, write no ledger |
| `--json` | Emit the per-item results and counts as one JSON object |

- Before posting anything, repository ID and PR head SHA are fetched from the API and checked against the document generation; a stale document aborts with exit `8` and zero comments. A document `base_sha`, when present, is likewise compared against the live PR base SHA. Inline anchors are validated against the actual PR diff (file present, range commentable on the requested side); invalid anchors never post inline. Native v2 entries without a `side` fail with reason `missing_side` (only migrated v1 entries carry a stamped `RIGHT`) unless `--fallback-general` is passed. Duplicate entry ids fail validation (exit `4`).
- Output is one line per entry (`<id>: <status> (<detail>)`) plus a summary line, or one `--json` object with per-entry `results` and counts. Statuses: `submitted`, `already_submitted`, `failed`, `invalid_anchor`, `uncertain`, plus `would_submit` under `--dry-run`. The bot artifact summary comment is never modified.
- Exit `0` only when every entry is `submitted`/`already_submitted` (under `--dry-run`: every entry would post or is already submitted). Partial or incomplete submission exits `1`; already-submitted entries keep their state, so re-running resumes safely. Ledger records are bound to repository/PR/head SHA plus an entry-content fingerprint: a changed entry under a submitted id fails that item (`ledger_conflict` detail) instead of posting or skipping. See `docs/feedback-contract.md` for the ledger/marker reconciliation model and its residual race.

## 🩺 `openfox doctor`

Reports local readiness. Installs nothing, edits nothing, downloads nothing.

```bash
openfox doctor
openfox doctor --json
```

- Reports Git availability, the `opencode`/`pi`/`claude` binaries with probed presence and version (including whether `opencode` supports `--format json`; no pinned-version comparison is made), and config provider/model validity. It does not report the Rust toolchain or the effective timeout/output cap.
- `--repo <path>` selects the project whose config is probed. Default: current directory.
- `--json` adds `config_tracked` (boolean: whether the effective project config is git-tracked — only a tracked file can arrive via a same-repo PR) and `config_warnings` (array of warning names; currently `base_url`, present when a tracked config sets `[llm] base_url`, which the resolve-time rule restricts to `https`). Human output adds `config file: <path> (git-tracked|not git-tracked)` and one warning line per entry. A malformed config still exits `2`; warnings never change the exit code.

## 🔌 `openfox provider`

- `openfox provider list` prints the configured providers.
- `openfox provider check <provider>` probes one provider: present exits `0` with the probed version/capability, absent or unavailable exits `3`, unknown name or malformed config exits `2`.
- Missing optional tools are findings in the report. Absence is reported, never hidden and never auto-fixed.
- With `--json`, the report is one JSON object on stdout.

## 📥 `openfox install`

Copies the shipped agent artifacts for one named agent into the project or the global agent home. Syntax: `openfox install <AGENT> [--scope project|global] [--project <path>] [--skill <name>] [--force] [--dry-run]` (plus the global `--json` flag). Only this explicit command writes agent artifacts; review and `doctor` install nothing (ADR-0025).

```bash
openfox install opencode --scope project
openfox install claude-code --scope global
openfox install opencode --dry-run
```

| Flag | Meaning |
|---|---|
| `<agent>` | Agent whose artifact to install (positional): `opencode`, `claude-code`, `pi`, or `cursor` |
| `--scope <kind>` | `project` or `global`. Default: `project` |
| `--project <path>` | Project directory for project scope. Default: `.` |
| `--skill <name>` | Skill to install. Default: `openfox-review`, the only shipped skill |
| `--force` | Overwrite existing targets. Without it, preflight refuses before writing anything |
| `--dry-run` | Validate and report the planned files, write nothing, exit `0` once preflight passes (an existing target without `--force` still refuses with exit `1`) |

- Artifact mapping, project scope: `opencode` installs commands `openfox-partition.md` and `openfox-resolve.md` at `.opencode/commands/`; `claude-code` installs the skill at `.claude/skills/openfox-review/SKILL.md`; `pi` installs the skill at `.agents/skills/openfox-review/SKILL.md`; `cursor` installs the rule at `.cursor/rules/openfox-review.mdc`.
- Artifact mapping, global scope: `opencode` installs the same two commands at `~/.config/opencode/commands/`; `claude-code` at `~/.claude/skills/openfox-review/SKILL.md`; `pi` at `~/.agents/skills/openfox-review/SKILL.md`; `cursor` at `~/.cursor/rules/openfox-review.mdc`. The opencode global path honors `XDG_CONFIG_HOME` when set, else `~/.config`.
- Preflight: if ANY target exists and `--force` is absent, the command refuses BEFORE writing anything, exit `1`, with the message `refusing to overwrite existing '<path>' (pass --force)`.
- Exit mapping: unknown agent, unknown skill, or global scope with `HOME` unset exits `2` (`invalid_args`); an existing target without `--force` exits `1` as above; a write failure exits `1`; `--dry-run` exits `0` and writes nothing once preflight passes (existing target without `--force` still refuses, exit `1`).
- With `--json`, stdout is one object: `{status,code,error,message,agent,scope,skill,dry_run,installed:[{target,source,bytes,action}]}`.
- The install set is not the review adapter set: installing an artifact for claude-code, pi, or cursor claims no review adapter for them. Only opencode is a claimed review contract in v1.

## 🐙 `openfox github ...`

Opt-in GitHub API commands (`openfox-github`, ADR-0028). `GITHUB_TOKEN` (env only) is required; missing/empty exits `7` (`github`). `--github-base-url` defaults to `https://api.github.com` (loopback stubs in tests). All take `--repo owner/name`. Identity and SHAs always come from API responses, never from model output.

- `github repo --repo owner/name` — resolve the immutable numeric repository id. `--json` adds `repository_id`, `owner`, `name`, `full_name`, `html_url`.
- `github pr --repo owner/name --pr <n> [--diff | --diff-output <path>]` — fetch PR number/URL/state, base/head SHA + refs, author association. `--diff` also acquires the PR diff as data via the API (printed, or in the `diff` JSON field); `--diff-output <path>` writes it to a file instead (`diff_path`, `diff_bytes` in JSON). `--pr 0` exits `2`.
- `github comment --repo owner/name --pr <n> --artifact-url <url> --review <ir.json> [--generation <n>]` — post or update-in-place the bot artifact comment (`<!-- openfox:review -->` marker; only bot/collaborator-authored marker comments are patched, planted markers are ignored). Review id + head SHA come from the IR; a stamped IR PR number that disagrees exits `8`. `--json` adds `comment_id`, `comment_url`, `comment_created`, `generation`, `review_id`, `head_sha`, `pr_number`.
- `github feedback --repo owner/name --pr <n> --review <ir.json> [--output <path>]` — fetch PR conversation comments and return the latest whose `<!-- openfox:feedback -->` payload validates and matches the review id + head SHA. Malformed marker payload: exit `7` (rejectable, nothing dispatched). Only-stale feedback: exit `8`. No feedback comment at all: exit `1`. With `--output`, writes the feedback JSON file (usable by `feedback validate` and `review --feedback`) and `--json` reports `output`, `review_id`, `head_sha`, `repository_id`, `pr_number`, `feedback_entries`; without `--output`, `--json` emits the feedback document itself.

## 🚀 `openfox deploy publish|teardown|reconcile`

Opt-in Surge publishing with the contents-API deployment registry (`openfox-deploy`, ADR-0028; registry `.openfox/registry.json` on the default branch, machine commit `openfox: registry update`). Production writes use the contents store (`GITHUB_TOKEN`); `--registry-file <path>` swaps in the local `FileStore` (tests/local only — never commit it to a PR branch). `OPENFOX_SURGE_BASE_DOMAIN` (environment only; no CLI flag and no config-file setting) is required for `deploy publish` — including `--dry-run` — has no hardcoded default in this logic, and is validated as a bare DNS hostname (no scheme, path, port, or wildcard). `SURGE_TOKEN` only (never `surge login` in CI, never email/password) is passed to the Surge child process environment only. Deploy failures exit `1`, invalid deployment input exits `2`, GitHub failures exit `7`.

- `deploy publish --input <html> --review <ir.json> --repo owner/name --pr <n> [--repository-id <id>] [--expected-head-sha <sha>] [--generation <n>] [--surge-executable <path>] [--registry-file <path>] [--registry-branch <ref>] [--github-base-url <url>] [--dry-run]` — cross-checks stamped IR identity against the flags (mismatch, or `--expected-head-sha` mismatch, exits `8` with nothing published; local-default stamps never mismatch), resolves the repository id (flag → IR → API), computes generation (flag, else registry count for repo/PR/head + 1), and mints the domain `pr-{pr_number}-{deployment_id}-{repo_slug}.{OPENFOX_SURGE_BASE_DOMAIN}` (for example `pr-42-0123456789abcdef0123456789abcdef-openfox-cli.openfox.surge.sh` or `pr-42-0123456789abcdef0123456789abcdef-openfox-cli.previews.example.com`). The `{deployment_id}` is the existing 32-character random lowercase hex value (128-bit), never derived from caller data or comment text, and is the domain's only secret component; the PR number, repository slug, and base domain are public naming/configuration components, not secrets or authorization. The repository slug is deterministically normalized from the repository name; if it would exceed the 63-character first label, it is shortened with a `-r{repository_id}` suffix. It then publishes, records `active`, and upserts the artifact PR comment. `--dry-run` prints the plan (human/`dry_run:true` JSON with `domain`, `deployment_id`, `generation`, `review_id`, `head_sha`, `url`) and spawns/writes/comments nothing, needing no token, but still requires a valid `OPENFOX_SURGE_BASE_DOMAIN`. Missing review file exits `4`.
- `deploy teardown --repo owner/name --pr <n> --deployment-id <id> --domain <domain> [--repository-id <id>] [--dry-run] ...` — exact registry identity only: id, PR, and exact recorded domain must match or it refuses before spawning (exit `1`); unknown deployment exits `1`; already-cleaned is a no-op success. It ignores `OPENFOX_SURGE_BASE_DOMAIN` and uses only the exact persisted registry domain; pattern matching never authorizes teardown. Legacy `pr-<n>-<32hex>.surge.sh` records remain valid. `--dry-run` prints the plan only.
- `deploy reconcile --repo owner/name (--closed-pr <n[,n...]> | --all-closed) [--repository-id <id>] [--dry-run] ...` — tears down every non-cleaned deployment of closed PRs (idempotent) and reports `torn_down` / `already_cleaned` / `failed` domains; `--all-closed` discovers closed PR numbers via the GitHub list API. Like `teardown`, it ignores `OPENFOX_SURGE_BASE_DOMAIN`, acts only on exact persisted registry domains, and keeps legacy `pr-<n>-<32hex>.surge.sh` records valid. `--dry-run` reports `would_teardown` instead and spawns nothing.
- Namespace/token requirements: intended `SURGE_TOKEN` scope is `*.{OPENFOX_SURGE_BASE_DOMAIN}`. The operator must own/control the configured base domain in Surge (for `surge.sh` parent namespaces, the same Surge account/org must own the parent domain before Surge accepts the wildcard scope), configure DNS/hosting appropriately for the chosen domain, and store the token only in the CI secret store. No specific namespace is claimed to work universally and there is no full-account token fallback. The wildcard token can publish/teardown across the whole configured namespace (not per-repository isolation), and HTTPS issuance depends on the selected domain/Surge setup. Verify a new namespace disposably before relying on it: mint a wildcard token, publish a nested host, confirm HTTPS with a verified `curl`/`openssl` hostname check, confirm out-of-scope rejection, tear down, then roll back (revoke the token / release temporary ownership). The live spike passed on the test account only after temporarily owning `openfox.surge.sh` (released afterward); production requires permanently owning/controlling the configured base. See `docs/spec.md` (`openfox deploy`).

## 📤 Exit codes

| Code | Meaning |
|---|---|
| `0` | Success |
| `1` | General failure (render/export and write failures; agent/provider failures in the review pipeline exit `3`) |
| `2` | Argument or configuration error |
| `3` | Provider failure |
| `4` | Schema validation failure |
| `5` | Git or diff failure |
| `6` | Degraded quality: outputs are written, and the review carries `quality.status` of `degraded` with warnings |
| `7` | GitHub API or permission failure (opt-in `github`/`deploy` commands; includes missing `GITHUB_TOKEN`) |
| `8` | Stale feedback: wrong generation or head SHA |
| `9` | Security refusal, such as credential-shaped render input |

Exit `6` is reported after outputs are written, so a degraded `review`, `segments`, `show`, or `render` run still produces its files (stdout `review` produces the IR on stdout instead of a file). For file-output `review`/`segments` and degraded `render`, `--json` carries the full `quality` report alongside the standard status, code, error (`degraded_quality`), and message keys; stdout `review` with `--json` instead emits the IR itself as the single JSON object, with no outcome keys, and still exits `6`.

Degraded `show` `--json` carries the same keys plus `quality`, `scope_key`, `segments`, `dropped_refs`, `dropped_key_changes`, `dropped_ref_details`, `synthetic_other`, `export`, and `store`. Successful (exit `0`) `show` `--json` also carries `dropped_ref_details`. Both payloads add `prior_finding_ids` (`{id, title, file_path}` list) when a prior run exists for the scope. Each entry of `dropped_ref_details` names one dropped line ref as `{segment_id, key_change, file_path, side, start_line, end_line, reason, valid_ranges}`, where `side` is `additions` or `deletions`, `reason` is `invalid_range`, `out_of_hunk`, or `duplicate`, and `valid_ranges` are the sorted `lo-hi` spans for that file and side in the segment (empty when the segment has no such span); the array length equals `dropped_refs` and is empty when nothing was dropped. The detail is outcome-only — it is never stored. Human `show` output appends one `dropped_ref segment=<id> file=<path> side=<side> <start>-<end> reason=<r> valid=<lo-hi,...>` line per dropped ref after the unchanged first line (key-change text appears in JSON only).

Hosting failures reuse the existing codes: a malformed `--host-html` domain (or `--host-html` with `--format md` / `--no-export`) exits `2`, and a failed surge publish exits `1` with the local HTML kept. See `docs/spec.md` Section 3. Deployment failures (`deploy ...`) follow the same mapping (invalid input `2`, everything else `1`); GitHub API failures in `github`/`deploy` exit `7` with error kind `github`.

`--gate` (ADR-0034 in [`docs/decisions.md`](decisions.md)) is a severity threshold, not an additional exit code: when any emitted finding meets the configured gate threshold, the command writes its outputs, appends the job-summary annotation, sets `openfox_gate=failed` in `$GITHUB_OUTPUT`, and exits `1`. The gate is evaluated over emitted findings even on degraded runs — exit `1` wins when the threshold is met, while a degraded run below the threshold still exits `6` as above. Exit codes `0`–`9` are unchanged and exit `6` never means approval. No Checks-API conclusion is produced (check runs require a GitHub App; a deferred additive opt-in).

[^opencode-cli]: [OpenCode CLI documentation](https://opencode.ai/docs/cli/)

## `openfox session`

Stored-run operations over `<repo>/.openfox/openfox.sqlite` (no network).

| Command | What it does |
|---|---|
| `openfox session list [--repo <path>]` | List stored runs/scopes. |
| `openfox session show --scope <scope_key> [--repo <path>]` | Show one stored run. |
| `openfox session compare --from <scope_key> --to <scope_key> [--repo <path>]` | Compare findings between runs (compare buckets). |
| `openfox session export --scope <scope_key> [--output <file>] [--repo <path>]` | Export a stored run to HTML (default `.openfox/review.html`). |

## `openfox bot`

Read-only bot command handler. Reads normalized event JSON from stdin or `--event <path>`; handles `/openfox review|describe|ask <q>|fix|help`.

| Flag | Type | Default | Meaning |
|---|---|---|---|
| `--repo <owner/name>` | String | - | Repository (or event `repo`). |
| `--event <path>` | Path | stdin | Normalized event JSON input. |
| `--api-base <url>` | String | forge default | API base for forge client. |
| `--lens <id>` | String | `senior` | Lens (`senior/socratic/security/performance/scope-guard`). |
| `--tone <id>` | String | `balanced` | Tone (`balanced/direct/supportive`). |
| `--debias` | Flag | `false` | Debias mode (redacts title/body in prompt framing). |

Safety: stale head => exit 8 with zero posts; non-collaborator/fork write attempts return guidance only (no write). No auto-apply, no approve/merge.

## `openfox mcp`

Runs a read-only MCP server over stdio.

```text
openfox mcp
```

Tools: `openfox_graph_query`, `openfox_graph_impact`, `openfox_graph_context`, `openfox_review_local`, `openfox_explore_symbol`. No source mutation; no posting.
