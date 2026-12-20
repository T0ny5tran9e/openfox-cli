// allow: SIZE_OK — shared fake-executable harness for the Todo 13 contract cases
//! Todo 13 Claude Code adapter tests with fake `claude` executables
//! (temp dir + chmod, no real binary, no network).

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use openfox_agent::{
    ALLOWED_TOOLS, BoundedExecution, ClaudeCodeProvider, ProviderError, ReviewProvider,
    ReviewRequest, SecretString, TokenUsage,
};

const HELP_WITH_JSON: &str = "Usage: claude -p --output-format <format> (text, json, stream-json) --permission-mode <mode> --allowedTools <tools> --model <model>";
const HELP_WITHOUT_JSON: &str = "Usage: claude -p --permission-mode <mode>";

fn fake_lock() -> &'static std::sync::Mutex<()> {
    static LOCK: std::sync::OnceLock<std::sync::Mutex<()>> = std::sync::OnceLock::new();
    LOCK.get_or_init(|| std::sync::Mutex::new(()))
}

/// Serializes fake-executable tests: parallel script exec from temp dirs
/// intermittently fails with ETXTBSY on this filesystem, so only one
/// fake runs at a time. Held for the whole test via `FakeDir`.
struct FakeDir {
    path: PathBuf,
    _guard: std::sync::MutexGuard<'static, ()>,
}

impl FakeDir {
    fn new(tag: &str) -> Self {
        let _guard = fake_lock()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or_default();
        let dir = std::env::temp_dir().join(format!(
            "openfox-claude-{tag}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("create fake dir");
        Self { path: dir, _guard }
    }

    fn path(&self) -> &Path {
        &self.path
    }

    /// Write a fake `claude` handling --version/--help probes, recording
    /// generation argv to argv.txt, draining stdin, then running `body`.
    fn fake(&self, help: &str, body: &str) -> PathBuf {
        let exe = self.path.join("claude");
        let script = format!(
            "#!/bin/sh\n\
             if [ \"$1\" = \"--version\" ]; then echo \"2.1.22 (Claude Code)\"; exit 0; fi\n\
             if [ \"$1\" = \"--help\" ]; then echo \"{help}\"; exit 0; fi\n\
             printf '%s\\n' \"$@\" > \"{}/argv.txt\"\n\
             cat >/dev/null\n\
             {body}\n",
            self.path.display()
        );
        {
            // Stage, sync, chmod, then rename: exec must never observe a
            // partially written script (ETXTBSY on some filesystems).
            use std::io::Write as _;
            let staged = self.path.join("claude.staged");
            {
                let mut f = std::fs::File::create(&staged).expect("create staged fake");
                f.write_all(script.as_bytes()).expect("write staged fake");
                f.sync_all().expect("sync staged fake");
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o755))
                    .expect("chmod staged fake");
            }
            std::fs::rename(&staged, &exe).expect("rename fake into place");
        }
        exe
    }

    fn write_payload(&self, value: serde_json::Value) {
        std::fs::write(
            self.path.join("payload.json"),
            serde_json::to_string(&value).expect("payload serializes"),
        )
        .expect("write payload");
    }

    fn argv_lines(&self) -> Vec<String> {
        std::fs::read_to_string(self.path.join("argv.txt"))
            .expect("fake recorded argv")
            .lines()
            .map(ToOwned::to_owned)
            .collect()
    }
}

impl Drop for FakeDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

fn payload_fake(dir: &FakeDir, payload: serde_json::Value) -> PathBuf {
    dir.write_payload(payload);
    dir.fake(
        HELP_WITH_JSON,
        &format!("cat \"{}/payload.json\"; exit 0", dir.path().display()),
    )
}

fn valid_review_text() -> String {
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/reviews/valid-review.json");
    std::fs::read_to_string(fixture).expect("valid-review fixture")
}

fn happy_payload() -> serde_json::Value {
    serde_json::json!({
        "type": "result",
        "subtype": "success",
        "is_error": false,
        "result": valid_review_text(),
        "session_id": "session-sentinel-xyz",
        "total_cost_usd": 0.0123,
        "usage": {"input_tokens": 123, "output_tokens": 45},
        "modelUsage": {"claude-test-model": {"inputTokens": 123, "outputTokens": 45}}
    })
}

fn provider(exe: &Path) -> ClaudeCodeProvider {
    ClaudeCodeProvider::new(exe.to_path_buf()).with_timeout(Duration::from_secs(5))
}

fn request(model: &str) -> ReviewRequest {
    ReviewRequest {
        model_id: model.to_owned(),
        prompt: "review the diff and emit Review IR JSON".to_owned(),
    }
}

