# Agent integration

This document pins how OpenFox v1 talks to OpenCode. Mode B (standalone CLI) uses the contract below. Mode A (agent-native, `/openfox-partition` inside a current OpenCode session) starts no nested process and does not use this contract at all. The governing specification is `docs/spec.md`, and the pinned `opencode run` behavior below is observed OpenCode v1.19.6 source behavior (`packages/opencode/src/cli/cmd/run.ts`) plus adapter tests, not an upstream docs guarantee.

## 📌 Pinned version

- **Pinned OpenCode behavior:** v1.19.6, pinned to observed OpenCode v1.19.6 source behavior (`packages/opencode/src/cli/cmd/run.ts`) plus adapter tests. Upstream docs publish no NDJSON event schema, stdin, or exit-code guarantee.
- **Integration surface:** the `opencode` binary the operator already has installed. The review and `doctor` paths install nothing, download nothing, and edit no OpenCode configuration. Only explicit `openfox install` copies agent artifacts (see Installing agent artifacts below).
- **Scope of the pin:** invocation shape, stdin handling, working directory, model forwarding, output format, exit codes, timeouts, and output caps. Anything outside that list is not promised and must not be assumed by callers.
- **When the installed OpenCode differs:** `openfox doctor` reports the detected version and whether `--format json` is supported or unsupported; no pinned-version comparison is made (see Probing with doctor below). The pin above describes observed v1.19.6 behavior, so running a different version is outside the pinned contract. The operator upgrades or pins a supported version.

## 🧭 Modes at a glance

```mermaid
flowchart TD
    accTitle: OpenFox agent modes
    accDescr: Mode A runs openfox-partition inside the current OpenCode session with no nested process, while Mode B runs the openfox binary which spawns opencode run as a bounded child process

    mode_a[Mode A session agent] --> validate[Schema validation]
    mode_b[Mode B openfox CLI] --> spawn[Spawn opencode run child]
    spawn --> validate
    validate --> review[Validated Review IR]
```

