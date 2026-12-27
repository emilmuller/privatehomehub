//! Comments that somebody deleted, which they can restore for some time, see [`hub_postgres::trash`].
//!
//! Those about something of another home are not in this hub, so it remembers the words and says them again. The feature
//! that has the things implements [`hub_changes::Trash`], because its other things are in the same database.

use hub_changes::who_deletes;
use hub_live::To;
use hub_postgres::trash::{self, Thrown, Unwanted};
use hub_protocol::changes::CHANGES;
use hub_words::shortened;
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    Me, Remark, Result, Subject, TalkError, Thing,
    between::{self, Act, Word},
    homes_of, talk,
};

/// What a deleted comment is called in the trash.
pub const COMMENT: &str = "comment";

/// Enough to know which one it was.
const LONGEST_NAME: usize = 80;

/// What is known about a comment besides its row.
#[derive(Serialize, Deserialize)]
struct About {
    thing: Uuid,
    text: String,
    at: Timestamp,
}

/// Takes back what somebody said, or removes what others said about something that they shared. Returns the change that
/// restores it.
pub async fn unsay<S: Subject>(subject: &S, me: &Me, thing: Uuid, comment: Uuid) -> Result<Uuid> {
    let books = &subject.books().0;
    let place = subject.thing(me, thing).await?;
    let said = talk(subject, me, thing).await?.comments;
    let said = said.into_iter().find(|one| one.id == comment && one.removable).ok_or(TalkError::NotFound)?;
    let name = shortened(&said.text, LONGEST_NAME);
    let about = serde_json::json!(About { thing, text: said.text, at: said.at });
    let table = matches!(place, Thing::Here { .. }).then_some("comments");
    let by = who_deletes(me.person);
    let mut tx = books.pool.begin().await?;
    if !trash::throw_away(&mut tx, by, Unwanted { table, id: comment, kind: COMMENT, name: &name, about: &about })
        .await?
    {
        return Err(TalkError::NotFound);
    }
    tx.commit().await?;
    match place {
        Thing::Here { .. } => {
            subject.hears(thing, Remark::TakenBack { id: comment }).await;
            subject.books().tell_homes(&homes_of(subject, thing).await?);
        }
        Thing::There { home, theirs } => {
            let word =
                Word { person: me.person, name: subject.name(me.person).await?, act: Act::Unsay { id: comment } };
            between::send(subject, home, theirs, word).await?;
        }
    }
    books.live.tell(To::User(me.user), CHANGES);
    Ok(by.deed)
}

/// Restores what [`unsay`] deleted. False if they do not see any more what it was about.
pub async fn say_again<S: Subject>(subject: &S, me: &Me, deleted: &Thrown) -> Result<bool> {
    let Ok(About { thing, text, at }) = serde_json::from_value(deleted.about.0.clone()) else { return Ok(false) };
    let place = match subject.thing(me, thing).await {
        Ok(place) => place,
        Err(TalkError::NotFound) => return Ok(false),
        Err(error) => return Err(error),
    };
    let mut tx = subject.books().0.pool.begin().await?;
    match trash::restore(&mut tx, deleted.id, me.person).await {
        Ok(Some(_)) => tx.commit().await?,
        Ok(None) | Err(sqlx::Error::RowNotFound) => return Ok(false),
        Err(error) => return Err(error.into()),
    }
    match place {
        Thing::Here { .. } => {
            subject.hears(thing, Remark::Said { by: me, id: deleted.id, text: &text, at, is_back: true }).await;
            subject.books().tell_homes(&homes_of(subject, thing).await?);
        }
        Thing::There { home, theirs } => {
            let act = Act::Say { id: deleted.id, text, at };
            let word = Word { person: me.person, name: subject.name(me.person).await?, act };
            between::send(subject, home, theirs, word).await?;
        }
    }
    subject.books().0.live.tell(To::User(me.user), CHANGES);
    Ok(true)
}

/// Deletes once more what [`say_again`] restored.
pub async fn unsay_again<S: Subject>(subject: &S, me: &Me, deleted: &Thrown) -> Result<bool> {
    let Ok(About { thing, .. }) = serde_json::from_value(deleted.about.0.clone()) else { return Ok(false) };
    match unsay(subject, me, thing, deleted.id).await {
        Ok(_) => Ok(true),
        Err(TalkError::NotFound) => Ok(false),
        Err(error) => Err(error),
    }
}
