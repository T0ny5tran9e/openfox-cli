# openfox-diff — git subprocess + patch parsing

All git access is subprocess-only; no git library. Parent: [/AGENTS.md](../../AGENTS.md).

## WHERE TO LOOK

| Concern | File |
|---|---|
| Git argv construction, `-z` acquisition | `src/git.rs` |
| Cross-checking the three outputs | `src/parse.rs` |
| Patch parsing (hand-rolled) | `src/patch.rs` |
| Inventory model | `src/model.rs` |

## CONVENTIONS (traps)

- Every git invocation is an argv array (`Command::new("git")`), never a shell string.
- Machine output is NUL-separated (`-z`) everywhere: `diff --name-status/-numstat/--patch`, untracked via `ls-files --others --exclude-standard -z`, with `--find-renames`, `--no-color`, and `-c core.quotepath=off` so non-ASCII paths stay literal. Do not parse human-readable git output.
- `parse.rs` cross-checks name-status / numstat / patch against each other — ordering/agreement between the three outputs is a contract; changing one acquisition flag usually requires reconciling all three.
- Binary files are marked and never parsed as text (numstat `-` counts). An empty diff (identical SHAs) is an explicit empty inventory, not an error.
- `similar` 2.7 is used for diff *generation* only — it has no unified-diff parser, so patch parsing over git's own output is hand-rolled in `parse`/`patch`.

## COMMANDS

```bash
cargo test -p openfox-diff
```
