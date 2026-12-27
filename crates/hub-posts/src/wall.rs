//! The wall at home: notes such as “I'm at the store, back soon”, for whoever comes by.
//!
//! - A note is a post with an end. Until then it stands on the wall, and never among the other posts.
//! - It is for the people at home only. There is no way to choose another home for one, and [`between`](crate::between)
//!   hands none out, so nobody can send it to friends by mistake.
//! - Everybody at home can remove any note, as with one on the fridge: whoever empties the dishwasher takes down the note
//!   that says it is clean. It can be put back for a few weeks.
//! - Hearts, comments, photos and the search work as for any other post.

use std::time::Duration;

use hub_index::{Audience as Shelf, Touch, gone};
use hub_protocol::{
    Audience, ChangeNote, DAYS_NOTES_ARE_KEPT, LONGEST_NOTE, MOST_NOTES, NewNote, NoteEnd, NoteStays, POSTS, Post,
    Wall, free_paper,
};
use hub_talk::Me;
use jiff::Timestamp;
use jiff_sqlx::{Timestamp as SqlTimestamp, ToSqlx};
use uuid::Uuid;

use crate::{News, Posts, PostsError, Result, Row, checked, posts, title, touched};

/// How often the hub looks at the wall if nothing on it ends sooner. The clock of a computer can be set, or it slept.
const ROUND: Duration = Duration::from_secs(15 * 60);

/// Everybody at home sees the wall, so nothing on it is for a group.
const NO_GROUPS: &[Uuid] = &[];

