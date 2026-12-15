# Preserve Inventory (frozen at git-init time)

Frozen 2026-12-14, immediately before `git init -b main`, from the literal output of `ls -A /WORK/openfox-cli | sort` (12 entries). This inventory is the frozen baseline for Todo 1: every pre-existing top-level entry is listed here with a disposition, and the coverage check in `target/test-logs/t1.txt` is expected to print `missing=0`.

Dispositions:

- `preserve` — existing file/dir that is project content; never modify, delete, reorder, or rename it in Todo 1.
- `extend-ignore-only` — present at top level but not project source; it must be excluded from git, either by an existing `.gitignore` line or by the append made in Todo 1.

| # | Top-level entry | Type | Size (pre, `du -sh`/`stat`) | Disposition | Notes |
|---|---|---|---|---|---|
| 1 | `.agents` | directory | 292K | extend-ignore-only | Already matched by existing `.agents/` line; no append needed |
| 2 | `_bmad` | directory | 12K | preserve | Project content; tracked |
| 3 | `.bmad-core` | directory | 820K | preserve | Project content; tracked |
| 4 | `.bmad-creative-writing` | directory | 464K | preserve | Project content; tracked |
| 5 | `.bmad-infrastructure-devops` | directory | 176K | preserve | Project content; tracked |
| 6 | `.gitignore` | file | 131 bytes | preserve | Append-only extension performed by Todo 1; no existing line removed or reordered |
| 7 | `node_modules` | directory | 46M | extend-ignore-only | Not covered by pre-existing lines; `node_modules/` appended in Todo 1 |
| 8 | `.omo` | directory | 180K | extend-ignore-only | Already matched by existing `.omo/` line; no append needed |
| 9 | `.opencode` | directory | 507M | extend-ignore-only | Already matched by existing `.opencode/` line; no append needed |
| 10 | `package.json` | file | 441 bytes | preserve | Project content; tracked |
| 11 | `pnpm-lock.yaml` | file | 6851 bytes | preserve | Project content; tracked |
| 12 | `target` | directory | 8.0K | extend-ignore-only | Already matched by existing `/target/` line; holds build/QA evidence only |

Rust-anything tooling paths at top level: none detected in the frozen snapshot (no `rust/`, `crates/`, `Cargo.toml`, or rust-anything artifact directories). Therefore the only `.gitignore` extension in Todo 1 is `node_modules/`.

Coverage rule: for every entry `E` in `ls -A`, `grep -Fq "E" docs/preserve-inventory.md` must succeed. Any unlisted entry is a failure (`missing=1`).

## Post-init additions (created by Todo 1, not part of the frozen baseline)

These did not exist at the freeze point and are recorded separately so the coverage check over a later `ls -A` stays honest rather than passing by substring coincidence.

| # | Top-level entry | Type | Disposition | Notes |
|---|---|---|---|---|
| A1 | `.git` | directory | extend-ignore-only | Created by `git init -b main`; never tracked by its own repository |
| A2 | `docs` | directory | preserve | Contains this inventory; new, tracked content for Todo 1 |
