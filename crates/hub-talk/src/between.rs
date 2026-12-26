//! Carries what is said between homes.
//!
//! The home of a thing gives out what each other home may see of the talk about it, always all of it. The others compare
//! that with their copy. What people say about things of other homes waits here until it has arrived, and the answer to it
//! is the talk as it is then, so nothing disappears for a moment in between.

use std::collections::{HashMap, HashSet};

use hub_homes::{FromHome, HomeNews, HomesError};
use hub_live::To;
use hub_protocol::{LONGEST_COMMENT, List, TALK, clean_name, known::all_known};
use jiff::Timestamp;
use jiff_sqlx::{Timestamp as SqlTimestamp, ToSqlx};
use serde::{Deserialize, Serialize};
use sqlx::types::Json;
use tokio::sync::broadcast::error::RecvError;
use uuid::Uuid;

use crate::{Books, Result, Speaker, Subject, TalkError, checked, homes_of, show::SpeakerRow};

/// How much is asked for at once.
pub(crate) const BATCH: usize = 100;
/// What one home can say about one thing, and what one home can make another one remember.
const MOST_COMMENTS: i64 = 5000;
const MOST_THINGS: usize = 100_000;

/// Something that somebody said or did.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Word {
    pub person: Uuid,
    pub name: String,
    pub act: Act,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "do")]
pub(crate) enum Act {
    Say { id: Uuid, text: String, at: Timestamp },
    Unsay { id: Uuid },
    Heart { on: bool },
}

/// A thing about which there is something to know.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, sqlx::FromRow)]
pub(crate) struct Outline {
    pub item: Uuid,
    pub version: String,
}

/// What another home may see of the talk about a thing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct LentTalk {
    #[serde(flatten)]
    pub outline: Outline,
    #[serde(default, deserialize_with = "all_known")]
    pub hearts: Vec<Speaker>,
    #[serde(default, deserialize_with = "all_known")]
    pub comments: Vec<LentComment>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct LentComment {
    pub id: Uuid,
    pub who: Speaker,
    pub text: String,
    pub at: Timestamp,
}

impl Books {
    /// Something changed that these homes may see.
    pub(crate) fn tell_homes(&self, homes: &[Uuid]) {
        for home in homes {
            self.0.homes.tell(*home, &self.0.topic);
        }
    }

    fn path(&self, rest: &str) -> String {
        format!("/talk/{}{rest}", self.0.area)
    }
}

// What this home gives

/// Another one whenever there is another heart or comment that the home may see. Nobody changes what they said.
const OUTLINES: &str = "
    select item, md5(string_agg(what, ',' order by what)) as version from (
        select item, 'c' || id as what from comments where $1 = any(homes) and ($2::uuid[] is null or item = any($2))
        union all
        select item, concat_ws(' ', 'h', encode(home, 'hex'), person) from hearts
        where $1 = any(homes) and ($2::uuid[] is null or item = any($2))
    ) said group by item";

/// Everything that a home may know about, now that it sees these things.
pub(crate) async fn outlines<S: Subject>(subject: &S, home: Uuid, only: Option<&[Uuid]>) -> Result<Vec<Outline>> {
    let mut outlines: Vec<Outline> =
        sqlx::query_as(OUTLINES).bind(home).bind(only).fetch_all(&subject.books().0.pool).await?;
    let things: Vec<Uuid> = outlines.iter().map(|outline| outline.item).collect();
    let seen = subject.seen_by(&things).await?;
    outlines.retain(|outline| seen.get(&outline.item).is_some_and(|homes| homes.contains(&home)));
    Ok(outlines)
}

