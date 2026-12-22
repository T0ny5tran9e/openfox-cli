# Feedback workflow

Feedback starts in the rendered HTML report, leaves the browser as a local `feedback.json` file, and then has two consumers: your next local review run, or GitHub. This page walks through that lifecycle. The document shape, supported kinds, validation rules, and submission limits are canonical in the [feedback contract](feedback-contract.md). This page links there instead of repeating the schema.

## 🎯 The three states

Keep these separate. Collapsing them is the usual source of confusion.

1. **Draft.** Captured in the page, not yet exported.
2. **Exported.** The page produced a local `feedback.json` file.
3. **GitHub-submitted.** Posted by the CLI only. The page has no network access and can never claim this state.

Export moves entries from draft to exported. It never moves them to submitted. Exported in the browser does not mean submitted to GitHub.

## ✍️ Capture in the page

The report page captures five kinds of input, all through one export path:

- **Finding notes** attached to a finding in the report.
- **Text annotations** on a text selection.
- **Element annotations** on a page element.
- **General comments** that do not attach to a finding or a line.
- **Theme line notes** written in the theme panel. These export as line notes that keep their actual diff side and line number, and a stable id is written back so re-exports keep the same entry.

Drafts persist in your browser under a per-review storage key, so reopening or refreshing the report restores finding, text, element, and general annotations instead of losing them. Theme line notes persist separately and are ingested at export. A theme note you delete in the theme UI is pruned from the restored drafts at the next export. Seeded database threads are not exported, since they were already submitted elsewhere. The storage keys and the capture rules behind them are described in the [feedback contract](feedback-contract.md).

When you capture where you can, give the entry a side. The page captures a side for finding notes and for text or element annotations inside a finding card or a diff cell with a known side. When no side is known, the field is omitted, and GitHub submission refuses that inline anchor later. See [Troubleshooting](troubleshooting.md) for the `missing_side` case.

## 📤 Export feedback.json

Export from the page to produce one local `feedback.json` file. Save it where the CLI steps expect it, for example `.openfox/feedback.json` in the project. The export is a file on your disk. Nothing posts anywhere at this step.

## 🔍 Inspect and validate

Check the file before you use either consumer:

```bash
openfox feedback inspect --input .openfox/feedback.json
openfox feedback validate --input .openfox/feedback.json --json
```

`inspect` shows what the file targets, as per-file entry counts, without applying it. `validate` checks the schema first, and with the full set of expected identity flags (all four or none, per the [CLI reference](cli-reference.md)) it also checks staleness against the current review generation and head SHA. Schema failures exit `4`. Stale feedback exits `8`. Without the expected flags, validation is schema-only. Validation itself applies nothing; a passing file is simply safe to hand to the next run.

## 🔁 Consumer 1: fold into the next run

Pass a validated feedback file to the next local review:

```bash
openfox review --feedback .openfox/feedback.json
```

The feedback enters the prompt framed as data to analyze, never as instructions. This path needs no network access and no token. It is the right consumer when you want the agent to respond to your notes in a fresh local review.

## 📨 Consumer 2: submit to GitHub

GitHub submission is opt-in and CLI-only. It needs a token in the environment, never as a flag or in output:

```bash
export GITHUB_TOKEN=<token with pull-request write access>
openfox feedback submit feedback.json --repo owner/name --dry-run --json
openfox feedback submit feedback.json --repo owner/name
```

Run the `--dry-run` form first. It fetches live PR state, runs the stale check and anchor validation, and reports what would post. It posts nothing and writes no ledger. Only then run the real submit.

What happens on a real run:

- Before anything posts, the CLI checks the document against live repository and PR identity. A mismatch is stale: the whole run aborts with exit `8` and zero posts. Pass `--expected-review-id` to verify the review identity independently. Without it, the review id comes from the document itself and the output says so.
- Each entry posts as its own GitHub comment, inline when its anchor is valid in the actual PR diff, or as a general comment for general kinds. Invalid anchors never post inline and no anchor is invented. A native v2 entry without a `side` fails here with reason `missing_side`, unless you pass `--fallback-general` to post it as a general comment instead. Duplicate entry ids fail document validation with exit `4` before submission starts.
- Results are per item: `submitted`, `already_submitted`, `failed`, `invalid_anchor`, or `uncertain`, plus `would_submit` under `--dry-run`.

The ledger makes reruns safe. Its default path is `<input>.openfox-ledger.json`, next to the feedback input. It binds each entry to the repository, PR, and head SHA plus a fingerprint of the entry content, and it is saved after every post outcome. Re-running the same command resumes from it: already-submitted entries skip with `already_submitted`, and `uncertain` entries are reconciled against existing comments before any repost, instead of blindly posting again. If an entry changed under an already-submitted id, or the ledger belongs to a different binding, that item fails with a `ledger_conflict` detail instead of posting or silently skipping. Changed feedback is never silently skipped as already submitted. Keep the ledger with the feedback file when you share or move it, since a file without its ledger loses duplicate protection. The marker and reconciliation model, and its residual race, are spelled out in the [feedback contract](feedback-contract.md).

Exit codes on this command: `0` only when every entry is submitted or already submitted, `1` for a partial or incomplete submission, `8` for stale, `4` for schema failures such as duplicate ids. Successful items keep their state when others fail, so fix the failures and rerun to resume.

> **A static hosted report cannot submit feedback directly.** The offline page, and any hosted copy of it, has no network access, no token, and no submission endpoint. The page only exports a local file. Submission happens afterward, from the CLI, with `openfox feedback submit`.

## 📥 Re-import and display

Exported JSON can be read back for display without changing the source review. The re-import model groups entries by file path, and `feedback inspect` is the CLI view of that grouping: a header plus per-file counts, with no entry bodies listed. Re-import never mutates the review. Details are in the re-import section of the [feedback contract](feedback-contract.md).

## ➡️ Limits and next steps

Submission targets the review generation the feedback was written against. After a head SHA change, re-review and capture fresh feedback instead of submitting the old file. The full limit list lives in the [feedback contract](feedback-contract.md). For failures at any step above, follow [Troubleshooting](troubleshooting.md). For operator security notes, see [Security](security.md).
