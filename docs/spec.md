# OpenFox — Independent Rust Review Platform
## Build Specification · Cycle 1

**Status:** Proposed — implementation blocked on the decisions in §1  
**Project:** OpenFox  
**Implementation language:** Rust  
**Architecture:** Independent Rust workspace; capability port and merge  
**Primary references:** ReviewStage `stage-cli`, `kunchenguid/lavish-axi`, `kunchenguid/axi`  
**Build-cycle objective:** Generate a chapter-based code review, render it as one self-contained interactive HTML artifact, publish it for PR review, ingest structured human feedback, and regenerate the review.

---

# 1. Decisions required before coding

The coding agent must not invent defaults for these decisions. The owner must answer them or explicitly approve the proposed default. Record the answers in `docs/decisions.md` before implementation begins.

| ID | Decision | Proposed default | Why it matters |
|---|---|---|---|
| D1 | New repository location and ownership | A new, independent `OpenFox` repository | No source repository is to be modified or used as the project home. |
| D2 | Minimum supported Rust version | Stable Rust, edition 2024; pin MSRV after CI image selection | Affects dependencies and release builds. |
| D3 | First direct LLM API | OpenAI-compatible Chat Completions API | Provides a native HTTP provider independent of installed agent CLIs. |
| D4 | First CLI agent adapters | OpenCode, Pi, Claude Code | These are the first supported subprocess-based headless agents. |
| D5 | Default LLM/provider | **No implicit default**; require explicit provider configuration | Prevents surprise use of a paid or unavailable account. |
| D6 | Provider fallback policy | Disabled unless explicitly configured | Never silently switch accounts, models, endpoints, or cost tiers. |
| D7 | Review hosting | Surge.sh, supplied by the deployment adapter | Keeps the first implementation aligned with the intended static-hosting workflow. |
| D8 | Public-link access model | Treat published pages as public to anyone who obtains the URL | A hard-to-guess URL is not authentication. Decide separately if password protection or authenticated hosting is required. |
| D9 | Feedback transport | Structured JSON in a GitHub PR conversation comment | A static page cannot safely hold a GitHub write credential. |
| D10 | Feedback-trigger behavior | A user-created comment triggers a new review run | Avoids relying on bot-generated comments to recursively trigger workflows. |
| D11 | PR patching | Out of scope in Cycle 1 | Feedback is analyzed and incorporated into a regenerated review, not automatically committed. |
| D12 | Browser compatibility | Current Chromium, Firefox, and WebKit; confirm minimum versions | Determines renderer and browser-test coverage. |
| D13 | Asset policy | Inline all required CSS, JavaScript, icons, and fonts where licensing permits | Required for a genuinely portable single-file artifact. |
| D14 | AXI output format | JSON as canonical machine output; optional compact TOON-style output later | JSON is straightforward to validate and consume from Rust. |
| D15 | License policy | Audit all upstream licenses before copying code or assets | Reimplementation and copying have different legal obligations. |

## 1.1 Blocking rule

No implementation work begins until D1, D3–D10, D12, and D15 are answered.

The remaining choices may be approved as written. If a decision is unresolved, the agent must stop and ask; it must not select a substitute silently.

---

# 2. Desired outcome

OpenFox is an independent, Rust-native code-review platform that combines three upstream capability areas:

1. **Stage:** review organization into logical chapters, a prologue, risk context, file-by-file review, and inline review navigation.
2. **Lavish:** rich HTML review artifacts, element and text annotations, reviewer feedback, session state, and an agent-facing CLI.
3. **AXI:** a predictable, non-interactive, agent-friendly command-line interface with concise structured output, contextual help, and safe operation boundaries.

OpenFox must not be a wrapper that shells out to the original Stage or Lavish applications for its core functionality. The goal is to implement the required behavior in Rust and own the resulting data model, renderer, provider interfaces, CLI, and GitHub workflow.

## 2.1 Cycle 1 user journey

A repository maintainer enables OpenFox in a GitHub repository.

1. A pull request is opened or updated.
2. A GitHub Actions workflow obtains the PR diff and metadata.
3. OpenFox analyzes the change using a configured LLM provider or configured headless CLI agent.
4. OpenFox creates a normalized review document containing chapters, risks, findings, changed files, and source locations.
5. OpenFox renders that document into one self-contained HTML file.
6. The trusted deployment job publishes the file to Surge.
7. The workflow posts the review URL as a PR conversation comment.
8. A reviewer opens the page and leaves annotations or structured feedback.
9. The reviewer submits the feedback using the supported GitHub comment workflow.
10. A feedback workflow validates the comment, verifies the PR head SHA, and runs OpenFox again with the feedback attached.
11. The updated review is published and linked to the PR.
12. When the PR closes, OpenFox tears down the associated Surge deployment.
13. A scheduled cleanup job reconciles stale deployments if a close event was missed.

**Cycle 1 does not autonomously edit or commit the reviewed PR.**

## 2.2 Definition of done

The first release is complete when:

- A clean Rust build can review a local Git diff.
- A configured LLM provider can produce valid review data.
- At least one headless CLI adapter works end to end, and the other approved adapters pass their adapter conformance tests.
- Review data is normalized into a versioned OpenFox Review IR.
- A single HTML file can display chapters, findings, diffs, and annotations.
- Reviewer feedback can be exported as structured JSON.
- GitHub Actions can publish the artifact and comment on a PR.
- A feedback comment can trigger a validated regeneration.
- A PR-close event can clean up its deployment.
- Security, secret-handling, and regression checks pass.

---

# 3. Scope boundaries

## 3.1 In scope

### Review engine

- Git base/head comparison.
- Changed-file inventory.
- Logical chapter organization.
- Review prologue and summary.
- Risk context.
- Findings with severity, rationale, evidence, and source location.
- File-by-file diff display.
- Stable IDs for chapters, files, findings, and annotations.
- Review generation against a pinned base and head SHA.

### LLM execution

- Native OpenAI-compatible HTTP provider.
- External headless CLI provider interface.
- OpenCode adapter.
- Pi adapter.
- Claude Code adapter.
- Model selection through explicit configuration.
- Per-provider timeout, output limits, and error reporting.
- Structured output validation.
- Explicit, opt-in fallback chains.
- Provider capability discovery and diagnostic output.

### Review UI

