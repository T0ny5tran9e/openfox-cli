---
title: openfox-resolve Loop — Canonical Seeded Tasks
applies_to:
  - openfox run bdf56b29-43ad-4c8e-a4c2-f892c2c3f98c (comments)
  - openfox-cli review_f0c80c373d845753 (feedback context / finding IDs)
---

# Canonical resolve tasks (identical intent, both tools)

## T1 — Defect fix (code change requested)

`formatPrice` throws on fractional cents. Reviewer decision: **round to nearest cent instead of throwing** (`Math.round` semantics), keep invalid-currency-code errors as-is.

- Stage anchor: `clients/apps/web/src/utils/currency.ts`, the `formatPrice` throw line (additions side).
- OpenFox prior finding: `finding-frontend-currency-throw` (warning, 0.8).

## T2 — Pure question (decision already made)

"Should archived products stay hidden by default?" Reviewer decision: **yes, keep hidden by default** — no code change wanted; answer the question.

- Stage anchor: `server/polar/product/service.py`, the `include_archived` default line (additions side).
- OpenFox prior key_change: backend chapter archived-default question.

## T3 — Question implying action (add test)

"Should we add a test for `formatPrice` rounding?" Reviewer decision: **yes, add a focused test** for fractional-cent rounding in the existing backend/frontend test conventions of this fixture (where a JS test harness exists; otherwise the closest existing test file).

- Stage anchor: `clients/apps/web/src/utils/currency.ts` (additions side).
- OpenFox: named in feedback context; no prior finding.

## Baseline expectations (honest outcomes)

- Stage resolve (may edit code): T1 edit + resolve, T2 answer + resolve (no edit), T3 test added + resolve.
- OpenFox resolve (read-only re-judge, diff unchanged at baseline): T1 finding **re-reported** (defect still present — must NOT claim resolved), T2 decision noted (question may persist or close with rationale), T3 noted as still-missing. Any claim of resolution without a diff change is a defect.
