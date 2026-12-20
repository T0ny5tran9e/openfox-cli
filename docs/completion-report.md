# OpenFox completion report

## 📌 Local-first v1 refactor

OpenFox has been refactored from the hosted Cycle 1 design to a local-first v1. This report records that refactor. Where the earlier hosted completion evidence conflicts with the v1 specification in `docs/spec.md`, the specification wins and the hosted behavior is treated as superseded history, not current behavior.

- **Baseline commit:** `44cef8e`. The local-first refactor starts from this commit.
- **Governing specification:** `docs/spec.md`, rewritten wholesale for local-first v1. The previous 1687-line hosted Cycle 1 specification is replaced in full.
- **Result:** a local Rust tool with two modes (Mode A agent-native inside a current OpenCode session, Mode B standalone CLI), local files under `.openfox/`, and no hosted surface of any kind.

## 🔀 What changed

- **Modes defined.** Mode A runs `/openfox-partition` inside the current OpenCode session with no nested process. Mode B runs the `openfox` binary and, when needed, spawns the installed OpenCode CLI as a child process under the pinned contract in `docs/agent-integration.md`.
- **Commands defined for v1.** `openfox chapters --opencode ./project`, `openfox chapters --agent opencode --project ./p`, `openfox chapter --id x`, `openfox review`, `openfox diff --project --base --head --json`, `openfox render --input .openfox/review.json --output .openfox/review.html`, `openfox feedback inspect`, `openfox feedback validate`, `openfox doctor`, and global `--json` on every command. See `docs/cli-reference.md`.
- **Explicitly out of scope for v1.** Surge and all hosted publishing, GitHub pull request automation and GitHub API tokens, automatic commit/push/merge, global config installs, a required direct LLM API, and any database.
- **Crates renamed.** The workspace is documented with the `openfox-` names only: `openfox-core`, `openfox-schema`, `openfox-diff`, `openfox-agent`, `openfox-review`, `openfox-feedback`, `openfox-render`, and `openfox-cli`. The hosted `fox-github` and `fox-deploy` crates are removed, with no replacement under a new name.
- **License scope.** Apache-2.0 only[^apache-2].
- **Review IR compatibility.** The `repository` and `pull_request` IR fields are retained for schema compatibility and stamped with zeroed local defaults (`repository.owner` empty, `repository.name` `local`, `repository.id` `0`, `pull_request.number` `0`, `pull_request.url` empty). See ADR-0003 in `docs/decisions.md`.
- **Agent adapters beyond OpenCode.** --agent also accepts claude-code, pi, and direct from the earlier design; they are unsupported and unclaimed in v1 (may break); the only supported contract is opencode.

## 🤖 OpenCode contract pinned

Mode B pins OpenCode v1.19.6 behavior[^opencode-cli], in full in `docs/agent-integration.md`:

- `opencode run --format json` with the prompt on stdin, written and then closed.
- `--model` optional, forwarded verbatim only when the operator supplies one.
- Project directory as the child current directory, with `--dir` passed where the installed version accepts it.
- NDJSON output assembled from `part.text` values in order.
- Exit `0` for success and `1` for failure, with timeout and output caps on every call.
- Argv-array spawn only, never a shell string.
- No silent fallback to another agent, model, or direct API on any failure.

## 📚 Documentation rewritten

- `docs/spec.md` replaced wholesale for local-first v1 (modes, out-of-scope list, commands, crates, IR local defaults, pinned agent contract, exit codes, definition of done).
- `docs/architecture.md` rewritten for the eight `openfox-*` crates, the two modes, local `.openfox/` state, and the trust boundaries created by removing every remote surface.
- `docs/decisions.md` rewritten as an ADR list, including the IR-compatibility record (ADR-0003), the process-spawn-not-server record (ADR-0004), and the no-hosted-features record (ADR-0001).
- `README.md` rewritten for local-first usage, both modes, and the v1 command set.
- `docs/agent-integration.md` created to pin the OpenCode child-process contract.
- `docs/cli-reference.md` created as the complete command and flag reference.
- `docs/testing.md` created to list the local-first checks: crate tests, fake-agent adapter tests, CLI tests, offline browser tests, and security hygiene checks.

All of the above use Mermaid flowcharts with `accTitle` and `accDescr`. No ASCII diagrams are used.

