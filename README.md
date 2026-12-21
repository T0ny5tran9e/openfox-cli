# OpenFox

OpenFox is a local-first Rust tool for chapter-based code review. It turns a local Git diff into a validated review document and renders it as one self-contained offline HTML file. Files and processes stay local (model inference goes to your configured provider unless local model); it writes local files and exits. There is no hosted service and no pull request automation; the only database is the local SQLite store under `.openfox/` written by `openfox show`.

> **Status: v1-beta (not done).** Live-model full chapters run recorded PASS on attempt 5 (single flash model, dummy project; 4 earlier attempts failed differently - see acceptance ledger in `docs/acceptance-checklist.md`).
> Guided-review refinement (Review IR v2, quality tiers, embedded diff viewer) landed with cargo and browser suites green (2026-12-15). Mode A in-session execution unverified; online scans NOT RUN; live-model guided run not yet re-verified.

OpenFox is licensed under Apache-2.0[^apache-2].

## 🚀 Quickstart

Build and check your setup:

```bash
cargo build --workspace
cargo run -p openfox-cli --bin openfox -- --help
cargo run -p openfox-cli --bin openfox -- doctor
```

Plan chapters for a project with the installed OpenCode agent:

```bash
openfox chapters --opencode ./project
```

The explicit long form does the same thing:

```bash
openfox chapters --agent opencode --project ./p
```

Run a full review, then render it:

```bash
openfox review --project ./p --base main --head HEAD --output .openfox/review.json
openfox render --input .openfox/review.json --output .openfox/review.html
```

Inspect feedback without applying it:

```bash
openfox feedback inspect --input .openfox/feedback.json
openfox feedback validate --input .openfox/feedback.json --json
```

## 🧭 Two modes

- **Mode A, agent-native.** You are already inside an OpenCode session in the project. Copy integrations/opencode/commands/openfox-partition.md and openfox-resolve.md into your project's .opencode/commands/, then run /openfox-partition <chapter-id-or-scope> (arguments arrive via $ARGUMENTS). No nested process starts, and the surrounding agent writes the chapter content in the current session. The command instructs the agent to run `openfox prep`, author chapters against the prep artifact, and hand them to `openfox show`, which validates coverage, stores the run in SQLite, and exports `.openfox/review.html`. For one chapter, openfox-partition writes agent output containing exactly the scoped chapter.
- **Mode B, standalone CLI.** You run the `openfox` binary directly. When a review needs an agent, OpenFox starts the installed OpenCode CLI as a child process under the pinned contract in the agent integration doc[^agent-integration].

Mode A in-session execution is operator-verified; its machine validation is `openfox show` (coverage hard, floor degraded-override). Mode B validates through the full review pipeline.

## ⌨️ Commands

| Command | What it does |
|---|---|
| `openfox chapters --opencode ./project` | Plan chapters for a diff with OpenCode |
| `openfox chapters --agent opencode --project ./p` | Same plan, spelled out in full |
| `openfox chapter --id x` | Generate one chapter by its stable ID |
| `openfox review` | Diff to validated Review IR JSON on stdout, or to `--output <path>` plus a sibling `diff.json` |
| `openfox diff --project --base --head --json` | Print the diff inventory as JSON, no agent call |
| `openfox render --input .openfox/review.json --output .openfox/review.html` | Render one offline HTML file (or `--format md` for GitHub-flavored markdown), embedding the diff when resolvable via `--diff`, a sibling `diff.json`, or `--project` |
| `openfox feedback inspect` | Show what a feedback file targets |
| `openfox feedback validate` | Check schema, generation, and head SHA |
| `openfox doctor` | Report local readiness, install nothing |
| `openfox install opencode --scope project` | Copy the shipped agent artifact for one agent into the project or global agent home |
| Global `--json` | Every command can emit one JSON object on stdout |

The full flag list lives in the CLI reference[^cli-reference].

```mermaid
flowchart LR
    accTitle: OpenFox v1 local pipeline
    accDescr: A local Git diff is split into chapters, reviewed by an agent, validated into Review IR, rendered to one offline HTML file, and amended by local feedback files

    diff[Local Git diff] --> chapters[Chapter plan]
    chapters --> agent[Agent review content]
    agent --> ir[Validated Review IR]
    ir --> html[Offline HTML file]
    feedback[Local feedback file] --> agent
```

## 🤖 Agent setup

Mode B uses the installed OpenCode CLI, pinned at v1.19.6 behavior[^opencode-cli]: `opencode run --format json`, prompt on stdin, `--model` optional, project as the working directory, NDJSON output. OpenFox never builds a shell string, never picks a model you did not name, and never falls back silently. If the agent call fails, the command fails with a structured error. Files/processes are local; model inference goes to your OpenCode-configured provider, which receives the prompt including diff text, unless you configure a local model.

Mode A needs the command files copied into `.opencode/commands/` as described under Two modes, plus the OpenCode session you are already in. Use `openfox install opencode --scope project` as the copy mechanism.

Other agent CLIs are not claimed in v1. --agent also accepts claude-code/pi/direct, unsupported in v1 (may break); the only supported contract is opencode. claude-code, pi, and cursor artifacts are installable via `openfox install`, but their review adapters remain unclaimed. They follow the **same trait, later**, once their own contract is pinned and tested.

## 🚫 What v1 does not do

- No hosted publishing, including Surge or any other static host.
- No GitHub pull request automation and no GitHub API tokens.
- No automatic commit, push, or merge.
- No global config installs, except explicit `openfox install --scope global`, which writes only the named agent's artifact paths. OpenFox writes inside your project and nowhere else by default.
- No required direct LLM API. Your agent CLI and its own auth handle the model side.
- No hosted database and no server process beyond the operator-started loopback `openfox serve`. State lives in `.openfox/` (JSON files plus the `openfox.sqlite` run store).

## 📚 Documentation

The specification[^spec] governs v1 behavior. Architecture[^architecture] maps the nine crates. Decisions[^decisions] records why local-first won. Testing[^testing] lists the checks that prove a build.

[^spec]: [OpenFox v1 specification](docs/spec.md)
[^architecture]: [OpenFox architecture](docs/architecture.md)
[^decisions]: [OpenFox decision records](docs/decisions.md)
[^agent-integration]: [Agent integration](docs/agent-integration.md)
[^cli-reference]: [CLI reference](docs/cli-reference.md)
[^testing]: [Testing](docs/testing.md)
[^opencode-cli]: [OpenCode CLI documentation](https://opencode.ai/docs/cli/)
[^apache-2]: [Apache License, Version 2.0](https://www.apache.org/licenses/LICENSE-2.0)
