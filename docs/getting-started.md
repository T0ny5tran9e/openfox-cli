# Getting started

OpenFox turns a local Git diff into a schema-validated code review and renders it as one self-contained offline HTML file. This page gets you from a clean checkout to that first report. Command flags and exit codes live in the [CLI reference](cli-reference.md). When something fails, start with [Troubleshooting](troubleshooting.md).

## 🧰 Prerequisites

You need three things on your machine:

- **Git.** OpenFox reads diffs with the `git` subprocess. `openfox doctor` reports whether `git` is on `PATH`.
- **Rust 1.89 via rustup.** Install Rust with [rustup](https://www.rust-lang.org/tools/install). The pin lives in `rust-toolchain.toml` at the repo root (`channel = "1.89"`), and rustup selects that toolchain automatically inside the repo.
- **An agent CLI.** The `opencode` CLI is the only claimed review contract in v1, pinned in [Agent integration](agent-integration.md). The `claude-code`, `pi`, and `direct` adapters are present in the code and accepted as `--agent` names, but they are unclaimed in v1 and may break. Do not plan a first run around them.

You also need any browser to open the rendered report. The report is one offline file and makes no network calls.

## 🔨 Build

```bash
cargo build --workspace
```

That builds the `openfox` binary at `target/debug/openfox`. Put that directory on your `PATH`, or run the binary with `cargo run -p openfox-cli --bin openfox -- <args>` while you work in the repo. The examples below use plain `openfox`.

## 🩺 Check your setup with doctor

```bash
openfox doctor
openfox doctor --json --repo .
```

`doctor` probes reality and installs nothing. It reports Git availability, the `opencode`, `pi`, and `claude` binaries with probed versions (for `opencode`, also whether `--format json` is supported, with no pinned-version comparison), and config provider and model validity for the selected project. Absent tools are findings in the report, and `doctor` still exits `0`. The `--json` shape is payload-specific: a `config` object plus a `tools` list. See the doctor section in the [CLI reference](cli-reference.md) and [Agent integration](agent-integration.md).

## ⚙️ Configure a provider

Agent-backed commands need a provider. `OPENFOX_LLM_PROVIDER` is required and has no default. A model is required only for `direct` and `pi`. For `opencode` (and `claude-code`), OpenCode owns model selection when no model is set, so OpenFox passes no `--model` flag and invents no model name.

```bash
export OPENFOX_LLM_PROVIDER=<provider>
export OPENFOX_LLM_MODEL=<model>
openfox doctor
```

Set the model line only for `direct` and `pi`.

Resolution is per field, in this order: explicit flag, then `OPENFOX_LLM_*` environment variable, then project `.openfox/config.toml`, then user config, then built-in defaults. The defaults cover only the timeout (600s), the output cap (2,000,000 bytes), and the fallback switch. OpenFox reads config files and never writes them.

The full environment list:

| Variable | Meaning |
|---|---|
| `OPENFOX_LLM_PROVIDER` | Provider name. Required, no default. |
| `OPENFOX_LLM_MODEL` | Model ID. Required only for `direct` and `pi`. |
| `OPENFOX_LLM_BASE_URL` | API base URL for the direct provider. |
| `OPENFOX_LLM_API_KEY_ENV` | Name of the environment variable that holds the API key, never the key itself. |
| `OPENFOX_LLM_TIMEOUT_SECONDS` | Provider timeout in seconds. Default `600`. |
| `OPENFOX_LLM_MAX_OUTPUT_BYTES` | Provider output cap in bytes. Default `2000000`. |
| `OPENFOX_LLM_FALLBACK_ENABLED` | Explicit fallback switch, `true` or `false` only. |
| `OPENFOX_LLM_FALLBACK_PROVIDERS` | Fallback providers, comma-separated. Only used when fallback is enabled. |

Full contract: [Provider contract](provider-contract.md) and the configuration notes in the [CLI reference](cli-reference.md). Run `openfox provider list` to see configured providers and `openfox provider check <provider>` to probe one.

## 🚀 Your first review

Work from the root of the project you want reviewed. The default base is `HEAD~1`, so these steps assume the project has at least two commits. See [Troubleshooting](troubleshooting.md) if it has only one.

1. **Inspect the diff. No agent runs.**

   ```bash
   openfox diff --repo . --base HEAD~1 --head HEAD --json
   ```

   With `--json`, stdout is one JSON object with the changed-file inventory. This is the same diff snapshot the review pipeline would use.

2. **Run a segment-based review.** This calls your configured agent, validates the output, and writes the review.

   ```bash
   openfox segments --opencode .
   ```

   `--opencode` is shorthand for `--agent opencode`, and the project is the positional argument (or `--repo`/`--project`). Output lands at `<project>/.openfox/review.json`, here `.openfox/review.json`, plus a sibling `diff.json` sidecar. If the output file already exists, the command refuses unless you pass `--force`.

3. **Render the report.**

   ```bash
   openfox render --input .openfox/review.json --output .openfox/review.html
   ```

   `render` embeds the diff when it can resolve one, in this order: an explicit `--diff` file, a sibling `diff.json` next to `--input` whose SHAs match the review, then `--project` re-acquisition by the review SHAs. See the render section in the [CLI reference](cli-reference.md).

4. **Open the report in your browser.** `.openfox/review.html` is a single offline file with CSS and JavaScript inlined. It makes no network calls, and you can move or share the file as-is.

5. **Check feedback once the page exports it.** After you export feedback from the page (see [Feedback workflow](feedback-workflow.md)), inspect and validate the file locally:

   ```bash
   openfox feedback inspect --input .openfox/feedback.json
   openfox feedback validate --input .openfox/feedback.json --json
   ```

   Neither command applies anything. They show what the file targets and check it against the schema.

## 🧭 Mode A, agent-native (optional)

If you are already inside an OpenCode session in the project, you can run Mode A instead of spawning a nested `opencode run` process. Install the shipped commands first:

```bash
openfox install opencode
```

That copies `openfox-partition.md` and `openfox-resolve.md` from `integrations/opencode/commands/` into the project's `.opencode/commands/` (project scope is the default). Then run `/openfox-partition <segment-id-or-scope>` in your session. `openfox prep` fixes the scope, and `openfox show` validates the authored segments, stores the run, and exports HTML. No nested process starts.

One caveat on that validation: `show` enforces segment coverage hard, but it does not re-check agent identity stamps or finding locations against the recomputed scope, and it trusts the authored `quality` value apart from the quality floor. The file inventory itself is overwritten from the recomputed snapshot. Details live in [Agent integration](agent-integration.md), [Architecture](architecture.md), and the `show` section of the [CLI reference](cli-reference.md).

Installing an artifact for another agent claims no review adapter for it. Only `opencode` is a claimed review contract in v1.

## 📁 Where outputs land

State lives in the target project's `.openfox/` directory:

| Path | What it is |
|---|---|
| `.openfox/review.json` | Validated Review IR written by `segments` (and by `review --output`). With `./project` as the project argument, this is `./project/.openfox/review.json`. |
| `.openfox/diff.json` | Diff snapshot sidecar written next to the review file. It is a regenerable cache that `render` can embed. Stdout-only `review` writes no sidecar. |
| `.openfox/review.html` | The single-file offline report written by `render` (or by `show` at its default export path). |
| `.openfox/openfox.sqlite` | SQLite run store written by `show` for stored runs. Gitignore `.openfox/` so the database is never committed. |
| `.openfox/feedback.json` | Feedback exported from the rendered page in your browser. The page produces the file; you save it under this path for the CLI steps above. |

## ➡️ Next steps

- [Feedback workflow](feedback-workflow.md) covers capture, export, validation, and the two ways to use a feedback file.
- [Troubleshooting](troubleshooting.md) starts from `doctor` and matches failures to exit codes.
- [Security](security.md) is the short operator summary. The canonical register is the [threat model](threat-model.md).
- [CLI reference](cli-reference.md) is the full flag and exit-code reference.
