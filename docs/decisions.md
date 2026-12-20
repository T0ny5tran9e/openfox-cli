# OpenFox Cycle 1 Decision Register

Owner approved the decision register on 2026-12-14. This file records D1 through D15 with the approved text, the rationale, the approval date, and the source of each decision.

Source precedence: the approved summary in `.omo/plans/openfox-cycle1.md` line 24, then the proposed defaults and "Why it matters" column in `docs/spec.md` §1, then the owner amendments in `.omo/ulw-execute/decision-register-source.md`. Where the amendment and the spec §1 default disagree, the amendment is recorded as the approved value and the correction is named.

The blocking rule in `docs/spec.md` §1.1 is satisfied. The blocking items D1, D3 through D10, D12, and D15 were answered on 2026-12-14. D2, D11, D13, and D14 were approved as written.

## D1. Repository location and ownership

- **Approved:** The OpenFox project is rooted at `/WORK/openfox-cli`. There is no separate `/WORK/openfox` directory. Existing files in the working root are inspected and preserved, including the Rust setup already present. Nothing existing is overwritten, copied, or replaced as part of this specification.
- **Correction:** The spec §1 proposed default was "a new, independent `OpenFox` repository". The owner amended it to the existing working root, so the approved value is `/WORK/openfox-cli`.
- **Rationale:** No source repository is to be modified or used as the project home. The working root already holds Rust setup and must be treated as material to preserve, not disposable scaffolding.
- **Date:** 2026-12-14
- **Source:** plan line 24; `decision-register-source.md` (D1 and "One detail to settle about D1"); spec §1 D1.

## D2. Minimum supported Rust version

- **Approved:** Stable Rust, edition 2024. The MSRV is pinned after the CI image is selected, and recorded in `rust-toolchain.toml` and the CI workflow at scaffold time.
- **Rationale:** The edition and MSRV affect dependency resolution and release builds, so they are pinned once the build image is known.
- **Date:** 2026-12-14
- **Source:** plan line 24; `decision-register-source.md` ("Pending approval as written"); spec §1 D2.

## D3. First direct LLM API

- **Approved:** The first direct provider is an OpenAI-compatible Chat Completions API.
- **Rationale:** It gives OpenFox a native HTTP provider that does not depend on an installed agent CLI.
- **Date:** 2026-12-14
- **Source:** plan line 24; spec §1 D3; `decision-register-source.md` D3.

## D4. First CLI agent adapters

- **Approved:** The first subprocess adapters are OpenCode, Pi, and Claude Code. The Pi adapter targets the maintained `@earendil-works/pi-coding-agent` distribution.
- **Correction:** The register corrects the earlier package suggestion. npm marks `@mariozechner/pi-coding-agent` as deprecated and directs users to `@earendil-works/pi-coding-agent`. The adapter verifies the maintained CLI contract at implementation time and does not hard-code the deprecated package name.
- **Rationale:** These are the first supported headless agents. Pi supports non-interactive print, JSON, and RPC modes, which suits a headless adapter. Each CLI emits a different protocol, so each adapter is validated independently.
- **Date:** 2026-12-14
- **Source:** plan line 24; `decision-register-source.md` (D4 and "Important Pi clarification"); spec §1 D4, §9.3.

## D5. Default LLM and provider

- **Approved:** No implicit default. Every `openfox review` invocation must explicitly name its provider and model.
- **Rationale:** Requiring an explicit choice prevents surprise use of a paid, unavailable, or unintended account.
- **Date:** 2026-12-14
- **Source:** plan line 24; spec §1 D5; `decision-register-source.md` D5.

## D6. Provider fallback policy

- **Approved:** Fallback is disabled by default. It is enabled only when ordered explicitly in TOML.
- **Rationale:** OpenFox never silently switches accounts, models, endpoints, or cost tiers.
- **Date:** 2026-12-14
- **Source:** plan line 24; spec §1 D6, §9.4; `decision-register-source.md` D6.

## D7. Review hosting

- **Approved:** Surge is the first deployment provider, supplied through the deployment adapter.
- **Rationale:** It keeps the first implementation aligned with the intended static-hosting workflow while the provider interface stays independent of Surge.
- **Date:** 2026-12-14
- **Source:** plan line 24; spec §1 D7, §13; `decision-register-source.md` D7.

