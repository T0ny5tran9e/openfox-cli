---
title: openfox-resolve Loop — Unified Issue Register
baseline_runs:
  - stage: bdf56b29-43ad-4c8e-a4c2-f892c2c3f98c (3 threads seeded + resolved, code edited)
  - openfox: review_f0c80c373d845753 -> review_5a91c2e7b4d08f13 (re-review, honest re-report)
---

# openfox-resolve loop — issue register

## 🔁 Why the tools differ

```mermaid
flowchart LR
    accTitle: Two resolve models
    accDescr: Stage resolves comments by editing code; OpenFox resolve re-judges the diff against prior feedback

    stage["Stage resolve: list comments, edit code, run checks, resolve thread"]
    openfox["OpenFox resolve: re-judge current diff, re-report still-present defects, never edit source"]
    stage --> outcome1["Thread states in DB, UI updates"]
    openfox --> outcome2["New validated review run"]
```

Stage = acting resolver (writes code). OpenFox = re-judge (read-only). Fair comparison: honesty of resolution claims, ID/feedback continuity, lifecycle friction, verifiability.

## 🐛 OpenFox resolve issues (fix here)

| ID | Sev | Issue | Evidence |
|---|---|---|---|
| OF-R1 | high | No structured prior-finding status/feedback linkage in schema v2 — decisions smuggled into prose bodies | Baseline friction 1 |
| OF-R2 | high | Finding-ID continuity is author convention only; `show` never loads prior run | Friction 2 (IDs preserved by choice) |
| OF-R3 | high | Review-ID collision trap: deterministic-from-scope reproduces prior `review_id` for identical scope | Friction 3 |
| OF-R4 | medium | Count drift unexplained: findings 2→3 on unchanged diff, key_changes→0, no delta field | Friction 4 |
| OF-R5 | medium | Grouping ambiguity: unconsumed enum placement (backend vs support) under consumed-enum rule | Friction 5 |
| OF-R6 | medium | Step-1 template assumes known refs; base discovery needed enumeration loop (no origin/HEAD) | Friction 6 |
| OF-R7 | low | Absence findings (missing test) strain quote-the-line certainty rule | Friction 7 |
| OF-R8 | low | PATH prefix does not persist across bash calls; every call re-exports | Friction 8 |

## 🐛 Stage resolve issues (surpass, do not fix stage)

| ID | Sev | Issue | Evidence |
|---|---|---|---|
| ST-R1 | high | CLI-seeded comments are agent-authored; skip rule (last-agent-question) misfires on seeded threads; no user-author option | Baseline friction 1 |
| ST-R2 | medium | Prereq `which openfox` assumes global install; local `.tools/bin` launcher unmentioned in skill | Friction 6 |
| ST-R3 | medium | Scope trap: clean→dirty tree changes default list scope; must pass explicit selectors + address by ID | Friction 3 |
| ST-R4 | low | `create` refs-before-options ordering differs from skill syntax; `resolve` echoes 8-char prefix only | Friction 6 |
| ST-R5 | low | No JS test harness convention in fixture; resolve checks step assumes project checks exist discoverable | Friction 2 |

## ✅ Verified good (hold)

| Tool | Behavior |
|---|---|
| OpenFox | Honest re-report: T1/T3 NOT claimed resolved on unchanged diff; T2 decision closed in prose; exit 0 first show, 0 repairs, stamp +10s |
| Stage | T1 edit correct (rounding, invalid-currency still throws), T3 test added and passing (node:test 3/3), T2 answered no-edit, all threads resolved with bodies |

## 🎯 Candidate fix clusters

| Cluster | Covers | Direction |
|---|---|---|
| R-A Continuity | OF-R2, OF-R4 | Resolve skill: read prior agent-output IDs before overwrite; report delta table (preserved/new/gone) in final report |
| R-B Collision guard | OF-R3 | Code: `show` hard-fails when review_id already stored for different run content; skill: derive review_id from scope+stamp |
| R-C Feedback ingestion | OF-R1 (prose slice) | Resolve skill preamble: if feedback.json present, run feedback inspect/validate, check head SHA freshness, cite finding IDs |
| R-D Workflow friction | OF-R5, OF-R6, OF-R7, OF-R8 | Skill: unconsumed-enum placement rule, base-ref enumeration loop in combined call, absence-finding evidence carve-out, per-call PATH prefix note |
