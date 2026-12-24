//! What somebody wants to hear about: comments on their own things, and on those where they said something too.

use std::collections::{HashMap, HashSet};

use hub_protocol::{Comment, Said, SaidSince};
use jiff::Timestamp;
use jiff_sqlx::{Timestamp as SqlTimestamp, ToSqlx};
use sqlx::types::Json;
use uuid::Uuid;

use crate::{
    Me, Result, Speaker, Subject, TalkError, Thing,
    show::{Faces, SpeakerRow},
};

/// Nobody reads more news than this.
const MOST: i64 = 200;

#[derive(sqlx::FromRow)]
struct Here {
    id: Uuid,
    item: Uuid,
    #[sqlx(flatten)]
    who: SpeakerRow,
    text: String,
    at: SqlTimestamp,
}

type There = (Uuid, Uuid, Uuid, Json<Speaker>, String, SqlTimestamp);

pub async fn said_since<S: Subject>(subject: &S, me: &Me, since: Timestamp) -> Result<SaidSince> {
    let books = &subject.books().0;
    // The clock of the database, which also says when something arrived. Whatever is being written right now has an earlier
    // time than this and shows up only later, so the next question goes back a little, and apps know what they had.
    let now: SqlTimestamp = sqlx::query_scalar("select now() - interval '2 seconds'").fetch_one(&books.pool).await?;
    let faces = Faces::of(subject.books()).await?;
    let mut said = Vec::new();

    let here: Vec<Here> = sqlx::query_as(
        "select id, item, home, home_name, person, name, text, at from comments
         where arrived_at > $1 and not (home is null and person = $2) order by arrived_at desc limit $3",
    )
    .bind(since.to_sqlx())
    .bind(me.person)
    .bind(MOST)
    .fetch_all(&books.pool)
    .await?;
    let items: Vec<Uuid> = here.iter().map(|comment| comment.item).collect::<HashSet<_>>().into_iter().collect();
    let joined: HashSet<Uuid> =
        sqlx::query_scalar("select distinct item from comments where item = any($1) and home is null and person = $2")
            .bind(&items)
            .bind(me.person)
            .fetch_all(&books.pool)
            .await?
            .into_iter()
            .collect();
    let mut mine: HashMap<Uuid, bool> = HashMap::new();
    for item in items {
        match subject.thing(me, item).await {
            Ok(Thing::Here { is_mine }) if is_mine || joined.contains(&item) => drop(mine.insert(item, is_mine)),
            Ok(_) | Err(TalkError::NotFound) => {}
            Err(error) => return Err(error),
        }
    }
    for Here { id, item, who, text, at } in here {
        let Some(&is_mine) = mine.get(&item) else { continue };
        let author = faces.who(who.speaker(books.homes.my_key()));
        let comment = Comment { id, author, text, at: at.to_jiff(), removable: is_mine, waits: false };
        said.push(Said { thing: item, is_mine, comment });
    }

    let there: Vec<There> = sqlx::query_as(
        "select c.home, c.item, c.id, c.who, c.text, c.at from comments_elsewhere c
         where c.arrived_at > $1 and exists (
             select from comments_elsewhere mine where mine.home = c.home and mine.item = c.item and mine.who @> $2)
         order by c.arrived_at desc limit $3",
    )
    .bind(since.to_sqlx())
    .bind(serde_json::json!({ "home": books.homes.my_key(), "person": me.person }))
    .bind(MOST)
    .fetch_all(&books.pool)
    .await?;
    for (home, item, id, Json(speaker), text, at) in there {
        if faces.is_here(&speaker) && speaker.person == me.person {
            continue;
        }
        let Some(thing) = subject.here(home, item).await? else { continue };
        let author = faces.who(speaker);
        let comment = Comment { id, author, text, at: at.to_jiff(), removable: false, waits: false };
        said.push(Said { thing, is_mine: false, comment });
    }
    said.sort_by_key(|said| said.comment.at);
    Ok(SaidSince { said, now: now.to_jiff() })
}
