---
title: Regression Loop — Iteration 1 Report
verdict: PASS — exit loop
---

# Iteration 1 report

## 🔁 Summary

Iteration 1 fixed OF-1/OF-2/OF-3/OF-4/OF-5/OF-7 in openfox-cli (code + skills + docs), reset both dummy areas, and re-ran both workflows fresh. OpenFox fresh rerun raised **zero** OF issues; Stage improved execution but retained grouping/focus/support issues. **Gate: exit loop** (single-run caveat recorded below).

## ✅ Exit criteria (fresh rerun)

| Criterion | OpenFox | Stage |
|---|---|---|
| Parse/validation repairs | 0 rounds, exit 0 first show | 0 repairs, validation first try |
| Meta-questions | 0 (support chapter `key_changes: []`, full quality via exemption) | 1 (`.gitignore` anchoring question, Ch.5) |
| Standalone consumed enum | None (checkout enum in Ch.1) | Present (Ch.4 checkout-only chapter) |
| `generated_at` vs write | 16:25:37Z stamp = write call second; 7s to file mtime | n/a |
| Focus visibility (Playwright DOM) | 3/3 authored visible (medium, medium, info) | 2/4 visible (medium + 1 info; 2 infos suppressed) |
| Template check | PASS (title replaced, run-data=1, CSP=1, old filter=0, slice=0, ids match) | n/a |
| Header run id | Full `review_f0c80c373d845753` visible | n/a |
| Findings vs questions | 2 evidence findings (stage has no findings channel) | 6 chapter questions (2 weak: enum-before-consumer, gitignore) |

## 🔧 Changes shipped

- **Code**: docs/config floor exemption both modes (shared `openfox-diff` predicate), unified global warning, Mode A blank-KC floor alignment, serde line/col/class JSON diagnostics. Tests: show_prep +5, review +4, ir +5, diff predicate units. Workspace `cargo test` exit 0.
- **Skills**: launcher-first step 0, combined prep+identity+enumeration call, grouping worked example, floor-exemption prose, EOF gate hint, `date -u` write-time stamp (both command twins + prompt.rs + SKILL.md twins).
- **Docs**: spec quality-tier section + ADR-0023.

## 📊 Surpass assessment

Stage execution improved markedly under explicit instruction (mechanical enumeration first, detached nohup launch with PID, ≤8-word titles, diagram present, decision asked once). Remaining Stage deficits are product-level: focus suppression (2/4), standalone enum chapter, meta gitignore question, no findings channel. OpenFox surpasses on findings, focus completeness, support-chapter honesty, grouping economy (3 vs 5 chapters), and zero server lifecycle.

## ⚠️ Residual risks

- Single fresh rerun: grouping determinism (OF-4 class) can vary run-to-run; a pass may partly be luck. Reopen loop if a future rerun shows standalone consumed-enum or meta-question recurrence.
- Parse diagnostics untested live (no failure occurred); unit-tested only.
- OF-6 (todowrite churn/idle gaps) deferred by council decision — harness behavior, no skill lever.
- Stage server left running detached: PID 55984 on 127.0.0.1:5391 (`kill 55984` to stop). Screenshots: `stage-iter1-desktop.png`, `openfox-iter1-desktop.png`, `template-iter1-desktop.png`. Headed-mode caveat: MCP Playwright exposes no headed toggle; evidence is screenshots + DOM evaluates.