pub(crate) async fn lent<S: Subject>(subject: &S, home: Uuid, things: &[Uuid]) -> Result<Vec<LentTalk>> {
    #[derive(sqlx::FromRow)]
    struct Said {
        item: Uuid,
        id: Uuid,
        #[sqlx(flatten)]
        who: SpeakerRow,
        text: String,
        at: SqlTimestamp,
    }
    #[derive(sqlx::FromRow)]
    struct Loved {
        item: Uuid,
        #[sqlx(flatten)]
        who: SpeakerRow,
    }
    let books = &subject.books().0;
    let here = books.homes.my_key();
    let mut talks: HashMap<Uuid, LentTalk> = outlines(subject, home, Some(things))
        .await?
        .into_iter()
        .map(|outline| (outline.item, LentTalk { outline, hearts: Vec::new(), comments: Vec::new() }))
        .collect();
    let things: Vec<Uuid> = talks.keys().copied().collect();
    let hearts: Vec<Loved> = sqlx::query_as(
        "select item, home, home_name, person, name from hearts where item = any($1) and $2 = any(homes)
         order by at, person",
    )
    .bind(&things)
    .bind(home)
    .fetch_all(&books.pool)
    .await?;
    for Loved { item, who } in hearts {
        talks.entry(item).and_modify(|talk| talk.hearts.push(who.speaker(here)));
    }
    let comments: Vec<Said> = sqlx::query_as(
        "select item, id, home, home_name, person, name, text, at from comments
         where item = any($1) and $2 = any(homes) order by at, id",
    )
    .bind(&things)
    .bind(home)
    .fetch_all(&books.pool)
    .await?;
    for Said { item, id, who, text, at } in comments {
        let comment = LentComment { id, who: who.speaker(here), text, at: at.to_jiff() };
        talks.entry(item).and_modify(|talk| talk.comments.push(comment));
    }
    Ok(talks.into_values().collect())
}

/// Somebody of another home says something about a thing of this one. Their hub may say it twice.
pub(crate) async fn hear<S: Subject>(subject: &S, from: &FromHome, thing: Uuid, word: Word) -> Result<LentTalk> {
    let books = &subject.books().0;
    let homes = homes_of(subject, thing).await?;
    if !homes.contains(&from.id) {
        return Err(TalkError::NotFound);
    }
    let name = clean_name(&word.name).map_err(|error| TalkError::BadRequest(format!("The name {error}")))?;
    let key = &from.key.0[..];
    match word.act {
        Act::Say { id, text, at } => {
            let there: i64 = sqlx::query_scalar("select count(*) from comments where item = $1 and home = $2")
                .bind(thing)
                .bind(key)
                .fetch_one(&books.pool)
                .await?;
            if there >= MOST_COMMENTS {
                return Err(TalkError::BadRequest("Your home has reached the limit of comments here".into()));
            }
            sqlx::query(
                "insert into comments (id, item, home, home_name, person, name, text, at, homes)
                 values ($1, $2, $3, $4, $5, $6, $7, least($8, now()), $9) on conflict (id) do nothing",
            )
            .bind(id)
            .bind(thing)
            .bind(key)
            .bind(&from.name)
            .bind(word.person)
            .bind(name)
            .bind(checked(&text)?)
            .bind(at.to_sqlx())
            .bind(&homes)
            .execute(&books.pool)
            .await?;
        }
        Act::Unsay { id } => {
            sqlx::query("delete from comments where id = $1 and item = $2 and home = $3 and person = $4")
                .bind(id)
                .bind(thing)
                .bind(key)
                .bind(word.person)
                .execute(&books.pool)
                .await?;
        }
        Act::Heart { on: true } => {
            sqlx::query(
                "insert into hearts (item, home, home_name, person, name, homes) values ($1, $2, $3, $4, $5, $6)
                 on conflict do nothing",
            )
            .bind(thing)
            .bind(key)
            .bind(&from.name)
            .bind(word.person)
            .bind(name)
            .bind(&homes)
            .execute(&books.pool)
            .await?;
        }
        Act::Heart { on: false } => {
            sqlx::query("delete from hearts where item = $1 and home = $2 and person = $3")
                .bind(thing)
                .bind(key)
                .bind(word.person)
                .execute(&books.pool)
                .await?;
        }
    }
    let others: Vec<Uuid> = homes.into_iter().filter(|home| *home != from.id).collect();
    subject.books().tell_homes(&others);
    let nothing = || LentTalk {
        outline: Outline { item: thing, version: String::new() },
        hearts: Vec::new(),
        comments: Vec::new(),
    };
    Ok(lent(subject, from.id, &[thing]).await?.pop().unwrap_or_else(nothing))
}

// What other homes give to this one

