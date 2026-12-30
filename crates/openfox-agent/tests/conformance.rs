// allow: SIZE_OK — shared fake-executable/loopback harness + the 12x4 matrix + fallback cases
//! Todo 14 provider conformance suite (spec §9.5, §18.3): every
//! adapter (direct HTTP, opencode, pi, claude) driven through the
//! bounded path (`generate_review_bounded`) against fake executables
//! or a loopback stub — no real credentials, no network. Inapplicable
//! cells (direct: no binary to miss, HTTP statuses instead of exit
//! codes) are recorded N/A with the reason, never counted as pass.
//! Layering: adapters are text transports; where an adapter returns
//! provider text unparsed (pi invalid-JSON, everyone unknown-schema),
//! the case asserts the Todo 8 gate (`openfox_schema::Review::parse`)
//! rejects it.

#![cfg(unix)]

use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::Duration;

use openfox_agent::{
    BoundedExecution, ClaudeCodeProvider, OpenAiCompatibleConfig, OpenAiCompatibleProvider,
    PiProvider, ProviderCandidate, ProviderError, ProviderResponse, ReviewProvider, ReviewRequest,
    SecretString, generate_with_fallback,
};

const VALID_IR: &str = include_str!("../../../fixtures/reviews/valid-review.json");
const SENTINEL: &str = "SECRET_SENTINEL-xyz-123";
const ENV_SENTINEL: &str = "env-sentinel-value-456";
const FAKE_KEY: &str = "sk-FAKESECRET-do-not-use-1234567890";
const MODEL: &str = "fake-model";
const BIG: usize = 512;

fn ir_unknown_schema() -> String {
    // Anchor on the live SCHEMA_VERSION so a schema bump (v3 -> v4)
    // cannot silently turn this case into a no-op replacement.
    VALID_IR.replace(
        &format!("\"schema_version\": \"{}\"", openfox_schema::SCHEMA_VERSION),
        "\"schema_version\": \"99\"",
    )
}

// ---------------------------------------------------------------------
// Fake executable harness (Todo 11/13 pattern: spawn mutex held for
// the fake's lifetime — parallel script creation causes ETXTBSY).
// ---------------------------------------------------------------------

static SPAWN_LOCK: Mutex<()> = Mutex::new(());
static COUNTER: AtomicUsize = AtomicUsize::new(0);

struct FakeExe {
    dir: PathBuf,
    _guard: MutexGuard<'static, ()>,
}

impl FakeExe {
    fn new(tag: &str, exe_name: &str, script: &str) -> Self {
        let _guard = SPAWN_LOCK.lock().unwrap_or_else(|error| error.into_inner());
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("openfox-conf-{tag}-{}-{n}", std::process::id()));
        fs::create_dir_all(&dir).expect("create fake dir");
        let staged = dir.join("staged");
        fs::write(&staged, script).expect("write staged fake");
        fs::set_permissions(&staged, fs::Permissions::from_mode(0o755)).expect("chmod fake");
        fs::rename(&staged, dir.join(exe_name)).expect("rename fake into place");
        Self { dir, _guard }
    }

    fn exe(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }

    fn write(&self, name: &str, content: &str) {
        fs::write(self.dir.join(name), content).expect("write payload");
    }

    fn marker(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }
}

impl Drop for FakeExe {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

// ---------------------------------------------------------------------
// Loopback stub for the direct provider (compact Todo 10 pattern).
// ---------------------------------------------------------------------

struct StubResponse {
    status: u16,
    body: String,
    delay_ms: u64,
}

type Handler = Arc<dyn Fn() -> StubResponse + Send + Sync>;

struct Stub {
    base_url: String,
    shutdown: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl Stub {
    fn start(handler: Handler) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback stub");
        listener.set_nonblocking(true).expect("nonblocking");
        let port = listener.local_addr().expect("stub addr").port();
        let shutdown = Arc::new(AtomicBool::new(false));
        let thread_shutdown = Arc::clone(&shutdown);
        let handle = std::thread::spawn(move || {
            while !thread_shutdown.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        if read_request(&mut stream) {
                            let response = handler();
                            if response.delay_ms > 0 {
                                std::thread::sleep(Duration::from_millis(response.delay_ms));
                            }
                            let _ = write_response(&mut stream, &response);
                        }
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(2));
                    }
                    Err(_) => std::thread::sleep(Duration::from_millis(2)),
                }
            }
        });
        Self {
            base_url: format!("http://127.0.0.1:{port}"),
            shutdown,
            handle: Some(handle),
        }
    }
}

