//! Finds things in earlier conversations and memories, by their words and by their meaning.
//!
//! Both searches give a list, and what is far up in either of them wins. Without a model for embeddings only the words
//! count.

use std::{collections::HashMap, hash::Hash};

use hub_protocol::ai::Found;
use jiff_sqlx::Timestamp as SqlTimestamp;
use sqlx::FromRow;
use uuid::Uuid;

use crate::account::Account;

/// How many candidates each search contributes.
const CANDIDATES: i64 = 100;

/// Roughly a paragraph or two. Longer texts blur what they are about.
const PIECE: usize = 1500;

#[derive(Debug, Clone, FromRow)]
pub struct FoundMemory {
    pub id: Uuid,
    pub text: String,
    pub private: bool,
}

/// Searches what was said in all conversations of the account.
pub async fn conversations(account: &Account, query: &str, limit: usize) -> sqlx::Result<Vec<Found>> {
    let pool = &account.books.pool;
    let words: Vec<(Uuid, String)> = sqlx::query_as(
        "select id, ts_headline('simple', left(text, 200000), q, 'StartSel=\"\", StopSel=\"\", MaxWords=90, MinWords=40, MaxFragments=2')
         from entries, to_tsquery('simple', $1) q where search @@ q order by ts_rank_cd(search, q) desc, id desc limit $2",
    )
    .bind(any_word(query))
    .bind(CANDIDATES)
    .fetch_all(pool)
    .await?;
    let meaning = by_meaning(account, query, "entry_id").await?;
    let texts: HashMap<_, _> = meaning.iter().chain(&words).cloned().collect();
    let best = merge([words, meaning].map(|list| list.into_iter().map(|(id, _)| id).collect()), limit);

    let rows: Vec<(Uuid, Uuid, String, SqlTimestamp)> = sqlx::query_as(
        "select e.id, c.id, c.title, e.created_at from entries e join conversations c on c.id = e.conversation_id
         where e.id = any($1)",
    )
    .bind(&best)
    .fetch_all(pool)
    .await?;
    let mut found: Vec<_> = rows
        .into_iter()
        .map(|(entry, conversation, title, at)| Found {
            conversation,
            title,
            entry,
            text: texts.get(&entry).cloned().unwrap_or_default(),
            created_at: at.to_jiff(),
        })
        .collect();
    found.sort_by_key(|found| best.iter().position(|id| *id == found.entry));
    Ok(found)
}

pub async fn memories(account: &Account, query: &str, limit: usize) -> sqlx::Result<Vec<FoundMemory>> {
    let pool = &account.books.pool;
    let words: Vec<Uuid> = sqlx::query_scalar(
        "select id from memories, to_tsquery('simple', $1) q where search @@ q
         order by ts_rank_cd(search, q) desc, id desc limit $2",
    )
    .bind(any_word(query))
    .bind(CANDIDATES)
    .fetch_all(pool)
    .await?;
    let meaning = by_meaning(account, query, "memory_id").await?.into_iter().map(|(id, _)| id).collect();
    let best = merge([words, meaning], limit);
    let mut found: Vec<FoundMemory> =
        sqlx::query_as("select id, text, private from memories where id = any($1)").bind(&best).fetch_all(pool).await?;
    found.sort_by_key(|memory| best.iter().position(|id| *id == memory.id));
    Ok(found)
}

