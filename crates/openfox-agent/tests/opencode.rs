//! Todo 11 OpenCode adapter tests: hermetic fake `opencode` shell
//! scripts in temp dirs (chmod +x), no real binary, network, or
//! credentials. Scripts drain stdin like the real CLI (probed: prompt
//! arrives on stdin with no positional message).

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use openfox_agent::{
    BoundedExecution, MAX_DIAGNOSTIC_LINES, MAX_STDOUT_BYTES, OpenCodeProvider, ProviderError,
    ReviewProvider, ReviewRequest, SecretString, TokenUsage,
};

const VALID_IR: &str = include_str!("../../../fixtures/reviews/valid-review.json");
const SENTINEL: &str = "SECRET_SENTINEL-xyz-123";

static COUNTER: AtomicUsize = AtomicUsize::new(0);
// Serializes fake-script creation+spawn: in a multithreaded test
// process, a concurrent fs::write here makes another thread's spawn
// fail intermittently with ETXTBSY (os error 26). Held until drop.
static FAKE_SPAWN_LOCK: Mutex<()> = Mutex::new(());

struct FakeExe {
    dir: PathBuf,
    _guard: MutexGuard<'static, ()>,
}

impl FakeExe {
    fn new(test: &str, body: &str) -> Self {
        let _guard = FAKE_SPAWN_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("oc-{test}-{}-{n}", std::process::id()));
        fs::create_dir_all(&dir).expect("create fake exe dir");
        let script = format!("#!/bin/sh\n{body}\n");
        let path = dir.join("opencode");
        fs::write(&path, script).expect("write fake exe");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod +x");
        Self { dir, _guard }
    }

    fn path(&self) -> PathBuf {
        self.dir.join("opencode")
    }
}

