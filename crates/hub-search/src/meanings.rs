//! What texts mean, as directions in a space where those that mean the same point the same way.
//!
//! Each number takes a byte. Its sign is kept a second time, in a small table that a question can go through from the
//! beginning to the end, which is enough to know what is worth a closer look.

use std::sync::Arc;

use sqlx::{PgConnection, PgPool};

use crate::Result;

/// Turns texts into numbers.
pub trait Model: Send + Sync {
    /// Meanings that different models made cannot be compared, so they remember the name.
    fn name(&self) -> &str;

    /// What each of these texts means. Some models read what somebody looks for in another way. The shelves expect a model
    /// that counts from the middle, see [`Centered`](crate::Centered).
    fn read(&self, texts: &[&str], is_question: bool) -> Result<Vec<Vec<f32>>>;

    /// Somebody is typing, so there will be a question to read. A good moment to load what that needs. It must not take any
    /// time itself.
    fn get_ready(&self) {}
}

impl<M: Model + ?Sized> Model for Arc<M> {
    fn name(&self) -> &str {
        (**self).name()
    }

    fn read(&self, texts: &[&str], is_question: bool) -> Result<Vec<Vec<f32>>> {
        (**self).read(texts, is_question)
    }

    fn get_ready(&self) {
        (**self).get_ready();
    }
}

/// What a text is called here: the same number for the same text.
pub fn number_of(text: &str) -> i64 {
    let hash = blake3::hash(text.as_bytes());
    hash.as_bytes().first_chunk().map_or(0, |first| i64::from_le_bytes(*first))
}

/// The model that answers questions, with its number. If there is a second one, that is reading everything to take over.
pub async fn in_use(pool: &PgPool) -> Result<Option<(i32, String)>> {
    let query = "select number, name from search.models order by number limit 1";
    Ok(sqlx::query_as(query).fetch_optional(pool).await?)
}

/// The model that reads what is new.
pub async fn newest(pool: &PgPool) -> Result<Option<(i32, String)>> {
    let query = "select number, name from search.models order by number desc limit 1";
    Ok(sqlx::query_as(query).fetch_optional(pool).await?)
}

/// Lets the newest model read these when it has time, the first of them first.
pub async fn wait_for(change: &mut PgConnection, texts: &[i64]) -> Result<()> {
    let query = "
        insert into search.waiting (text)
        select text from (select text, min(place) as place from unnest($1::bigint[]) with ordinality as t (text, place)
            group by text) new
        where not exists (
            select from search.signs s
            where s.text = new.text and s.model = (select max(number) from search.models)
        )
        order by place desc
        on conflict do nothing";
    sqlx::query(query).bind(texts).execute(change).await?;
    Ok(())
}

/// Makes sure that this model reads everything, and says which number it has. If another one did until now, that one goes
/// on answering questions until this one is done.
pub async fn begin_with(pool: &PgPool, model: &str) -> Result<i32> {
    if let Some((number, _)) = newest(pool).await?.filter(|(_, name)| name == model) {
        return Ok(number);
    }
    let mut change = pool.begin().await?;
    // Whoever puts something on the shelf writes this first, so everything is either there by now or comes afterwards.
    sqlx::query("lock table search.things in share row exclusive mode").execute(&mut *change).await?;
    let known: Vec<(i32, String)> =
        sqlx::query_as("select number, name from search.models order by number").fetch_all(&mut *change).await?;
    // One that was to take over and is not wanted any more, now that there is another one.
    if let [_, others @ ..] = &*known {
        for (number, _) in others {
            forget_model(&mut change, *number).await?;
        }
    }
    // Somebody may have changed their mind and gone back.
    let number = match known.first() {
        Some((number, name)) if name == model => *number,
        _ => {
            let number = known.last().map_or(1, |(last, _)| last + 1);
            sqlx::query("insert into search.models (number, name) values ($1, $2)")
                .bind(number)
                .bind(model)
                .execute(&mut *change)
                .await?;
            number
        }
    };
    let query = "
        with emptied as (delete from search.waiting)
        select array_agg(distinct text) from search.pieces where text is not null";
    let texts: Option<Vec<i64>> = sqlx::query_scalar(query).fetch_one(&mut *change).await?;
    wait_for(&mut change, &texts.unwrap_or_default()).await?;
    change.commit().await?;
    Ok(number)
}

async fn forget_model(change: &mut PgConnection, number: i32) -> Result<()> {
    for query in [
        "delete from search.models where number = $1",
        "delete from search.meanings where model = $1",
        "delete from search.signs where model = $1",
    ] {
        sqlx::query(query).bind(number).execute(&mut *change).await?;
    }
    Ok(())
}

