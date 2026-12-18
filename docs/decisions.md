# OpenFox decision records

This file is the decision register for OpenFox v1, written as architecture decision records (ADRs). Each record states its context, the decision, and the consequences. Later records can supersede earlier ones, and a superseded record says so in its status line instead of being edited quietly.

The older hosted Cycle 1 register (D1 through D15) is superseded for v1 wherever it conflicts with the records below. In particular, hosted publishing, GitHub pull request comments as a feedback transport, and a required direct LLM API no longer govern v1. The governing specification is `docs/spec.md`, and the local-first refactor baseline is commit `44cef8e`.

## 📌 How to read this register

- Records are numbered in order: ADR-0001, ADR-0002, and so on. Numbers are never reused.
- Status is one of: **Accepted**, **Superseded by ADR-XXXX**, or **Proposed**.
- A decision takes effect when its record is Accepted. Code that contradicts an Accepted record is a bug, not a variant.
- New records are appended. Corrections to old records go in a new record that names the one it supersedes.

## 🏠 ADR-0001: Local-first operation, no hosted features

- **Status:** Accepted (no-database clause superseded by ADR-0014: local SQLite store under `.openfox/` only, no hosted service)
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
  - **Mode A, agent-native.** The operator runs `/stage-chapter` inside the current OpenCode session. No nested process starts. The agent already in the session produces chapter content.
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

- **Status:** Accepted (no-server clause superseded by ADR-0014 for the operator-started loopback `openfox serve` only; agent spawning is unchanged)
- **Context:** Mode B needs agent output from an installed agent CLI. Two shapes were possible: keep a long-lived server process that OpenFox talks to, or spawn a short-lived child process per call. A server adds lifecycle, port, state, and cleanup problems that a local review tool does not need.
- **Decision:** Mode B spawns the installed OpenCode CLI as a child process per agent call and waits for it to exit. OpenFox runs no server, opens no listening port, and keeps no daemon state. The spawn contract is the pinned OpenCode v1.19.6 behavior in `docs/agent-integration.md`: `opencode run --format json`, prompt on stdin with stdin closed after the write, child current directory set to the project, `--model` forwarded only when the operator supplied one, NDJSON text read from `part.text`, exit `0` for success and `1` for failure, plus timeout and output caps.
- **Consequences:**
  - Each CLI invocation is self-contained. If the process ends, nothing is left running.
  - The adapter builds an argv array and spawns directly. It never builds a shell string and never runs a shell.
  - Failure is loud. A missing executable, a non-zero exit, a timeout, or unusable output is a structured error. There is no silent fallback to another agent, model, or direct API.
  - Mode A is unaffected. It starts no process at all (see ADR-0002).

## 🧱 ADR-0005: Eight `openfox-*` crates, hosted crates removed

- **Status:** Accepted (crate count superseded by ADR-0014: nine crates with `openfox-store`; hosted-crate removal stands)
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

- **Status:** Accepted (unreferenced-hunk handling superseded by ADR-0014: hard reject, not degraded; `checked_clear` floor credit superseded by ADR-0015; tiers and no-repair-loop otherwise stand)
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
  - Evidence for the ignore merger: the stage `filter-files` unit went through the rust-anything loop over the real stage-cli source (`packages/cli/src/filter-files.ts`, end-state scaffold) with bridge, then record of 862 generated cases, then diff at 862 of 862, then gate pass. The filtered logic merged into `openfox-diff` as the layered default-ignore plus `.openfoxignore` marking described above, and the scaffold crate under `rust/` was deleted after the merge. The crate is gone, so the merge, not the scaffold, is what anyone maintains.

## ✍️ ADR-0012: Generation-time Markdown, Mermaid as source

- **Status:** Superseded by ADR-0013 for the rendering mechanism only. The mermaid-as-source rule and the safe-link policy below carry over unchanged into ADR-0013; the generation-time Rust writer they were first implemented with does not.
- **Context:** Prose fields reached the page as flat escaped text, so chapter summaries could not use even inline code or lists, and a Mermaid diagram had nowhere safe to go. Letting the model emit raw HTML would open an injection hole in a file whose whole point is inert offline display, and adding a JavaScript diagram runtime or a syntax-highlighting engine would break the no-network, single-file contract.
- **Decision:** Prose fields (prologue prose, `risk_context`, chapter summaries, finding bodies) render at generation time through an escape-first writer built on `pulldown-cmark` 0.13.6 (`default-features = false`)[^pulldown-cmark]. Raw HTML becomes visible escaped text, links must pass the `safe_href` allowlist (fragment, relative, `http`, `https`, `mailto`) or lose their `href`, and images render as alt text only. Titles, ids, paths, and URLs never enter the writer and stay on plain escaping. Fenced `mermaid` blocks and the prologue `diagram` field render as styled `<pre>` source. This pass ships no Markdown JavaScript, no pre-rendered Mermaid SVG, and no syntax-highlighting dependency.
- **Consequences:**
  - Model prose gains safe structure (paragraphs, lists, inline code, emphasis, tables) with no new trust in model output: the worst case is visible text, never markup injection.
  - Mermaid stays readable source a reviewer can copy into a renderer of their choice, at the honest cost of no drawn diagram until a later pass. Pre-rendered SVG and syntax highlighting (for example syntect) remain deferred, not silently approximated.
  - The output file stays fully offline with no diagram runtime to load, version, or secure.
  - A future SVG or highlighting pass needs its own record covering the asset, license, and offline implications.

