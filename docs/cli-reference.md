# CLI reference

The `openfox` binary is the standalone Mode B interface defined in `docs/spec.md`. Every command is non-interactive, reads and writes local files only, and accepts the global `--json` flag. Exit codes are defined in the specification and repeated at the end of this reference.

## 🌐 Global options

- `--json` may appear on any command. With `--json`, stdout carries exactly one JSON object and all diagnostics go to stderr. Without `--json`, output is plain text for a human reader.
- `--help` prints usage for the binary or for one command. `--version` prints the OpenFox version. Neither touches the project.
- Project paths resolve against the current directory. A relative `--project` is made absolute before any child process starts, so the agent working directory is never ambiguous. See `docs/agent-integration.md`.
- No command prompts. A missing required value is an argument error (exit `2`), never a question.
- Provider timeout and output cap defaults are 600s and 2,000,000 bytes. There is no `--timeout` flag; set `OPENFOX_LLM_TIMEOUT_SECONDS` or the `timeout_seconds` key in `.openfox/config.toml`.

## 🗂 `openfox chapters`

Plans the chapters for a diff without generating review prose.

```bash
openfox chapters --opencode ./project
openfox chapters --agent opencode --project ./p
```

| Flag | Meaning |
|---|---|
| `--opencode <path>` | Plan with the OpenCode agent, using `<path>` as the project. Short form for the explicit agent spelling below |
| `--agent <name>` | --agent also accepts claude-code, pi, and direct from the earlier design; they are unsupported and unclaimed in v1 (may break); the only supported contract is opencode |
| `--project <path>` | Project directory to review. Defaults to the current directory |
| `--base <ref>` | Base Git ref for the diff |
| `--head <ref>` | Head Git ref for the diff |

- Output is the chapter plan: stable chapter IDs, titles, summaries, and the file paths assigned to each chapter.
- Planning writes the plan to local state under `.openfox/` so `openfox chapter --id x` and `openfox review` can reuse it.
- A `--agent` value outside `opencode`, `claude-code`, `pi`, `direct` is an argument error (exit `2`). OpenFox never substitutes a different agent silently.
- With `--json`, the plan is one JSON object on stdout.

## 📖 `openfox chapter`

Generates one chapter from the current plan.

```bash
openfox chapter --id x
```

| Flag | Meaning |
|---|---|
| `--id <id>` | Stable chapter ID from `openfox chapters`. Required |
| `--project <path>` | Project directory. Defaults to the current directory |
| `--output <path>` | Where to write the chapter content. Defaults to local state under `.openfox/` |

- An unknown `--id` fails. The command never guesses the nearest chapter.
- Mode A equivalent: `/openfox-partition` inside a current OpenCode session generates the same chapter content with no nested process.
- With `--json`, the chapter content is wrapped in one JSON object on stdout.

## 🔍 `openfox review`

Runs the full pipeline: diff snapshot, chapter plan, agent review content, validation, Review IR output.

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
| `--output <path>` | Review IR destination. Defaults to `.openfox/review.json` |

- The written document carries the local identity defaults from `docs/spec.md` Section 5: empty repository owner, name `local`, repository ID `0`, pull request number `0`, empty pull request URL.
- Invalid agent output fails validation (exit `4`) and writes no successful review.
- An empty diff produces a deterministic empty review and makes no agent call.

## 🧾 `openfox diff`

Prints the diff snapshot the pipeline would use. Never calls an agent.

```bash
openfox diff --project ./p --base main --head HEAD --json
openfox diff --project ./p --base main --head HEAD
```

| Flag | Meaning |
|---|---|
| `--project <path>` | Project directory to diff |
| `--base <ref>` | Base Git ref |
| `--head <ref>` | Head Git ref |
| `--json` | Emit the inventory and patch data as one JSON object |

- With `--json`, stdout is one JSON object with the changed file inventory (path, status, additions, deletions) and the patch data.
- Without `--json`, the same information prints as human-readable text.
- A bad ref or a non-Git project is a Git failure (exit `5`).

## 🎨 `openfox render`

Renders a validated review document to one offline HTML file.

```bash
openfox render --input .openfox/review.json --output .openfox/review.html
```

| Flag | Meaning |
|---|---|
| `--input <path>` | Review IR JSON to render. Required |
| `--output <path>` | HTML destination. Required |

- The output file is self-contained: CSS, JavaScript, and assets are inlined, and the page makes no network calls.
- Credential-shaped input is refused before any bytes are written (exit `9`).
- Rendering an invalid document fails validation (exit `4`) and writes nothing.

## 💬 `openfox feedback inspect`

Shows what a feedback file targets, without applying it.

```bash
openfox feedback inspect --input .openfox/feedback.json
```

| Flag | Meaning |
|---|---|
| `--input <path>` | Feedback JSON file to inspect. Required |

- Output lists each feedback entry: kind, target file and lines, finding ID where present, and body text.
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
| `--json` | Emit the verdict as one JSON object |

- Schema failures exit `4`. Stale feedback (wrong generation or head SHA) exits `8`.
- Local identity follows the zeroed defaults: repository ID `0`, pull request number `0` are valid locally and are not, by themselves, a failure.
- A passing validation means the file may be passed to `openfox review --feedback`. Validation itself applies nothing.

## 🩺 `openfox doctor`

Reports local readiness. Installs nothing, edits nothing, downloads nothing.

```bash
openfox doctor
openfox doctor --json
```

- Reports the Rust toolchain, Git availability, the `opencode` binary location and probed version against the pinned v1.19.6 behavior[^opencode-cli], and the effective agent timeout and output cap.
- Missing optional tools are findings in the report. Absence is reported, never hidden and never auto-fixed.
- With `--json`, the report is one JSON object on stdout.

## 📤 Exit codes

| Code | Meaning |
|---|---|
| `0` | Success |
| `1` | General failure, including agent failure |
| `2` | Argument or configuration error |
| `4` | Schema validation failure |
| `5` | Git or diff failure |
| `8` | Stale feedback: wrong generation or head SHA |
| `9` | Security refusal, such as credential-shaped render input |

There are no deployment or hosted API exit codes in v1, because those features are out of scope. See `docs/spec.md` Section 3.

[^opencode-cli]: [OpenCode CLI documentation](https://opencode.ai/docs/cli/)