impl Drop for Stub {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn read_request(stream: &mut TcpStream) -> bool {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let mut buf: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 4096];
    let header_end = loop {
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos;
        }
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => return false,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
    };
    let header_text = String::from_utf8_lossy(&buf[..header_end]).into_owned();
    let content_length: usize = header_text
        .lines()
        .filter_map(|l| l.split_once(':'))
        .find(|(k, _)| k.trim().eq_ignore_ascii_case("content-length"))
        .and_then(|(_, v)| v.trim().parse().ok())
        .unwrap_or(0);
    while buf.len() < header_end + 4 + content_length {
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
    }
    true
}

fn write_response(stream: &mut TcpStream, response: &StubResponse) -> std::io::Result<()> {
    let head = format!(
        "HTTP/1.1 {} Status\r\ncontent-length: {}\r\ncontent-type: application/json\r\nconnection: close\r\n\r\n",
        response.status,
        response.body.len()
    );
    stream.write_all(head.as_bytes())?;
    stream.write_all(response.body.as_bytes())
}

// ---------------------------------------------------------------------
// Cases, providers, expectations
// ---------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Case {
    Valid,
    InvalidJson,
    Empty,
    NonZeroExit,
    Timeout,
    Oversized,
    MissingExecutable,
    UnsupportedModel,
    AuthFailure,
    SecretRedaction,
    EnvLeakFree,
    UnknownSchema,
}

const CASES: [Case; 12] = [
    Case::Valid,
    Case::InvalidJson,
    Case::Empty,
    Case::NonZeroExit,
    Case::Timeout,
    Case::Oversized,
    Case::MissingExecutable,
    Case::UnsupportedModel,
    Case::AuthFailure,
    Case::SecretRedaction,
    Case::EnvLeakFree,
    Case::UnknownSchema,
];

impl Case {
    fn label(self) -> &'static str {
        match self {
            Case::Valid => "01 valid structured response",
            Case::InvalidJson => "02 invalid JSON",
            Case::Empty => "03 empty response",
            Case::NonZeroExit => "04 non-zero exit status",
            Case::Timeout => "05 timeout",
            Case::Oversized => "06 oversized output",
            Case::MissingExecutable => "07 missing executable",
            Case::UnsupportedModel => "08 unsupported model",
            Case::AuthFailure => "09 authentication failure",
            Case::SecretRedaction => "10 secret-like output redacted",
            Case::EnvLeakFree => "11 diagnostics without env leakage",
            Case::UnknownSchema => "12 unknown schema version",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Direct,
    OpenCode,
    Pi,
    Claude,
}

const KINDS: [Kind; 4] = [Kind::Direct, Kind::OpenCode, Kind::Pi, Kind::Claude];

impl Kind {
    fn label(self) -> &'static str {
        match self {
            Kind::Direct => "direct",
            Kind::OpenCode => "opencode",
            Kind::Pi => "pi",
            Kind::Claude => "claude",
        }
    }
}

/// Expected classification, or the N/A reason for inapplicable cells.
fn expected(kind: Kind, case: Case) -> Result<&'static str, &'static str> {
    if kind == Kind::Direct {
        match case {
            Case::NonZeroExit => {
                return Err(
                    "N/A: HTTP provider has no process exit status; HTTP status taxonomy (401/404/429/5xx) applies instead",
                );
            }
            Case::MissingExecutable => {
                return Err(
                    "N/A: HTTP provider has no executable; transport failure maps to Unavailable instead",
                );
            }
            _ => {}
        }
    }
    Ok(match (kind, case) {
        (_, Case::Valid) => "ok:valid-ir",
        (Kind::Pi, Case::InvalidJson) => "ok:text(MalformedJson)",
        (_, Case::InvalidJson) => "err:invalid_response",
        (_, Case::Empty) => "err:empty_response",
        (Kind::OpenCode, Case::AuthFailure) => "err:nonzero_exit",
        (_, Case::NonZeroExit) => "err:nonzero_exit",
        (_, Case::Timeout) => "err:timeout",
        (_, Case::Oversized) => "err:output_too_large",
        (_, Case::MissingExecutable) => "err:missing_executable",
        (Kind::Claude, Case::UnsupportedModel) => "err:unavailable(model-flag)",
        (_, Case::UnsupportedModel) => "err:unsupported_model",
        (_, Case::AuthFailure) => "err:authentication",
        (Kind::Direct, Case::SecretRedaction | Case::EnvLeakFree) => "err:unavailable",
        (_, Case::SecretRedaction | Case::EnvLeakFree) => "ok:valid-ir",
        (_, Case::UnknownSchema) => "ok:text(UnsupportedVersion)",
    })
}

