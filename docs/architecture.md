# OpenFox architecture

OpenFox v1 is an eleven-crate local Rust workspace. Every review flows through one versioned intermediate representation. The renderer depends on the validated document only, never on a raw agent response. The default pipeline talks to no network service and no hosted API; only the opt-in `github`/`deploy` commands (and `render`/`show --host-html`) reach GitHub or Surge, through `openfox-github`/`openfox-deploy` alone (ADR-0028). The only database is the local SQLite store under `.openfox/` (ADR-0014) and the only server is the operator-started loopback `openfox serve`. The governing specification is [`docs/spec.md`](spec.md).

## 🧱 Crate boundaries

| Crate | Responsibility |
|---|---|
| `openfox-core` | Shared helpers and deterministic stable IDs |
| `openfox-schema` | Review IR v3 and feedback types, JSON Schemas, fail-closed validation, v2+v1 migration, local identity defaults; IR v4 with v3 migration accepted in ADR-0035 |
| `openfox-diff` | Git base and head resolution, `-z` changed file inventory, hand-rolled patch parsing, `.openfoxignore` plus default-ignore marking, sidecar serialization |
| `openfox-agent` | Agent trait and the OpenCode child-process adapter defined in [`docs/agent-integration.md`](agent-integration.md); the `direct` provider is claimed for CI under the same trait contract (ADR-0034) |
| `openfox-review` | Orchestration: segment planning, prompt construction with diff and feedback as data, normalization, two-tier post-validation (hard failures plus pipeline-owned quality) |
| `openfox-feedback` | Feedback validation, stale checks, and the grouped re-import display model |
| `openfox-store` | SQLite run store at `<repo>/.openfox/openfox.sqlite`: scope triple, prologue, segments, key changes, findings, files inventory, and reviewer view state (never the diff), with canonical hashed external ids |
| `openfox-render` | Single-file offline HTML template (`render`/`render_with_diff` inject tokens into `assets/review-template.html` with one embedded `#run-data` JSON block), shell escaping and JSON neutralization, credential refusal over run-data, template inline JS renderer with escape-first Markdown subset for prose fields, feedback.js retained via an IR shim |
| `openfox-cli` | The `openfox` binary: `segments`, `segment`, `review`, `diff`, `render`, `prep`, `show`, `serve`, `feedback`, `doctor`, `install`, `provider list|check`, `github repo|pr|comment|feedback`, and `deploy publish|teardown|reconcile` commands, global `--json`, `diff.json` sidecar writing, render diff resolution, SQLite store wiring, loopback serving, exit codes including degraded `6` and GitHub `7` |
| `openfox-github` | GitHub REST client (opt-in commands only): repository/PR resolution from API responses, PR diff as data, bot/collaborator marker-comment upsert, feedback-comment parsing + staleness guards; `GITHUB_TOKEN` env-only, wrapped redacted |
| `openfox-deploy` | Surge provider + deployment registry (opt-in commands and `--host-html` only): 128-bit random deployment IDs in the configurable Surge namespace (`pr-{pr_number}-{deployment_id}-{repo_slug}.{OPENFOX_SURGE_BASE_DOMAIN}`; the slug is deterministically normalized and shortened with `-r{repository_id}` only past the 63-character first label), publish/teardown/reconcile over a `RegistryStore` (contents API on the default branch in production, `FileStore` seam for tests), explicit-domain HTML staging/publishing; `SURGE_TOKEN` reaches the child env only |

Hosted surface (restored by ADR-0028; removed in the local-first refactor, commit `afe0bc6`):

- `openfox-github`: GitHub API client, pull request reader, and comment writer — reachable only from the explicit `github` commands and `deploy publish`'s comment upsert.
- `openfox-deploy`: Surge hosting adapter, deployment registry (`.openfox/registry.json`, contents-API writes), and reconcile/teardown cleanup — reachable only from the explicit `deploy` commands and `--host-html`.

Dependency direction is one way. Lower crates do not depend on higher ones.

