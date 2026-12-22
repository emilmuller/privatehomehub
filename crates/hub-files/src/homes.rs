use hub_home::Home;
use uuid::Uuid;

use crate::{Files, Result};

impl Files {
    /// Call after changing the names, audiences or existence of files and albums. The change is safe already, this
    /// only makes it show up in the home database sooner.
    pub(crate) fn home_changed(&self) {
        self.0.home_changed.notify_one();
    }

    /// Brings all home databases up to date with [`home_rows`](../migrations/0002_homes_and_search.sql). One that
    /// cannot be used now, or that the AI has reshaped too much, does not hold up the others.
    pub(crate) async fn update_homes(&self) -> Result<()> {
        let audiences: Vec<(Uuid, Option<Uuid>, Option<i64>)> = sqlx::query_as(
            "select id, owner, home_copy from audiences a where exists (select from home_rows where audience = a.id)",
        )
        .fetch_all(&self.0.pool)
        .await?;
        let mut result = Ok(());
        for (audience, owner, copy) in audiences {
            let updated = async {
                let home = match owner {
                    None => self.0.home.clone(),
                    Some(user) => self.0.private_homes.open(user).await?.home,
                };
                self.update_home(audience, &home, copy).await
            };
            result = result.and(updated.await);
        }
        result
    }

    async fn update_home(&self, audience: Uuid, home: &Home, known: Option<i64>) -> Result<()> {
        let mut connection = home.connection().await?;
        let copy: i64 = sqlx::query_scalar("select oid::bigint from pg_database where datname = current_database()")
            .fetch_one(&mut *connection)
            .await?;
        if known != Some(copy) {
            let mut tx = self.0.pool.begin().await?;
            sqlx::query("update home_rows set settled = 0 where audience = $1")
                .bind(audience)
                .execute(&mut *tx)
                .await?;
            sqlx::query("update audiences set home_copy = $2 where id = $1")
                .bind(audience)
                .bind(copy)
                .execute(&mut *tx)
                .await?;
            tx.commit().await?;
        }
        loop {
            type Rows = Vec<(Uuid, String, String, bool, i64)>;
            let rows: Rows = sqlx::query_as(
                "select id, kind, name, present, version from home_rows
                 where audience = $1 and settled < version limit 1000",
            )
            .bind(audience)
            .fetch_all(&self.0.pool)
            .await?;
            if rows.is_empty() {
                return Ok(());
            }
            let gone: Vec<Uuid> = rows.iter().filter(|row| !row.3).map(|row| row.0).collect();
            let there = || rows.iter().filter(|row| row.3);
            // Everything in here can be done twice, so it does not matter if the hub stops before taking note.
            sqlx::query("delete from entities where id = any($1)").bind(gone).execute(&mut *connection).await?;
            sqlx::query(
                "insert into entities (id, kind, name) select * from unnest($1::uuid[], $2::text[], $3::text[])
                 on conflict (id) do update set kind = excluded.kind, name = excluded.name",
            )
            .bind(there().map(|row| row.0).collect::<Vec<_>>())
            .bind(there().map(|row| row.1.as_str()).collect::<Vec<_>>())
            .bind(there().map(|row| row.2.as_str()).collect::<Vec<_>>())
            .execute(&mut *connection)
            .await?;
            sqlx::query(
                "update home_rows h set settled = done.version from unnest($2::uuid[], $3::bigint[]) done (id, version)
                 where h.id = done.id and h.audience = $1",
            )
            .bind(audience)
            .bind(rows.iter().map(|row| row.0).collect::<Vec<_>>())
            .bind(rows.iter().map(|row| row.4).collect::<Vec<_>>())
            .execute(&self.0.pool)
            .await?;
        }
    }
}
