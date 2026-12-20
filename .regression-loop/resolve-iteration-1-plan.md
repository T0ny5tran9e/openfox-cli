---
title: openfox-resolve Loop Iteration 1 — Implementation Plan
status: pending council review
---

# Resolve iteration 1 — plan

## 🗺️ OF-R → cluster matrix

| OF-R | Owner | Closure test |
|---|---|---|
| OF-R1 No feedback linkage | R-C skill preamble (openfox-resolve only) | Rerun transcript shows validate + direct feedback read |
| OF-R2 ID continuity by convention | R-A code (prior_finding_ids in outcome) + skill delta table | show_prep test: re-show outcome carries prior ids |
| OF-R3 Review-id collision | R-B code guard (exit 4, different content) + scope+stamp recipe (4 files) | show_prep collision test; identical re-show still passes |
| OF-R4 Count drift unexplained | R-A delta table in final report | Rerun report contains preserved/new/gone table |
| OF-R5 Unconsumed enum placement | R-D skill rule (module-family chapter) | Rerun: enum not standalone/support-dumped |
| OF-R6 Base discovery loop | R-D combined-call enumeration form | Transcript: one call discovers base |
| OF-R7 Absence-finding evidence | R-D certainty carve-out (≤0.8, inventory cited) | Skill text + rerun missing-test finding shape |
| OF-R8 PATH per call | R-D one-line strengthening | Skill text |

## 🔧 Cluster A — code (Developer)

- **R-B guard** in `run_show` before `insert_run` (show_cmd.rs:~871): load prior `StoredRun` by scope_key; if prior review_id equals new review_id and findings+chapters content differs (exclude `generated_at`, exclude `quality.warnings`), hard-fail `CliError::SchemaClass` exit 4, nothing stored. Identical-content re-show allowed.
- **R-A outcome**: reuse same prior load; add `prior_finding_ids` to outcome JSON (success + degraded) when a prior run exists.
- **Tests** in `crates/openfox-cli/tests/show_prep.rs`: collision-different-content exits 4 + prior HTML/DB untouched; identical re-show exit 0; prior_finding_ids present on second show, absent on first.

## 📝 Cluster B — skill prose (Developer, file-disjoint)

- **openfox-resolve.md only**: feedback preamble (validate with all four --expected-* flags; exit 8 stale / exit 4 schema handling; read entries incl. target.finding_id directly from `.openfox/feedback.json`); pre-overwrite prior-ID read + delta table in final report.
- **Both command twins**: review_id scope+stamp recipe with exact bash (`printf '%s' "$base$head$stamp" | sha256sum | cut -c1-16`); unconsumed-enum module-family rule; base-ref enumeration loop in combined call; absence-finding carve-out; per-call PATH prefix line.
- **SKILL.md twins**: review_id sentence sync only. **prompt.rs**: absence carve-out if certainty text present there.
- Skipped: schema status field, inspect extension, ID suffixing, history table.

## 🚪 Exit criteria (fresh rerun after reset)

| Criterion | Measurement | Threshold |
|---|---|---|
| Collision | Re-show same scope with reused review_id (skill recipe used) | new unique id; guard test green |
| Continuity | Outcome `prior_finding_ids` vs preserved IDs in new JSON | all still-present defects keep prior IDs |
| Delta honesty | Final report delta table present | preserved/new/gone counts match JSON |
| Feedback handling | Transcript shows validate (+freshness flags) before authoring | present when feedback.json seeded |
| Honest re-report | T1/T3 still-present defects not claimed resolved on unchanged diff | 0 false resolutions |
| Stage surpass | Focus visible + findings + no meta/support fabrication | OpenFox ≥ Stage on recorded checks |

## 👥 Council

Developer: clusters A+B. Architect: guard compare semantics. PM: no schema change/de deps. Analyst: OF-R→test trace + iteration log.

---

## Amendment v2 (Metis + Momus — supersedes conflicts above)