#[tokio::test]
async fn happy_payload_yields_valid_ir_and_cost_diagnostics() {
    let dir = FakeDir::new("happy");
    let exe = payload_fake(&dir, happy_payload());
    let p = provider(&exe);
    let probe = p.probe().await.expect("probe ok");
    assert!(probe.supports_output_format_json);
    assert!(probe.supports_permission_mode && probe.supports_allowed_tools);
    assert!(probe.supports_model);
    assert!(
        probe.version.contains("2.1.22"),
        "version: {}",
        probe.version
    );

    let response = p
        .generate_review(request("claude-test-model"))
        .await
        .expect("happy generation");
    assert_eq!(response.provider_id, "claude-code");
    assert_eq!(response.model_id.as_deref(), Some("claude-test-model"));
    assert_eq!(response.subprocess_exit, Some(0));
    assert_eq!(
        response.token_usage,
        Some(TokenUsage {
            prompt_tokens: 123,
            completion_tokens: 45,
            total_tokens: 168
        })
    );
    let joined = response.diagnostics.join("\n");
    assert!(joined.contains("total_cost_usd=0.012300"), "cost: {joined}");
    assert!(joined.contains("input_tokens=123"), "usage: {joined}");
    assert!(
        !joined.contains("session-sentinel-xyz"),
        "session id must not leak into diagnostics: {joined}"
    );
    openfox_schema::Review::parse(&response.text).expect("extracted text is valid Review IR");

    let argv = dir.argv_lines();
    let joined_argv = argv.join(" ");
    assert!(argv.contains(&"-p".to_owned()), "argv: {joined_argv}");
    assert!(
        joined_argv.contains("--output-format json"),
        "argv: {joined_argv}"
    );
    assert!(
        joined_argv.contains("--permission-mode dontAsk"),
        "argv: {joined_argv}"
    );
    assert!(
        argv.contains(&ALLOWED_TOOLS.to_owned()),
        "exact allowlist argv entry: {joined_argv}"
    );
    assert!(
        joined_argv.contains("--model claude-test-model"),
        "argv: {joined_argv}"
    );
    assert!(!joined_argv.contains("dangerously"), "argv: {joined_argv}");
    assert!(
        !argv
            .iter()
            .any(|a| a == "review the diff and emit Review IR JSON"),
        "prompt must travel on stdin, not argv: {joined_argv}"
    );

    // Bounded path with a planted sentinel secret: cost diagnostics pass
    // through, the sentinel never appears.
    let mut bounds = BoundedExecution::new(Duration::from_secs(5), 1_000_000);
    bounds.secrets = vec![SecretString::new("session-sentinel-xyz")];
    let bounded = p
        .generate_review_bounded(request("claude-test-model"), &bounds)
        .await
        .expect("bounded happy");
    let bounded_joined = bounded.diagnostics.join("\n");
    assert!(bounded_joined.contains("total_cost_usd=0.012300"));
    assert!(!bounded_joined.contains("session-sentinel-xyz"));
    assert!(!format!("{bounded:?}").contains("session-sentinel-xyz"));
}

#[tokio::test]
async fn text_mode_only_fake_is_invalid_response() {
    let dir = FakeDir::new("textmode");
    let exe = dir.fake(HELP_WITH_JSON, "echo 'plain text, not json'; exit 0");
    let err = provider(&exe)
        .generate_review(request("claude-test-model"))
        .await
        .expect_err("plain-text stdout must fail");
    assert!(
        matches!(err, ProviderError::InvalidResponse { .. }),
        "expected InvalidResponse, got: {err:?}"
    );
}

#[tokio::test]
async fn denied_tool_stderr_is_permission_typed_error() {
    let dir = FakeDir::new("denied-stderr");
    let exe = dir.fake(
        HELP_WITH_JSON,
        "echo 'Error: tool use denied: permission denied for Bash' >&2; exit 1",
    );
    let err = provider(&exe)
        .generate_review(request("claude-test-model"))
        .await
        .expect_err("denied tool must fail");
    assert!(
        matches!(err, ProviderError::Unavailable { ref reason } if reason.contains("permission denied")),
        "expected permission Unavailable, got: {err:?}"
    );
}

#[tokio::test]
async fn denied_tool_json_permission_denials_is_permission_typed_error() {
    let dir = FakeDir::new("denied-json");
    let exe = payload_fake(
        &dir,
        serde_json::json!({
            "type": "result", "subtype": "success", "is_error": false,
            "result": "should not be treated as text",
            "permission_denials": [{"tool_name": "Bash"}]
        }),
    );
    let err = provider(&exe)
        .generate_review(request("claude-test-model"))
        .await
        .expect_err("permission_denials payload must fail");
    assert!(
        matches!(err, ProviderError::Unavailable { ref reason } if reason.contains("permission denied")),
        "expected permission Unavailable, got: {err:?}"
    );
}

#[tokio::test]
async fn nonzero_exit_is_typed() {
    let dir = FakeDir::new("nonzero");
    let exe = dir.fake(HELP_WITH_JSON, "echo boom >&2; exit 3");
    let err = provider(&exe)
        .generate_review(request("claude-test-model"))
        .await
        .expect_err("nonzero exit must fail");
    assert!(
        matches!(err, ProviderError::NonZeroExit { status: 3 }),
        "expected NonZeroExit(3), got: {err:?}"
    );
}

