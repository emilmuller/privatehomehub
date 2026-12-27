//! Gives every post of this home a row in `entities`, so that people and the AI can link anything to it. Only the
//! group sees that of a post for a group.

use std::time::Duration;

use hub_home::{Home, HomeError};
use uuid::Uuid;

use crate::{Posts, Result, title};

/// Somebody can delete a row by hand, and nobody tells us.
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
        let mut all = vec![(None, self.0.home.clone())];
        let query = "select distinct circle from posts where circle is not null";
        let have_posts: Vec<Uuid> = sqlx::query_scalar(query).fetch_all(&self.0.pool).await?;
        for circle in self.0.private_homes.circles().all() {
            // The last post of a group can be gone.
            let its = match have_posts.contains(&circle.id) {
                true => Some(self.0.private_homes.open(circle.id).await?),
                false => self.0.private_homes.open_if_there(circle.id).await?,
            };
            all.extend(its.map(|its| (Some(circle.id), its.home)));
        }
        let mut titled = Vec::new();
        for (circle, home) in all {
            let query = "select id, text from posts where circle is not distinct from $1";
            let posts: Vec<(Uuid, String)> = sqlx::query_as(query).bind(circle).fetch_all(&self.0.pool).await?;
            let (ids, titles): (Vec<Uuid>, Vec<String>) =
                posts.into_iter().map(|(id, text)| (id, title(&text))).unzip();
            // First everywhere, because others can see it now.
            sqlx::query("delete from entities where kind = 'post' and id <> all($1)")
                .bind(&ids)
                .execute(&mut *home.connection().await?)
                .await?;
            titled.push((home, ids, titles));
        }
        for (home, ids, titles) in titled {
            sqlx::query(
                "insert into entities (id, kind, name) select id, 'post', name from unnest($1::uuid[], $2::text[]) p (id, name)
                 on conflict (id) do update set name = excluded.name where entities.name <> excluded.name",
            )
            .bind(ids)
            .bind(titles)
            .execute(&mut *home.connection().await?)
            .await?;
        }
        Ok(())
    }
}

/// Says that the rows of posts only follow what is in the books of this crate.
pub async fn furnish(home: &Home) -> std::result::Result<(), HomeError> {
    home.follows_elsewhere(&[], &["post"]).await
}