- Single-file HTML output.
- Chapter navigation.
- Prologue and risk overview.
- Findings list and severity filters.
- File diff viewer.
- Inline source references.
- Element annotations.
- Text-range annotations where a stable selection can be captured.
- Reviewer notes and general feedback.
- Export feedback as JSON.
- Responsive layout and keyboard navigation.

### GitHub integration

- Pull-request metadata and diff acquisition.
- PR review artifact comment.
- Feedback comment parsing.
- Head SHA validation.
- PR-close cleanup.
- Deployment registry.
- Idempotent deployment and cleanup operations.

### Deployment

- Surge deployment adapter.
- Random, non-derived deployment identifiers.
- Deployment URL tracking.
- Teardown operation.
- Scheduled cleanup/reconciliation.

### Agent ergonomics

- Non-interactive CLI.
- `--json` output.
- Clear exit codes.
- Stable error codes.
- `--help` and command-specific help.
- Dry-run for operations that publish or delete resources.
- A generated agent skill or concise CLI guide may be added after the command contract stabilizes.

## 3.2 Out of scope

The following must not be implemented in this cycle:

- Automatic code changes to the reviewed PR.
- Automatic commits, pushes, rebases, merges, approvals, or change requests.
- A general-purpose IDE.
- A general-purpose HTML authoring product.
- Full reproduction of every Stage UI feature.
- Full reproduction of every Lavish feature.
- Mermaid diagram editing.
- Image generation or image-diff generation.
- Full-file preview for every file type beyond safe text rendering.
- Multi-user accounts or a hosted OpenFox SaaS backend.
- Persistent cloud database.
- Browser-side GitHub API writes.
- Storing GitHub credentials in the HTML artifact.
- A custom OAuth application.
- Support for every LLM vendor's native API.
- An MCP server.
- A plugin marketplace.
- Automatic installation or modification of external agent configuration.
- Automatic modification of a user's shell profile, PATH, dotfiles, or global settings.
- Automatic modification of repository configuration files not explicitly approved.
- Running untrusted PR scripts in a privileged GitHub Actions job.

Any proposed out-of-scope feature requires a new specification and explicit approval.

---

# 4. Upstream capability mapping

OpenFox is a new implementation. The upstream repositories are reference material, not runtime dependencies.

| Upstream | Capability to port | OpenFox destination |
|---|---|---|
| Stage | Logical chapter grouping | `crates/fox-review/src/chapters/` |
| Stage | Prologue, risk context, review summary | `crates/fox-review/src/summary/` |
| Stage | File-by-file review and inline findings | `crates/fox-review/src/findings/` |
| Stage | Diff navigation and review states | `crates/fox-diff/` and `crates/fox-ui/` |
| Lavish | HTML artifact model and portable export | `crates/fox-render/` |
| Lavish | Element and text annotations | `crates/fox-feedback/` |
| Lavish | Feedback lifecycle and agent reply model | `crates/fox-feedback/` |
| Lavish | Agent-friendly CLI conventions | `crates/fox-cli/` |
| AXI | Structured command output | `crates/fox-cli/` |
| AXI | Contextual disclosure and concise help | `crates/fox-cli/` |
| AXI | Deterministic, safe command behavior | All CLI-facing crates |
| AXI | Explicit mutation boundaries | `crates/fox-github/` and `crates/fox-deploy/` |

## 4.1 Porting rules

- Inspect the upstream implementation before designing a replacement.
- Write down the behavior being ported and the source path that demonstrates it.
- Reimplement behavior in Rust rather than invoking upstream JavaScript applications at runtime.
- Preserve attribution and license notices for any copied code or assets.
- Do not copy code until the license and provenance of that exact material have been checked.
- Do not assume that a repository's top-level license covers every bundled asset or third-party dependency.
- Record source repository URL, inspected commit SHA, source paths, and license in `THIRD-PARTY-NOTICES.md`.
- Pin the upstream reference commits used for the initial port in `docs/upstream-references.lock`.

---

# 5. Reference repositories and file pointers

These paths identify where the coding agent must inspect upstream behavior. They are not permission to modify those repositories.

## 5.1 ReviewStage

Repository: `https://github.com/ReviewStage/stage-cli`

Reference paths:

- `README.md` — product behavior, commands, flags, and user journey.
- `packages/` — implementation packages; inspect the actual package tree before mapping individual modules.
- `skills/` — agent instructions and review workflow.
- `assets/` — UI assets and visual references.
- `TESTING.md` — test approach and supported checks.
- `LICENSE` — license terms.
- `AGENTS.md` — repository-specific implementation guidance.

Required behaviors to inspect:

- `/stage-chapters` generation flow.
- Chapter structure and prologue/risk context.
- Diff scope and base/head semantics.
- Inline comments and chapter navigation.
- `/stage-resolve` behavior and comment lifecycle.
- PR metadata and diff acquisition.

Do not assume the README is a complete schema specification. Inspect fixtures, tests, and implementation before defining OpenFox's equivalents.

## 5.2 Lavish

Repository: `https://github.com/kunchenguid/lavish-axi`

Reference paths:

- `README.md` — user-facing product behavior and CLI contract.
- `src/` — CLI, server, artifact, and feedback implementation.
- `bin/` — executable entry points.
- `docs/` — architecture and invariants.
- `docs/invariants.md` — security and correctness constraints; read before porting process or server behavior.
- `test/` — behavioral and regression tests.
- `skills/lavish/` — agent-facing instructions.
- `AGENTS.md` — implementation conventions and critical invariants.
- `LICENSE` — license terms.
- `THIRD-PARTY-NOTICES.md` — third-party attribution.

Required behaviors to inspect:

- Artifact export and asset inlining.
- Sandboxed artifact rendering.
- Element and text selection annotations.
- Feedback serialization and delivery.
- Session lifecycle and state ownership.
- Local server ownership and shutdown rules.
- Layout diagnostics and render checks.
- CLI output and exit-code contracts.

The Lavish README describes the local-first feedback loop, portable HTML export, annotations, and agent-facing CLI. Those are the relevant behaviors; OpenFox is not required to reproduce Lavish's original npm packaging or runtime.

## 5.3 AXI

Repository: `https://github.com/kunchenguid/axi`

Reference paths:

- `README.md` — AXI overview and design principles.
- `AGENTS.md` — repository development conventions.
- `principles.yaml` — canonical principles, if present at the inspected revision.
- `catalog.yaml` — AXI catalog and examples, if present at the inspected revision.
- The AXI skill directory identified by the repository README — inspect its actual path and use it as the agent-ergonomics reference.