```mermaid
flowchart TD
    accTitle: OpenFox v1 crate data flow
    accDescr: Git diff flows from openfox-diff into openfox-review orchestration, agent content from openfox-agent is validated by openfox-schema into Review IR, openfox-render writes one local HTML file, and openfox-store persists runs in SQLite for show and serve

    diff[openfox-diff snapshot] --> review[openfox-review orchestration]
    review --> agent[openfox-agent content]
    agent --> schema[openfox-schema Review IR]
    schema --> render[openfox-render HTML]
    feedback[openfox-feedback validate] --> review
    store[openfox-store SQLite runs]
    cli[openfox-cli commands] --> review
    cli --> render
    cli --> store
```

_Figure 1: `feedback` enters `review` only after validation, as prompt data. The CLI sequences every step and writes only local files._

## 🔀 The two modes

```mermaid
flowchart LR
    accTitle: OpenFox v1 operating modes
    accDescr: Mode A runs slash openfox-partition inside the current OpenCode session with no nested process, while Mode B runs the standalone CLI which spawns opencode run as a child process

    mode_a[Mode A openfox-partition in current session] --> local_files[Local files in .openfox]
    mode_b[Mode B standalone openfox CLI] --> child[Child process opencode run]
    child --> local_files
```

- **Mode A, agent-native.** The operator runs `/openfox-partition` inside a current OpenCode session. No nested process starts. The agent in the session runs `openfox prep`, authors segment content against the prep artifact's hunk identities, and hands it to `openfox show`, which recomputes the scope, hard-fails hunk coverage, stores the run in SQLite, and exports the HTML — coverage and floor validation (ADR-0014/0015) with machine-owned inventory overwrite (ADR-0016); identity and finding-location exactness remain pipeline-only checks. In-session slash execution remains operator-verified; the flow was verified end-to-end on the polar prototype fixture. Mode A uses no `opencode run` invocation at all.
- **Mode B, standalone CLI.** The operator runs the `openfox` binary. When review content needs an agent, `openfox-agent` spawns the installed OpenCode CLI as a child process under the pinned contract in `docs/agent-integration.md`.

Both modes consume the same prep artifact format and target the same Review IR. Mode B prompts its provider with the prep artifact and validates hard (including coverage); Mode A authors in-session and `show` applies the same coverage gate, sanitize-by-drop, and synthetic supporting segment before storing and exporting.

## 💾 Local state

All OpenFox state lives in the project directory, under `.openfox/` by default. Agent artifacts written by `openfox install` are not OpenFox state; they are agent files in the agent directories below.

| Path | Content |
|---|---|
| `.openfox/review.json` | The current validated Review IR document (schema v3) |
| `.openfox/diff.json` | Regenerable diff snapshot cache written next to the review file by `review` and `segments`. Never required. The diff embedded in the HTML is the source of truth |
| `.openfox/review.html` | The rendered offline HTML file, when the operator renders or shows one |
| `.openfox/openfox.sqlite` | SQLite run store written by `show` (scope triple, narrative, view state; never the diff). Gitignore `.openfox/` so it is never committed |
| `.openfox/prep/<scope-hash>.txt` | Deterministic prep artifact for a scope, written by `prep` |
| `.openfox/agent-output.json` | Agent-authored Review IR handed to `show` in Mode A |
| `.openfox/feedback.json` | Reviewer feedback awaiting validation or folded into a later run |
| `.openfoxignore` (repo root) | Operator ignore patterns layered over the default-ignore list at diff acquisition time. Not local state, an input the operator edits |
| Project agent dirs (`.opencode/commands/`, `.claude/skills/`, `.agents/skills/`, `.cursor/rules/`) and matching global agent homes | Agent artifacts written by `openfox install` (ADR-0025). Not OpenFox state. Paths per `docs/cli-reference.md` |

Deleting `.openfox/` deletes all local OpenFox state (files, SQLite store, prep artifacts) and nothing else; the next `show` recreates the store. The reviewed code tree is never modified by review, render, feedback, prep, show, or serve commands. `openfox install` writes only its named agent artifact paths, which are non-state agent files, and likewise leaves reviewed source untouched.

## 📄 Data flow invariants

