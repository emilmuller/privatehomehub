//! Tries a model on another computer before the search uses it, with questions and texts of a family that nobody has.

use std::time::{Duration, Instant};

use hub_protocol::search::ModelServer;
use hub_search::{Center, PAIRS};

use crate::server::{Embedder, PATIENCE, Reranker};

/// So many texts the search gives to a reranker.
const AT_ONCE: usize = 20;

/// A model may take its time once, because the program has to load it first.
const LONGEST: Duration = Duration::from_secs(120);

/// Where a model on another computer sees the middle of everything, see [`Center`].
pub async fn center_of(server: &ModelServer, model: &Embedder) -> Result<Center, String> {
    let questions: Vec<&str> = PAIRS.iter().map(|pair| pair.question.as_str()).collect();
    let texts: Vec<&str> = PAIRS.iter().map(|pair| pair.text.as_str()).collect();
    let read = async { Ok::<_, String>((model.questions(&questions).await?, model.texts(&texts).await?)) };
    let read = tokio::time::timeout(LONGEST, read).await;
    let (questions, texts) = read.unwrap_or_else(|_| Err(too_slow(server)))?;
    Center::of(&questions, &texts).ok_or_else(|| {
        format!(
            "“{}” doesn't work for search. Choose an embedding model, such as bge-m3 or Qwen3-Embedding.",
            server.model
        )
    })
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
