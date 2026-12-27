use hub_home::Entry;
use hub_postgres::trash;
use jiff_sqlx::ToSqlx;
use uuid::Uuid;

use crate::{Files, Result, items::blob_id};

impl Files {
    /// Empties what has been in the trash for 30 days, such as files and comments, and uploads nobody continued for a week.
    ///
    /// Household files stay longer while a restore point from before they were trashed exists. Bringing it back would
    /// otherwise show photos that are gone.
    pub(crate) async fn sweep(&self) -> Result<()> {
        let oldest = self.0.restore_points.list().await?.into_iter().map(|point| point.created_at).min();
        let deleted: Vec<(Uuid, Vec<Uuid>)> = sqlx::query_as(
            "with deleted as (
                 delete from items i using audiences a
                 where a.id = i.audience and i.trashed_at < now() - interval '30 days'
                   and (a.owner is not null or $1::timestamptz is null or i.trashed_at < $1)
                 returning i.audience, i.id)
             select audience, array_agg(id) from deleted group by audience",
        )
        .bind(oldest.map(|time| time.to_sqlx()))
        .fetch_all(&self.0.pool)
        .await?;
        for (audience, items) in deleted {
            self.0.contacts.forget_photos(&items).await?;
            let said = Entry::hub("trash", "Deleted items from the trash permanently");
            let said = said.because("They were in the trash for 30 days").counting(items.len() as u64, "item", "items");
            self.say(audience, said).await?;
        }
        self.forget_versions().await?;
        self.home_changed();
        // Albums and comments that somebody deleted, and what Activity says about files.
        trash::forget(&self.0.pool).await?;

        let stale: Vec<(Uuid, String)> =
            sqlx::query_as("select id, name_there from uploads where created_at < now() - interval '7 days'")
                .fetch_all(&self.0.pool)
                .await?;
        for (id, name) in stale {
            self.0.store.cancel_upload(&name).await?;
            sqlx::query("delete from uploads where id = $1").bind(id).execute(&self.0.pool).await?;
        }
        self.remove_unused_blobs().await
    }

    /// Deletes the bytes nothing refers to any more. The database forgets them first: if the power goes out in
    /// between, a little space is wasted, but nothing points to a file that is not there.
    pub(crate) async fn remove_unused_blobs(&self) -> Result<()> {
        let unused: Vec<Vec<u8>> = sqlx::query_scalar(
            "select id from blobs b where not exists (select from items i where i.blob = b.id)
               and b.keep_until <= now()",
        )
        .fetch_all(&self.0.pool)
        .await?;
        for blob in unused {
            let mut tx = self.0.pool.begin().await?;
            let previews: Vec<Vec<u8>> = sqlx::query_scalar("select blob from previews where source = $1")
                .bind(&blob)
                .fetch_all(&mut *tx)
                .await?;
            // If something started to refer to it just now, the database refuses, and it stays.
            let deleted = sqlx::query("delete from blobs where id = $1 and keep_until <= now()")
                .bind(&blob)
                .execute(&mut *tx)
                .await;
            match deleted {
                Ok(done) if done.rows_affected() == 1 => {
                    sqlx::query("insert into deleted_blobs (id) values ($1)").bind(&blob).execute(&mut *tx).await?;
                    tx.commit().await?;
                }
                Ok(_) => continue,
                Err(sqlx::Error::Database(error)) if error.is_foreign_key_violation() => continue,
                Err(error) => return Err(error.into()),
            }
            for file in previews.iter().chain([&blob]) {
                self.0.store.delete(&blob_id(file)?).await?;
            }
        }
        Ok(())
    }
}
