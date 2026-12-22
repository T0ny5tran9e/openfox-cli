# Troubleshooting

Work in this order. First probe the machine with `doctor`. Then match the exit code. Then open the matching case below. Flag lists and the full exit table live in the [CLI reference](cli-reference.md), so this page links there instead of repeating them.

## 🩺 Start with doctor

```bash
openfox doctor
openfox doctor --json --repo .
```

Run the human form first. It reports Git availability, the `opencode`, `pi`, and `claude` binaries with probed versions, and config provider and model validity for the project `--repo` selects (default: current directory). `doctor` installs and edits nothing, and it exits `0` even when tools are absent. Absent tools are findings, not a failed `doctor` run.

Use `--json` when you script against it. The shape is payload-specific, unlike most commands: a `config` object naming any missing field, plus a `tools` list with per-tool status. Do not expect the standard outcome keys here. With no provider set, for example, `config` reports status `missing-field` for the `provider` field.

Two doctor facts prevent most misreads:

- For `opencode`, `doctor` also reports whether `--format json` is supported. It makes no pinned-version comparison. A detected version that differs from the pin in [Agent integration](agent-integration.md) is unsupported. Upgrade or pin a supported version instead of expecting silent adaptation.
- A tool can be present and reported `present` while its review adapter stays unclaimed. Presence is a probe result, not a support claim. See the unclaimed-agent case below.

After `doctor`, match the exit code of the failing command against the exit table in the [CLI reference](cli-reference.md). Exit `2` points at arguments or configuration, `3` at the provider, `4` at schema validation, `5` at Git or diff access, `8` at stale feedback, and `9` at a security refusal. The cases below cover the failures new users hit first.

## ⚙️ Provider or model is missing (exit 2)

`doctor` names the missing field, and agent-backed commands refuse with a configuration error. The provider is always required and has no default. Set it by flag, environment variable, or config file, per the precedence in [Getting started](getting-started.md):

```bash
export OPENFOX_LLM_PROVIDER=<provider>
openfox doctor
```

A model is required only for `direct` and `pi`. If you selected one of those and the error names the `model` field, set `OPENFOX_LLM_MODEL` (or pass `--model`) as well. For `opencode` and `claude-code`, no model is required from you, because the agent CLI owns model selection when none is set. Full rules are in the [provider contract](provider-contract.md).

## 🤖 The agent CLI is present but unclaimed

`--agent` accepts `opencode`, `claude-code`, `pi`, and `direct`, and artifacts for `claude-code`, `pi`, and `cursor` can be installed. Acceptance is not a claim. In v1, `opencode` is the only supported review contract. The `claude-code`, `pi`, and `direct` adapters are present in the code but unclaimed and may break, and installing an artifact for another agent pins no review contract for it. If a run works with `opencode` and fails under one of the others, switch back to `opencode` instead of debugging an unclaimed path. See [Agent integration](agent-integration.md).

## 🌿 `--base HEAD~1` fails on a one-commit repo (exit 5)

`HEAD~1`, the default base for `diff`, `segments`, and `review`, assumes at least two commits. On a repo with a single commit the ref does not resolve, and the command fails as a Git failure. Pass an explicit `--base <ref>` that exists in the repo, or add history so `HEAD~1` resolves. The same failure covers any bad ref or a non-Git project directory.

## 🎨 Render embeds no diff, or the wrong one

`render` resolves the diff in a fixed order:

1. An explicit `--diff <path>` snapshot file. A read, parse, or SHA mismatch failure here is an error, exit `5`.
2. A sibling `diff.json` next to `--input` whose base and head SHAs match the review. A corrupt, stale, or mismatched sibling falls through silently.
3. `--project <path>` re-acquisition by the review SHAs. A failed re-acquisition also falls through, to a no-diff render.
4. No diff.

If the report opens without its diff, check the sidecar location and SHAs first. The reliable fixes are to pass the sidecar explicitly, for example `--diff .openfox/diff.json`, or to pass `--project` with the repo worktree. Stdout-only `review` writes no sidecar, so `render` has nothing sibling to find in that case. See the render section of the [CLI reference](cli-reference.md).

## 💬 Feedback is stale (exit 8)

Stale means the feedback answers a different review than the current one: a mismatched generation, review id, or head SHA. Validation with the full expected flag set reports it, and GitHub submission aborts the whole run with exit `8` and zero posts when live PR identity disagrees with the document.