Required behaviors to inspect:

- Command discoverability.
- Structured and compact output.
- Predictable exit status.
- Contextual help.
- Non-interactive execution.
- Safe mutations and explicit confirmation.
- Token-efficient output.
- Clear separation between discovery instructions and actual CLI behavior.

## 5.4 Reference revision lock

Before implementation, record:

```text
ReviewStage/stage-cli:
  repository: https://github.com/ReviewStage/stage-cli
  commit: <resolved immutable commit SHA>
  inspected_paths: <list>

kunchenguid/lavish-axi:
  repository: https://github.com/kunchenguid/lavish-axi
  commit: <resolved immutable commit SHA>
  inspected_paths: <list>

kunchenguid/axi:
  repository: https://github.com/kunchenguid/axi
  commit: <resolved immutable commit SHA>
  inspected_paths: <list>
```

Do not use a floating `main` branch as the sole reproducibility reference.

---

# 6. Technology stack

The following is the proposed implementation stack. Any substitution requires a written decision before code is written.

| Area | Technology | Responsibility |
|---|---|---|
| Language | Rust stable, edition 2024 | All application logic |
| Workspace | Cargo workspace | Independent crates and shared dependency versions |
| CLI | `clap` derive | Commands, flags, help |
| Async runtime | `tokio` | Async I/O and subprocess coordination |
| Serialization | `serde`, `serde_json` | Review IR, config, feedback, provider protocol |
| HTTP client | `reqwest` with rustls | LLM API, GitHub API, deployment API if needed |
| Local HTTP server | `axum` | Optional local feedback/session endpoint |
| HTML escaping | `html-escape` or audited equivalent | Safe HTML rendering |
| Diff parsing | `similar` plus Git CLI | Diff parsing and display |
| Git access | Git subprocess initially | Portable access to Git worktrees and diffs |
| Configuration | `toml` | User/project configuration |
| Error handling | `thiserror`, `anyhow` | Typed library errors and CLI error boundary |
| Logging | `tracing`, `tracing-subscriber` | Diagnostics on stderr |
| IDs | `uuid` or `ulid` | Review and session identifiers |
| Secret redaction | Dedicated redaction module | Prevent credential disclosure |
| Tests | Built-in Rust tests plus `insta` where useful | Unit, fixture, and snapshot tests |
| Browser tests | Playwright test harness | Cross-browser UI verification |
| CI | GitHub Actions | Build, test, security, and release checks |
| Static hosting | Surge CLI | Publish and tear down the artifact |

## 6.1 Dependency rules

- Pin dependency versions in `Cargo.lock`.
- Do not add a dependency solely because it is used by an upstream JavaScript implementation.
- Prefer small, maintained Rust dependencies.
- Do not disable TLS certificate verification.
- Do not use `unsafe` unless a written justification and focused tests are approved.
- Do not add a database in Cycle 1.
- Do not add a frontend bundler or runtime framework.
- Do not load third-party scripts from the published review page.
- Do not use remote fonts or remote assets in the default portable artifact.
- Do not expose raw subprocess output if it may contain credentials.

---

# 7. Proposed OpenFox repository structure

```text
openfox/
├── Cargo.toml
├── Cargo.lock
├── rust-toolchain.toml
├── rustfmt.toml
├── clippy.toml
├── README.md
├── LICENSE
├── THIRD-PARTY-NOTICES.md
├── SECURITY.md
├── CONTRIBUTING.md
├── .gitignore
├── .github/
│   └── workflows/
│       ├── ci.yml
│       ├── review.yml
│       ├── feedback.yml
│       ├── cleanup.yml
│       └── reconcile.yml
├── crates/
│   ├── fox-core/
│   │   └── src/
│   │       ├── lib.rs
│   │       ├── ids.rs
│   │       ├── config.rs
│   │       └── error.rs
│   ├── fox-review/
│   │   └── src/
│   │       ├── lib.rs
│   │       ├── chapters/
│   │       ├── summary/
│   │       ├── findings/
│   │       └── prompts/
│   ├── fox-diff/
│   │   └── src/
│   │       ├── lib.rs
│   │       ├── git.rs
│   │       ├── parser.rs
│   │       └── model.rs
│   ├── fox-llm/
│   │   └── src/
│   │       ├── lib.rs
│   │       ├── provider.rs
│   │       ├── request.rs
│   │       ├── response.rs
│   │       ├── direct/
│   │       │   └── openai_compatible.rs
│   │       └── cli/
│   │           ├── mod.rs
│   │           ├── opencode.rs
│   │           ├── pi.rs
│   │           └── claude.rs
│   ├── fox-schema/
│   │   └── src/
│   │       ├── lib.rs
│   │       ├── review.rs
│   │       ├── feedback.rs
│   │       └── validation.rs
│   ├── fox-render/
│   │   └── src/
│   │       ├── lib.rs
│   │       ├── document.rs
│   │       ├── templates.rs
│   │       ├── assets.rs
│   │       └── export.rs
│   ├── fox-feedback/
│   │   └── src/
│   │       ├── lib.rs
│   │       ├── annotation.rs
│   │       ├── selection.rs
│   │       ├── inbox.rs
│   │       └── validation.rs
│   ├── fox-github/
│   │   └── src/
│   │       ├── lib.rs
│   │       ├── client.rs
│   │       ├── pull_request.rs
│   │       ├── comments.rs
│   │       └── events.rs
│   ├── fox-deploy/
│   │   └── src/
│   │       ├── lib.rs
│   │       ├── provider.rs
│   │       ├── surge.rs
│   │       └── registry.rs
│   └── fox-cli/
│       └── src/
│           ├── main.rs
│           ├── cli.rs
│           ├── commands/
│           ├── output.rs
│           └── exit_codes.rs
├── assets/
│   ├── review.css
│   ├── review.js
│   └── icons/
├── schemas/
│   ├── review-ir.schema.json
│   └── feedback.schema.json
├── fixtures/
│   ├── diffs/
│   ├── reviews/
│   ├── feedback/
│   └── html/
├── tests/
│   ├── cli/
│   ├── providers/
│   ├── rendering/
│   ├── feedback/
│   └── workflows/
└── docs/
    ├── decisions.md
    ├── architecture.md
    ├── threat-model.md
    ├── review-ir.md
    ├── provider-contract.md
    ├── feedback-contract.md
    ├── github-workflows.md
    ├── upstream-references.lock
    └── acceptance-checklist.md
```