/// Keeps what the newest model said, and takes all of these off the list, also those whose text is gone. When nothing is
/// left to read, it takes over. Says whether there is more.
pub async fn keep(pool: &PgPool, model: i32, asked: &[i64], read: &[(i64, Vec<f32>)]) -> Result<bool> {
    let mut change = pool.begin().await?;
    let texts: Vec<i64> = read.iter().map(|(text, _)| *text).collect();
    let meanings: Vec<Vec<u8>> = read.iter().map(|(_, meaning)| in_bytes(meaning)).collect();
    let signs: Vec<String> = read.iter().map(|(_, meaning)| signs(meaning)).collect();
    let query = "
        insert into search.meanings (model, text, meaning)
        select $1, * from unnest($2::bigint[], $3::bytea[]) on conflict do nothing";
    sqlx::query(query).bind(model).bind(&texts).bind(&meanings).execute(&mut *change).await?;
    let query = "
        insert into search.signs (model, text, signs)
        select $1, text, signs::bit varying from unnest($2::bigint[], $3::text[]) as new (text, signs) on conflict do nothing";
    sqlx::query(query).bind(model).bind(&texts).bind(&signs).execute(&mut *change).await?;
    sqlx::query("delete from search.waiting where text = any($1)").bind(asked).execute(&mut *change).await?;
    let query = "select exists (select from search.waiting)";
    let is_more: bool = sqlx::query_scalar(query).fetch_one(&mut *change).await?;
    if !is_more {
        let others: Vec<i32> = sqlx::query_scalar("select number from search.models where number < $1")
            .bind(model)
            .fetch_all(&mut *change)
            .await?;
        for other in others {
            forget_model(&mut change, other).await?;
        }
    }
    change.commit().await?;
    Ok(is_more)
}

pub async fn count_waiting(pool: &PgPool) -> Result<u64> {
    let count: i64 = sqlx::query_scalar("select count(*) from search.waiting").fetch_one(pool).await?;
    Ok(count.cast_unsigned())
}

/// Forgets what texts meant that are not there any more.
pub async fn forget_what_is_gone(pool: &PgPool) -> Result<()> {
    for query in [
        "delete from search.meanings m where not exists (select from search.pieces p where p.text = m.text)",
        "delete from search.signs s where not exists (select from search.pieces p where p.text = s.text)",
        "delete from search.waiting w where not exists (select from search.pieces p where p.text = w.text)",
    ] {
        sqlx::query(query).execute(pool).await?;
    }
    Ok(())
}

/// How close these texts are to the question, from -1 to 1. Those that this model has not read, or never will, are not in
/// there.
pub async fn closeness(pool: &PgPool, model: i32, question: &[f32], texts: &[i64]) -> Result<Vec<(i64, f32)>> {
    let query = "select text, meaning from search.meanings where model = $1 and text = any($2)";
    let read: Vec<(i64, Vec<u8>)> = sqlx::query_as(query).bind(model).bind(texts).fetch_all(pool).await?;
    let question = in_bytes(question);
    Ok(read.into_iter().map(|(text, meaning)| (text, cosine(&question, &meaning))).collect())
}

/// Whether each number is above zero, the way PostgreSQL writes it.
pub fn signs(meaning: &[f32]) -> String {
    meaning.iter().map(|number| if *number > 0.0 { '1' } else { '0' }).collect()
}

fn in_bytes(meaning: &[f32]) -> Vec<u8> {
    let largest = meaning.iter().fold(f32::MIN_POSITIVE, |largest, number| largest.max(number.abs()));
    meaning.iter().map(|number| ((number / largest * 127.0).round() as i8).cast_unsigned()).collect()
}

fn cosine(a: &[u8], b: &[u8]) -> f32 {
    if a.len() != b.len() {
        return 0.0;
    }
    let product = |a: &[u8], b: &[u8]| -> i32 {
        a.iter().zip(b).map(|(a, b)| i32::from(a.cast_signed()) * i32::from(b.cast_signed())).sum()
    };
    let lengths = (product(a, a) as f32 * product(b, b) as f32).sqrt();
    if lengths == 0.0 { 0.0 } else { product(a, b) as f32 / lengths }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_byte_for_each_number_is_enough() {
        let toward = |angle: f32| -> Vec<f32> { (0..384).map(|n| (angle + n as f32 * 1.618).sin()).collect() };
        let close = |a, b| cosine(&in_bytes(&toward(a)), &in_bytes(&toward(b)));
        assert!(close(1.0, 1.02) > 0.99 && close(1.0, 2.0) < 0.6);
        assert_eq!(signs(&[0.5, -0.1, 0.0, 2.0]), "1001");
    }
}
