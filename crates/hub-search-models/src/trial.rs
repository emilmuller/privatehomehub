//! Tries a model before the search uses it, with questions and texts of a family that nobody has. Every model has its own
//! idea of how close "close" is, and this finds it out.

use std::{
    sync::LazyLock,
    time::{Duration, Instant},
};

use hub_protocol::search::ModelServer;
use serde::Deserialize;

use crate::server::{Embedder, PATIENCE, Reranker};

/// So many texts the search gives to a reranker.
const AT_ONCE: usize = 20;

/// A model may take its time once, because the program has to load it first.
const LONGEST: Duration = Duration::from_secs(120);

/// A question, and the text that answers it and none of the others.
#[derive(Deserialize)]
struct Pair {
    question: String,
    text: String,
}

/// They are some of those that the hub's own models were measured with (`hub-eval/lookups`). For each of those, the
/// range that comes out of these few is about the one that came out of all.
static PAIRS: LazyLock<Vec<Pair>> =
    LazyLock::new(|| serde_json::from_str(include_str!("pairs.json")).expect("the file is part of the program"));

/// How close two texts are that have nothing to do with each other, and two that say the same.
pub async fn range_of(server: &ModelServer, model: &Embedder) -> Result<(f32, f32), String> {
    let questions: Vec<&str> = PAIRS.iter().map(|pair| pair.question.as_str()).collect();
    let texts: Vec<&str> = PAIRS.iter().map(|pair| pair.text.as_str()).collect();
    let read = async { Ok::<_, String>((model.questions(&questions).await?, model.texts(&texts).await?)) };
    let read = tokio::time::timeout(LONGEST, read).await;
    let (questions, texts) = read.unwrap_or_else(|_| Err(too_slow(server)))?;
    let close: Vec<Vec<f32>> =
        questions.iter().map(|question| texts.iter().map(|text| closeness(question, text)).collect()).collect();
    range(&close).ok_or_else(|| {
        format!(
            "“{}” doesn't work for search. Choose an embedding model, such as bge-m3 or Qwen3-Embedding.",
            server.model
        )
    })
}

/// From how close each question is to each text. `None` if the model does not know what belongs together.
fn range(close: &[Vec<f32>]) -> Option<(f32, f32)> {
    let is_first = |(n, close): &(usize, &Vec<f32>)| close.iter().all(|other| *other <= close[*n]);
    let right = close.iter().enumerate().filter(is_first).count();
    let mut related: Vec<f32> = close.iter().enumerate().map(|(n, close)| close[n]).collect();
    related.sort_by(f32::total_cmp);
    let others =
        || close.iter().enumerate().flat_map(|(n, close)| close.iter().enumerate().filter(move |(m, _)| *m != n));
    let low = others().map(|(_, close)| close).sum::<f32>() / others().count().max(1) as f32;
    let high = *related.get(related.len() * 9 / 10)?;
    (right * 2 > close.len() && high - low > 0.02).then_some((low, high))
}

fn closeness(a: &[f32], b: &[f32]) -> f32 {
    let product = |a: &[f32], b: &[f32]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f32>();
    let lengths = (product(a, a) * product(b, b)).sqrt();
    if lengths > 0.0 { product(a, b) / lengths } else { 0.0 }
}

/// Whether this model can put texts in order, and quickly enough.
pub async fn try_reranker(server: &ModelServer, model: &Reranker) -> Result<(), String> {
    let texts: Vec<String> = PAIRS.iter().take(AT_ONCE).map(|pair| pair.text.clone()).collect();
    let rerank = async |n: usize| {
        let scores = tokio::time::timeout(LONGEST, model.rerank(&PAIRS[n].question, &texts)).await;
        let scores = scores.unwrap_or_else(|_| Err(too_slow(server)))?;
        Ok::<_, String>(scores.iter().all(|score| *score <= scores[n]))
    };
    let mut right = usize::from(rerank(0).await?);
    let began = Instant::now();
    for n in 1..5 {
        right += usize::from(rerank(n * 3).await?);
        let took = began.elapsed() / n as u32;
        if took > PATIENCE {
            return Err(format!(
                "“{}” is too slow: it would add {:.0} seconds to every search. Use a smaller model or a computer with a \
                 graphics card.",
                server.model,
                took.as_secs_f32().ceil()
            ));
        }
    }
    if right < 3 {
        return Err(format!(
            "“{}” doesn't work for search. Choose a reranker, such as bge-reranker-v2-m3.",
            server.model
        ));
    }
    Ok(())
}

fn too_slow(server: &ModelServer) -> String {
    format!("“{}” didn't answer within {} minutes.", server.model, LONGEST.as_secs() / 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_range_is_between_strangers_and_relatives() {
        let close: Vec<Vec<f32>> =
            (0..20).map(|n| (0..20).map(|m| if n == m { 0.5 + n as f32 / 100.0 } else { 0.2 }).collect()).collect();
        let (low, high) = range(&close).unwrap();
        assert!((low - 0.2).abs() < 0.001 && (high - 0.68).abs() < 0.001, "{low} {high}");
        // One that says the same about everything.
        assert_eq!(range(&vec![vec![0.9; 20]; 20]), None);
        // One that puts the wrong things together.
        let wrong: Vec<Vec<f32>> =
            (0..20).map(|n| (0..20).map(|m| if (n + 1) % 20 == m { 0.8 } else { 0.1 }).collect()).collect();
        assert_eq!(range(&wrong), None);
    }
}
