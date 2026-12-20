# Testing

This document lists the checks that prove OpenFox v1 behaves as specified in `docs/spec.md`. Tests are local and hermetic: they use fake executables and fixture files, never a live model account, a hosted service, or a network call. One exception is noted under browser tests, where the renderer runs in a real headless browser against a local file.

## 🧪 Unit and crate tests

```bash
cargo test --workspace
```

- `openfox-schema` tests pin the Review IR and feedback shapes, deny unknown fields, reject unknown schema versions, and accept the local identity defaults (repository owner empty, name `local`, ID `0`; pull request number `0`, URL empty).
- `openfox-diff` tests cover base and head resolution, the `-z` inventory format, patch parsing, and empty-diff handling against temporary Git repositories created inside the test.
- `openfox-core` tests pin stable ID determinism: the same input yields the same ID across runs and machines.
- `openfox-feedback` tests cover schema validation and stale rejection by generation and by head SHA.
- `openfox-render` tests cover escaping of untrusted text, refusal of credential-shaped input, and single-file output with no external references.
- `openfox-review` tests cover empty-diff short-circuit (no agent call), chapter coverage against the snapshot, and post-validation identity mismatches as schema errors.

## 🤖 Agent adapter tests

The OpenCode adapter in `openfox-agent` is tested against a fake `opencode` executable: a small script in a temporary directory that records its argv, reads stdin, and emits canned NDJSON. No test requires a real OpenCode install or a real model.

- **Argv shape.** The fake asserts the exact argv: `run`, `--format json`, and `--model <value>` only when a model was supplied. The test also asserts the prompt is absent from argv and present on stdin, and that stdin reaches EOF after the prompt.
- **Working directory.** The fake records its current directory. The test asserts it equals the resolved project directory passed to the adapter.
- **NDJSON assembly.** The fake emits several events, only some carrying `part.text`. The test asserts the adapter concatenates the `part.text` values of completed text parts in order and ignores the rest for content.
- **Exit codes.** Fake exit `1` yields a provider error and no review content. Non-JSON lines and empty text parts yield an invalid-response error.
- **Timeout.** A sleeping fake trips the adapter timeout. The test asserts the call fails with a timeout error and leaves no running child.
- **Output cap.** A fake emitting more than the cap fails as oversized. The oversized text never reaches the validator.
- **Missing binary.** A `PATH` without `opencode` yields a missing-executable error. The test asserts no fallback tool is invoked, by giving the fake `PATH` a marker script named like a plausible substitute and asserting its marker file is never created.
- **Mode A guard.** A test asserts the Mode A path constructs no child process at all: the `/openfox-partition` content path runs with process spawning disabled or absent from `PATH`, and still validates.

## ⌨️ CLI tests

CLI tests run the built `openfox` binary against temporary projects and assert stdout, stderr separation, written files, and exit codes.

- `openfox chapters --opencode ./project` and `openfox chapters --agent opencode --project ./p` both produce a plan with stable IDs covering every changed file.
- `openfox chapter --id x` generates the named chapter. An unknown ID exits non-zero and writes nothing.
- `openfox review` writes `.openfox/review.json` by default with the local identity defaults, and refuses invalid agent output with exit `4`.
- `openfox diff --project ./p --base <ref> --head <ref> --json` emits exactly one JSON object and makes no agent call, proven by running it with no agent on `PATH`.
- `openfox render --input .openfox/review.json --output .openfox/review.html` writes one HTML file containing no external references. Credential-shaped input exits `9` and writes nothing.
- `openfox feedback inspect` lists targets without modifying files. `openfox feedback validate` exits `8` on stale generation or head SHA, `4` on schema failure, and `0` on a current, well-formed file.
- `openfox doctor` exits `0` with tools present and reports missing tools as findings when they are absent. It creates and modifies no files.
- Global `--json` on every command yields exactly one JSON object on stdout, with diagnostics confined to stderr.

## 🌐 Browser tests

Renderer output is exercised in headless Chromium, Firefox, and WebKit through the Playwright suite pinned in the project tooling.

> NOT RUN as of 2026-12-15 - below describes intended assertions from the earlier hosted cycle.

- The rendered file loads from a local path with network access blocked at the browser level, and the test asserts zero outbound requests.
- Chapter navigation, finding display, and feedback export controls respond to scripted interaction.
- Feedback exported from the page validates through `openfox feedback validate` without conversion.

## 🔒 Security and hygiene checks

- `cargo audit` and `cargo deny check` bans/licenses/sources pass in CI; `deny.toml` is a dependency-license policy (allows Apache-2.0/MIT/ISC/BSD etc.), the project itself is Apache-2.0 only (see ADR-0006 in `docs/decisions.md`).
- A secret scan runs over the tree. Test fixtures use planted fake secrets only, fingerprinted as fixtures, never real credentials.
- Workflow and config audits assert that no job requires a hosting token or a GitHub API token, mirroring the out-of-scope list in `docs/spec.md` Section 3.
- Grep guards in CI fail the build if removed crate names (`fox-github`, `fox-deploy`) or hosted publish commands reappear in `crates/` or in the CLI surface.

## 🚀 Running everything

```bash
cargo build --workspace
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo audit
cargo deny check
```

Manual smoke path for a first run, using a throwaway local repository:

```bash
openfox doctor
openfox diff --project ./demo --base main --head HEAD --json
openfox chapters --agent opencode --project ./demo
openfox review --project ./demo --base main --head HEAD
openfox render --input .openfox/review.json --output .openfox/review.html
openfox feedback validate --input .openfox/feedback.json --json
```

A green run means: the diff inventory is correct, the chapter plan covers the change, the review validates with local identity defaults, the HTML renders offline, and feedback validation accepts current input and rejects stale input.
