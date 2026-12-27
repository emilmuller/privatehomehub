//! Gives every post of this home a row in `entities`, so that people and the AI can link anything to it. That of a post
//! for a group is in the database of the group.

use std::time::Duration;

use hub_home::Home;
use uuid::Uuid;

use crate::{Posts, Result, title};

/// The home database can go back to an earlier version, and nobody tells us.
const ROUND: Duration = Duration::from_secs(15 * 60);

impl Posts {
    pub(crate) async fn keep_entities(&self) {
        loop {
            if let Err(error) = self.update_entities().await {
                tracing::warn!(%error, "posts are missing among the things the hub knows");
            }
            if let Err(error) = self.forget_deleted().await {
                tracing::warn!(%error, "deleted posts could not be forgotten");
            }
            _ = tokio::time::timeout(ROUND, self.0.entities_behind.notified()).await;
        }
    }

    async fn update_entities(&self) -> Result<()> {
        self.update_entities_in(&self.0.home, None).await?;
        let query = "select distinct circle from posts where circle is not null";
        let have_posts: Vec<Uuid> = sqlx::query_scalar(query).fetch_all(&self.0.pool).await?;
        for circle in self.0.private_homes.circles().all() {
            // The last post of a group can be gone.
            let its = match have_posts.contains(&circle.id) {
                true => Some(self.0.private_homes.open(circle.id).await?),
                false => self.0.private_homes.open_if_there(circle.id).await?,
            };
            if let Some(its) = its {
                self.update_entities_in(&its.home, Some(circle.id)).await?;
            }
        }
        Ok(())
    }

    async fn update_entities_in(&self, home: &Home, circle: Option<Uuid>) -> Result<()> {
        let posts: Vec<(Uuid, String)> =
            sqlx::query_as("select id, text from posts where circle is not distinct from $1")
                .bind(circle)
                .fetch_all(&self.0.pool)
                .await?;
        let (ids, names): (Vec<Uuid>, Vec<String>) = posts.into_iter().map(|(id, text)| (id, title(&text))).unzip();
        let mut home = home.connection().await?;
        sqlx::query("delete from entities where kind = 'post' and id <> all($1)")
            .bind(&ids)
            .execute(&mut *home)
            .await?;
        sqlx::query(
            "insert into entities (id, kind, name) select id, 'post', name from unnest($1::uuid[], $2::text[]) p (id, name)
             on conflict (id) do update set name = excluded.name where entities.name <> excluded.name",
        )
        .bind(&ids)
        .bind(names)
        .execute(&mut *home)
        .await?;
        Ok(())
    }
}