This is the intended ownership map. The agent may add narrowly justified files, but must not collapse the provider, renderer, GitHub, and deployment boundaries into one large module.

---

# 8. Core architecture and data contracts

## 8.1 Review IR

All review generation, rendering, feedback, and publishing must operate on a versioned intermediate representation.

The Review IR is the stable boundary between the LLM, review engine, and UI. The renderer must never depend directly on an OpenCode response, Pi event stream, Claude response, or raw prompt output.

Minimum conceptual schema:

```json
{
  "schema_version": "1",
  "review_id": "review_01...",
  "repository": {
    "owner": "example",
    "name": "project",
    "id": 123
  },
  "pull_request": {
    "number": 42,
    "url": "https://github.com/example/project/pull/42"
  },
  "base_sha": "base-commit-sha",
  "head_sha": "head-commit-sha",
  "generated_at": "2026-01-01T00:00:00Z",
  "summary": {
    "title": "Review summary",
    "prologue": "What changed and why",
    "risk_context": "Areas requiring attention"
  },
  "chapters": [
    {
      "id": "chapter_001",
      "title": "Data model changes",
      "summary": "Introduces the new model",
      "file_paths": ["src/model.rs"],
      "risk": "medium",
      "finding_ids": ["finding_001"]
    }
  ],
  "files": [
    {
      "path": "src/model.rs",
      "status": "modified",
      "additions": 12,
      "deletions": 4
    }
  ],
  "findings": [
    {
      "id": "finding_001",
      "severity": "warning",
      "title": "Potential invalid state",
      "body": "Explain the issue and evidence.",
      "file_path": "src/model.rs",
      "start_line": 20,
      "end_line": 24,
      "side": "RIGHT",
      "confidence": 0.84,
      "evidence": ["Relevant code or diff evidence"]
    }
  ]
}
```

The example is illustrative. The final JSON Schema and Rust structs must agree exactly.

### IR requirements

- `schema_version` is mandatory.
- `review_id` is unique and stable for the generation.
- Repository identity must use immutable repository ID where available.
- PR number alone is not a sufficient identity.
- Base and head SHA are mandatory for PR reviews.
- File paths must be repository-relative and normalized.
- Line numbers must be validated against the corresponding diff side.
- Severity values must be a closed enum.
- Finding IDs must be stable within a review.
- All rendered text must be escaped.
- Unknown schema versions must fail closed with a clear error.
- Invalid or incomplete LLM output must not be rendered as a successful review.

## 8.2 Review state

A review is immutable once published. A new run creates a new review generation.

Required state:

- `review_id`
- `repository_id`
- `pull_request_number`
- `base_sha`
- `head_sha`
- `generation`
- `artifact_url`
- `deployment_id`
- `status`
- `created_at`
- `updated_at`

A feedback submission is accepted only if it references the currently expected review and PR head SHA, unless an explicitly approved policy permits feedback against an older review.

## 8.3 Feedback IR

The browser stores annotations as structured records, not as free-form HTML or executable JavaScript.

Minimum fields:

```json
{
  "schema_version": "1",
  "review_id": "review_01...",
  "repository_id": 123,
  "pull_request_number": 42,
  "head_sha": "head-commit-sha",
  "feedback": [
    {
      "id": "feedback_001",
      "kind": "text_annotation",
      "target": {
        "file_path": "src/model.rs",
        "finding_id": "finding_001",
        "start_line": 20,
        "end_line": 24
      },
      "body": "Please explain this edge case.",
      "created_at": "2026-01-01T00:00:00Z"
    }
  ]
}
```

Supported feedback kinds in Cycle 1:

- `general_comment`
- `finding_comment`
- `text_annotation`
- `element_annotation`
- `request_clarification`
- `dismiss_finding`

Feedback must be treated as untrusted input and validated before being passed to the LLM.

---

# 9. LLM and headless agent provider architecture

## 9.1 Provider abstraction

OpenFox must support two execution families.

### A. Direct LLM provider

A native HTTP integration that sends a structured request to a configured OpenAI-compatible endpoint.

Initial provider:

- OpenAI-compatible Chat Completions API.

Required configuration:

- provider name
- API base URL
- model ID
- API key environment-variable name
- timeout
- maximum output tokens
- temperature or equivalent, if supported
- structured-output capability
- explicit retry policy

The API key value must be read at runtime from the named environment variable. It must never be stored in the project config file.

### B. Headless CLI agent provider

A subprocess adapter for an already-installed coding agent.

Initial supported adapters:

1. OpenCode
2. Pi
3. Claude Code

Each adapter must:

- Detect whether the executable exists.
- Check its version where supported.
- Construct an explicit non-interactive invocation.
- Pass the task prompt through stdin or a safely escaped argument.
- Capture stdout and stderr separately.
- Apply a timeout.
- Apply an output-size limit.
- Parse the provider's output protocol.
- Return a normalized result to the Review IR validator.
- Return a typed error if the process fails or output is invalid.
- Never print environment variables or credential-bearing configuration.

Do not assume that all agent CLIs emit the same format.

## 9.2 Provider contract

Conceptual Rust interface:

```rust
#[async_trait::async_trait]
pub trait ReviewProvider: Send + Sync {
    fn id(&self) -> &'static str;

    async fn capabilities(&self) -> Result<ProviderCapabilities>;

    async fn generate_review(
        &self,
        request: ReviewRequest,
    ) -> Result<ProviderResponse>;
}
```

The concrete trait may change during implementation, but its responsibilities must remain stable.

`ProviderResponse` must contain:

- normalized response text or structured data
- provider ID
- model ID, if available
- duration
- token usage, if available
- exit status for subprocess providers
- non-sensitive diagnostics

Never store raw secrets in response metadata.

## 9.3 Adapter-specific execution

### OpenCode

- Use the supported non-interactive CLI mode.
- Configure the model explicitly.
- Parse structured output or a documented machine-readable result.
- Do not rely on a user-global model default.
- Do not rewrite the user's OpenCode config.

Reference: OpenCode provider and model documentation.

### Pi

- Prefer JSON mode for a one-shot structured run, or RPC mode only if a long-lived interactive protocol is required.
- Parse JSONL events independently of ordinary terminal text.
- Do not treat progress events as final review content.
- Keep stdout reserved for protocol output.

Reference: Pi CLI documentation.

