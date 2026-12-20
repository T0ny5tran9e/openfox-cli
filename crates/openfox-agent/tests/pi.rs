//! Todo 12 hermetic Pi adapter tests: fake `pi` shell scripts in temp
//! dirs (no real binary, no network). Print mode only — the probed
//! `--print` path; JSON/RPC modes are not implemented.

#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use openfox_agent::{
    BoundedExecution, PiProvider, ProviderError, ReviewProvider, ReviewRequest, SecretString,
};

// Serializes fake-script creation+spawn: in a multithreaded test
// process, a concurrent fs::write here makes another thread's spawn
// fail intermittently with ETXTBSY (os error 26). Held until drop.
static FAKE_SPAWN_LOCK: Mutex<()> = Mutex::new(());

/// Temp dir holding one fake `pi` script; removed on drop.
struct FakePi {
    dir: PathBuf,
    script: PathBuf,
    _guard: MutexGuard<'static, ()>,
}

impl FakePi {
    fn new(test: &str, body: &str) -> Self {
        let _guard = FAKE_SPAWN_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock after epoch")
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("openfox-pi-{test}-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&dir).expect("create fake-pi temp dir");
        let script = dir.join("pi-fake");
        fs::write(&script, body).expect("write fake pi script");
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755))
            .expect("chmod fake pi script");
        Self {
            dir,
            script,
            _guard,
        }
    }

    fn provider(&self, timeout: Duration) -> PiProvider {
        PiProvider::new(&self.script, timeout)
    }

    fn recorded(&self, name: &str) -> String {
        fs::read_to_string(self.dir.join(name)).expect("fake pi recorded file")
    }
}

impl Drop for FakePi {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn request(model_id: &str, prompt: &str) -> ReviewRequest {
    ReviewRequest {
        model_id: model_id.to_owned(),
        prompt: prompt.to_owned(),
    }
}

fn fixture_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/reviews/valid-review.json")
        .canonicalize()
        .expect("valid-review fixture exists")
}

#[tokio::test]
async fn happy_print_mode_prompt_on_stdin_and_review_parses() {
    let fixture = fixture_path();
    let fake = FakePi::new(
        "happy",
        &format!(
            "#!/bin/sh\nprintf '%s\\n' \"$@\" > \"$(dirname \"$0\")/args.txt\"\n\
             cat > \"$(dirname \"$0\")/stdin.txt\"\ncat '{}'\n",
            fixture.display()
        ),
    );
    let provider = fake.provider(Duration::from_secs(5));
    let prompt = "review this diff";
    let response = provider
        .generate_review(request("openai/gpt-4o-mini", prompt))
        .await
        .expect("fake pi print-mode happy path");

    let expected = fs::read_to_string(&fixture).expect("read fixture");
    assert_eq!(response.text, expected.trim_end_matches('\n'));
    openfox_schema::Review::parse(&response.text).expect("Review::parse accepts fake pi output");
    assert_eq!(response.provider_id, "pi");
    assert_eq!(response.model_id.as_deref(), Some("openai/gpt-4o-mini"));
    assert_eq!(response.subprocess_exit, Some(0));

    // Exactly one mode, model verbatim (no --provider split), prompt
    // never an argv element.
    let args_text = fake.recorded("args.txt");
    let args: Vec<&str> = args_text.lines().collect();
    assert_eq!(
        args,
        [
            "--print",
            "--no-session",
            "--no-context-files",
            "--no-extensions",
            "--no-tools",
            "--model",
            "openai/gpt-4o-mini",
        ]
    );
    assert_eq!(fake.recorded("stdin.txt"), prompt);

    let caps = provider.capabilities().await.expect("capabilities");
    assert!(!caps.structured_output, "print text is not schema-enforced");
    assert!(!caps.streaming);
}

#[tokio::test]
async fn nonzero_exit_maps_to_nonzero_exit() {
    let fake = FakePi::new("nonzero", "#!/bin/sh\necho boom >&2\nexit 7\n");
    let err = fake
        .provider(Duration::from_secs(5))
        .generate_review(request("m", "p"))
        .await
        .expect_err("exit 7 must fail");
    assert!(
        matches!(err, ProviderError::NonZeroExit { status: 7 }),
        "expected NonZeroExit(7), got: {err:?}"
    );
}