- **Mode A.** The session agent reads the segment plan, writes segment content, and the result passes the same schema validation as Mode B. No `opencode run` invocation exists. Timing out or capping a child process is meaningless here because there is no child. Validation caveat: `openfox show` recomputes scope, hard coverage, and sanitize-by-drop, but it does not re-run the pipeline-only identity and finding-location checks, and it trusts authored `quality` except for the ADR-0015 substantive-segment floor, which it recomputes and forces downward only. See [the two modes section in docs/architecture.md](architecture.md#the-two-modes).
- **Mode B.** `openfox-agent` spawns `opencode run` per agent call, captures its output, and hands the extracted text to validation. The rest of this document describes Mode B only.

## ⚙️ Invocation contract

### Shape

- The adapter runs `opencode run --format json` as an argv array. `--format json` is the machine-readable output mode documented for `opencode run`[^opencode-cli].
- The prompt is delivered on stdin (pinned OpenCode v1.19.6 source, `packages/opencode/src/cli/cmd/run.ts`). The adapter writes the prompt bytes to the child stdin, then closes stdin. EOF on stdin is the end-of-prompt signal. The prompt is sent on stdin with no argv message; upstream appends piped stdin after an argv message when both are present, and OpenFox never sends both.
- The prompt never appears in argv. Argv is visible in process listings, so prompts, diffs, and feedback text stay off it.
- No shell is involved at any point. There is no shell string, no shell interpolation, and no `sh -c` style invocation. Paths, model names, and prompt text can contain any bytes without changing how the process starts.

### Working directory

- The child process current directory is the target project directory. This is the source of truth for where the agent reads files.
- The current directory is the only mechanism: no `--dir` argv is passed (argv is exactly `run --format json` plus an optional `--model`).
- A relative project path is resolved against the operator current directory before the spawn. The child never inherits a surprise working directory.

### Model selection

- `--model` is optional. When the operator passes `--model <provider/model>`, the adapter forwards that single value, unchanged, as `--model <provider/model>`.
- When the operator passes no model, the adapter passes no `--model` flag at all. OpenCode then uses its own configured default model. OpenFox records no invented model name and claims none in its output: the response reports no model (`None`), never an empty-string model.
- OpenFox never splits, rewrites, or suffix-parses a model value. What the operator typed is what OpenCode receives.

## 📨 Output contract: NDJSON text parts

- With `--format json`, `opencode run` emits NDJSON: one JSON object per line, streamed as the run proceeds (pinned OpenCode v1.19.6 source, `packages/opencode/src/cli/cmd/run.ts`).
- Each line is a JSON event. Completed text-type parts hold their text at `part.text`. The adapter keeps only the **last** completed `"type":"text"` event's `part.text` (token usage likewise comes from the last `step_finish` event); that final text is the agent response text.
- Events without `part.text`, and part types other than text, contribute no review content. They may feed bounded diagnostics, nothing more.
- Non-JSON lines are skipped as noise. An event stream with no text at all is an invalid response: it fails validation downstream and is reported as a provider error, never partially accepted as a chunk of a review.
- Trailing whitespace and newlines at the very end of the assembled text are trimmed. Internal text is preserved verbatim for the validator.

Agent-produced text is sanitized before strict IR validation: unknown keys stripped at every level, segment files rescued to file_paths; file/feedback/config inputs remain deny-unknown strict.

## 🚦 Exit codes, timeouts, and caps

### Exit codes

- `opencode run` exits `0` on success and `1` on failure (pinned OpenCode v1.19.6 source, `packages/opencode/src/cli/cmd/run.ts`).
- Exit `0` means the adapter may read stdout. Even then, the text must still pass schema validation before it becomes a review.
- Exit `1` (or any non-zero exit) is a provider error. Partial stdout from a failed run is discarded as review content. Stderr from the failed run becomes bounded diagnostics.
- A spawn failure, such as `opencode` not existing on `PATH`, is also a provider error with its own diagnostic text. It is never retried through another tool.
- NDJSON parse/empty/provider failure -> 3 (provider class); assembled-text IR schema failure -> 4.

### Timeout

- Every Mode B agent call runs under a timeout. The timeout covers the whole call: stdin write, process run, and stdout read. The OpenCode adapter wraps the whole interaction in its own timeout (from immediately after spawn) and runs the stdin write and the stdout/stderr drains concurrently inside it, so a child that never reads stdin cannot hang the write outside the timeout. The first error from any direction cancels the others and drops the child.
- On expiry the adapter kills the child process and reports a timeout error. A killed child writes nothing.
- The default provider timeout is 600s and the default output cap is 2,000,000 bytes. There is no `--timeout` flag; set `OPENFOX_LLM_TIMEOUT_SECONDS` or the `timeout_seconds` key in `.openfox/config.toml`.

### Output caps

- Stdout is capped at two layers. While reading, the OpenCode adapter enforces a hard cap of 16 MiB (`MAX_STDOUT_BYTES`) on collected stdout and fails with an oversized-output provider error, so a misbehaving child cannot grow memory without bound. The bounded wrapper then checks the assembled text length against the configured cap (default 2,000,000 bytes), and oversized text fails as a provider error without reaching the validator.
- Stderr is capped separately and kept only as bounded diagnostics: the first 20 lines, each capped at 500 chars. The adapter retains at most 1 MiB of stderr and drains-and-discards the rest, so a chatty child cannot block on a full stderr pipe. Raw stderr is never embedded whole in errors, JSON output, or review files.
- Secret-shaped strings in diagnostics are redacted before display. Diagnostics must never become a side channel for credentials.

## 🔁 Failure behavior: no silent fallback

- There is exactly one Mode B agent path per invocation: the installed `opencode` CLI, under this contract. The one exception is an explicitly configured fallback provider pool (disabled by default): configured candidates are tried in order, each with its per-candidate model, and auth failures stop the chain.
- If that path fails for any reason (missing binary, bad version probe, non-zero exit, timeout, oversized output, empty text, invalid NDJSON, schema failure), the command fails with a structured error and a non-zero OpenFox exit code.
- Outside that explicit fallback pool, OpenFox never substitutes another agent CLI, another model, or a direct LLM API, and never reuses output from a previous run as if it were fresh.
- --agent also accepts claude-code, pi, and direct from the earlier design; they are unsupported and unclaimed in v1 (may break); the only supported contract is opencode. The agent trait is the seam for them, under the rule **same trait, later**: a future adapter pins its own version, shape, output format, and exit codes in this document before it ships.

## 🛡 Safety invariants for implementers

- Argv array always. Shell string never, even for convenience in tests. Test fakes must assert the exact argv shape instead of reusing production shell tricks.
- Prompt on stdin, then close stdin. Never prompt-via-argv, never prompt-via-temp-file with a predictable name.
- Child current directory equals the resolved project directory, every call, no exceptions for "convenience" commands.
- Stdout and stderr captured separately. Stderr is diagnostics, never protocol.
- `kill_on_drop` or equivalent discipline: a dropped or timed-out call leaves no running child behind.
- No credentials in argv, prompts, diagnostics, or error text. OpenCode reads its own auth state. OpenFox passes none of its own.
- Assembled text is untrusted input to `openfox-schema` validation. Nothing the agent emits skips validation, including in Mode A.

## 🩺 Probing with doctor

`openfox doctor` reports, for the pinned contract:

- Whether `opencode`, `pi`, and `claude` exist on `PATH`, with probed version strings (for `opencode`, also whether `--format json` is supported — the `json` choice must appear on the `--format` help line itself, not merely somewhere in the help text; no pinned-version comparison is made).
- Git availability.
- Config provider/model validity for the selected project (`--repo`, default current directory).

`doctor` never installs, upgrades, or reconfigures OpenCode. It reports state and exits.

## ⚠️ Known limitations (Mode B)

- **OpenCode version compatibility is established only for the pinned v1.19.6 behavior.** `doctor` reports the detected version and JSON-format support, but no version range is gated and the NDJSON event shape (`type`/`part.text`, `part.tokens`) is assumed, not negotiated. A spike against real OpenCode v2.4.4 (`openfox-opencode-v2-spike/`) found the event shape compatible when a run completes (`text` with `part.text`; `step_finish` tokens present but without the `total` field the usage parser requires, so usage reports as unavailable), but unattended completion in a clean container was unreliable (repeated zero-event hangs), tool-permission prompts stall without `--auto`, and v2 host auth failed where v1 succeeds — on the polar test-area fixture with `kilo/openrouter/free`, v1 produced review + HTML end to end while v2 failed provider auth (401) before any output. A round-2 spike with the documented CI invocation (`--standalone`, a read-only permission policy, and a fresh credential import in an isolated container) passed smoke runs 3/3 and, across five polar attempts, produced HTML twice (once degraded, once clean) with the other attempts failing on model-output validation or a 600s provider timeout, so reliability is still not established. A later host check on installed OpenCode v2.6.7 at the polar target with `opencode/muse-ember-1.1-free` passed the exact stdin invocation and the Rust live smoke, strengthening shape compatibility, but does not by itself establish a supported v2 invocation profile or repeated clean-container reliability. Do not advertise OpenCode v2 support until repeated end-to-end success is demonstrated.
- **No context-size preflight.** The adapter honestly reports unknown context/output token limits, and no prompt-size estimate is checked before the call. Git diff acquisition caps git output (50 MiB), but a prompt can still exceed the model's context window; that surfaces as a provider failure, not a preflight error.
- **Single-pass generation.** Mode B makes one generation call and validates the whole response; there is no automatic repair-prompt loop for recoverable validation failures (see `docs/architecture.md`).
- **Child termination.** Timeout/drop kills the direct child (`kill_on_drop`); descendants spawned by the agent process are not guaranteed to be terminated.

## 📥 Installing agent artifacts

Only explicit `openfox install` copies agent artifacts. Artifact kinds and paths per agent and scope live in the `openfox install` section of [docs/cli-reference.md](cli-reference.md); they are not duplicated here.

- Installing an artifact for claude-code, pi, or cursor pins no review invocation, output, or exit contract for that agent. The same-trait-later rule is unaffected, and only opencode is a claimed review contract in v1.

## 🤖 ClawForger-Agent / external-agent workflow

An external agent (for example ClawForger-Agent) drives OpenFox through the CLI only. It never treats feedback text or the rendered page as a submission channel, and it always passes `--json` for machine consumption and branches on the exit code first and the error kind second. JSON shapes differ per command: most commands emit the standard outcome envelope (`status`, `code`, `error`, `message`, plus command extras), while `doctor` and `provider` emit payload-specific shapes and `review` to stdout (no `--output`) and `github feedback` without `--output` emit the raw document itself. See [docs/cli-reference.md](cli-reference.md) for the per-command shapes and flags.

1. **Detect the pull request.** Resolve repository and PR identity with the opt-in `github` commands. This step is manual/agent responsibility: no command runs it implicitly inside the local review pipeline.
2. **Review.** Run `openfox review` or `openfox segments` to produce validated Review IR. Branch on the exit code (for example `3` provider failure, `4` schema failure, `5` git/diff failure, `6` degraded quality with outputs already written) before continuing.
3. **Render HTML.** Render the review to one self-contained offline HTML file with `openfox render`.
4. **Publish the report link.** Publish the rendered HTML and post its link. Two implemented routes exist: `openfox deploy publish` (registry-tracked Surge deployment plus PR comment) or `--host-html` on `render`/`show`. Both are opt-in and remain the manual/agent responsibility of the driving agent or operator, including Surge/GitHub token setup through the environment only. See [docs/cli-reference.md](cli-reference.md).
5. **User feedback export.** A reader exports `feedback.json` from the report page. Export is local only. The static page makes no network calls and can never claim GitHub submission.
6. **Submit feedback via the CLI.** Run `openfox feedback submit` with the required `--repo owner/name` flag and `GITHUB_TOKEN` set in the environment (never in argv). Suggest and prefer a `--dry-run` first (`openfox feedback submit feedback.json --repo owner/repository --dry-run --json`): it fetches, stale-checks, and anchor-validates without posting and writes no ledger. Per-item statuses are `submitted`, `already_submitted`, `failed`, `invalid_anchor`, and `uncertain`, plus `would_submit` under `--dry-run`; a changed entry under a submitted id fails that item with a `ledger_conflict` detail. Exit `0` means every entry submitted or was already submitted (under `--dry-run`, every entry would post or is already submitted); partial or incomplete submission exits `1`; a stale identity mismatch (review id, repository id, PR number, or head SHA) aborts the whole run with exit `8` and zero posts; GitHub failures exit `7`. The ledger defaults to `<input>.openfox-ledger.json` and binds repository, PR, and head SHA plus a content fingerprint per entry, so re-running after a partial failure resumes safely: already-submitted entries keep their state instead of posting twice. See [docs/cli-reference.md](cli-reference.md).
7. **Reconcile stale or failed items.** On exit `8`, re-render or re-export feedback against the current review, then retry. On per-item `failed`, `invalid_anchor`, or `uncertain` results, fix the named cause (or re-export) and re-run submit so the ledger resumes the remaining entries. Never edit the ledger by hand to force a state.

| Step | Status | Notes |
|---|---|---|
| Detect/resolve PR identity (`github` commands) | Implemented (opt-in) | Manual/agent responsibility; needs `GITHUB_TOKEN` from the environment |
| `openfox review` / `openfox segments` | Implemented | Validated Review IR; branch on exit code and error kind |
| `openfox render` (offline HTML) | Implemented | One self-contained file, no external requests by design |
| Publish report link (`deploy publish` or `--host-html`) | Implemented (opt-in) | Manual/agent responsibility; Surge publishing plus PR comment, tokens from the environment only |
| Feedback export from the page | Implemented | Local `feedback.json` export only; the page cannot submit |
| `openfox feedback submit` via CLI | Implemented (opt-in) | Required `--repo`, `GITHUB_TOKEN` env only, `--dry-run` supported, per-item statuses, ledger-backed resume |
| Reconcile stale/failed items | Manual/agent responsibility | Re-export on stale (`8`), fix per-item failures, re-run submit to resume via the ledger |
| Hosted one-click submission from the report page | Planned | Does not exist. The hosted Surge page is static and cannot authenticate or submit to GitHub |
| `capabilities` command | Enhancement, not existing | A future capability-discovery command is an enhancement proposal only; do not invoke it |

[^opencode-cli]: [OpenCode CLI documentation: `opencode run` and `--format json`](https://opencode.ai/docs/cli/)