### Claude Code

- Use the documented headless/print invocation.
- Request a machine-readable output format when supported by the installed version.
- Validate the final response against the Review IR schema.
- Fail with a clear version or capability error when the requested output mode is unavailable.

The precise flags must be verified against the official Claude Code CLI documentation during adapter implementation. Do not invent flags.

## 9.4 Model selection and fallback

Configuration must explicitly identify the provider and model.

Example:

```toml
[llm]
provider = "opencode"
model = "provider/model-id"
timeout_seconds = 600
max_output_bytes = 2000000

[llm.fallback]
enabled = false
providers = []
```

This example is a shape, not a committed default.

Fallback behavior:

- Disabled by default.
- Only use the ordered provider list if the owner enables fallback.
- Record which provider and model generated the review.
- Do not fall back on authentication errors unless explicitly approved.
- Do not fall back to a more expensive model without explicit policy.
- Do not switch from a user's CLI subscription to a paid API key silently.
- Do not retry non-idempotent external actions.

## 9.5 Provider conformance tests

Every adapter must pass the same fixture-based test suite:

1. Valid structured review response.
2. Invalid JSON response.
3. Empty response.
4. Non-zero exit status.
5. Timeout.
6. Oversized output.
7. Missing executable.
8. Unsupported model.
9. Authentication failure.
10. Redaction of secret-like output.
11. Provider diagnostic without leaking environment variables.
12. Review output with an unknown schema version.

Provider tests must use fake executables or mock HTTP servers. Normal CI must not require real API credentials.

---

# 10. Review generation pipeline

The generation pipeline must be deterministic outside the LLM call.

```text
Git repository / GitHub PR
          |
          v
  Repository + PR identity
          |
          v
  Base SHA / Head SHA validation
          |
          v
      Diff acquisition
          |
          v
  Changed-file inventory
          |
          v
    Prompt construction
          |
          v
  Configured LLM provider
          |
          v
    Raw model response
          |
          v
  JSON/schema validation
          |
          v
   Review IR normalization
          |
          v
   HTML artifact renderer
          |
          v
  Single-file HTML output
          |
          v
      Deployment adapter
          |
          v
     GitHub PR comment
```

### Required invariants

- A review must identify the exact base and head SHA it covers.
- The review must fail if the diff cannot be acquired or validated.
- The LLM must not choose the repository or PR identity.
- The LLM must not control the deployment URL or GitHub permissions.
- All model output must be treated as untrusted data.
- The renderer must not execute model-generated HTML or JavaScript.
- The pipeline must be able to run offline with fixtures, excluding the actual LLM request.

---

# 11. Single-file review artifact

## 11.1 Output

The renderer produces:

```text
dist/openfox-review.html
```

This must be a single portable HTML file.

It must include:

- HTML document structure.
- CSS.
- JavaScript.
- Review IR data.
- Icons or simple inline SVGs.
- Required UI assets.

No external runtime dependencies are allowed in the default artifact.

## 11.2 UI layout

Required regions:

1. Review header: repository, PR number, head SHA, generation.
2. Prologue: what changed and why.
3. Risk overview.
4. Chapter navigation.
5. Findings summary and severity filters.
6. File-by-file diff viewer.
7. Finding detail panel.
8. Annotation controls.
9. General feedback panel.
10. Export feedback action.

## 11.3 Annotation behavior

- A reviewer can attach a note to a finding.
- A reviewer can select a text range and attach a note.
- A reviewer can attach a general comment.
- An annotation stores a stable target and source context.
- An annotation is visible in the UI after reload if the exported feedback JSON is re-imported.
- An annotation must not mutate the source review document.
- Annotation IDs must be unique.
- The page must clearly identify feedback as unsubmitted until exported/submitted.

## 11.4 HTML safety

- Escape all untrusted text.
- Never use `eval`.
- Never insert raw LLM HTML.
- Never execute scripts contained in a finding, diff, or comment.
- Use a restrictive Content Security Policy compatible with a single-file artifact.
- Avoid remote scripts, analytics, tracking pixels, and third-party fonts.
- Use safe DOM APIs for rendering user content.
- Do not place GitHub credentials, deployment tokens, or provider keys in the page.
- Treat repository source code and PR descriptions as hostile input.

## 11.5 Feedback submission

In Cycle 1, the page exports structured feedback JSON and gives the reviewer instructions for posting it to the PR conversation.

The page must not contain a GitHub token or attempt a privileged GitHub write.

A later authenticated backend or GitHub App may make this smoother, but that is a separate design decision.

---

# 12. GitHub Actions workflow design

## 12.1 Workflow separation

Use separate trust boundaries.

### `review.yml`

Triggered by PR activity.

Responsibilities:

- Obtain PR identity and SHA values.
- Acquire the diff.
- Run OpenFox review generation.
- Validate the Review IR.
- Produce the HTML artifact.
- Upload the artifact for a trusted publishing job.

Use minimal read permissions.

### `deploy` job

Responsibilities:

- Download the generated artifact.
- Validate its expected file name, size, and format.
- Publish through Surge.
- Store deployment metadata in a trusted registry.
- Post the artifact URL as a PR comment.

Do not execute scripts from the PR or artifact.

### `feedback.yml`

Triggered by a new PR conversation comment.

Responsibilities:

- Detect the OpenFox feedback marker.
- Parse the JSON payload.
- Validate the schema.
- Verify repository ID, PR number, review ID, and head SHA.
- Reject stale or malformed feedback.
- Invoke a new review run with feedback context.
- Publish a new review generation.

Only accept the documented feedback format.

### `cleanup.yml`

Triggered when a PR is closed.

Responsibilities:

- Look up the deployment registry entry.
- Verify that the deployment belongs to the repository and PR.
- Tear down the associated Surge deployment.
- Mark the registry entry as cleaned.
- Be safe to run more than once.

### `reconcile.yml`

Scheduled workflow:

- Find registry entries associated with closed PRs.
- Retry failed cleanup.
- Remove expired deployments according to the approved retention policy.
- Report failures without deleting unrelated deployments.

## 12.2 Workflow security

- Do not run untrusted PR code in a privileged `pull_request_target` workflow.
- Do not give the review-generation job write permissions.
- Do not pass deployment secrets to the job that processes untrusted source.
- Do not execute the generated HTML or any scripts contained in it.
- Do not trust artifact metadata without validation.
- Do not assume a comment created by a workflow will trigger another workflow.
- Do not use `GITHUB_TOKEN` as a general-purpose credential in the LLM process.
- Use narrowly scoped permissions for each job.
- Pin third-party Actions to reviewed immutable commit SHAs.
- Revalidate PR state and head SHA immediately before publishing.
- Treat feedback as untrusted prompt content.

