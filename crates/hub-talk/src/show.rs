//! What is said about things, for the people of this home.

use std::collections::HashMap;

use hub_homes::Homes;
use hub_protocol::{Comment, HubKey, Talk, Who, homes::PersonElsewhere};
use jiff_sqlx::Timestamp;
use sqlx::types::Json;
use uuid::Uuid;

use crate::{
    Books, Inner, Me, Result, Speaker, Subject, Thing,
    between::{Act, Word},
};

/// Knows who is who in all homes.
pub struct Faces {
    here: HubKey,
    /// What the connected homes are called.
    homes: HashMap<HubKey, String>,
    elsewhere: HashMap<(HubKey, Uuid), PersonElsewhere>,
}

impl Faces {
    pub(crate) async fn of(books: &Books) -> Result<Self> {
        Self::known_to(&books.0.homes).await
    }

    pub async fn known_to(homes: &Homes) -> Result<Self> {
        let names = homes.connected().into_iter().map(|home| (home.key, home.name)).collect();
        Ok(Self { here: homes.my_key(), homes: names, elsewhere: homes.known_elsewhere().await? })
    }

    pub(crate) fn is_here(&self, speaker: &Speaker) -> bool {
        speaker.home == self.here
    }

    /// How this home shows somebody.
    pub fn who(&self, speaker: Speaker) -> Who {
        if self.is_here(&speaker) {
            return Who { id: speaker.person, name: speaker.name, home: None };
        }
        let home = self.homes.get(&speaker.home).cloned().or(speaker.home_name);
        let home = Some(home.unwrap_or_else(|| "Another home".into()));
        match self.elsewhere.get(&(speaker.home, speaker.person)) {
            Some(known) => Who { id: known.id, name: known.name.clone(), home },
            // Somebody of a home that only the other one knows, or who does not want to be found from here. They are the
            // same person every time, and nobody else.
            None => {
                let mut hash = blake3::Hasher::new_derive_key("private home hub: somebody of a home of friends");
                hash.update(&speaker.home.0).update(speaker.person.as_bytes());
                let bytes = *hash.finalize().as_bytes();
                let id = uuid::Builder::from_custom_bytes(*bytes.first_chunk().expect("32 bytes")).into_uuid();
                Who { id, name: speaker.name, home }
            }
        }
    }
}

#[derive(sqlx::FromRow)]
pub(crate) struct SpeakerRow {
    pub home: Option<Vec<u8>>,
    pub home_name: Option<String>,
    pub person: Uuid,
    pub name: String,
}

impl SpeakerRow {
    pub(crate) fn speaker(self, here: HubKey) -> Speaker {
        let home = self.home.and_then(|key| key.try_into().ok()).map_or(here, HubKey);
        Speaker { home, home_name: self.home_name, person: self.person, name: self.name }
    }
}

#[derive(sqlx::FromRow)]
struct HeartRow {
    item: Uuid,
    #[sqlx(flatten)]
    who: SpeakerRow,
}

#[derive(sqlx::FromRow)]
struct CommentRow {
    id: Uuid,
    item: Uuid,
    #[sqlx(flatten)]
    who: SpeakerRow,
    text: String,
    at: Timestamp,
}

/// What is said about a thing.
pub async fn talk<S: Subject>(subject: &S, me: &Me, thing: Uuid) -> Result<Talk> {
    let place = subject.thing(me, thing).await?;
    Ok(talks(subject, me, &[(thing, place)]).await?.remove(&thing).unwrap_or_default())
}

/// The same for many things at once. Whoever asks for them has made sure that this person sees them.
pub async fn talks<S: Subject>(subject: &S, me: &Me, things: &[(Uuid, Thing)]) -> Result<HashMap<Uuid, Talk>> {
    let books = subject.books();
    let faces = Faces::of(books).await?;
    let mut talks: HashMap<Uuid, Talk> = things.iter().map(|(id, _)| (*id, Talk::default())).collect();

    let mut near: HashMap<Uuid, bool> = HashMap::new();
    let mut away: HashMap<(Uuid, Uuid), Uuid> = HashMap::new();
    for (id, thing) in things {
        match *thing {
            Thing::Here { is_mine } => drop(near.insert(*id, is_mine)),
            Thing::There { home, theirs } => drop(away.insert((home, theirs), *id)),
        }
    }
    if !near.is_empty() {
        here(subject, me, &faces, &near, &mut talks).await?;
    }
    if !away.is_empty() {
        there(books, me, &faces, &away, &mut talks).await?;
    }
    Ok(talks)
}

