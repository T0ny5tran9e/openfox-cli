//! Todo 9 bounded-wrapper tests with a fake provider (no network, no
//! subprocess): timeout, output cap, secret sanitization/redaction.

use std::time::Duration;

use openfox_agent::{
    BoundedExecution, ProviderCapabilities, ProviderError, ProviderResponse, ReviewProvider,
    ReviewRequest, SecretString, TokenUsage, run_bounded, should_fallback_on,
};

/// Fake provider whose behavior is chosen per test.
struct Fake {
    behavior: FakeBehavior,
}

enum FakeBehavior {
    Respond {
        text: String,
        diagnostics: Vec<String>,
    },
    Sleep(Duration),
    Fail(ProviderError),
}

#[async_trait::async_trait]
impl ReviewProvider for Fake {
    fn id(&self) -> &'static str {
        "fake"
    }

    async fn capabilities(&self) -> Result<ProviderCapabilities, ProviderError> {
        Ok(ProviderCapabilities {
            structured_output: true,
            streaming: false,
            max_context_tokens: Some(128_000),
            max_output_tokens: Some(4_096),
        })
    }

    async fn generate_review(
        &self,
        _request: ReviewRequest,
    ) -> Result<ProviderResponse, ProviderError> {
        match &self.behavior {
            FakeBehavior::Respond { text, diagnostics } => Ok(ProviderResponse {
                text: text.clone(),
                // Deliberately empty: the wrapper must stamp provider.id().
                provider_id: String::new(),
                model_id: Some("fake-model".to_owned()),
                duration: Duration::ZERO,
                token_usage: Some(TokenUsage {
                    prompt_tokens: 10,
                    completion_tokens: 5,
                    total_tokens: 15,
                }),
                subprocess_exit: None,
                diagnostics: diagnostics.clone(),
            }),
            FakeBehavior::Sleep(duration) => {
                tokio::time::sleep(*duration).await;
                Ok(ProviderResponse {
                    text: "too late".to_owned(),
                    provider_id: "fake".to_owned(),
                    model_id: None,
                    duration: Duration::ZERO,
                    token_usage: None,
                    subprocess_exit: None,
                    diagnostics: Vec::new(),
                })
            }
            FakeBehavior::Fail(error) => Err(error.clone()),
        }
    }
}

fn request() -> ReviewRequest {
    ReviewRequest {
        model_id: "fake-model".to_owned(),
        prompt: "review this".to_owned(),
    }
}

#[tokio::test]
async fn timeout_enforced() {
    let fake = Fake {
        behavior: FakeBehavior::Sleep(Duration::from_millis(200)),
    };
    let bounds = BoundedExecution::new(Duration::from_millis(20), 1_000_000);
    let err = fake
        .generate_review_bounded(request(), &bounds)
        .await
        .expect_err("20ms bound must cut off a 200ms provider");
    assert!(
        matches!(err, ProviderError::Timeout { .. }),
        "expected Timeout variant, got: {err:?}"
    );
    assert_eq!(err.exit_code(), 3, "§14.2 provider-failure class");
}

#[tokio::test]
async fn max_output_bytes_enforced() {
    let fake = Fake {
        behavior: FakeBehavior::Respond {
            text: "x".repeat(100),
            diagnostics: Vec::new(),
        },
    };
    let bounds = BoundedExecution::new(Duration::from_secs(5), 10);
    let err = run_bounded(&fake, request(), &bounds)
        .await
        .expect_err("100 bytes over a 10-byte cap must fail");
    assert!(
        matches!(
            err,
            ProviderError::OutputTooLarge {
                limit_bytes: 10,
                observed_bytes: 100
            }
        ),
        "expected OutputTooLarge(limit=10, observed=100), got: {err:?}"
    );
}

#[tokio::test]
async fn bounded_happy_path_stamps_provider_and_caps() {
    let fake = Fake {
        behavior: FakeBehavior::Respond {
            text: "review text".to_owned(),
            diagnostics: vec!["ok".to_owned()],
        },
    };
    let bounds = BoundedExecution::new(Duration::from_secs(5), 1_000);
    let response = fake
        .generate_review_bounded(request(), &bounds)
        .await
        .expect("within bounds");
    assert_eq!(response.provider_id, "fake", "wrapper stamps provider.id()");
    assert_eq!(response.model_id.as_deref(), Some("fake-model"));
    assert_eq!(response.text, "review text");
    assert_eq!(
        response.token_usage,
        Some(TokenUsage {
            prompt_tokens: 10,
            completion_tokens: 5,
            total_tokens: 15
        })
    );
    assert!(
        response.duration <= Duration::from_secs(5),
        "wrapper-measured duration within bound"
    );
    let caps = fake.capabilities().await.expect("capabilities");
    assert!(caps.structured_output);
    assert_eq!(caps.max_context_tokens, Some(128_000));
}

#[tokio::test]
async fn secret_sanitized_in_diagnostics() {
    const PLANTED: &str = "sk-fake-secret-123";
    let fake = Fake {
        behavior: FakeBehavior::Respond {
            text: "review".to_owned(),
            diagnostics: vec![format!("upstream echoed key {PLANTED} twice {PLANTED}")],
        },
    };
    let mut bounds = BoundedExecution::new(Duration::from_secs(5), 1_000);
    bounds.secrets = vec![SecretString::new(PLANTED)];
    let response = run_bounded(&fake, request(), &bounds)
        .await
        .expect("sanitized success");
    let joined = response.diagnostics.join("\n");
    assert!(
        !joined.contains(PLANTED),
        "secret stripped from diagnostics: {joined}"
    );
    assert!(joined.contains("[REDACTED]"), "redaction marked: {joined}");
}

#[tokio::test]
async fn secret_sanitized_in_errors() {
    const PLANTED: &str = "sk-fake-secret-456";
    let fake = Fake {
        behavior: FakeBehavior::Fail(ProviderError::InvalidResponse {
            reason: format!("bad response mentioning {PLANTED}"),
        }),
    };
    let mut bounds = BoundedExecution::new(Duration::from_secs(5), 1_000);
    bounds.secrets = vec![SecretString::new(PLANTED)];
    let err = run_bounded(&fake, request(), &bounds)
        .await
        .expect_err("provider failure");
    assert!(
        !err.to_string().contains(PLANTED),
        "secret stripped from error: {err}"
    );
    assert!(
        err.to_string().contains("[REDACTED]"),
        "redaction marked: {err}"
    );
}

#[test]
fn secret_debug_redacted() {
    let secret = SecretString::new("sk-fake-secret-789");
    let debug = format!("{secret:?}");
    let display = format!("{secret}");
    assert!(
        !debug.contains("sk-fake-secret-789"),
        "Debug leaks: {debug}"
    );
    assert!(
        !display.contains("sk-fake-secret-789"),
        "Display leaks: {display}"
    );
    assert!(debug.contains("REDACTED"));
    assert_eq!(display, "[REDACTED]");
}

#[test]
fn auth_error_never_falls_back() {
    assert!(!should_fallback_on(&ProviderError::Authentication));
    assert!(should_fallback_on(&ProviderError::Timeout {
        timeout: Duration::from_secs(1)
    }));
}
