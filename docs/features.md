---
title: "OpenFox feature catalog"
date: 2026-12-15
branch: refactor/local-first-v1
source_of_truth: docs/spec.md
---

# OpenFox feature catalog

Source of truth is `docs/spec.md`. Status date is 2026-12-15 on branch `refactor/local-first-v1`.
Statuses are honest per current evidence in the acceptance checklist and completion report, so fake-agent passes are not marked as live-model passes. Rows depending on a live-model run, on Mode A in-session execution, on the browser rerun, or on the online security scans are in-progress, not done.

## 🧭 Chapter review pipeline (`REVIEW`)

| ID | Feature | Status | Phase | Acceptance pointer |
|---|---|---|---|---|
| `F-REVIEW-001` | Chapter planning, `openfox chapters` with stable IDs and file assignments | done (fake + live attempt 5 PASS; single-model evidence) | v1 | `docs/spec.md` Commands and Definition of done; checklist row Standalone CLI reviews a local Git project (PASS fake-agent path / NOT verified live); `crates/openfox-cli/tests/local_e2e.rs` fake-agent chapters run |
| `F-REVIEW-002` | Single-chapter generation by ID and full pipeline to validated Review IR in `.openfox/review.json` | in-progress (fake-agent only) | v1 | Checklist row Dummy end-to-end run (fake agent); spec Commands and Review IR local identity defaults, fake-agent scope only |
| `F-REVIEW-003` | Chunked or resumable generation beyond single-shot whole-diff | deferred | v1 | `docs/completion-report.md` Verification status, known limitations deferred past v1 |

## 🤖 Agent adapters and headless runs (`AGENT`)

| ID | Feature | Status | Phase | Acceptance pointer |
|---|---|---|---|---|
| `F-AGENT-001` | Pinned OpenCode Mode B adapter, `opencode run --format json`, prompt on stdin, NDJSON `part.text`, no shell, no silent fallback | done (fake + transport smoke + live attempt 5 PASS; single-model evidence) | v1 | Spec Agent contract; ADR-0004 in `docs/decisions.md`; checklist row Fake-agent tests pass without credentials (fake + transport smoke only; full live unverified, see `F-AGENT-002`) |
| `F-AGENT-002` | Real-model Mode B chapter run completing all chapters live | done (single recorded live run) | v1 | Checklist row Real-model full review, PASS (one recorded run). Attempt 1 (2026-12-15): exit 4 unknown field files in 87s - sanitizer fix applied. Attempt 2: provider timeout 600s exit 3 (default model). Attempt 3: exit 4 missing required summary in 110s (opencode/deepseek-v4.1-flash-free). Attempt 4 (2026-12-15, post-skeleton prompt, opencode/deepseek-v4.1-flash-free): exit 4 in 88s - severity "error" outside critical|warning|info enum; severity-alias normalization + skeleton interpolation applied after; Attempt 5 (2026-12-15, interpolated skeleton + severity-alias normalization, opencode/deepseek-v4.1-flash-free): PASS exit 0 in 89s - 4 chapters, 5 findings (all planted dummy defects found), fresh .openfox/review.json, dummy tree clean. Single flash model on the dummy diff only; re-verify on other models. |
| `F-AGENT-003` | Mode A commands `/openfox-partition` and `/openfox-resolve` under `integrations/opencode/commands/` | in-progress (NOT verified in-session; existence PASS only) | v1 | Checklist row Agent-native commands exist (NOT verified - existence PASS only); in-session execution unverified, existence and command content only |
| `F-AGENT-004` | Claude, Pi, and direct adapters beyond OpenCode, Pi integration is README-only | deferred | v1 | --agent also accepts claude-code, pi, and direct from the earlier design; they are unsupported and unclaimed in v1 (may break); the only supported contract is opencode. Also deferred, fallback-provider bound partitioning per completion report known limitations |

## 📁 Local artifacts (`LOCAL`)

| ID | Feature | Status | Phase | Acceptance pointer |
|---|---|---|---|---|
| `F-LOCAL-001` | Local diff snapshot and inventory, `openfox diff` never calls an agent | done | v1 | Spec Commands, `openfox diff`; checklist row Standalone CLI reviews a local Git project |
| `F-LOCAL-002` | Single-file offline HTML rendering from validated Review IR | in-progress (until browser rerun) | v1 | Spec Commands, `openfox render`; checklist row Rendered HTML is a single offline file, render suite passed, browser suite NOT RUN, see `F-LOCAL-003` |
| `F-LOCAL-003` | Browser suite rerun for the rendered offline file | in-progress (blocking per spec DoD) | v1 | Checklist row Rendered HTML, NOT RUN; completion report Verification status says browser suite not rerun; spec Definition of done requires a browser suite rerun (blocking) |
| `F-LOCAL-004` | Local feedback lifecycle, inspect and validate with stale rejection, folded in as data | done | v1 | Spec Feedback lifecycle; ADR-0007; checklist row Feedback round-trips export, validate, re-import as data |
| `F-LOCAL-005` | Identity remodel replacing zero-filled schema-v1 GitHub identity fields | deferred | v1 | ADR-0003 keeps fields for compatibility; completion report known limitations, schema-v1 GitHub identity zero-filled for local runs |

## ⌨️ CLI commands and diagnostics (`CLI`)

| ID | Feature | Status | Phase | Acceptance pointer |
|---|---|---|---|---|
| `F-CLI-001` | Global `--json` mode, one JSON object on stdout, and the shared exit-code contract | done | v1 | Spec Exit codes and Global `--json`; `docs/cli-reference.md` Global options and Exit codes; `crates/openfox-cli/tests/cli.rs` `json_outcome` helper and `--json` tests |
| `F-CLI-002` | `openfox doctor` local readiness report that installs and edits nothing | done | v1 | Spec Commands, `openfox doctor`; `docs/cli-reference.md` doctor section; `crates/openfox-cli/tests/cli.rs` `doctor_exits_zero_with_probed_report` |

## 📦 License, crates, and CI (`DIST`)

| ID | Feature | Status | Phase | Acceptance pointer |
|---|---|---|---|---|
| `F-DIST-001` | Apache-2.0 only license with full `LICENSE` and frozen provenance files | done | v1 | ADR-0006; checklist row Apache-2.0 workspace license with a full LICENSE file PASS |
| `F-DIST-002` | Eight `openfox-*` crates only, hosted crates removed, CI audit pin fix | in-progress | v1 | ADR-0005; checklist rows on crate names and no Surge, GitHub API, or deployment code; completion report CI audit pin fix and Verification status (`cargo deny check advisories` NOT RUN locally; `gitleaks` secret scan NO RESULT RECORDED) |

## 🔄 How to update

- Edit the feature row status in this file when evidence changes, then update the `date` in the frontmatter to the day you made the change.
- Point the acceptance pointer at the line or section that proves the new status, never ahead of the evidence.
