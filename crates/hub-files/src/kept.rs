//! Previews of photos from other homes, kept for a while once somebody here has looked at them. So they are there at once
//! the next time, and also while the other home is offline.
//!
//! The photos themselves stay where they are. Who may see one is only said by the list that the other home sent: each
//! preview hangs on its entry there and goes with it, whether the photo changed, is no longer shared, or the connection
//! ended. The previews are in a folder of their own, in no backup, and nothing else in the hub looks at them.

use std::collections::HashSet;

use axum::{
    body::{Body, to_bytes},
    http::HeaderMap,
    response::Response,
};
use futures::{StreamExt, stream};
use hub_blobs::{BlobId, ByteStream};
use hub_homes::HomesError;
use hub_protocol::PreviewSize;
use uuid::Uuid;

use crate::{
    Files, Result,
    elsewhere::Want,
    items::{blob_id, preview_name},
    routes::picture,
};

/// In bytes. Enough for some 10,000 photos.
const MOST: i64 = 3_000_000_000;
/// One that is larger is none.
const LONGEST: usize = 8 << 20;
/// After so many days without a word, the other home may have ended the sharing, and could not say so.
const SILENCE: i32 = 30;

impl Files {
    pub(crate) async fn preview_elsewhere(&self, id: Uuid, size: PreviewSize) -> Result<Response> {
        // The sharpest ones are large, and apps make do with the next best.
        if size == PreviewSize::Screen {
            return self.fetch(id, Want::Preview(size), &HeaderMap::new()).await;
        }
        if let Some(kept) = self.kept_preview(id, size).await? {
            return Ok(picture(kept));
        }
        let (parts, body) = self.fetch(id, Want::Preview(size), &HeaderMap::new()).await?.into_parts();
        let jpeg = to_bytes(body, LONGEST).await.map_err(|_| HomesError::Nonsense)?;
        if let Err(error) = self.keep_preview(id, size, jpeg.clone()).await {
            tracing::warn!(%error, "a preview from another home is not kept");
        }
        Ok(Response::from_parts(parts, Body::from(jpeg)))
    }

    async fn kept_preview(&self, id: Uuid, size: PreviewSize) -> Result<Option<ByteStream>> {
        // The same photo can be in a post and in an album as well.
        let kept: Option<(Uuid, Vec<u8>, bool)> = sqlx::query_as(
            "select p.item, p.blob, p.used_at < now() - interval '1 day'
             from items_elsewhere asked
             join albums_elsewhere its on its.id = asked.album
             join items_elsewhere i on i.theirs = asked.theirs and i.about ->> 'picture' = asked.about ->> 'picture'
             join albums_elsewhere a on a.id = i.album and a.home = its.home
             join previews_elsewhere p on p.item = i.id
             where asked.id = $1 and p.size = $2
             limit 1",
        )
        .bind(id)
        .bind(preview_name(size))
        .fetch_optional(&self.0.pool)
        .await?;
        let Some((item, blob, is_long_ago)) = kept else { return Ok(None) };
        let key = self.key(self.audience_of(None).await?).await?;
        let read = match self.0.from_others.read(&blob_id(&blob)?, &key, 0..u64::MAX).await {
            Ok(read) => read,
            // Somebody emptied the folder, or the hub was brought back from a backup.
            Err(hub_blobs::Error::NotFound(_)) => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        if is_long_ago {
            sqlx::query("update previews_elsewhere set used_at = now() where item = $1 and size = $2")
                .bind(item)
                .bind(preview_name(size))
                .execute(&self.0.pool)
                .await?;
        }
        Ok(Some(read))
    }

    async fn keep_preview(&self, id: Uuid, size: PreviewSize, jpeg: bytes::Bytes) -> Result<()> {
        let (key, len) = (self.key(self.audience_of(None).await?).await?, jpeg.len());
        let stored = self.0.from_others.put(&key, stream::iter([Ok(jpeg)]).boxed()).await?;
        sqlx::query(
            "insert into previews_elsewhere (item, size, blob, len)
             select id, $2, $3, $4 from items_elsewhere where id = $1
             on conflict (item, size) do update set blob = excluded.blob, len = excluded.len, used_at = now()",
        )
        .bind(id)
        .bind(preview_name(size))
        .bind(stored.id.as_bytes())
        .bind(len as i64)
        .execute(&self.0.pool)
        .await?;
        Ok(())
    }

    /// Deletes the previews that nobody may see any more, and the oldest ones if there are too many.
    pub(crate) async fn tidy_kept(&self) -> Result<()> {
        let silent = self.0.homes.silent_for(SILENCE).await?;
        sqlx::query(
            "delete from previews_elsewhere p using items_elsewhere i, albums_elsewhere a
             where i.id = p.item and a.id = i.album and a.home = any($1)",
        )
        .bind(silent)
        .execute(&self.0.pool)
        .await?;
        sqlx::query(
            "delete from previews_elsewhere p using (
                 select item, size, sum(len) over (order by used_at desc, item, size) as until_here
                 from previews_elsewhere) all_of_them
             where all_of_them.item = p.item and all_of_them.size = p.size and until_here > $1",
        )
        .bind(MOST)
        .execute(&self.0.pool)
        .await?;
        // One that arrives right now may go as well. Then it is fetched again.
        let there = self.0.from_others.list().await?;
        let needed: Vec<Vec<u8>> =
            sqlx::query_scalar("select blob from previews_elsewhere").fetch_all(&self.0.pool).await?;
        let needed: HashSet<BlobId> = needed.iter().filter_map(|blob| blob_id(blob).ok()).collect();
        for (blob, _) in there.into_iter().filter(|(blob, _)| !needed.contains(blob)) {
            self.0.from_others.delete(&blob).await?;
        }
        Ok(())
    }
}
