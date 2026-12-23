# OpenCode v2 compatibility spike

Isolated experiment: does the exact OpenFox Mode B invocation work against a **real, pinned OpenCode v2.4.4** binary, unattended, in a clean container? A `--help` probe is not a pass. OpenFox production code is unchanged by this spike; v2 remains unsupported until every criterion below passes reliably.

## 🔨 Build

```bash
# v2 under test (default) and v1 baseline use the same Dockerfile.
docker build -t openfox-opencode-v2:2.4.4 .
docker build --build-arg OPENCODE_VERSION=1.19.6 -t openfox-opencode-v1:1.19.6 .
```

The build fails unless `opencode --version` prints the pinned version (v2 prints it `v`-prefixed; both are normalized). The same installer serves v1 packages.

## ▶️ Run

Pass credentials by mounting a disposable copy of the host auth file — never bake keys into the image, and delete the copy after:

```bash
cp ~/.local/share/opencode/auth.json .run-auth.json
docker run --rm --memory=2g --cpus=2 \
  -e OPENFOX_MODEL="provider/model" \
  -v "$PWD/.run-auth.json:/root/.local/share/opencode/auth.json" \
  openfox-opencode-v2:2.4.4
rm .run-auth.json
```

`smoke.sh` env knobs: `EXTRA_ARGS` (extra `run` flags for variants B/C/D: `--standalone`, `--standalone --archived`, `--standalone --auto --archived`), `PROMPT_MODE=tools` (permission test: harmless `ls` via shell tool), `RESULTS_DIR` (copy raw JSONL/stderr/prompt out), `PERMISSIONS=readonly` (installs `readonly-permissions.json` as user config; round-2 runs used it — the `auth list` pre-run then migrates credentials), `TIMEOUT_SECS` (outer run timeout, default 180). Round-2 form: `-e EXTRA_ARGS="--standalone" -e PERMISSIONS=readonly -e OPENFOX_MODEL="kilo/openrouter/free"`. The example above is the historical round-1 invocation.

## 📊 Results (2026-12-22, `kilo/openrouter/free`, fresh `--rm` containers)

Provider choice mattered first: Google endpoints were unreachable from the container and the OpenRouter key was daily-limit exhausted; Kilo's free route worked on the host and in-container. Harness errors (provider egress/auth) must not be misread as v2 incompatibility — the v1 baseline with identical setup passes in 7s.

| Criterion | Result |
| --- | --- |
| Version exactly 2.4.4 | Pass (`v2.4.4` printed; normalized) |
| Exact command completes (`run --format json --model X`, stdin prompt) | **Fail — unreliable:** 2 full successes (10s, 13s) vs repeated zero-event hangs killed at the 180s timeout, including a non-standalone rerun (A2) |
| Prompt delivered over stdin | Pass when the run starts |
| `text` event with `part.text` string | Pass when the run starts — exact v1 shape (`fixtures/v2-2.4.4-exact.jsonl`) |
| `step_finish` token usage | Documented unavailable: v2 tokens carry `input`/`output`/`reasoning`/`cache` but **no `total`** (v1 has `total`), so the current parser reports usage `None` |
| Rust adapter extracts response | Shape locked by hermetic test `v2_shape_without_total_yields_text_and_no_usage`; live opt-in smoke passed against installed host OpenCode v2.6.7 at the polar target with `opencode/muse-ember-1.1-free` (exact invocation + Rust parser, 4.63s; fixture `fixtures/v2-2.6.7-host-exact.jsonl`). Earlier extracted-v2.4.4 live attempts failed on startup/auth conditions documented below, so reliability — not event shape — is the remaining gap |
| No interactive permission stall | **Fail:** tools prompt without `--auto` hangs indefinitely (never exits); `--standalone` variants mostly hang pre-session (1 success in 5 attempts) |
| Timeout terminates stalled run | Pass (smoke 180s `timeout`; OpenFox adapter timeout bounds production calls the same way) |

## 🐻‍❄️ Polar end-to-end play (2026-12-22)

