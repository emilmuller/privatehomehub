//! What backups need to know. None of it says what a file is or whose it is.

use std::collections::HashSet;

use hub_blobs::{BlobId, Candidate, Store};

use crate::{Files, Result, items::blob_id};

/// Everything that has to be backed up.
pub struct Inventory {
    pub blobs: Vec<Candidate>,
    /// Size of the original files.
    pub bytes: u64,
    /// Different whenever something was added or deleted.
    pub revision: String,
}

impl Files {
    /// Where the files are. Only for copying and checking: names and permissions are in here.
    pub fn store(&self) -> &Store {
        &self.0.store
    }

    /// Previews are left out, because they can be made again.
    pub async fn inventory(&self) -> Result<Inventory> {
        let rows: Vec<(Vec<u8>, i64, i64)> =
            sqlx::query_as("select id, extract(epoch from added_at)::bigint, len from blobs")
                .fetch_all(&self.0.pool)
                .await?;
        let bytes = rows.iter().map(|row| row.2 as u64).sum();
        let blobs = rows.iter().map(|(id, added, _)| Ok(Candidate { id: blob_id(id)?, added: *added as u64 }));
        let blobs: Vec<Candidate> = blobs.collect::<Result<_>>()?;
        let deleted: i64 = sqlx::query_scalar("select count(*) from deleted_blobs").fetch_one(&self.0.pool).await?;
        // Nothing disappears without being counted as deleted, so these two numbers never come back.
        let revision = format!("{} {deleted}", blobs.len());
        Ok(Inventory { blobs, bytes, revision })
    }

    /// Files that were deleted on purpose and must not stay in any backup.
    pub async fn deleted(&self) -> Result<HashSet<BlobId>> {
        let ids: Vec<Vec<u8>> = sqlx::query_scalar("select id from deleted_blobs").fetch_all(&self.0.pool).await?;
        ids.iter().map(|id| blob_id(id)).collect()
    }

    /// Makes previews again that are gone, such as after bringing back a hub. `present` is what the store had a moment
    /// ago.
    pub async fn redo_previews(&self, present: &HashSet<BlobId>) -> Result<()> {
        let previews: Vec<(Vec<u8>, Vec<u8>)> =
            sqlx::query_as("select source, blob from previews").fetch_all(&self.0.pool).await?;
        for (source, blob) in previews {
            let (id, original) = (blob_id(&blob)?, blob_id(&source)?);
            // Without the original there is nothing to make it from yet.
            if present.contains(&id) || self.0.store.contains(&id).await? || !self.0.store.contains(&original).await? {
                continue;
            }
            let mut tx = self.0.pool.begin().await?;
            sqlx::query("delete from previews where blob = $1").bind(&blob).execute(&mut *tx).await?;
            sqlx::query("insert into preview_jobs (blob) values ($1) on conflict (blob) do update set tries = 0")
                .bind(&source)
                .execute(&mut *tx)
                .await?;
            tx.commit().await?;
        }
        self.0.new_pictures.notify_one();
        Ok(())
    }
}