## 🧩 ADR-0013: JSON-driven single-file template, Rust shell + JS renderer

- **Status:** Accepted as amended by its own template-v2 addendum (the body below describes the pre-addendum shell and is superseded there; mermaid-as-source superseded by ADR-0014; hand-rolled syntax highlighting superseded the no-highlighting stance by ADR-0015)
- **Context:** ADR-0012 rendered prose sections in Rust at generation time, so the HTML content, the layout, and the data were fused into one emitted page. The stage-cli review UI instead renders from data into a fixed layout, and matching that layout, interaction model (viewed state, theme toggle, split and unified diff views), and continuous single-page reading experience from Rust-emitted sections would mean re-implementing the stage renderer twice, once in Rust and once in the browser JavaScript that already has to exist for viewed state. It also left no clean way to re-render different data through the same page shape.
- **Decision:** The single-file template is JSON-driven. Rust (`openfox-render`) emits only a static shell: a top bar with the single `#theme-toggle` button, an empty `<main id="app">`, a plain-text `<noscript>` stub, one inline style block, and two inline script blocks (the renderer, then feedback). The validated Review IR sits in a never-executed `<script type="application/json" id="review-data">` block, and the diff snapshot sits in a second such block, `#diff-data`, when one is supplied. No review section is server-rendered. The inline renderer builds prose, chapters, findings, and the diff viewer into `#app` from those two JSON blocks, and exposes `window.__openfoxRender()`, which re-parses the blocks and re-renders. Swapping the JSON block contents and calling `__openfoxRender()` re-renders the same shell with new data, so data and content are interchangeable through one fixed template. The layout clones the stage-cli single-page shape in continuous mode (overview grid, chapters, then files, on one scrolling page) with the stage dark-default `oklch` design tokens, light available through the theme toggle. The diff defaults to split view, with a unified toggle.
  - Prose Markdown is now an escape-first JavaScript subset in the renderer (headings, paragraphs, lists including task items, blockquotes, tables, fenced code, inline code, emphasis, strong, strikethrough, links through the `safeHref` allowlist, and images as alt text only). It replaces the Rust `pulldown-cmark` writer from ADR-0012, which is superseded in the rendering layer only. Two ADR-0012 policies carry over unchanged: Mermaid stays readable source (the prologue `diagram` field and fenced `mermaid` blocks render as styled `<pre>` source, still with no pre-rendered SVG and no syntax highlighting), and link destinations must still pass the safe-link allowlist (fragment, relative, `http`, `https`, `mailto`) or lose their `href`. Raw HTML in prose stays visible text, never markup, because the mini-renderer builds DOM nodes from text.
  - The diff body approximates the Pierre shadow-DOM diff from the stage UI with a two-pane split layout built from ordinary DOM nodes (old pane and new pane per hunk, unified as a single column through the toggle). The file wrapper and file header follow the stage shape; the shadow-DOM internals do not carry over.
  - The no-JS tradeoff is accepted explicitly. Without JavaScript the page shows only the `<noscript>` stub: the review title, the chapter titles as an ordered list, and the prologue outcome when present. The stage single-page app the layout is modelled on is likewise JS-only, so this file gives up nothing its reference design has.
- **Alternatives considered:**
  - Keep the ADR-0012 Rust writer and server-rendered sections, adding JS only for viewed state. Rejected: content and layout stay fused, re-rendering new data needs a full Rust re-emit, and the stage layout plus split diff interaction would be re-implemented a second time in Rust strings.
  - Ship the stage web app as an external bundle that fetches its data. Rejected: it breaks the single self-contained offline file, the no-network promise, and the hash-only CSP with no `'unsafe-inline'`.
  - Embed the Pierre diff component verbatim, shadow DOM included. Rejected for this pass: the file wrapper and headers are cloned, but the shadow-DOM body is approximated with the split-pane layout above instead of carrying a component runtime into the single file.
  - Pre-render Mermaid to SVG or add syntax highlighting at emit time. Deferred, as in ADR-0012: still no SVG and no highlighting dependency in this pass, and either one needs its own record.