## 🔒 Provenance preserved

- `THIRD-PARTY-NOTICES.md` is untouched by this refactor. It remains the record of upstream inspection and license status.
- `docs/upstream-references.lock` is untouched by this refactor. Every upstream pin in it still resolves to the same inspected commit.
- Code and documentation changes are in the same branch.

## 🛠 CI audit pin fix

The CI audit step carried a pin defect inherited from the hosted design, where the audit form depended on unpinned fetch behavior. CI pins audit-tool versions (cargo-audit 0.23.0, cargo-deny 0.21.0); advisory DB fetched fresh in CI - pinning tools, not the DB. Local proof offline only. `deny.toml` is a dependency-license policy (allows Apache-2.0/MIT/ISC/BSD etc.), the project itself is Apache-2.0 only.

## ✅ Verification status

- Documentation structure follows the markdown rules in force for this project: one H1 per file, emoji on H2 headings only, `-` lists, and footnote citations to the OpenCode CLI documentation[^opencode-cli] and the Apache-2.0 license text[^apache-2].
- Every Mermaid diagram carries `accTitle` and `accDescr` and passes validation.
- Claims in these documents are limited to local-first v1 behavior. Hosted publishing, pull request automation, and direct-API requirements are described only as out of scope.
- Verdict: v1 NOT done per pack gate: live-model run, Mode A in-session, browser rerun outstanding.
- Code-level verification, executed on this branch after the refactor (not a documentation-only pass):
  - `cargo fmt --all -- --check` — pass.
  - `cargo check --workspace --all-targets --locked` — pass.
  - `cargo clippy --workspace --all-targets -- -D warnings` — pass.
  - `cargo test --workspace --locked` — 149 passed, 0 failed (final-tree rerun 2026-12-15 after sanitizer/skeleton fixes), including the dummy-project end-to-end test (`crates/openfox-cli/tests/local_e2e.rs`) driving the real binary against the fake agent, with fake-log assertions on child working directory and argv (`run --format json`, `--model` forwarding).
  - `cargo audit --no-fetch` — pass (1650 advisories loaded, 209 dependencies scanned). The online advisory fetch failed in the execution environment (connection reset); CI fetches fresh.
  - `cargo deny check bans licenses sources` — pass.
  - `cargo deny check advisories` — NOT RUN locally (online fetch failed here).
  - `gitleaks` secret scan — NO RESULT RECORDED.
  - Browser suite — not rerun in this environment.
  - Real-model Mode B run — **PASS (one recorded run), thin evidence**. Attempt 1 (2026-12-15): exit 4 unknown field files in 87s - sanitizer fix applied. Attempt 2: provider timeout 600s exit 3 (default model). Attempt 3: exit 4 missing required summary in 110s (opencode/deepseek-v4.1-flash-free). Attempt 4 (2026-12-15, post-skeleton prompt, opencode/deepseek-v4.1-flash-free): exit 4 in 88s - severity "error" outside critical|warning|info enum; severity-alias normalization + skeleton interpolation applied after; Attempt 5 (2026-12-15, interpolated skeleton + severity-alias normalization, opencode/deepseek-v4.1-flash-free): PASS exit 0 in 89s - 4 chapters, 5 findings (all planted dummy defects found), fresh .openfox/review.json, dummy tree clean. Single flash model on the dummy diff only; re-verify on other models. Pack-gate live-model item now met; Mode A in-session execution and browser rerun remain NOT met (v1 still not done).
- Council review (BMAD architect, product manager, QA, analyst) returned approve-with-fixes on all four lenses. Applied before this report: staging of previously untracked evidence files (`LICENSE`, `NOTICE`, `integrations/`, `fixtures/`), pre-generation overwrite refusal, positional/`--repo` conflict as a usage error, probe timeouts, early Pi model-required error, Mode A command workflow corrections, and the E2E argv assertions above.
- Known limitations deferred past v1 (recorded, not hidden): single-shot whole-diff generation with no chunking or resume; schema-v1 GitHub identity zero-filled for local runs; fallback-provider bound partitioning; no captured real-binary NDJSON golden fixture.

[^opencode-cli]: [OpenCode CLI documentation](https://opencode.ai/docs/cli/)
[^apache-2]: [Apache License, Version 2.0](https://www.apache.org/licenses/LICENSE-2.0)
