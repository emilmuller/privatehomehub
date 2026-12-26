use hub_protocol::{ChangeNote, ChangePost, NewNote, NewPost, Post, Posts, Wall, changes::DeletedBy};
use reqwest::Method;
use uuid::Uuid;

use crate::{Error, Session, hub::read};

impl Session {
    /// The newest posts, here and from the homes of friends.
    pub async fn posts(&self, count: u32) -> Result<Posts, Error> {
        self.get(&format!("/posts?count={count}")).await
    }

    /// All posts there are, the newest first.
    pub async fn all_posts(&self) -> Result<Vec<Post>, Error> {
        const AT_ONCE: u32 = 200;
        let mut all: Vec<Post> = Vec::new();
        loop {
            let before = all.last().map(|post| format!("&before={}", post.id)).unwrap_or_default();
            let Posts { posts, more, .. } = self.get(&format!("/posts?count={AT_ONCE}{before}")).await?;
            let is_end = !more || posts.is_empty();
            all.extend(posts);
            if is_end {
                return Ok(all);
            }
        }
    }

    pub async fn one_post(&self, id: Uuid) -> Result<Post, Error> {
        self.get(&format!("/posts/{id}")).await
    }

    /// Everybody at home sees it, and the homes in it.
    pub async fn write_post(&self, new: &NewPost) -> Result<Post, Error> {
        self.post("/posts", new).await
    }

    pub async fn change_post(&self, id: Uuid, change: &ChangePost) -> Result<Post, Error> {
        read(self.send(Method::PATCH, &format!("/posts/{id}"), |request| request.json(change)).await?).await
    }

    /// Undoing the change that comes back restores it.
    pub async fn delete_post(&self, id: Uuid) -> Result<DeletedBy, Error> {
        read(self.send(Method::DELETE, &format!("/posts/{id}"), |request| request).await?).await
    }

    /// This user has seen all posts there are.
    pub async fn saw_posts(&self) -> Result<(), Error> {
        self.send(Method::PUT, "/posts/looked", |request| request).await.map(drop)
    }

    // The wall at home

    /// All that are on the wall now, the newest first.
    pub async fn notes(&self) -> Result<Wall, Error> {
        self.get("/wall").await
    }

    /// Everybody at home sees it, and nobody else.
    pub async fn write_note(&self, new: &NewNote) -> Result<Post, Error> {
        self.post("/wall", new).await
    }

    pub async fn change_note(&self, id: Uuid, change: &ChangeNote) -> Result<Post, Error> {
        read(self.send(Method::PATCH, &format!("/wall/{id}"), |request| request.json(change)).await?).await
    }

    /// Everybody at home can do that. The note can be put back.
    pub async fn remove_note(&self, id: Uuid) -> Result<(), Error> {
        self.send(Method::DELETE, &format!("/wall/{id}"), |request| request).await.map(drop)
    }

    /// Puts a note back that was removed. One's own post becomes a note, and other homes do not see it any more.
    pub async fn put_on_wall(&self, id: Uuid) -> Result<Post, Error> {
        read(self.send(Method::PUT, &format!("/wall/{id}"), |request| request).await?).await
    }

    /// The notes of the last weeks that are not on the wall any more, the last one first.
    pub async fn removed_notes(&self) -> Result<Vec<Post>, Error> {
        self.get("/wall/removed").await
    }
}
