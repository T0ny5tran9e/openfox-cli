# openfox-cli — binary crate

Sole `openfox` binary (clap -> `ExitCode`). Parent contract in [/AGENTS.md](../../AGENTS.md); flag/output truth in [docs/cli-reference.md](../../docs/cli-reference.md). Do not repeat either here.

## WHERE TO LOOK

| Concern | File |
|---|---|
| Parsing, `--json` mode, dispatch | `src/main.rs` |
| Exit-code + error-kind mapping (exhaustive match) | `src/error.rs` |
| Review/segments/preview/gate/redact wiring | `src/review_cmd.rs`, `src/redact.rs` |
| Session list/show/compare/export | `src/session_cmd.rs` |
| Read-only `/openfox` bot handler | `src/bot_cmd.rs` |
| MCP stdio server (read-only tools) | `src/mcp_cmd.rs` |
| Feedback submit/ledger/stale logic | `src/feedback_cmd.rs` |
| Deploy subcommands | `src/deploy_cmd/` (`publish`/`teardown`/`reconcile`/`common`) |
| `doctor`/`provider` probes | `src/provider_cmd.rs`, `src/probes.rs` |
| User config paths | `src/config.rs` |

## CONVENTIONS (traps)

- Output shapes differ per command: standard envelope for most, payload-specific for `doctor`/`provider`, raw document on stdout for stdout-`review` and `github feedback` without `--output`. Clap usage errors exit `2` with no JSON on stdout.
- `doctor` exits `0` even when tools are absent — absences are report findings, not failures.
- Feedback: stale identity aborts the whole run (exit `8`, zero posts); ledger conflicts and partial failures are per-item (partial submit exits `1`, not `8`). `review_id` is document-supplied unless `--expected-review-id` is passed.
- `--fallback-general` is explicit per-run opt-in for side-less entries; no anchor is invented for invalid entries.
- Token exits differ by path: missing token via the GitHub client exits `7`; missing token in the deploy contents-store path exits `1`. Do not "fix" the asymmetry without checking `docs/cli-reference.md`.
- Only `deploy publish` resolves `OPENFOX_SURGE_BASE_DOMAIN`; teardown/reconcile never consult it.
- `review --preview` is zero-LLM (no provider call). `--redact-config` redacts pre-output but never disables exit-9 credential scan. `--gate` maps threshold breach to exit `1` (wins over degraded `6`) per ADR-0034.
- `bot`/`mcp` are read-only surfaces: no auto-apply, no merge/approve, no source mutation/posting side effects beyond explicit command contracts.

## ANTI-PATTERNS

- Never build a shell string for agent/git/Surge spawns — argv arrays only (enforced in the owning crates).
- Never put tokens in argv, logs, or `--json` output. `provider check` reports API-key env *presence* only, never the value.

## COMMANDS

```bash
cargo test -p openfox-cli --test cli        # parsing, envelope, exit codes
cargo test -p openfox-cli --test feedback   # submit/ledger/stale/missing_side
cargo test -p openfox-cli --test bot
cargo test -p openfox-cli --test mcp
cargo test -p openfox-cli --test deploy
cargo test -p openfox-cli --test github_cli
```
