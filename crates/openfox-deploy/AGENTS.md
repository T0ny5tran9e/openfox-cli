# openfox-deploy — Surge publishing + deployment registry

Trust rules here are security-critical; identity is never inferred from comments or model output. Parent: [/AGENTS.md](../../AGENTS.md).

## WHERE TO LOOK

| Concern | File |
|---|---|
| Trust rules, domain grammar, publish/teardown/reconcile/dry-run contract | `src/lib.rs` |
| Registry identity + transitions | `src/registry.rs` |
| Production registry write path | `src/contents.rs` (sole path) |
| Surge spawn, base-domain env validation | `src/spawn.rs`, `src/host.rs` |

## CONVENTIONS (traps)

- Domain grammar: `pr-<pr_number>-<deployment_id>-<repository_slug>.<base_domain>`. Only `deployment_id` is secret: 128 bits from `/dev/urandom`, hex. **Never** derive it (or any label component) from PR number, repo name, SHA, comment text, or artifact content.
- A domain is never inferred from comment text or pattern-matching. Teardown/reconcile resolve **only** through a registry record whose repository, PR, deployment_id, and domain all match the caller's identity exactly. Legacy `pr-<n>-<32hex>.surge.sh` records remain valid; teardown uses the persisted domain verbatim.
- Publishing records the deployment **after** the Surge publish succeeds. If that registry write then fails, the deployment is orphaned and the typed error says so (manual teardown by exact domain) — do not reorder to record-before-publish.
- Production registry writes go ONLY through `ContentsStore` (GitHub contents API, machine commit, 409 re-GET optimistic concurrency). `FileStore`/`--registry-file` is a test/local seam and must never be committed to a PR branch; the registry is never written by local runs or `--dry-run` paths.
- Registry updates never delete records; they transition `active -> cleaned/failed`.
- `SURGE_TOKEN` is passed via child environment only, never argv/logs; production requires the token before spawn. `OPENFOX_SURGE_BASE_DOMAIN` is env-only (no flag/config/default) and required for `publish` including `--dry-run`; teardown/reconcile/host-html ignore it.

## COMMANDS

```bash
cargo test -p openfox-deploy --test lifecycle
```