- **Consequences:**
  - The embedded JSON blocks are the source of truth for everything the page shows. The Rust shell contributes only escaped static text (document title, noscript title, chapter titles, prologue outcome), breakout-neutralized JSON (`<`, `>`, and `&` unicode-escaped), and the hash-only CSP. IR strings are never emitted as `href` or `src` values by the shell.
  - The credential rule is unchanged and still runs at emit time, now over the serialized JSON blocks: `render` scans the serialized Review IR and, when present, the serialized diff snapshot before emitting anything, and refuses fail-closed with `CredentialLike` without echoing the matched value.
  - Trust in model prose now rests on the renderer's escape-first construction: text reaches the DOM through `textContent` and text nodes built by the mini-renderer, link destinations pass `safeHref`, and constructs outside the Markdown subset degrade to plain text. The worst case for malicious prose is still visible text, never markup injection.
  - JavaScript is now required for the full review. The noscript stub is the honest floor, not a degraded full page, and claiming otherwise in docs or tests would be wrong.
  - ADR-0012 remains the record of why generation-time Markdown was safe and why Mermaid stays source. Only its rendering mechanism (Rust writer, server-rendered sections) is superseded, partially and only there.
- **Addendum (template-v2 adoption):** The canonical template is now the stage-derived asset `crates/openfox-render/assets/review-template.html`; the hand-built Rust shell and `assets/review.js`/`review.css` are deleted. Rust injects four tokens into the fixed asset (CSP meta, escaped title, noscript stub, one `#run-data` JSON block) carrying the IR transformed to the template shape (`run`, `prologue`, `chapters`, `files` with generated patch text and Pierre-style split `renderedHtml`, `findings`, raw IR under `ir`); swapping that block and calling `window.__openfoxRender()` re-renders new data through the same file. Beyond the decision above: routes (overview/chapters/files/raw-diff/data tabs) replace continuous scrolling and there is no theme toggle (dark only); chapter/file marks are ephemeral while key-change checks and per-line comments persist under `tpl-keychecked:`/`tpl-comments:` keys; `checkedClear` is carried in run-data but not rendered by template-v2; prose Markdown narrows to the template escape-first subset (paragraphs, inline code, strong/em, https links — headings/lists/tables/fences degrade to plain text); `feedback.js` is retained behind a shim copying `__tplData.ir` to `window.__openfoxReview` (finding cards carry `data-finding-id`); and `style-src` allows inline styles because the template builds data-dependent `style` attributes, while scripts stay hash-locked.

## 🗄️ ADR-0014: Stage pipeline port — prep artifact, hard coverage, SQLite store, loopback serve, rendered diagrams

