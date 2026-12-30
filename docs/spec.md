# OpenFox v1 specification

OpenFox v1 is a local-first Rust tool for segment-based code review. It turns a local Git diff into a validated review document, then renders that document as one self-contained offline HTML file. Files and processes stay local by default (model inference goes to your configured provider unless local model), and the only database is the local SQLite store under `.openfox/` (ADR-0014). The hosted surface is opt-in only and never runs by default: `openfox github ...` (repository/PR reads, artifact comments, feedback fetch) and `openfox deploy publish|teardown|reconcile` (Surge publishing with the contents-API deployment registry), plus `render`/`show --host-html` (ADR-0028).

This specification replaces the hosted Cycle 1 specification in full. Where older documents disagree with this file, this file wins for v1 behavior.

## 📌 Scope and status

- **Status: v1-beta (not done)**, local-first. This file is the governing specification; see Definition of done below for the open items that block v1.
- **Language:** Rust.
- **License:** Apache-2.0 only[^apache-2]. Every crate and every copied or adapted asset must stay under Apache-2.0. The only vendored third-party asset is the Mermaid bundle, recorded in `THIRD-PARTY-NOTICES.md` under its own MIT license.
- **Runtime:** local files and local processes only. Inputs are a local Git repository and local JSON files. Outputs are local JSON and HTML files under a project-local `.openfox/` directory by default.
- Files/processes are local; model inference goes to your OpenCode-configured provider, which receives the prompt including diff text, unless you configure a local model.
- **Baseline:** the local-first refactor starts from commit `44cef8e`. See `docs/completion-report.md` for the refactor record.

## 🎯 Goals

- Split a diff into logical segments a reviewer can read in order.
- Produce a review with a prologue, risk context, segment summaries, and findings tied to file and line.
- Keep the review data machine-readable, so other local tools can inspect, validate, and render it.
- Render the review as one HTML file that works offline, with no network calls (the optional loopback `openfox serve` is operator-started and offline).
- Accept structured reviewer feedback as a local JSON file and fold it into the next review run as data, never as instructions to execute.
- Work well for agents. Machine output is JSON, errors are structured, and no command waits for interactive input.

## 🚫 Out of scope for v1

The following are explicitly out. A v1 build must not add them back through flags, config, or hidden defaults.

- Automatic commit, push, or merge of reviewed code. (The one exception is the deployment-registry machine commit on the default branch, `openfox: registry update`, written only by `deploy publish`/`teardown`/`reconcile` through the contents API — never to a reviewed PR branch; see Section 3, `openfox deploy`.)
- Hosted/GitHub features running by default. Every hosted feature is reachable only through an explicit operator command (`github`, `deploy`, or `--host-html`), never through the review pipeline, ambient config, or hidden defaults. Those commands read `GITHUB_TOKEN` / `SURGE_TOKEN` from the environment only; the default local pipeline needs no GitHub token and no hosting token and makes no network calls.
- Global config installs. v1 reads project-local config and, at most, a user config the operator already has. It never installs itself into global tool configuration. Carve-out (ADR-0025): explicit operator-invoked `openfox install --scope global` may write only the named agent's artifact paths. The project config `.openfox/config.toml` is committable: the ignore rule is inverted to `.openfox/*` with `!.openfox/config.toml`, so exactly that file is tracked and all other local state stays ignored, with precedence flag > environment > committed project config > user config (ADR-0033).
- A required direct LLM API. v1 does not require the operator to hold a direct provider API key. The agent runs through an agent CLI the operator already uses. --agent also accepts claude-code, pi, and direct from the earlier design; they are unsupported and unclaimed in v1 (may break); the only supported contract is opencode.
- A hosted database or a server process beyond the operator-started loopback `openfox serve`. Run state lives in a local SQLite store under `.openfox/` (ADR-0014), superseding the earlier files-only rule; every other command runs, writes files, and exits.

## 🧭 Modes of operation