/// How long a note stays, as the database has it: until when, and who said so.
type End = (Option<SqlTimestamp>, &'static str);

impl Posts {
    pub async fn wall(&self, me: &Me) -> Result<Wall> {
        let looked = self.looked(me).await?;
        let rows: Vec<Row> = sqlx::query_as(posts!(
            "where is_note and removed_at is null and (until is null or until > now())
             order by hung_at desc, id desc"
        ))
        .bind(NO_GROUPS)
        .fetch_all(&self.0.pool)
        .await?;
        Ok(Wall { notes: self.show(me, rows, looked).await?, has_assistant: (self.0.is_read)() })
    }

    /// Those that were on the wall in the last weeks, the last one first.
    pub async fn removed_notes(&self, me: &Me) -> Result<Vec<Post>> {
        const MOST: i64 = 200;
        let rows: Vec<Row> = sqlx::query_as(posts!(
            "where is_note and removed_at is not null order by removed_at desc, id desc limit $2"
        ))
        .bind(NO_GROUPS)
        .bind(MOST)
        .fetch_all(&self.0.pool)
        .await?;
        let looked = self.looked(me).await?;
        self.show(me, rows, looked).await
    }

    fn end(&self, stays: NoteStays) -> Result<End> {
        Ok(match stays {
            NoteStays::Automatically if (self.0.is_read)() => (None, "undecided"),
            NoteStays::Automatically | NoteStays::UntilRemoved => (None, "person"),
            NoteStays::Until(until) if until <= Timestamp::now() => {
                return Err(PostsError::BadRequest("Choose a time in the future".into()));
            }
            NoteStays::Until(until) => (Some(until.to_sqlx()), "person"),
        })
    }

    async fn free_color(&self) -> Result<String> {
        let used: Vec<String> = sqlx::query_scalar("select color from posts where is_note and removed_at is null")
            .fetch_all(&self.0.pool)
            .await?;
        Ok(free_paper(used.iter().map(String::as_str)).into())
    }

    async fn has_room(&self) -> Result<()> {
        let there: i64 = sqlx::query_scalar("select count(*) from posts where is_note and removed_at is null")
            .fetch_one(&self.0.pool)
            .await?;
        if there >= MOST_NOTES as i64 {
            let why = format!("There can be up to {MOST_NOTES} notes on the wall. Remove one first");
            return Err(PostsError::BadRequest(why));
        }
        Ok(())
    }

    /// Everybody at home sees it.
    pub async fn write_note(&self, me: &Me, new: NewNote) -> Result<Post> {
        let id = new.id.unwrap_or_else(Uuid::now_v7);
        match self.author(id).await {
            // The answer got lost the last time.
            Ok(author) if author == me.person => return self.post(me, id).await,
            Ok(_) => return Err(PostsError::BadRequest("This note already exists".into())),
            Err(PostsError::NotFound) => {}
            Err(error) => return Err(error),
        }
        let text = checked_note(&new.text)?;
        Self::checked_photos(&new.photos)?;
        if text.is_empty() && new.photos.is_empty() {
            return Err(PostsError::BadRequest("This note is empty".into()));
        }
        self.has_room().await?;
        let (until, chosen_by) = self.end(new.stays)?;
        let color = match new.color {
            Some(color) => checked_color(color)?,
            None => self.free_color().await?,
        };
        let person = self.0.home.person(me.person).await?.ok_or(PostsError::NotFound)?;
        if !new.photos.is_empty() {
            let viewer = self.0.files.viewer(me.user, me.person, me.is_owner).await?;
            self.0.files.put_together(&viewer, POSTS, id, Audience::Home, &new.photos).await?;
        }
        sqlx::query(
            "insert into posts (id, author, name, text, is_note, color, until, chosen_by, at)
             values ($1, $2, $3, $4, true, $5, $6, $7, least($8, now()))",
        )
        .bind(id)
        .bind(person.id)
        .bind(person.name)
        .bind(&text)
        .bind(color)
        .bind(until)
        .bind(chosen_by)
        .bind(new.at.map(|at| at.to_sqlx()))
        .execute(&self.0.pool)
        .await?;
        touched(id, None, Touch::Added);
        self.wall_is_different();
        let note = self.post(me, id).await?;
        self.tell_of(&note);
        Ok(note)
    }

    /// Only whoever wrote it can do that.
    pub async fn change_note(&self, me: &Me, id: Uuid, change: ChangeNote) -> Result<Post> {
        let ChangeNote { text, photos, color, stays } = change;
        let before = self.post(me, id).await?;
        let note = before.note.ok_or(PostsError::NotFound)?;
        if !before.is_mine {
            return Err(PostsError::NotAllowed("Only the author of a note can edit it"));
        }
        let text = text.as_deref().map(checked_note).transpose()?.unwrap_or_else(|| before.text.clone());
        let had: Vec<Uuid> = before.photos.iter().map(|photo| photo.id).collect();
        let photos = photos.unwrap_or_else(|| had.clone());
        Self::checked_photos(&photos)?;
        if text.is_empty() && photos.is_empty() {
            return Err(PostsError::BadRequest("This note would be empty. Remove it instead".into()));
        }
        let color = color.map(checked_color).transpose()?.unwrap_or(note.color);
        // Other words can mean another time.
        let again = text != before.text && note.chosen_by != NoteEnd::Person;
        let end = match stays.or(again.then_some(NoteStays::Automatically)) {
            Some(stays) => Some(self.end(stays)?),
            None => None,
        };
        if photos != had {
            let viewer = self.0.files.viewer(me.user, me.person, me.is_owner).await?;
            self.0.files.put_together(&viewer, POSTS, id, Audience::Home, &photos).await?;
        }
        let is_edited = text != before.text || photos != had;
        sqlx::query(
            "update posts set text = $2, color = $3, edited_at = case when $4 then now() else edited_at end
             where id = $1",
        )
        .bind(id)
        .bind(&text)
        .bind(color)
        .bind(is_edited)
        .execute(&self.0.pool)
        .await?;
        if let Some((until, chosen_by)) = end {
            sqlx::query("update posts set until = $2, chosen_by = $3, why = '' where id = $1")
                .bind(id)
                .bind(until)
                .bind(chosen_by)
                .execute(&self.0.pool)
                .await?;
        }
        touched(id, None, Touch::Changed);
        self.wall_is_different();
        let note = self.post(me, id).await?;
        if note.text != before.text {
            self.tell_of(&note);
        }
        Ok(note)
    }

    /// Everybody at home can do that. It is not gone, see [`put_on_wall`](Self::put_on_wall).
    pub async fn remove_note(&self, me: &Me, id: Uuid) -> Result<()> {
        let person = self.0.home.person(me.person).await?.ok_or(PostsError::NotFound)?;
        let done = sqlx::query(
            "update posts set removed_at = now(), removed_by = $2, removed_name = $3
             where id = $1 and is_note and removed_at is null",
        )
        .bind(id)
        .bind(person.id)
        .bind(person.name)
        .execute(&self.0.pool)
        .await?;
        let note = self.post(me, id).await?;
        if note.note.is_none() {
            return Err(PostsError::NotFound);
        }
        if done.rows_affected() > 0 {
            gone(POSTS, id, ("note", &title(&note.text)), Some(Shelf::Home));
            (self.0.tell)(News::Over(id));
        }
        Ok(())
    }

    /// Puts a note back that was removed. Somebody's own post becomes a note, which other homes do not see any more.
    pub async fn put_on_wall(&self, me: &Me, id: Uuid) -> Result<Post> {
        let post = self.post(me, id).await?;
        match &post.note {
            Some(note) if note.removed_at.is_none() => return Ok(post),
            Some(_) => {
                self.has_room().await?;
                // When its time is over, only somebody can say how long it should stay now.
                sqlx::query(
                    "update posts set removed_at = null, removed_by = null, removed_name = null,
                         chosen_by = case when until <= now() then 'person' else chosen_by end,
                         why = case when until <= now() then '' else why end,
                         until = case when until <= now() then null else until end
                     where id = $1",
                )
                .bind(id)
                .execute(&self.0.pool)
                .await?;
            }
            None if !post.is_mine => {
                return Err(PostsError::NotAllowed("Only the author of a post can add it to the wall"));
            }
            None if post.audience != Audience::Home => {
                return Err(PostsError::NotAllowed(
                    "Everyone at home can see the wall. Change who can see this post first",
                ));
            }
            None => {
                checked_note(&post.text)?;
                self.has_room().await?;
                // Before it says that only people at home see it.
                self.0.homes.stop_sharing_everywhere(POSTS, &id.to_string()).await?;
                let (until, chosen_by) = self.end(NoteStays::Automatically)?;
                sqlx::query("update posts set is_note = true, hung_at = now(), color = $2, until = $3, chosen_by = $4 where id = $1")
                    .bind(id)
                    .bind(self.free_color().await?)
                    .bind(until)
                    .bind(chosen_by)
                    .execute(&self.0.pool)
                    .await?;
            }
        }
        touched(id, None, Touch::Changed);
        self.wall_is_different();
        self.post(me, id).await
    }

    pub(crate) fn wall_is_different(&self) {
        self.0.entities_behind.notify_one();
        self.0.wall_changed.notify_one();
        self.0.undecided.notify_one();
    }

    // What happens by itself

    /// Removes what has been there long enough, for as long as the hub runs.
    pub(crate) async fn keep_wall(&self) {
        loop {
            let next = self.clear_wall().await.unwrap_or_else(|error| {
                tracing::warn!(%error, "notes stay on the wall for too long");
                None
            });
            _ = tokio::time::timeout(next.unwrap_or(ROUND).min(ROUND), self.0.wall_changed.notified()).await;
        }
    }

    /// Says how long it takes until the next one ends.
    async fn clear_wall(&self) -> Result<Option<Duration>> {
        // The trigger of the table tells the apps, so nothing is written if nothing is over.
        let over: Vec<Uuid> = sqlx::query_scalar(
            "update posts set removed_at = until where is_note and removed_at is null and until <= now() returning id",
        )
        .fetch_all(&self.0.pool)
        .await?;
        over.into_iter().for_each(|id| (self.0.tell)(News::Over(id)));
        let old: Vec<(Uuid, String)> = sqlx::query_as(
            "select id, text from posts where is_note and removed_at < now() - make_interval(days => $1)",
        )
        .bind(DAYS_NOTES_ARE_KEPT)
        .fetch_all(&self.0.pool)
        .await?;
        for (id, text) in old {
            self.erase(id).await?;
            tracing::debug!(note = title(&text), "a note that was removed long ago is deleted");
        }
        let next: Option<SqlTimestamp> =
            sqlx::query_scalar("select min(until) from posts where is_note and removed_at is null")
                .fetch_one(&self.0.pool)
                .await?;
        let left = next.map(|next| next.to_jiff().duration_since(Timestamp::now()));
        // A little later, so that it is over by the clock of the database too.
        Ok(left.map(|left| Duration::try_from(left).unwrap_or_default() + Duration::from_millis(50)))
    }
}

fn checked_note(text: &str) -> Result<String> {
    let text = checked(text)?;
    if text.chars().count() > LONGEST_NOTE {
        return Err(PostsError::BadRequest(format!("A note can have up to {LONGEST_NOTE} characters")));
    }
    Ok(text)
}

fn checked_color(color: String) -> Result<String> {
    let is_color = color
        .strip_prefix('#')
        .is_some_and(|digits| digits.len() == 6 && digits.bytes().all(|digit| digit.is_ascii_hexdigit()));
    if is_color { Ok(color) } else { Err(PostsError::BadRequest("A color looks like #FFCC00".into())) }
}

#[cfg(test)]
mod tests {
    use hub_protocol::colors::COLORS;

    use super::*;

    #[test]
    fn colors_are_only_colors() {
        assert!(COLORS.iter().all(|color| checked_color((*color).into()).is_ok()));
        for nonsense in ["", "red", "#12345", "#GGGGGG", "FFCC00", "#FFCC001"] {
            assert!(checked_color(nonsense.into()).is_err(), "{nonsense}");
        }
    }
}
