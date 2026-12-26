//! Posts and notes that somebody deleted, and comments about them. They can restore them for some time, see
//! [`hub_postgres::trash`].

use futures::future::BoxFuture;
use hub_changes::{Trash, Viewer, who_deletes};
use hub_index::{Touch, gone};
use hub_live::To;
use hub_postgres::trash::{self, Thrown, Unwanted};
use hub_protocol::{Post, changes::CHANGES};
use hub_talk::{COMMENT, Me, say_again, unsay_again};
use jiff_sqlx::Timestamp as SqlTimestamp;
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use uuid::Uuid;

use crate::{News, POSTS, Posts, PostsError, Result, Wrote, audience_of, shelf, title, touched};

/// What is known about a post besides its row.
#[derive(Default, Serialize, Deserialize)]
struct About {
    /// The other homes that saw it, each with the account that shared it.
    shared: Vec<(Uuid, Uuid)>,
}

impl Posts {
    /// Deletes a post with everything that was said about it. The photos stay among the photos. The owner of the hub can
    /// do that too, because somebody has to be able to. Returns the change that restores it.
    pub async fn remove(&self, me: &Me, id: Uuid) -> Result<Uuid> {
        if self.author_for(me, id).await?.ok_or(PostsError::NotFound)? != me.person && !me.is_owner {
            return Err(PostsError::NotAllowed("Only the author of a post can delete it"));
        }
        let item = id.to_string();
        let about = serde_json::json!(About { shared: self.0.homes.shares(POSTS, &item).await? });
        let by = who_deletes(me.person);
        let mut tx = self.0.pool.begin().await?;
        let there: Option<(String, bool, Option<Uuid>)> =
            sqlx::query_as("select text, is_note, circle from posts where id = $1")
                .bind(id)
                .fetch_optional(&mut *tx)
                .await?;
        let (text, is_note, circle) = there.ok_or(PostsError::NotFound)?;
        let (kind, name) = (if is_note { "note" } else { "post" }, title(&text));
        let post = Unwanted { table: Some("posts"), id, kind, name: &name, about: &about };
        if !trash::throw_away(&mut tx, by, post).await? {
            return Err(PostsError::NotFound);
        }
        self.0.homes.stop_sharing_everywhere(POSTS, &item).await?;
        tx.commit().await?;
        (self.0.tell)(News::TakenBack(id));
        gone(POSTS, id, (kind, &name), Some(shelf(circle)));
        self.0.entities_behind.notify_one();
        self.0.live.tell(To::User(me.user), CHANGES);
        Ok(by.deed)
    }

    async fn restore(&self, me: &Me, post: &Thrown) -> Result<bool> {
        let mut tx = self.0.pool.begin().await?;
        if trash::restore(&mut tx, post.id, me.person).await?.is_none() {
            return Ok(false);
        }
        let circle: Option<Uuid> =
            sqlx::query_scalar("select circle from posts where id = $1").bind(post.id).fetch_one(&mut *tx).await?;
        tx.commit().await?;
        touched(post.id, circle, Touch::Added);
        let About { shared } = serde_json::from_value(post.about.0.clone()).unwrap_or_default();
        for (home, by) in shared {
            // Those that are not connected any more do not get it back.
            if let Err(error) = self.share_as(by, post.id, &post.name, audience_of(circle), home).await {
                tracing::info!("A restored post could not be shared with another home again: {error}");
            }
        }
        // A note could have been on the wall for long enough in the meantime.
        self.wall_is_different();
        self.tell_again(me, post.id).await?;
        self.0.live.tell(To::User(me.user), CHANGES);
        Ok(true)
    }

    /// Lets the hub know what a restored post and the comments of people at home say.
    async fn tell_again(&self, me: &Me, id: Uuid) -> Result<()> {
        let post = self.post(me, id).await?;
        self.tell_what(&post, None, true);
        self.tell_of_comments(&post).await
    }

    /// The same for the comments alone, once other people see the post.
    pub(crate) async fn tell_of_comments(&self, post: &Post) -> Result<()> {
        let comments: Vec<(Uuid, Uuid, String, String, SqlTimestamp)> = sqlx::query_as(
            "select id, person, name, text, at from comments where item = $1 and home is null order by at, id",
        )
        .bind(post.id)
        .fetch_all(&self.0.pool)
        .await?;
        for (id, person, name, text, at) in comments {
            let comment = Wrote { id, person, name, text, at: at.to_jiff() };
            self.tell_what(post, Some(comment), true);
        }
        Ok(())
    }

    /// Nobody can restore these any more, so their photos do not have to stay together.
    pub(crate) async fn forget_deleted(&self) -> Result<()> {
        for gone in trash::forget(&self.0.pool).await?.into_iter().filter(|gone| gone.kind != COMMENT) {
            self.0.files.take_apart(gone.id).await?;
        }
        Ok(())
    }
}

impl Trash for Posts {
    fn databases(&self, _: Viewer) -> BoxFuture<'_, anyhow::Result<Vec<PgPool>>> {
        Box::pin(async { Ok(vec![self.0.pool.clone()]) })
    }

    fn restore(&self, viewer: Viewer, thing: Thrown) -> BoxFuture<'_, anyhow::Result<bool>> {
        Box::pin(async move {
            let me = Me::from(viewer);
            match &*thing.kind {
                COMMENT => Ok(say_again(self, &me, &thing).await?),
                _ => Ok(self.restore(&me, &thing).await?),
            }
        })
    }

    fn delete(&self, viewer: Viewer, thing: Thrown) -> BoxFuture<'_, anyhow::Result<bool>> {
        Box::pin(async move {
            let me = Me::from(viewer);
            match &*thing.kind {
                COMMENT => Ok(unsay_again(self, &me, &thing).await?),
                _ => match self.remove(&me, thing.id).await {
                    Ok(_) => Ok(true),
                    Err(PostsError::NotFound) => Ok(false),
                    Err(error) => Err(error.into()),
                },
            }
        })
    }
}
