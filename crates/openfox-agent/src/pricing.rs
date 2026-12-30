//! Pinned model pricing table for the direct provider cost cap.
//!
//! Prices are USD per 1M tokens (input/output). This table is
//! intentionally small and explicit: unknown models are NOT guessed.
//! When a USD cap is active and the model is unknown, the call is
//! rejected before dispatch (fail closed, exit 3).

use crate::provider::ProviderError;

/// USD per 1M tokens.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ModelPricing {
    pub input_usd_per_mtok: f64,
    pub output_usd_per_mtok: f64,
}

/// Pinned pricing rows. Values are USD per 1M tokens.
/// Update intentionally when models/costs change; never guess.
const TABLE: &[(&str, ModelPricing)] = &[
    (
        "gpt-4o",
        ModelPricing {
            input_usd_per_mtok: 2.50,
            output_usd_per_mtok: 10.00,
        },
    ),
    (
        "gpt-4o-mini",
        ModelPricing {
            input_usd_per_mtok: 0.15,
            output_usd_per_mtok: 0.60,
        },
    ),
    (
        "gpt-4.1",
        ModelPricing {
            input_usd_per_mtok: 2.00,
            output_usd_per_mtok: 8.00,
        },
    ),
    (
        "gpt-4.1-mini",
        ModelPricing {
            input_usd_per_mtok: 0.40,
            output_usd_per_mtok: 1.60,
        },
    ),
    (
        "gpt-4.1-nano",
        ModelPricing {
            input_usd_per_mtok: 0.10,
            output_usd_per_mtok: 0.40,
        },
    ),
    (
        "o4-mini",
        ModelPricing {
            input_usd_per_mtok: 1.10,
            output_usd_per_mtok: 4.40,
        },
    ),
    (
        "o3-mini",
        ModelPricing {
            input_usd_per_mtok: 1.10,
            output_usd_per_mtok: 4.40,
        },
    ),
];

/// Look up pricing for an exact model id. No fuzzy matching.
pub fn lookup_model_pricing(model: &str) -> Option<ModelPricing> {
    let model = model.trim();
    TABLE
        .iter()
        .find(|(name, _)| *name == model)
        .map(|(_, p)| *p)
}

/// Estimate USD cost for a token count. Returns `None` for unknown model.
pub fn estimate_cost_usd(model: &str, prompt_tokens: u64, completion_tokens: u64) -> Option<f64> {
    let p = lookup_model_pricing(model)?;
    Some(
        (prompt_tokens as f64) * p.input_usd_per_mtok / 1_000_000.0
            + (completion_tokens as f64) * p.output_usd_per_mtok / 1_000_000.0,
    )
}

/// Conservative prompt-token estimate (bytes/4, minimum 1).
pub fn estimate_tokens_from_bytes(bytes: usize) -> u64 {
    ((bytes as u64).saturating_add(3) / 4).max(1)
}

/// Hard pre-call cost/call/ceiling guard.
#[derive(Debug, Clone, PartialEq)]
pub struct CostCap {
    /// Max USD for the whole run (advisory estimate based on pinned table).
    pub max_cost_usd: f64,
    /// Max provider calls allowed for this run.
    pub max_calls: u32,
    /// Max total tokens (prompt + completion) allowed before dispatch (pre-call ceiling).
    /// `None` means no explicit token ceiling beyond cost/output caps.
    pub max_total_tokens: Option<u64>,
    /// Output-byte ceiling used for pre-call worst-case estimate (from bounded wrapper).
    pub max_output_bytes: usize,
}

impl CostCap {
    /// Pre-dispatch check. `calls_so_far` is the number of calls already made.
    /// `spent_usd` is the actual spend recorded so far. `prompt_bytes` is the
    /// request prompt size. Returns `Ok(estimated_prompt_tokens)` or a typed
    /// provider error (exit 3) that MUST prevent the HTTP request.
    pub fn check_pre_call(
        &self,
        model: &str,
        calls_so_far: u32,
        spent_usd: f64,
        prompt_bytes: usize,
    ) -> Result<u64, ProviderError> {
        if calls_so_far >= self.max_calls {
            return Err(ProviderError::InvalidResponse {
                reason: format!(
                    "cost cap: call limit reached ({calls_so_far}/{}) before dispatch",
                    self.max_calls
                ),
            });
        }
        let prompt_tokens = estimate_tokens_from_bytes(prompt_bytes);
        let output_tokens_ceiling = estimate_tokens_from_bytes(self.max_output_bytes);
        let total_estimate = prompt_tokens.saturating_add(output_tokens_ceiling);
        if let Some(max_total) = self.max_total_tokens
            && total_estimate > max_total
        {
            return Err(ProviderError::InvalidResponse {
                reason: format!(
                    "cost cap: pre-call token ceiling exceeded (estimated {total_estimate} > {max_total})"
                ),
            });
        }
        let remaining = self.max_cost_usd - spent_usd;
        if remaining <= 0.0 {
            return Err(ProviderError::InvalidResponse {
                reason: "cost cap: USD budget exhausted before dispatch".to_owned(),
            });
        }
        let Some(estimate) = estimate_cost_usd(model, prompt_tokens, output_tokens_ceiling) else {
            return Err(ProviderError::InvalidResponse {
                reason: format!(
                    "cost cap: unknown model pricing for '{model}' with active USD cap (fail closed)"
                ),
            });
        };
        if estimate > remaining {
            return Err(ProviderError::InvalidResponse {
                reason: format!(
                    "cost cap: pre-call USD estimate {estimate:.6} exceeds remaining budget {remaining:.6}"
                ),
            });
        }
        Ok(prompt_tokens)
    }

    /// Post-call check: missing usage with an active cap is fail closed.
    /// Returns actual USD cost (added to spent).
    pub fn check_post_call(
        &self,
        model: &str,
        prompt_tokens: u64,
        completion_tokens: u64,
    ) -> Result<f64, ProviderError> {
        let Some(cost) = estimate_cost_usd(model, prompt_tokens, completion_tokens) else {
            return Err(ProviderError::InvalidResponse {
                reason: format!(
                    "cost cap: unknown model pricing for '{model}' when recording usage (fail closed)"
                ),
            });
        };
        Ok(cost)
    }
}

/// Resolve the effective max cost USD: `OPENFOX_LLM_MAX_COST_USD` env > configured default.
pub fn resolve_max_cost_usd(env: &dyn Fn(&str) -> Option<String>, config_default: f64) -> f64 {
    env("OPENFOX_LLM_MAX_COST_USD")
        .and_then(|v| v.trim().parse::<f64>().ok())
        .filter(|v| v.is_finite() && *v >= 0.0)
        .unwrap_or(config_default)
}
