use std::cmp::Ordering;

/// Candidate chunk vector paired with its stable identifier for ranking.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Candidate<'a> {
    pub stable_chunk_id: &'a str,
    pub vector: &'a [f32],
}

/// Ranked candidate result with its cosine similarity score.
#[derive(Debug, Clone, PartialEq)]
pub struct Scored {
    pub stable_chunk_id: String,
    pub score: f64,
}

/// Computes exact `f64` cosine similarity between two equal-length non-zero finite vectors.
///
/// Scales each vector by its maximum absolute component before squaring to remain stable
/// across tiny (`1e-30`) and huge (`1e30`) magnitudes, and clamps the result to `[-1.0, 1.0]`.
pub fn cosine_similarity(a: &[f32], b: &[f32]) -> Option<f64> {
    if a.is_empty() || a.len() != b.len() {
        return None;
    }

    let mut max_a = 0.0_f64;
    let mut max_b = 0.0_f64;
    for (&xa, &xb) in a.iter().zip(b.iter()) {
        let xa = f64::from(xa);
        let xb = f64::from(xb);
        if !xa.is_finite() || !xb.is_finite() {
            return None;
        }
        max_a = max_a.max(xa.abs());
        max_b = max_b.max(xb.abs());
    }

    if max_a == 0.0 || max_b == 0.0 {
        return None;
    }

    let mut dot = 0.0_f64;
    let mut norm_a = 0.0_f64;
    let mut norm_b = 0.0_f64;
    for (&xa, &xb) in a.iter().zip(b.iter()) {
        let sa = f64::from(xa) / max_a;
        let sb = f64::from(xb) / max_b;
        dot += sa * sb;
        norm_a += sa * sa;
        norm_b += sb * sb;
    }

    let denom = norm_a.sqrt() * norm_b.sqrt();
    if denom == 0.0 || !denom.is_finite() {
        return None;
    }

    Some((dot / denom).clamp(-1.0, 1.0))
}

