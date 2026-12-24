use hub_protocol::{ChangePost, NewPost, Post, Posts};
use reqwest::Method;
use uuid::Uuid;

use crate::{Error, Session, hub::read};

impl Session {
    /// The newest posts, here and from the homes of friends.
    pub async fn posts(&self, count: u32) -> Result<Posts, Error> {
        self.get(&format!("/posts?count={count}")).await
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

    pub async fn delete_post(&self, id: Uuid) -> Result<(), Error> {
        self.send(Method::DELETE, &format!("/posts/{id}"), |request| request).await.map(drop)
    }

    /// This user has seen all posts there are.
    pub async fn saw_posts(&self) -> Result<(), Error> {
        self.send(Method::PUT, "/posts/looked", |request| request).await.map(drop)
    }
}
