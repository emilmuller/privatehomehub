//! What somebody chose for behind Home and the start window, and for the sign-in.

use hub_protocol::background::{Background, Scene};
use jiff::Timestamp;
use jiff_sqlx::Timestamp as SqlTimestamp;
use uuid::Uuid;

use crate::{Files, FilesError, Result, Viewer};

impl Files {
    /// What it is, and when they chose it, if they ever did.
    pub(crate) async fn background_since(&self, user: Uuid) -> Result<(Background, Option<Timestamp>)> {
        let chosen: Option<(Option<String>, Option<Uuid>, SqlTimestamp)> =
            sqlx::query_as("select scene, item, chosen_at from backgrounds where user_id = $1")
                .bind(user)
                .fetch_optional(&self.0.pool)
                .await?;
        let Some((scene, photo, at)) = chosen else { return Ok((Background::default(), None)) };
        let background = match (scene, photo) {
            (Some(scene), _) => Background::Scene(Scene::named(&scene).unwrap_or(Scene::Earth)),
            (None, Some(photo)) => Background::Photo(photo),
            (None, None) => Background::PhotoOfTheDay,
        };
        Ok((background, Some(at.to_jiff())))
    }

    pub async fn background(&self, viewer: &Viewer) -> Result<Background> {
        Ok(self.background_since(viewer.user).await?.0)
    }

    pub async fn choose_background(&self, viewer: &Viewer, background: Background) -> Result<()> {
        let (scene, photo) = match background {
            Background::PhotoOfTheDay => (None, None),
            Background::Photo(photo) => (None, Some(photo)),
            Background::Scene(scene) => (Some(scene.id()), None),
        };
        if let Some(photo) = photo {
            if self.item(viewer, photo).await?.kind != "photo" {
                return Err(FilesError::BadRequest("Only photos can be a background".into()));
            }
            // They changed their mind about it.
            self.allow_on_home(viewer, photo).await?;
        }
        sqlx::query(
            "insert into backgrounds (user_id, scene, item) values ($1, $2, $3)
             on conflict (user_id) do update
             set scene = excluded.scene, item = excluded.item, chosen_at = excluded.chosen_at",
        )
        .bind(viewer.user)
        .bind(scene)
        .bind(photo)
        .execute(&self.0.pool)
        .await?;
        Ok(())
    }
}