impl Drop for FakeExe {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn text_event(text: &str) -> String {
    serde_json::json!({"type": "text", "part": {"type": "text", "text": text}}).to_string()
}

fn step_finish_event() -> String {
    serde_json::json!({"type": "step_finish", "part": {"type": "step-finish", "tokens": {"input": 11, "output": 7, "total": 18}}}).to_string()
}

fn request(model: &str) -> ReviewRequest {
    ReviewRequest {
        model_id: model.to_owned(),
        prompt: "produce the review".to_owned(),
    }
}

fn provider(fake: &FakeExe) -> OpenCodeProvider {
    OpenCodeProvider::new(fake.path(), Duration::from_secs(5))
}

fn missing_provider() -> OpenCodeProvider {
    let path = std::env::temp_dir().join("openfox-no-such-opencode-xyz");
    OpenCodeProvider::new(path, Duration::from_secs(5))
}

#[tokio::test]
async fn valid_final_text_yields_valid_ir() {
    let body = format!(
        "input=$(cat)\n\
         case \"$input\" in *\"produce the review\"*) ;; *) echo \"prompt not on stdin\" >&2; exit 9;; esac\n\
         case \"$*\" in *\"--model provider/model\"*) ;; *) echo \"model argv missing\" >&2; exit 9;; esac\n\
         case \"$*\" in *\"--format\"*\"json\"*) ;; *) echo \"format argv missing\" >&2; exit 9;; esac\n\
         cat <<'OPENFOX_EOF'\n\
         unlimited-shield loaded hooks=\n\
         {}\n\
         {}\n\
         {}\n\
         OPENFOX_EOF\n",
        serde_json::json!({"type": "step_start", "part": {"type": "step-start"}}),
        text_event(VALID_IR),
        step_finish_event(),
    );
    let fake = FakeExe::new("valid", &body);
    let response = provider(&fake)
        .generate_review(request("provider/model"))
        .await
        .expect("valid fake output");
    assert_eq!(response.text, VALID_IR, "final text event verbatim");
    openfox_schema::Review::parse(&response.text).expect("adapter text parses as valid Review IR");
    assert_eq!(response.model_id.as_deref(), Some("provider/model"));
    assert_eq!(
        response.token_usage,
        Some(TokenUsage {
            prompt_tokens: 11,
            completion_tokens: 7,
            total_tokens: 18
        })
    );
}

#[tokio::test]
async fn probe_detects_version_and_json_support() {
    let fake = FakeExe::new(
        "probe",
        "if [ \"$1\" = \"--version\" ]; then echo \"1.99.0-fake\"; exit 0; fi\n\
         if [ \"$2\" = \"--help\" ]; then echo \"--format format: default (formatted) or json (raw JSON events)\"; exit 0; fi\n\
         echo \"unexpected args: $*\" >&2; exit 9\n",
    );
    let probe = provider(&fake).probe().await.expect("probe succeeds");
    assert_eq!(probe.version, "1.99.0-fake");
    assert!(probe.supports_json_format);
    assert_eq!(probe.major_version, Some(1));
    assert!(!probe.supports_standalone, "v1 help has no --standalone");

    let err = missing_provider()
        .probe()
        .await
        .expect_err("no binary, no probe");
    assert!(
        matches!(err, ProviderError::MissingExecutable { .. }),
        "{err:?}"
    );
}

#[tokio::test]
async fn garbage_nonzero_is_typed_and_bounded() {
    let fake = FakeExe::new(
        "garbage",
        "cat >/dev/null\n\
         i=0; while [ $i -lt 100 ]; do echo \"garbage-line-$i-xxxxxxxxxxxxxxxxxxxx\" >&2; i=$((i+1)); done\n\
         exit 3\n",
    );
    let bounds = BoundedExecution::new(Duration::from_secs(5), 1_000_000);
    let err = provider(&fake)
        .generate_review_bounded(request("provider/model"), &bounds)
        .await
        .expect_err("exit 3 must fail");
    assert!(
        matches!(err, ProviderError::NonZeroExit { status: 3 }),
        "expected NonZeroExit(3), got: {err:?}"
    );
    assert_eq!(err.exit_code(), 3);
    let shown = err.to_string();
    assert!(
        shown.len() < 200 && !shown.contains("garbage-line"),
        "leaked: {shown}"
    );
}

#[tokio::test]
async fn model_unavailable_maps_to_unsupported_model() {
    let fake = FakeExe::new(
        "model-unavailable",
        "cat >/dev/null\necho \"Model unavailable\" >&2\nexit 1\n",
    );
    let err = provider(&fake)
        .generate_review(request("provider/nope"))
        .await
        .expect_err("bad model must fail");
    let code = err.exit_code();
    let ProviderError::UnsupportedModel { model } = err else {
        panic!("not UnsupportedModel")
    };
    assert_eq!(model, "provider/nope");
    assert_eq!(code, 3);
}

#[tokio::test]
async fn sleeping_past_timeout_returns_fast() {
    let fake = FakeExe::new("sleeping", "cat >/dev/null\nsleep 5\n");
    let fast = OpenCodeProvider::new(fake.path(), Duration::from_millis(50));
    let started = Instant::now();
    let err = fast
        .generate_review(request("provider/model"))
        .await
        .expect_err("50ms adapter timeout must cut off sleep 5");
    assert!(matches!(err, ProviderError::Timeout { .. }), "got: {err:?}");
    let elapsed = started.elapsed();
    assert!(
        elapsed < Duration::from_secs(2),
        "child must be killed: {elapsed:?}"
    );
}

#[tokio::test]
async fn missing_executable_is_typed_error() {
    let err = missing_provider()
        .generate_review(request("provider/model"))
        .await
        .expect_err("no binary, no review");
    assert!(
        matches!(err, ProviderError::MissingExecutable { .. }),
        "{err:?}"
    );
    assert_eq!(err.exit_code(), 3);
}

#[tokio::test]
async fn empty_model_uses_agent_default_without_model_flag() {
    let fake = FakeExe::new("empty-model", "true\n");
    let marker = fake.dir.join("argv");
    let body = format!(
        "#!/bin/sh\ncat >/dev/null\nprintf '%s\\n' \"$@\" > {}\necho '{{\"type\":\"text\",\"part\":{{\"type\":\"text\",\"text\":\"x\"}}}}'\n",
        marker.display()
    );
    fs::write(fake.path(), body).expect("rewrite fake with marker path");
    let resp = provider(&fake)
        .generate_review(request(""))
        .await
        .expect("empty model must spawn with agent default");
    assert_eq!(resp.text, "x");
    assert_eq!(
        resp.model_id, None,
        "empty model reports unknown, not Some(\"\")"
    );
    let argv = fs::read_to_string(&marker).expect("fake must have run");
    assert!(!argv.contains("--model"), "argv must omit --model: {argv}");
}

#[tokio::test]
async fn empty_output_is_typed_error() {
    let fake = FakeExe::new("empty", "cat >/dev/null\nexit 0\n");
    let err = provider(&fake)
        .generate_review(request("provider/model"))
        .await
        .expect_err("exit 0 with no stdout must fail");
    assert!(matches!(err, ProviderError::EmptyResponse), "{err:?}");
}

#[tokio::test]
async fn stderr_diagnostics_bounded_on_success() {
    let body = format!(
        "cat >/dev/null\n\
         i=0; while [ $i -lt 100 ]; do echo \"noise-line-$i\" >&2; i=$((i+1)); done\n\
         echo '{}'\n",
        text_event("review text")
    );
    let fake = FakeExe::new("diag", &body);
    let response = provider(&fake)
        .generate_review(request("provider/model"))
        .await
        .expect("valid output despite stderr noise");
    assert_eq!(response.diagnostics.len(), MAX_DIAGNOSTIC_LINES);
    assert_eq!(response.diagnostics[0], "noise-line-0");
}

#[tokio::test]
async fn secret_sanitized_through_bounded_path() {
    // Success path: sentinel on stderr lands in diagnostics raw, then
    // the bounded wrapper (production contract) must strip it.
    let body = format!(
        "cat >/dev/null\necho \"upstream echoed {SENTINEL}\" >&2\necho '{}'\n",
        text_event("review text")
    );
    let fake = FakeExe::new("secret-ok", &body);
    let mut bounds = BoundedExecution::new(Duration::from_secs(5), 1_000_000);
    bounds.secrets = vec![SecretString::new(SENTINEL)];
    let response = provider(&fake)
        .generate_review_bounded(request("provider/model"), &bounds)
        .await
        .expect("sanitized success");
    let joined = response.diagnostics.join("\n");
    assert!(!joined.contains(SENTINEL), "sentinel leaked: {joined}");
    assert!(joined.contains("[REDACTED]"), "redaction marked: {joined}");
    drop(fake); // release FAKE_SPAWN_LOCK before creating the next fake

    // Garbage-stdout path: sentinel in raw stdout must not reach the error.
    let fake2 = FakeExe::new(
        "secret-garbage",
        &format!("cat >/dev/null\necho \"garbage {SENTINEL} not json\"\nexit 0\n"),
    );
    let err = provider(&fake2)
        .generate_review_bounded(request("provider/model"), &bounds)
        .await
        .expect_err("garbage stdout must fail");
    assert!(
        matches!(err, ProviderError::InvalidResponse { .. }),
        "expected InvalidResponse, got: {err:?}"
    );
    let rendered = format!("{err} {err:?}");
    assert!(!rendered.contains(SENTINEL), "sentinel leaked: {rendered}");
}

#[tokio::test]
async fn huge_stdout_fails_output_too_large() {
    let fake = FakeExe::new("huge-stdout", "cat >/dev/null\nyes x | head -c 17000000\n");
    let err = provider(&fake)
        .generate_review(request("provider/model"))
        .await
        .expect_err("stdout beyond the hard cap must fail");
    assert!(
        matches!(err, ProviderError::OutputTooLarge { limit_bytes, .. } if limit_bytes == MAX_STDOUT_BYTES),
        "expected OutputTooLarge at cap, got: {err:?}"
    );
}

#[tokio::test]
async fn huge_stderr_succeeds_with_bounded_diagnostics() {
    let body = format!(
        "cat >/dev/null\n\
         yes noise | head -n 300000 >&2\n\
         echo '{}'\n",
        text_event("review text")
    );
    let fake = FakeExe::new("huge-stderr", &body);
    let response = provider(&fake)
        .generate_review(request("provider/model"))
        .await
        .expect("oversized stderr is drained/discarded, not fatal");
    assert_eq!(response.text, "review text");
    assert_eq!(response.diagnostics.len(), MAX_DIAGNOSTIC_LINES);
}

#[tokio::test]
async fn stdin_blocker_times_out() {
    // Child never reads stdin and outlives the timeout; a prompt larger
    // than the pipe buffer makes the write itself block, so this only
    // returns promptly if the timeout covers the stdin write.
    let fake = FakeExe::new("stdin-blocker", "sleep 5\n");
    let fast = OpenCodeProvider::new(fake.path(), Duration::from_millis(100));
    let started = Instant::now();
    let err = fast
        .generate_review(ReviewRequest {
            model_id: "provider/model".to_owned(),
            prompt: "x".repeat(1_000_000),
        })
        .await
        .expect_err("stdin-blocked child must time out");
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "timeout must cover the stdin write, took {:?}",
        started.elapsed()
    );
    assert!(
        matches!(err, ProviderError::Timeout { .. }),
        "expected Timeout, got: {err:?}"
    );
}

