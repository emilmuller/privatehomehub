use hub_home::{Home, HomeError};
use uuid::Uuid;

use crate::{Files, Result};

impl Files {
    /// Call after changing the names, audiences or existence of files and albums. The change is safe already, this
    /// only makes it show up in the hub's database sooner.
    pub(crate) fn home_changed(&self) {
        self.0.home_changed.notify_one();
    }

    /// Tells everyone's things in the hub about files and albums, up to date with
    /// [`home_rows`](../migrations/0002_homes_and_search.sql). Those of one audience do not hold up the others.
    pub(crate) async fn update_homes(&self) -> Result<()> {
        let audiences: Vec<(Uuid, Option<Uuid>, Option<i64>)> = sqlx::query_as(
            "select id, owner, home_copy from audiences a where exists (select from home_rows where audience = a.id)",
        )
        .fetch_all(&self.0.pool)
        .await?;
        let (mut homes, mut result) = (Vec::new(), Ok(()));
        for (audience, owner, copy) in audiences {
            let known = async {
                let home = match owner {
                    None => self.0.home.clone(),
                    Some(user) => self.0.private_homes.open(user).await?.home,
                };
                self.look_for_copy(audience, &home, copy).await?;
                Ok(home)
            };
            match known.await {
                Ok(home) => homes.push((audience, home)),
                Err(error) => result = result.and(Err(error)),
            }
        }
        // What some have no longer can be with others now, and nothing is with both.
        for is_there in [false, true] {
            for (audience, home) in &homes {
                result = result.and(self.update_home(*audience, home, is_there).await);
            }
        }
        result
    }

    /// Everything is told again if the hub has got a new database.
    async fn look_for_copy(&self, audience: Uuid, home: &Home, known: Option<i64>) -> Result<()> {
        let copy: i64 = sqlx::query_scalar("select oid::bigint from pg_database where datname = current_database()")
            .fetch_one(&mut *home.connection().await?)
            .await?;
        if known == Some(copy) {
            return Ok(());
        }
        let mut tx = self.0.pool.begin().await?;
        sqlx::query("update home_rows set settled = 0 where audience = $1").bind(audience).execute(&mut *tx).await?;
        sqlx::query("update audiences set home_copy = $2 where id = $1")
            .bind(audience)
            .bind(copy)
            .execute(&mut *tx)
            .await?;
        Ok(tx.commit().await?)
    }

    async fn update_home(&self, audience: Uuid, home: &Home, is_there: bool) -> Result<()> {
        let mut connection = home.connection().await?;
        loop {
            type Rows = Vec<(Uuid, String, String, i64)>;
            let rows: Rows = sqlx::query_as(
                "select id, kind, name, version from home_rows
                 where audience = $1 and present = $2 and settled < version limit 1000",
            )
            .bind(audience)
            .bind(is_there)
            .fetch_all(&self.0.pool)
            .await?;
            if rows.is_empty() {
                return Ok(());
            }
            let ids: Vec<Uuid> = rows.iter().map(|row| row.0).collect();
            // Everything in here can be done twice, so it does not matter if the hub stops before taking note.
            if is_there {
                sqlx::query(
                    "insert into entities (id, kind, name) select * from unnest($1::uuid[], $2::text[], $3::text[])
                     on conflict (id) do update set kind = excluded.kind, name = excluded.name",
                )
                .bind(&ids)
                .bind(rows.iter().map(|row| row.1.as_str()).collect::<Vec<_>>())
                .bind(rows.iter().map(|row| row.2.as_str()).collect::<Vec<_>>())
                .execute(&mut *connection)
                .await?;
            } else {
                sqlx::query("delete from entities where id = any($1)").bind(&ids).execute(&mut *connection).await?;
            }
            sqlx::query(
                "update home_rows h set settled = done.version from unnest($2::uuid[], $3::bigint[]) done (id, version)
                 where h.id = done.id and h.audience = $1",
            )
            .bind(audience)
            .bind(&ids)
            .bind(rows.iter().map(|row| row.3).collect::<Vec<_>>())
            .execute(&self.0.pool)
            .await?;
        }
    }
}

/// Files and albums have rows among the things of the hub, so that everything can be linked with them.
pub async fn furnish(home: &Home) -> std::result::Result<(), HomeError> {
    home.follows_elsewhere(&[], &["file", "folder", "photo", "video", "album"]).await
}