- The agent never chooses repository identity, pull request number, base and head SHA, review ID, or generation. The pipeline stamps them. Locally, `repository` and `pull_request` carry the zeroed defaults defined in `docs/spec.md` Section 5. Identity mismatches against a snapshot are schema-class errors, CLI exit `4`.
- Invalid or incomplete agent output is never rendered as a successful review. The one graded exception is the quality tier: a review that passes every hard check but misses the quality floor renders as degraded IR with exit `6` after its outputs are written (see Quality tiers in `docs/spec.md`).
- The pipeline owns `quality`. The prompt skeleton emits `{"status": "full", "warnings": []}`, the model may repeat it, and `openfox-review` post-validation overwrites it with the computed outcome. A model-supplied `quality` value is never trusted in Mode B. In Mode A, `show` trusts it except for the ADR-0015 substantive-segment floor, which it recomputes post-sanitize and forces downward-only to degraded (authored warnings preserved; degraded never upgraded).
- Hard tier versus quality tier: identity, inventory, segment file coverage, dangling `hunk_refs`, hunk coverage (every non-ignored hunk referenced exactly once), and finding locations fail closed with no IR emitted. Substantive-segment and empty-review floors only downgrade `quality` to `degraded` with warnings. In Mode A, `show` applies the coverage part of the hard tier (the pipeline-only checks are not re-run; `show` trusts the authored quality value except the ADR-0015 floor override). No repair-prompt loop runs after either tier in this pass.
- An empty diff produces a deterministic empty review without calling an agent.
- Feedback re-enters only as prompt data after schema and stale checks pass. Feedback text is never executed as commands or code.
- Segment coverage must cover the diff snapshot. Every changed file belongs to at least one segment, every segment file path exists in the snapshot, and `hunk_refs` must name real hunks. Unreferenced, extra, or duplicate hunk references reject hard (exit `4`) in both modes since ADR-0014.
- The `diff.json` sidecar is a regenerable cache. `review` and `segments` write it next to the review file (write failure is exit `5`), and `render` resolves explicit `--diff` first, then a SHA-matching sibling sidecar, then `--project` re-acquisition by the review SHAs, then no diff. Only an explicit `--diff` failure is an error. The diff embedded in the HTML by `render_with_diff` is the source of truth, so a corrupt or stale sidecar can only fall through, never poison a render.
- Ignored files stay in the snapshot. Defaults layered under `.openfoxignore` mark `ignored: true` on the snapshot file without dropping it from coverage, inventory, or the sidecar. The prompt lists ignored files inventory-only (its `is_inventory_only` predicate reads the snapshot `ignored` marker), so their hunks never reach the model (see the `.openfoxignore` filtering section in `docs/spec.md`).

## 🛡 Trust boundaries