fn classify(outcome: &Result<ProviderResponse, ProviderError>) -> String {
    match outcome {
        Ok(response) => match openfox_schema::Review::parse(&response.text) {
            Ok(_) => "ok:valid-ir".to_owned(),
            Err(openfox_schema::SchemaError::UnsupportedVersion { .. }) => {
                "ok:text(UnsupportedVersion)".to_owned()
            }
            Err(openfox_schema::SchemaError::MalformedJson(_)) => {
                "ok:text(MalformedJson)".to_owned()
            }
            Err(_) => "ok:text(schema-error)".to_owned(),
        },
        Err(ProviderError::Timeout { .. }) => "err:timeout".to_owned(),
        Err(ProviderError::OutputTooLarge { .. }) => "err:output_too_large".to_owned(),
        Err(ProviderError::Authentication) => "err:authentication".to_owned(),
        Err(ProviderError::UnsupportedModel { .. }) => "err:unsupported_model".to_owned(),
        Err(ProviderError::MissingExecutable { .. }) => "err:missing_executable".to_owned(),
        Err(ProviderError::NonZeroExit { .. }) => "err:nonzero_exit".to_owned(),
        Err(ProviderError::EmptyResponse) => "err:empty_response".to_owned(),
        Err(ProviderError::InvalidResponse { .. }) => "err:invalid_response".to_owned(),
        Err(ProviderError::Unavailable { reason }) => {
            if reason.contains("--model is not supported") {
                "err:unavailable(model-flag)".to_owned()
            } else {
                "err:unavailable".to_owned()
            }
        }
    }
}

fn request() -> ReviewRequest {
    ReviewRequest {
        model_id: MODEL.to_owned(),
        prompt: "produce the review".to_owned(),
    }
}

fn bounds_for(case: Case) -> BoundedExecution {
    let mut bounds = BoundedExecution::new(Duration::from_secs(5), 1_000_000);
    if case == Case::Oversized {
        bounds.max_output_bytes = 128;
    }
    if case == Case::Timeout {
        bounds.timeout = Duration::from_millis(300);
    }
    if matches!(case, Case::SecretRedaction | Case::EnvLeakFree) {
        bounds.secrets = vec![SecretString::new(SENTINEL), SecretString::new(ENV_SENTINEL)];
    }
    bounds
}

/// Post-assertions for the secret/env cases: the planted value must be
/// absent from diagnostics, error Display/Debug, and response Debug.
fn leak_free(outcome: &Result<ProviderResponse, ProviderError>, case: Case) -> bool {
    let planted = match case {
        Case::SecretRedaction => SENTINEL,
        Case::EnvLeakFree => ENV_SENTINEL,
        _ => return true,
    };
    match outcome {
        Ok(response) => {
            !response.diagnostics.join("\n").contains(planted)
                && !format!("{response:?}").contains(planted)
        }
        Err(error) => !format!("{error} {error:?}").contains(planted),
    }
}

// ---------------------------------------------------------------------
// Per-kind fake setups
// ---------------------------------------------------------------------

fn completion_json(content: &str) -> String {
    serde_json::json!({
        "id": "chatcmpl-fake",
        "model": "fake-model",
        "choices": [{"index": 0, "message": {"role": "assistant", "content": content}, "finish_reason": "stop"}],
        "usage": {"prompt_tokens": 11, "completion_tokens": 7, "total_tokens": 18},
    })
    .to_string()
}