async fn here<S: Subject>(
    subject: &S,
    me: &Me,
    faces: &Faces,
    near: &HashMap<Uuid, bool>,
    talks: &mut HashMap<Uuid, Talk>,
) -> Result<()> {
    let books = &subject.books().0;
    let ids: Vec<Uuid> = near.keys().copied().collect();
    let hearts = sqlx::query_as::<_, HeartRow>(
        "select item, home, home_name, person, name from hearts where item = any($1) order by at, person",
    )
    .bind(&ids)
    .fetch_all(&books.pool);
    let comments = sqlx::query_as::<_, CommentRow>(
        "select id, item, home, home_name, person, name, text, at from comments where item = any($1) order by at, id",
    )
    .bind(&ids)
    .fetch_all(&books.pool);
    let (hearts, comments) = tokio::try_join!(hearts, comments)?;
    for HeartRow { item, who } in hearts {
        talks.entry(item).or_default().hearts.push(faces.who(who.speaker(faces.here)));
    }
    for CommentRow { id, item, who, text, at } in comments {
        let speaker = who.speaker(faces.here);
        let is_mine = faces.is_here(&speaker) && speaker.person == me.person;
        talks.entry(item).or_default().comments.push(Comment {
            id,
            author: faces.who(speaker),
            text,
            at: at.to_jiff(),
            removable: is_mine || near.get(&item).is_some_and(|is_mine| *is_mine),
            waits: false,
        });
    }
    let names = names(books);
    for (item, homes) in subject.seen_by(&ids).await? {
        talks.entry(item).or_default().homes = homes.iter().filter_map(|home| names.get(home).cloned()).collect();
    }
    Ok(())
}

/// What the connected homes are called.
fn names(books: &Inner) -> HashMap<Uuid, String> {
    books.homes.connected().into_iter().map(|home| (home.id, home.name)).collect()
}

async fn there(
    books: &Books,
    me: &Me,
    faces: &Faces,
    away: &HashMap<(Uuid, Uuid), Uuid>,
    talks: &mut HashMap<Uuid, Talk>,
) -> Result<()> {
    type Heard = (Uuid, Uuid, Uuid, Json<Speaker>, String, Timestamp);
    let books = &books.0;
    let homes: Vec<Uuid> = away.keys().map(|(home, _)| *home).collect();
    let items: Vec<Uuid> = away.keys().map(|(_, item)| *item).collect();
    let hearts = sqlx::query_as::<_, (Uuid, Uuid, Json<Vec<Speaker>>)>(
        "select home, item, hearts from talk_elsewhere
         where (home, item) in (select * from unnest($1::uuid[], $2::uuid[]))",
    )
    .bind(&homes)
    .bind(&items)
    .fetch_all(&books.pool);
    let comments = sqlx::query_as::<_, Heard>(
        "select home, item, id, who, text, at from comments_elsewhere
         where (home, item) in (select * from unnest($1::uuid[], $2::uuid[])) order by at, id",
    )
    .bind(&homes)
    .bind(&items)
    .fetch_all(&books.pool);
    let sent = sqlx::query_as::<_, (Uuid, Uuid, Json<Word>)>(
        "select home, item, word from talk_sent
         where (home, item) in (select * from unnest($1::uuid[], $2::uuid[])) order by number",
    )
    .bind(&homes)
    .bind(&items)
    .fetch_all(&books.pool);
    let (hearts, comments, sent) = tokio::try_join!(hearts, comments, sent)?;

    // Whose it is sees it for sure. They do not say who else does.
    let names = names(books);
    for ((home, _), id) in away {
        talks.entry(*id).or_default().homes = names.get(home).cloned().into_iter().collect();
    }
    for (home, item, Json(speakers)) in hearts {
        let Some(id) = away.get(&(home, item)) else { continue };
        talks.entry(*id).or_default().hearts = speakers.into_iter().map(|speaker| faces.who(speaker)).collect();
    }
    for (home, item, id, Json(speaker), text, at) in comments {
        let Some(thing) = away.get(&(home, item)) else { continue };
        let removable = faces.is_here(&speaker) && speaker.person == me.person;
        let author = faces.who(speaker);
        let comment = Comment { id, author, text, at: at.to_jiff(), removable, waits: false };
        talks.entry(*thing).or_default().comments.push(comment);
    }
    // People see at once what they did, although the other home may not have heard it yet.
    for (home, item, Json(Word { person, name, act })) in sent {
        let Some(thing) = away.get(&(home, item)) else { continue };
        let talk = talks.entry(*thing).or_default();
        let who = Who { id: person, name, home: None };
        match act {
            Act::Say { id, text, at } => {
                talk.comments.retain(|comment| comment.id != id);
                let removable = person == me.person;
                talk.comments.push(Comment { id, author: who, text, at, removable, waits: true });
            }
            Act::Unsay { id } => talk.comments.retain(|comment| comment.id != id),
            Act::Heart { on } => {
                talk.hearts.retain(|other| other.id != person);
                if on {
                    talk.hearts.push(who);
                }
            }
        }
    }
    Ok(())
}