## D8. Public-link access model

- **Approved with warning:** Published pages are treated as public to anyone who obtains the URL. A hard-to-guess URL is not authentication. No confidential source, proprietary content, or secret is placed in an artifact on the assumption that the URL is private.
- **Rationale:** URL obscurity does not protect content. If private review content must be protected, a separate authenticated hosting design is required, decided outside Cycle 1.
- **Date:** 2026-12-14
- **Source:** plan line 24; spec §1 D8, §13; `decision-register-source.md` D8.

## D9. Feedback transport

- **Approved:** Feedback travels as structured JSON in a GitHub pull-request conversation comment.
- **Rationale:** A static page cannot safely hold a GitHub write credential, so feedback is carried through the PR conversation and validated by the workflow.
- **Date:** 2026-12-14
- **Source:** plan line 24; spec §1 D9, §8.3, §12.1; `decision-register-source.md` D9.

## D10. Feedback-trigger behavior

- **Approved:** A user-created comment triggers a new review run. Bot-generated comments do not recursively trigger regeneration.
- **Rationale:** Relying on user-created comments avoids recursive triggers from workflow-authored comments.
- **Date:** 2026-12-14
- **Source:** plan line 24; spec §1 D10, §12.1; `decision-register-source.md` D10.

## D11. PR patching

- **Approved:** PR patching is out of scope in Cycle 1. Feedback is analyzed and folded into a regenerated review, not committed automatically.
- **Rationale:** Automatic patching and committing expand the attack surface and are deferred to an explicit owner decision.
- **Date:** 2026-12-14
- **Source:** plan line 24; spec §1 D11, §3.2; `decision-register-source.md` ("Pending approval as written").

## D12. Browser compatibility

- **Approved:** Pin Playwright and install its matching browser binaries. The approved baseline is Playwright 1.66.0, Chromium 160.0.8195.19, Firefox 162.0, and WebKit 27.2. CI records the actual installed browser versions.
- **Rationale:** Playwright ties browser binaries to its release. Pinning Playwright itself, rather than promising compatibility with arbitrary independently installed browsers, gives deterministic renderer and browser-test coverage.
- **Date:** 2026-12-14
- **Source:** plan line 24; spec §1 D12; `decision-register-source.md` (D12 and "D12 browser-version reasoning").

## D13. Asset policy

- **Approved:** Inline all required CSS, JavaScript, icons, and fonts where licensing permits.
- **Rationale:** Inlining is required for a genuinely portable single-file artifact that works offline.
- **Date:** 2026-12-14
- **Source:** plan line 24; spec §1 D13; `decision-register-source.md` ("Pending approval as written").

## D14. openfox output format

- **Approved:** JSON is the canonical machine-readable output. An optional compact TOON-style output may be added later.
- **Rationale:** JSON is straightforward to validate and consume from Rust.
- **Date:** 2026-12-14
- **Source:** plan line 24; spec §1 D14; `decision-register-source.md` ("Pending approval as written").

## D15. License policy

- **Approved:** Audit all upstream licenses before copying code or assets. The approved audit method has seven steps, run before any copy:

1. Pin each upstream repository to an immutable commit SHA.
2. Inspect root and nested license files.
3. Inspect asset directories and their individual attribution and license information.
4. Identify licenses of dependencies and bundled assets.
5. Record every copied item, source path, commit, license, and required notice in `THIRD-PARTY-NOTICES.md`.
6. Prefer clean-room Rust reimplementation when copying is unnecessary.
7. Stop and request approval if provenance or licensing is unclear.

- **Rationale:** Reimplementation and copying carry different legal obligations, so the audit precedes any use of upstream material and blocks copying when provenance is unclear.
- **Date:** 2026-12-14
- **Source:** plan line 24; spec §1 D15, §4.1; `decision-register-source.md` (D15 and "D15 license audit method").

## Approval record

- **Approved by:** Owner.
- **Approved on:** 2026-12-14.
- **Blocking rule:** Satisfied. D1, D3 through D10, D12, and D15 were answered on 2026-12-14; D2, D11, D13, and D14 were approved as written.
- **Unresolved items:** None.
