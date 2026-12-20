//! Billing helpers.

// Baseline (pre-change) version, kept for reference only. This file lives
// outside `src/` and is never compiled.
pub fn total_amounts(amounts: &[i64]) -> Option<i64> {
    amounts
        .iter()
        .try_fold(0i64, |acc, amount| acc.checked_add(*amount))
}