Same fixture, same model (`kilo/openrouter/free`, credentials from the host opencode config), full pipeline: `openfox review --project <polar> --base main --head HEAD`, then `openfox render`. Binary selected by PATH (`opencode` shim dir first for v2). Polar artifacts land in its gitignored `.openfox/` (`review-v1.json` + `review-v1.html`); they are test-area output, not committed here.

| Run | Outcome |
| --- | --- |
| v1.19.6 review | Pass, exit 0 in ~213s at the default 600s provider timeout (a 240s cap timed out first — free-tier generation latency, not a stall; polar smoke replies in seconds) |
| v1.19.6 render | Pass, exit 0; HTML written (4.1 MB) |
| v2.4.4 review | Fail, exit 3 `provider exited with status 1` in ~7s, twice. Direct v2 smoke shows the cause: `provider.auth` 401 `INVALID_TOKEN` for the Kilo credential that v1 accepts from the same host config |
| v2.4.4 render | Not reached — no IR is written on provider failure, and none was fabricated |

## 🔄 Round 2 — documented CI invocation (2026-12-23)

Following the official v2 docs (CI example, permissions, credential migration), the test invocation changed before any production code: `opencode run --standalone --format json --model kilo/openrouter/free` (no `--archived`, no `--auto`), a restrictive read-only permission policy (`readonly-permissions.json`: deny `*`, allow `read`/`glob`/`grep` — no `ask` rules to stall on), and credentials from a fresh legacy `auth.json` import in an isolated container (`opencode auth list` triggers migration; Kilo appears as API key stored). Key auth finding: the host v2 SQLite DB lists Kilo as a `default` account that the provider rejects (401), while the legacy `auth.json` API-key entry migrates cleanly and works — v1 has no `auth export`, v2 does (`auth export`/`import` exist there).

| Round-2 run | Outcome |
| --- | --- |
| Standalone + readonly smoke ×3 (fresh `--rm` containers) | Pass 3/3, exit 0 in 5–6s, marker + exact event shapes, no 401 |
| Tools prompt under readonly policy (shell denied) | Pass, exit 0 in 7s, marker present — completes unattended, no permission stall |
| Polar review + render in Docker (Ubuntu 24.04 container, v2 binary + test-only `--standalone` PATH shim, readonly policy, fresh auth import; adapter itself unmodified) | Run 1: review + HTML written, exit 6 degraded-quality (one substantive segment without linked findings), HTML 4.13 MB. Run 2: **fail**, provider timed out after 600s (exit 3), no IR written. Diagnostic run 3 (server log captured): smoke pass 5s, generation completed in 199s, **fail** hunk-coverage validation (exit 4). Run 4: **fail**, malformed model JSON — unknown variant `additions`, expected `LEFT`/`RIGHT` (exit 4). Run 5: **pass clean**, exit 0 review + render, HTML 4.14 MB. Sample: 2/5 produced HTML, 1/5 clean — failures are model-output quality and provider latency, not startup/auth/permissions |

The polar pipeline used a PATH shim (`opencode-standalone-shim.sh`, baked at `/opt/shim/opencode` in the spike image) purely to inject `--standalone` for the unmodified adapter; it is test harness, not a production invocation profile. Note the polar runs executed in a separate `ubuntu:24.04` container (the spike image is bookworm/glibc 2.36 and cannot run the host-built `openfox` binary, which needs GLIBC 2.38+), with the v2 binary, shim, `readonly-permissions.json`, a disposable `auth.json` copy, the polar checkout, and the host `openfox` binary all bind-mounted in; the exact `docker run` commands are the historical record in the session log, not reproducible from the spike image alone. A later diagnostic run (same setup, server log copied out) completed generation in 199s and failed hunk-coverage validation (exit 4) — classifying the remaining full-review failures as model-output/provider-latency, not startup, auth, or permissions.

