# openfox-graph — knowledge-graph model layer

Deterministic graph model ported (concept-accurate, native Rust) from KnowGrapher `src/core` graph semantics (ADR-0035). Parent: [/AGENTS.md](../../AGENTS.md).

## WHERE TO LOOK

| Concern | File |
|---|---|
| Node/edge/graph types (17 node, 7 edge) | `src/types.rs` |
| Stable IDs (`Type:file__Name`) | `src/node_id.rs` |
| Merge (last-wins nodes, edge key `source::target::relation`) | `src/merge.rs` |
| Dedup (Property/Const/Variable + re-export collapse) | `src/dedupe.rs` |
| Integrity (hard: dup/illegal `::` ids; soft: dangling CALLS) | `src/integrity.rs` |
| Export tiers (compact/balanced/full) | `src/export_tiers.rs` |
| Golden fixtures (no `created_at`) | `tests/golden/` |

## CONVENTIONS (traps)

- Model + deterministic graph helpers live here (types/merge/dedupe/integrity/export, extract/call-resolve, impact, RRF/context-pack). Keep APIs small and factual; do not claim CLI/orchestration wiring unless present.
- `created_at` is caller-supplied on merge/metadata-stamp functions so goldens stay deterministic; strip `created_at` when comparing golden JSON.
- Edge dedup key is exactly `source::target::relation` (first occurrence kept). Node merge is last-wins by id with first-seen insertion order.
- Integrity hard-fails on duplicate node ids / `::` inside ids; dangling CALLS/REFERENCES targets are tolerated (stub backfill case) but missing CALLS/REFERENCES source is reported.
- Parse freshness is content-hash based (no mtime/size trust).
- Keep license justifications in `Cargo.toml` and `cargo deny check` green when adding/changing deps.
