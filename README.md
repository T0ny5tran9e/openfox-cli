# OpenFox

<p align="center"><img src="crates/openfox-render/assets/openfox.png" alt="OpenFox" width="160"></p>

[![License](https://img.shields.io/github/license/T0ny5tran9e/openfox-cli.svg)](./LICENSE)
[![Rust](https://img.shields.io/badge/rust-1.89%2B-dea584?logo=rust&logoColor=white)](https://www.rust-lang.org/tools/install)

OpenFox is a local-first CLI that turns a local Git diff into a schema-validated code review and renders it as one self-contained offline HTML file (or GitHub-flavored markdown). It runs entirely on your machine and delegates the review itself to your configured agent provider. The hosted surface is opt-in only: `openfox github ...` reads/posts GitHub PR state, comments, and feedback, `openfox deploy publish|teardown|reconcile` publishes the rendered review to Surge at a registry-tracked domain in the namespace configured by `OPENFOX_SURGE_BASE_DOMAIN` — `pr-{pr_number}-{deployment_id}-{repo_slug}.{OPENFOX_SURGE_BASE_DOMAIN}` (e.g. `pr-42-0123456789abcdef0123456789abcdef-openfox-cli.openfox.surge.sh`; the deployment ID is the only secret component) — and upserts the PR comment, and `render`/`show --host-html` publishes to surge.sh at a domain you name. The default pipeline needs no GitHub or hosting token and makes no network calls.

## Quickstart

Build, then check your setup and inspect a diff without calling any agent:

```bash
cargo build --workspace
cargo run -p openfox-cli --bin openfox -- --help
cargo run -p openfox-cli --bin openfox -- doctor
cargo run -p openfox-cli --bin openfox -- diff --repo . --base HEAD~1 --head HEAD --json
```

`doctor` reports what is probed on this machine (provider config, agent CLIs, git) and installs nothing. A provider must be configured before any agent-backed command works — see [Configuration](#configuration).

Run a full segment-based review, then render it:

```bash
openfox segments --opencode ./project
openfox render --input ./project/.openfox/review.json --output .openfox/review.html
```

`segments` writes `<project>/.openfox/review.json`; `render` embeds the diff when it can resolve one (explicit `--diff` file, a sibling `diff.json`, or `--project`), and `--format md` writes GitHub-flavored markdown instead of HTML. Inspect feedback captured from the rendered page without applying it:

```bash
openfox feedback inspect --input .openfox/feedback.json
openfox feedback validate --input .openfox/feedback.json --json
```

## Project shape

OpenFox is an eleven-crate Rust workspace; `openfox-cli` is the only binary. State lives in the target project's `.openfox/` directory (Review IR JSON, `diff.json` sidecars, and the `openfox.sqlite` run store). Git access is subprocess-only, and agent calls go through one pinned provider contract.

| Crate | Responsibility |
|---|---|
| `openfox-core` | Domain types, identifiers, configuration, typed errors |
| `openfox-schema` | Review IR and Feedback IR types, validation, and the JSON schemas in `schemas/` |
| `openfox-diff` | Git diff acquisition (subprocess, `-z` machine output) and the changed-file inventory |
| `openfox-agent` | Provider contract, capability model, config resolution, fallback policy |
| `openfox-review` | Orchestration: diff → prompt → bounded provider call → validated Review IR |
| `openfox-render` | Single-file HTML and markdown rendering of a Review IR document |
| `openfox-feedback` | Feedback capture model, export, validation, and re-import |
| `openfox-store` | SQLite persistence for runs, segments, and view state |
| `openfox-github` | GitHub REST client for the opt-in `github` commands (repo/PR reads, PR diff, artifact comments, feedback fetch) |
| `openfox-deploy` | Surge publishing + deployment registry for the opt-in `deploy` commands and `--host-html` |
| `openfox-cli` | The `openfox` binary: clap parsing, `--json` mode, exit-code contract |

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

## Two modes of operation

- **Mode A, agent-native.** You are already inside an OpenCode session in the project. Copy `integrations/opencode/commands/openfox-partition.md` and `openfox-resolve.md` into the project's `.opencode/commands/`, then run `/openfox-partition <segment-id-or-scope>`. No nested process starts: the surrounding agent authors segment content in-session, `openfox prep` fixes the scope, and `openfox show` validates coverage, stores the run, and exports HTML.
- **Mode B, standalone CLI.** You run the `openfox` binary directly. When a review needs an agent, OpenFox starts the installed agent CLI as a child process under the pinned contract in `docs/agent-integration.md`. `opencode` is the only supported contract in v1; `claude-code`, `pi`, and `direct` are accepted `--agent` names whose review adapters are not claimed; installable artifacts are `opencode`, `claude-code`, `pi`, and `cursor`.

## Commands

Every command accepts the global `--json` flag (exactly one JSON object on stdout) and is non-interactive. The happy path is `segments` → `render`; the full flag list is in the [CLI reference](docs/cli-reference.md).

| Command | What it does |
|---|---|
| `openfox segments [--opencode] [PROJECT]` | Segment-based review; writes `<project>/.openfox/review.json` |
| `openfox segment --id <ID> [PROJECT]` | Review containing one segment only |
| `openfox review [PROJECT]` | Diff to validated Review IR JSON on stdout, or `--output` path |
| `openfox diff` | Changed-file inventory as JSON, no agent call |
| `openfox render --input <IR> --output <FILE>` | Render one offline HTML file (or `--format md`); embeds the diff when resolvable; `--host-html <domain>` also publishes it to surge.sh (public URL, needs `SURGE_TOKEN`) |
| `openfox prep` / `openfox show` / `openfox serve` | Deterministic prep artifact; validate + store agent segments and export HTML; serve a stored run over loopback HTTP |
| `openfox feedback inspect` / `validate` / `submit` | Show what a feedback file targets; check schema, generation, and head SHA; post each entry to GitHub as its own PR comment (stale-checked, inline-anchor-validated, ledger-backed; opt-in, needs `GITHUB_TOKEN`) |
| `openfox provider list` / `check` | List known providers; probe one |
| `openfox doctor` | Report local readiness; installs nothing |
| `openfox install <AGENT>` | Copy shipped agent artifacts (`opencode`, `claude-code`, `pi`, `cursor`) into project or global scope |
| `openfox github repo\|pr\|comment\|feedback` | Resolve repo/PR identity, fetch the PR diff, upsert the artifact comment, fetch matching feedback from PR comments (opt-in; needs `GITHUB_TOKEN`) |
| `openfox deploy publish\|teardown\|reconcile` | Publish the rendered review to Surge (registry + PR comment), tear down by registry identity, reconcile closed-PR deployments (opt-in; `publish` needs `OPENFOX_SURGE_BASE_DOMAIN` — see [Configuration](#configuration); `--dry-run` supported) |

Exit codes: `0` success, `1` general failure (render/export or write failures; deployment failures), `2` argument/config error, `3` provider/agent failure, `4` schema validation failure, `5` git/diff failure, `6` degraded quality (outputs still written), `7` GitHub API failure (opt-in `github`/`deploy` commands), `8` stale feedback, `9` security refusal (for example credential-shaped render input).

## Configuration

Agent-backed commands need a provider; a model is required only for `direct`/`pi` (opencode and claude-code own model selection when no model is set). Set them with flags, environment variables, or a project config file; `openfox doctor` prints exactly what is missing:

```bash
export OPENFOX_LLM_PROVIDER=<provider>
export OPENFOX_LLM_MODEL=<model>
```

Optional knobs include `OPENFOX_LLM_TIMEOUT_SECONDS` (default 600) and `OPENFOX_LLM_MAX_OUTPUT_BYTES`. Configuration resolution order per field is explicit flag > `OPENFOX_LLM_*` environment variable > project `.openfox/config.toml` > user config > built-in safe defaults (timeout, output cap, and fallback switch only; provider has no default) — OpenFox reads config files and never writes them. Model inference goes to the provider named in your config (the opencode subprocess inherits your OpenCode setup); configure a local model if you want diffs to stay on-machine. See `docs/provider-contract.md` for the full contract.

### Deploy publishing (opt-in)

`deploy publish` — including `--dry-run` — requires a Surge base domain from the environment only (no flag, no config file, no hardcoded default; missing or invalid exits `2`). Configure a namespace you own or control in Surge (for a `surge.sh` parent such as `openfox.surge.sh`, the same Surge account/org must own the parent first):

```bash
export OPENFOX_SURGE_BASE_DOMAIN=previews.example.com
export SURGE_TOKEN=<token scoped to *.previews.example.com>
export GITHUB_TOKEN=<token for the contents-API registry and PR comment>

openfox deploy publish --input review.html --review review.json --repo owner/repository --pr 42
```

- The minted domain is `pr-{pr_number}-{deployment_id}-{repo_slug}.{OPENFOX_SURGE_BASE_DOMAIN}`. The slug is a public normalized label (shortened with `-r{repository_id}` only past the 63-character label budget); it is not unique and authorizes nothing — the random 128-bit deployment ID carries domain uniqueness, and the registry's numeric repository ID is the authoritative identity.
- `SURGE_TOKEN` is required only for real `publish`/`teardown`/`reconcile` spawns, never for `--dry-run`; it reaches the Surge child only via its environment, never argv. (`render`/`show --host-html` instead inherits `SURGE_TOKEN` or a saved surge login.) No account password is ever used.
- `GITHUB_TOKEN` is required on production paths (contents-API registry, repository-id API fallback, PR comment) — including a production `--dry-run`, which constructs the registry store before the dry-run branch. A tokenless dry-run works only through the local `--registry-file` seam with `--repository-id` (or an IR-stamped repository id).
- `teardown`/`reconcile` ignore `OPENFOX_SURGE_BASE_DOMAIN` and act only on exact persisted registry domains; legacy `pr-<n>-<32hex>.surge.sh` records remain valid.
- Keep the wildcard-scoped `SURGE_TOKEN` only in the CI secret store of trusted deployment workflows; never expose it to fork pull requests. Full contract: [CLI reference](docs/cli-reference.md).

## Local development

Toolchain is pinned via `rust-toolchain.toml` (Rust 1.89, edition 2024) with `clippy.toml`, `rustfmt.toml`, and a `deny.toml` dependency-license policy — run the full gate locally. CI (`.github/workflows/ci.yml`, ADR-0029) runs the `fmt` check, Clippy, and the test suite on pushes and pull requests to `main` with no secrets; `cargo audit`, `cargo deny check`, and the Playwright suite remain local-only:

```bash
cargo build --workspace
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo audit
cargo deny check
```

Renderer output is also exercised in headless Chromium, Firefox, and WebKit via the Playwright suite (`tests/browser/review.spec.ts`, pnpm only, Node >= 18):

```bash
pnpm exec playwright test
```

## Troubleshooting

Start with `openfox doctor` — it probes reality (missing config, unavailable CLIs) rather than assuming. The common day-one failures are a missing provider/model (see [Configuration](#configuration)) and an `opencode` CLI that is absent or older than the pinned contract; the error is structured and names the cause. For anything else, match the exit code above to the failing stage.

## Documentation

- [Specification](docs/spec.md) — governs v1 behavior
- [Architecture](docs/architecture.md) — crate map and boundaries
- [CLI reference](docs/cli-reference.md) — every flag and exit code
- [Agent integration](docs/agent-integration.md) and [provider contract](docs/provider-contract.md)
- [Review IR](docs/review-ir.md) and [feedback contract](docs/feedback-contract.md)
- [Decisions](docs/decisions.md) · [Features](docs/features.md) · [Acceptance checklist](docs/acceptance-checklist.md) · [Threat model](docs/threat-model.md) · [Testing](docs/testing.md)

## License

Licensed under the [Apache License 2.0](LICENSE). Third-party notices are in [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md).