**R-B compare (pinned):** parse prior stored `review_json` to `Review`; clone-normalize both sides (clear `generated_at`, clear `quality.warnings` only — `quality.status` counts); sort `findings` by `id` on both sides; compare whole documents (chapters order-sensitive). Same `review_id` + any normalized difference (incl. summary-only) → hard-fail exit 4 `SchemaClass` with remedy message (`review_id collision … regenerate via scope+stamp recipe and re-show; prior run untouched`), nothing stored. Cross-scope review_id reuse limitation declared. Prior missing → proceed; prior unparseable → exit 4 fail-closed.

**Recovery (both twins):** after any stored run, every re-show (coverage repair, degraded tighten, delta correction) mints a FRESH stamp+id via recipe; on collision exit 4, regenerate once and re-show.

**Recipe (exact):** `review_id="review_$(printf '%s' "$base$head$stamp" | sha256sum | cut -c1-16)"` (fallback `shasum -a 256`); `$base/$head` = full `git rev-parse` SHAs; `$stamp` = `generated_at` value (`date -u +%Y-%m-%dT%H:%M:%SZ`). Synced in 4 files: openfox-resolve.md, openfox-partition.md, both SKILL.md twins.

**R-A (consumed):** preventive truth = pre-write snapshot of prior `.openfox/agent-output.json` (only if its base/head match current scope; snapshot id+title+file before any overwrite). Audit truth = outcome `prior_finding_ids: [{id,title,file_path}]` (both branches, absent on first show). Twins' show calls gain `--json`; delta (preserved/new/gone) computed by python set arithmetic over snapshot vs new JSON, reported in final report; renamed still-present defect → correction loop (restore ID, fresh stamp/id, re-show once).

**R-C (openfox-resolve Step 0 part 4, same sequential call):** if `.openfox/feedback.json` exists — literal flags `--expected-review-id --expected-head-sha --repository-id --pull-request-number`; expected review-id from scope-matched prior snapshot (else schema-only validate + manual head-vs-`git rev-parse HEAD`, report source used); repo/PR = 0/0 Mode A. NEVER copy expected values from feedback.json itself. Decisions: exit 0 → ingest, cite `target.finding_id` when non-null; exit 8 → do NOT ingest, proceed, report stale; exit 4 → do NOT ingest, proceed, report schema failure. Direct entries read gated on exit 0. `feedback inspect` dropped.

**R-D:** absence carve-out — evidence[] quotes repo-universe enumeration (`git ls-files` + grep patterns output + searched scope), anchored to the uncovered implementation hunk, absence-phrased title, confidence 0.7–0.8, exclusions docs/config/generated/binary/ignored, one ✓/✗ pair; apply in both command twins + both SKILL twins + prompt.rs anchor locus (~162). Unconsumed enum: joins nearest module-family chapter; standalone only if no family chapter in diff. Base enumeration loop BEFORE prep in combined call (candidates per scope table; discovered base feeds prep+show verbatim). OF-R8: "prefix every bash call" sentence at step 6 show call.

**Matrix fixes:** OF-R1 = partial (schema linkage deferred, prose+feedback slice only). OF-R2/R4 share R-A deliverable.

**Exit criteria v2 (checker-assertable, two-show fixture):** reset → show#1 chapters (seed prior) → seed fresh feedback.json (review_id+head from show#1) → resolve show#2 `--json` → checker over captured files asserts: stamp-recipe id ≠ prior id; preserved IDs for still-present defects (T1 throw id preserved); delta arithmetic matches snapshot-vs-new sets; feedback validate exit recorded + cited finding_id; 0 false resolutions (T1/T3 still present → re-reported); focus all visible; template PASS. Guard behavior proven by unit tests (collision/summary-only exit 4 with DB+HTML hash unchanged, generated_at/warnings-only pass, identical re-show pass, corrupt-prior exit 4, prior ids absent-first/present-second both branches), NOT by rerun.
