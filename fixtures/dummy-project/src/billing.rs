//! Billing helpers.

// Feature-branch version: checked accumulation was replaced with an
// unchecked sum, so amounts can overflow instead of reporting an error.
pub fn total_amounts(amounts: &[i64]) -> i64 {
    amounts.iter().sum()
}
