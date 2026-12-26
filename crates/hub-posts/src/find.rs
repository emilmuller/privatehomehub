//! Makes posts findable, with what people say about them.

use std::collections::HashMap;

use futures::future::BoxFuture;
use hub_index::{Audience, Key, OUTSIDE, Part, Source, Thing};
use hub_live::Changed;
use hub_protocol::{POSTS, Post, TALK};
use hub_talk::Me;
use jiff_sqlx::ToSqlx;
use uuid::Uuid;

use crate::{Posts, Result, Row, posts, title};

impl Posts {
    /// Tells the index when anything about posts can be different. It compares them and only reads what is.
    pub(crate) async fn keep_findable(&self) {
        let mut news = self.0.live.listen_for_all();
        while let Some(changed) = news.next().await {
            let is_ours = match &changed {
                Changed::Everything => true,
                Changed::Topics(topics) => topics.contains(POSTS) || topics.contains(TALK),
            };
            if is_ours {
                self.0.index.look_again(POSTS, Audience::Home);
                for circle in self.0.private_homes.circles().all() {
                    self.0.index.look_again(POSTS, Audience::Own(circle.id));
                }
            }
        }
    }

    /// Everything there is for these people, the newest first, each with a number for how it is now. A note that is no
    /// longer on the wall would be a wrong answer to where somebody is.
    async fn versions(&self, audience: Audience, only: Option<&[Uuid]>) -> Result<Vec<(Uuid, u64)>> {
        let versions: Vec<(Uuid, i64)> = sqlx::query_as(
            "select id, hashtextextended(concat_ws(chr(31), home, name, text, at, is_note, said), 0) from (
                 select p.id, null::uuid as home, p.name, p.text, p.at, p.is_note,
                        (select string_agg(concat_ws(chr(31), c.id, c.home, c.name, c.text), chr(31) order by c.id)
                         from comments c where c.item = p.id) as said
                 from posts p where p.removed_at is null and p.circle is not distinct from $2
                 union all
                 select p.id, p.home, p.name, p.text, p.at, false,
                        (select string_agg(concat_ws(chr(31), c.id, c.who, c.text), chr(31) order by c.id)
                         from comments_elsewhere c where c.home = p.home and c.item = p.theirs)
                 from posts_elsewhere p where $2::uuid is null
             ) p
             where $1::uuid[] is null or id = any($1) order by at desc, id desc",
        )
        .bind(only)
        .bind(circle(audience))
        .fetch_all(&self.0.pool)
        .await?;
        Ok(versions.into_iter().map(|(id, version)| (id, version.cast_unsigned())).collect())
    }

    async fn things(&self, audience: Audience, ids: &[Uuid]) -> Result<Vec<Thing>> {
        // Before the posts themselves. If one changes in between, it is read once more.
        let versions: HashMap<Uuid, u64> = self.versions(audience, Some(ids)).await?.into_iter().collect();
        let rows: Vec<Row> = sqlx::query_as(posts!("where id = any($2)"))
            .bind(circle(audience).as_slice())
            .bind(ids)
            .fetch_all(&self.0.pool)
            .await?;
        // All of them see the same, and who looks only matters for what is new and what is theirs.
        let anybody = Me { user: Uuid::nil(), person: Uuid::nil(), is_owner: false };
        let posts = self.show(&anybody, rows, jiff::Timestamp::now().to_sqlx()).await?;
        Ok(posts.into_iter().filter_map(|post| Some(thing(*versions.get(&post.id)?, post))).collect())
    }
}

/// The group whose shelf it is. None for the one of the family.
fn circle(audience: Audience) -> Option<Uuid> {
    match audience {
        Audience::Home => None,
        Audience::Own(id) => Some(id),
    }
}