/// Ranks candidates against `query` by descending cosine similarity, then `stable_chunk_id` ascending.
pub fn rank<'a>(
    query: &[f32],
    candidates: impl IntoIterator<Item = Candidate<'a>>,
    top_k: usize,
    threshold: Option<f64>,
) -> Vec<Scored> {
    if top_k == 0 {
        return Vec::new();
    }

    let mut scored: Vec<Scored> = candidates
        .into_iter()
        .filter_map(|candidate| {
            let score = cosine_similarity(query, candidate.vector)?;
            if threshold.is_some_and(|min_score| score < min_score) {
                return None;
            }
            Some(Scored {
                stable_chunk_id: candidate.stable_chunk_id.to_owned(),
                score,
            })
        })
        .collect();

    scored.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(Ordering::Equal)
            .then_with(|| a.stable_chunk_id.cmp(&b.stable_chunk_id))
    });
    scored.truncate(top_k);
    scored
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::{Candidate, Scored, cosine_similarity, rank};

    fn finite_non_zero_vec(
        len: usize,
        range: std::ops::RangeInclusive<f32>,
    ) -> impl Strategy<Value = Vec<f32>> {
        prop::collection::vec(range, len..=len)
            .prop_filter("non-zero vector", |v| v.iter().any(|&x| x != 0.0))
    }

    #[test]
    fn rejects_empty_mismatch_zero_and_non_finite() {
        assert_eq!(cosine_similarity(&[], &[]), None);
        assert_eq!(cosine_similarity(&[1.0], &[1.0, 2.0]), None);
        assert_eq!(cosine_similarity(&[0.0, 0.0], &[1.0, 2.0]), None);
        assert_eq!(cosine_similarity(&[1.0, 2.0], &[0.0, -0.0]), None);
        assert_eq!(cosine_similarity(&[f32::NAN, 1.0], &[1.0, 1.0]), None);
        assert_eq!(cosine_similarity(&[1.0, 1.0], &[1.0, f32::INFINITY]), None);
        assert_eq!(
            cosine_similarity(&[1.0, f32::NEG_INFINITY], &[1.0, 1.0]),
            None
        );
    }

    #[test]
    fn stable_for_tiny_and_huge_magnitudes() {
        let tiny_a = [1e-30_f32, 2e-30_f32, -3e-30_f32];
        let tiny_b = [2e-30_f32, 4e-30_f32, -6e-30_f32];
        let tiny_score = cosine_similarity(&tiny_a, &tiny_b).expect("tiny score");
        assert!((tiny_score - 1.0).abs() < 1e-12, "tiny_score={tiny_score}");

        let huge_a = [1e30_f32, -2e30_f32, 3e30_f32];
        let huge_b = [-1e30_f32, 2e30_f32, -3e30_f32];
        let huge_score = cosine_similarity(&huge_a, &huge_b).expect("huge score");
        assert!((huge_score + 1.0).abs() < 1e-12, "huge_score={huge_score}");

        let mixed = cosine_similarity(&tiny_a, &huge_a).expect("mixed scale score");
        let expected = (1.0_f64 - 4.0 - 9.0) / 14.0;
        assert!((mixed - expected).abs() < 1e-6, "mixed={mixed}");
    }

    #[test]
    fn rank_handles_tie_break_threshold_top_k_and_zero_vectors() {
        let query = [1.0_f32, 0.0];
        let candidates = [
            Candidate {
                stable_chunk_id: "c_zero",
                vector: &[0.0, 0.0],
            },
            Candidate {
                stable_chunk_id: "c_mismatch",
                vector: &[1.0],
            },
            Candidate {
                stable_chunk_id: "chunk_b",
                vector: &[0.6, 0.8],
            },
            Candidate {
                stable_chunk_id: "chunk_a",
                vector: &[0.6, 0.8],
            },
            Candidate {
                stable_chunk_id: "chunk_best",
                vector: &[1.0, 0.0],
            },
            Candidate {
                stable_chunk_id: "chunk_low",
                vector: &[0.0, 1.0],
            },
        ];

        let ranked = rank(&query, candidates, 2, Some(0.5));
        assert_eq!(
            ranked,
            vec![
                Scored {
                    stable_chunk_id: "chunk_best".to_owned(),
                    score: 1.0,
                },
                Scored {
                    stable_chunk_id: "chunk_a".to_owned(),
                    score: cosine_similarity(&query, &[0.6, 0.8]).expect("score"),
                },
            ]
        );

        let all_above_zero = rank(&query, candidates, 10, Some(0.5));
        let ids: Vec<&str> = all_above_zero
            .iter()
            .map(|s| s.stable_chunk_id.as_str())
            .collect();
        assert_eq!(ids, vec!["chunk_best", "chunk_a", "chunk_b"]);

        assert!(rank(&query, candidates, 0, None).is_empty());
    }

    proptest! {
        #[test]
        fn cosine_properties(
            (a, b, scale) in (1usize..32).prop_flat_map(|len| {
                (
                    finite_non_zero_vec(len, -1e6_f32..=1e6_f32),
                    finite_non_zero_vec(len, -1e6_f32..=1e6_f32),
                    1e-6_f32..=1e6_f32,
                )
            })
        ) {
            let ab = cosine_similarity(&a, &b).expect("ab finite non-zero");
            let ba = cosine_similarity(&b, &a).expect("ba finite non-zero");
            prop_assert_eq!(ab, ba);
            prop_assert!((-1.0..=1.0).contains(&ab), "out of bounds: {ab}");

            let self_sim = cosine_similarity(&a, &a).expect("self_sim");
            prop_assert!((self_sim - 1.0).abs() < 1e-9, "self_sim={self_sim}");

            let scaled_a: Vec<f32> = a.iter().map(|&x| x * scale).collect();
            if scaled_a.iter().any(|&x| x != 0.0) && scaled_a.iter().all(|x| x.is_finite()) {
                let scaled_sim = cosine_similarity(&scaled_a, &b).expect("scaled_sim");
                prop_assert!(
                    (ab - scaled_sim).abs() < 1e-5,
                    "scale invariance drift: ab={ab}, scaled={scaled_sim}"
                );
            }
        }
    }
}
