//! All photos and videos at once, but only what it takes to lay them out, and what has changed since. See
//! `0021_changes_on_the_wall.sql`.

use hub_protocol::{Photos, WallPhoto};
use jiff_sqlx::Timestamp as SqlTimestamp;
use uuid::Uuid;

use crate::{Files, Result, Viewer};

/// With more changes than this, everything is sent again.
const MANY: i64 = 20_000;

#[derive(sqlx::FromRow)]
struct Row {
    id: Uuid,
    audience: Uuid,
    video: bool,
    seconds: Option<f32>,
    width: Option<i32>,
    height: Option<i32>,
    taken_at: SqlTimestamp,
    glimpse: Option<Vec<u8>>,
}

/// `select` for [`Row`], to be continued with a condition on `i`.
macro_rules! rows {
    ($rest:literal) => {
        concat!(
            "select i.id, i.audience, i.kind = 'video' as video, i.seconds, i.width, i.height, i.taken_at, p.glimpse
             from items i left join previews p on p.source = i.blob and p.size = 'small'
             where i.audience = any($1) and i.kind in ('photo', 'video') and i.trashed_at is null
               and (i.parent = any(array(select id from out_of_photos))) is not true ",
            $rest
        )
    };
}

impl Files {
    /// What has changed since the reply with the cursor `since`, or else all photos, newest first. With `newest`, no more
    /// than that many, so that an app has something to show at once.
    pub async fn wall(&self, viewer: &Viewer, since: Option<&str>, newest: Option<u32>) -> Result<Photos> {
        self.0.eyes.wake();
        let (mut tx, moment, mut since) = self.moment(since).await?;
        if let Some(from) = since {
            // What happens to a folder can concern everything in it.
            let too_much: bool = sqlx::query_scalar(
                "select exists (select from items where audience = any($1) and kind = 'folder' and changed >= $2::xid8)
                     or (select count(*) from (
                             select from items where audience = any($1) and changed >= $2::xid8 limit $3
                         ) many) >= $3",
            )
            .bind(viewer.audiences())
            .bind(from.to_string())
            .bind(MANY)
            .fetch_one(&mut *tx)
            .await?;
            since = since.filter(|_| !too_much);
        }
        let show = |row: Row| WallPhoto {
            id: row.id,
            space: viewer.space(row.audience),
            video: row.video,
            seconds: row.seconds,
            width: row.width.map(|n| n as u32),
            height: row.height.map(|n| n as u32),
            taken_at: row.taken_at.to_jiff(),
            glimpse: row.glimpse.map(Into::into),
        };
        let Some(since) = since else {
            let most = newest.map(i64::from);
            let rows: Vec<Row> = sqlx::query_as(rows!("order by i.taken_at desc, i.id desc limit $2"))
                .bind(viewer.audiences())
                .bind(most)
                .fetch_all(&mut *tx)
                .await?;
            let complete = most.is_none_or(|most| (rows.len() as i64) < most);
            let photos = rows.into_iter().map(show).collect();
            return Ok(Photos { cursor: complete.then_some(moment), complete, photos, gone: vec![] });
        };

        let changed: Vec<Uuid> = sqlx::query_scalar(
            "select id from items where audience = any($1) and changed >= $2::xid8
             union
             select i.id from previews p join items i on i.blob = p.source
             where p.size = 'small' and p.changed >= $2::xid8 and i.audience = any($1)
             union
             select item from gone where audience = any($1) and changed >= $2::xid8",
        )
        .bind(viewer.audiences())
        .bind(since.to_string())
        .fetch_all(&mut *tx)
        .await?;
        let rows: Vec<Row> = sqlx::query_as(rows!("and i.id = any($2) order by i.taken_at desc, i.id desc"))
            .bind(viewer.audiences())
            .bind(&changed)
            .fetch_all(&mut *tx)
            .await?;
        let photos: Vec<WallPhoto> = rows.into_iter().map(show).collect();
        let there: std::collections::HashSet<Uuid> = photos.iter().map(|photo| photo.id).collect();
        let gone = changed.into_iter().filter(|id| !there.contains(id)).collect();
        Ok(Photos { cursor: Some(moment), complete: false, photos, gone })
    }
}