/// Writes down what somebody says about a thing of another home, and brings it there as soon as that is possible.
pub(crate) async fn send<S: Subject>(subject: &S, home: Uuid, theirs: Uuid, word: Word) -> Result<()> {
    let books = &subject.books().0;
    if !books.homes.knows(home, TALK) {
        return Err(HomesError::NotSupported.into());
    }
    sqlx::query("insert into talk_sent (home, item, word) values ($1, $2, $3)")
        .bind(home)
        .bind(theirs)
        .bind(Json(word))
        .execute(&books.pool)
        .await?;
    books.live.tell(To::Everyone, TALK);
    keep_up(subject, home);
    Ok(())
}

/// Brings a home what was said here, and asks what was said there.
fn keep_up<S: Subject>(subject: &S, home: Uuid) {
    let looking = subject.clone();
    let books = &subject.books().0;
    books.homes.learn(home, &books.topic, move || {
        let subject = looking.clone();
        async move {
            deliver(&subject, home).await?;
            compare(&subject, home).await
        }
    });
}

async fn deliver<S: Subject>(subject: &S, home: Uuid) -> Result<()> {
    let books = &subject.books().0;
    loop {
        let first: Option<(i64, Uuid, Json<Word>)> =
            sqlx::query_as("select number, item, word from talk_sent where home = $1 order by number limit 1")
                .bind(home)
                .fetch_optional(&books.pool)
                .await?;
        let Some((number, item, Json(word))) = first else { return Ok(()) };
        let heard = books.homes.post(home, &subject.books().path(&format!("/{item}")), &word).await;
        let heard: Option<LentTalk> = match heard {
            Ok(talk) => Some(talk),
            // Such as when the thing is gone or not shared any more.
            Err(error) if error.is_final() => {
                tracing::debug!(%error, "another home did not take what was said");
                None
            }
            Err(error) => return Err(error.into()),
        };
        let mut tx = books.pool.begin().await?;
        if let Some(mut talk) = heard {
            talk.outline.version = books.homes.as_read_here(&talk.outline.version);
            keep(&mut tx, home, item, talk).await?;
        }
        sqlx::query("delete from talk_sent where number = $1").bind(number).execute(&mut *tx).await?;
        tx.commit().await?;
        books.live.tell(To::Everyone, TALK);
    }
}

async fn compare<S: Subject>(subject: &S, home: Uuid) -> Result<()> {
    let books = &subject.books().0;
    let mut theirs: Vec<Outline> = books.homes.list(home, &subject.books().path(""), MOST_THINGS).await?;
    for outline in &mut theirs {
        outline.version = books.homes.as_read_here(&outline.version);
    }
    let known: Vec<Outline> = sqlx::query_as("select item, version from talk_elsewhere where home = $1")
        .bind(home)
        .fetch_all(&books.pool)
        .await?;
    let there: HashSet<Uuid> = theirs.iter().map(|outline| outline.item).collect();
    let gone: Vec<Uuid> = known.iter().map(|outline| outline.item).filter(|item| !there.contains(item)).collect();
    if !gone.is_empty() {
        sqlx::query("delete from talk_elsewhere where home = $1 and item = any($2)")
            .bind(home)
            .bind(gone)
            .execute(&books.pool)
            .await?;
        books.live.tell(To::Everyone, TALK);
    }
    let known: HashMap<Uuid, String> = known.into_iter().map(|outline| (outline.item, outline.version)).collect();
    let is_new = |outline: &Outline| known.get(&outline.item) != Some(&outline.version);
    let new: Vec<Uuid> = theirs.iter().filter(|outline| is_new(outline)).map(|outline| outline.item).collect();
    for some in new.chunks(BATCH) {
        let wanted: List<Uuid> = some.iter().copied().collect();
        let talks: List<LentTalk> = books.homes.post(home, &subject.books().path(""), &wanted).await?;
        let mut tx = books.pool.begin().await?;
        for mut talk in talks.items.into_iter().filter(|talk| some.contains(&talk.outline.item)) {
            talk.outline.version = books.homes.as_read_here(&talk.outline.version);
            keep(&mut tx, home, talk.outline.item, talk).await?;
        }
        tx.commit().await?;
        books.live.tell(To::Everyone, TALK);
    }
    Ok(())
}