Fix it by re-exporting against the current generation. Rerun the review, render the fresh report, capture and export new feedback from that report, then validate and submit the new file. Do not edit ids or SHAs by hand to make an old file pass.

Two details help you diagnose which check fired:

- `feedback validate` without the expected flags is schema-only, so exit `8` is unreachable there. A partial flag set exits `2`. All four flags or none.
- On `feedback submit`, the review id is taken from the document unless you pass `--expected-review-id`. A mismatch against that flag is stale, exit `8`, before anything posts. Without the flag, the output says the review id was not independently verified. See [Feedback workflow](feedback-workflow.md) and the [feedback contract](feedback-contract.md).

## 📍 Feedback anchor failures: invalid_anchor and missing_side

Inline submission never trusts browser-supplied lines. Each inline entry is checked against the actual PR diff: the file must be present as a non-binary section, and both range endpoints must be commentable on the requested side within a single hunk. Failures report per item as `invalid_anchor` and skip that entry. No anchor is invented for you.

The common subcase is `missing_side`. A native v2 entry without a `side` fails anchor validation with reason `missing_side`, and unknown sides are never defaulted. Migrated v1 entries are the one exception, since migration stamps `RIGHT` explicitly. To fix `missing_side`, capture the note where the page knows the side, such as a finding card or a diff cell, and re-export. Or pass `--fallback-general` on `submit` to post the entry as a general comment with its context instead. That fallback is an explicit opt-in per run, not a default. Duplicate entry ids are a different failure: they fail document validation at exit `4`, before submission. See the [feedback contract](feedback-contract.md).

## 📒 The submission ledger cannot be written (exit 1)

Ledger IO is checked before the first post. If the ledger path is not writable, the run fails with exit `1` before anything posts, so no entry is half-submitted by that failure. Fix the path, or point `--ledger <path>` at a writable location, then rerun the same submit command. Reruns resume from the ledger, so entries already submitted in earlier runs skip as `already_submitted`. If a rerun instead reports a `ledger_conflict` failure on an item, the entry changed under a submitted id: correct the ledger or export fresh feedback with fresh ids. See [Feedback workflow](feedback-workflow.md).

## ⏳ GitHub rate limits

Submission paces mutative calls serially, with a minimum interval between them (default 1 second). A `429`, or a `403` carrying `Retry-After` or `x-ratelimit-remaining: 0`, is treated as a rate limit: the CLI sleeps for `Retry-After`, or until the `x-ratelimit-reset` time when that header is absent, and retries a bounded number of times per entry. A bare `403` with neither header is a permission failure, not a rate limit, so check the token scope instead of waiting.

If an entry still fails after those retries, fix the cause and rerun the submit command. The ledger keeps successful items, so the rerun resumes instead of repeating posts. One caution from the contract: an entry marked `uncertain` is reconciled by scanning existing comments for its marker before any repost, and a comment that landed server-side but is not yet visible to that scan can still duplicate on retry. Rerun once, then check the PR before rerunning again. Details are in the [feedback contract](feedback-contract.md).

## 🔒 Credential-shaped render input refused (exit 9)

`render` refuses credential-shaped input before writing any bytes, exit `9`. This is a security refusal, not a rendering bug. Remove the credential-shaped material from the review document you pass as `--input`, then render again. Do not work around it by renaming fields. If the secret came from the reviewed diff itself, treat the diff as exposed to whoever holds that document. See [Security](security.md) and the [threat model](threat-model.md).

## ⚠️ Degraded quality (exit 6, outputs written)

Exit `6` means the run finished at reduced quality and its outputs are already written. The report, review file, or HTML you expected still exists. Treat the content as usable but lower confidence, and read the quality warnings before you act on the findings. With file output, `--json` carries the full `quality` report with `"error": "degraded_quality"`. A stdout-only `review --json` emits the review IR itself instead, with no outcome keys, and still exits `6`. See the exit-code notes in the [CLI reference](cli-reference.md).

## ➡️ Still stuck

Re-run `openfox doctor --json` and read the missing field or unavailable tool literally. Then check the owning contract for your command: [provider contract](provider-contract.md) for agent failures, [agent integration](agent-integration.md) for the `opencode` pin and Mode A, [feedback contract](feedback-contract.md) for feedback validation and submission, and the [CLI reference](cli-reference.md) for flags and exit codes. If the failure touches tokens or untrusted content, start from [Security](security.md).