#[tokio::test]
async fn empty_and_missing_result_are_empty_response() {
    for (tag, payload) in [
        (
            "empty-result",
            serde_json::json!({"subtype": "success", "is_error": false, "result": ""}),
        ),
        (
            "missing-result",
            serde_json::json!({"subtype": "success", "is_error": false}),
        ),
    ] {
        let dir = FakeDir::new(tag);
        let exe = payload_fake(&dir, payload);
        let err = provider(&exe)
            .generate_review(request("claude-test-model"))
            .await
            .expect_err("empty result must fail");
        assert!(
            matches!(err, ProviderError::EmptyResponse),
            "{tag}: expected EmptyResponse, got: {err:?}"
        );
    }
}

#[tokio::test]
async fn error_subtype_is_never_treated_as_text() {
    let dir = FakeDir::new("errsubtype");
    let exe = payload_fake(
        &dir,
        serde_json::json!({
            "subtype": "error_during_execution", "is_error": true,
            "result": null, "errors": ["boom"]
        }),
    );
    let err = provider(&exe)
        .generate_review(request("claude-test-model"))
        .await
        .expect_err("error subtype must fail");
    assert!(
        matches!(err, ProviderError::Unavailable { ref reason } if reason.contains("error_during_execution")),
        "expected subtype Unavailable, got: {err:?}"
    );
}

#[tokio::test]
async fn missing_binary_is_missing_executable() {
    let p = provider(Path::new("/nonexistent/openfox-claude-xyz/claude"));
    let probe_err = p.probe().await.expect_err("missing binary probe");
    assert!(
        matches!(probe_err, ProviderError::MissingExecutable { .. }),
        "probe: {probe_err:?}"
    );
    let err = p
        .generate_review(request("claude-test-model"))
        .await
        .expect_err("missing binary generation");
    assert!(
        matches!(err, ProviderError::MissingExecutable { .. }),
        "generate: {err:?}"
    );
}

#[tokio::test]
async fn broken_version_fake_probe_is_unavailable() {
    let dir = FakeDir::new("broken");
    let exe = dir.path().join("claude");
    std::fs::write(
        &exe,
        "#!/bin/sh\necho 'broken install: cli.js missing' >&2\nexit 1\n",
    )
    .expect("write broken fake");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    }
    let p = provider(&exe);
    let err = p
        .probe()
        .await
        .expect_err("broken --version must fail probe");
    assert!(
        matches!(err, ProviderError::Unavailable { ref reason }
            if reason.contains("claude --version failed") && reason.contains("broken install")),
        "expected Unavailable naming failure, got: {err:?}"
    );
    let gen_err = p
        .generate_review(request("claude-test-model"))
        .await
        .expect_err("generation must fail pre-spawn via probe");
    assert!(
        matches!(gen_err, ProviderError::Unavailable { .. }),
        "generate: {gen_err:?}"
    );
}

#[tokio::test]
async fn sleeping_fake_times_out_at_adapter_bound() {
    let dir = FakeDir::new("sleeping");
    let exe = dir.fake(HELP_WITH_JSON, "sleep 10; exit 0");
    let p = ClaudeCodeProvider::new(exe).with_timeout(Duration::from_millis(50));
    let err = p
        .generate_review(request("claude-test-model"))
        .await
        .expect_err("sleeping fake must time out");
    assert!(
        matches!(err, ProviderError::Timeout { timeout } if timeout == Duration::from_millis(50)),
        "expected Timeout(50ms), got: {err:?}"
    );
}

#[tokio::test]
async fn text_only_build_capability_fails_clearly() {
    let dir = FakeDir::new("nojson");
    let exe = dir.fake(HELP_WITHOUT_JSON, "echo hi; exit 0");
    let p = provider(&exe);
    let probe = p.probe().await.expect("binary runs");
    assert!(!probe.supports_output_format_json);
    let cap_err = p.capabilities().await.expect_err("no json capability");
    assert!(
        matches!(cap_err, ProviderError::Unavailable { ref reason } if reason.contains("--output-format json")),
        "capabilities: {cap_err:?}"
    );
    let err = p
        .generate_review(request("claude-test-model"))
        .await
        .expect_err("no json generation");
    assert!(
        matches!(err, ProviderError::Unavailable { ref reason } if reason.contains("--output-format json")),
        "generate: {err:?}"
    );
}

#[tokio::test]
async fn unsupported_model_flag_with_model_supplied_is_capability_error() {
    let dir = FakeDir::new("nomodel");
    let help = "Usage: claude -p --output-format <format> (text, json, stream-json) --permission-mode <mode> --allowedTools <tools>";
    dir.write_payload(happy_payload());
    let exe = dir.fake(
        help,
        &format!("cat \"{}/payload.json\"; exit 0", dir.path().display()),
    );
    let err = provider(&exe)
        .generate_review(request("claude-test-model"))
        .await
        .expect_err("unsupported --model must fail, never silently ignore");
    assert!(
        matches!(err, ProviderError::Unavailable { ref reason } if reason.contains("--model is not supported")),
        "expected model-flag Unavailable, got: {err:?}"
    );
}
