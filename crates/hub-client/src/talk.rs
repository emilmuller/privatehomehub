use hub_protocol::{Comment, NewComment, SaidSince, changes::DeletedBy};
use jiff::Timestamp;
use reqwest::Method;
use uuid::Uuid;

use crate::{Error, Session, hub::read};

/// Something that people can talk about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Topic {
    File(Uuid),
    Post(Uuid),
}

/// All things of one kind that people can talk about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Topics {
    Files,
    Posts,
}

impl Topic {
    pub fn id(self) -> Uuid {
        match self {
            Self::File(id) | Self::Post(id) => id,
        }
    }

    fn path(self, rest: &str) -> String {
        match self {
            Self::File(id) => format!("/files/{id}{rest}"),
            Self::Post(id) => format!("/posts/{id}{rest}"),
        }
    }
}

/// Hearts and comments.
impl Session {
    /// Everybody who sees the thing sees the comment.
    pub async fn add_comment(&self, about: Topic, text: &str) -> Result<Comment, Error> {
        self.add_comment_as(about, Uuid::now_v7(), text).await
    }

    /// For apps that show the comment before the hub has it. Saying it again with the same id does nothing more.
    pub async fn add_comment_as(&self, about: Topic, id: Uuid, text: &str) -> Result<Comment, Error> {
        self.post(&about.path("/comments"), &NewComment { id: Some(id), text: text.into() }).await
    }

    /// Undoing the change that comes back restores it.
    pub async fn remove_comment(&self, about: Topic, comment: Uuid) -> Result<DeletedBy, Error> {
        let path = about.path(&format!("/comments/{comment}"));
        read(self.send(Method::DELETE, &path, |request| request).await?).await
    }

    /// Shows everyone who sees the thing that this user loves it, or not any more.
    pub async fn set_heart(&self, about: Topic, loved: bool) -> Result<(), Error> {
        let method = if loved { Method::PUT } else { Method::DELETE };
        self.send(method, &about.path("/heart"), |request| request).await.map(drop)
    }

    /// What others said to this user since then. Without a moment, it only says which one is now.
    pub async fn said_since(&self, about: Topics, since: Option<Timestamp>) -> Result<SaidSince, Error> {
        let things = match about {
            Topics::Files => "files",
            Topics::Posts => "posts",
        };
        let since = since.map(|since| format!("?since={since}")).unwrap_or_default();
        self.get(&format!("/{things}/said{since}")).await
    }
}