#[tokio::test]
async fn v2_shape_without_total_yields_text_and_no_usage() {
    // Captured from real OpenCode v2.4.4 (openfox-opencode-v2-spike):
    // step_finish tokens carry input/output/reasoning/cache but no
    // `total`, so the adapter extracts text and reports usage None.
    let step_start =
        serde_json::json!({"type": "step_start", "part": {"type": "step-start"}}).to_string();
    let step_finish = serde_json::json!({
        "type": "step_finish",
        "part": {"type": "step-finish", "tokens": {"input": 7071, "output": 11, "reasoning": 78, "cache": {"read": 0, "write": 0}}}
    })
    .to_string();
    let body = format!(
        "cat >/dev/null\necho '{step_start}'\necho '{}'\necho '{step_finish}'\n",
        text_event("OPENFOX_V2_TEXT_EVENT_OK")
    );
    let fake = FakeExe::new("v2-shape", &body);
    let response = provider(&fake)
        .generate_review(request("provider/model"))
        .await
        .expect("v2-shaped stream must extract text");
    assert_eq!(response.text, "OPENFOX_V2_TEXT_EVENT_OK");
    assert_eq!(response.token_usage, None, "no total field -> no usage");
}

/// Opt-in live smoke test against a real OpenCode binary. Skipped
/// (passes trivially) unless both env vars are set, keeping the
/// default suite hermetic:
///   OPENFOX_TEST_OPENCODE_BIN=/path/to/opencode (e.g. extracted v2.4.4 from openfox-opencode-v2-spike)
///   OPENFOX_TEST_OPENCODE_MODEL=provider/model
#[tokio::test]
async fn live_opencode_binary_smoke() {
    let (Ok(bin), Ok(model)) = (
        std::env::var("OPENFOX_TEST_OPENCODE_BIN"),
        std::env::var("OPENFOX_TEST_OPENCODE_MODEL"),
    ) else {
        return;
    };
    let mut live = OpenCodeProvider::new(bin, Duration::from_secs(120));
    if std::env::var("OPENFOX_TEST_OPENCODE_STANDALONE").as_deref() == Ok("true") {
        live = live.with_standalone(true);
    }
    let response = live
        .generate_review(ReviewRequest {
            model_id: model,
            prompt: "Do not use tools. Return exactly:\n\nOPENFOX_LIVE_SMOKE_OK\n".to_owned(),
        })
        .await
        .expect("live binary must complete unattended within timeout");
    assert!(
        response.text.contains("OPENFOX_LIVE_SMOKE_OK"),
        "live response must contain marker, got: {}",
        response.text
    );
}

