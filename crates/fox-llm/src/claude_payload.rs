//! JSON payload parsing for the Claude Code adapter (Todo 13).
//!
//! The `claude -p --output-format json` payload carries the final
//! assistant text in `result`, plus `subtype`, `is_error`,
//! `total_cost_usd`, and `usage` metadata (Context7
//! `/websites/code_claude`). Cost/usage numbers are non-secret
//! diagnostics; session identifiers and raw stderr are never copied
//! into responses or error reasons.

use std::time::Instant;

use serde_json::Value;

use crate::provider::{ProviderError, ProviderResponse, ReviewRequest, TokenUsage};

const PERMISSION_DENIED_REASON: &str = "permission denied: claude denied a tool call outside the read-only allowlist under --permission-mode dontAsk";
/// Documented denied-tool markers (stderr text and JSON error text).
const PERMISSION_MARKERS: [&str; 3] =
    ["permission denied", "permission_denials", "tool use denied"];

pub(crate) fn permission_denied() -> ProviderError {
    ProviderError::Unavailable {
        reason: PERMISSION_DENIED_REASON.to_owned(),
    }
}

pub(crate) fn looks_like_permission_denial(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    PERMISSION_MARKERS.iter().any(|m| lower.contains(m))
}

pub(crate) fn parse_payload(
    stdout: &[u8],
    request: &ReviewRequest,
    status: i32,
    started: Instant,
) -> Result<ProviderResponse, ProviderError> {
    let payload: Value =
        serde_json::from_slice(stdout).map_err(|_| ProviderError::InvalidResponse {
            reason: "stdout is not a JSON payload; plain-text mode is not accepted".to_owned(),
        })?;
    if !payload.is_object() {
        return Err(ProviderError::InvalidResponse {
            reason: "JSON payload is not an object".to_owned(),
        });
    }
    if payload
        .get("permission_denials")
        .and_then(Value::as_array)
        .is_some_and(|d| !d.is_empty())
    {
        return Err(permission_denied());
    }
    let subtype = payload.get("subtype").and_then(Value::as_str);
    let is_error = payload
        .get("is_error")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if is_error || subtype.is_some_and(|s| s != "success") {
        if looks_like_permission_denial(&error_detail_text(&payload)) {
            return Err(permission_denied());
        }
        if payload
            .get("api_error_status")
            .and_then(Value::as_u64)
            .is_some_and(|c| c == 401 || c == 403)
        {
            return Err(ProviderError::Authentication);
        }
        return Err(ProviderError::Unavailable {
            reason: format!(
                "claude result is an error (subtype={})",
                subtype.unwrap_or("unknown")
            ),
        });
    }
    let text = match payload.get("result") {
        None | Some(Value::Null) => return Err(ProviderError::EmptyResponse),
        Some(Value::String(s)) if s.trim().is_empty() => {
            return Err(ProviderError::EmptyResponse);
        }
        Some(Value::String(s)) => s.clone(),
        Some(_) => {
            return Err(ProviderError::InvalidResponse {
                reason: "result field is not a string".to_owned(),
            });
        }
    };
    let (token_usage, mut diagnostics) = usage_and_diagnostics(&payload);
    if let Some(subtype) = subtype {
        diagnostics.push(format!("claude subtype={subtype}"));
    }
    if let Some(cost) = payload.get("total_cost_usd").and_then(Value::as_f64) {
        diagnostics.push(format!("claude total_cost_usd={cost:.6}"));
    }
    let model_id = if !request.model_id.is_empty() {
        Some(request.model_id.clone())
    } else {
        payload
            .get("modelUsage")
            .and_then(Value::as_object)
            .and_then(|m| m.keys().next().cloned())
            .or_else(|| {
                payload
                    .get("model")
                    .and_then(Value::as_str)
                    .map(ToOwned::to_owned)
            })
    };
    Ok(ProviderResponse {
        text,
        provider_id: "claude-code".to_owned(),
        model_id,
        duration: started.elapsed(),
        token_usage,
        subprocess_exit: Some(status),
        diagnostics,
    })
}

fn error_detail_text(payload: &Value) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(r) = payload.get("result").and_then(Value::as_str) {
        parts.push(r.to_owned());
    }
    if let Some(errors) = payload.get("errors").and_then(Value::as_array) {
        parts.extend(
            errors
                .iter()
                .filter_map(Value::as_str)
                .map(ToOwned::to_owned),
        );
    }
    parts.join(" ")
}

fn usage_and_diagnostics(payload: &Value) -> (Option<TokenUsage>, Vec<String>) {
    let usage = payload.get("usage");
    let get = |k: &str| {
        usage
            .and_then(|u| u.get(k))
            .and_then(Value::as_u64)
            .unwrap_or(0)
    };
    let (input, output) = (get("input_tokens"), get("output_tokens"));
    if input == 0 && output == 0 {
        return (None, Vec::new());
    }
    (
        Some(TokenUsage {
            prompt_tokens: input,
            completion_tokens: output,
            total_tokens: input.saturating_add(output),
        }),
        vec![format!(
            "claude usage input_tokens={input} output_tokens={output}"
        )],
    )
}
