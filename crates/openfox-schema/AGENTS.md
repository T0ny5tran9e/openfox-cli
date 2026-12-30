# openfox-schema — Review/Feedback IR + JSON Schema codegen

Types own the schemas in repo-root `schemas/`; generated output lives outside this crate. Parent: [/AGENTS.md](../../AGENTS.md).

## WHERE TO LOOK

| Concern | File |
|---|---|
| Review IR types + `SCHEMA_VERSION` | `src/review.rs` |
| Feedback IR, v1->v2 migration | `src/feedback.rs` |
| Validation tiers | `src/validate.rs` |
| Codegen entrypoint | `examples/gen_artifacts.rs` |

## CONVENTIONS (traps)

- After any IR type change, regenerate in the same change: `cargo run -p openfox-schema --example gen_artifacts` (writes `schemas/review-ir.schema.json`, `schemas/feedback.schema.json`, and `fixtures/reviews/valid-review.json`). Never hand-edit `schemas/*.json`; `tests/ir.rs` asserts committed-vs-generated equality and fails on drift.
- Review IR writes only `schema_version: "4"`; readers accept native `"4"` plus `"3"`/`"2"`/`"1"` via migration (re-emitted as `"4"`). Feedback IR writes only `"2"`; readers accept native `"2"` plus `"1"` via migration. Any other major is rejected — unknown majors fail closed (exit `4`), never best-effort parse.
- v1 migration stamps `target.side = RIGHT` explicitly — the **sole** sound side default, because v1 recorded new-side lines. Native v2 entries are never side-defaulted (see parent `missing_side` rule).
- v1 `prologue` maps only onto `prologue.outcome` (never motivation/root_cause/diagram); unknown v1 risk level is a schema error; migrated quality is `degraded`, never claimed `full`.
- Hard validation tier (identity/schema/inventory/coverage/dangling refs) fails closed with exit `4` and no artifact; quality tier never rejects — it degrades (exit `6` after outputs are written).

## COMMANDS

```bash
cargo test -p openfox-schema
cargo run -p openfox-schema --example gen_artifacts
```
