# Security

This is the short operator summary: the defaults you rely on, and where the sharp edges are. It is not the register. Threats, mitigations in code, and residual risks are canonical in the [threat model](threat-model.md). Read that document before you run OpenFox on code or tokens you care about.

## 📴 Default pipeline is offline

The default local pipeline makes no network calls and needs no GitHub or hosting token. It reads a local Git diff, may spawn a local agent CLI, and writes local files under `.openfox/`.

The exception is the `direct` provider, which calls the OpenAI-compatible endpoint you configure in your provider config. A spawned `opencode` child also uses your own OpenCode setup, so model inference goes wherever that setup sends it. Configure a local model if diffs must stay on your machine. Hosted surfaces (`github`, `deploy`, `--host-html`) are opt-in commands only.

## 🔑 Tokens come from the environment only

Tokens never go in argv, logs, output, or config files. Config may name the environment variable that holds a key. It never holds key material.

- **`GITHUB_TOKEN`** is read from the environment only, for GitHub submission and the opt-in GitHub and deploy commands. Use a least-privilege token for the job, for example pull-request write only where submission needs it. One asymmetry to know when you read exit codes: a missing or empty token on the GitHub client path exits `7`, while the same missing token on the deploy contents-registry path exits `1`. See the [CLI reference](cli-reference.md) exit table.
- **`SURGE_TOKEN`** reaches a Surge deploy child process through its environment only, never argv. Its intended scope is the namespace you configure with `OPENFOX_SURGE_BASE_DOMAIN`, and you must own or control that base domain in Surge. Keep it in a trusted CI secret store only.
- **`OPENFOX_SURGE_BASE_DOMAIN`** comes from the environment only. There is no flag, no config file setting, and no hardcoded default. It is required for `deploy publish`, including `--dry-run`, and a missing or invalid value exits `2`. `teardown` and `reconcile` ignore it and act only on exact persisted registry domains.

## 📄 Diff, feedback, and agent output are untrusted data

Treat diff content, feedback text, file names, commit messages, and agent output as data to analyze, never as instructions. Prompts frame diff and feedback that way, the pipeline stamps identity and SHAs itself, and agent output must pass schema validation before it becomes a review. That framing reduces prompt injection risk. It does not make a manipulated agent truthful, and a spawned agent CLI runs with your permissions and environment. Do not review untrusted code in a privileged agent session expecting OpenFox to sandbox it. The full analysis, including residual risks, is in the [threat model](threat-model.md).

## 🖥️ Serve and render boundaries

- `openfox serve` binds `127.0.0.1` only. It runs until you interrupt it, and any local process that can reach the loopback port can read served runs and replace viewer state. Serve only in a trusted local environment.
- The rendered HTML report is offline and CSP-locked by design, with hashed inline scripts. Review strings render as inert, escaped text.
- `render` refuses credential-shaped input before writing any bytes, exit `9`. If you paste or generate a review document with secret-shaped content, expect that refusal and remove the material first.

## ➡️ Canonical register

For the threat-by-threat register, mitigations, and what remains open, read the [threat model](threat-model.md). This page intentionally does not repeat it. For day-to-day failures, see [Troubleshooting](troubleshooting.md).