#[tokio::test]
async fn probe_rejects_split_format_and_json_lines() {
    let fake = FakeExe::new(
        "probe-split",
        "if [ \"$1\" = \"--version\" ]; then echo \"1.99.0-fake\"; exit 0; fi\n\
         if [ \"$2\" = \"--help\" ]; then echo \"--format something\"; echo \"json is a word elsewhere\"; exit 0; fi\n\
         echo \"unexpected args: $*\" >&2; exit 9\n",
    );
    let probe = provider(&fake).probe().await.expect("probe succeeds");
    assert!(
        !probe.supports_json_format,
        "--format and json on different lines must not count as support"
    );
}

#[tokio::test]
async fn standalone_opt_in_puts_flag_immediately_after_run() {
    let fake = FakeExe::new("standalone-on", "true\n");
    let marker = fake.dir.join("argv");
    let body = format!(
        "#!/bin/sh\ncat >/dev/null\nprintf '%s\\n' \"$@\" > {}\necho '{}'\n",
        marker.display(),
        text_event("review text")
    );
    fs::write(fake.path(), body).expect("rewrite fake with marker path");
    let response = OpenCodeProvider::new(fake.path(), Duration::from_secs(5))
        .with_standalone(true)
        .generate_review(request("provider/model"))
        .await
        .expect("standalone fake output");
    assert_eq!(response.text, "review text");
    let recorded = fs::read_to_string(&marker).expect("fake must have run");
    let argv: Vec<&str> = recorded.lines().collect();
    assert_eq!(
        argv,
        vec![
            "run",
            "--standalone",
            "--format",
            "json",
            "--model",
            "provider/model"
        ],
        "pinned spike/CI argv order"
    );
}

#[tokio::test]
async fn standalone_rejected_by_v1_style_fake_is_nonzero_exit() {
    let body = format!(
        "cat >/dev/null\n\
         case \"$*\" in *--standalone*) echo \"unknown flag\" >&2; exit 1;; esac\n\
         echo '{}'\n",
        text_event("review text")
    );
    let fake = FakeExe::new("standalone-rejected", &body);
    let err = OpenCodeProvider::new(fake.path(), Duration::from_secs(5))
        .with_standalone(true)
        .generate_review(request("provider/model"))
        .await
        .expect_err("v1-style binary must reject --standalone visibly");
    assert!(
        matches!(err, ProviderError::NonZeroExit { status: 1 }),
        "expected NonZeroExit, got: {err:?}"
    );
}

#[tokio::test]
async fn probe_reports_v2_major_and_standalone_support() {
    let fake = FakeExe::new(
        "probe-v2",
        "if [ \"$1\" = \"--version\" ]; then echo \"opencode v2.4.4\"; exit 0; fi\n\
         if [ \"$2\" = \"--help\" ]; then echo \"--format format: default (formatted) or json (raw JSON events)\"; echo \"--standalone Run with a private server instead of the background service\"; exit 0; fi\n\
         echo \"unexpected args: $*\" >&2; exit 9\n",
    );
    let probe = provider(&fake).probe().await.expect("probe succeeds");
    assert_eq!(probe.major_version, Some(2));
    assert!(probe.supports_json_format);
    assert!(probe.supports_standalone);
}
