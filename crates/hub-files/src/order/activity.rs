//! What the hub does to keep photos in order, as a part of Activity. Undo there is the same as on the page of the photos.

use futures::future::BoxFuture;
use hub_changes::{Asked, Elsewhere, Turned, Viewer};
use hub_protocol::{
    DeedKind,
    changes::{Change, ChangedThing, How, Said, UndoneBy},
};
use jiff::Timestamp;
use jiff_sqlx::{Timestamp as SqlTimestamp, ToSqlx};
use uuid::Uuid;

use super::kind_from;
use crate::{Files, FilesError, access};

#[derive(sqlx::FromRow)]
struct Row {
    id: Uuid,
    audience: Uuid,
    what: String,
    name: Option<String>,
    album: Option<Uuid>,
    at: SqlTimestamp,
    undone_at: Option<SqlTimestamp>,
    count: i64,
}

fn thing(row: &Row) -> Option<ChangedThing> {
    let count = row.count;
    let some = |one: &str, more: &str| if count == 1 { format!("1 {one}") } else { format!("{count} {more}") };
    let photos = |kind: &str, name: String| ChangedThing {
        id: None,
        kind: kind.into(),
        name,
        how: How::Changed,
        fields: Vec::new(),
    };
    let moved = |thing: ChangedThing, to: &str| thing.with("Moved to", None, Said::from(to));
    let grouped = |thing: ChangedThing, behind: &str| thing.with("Grouped", None, Said::from(behind));
    Some(match kind_from(&row.what)? {
        DeedKind::Album => {
            let name = row.name.clone().unwrap_or_else(|| "Album".into());
            let album = ChangedThing { id: row.album, how: How::Added, ..photos("album", name) };
            album.with("Photos", None, Said::from(count.to_string()))
        }
        DeedKind::Screenshots => moved(photos("photos", some("screenshot", "screenshots")), "Screenshots"),
        DeedKind::Papers => moved(photos("photos", some("photo", "photos")), "Documents"),
        DeedKind::Alike => grouped(photos("photos", some("similar photo", "similar photos")), "Behind the best one"),
        DeedKind::Copies => {
            grouped(photos("photos", some("duplicate photo", "duplicate photos")), "Behind the original")
        }
    })
}

impl Files {
    async fn organized(&self, viewer: &access::Viewer, asked: Asked<'_>) -> anyhow::Result<Vec<Change>> {
        let (before, most, ids): (Option<Timestamp>, i64, Option<Vec<Uuid>>) = match asked {
            Asked::Newest { before, most } => (before, most as i64, None),
            Asked::Among(ids) => (None, i64::MAX, Some(ids.to_vec())),
            Asked::Whole(id) => (None, 1, Some(vec![id])),
        };
        let rows: Vec<Row> = sqlx::query_as(
            "select d.id, d.audience, d.what, coalesce(a.name, d.name) as name, d.album, d.at, d.undone_at, there.count
             from deeds d left join albums a on a.id = d.album
             cross join lateral (
                 select count(*) filter (where d.what <> 'copies' or i.id <> all(d.bests)) as count
                 from items i where i.id = any(d.items) and i.trashed_at is null and i.audience = d.audience
             ) there
             where d.audience = any($1) and there.count > 0 and ($2::timestamptz is null or d.at < $2)
                   and ($3::uuid[] is null or d.id = any($3))
                   and (d.what <> 'album' or d.album is not null or d.undone_at is not null)
             order by d.at desc limit $4",
        )
        .bind(viewer.audiences())
        .bind(before.map(ToSqlx::to_sqlx))
        .bind(ids)
        .bind(most)
        .fetch_all(&self.0.pool)
        .await?;
        let change = |row: Row| {
            Some(Change {
                id: row.id,
                at: row.at.to_jiff(),
                by: None,
                by_assistant: true,
                home: None,
                audience: viewer.space(row.audience),
                things: vec![thing(&row)?],
                more: 0,
                undone: row.undone_at.map(|at| UndoneBy { by: None, at: at.to_jiff() }),
                can_undo: true,
            })
        };
        Ok(rows.into_iter().filter_map(change).collect())
    }
}

impl Elsewhere for Files {
    fn changes<'a>(&'a self, viewer: Viewer, asked: Asked<'a>) -> BoxFuture<'a, anyhow::Result<Vec<Change>>> {
        Box::pin(async move {
            let viewer = self.viewer(viewer.user, viewer.person, viewer.role.is_in_charge()).await?;
            self.organized(&viewer, asked).await
        })
    }

    fn turn_back(&self, viewer: Viewer, id: Uuid, again: bool) -> BoxFuture<'_, anyhow::Result<Option<Turned>>> {
        Box::pin(async move {
            let viewer = self.viewer(viewer.user, viewer.person, viewer.role.is_in_charge()).await?;
            match self.organized(&viewer, Asked::Whole(id)).await?.pop() {
                Some(change) if change.undone.is_some() == again => {}
                _ => return Ok(None),
            }
            match self.undo_deed(&viewer, id, !again).await {
                Ok(()) => Ok(Some(Turned { went_back: 1, stayed: 0 })),
                Err(FilesError::NotFound) => Ok(None),
                Err(error) => Err(error.into()),
            }
        })
    }
}
