# Provider and agent adapter contract

This contract covers how OpenFox v1 gets review content from an agent. It is the slim local-first version. The governing specification is `docs/spec.md` (Section 6), the pinned OpenCode detail lives in `docs/agent-integration.md`, and the code lives in `crates/openfox-agent/`. v1 claims one path: Mode B spawns the installed OpenCode CLI. Other adapters in the crate follow the **same trait, later** and are summarized at the end only so their shapes are on record.

## 🤝 Shared rules for every adapter

- **Claimed path.** The Claude, Pi, and direct adapters exist in code, but only the OpenCode adapter is the claimed and verified v1 path. The other three are present but unclaimed and may break; their brief shapes below are on record only.
- **Trait shape.** Each adapter implements `ReviewProvider` (`id`, `capabilities`, `generate_review`) and returns a `ProviderResponse` with text, provider ID, optional model ID, duration, optional token usage, optional subprocess exit status, and bounded diagnostics. Production callers use `generate_review_bounded`, which applies the timeout and output cap around any adapter and sanitizes diagnostics and errors against caller secrets.
- **Defaults.** Timeout defaults to 600s and the output cap to 2,000,000 bytes (`DEFAULT_TIMEOUT_SECS`, `DEFAULT_MAX_OUTPUT_BYTES` in `crates/openfox-agent/src/config.rs`). Config precedence is flag, then `OPENFOX_LLM_*` environment, then project `.openfox/config.toml`, then user config, then those defaults. Config files are read, never written.
- **No shell, no prompt in argv.** Subprocess adapters build an argv array and spawn directly. The prompt goes on stdin and stdin is closed after the write. Stdout and stderr are captured separately. Stderr becomes bounded diagnostics only, never review content.
- **No silent fallback.** A missing binary, a non-zero exit, a timeout, oversized output, or unusable output is a provider error and the command fails. OpenFox never substitutes another agent, model, or direct API call on its own. (An explicitly configured fallback list is operator intent, not a silent default, and auth failures stop any such chain.)
- **Secret sanitization.** API keys are read at runtime from the variable named by `api_key_env` and held in a redacted wrapper (`SecretString`). Keys are never argv, never in config files, and never in errors or diagnostics. The bounded wrapper re-sanitizes error and diagnostic text against the caller's known secrets.

## 🤖 OpenCode adapter (the v1 path)

Pinned to OpenCode `run` behavior, currently v1.19.6[^opencode-cli]:

- **Invocation.** `opencode run --format json`, with `--model <provider/model>` added only when the operator supplied a model. When no model is supplied, no `--model` flag is passed and OpenCode uses its own configured default. OpenFox invents no model.
- **Prompt delivery.** Prompt bytes on stdin, then stdin closed. EOF ends the prompt. The prompt never appears in argv.
- **Working directory.** The child current directory is the target project; it is the only mechanism (no `--dir` argv is passed).
- **Output.** `--format json` emits NDJSON, one JSON event per line. The adapter keeps only the last text event's `part.text`; non-JSON lines are skipped as noise and other part types contribute no review content.
- **Exit codes.** Exit `0` means stdout may be read (and must still pass schema validation). Any non-zero exit is a provider error. Partial output from a failed run is never treated as a review.
- **Bounds.** The 600s default timeout and 2,000,000 byte output cap apply. The adapter timeout wraps the whole interaction (from immediately after spawn) and covers the stdin write and the concurrent stdout/stderr drains; a run exceeding it is killed and reported as an error, and the first error from any direction cancels the others. Collected stdout is hard-capped while reading (16 MiB, `MAX_STDOUT_BYTES`) so a misbehaving child cannot grow memory without bound; retained stderr is capped at 1 MiB with excess drained and discarded. Oversized assembled text fails as a provider error and never reaches the validator. The experimental `--standalone` opt-in (`OPENFOX_LLM_OPENCODE_STANDALONE=true` or `opencode_standalone` in `[llm]`, default off) inserts `--standalone` after `run` for OpenCode v2 CI private-server mode; it is not v2 support, and `--auto`/`--archived` are never passed. Formatted diffs over 32 KiB use segmented generation (deterministic 24 KiB file chunks + consolidation + ≤2 repair rounds) instead of one giant prompt; smaller diffs are unchanged.
- **Auth.** OpenCode reads its own configuration and auth state. OpenFox passes no credentials of its own to the child.

Mode A (agent-native inside a current OpenCode session, `/openfox-partition`) uses none of this. No child process starts, so there is nothing to time out or capture.

## 🧩 Claude and Pi subprocess shapes (brief)

Both exist in `crates/openfox-agent/` behind the same trait. They are not the claimed v1 path.

- **Claude Code** (`claude.rs`). `claude -p --output-format json --permission-mode dontAsk --allowedTools "Read,Glob,Grep,Bash(git diff *)"`, plus `--model` only when a non-empty model was supplied and the probed build supports it. Prompt on stdin. Stdout is one JSON payload whose `result` field is the response text. The allowlist is read-only by design: no write or edit tools, no bare `Bash`, no skip-permissions flag.
- **Pi** (`pi.rs`). `pi --print --no-session --no-context-files --no-extensions --no-tools`, with the model ID passed verbatim to `--model` when required. Prompt on stdin with no positional message. Print mode writes the final assistant text to stdout. JSON and RPC modes are not implemented.

## 🌐 Direct provider (brief)

The direct adapter (`direct.rs`) sends a Chat Completions request to a configured OpenAI-compatible endpoint over HTTPS by default (`http://` endpoints are also accepted), with the key read from the config-named environment variable and sent only as the `Authorization` header. It requests strict structured output and fails with a typed capability error when the endpoint cannot provide it. It never downgrades to prose parsing silently. v1 does not require a direct API key, and the standalone CLI path above does not depend on this adapter.

## 🚦 Exit-code classes

Provider failures are exit `3`. The surrounding CLI classes are:

| Code | Class |
|---|---|
| `0` | Success |
| `1` | General failure |
| `2` | Argument or configuration error |
| `3` | Provider or agent failure |
| `4` | Schema validation failure |
| `5` | Git or diff failure |
| `6` | Degraded quality (outputs written) |
| `7` | GitHub API or permission failure |
| `8` | Stale feedback (wrong generation or head SHA) |
| `9` | Security refusal, such as credential-shaped render input |

[^opencode-cli]: [OpenCode CLI documentation](https://opencode.ai/docs/cli/)
