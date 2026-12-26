//! All photos and videos at once, but only what it takes to lay them out, and what has changed since. See
//! `0021_changes_on_the_wall.sql`.

use std::collections::HashMap;

use hub_protocol::{MapArea, PhotoSort, Photos, PhotosApart, WallPhoto};
use jiff_sqlx::Timestamp as SqlTimestamp;
use uuid::Uuid;

use crate::{Files, Result, Viewer, order::sorts, tree::Moment};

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
    moves: bool,
    alike: i64,
}

/// `select` for [`Row`], to be continued with a condition on `i`.
macro_rules! rows {
    ($rest:literal) => {
        concat!(
            "select i.id, i.audience, i.kind = 'video' as video, i.seconds, i.width, i.height, i.taken_at, p.glimpse,
                    i.edit is null and (i.motion is not null or i.motion_at is not null) as moves,
                    case when i.stack = i.id then
                        (select count(*) - 1 from items s where s.stack = i.id and s.trashed_at is null)
                    else 0 end as alike
             from items i left join previews p on p.source = i.blob and p.size = 'small'
             where i.audience = any($1) and i.kind in ('photo', 'video') and i.trashed_at is null
               and (i.parent = any(array(select id from out_of_photos))) is not true
               and i.id not in (select id from motions) ",
            $rest
        )
    };
}

impl Row {
    fn show(self, viewer: &Viewer) -> WallPhoto {
        WallPhoto {
            id: self.id,
            space: viewer.space(self.audience),
            video: self.video,
            seconds: self.seconds,
            width: self.width.map(|n| n as u32),
            height: self.height.map(|n| n as u32),
            taken_at: self.taken_at.to_jiff(),
            glimpse: self.glimpse.map(Into::into),
            moves: self.moves,
            alike: self.alike.max(0) as u32,
            away: false,
            within: None,
            focus: None,
        }
    }
}

impl Files {
    pub(crate) async fn these(&self, viewer: &Viewer, ids: &[Uuid]) -> Result<HashMap<Uuid, WallPhoto>> {
        let rows: Vec<Row> = sqlx::query_as(rows!("and i.id = any($2)"))
            .bind(viewer.audiences())
            .bind(ids)
            .fetch_all(&self.0.pool)
            .await?;
        Ok(rows.into_iter().map(|row| (row.id, row.show(viewer))).collect())
    }

    /// The newest photos from a part of the map, up to its very edges.
    pub async fn photos_from(&self, viewer: &Viewer, area: MapArea) -> Result<Vec<WallPhoto>> {
        let rows: Vec<Row> = sqlx::query_as(rows!(
            "and i.latitude between $2 and $3 and i.longitude between $4 and $5
             order by i.taken_at desc, i.id desc limit 500"
        ))
        .bind(viewer.audiences())
        .bind(area.south)
        .bind(area.north)
        .bind(area.west)
        .bind(area.east)
        .fetch_all(&self.0.pool)
        .await?;
        Ok(rows.into_iter().map(|row| row.show(viewer)).collect())
    }

    /// Photos that were set apart.
    pub async fn set_apart(&self, viewer: &Viewer, sort: PhotoSort) -> Result<Vec<WallPhoto>> {
        let rows: Vec<Row> = sqlx::query_as(rows!("and i.sort = $2 order by i.taken_at desc, i.id desc"))
            .bind(viewer.audiences())
            .bind(sorts::name(sort))
            .fetch_all(&self.0.pool)
            .await?;
        Ok(rows.into_iter().map(|row| row.show(viewer)).collect())
    }

    /// How many were set apart.
    pub async fn count_apart(&self, viewer: &Viewer) -> Result<PhotosApart> {
        let (screenshots, papers): (i64, i64) = sqlx::query_as(
            "select count(*) filter (where i.sort = $2), count(*) filter (where i.sort = $3) from items i
             where i.audience = any($1) and i.kind in ('photo', 'video') and i.trashed_at is null
               and i.sort in ($2, $3)
               and (i.parent = any(array(select id from out_of_photos))) is not true
               and i.id not in (select id from motions)",
        )
        .bind(viewer.audiences())
        .bind(sorts::name(PhotoSort::Screenshot))
        .bind(sorts::name(PhotoSort::Paper))
        .fetch_one(&self.0.pool)
        .await?;
        Ok(PhotosApart { screenshots: screenshots as u32, papers: papers as u32 })
    }

    /// All that are nearly equal to a photo, together with it and the best first.
    pub async fn alike(&self, viewer: &Viewer, id: Uuid) -> Result<Vec<WallPhoto>> {
        let Some(best) = self.item(viewer, id).await?.stack else { return Ok(Vec::new()) };
        let rows: Vec<Row> = sqlx::query_as(rows!("and i.stack = $2 order by i.id = $2 desc, i.taken_at, i.id"))
            .bind(viewer.audiences())
            .bind(best)
            .fetch_all(&self.0.pool)
            .await?;
        Ok(rows.into_iter().map(|row| row.show(viewer)).collect())
    }

    /// What has changed since the reply with the cursor `since`, or else all photos, newest first. With `newest`, no more
    /// than that many, so that an app has something to show at once.
    pub async fn wall(&self, viewer: &Viewer, since: Option<&str>, newest: Option<u32>) -> Result<Photos> {
        self.0.eyes.wake();
        let Moment { mut tx, cursor: moment, mut since, .. } = self.moment(viewer, since).await?;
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
        let show = |row: Row| row.show(viewer);
        let Some(since) = since else {
            let most = newest.map(i64::from);
            let rows: Vec<Row> = sqlx::query_as(rows!(
                "and i.sort is null and (i.stack is null or i.stack = i.id) order by i.taken_at desc, i.id desc limit $2"
            ))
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
        let rows: Vec<Row> = sqlx::query_as(rows!(
            "and i.sort is null and (i.stack is null or i.stack = i.id) and i.id = any($2)
                 order by i.taken_at desc, i.id desc"
        ))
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
