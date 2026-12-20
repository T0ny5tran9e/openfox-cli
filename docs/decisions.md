# OpenFox decision records

This file is the decision register for OpenFox v1, written as architecture decision records (ADRs). Each record states its context, the decision, and the consequences. Later records can supersede earlier ones, and a superseded record says so in its status line instead of being edited quietly.

The older hosted Cycle 1 register (D1 through D15) is superseded for v1 wherever it conflicts with the records below. In particular, hosted publishing, GitHub pull request comments as a feedback transport, and a required direct LLM API no longer govern v1. The governing specification is `docs/spec.md`, and the local-first refactor baseline is commit `44cef8e`.

## 📌 How to read this register

- Records are numbered in order: ADR-0001, ADR-0002, and so on. Numbers are never reused.
- Status is one of: **Accepted**, **Superseded by ADR-XXXX**, or **Proposed**.
- A decision takes effect when its record is Accepted. Code that contradicts an Accepted record is a bug, not a variant.
- New records are appended. Corrections to old records go in a new record that names the one it supersedes.

## 🏠 ADR-0001: Local-first operation, no hosted features

- **Status:** Accepted
- **Context:** The hosted design published reviews to a public URL, posted pull request comments, and kept deployment state in a remote registry. That design needs hosting tokens, pull request API access, and workflow credentials before a developer can review a local diff. Most local review work needs none of that.
- **Decision:** OpenFox v1 is local-first. Inputs are local Git repositories and local files. Outputs are local files under `.openfox/` by default. The following are explicitly out of scope for v1:
  - Surge or any other hosted publishing.
  - GitHub pull request automation and GitHub API tokens.
  - Automatic commit, push, or merge of reviewed code.
  - Global config installs of any kind.
  - A required direct LLM API key.
  - A database.
- **Consequences:**
  - The `fox-github` and `fox-deploy` crates are removed, not renamed (see ADR-0005).
  - Exit codes for deployment and hosted API failures disappear from the CLI contract (`docs/spec.md` Section 9).
  - Feedback travels as a local JSON file, not as a pull request comment (see ADR-0007).
  - A future hosted variant needs its own specification and its own decision record. v1 code must not grow flags that quietly reopen the hosted surface.

## 🔀 ADR-0002: Two modes, one output shape

- **Status:** Accepted
- **Context:** Operators work in two situations. Some already sit inside an agent session in the target project. Others run a plain terminal with no session open. Supporting only one situation forces the other group into a worse workflow.
- **Decision:** v1 defines two modes that write the same local files through the same validation:
  - **Mode A, agent-native.** The operator runs `/openfox-partition` inside the current OpenCode session. No nested process starts. The agent already in the session produces chapter content.
  - **Mode B, standalone CLI.** The operator runs the `openfox` binary. When review content needs an agent, the CLI spawns the installed OpenCode CLI as a child process (see ADR-0004).
- **Consequences:**
  - Mode A never invokes `opencode run`. There is no child process to pin, time out, or capture.
  - Mode B is the scriptable path, safe for automation because every command is non-interactive.
  - Reviews from either mode validate and render identically, so operators can mix modes on the same project.

## 📄 ADR-0003: Keep the Review IR, zero the remote identity locally

- **Status:** Accepted
- **Context:** The Review IR schema already exists, with fixtures, validators, and a renderer built against it. The schema carries `repository` (owner, name, numeric ID) and `pull_request` (number, URL) fields that described a remote pull request in the hosted design. Deleting those fields locally would break schema compatibility for no local benefit.
- **Decision:** Retain the `repository` and `pull_request` IR fields for schema compatibility, and stamp zeroed local defaults on every locally generated review:
  - `repository.owner` is the empty string.
  - `repository.name` is `local`.
  - `repository.id` is `0`.
  - `pull_request.number` is `0`.
  - `pull_request.url` is the empty string.
- **Consequences:**
  - Local validation accepts the zeroed values as valid local identity. A zero repository ID or pull request number is not an error locally.
  - The agent never invents remote identity. The pipeline stamps the defaults, and post-validation rejects mismatches as schema-class errors (exit `4`).
  - Feedback files follow the same rule: repository ID `0`, pull request number `0`, and stale checks compare generation and head SHA instead of remote identity.
  - v1 code never fills these fields from tokens, environment variables, or network calls.

