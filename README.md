# OpenFox

OpenFox is an independent Rust code-review platform (Cycle 1). It reviews a Git diff with an explicitly configured LLM provider or headless CLI agent, renders the result as one self-contained offline HTML file, publishes it through Surge, collects structured reviewer feedback from PR comments, and regenerates the review — without ever committing to the reviewed PR.

## Quickstart

Build and run (Rust 1.89.0, edition 2024):

```bash
cargo build --workspace
cargo run -p fox-cli --bin openfox -- --help
cargo run -p fox-cli --bin openfox -- --version
cargo run -p fox-cli --bin openfox -- doctor
```

Review a local diff (provider and model are always explicit; there is no implicit default):

```bash
openfox review --base main --head feature/review-example \
  --provider opencode --model provider/model-id \
  --output dist/review.json
openfox render --input dist/review.json --output dist/openfox-review.html
```

Validate feedback and dry-run a deployment:

```bash
openfox feedback validate --input feedback.json --json
openfox deploy publish --input dist/openfox-review.html --review dist/review.json \
  --repo owner/name --pr 42 --dry-run
```

Plain `--dry-run` still constructs the contents registry store first and requires `GITHUB_TOKEN` (exit 6 without it; teardown exit 7). A backend-free preview uses the `--registry-file` seam documented in the provider contract[^provider-contract].

## Commands

| Command | Behavior |
|---|---|
| `openfox review` | Diff → provider → validated Review IR JSON (stdout or `--output`); `--feedback <path>` folds prior feedback in as data |
| `openfox render` | Review IR JSON → exactly one offline HTML file; credential-shaped IR is refused (exit 9) |
| `openfox feedback validate` / `inspect` | Schema validation (exit 4) and stale-generation/SHA rejection (exit 8) |
| `openfox provider list` / `check` | Probed local reality only; no network, no key values printed |
| `openfox deploy publish` / `teardown` | Surge publish/teardown via the trusted registry; `--dry-run` spawns and writes nothing after contents-store construction succeeds (token required without the seam) |
| `openfox doctor` | Toolchain/provider probe report; absent tools are warnings, exit 0 |

Global `--json` emits exactly one JSON object on stdout; diagnostics go to stderr. Exit codes follow spec §14.2 (0 success, 1 general, 2 arguments/config, 3 provider, 4 schema, 5 git/diff, 6 deployment, 7 GitHub API, 8 stale SHA, 9 security refusal). No command prompts interactively.

## Provider setup

Providers are selected explicitly per invocation or via config precedence (CLI flag > environment > project `.openfox/config.toml` > user config). Supported modes: direct OpenAI-compatible HTTP (`openai-compatible`), OpenCode (`opencode run --format json`), Pi (`pi --print`), and Claude Code (`claude -p --output-format json`). Fallback is disabled unless ordered in TOML; OpenFox never silently substitutes a provider, model, or account. Credentials are read from the config-named environment variable at runtime and never stored in config files or printed. See the provider contract[^provider-contract] for per-adapter invocations and error mapping.

## Limitations

- **Public URL = public content (D8).** A published Surge page is readable by anyone who obtains the URL; a hard-to-guess hostname is not authentication. Never place confidential source or secrets in a review artifact.
- **No live Surge publish in Cycle 1 evidence.** Publish/teardown are proven against fake Surge executables and mocks; no `SURGE_TOKEN` was provisioned, and the token pattern-scoping probe is recorded as unverified in the threat model[^threat-model].
- **Claude Code adapter is fixture-proven only on this machine.** The local `claude` binary is broken (`MODULE_NOT_FOUND`); the adapter passes its fake-executable conformance suite but cannot run against the real binary here.
- **Fork PRs need a maintainer rerun.** Fork PRs have no access to provider secrets, so generation is skipped with a rerun marker; a maintainer `workflow_dispatch` regenerates.
- Cycle 1 never edits, commits, pushes, or merges the reviewed PR.

## Documentation

Architecture[^architecture], decisions[^decisions], Review IR[^review-ir], feedback contract[^feedback-contract], GitHub workflows[^github-workflows], threat model[^threat-model], acceptance checklist[^acceptance-checklist], and completion report[^completion-report] describe only implemented behavior. The governing specification is `docs/spec.md`.

```mermaid
flowchart LR
    accTitle: OpenFox pipeline
    accDescr: Diff to provider to validated Review IR to single HTML artifact to Surge publish to PR feedback and regeneration

    diff[Git diff] --> provider[Configured provider]
    provider --> ir[Validated Review IR]
    ir --> html[Single HTML artifact]
    html --> surge[Surge publish]
    surge --> feedback[PR feedback comment]
    feedback --> provider
```

[^provider-contract]: [Provider and Adapter Contract](docs/provider-contract.md)
[^architecture]: [OpenFox Architecture](docs/architecture.md)
[^decisions]: [Decision Register](docs/decisions.md)
[^review-ir]: [Review IR Contract](docs/review-ir.md)
[^feedback-contract]: [Feedback Contract](docs/feedback-contract.md)
[^github-workflows]: [GitHub Workflows](docs/github-workflows.md)
[^threat-model]: [Threat Model](docs/threat-model.md)
[^acceptance-checklist]: [Acceptance Checklist](docs/acceptance-checklist.md)
[^completion-report]: [Completion Report](docs/completion-report.md)
