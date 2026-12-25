use hub_blobs::Key;
use hub_protocol::Audience;
use uuid::Uuid;

use crate::{Files, FilesError, Result};

/// One person looking at files. Holds the only two audiences they belong to.
#[derive(Clone, Copy, Debug)]
pub struct Viewer {
    pub user: Uuid,
    pub person: Uuid,
    pub is_owner: bool,
    household: Uuid,
    private: Uuid,
    /// Whether what they add now comes from somebody who does not live here.
    pub(crate) hands_on: bool,
}

impl Viewer {
    /// Somebody from another home, who only sees what belongs to this audience.
    pub(crate) fn guest(audience: Uuid) -> Self {
        Self {
            user: Uuid::nil(),
            person: Uuid::nil(),
            is_owner: false,
            household: audience,
            private: audience,
            hands_on: false,
        }
    }

    /// The same person, who adds something that somebody made who does not live here, such as a file from a mail. The
    /// search says so, and nobody takes what is written in there for something that the family knows.
    pub fn handing_on(self) -> Self {
        Self { hands_on: true, ..self }
    }

    pub(crate) fn audience(&self, space: Audience) -> Uuid {
        match space {
            Audience::Home => self.household,
            Audience::Private => self.private,
        }
    }

    /// For `audience = any($1)`.
    pub(crate) fn audiences(&self) -> [Uuid; 2] {
        [self.household, self.private]
    }

    pub(crate) fn space(&self, audience: Uuid) -> Audience {
        if audience == self.household { Audience::Home } else { Audience::Private }
    }
}

impl Files {
    pub async fn viewer(&self, user: Uuid, person: Uuid, is_owner: bool) -> Result<Viewer> {
        let (household, private) = tokio::try_join!(self.audience_of(None), self.audience_of(Some(user)))?;
        Ok(Viewer { user, person, is_owner, household, private, hands_on: false })
    }

    /// Nobody in particular, who only sees what belongs to everybody at home.
    pub async fn viewer_of_the_home(&self) -> Result<Viewer> {
        let household = self.audience_of(None).await?;
        Ok(Viewer::guest(household))
    }

    async fn audience_of(&self, owner: Option<Uuid>) -> Result<Uuid> {
        const FIND: &str = "select id from audiences where owner is not distinct from $1";
        if let Some(id) = sqlx::query_scalar(FIND).bind(owner).fetch_optional(&self.0.pool).await? {
            return Ok(id);
        }
        let key = self.0.key.wrap(&Key::generate()?)?;
        sqlx::query("insert into audiences (owner, wrapped_key) values ($1, $2) on conflict (owner) do nothing")
            .bind(owner)
            .bind(key)
            .execute(&self.0.pool)
            .await?;
        Ok(sqlx::query_scalar(FIND).bind(owner).fetch_one(&self.0.pool).await?)
    }

    pub(crate) async fn key(&self, audience: Uuid) -> Result<Key> {
        let wrapped: Vec<u8> = sqlx::query_scalar("select wrapped_key from audiences where id = $1")
            .bind(audience)
            .fetch_optional(&self.0.pool)
            .await?
            .ok_or(FilesError::NotFound)?;
        Ok(self.0.key.unwrap(&wrapped)?)
    }
}
