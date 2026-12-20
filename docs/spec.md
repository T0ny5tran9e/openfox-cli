# OpenFox v1 specification

OpenFox v1 is a local-first Rust tool for chapter-based code review. It turns a local Git diff into a validated review document, then renders that document as one self-contained offline HTML file. Files and processes stay local (model inference goes to your configured provider unless local model). There is no hosted service, no pull request automation, and no database.

This specification replaces the hosted Cycle 1 specification in full. Where older documents disagree with this file, this file wins for v1 behavior.

## 📌 Scope and status

- **Status: v1-beta (not done)**, local-first. This file is the governing specification; see Definition of done below for the open items that block v1.
- **Language:** Rust.
- **License:** Apache-2.0 only[^apache-2]. Every crate and every copied or adapted asset must stay under Apache-2.0. Material under other licenses is out of scope until the notice and license audit in `THIRD-PARTY-NOTICES.md` says otherwise.
- **Runtime:** local files and local processes only. Inputs are a local Git repository and local JSON files. Outputs are local JSON and HTML files under a project-local `.openfox/` directory by default.
- Files/processes are local; model inference goes to your OpenCode-configured provider, which receives the prompt including diff text, unless you configure a local model.
- **Baseline:** the local-first refactor starts from commit `44cef8e`. See `docs/completion-report.md` for the refactor record.

## 🎯 Goals

- Split a diff into logical chapters a reviewer can read in order.
- Produce a review with a prologue, risk context, chapter summaries, and findings tied to file and line.
- Keep the review data machine-readable, so other local tools can inspect, validate, and render it.
- Render the review as one HTML file that works offline, with no server and no network calls.
- Accept structured reviewer feedback as a local JSON file and fold it into the next review run as data, never as instructions to execute.
- Work well for agents. Machine output is JSON, errors are structured, and no command waits for interactive input.

## 🚫 Out of scope for v1

The following are explicitly out. A v1 build must not add them back through flags, config, or hidden defaults.

- Hosted publishing of any kind, including Surge and any other static hosting service.
- GitHub pull request automation, including creating or updating pull requests, posting comments, and reading pull request state through the GitHub API.
- API tokens for hosted services. v1 needs no GitHub token and no hosting token.
- Automatic commit, push, or merge of reviewed code.
- Global config installs. v1 reads project-local config and, at most, a user config the operator already has. It never installs itself into global tool configuration.
- A required direct LLM API. v1 does not require the operator to hold a direct provider API key. The agent runs through an agent CLI the operator already uses. --agent also accepts claude-code, pi, and direct from the earlier design; they are unsupported and unclaimed in v1 (may break); the only supported contract is opencode.
- A database. State lives in local files under `.openfox/`.
- A server process of any kind. The CLI runs, writes files, and exits. See the process-spawn decision in `docs/decisions.md`.

## 🧭 Modes of operation

OpenFox v1 has two modes. Both modes target the same review document and the same local files. They differ in who runs the agent and in validation: Mode B validates through the review pipeline; Mode A is unverified in-session; command instructs self-check + render-parse, not pipeline post-validation.

### Mode A: agent-native inside an OpenCode session

- The operator is already inside an OpenCode session in the target project.
- The operator runs `/openfox-partition` in that session.
- Copy integrations/opencode/commands/openfox-partition.md and openfox-resolve.md into your project's .opencode/commands/, then run /openfox-partition <chapter-id-or-scope> (arguments arrive via $ARGUMENTS).
- No nested process starts. OpenFox does not spawn `opencode run`, does not start a server, and does not open a second session.
- The agent already present in the session reads the diff plan and the chapter input and writes the chapter review content. Mode A is unverified in-session; command instructs self-check + render-parse, not pipeline post-validation.
- Outputs land in the project-local `.openfox/` directory, exactly as in Mode B.

Mode A is for operators who already work in an agent session. It avoids a second agent startup, a second model choice, and a second set of credentials.

### Mode B: standalone CLI

- The operator runs the `openfox` binary directly.
- When a review needs an agent, the CLI starts the installed OpenCode CLI as a child process. Section 6 pins that contract.
- The same local files are written under `.openfox/`.
- Mode B needs no interactive terminal. Every command is non-interactive and safe to run from a script.

## 🗂 Commands

The full flag reference lives in `docs/cli-reference.md`. The commands themselves are defined here.

### `openfox chapters`

Plans the chapters for a diff without writing review prose.