/// Nothing from another home is believed without a look at it.
fn checked_speaker(mut speaker: Speaker) -> Speaker {
    speaker.name = clean_name(&speaker.name).unwrap_or_else(|_| "Someone".into());
    speaker.home_name = speaker.home_name.and_then(|name| clean_name(&name).ok());
    speaker
}

async fn keep(tx: &mut sqlx::PgConnection, home: Uuid, item: Uuid, talk: LentTalk) -> Result<()> {
    let hearts: Vec<Speaker> = talk.hearts.into_iter().take(MOST_COMMENTS as usize).map(checked_speaker).collect();
    let comments: Vec<LentComment> = talk
        .comments
        .into_iter()
        .take(MOST_COMMENTS as usize)
        .filter_map(|comment| {
            // Another version may allow longer ones.
            let text: String = comment.text.trim().chars().take(LONGEST_COMMENT).collect();
            let at = comment.at.min(Timestamp::now());
            (!text.is_empty()).then(|| LentComment { who: checked_speaker(comment.who), text, at, ..comment })
        })
        .collect();
    sqlx::query(
        "insert into talk_elsewhere (home, item, version, hearts) values ($1, $2, $3, $4)
         on conflict (home, item) do update set version = excluded.version, hearts = excluded.hearts",
    )
    .bind(home)
    .bind(item)
    .bind(talk.outline.version)
    .bind(Json(hearts))
    .execute(&mut *tx)
    .await?;
    let ids: Vec<Uuid> = comments.iter().map(|comment| comment.id).collect();
    sqlx::query("delete from comments_elsewhere where home = $1 and item = $2 and id <> all($3)")
        .bind(home)
        .bind(item)
        .bind(&ids)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "insert into comments_elsewhere (home, item, id, who, text, at)
         select $1, $2, * from unnest($3::uuid[], $4::jsonb[], $5::text[], $6::timestamptz[])
         on conflict (home, id) do nothing",
    )
    .bind(home)
    .bind(item)
    .bind(&ids)
    .bind(comments.iter().map(|comment| Json(&comment.who)).collect::<Vec<_>>())
    .bind(comments.iter().map(|comment| comment.text.as_str()).collect::<Vec<_>>())
    .bind(comments.iter().map(|comment| comment.at.to_sqlx()).collect::<Vec<_>>())
    .execute(&mut *tx)
    .await?;
    Ok(())
}

/// Keeps what is said in other homes up to date, for as long as the hub runs.
pub async fn work<S: Subject>(subject: S) {
    let books = &subject.books().0;
    let mut news = books.homes.news();
    if let Err(error) = forget_homes(&subject).await {
        tracing::warn!(%error, "what was said in homes that are gone is still here");
    }
    let mut homes: Vec<Uuid> = books.homes.connected().iter().map(|home| home.id).collect();
    loop {
        for home in homes.drain(..).filter(|home| books.homes.is_here(*home)) {
            keep_up(&subject, home);
        }
        match news.recv().await {
            Ok(HomeNews::Came(home)) => homes.push(home),
            // They may see more or fewer things now, and what is said about them.
            Ok(HomeNews::Changed(home, topic)) if topic == books.topic || topic == books.area => homes.push(home),
            Ok(HomeNews::Changed(..) | HomeNews::Shared(_) | HomeNews::Went(_)) => {}
            Ok(HomeNews::Ended(_)) => {
                if let Err(error) = forget_homes(&subject).await {
                    tracing::warn!(%error, "what was said in a home that is gone is still here");
                }
            }
            Err(RecvError::Lagged(_)) => homes = books.homes.connected().iter().map(|home| home.id).collect(),
            Err(RecvError::Closed) => return,
        }
    }
}

async fn forget_homes<S: Subject>(subject: &S) -> Result<()> {
    let books = &subject.books().0;
    let connected: Vec<Uuid> = books.homes.connected().iter().map(|home| home.id).collect();
    sqlx::query("delete from talk_elsewhere where home <> all($1)").bind(&connected).execute(&books.pool).await?;
    sqlx::query("delete from talk_sent where home <> all($1)").bind(&connected).execute(&books.pool).await?;
    Ok(())
}