- **Status:** Accepted (supersedes the no-database/no-server rule in `docs/spec.md` and the mermaid-as-source rule in ADR-0012/0013; all other ADR-0013 template decisions stand)
- **Context:** Prototype comparison showed OpenFox chapters rendering empty file bodies with one-sentence summaries, while stage-cli's guided review showed per-chapter hunks, line-anchored questions, and diagrams. Root causes, in order: (1) Mode A rendered without a diff snapshot (silent empty patches) under a stale v1 prompt; (2) no deterministic prep artifact — Mode A formatted its own git output and Mode B serialized hunks differently, so line numbers were counted by the model; (3) coverage was warning-only in Mode B and prose-only in Mode A; (4) run-data lacked the template-v2 fields (`fileViews`, `diagramHtml`, `viewState`), so the template showed whole files with no per-chapter slicing; (5) mermaid rendered as source text. Stage's pipeline (`prep` → author → `show` recompute + hard coverage → SQLite store with scope triple and hashed external ids → per-request recompute) is the reference semantics, verified by reading stage-cli `packages/cli/src/{prep,show,scope,git,format-diff,unescape,build-other-changes}.ts`, `runs/import-chapters.ts`, `routes/diff.ts`, and rust-anything analysis ordering (filter-files, format-diff, prep, diff-parser, scope, git).
- **Decision:** Port the pipeline natively in Rust, keeping every existing command working:
  - `openfox prep` resolves a scope (auto/committed/work/staged/unstaged; work includes untracked files synthesized from `/dev/null`), formats the canonical dual-number prep artifact, and prints only its path. Both modes consume this one format: Mode A agents read the artifact file; Mode B's prompt embeds `format_prep_snapshot` output (its former unified serialization is deleted). Ignored files are listed in an `IGNORED FILES` section (deviation: Stage omits them; OpenFox inventory must cover them).
  - `openfox show` recomputes the scope independently, hard-fails exit 4 with Stage-format Missing/Extra/Duplicate buckets unless every non-ignored hunk is referenced exactly once (nothing stored, prior export untouched), sanitize-drops out-of-hunk key-change refs, unescapes literal `\n` outside inline code spans, synthesizes the reserved `chapter-other-changes` chapter for ignored/zero-hunk files, stores the run in SQLite at `<repo>/.openfox/openfox.sqlite`, and exports the single-file HTML. Mode B validation gains the same hard coverage gate (unreferenced hunks no longer degrade; they reject).
  - Storage is a new `openfox-store` crate over `rusqlite` (bundled). Schema: `runs` (scope triple, prologue/findings/files JSON, full post-sanitize review JSON, patch hash), `chapters` (dense index, hashed external id, hunk refs, risk, counts), `key_changes` (hashed external id, line refs), `view_state`. The diff is never stored. External ids follow Stage recipes (space-joined `sha256("{scopeKey} {agentId}")[:24]`; key changes hash space-joined scope key + agent chapter id + content + canonical line-refs JSON) over the Stage-canonical scope key (`committed:<base>:<head>:<merge-base>` / `workingTree:<ref>:…`). Re-showing a scope replaces the run in one transaction and preserves view state for surviving ids.
  - `openfox serve` is a std-only loopback server (thread per connection, no framework dependency) serving the stored run: HTML regenerated per request, `chapters` run-data JSON, `diff.patch` with per-scope-kind `fileContents` (committed: `git show` both sides; unstaged: index/disk; staged: HEAD/index; work: base/disk; 5 MiB/file caps, NUL-sniff binary drop, disk containment), and `POST view-state` with id validation. Working-tree scopes therefore reflect disk at view time; committed scopes are pinned by SHA.
  - Export/serve HTML aligns run-data to `temp/template-v2.html`: chapters carry `mermaid` (extracted fence), `diagramHtml` (null unless pre-rendered), and `fileViews` (per-chapter rendered HTML via intermediate reconstruction: non-chapter hunks applied to old content bottom-up, then diffed to new — Stage `filter-files-for-chapter.ts` semantics; chunked-hunk fallback when contents are unavailable), plus top-level `viewState` and finding `evidence` code blocks.
  - Mermaid renders client-side: the vendored mermaid 11.15.0 bundle (MIT, `crates/openfox-render/assets/mermaid.min.js` with its LICENSE alongside) is injected inline only when a diagram is present, its sha256 joins the hash-locked CSP `script-src`, and template JS renders SVG into the diagram slots (source `<pre>` remains the no-bundle fallback; render failures keep the source and mark the slot). This supersedes mermaid-as-source in ADR-0012/0013 within the same offline single-file contract.
- **Alternatives considered:**
  - Keep the static render as the only surface and fix only the prompt. Rejected: coverage, store, recompute, and per-chapter slicing are the substance of the request and cannot be expressed in a prompt.
  - axum/tokio HTTP server. Rejected: four routes do not justify an async runtime dependency; std `TcpListener` with thread-per-connection suffices at loopback scale.
  - Pre-render Mermaid SVG in Rust at export. Rejected: no JS engine in the CLI; client rendering keeps one code path for serve and export and degrades to source text.
  - Warning-only coverage with a `--strict` flag. Rejected: the completeness guarantee is the feature; a partial review that renders looks complete (the original prototype failure).
  - Porting stage's `--pr` scope, GitHub comments, syntax highlighting, repair loop, and SPA settings/themes. Deferred (F-REVIEW-018/019/021/022): local-first only; the scope triple reserves the shape without network credentials.