#[tokio::test]
async fn unsupported_model_marker_maps_to_unsupported_model() {
    let fake = FakePi::new(
        "model-marker",
        "#!/bin/sh\necho 'Error: model not found: foo/bar' >&2\nexit 1\n",
    );
    let err = fake
        .provider(Duration::from_secs(5))
        .generate_review(request("foo/bar", "p"))
        .await
        .expect_err("model marker must fail");
    assert!(
        matches!(err, ProviderError::UnsupportedModel { ref model } if model == "foo/bar"),
        "expected UnsupportedModel(foo/bar), got: {err:?}"
    );
}

#[tokio::test]
async fn authentication_marker_maps_to_authentication() {
    let fake = FakePi::new(
        "auth-marker",
        "#!/bin/sh\necho '401 Unauthorized: invalid api key' >&2\nexit 1\n",
    );
    let err = fake
        .provider(Duration::from_secs(5))
        .generate_review(request("m", "p"))
        .await
        .expect_err("auth marker must fail");
    assert!(
        matches!(err, ProviderError::Authentication),
        "expected Authentication, got: {err:?}"
    );
}

#[tokio::test]
async fn empty_stdout_maps_to_empty_response() {
    let fake = FakePi::new("empty", "#!/bin/sh\ncat >/dev/null\nexit 0\n");
    let err = fake
        .provider(Duration::from_secs(5))
        .generate_review(request("m", "p"))
        .await
        .expect_err("empty stdout must fail");
    assert!(
        matches!(err, ProviderError::EmptyResponse),
        "expected EmptyResponse, got: {err:?}"
    );
    assert_eq!(err.exit_code(), 3, "§14.2 provider-failure class");
}

#[tokio::test]
async fn adapter_timeout_kills_sleeping_child() {
    let fake = FakePi::new("timeout", "#!/bin/sh\nsleep 5\n");
    let provider = fake.provider(Duration::from_millis(50));
    let started = std::time::Instant::now();
    let err = provider
        .generate_review(request("m", "p"))
        .await
        .expect_err("sleeping fake must hit the 50ms adapter timeout");
    assert!(
        matches!(err, ProviderError::Timeout { timeout } if timeout == Duration::from_millis(50)),
        "expected Timeout(50ms), got: {err:?}"
    );
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "timeout must cut the run short, took {:?}",
        started.elapsed()
    );
}

#[tokio::test]
async fn missing_executable_maps_to_missing_executable() {
    let provider = PiProvider::new(
        "/nonexistent/openfox-pi-missing-xyz",
        Duration::from_secs(5),
    );
    let err = provider
        .generate_review(request("m", "p"))
        .await
        .expect_err("missing binary must fail");
    assert!(
        matches!(err, ProviderError::MissingExecutable { ref executable }
            if executable.contains("openfox-pi-missing-xyz")),
        "expected MissingExecutable, got: {err:?}"
    );
}

#[tokio::test]
async fn empty_model_rejected_before_spawn() {
    let fake = FakePi::new(
        "empty-model",
        "#!/bin/sh\ntouch \"$(dirname \"$0\")/spawned\"\necho hi\n",
    );
    let err = fake
        .provider(Duration::from_secs(5))
        .generate_review(request("  ", "p"))
        .await
        .expect_err("empty model must be rejected");
    assert!(
        matches!(err, ProviderError::UnsupportedModel { .. }),
        "expected UnsupportedModel, got: {err:?}"
    );
    assert!(
        !fake.dir.join("spawned").exists(),
        "empty model must never spawn the executable"
    );
}

#[tokio::test]
async fn stderr_secret_sanitized_by_bounded_wrapper() {
    const SENTINEL: &str = "sk-pi-fake-secret-999";
    let fake = FakePi::new(
        "secret",
        &format!(
            "#!/bin/sh\ncat >/dev/null\necho 'upstream echoed {SENTINEL}' >&2\nprintf 'review text\\n'\n"
        ),
    );
    let provider = fake.provider(Duration::from_secs(5));
    let mut bounds = BoundedExecution::new(Duration::from_secs(5), 1_000);
    bounds.secrets = vec![SecretString::new(SENTINEL)];
    let response = provider
        .generate_review_bounded(request("m", "p"), &bounds)
        .await
        .expect("bounded happy path");
    let joined = response.diagnostics.join("\n");
    assert!(!joined.contains(SENTINEL), "secret stripped: {joined}");
    assert!(joined.contains("[REDACTED]"), "redaction marked: {joined}");
    assert_eq!(response.text, "review text");
}