- `openfox chapters --opencode ./project` plans chapters with the OpenCode agent.
- `openfox chapters --agent opencode --project ./p` is the explicit long form of the same request.
- `--base` and `--head` select the diff range. Defaults follow local Git conventions documented in the CLI reference.
- Output is a chapter plan: stable chapter IDs, titles, summaries, and the file paths in each chapter.

### `openfox chapter`

Generates one chapter by ID.

- `openfox chapter --id x` generates the chapter with ID `x` from the current plan.
- The command refuses an unknown ID. It never guesses a nearest match.
- Output is the chapter content for that ID, written to the local review state.

### `openfox review`

Runs the full review pipeline for a diff range.

- Computes the diff snapshot for `--base` and `--head`.
- Plans chapters, or reuses the current local plan.
- Calls the agent for review content where the plan needs it.
- Validates the result into the Review IR defined in Section 5.
- Writes `.openfox/review.json` by default, or the path given by `--output`.
- `--feedback <path>` folds a previously validated feedback file into the prompt as data. The feedback file is never executed.

### `openfox diff`

Prints the diff snapshot the pipeline would use.

- `openfox diff --project ./p --base main --head HEAD --json` emits the changed file inventory and patch data as JSON.
- Without `--json`, output is human-readable text for a terminal.
- `diff` never calls an agent. It answers the question "what changed?" only.

### `openfox render`

Renders a validated review document to HTML.

- `openfox render --input .openfox/review.json --output .openfox/review.html` writes one self-contained HTML file.
- All CSS, JavaScript, and assets are inlined. The file makes no network calls.
- Rendering refuses credential-shaped input. See Section 8.

### `openfox feedback inspect` and `openfox feedback validate`

- `inspect` prints a feedback file in readable form and reports which findings and lines it targets.
- `validate` checks a feedback file against the feedback schema and against the review generation and head SHA it claims to answer. Stale feedback is rejected.
- Both commands read local files only.

### `openfox doctor`

- Reports local readiness: Rust toolchain, Git, the OpenCode CLI and its version, and project-local configuration.
- Missing optional tools are reported as findings, not hidden. `doctor` never installs anything and never edits global config.

### Global `--json`

- Every command accepts a global `--json` flag.
- With `--json`, stdout carries exactly one JSON object. Diagnostics go to stderr.
- Without `--json`, output is plain text for humans. The underlying result is the same.

## 🧱 Crates

The workspace has eight crates. Names use the `openfox-` prefix.

| Crate | Responsibility |
|---|---|
| `openfox-core` | Small shared helpers and deterministic stable IDs |
| `openfox-schema` | Review IR and feedback types, JSON Schemas, and fail-closed validation |
| `openfox-diff` | Git base and head resolution, changed file inventory, patch parsing |
| `openfox-agent` | Agent trait and the OpenCode child-process adapter |
| `openfox-review` | Orchestration: chapter planning, prompt building, normalization, post-validation |
| `openfox-feedback` | Feedback types, validation, and re-import display model |
| `openfox-render` | Single-file offline HTML rendering |
| `openfox-cli` | The `openfox` binary: commands, `--json` mode, and exit codes |

Two crates from the hosted design are removed in v1:

- `fox-github` is removed. v1 has no GitHub API client.
- `fox-deploy` is removed. v1 has no hosting adapter and no deployment registry.

No crate may reintroduce those responsibilities under a new name. See `docs/decisions.md`.

## 📄 Review IR and local identity defaults

The review document is the versioned Review IR. Its shape stays compatible with earlier schema versions so existing fixtures and validators keep working.

A review document carries:

- `schema_version`
- `review_id`
- `repository` with `owner`, `name`, and numeric `id`
- `pull_request` with `number` and `url`
- `base_sha` and `head_sha`
- `generated_at`
- `summary` with `title`, `prologue`, and `risk_context`
- `chapters`, each with `id`, `title`, `summary`, `file_paths`, `risk`, and `finding_ids`
- `files`, each with `path`, `status`, `additions`, and `deletions`
- `findings`, each with stable `id`, `severity`, `title`, `body`, `file_path`, line range, `side`, `confidence`, and `evidence`

### Local identity defaults

The `repository` and `pull_request` fields stay in the schema for compatibility. Locally, they hold zeroed defaults and carry no remote meaning. v1 stamps them as follows on every locally generated review:

- `repository.owner` is the empty string.
- `repository.name` is `local`.
- `repository.id` is `0`.
- `pull_request.number` is `0`.
- `pull_request.url` is the empty string.

