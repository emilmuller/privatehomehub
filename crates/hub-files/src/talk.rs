//! What people say about a file.

use hub_protocol::{Comment, FileDetails, Person};
use jiff_sqlx::Timestamp;
use uuid::Uuid;

use crate::{
    Files, FilesError, Result, Viewer,
    items::{Item, items},
};

/// Characters in a comment.
const LONGEST: usize = 2000;

impl Files {
    pub async fn details(&self, viewer: &Viewer, id: Uuid) -> Result<FileDetails> {
        let file = self.file(viewer, id).await?;
        if file.home.is_some() {
            return Ok(FileDetails::only(file));
        }
        let pool = &self.0.pool;
        let albums = sqlx::query_scalar("select album from album_items where item = $1").bind(id).fetch_all(pool);
        let hearts = sqlx::query_as::<_, (Uuid, String)>("select person, name from hearts where item = $1 order by at")
            .bind(id)
            .fetch_all(pool);
        let comments = sqlx::query_as::<_, (Uuid, Uuid, String, String, Timestamp)>(
            "select id, person, name, text, at from comments where item = $1 order by at, id",
        )
        .bind(id)
        .fetch_all(pool);
        let parts = sqlx::query_as::<_, Item>(items!("where i.parent = $1 and i.kind = 'part' order by i.id"))
            .bind(id)
            .fetch_all(pool);
        let (albums, hearts, comments, parts) = tokio::try_join!(albums, hearts, comments, parts)?;
        Ok(FileDetails {
            edited: self.edit_of(id).await?,
            tags: self.tags(viewer, id).await?,
            file,
            parts: parts.into_iter().map(|part| part.show(viewer)).collect(),
            albums,
            hearts: hearts.into_iter().map(|(id, name)| Person { id, name }).collect(),
            comments: comments
                .into_iter()
                .map(|(id, person, name, text, at)| Comment {
                    id,
                    author: Person { id: person, name },
                    text,
                    at: at.to_jiff(),
                })
                .collect(),
        })
    }

    pub async fn add_comment(&self, viewer: &Viewer, id: Uuid, text: &str) -> Result<Comment> {
        self.item(viewer, id).await?;
        let text = text.trim();
        if !(1..=LONGEST).contains(&text.chars().count()) {
            return Err(FilesError::BadRequest(format!("A comment has between 1 and {LONGEST} characters")));
        }
        let author = self.person(viewer).await?;
        let (comment, at): (Uuid, Timestamp) =
            sqlx::query_as("insert into comments (item, person, name, text) values ($1, $2, $3, $4) returning id, at")
                .bind(id)
                .bind(author.id)
                .bind(&author.name)
                .bind(text)
                .fetch_one(&self.0.pool)
                .await?;
        Ok(Comment { id: comment, author, text: text.into(), at: at.to_jiff() })
    }

    /// People can only take back what they said themselves.
    pub async fn remove_comment(&self, viewer: &Viewer, id: Uuid, comment: Uuid) -> Result<()> {
        self.item(viewer, id).await?;
        let removed = sqlx::query("delete from comments where id = $1 and item = $2 and person = $3")
            .bind(comment)
            .bind(id)
            .bind(viewer.person)
            .execute(&self.0.pool)
            .await?;
        if removed.rows_affected() == 0 { Err(FilesError::NotFound) } else { Ok(()) }
    }

    pub async fn add_heart(&self, viewer: &Viewer, id: Uuid) -> Result<()> {
        self.item(viewer, id).await?;
        let person = self.person(viewer).await?;
        sqlx::query("insert into hearts (item, person, name) values ($1, $2, $3) on conflict do nothing")
            .bind(id)
            .bind(person.id)
            .bind(person.name)
            .execute(&self.0.pool)
            .await?;
        Ok(())
    }

    pub async fn remove_heart(&self, viewer: &Viewer, id: Uuid) -> Result<()> {
        self.item(viewer, id).await?;
        sqlx::query("delete from hearts where item = $1 and person = $2")
            .bind(id)
            .bind(viewer.person)
            .execute(&self.0.pool)
            .await?;
        Ok(())
    }

    pub(crate) async fn person(&self, viewer: &Viewer) -> Result<Person> {
        self.0.home.person(viewer.person).await?.ok_or(FilesError::NotFound)
    }
}
