//! Todo 10 hermetic tests for the direct OpenAI-compatible provider:
//! a hand-rolled loopback HTTP/1.1 stub (no real network, no real
//! key). The fake key's presence in requests is asserted as a bool;
//! its value must never appear in errors or Debug output.
// allow: SIZE_OK — shared loopback stub server + the named QA cases live here

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use openfox_agent::{
    CostCap, OpenAiCompatibleConfig, OpenAiCompatibleProvider, ProviderError, ReviewProvider,
    ReviewRequest, SecretString, TokenUsage,
};
use serde_json::{Value, json};

const FAKE_KEY: &str = "sk-FAKESECRET-do-not-use-1234567890";
const REVIEW_TEXT: &str = include_str!("../../../fixtures/reviews/valid-review.json");

// ---------- loopback stub server ----------

#[derive(Debug, Clone)]
struct Recorded {
    method: String,
    path: String,
    headers: Vec<(String, String)>,
    body: String,
}

impl Recorded {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }
    fn sent_fake_auth(&self) -> bool {
        self.header("authorization")
            .is_some_and(|v| v == format!("Bearer {FAKE_KEY}"))
    }
    fn body_json(&self) -> Value {
        serde_json::from_str(&self.body).expect("request body is JSON")
    }
}

struct StubResponse {
    status: u16,
    headers: Vec<(String, String)>,
    body: String,
}

impl StubResponse {
    fn json(status: u16, body: impl Into<String>) -> Self {
        Self {
            status,
            headers: vec![("content-type".into(), "application/json".into())],
            body: body.into(),
        }
    }
}

type Handler = Arc<dyn Fn(&Recorded) -> StubResponse + Send + Sync>;

struct StubServer {
    base_url: String,
    requests: Arc<Mutex<Vec<Recorded>>>,
    shutdown: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl StubServer {
    fn start(handler: Handler) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback stub");
        listener
            .set_nonblocking(true)
            .expect("nonblocking listener");
        let port = listener.local_addr().expect("stub addr").port();
        let requests: Arc<Mutex<Vec<Recorded>>> = Arc::new(Mutex::new(Vec::new()));
        let shutdown = Arc::new(AtomicBool::new(false));
        let thread_requests = Arc::clone(&requests);
        let thread_shutdown = Arc::clone(&shutdown);
        let handle = std::thread::spawn(move || {
            while !thread_shutdown.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        if let Some(recorded) = read_request(&mut stream) {
                            let response = handler(&recorded);
                            thread_requests.lock().expect("record mutex").push(recorded);
                            let _ = write_response(&mut stream, &response);
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(2));
                    }
                    Err(_) => std::thread::sleep(Duration::from_millis(2)),
                }
            }
        });
        Self {
            base_url: format!("http://127.0.0.1:{port}"),
            requests,
            shutdown,
            handle: Some(handle),
        }
    }

    fn recorded(&self) -> Vec<Recorded> {
        self.requests.lock().expect("record mutex").clone()
    }

    fn provider(&self) -> OpenAiCompatibleProvider {
        provider_for(&self.base_url, Duration::from_secs(5))
    }
}

impl Drop for StubServer {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn read_request(stream: &mut TcpStream) -> Option<Recorded> {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let mut buf: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 4096];
    let header_end = loop {
        if let Some(pos) = find_subsequence(&buf, b"\r\n\r\n") {
            break pos;
        }
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => return None,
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
    let body_start = header_end + 4;
    while buf.len() < body_start + content_length {
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
    }
    let mut lines = header_text.lines();
    let first = lines.next()?;
    let mut parts = first.split_whitespace();
    let method = parts.next()?.to_owned();
    let path = parts.next()?.to_owned();
    let headers = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_owned()))
        .collect();
    let body_end = (body_start + content_length).min(buf.len());
    let body = String::from_utf8_lossy(&buf[body_start..body_end]).into_owned();
    Some(Recorded {
        method,
        path,
        headers,
        body,
    })
}

