//! What people say about a post.

use std::collections::HashMap;

use hub_protocol::POSTS;
use hub_talk::{Books, Me, Remark, Subject, TalkError, Thing};
use uuid::Uuid;

use crate::{News, Posts, PostsError, Wrote};

impl Subject for Posts {
    fn books(&self) -> &Books {
        &self.0.said
    }

    async fn thing(&self, me: &Me, id: Uuid) -> Result<Thing, TalkError> {
        if let Some(author) = self.author_for(me, id).await? {
            return Ok(Thing::Here { is_mine: author == me.person });
        }
        let away: Option<(Uuid, Uuid)> = sqlx::query_as("select home, theirs from posts_elsewhere where id = $1")
            .bind(id)
            .fetch_optional(&self.0.pool)
            .await?;
        away.map(|(home, theirs)| Thing::There { home, theirs }).ok_or(TalkError::NotFound)
    }

    async fn seen_by(&self, things: &[Uuid]) -> Result<HashMap<Uuid, Vec<Uuid>>, TalkError> {
        let mut shared = self.0.homes.who_sees(POSTS).await?;
        Ok(things.iter().filter_map(|thing| Some((*thing, shared.remove(&thing.to_string())?))).collect())
    }

    async fn here(&self, home: Uuid, theirs: Uuid) -> Result<Option<Uuid>, TalkError> {
        Ok(sqlx::query_scalar("select id from posts_elsewhere where home = $1 and theirs = $2")
            .bind(home)
            .bind(theirs)
            .fetch_optional(&self.0.pool)
            .await?)
    }

    async fn name(&self, person: Uuid) -> Result<String, TalkError> {
        let person = self.0.home.person(person).await.map_err(|error| TalkError::Subject(error.to_string()))?;
        Ok(person.ok_or(TalkError::NotFound)?.name)
    }

    async fn hears(&self, post: Uuid, remark: Remark<'_>) {
        let (by, id, text, at, is_back) = match remark {
            Remark::Said { by, id, text, at, is_back } => (by, id, text.to_owned(), at, is_back),
            Remark::TakenBack { id } => return (self.0.tell)(News::CommentTakenBack(id)),
        };
        let heard = async {
            let comment = Wrote { id, person: by.person, name: self.name(by.person).await?, text, at };
            self.tell_what(&self.post(by, post).await?, Some(comment), is_back);
            Ok::<_, PostsError>(())
        };
        if let Err(error) = heard.await {
            tracing::warn!("Nobody told the assistant about a comment: {error}");
        }
    }
}