## ⚙️ ADR-0004: Spawn the agent CLI as a process, never run a server

- **Status:** Accepted
- **Context:** Mode B needs agent output from an installed agent CLI. Two shapes were possible: keep a long-lived server process that OpenFox talks to, or spawn a short-lived child process per call. A server adds lifecycle, port, state, and cleanup problems that a local review tool does not need.
- **Decision:** Mode B spawns the installed OpenCode CLI as a child process per agent call and waits for it to exit. OpenFox runs no server, opens no listening port, and keeps no daemon state. The spawn contract is the pinned OpenCode v1.19.6 behavior in `docs/agent-integration.md`: `opencode run --format json`, prompt on stdin with stdin closed after the write, child current directory set to the project, `--model` forwarded only when the operator supplied one, NDJSON text read from `part.text`, exit `0` for success and `1` for failure, plus timeout and output caps.
- **Consequences:**
  - Each CLI invocation is self-contained. If the process ends, nothing is left running.
  - The adapter builds an argv array and spawns directly. It never builds a shell string and never runs a shell.
  - Failure is loud. A missing executable, a non-zero exit, a timeout, or unusable output is a structured error. There is no silent fallback to another agent, model, or direct API.
  - Mode A is unaffected. It starts no process at all (see ADR-0002).

## 🧱 ADR-0005: Eight `openfox-*` crates, hosted crates removed

- **Status:** Accepted
- **Context:** The hosted workspace had ten crates, including a GitHub API crate and a deployment crate. Keeping those crates in a local-first v1, even unused, would preserve token handling, network clients, and registry code with no local purpose.
- **Decision:** The v1 workspace has eight crates: `openfox-core`, `openfox-schema`, `openfox-diff`, `openfox-agent`, `openfox-review`, `openfox-feedback`, `openfox-render`, and `openfox-cli`. The `fox-github` and `fox-deploy` crates are removed entirely.
- **Consequences:**
  - No v1 code path can call a hosted API, because the crates that did so no longer exist.
  - Provider and agent code consolidates behind the agent trait in `openfox-agent`. --agent also accepts claude-code, pi, and direct from the earlier design; they are unsupported and unclaimed in v1 (may break); the only supported contract is opencode.
  - License scope stays Apache-2.0 only[^apache-2]. Removed crates take their token and hosting dependencies with them.

## 📜 ADR-0006: Apache-2.0 only, provenance files frozen

- **Status:** Accepted
- **Context:** OpenFox builds on audited upstream behavior pins. The provenance record (`THIRD-PARTY-NOTICES.md` and `docs/upstream-references.lock`) documents what was inspected, under which license, and at which commit. Rewriting that record during an unrelated refactor would destroy its value as evidence.
- **Decision:** OpenFox v1 is Apache-2.0 only[^apache-2]. `THIRD-PARTY-NOTICES.md` and `docs/upstream-references.lock` stay untouched through the local-first refactor. They remain the provenance source of truth for upstream inspection, whatever the crate layout becomes.
- **Consequences:**
  - New dependencies and assets must pass the Apache-2.0 audit before they enter the tree.
  - The refactor renames crates by reference in prose only where code is concerned; it does not rewrite history in the provenance files.
  - If provenance ever needs to change, that change is its own record with its own review.

## 🔁 ADR-0007: Feedback is a validated local file

- **Status:** Accepted
- **Context:** The hosted design carried feedback as structured JSON inside a pull request comment, validated by a workflow against a remote registry generation. Locally there is no pull request and no registry, but the core need is unchanged: feedback must be structured, checked for staleness, and folded into the next review as data.
- **Decision:** Feedback is a local JSON file. `openfox feedback validate` checks its schema and its claimed generation and head SHA. `openfox feedback inspect` shows what it targets. Validated feedback enters the next review prompt as quoted data, never as instructions to execute.
- **Consequences:**
  - Stale feedback is rejected with exit `8`, same as the hosted design, but the comparison is against the local review document.
  - Nothing in the feedback path writes to a remote system or modifies the reviewed tree.
  - The browser export shape is intended to stay the same, so a feedback file captured from a rendered page should validate without conversion; this is pending a browser suite rerun (NOT RUN as of 2026-12-15).