fn direct_response(case: Case) -> StubResponse {
    let big = "x".repeat(BIG);
    let (status, body, delay_ms) = match case {
        Case::Valid => (200, completion_json(VALID_IR), 0),
        Case::InvalidJson => (200, "this is not json".to_owned(), 0),
        Case::Empty => (200, completion_json(""), 0),
        Case::Timeout => (200, completion_json(VALID_IR), 400),
        Case::Oversized => (200, completion_json(&big), 0),
        Case::UnsupportedModel => (
            404,
            r#"{"error":{"message":"model not found"}}"#.to_owned(),
            0,
        ),
        Case::AuthFailure => (
            401,
            r#"{"error":{"message":"Incorrect API key provided"}}"#.to_owned(),
            0,
        ),
        Case::SecretRedaction => (
            500,
            format!(r#"{{"error":{{"message":"upstream echoed {SENTINEL}"}}}}"#),
            0,
        ),
        Case::EnvLeakFree => (
            500,
            format!(r#"{{"error":{{"message":"FAKE_ENV_TOKEN={ENV_SENTINEL}"}}}}"#),
            0,
        ),
        Case::UnknownSchema => (200, completion_json(&ir_unknown_schema()), 0),
        Case::NonZeroExit | Case::MissingExecutable => unreachable!("N/A cells never run"),
    };
    StubResponse {
        status,
        body,
        delay_ms,
    }
}

async fn run_direct(case: Case) -> Result<ProviderResponse, ProviderError> {
    let stub = Stub::start(Arc::new(move || direct_response(case)));
    let timeout = if case == Case::Timeout {
        Duration::from_millis(60)
    } else {
        Duration::from_secs(5)
    };
    let config = OpenAiCompatibleConfig::new(SecretString::new(FAKE_KEY), MODEL)
        .with_base_url(format!("{}/v1", stub.base_url))
        .with_timeout(timeout);
    let provider = OpenAiCompatibleProvider::new(config).expect("direct provider builds");
    provider
        .generate_review_bounded(request(), &bounds_for(case))
        .await
}

fn text_event(text: &str) -> String {
    serde_json::json!({"type": "text", "part": {"type": "text", "text": text}}).to_string()
}

/// Generation-step body per subprocess kind. `dir` already holds the
/// payload files written by [`stage_payloads`].
fn generation_body(kind: Kind, case: Case, dir: &str) -> String {
    match kind {
        Kind::OpenCode => match case {
            Case::Valid | Case::UnknownSchema => format!("cat \"{dir}/event.txt\""),
            Case::SecretRedaction => {
                format!("echo 'upstream echoed {SENTINEL}' >&2; cat \"{dir}/event.txt\"")
            }
            Case::EnvLeakFree => {
                format!("echo 'FAKE_ENV_TOKEN={ENV_SENTINEL}' >&2; cat \"{dir}/event.txt\"")
            }
            Case::Oversized => format!("cat \"{dir}/big-event.txt\""),
            Case::InvalidJson => "echo 'this is not json'".to_owned(),
            Case::Empty => String::new(),
            Case::NonZeroExit => "echo boom >&2; exit 3".to_owned(),
            Case::Timeout => "sleep 5".to_owned(),
            Case::UnsupportedModel => "echo 'Model unavailable' >&2; exit 1".to_owned(),
            Case::AuthFailure => "echo 'authentication failed' >&2; exit 1".to_owned(),
            Case::MissingExecutable => unreachable!("N/A: no fake is created"),
        },
        Kind::Pi => match case {
            Case::Valid | Case::UnknownSchema => format!("cat \"{dir}/out.txt\""),
            Case::Oversized => format!("cat \"{dir}/big.txt\""),
            Case::InvalidJson => "echo 'this is not json'".to_owned(),
            Case::Empty => String::new(),
            Case::NonZeroExit => "echo boom >&2; exit 3".to_owned(),
            Case::Timeout => "sleep 5".to_owned(),
            Case::UnsupportedModel => "echo 'model not found' >&2; exit 1".to_owned(),
            Case::AuthFailure => "echo 'authentication failed' >&2; exit 1".to_owned(),
            Case::SecretRedaction => {
                format!("echo 'upstream echoed {SENTINEL}' >&2; cat \"{dir}/out.txt\"")
            }
            Case::EnvLeakFree => {
                format!("echo 'FAKE_ENV_TOKEN={ENV_SENTINEL}' >&2; cat \"{dir}/out.txt\"")
            }
            Case::MissingExecutable => unreachable!("N/A: no fake is created"),
        },
        Kind::Claude => match case {
            Case::Valid
            | Case::Empty
            | Case::Oversized
            | Case::AuthFailure
            | Case::SecretRedaction
            | Case::UnknownSchema => format!("cat \"{dir}/payload.json\""),
            Case::EnvLeakFree => {
                format!("echo 'FAKE_ENV_TOKEN={ENV_SENTINEL}' >&2; cat \"{dir}/payload.json\"")
            }
            Case::InvalidJson => "echo 'plain text, not json'".to_owned(),
            Case::NonZeroExit => "echo boom >&2; exit 3".to_owned(),
            Case::Timeout => "sleep 5".to_owned(),
            Case::UnsupportedModel => "echo hi".to_owned(),
            Case::MissingExecutable => unreachable!("N/A: no fake is created"),
        },
        Kind::Direct => unreachable!("direct uses the loopback stub"),
    }
}

fn stage_payloads(fake: &FakeExe, kind: Kind, case: Case) {
    let big = "x".repeat(BIG);
    match kind {
        Kind::OpenCode => {
            let text = match case {
                Case::SecretRedaction => VALID_IR,
                Case::EnvLeakFree => VALID_IR,
                Case::UnknownSchema => &ir_unknown_schema(),
                _ => VALID_IR,
            };
            fake.write("event.txt", &format!("{}\n", text_event(text)));
            fake.write("big-event.txt", &format!("{}\n", text_event(&big)));
        }
        Kind::Pi => {
            let text = if case == Case::UnknownSchema {
                ir_unknown_schema()
            } else {
                VALID_IR.to_owned()
            };
            fake.write("out.txt", &text);
            fake.write("big.txt", &big);
        }
        Kind::Claude => {
            let payload = match case {
                Case::Valid => serde_json::json!({
                    "type": "result", "subtype": "success", "is_error": false,
                    "result": VALID_IR, "total_cost_usd": 0.001
                }),
                Case::Empty => serde_json::json!({
                    "subtype": "success", "is_error": false, "result": ""
                }),
                Case::Oversized => serde_json::json!({
                    "subtype": "success", "is_error": false, "result": big
                }),
                Case::AuthFailure => serde_json::json!({
                    "type": "result", "subtype": "error", "is_error": true,
                    "api_error_status": 401, "result": "unauthorized"
                }),
                Case::SecretRedaction => serde_json::json!({
                    "type": "result", "subtype": "success", "is_error": false,
                    "result": VALID_IR, "session_id": SENTINEL, "total_cost_usd": 0.001
                }),
                Case::EnvLeakFree => serde_json::json!({
                    "type": "result", "subtype": "success", "is_error": false,
                    "result": VALID_IR, "session_id": ENV_SENTINEL, "total_cost_usd": 0.001
                }),
                Case::UnknownSchema => serde_json::json!({
                    "subtype": "success", "is_error": false, "result": ir_unknown_schema()
                }),
                _ => serde_json::json!({"subtype": "success", "is_error": false, "result": "x"}),
            };
            fake.write("payload.json", &payload.to_string());
        }
        Kind::Direct => {}
    }
}

fn script_for(fake: &FakeExe, kind: Kind, case: Case) -> String {
    let dir = fake.dir.display().to_string();
    let body = generation_body(kind, case, &dir);
    match kind {
        Kind::OpenCode => format!(
            "#!/bin/sh\n\
             if [ \"$1\" = \"--version\" ]; then echo \"1.99.0-fake\"; exit 0; fi\n\
             if [ \"$1\" = \"run\" ] && [ \"$2\" = \"--help\" ]; then echo \"--format format: default or json\"; exit 0; fi\n\
             cat >/dev/null\n{body}\n"
        ),
        Kind::Pi => format!("#!/bin/sh\ncat >/dev/null\n{body}\n"),
        Kind::Claude => {
            let help = if case == Case::UnsupportedModel {
                "Usage: claude -p --output-format <format> (text, json, stream-json) --permission-mode <mode> --allowedTools <tools>"
            } else {
                "Usage: claude -p --output-format <format> (text, json, stream-json) --permission-mode <mode> --allowedTools <tools> --model <model>"
            };
            format!(
                "#!/bin/sh\n\
                 if [ \"$1\" = \"--version\" ]; then echo \"2.1.22 (Claude Code)\"; exit 0; fi\n\
                 if [ \"$1\" = \"--help\" ]; then printf '%s\\n' '{help}'; exit 0; fi\n\
                 cat >/dev/null\n{body}\n"
            )
        }
        Kind::Direct => unreachable!("direct uses the loopback stub"),
    }
}

async fn run_subprocess(kind: Kind, case: Case) -> Result<ProviderResponse, ProviderError> {
    let adapter_timeout = if case == Case::Timeout {
        Duration::from_millis(300)
    } else {
        Duration::from_secs(5)
    };
    let bounds = bounds_for(case);
    if case == Case::MissingExecutable {
        let missing = std::env::temp_dir().join(format!(
            "openfox-conf-missing-{}-{:?}",
            std::process::id(),
            kind
        ));
        return match kind {
            Kind::OpenCode => {
                openfox_agent::OpenCodeProvider::new(missing, adapter_timeout)
                    .generate_review_bounded(request(), &bounds)
                    .await
            }
            Kind::Pi => {
                PiProvider::new(missing, adapter_timeout)
                    .generate_review_bounded(request(), &bounds)
                    .await
            }
            Kind::Claude => {
                ClaudeCodeProvider::new(missing)
                    .with_timeout(adapter_timeout)
                    .generate_review_bounded(request(), &bounds)
                    .await
            }
            Kind::Direct => unreachable!("N/A cells never run"),
        };
    }
    let tag = format!("{}-{:?}", kind.label(), case);
    let exe_name = match kind {
        Kind::OpenCode => "opencode",
        Kind::Pi => "pi",
        Kind::Claude => "claude",
        Kind::Direct => unreachable!(),
    };
    // Script is rendered after the dir exists: create the FakeExe with a
    // placeholder, stage payloads, then rewrite the executable in place
    // under the still-held spawn lock (nothing has executed it yet).
    let fake = FakeExe::new(&tag, exe_name, "#!/bin/sh\nexit 9\n");
    stage_payloads(&fake, kind, case);
    let exe = fake.exe(exe_name);
    fs::write(&exe, script_for(&fake, kind, case)).expect("write real fake script");
    fs::set_permissions(&exe, fs::Permissions::from_mode(0o755)).expect("chmod fake");
    match kind {
        Kind::OpenCode => {
            openfox_agent::OpenCodeProvider::new(exe, adapter_timeout)
                .generate_review_bounded(request(), &bounds)
                .await
        }
        Kind::Pi => {
            PiProvider::new(exe, adapter_timeout)
                .generate_review_bounded(request(), &bounds)
                .await
        }
        Kind::Claude => {
            ClaudeCodeProvider::new(exe)
                .with_timeout(adapter_timeout)
                .generate_review_bounded(request(), &bounds)
                .await
        }
        Kind::Direct => unreachable!(),
    }
}

async fn run_case(kind: Kind, case: Case) -> Result<ProviderResponse, ProviderError> {
    match kind {
        Kind::Direct => run_direct(case).await,
        _ => run_subprocess(kind, case).await,
    }
}

/// One matrix cell outcome: PASS / FAIL(actual) / N/A(reason).
fn cell(kind: Kind, case: Case, outcome: &Result<ProviderResponse, ProviderError>) -> String {
    let expected = match expected(kind, case) {
        Ok(expected) => expected,
        Err(reason) => return format!("N/A({reason})"),
    };
    let actual = classify(outcome);
    let leak_ok = leak_free(outcome, case);
    if actual == expected && leak_ok {
        "PASS".to_owned()
    } else if !leak_ok {
        format!("FAIL(actual={actual}, secret-leak)")
    } else {
        format!("FAIL(actual={actual}, expected={expected})")
    }
}

#[tokio::test]
async fn conformance_matrix_spec_9_5_all_providers() {
    let mut applicable = 0_usize;
    let mut passed = 0_usize;
    let mut na = 0_usize;
    let mut failures: Vec<String> = Vec::new();
    println!("provider conformance matrix (spec 9.5, bounded path)");
    for case in CASES {
        let mut cells: Vec<String> = Vec::new();
        for kind in KINDS {
            match expected(kind, case) {
                Err(reason) => {
                    na += 1;
                    cells.push(format!("{}=N/A({reason})", kind.label()));
                }
                Ok(_) => {
                    applicable += 1;
                    let outcome = run_case(kind, case).await;
                    let verdict = cell(kind, case, &outcome);
                    if verdict == "PASS" {
                        passed += 1;
                    } else {
                        failures.push(format!("{} {} -> {verdict}", kind.label(), case.label()));
                    }
                    cells.push(format!("{}={verdict}", kind.label()));
                }
            }
        }
        println!("{}: {}", case.label(), cells.join(" | "));
    }
    println!(
        "matrix totals: applicable={applicable} pass={passed} na={na} fail={}",
        failures.len()
    );
    assert!(
        failures.is_empty(),
        "conformance failures:\n{}",
        failures.join("\n")
    );
    assert_eq!(applicable, 46);
    assert_eq!(na, 2);
}

// ---------------------------------------------------------------------
// Fallback loop (spec 9.4/18.3): disabled = zero substitution,
// enabled = exact order in ProviderResponse.diagnostics, auth stops.
// ---------------------------------------------------------------------

fn marker_script(marker: &Path, tail: &str) -> String {
    format!(
        "#!/bin/sh\ncat >/dev/null\ntouch \"{}\"\n{tail}\n",
        marker.display()
    )
}

fn write_exe(path: &Path, script: String) {
    fs::write(path, script).expect("write fake exe");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod fake");
}

/// One FakeExe dir holding both the opencode and pi fakes: the spawn
/// mutex is held once for the whole test, so a second FakeExe would
/// deadlock. Returns (dir guard kept alive by caller, oc exe, pi exe,
/// oc marker, pi marker).
fn two_fakes(
    tag: &str,
    oc_tail: &str,
    pi_tail: &str,
) -> (FakeExe, PathBuf, PathBuf, PathBuf, PathBuf) {
    let fake = FakeExe::new(tag, "opencode", "#!/bin/sh\nexit 9\n");
    let oc_marker = fake.marker("oc-invoked");
    let pi_marker = fake.marker("pi-invoked");
    let oc_exe = fake.exe("opencode");
    let pi_exe = fake.exe("pi");
    write_exe(&oc_exe, marker_script(&oc_marker, oc_tail));
    write_exe(&pi_exe, marker_script(&pi_marker, pi_tail));
    (fake, oc_exe, pi_exe, oc_marker, pi_marker)
}

fn valid_tail() -> String {
    format!("cat '{}'", fixture_path().display())
}

#[tokio::test]
async fn fallback_disabled_never_invokes_second_candidate() {
    let (_fake, oc_exe, pi_exe, oc_marker, pi_marker) =
        two_fakes("fb-disabled", "echo boom >&2; exit 3", &valid_tail());
    let oc = openfox_agent::OpenCodeProvider::new(&oc_exe, Duration::from_secs(5));
    let pi = PiProvider::new(&pi_exe, Duration::from_secs(5));
    let candidates = vec![
        ProviderCandidate {
            provider: &oc,
            model_id: "provider/model".to_owned(),
        },
        ProviderCandidate {
            provider: &pi,
            model_id: "m".to_owned(),
        },
    ];
    let bounds = BoundedExecution::new(Duration::from_secs(5), 1_000_000);
    let err = generate_with_fallback(&candidates, &request(), &bounds, false)
        .await
        .expect_err("disabled fallback must surface the primary failure");
    assert!(
        matches!(err, ProviderError::NonZeroExit { status: 3 }),
        "got {err:?}"
    );
    assert!(oc_marker.exists(), "primary must have been invoked");
    assert!(
        !pi_marker.exists(),
        "second candidate must never run when disabled"
    );
}

#[tokio::test]
async fn fallback_enabled_records_exact_order_in_diagnostics() {
    let (_fake, oc_exe, pi_exe, oc_marker, pi_marker) =
        two_fakes("fb-enabled", "echo boom >&2; exit 3", &valid_tail());
    let oc = openfox_agent::OpenCodeProvider::new(&oc_exe, Duration::from_secs(5));
    let pi = PiProvider::new(&pi_exe, Duration::from_secs(5));
    let candidates = vec![
        ProviderCandidate {
            provider: &oc,
            model_id: "provider/model".to_owned(),
        },
        ProviderCandidate {
            provider: &pi,
            model_id: "m".to_owned(),
        },
    ];
    let bounds = BoundedExecution::new(Duration::from_secs(5), 1_000_000);
    let response = generate_with_fallback(&candidates, &request(), &bounds, true)
        .await
        .expect("second candidate succeeds");
    assert_eq!(response.provider_id, "pi");
    let joined = response.diagnostics.join("\n");
    assert!(
        joined.contains(
            "attempts: opencode(model=provider/model) failed:nonzero_exit; pi(model=m) ok"
        ),
        "exact configured order recorded: {joined}"
    );
    assert!(
        oc_marker.exists() && pi_marker.exists(),
        "both invoked in order"
    );

    // FallbackProvider adapter (single-provider pipelines): same chain.
    let boxed: Vec<(Box<dyn ReviewProvider>, String)> = vec![
        (
            Box::new(openfox_agent::OpenCodeProvider::new(
                &oc_exe,
                Duration::from_secs(5),
            )),
            "provider/model".to_owned(),
        ),
        (
            Box::new(PiProvider::new(&pi_exe, Duration::from_secs(5))),
            "m".to_owned(),
        ),
    ];
    let fallback = openfox_agent::FallbackProvider::new(boxed, bounds.clone(), true);
    let via_adapter = fallback
        .generate_review_bounded(request(), &bounds)
        .await
        .expect("adapter path succeeds");
    assert!(
        via_adapter.diagnostics.join("\n").contains(
            "attempts: opencode(model=provider/model) failed:nonzero_exit; pi(model=m) ok"
        ),
        "adapter records chain: {:?}",
        via_adapter.diagnostics
    );
}

#[tokio::test]
async fn fallback_auth_failure_stops_immediately() {
    let (_fake, oc_exe, pi_exe, oc_marker, pi_marker) = two_fakes(
        "fb-auth",
        &valid_tail(),
        "echo 'authentication failed' >&2; exit 1",
    );
    let oc = openfox_agent::OpenCodeProvider::new(&oc_exe, Duration::from_secs(5));
    let pi = PiProvider::new(&pi_exe, Duration::from_secs(5));
    let candidates = vec![
        ProviderCandidate {
            provider: &pi,
            model_id: "m".to_owned(),
        },
        ProviderCandidate {
            provider: &oc,
            model_id: "provider/model".to_owned(),
        },
    ];
    let bounds = BoundedExecution::new(Duration::from_secs(5), 1_000_000);
    let err = generate_with_fallback(&candidates, &request(), &bounds, true)
        .await
        .expect_err("auth failure must not fall back");
    assert!(matches!(err, ProviderError::Authentication), "got {err:?}");
    assert!(pi_marker.exists(), "primary invoked");
    assert!(
        !oc_marker.exists(),
        "no candidate runs after Authentication"
    );
}

#[tokio::test]
async fn fallback_secret_never_reaches_diagnostics_or_errors() {
    // Phase 1 (enabled, succeeds via second): sentinel rides both
    // candidates' stderr; absent from the winning response entirely.
    let (_fake, oc_exe, pi_exe, _oc_marker, _pi_marker) = two_fakes(
        "fb-secret-ok",
        &format!("echo 'echoed {SENTINEL}' >&2; exit 3"),
        &format!("echo 'echoed {SENTINEL}' >&2; {}", valid_tail()),
    );
    let oc = openfox_agent::OpenCodeProvider::new(&oc_exe, Duration::from_secs(5));
    let pi = PiProvider::new(&pi_exe, Duration::from_secs(5));
    let candidates = vec![
        ProviderCandidate {
            provider: &oc,
            model_id: "provider/model".to_owned(),
        },
        ProviderCandidate {
            provider: &pi,
            model_id: "m".to_owned(),
        },
    ];
    let mut bounds = BoundedExecution::new(Duration::from_secs(5), 1_000_000);
    bounds.secrets = vec![SecretString::new(SENTINEL)];
    let response = generate_with_fallback(&candidates, &request(), &bounds, true)
        .await
        .expect("second candidate succeeds");
    let rendered = format!("{} {response:?}", response.diagnostics.join("\n"));
    assert!(!rendered.contains(SENTINEL), "sentinel leaked: {rendered}");
    assert!(
        rendered.contains("[REDACTED]"),
        "redaction marked in diagnostics: {rendered}"
    );
    drop(candidates);
    drop(oc);
    drop(pi);
    drop(_fake); // release the spawn lock before phase 2 creates its fake

    // Phase 2 (disabled, fails): sentinel absent from error Display/Debug.
    let fake = FakeExe::new("fb-secret-err", "opencode", "#!/bin/sh\nexit 9\n");
    write_exe(
        &fake.exe("opencode"),
        marker_script(
            &fake.marker("invoked"),
            &format!("echo 'echoed {SENTINEL}' >&2; exit 3"),
        ),
    );
    let oc = openfox_agent::OpenCodeProvider::new(fake.exe("opencode"), Duration::from_secs(5));
    let candidates = vec![ProviderCandidate {
        provider: &oc,
        model_id: "provider/model".to_owned(),
    }];
    let err = generate_with_fallback(&candidates, &request(), &bounds, false)
        .await
        .expect_err("primary failure surfaces");
    let rendered = format!("{err} {err:?}");
    assert!(
        !rendered.contains(SENTINEL),
        "sentinel leaked into error: {rendered}"
    );
}

fn fixture_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/reviews/valid-review.json")
        .canonicalize()
        .expect("valid-review fixture exists")
}