- **Consequences:**
  - Breaking change, deliberate: Mode B reviews with unreferenced hunks now reject (exit 4, no IR) instead of degrading; Mode A reviews must cover every non-ignored hunk exactly once or `show` fails listing the gaps. The quality floor (`checked_clear`/findings/key changes) is unchanged and still degrades rather than rejects.
  - `.openfox/` now holds stateful artifacts (SQLite DB, prep files, agent output). Operators must gitignore `.openfox/`; deleting it deletes all local state and the next `show` recreates the store. Existing `review`/`chapters`/`render` flows (sidecar, `--project` re-acquisition, no-diff banner) are unchanged.
  - Every exported HTML with diagrams grows by the ~3.3 MB mermaid bundle (injected only when a diagram exists; diagram-free exports are byte-stable versus the pre-mermaid CSP baseline). Mermaid is untrusted-input surface: sources reach the DOM only as text passed to `mermaid.render`, output is the library's SVG, and failures fall back to escaped source.
  - Evidence: `crates/openfox-cli/tests/show_prep.rs` (prep artifact shape, hard-fail atomicity, sanitize/synthetic/store/export, serve smoke), `crates/openfox-diff/tests/scope_prep.rs`, `crates/openfox-store` round-trip tests, `crates/openfox-render/tests/render.rs` v2/fileViews/mermaid-injection tests, and the polar prototype rerun (`prep` → author → `show` → `serve`) checked in headed Playwright against stage run `22011cd4` (2026-12-17): per-chapter hunks only, rendered diagram SVGs, What-to-Review checks, zero page errors.

## 🔒 ADR-0015: Quality-floor enforcement, v2-faithful diff rendering, self-contained Mode A prompts

- **Status:** Accepted (amends ADR-0010/0014 quality-floor and rendering consequences; schema and store compatibility unchanged; collapse keep-count superseded by ADR-0017)
- **Context:** A prototype rerun of the ADR-0014 pipeline produced a review that passed every machine gate yet was visibly poorer than stage-cli and `temp/template-v2.html`: 7 per-file micro-chapters with zero key-change questions (the agent satisfied the floor with `checked_clear` attestations on every substantive chapter), no findings, no mermaid fences, whole-file stacked diffs with no collapsing or highlighting, and a legacy feedback panel rendering default light-theme controls on the dark UI. The session transcript showed the agent spending most of its calls reverse-engineering the IR schema from the openfox-cli source (the prompt referenced `docs/spec.md` and ADR-0003, which do not exist in target repos) and discovering a missing `show` subcommand only at the final step.
- **Decision:**
  - The `checked_clear` escape is closed. The quality floor is now *finding or counting key change only* in both modes: Mode B `compute_quality` no longer credits `checked_clear`, and `openfox show` recomputes the same substantive definition (distinct non-ignored churn ≥ 20 lines or ≥ 3 files) after sanitize and forces `degraded` quality (exit 6, outputs still written) when a substantive authored chapter has neither a linked finding nor a surviving key change; the synthetic Other chapter is exempt by construction. `checked_clear` remains a schema/store field as an optional note. The floor stays a degradation, never a rejection (ADR-0010 tiering stands): coverage is structural completeness (hard), the floor is judgment completeness (degraded).
  - Diff rendering matches template-v2 `fileViews` shape: `rendered_html` (the single path feeding `files[]` and chapter `fileViews`) collapses context beyond 3 kept lines per side (leading/trailing runs; middle runs keep 3 per side so only runs over 6 hide lines; keep-count now 4 per ADR-0017) into Pierre-style `data-separator="line-info"` rows (`N unmodified lines`, expand buttons) with hidden rows kept in the DOM and revealed by template JS, and tokenizes line content (comments/strings/numbers/keywords/PascalCase types for py/ts/tsx/js/jsx/rs; strings/numbers/`true|false|null` keywords for json/toml; backtick spans for md; comments/strings/numbers for other extensions — all line-local, multi-line constructs not tokenized across lines) into escaped spans — hand-rolled, no highlighting dependency. Raw-diff `patch_text` stays plain.
  - The legacy feedback panel stays (finding/general/selection/element annotation + JSON export exist nowhere else; template-native `tpl-comments` has no export) but is restyled to the template dark theme via scoped CSS (panel/controls backgrounds, borders, and text now use template tokens; `feedback.js` sets no inline styles).
  - Mode A prompts are self-contained: step-0 prerequisites (`openfox prep --help`/`show --help` must resolve, git work-tree check, stop-and-report with build/PATH remedy — no blind fallback), an inline scope-resolution table (auto/committed/work/staged/unstaged semantics and base detection), inlined identity defaults with no external document references, and a complete v2 JSON skeleton in an Output shape section. The emit-only skill copies carry the same skeleton and floor text without gaining a CLI requirement.
- **Alternatives considered:**
  - Hard-failing (`show` exit 4) chapters without questions. Rejected: it would destroy coverage-valid artifacts for honest no-question chapters; degraded exit 6 is the established judgment signal.
  - Removing the floor entirely (Stage faithfulness). Rejected: the floor-with-degraded-signal is OpenFox's documented quality contract, and the prototype proved the attestation escape exploitable.
  - Removing the feedback panel for template-v2 parity. Rejected: it breaks the feedback export round-trip (F-LOCAL-004) and loses finding/general annotation modes; restyle reaches theme parity without losing the workflow. Merging the two comment systems remains a follow-up.
  - syntect-based highlighting. Rejected: dependency and asset weight against the ADR-0012/0013 discipline; a scoped lexer covers the fixture languages honestly and degrades to plain text elsewhere.
