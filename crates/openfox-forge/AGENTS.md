# openfox-forge — forge trait + adapters

Forge abstraction used by CLI for PR metadata/diff/comment posting (opt-in). Parent: [/AGENTS.md](../../AGENTS.md).

## WHERE TO LOOK

| Concern | File |
|---|---|
| Trait + shared types/errors | `src/lib.rs`, `src/error.rs` |
| Diff anchoring (line/side only) | `src/anchor.rs` |
| GitHub adapter | `src/github.rs` |
| GitLab adapter (draft notes bulk publish) | `src/gitlab.rs` |
| Gitea/Forgejo adapter (position mode) | `src/gitea.rs` |
| Bitbucket Cloud adapter | `src/bitbucket.rs` |
| Azure DevOps adapter (threads, api-version 7.1) | `src/azure.rs` |
| Ticket/spec extraction helpers | `src/ticket.rs` |

## CONVENTIONS (traps)

- Tokens are env-only and redacted (`GITHUB_TOKEN`/`GITLAB_TOKEN`/`FORGEJO_TOKEN`/`GITEA_TOKEN`/`BITBUCKET_TOKEN`/`AZURE_DEVOPS_TOKEN`); never argv/log/JSON.
- Anchor by line/side only; never guess positions. Unanchorable inline findings must be demoted (no fabricated line).
- GitLab: draft note per inline + bulk publish exact `.../draft_notes/bulk_publish` (no `action` param). Derive `diff_refs` from MR API; missing diff_refs/stale head => fail/guard, no blind posting.
- Gitea/Forgejo: `new_position/old_position` review comments (position mode), not GitHub line/side fields.
- Bitbucket: side-aware ranges (`start_to/to` for RIGHT, `start_from/from` for LEFT); no `from` on RIGHT, no `to` on LEFT.
- Azure: `api-version=7.1`, threadContext right/left ranges; do not auto-resolve human findings as fixed.
- Tests are hermetic loopback stubs only.

## COMMANDS

```bash
cargo test -p openfox-forge
```