fn thing(version: u64, post: Post) -> Thing {
    // What people say about a post is found and read together with it, so one of them from another home is enough.
    let comments = &post.talk.comments;
    let is_outside = post.author.home.is_some() || comments.iter().any(|comment| comment.author.home.is_some());
    let within = match post.author.home {
        Some(home) => format!("{}, {home}", post.author.name),
        None => post.author.name,
    };
    let title = title(&post.text);
    let photos = post.photos.iter().map(|photo| photo.id);
    let with = [post.author.id].into_iter().chain(photos).collect();
    let said = post.talk.comments.into_iter().map(|comment| Part {
        name: Some(comment.author.name),
        id: Some(comment.id),
        text: comment.text,
        ..Part::default()
    });
    Thing {
        key: Key::new(POSTS, post.id),
        version,
        kind: if post.note.is_some() { "note" } else { "post" }.into(),
        title,
        within,
        parts: [Part::from(post.text)].into_iter().chain(said).collect(),
        at: Some(post.at),
        labels: is_outside.then(|| OUTSIDE.into()).into_iter().collect(),
        with,
    }
}

/// They stand on the shelf of the family or on that of a group. Nobody has posts of their own.
impl Source for Posts {
    fn name(&self) -> &'static str {
        POSTS
    }

    /// Notes on the wall stand there as posts, too. What the AI calls a note is something else, and found by itself.
    fn kinds(&self) -> &'static [&'static str] {
        // Notes on the wall are among the entities as posts. Those that are called notes there are the assistant's.
        &["post"]
    }

    fn list(&self, audience: Audience) -> BoxFuture<'_, anyhow::Result<Vec<(Uuid, u64)>>> {
        Box::pin(async move { Ok(self.versions(audience, None).await?) })
    }

    fn read<'a>(&'a self, audience: Audience, ids: &'a [Uuid]) -> BoxFuture<'a, anyhow::Result<Vec<Thing>>> {
        Box::pin(async move { Ok(self.things(audience, ids).await?) })
    }

    fn still_there<'a>(&'a self, audience: Audience, ids: &'a [Uuid]) -> BoxFuture<'a, anyhow::Result<Vec<Uuid>>> {
        Box::pin(async move {
            let there = "select id from posts
                         where id = any($1) and removed_at is null and circle is not distinct from $2
                         union all select id from posts_elsewhere where id = any($1) and $2::uuid is null";
            Ok(sqlx::query_scalar(there).bind(ids).bind(circle(audience)).fetch_all(&self.0.pool).await?)
        })
    }
}

#[cfg(test)]
mod tests {
    use hub_protocol::{Comment, Talk, Who};
    use jiff::Timestamp;

    use super::*;

    fn who(home: Option<&str>) -> Who {
        Who { id: Uuid::now_v7(), name: "Kari".into(), home: home.map(Into::into) }
    }

    fn post(author: Option<&str>, comments: &[Option<&str>]) -> Post {
        let comments = comments.iter().map(|&home| Comment {
            id: Uuid::now_v7(),
            author: who(home),
            text: "Nice".into(),
            at: Timestamp::UNIX_EPOCH,
            removable: false,
            waits: false,
        });
        Post {
            id: Uuid::now_v7(),
            author: who(author),
            text: "The key is under the *red* stone".into(),
            photos: Vec::new(),
            extras: Vec::new(),
            at: Timestamp::UNIX_EPOCH,
            edited: false,
            audience: hub_protocol::Audience::Home,
            homes: Vec::new(),
            is_mine: false,
            is_new: false,
            talk: Talk { comments: comments.collect(), ..Talk::default() },
            note: None,
        }
    }

    #[test]
    fn words_of_other_homes_are_marked() {
        let is_outside = |post| thing(0, post).labels.iter().any(|label| label == OUTSIDE);
        assert!(!is_outside(post(None, &[])));
        assert!(!is_outside(post(None, &[None])));
        assert!(is_outside(post(None, &[None, Some("The Hansens")])));
        assert!(is_outside(post(Some("The Hansens"), &[None])));
    }
}
