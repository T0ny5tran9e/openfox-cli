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
| `--output <path>` | Review IR destination. Without it, `review` prints the IR to stdout and writes no file and no sidecar |

- The written document carries the local identity defaults from `docs/spec.md` Section 5: empty repository owner, name `local`, repository ID `0`, pull request number `0`, empty pull request URL.
- Invalid agent output fails validation (exit `4`) and writes no successful review.
- An empty diff produces a deterministic empty review and makes no agent call.
- When the review is written to a file, the diff snapshot is also written to `diff.json` next to that file (a regenerable cache, see the `render` section). stdout-only review output writes no sidecar. A sidecar write failure is exit `5`. By contrast, `chapters` and `chapter` default to `.openfox/review.json` plus the sibling `diff.json`.
- A degraded-quality review exits `6` after its outputs are written. With file output, `--json` carries the standard outcome keys plus the full `quality` report with `"error": "degraded_quality"`; stdout `review` with `--json` emits the IR itself as the single JSON object (no outcome keys) and still exits `6`.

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

- With `--json`, stdout is one JSON object with `base_sha`, `head_sha`, and a `files` list. Each file object carries `path`, `previous_path`, `status`, `additions`, `deletions`, `binary`, and `ignored`. The `ignored` boolean marks files matched by the default-ignore patterns layered under the repo-root `.openfoxignore` (see `docs/spec.md`).
- Without `--json`, the same information prints as human-readable text, with ` (ignored)` appended to an ignored file line and ` (binary)` to a binary file line.
- A bad ref or a non-Git project is a Git failure (exit `5`).

## 🎨 `openfox render`

Renders a validated review document to one offline HTML file, or — with `--format md` — to a GitHub-flavored markdown file built from the same run-data document (frontmatter, overview, chapters, findings, files table, and one `diff` block per file; see `docs/md-export-experiment.md`).

```bash
openfox render --input .openfox/review.json --output .openfox/review.html
openfox render --input .openfox/review.json --output .openfox/review.html --diff .openfox/diff.json
openfox render --input .openfox/review.json --output .openfox/review.html --project ./p
openfox render --input .openfox/review.json --output .openfox/review.md --format md
```

| Flag | Meaning |
|---|---|
| `--input <path>` | Review IR JSON to render. Required |
| `--output <path>` | Destination file (HTML or markdown, per `--format`). Required |
| `--format <html\|md>` | Output format. Default: `html` |
| `--diff <path>` | Explicit diff snapshot JSON (a `diff.json` sidecar) to embed. Takes precedence over the sibling sidecar and `--project`. Read, parse, or SHA mismatch failures are exit `5` |
| `--project <path>` | Repository worktree to re-acquire the diff from, by the review base and head SHAs, when no diff file resolves. Alias: `--repo` |

- The HTML output file is self-contained: CSS, JavaScript, and assets are inlined, and the page makes no network calls. The markdown output is a single plain-text file with no external references.
- Credential-shaped input is refused before any bytes are written (exit `9`).
- Rendering an invalid document fails validation (exit `4`) and writes nothing.
- Diff resolution order is `--diff`, then a sibling `diff.json` next to `--input` whose base and head SHAs match the review, then `--project` re-acquisition by the review SHAs, then no diff. A corrupt, stale, or mismatched sibling sidecar falls through silently, a failed `--project` re-acquisition falls through to a no-diff render, and only an explicit `--diff` failure is an error (exit `5`). The resolved diff, when any, is embedded in the HTML and is the source of truth; the sidecar is only a cache.
- A degraded-quality review (`quality.status` of `degraded`) still writes the HTML file, then exits `6` with a warning on stderr in human mode. In `--json` mode the single outcome object carries the standard outcome keys plus the full `quality` report, with `"error": "degraded_quality"`.

## 🧪 `openfox prep`

Writes the deterministic prep artifact for a diff scope: the canonical text the agent (Mode A) or provider (Mode B) authors chapters against. Prints only the artifact path on stdout.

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
| `--instructions <text>` | Extra instructions appended last (max 1000 chars) |
| `--out <path>` | Artifact path. Default: `<repo>/.openfox/prep/<scope-hash>.txt` |

- The artifact lists `STATS` (all files, pre-filter), `COMMIT MESSAGES`, `IGNORED FILES` (inventoried paths whose hunks are withheld), and `HUNKS` in dual-number format (`old new |content`, blank column for the missing side) with `filePath`/`oldStart` headers carrying per-file `+A/-D` counts (ADR-0016) — line numbers and counts are copied from it, never counted or scripted. Header grammar is `=== File: <path> (<status>) +A/-D | filePath: "<path>", oldStart: <N> ===`; binary files emit the same header (`+0/-0` when numstat reports `-`) plus a `[binary]` line. BREAKING for external parsers anchored on Stage's count-free header shape.
- Scope semantics mirror openfox: committed diffs run from the merge-base (an explicit `--head` forces committed even on a dirty tree under `auto`); `work` diffs the whole worktree against the merge-base including untracked files (synthesized from `/dev/null`, skipped past a 50 MiB aggregate cap); `staged` is index-vs-HEAD; `unstaged` is worktree-vs-index.
- Record the exact scope arguments and pass them unchanged to `openfox show`; do not modify the working tree between `prep` and `show`.
- Git failures exit `5`; over-long instructions exit `2`.