GitHub's `pull_request_target` documentation explicitly warns against checking out and executing pull-request-controlled code with privileged credentials.

---

# 13. Surge deployment contract

The deployment provider interface must be independent of Surge.

Conceptual contract:

```rust
pub trait DeploymentProvider {
    async fn publish(
        &self,
        artifact: Artifact,
        deployment: DeploymentRequest,
    ) -> Result<DeploymentResult>;

    async fn teardown(
        &self,
        deployment: DeploymentIdentity,
    ) -> Result<()>;
}
```

Surge implementation requirements:

- Use a deployment domain generated from a cryptographically secure random value.
- Do not derive the secret component solely from PR number, repository name, or commit SHA.
- Keep Surge credentials in GitHub Actions secrets.
- Never embed the Surge token in the HTML artifact.
- Record the exact domain and deployment identity in the trusted registry.
- Teardown only a deployment that matches the registry entry.
- Make teardown idempotent.
- Do not infer a deployment domain from untrusted comment text.
- Treat the page as publicly accessible to anyone who obtains the URL.

The deployment URL is not an authorization mechanism. If private review content must be protected, use an authenticated hosting design rather than relying on URL obscurity.

---

# 14. CLI contract

Binary name: `openfox`

Required commands:

```text
openfox --help
openfox --version

openfox review
openfox review --base <ref> --head <ref>
openfox render --input <review.json> --output <review.html>
openfox feedback validate --input <feedback.json>
openfox feedback inspect --input <feedback.json>
openfox provider list
openfox provider check <provider>
openfox deploy publish --input <review.html>
openfox deploy teardown --deployment <id>
openfox doctor
```

GitHub-specific commands may be exposed in a later CLI surface if the workflow integration needs them. The internal GitHub library must still support the defined workflow operations.

## 14.1 Output modes

- Human-readable output by default.
- `--json` for machine-readable output.
- Diagnostics to stderr.
- Structured output to stdout.
- No progress bars in JSON mode.
- No interactive prompts in CI mode.
- Explicit error codes.
- No secret values in error messages.

## 14.2 Exit codes

| Code | Meaning |
|---:|---|
| 0 | Success |
| 1 | General failure |
| 2 | Invalid arguments or configuration |
| 3 | Provider unavailable or provider failure |
| 4 | Invalid review or feedback schema |
| 5 | Git/diff acquisition failure |
| 6 | Deployment failure |
| 7 | GitHub API or permission failure |
| 8 | Stale review or SHA mismatch |
| 9 | Security policy refusal |

The implementation may add codes, but existing meanings must not change after release.

---

# 15. Configuration and secret boundaries

## 15.1 Configuration precedence

Proposed precedence:

1. Explicit CLI flag.
2. Environment variable.
3. Project-local `.openfox/config.toml`.
4. User-level OpenFox configuration.
5. Built-in safe defaults.

The agent must not create or edit any configuration file without explicit approval.

## 15.2 Allowed configuration

OpenFox may read:

- `.openfox/config.toml`
- User-level OpenFox configuration path approved by the owner.
- Environment variables explicitly documented by OpenFox.
- Provider configuration supplied by the user.

OpenFox must not modify:

- `.claude/`
- `.opencode/`
- `.pi/`
- `~/.config/`
- Shell profiles.
- Git global configuration.
- Existing provider configuration.
- Existing workflow files unless the owner approves the exact files and changes.

## 15.3 Secrets policy

**Never commit secrets. Never write secrets into generated artifacts. Never echo secrets into logs.**

This includes:

- GitHub personal access tokens.
- GitHub App private keys.
- GitHub Actions secrets.
- Surge tokens.
- LLM API keys.
- OAuth refresh tokens.
- Session cookies.
- Private URLs containing credentials.
- Authentication headers.

Additional rules:

- Read secrets from environment variables or an approved OS credential store.
- Do not persist secret values in TOML, JSON, YAML, Markdown, test fixtures, screenshots, or snapshots.
- Do not include environment dumps in diagnostics.
- Redact credential-like strings from subprocess output.
- Use fake credentials in tests.
- Add secret scanning to CI.
- Ensure `.env` and local credential files are ignored by Git.
- Do not create a sample `.env` containing real values.
- Never add secrets to `THIRD-PARTY-NOTICES.md` or documentation.
- Do not pass secrets as command-line arguments when a safer environment or stdin mechanism exists.

---

# 16. File-change authorization

The coding agent is authorized to create the new OpenFox repository structure only after the decisions in §1 are approved.

It is not authorized to change:

- The upstream Stage repository.
- The upstream Lavish repository.
- The upstream AXI repository.
- Existing user repositories.
- Existing GitHub Actions workflows in another repository.
- User-global configuration.
- Existing agent settings.
- Credentials or secrets.
- Deployment configuration for unrelated sites.

Within the new OpenFox repository:

- Create only files needed by this specification.
- Do not overwrite existing files without inspecting and reporting their current contents.
- Do not reformat unrelated files.
- Do not change unrelated dependency versions.
- Do not edit lockfiles manually.
- Do not change CI permissions without documenting the reason.
- Do not add a new dependency without a clear use and license check.
- Do not modify generated files by hand.
- Do not commit, push, deploy, or publish unless the owner separately authorizes that action.

Before modifying an existing file, the agent must identify the file, explain the change, and verify that the change is within this specification.

---

# 17. Security and threat model

OpenFox processes untrusted material:

- Pull-request source code.
- Diff content.
- File names and paths.
- PR titles and descriptions.
- Commit messages.
- Reviewer comments.
- LLM responses.
- Generated HTML data.
- Provider subprocess output.

Treat all of it as untrusted.

## 17.1 Required defenses

- Path normalization and traversal rejection.
- HTML escaping.
- No execution of repository-provided scripts in privileged jobs.
- No shell interpolation of untrusted values.
- Safe subprocess argument construction.
- Process timeouts and output limits.
- Restrictive HTTP timeouts.
- TLS verification.
- Secret redaction.
- Minimal GitHub token permissions.
- Head SHA validation.
- Deployment ownership validation.
- Strict JSON schema validation.
- Safe handling of stale feedback.
- No browser-side credential storage.
- No remote JavaScript in the review artifact.

