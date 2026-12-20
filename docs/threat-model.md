# OpenFox Threat Model

OpenFox treats all of the following as untrusted: PR source, diff content, file names and paths, PR titles and descriptions, commit messages, reviewer comments, LLM responses, generated HTML data, feedback JSON, and provider subprocess output.

## Implemented defenses

- **Path and schema validation.** Repository-relative normalized paths only; traversal rejected. Strict serde (`deny_unknown_fields`) plus generated JSON Schemas; unknown schema versions fail closed. Finding lines are validated against diff hunks.
- **HTML safety.** All IR text escaped in text and attribute contexts; IR strings are never used as `href`/`src` values; embedded JSON is unicode-neutralized; hash-only CSP (`default-src 'none'`, per-script/per-style SHA-256); no `eval`, `innerHTML`, remote scripts, fonts, or analytics. Credential-shaped IR is refused before render (exit 9).
- **Subprocess safety.** Argv arrays only (no shell interpolation), prompts on stdin, separate stdout/stderr, adapter timeouts (`kill_on_drop`) plus the bounded wrapper's timeout and `max_output_bytes` cap, diagnostics sanitized against caller secrets with redacted `Debug`/`Display` secret wrappers.
- **Prompt-injection boundary.** Prompts frame diff, comments, and feedback as data to analyze, never instructions. The model cannot select credentials, repository, PR, SHAs, deployments, comments, configuration, commands, or permissions; identity is stamped by the pipeline and mismatches fail closed.
- **Secrets.** Keys read at runtime from the config-named environment variable only; never argv, config files, artifacts, logs, or error text. CI runs `cargo audit`, `cargo deny check`, and pinned gitleaks (one planted-fixture fingerprint allowlisted in `.gitleaksignore`).
- **Workflow boundaries.** No `pull_request_target`; generation jobs are read-only and secretless for deployment; the deploy workflow shell revalidates live PR state/head SHA via `gh api` before publishing, while CLI `deploy publish` cross-checks `--expected-head-sha` and repo/PR against the IR only and never fetches live PR state; registry writes go only through the literal `main` contents store by default (`--registry-branch` override; cleanup/reconcile pass the live default branch, deploy publish does not) with a SHA precondition; teardown resolves only exact registry identity.
- **Configuration boundary.** Precedence CLI flag > environment > project `.openfox/config.toml` > user config > safe defaults. OpenFox reads config files but never writes them, and never modifies `.claude/`, `.opencode/`, `.pi/`, `~/.config/`, shell profiles, or git configuration.

## Residual risks

- **D8 public-link model.** Published pages are public to anyone holding the URL. URL obscurity is not authentication; confidential content must never be placed in an artifact.
- **Provider subprocess trust.** CLI adapters execute the user's installed agent binaries; they inherit that binary's trust level. Arguments are fixed per adapter (Pi `--no-tools`, Claude read-only allowlist), but a compromised local binary is out of scope.
- **Fork PR secret gate.** Fork PRs cannot access provider secrets, so generation/regeneration is skipped until a maintainer dispatch; this is a deliberate availability trade-off, not a bypass.

## Surge token pattern scoping unverified — full-access token risk (Todo 20)

- Finding: upstream Surge documents per-token domain pattern scoping (`surge tokens add --domain '*.previews.example.com'`, probed in Surge 0.59.0 help). A pattern like `*.surge.sh` would bound a CI token to OpenFox's `pr-<n>-<label>.surge.sh` deployments, but random per-PR labels make single-domain tokens impossible, so the apex wildcard is the only useful scope. That exact pattern was NOT probed live in Todo 20: no `SURGE_TOKEN` was provisioned in the execution environment (`unverified-limitation: SURGE_TOKEN not provisioned; G5 remains mock-based`).
- Risk until probed: the deploy credential must be assumed to be a FULL-ACCESS Surge account token. Anyone obtaining it can publish to, claim, or tear down ANY domain on the account — blast radius far beyond OpenFox deployments. Registry identity gating in `fox-deploy` prevents OpenFox itself from tearing down foreign deployments, but it does not contain a leaked full-access token.
- Mitigations in place (Todo 20): token lives only in the child process environment at spawn, is never argv/logged/embedded in artifacts, and is redacted from all error/diagnostic text; trusted jobs must refuse to spawn when it is absent. Placement (trusted deploy job only, never the review job) is Todo 21's workflow contract.
- Required before first production use: provision a staging/deploy-account token, probe `surge tokens add --domain '*.surge.sh'` (and a full publish/teardown staging cycle per spec §18.7). If the apex pattern is refused, this risk acceptance must be revisited explicitly (dedicated low-value account or accept full-access exposure) rather than carried silently.
