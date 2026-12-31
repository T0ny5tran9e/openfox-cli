//! Reciprocal Rank Fusion (KnowGrapher `search/rrf.ts`, ported).
//! Deterministic: same ranked lists + k => same fused order.

/// Default RRF k constant (verified: 60).
pub const DEFAULT_RRF_K: usize = 60;

/// `1/(rank + k)` contribution for a 0-based rank.
#[must_use]
pub fn rrf_score(rank: usize, k: usize) -> f64 {
    1.0 / (rank as f64 + k as f64)
}

/// A ranked item carrying a stable id and a score.
#[derive(Debug, Clone, PartialEq)]
pub struct RankedItem<T> {
    pub id: String,
    pub item: T,
    pub score: f64,
}

/// Fuse multiple ranked lists by item id using RRF.
///
/// Each inner list is ordered best-first (rank 0 = best). Scores from the
/// same id across lists are summed. Ties break by higher score then stable
/// id (deterministic).
#[must_use]
pub fn fuse_ranked_lists_by_id<T: Clone>(
    ranked_lists: &[Vec<RankedItem<T>>],
    limit: usize,
    k: usize,
) -> Vec<RankedItem<T>> {
    use std::collections::HashMap;

    let mut scores: HashMap<String, (RankedItem<T>, f64)> = HashMap::new();
    for list in ranked_lists {
        for (rank, entry) in list.iter().enumerate() {
            let contribution = rrf_score(rank, k);
            match scores.get_mut(&entry.id) {
                Some((_, score)) => *score += contribution,
                None => {
                    scores.insert(entry.id.clone(), (entry.clone(), contribution));
                }
            }
        }
    }

    let mut out: Vec<RankedItem<T>> = scores
        .into_values()
        .map(|(mut item, score)| {
            item.score = score;
            item
        })
        .collect();
    out.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.id.cmp(&b.id))
    });
    out.truncate(limit);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rrf_score_default_k() {
        let s = rrf_score(0, DEFAULT_RRF_K);
        assert!((s - 1.0 / 60.0).abs() < 1e-12);
        let s1 = rrf_score(1, DEFAULT_RRF_K);
        assert!((s1 - 1.0 / 61.0).abs() < 1e-12);
    }

    #[test]
    fn rrf_golden_fusion() {
        // golden: k=60, two lists, expected order/score
        let a = vec![
            RankedItem {
                id: "a".into(),
                item: "a",
                score: 0.0,
            },
            RankedItem {
                id: "b".into(),
                item: "b",
                score: 0.0,
            },
        ];
        let b = vec![
            RankedItem {
                id: "b".into(),
                item: "b",
                score: 0.0,
            },
            RankedItem {
                id: "c".into(),
                item: "c",
                score: 0.0,
            },
        ];
        let fused = fuse_ranked_lists_by_id(&[a, b], 10, 60);
        let ids: Vec<_> = fused.iter().map(|x| x.id.as_str()).collect();
        assert_eq!(ids, vec!["b", "a", "c"]);
        assert!((fused[0].score - (1.0 / 61.0 + 1.0 / 60.0)).abs() < 1e-12);
        assert!((fused[1].score - (1.0 / 60.0)).abs() < 1e-12);
        assert!((fused[2].score - (1.0 / 61.0)).abs() < 1e-12);
    }

    #[test]
    fn fuse_merges_and_ranks_deterministically() {
        let a = vec![
            RankedItem {
                id: "x".into(),
                item: "x",
                score: 0.0,
            },
            RankedItem {
                id: "y".into(),
                item: "y",
                score: 0.0,
            },
        ];
        let b = vec![
            RankedItem {
                id: "y".into(),
                item: "y",
                score: 0.0,
            },
            RankedItem {
                id: "z".into(),
                item: "z",
                score: 0.0,
            },
        ];
        let fused = fuse_ranked_lists_by_id(&[a, b], 10, 60);
        assert_eq!(fused[0].id, "y"); // appears rank 1 and rank 0
        assert!(fused.iter().any(|i| i.id == "x"));
        assert!(fused.iter().any(|i| i.id == "z"));
        // y score = 1/61 + 1/60
        let y = fused.iter().find(|i| i.id == "y").unwrap();
        let expected = 1.0 / 61.0 + 1.0 / 60.0;
        assert!((y.score - expected).abs() < 1e-12);
    }

    #[test]
    fn fuse_respects_limit() {
        let a = vec![
            RankedItem {
                id: "a".into(),
                item: 1,
                score: 0.0,
            },
            RankedItem {
                id: "b".into(),
                item: 2,
                score: 0.0,
            },
        ];
        let fused = fuse_ranked_lists_by_id(&[a], 1, 60);
        assert_eq!(fused.len(), 1);
        assert_eq!(fused[0].id, "a");
    }
}