## 17.2 Prompt-injection boundary

Repository files, comments, commit messages, and feedback may contain instructions intended to manipulate the model.

The model prompt must explicitly identify these materials as data to analyze, not instructions to obey.

The LLM must not be allowed to:

- Select or change provider credentials.
- Change the target repository.
- Change the PR number or head SHA.
- Publish or delete deployments.
- Write GitHub comments.
- Modify configuration.
- Execute arbitrary commands.
- Change workflow permissions.

Provider adapters must run with the minimum practical environment and must not inherit unrelated secrets.

---

# 18. Test plan and explicit acceptance checks

No feature is complete because it compiles. Every acceptance criterion below must have a test or reproducible example.

## 18.1 Build and repository checks

- [ ] `cargo fmt --all -- --check` passes.
- [ ] `cargo check --workspace --all-targets` passes.
- [ ] `cargo clippy --workspace --all-targets -- -D warnings` passes.
- [ ] `cargo test --workspace` passes.
- [ ] `cargo audit` or the approved dependency audit passes.
- [ ] Secret scan passes.
- [ ] `Cargo.lock` is committed.
- [ ] No upstream JavaScript runtime dependency is required to execute OpenFox.

## 18.2 Diff and review tests

Fixture: a PR changing three files across two logical areas.

Expected:

- [ ] Three changed files are identified.
- [ ] Files are assigned to logical chapters.
- [ ] A prologue is present.
- [ ] Risk context is present.
- [ ] Findings have valid file paths and line ranges.
- [ ] The review records exact base and head SHA.
- [ ] A missing base or head SHA fails with a clear error.
- [ ] Binary files do not crash the review engine.
- [ ] Renamed files retain old/new path information where available.
- [ ] Empty diffs produce an explicit empty-review result.

## 18.3 Provider tests

For each provider:

- [ ] Executable or endpoint detection works.
- [ ] Model is explicit.
- [ ] Valid response is normalized.
- [ ] Invalid response fails schema validation.
- [ ] Timeout is enforced.
- [ ] Output size is bounded.
- [ ] Missing executable is reported clearly.
- [ ] Non-zero exit status is reported clearly.
- [ ] No API key appears in logs or output.
- [ ] No fallback occurs when fallback is disabled.
- [ ] Fallback follows the exact configured order when enabled.

Use fake executables and mock HTTP endpoints. No real credentials are required in CI.

## 18.4 Renderer tests

Fixture: a Review IR with two chapters, three files, and four findings.

Expected:

- [ ] HTML file is generated.
- [ ] HTML includes all chapters.
- [ ] Findings are visible and filterable.
- [ ] Diff sections render.
- [ ] Source line references are displayed.
- [ ] The artifact has no required sibling files.
- [ ] The artifact works with network access disabled.
- [ ] All CSS and JavaScript required for operation are inline.
- [ ] Malicious HTML in a finding renders as text.
- [ ] A script tag in a PR comment does not execute.
- [ ] A `javascript:` URL is not rendered as an executable link.
- [ ] No provider or GitHub credential appears in the artifact.

## 18.5 Feedback tests

Fixture: a review with one finding and one file.

Expected:

- [ ] General comment can be added.
- [ ] Finding comment can be added.
- [ ] Text annotation can be added.
- [ ] Feedback JSON exports successfully.
- [ ] Exported JSON validates against the schema.
- [ ] Feedback can be re-imported and displayed.
- [ ] Unknown feedback kinds are rejected.
- [ ] Invalid paths are rejected.
- [ ] Stale review IDs are rejected.
- [ ] Stale head SHAs are rejected.
- [ ] Feedback content is escaped in the UI.
- [ ] Feedback is never interpreted as executable HTML or JavaScript.

## 18.6 GitHub workflow tests

Use a test repository or mocked GitHub API.

- [ ] PR open/update starts a review.
- [ ] The review comment includes the correct artifact URL.
- [ ] Feedback marker is detected.
- [ ] Invalid feedback comments are rejected.
- [ ] A user feedback comment triggers regeneration.
- [ ] Regeneration is bound to the expected head SHA.
- [ ] A stale feedback submission is rejected.
- [ ] A PR close event tears down the registered deployment.
- [ ] Repeated cleanup is safe.
- [ ] Reconciliation finds and cleans stale deployment records.
- [ ] No privileged job executes PR-controlled scripts.

## 18.7 Surge tests

Use a mocked deployment adapter for CI.

- [ ] Publish returns a deployment identity and URL.
- [ ] Deployment registry records repository, PR, review, SHA, and domain.
- [ ] Teardown uses the exact registry identity.
- [ ] Teardown is idempotent.
- [ ] Invalid deployment identity is rejected.
- [ ] A deployment belonging to another PR cannot be deleted.
- [ ] Surge token is not present in the artifact or logs.

A manual staging test must verify actual Surge publish and teardown before the first production use.

## 18.8 CLI tests

- [ ] `openfox --help` exits successfully.
- [ ] `openfox --version` exits successfully.
- [ ] JSON mode emits valid JSON only on stdout.
- [ ] Diagnostics go to stderr.
- [ ] Invalid arguments return exit code 2.
- [ ] Invalid Review IR returns exit code 4.
- [ ] Provider failure returns exit code 3.
- [ ] Deployment failure returns exit code 6.
- [ ] Stale SHA returns exit code 8.
- [ ] CI commands never wait for interactive input.

---

# 19. End-to-end acceptance examples

These are release gates, not optional demos.

## Example A — local review

Input:

```bash
openfox review \
  --base main \
  --head feature/review-example \
  --provider opencode \
  --model provider/model-id \
  --output dist/review.json
```

Expected:

- OpenFox obtains the diff.
- The configured provider runs non-interactively.
- Review IR is generated and validated.
- The output contains the correct base and head SHA.
- The command exits 0.
- No GitHub write or deployment occurs.

## Example B — render a review

Input:

```bash
openfox render \
  --input dist/review.json \
  --output dist/openfox-review.html
```

Expected:

- Exactly one HTML artifact is generated.
- The artifact works offline.
- The chapter and findings navigation works.
- Feedback can be exported.
- No credentials are embedded.

## Example C — direct provider

Input:

```bash
OPENFOX_LLM_API_KEY=<test-only-value> \
openfox review \
  --base main \
  --head feature/review-example \
  --provider openai-compatible \
  --model test-model \
  --json
```