## 🎬 `openfox show`

Validates agent-authored chapters against an independently recomputed scope, stores the run in SQLite, and exports the single-file HTML.

```bash
openfox show .openfox/agent-output.json --repo ./p --scope committed --base main --head HEAD
openfox show .openfox/agent-output.json            # committed pair from the IR SHAs
openfox show .openfox/agent-output.json --no-export
```

| Flag | Meaning |
|---|---|
| `<chapters>` | Agent-output Review IR JSON (positional). Required |
| `--repo <path>` | Repository worktree. Default: current directory |
| `--scope`, `--base`, `--head` | Scope to recompute; repeat the exact `prep` scope |
| `--export <path>` | HTML export path. Default: `<repo>/.openfox/review.html` |
| `--no-export` | Store only; skip the HTML export |

- Coverage is hard: every non-ignored hunk must be referenced by exactly one chapter `hunk_refs` entry. Missing, extra, or duplicate hunks fail with exit `4`, listing each offending `filePath`/`oldStart`; nothing is stored and any prior export is untouched. Malformed or mis-shaped JSON — including `chapters`/`files`/`findings`/`quality` nested inside `summary` — fails the same exit-`4` schema class with the nesting mistake named in the message (ADR-0021). The chapter id `chapter-other-changes` is reserved — `show` synthesizes that chapter for ignored and zero-hunk files listed in `file_paths`. Files already listed in an authored Other chapter are listed again in the synthetic chapter (its file list is snapshot-derived). Authored `files[]` counts/status are advisory: `show` overwrites the inventory from the recomputed snapshot before storing/exporting (ADR-0016; the overwrite is silent — show stdout carries no files/overwritten key).
- Quality floor: after sanitize, a substantive authored chapter (at least 20 changed lines across non-ignored files, or at least 3 non-ignored files) with neither a linked finding nor a surviving key change forces `degraded` quality and exit `6` (outputs still written); a `checked_clear` note alone does not satisfy the floor (ADR-0015).
- Key-change line refs outside their chapter's hunks are dropped, and a key change left with no surviving refs is dropped whole (counts are reported). Literal `\n` sequences in prologue fields, chapter summaries, and key-change content are unescaped outside inline code spans (fenced blocks included); findings, titles, and risk text are not unescaped.
- The run (scope triple, prologue, chapters, key changes, findings, file inventory — never the diff) is stored in `<repo>/.openfox/openfox.sqlite` with hashed external ids; re-showing the same scope replaces the run and preserves reviewer view state for surviving ids. Gitignore `.openfox/` so the database is never committed.
- The exported HTML embeds the run-data (per-chapter `fileViews` via intermediate reconstruction when file contents are available, chapter-hunk filtering otherwise; mermaid sources) in the canonical template. Before writing it, `show` validates the document structurally (no leftover injection tokens, exactly one parseable run-data block with the top-level keys the template consumes and no raw `</script` breakout, one exact app mount, terminated document) and exits `1` naming every problem it detects instead of writing a broken export, leaving any prior export untouched; `--no-export` skips this. A degraded-quality review still stores and exports (unless validation fails), then exits `6`. An export/render failure after the store write exits `1` with the run already stored. Note `show` does not re-check agent identity stamps, file inventory, or finding locations against the recomputed scope (Mode B pipeline checks), and otherwise trusts the authored `quality` value apart from the floor override above; all working-tree kinds share one `workingTree:` scope key and replace each other on re-show.

## 📡 `openfox serve`

Serves a stored run over loopback HTTP, recomputing diffs and file contents per request so working-tree scopes always reflect disk.

```bash
openfox serve --repo ./p                 # latest run at the printed URL
openfox serve --repo ./p --port 0 --run committed:<base>:<head>:<merge-base>
```

| Flag | Meaning |
|---|---|
| `--repo <path>` | Repository worktree holding `.openfox/openfox.sqlite` |
| `--port <n>` | Loopback port (0 = ephemeral; URL printed on stdout) |
| `--run <scope_key>` | Run served at `/`. Default: latest stored run |