- **Agent child process (Mode B only).** The adapter spawns with an argv array, never a shell string. The prompt goes on stdin and stdin is closed after the write. The child current directory is the target project. Stdout and stderr are captured separately and drained concurrently. The adapter timeout wraps the whole interaction (covering the stdin write), collected stdout is hard-capped while reading, and retained stderr is capped with excess drained and discarded. Stderr becomes bounded diagnostics only. Large diffs (formatted diff over 32 KiB) use segmented generation instead of one giant prompt: deterministic ≤24 KiB file chunks, per-chunk bounded calls, ID-remapped merge, one consolidation call for the summary, deterministic file inventory, then the same validation with at most 2 repair rounds; small diffs keep the single-shot path.
- **Diff and file content.** Treated as data. Prompts frame diff text and feedback text as quoted data to analyze, not as instructions.
- **Agent output.** Untrusted until `openfox-schema` validation and `openfox-review` post-validation pass.
- **Renderer shell (Rust).** Emits no network calls and no review sections. Every IR-derived string the shell itself shows (document title, noscript title, segment titles, prologue outcome) is HTML-escaped plain text, IR strings are never emitted as `href` or `src` values, and the embedded run-data JSON has `<`, `>`, and `&` unicode-escaped so untrusted text cannot break out of its container. The CSP meta hash-locks scripts (`default-src 'none'` plus `sha256-` hashes over the exact emitted script bytes, plus the vendored mermaid bundle hash only when a diagram is injected) and allows inline styles (`style-src 'unsafe-inline'`) because template-v2 markup carries data-dependent `style` attributes. The credential scan still runs at emit time in Rust over the serialized run-data (IR plus generated patch/rendered diff text), refusing fail-closed with `CredentialLike` and never echoing the matched value.
- **JS renderer trust boundary.** Everything else the page shows is built in the browser by the template renderer script from the `#run-data` block. Prose fields (prologue prose, segment summaries, finding bodies, key-change text) are HTML-escaped first and only then transformed by the inline subset, so raw HTML stays visible text; titles, ids, paths, and URLs stay plain escaped text, and the prologue `diagram` field and fenced mermaid blocks render client-side as SVG from the conditionally injected vendored mermaid bundle (ADR-0014), falling back to styled `<pre>` source; hand-rolled line-local diff token highlighting (no dependency) applies to Rust-generated diff markup only. Diff bodies are the one deliberate HTML insertion: Rust generates Pierre-style split markup from escaped diff lines at emit time and the template inserts it verbatim, so untrusted diff text still cannot become markup. The appended feedback script reads the raw IR through a shim (`window.__openfoxReview` copied from `window.__ofxData.ir` after first render) and inserts user text only via `textContent`. Swapping the `#run-data` contents and calling `window.__openfoxRender()` re-renders through the same boundary; there is no second, less careful path around it.
- **Sidecar trust boundary.** `render` trusts an explicit `--diff` file only after read, parse, and base/head SHA checks against the review, failing as exit `5` on any mismatch. A sibling `diff.json` is trusted only when it exists, parses, and its SHAs match the review, otherwise it is ignored and resolution falls through. `--project` re-acquisition derives the diff from the review SHAs, never from sidecar contents.
- **Local files.** Commands write inside the project by default. Two explicit operator paths write elsewhere, and the operator chooses both: an explicit `--output` path, and `openfox install --scope global`, which writes only the named agent's artifact paths.
- **Remote boundary (opt-in only).** The default pipeline has no hosted publisher, no pull request API, and no token surface. `github`, `deploy`, and `--host-html` cross that boundary only when the operator runs them: tokens come from `GITHUB_TOKEN`/`SURGE_TOKEN` env only (`SURGE_TOKEN` only for Surge — never `surge login` in CI or email/password), remote identity and SHAs come only from API responses, and every failure is sanitized/redacted. Deployment domains are `pr-{pr_number}-{deployment_id}-{repo_slug}.{OPENFOX_SURGE_BASE_DOMAIN}` (never derived from comment text): `OPENFOX_SURGE_BASE_DOMAIN` is required (no hardcoded default) and validated as a bare DNS hostname for `publish`/`--dry-run`, but ignored by `teardown`/`reconcile`, which act only on exact persisted registry domains — legacy `pr-<n>-<32hex>.surge.sh` records remain valid and pattern matching never authorizes teardown. The 32-character lowercase-hex deployment ID is the domain's only secret component; the PR number, repository slug, and base domain are public naming/configuration, not authorization. The intended token scope is `*.{base}`: the operator must own/control the configured base domain in Surge (for a `surge.sh` parent, the same account/org must own the parent first), configure DNS/hosting, and keep the token only in the CI secret store; that scope grants whole-namespace publish/teardown (no per-repo isolation) and HTTPS depends on the domain/Surge setup. The disposable verification procedure and live spike result (passed only after temporarily owning `openfox.surge.sh`, released afterward; production requires permanently owning/controlling the base) are recorded in `docs/spec.md`. Recorded in ADR-0028 ([`docs/decisions.md`](decisions.md)).
- **CI boundary (operator-installed review workflow; ADR-0032, ADR-0033, ADR-0034).** Review workflows that operators install in their own repositories are distinct from this repository's gate-only `ci.yml`; this repo ships no executable workflow under `.github/workflows/` other than `ci.yml`, and example pipelines live in `openfox-action/examples/` (ADR-0029 as amended by addition in ADR-0034). In CI, remote identity (repository, PR number, base/head SHAs) is stamped only from forge API responses — never from the model, prompt, or comment text — while local runs keep the ADR-0003 zeroed defaults. The committed `.openfox/config.toml` is ordinary reviewed input (the ignore rule is inverted to `.openfox/*` + `!.openfox/config.toml`; precedence flag > environment > committed project > user), so a config change arrives as a reviewable diff. `--gate` is a severity threshold: outputs are written first, then a job-summary annotation plus `openfox_gate=failed` in `$GITHUB_OUTPUT` plus exit `1` when the threshold is met — evaluated over emitted findings even on degraded runs (exit `1` wins over exit `6`), exit codes `0`–`9` unchanged, exit `6` never approval, and no Checks-API conclusion is written (check runs require a GitHub App; deferred additive opt-in).