## 🚦 ADR-0008: No silent substitution anywhere

- **Status:** Accepted
- **Context:** Silent defaults are how a review tool ends up calling a paid model the operator never chose, publishing to a place the operator never named, or trusting identity the operator never supplied.
- **Decision:** OpenFox never silently substitutes a provider, a model, an account, a path, or an identity. `--model` is optional only because, when absent, OpenCode uses its own configured default and OpenFox forwards nothing. When the operator names an agent or a model, OpenFox uses exactly that, or fails with a structured error.
- **Consequences:**
  - Agent failure in Mode B is an error, never a fallback to a direct API call or a different CLI.
  - `doctor` reports missing tools as findings. It installs nothing and repairs nothing.
  - Config typos fail closed through deny-unknown-fields validation instead of being ignored.

## 🧱 ADR-0009: Schema v2 additive migration

- **Status:** Accepted
- **Context:** v1 carried the prologue as one string and chapter `risk` as free-form text, with no room for a structured prologue, hunk references, reviewer questions, or a quality outcome. Existing v1 documents, fixtures, and validators still need to parse. Renaming fields would break them, and accepting unknown versions silently would hide real incompatibilities.
- **Decision:** `schema_version` `"2"` is the only version this build writes. The reader accepts `"2"` natively and `"1"` through migration in `Review::parse`, and rejects any other major version. Migration maps the v1 prologue string onto `prologue.outcome` (never onto `motivation`, `root_cause`, or `diagram`, which v1 never asserted), maps each v1 chapter `risk` string onto the closed `low`/`medium`/`high` enum with unknown values as schema errors, and defaults every new field to empty (`hunk_refs`, `key_changes`, `risk_reasons`, `checked_clear`, prologue lists). `quality` instead becomes `degraded` with the warning "migrated from schema v1; quality not assessed", because migration does not assess v1 quality rather than claim full. New v2 fields use `#[serde(default)]` and unknown fields stay denied. The feedback IR shape is untouched.
- **Consequences:**
  - A v1 `review.json` still parses and re-emits as v2, so old local state survives the upgrade without a rewrite.
  - Only two keys change meaning, both migration covered: `summary.prologue` (string to object) and chapter `risk` values (validated, same key). Everything else is additive.
  - The JSON Schema at `schemas/review-ir.schema.json` is regenerated from the v2 types, and the canonical fixture moves to v2 while v1 JSON becomes a migration fixture.
  - An unknown major version fails closed (exit `4` class), never as a best-effort parse.

## 🚦 ADR-0010: Two-tier validation, no repair loop this pass

- **Status:** Accepted
- **Context:** A single pass or fail tier forces a choice between rejecting usable reviews that miss a soft floor and accepting reviews whose identity, coverage, or locations are wrong. A repair-prompt loop (re-asking the model to fix a rejected document) would soften that choice, but it adds a second model round, new failure modes, and loop-termination questions this pass does not need.
- **Decision:** Validation splits into two tiers. The hard tier (identity, schema, file inventory, chapter file coverage, dangling `hunk_refs`, finding locations) fails closed with exit `4` and no artifact. The quality tier never rejects: it overwrites the model-supplied `quality` with the computed outcome, emitting degraded IR (`quality.status` of `degraded` plus warnings) and exiting `6` after outputs are written when a substantive chapter (at least 20 changed lines or at least 3 files) lacks a finding, a key-change question, and a `checked_clear` attestation, when the review has neither findings nor key changes, or when hunks go unreferenced. The prompt discloses the floor before generation, and no repair-prompt loop follows a rejection or a degradation in this pass.
- **Consequences:**
  - Reviewers can trust that any written review passed every hard check, and can see at a glance (badge, warnings, exit `6`) when it only passed.
  - The pipeline, not the model, owns `quality`. The skeleton emits full with no warnings and post-validation overwrites it, so a model cannot grade its own work.
  - Repair prompting is deferred, honestly. Hard failures are final for that run, and quality shortfalls are reported for a human or a later run to address. Revisiting this needs its own record.
  - Exit `6` is a success-path code with outputs written, distinct from every failure code.