fn write_response(stream: &mut TcpStream, response: &StubResponse) -> std::io::Result<()> {
    let reason = match response.status {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        429 => "Too Many Requests",
        _ => "Status",
    };
    let mut head = format!(
        "HTTP/1.1 {} {}\r\ncontent-length: {}\r\nconnection: close\r\n",
        response.status,
        reason,
        response.body.len()
    );
    for (k, v) in &response.headers {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes())?;
    stream.write_all(response.body.as_bytes())
}

fn find_subsequence(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

// ---------- helpers ----------

fn provider_for(base: &str, timeout: Duration) -> OpenAiCompatibleProvider {
    let config = OpenAiCompatibleConfig::new(SecretString::new(FAKE_KEY), "fake-model")
        .with_base_url(format!("{base}/v1"))
        .with_timeout(timeout);
    OpenAiCompatibleProvider::new(config).expect("provider builds")
}

fn request() -> ReviewRequest {
    ReviewRequest {
        model_id: "fake-model".to_owned(),
        prompt: "Review this change and reply with the review JSON.".to_owned(),
    }
}

fn completion_json(content: &str) -> String {
    json!({
        "id": "chatcmpl-fake",
        "object": "chat.completion",
        "model": "fake-model-1900",
        "choices": [{
            "index": 0,
            "message": {"role": "assistant", "content": content},
            "finish_reason": "stop",
        }],
        "usage": {"prompt_tokens": 11, "completion_tokens": 7, "total_tokens": 18},
    })
    .to_string()
}

fn assert_no_key_leak(error: &ProviderError) {
    let shown = format!("{error}|{error:?}");
    assert!(!shown.contains(FAKE_KEY), "key leaked into error: {shown}");
    assert!(
        !shown.contains("sk-FAKESECRET"),
        "key leaked into error: {shown}"
    );
    assert_eq!(error.exit_code(), 3, "§14.2 provider-failure class");
}

// ---------- named QA tests ----------

#[tokio::test]
async fn direct_happy_path_strict_request_and_response() {
    let body = completion_json(REVIEW_TEXT);
    let stub = StubServer::start(Arc::new(move |_req| StubResponse::json(200, body.clone())));
    let provider = stub.provider();

    let response = provider
        .generate_review(request())
        .await
        .expect("valid completion");
    assert_eq!(response.text, REVIEW_TEXT, "raw content returned verbatim");
    assert!(
        openfox_schema::Review::parse(&response.text).is_ok(),
        "content is a valid Review IR"
    );
    assert_eq!(response.provider_id, "openai-compatible");
    assert_eq!(response.model_id.as_deref(), Some("fake-model-1900"));
    assert_eq!(
        response.token_usage,
        Some(TokenUsage {
            prompt_tokens: 11,
            completion_tokens: 7,
            total_tokens: 18,
        })
    );
    assert_eq!(
        response.duration,
        Duration::ZERO,
        "raw impl leaves duration to the wrapper"
    );

    let recorded = stub.recorded();
    assert_eq!(recorded.len(), 1);
    let sent = &recorded[0];
    assert_eq!(sent.method, "POST");
    assert_eq!(sent.path, "/v1/chat/completions");
    assert!(sent.sent_fake_auth(), "Bearer auth header sent");
    let wire = sent.body_json();
    assert_eq!(wire["model"], "fake-model");
    assert_eq!(wire["response_format"]["type"], "json_schema");
    assert_eq!(wire["response_format"]["json_schema"]["strict"], true);
    assert_eq!(
        wire["response_format"]["json_schema"]["name"],
        "openfox_review"
    );
    let schema = &wire["response_format"]["json_schema"]["schema"];
    assert_eq!(schema["additionalProperties"], false);
    assert_eq!(schema["$defs"]["Finding"]["additionalProperties"], false);
    assert_eq!(wire["messages"][1]["role"], "user");
    assert_eq!(
        wire["messages"][1]["content"],
        "Review this change and reply with the review JSON."
    );

    // Bounds wrapper stamps duration/provider on top of the raw impl.
    let bounds = openfox_agent::BoundedExecution::new(Duration::from_secs(5), 1_000_000);
    let bounded = provider
        .generate_review_bounded(request(), &bounds)
        .await
        .expect("bounded call");
    assert_eq!(bounded.provider_id, "openai-compatible");
    assert!(bounded.duration <= Duration::from_secs(5));
}

#[tokio::test]
async fn direct_401_authentication_no_key_leak() {
    let stub = StubServer::start(Arc::new(|_req| {
        StubResponse::json(401, r#"{"error":{"message":"Incorrect API key provided"}}"#)
    }));
    let provider = stub.provider();
    let provider_debug = format!("{provider:?}");
    assert!(
        !provider_debug.contains(FAKE_KEY),
        "provider Debug leaks key"
    );

    let error = provider
        .generate_review(request())
        .await
        .expect_err("401 must fail");
    assert!(
        matches!(error, ProviderError::Authentication),
        "got {error:?}"
    );
    assert_no_key_leak(&error);
    assert_eq!(
        stub.recorded().len(),
        1,
        "exactly 1 request (no retry/fallback)"
    );
    assert!(
        stub.recorded()[0].sent_fake_auth(),
        "key was sent as header, never printed"
    );
}

#[tokio::test]
async fn direct_429_typed_error_no_key() {
    let stub = StubServer::start(Arc::new(|_req| StubResponse {
        status: 429,
        headers: vec![
            ("content-type".into(), "application/json".into()),
            ("retry-after".into(), "7".into()),
        ],
        body: r#"{"error":{"message":"Rate limit reached"}}"#.into(),
    }));
    let provider = stub.provider();
    let error = provider
        .generate_review(request())
        .await
        .expect_err("429 must fail");
    assert!(
        matches!(&error, ProviderError::Unavailable { reason } if reason.contains("429")),
        "got {error:?}"
    );
    assert_no_key_leak(&error);
}

#[tokio::test]
async fn direct_5xx_typed_error() {
    let stub = StubServer::start(Arc::new(|_req| {
        StubResponse::json(500, r#"{"error":{"message":"Internal error"}}"#)
    }));
    let provider = stub.provider();
    let error = provider
        .generate_review(request())
        .await
        .expect_err("500 must fail");
    assert!(
        matches!(&error, ProviderError::Unavailable { reason } if reason.contains("500")),
        "got {error:?}"
    );
    assert_no_key_leak(&error);
}

#[tokio::test]
async fn direct_malformed_response_invalid() {
    // Non-JSON body.
    let stub = StubServer::start(Arc::new(|_req| StubResponse {
        status: 200,
        headers: vec![("content-type".into(), "application/json".into())],
        body: "this is not json".into(),
    }));
    let error = stub
        .provider()
        .generate_review(request())
        .await
        .expect_err("non-JSON body must fail");
    assert!(
        matches!(error, ProviderError::InvalidResponse { .. }),
        "got {error:?}"
    );
    assert_no_key_leak(&error);
    drop(stub);

    // Valid JSON, wrong wire schema (no choices).
    let stub = StubServer::start(Arc::new(|_req| {
        StubResponse::json(200, r#"{"unexpected":true}"#)
    }));
    let error = stub
        .provider()
        .generate_review(request())
        .await
        .expect_err("wrong-schema body must fail");
    assert!(
        matches!(error, ProviderError::InvalidResponse { .. }),
        "got {error:?}"
    );
    assert_no_key_leak(&error);
    drop(stub);

    // Empty content is its own typed variant.
    let empty = completion_json("");
    let stub = StubServer::start(Arc::new(move |_req| StubResponse::json(200, empty.clone())));
    let error = stub
        .provider()
        .generate_review(request())
        .await
        .expect_err("empty content must fail");
    assert!(
        matches!(error, ProviderError::EmptyResponse),
        "got {error:?}"
    );
    assert_no_key_leak(&error);
}

#[tokio::test]
async fn direct_probe_reports_unsupported_honestly() {
    // Endpoint rejects json_schema (400) -> structured_output=false.
    let stub = StubServer::start(Arc::new(|_req| {
        StubResponse::json(
            400,
            r#"{"error":{"message":"response_format json_schema is not supported by this model"}}"#,
        )
    }));
    let provider = stub.provider();
    let caps = provider
        .probe_capabilities()
        .await
        .expect("probe answers unsupported");
    assert!(
        !caps.structured_output,
        "400 on json_schema must report unsupported"
    );
    assert!(!caps.streaming);
    let wire = stub.recorded()[0].body_json();
    assert_eq!(
        wire["response_format"]["json_schema"]["name"],
        "openfox_capability_probe"
    );
    assert_eq!(wire["response_format"]["json_schema"]["strict"], true);
    drop(stub);

    // Endpoint answers the strict probe with a JSON object -> true.
    let ok_body = completion_json(r#"{"ok":true}"#);
    let stub = StubServer::start(Arc::new(move |_req| {
        StubResponse::json(200, ok_body.clone())
    }));
    let caps = stub
        .provider()
        .probe_capabilities()
        .await
        .expect("probe supports");
    assert!(
        caps.structured_output,
        "200 + JSON-object reply is affirmative evidence"
    );
}

#[tokio::test]
async fn direct_strict_unsupported_is_capability_error_not_prose() {
    let stub = StubServer::start(Arc::new(|_req| {
        StubResponse::json(
            400,
            r#"{"error":{"message":"invalid response_format: json_schema unsupported"}}"#,
        )
    }));
    let provider = stub.provider();

    // Probe caches unsupported; generate_review must then fail with the
    // typed capability error instead of silently parsing prose, and
    // must not even attempt a second (prose) request.
    let caps = provider.probe_capabilities().await.expect("probe");
    assert!(!caps.structured_output);
    let error = provider
        .generate_review(request())
        .await
        .expect_err("strict unsupported must be a typed capability error");
    assert!(
        matches!(&error, ProviderError::InvalidResponse { reason } if reason == "structured output unsupported by endpoint"),
        "got {error:?}"
    );
    assert_no_key_leak(&error);
    assert_eq!(
        stub.recorded().len(),
        1,
        "only the probe hit the wire; no prose fallback request"
    );
}

#[tokio::test]
async fn direct_timeout_typed_error_no_key() {
    let stub = StubServer::start(Arc::new(|_req| {
        std::thread::sleep(Duration::from_millis(400));
        StubResponse::json(200, completion_json(REVIEW_TEXT))
    }));
    let provider = provider_for(&stub.base_url, Duration::from_millis(60));
    let error = provider
        .generate_review(request())
        .await
        .expect_err("stub delay must time out");
    assert!(
        matches!(error, ProviderError::Timeout { .. }),
        "got {error:?}"
    );
    assert_no_key_leak(&error);
}

#[test]
fn direct_strict_schema_additional_properties_false_everywhere() {
    let schema = openfox_agent::direct_schema::review_strict_schema();
    let mut objects = 0usize;
    assert_strict_object(&schema, &mut objects);
    assert!(
        objects >= 7,
        "root + 6 nested object schemas walked, got {objects}"
    );
    assert!(
        schema.get("$schema").is_none(),
        "draft marker dropped for the strict subset"
    );
    assert!(
        schema.get("definitions").is_none(),
        "definitions renamed to $defs"
    );
    assert!(schema.get("$defs").is_some(), "defs present under $defs");
}

fn assert_strict_object(node: &Value, objects: &mut usize) {
    match node {
        Value::Object(map) => {
            if map.get("type") == Some(&Value::String("object".to_owned())) {
                *objects += 1;
                assert_eq!(
                    map.get("additionalProperties"),
                    Some(&Value::Bool(false)),
                    "object schema must close additional properties: {map:?}"
                );
                let required: Vec<&str> = map
                    .get("required")
                    .and_then(Value::as_array)
                    .expect("object schema lists required")
                    .iter()
                    .map(|v| v.as_str().expect("required entries are strings"))
                    .collect();
                if let Some(Value::Object(properties)) = map.get("properties") {
                    for key in properties.keys() {
                        assert!(required.contains(&key.as_str()), "required must list {key}");
                    }
                }
            }
            if let Some(Value::String(reference)) = map.get("$ref") {
                assert!(
                    reference.starts_with("#/$defs/") || !reference.starts_with('#'),
                    "local refs rewritten to $defs, got {reference}"
                );
            }
            assert!(
                map.get("format").is_none(),
                "format dropped for the strict subset"
            );
            for value in map.values() {
                assert_strict_object(value, objects);
            }
        }
        Value::Array(items) => {
            for item in items {
                assert_strict_object(item, objects);
            }
        }
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
    }
}

#[tokio::test]
async fn direct_pre_call_token_ceiling_zero_http() {
    // Cap with tiny token ceiling: prompt estimate alone exceeds it => reject
    // before any HTTP request is made.
    let stub = StubServer::start(Arc::new(|_req| {
        StubResponse::json(200, completion_json(REVIEW_TEXT))
    }));
    let config = OpenAiCompatibleConfig::new(SecretString::new(FAKE_KEY), "gpt-4o-mini")
        .with_base_url(format!("{}/v1", stub.base_url))
        .with_timeout(Duration::from_secs(5))
        .with_cost_cap(CostCap {
            max_cost_usd: 10.0,
            max_calls: 10,
            max_total_tokens: Some(1),
            max_output_bytes: 2_000_000,
        });
    let provider = OpenAiCompatibleProvider::new(config).expect("provider builds");
    let error = provider
        .generate_review(request())
        .await
        .expect_err("pre-call token ceiling must reject");
    assert!(
        matches!(error, ProviderError::InvalidResponse { .. }),
        "got {error:?}"
    );
    let msg = format!("{error}");
    assert!(msg.contains("token ceiling"), "reason names ceiling: {msg}");
    assert_eq!(error.exit_code(), 3);
    assert_no_key_leak(&error);
    assert_eq!(
        stub.recorded().len(),
        0,
        "no HTTP request must be made on pre-call cap reject"
    );
}

#[tokio::test]
async fn direct_cost_cap_abort_before_second_call() {
    // Usage reported as 1000/1000 tokens on gpt-4o-mini => $0.00075 per call.
    // Cap $0.0010 allows first call but second pre-call sees remaining < estimate.
    let body = json!({
        "id": "chatcmpl-fake",
        "object": "chat.completion",
        "model": "gpt-4o-mini",
        "choices": [{
            "index": 0,
            "message": {"role": "assistant", "content": REVIEW_TEXT},
            "finish_reason": "stop",
        }],
        "usage": {"prompt_tokens": 1000, "completion_tokens": 1000, "total_tokens": 2000},
    })
    .to_string();
    let stub = StubServer::start(Arc::new(move |_req| StubResponse::json(200, body.clone())));
    let config = OpenAiCompatibleConfig::new(SecretString::new(FAKE_KEY), "gpt-4o-mini")
        .with_base_url(format!("{}/v1", stub.base_url))
        .with_timeout(Duration::from_secs(5))
        .with_cost_cap(CostCap {
            max_cost_usd: 0.0010,
            max_calls: 10,
            max_total_tokens: None,
            max_output_bytes: 4096,
        });
    let provider = OpenAiCompatibleProvider::new(config).expect("provider builds");
    let req = ReviewRequest {
        model_id: "gpt-4o-mini".to_owned(),
        prompt: "Review this change and reply with the review JSON.".to_owned(),
    };

    let ok = provider
        .generate_review(req.clone())
        .await
        .expect("first call under cap");
    assert_eq!(ok.provider_id, "openai-compatible");

    let err = provider
        .generate_review(req)
        .await
        .expect_err("second call must be blocked by cost cap");
    assert!(
        matches!(err, ProviderError::InvalidResponse { .. }),
        "got {err:?}"
    );
    let msg = format!("{err}");
    assert!(msg.contains("cost cap"), "reason names cost cap: {msg}");
    assert_eq!(err.exit_code(), 3);
    assert_eq!(
        stub.recorded().len(),
        1,
        "only the first call reached HTTP; second aborted before dispatch"
    );
}

#[tokio::test]
async fn direct_missing_usage_with_cap_fails_closed() {
    // Response has no usage field but cap is active => fail closed (exit 3).
    let body = json!({
        "id": "chatcmpl-fake",
        "object": "chat.completion",
        "model": "gpt-4o-mini",
        "choices": [{
            "index": 0,
            "message": {"role": "assistant", "content": REVIEW_TEXT},
            "finish_reason": "stop",
        }]
    })
    .to_string();
    let stub = StubServer::start(Arc::new(move |_req| StubResponse::json(200, body.clone())));
    let config = OpenAiCompatibleConfig::new(SecretString::new(FAKE_KEY), "gpt-4o-mini")
        .with_base_url(format!("{}/v1", stub.base_url))
        .with_timeout(Duration::from_secs(5))
        .with_cost_cap(CostCap {
            max_cost_usd: 1.0,
            max_calls: 10,
            max_total_tokens: None,
            max_output_bytes: 4096,
        });
    let provider = OpenAiCompatibleProvider::new(config).expect("provider builds");
    let req = ReviewRequest {
        model_id: "gpt-4o-mini".to_owned(),
        prompt: "Review this change and reply with the review JSON.".to_owned(),
    };
    let err = provider
        .generate_review(req)
        .await
        .expect_err("missing usage with cap must fail closed");
    assert!(
        matches!(err, ProviderError::InvalidResponse { .. }),
        "got {err:?}"
    );
    let msg = format!("{err}");
    assert!(
        msg.contains("missing usage"),
        "reason names missing usage: {msg}"
    );
    assert_eq!(err.exit_code(), 3);
    assert_no_key_leak(&err);
    assert_eq!(
        stub.recorded().len(),
        1,
        "request was made but response rejected fail-closed"
    );
}

#[tokio::test]
async fn direct_unknown_model_with_active_cap_rejected_pre_call() {
    let stub = StubServer::start(Arc::new(|_req| {
        StubResponse::json(200, completion_json(REVIEW_TEXT))
    }));
    let config = OpenAiCompatibleConfig::new(SecretString::new(FAKE_KEY), "unknown-model-x")
        .with_base_url(format!("{}/v1", stub.base_url))
        .with_timeout(Duration::from_secs(5))
        .with_cost_cap(CostCap {
            max_cost_usd: 1.0,
            max_calls: 10,
            max_total_tokens: None,
            max_output_bytes: 4096,
        });
    let provider = OpenAiCompatibleProvider::new(config).expect("provider builds");
    let err = provider
        .generate_review(request())
        .await
        .expect_err("unknown model with active cap must be rejected");
    assert!(
        matches!(err, ProviderError::InvalidResponse { .. }),
        "got {err:?}"
    );
    let msg = format!("{err}");
    assert!(
        msg.contains("unknown model pricing"),
        "reason names unknown model: {msg}"
    );
    assert_eq!(err.exit_code(), 3);
    assert_eq!(
        stub.recorded().len(),
        0,
        "no HTTP request when model pricing unknown and cap active"
    );
}
