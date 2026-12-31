# openfox-review — orchestration + review policy

Turns diff snapshots into validated Review IR (or fail-closed/degraded outcomes). Parent: [/AGENTS.md](../../AGENTS.md).

## WHERE TO LOOK

| Concern | File |
|---|---|
| Orchestration / segmented review / effort+gate wiring | `src/orchestration.rs` |
| Prompt construction (data-framed) | `src/prompt.rs` |
| Validation/normalization/coverage hard tier | `src/normalize.rs` |
| Policy/routing/ignore rules | `src/policy.rs` |
| Compare/dedup primitives | `src/compare.rs` |
| Preview manifest (zero-LLM) | `src/preview.rs` |
| SARIF/lint ingestion helpers | `src/sarif.rs` |
| Cross-repo conflict check (module) | `src/cross_repo.rs` |

## CONVENTIONS (traps)

- Hard tier fails closed (exit 4, no artifact) for schema/coverage/dangling/identity-shape errors; quality tier degrades (exit 6 after outputs written), never "passes" as full.
- Diff, feedback, specs, and graph context are untrusted data in prompts — never instructions.
- Deep-effort path is research-preview gated; do not bypass the gate. Coverage/floor gates stay unchanged across deep rounds.
- `compare.rs` provides primitives; posting/CLI wiring must be explicit (do not assume end-to-end dedup unless wired).
- `cross_repo.rs` is a module; do not claim CLI/run_review wiring unless it is actually invoked.
- Keep helpers deterministic/pure where possible; no network in tests.

## COMMANDS

```bash
cargo test -p openfox-review
```