- Routes: `GET /` and `GET /runs/<scope_key>` (single-file HTML), `GET /api/runs/<scope_key>/chapters` (run-data JSON), `GET /api/runs/<scope_key>/diff.patch` (`patch` + `fileContents`), and `POST /api/runs/<scope_key>/view-state` (replaces reviewer view state; unknown chapter or key-change ids are rejected with `400`).
- Startup prints the served URL, then two hint lines for the served run: `chapters: <base>/runs/<scope_key>` (the chapters page) and `api chapters: <base>/api/runs/<scope_key>/chapters` (its run-data JSON). With no run stored, the hint lines are replaced by one no-runs line (no runs stored yet, directing the operator to run `openfox show` first). The scope key in hint URLs is percent-encoded, and hint lines print in human mode only (JSON mode prints only the JSON outcome). With an explicit `--run <key>`, hints print for that key even if it is not stored.
- The server binds `127.0.0.1` only and runs until interrupted. No network beyond loopback is used. Store-open and bind failures exit `1`. A missing run returns `500` on GET routes and `404` on POST view-state. View-state POST replaces all three sets (omitted fields clear) and validates chapter/key-change ids (`400` on unknown ids); file paths are not validated.

```mermaid
flowchart LR
    accTitle: OpenFox stage pipeline
    accDescr: Prep writes a deterministic artifact, the agent authors chapters against it, and show validates coverage before storing the run in SQLite and exporting one HTML file; serve recomputes diffs per request
    prep[openfox prep] --> artifact[prep artifact]
    artifact --> author[agent authors chapters]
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
| `--dry-run` | Validate and report the planned files, write nothing, exit `0` |

- Artifact mapping, project scope: `opencode` installs commands `openfox-partition.md` and `openfox-resolve.md` at `.opencode/commands/`; `claude-code` installs the skill at `.claude/skills/openfox-review/SKILL.md`; `pi` installs the skill at `.agents/skills/openfox-review/SKILL.md`; `cursor` installs the rule at `.cursor/rules/openfox-review.mdc`.
- Artifact mapping, global scope: `opencode` installs the same two commands at `~/.config/opencode/commands/`; `claude-code` at `~/.claude/skills/openfox-review/SKILL.md`; `pi` at `~/.agents/skills/openfox-review/SKILL.md`; `cursor` at `~/.cursor/rules/openfox-review.mdc`. The opencode global path honors `XDG_CONFIG_HOME` when set, else `~/.config`.
- Preflight: if ANY target exists and `--force` is absent, the command refuses BEFORE writing anything, exit `1`, with the message `refusing to overwrite existing '<path>' (pass --force)`.
- Exit mapping: unknown agent, unknown skill, or global scope with `HOME` unset exits `2` (`invalid_args`); an existing target without `--force` exits `1` as above; a write failure exits `1`; `--dry-run` exits `0` and writes nothing.
- With `--json`, stdout is one object: `{status,code,error,message,agent,scope,skill,dry_run,installed:[{target,source,bytes,action}]}`.
- The install set is not the review adapter set: installing an artifact for claude-code, pi, or cursor claims no review adapter for them. Only opencode is a claimed review contract in v1.

## 📤 Exit codes

| Code | Meaning |
|---|---|
| `0` | Success |
| `1` | General failure, including agent failure |
| `2` | Argument or configuration error |
| `3` | Provider failure |
| `4` | Schema validation failure |
| `5` | Git or diff failure |
| `6` | Degraded quality: outputs are written, and the review carries `quality.status` of `degraded` with warnings |
| `8` | Stale feedback: wrong generation or head SHA |
| `9` | Security refusal, such as credential-shaped render input |

Exit `6` is reported after outputs are written, so a degraded `review`, `chapters`, `show`, or `render` run still produces its files (stdout `review` produces the IR on stdout instead of a file). For file-output `review`/`chapters` and degraded `render`, `--json` carries the full `quality` report alongside the standard status, code, error (`degraded_quality`), and message keys; stdout `review` with `--json` instead emits the IR itself as the single JSON object, with no outcome keys, and still exits `6`.

Degraded `show` `--json` carries the same keys plus `quality`, `scope_key`, `chapters`, `dropped_refs`, `dropped_key_changes`, `dropped_ref_details`, `synthetic_other`, `export`, and `store`. Successful (exit `0`) `show` `--json` also carries `dropped_ref_details`. Each entry of `dropped_ref_details` names one dropped line ref as `{chapter_id, key_change, file_path, side, start_line, end_line, reason, valid_ranges}`, where `side` is `additions` or `deletions`, `reason` is `invalid_range`, `out_of_hunk`, or `duplicate`, and `valid_ranges` are the sorted `lo-hi` spans for that file and side in the chapter (empty when the chapter has no such span); the array length equals `dropped_refs` and is empty when nothing was dropped. The detail is outcome-only — it is never stored. Human `show` output appends one `dropped_ref chapter=<id> file=<path> side=<side> <start>-<end> reason=<r> valid=<lo-hi,...>` line per dropped ref after the unchanged first line (key-change text appears in JSON only).

There are no deployment or hosted API exit codes in v1, because those features are out of scope. See `docs/spec.md` Section 3.

[^opencode-cli]: [OpenCode CLI documentation](https://opencode.ai/docs/cli/)
