//! Puts the best of what was found in order once more, with a model that reads each text together with the question. It
//! understands more than the numbers of an embedding model can say, and takes much longer, so it only sees the first ones.

use std::time::Duration;

use futures::future::BoxFuture;
use hub_search::{Hit, Key};

/// So many are read again.
pub(crate) const BEST: usize = 20;

/// Whoever searches waits no longer than this for a better order.
const PATIENCE: Duration = Duration::from_secs(2);

pub trait Reranker: Send + Sync {
    /// How well each of these texts answers the question. A larger number is better.
    fn score<'a>(&'a self, question: &'a str, texts: &'a [String]) -> BoxFuture<'a, anyhow::Result<Vec<f32>>>;
}

/// The hits with the first ones in a better order, or as they were if the model fails.
pub(crate) async fn reranked(
    reranker: &dyn Reranker,
    question: &str,
    mut hits: Vec<Hit>,
    suggested: &[(usize, Key, f32)],
) -> Vec<Hit> {
    // What somebody saw in a picture is in no text, so those stay where they are.
    let is_seen = |hit: &Hit| suggested.iter().any(|(shelf, key, _)| *shelf == hit.shelf && *key == hit.key);
    let places: Vec<usize> = (0..hits.len().min(BEST)).filter(|place| !is_seen(&hits[*place])).collect();
    if places.len() < 2 {
        return hits;
    }
    let texts: Vec<String> = places.iter().map(|place| hits[*place].whole.clone()).collect();
    let scores = match tokio::time::timeout(PATIENCE, reranker.score(question, &texts)).await {
        Ok(Ok(scores)) if scores.len() == places.len() => scores,
        Ok(Ok(_)) => return hits,
        Ok(Err(error)) => {
            tracing::warn!("The order of the hits stays as it is, because the reranker failed: {error:#}");
            return hits;
        }
        Err(_) => {
            tracing::warn!("The order of the hits stays as it is, because the reranker took too long");
            return hits;
        }
    };
    let mut order: Vec<usize> = (0..places.len()).collect();
    order.sort_by(|a, b| scores[*b].total_cmp(&scores[*a]));
    let before: Vec<Hit> = places.iter().map(|place| hits[*place].clone()).collect();
    for (place, from) in places.iter().zip(order) {
        // Its numbers mean something else with every model, so how good a hit is counts by its place.
        let score = hits[*place].score;
        hits[*place] = Hit { score, ..before[from].clone() };
    }
    hits
}

#[cfg(test)]
mod tests {
    use uuid::Uuid;

    use super::*;

    /// Likes long texts.
    struct Long;

    impl Reranker for Long {
        fn score<'a>(&'a self, _: &'a str, texts: &'a [String]) -> BoxFuture<'a, anyhow::Result<Vec<f32>>> {
            Box::pin(async { Ok(texts.iter().map(|text| text.len() as f32).collect()) })
        }
    }

    struct Broken;

    impl Reranker for Broken {
        fn score<'a>(&'a self, _: &'a str, _: &'a [String]) -> BoxFuture<'a, anyhow::Result<Vec<f32>>> {
            Box::pin(async { anyhow::bail!("nothing answers there") })
        }
    }

    fn hit(n: usize, whole: &str) -> Hit {
        Hit {
            shelf: 0,
            key: Key::new("test", Uuid::from_u128(n as u128)),
            kind: "note".into(),
            title: whole.into(),
            within: String::new(),
            at: None,
            labels: Vec::new(),
            part: Default::default(),
            marks: Vec::new(),
            whole: whole.into(),
            score: 1.0 - n as f32 / 100.0,
            words: 0.0,
            meaning: 0.0,
        }
    }

    #[tokio::test]
    async fn only_the_order_of_texts_changes() {
        let mut hits: Vec<Hit> = ["a", "a picture", "ccc", "bb"].iter().enumerate().map(|(n, t)| hit(n, t)).collect();
        hits.extend((4..30).map(|n| hit(n, "")));
        hits[25] = hit(25, "the longest of all");
        let seen = [(0, hits[1].key.clone(), 0.9)];
        let titles = |hits: &[Hit]| hits.iter().take(4).map(|hit| hit.title.clone()).collect::<Vec<_>>();

        let better = reranked(&Long, "anything", hits.clone(), &seen).await;
        assert_eq!(titles(&better), ["ccc", "a picture", "bb", "a"]);
        assert_eq!(better[25].title, "the longest of all");
        assert!(better.is_sorted_by(|a, b| a.score >= b.score));

        assert_eq!(reranked(&Broken, "anything", hits.clone(), &seen).await, hits);
    }
}