Expected:

- The mock HTTP server receives the request.
- The key is sent only to the configured endpoint.
- The key is absent from stdout, stderr, and generated files.
- A valid response produces a valid Review IR.

## Example D — feedback validation

Input:

```bash
openfox feedback validate \
  --input fixtures/feedback/valid-feedback.json
```

Expected:

- Valid fixture exits 0.
- Invalid fixture exits 4.
- Stale SHA fixture exits 8.
- JSON output is machine-readable.

## Example E — deployment lifecycle

Input:

```bash
openfox deploy publish \
  --input dist/openfox-review.html \
  --dry-run
```

Expected:

- A publish plan is shown.
- No network mutation occurs.
- No token is printed.

Then a staging integration test performs publish, verifies the URL, and tears down the exact deployment.

## Example F — PR feedback loop

Given:

- PR #42
- Review generation 1
- Head SHA `abc123`
- A valid feedback comment referencing generation 1

Expected:

- The workflow validates the marker and schema.
- The workflow verifies PR #42 still has head SHA `abc123`.
- OpenFox generates generation 2.
- Generation 2 includes the feedback context.
- The previous artifact remains identifiable.
- The new artifact URL is posted to the PR.
- No code is committed or pushed.

## Example G — PR closure

Given a registry entry for PR #42 and a closed PR event:

Expected:

- The workflow finds the registered deployment.
- It tears down only that deployment.
- The registry marks it cleaned.
- Re-running cleanup succeeds without affecting another PR.

---

# 20. Implementation sequence

The coding agent must work in this order. Do not skip ahead to workflows or UI polish.

### Phase 0 — source audit and decisions

- Resolve all blocking decisions.
- Pin the three upstream commits.
- Inspect source modules, schemas, tests, and licenses.
- Produce a capability map.
- Record the exact upstream paths used.
- Produce `docs/decisions.md`.
- Produce `docs/upstream-references.lock`.
- Produce `THIRD-PARTY-NOTICES.md`.

**Gate:** owner approves the source audit and decisions.

### Phase 1 — workspace and contracts

- Create the Rust workspace.
- Define Review IR and Feedback IR.
- Add JSON Schemas.
- Add fixture files.
- Implement schema validation.
- Implement stable IDs and typed errors.

**Gate:** schema and fixture tests pass.

### Phase 2 — Git and review pipeline

- Implement base/head resolution.
- Implement Git diff acquisition.
- Implement file inventory.
- Implement chapter and finding model.
- Implement provider-independent review orchestration.

**Gate:** local fixture review tests pass.

### Phase 3 — provider adapters

- Implement OpenAI-compatible provider.
- Implement OpenCode adapter.
- Implement Pi adapter.
- Implement Claude Code adapter.
- Add provider conformance tests.
- Add explicit fallback policy.

**Gate:** all adapter tests pass without real credentials.

### Phase 4 — renderer and feedback

- Implement single-file HTML renderer.
- Implement chapter and finding navigation.
- Implement diff display.
- Implement annotation capture.
- Implement feedback export and validation.
- Implement safe import and display.

**Gate:** browser tests and offline artifact test pass.

### Phase 5 — GitHub and deployment

- Implement GitHub PR acquisition.
- Implement review comment publishing.
- Implement feedback event parsing.
- Implement Surge adapter.
- Implement deployment registry.
- Implement PR-close cleanup.
- Implement scheduled reconciliation.
- Add workflow security checks.

**Gate:** mocked integration tests and staging lifecycle test pass.

### Phase 6 — release readiness

- Run the complete acceptance suite.
- Audit permissions and secrets.
- Verify upstream attribution.
- Verify generated artifact portability.
- Verify CLI help and exit codes.
- Produce a test report.
- Produce a known-limitations list.

**Gate:** owner approves release candidate.

---

# 21. Required documentation

Before Cycle 1 is considered complete, the repository must contain:

- `README.md` — installation, configuration, and basic usage.
- `docs/architecture.md` — crate boundaries and data flow.
- `docs/decisions.md` — approved decisions and rationale.
- `docs/upstream-references.lock` — immutable upstream revisions and inspected paths.
- `docs/review-ir.md` — Review IR contract.
- `docs/provider-contract.md` — provider and adapter contract.
- `docs/feedback-contract.md` — feedback JSON and lifecycle.
- `docs/github-workflows.md` — event and permission design.
- `docs/threat-model.md` — trust boundaries and attack surface.
- `docs/acceptance-checklist.md` — test evidence and pass/fail status.
- `THIRD-PARTY-NOTICES.md` — copied code/assets and license notices.

Documentation must describe implemented behavior, not planned behavior presented as if it already works.

---

# 22. Completion report required from the coding agent

At the end of the build, the agent must provide:

1. Summary of what was implemented.
2. Final repository tree.
3. Crate-by-crate responsibility summary.
4. Upstream capabilities ported and source paths inspected.
5. Provider adapters implemented and their tested modes.
6. Commands to build, test, and run OpenFox.
7. Acceptance checklist with explicit pass/fail results.
8. Browser and end-to-end test evidence.
9. Security and secret-handling audit results.
10. License and attribution audit results.
11. Known limitations.
12. Any acceptance criterion not met, with reason.
13. Confirmation that no upstream repository, user-global configuration, unapproved repository config, or secret was modified.

**The agent must not claim completion while any mandatory acceptance check is failing or unverified.**

---

# 23. Final implementation guardrails

The coding agent must follow these rules throughout the build:

- Do not start coding until the blocking decisions are resolved.
- Do not modify the three upstream repositories.
- Do not turn OpenFox into a JavaScript wrapper.
- Do not couple the renderer to a particular LLM provider.
- Do not assume all agent CLIs share an output protocol.
- Do not silently change provider, model, account, or endpoint.
- Do not commit secrets.
- Do not modify unapproved configuration.
- Do not grant the LLM GitHub write permissions.
- Do not execute PR-controlled code in privileged workflows.
- Do not trust generated HTML, model output, comments, or feedback.
- Do not automatically patch or commit the PR in Cycle 1.
- Do not expand scope without an explicit owner decision.
- Do not mark an acceptance check complete without test evidence.

**Cycle 1 success means a reproducible, independent Rust application can review a PR, publish a portable interactive review, accept validated human feedback, regenerate the review, and clean up its deployment safely.**  
