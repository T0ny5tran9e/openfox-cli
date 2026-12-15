# OpenFox Architecture

OpenFox is a ten-crate Rust workspace (edition 2024, MSRV 1.89.0). Every review flows through one versioned intermediate representation; the renderer never depends directly on a provider response.

## Crate boundaries

| Crate | Responsibility |
|---|---|
| `fox-core` | Deterministic stable IDs (`stable_id`) |
| `fox-schema` | Review IR and Feedback IR types, JSON Schemas in `schemas/`, fail-closed validation |
| `fox-diff` | Git base/head resolution, `-z` inventory (name-status/numstat), hand-rolled patch parsing, `similar` for text-diff generation |
| `fox-review` | Orchestration: prompt construction (diff as data), bounded provider call, normalization and snapshot post-validation, deterministic empty-review short-circuit |
| `fox-llm` | `ReviewProvider` trait, bounded/timeout/output-capped wrapper, config resolution and fallback policy, direct HTTP provider and OpenCode/Pi/Claude adapters |
| `fox-render` | Single-file HTML rendering, escaping, credential refusal, CSP hashes, navigation assets; populated diff sections only via `render_with_diff` (browser fixture/tests), CLI `openfox render` embeds IR only |
| `fox-feedback` | Feedback export, stale validation, grouped re-import display model |
| `fox-github` | GitHub API client (repository/PR identity, comments, feedback marker parsing), token redaction |
| `fox-deploy` | Surge adapter, CSPRNG deployment domains, `main`-branch registry by default (contents store, `--registry-branch` override; cleanup/reconcile pass the live default branch, deploy publish does not), reconcile |
| `fox-cli` | `openfox` binary: review/render/feedback/provider/deploy/doctor commands, `--json` mode, §14.2 exit codes |

```mermaid
flowchart TD
    accTitle: OpenFox crate data flow
    accDescr: Git diff flows through fox-review orchestration and a fox-llm provider into validated Review IR, then fox-render, fox-deploy, and fox-github

    diff[fox-diff snapshot] --> review[fox-review orchestration]
    review --> llm[fox-llm bounded provider]
    llm --> schema[fox-schema Review IR]
    schema --> render[fox-render HTML]
    render --> deploy[fox-deploy Surge registry]
    deploy --> github[fox-github PR comment]
    feedback[fox-feedback validate] --> review
```

_Figure 1: `deploy → github` denotes fox-cli sequencing (publish including registry completes before comment upsert); `feedback → review` denotes feedback passed as prompt data after workflow validation. Populated diff viewer sections exist only via `render_with_diff` (browser fixture/tests); CLI `openfox render` embeds IR only._

## Data flow invariants

- The LLM never chooses repository identity, PR number, base/head SHA, review ID, or generation; the pipeline stamps them deterministically and rejects mismatches as schema-class errors (exit 4).
- Invalid or incomplete model output is never rendered as a successful review.
- An empty diff produces a deterministic empty review without calling the provider.
- Feedback re-enters only as prompt data after schema and stale checks in the `feedback.yml` sequence (validate first, then regenerate); it is never executed. CLI `review --feedback` performs schema parsing only, with no stale check: callers must run `feedback validate` first.

## Trust boundaries

Provider subprocesses run with argv arrays (no shell), stdin prompts, separate stdout/stderr capture, adapter timeouts plus the bounded wrapper's output cap, and secret sanitization. GitHub workflows split unprivileged generation from trusted publishing; see the workflow design[^workflows] and threat model[^threat]. Rendering escapes all untrusted text and refuses credential-shaped IR before emitting bytes.

[^workflows]: [GitHub Workflows](github-workflows.md)
[^threat]: [Threat Model](threat-model.md)
