//! What backups need to know. None of it says what a file is or whose it is.

use std::collections::HashSet;

use futures::future::BoxFuture;
use hub_blobs::{BlobId, Candidate, Inventory, Ledger, Store};

use crate::{Files, Result, items::blob_id};

impl Files {
    /// Where the files are. Only for copying and checking: names and permissions are in here.
    pub fn store(&self) -> &Store {
        &self.0.store
    }

    /// Previews are left out, because they can be made again.
    async fn inventory(&self) -> Result<Inventory> {
        let rows: Vec<(Vec<u8>, i64, i64)> =
            sqlx::query_as("select id, extract(epoch from added_at)::bigint, len from blobs")
                .fetch_all(&self.0.pool)
                .await?;
        let deleted: Vec<Vec<u8>> = sqlx::query_scalar("select id from deleted_blobs").fetch_all(&self.0.pool).await?;
        let blobs = rows.iter().map(|(id, added, _)| Ok(Candidate { id: blob_id(id)?, added: *added as u64 }));
        Ok(Inventory {
            blobs: blobs.collect::<Result<_>>()?,
            bytes: rows.iter().map(|row| row.2 as u64).sum(),
            deleted: deleted.iter().map(|id| blob_id(id)).collect::<Result<_>>()?,
        })
    }

    /// Makes the previews again that are gone, such as after restoring a hub. `present` is what the store had a moment
    /// ago.
    pub async fn redo_previews(&self, present: &HashSet<BlobId>) -> Result<()> {
        let previews: Vec<(Vec<u8>, Vec<u8>)> =
            sqlx::query_as("select source, blob from previews").fetch_all(&self.0.pool).await?;
        let mut without = HashSet::new();
        for (source, blob) in &previews {
            let (id, original) = (blob_id(blob)?, blob_id(source)?);
            // Without the original there is nothing to make it from yet.
            if !present.contains(&id) && !self.0.store.contains(&id).await? && self.0.store.contains(&original).await? {
                without.insert(original);
            }
        }
        self.queue_previews(without).await
    }

    /// These files were missing and are there again. Whatever could not be done with them until now gets another try.
    pub async fn are_back(&self, blobs: &[BlobId]) -> Result<()> {
        let sources: Vec<&[u8]> = blobs.iter().map(|id| id.as_bytes().as_slice()).collect();
        for again in [
            "update preview_jobs set tries = 0 where blob = any($1)",
            "update texts set tries = 0 where source = any($1)",
            "update taken_apart set tries = 0 where item in (select id from items where blob = any($1))",
        ] {
            sqlx::query(again).bind(&sources).execute(&self.0.pool).await?;
        }
        let previews: Vec<(Vec<u8>, Vec<u8>)> =
            sqlx::query_as("select source, blob from previews where source = any($1)")
                .bind(&sources)
                .fetch_all(&self.0.pool)
                .await?;
        let mut without = HashSet::new();
        for (source, blob) in &previews {
            if !self.0.store.contains(&blob_id(blob)?).await? {
                without.insert(blob_id(source)?);
            }
        }
        self.queue_previews(without).await
    }

    /// What is there now stays until the new previews are made. Its glimpses are still good.
    async fn queue_previews(&self, of: HashSet<BlobId>) -> Result<()> {
        let sources: Vec<&[u8]> = of.iter().map(|id| id.as_bytes().as_slice()).collect();
        sqlx::query(
            "insert into preview_jobs (blob) select id from blobs where id = any($1)
             on conflict (blob) do update set tries = 0",
        )
        .bind(&sources)
        .execute(&self.0.pool)
        .await?;
        self.0.new_pictures.notify_one();
        Ok(())
    }
}

impl Ledger for Files {
    fn inventory(&self) -> BoxFuture<'_, std::result::Result<Inventory, Box<dyn std::error::Error + Send + Sync>>> {
        Box::pin(async { Ok(Self::inventory(self).await?) })
    }
}
