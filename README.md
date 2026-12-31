# OpenFox

<p align="center"><img src="crates/openfox-render/assets/openfox.png" alt="OpenFox" width="160"></p>

[![License](https://img.shields.io/github/license/T0ny5tran9e/openfox-cli.svg)](./LICENSE)
[![Rust](https://img.shields.io/badge/rust-1.89%2B-dea584?logo=rust&logoColor=white)](https://www.rust-lang.org/tools/install)

OpenFox is a local-first AI code review CLI. It takes a local Git diff, gets a structured, schema-validated review from your configured agent provider, and renders it as a single-file offline HTML report. Readers answer inside that report and export a feedback file, which you fold into a follow-up review or submit to GitHub with the CLI.

The hosted surface is opt-in only (`github` commands, Surge deploys). The local pipeline needs no GitHub or hosting token and makes no network calls by default, with two exceptions: the `direct` provider makes an HTTP call to its configured base URL, and subprocess agents such as opencode may use the network for inference under your own agent setup.

```mermaid
flowchart LR
    accTitle: OpenFox local pipeline
    accDescr: A local Git diff is split into segments, reviewed by an agent provider, validated into Review IR, rendered to one offline file, and amended by local feedback files

    diff[Local Git diff] --> segments[Segment plan]
    segments --> agent[Agent provider]
    agent --> ir[Validated Review IR]
    ir --> html[Offline HTML or markdown]
    feedback[Local feedback file] --> agent
```

## Features and maturity

| Status | Surface | Notes |
|---|---|---|
| Available | Local review from a Git diff (`segments`, `review`, `segment`) | opencode is the claimed v1 agent path |
| Available | Single-file offline HTML report (`render`), markdown too | One file you can open or share, no server needed |
| Available | Feedback capture and export from the report | Exported as a local `feedback.json` file |
| Available | CLI GitHub submission (`feedback submit`, `github ...`) | Opt-in, needs `GITHUB_TOKEN` |
| Planned | Hosted one-click submission from the report page | Does not exist; the hosted page is static |
| Planned | `capabilities` command | Does not exist yet |
| Present but unclaimed | claude-code, pi, and direct adapters | Adapters exist in code, but only opencode is claimed and verified for v1; the others may break |

## Quickstart

Build, then check your setup and look at a diff before any agent runs:

```bash
cargo build --workspace
cargo run -p openfox-cli --bin openfox -- doctor
cargo run -p openfox-cli --bin openfox -- diff --repo . --base HEAD~1 --head HEAD --json
```

`doctor` probes provider config, agent CLIs, and git on this machine and installs nothing. `diff` prints human-readable lines by default; the `--json` above is what switches it to machine-readable output. A provider must be configured before any agent-backed command works, see [Configuration](#configuration) or the [getting started guide](docs/getting-started.md).

Run a full review and render the report:

```bash
openfox segments --opencode ./project
openfox render --input ./project/.openfox/review.json --output .openfox/review.html
```

`segments` writes `<project>/.openfox/review.json`. Open `.openfox/review.html` in a browser to read it. `render` embeds the diff when it can resolve one (explicit `--diff` file, a sibling `diff.json`, or `--project`), and `--format md` writes GitHub-flavored markdown instead of HTML.

## Example output

The rendered report contains:

- A summary of the change under review
- Findings with severities, tied to the files and lines they refer to
- Diff annotations next to the changed code
- A feedback panel where readers leave comments and export `feedback.json`

Render options (`--format md`, `--diff`, `--project`, `--host-html`) are covered in the [CLI reference](docs/cli-reference.md) render section.

## Common workflows

### Local review loop

1. Scope the change with `openfox diff` (no agent call).
2. Review it with `openfox segments --opencode ./project`.
3. Render with `openfox render`, open the HTML file, and read the report.
4. Export feedback from the report's feedback panel when you have comments.

### Feedback loop

```bash
openfox feedback validate --input .openfox/feedback.json --json
openfox feedback inspect --input .openfox/feedback.json
```

Plain `validate` checks the document against the schema. The expected mode (all of `--expected-review-id`, `--expected-head-sha`, `--repository-id`, and `--pull-request-number`) compares `review_id`, `head_sha`, `repository_id`, and `pull_request_number`. The document's `generation` and `next_generation` fields are always null, so no generation checking happens; don't rely on it.

Then pick one of two paths:

```bash
openfox review --feedback .openfox/feedback.json ./project
openfox feedback submit --repo owner/repository .openfox/feedback.json
```

`review --feedback` regenerates the review with the feedback attached as untrusted prompt context (parsed before any provider call). `feedback submit` posts each entry to GitHub as its own PR comment: stale-checked, inline-anchor-validated, ledger-backed, and opt-in (needs `GITHUB_TOKEN`). See the [feedback workflow guide](docs/feedback-workflow.md) and the [feedback contract](docs/feedback-contract.md).

### PR workflow (opt-in)

`openfox github repo|pr|comment|feedback` resolves repository and PR identity, fetches the PR diff, upserts the artifact comment, and fetches matching feedback from PR comments. All of it needs `GITHUB_TOKEN` and a network connection.

### Deploy publishing (opt-in)

`openfox deploy publish|teardown|reconcile` publishes the rendered review to Surge under a registry-tracked domain and upserts the PR comment.

To use a `.surge.sh` base (for example `openfox.surge.sh` only if you own it), claim the base first, then mint a wildcard token for it:

1. Pick a base `{wildcard}.surge.sh` you can own; it becomes `OPENFOX_SURGE_BASE_DOMAIN` (bare, no `*.`).
2. Run `surge login` as the account or org that will own it.
3. Claim the base itself by publishing a small directory to it:

```bash
mkdir -p claim-dir && printf '<h1>ok</h1>\n' > claim-dir/index.html
surge ./claim-dir {wildcard}.surge.sh
```

Publishing only a subdomain under it (e.g. `foo.{wildcard}.surge.sh`) does **not** unlock the wildcard — the base itself must be published and live under the same logged-in account.

4. Only then mint the wildcard token and copy the token shown once:

```bash
surge tokens add --domain '*.{wildcard}.surge.sh' -m 'openfox ci'
export OPENFOX_SURGE_BASE_DOMAIN={wildcard}.surge.sh
export SURGE_TOKEN=<token scoped to *.{wildcard}.surge.sh>
```

5. Verify with `surge {wildcard}.surge.sh status` (live and owned by you) and `surge whoami` / `surge tokens list` (shows the scoped token).

Troubleshooting: `Error - token scope must be limited to domains this account can publish` means the base was not yet claimed by this account — do step 3 and retry. If publishing the base itself says you lack permission, the name is taken; pick a different `{wildcard}`.

```bash
export OPENFOX_SURGE_BASE_DOMAIN=previews.example.com
export SURGE_TOKEN=<token scoped to *.previews.example.com>
export GITHUB_TOKEN=<token for the contents-API registry and PR comment>

openfox deploy publish --input review.html --review review.json --repo owner/repository --pr 42
```

- `deploy publish`, including `--dry-run`, requires `OPENFOX_SURGE_BASE_DOMAIN` from the environment only (no flag, no config file, no hardcoded default; missing or invalid exits `2`). Configure a namespace you own or control in Surge; for a `surge.sh` parent such as `openfox.surge.sh`, the same Surge account or org must own the parent first.
- The minted domain is `pr-{pr_number}-{deployment_id}-{repo_slug}.{OPENFOX_SURGE_BASE_DOMAIN}`. The slug is a public normalized label, shortened with `-r{repository_id}` only past the 63-character label budget. It authorizes nothing: the random 128-bit deployment ID carries domain uniqueness, and the registry's numeric repository ID is the authoritative identity.
- `SURGE_TOKEN` is required only for real `publish`/`teardown`/`reconcile` spawns, never for `--dry-run`, and it reaches the Surge child through the environment only, never argv. `render`/`show --host-html` instead accepts `SURGE_TOKEN` or a saved surge login (the `npx surge` fallback). No account password is ever used.
- `GITHUB_TOKEN` is required on production paths (contents-API registry, repository-id API fallback, PR comment), including a production `--dry-run`, which constructs the registry store before the dry-run branch. A tokenless dry-run works only through the local `--registry-file` seam with `--repository-id` (or an IR-stamped repository id).
- `teardown` and `reconcile` ignore `OPENFOX_SURGE_BASE_DOMAIN` and act only on exact persisted registry domains; legacy `pr-<n>-<32hex>.surge.sh` records remain valid.
- Keep the wildcard-scoped `SURGE_TOKEN` in the CI secret store of trusted deployment workflows only, never exposed to fork pull requests. Full contract: [CLI reference](docs/cli-reference.md).

## Agent integration

If you drive the CLI from a script or another agent, read this section and [AGENTS.md](AGENTS.md) before parsing anything. The pinned provider contract lives in [docs/agent-integration.md](docs/agent-integration.md).

- `--json` is **not** one uniform envelope. Most commands emit `{status, code, error, message, ...extras}`. `doctor`, `provider list`, and `provider check` (on success) emit payload-specific objects instead; read the fields they emit. Stdout-mode `review` (no `--output`) and `github feedback` (no `--output`) emit the raw document itself, with no outcome keys. Clap usage errors emit no JSON at all: they go to stderr with exit `2`.
- Exit codes: `0` success, `1` general failure, `2` argument or config error, `3` provider or agent failure, `4` schema failure, `5` git or diff failure, `6` degraded quality (outputs already written), `7` GitHub API failure, `8` stale (feedback, deploy, or GitHub identity mismatch), `9` security refusal.
- `--agent` accepts `opencode`, `claude-code`, `pi`, and `direct`, and adapters for all four exist in code. Only `opencode` is the claimed and verified v1 path; the other three are present but unclaimed and may break. Already inside an OpenCode session? The agent-native path (`prep`/`show`, with shipped commands under `integrations/opencode/commands/`) avoids a nested process entirely.
- The rendered report is a static file. It captures and exports feedback locally, but it cannot post to GitHub: submission is CLI-mediated only (`feedback submit`).

## Ops utilities (Task 25)

- `openfox review --preview` — zero-LLM preview (files + exclude reasons, `coverage_manifest`, `provider_calls: 0`).
- `openfox session list|show|compare|export` — stored-run ops over `.openfox/openfox.sqlite`.
- `--redact-config <path>` — regex redaction (`<<REDACTED>>`) pre-render/pre-output; exit 9 credential scan remains active.
- `[review] show_run_cost=true` — cost footer (model/calls/tokens/est USD), default off.
- Eval harness (nightly, never CI gate): `cargo test -p openfox-cli --test eval_benchmark -- --ignored`.

## Commands

Global `--json` is available on every command, with the shapes described under [Agent integration](#agent-integration). Full flag list: [CLI reference](docs/cli-reference.md).

| Command | What it does |
|---|---|
| `openfox segments [--opencode] [PROJECT]` | Segment-based review; writes `<project>/.openfox/review.json` |
| `openfox segment --id <ID> [PROJECT]` | Review containing one segment only |
| `openfox review [PROJECT]` | Diff to validated Review IR JSON on stdout, or `--output` path |
| `openfox diff` | Changed-file inventory (human lines by default, JSON with `--json`); no agent call |
| `openfox render --input <IR> --output <FILE>` | One offline HTML file (or `--format md`); embeds the diff when resolvable; `--host-html <domain>` also publishes to surge.sh (public URL; needs `SURGE_TOKEN` or a saved surge login) |
| `openfox prep` / `show` / `serve` | Deterministic prep artifact; validate, store, and export agent segments as HTML; serve a stored run over loopback HTTP |
| `openfox feedback inspect` / `validate` / `submit` | Show what a feedback file targets; check schema (expected mode compares review/head/repository/PR identity); post entries to GitHub as PR comments (opt-in, needs `GITHUB_TOKEN`) |
| `openfox provider list` / `check` | List known providers; probe one |
| `openfox doctor` | Report local readiness; installs nothing |
| `openfox install <AGENT>` | Copy shipped agent artifacts into project or global scope |
| `openfox github repo\|pr\|comment\|feedback` | Resolve repo/PR identity, fetch the PR diff, upsert the artifact comment, fetch matching feedback (opt-in; needs `GITHUB_TOKEN`) |
| `openfox deploy publish\|teardown\|reconcile` | Publish to Surge with registry and PR comment; tear down by registry identity; reconcile closed-PR deployments (opt-in; see [Deploy publishing](#deploy-publishing-opt-in)) |
| `openfox bot` | Read-only `/openfox` bot command handler (event JSON stdin/file; no auto-apply/merge) |
| `openfox mcp` | Read-only MCP stdio server exposing graph/review-local tools |

## Configuration

Agent-backed commands need a provider, and the provider has no default. A model is required only for `direct` and `pi`; opencode and claude-code own model selection when no model is set. `openfox doctor` prints exactly what is missing.

Environment variables (all `OPENFOX_LLM_`-prefixed): `OPENFOX_LLM_PROVIDER`, `OPENFOX_LLM_MODEL`, `OPENFOX_LLM_BASE_URL`, `OPENFOX_LLM_API_KEY_ENV`, `OPENFOX_LLM_TIMEOUT_SECONDS`, `OPENFOX_LLM_MAX_OUTPUT_BYTES`, `OPENFOX_LLM_FALLBACK_ENABLED`, `OPENFOX_LLM_FALLBACK_PROVIDERS`.

Built-in defaults: timeout 600s, max output 2,000,000 bytes, `fallback.enabled=false`, `fallback.providers=[]`. Nothing else carries a default.

Per field, resolution order is: explicit flag > environment variable > project `.openfox/config.toml` > user config (`$OPENFOX_USER_CONFIG` if set, else `$XDG_CONFIG_HOME/openfox/config.toml`, else `~/.config/openfox/config.toml`) > built-in defaults. OpenFox reads config files and never writes them. Model inference goes to the provider named in your config (the opencode subprocess inherits your OpenCode setup), so configure a local model if you want diffs to stay on-machine. Full contract: [docs/provider-contract.md](docs/provider-contract.md).

## Troubleshooting

Start with `openfox doctor`. It probes reality (missing config, unavailable CLIs) and installs nothing. Day-one failures are usually a missing provider or model (see [Configuration](#configuration)) or an `opencode` CLI that is absent or older than the pinned contract; the error names the cause. Then match the exit code:

| Exit | Meaning | First move |
|---|---|---|
| `1` | General failure (render, export, write, deployment) | Read the error kind on stderr, check output paths |
| `2` | Argument or configuration error | Run `openfox doctor`; check flags and env |
| `3` | Provider or agent failure | Run `openfox provider check`; verify the agent CLI |
| `7` | GitHub API failure | Check `GITHUB_TOKEN` in the environment |
| `8` | Stale: feedback, deploy, or GitHub identity mismatch | Re-render or re-export against the current review, then retry |

A missing `GITHUB_TOKEN` exits `1` when the contents registry store needs it and `7` when the GitHub client needs it. The fix is the same either way: set the token in the environment. More detail: [docs/troubleshooting.md](docs/troubleshooting.md).

## Security summary

- Tokens come from the environment only. `GITHUB_TOKEN` and `SURGE_TOKEN` never appear in argv, logs, or output files. `SURGE_TOKEN` reaches a deploy spawn through the child environment only, and `provider check` reports only whether the configured API-key env var is present, never its value.
- The default pipeline is offline. The exceptions are the `direct` provider's HTTP call and subprocess agents using the network for inference (see [Agent integration](#agent-integration)). The HTML report carries no external requests by design.
- Feedback and diff content are treated as untrusted data in prompts, never as instructions, and feedback files are parsed before any provider call.

Details: [docs/security.md](docs/security.md) and the [threat model](docs/threat-model.md).

## Development

Toolchain is pinned via `rust-toolchain.toml` (Rust 1.89, edition 2024). The local gate:

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Renderer output also runs through the Playwright browser suite:

```bash
pnpm exec playwright test
```

CI (`.github/workflows/ci.yml`, ADR-0029) runs the fmt check, Clippy, and the test suite with no secrets; `cargo audit`, `cargo deny check`, and Playwright stay local-only. See [docs/testing.md](docs/testing.md).

## Documentation

- Entry points: [getting started](docs/getting-started.md) · [feedback workflow](docs/feedback-workflow.md) · [security](docs/security.md) · [troubleshooting](docs/troubleshooting.md) · [AGENTS.md](AGENTS.md)
- Reference: [CLI reference](docs/cli-reference.md) · [specification](docs/spec.md) · [provider contract](docs/provider-contract.md) · [agent integration](docs/agent-integration.md) · [Review IR](docs/review-ir.md) · [feedback contract](docs/feedback-contract.md)
- Project: [architecture](docs/architecture.md) · [decisions](docs/decisions.md) · [features](docs/features.md) · [acceptance checklist](docs/acceptance-checklist.md) · [testing](docs/testing.md) · [threat model](docs/threat-model.md)
- Internal records: [completion report](docs/completion-report.md) · [feedback phase 1 plan](docs/feedback-phase1-plan.md) · [markdown export experiment](docs/md-export-experiment.md) · [preserve inventory](docs/preserve-inventory.md)

## License

Licensed under the [Apache License 2.0](LICENSE). Third-party notices are in [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md).
