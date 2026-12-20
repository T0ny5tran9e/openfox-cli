---
title: Regression Loop — Unified Issue Register
iteration: 1
source_sessions:
  - ses_d71ac107affeArePYAurtHmD60
  - ses_d71abf15effe1K8Sazb7JXPkou
---

# Regression loop — unified issue register

## 🔁 Loop graph

```mermaid
flowchart TD
    accTitle: OpenFox regression loop
    accDescr: Discovery, planning, implementation, reset, rerun, comparison, and loop gate

    discovery["1 Discover issues"] --> research["2 Research fixes"]
    research --> plan["3 Plan tools and council review"]
    plan --> implement["4 Implement openfox fixes"]
    implement --> docs["5 Update docs"]
    docs --> push["6 Git push"]
    push --> reset["7 Reset dummy areas"]
    reset --> rerun["8 Fresh rerun both workflows"]
    rerun --> compare["9 Playwright and session comparison"]
    compare --> gate{"Issues remain?"}
    gate -->|yes| discovery
    gate -->|no| done["Exit: openfox surpasses stage"]
```

## 📋 Evidence sources

| Source | Proves | Limit |
|---|---|---|
| Session transcripts (stripped) | Flow, ordering, retries, claims | Tool args/outputs stripped |
| On-disk artifacts (`agent-output.json`, DB) | Content: questions, `generated_at`, focus data | Post-fix state only |
| Playwright DOM (Run 3) | Rendered focus visibility, header id | Headed mode unavailable via MCP |

## 🐛 OpenFox issues (fix here)

| ID | Sev | Issue | Evidence | Cluster |
|---|---|---|---|---|
| OF-1 | high | Hand-written JSON fragile: missing EOF brace, 3 reads + misdiagnosis (~2 min) | Transcript L727–746; gate caught pre-show | C1 Authoring |
| OF-2 | high | Meta-question fabricated to satisfy substantive floor in support chapter (`dist/` gitignore question), 3rd consecutive run | Artifact ch4 key_change vs skill ban | C2 Floor |
| OF-3 | medium | `generated_at` stamped at enumeration (14:37:50), written 14:40:46 | Artifact vs transcript L713/L720 | C1 Authoring |
| OF-4 | medium | Grouping nondeterminism: checkout enum split alone (Run 3) vs folded (Run 2); enum chapter after consumers violates foundation-first | Artifact chapters; transcript L799–802 | C4 Grouping |
| OF-5 | low | Prereq probes before launcher resolution; enumeration after grouping prose | Transcript L685–710 | C5 Order |
| OF-6 | low | Silent bash call, long idle gaps, todowrite churn | Transcript L692–693, gaps | C5 Order |

## 🐛 Stage issues (surpass, do not fix stage)

| ID | Sev | Issue | Evidence |
|---|---|---|---|
| ST-1 | high | Info focus areas suppressed in UI (3 authored infos hidden, order-independent) | DOM Run 3: medium true, infos false×3 |
| ST-2 | high | Server lifecycle: foreground `show` killed by shell timeout, nohup relaunch, orphan risk, wrong Ctrl+C advice | Transcript L1161–1185 |
| ST-3 | medium | Hunk miscount 14→15, caught only after writing JSON; full rewrite | Transcript L1128–1157 |
| ST-4 | medium | Risk calibration: currency formatting standalone **low** vs OpenFox medium+finding; reasons suppressed in report | Transcript L1197–1214 |
| ST-5 | medium | Same decision asked twice (service default + dashboard default) | Transcript L1204–1205 |
| ST-6 | low | Diagram `null` for multi-component flow (present Runs 1–2) | Transcript L1212 |
| ST-7 | low | 9-word chapter title (skill max 8); currency utility ordered after consumer; catch-all config+docs chapter | Transcript L1197–1201 |

## ✅ Verified fixed (hold the line)

| ID | Fix | Proof |
|---|---|---|
| F1 | All focus areas render incl. `info` | DOM Run 3 all true |
| G2 | Full run id in header (no `slice(0,8)`) | DOM `review_a8f398826c36ef68` true |
| F3a | Zero dropped refs/anchoring, 3 runs | `show` exit 0, dropped=0 |
| F3d | Project-pinned binary named in report | Transcript L781 |
| N3 | Report counts from `finding_ids` | 2+1+0+0=3 consistent |

## 🎯 Fix clusters for council plan

| Cluster | Covers | Candidate direction |
|---|---|---|
| C1 Authoring integrity | OF-1, OF-3 | Structural gate helper with line/column + brace-depth diagnostics; write-time stamp check |
| C2 Substantive floor | OF-2 | Docs/config-only chapters exempt from floor (principled, testable) over regex meta-detection |
| C4 Grouping determinism | OF-4 | Skill worked example: consumed enum/schema joins foundation chapter |
| C5 Workflow order | OF-5, OF-6 | Single combined prep+identity+enumeration call; launcher-first checklist |

## 📏 Surpass criteria (exit gate)

- OpenFox iteration report shows zero OF issues in fresh rerun analysis.
- Playwright: focus 3/3 visible, full run id, template ids match, findings ≥ stage questions.
- No parse-gate failure, no meta-question, `generated_at` at write time, enum not split alone.