Rules that follow from the defaults:

- The agent never invents repository or pull request identity. The pipeline stamps the defaults above.
- Local validation treats the zeroed values as valid local identity. It does not reject a review for a zero repository ID or a zero pull request number.
- Feedback files follow the same rule. A local feedback document carries repository ID `0` and pull request number `0`, and validation compares generation and head SHA instead of remote identity.
- Any later hosted variant would need its own specification. v1 code must not read remote identity from tokens, environment variables, or network calls to fill these fields.

### Validation rules

- Unknown `schema_version` values are rejected.
- Unknown fields are denied. A typo fails closed instead of being silently dropped.
- Agent-produced text is sanitized before strict IR validation: unknown keys stripped at every level, chapter files rescued to file_paths; file/feedback/config inputs remain deny-unknown strict.
- `base_sha` and `head_sha` are required.
- File paths must be project-relative and normalized.
- Finding lines must fall inside the hunks of the diff side they cite.
- Findings may not reference unknown files or binary files.
- IDs are unique and stable across runs over the same input.
- Chapter coverage must match the diff snapshot. Every changed file belongs to exactly one chapter.
- Invalid or incomplete agent output is never rendered as a successful review.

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

## 🦊 Chapter and review flow

```mermaid
flowchart TD
    accTitle: OpenFox v1 local review flow
    accDescr: A local Git diff is inventoried, split into chapters, reviewed by an agent in Mode A or Mode B, validated into Review IR with local identity defaults, rendered to one offline HTML file, and amended by local feedback files

    diff[Local Git diff] --> inventory[File inventory and patches]
    inventory --> plan[Chapter plan]
    plan --> agent[Agent review content]
    agent --> ir[Validated Review IR]
    ir --> html[Offline HTML file]
    feedback[Local feedback file] --> validate[Feedback validation]
    validate --> agent
```

The flow reads as follows:

- `openfox-diff` inventories the change between base and head.
- `openfox-review` plans chapters over that inventory, or reuses the current local plan.
- Review content comes from the agent. In Mode A the agent is the one already in the OpenCode session. In Mode B the agent is the `opencode run` child process defined in Section 6.
- `openfox-schema` validates the assembled document. Post-validation in `openfox-review` checks identity stamps, chapter coverage, and finding locations against the snapshot.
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
- No command writes outside the project unless the operator passes an explicit output path.
- No command installs global configuration, edits shell profiles, or modifies tool configuration outside the project.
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
| `4` | Schema validation failure |
| `5` | Git or diff failure |
| `8` | Stale feedback: wrong generation or head SHA |
| `9` | Security refusal, such as credential-shaped render input |

NDJSON parse/empty/provider failure -> 3 (provider class); assembled-text IR schema failure -> 4.

Codes for deployment and hosted API failures do not exist in v1, because those features do not exist in v1.

## ✅ Definition of done for v1

v1 is done when all of the following hold:

- `openfox chapters --opencode ./project` and `openfox chapters --agent opencode --project ./p` both plan chapters for a local project.
- `openfox chapter --id x` generates one named chapter and refuses unknown IDs.
- `openfox review` validates into Review IR with the local identity defaults in Section 5 and writes `.openfox/review.json` by default.
- `openfox diff --project ./p --base <ref> --head <ref> --json` emits the inventory as one JSON object and never calls an agent.
- `openfox render --input .openfox/review.json --output .openfox/review.html` writes one offline HTML file.
- `openfox feedback inspect` and `openfox feedback validate` handle local feedback files, including stale rejection.
- `openfox doctor` reports local readiness without installing or editing anything.
- Global `--json` emits exactly one JSON object on stdout for every command.
- Mode A `/openfox-partition` produces the same local files inside a current OpenCode session, with no nested process (required for v1 done; currently NOT met).
- The workspace contains only the eight `openfox-*` crates in Section 4. No hosting or GitHub API crate remains.
- The test suite in `docs/testing.md` passes (final-tree rerun recorded in completion-report).
- A recorded live-model full-chapters pass (met 2026-12-15: attempt 5 PASS in 89s, opencode/deepseek-v4.1-flash-free on the dummy project; single-model evidence, re-verify on other models).
- A browser suite rerun (required for v1 done; currently NOT met).

[^opencode-cli]: [OpenCode CLI documentation](https://opencode.ai/docs/cli/)
[^apache-2]: [Apache License, Version 2.0](https://www.apache.org/licenses/LICENSE-2.0)