Subq-savant play (2026-12-23, model `opencode/subq-savant-1.4-free`): v1 on the host passed clean (exit 0 review + render, HTML 4.13 MB). V2 in Docker first needed the host v2 account/DB mounts (`unsupported model` with auth.json alone — the `opencode` provider connection lives in the v2 account store, not legacy `auth.json`); with those mounted, smoke passed, but the polar review hit the account free-tier limit (`provider.free-limit` 429, retry-after ~67 min) mid-generation and exited 3 with no IR. Quota, not protocol.

Qwen play (2026-12-23, model `nvidia/qwen/qwen4-35b-a3b`): the model is absent from v2's NVIDIA catalog (present in v1's), so v2 fails it in ~1s with `provider.no-route`. Configuring it as a custom provider fixes that: `nvidia-qwen-provider.json` in this directory defines `nvidia` via `@ai-sdk/openai-compatible` against `https://integrate.api.nvidia.com/v1` with the key taken from `{env:NVIDIA_API_KEY}` (merged with the readonly policy; no secret in the template). With that config v2 lists `nvidia/qwen/qwen4-35b-a3b`, smoke passes (206s — endpoint queue latency), and the polar review+render pass clean (exit 0, HTML 4.13 MB) at a 1200s provider timeout. V1 with the same model never produced output: smoke ~85s, polar timed out at 600s, and two 1200s retries ran 14–17 min before failing with no text event — the v1 native NVIDIA path, not the model, is the broken side here.

Muse play (2026-12-23, model `opencode/muse-ember-1.1-free`): polar review+render in Docker passed clean on the first attempt (exit 0/0, HTML 816 KB, single agent call) with the host v2 account/DB mounts — the earlier free-tier limit window had reset, so no IP rotation was needed. For future rotations, a WireGuard-in-container setup was verified for isolation (throwaway `--cap-add NET_ADMIN --device /dev/net/tun` container, `wg-quick` from the supplied profile with its `DNS=` line stripped for the container, host IP/route unchanged before and after), but the tunnel never completed its handshake from this datacenter egress (endpoint resolves and pings at ~354 ms; handshake stayed 0, no egress through `wg0`) — so IP rotation via that endpoint is not currently usable from here.

Post-spike production change (2026-12-23): OpenFox shipped the narrowed doctor-reporting + opt-in design (ADR-0030) — `doctor` reports major/`--standalone`/`unclaimed-v2`, and operators can opt into `--standalone` via `OPENFOX_LLM_OPENCODE_STANDALONE=true` or `opencode_standalone` (default off, legacy argv unchanged). Auto-detection is deliberately deferred behind the isolation gate below; the PATH shim is no longer needed for opt-in runs.

Segmented generation live result (2026-12-23, host v2.6.7, polar fixture reset to `8607b06`): single-shot headless with `opencode/big-pickle` was refused in 12s (`Free usage limit reached`, server log), while the new segmented path (deterministic ≤24 KiB chunks + consolidation + ≤2 repairs, ADR-0031) passed clean — exit 0 in 118s, 3 segments, 2 findings, quality full, render ok (807 KB). `opencode/muse-ember-1.1-free` segmented also passed clean (43s, quality full, render 4.1 MB). Small chunked requests avoid the per-request free-refusal that hits the single giant prompt, matching the headed Mode A behavior without tool-loop risks.

## 🔒 Verdict

**Do not claim OpenCode v2 support yet.** The event protocol shape is compatible across captured v2.4.4 fixtures, the round-2 setup, and the installed host v2.6.7 exact-invocation + Rust parser smoke. The documented round-2 setup fixed authentication (fresh API-key import) and permission stalls (readonly policy) in smoke tests, and the Muse play adds one clean polar review+render. But repeated end-to-end success across models/profiles and reliable clean-container unattended startup are still not established: round-1 attempts mostly hung pre-session, and round-2 polar attempts were mixed (model-output validation, latency, and one 600s timeout among successes). Next steps: factorial isolation (standalone × readonly policy × auth import) to identify what actually fixes clean-container startup, then repeated polar-class end-to-end runs across ≥2 models with no pre-session hang (generation timeouts/validation failures classified separately); only then consider auto-detecting a v2 profile. Never unconditional `--auto`.