OpenFox v1 has two modes. Both modes target the same review document and the same local files. They differ in who runs the agent and in validation: Mode B validates through the review pipeline (identity, inventory, coverage, findings, computed quality); Mode A validates through `openfox show` (coverage, sanitize, unescape, synthetic Other — not identity/inventory/finding checks, and quality is taken from the agent IR as authored except `show`'s downward-only floor override: authored `full` becomes `degraded` with appended warnings, authored `degraded` is never upgraded).

### Mode A: agent-native inside an OpenCode session

- The operator is already inside an OpenCode session in the target project.
- The operator runs `/openfox-partition` in that session.
- Copy integrations/opencode/commands/openfox-partition.md and openfox-resolve.md into your project's .opencode/commands/, then run /openfox-partition <segment-id-or-scope> (arguments arrive via $ARGUMENTS).
- No nested process starts. OpenFox does not spawn `opencode run`, does not start a server, and does not open a second session.
- The agent already present in the session runs `openfox prep` for the scope, reads the dual-number prep artifact, authors the segment review content against hunk identities, and hands it to `openfox show`, which recomputes the scope, hard-fails hunk coverage, stores the run in SQLite, and exports the HTML (ADR-0014). The flow was verified end-to-end on the polar prototype fixture (2026-12-17) via CLI-driven agent output; slash-command in-session execution remains operator-verified.
- Outputs land in the project-local `.openfox/` directory, exactly as in Mode B.

Mode A is for operators who already work in an agent session. It avoids a second agent startup, a second model choice, and a second set of credentials.

### Mode B: standalone CLI

- The operator runs the `openfox` binary directly.
- When a review needs an agent, the CLI starts the installed OpenCode CLI as a child process. Section 6 pins that contract.
- The same local files are written under `.openfox/`.
- Mode B needs no interactive terminal. Every command is non-interactive and safe to run from a script.

## 🗂 Commands

The full flag reference lives in `docs/cli-reference.md`. The commands themselves are defined here.

### `openfox segments`

Plans the segments for a diff without writing review prose.

- `openfox segments --opencode ./project` plans segments with the OpenCode agent.
- `openfox segments --agent opencode --project ./p` is the explicit long form of the same request.
- `--base` and `--head` select the diff range. Defaults follow local Git conventions documented in the CLI reference.
- Output is a segment plan: stable segment IDs, titles, summaries, and the file paths in each segment.

### `openfox segment`

Generates one segment by ID.

- `openfox segment --id x` generates the segment with ID `x` from the current plan.
- The command refuses an unknown ID. It never guesses a nearest match.
- Output is the segment content for that ID, written to the local review state.

### `openfox review`

Runs the full review pipeline for a diff range.

- Computes the diff snapshot for `--base` and `--head`.
- Plans segments, or reuses the current local plan.
- Calls the agent for review content where the plan needs it.
- Validates the result into the Review IR defined in Section 5.
- Prints the validated Review IR JSON to stdout by default and writes no file. With `--output <path>`, writes the IR JSON to that file instead.
- When the review is written to a file, also writes the diff snapshot to `diff.json` next to that file (see Diff persistence and render resolution below). stdout-only `review` output writes no sidecar. `segments` and `segment` write to `.openfox/review.json` by default and follow the same sidecar rule. A sidecar write failure is a Git or diff failure (exit `5`).
- `--feedback <path>` folds a previously validated feedback file into the prompt as data. The feedback file is never executed.

### `openfox diff`

Prints the diff snapshot the pipeline would use.

- `openfox diff --project ./p --base main --head HEAD --json` emits the changed file inventory and patch data as JSON. Each file object carries an `ignored` boolean (see `.openfoxignore` below).
- Without `--json`, output is human-readable text for a terminal, with ` (ignored)` appended to an ignored file line.
- `diff` never calls an agent. It answers the question "what changed?" only.

### `openfox render`

Renders a validated review document to HTML.

- `openfox render --input .openfox/review.json --output .openfox/review.html` writes one self-contained HTML file.
- The file is a JSON-driven template (see Markdown and diagrams in prose fields below): Rust injects the transformed run-data JSON into the canonical template asset (`crates/openfox-render/assets/review-template.html`), and its inline JavaScript renderer builds the review into `#app` from the single embedded `#run-data` block. No review section is server-rendered.
- All CSS, JavaScript, and assets are inlined. The file makes no network calls.
- Rendering refuses credential-shaped input. See Section 8.
- Diff embedding resolution order is `--diff <path>` first, then a sibling `diff.json` next to `--input` whose base and head SHAs match the review, then `--project <path>` re-acquisition by the review base and head SHAs, then no diff. An explicit `--diff` file that cannot be read, parsed, or matched to the review SHAs is an error (exit `5`). A corrupt, stale, or mismatched sibling sidecar falls through silently, and a failed `--project` re-acquisition falls through to a no-diff render. See Diff persistence and render resolution below.

### `openfox prep`, `openfox show`, and `openfox serve`

The prep/show/serve pipeline surface (ADR-0014): deterministically snapshot a diff scope into a dual-number text artifact, validate agent-authored segments against an independently recomputed scope, store the run, and serve or export it. See `docs/cli-reference.md` for flags and semantics. Coverage is hard in both modes: every non-ignored hunk must be referenced exactly once (`show` exit 4 on missing/extra/duplicate; Mode B validation rejects the same way). The store is SQLite at `<repo>/.openfox/openfox.sqlite` holding the scope triple, prologue, segments, key changes, findings, and view state — never the diff; `serve` recomputes diffs and file contents per request by scope kind, and `show` exports the same recomputed, per-segment-filtered data as one HTML file. Prep File headers carry per-file `+A/-D` counts (ADR-0016), and `show` overwrites authored `files[]` inventory from the recomputed snapshot — inventory is machine-owned, authored counts are advisory.

### `openfox feedback inspect` and `openfox feedback validate`

- `inspect` prints a feedback file in readable form and reports which findings and lines it targets.
- `validate` checks a feedback file against the feedback schema and against the review generation and head SHA it claims to answer. Stale feedback is rejected.
- Both commands read local files only.

### `openfox doctor`

- Reports local readiness: Git, the `opencode`/`pi`/`claude` binaries with probed presence and version (including `opencode --format json` support; no pinned-version comparison), and project-local configuration validity.
- Missing optional tools are reported as findings, not hidden. `doctor` never installs anything and never edits global config.

### `openfox provider`

- `provider list` prints the configured providers. `provider check <provider>` probes one provider: present exits `0`, absent or unavailable exits `3`, unknown name or malformed config exits `2`.

### `openfox install`

Copies the shipped agent artifacts for one named agent into the project or the global agent home. Flags, artifact kinds, and paths per agent and scope live in `docs/cli-reference.md`.

- Only this explicit command writes agent artifacts. Review and `doctor` paths install nothing.
- Preflight refuses before writing anything when a target exists without `--force` (exit `1`), including in `--dry-run` mode. `--dry-run` validates, exits `0`, and writes nothing once preflight passes.
- Unknown agent, unknown skill, or global scope with `HOME` unset exits `2`.
- Installing an artifact for claude-code, pi, or cursor claims no review adapter for them; only opencode is a claimed review contract in v1 (ADR-0025).

### `openfox github ...`

Opt-in GitHub API surface backed by `openfox-github` (ADR-0028). The token comes from `GITHUB_TOKEN` only, is wrapped so it cannot leak via `Debug`, errors, or output, and failures are exit `7`. `--github-base-url` overrides the API base (loopback stubs in tests).

- `openfox github repo --repo owner/name` resolves the repository's immutable numeric id.
- `openfox github pr --repo owner/name --pr <n> [--diff | --diff-output <path>]` fetches PR identity (number, URL, state, base/head SHAs and refs, author association) without checking out PR code; `--diff` acquires the PR diff as data via the API.
- `openfox github comment --repo owner/name --pr <n> --artifact-url <url> --review <ir.json> [--generation <n>]` posts or updates (in place, by hidden marker, bot/collaborator comments only) the artifact comment carrying the hosted URL, generation, review id, and head SHA.
- `openfox github feedback --repo owner/name --pr <n> --review <ir.json> [--output <path>]` lists PR conversation comments and returns the latest feedback comment whose marker payload validates and matches the review id + head SHA. A malformed marker payload is rejectable before any dispatch (exit `7`); only-stale feedback is exit `8`; no feedback comment is exit `1`. Without `--output`, `--json` mode emits the feedback document itself as the single JSON object; the fetched file then feeds `openfox feedback validate` / `review --feedback` like any local feedback file.

### `openfox deploy publish|teardown|reconcile`

Opt-in Surge publishing backed by `openfox-deploy` (ADR-0028), with the deployment registry at `.openfox/registry.json` on the default branch. Production registry writes go only through the GitHub contents API (blob-SHA precondition, machine commit `openfox: registry update`); `--registry-file` swaps in the local `FileStore` for tests/local use and must never be committed to a PR branch.

- `publish --input <html> --review <ir.json> --repo owner/name --pr <n> [--repository-id <n>] [--expected-head-sha <sha>] [--generation <n>] [--dry-run]` cross-checks stamped remote identity in the IR against the flags (mismatch is stale, exit `8`; local-default stamps — owner `local`, number `0` — carry no remote identity and never mismatch), resolves the numeric repository id (flag, else IR, else the GitHub API), and mints the deployment domain as `pr-{pr_number}-{deployment_id}-{repo_slug}.{OPENFOX_SURGE_BASE_DOMAIN}` — for example `pr-42-0123456789abcdef0123456789abcdef-openfox-cli.openfox.surge.sh` or `pr-42-0123456789abcdef0123456789abcdef-openfox-cli.previews.example.com`. The `{deployment_id}` is the existing 32-character random lowercase hex value (128-bit), never derived from caller data or comment text, and is the domain's only secret component; the PR number, repository slug, and base domain are public naming/configuration components, not secrets or authorization. The repository slug is deterministically normalized from the repository name; if it would exceed the 63-character first label, it is shortened with a `-r{repository_id}` suffix. `OPENFOX_SURGE_BASE_DOMAIN` is required for `publish` (including `--dry-run`; there is no hardcoded default in this logic) and is validated as a bare DNS hostname — no scheme, path, port, or wildcard. `publish` then publishes via Surge, records the deployment, and upserts the artifact PR comment. `--dry-run` prints the plan/JSON and spawns nothing, writes nothing, and needs no token, but still requires a valid `OPENFOX_SURGE_BASE_DOMAIN` to compute the planned domain. Deploy failures are exit `1` (invalid input `2`); GitHub failures are exit `7`.
- `teardown --repo owner/name --pr <n> --deployment-id <id> --domain <domain>` resolves identity only through exact registry identity: repository id, PR, and exact recorded domain must all match, or teardown is refused before anything spawns. It ignores `OPENFOX_SURGE_BASE_DOMAIN` and uses the exact persisted registry domain; pattern matching never authorizes teardown. Legacy `pr-<n>-<32hex>.surge.sh` records remain valid and are torn down through their recorded exact domain. Already-cleaned is a no-op success. `--dry-run` prints the plan only.
- `reconcile --repo owner/name (--closed-pr <n[,n...]> | --all-closed)` tears down every non-cleaned deployment belonging to closed PRs (idempotent; open-PR deployments untouched) and reports `torn_down` / `already_cleaned` / `failed` domains. Like `teardown`, it ignores `OPENFOX_SURGE_BASE_DOMAIN`, acts only on exact persisted registry domains, and keeps legacy `pr-<n>-<32hex>.surge.sh` records valid. `--dry-run` lists the plan.
- Surge namespace and token: publishing uses `SURGE_TOKEN` only — never `surge login` in CI and never email/password — with the intended scope `*.{OPENFOX_SURGE_BASE_DOMAIN}`. The operator must own/control the configured base domain in Surge (for `surge.sh` parent namespaces, the same Surge account/org must own the parent domain before Surge accepts the wildcard scope), configure DNS/hosting appropriately for the chosen domain, and store the token only in the CI secret store. No specific namespace is claimed to work universally, and there is no full-account token fallback. A wildcard-scoped token can publish and tear down across the whole configured namespace, not per-repository isolation, so the namespace is a single trust boundary. HTTPS issuance depends on the selected domain and Surge setup.
- Disposable namespace verification: before relying on a new namespace, mint a wildcard token for `*.{base}`, publish a nested host under it, confirm HTTPS with a verified hostname check (`curl` and/or `openssl` with hostname verification), confirm out-of-scope rejection (the token is refused outside `*.{base}`), tear the deployment down, then roll back the spike (revoke the disposable token and release any temporary parent ownership). Live spike result: on the test account this passed only after temporarily owning `openfox.surge.sh`, and the parent was released afterward — so production requires permanently owning/controlling the configured base domain; temporary ownership for a spike is not sufficient for production publishing.
- `render`/`show --host-html <domain>` publishes the generated HTML to surge.sh at an explicit bare domain through the same crate (`openfox-deploy::publish_html_file`): HTML staged as `index.html` in a temp directory, `surge` subprocess with `SURGE_TOKEN` inherited (never argv), `npx surge@latest` fallback. This is the sole network use of `render`/`show` and runs only when the flag is passed.

### Global `--json`

- Every command accepts a global `--json` flag.
- With `--json`, stdout carries exactly one JSON object. Diagnostics go to stderr.
- Without `--json`, output is plain text for humans. The underlying result is the same.

## 🧱 Crates

The workspace has eleven crates. Names use the `openfox-` prefix.

| Crate | Responsibility |
|---|---|
| `openfox-core` | Small shared helpers and deterministic stable IDs |
| `openfox-schema` | Review IR and feedback types, JSON Schemas, and fail-closed validation |
| `openfox-diff` | Git base and head resolution, changed file inventory, patch parsing |
| `openfox-agent` | Agent trait and the OpenCode child-process adapter |
| `openfox-review` | Orchestration: segment planning, prompt building, normalization, post-validation |
| `openfox-feedback` | Feedback types, validation, and re-import display model |
| `openfox-store` | SQLite run store under `.openfox/` (scope triple, narrative, view state; never the diff) |
| `openfox-render` | Single-file offline HTML rendering |
| `openfox-cli` | The `openfox` binary: commands, `--json` mode, and exit codes |
| `openfox-github` | GitHub REST client behind the opt-in `github` commands: repository/PR resolution, PR diff as data, marker-comment upsert, feedback-comment parsing (ADR-0028) |
| `openfox-deploy` | Surge provider + deployment registry behind the opt-in `deploy` commands and `--host-html`: 128-bit random deployment IDs in the configured Surge namespace (`OPENFOX_SURGE_BASE_DOMAIN`), publish/teardown/reconcile, contents-API registry, explicit-domain HTML publishing (ADR-0028) |

The two hosted-design crates were removed in the local-first refactor (ADR-0001/ADR-0005) and restored under the `openfox-` names by ADR-0028, after the deletion commit `afe0bc6`. Nothing outside `openfox-github`/`openfox-deploy` (and their `openfox-cli` wiring) may talk to the GitHub or Surge APIs. See `docs/decisions.md`.

## 📄 Review IR and local identity defaults

The review document is the versioned Review IR. The writer emits schema version `4` only (ADR-0035): optional finding `category`/`suggestion`/`fingerprint`/`source` fields plus `blast_radius`, `effort`, and `requirement_coverage` (`RequirementCoverage`). The reader accepts version `4` natively, versions `3`, `2`, and `1` through the migrations below, so existing fixtures keep working. Any other major version is rejected — unknown majors fail closed.

A review document carries:

- `schema_version` (`"4"` when written by this build)
- `review_id`
- `repository` with `owner`, `name`, and numeric `id`
- `pull_request` with `number` and `url`
- `base_sha` and `head_sha`
- `generated_at`
- `summary` with `title`, a structured `prologue` object, `risk_context`, and `requirement_coverage` (list of `{criterion, status, evidence}` with status `satisfied`, `missing`, or `unclear`; empty when absent)
- `segments`, each with `id`, `title`, `summary`, `file_paths`, `hunk_refs`, `key_changes`, `risk`, `risk_reasons`, `finding_ids`, and `clearance_note`
- `files`, each with `path`, `status`, `additions`, and `deletions`
- `findings`, each with stable `id`, `severity`, `title`, `body`, `file_path`, line range, `side`, `confidence`, and `evidence`, plus v4 `category` (closed set: `bug`, `security`, `performance`, `maintainability`, `test`, `style`, `documentation`, `requirement_gap`, `scope_drift`, `incompatibility`, `other`; default `other`), `suggestion` (optional remediation text), `fingerprint` (optional 12-hex canonical dedup key: `sha256(file|line|normalised_body)[:12]`, body whitespace-collapsed, lowercased, truncated to 80 characters — the same recipe for every source), and `source` (`llm`, `lint`, `sast`, or `graph`; default `llm`)
- `quality` with `status` (`full` or `degraded`) and `warnings`. Absent `quality` defaults to a full report with no warnings.
- `blast_radius` (optional, pipeline-stamped) with `level` (`small`, `medium`, or `large`) and `reasons`
- `effort` (optional, pipeline-stamped) with `mode` (`auto`, `fast`, `balanced`, or `deep`), `estimated_calls`, and `estimated_tokens`

### Structured prologue and segments

The prologue is an object, not a string. Every field is optional in the schema, and new array and object fields default to empty when absent:

| Field | Meaning |
|---|---|
| `summary.prologue.motivation` | Why the change was made, or null when not grounded (see grounding below) |
| `summary.prologue.root_cause` | Root cause, or null when not grounded |
| `summary.prologue.outcome` | What the change does. The pipeline requires this to be non-empty |
| `summary.prologue.diagram` | Optional bare Mermaid source without code fences, rendered client-side as SVG by the vendored mermaid bundle when a diagram is present, falling back to styled pre source (see Markdown and diagrams below; the JS renderer strips a surrounding fence defensively if a producer emits one anyway) |
| `summary.prologue.key_changes` | List of `{summary, description}` headline changes |
| `summary.prologue.focus_areas` | List of `{type, severity, title, description, locations}` reviewer focus items |
| `summary.prologue.complexity` | Optional `{level, reasoning}` model-authored assessment |

Closed enums for the prologue:

- `focus_areas[].type`: `security`, `breaking-change`, `complexity-risk`, `data-integrity`, `unfamiliar-approach`, `architecture`, `performance`, or `missing-test-coverage`.
- `focus_areas[].severity`: `critical`, `high`, `medium`, or `info`.
- `complexity.level`: `low`, `medium`, `high`, or `very-high`.

Grounding rule: `motivation` and `root_cause` stay null unless grounded in commit messages or the diff itself. An inference must read as inference and never as an asserted fact. The prompt states this rule, and `complexity` is judged from churn (total additions plus deletions and file count).

Segments tell a story arc (foundation first, then core changes, then integration, typically 2 to 6 segments). Tests stay with the implementation they cover. Docs, lockfiles, generated noise, and ignore-filtered files collapse into a single Other or support segment. Segment summaries lead with impact in 2 to 4 sentences and link causally to what the change enables or prevents.

| Segment field | Meaning |
|---|---|
| `hunk_refs` | List of `{file_path, old_start}` references to diff hunks. Machine-validated against the snapshot (dangling references are hard failures, see Quality tiers below); `old_start` copies the prep hunk start verbatim (`0` for an added file; renamed-with-hunks files keep their actual start) |
| `key_changes` | List of `{content, line_refs}` reviewer questions, each with `{file_path, side, start_line, end_line}` line references where `side` is `additions` or `deletions` |
| `risk` | Optional closed level `low`, `medium`, or `high`, phrased as the consequence if the segment is missed |
| `risk_reasons` | Free-form strings giving the reasons behind `risk`. Model-authored, not machine-validated |
| `clearance_note` | Optional note attesting what was checked and found clear. Note only: it does not satisfy the quality floor (ADR-0015) |

Every changed file must appear in at least one segment `file_paths` (hard tier). Every non-ignored hunk MUST be referenced exactly once by some segment `hunk_refs` (hard tier, ADR-0014).

### Version migration

`Review::parse` dispatches on `schema_version`:

- `"3"` parses natively and validates.
- `"2"` migrates by renaming the v2 spellings (`chapters`→`segments`, `checked_clear`→`clearance_note`, focus-area types `new-pattern`/`testing-gap`/`high-complexity`→`unfamiliar-approach`/`missing-test-coverage`/`complexity-risk`) and re-parsing as v3.
- `"1"` migrates: the v1 prologue string becomes `prologue.outcome`, motivation, root cause, and diagram stay absent because a v1 document never asserted them, each segment `risk` string maps onto the closed `low`/`medium`/`high` enum (an unknown v1 risk value is a schema error, exit `4`, never a guess), and every new field defaults to empty. Migration quality is `degraded` (not full) with the warning "migrated from schema v1; quality not assessed", because v1 quality was never assessed. The migrated document re-emits as v3.
- Any other version is rejected as an unsupported version (exit `4` class).

No v1 field is renamed except `summary.prologue` (string to object, migration covered) and segment `risk` values (validated, same key). The feedback IR shape is untouched by this change.

### Quality tiers and exit 6

Validation has two tiers:

- **Hard tier** (identity, schema, file inventory, segment file coverage, `hunk_refs` integrity and hunk coverage, finding locations): fails closed with exit `4` and no artifact. In Mode A, `show` applies the coverage part of this tier (plus sanitize/unescape/synthetic supporting segment); identity, inventory, and finding-location checks remain Mode B pipeline checks. A dangling `hunk_ref` (file absent from the snapshot, or `old_start` matching no hunk (added files use `0`; renamed-with-hunks files use their actual prep start)) rejects the whole review.
- **Quality tier** (the findings floor): never rejects. It emits the review with `quality.status` set to `degraded` plus warning strings, and the command exits `6` after its outputs are written. In `--json` mode, file-output `review` and `segments` (and `segment`) and degraded `render` carry the standard outcome keys plus the full `quality` report, with `"error": "degraded_quality"`; stdout `review` instead emits the IR itself as the single JSON object (no outcome keys) and still exits `6`.

Quality floor warnings are emitted when:

- a substantive segment (at least 20 changed lines across distinct non-ignored files, or at least 3 distinct non-ignored files) has no linked finding and no key-change question with a surviving line ref and non-blank content (a `clearance_note` note alone does not satisfy the floor, ADR-0015),
- the review has no findings and no segment key changes anywhere, provided at least one segment is not floor-exempt (see below); a review whose segments are all floor-exempt docs/config-only support segments is `full`.

Ignored files are excluded from substantive churn and file counts and from hunk coverage by design, because the prep artifact withholds their hunks (they are listed inventory-only), so a segment over ignored files alone cannot become substantive and ignored hunks never fail coverage; `show` synthesizes their Other-changes refs instead.

A docs/config-only support segment is additionally floor-exempt (ADR-0023): when every resolved non-ignored file in the segment is prose/metadata (case-insensitive `.md`/`.markdown`/`.rst`/`.adoc`, `LICENSE*`/`CHANGELOG*` basenames, `.gitignore`/`.gitattributes`/`.editorconfig`), the segment needs neither a linked finding nor a key-change question. Semantic config (`.toml`/`.yaml`/`.yml`/`.json`/`.xml`/`.ini`/`.cfg`/`.conf`/`.properties`/`.txt`, `*.env*`, `Dockerfile*`, lockfiles, CI files, code, extensionless or unknown paths) is never exempt, and a mixed segment is not exempt.

In Mode B the pipeline overwrites any model-supplied `quality` with the computed tier. The prompt skeleton emits `{"status": "full", "warnings": []}` and the pipeline replaces it, so the model value is never trusted. (`show` in Mode A trusts the authored value except for the floor: it recomputes the substantive-segment floor after sanitize and forces `degraded` when a substantive authored segment has neither a linked finding nor a surviving non-blank key change, the synthetic supporting segment and floor-exempt docs/config-only segments exempt; see ADR-0015 and ADR-0023.) There is no repair-prompt loop in this pass: a hard-tier failure is final for that run, and a quality-tier shortfall is reported, not retried (see ADR-0010 in `docs/decisions.md`).

### Diff persistence and render resolution

The diff embedded in the HTML by `render_with_diff` is the source of truth. The `.openfox/diff.json` sidecar is a regenerable cache, never required.

- `segments` and `segment` write the review to `.openfox/review.json` by default and write `diff.json` next to it (`.openfox/diff.json`). `review` writes no file by default (IR to stdout, no sidecar); with `--output <path>` it writes the IR to that file and `diff.json` next to that file. The snapshot serializes with both SHAs and per-file hunks. A sidecar write failure is exit `5`.
- `render` resolves the diff to embed in this order: explicit `--diff <path>`, then sibling `diff.json` of `--input` when its SHAs match the review, then `--project <path>` re-acquisition by the review base and head SHAs, then no diff (the earlier no-diff render behavior). Only the explicit `--diff` path fails hard on read, parse, or SHA mismatch (exit `5`); the sibling and `--project` fallbacks fall through silently.
- Deleting `diff.json` never breaks a review. The next `render` without `--diff` or `--project` simply renders without a diff viewer, and the next file-writing `review`, `segments`, or `segment` run regenerates the sidecar.

### `.openfoxignore` filtering

Diff acquisition marks each changed file `ignored` using 38 built-in default-ignore patterns layered under the repo-root `.openfoxignore` (gitignore syntax, later patterns win, so a `!pattern` negation re-includes a default). A missing `.openfoxignore` means defaults only. Matching is case-insensitive, `./` and `../` patterns (and invalid globs) are skipped, and an unreadable `.openfoxignore` fails diff acquisition with exit `5`. Ignored files stay in the snapshot with `ignored: true` instead of being dropped, so inventory validation and segment coverage still include them.

Wiring note: the marker lands in the snapshot, the `diff --json` output, and the `diff.json` sidecar. The prompt builder lists ignored files inventory-only (without hunks) via `is_inventory_only` reading the snapshot `ignored` marker, so ignored-file hunks never reach the model.

### Markdown and diagrams in prose fields

The emitted file is a shell plus a JavaScript renderer, not server-rendered sections (see ADR-0013 in `docs/decisions.md`):

- Rust injects tokens into the fixed template asset only: a hash-locked CSP meta, the escaped document title, a plain-text `<noscript>` stub, and the run-data JSON in a never-executed `<script type="application/json" id="run-data">` block (the validated Review IR transformed to the template shape, plus the raw IR under `ir`; the diff snapshot, when supplied, becomes `files[]` patch text and rendered diff HTML, otherwise `files[]` falls back to the IR inventory). Shell-visible IR strings (document title, noscript title, segment titles, prologue outcome) are HTML-escaped plain text, the JSON has `<`, `>`, and `&` unicode-escaped so nothing breaks out of it, scripts stay hash-locked under the CSP, and `style-src` allows inline styles because the template builds data-dependent `style` attributes. Rendering still refuses credential-shaped input fail-closed at emit time, scanning the serialized run-data before any bytes are written (see Safety rules below).
- The embedded `#run-data` block is the source of truth for everything the page shows. The inline renderer re-parses it on every render, builds the prologue, segments, findings, and diff viewer into `#app`, sets `html[data-review-ready]`, and exposes `window.__openfoxRender()` as the re-render hook. Swapping the block contents and calling `__openfoxRender()` re-renders the same shell with new data, so data and content are interchangeable through one fixed template. A shim also copies the raw IR (`__ofxData.ir`) to `window.__openfoxReview` for the appended feedback script.
- The layout is a routed shape: tabbed routes for overview, one route per segment, files, raw diff, and run data, themed by the template's dark `oklch` tokens. Template-v2 has no theme toggle; segment and file viewed marks are ephemeral toggles, while key-change checks and per-line comments persist in `localStorage` under `ofx:checks:` and `ofx:notes:` keys scoped by run id.
- The diff body is generated at emit time as Pierre-style split markup (`data-diff-type="split"` grid columns for old/new gutters and content, rows aligned across paired deletions and additions) and inserted by the template; the same generated patch text feeds the raw-diff route. There is no unified/split toggle in template-v2.

Only prose fields (prologue prose, `risk_context`, segment summaries, finding bodies) go through the renderer's Markdown subset. Titles, ids, paths, and URLs never enter it and stay plain text. The subset is escape-first string building: model text is HTML-escaped first and only then transformed, so raw HTML stays visible text and never markup, and constructs outside the subset degrade to plain text. The supported subset is:

- Blocks: paragraphs (split on blank lines). Headings, lists, tables, blockquotes, and fenced code from model prose degrade to plain paragraph text in template-v2.
- Inline: code spans, strong, and emphasis; links only for `http`/`https` destinations (other schemes stay plain text and gain `rel="noopener noreferrer"` when linked). Images and raw HTML render as visible text.

The prologue `diagram` field is bare Mermaid source without fences; fenced `mermaid` blocks in segment summaries behave the same. When any diagram is present the exported HTML inlines the vendored mermaid bundle (hash-locked in the CSP, ADR-0014) and the JS renderer draws SVG into the diagram slots, falling back to styled `<pre>` source on render failure or when no bundle is injected. Our generator always emits `diagramSource: null`; the template's pre-rendered-SVG path exists for externally supplied data only. No syntax-highlighting dependency ships (see ADR-0012, ADR-0013, and ADR-0014 in `docs/decisions.md`).

Without JavaScript, only the `<noscript>` stub is readable: the review title, the segment titles as an ordered list, and the prologue outcome when it is non-empty. Findings, prose formatting, and the diff viewer all require JavaScript. That is an accepted tradeoff of the template design, recorded in ADR-0013.

### Local identity defaults

The `repository` and `pull_request` fields stay in the schema for compatibility. Locally, they hold local defaults and carry no remote meaning. v1 stamps them as follows on every locally generated review:

- `repository.owner` is `local`.
- `repository.name` is the repository directory name, with `local` as fallback.
- `repository.id` is `0`.
- `pull_request.number` is `0`.
- `pull_request.url` is `local://<repository.name>`.

Rules that follow from the defaults:

- The agent never invents repository or pull request identity. The pipeline stamps the defaults above.
- Local validation treats the local default values as valid local identity. It does not reject a review for a zero repository ID or a zero pull request number.
- Feedback files follow the same rule. A local feedback document carries repository ID `0` and pull request number `0`, and validation compares generation and head SHA instead of remote identity.
- The review pipeline never reads remote identity from tokens, environment variables, or network calls to fill these fields. Real values enter only when the operator generates a review with explicit `--repository-*`/`--pr-*` flags, or when the opt-in `github`/`deploy` commands resolve identity through the API for their own commands (ADR-0028); `deploy publish` cross-checks stamped identity and treats local defaults as unstamped.
- In CI review runs, remote identity (repository, pull request number, base/head SHAs) is stamped only from forge API responses (ADR-0032); local runs keep the zeroed defaults above unchanged.

### Validation rules

- `schema_version` `"4"` parses natively, `"3"`, `"2"`, and `"1"` migrate as described above, and any other major version is rejected.
- Unknown fields are denied. A typo fails closed instead of being silently dropped.
- Agent-produced text is sanitized before strict IR validation: unknown keys stripped at every level, segment files rescued to file_paths; file/feedback/config inputs remain deny-unknown strict.
- `base_sha` and `head_sha` are required.
- File paths must be project-relative and normalized, including segment `file_paths`, `hunk_refs[].file_path`, and key-change `line_refs[].file_path` values, which must also form valid line ranges.
- Finding lines must fall inside the hunks of the diff side they cite.
- Findings may not reference unknown files or binary files.
- IDs are unique and stable across runs over the same input.
- Segment coverage must match the diff snapshot: every changed file belongs to at least one segment (hard tier), and every segment file path exists in the snapshot.
- Dangling `hunk_refs` are hard failures (see Quality tiers below).
- Invalid or incomplete agent output is never rendered as a successful review. Quality-tier shortfalls are the only exception: they render as degraded IR with exit `6` (see Quality tiers below).

## 🤖 Agent contract: pinned OpenCode behavior

Mode B talks to OpenCode through the installed `opencode` CLI. v1 pins version 1.19.6 behavior as observed OpenCode v1.19.6 source behavior (`packages/opencode/src/cli/cmd/run.ts`) plus adapter tests, as follows. Upstream docs publish no NDJSON event schema, stdin, or exit-code guarantee, so v1 makes no upstream stability promise for this contract.

- **Invocation shape.** The adapter runs `opencode run --format json`[^opencode-cli] with the prompt delivered on stdin (pinned OpenCode v1.19.6 source, `packages/opencode/src/cli/cmd/run.ts`). It writes the prompt bytes, then closes stdin. The prompt never appears in argv.
- **Working directory.** The child process runs with its current directory set to the target project. The CLI passes the project through the `--dir` option[^opencode-cli] where the installed version accepts it, and always sets the child current directory to the project as the source of truth.
- **Model.** `--model` is optional. When the operator passes `--model <provider/model>`, the adapter forwards it. When the operator passes nothing, the adapter passes nothing and OpenCode uses its own configured default. OpenFox never invents a model.
- **Output format.** With `--format json`, OpenCode emits NDJSON: one JSON object per line (pinned OpenCode v1.19.6 source, `packages/opencode/src/cli/cmd/run.ts`). The adapter reads lines and concatenates the `part.text` field of completed text parts, in order, to form the agent response text. Other part types are ignored for review content and kept only as bounded diagnostics.
- **Exit codes.** OpenCode exits `0` on success and `1` on failure for `run` invocations (pinned OpenCode v1.19.6 source, `packages/opencode/src/cli/cmd/run.ts`). A non-zero exit is a provider error. The adapter reports it and stops. It never treats partial output from a failed run as a review.
- **Timeouts and output caps.** Every agent call runs under a timeout and a maximum output size. A run that exceeds either limit is killed and reported as an error. Output beyond the cap is never fed to the validator.
- **No shell strings.** The adapter builds an argv array and spawns the process directly. It never builds a shell command string, never runs a shell, and never interpolates prompt text, paths, or model names into a shell.
- **No silent fallback.** If OpenCode is missing, fails, times out, or returns unusable output, the command fails with a structured error. OpenFox never silently substitutes another agent, another model, or a direct API call.
- **Separate capture.** Stdout and stderr are captured separately. Stderr becomes bounded diagnostics only. It is never parsed as review content.
- **Auth stays with OpenCode.** OpenFox passes no credentials to the child beyond the environment OpenCode itself needs. OpenCode reads its own configuration and auth state. OpenFox stores no agent credentials.

Mode A does not use this contract at all. In Mode A there is no child process, so there is nothing to pin beyond the output files and validation rules above.

## 🦊 Segment and review flow

```mermaid
flowchart TD
    accTitle: OpenFox v1 local review flow
    accDescr: A local Git diff is inventoried, split into segments, reviewed by an agent in Mode A or Mode B, validated into Review IR with local identity defaults, rendered to one offline HTML file, and amended by local feedback files

    diff[Local Git diff] --> inventory[File inventory and patches]
    inventory --> plan[Segment plan]
    plan --> agent[Agent review content]
    agent --> ir[Validated Review IR]
    ir --> html[Offline HTML file]
    feedback[Local feedback file] --> validate[Feedback validation]
    validate --> agent
```

The flow reads as follows:

- `openfox-diff` inventories the change between base and head.
- `openfox-review` plans segments over that inventory, or reuses the current local plan.
- Review content comes from the agent. In Mode A the agent is the one already in the OpenCode session. In Mode B the agent is the `opencode run` child process defined in Section 6.
- `openfox-schema` validates the assembled document. Post-validation in `openfox-review` checks identity stamps, segment coverage, and finding locations against the snapshot.
- `openfox-render` renders the validated document.
- A feedback file re-enters only after `openfox feedback validate` passes, and only as prompt data for the next run.

## 🔁 Feedback lifecycle

- Feedback is a local JSON file with schema version, review ID, target file and lines, finding ID where relevant, and body text.
- The feedback schema is closed. Unknown kinds and unknown fields fail validation.
- Validation checks the generation and head SHA the feedback claims to answer. Feedback written against an older generation or a different head SHA is stale and rejected.
- Validated feedback is folded into the next review prompt as quoted data. Prompt construction marks it as data to consider, never as commands to run.
- Nothing in the feedback path writes to a remote system, commits code, or changes the reviewed tree.

## 🛡 Safety rules

- No command prompts interactively. Every command is scriptable.
- No command writes outside the project unless the operator passes an explicit output path or explicitly invokes `openfox install --scope global` (ADR-0025).
- No command installs global configuration, edits shell profiles, or modifies tool configuration outside the project. The sole carve-out is explicit operator-invoked `openfox install --scope global`, which may write only the named agent's artifact paths, by analogy with an explicit `--output` path (ADR-0025).
- The renderer escapes all untrusted text and refuses input that looks like credentials before writing HTML.
- Agent output is untrusted. It crosses into the review only after schema validation and post-validation.
- Secrets the operator holds for other tools are never copied into prompts, reviews, feedback files, or diagnostics.
- `doctor` reports state. It fixes nothing and downloads nothing.

## 📤 Exit codes

Exit codes are part of the agent contract. Human output and `--json` output share the same codes.

| Code | Meaning |
|---|---|
| `0` | Success |
| `1` | General failure, including agent failure |
| `2` | Argument or configuration error |
| `3` | Provider failure |
| `4` | Schema validation failure |
| `5` | Git or diff failure |
| `6` | Degraded quality: outputs are written, and the review carries `quality.status` of `degraded` with warnings |
| `7` | GitHub API or permission failure (including missing `GITHUB_TOKEN`) |
| `8` | Stale feedback: wrong generation or head SHA |
| `9` | Security refusal, such as credential-shaped render input |

NDJSON parse/empty/provider failure -> 3 (provider class); assembled-text IR schema failure -> 4. Exit `6` is reported after outputs are written: in human mode a warning goes to stderr. For file-output `review`/`segments` and degraded `render`, `--json` carries the standard outcome keys plus the full `quality` report with `"error": "degraded_quality"`; stdout `review` with `--json` instead emits the IR itself as the single JSON object, with no outcome keys, and still exits `6`. Exit `6` paths include degraded `review`, `segments`, `show`, and `render` runs. Degraded `show` `--json` carries the standard keys plus `quality`, `scope_key`, `segments`, `dropped_refs`, `dropped_key_changes`, `dropped_ref_details`, `synthetic_other`, `export`, and `store`; successful (exit `0`) `show` `--json` also carries `dropped_ref_details`. When a prior run exists for the same scope, both exit-`0` and degraded `show` `--json` also carry `prior_finding_ids` (`[{id, title, file_path}]` sorted by id, absent on first show). Before storing, `show` compares the new review against the prior stored review for the same scope (whole document excluding `generated_at` and `quality.warnings`, findings sorted by id): reusing the same `review_id` with different content is a hard failure (exit `4`, prior run and export untouched; remedy: regenerate `review_id` from scope+stamp and re-show); identical-content re-show remains idempotent. Each entry names one dropped line ref as `{segment_id, key_change, file_path, side, start_line, end_line, reason, valid_ranges}` (`reason`: `invalid_range`, `out_of_hunk`, or `duplicate`; `valid_ranges`: sorted `lo-hi` spans for that file and side in the segment, empty when none), its length equals `dropped_refs`, and it is outcome-only — never stored. Human `show` output appends one `dropped_ref segment=<id> file=<path> side=<side> <start>-<end> reason=<r> valid=<lo-hi,...>` line per dropped ref after the unchanged first line. Store and serve failures (database open, bind) are general failures (exit `1`).

Deployment failures (`deploy publish`/`teardown`/`reconcile`, `--host-html`) are exit `1` (invalid deployment input exits `2`); GitHub API failures in the opt-in `github`/`deploy` commands are exit `7`. The default local pipeline raises neither.

`--gate` (ADR-0034) is a severity threshold, not a new exit code: when any emitted finding meets the configured gate threshold, the run writes its outputs, appends the job-summary annotation, sets `openfox_gate=failed` in `$GITHUB_OUTPUT`, and exits `1`. The gate is evaluated over emitted findings even on degraded runs — exit `1` wins when the threshold is met, while a degraded run below the threshold still exits `6`. Exit codes `0`–`9` are unchanged, exit `6` never means approval, and no Checks-API conclusion is produced (check runs require a GitHub App; deferred as an additive opt-in).

## ✅ Definition of done for v1

v1 is done when all of the following hold:

- `openfox segments --opencode ./project` and `openfox segments --agent opencode --project ./p` both plan segments for a local project.
- `openfox segment --id x` generates one named segment and refuses unknown IDs.
- `openfox review` validates into Review IR with the local identity defaults in Section 5, prints the IR JSON to stdout by default, and writes it to `--output <path>` (plus a sibling `diff.json`) when that flag is given.
- `openfox diff --project ./p --base <ref> --head <ref> --json` emits the inventory as one JSON object and never calls an agent.
- `openfox render --input .openfox/review.json --output .openfox/review.html` writes one offline HTML file.
- `openfox feedback inspect` and `openfox feedback validate` handle local feedback files, including stale rejection.
- `openfox doctor` reports local readiness without installing or editing anything.
- `openfox install <agent> --scope project|global` copies the correct artifact per agent and scope; `--dry-run` exits 0 and writes nothing; unknown agent/skill exits 2; existing target without `--force` exits 1.
- Global `--json` emits exactly one JSON object on stdout for every command.
- Mode A `/openfox-partition` produces the same local files inside a current OpenCode session, with no nested process, via `openfox prep` → author → `openfox show` (verified end-to-end on the polar prototype fixture; in-session slash execution itself remains operator-verified).
- `openfox prep` writes the dual-number artifact and `openfox show` validates coverage, stores the run in SQLite, and exports one HTML file; `openfox serve` serves a stored run over loopback with per-request recomputation.
- The workspace contains only the eleven `openfox-*` crates in Section 4, with GitHub/Surge access confined to `openfox-github`/`openfox-deploy` behind the opt-in `github`/`deploy` commands (ADR-0028); the default pipeline needs no token and makes no network calls.
- The test suite in `docs/testing.md` passes (final-tree rerun recorded in completion-report).
- A recorded live-model full-segments pass (met 2026-12-15: attempt 5 PASS in 89s, opencode/deepseek-v4.1-flash-free on the dummy project; single-model evidence, re-verify on other models).
- A browser suite rerun (met 2026-12-18: 36/36 across chromium, firefox, and webkit on the template-v2 suite).
- Structured prologue and story-arc segments render in the guided HTML: prologue sections with grounding rules, complexity pill, focus areas, and client-rendered mermaid diagrams (pre-source fallback); segment risk pills with reasons, Reviewer checklist key-change questions linked to hunk anchors, grouped files with per-file counts, and hidden empty chrome (findings summary, diff-viewer navigation, severity filters when not applicable).
- Schema v3 is written natively; v2 documents migrate by field/enum renames and v1 documents migrate (`prologue.outcome` from the v1 string, validated segment `risk`, defaults elsewhere); unknown major versions are rejected.
- Quality tiers hold: hard-tier failures exit `4` with no artifact (including dangling `hunk_refs`), quality-tier shortfalls emit degraded IR and exit `6` after outputs, and the pipeline output `quality` overwrites the model-supplied value. No repair-prompt loop ships in this pass.
- Diff persistence holds: `segments` and `segment` write `.openfox/review.json` plus the `diff.json` sidecar by default, file-output `review` writes the IR plus a sibling `diff.json` (stdout `review` writes no sidecar), `render` resolves `--diff` over sibling sidecar over `--project` re-acquisition over no diff, and the embedded diff in the HTML is the source of truth.
- `.openfoxignore` marking holds: defaults layered under the repo-root file mark files `ignored` in the snapshot, `diff --json`, and sidecar without dropping them.
- The single-file template holds: Rust injects tokens into the fixed template-v2 asset (CSP meta, escaped title, noscript stub, and one `#run-data` JSON block) with the transformed IR plus raw IR under `ir` as the source of truth, and the template renderer builds the page from that block, re-rendering through `window.__openfoxRender()` when the block changes. Prose Markdown renders in the browser through the template's escape-first subset (paragraphs, inline code, strong/em, https links), raw HTML stays visible text, and Mermaid diagrams render client-side from the conditionally injected vendored bundle (pre-source fallback); the diff is generated Pierre-style split HTML with a raw-diff route. The theme is dark-only, and without JavaScript only the noscript stub (title, segment titles, prologue outcome) is readable. Diff highlighting is a hand-rolled line-local tokenizer (no highlighting dependency); pre-rendered SVG is supported by the template when supplied in data but is not produced by our generator (ADR-0014/0015). Context beyond 4 kept lines per side collapses behind expand separators (middle runs keep 4 per side, so only *middle* runs over 8 hide lines; hidden rows stay in the DOM and are revealed one-way by template JS); raw-diff `patch_text` stays uncollapsed and unwrapped (horizontal scroll). Split diffs emit two `<code>` columns (`data-deletions`, then `data-additions`) inside one `<pre data-diff-type="split" data-overflow="wrap">`, so the panes render side by side and always wrap (no toggle); expand reveals 20 logical lines per click across both code columns with decrementing labels (one-way); the segment sidebar renders summary → diagram → Reviewer checklist → files (sidebar order per ADR-0016, diverging from the template-v2 extraction). Collapse claims separator-count parity on observed hunks plus Pierre `context`-default alignment only; collapse operates within hunks where Pierre collapses inter-hunk gaps (ADR-0017).
- Guided-review test coverage in `docs/testing.md` passes at the final gate (schema migration and enums, quality tiers, dangling hunk refs, render goldens and Markdown XSS corpus, sidecar and render resolution): cargo workspace 208 passed and browser suite 36/36 (2026-12-18).

[^opencode-cli]: [OpenCode CLI documentation](https://opencode.ai/docs/cli/)
[^apache-2]: [Apache License, Version 2.0](https://www.apache.org/licenses/LICENSE-2.0)
