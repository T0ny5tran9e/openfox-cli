//! Real `deploy publish` / `deploy teardown` wiring (Todo 21; spec
//! §12.1 deploy job, §13, §14.2 exit codes).
//!
//! Publish flow: parse the Review IR (`--review`, exit 4 on unreadable
//! or invalid input) -> cross-check identity fields (`--repo`,
//! `--pr`, `--expected-head-sha` against the IR; mismatch is stale,
//! exit 8) -> resolve the numeric repository id (IR value, else the
//! GitHub API, exit 7) -> compute the generation (explicit flag, else
//! registry count for (repo, PR, head) + 1; a read, never a write) ->
//! openfox-deploy publish via the contents-backed registry (production)
//! with the Surge token passed to the child process env only by
//! openfox-deploy (deploy failure: exit 1) -> upsert the artifact PR comment (URL +
//! generation + head SHA, exit 7). `--dry-run` stops after the plan:
//! no Surge spawn, no registry write, no comment, no token read into
//! any output (Example E).
//!
//! Teardown resolves identity ONLY through the registry: the record
//! named by `--deployment-id` must match repository id, PR, and exact
//! domain; foreign/mismatched identities are refused before any spawn
//! (exit 1), already-cleaned is a no-op success.
//!
//! Test/local seam: `--registry-file` swaps the contents-backed store
//! for openfox-deploy's `FileStore`. Trusted workflows never pass it;
//! production registry writes go only through the contents API.

pub(crate) mod common;
mod publish;
mod reconcile;
mod teardown;

pub(crate) use publish::{PublishArgs, run_publish};
pub(crate) use reconcile::{ReconcileArgs, run_reconcile};
pub(crate) use teardown::{TeardownArgs, run_teardown};