/// Entries or memories whose meaning is close, best first, each with the piece of text that fits best.
async fn by_meaning(account: &Account, query: &str, owner: &'static str) -> sqlx::Result<Vec<(Uuid, String)>> {
    let Some((endpoint, model)) = account.hub.settings.embeddings() else { return Ok(vec![]) };
    let query = match account.hub.ai.embed(&endpoint, &model, &[query.to_owned()]).await {
        Ok(vectors) => vectors.into_iter().next().unwrap_or_default(),
        // Finding only the words is better than finding nothing.
        Err(error) => {
            tracing::warn!("Searching by meaning does not work right now: {error}");
            return Ok(vec![]);
        }
    };
    let statement = format!(
        "select {owner}, text, vector from vectors where {owner} is not null and model = $1 and length(signs) = $2
         order by bit_count(signs # $3::text::bit varying) limit $4"
    );
    let rows: Vec<(Uuid, String, Vec<f32>)> = sqlx::query_as(sqlx::AssertSqlSafe(statement))
        .bind(&model)
        .bind(query.len() as i32)
        .bind(signs(&query))
        .bind(CANDIDATES * 2)
        .fetch_all(&account.books.pool)
        .await?;
    let mut scored: Vec<_> =
        rows.into_iter().map(|(id, text, vector)| (closeness(&query, &vector), id, text)).collect();
    scored.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut best: Vec<(Uuid, String)> = Vec::new();
    for (_, id, text) in scored {
        if !best.iter().any(|(known, _)| *known == id) {
            best.push((id, text));
        }
    }
    Ok(best)
}

/// Turns new texts into vectors. Returns whether there is more to do.
pub async fn index_some(account: &Account) -> anyhow::Result<bool> {
    const AT_ONCE: i64 = 16;
    let Some((endpoint, model)) = account.hub.settings.embeddings() else { return Ok(false) };
    let pool = &account.books.pool;
    let todo: Vec<(Option<Uuid>, Option<Uuid>, String)> = sqlx::query_as(
        "(select id, null::uuid, text from entries e where text <> ''
            and not exists (select from vectors v where v.entry_id = e.id and v.model = $1) order by id desc limit $2)
         union all
         (select null::uuid, id, text from memories m
            where not exists (select from vectors v where v.memory_id = m.id and v.model = $1) limit $2)",
    )
    .bind(&model)
    .bind(AT_ONCE)
    .fetch_all(pool)
    .await?;
    for (entry, memory, text) in &todo {
        // Nobody searches for the end of a very long text they pasted.
        let pieces: Vec<String> = pieces(text).into_iter().take(40).collect();
        let mut vectors = Vec::new();
        for some in pieces.chunks(8) {
            vectors.extend(account.hub.ai.embed(&endpoint, &model, some).await?);
        }
        let mut tx = pool.begin().await?;
        for (position, (piece, vector)) in pieces.iter().zip(&vectors).enumerate() {
            sqlx::query(
                "insert into vectors (entry_id, memory_id, position, model, text, signs, vector)
                 values ($1, $2, $3, $4, $5, $6::text::bit varying, $7) on conflict do nothing",
            )
            .bind(entry)
            .bind(memory)
            .bind(position as i32)
            .bind(&model)
            .bind(piece)
            .bind(signs(vector))
            .bind(vector)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
    }
    Ok(!todo.is_empty())
}

/// Finds texts with any of the words, also when they go on, as in `calendar` and `calendars`.
fn any_word(query: &str) -> String {
    let words = query.split(|c: char| !c.is_alphanumeric()).filter(|word| !word.is_empty());
    words.take(40).map(|word| format!("{word}:*")).collect::<Vec<_>>().join(" | ")
}

/// Reciprocal rank fusion: a place far up in one list counts more than places further down in several.
fn merge<T: Eq + Hash + Copy>(lists: [Vec<T>; 2], limit: usize) -> Vec<T> {
    let mut scores: HashMap<T, f64> = HashMap::new();
    let mut order = Vec::new();
    for list in lists {
        for (place, item) in list.into_iter().enumerate() {
            let score = scores.entry(item).or_insert_with(|| {
                order.push(item);
                0.0
            });
            *score += 1.0 / (60.0 + place as f64);
        }
    }
    order.sort_by(|a, b| scores[b].total_cmp(&scores[a]));
    order.truncate(limit);
    order
}

fn signs(vector: &[f32]) -> String {
    vector.iter().map(|number| if *number > 0.0 { '1' } else { '0' }).collect()
}

fn closeness(a: &[f32], b: &[f32]) -> f32 {
    let product = |a: &[f32], b: &[f32]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f32>();
    product(a, b) / (product(a, a) * product(b, b)).sqrt().max(f32::MIN_POSITIVE)
}

/// Cuts a text where paragraphs, lines or at least words end.
fn pieces(text: &str) -> Vec<String> {
    let mut pieces = Vec::new();
    let mut rest = text.trim();
    while let Some((limit, _)) = rest.char_indices().nth(PIECE) {
        let start = &rest[..limit];
        let end = ["\n\n", "\n", ". ", " "]
            .iter()
            .find_map(|gap| start.rfind(gap).map(|at| at + gap.len()).filter(|at| *at > limit / 3))
            .unwrap_or(limit);
        pieces.push(rest[..end].trim().to_owned());
        rest = rest[end..].trim_start();
    }
    if !rest.is_empty() {
        pieces.push(rest.to_owned());
    }
    pieces
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_texts_are_cut_between_words() {
        let text = "Ærlig talt, dette er en setning. ".repeat(200);
        let pieces = pieces(&text);
        assert!(pieces.len() > 3);
        assert!(pieces.iter().all(|piece| piece.starts_with("Ærlig") && piece.ends_with("setning.")));
        assert_eq!(pieces.join(" "), text.trim());
    }

    #[test]
    fn being_first_somewhere_beats_being_last_everywhere() {
        assert_eq!(merge([vec![1, 2, 3], vec![4, 2]], 2), [2, 1]);
    }

    #[test]
    fn a_question_cannot_break_the_search() {
        assert_eq!(any_word("Emma's (birthday) & !"), "Emma:* | s:* | birthday:*");
    }
}
