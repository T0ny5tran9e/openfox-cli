# openfox-agent — provider contract

Provider trait, config resolution, fallback policy, adapters. Invocation pin truth: [docs/agent-integration.md](../../docs/agent-integration.md). Parent: [/AGENTS.md](../../AGENTS.md).

## WHERE TO LOOK

| Concern | File |
|---|---|
| Bounded-call wrapper, trait | `src/lib.rs` (`generate_review_bounded`) |
| Config precedence + env vars | `src/config.rs` |
| Pinned OpenCode adapter | `src/opencode.rs` |
| Fallback policy | `src/fallback.rs`, `src/provider.rs` |

## CONVENTIONS (traps)

- Bounds live in the wrapper, never per-adapter: `generate_review_bounded` enforces per-request timeout and `max_output_bytes` around ANY provider and sanitizes diagnostics/errors. The OpenCode adapter additionally enforces its own hard caps while reading (`MAX_STDOUT_BYTES` 16 MiB -> `OutputTooLarge`; stderr retained 1 MiB, excess drained/discarded) and wraps its timeout around the whole interaction (stdin write + concurrent drains + wait, first error cancels siblings) — see `src/opencode.rs` `run_capture`. The unclaimed claude/pi adapters wrap `wait_with_output` in a timeout but drain stdin/stdout/stderr non-concurrently (claude writes stdin before its timeout starts); do not copy that pattern into new adapters.
- Config precedence: flag > env (`OPENFOX_LLM_*`) > project `.openfox/config.toml` > user config > defaults. Provider and model are explicit with **no default** (D5); fallback is disabled by default with its ordered list inert (D6).
- Config files are read, never written. Config stores the API-key env var *name*, never key material; keys are read at runtime and held in redacted `SecretString`.
- Only the OpenCode adapter is claimed for local Mode B v1, pinned to observed v1.19.6 behavior (`opencode run --format json`, prompt on stdin then closed, NDJSON last-text/step_finish extraction). The `direct` OpenAI-compatible adapter is the claimed CI provider (HTTPS POST `/chat/completions`, key env-only SecretString, strict JSON schema, hard pre-call cost/call/token ceiling fail-closed). `claude`/`pi` remain present-but-unclaimed — do not document or sell them as supported without verification. OpenCode v2 is likewise unclaimed: doctor reports major/`--standalone`/`unclaimed-v2`, and the experimental standalone opt-in (`OPENFOX_LLM_OPENCODE_STANDALONE` / TOML `opencode_standalone`, default off) exists without auto-detection — see ADR-0030 and the isolated spike at `openfox-opencode-v2-spike/`; do not claim v2 support until repeated end-to-end success is demonstrated. Never pass `--auto`.
- Mode A (in-session `/openfox-partition`) starts no nested process and does not use this contract.

## ANTI-PATTERNS

- Never pass secrets in argv (e.g. `--api-key` is process-visible) — env only, via child environment.
- Never build a shell string for a spawn; argv array only.
- Never fall back on authentication errors; never silently switch provider/model/account outside the explicit fallback pool. A named agent/model is used exactly or a structured error is returned.

## COMMANDS

```bash
cargo test -p openfox-agent                  # incl. conformance + direct suites
cargo test -p openfox-agent --test conformance
```