- **Consequences:**
  - Breaking change, deliberate: reviews whose substantive chapters carry only `checked_clear` now exit 6 degraded in both modes (Mode B via computed quality, Mode A via the `show` override) instead of full. The `ignored_lockfile…full_quality` behavior is unchanged (ignored-only chapters are never substantive).
  - Exported/served diffs are materially smaller to read: context beyond 3 lines adjacent to changes (now 4 kept per ADR-0017) collapses behind expand separators (labels count hidden lines), and tokens are colored. Diagram-free and short-hunk renders are unchanged apart from token spans.
  - Evidence: `crates/openfox-review/tests/review.rs` `substantive_chapter_with_checked_clear_only_degrades`, `crates/openfox-cli/tests/show_prep.rs` `show_degrades_when_substantive_chapter_only_checked_clear`, `crates/openfox-render/tests/render.rs` collapsing/highlighting/feedback-CSS tests, browser spec 12/12, and the polar prototype rerun (prep → authored output with questions/mermaid/findings → `show` exit 0 → `serve`) verified in headed Playwright against stage run `22011cd4` and `temp/template-v2.html` (2026-12-17): separators + expanders functional, token spans present, mermaid SVGs rendered, feedback controls dark-themed, zero console errors.

## 🧭 ADR-0016: Authoring guidance depth, prep counts, machine-owned inventory, Stage-order sidebar

