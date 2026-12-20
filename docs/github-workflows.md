# GitHub Workflows

Five OpenFox workflows plus `ci.yml` live in `.github/workflows/`. Every third-party action is pinned to a full 40-hex commit SHA with a version comment, every job declares least-privilege `permissions:`, and `scripts/audit-workflows.py` (61 assertions) proves the trust split on each change.

```mermaid
flowchart TD
    accTitle: GitHub workflow trust split
    accDescr: Unprivileged review and feedback jobs generate artifacts; trusted deploy publishes via the literal-main registry, cleanup on PR close tears down, and scheduled or dispatched reconcile retries teardown via the live default branch

    pr[Pull request opened or updated] --> review[review.yml unprivileged]
    comment[User feedback comment] --> feedback[feedback.yml unprivileged]
    review --> deploy[deploy.yml trusted publish]
    feedback --> deploy
    close[Pull request closed] --> cleanup[cleanup.yml trusted teardown]
    schedule[Scheduled reconcile] --> reconcile[reconcile.yml trusted teardown]
    dispatch[Dispatched reconcile] --> reconcile
```

## Workflows

- **`review.yml`** — `pull_request` opened/synchronize plus maintainer `workflow_dispatch`. Job permissions are exactly `contents: read` and `pull-requests: read`. The `pull_request` leg checks out only the base SHA (persist-credentials off); the maintainer `workflow_dispatch` leg checks out the dispatcher-selected ref (`github.ref_name`, write-access actor). Both legs fetch the PR head as verified git objects (never checked out), skip with a `skipped-fork-no-secret` marker when the provider secret is unavailable (fork PRs), and otherwise build OpenFox, review base..head, render, and upload the artifact.
- **`deploy.yml`** — `workflow_run` on completed `review`/`feedback`. Trusted job (`actions: read`, `contents: write`, `pull-requests: write`): validates artifact name/size/format, revalidates PR state and head SHA live (`gh api` before publish), installs pinned `surge@0.59.0` via pnpm, publishes via `openfox deploy publish`, records the registry on the literal `main` branch (deploy publish passes no `--registry-branch` override), and upserts the review comment. Fork rerun comments are posted once per marker. CLI `deploy publish` itself cross-checks `--expected-head-sha` and repo/PR against the IR only and never fetches live PR state.
- **`feedback.yml`** — `issue_comment` created plus dispatch. Explicit bot guard (`comment.user.type != 'Bot'`) covers the `issue_comment` leg only; maintainer `workflow_dispatch` bypasses it by design. Read-only permissions; the `SURGE_TOKEN` string never appears. Extracts the marker payload, resolves context via the API, applies the fork/secret gate, validates against the registry snapshot from the live default branch via `openfox feedback validate --registry-file`, regenerates with `--feedback --generation <next>`, and uploads the `openfox-review` artifact (skip markers keep deploy quiet).
- **`cleanup.yml`** — `pull_request` closed. Loads `.openfox/registry.json` from the live default branch, selects only records owned by the closed PR, tears each down via `openfox deploy teardown` passing the live default branch via `--registry-branch` (deploy publish does not), and is a no-op when cleaned or absent.
- **`reconcile.yml`** — scheduled plus dispatch. Retries failed cleanups and expires records past the retention window (repo vars, defaults 30 days / 20 per run), oldest first, passing the live default branch via `--registry-branch` for teardown (deploy publish does not); foreign or unknown-state records are never touched.
- **`ci.yml`** — fmt, check, clippy `-D warnings`, test, `cargo audit` + `cargo deny check`, and a pinned gitleaks v8.28.0 secret scan.

## Security invariants

No `pull_request_target` anywhere; no write permission in generation jobs; deployment secrets never reach the job processing untrusted source; generated HTML is never executed; artifact metadata is validated before publishing; PR state and head SHA are revalidated live by the deploy workflow shell (`gh api`) immediately before publish, while CLI `deploy publish` cross-checks `--expected-head-sha` and repo/PR against the IR only and never fetches live PR state. The audit script is the executable form of this list.
