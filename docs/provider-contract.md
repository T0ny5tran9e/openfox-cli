# Provider and Adapter Contract

All four providers are implemented in `crates/fox-llm` and pass the shared conformance suite (46 applicable cases PASS, 2 recorded N/A for the HTTP provider's different taxonomy; evidence `target/test-logs/g3.txt`). Per-adapter detail sections follow below.

## Implemented contract

- **Two execution families (spec §9.1).** `openai-compatible` sends a structured Chat Completions request over HTTPS (reqwest/rustls) to the configured endpoint. `opencode`, `pi`, and `claude-code` run the already-installed agent CLI as a subprocess with an argv array, prompt on stdin, and separately captured stdout/stderr.
- **Trait (spec §9.2).** `ReviewProvider` exposes `id`, `capabilities`, and `generate_review`; production callers use `generate_review_bounded`, which enforces the per-request timeout and `max_output_bytes` cap around any impl and sanitizes diagnostics and errors against caller secrets. `ProviderResponse` carries text, provider ID, optional model ID, duration, optional token usage, optional subprocess exit status, and bounded diagnostics. No raw secret is stored in response metadata. Every `ProviderError` variant maps to CLI exit code 3.
- **Config (spec §9.1, §9.4, §15.1; D5, D6).** Precedence flag > env (`OPENFOX_LLM_*`) > project `.openfox/config.toml` > user config > safe defaults (timeout 600s, output cap 2,000,000 bytes). Provider and model have no default (D5). On the review path, missing either fails with exit 2 naming the field. `doctor` and `provider list` instead report a missing required field as state and exit 0 (malformed config still exits 2 there). `provider check` exits 0 when the provider is present, 3 when it is absent or unavailable, and 2 for an unknown provider name or malformed config. The API key is read at runtime from the config-named environment variable (`api_key_env`) into a redacted wrapper; it is never written to config or printed. TOML `deny_unknown_fields` fails closed on typos; config files are read, never written.

Environment variables (env layer of the precedence above, plus the user-config and deploy token variables):

| Variable | Meaning |
|---|---|
| `OPENFOX_LLM_PROVIDER` | Provider name. |
| `OPENFOX_LLM_MODEL` | Model ID. |
| `OPENFOX_LLM_BASE_URL` | API base URL for the direct provider. |
| `OPENFOX_LLM_API_KEY_ENV` | Holds a variable NAME, e.g. `OPENAI_API_KEY`; there is no `OPENFOX_LLM_API_KEY` variable. |
| `OPENFOX_LLM_TIMEOUT_SECONDS` | Request timeout in seconds. |
| `OPENFOX_LLM_MAX_OUTPUT_BYTES` | Output-size cap in bytes. |
| `OPENFOX_LLM_FALLBACK_ENABLED` | Enables fallback (`true`/`false` only). |
| `OPENFOX_LLM_FALLBACK_PROVIDERS` | Comma-separated fallback provider list. |
| `OPENFOX_USER_CONFIG` | User config file path override. |
| `XDG_CONFIG_HOME` | User config directory (`$XDG_CONFIG_HOME/openfox/config.toml`; HOME fallback: `$HOME/.config/openfox/config.toml`). |
| `GITHUB_TOKEN` | GitHub API token for the contents registry store and GitHub client. |
| `SURGE_TOKEN` | Surge token, injected as child env at spawn. |

For flag spellings, `--help` is authoritative; the table above covers environment variables only.

- **Fallback (D6).** Disabled by default: exactly the primary candidate runs, and an unavailable primary is an error (never substituted). When enabled in TOML, candidates run in the exact configured order, authentication failures stop the chain immediately, and the winning response records a sanitized `attempts:` diagnostic. OpenFox never silently switches accounts, models, endpoints, or cost tiers.
- **Conformance (spec §9.5).** Twelve cases (valid, invalid JSON, empty, non-zero exit, timeout, oversized, missing executable, unsupported model, authentication, secret redaction, diagnostic hygiene, unknown schema version) run through the bounded wrapper against fake executables and a loopback HTTP stub — no real credentials in CI. Adapters whose text output is not schema-enforced report `structured_output: false` honestly; the Review IR validator owns schema checks downstream.

## Pi adapter (Todo 12)

Implemented in `crates/fox-llm/src/pi.rs` (`PiProvider`, provider id `pi`), targeting the maintained `@earendil-works/pi-coding-agent` distribution per D4. The deprecated `@mariozechner/pi-coding-agent` name is not a target anywhere in code or argv.

### Live probe (recorded 2026-12-14, this environment)

- `pi --version` -> `1.10.0` (exit 0). `which pi` -> `/root/.local/share/pnpm/bin/pi`.
- `pi --help` (exit 0) flags relied on, all present verbatim: `--print, -p` ("Non-interactive mode: process prompt and exit"), `--no-session` ("Don't save session (ephemeral)"), `--no-tools, -nt`, `--no-extensions, -ne`, `--no-context-files, -nc`, `--model <pattern>` ("Model pattern or ID (supports \"provider/id\" and optional \":<thinking>\")"), `--provider <name>` ("Provider to search for --model (requires --model)"), `--mode <mode>` ("Output mode: text (default), json, or rpc").
- `pi --help` example verbatim: `pi --model openai/gpt-4o "Help me refactor this code"` under "# Use model with provider prefix (no --provider needed)". Full literal probe output is in `target/test-logs/g3.txt` (Todo 12 section).
- Stdin semantics were not in `--help`; verified via Context7 `/earendil-works/pi` (docs `cli.md` input table: "Piped stdin | Prepend its contents to the first prompt"; `echo foo | pi` equivalent to `pi -p foo`). With no positional prompt, piped stdin alone is the prompt.

### Chosen mode: exactly one — `--print`

`--print` exists in the probed help, so the plan's primary path is implemented and `--mode json` / `--mode rpc` are not implemented (no second mode, no long-lived session handling). Print mode writes the final assistant text to stdout and exits; stdout is the response text (trailing CR/LF trimmed), stderr is never parsed as protocol and only becomes bounded diagnostics on success.

### Invocation

Argv (no shell string ever): `pi --print --no-session --no-context-files --no-extensions --no-tools --model <model_id>`, prompt bytes on stdin (then stdin shut down), stdout/stderr captured separately. Hardening flags `--no-context-files`/`--no-extensions`/`--no-tools` are included because the probe proved all three exist; the adapter does not dynamically probe at runtime.

- Model mapping: `ReviewRequest.model_id` is passed verbatim as the single `--model` value, including any `provider/id` prefix or `:thinking` suffix. No `--provider` flag is ever emitted and no provider split is performed, per the probed "no --provider needed" semantics.
- Explicit model required (D5): an empty/whitespace `model_id` is rejected pre-spawn as `ProviderError::UnsupportedModel { model: <as supplied> }`; an empty/whitespace prompt is rejected pre-spawn as `ProviderError::InvalidResponse { reason: "prompt is empty" }`.
- Credentials are never passed as argv (a `--api-key` argument would be process-visible); Pi reads its own env/auth configuration.
- Timeout: adapter-configured `Duration` (constructor; default `PiProvider::default()` / `with_executable` use 600s, the spec §9.4 example default) wraps write+wait, child `kill_on_drop(true)`; expiry returns `ProviderError::Timeout`. Output-size cap and secret sanitization remain the Todo 9 bounded wrapper's job (`generate_review_bounded`).

### Error mapping (existing `ProviderError` variants only, all exit-code-3 class)

| Condition | Variant |
|---|---|
| Spawn `NotFound` | `MissingExecutable { executable }` |
| Empty/whitespace model (pre-spawn) | `UnsupportedModel { model }` |
| Non-zero exit + unsupported-model stderr marker | `UnsupportedModel { model }` |
| Non-zero exit + authentication stderr marker | `Authentication` (no message text by design) |
| Any other non-zero exit | `NonZeroExit { status }` (signal death reports `-1`) |
| Exit 0, empty/whitespace-only stdout after CR/LF trim | `EmptyResponse` |
| Exit 0, non-UTF-8 stdout | `InvalidResponse { reason: "pi stdout is not valid UTF-8" }` |
| Empty prompt (pre-spawn), stdin/write/wait failure, other spawn errors | `InvalidResponse` / `Unavailable { reason }` with fixed text plus io `ErrorKind` only — raw stderr and OS error strings are never embedded |

Documented stderr markers (case-insensitive substring match on stderr only, checked only on non-zero exit, model markers before auth markers): unsupported model = `model not found`, `no such model`, `unsupported model`, `unknown model`, `model unavailable`, `invalid model`, `not a valid model`; authentication = `authentication failed`, `unauthorized`, `invalid api key`, `invalid x-api-key`.

### Response shape

`ProviderResponse { text, provider_id: "pi", model_id: Some(<request model>), duration, token_usage: None, subprocess_exit: Some(<exit code>), diagnostics }`. Capabilities honestly report `structured_output: false, streaming: false, max_context_tokens: None, max_output_tokens: None` (print text is not schema-enforced; the Review IR validator owns schema checks). Diagnostics are bounded stderr lines: non-empty lines only, each capped at 512 chars, cumulative cap 4096 bytes; the bounded wrapper re-sanitizes them against caller secrets (proven by a planted-sentinel fake-pi test).

### Tests

`crates/fox-llm/tests/pi.rs`: hermetic fake-`pi` shell scripts (temp dirs, `chmod +x`, no real binary/network): happy print path (canned valid Review IR fixture -> `Review::parse` ok, exact argv asserted, prompt asserted on stdin and absent from argv), non-zero exit, unsupported-model marker, authentication marker, empty stdout, 50 ms adapter timeout against a sleeping fake, missing executable, empty model rejected pre-spawn (marker-file proof the executable never ran), and stderr secret sentinel sanitized through `generate_review_bounded`. JSON-mode tests are intentionally absent because print mode was chosen.

## Claude Code adapter (Todo 13)

Implemented in `crates/fox-llm/src/claude.rs` (+ `claude_payload.rs` payload parsing) as `ClaudeCodeProvider` (provider id `claude-code`) implementing `ReviewProvider`. No new `ProviderError` variants were added; every failure maps onto the Todo 9 taxonomy.

### Local probe — binary-unavailable

Probed first, before coding the invocation (2026-12-14): `which claude` → `/root/.local/share/pnpm/claude`. Both `claude --version` and `claude --help` fail with exit 1: `Error: Cannot find module '/root/.local/share/pnpm/global/5/.pnpm/@anthropic-ai+claude-code@2.1.22/node_modules/@anthropic-ai/claude-code/cli.js'` (`MODULE_NOT_FOUND`, Node.js v24.18.1). Verbatim probe output (including the identical `--help` failure) is recorded in `target/test-logs/g3.txt` under "Todo 13 — Claude Code adapter probe". Determination: **binary-unavailable** on this machine — a broken local install, not fixed here (out of scope). `probe()` therefore returns a typed `Unavailable` naming the `--version` failure against the real binary today; the fake-executable conformance path (tests below, reused by Todo 14) still tests the adapter contract per plan.

Governing flag source: Context7 `/websites/code_claude` (high reputation), because the local binary cannot execute to answer. The local probe wins on conflicts; none were observable. Verified there: print mode `claude -p "<prompt>" --output-format json` returns a JSON payload whose final text is in `result` plus cost metadata (`total_cost_usd`, `usage`, `modelUsage`); `--permission-mode` accepts `dontAsk` (camelCase) and `plan`; `--allowedTools` uses permission-rule syntax where the space in `Bash(git diff *)` is load-bearing (without it, `Bash(git diff*)` also matches `git diff-index`); `--model` selects the session model; non-interactive mode reads stdin. `is_error`/`subtype` semantics (`success` vs `error_*`, `permission_denials`) follow the documented ResultMessage shape.

### Invocation and allowlist (security-load-bearing)

Argv shape (prompt content omitted; prompt travels on stdin, never argv):
`claude -p --output-format json --permission-mode dontAsk --allowedTools "Read,Glob,Grep,Bash(git diff *)" [--model <model_id>]`

Final allowlist string recorded here: `Read,Glob,Grep,Bash(git diff *)`
Rationale: read-only inspection tools plus one narrowly scoped read command (`git diff`, with arguments). No write/edit tools, no bare `Bash`, and the skip-permissions flag is never used anywhere in code, flags, argv, or examples. `--permission-mode dontAsk` auto-denies any tool call outside the allowlist instead of prompting, which is the correct headless posture; `plan` mode was not chosen because `dontAsk` + the explicit allowlist states the permission policy in the invocation itself. Stdin was chosen over a prompt argv so prompts are never subject to argv length limits or shell escaping, and so the prompt cannot leak into process listings or diagnostics.

### Capability probe and model handling

`probe()` runs `claude --version`, then checks `--help` text for `--output-format` (+ `json`), `--permission-mode`, `--allowedTools`, and `--model`. Absent binary → `MissingExecutable`. Non-zero `--version` → `Unavailable` with the first failure line. Help without `--output-format`/json → `Unavailable` ("`--output-format json` is unavailable on this build") from both `capabilities()` and `generate_review` — never a silent plain-text downgrade. A build lacking `--permission-mode` or `--allowedTools` is refused outright (no run without the read-only allowlist). Model: `--model <model_id>` is passed iff `ReviewRequest.model_id` is non-empty and the flag probed supported; if a model is supplied but the flag is unsupported, generation fails with a typed `Unavailable` capability error naming `--model` — the model is never silently ignored. (Orchestrator config already requires an explicit model per D5; the empty case exists only for the raw adapter contract.) `capabilities()` honestly reports `structured_output: false, streaming: false, max_context_tokens: None, max_output_tokens: None`: the JSON envelope is structured, but the `result` text is not schema-enforced by Claude — Review IR validation happens downstream (Todo 8 validator / pipeline).

### Response parsing, diagnostics, timeout

Stdout is parsed as one JSON object. `result` (string) is the final text → `ProviderResponse.text`; missing/null/empty `result` → `EmptyResponse`; a non-JSON stdout (text-mode-only build) → `InvalidResponse`; non-zero exit without a permission marker → `NonZeroExit`. Denied-tool detection is marker-based and documented in code: `permission denied`, `permission_denials`, `tool use denied` in stderr, a non-empty `permission_denials` array, or those markers in payload error text — all map to `Unavailable` with a reason naming the permission denial (no new variant). `is_error: true` or a non-`success` `subtype` is always a typed error (401/403 `api_error_status` → `Authentication`; otherwise `Unavailable` naming the subtype), never treated as text. Diagnostics carry only non-secret numbers: `total_cost_usd` (6dp), token usage (`input_tokens`/`output_tokens` → `TokenUsage`), and `subtype`. Session ids, raw stderr, and raw payload text are never copied into diagnostics or error reasons; the Todo 9 bounded wrapper re-sanitizes against caller secrets on top. Timeout is adapter-configured (`DEFAULT_TIMEOUT` 600s, `with_timeout` override) via `tokio::process` with `kill_on_drop`; production bounds (timeout + output cap) remain the Todo 9 wrapper's job.

### Tests

`crates/fox-llm/tests/claude.rs`: 12 hermetic fake-`claude` cases (temp dir + chmod, no real binary/network): probe flags/version; happy recorded payload (`result` = valid Review IR fixture → `Review::parse` ok, exact argv incl. allowlist + `--model` asserted, prompt on stdin absent from argv, cost/usage diagnostics, session-sentinel absent through the bounded path); text-mode-only fake → `InvalidResponse`; denied-tool via stderr marker and via `permission_denials` JSON → permission-typed `Unavailable`; non-zero exit; empty and missing `result` → `EmptyResponse`; error subtype never treated as text; missing binary → `MissingExecutable`; broken-`--version` fake → probe and generation `Unavailable` pre-spawn; sleeping fake vs 50 ms adapter timeout → `Timeout`; text-only build (help without `--output-format`) → capability `Unavailable`; `--model` unsupported with model supplied → capability `Unavailable`.

## OpenCode adapter (Todo 11)

Implemented in `crates/fox-llm/src/opencode.rs` (`OpenCodeProvider`, `OpenCodeProbe`) against the probed installed binary, opencode **1.19.6**:

- **Probe first (recorded):** `opencode --version` → `1.19.6`; `opencode run --help` shows `-m, --model provider/model` and `--format` with choices `default`/`json` — so `--format json` **exists** and is used. `OpenCodeProvider::probe()` runs `--version` (version string) and `run --help` (`supports_json_format`) at runtime; a missing binary maps to `MissingExecutable`.
- **Invocation (exactly one mode):** `opencode run --format json --model <model>` as a `tokio::process::Command` argv array (no shell). The model is always explicit per request; an empty `model_id` is rejected as `UnsupportedModel` before spawn. No global OpenCode default is consulted and no user config file is read or written.
- **Prompt delivery:** stdin (probed: a real run with the prompt piped and no positional message returned the expected text; prompt bytes are written then stdin is shut down).
- **Extraction:** stdout parsed as JSON-event lines, skipping non-JSON noise lines (observed plugin banner). Final text is `part.text` of the last event with top-level `"type":"text"` (probed shape); token usage comes from the last `"step_finish"` event's `part.tokens` when present. No text event on non-empty stdout → `InvalidResponse`; empty stdout on exit 0 → `EmptyResponse`.
- **Error mapping (existing Todo 9 variants only, no new variants):** spawn `NotFound` → `MissingExecutable`; stderr/stdout containing `Model unavailable` with non-zero exit → `UnsupportedModel`; other non-zero exit → `NonZeroExit`; adapter timeout → `Timeout`. Every variant exits 3 per §14.2.
- **Bounds:** the raw adapter applies its constructor timeout (default `DEFAULT_TIMEOUT_SECS` = 600s) around the subprocess and kills the child on expiry (`kill_on_drop`); production callers additionally use the Todo 9 bounded wrapper for the config timeout, `max_output_bytes` cap, and secret sanitization. Stderr diagnostics are truncated to the first 20 lines × 500 chars in the adapter, then sanitized by the wrapper; the adapter never reads or prints environment variables.
- **Capabilities:** `structured_output: false` reported honestly — JSON events are a machine-readable transport, but the final content is model text in the requested IR shape, not provider-schema-enforced output. IR validation (`Review::parse`) remains the caller's job.

### Tests

`crates/fox-llm/tests/opencode.rs`: 10 hermetic fake-`opencode` cases (shell scripts in temp dirs, chmod +x, no real binary/network): valid final text event → verbatim text that parses as valid Review IR via `fox_schema::Review::parse`, with prompt-on-stdin and `--model`/`--format json` argv asserted inside the fake; probe version + JSON support (+ missing-binary probe error); garbage stderr with exit 3 → `NonZeroExit` with bounded, leak-free error text; `Model unavailable` → `UnsupportedModel`; sleeping fake vs 50 ms adapter timeout → fast `Timeout` with the child killed; missing executable → `MissingExecutable`; empty model rejected before spawn (marker-file proof the fake never ran); empty stdout → `EmptyResponse`; 100-line stderr noise bounded to 20 diagnostic lines; planted sentinel through the bounded path stripped from both diagnostics (success) and errors (garbage stdout). Note: fake creation+spawn is serialized by a test-local mutex — concurrent test threads writing fake scripts otherwise intermittently make spawns fail with ETXTBSY.

## Surge deploy adapter (Todo 20)

Implemented in `crates/fox-deploy` (`DeployProvider` trait + `SurgeProvider`, registry stores, `DeployError` exit-code-6 class). Spec §13/§18.7.

### Surge CLI probe (recorded 2026-12-14, this environment)

- Pinned version: **surge 0.59.0**, installed with pnpm 12.29.0 into a TEMP project (`/tmp/opencode/surge-probe`, `pnpm add surge@latest` resolved 0.59.0; recorded pin `surge@0.59.0`). Never npm/npx, never global. Todo 21's trusted deploy job must install exactly `surge@0.59.0` via pnpm.
- `surge --version` -> `0.59.0` (exit 0). `command -v surge` on the host -> absent (exit 1) before the temp install.
- `surge --help` (exit 0) verbatim lines relied on: `surge <path> <domain>` ("publish dir to domain"), `surge <page.html> <domain>` ("publish one html page as index.html"), `surge <domain> teardown` ("remove project (!destructive)"), and AUTH: `--token <token>` / `SURGE_TOKEN=<token>` ("same, from the environment").
- `surge teardown --help` (exit 0): `surge <domain> teardown` — "Remove the project from the domain and the CDN (!destructive)." Canonical domain-first form is implemented; legacy verb-first is not emitted.
- `surge tokens --help` (exit 0) verbatim: `surge tokens add [--domain <domain>] [-m <msg>]`; "--domain scopes it to one domain or a pattern like *.previews.example.com (repeat for more)".

### Token pattern-scoping probe outcome: unverified-limitation

`SURGE_TOKEN` was NOT provisioned in the execution environment (presence checked as a boolean only; the value was never printed). The `*.surge.sh` apex-pattern probe therefore could NOT be executed live: `unverified-limitation: SURGE_TOKEN not provisioned; G5 remains mock-based`. No live publish/teardown was attempted. Until the pattern is probed on the deploy account, the SURGE_TOKEN must be treated as a FULL-ACCESS account token; the risk and required pre-production probe are recorded in `docs/threat-model.md` (Todo 20 section). This branch is plan-sanctioned and never blocks G5.

### Invocation and registry contract

- Publish argv: `surge <artifact_path> <domain>`; teardown argv: `surge <domain> teardown` (recorded registry domain, never caller/comment text). No shell; argv array only. Token injected as child env `SURGE_TOKEN` at spawn (or explicit override in tests), never argv/logged; child stderr is token-redacted + bounded in errors. Trusted production construction must use `.with_require_token(true)` so a missing token refuses pre-spawn instead of prompting interactively.
- Domain: `pr-<pr_number>-<label>.surge.sh`, label = 16 bytes from `/dev/urandom` as 32 lowercase hex chars (128-bit CSPRNG), never derived from PR/repo/SHA/content. `deployment_id` is that label.
- Registry: `.openfox/registry.json` on the default branch (spec intent; implemented publish/teardown registry branch defaults to literal `main` unless `--registry-branch` is given, and the deploy workflow passes none, so the publish path assumes the default branch is named `main`; cleanup/reconcile pass the live default branch), JSON array of `{repository_id, pr_number, review_id, head_sha, domain, deployment_id, status, created_at, updated_at}` with status `active|cleaned|failed`. Production writes only via `ContentsStore` (GitHub contents API, blob-sha precondition, commit message exactly `openfox: registry update`, ≤3 conflict retries with re-GET + re-apply) from trusted jobs. `FileStore` is tests/local-dev only and must never be committed to a PR branch; `--dry-run` spawns nothing and writes nothing (sole D11 no-commit exception is the default-branch registry machine commit). Backend-free preview: `deploy publish/teardown --dry-run --registry-file <path>` uses the FileStore, waives `SURGE_TOKEN` for dry-run, and the deploy workflows never pass `--registry-file`. A plain contents-store dry-run (no `--registry-file`) still requires `GITHUB_TOKEN` at construction (exit 6 publish / 7 teardown).
- Teardown resolves only via registry identity (repo + PR + deployment_id + domain exact match); foreign/mismatched/unknown refused pre-spawn; already-cleaned is an Ok no-op. Publish records AFTER successful Surge publish; a registry write failure surfaces `RegistryWriteAfterPublish` (live-but-unregistered orphan). Publish is non-atomic across Surge, registry, and comment: Surge publish + registry write complete before the PR comment upsert, so a comment failure (exit 7) leaves a live registered deployment; a retry mints a fresh label/domain, leaving a duplicate active record until cleanup/reconcile.

### Tests

`crates/fox-deploy/tests/lifecycle.rs` (9, fake surge scripts with baked marker path/mode; token asserted present-as-boolean, value never in marker/errors/registry) + `tests/contents.rs` (3, loopback contents-API stub: first PUT 409 -> retry succeeds, machine-commit message + sha precondition asserted, 404 loads empty). `cargo test -p fox-deploy` exit 0 (12 tests).