- **Status:** Accepted (extends ADR-0014/0015; no schema change; expansion-parity wording superseded by ADR-0017)
- **Context:** After ADR-0014/0015 made the pipeline machinery correct, a headed three-way comparison (live stage-cli, `temp/template-v2.html`, OpenFox session output) showed the remaining gaps were guidance depth and static-template fidelity: the session agent produced statement-style key changes, a `null` motivation, no mermaid diagrams, a mis-rated frontend chapter, and per-file micro-chapters, then scripted line counting because the prep artifact carried no per-file counts; long diff lines clipped at pane edges, the sidebar order differed from live Stage, and expand revealed whole groups at once.
- **Decision:**
  - Prompt guidance adopts Stage's worked-example mechanisms verbatim-condensed in the two OpenCode commands (the emit-only skills carry the same examples, rubric, and skeleton but keep git-only prerequisites and no verify-live step, per ADR-0015): key-change good/bad example pairs with a ban on declarative content (floor satisfied by finding, not fabricated question), motivation/outcome inference rule with the first-week/dinner-party test and ✓/✗ pairs, mermaid trigger examples + type guide + skip-list (most chapters still should not have one), the §3e risk rubric (Medium list, Low presentational boundary, raise modifiers for defaults/visible-data changes, do-not-lower list, mixed-chapter rule), the multi-file licence + "not a summary of files changed" anti-pattern, finding-vs-question calibration (behavior breaks are findings with evidence, plus a question when intent is open), step-0 prerequisites, and a post-show live verification step (serve in background, curl the chapters endpoint, stop server). Skeleton exemplars use valid enum values and a real question/risk exemplar.
  - Prep File headers gain per-file `+A/-D` counts (deviation from Stage's count-free headers; the data is already parsed): agents copy counts instead of scripting extraction.
  - Inventory is machine-owned at `show`: authored `files[]` is overwritten from the recomputed snapshot before storing/exporting (Stage parity — its agent output has no `files[]` at all and coverage validates hunk identity). This kills the authored-counts trap in Mode A; Mode B pipeline validation stays exact because the pipeline owns its inventory.
  - Static diff rendering matches live Stage behavior where the template owns it: code lines wrap (`white-space: pre-wrap; overflow-wrap: anywhere` on content cells, gutter excluded), the chapter sidebar renders summary → diagram → What-to-Review → files (mermaid fences are stripped from summary prose when the diagram slot renders them, as Stage's markdown component does), and expand reveals 20 logical lines per click across panes (Pierre `expansionLineCount` parity) with separator labels decrementing until exhausted (lowest indexes first regardless of up/both direction, one-way with no re-collapse; id-less externally supplied rows fall back to reveal-all; the empty button div relies on pane CSS for its chevron affordance).
- **Consequences:**
  - Agents no longer need cross-repo schema spelunking or count scripting; the remaining variance is judgment (mermaid/question choices), which the examples now anchor. `show` first-try success and full quality on the polar prototype rerun (2026-12-17) is the evidence pattern to keep.
  - Prep headers differ from Stage's byte format by the counts segment; consumers parsing headers must handle it (in-repo: fake-agent fixture updated; Mode B prompt consumes the same formatter).
  - Evidence: `crates/openfox-diff/tests/scope_prep.rs` header pins, `crates/openfox-cli/tests/show_prep.rs` `show_overwrites_authored_file_counts_from_snapshot`, `crates/openfox-render/tests/render.rs` collapsing (incl. >20-line chunk tagging) tests, browser spec 12/12, and the polar rerun verified in headed Playwright against stage run `22011cd4` and `temp/template-v2.html` (summary→diagram→What-to-Review order, wrapped long lines, rendered mermaid SVGs, dark feedback controls).

## 📐 ADR-0017: Side-by-side split emit, keep-4 collapse, prompt calibrations, serve hints

- **Status:** Accepted (amends ADR-0015 collapse keep-count (3 → 4) and ADR-0016 expansion-parity wording; extends ADR-0014/0015/0016; no schema change)
- **Context:** A 2026-12-18 two-session comparison (Stage session `ses_d7827e863` against OpenFox session `ses_d7827dc24`), checked in headed Playwright, measured three gaps the earlier records left open. First, split diffs stacked instead of sitting side by side: the emit put one merged deletions `<code>` inside one `<pre data-diff-type="split" data-overflow="wrap">`, so the additions pane had no column of its own. Stage's emitted markup (two sibling `<code>` columns, deletions then additions, as served by the live Stage bundle observed 2026-12-18 and matching current Pierre docs; the stage-cli pin resolves `@pierre/diffs` 1.1.20) is the parity target; in wrap mode its codes use `display:contents` on a shared grid, with no width breakpoints, which is what lets the panes share rows. Second, context collapse kept 3 lines per side where Pierre's `context` default is 4 unchanged lines around each change, so separator counts disagreed with Stage (after the change below, the `schemas.py` leading run reads "9 unmodified lines", matching Stage). Third, Mode A judgment drifted in the comparison: diagrams skipped on multi-component flows, focus-area severities flattened to all-info even at medium or high risk, and key changes speculated beyond the diff. The `openfox serve` startup line also printed only the page URL, leaving the operator to construct the chapters page and API URLs.
- **Decision:**
  - Split diffs emit two `<code>` columns, `data-deletions` then `data-additions`, inside one `<pre data-diff-type="split" data-overflow="wrap">`, so the deletions and additions panes render side by side in the shared grid (Stage-observed two-sibling-code shape, matching current Pierre docs; wrap mode `display:contents`, no width breakpoints). Template expand bumps every code column together, so both panes reveal in step.
  - Context collapse keeps 4 lines per side instead of 3 (Pierre `context` default 4): a leading run keeps its last 4, a trailing run its first 4, and a middle run 4 on each side, so only *middle* runs over 8 hide lines. This claims separator-count parity on the observed hunks plus context-default alignment only. The documented deviation stands (ADR-0015): collapse still operates within hunks, hidden rows stay in the DOM, and template JS reveals 20 logical lines per click (matches Stage's configured 20 per click; deviation is from the Pierre library `expansionLineCount` default of 100 only — ADR-0016's parity wording on this point is superseded), where Pierre collapses inter-hunk gaps into buffer placeholders.
  - Mode A prompt calibrations land in the command and skill copies (four surfaces): a diagram decision checkpoint for multi-component flows, focus-area severity differentiation (never all-info when any chapter risk is medium or high), and a key-change anti-speculation rule (questions grounded in the diff, no invented intent).
  - `openfox serve` startup prints, after the served URL, a `chapters:` page URL line and an `api chapters:` URL line for the served run, or a `no runs stored yet (run \`openfox show\` first)` line when the store holds no run (scope key percent-encoded; human mode only, as in `docs/cli-reference.md`).
- **Consequences:**
  - Split panes now sit side by side at the same rows, wrapped long lines stay readable in both panes, and one expand click bumps both code columns (headed Playwright observed 13 -> 21 lines in each).
  - Collapse labels match Stage on the observed hunks (`schemas.py` leading run: "9 unmodified lines") without claiming full Pierre collapse parity; the within-hunk collapse and in-DOM hidden rows stay as ADR-0015 documented them.
  - Prompt calibrations anchor diagram, severity, and key-change judgment with no schema, flag, or command change, and serve startup gains its two hint lines with no new route.
  - Evidence: render tests pinning the two-code emit and keep-4 collapse; cargo workspace 208 passed (0 failed) with clippy and fmt clean; browser spec 36 passed; headed Playwright on the 2026-12-18 comparison (additions gutter x greater than deletions gutter x at the same y, expand bumps both codes 13 -> 21) against Stage session `ses_d7827e863` and OpenFox session `ses_d7827dc24`.

## 🎚️ ADR-0018: Round-3 Mode-A prompt calibrations, certainty and dedupe

- **Status:** Accepted (extends the ADR-0017 prompt-round lineage over the ADR-0015 floor, using ADR-0016's example-anchoring pattern; prompt-only, no schema or code change)
- **Context:** A post-fix resumed-session comparison (2026-12-18 12:27 UTC runs, stage `ses_d7827e863` vs openfox `ses_d7827dc24`) found judgment drift the ADR-0017 prompt calibrations did not prevent. Findings regressed 1 to 0: a RangeError throw was filed as a question only. The Step-4 rule already required a finding for behavior breaks (the ADR-0016 calibration) and was violated anyway, so the remedy below bets on worked examples plus checklist self-checks rather than restating the rule. The exit-6 floor remedy added a verify-by-reading docs question. The archived-default question was duplicated across two chapters. Verify-live lost minutes to background-server kills, while `openfox serve` already prints chapters URL hints at startup (ADR-0017).
- **Decision:**
  - Six calibrations land across all four prompt surfaces (the two OpenCode commands and their two skill copies; the two skill copies are byte-identical to each other, while commands vs skills carry adapted wording of the same guidance — Step 2/4/5/6 labels below refer to the commands, and the skills mirror the content under their section headings, carry the persistence note at the downstream-show note, and have no verify-live step).
  - Certainty taxonomy (Step 4) with a worked throw pair: quoted and traced means defect, filed as a finding with evidence; pattern match means question; no quotable line means drop. Grounded in published review guidance (the pyck-ai code-review guidelines, `github.com/pyck-ai/guidelines` `docs/code-review.md`, and the Codex review rubric speculation rule, `github.com/openai/codex` `codex-rs/prompts/templates/review/rubric.md` rule 7; accessed 2026-12-18).
  - Step-5 self-checks before show: a behavior break must be a finding with evidence, and one question per decision.
  - One-decision-one-question dedupe (Step 2): ask in the owning chapter and cross-reference elsewhere instead of repeating the question. A summary cross-reference does not satisfy the non-owning chapter's per-chapter floor, so when the shared decision is the only qualifying material that chapter duplicates, invents (barred by the floor-remedy rule below), or exits 6 degraded — honest degradation of the non-owning chapter is the accepted outcome.
  - Worked examples (Step 2): a docs-adequacy Bad example and a summary changelog Bad example (the impact-first Good is stated as a rule, not a worked sentence).
  - Floor-remedy bar (Step 6): an added key change must meet the same bar as a first-pass question, or the chapter reports degraded honestly instead of fabricating one to clear exit 6. This bar is unenforceable by machinery: `show` counts any surviving key change toward the floor and sanitize drops only out-of-hunk refs, so honest degradation is compliance-dependent, not guaranteed.
  - Serve notes (Step 6): use the startup URL `serve` prints, and keep the background server alive across tool calls (setsid, nohup, or tmux; confirm with curl) instead of losing it to a background kill.
  - Two upstream observations are recorded with no openfox action: the stage server was left running and duplicate stored runs came from a timeout-kill restart; stage split tests-alone and gitignore-alone chapters (fragmentation openfox prompts already avoid through the tests-with-implementation and Other-bundling rules).
- **Consequences:**
  - Prompt-only change: no schema, code, CLI (`openfox` binary) command, or test change, and no test count change; the four `integrations/` markdown prompt files are the entirety of the change. Operators pick up the calibrations by copying the refreshed command and skill files.
  - Certainty, self-check, and dedupe guidance targets the observed drift classes (question-only defects, fabricated remedy questions, repeated questions) without moving any machine gate; the floor still degrades honestly when no question clears the bar. Efficacy is unverified until a behavioral rerun of the same sessions and scope shows findings returning and duplication gone — ADR-0016/0017 carried post-change rerun evidence and this record does not yet.
  - Evidence: prompt diffs are surgical (4 files, +107/-24); cargo workspace 208 passed with clippy and fmt clean; the two skill copies byte-identical to each other (`diff -q` clean; command vs skill wording is adapted, not identical); polar area commands re-synced.

[^apache-2]: [Apache License, Version 2.0](https://www.apache.org/licenses/LICENSE-2.0)
[^pulldown-cmark]: [pulldown-cmark on GitHub](https://github.com/raphlinus/pulldown-cmark)