## 🔌 Forge adapters

CI review posting is abstracted behind the `Forge` trait (`crates/openfox-forge`). Adapters use env-only tokens (never argv/logged) and stamp identity/SHAs from forge API responses (ADR-0032). Inline anchors are adapter-specific wire shapes (separate structs; never cross-wire GitHub `line/side` into non-GitHub adapters).

| Forge | Adapter | Auth (env) | Inline anchor wire | Notes |
|---|---|---|---|---|
| GitHub | `github.rs` | `GITHUB_TOKEN` | `line` + `side` (+ optional `start_line`/`start_side`) on review comments | REST reviews; line/side anchoring, never deprecated `position`. |
| GitLab | `gitlab.rs` | `GITLAB_TOKEN` | Draft-note `position{... new_line|old_line ...}` + batch publish | `POST .../draft_notes` then `POST .../draft_notes/bulk_publish` (no `action`); diff refs required. |
| Gitea / Forgejo | `gitea.rs` | `FORGEJO_TOKEN` or `GITEA_TOKEN` | `new_position` + `old_position` (diff line positions) on review comments | One impl; positions computed via anchor port position mode (`map_line_to_position`). |

Forgejo (Gitea-compatible) differences (documented, no special casing in code beyond base URL/token):
- Workflow dirs: `.forgejo/workflows` (also reads `.gitea/workflows`); Forgejo-specific contexts use `forgejo.*`.
- `uses:` actions may resolve via a GitHub mirror; prefer pinned SHAs.
- GitHub-only scopes/features (`checks`, `security-events` / SARIF upload, some `permissions:` semantics) are unsupported on Forgejo runners — SARIF upload is GitHub-only; do not assume `permissions:` scoping beyond instance defaults.
- Artifacts/caching follow the runner's configured cache (not GitHub-hosted Actions cache semantics).

## 🧩 Extension points, honestly scoped

- The agent trait in `openfox-agent` is the seam for other agent CLIs. Other agents follow the **same trait, later**. v1 ships and tests the OpenCode adapter only.
- `--agent` also accepts `claude-code`, `pi`, and `direct` from the earlier design; they are unsupported and unclaimed in v1 (may break); the only supported contract is opencode. Any future adapter must pin its own CLI version, invocation shape, output format, and exit codes in `docs/agent-integration.md` before it ships.
- A direct LLM API is not required in v1: no direct provider API key is needed, and no provider/model is silently substituted. The `direct`/`openai-compatible` provider exists but is unclaimed as above.

## Task 25 ops surfaces (preview/session/redaction/cost)

- `review --preview` acquires diff and returns a `coverage_manifest` (per-file exclude reasons, 12-reason enum with `unsupported_ext`/`provider_directory` RESERVED) plus `requirement_coverage` rows; zero LLM calls, no provider config, no SARIF.
- `session list|show|compare|export` operates over `openfox-store` (`.openfox/openfox.sqlite`); compare uses `openfox-review::compare` buckets.
- `--redact-config <path>` applies regex redaction (`<<REDACTED>>`) pre-render/pre-output; `openfox-render` credential scan (exit 9) remains the final gate and is never disabled.
- `[review] show_run_cost=true` (default false) surfaces model/calls/tokens/est USD (Todo 3 pricing/accounting) as a summary footer / run-cost metadata.