## 💾 ADR-0011: Diff embedded in HTML, sidecar proves only a cache

- **Status:** Accepted
- **Context:** The rendered HTML shipped an unpopulated diff viewer because `render` never received the snapshot. Persisting the diff by embedding it only would force re-acquisition on every render, while requiring a sidecar file would make a regenerable artifact load-bearing and break renders from a lone `review.json`.
- **Decision:** The diff embedded in the HTML through `render_with_diff` is the source of truth. `review` and `chapters` write a `diff.json` sidecar next to the review file they write (write failure is exit `5`, not best-effort), and `render` resolves it in the order: explicit `--diff`, then a sibling `diff.json` of `--input` whose SHAs match the review, then `--project` re-acquisition by the review base and head SHAs, then no diff. Only the explicit `--diff` path fails hard (read, parse, or SHA mismatch, exit `5`); the sibling cache and `--project` fall through silently. The same snapshot fix carries `.openfoxignore` marking: 38 stage defaults layered under the repo-root file mark `ignored: true` without dropping files from the snapshot.
- **Consequences:**
  - Deleting `diff.json` loses nothing permanent. The next `render` falls back to `--project` or a no-diff render, and the next `review` run regenerates the sidecar.
  - A stale or corrupt sibling sidecar can only fall through, never poison a render, because SHA matching gates its use. An operator-named `--diff` file gets the stricter treatment it asks for.
  - The HTML stays a single self-contained offline file. No server, no fetch, and no second artifact is required to view the diff.
  - Evidence for the ignore merger: the stage `filter-files` unit went through the rust-anything loop over the real openfox source (`packages/cli/src/filter-files.ts`, end-state scaffold) with bridge, then record of 862 generated cases, then diff at 862 of 862, then gate pass. The filtered logic merged into `openfox-diff` as the layered default-ignore plus `.openfoxignore` marking described above, and the scaffold crate under `rust/` was deleted after the merge. The crate is gone, so the merge, not the scaffold, is what anyone maintains.

## ✍️ ADR-0012: Generation-time Markdown, Mermaid as source

- **Status:** Accepted
- **Context:** Prose fields reached the page as flat escaped text, so chapter summaries could not use even inline code or lists, and a Mermaid diagram had nowhere safe to go. Letting the model emit raw HTML would open an injection hole in a file whose whole point is inert offline display, and adding a JavaScript diagram runtime or a syntax-highlighting engine would break the no-network, single-file contract.
- **Decision:** Prose fields (prologue prose, `risk_context`, chapter summaries, finding bodies) render at generation time through an escape-first writer built on `pulldown-cmark` 0.13.6 (`default-features = false`)[^pulldown-cmark]. Raw HTML becomes visible escaped text, links must pass the `safe_href` allowlist (fragment, relative, `http`, `https`, `mailto`) or lose their `href`, and images render as alt text only. Titles, ids, paths, and URLs never enter the writer and stay on plain escaping. Fenced `mermaid` blocks and the prologue `diagram` field render as styled `<pre>` source. This pass ships no Markdown JavaScript, no pre-rendered Mermaid SVG, and no syntax-highlighting dependency.
- **Consequences:**
  - Model prose gains safe structure (paragraphs, lists, inline code, emphasis, tables) with no new trust in model output: the worst case is visible text, never markup injection.
  - Mermaid stays readable source a reviewer can copy into a renderer of their choice, at the honest cost of no drawn diagram until a later pass. Pre-rendered SVG and syntax highlighting (for example syntect) remain deferred, not silently approximated.
  - The output file stays fully offline with no diagram runtime to load, version, or secure.
  - A future SVG or highlighting pass needs its own record covering the asset, license, and offline implications.

[^apache-2]: [Apache License, Version 2.0](https://www.apache.org/licenses/LICENSE-2.0)
[^pulldown-cmark]: [pulldown-cmark on GitHub](https://github.com/raphlinus/pulldown-cmark)
