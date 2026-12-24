//! Everything somebody can see at once, for computers that keep a copy of the tree, and what has changed since they last
//! asked. See `0020_tree.sql`.

use hub_protocol::{FileKind, Tree, TreeItem};
use jiff_sqlx::Timestamp as SqlTimestamp;
use sqlx::PgConnection;
use uuid::Uuid;

use crate::{Files, Result, Viewer};

#[derive(sqlx::FromRow)]
struct Row {
    id: Uuid,
    audience: Uuid,
    parent: Option<Uuid>,
    kind: String,
    name: String,
    len: Option<i64>,
    content: Option<Vec<u8>>,
    taken_at: SqlTimestamp,
    edited_at: Option<SqlTimestamp>,
    revision: i64,
}

impl Files {
    /// `since` is the cursor of the last reply. One that this database did not make gets everything.
    pub async fn tree(&self, viewer: &Viewer, since: Option<&str>) -> Result<Tree> {
        let (mut tx, moment, since) = self.moment(since).await?;

        let rows: Vec<Row> = sqlx::query_as(
            "select i.id, i.audience, i.parent, i.kind, i.name, b.len, b.content, i.taken_at, i.edited_at,
                    i.changed::text::bigint as revision
             from items i left join blobs b on b.id = i.blob
             where i.audience = any($1) and i.trashed_at is null and i.kind in ('folder', 'photo', 'video', 'file')
               and ($2::text is null or i.changed >= $2::xid8)",
        )
        .bind(viewer.audiences())
        .bind(since.map(|since| since.to_string()))
        .fetch_all(&mut *tx)
        .await?;
        let gone = match since {
            Some(since) => gone_since(&mut tx, viewer, since).await?,
            None => vec![],
        };
        let items = rows
            .into_iter()
            .map(|row| TreeItem {
                id: row.id,
                space: viewer.space(row.audience),
                parent: row.parent,
                kind: match row.kind.as_str() {
                    "folder" => FileKind::Folder,
                    "photo" => FileKind::Photo,
                    "video" => FileKind::Video,
                    _ => FileKind::File,
                },
                name: row.name,
                size: row.len.unwrap_or_default() as u64,
                content: row.content.map(Into::into),
                taken_at: row.taken_at.to_jiff(),
                edited_at: row.edited_at.map(|time| time.to_jiff()),
                revision: row.revision as u64,
            })
            .collect();
        Ok(Tree { cursor: moment, complete: since.is_none(), items, gone })
    }

    /// Begins to read everything as it is now. Returns the cursor for this moment, and what `since` stands for, if this
    /// database made it.
    pub(crate) async fn moment(&self, since: Option<&str>) -> Result<(Reading, String, Option<i64>)> {
        let mut tx = self.0.pool.begin().await?;
        // Everything that follows has to see the same moment.
        sqlx::query("set transaction isolation level repeatable read, read only").execute(&mut *tx).await?;
        // A database that was put back from a backup counts its transactions anew.
        let (origin, next): (String, String) = sqlx::query_as(
            "select system_identifier || '-' || (select oid from pg_database where datname = current_database()),
                    pg_snapshot_xmin(pg_current_snapshot())::text
             from pg_control_system()",
        )
        .fetch_one(&mut *tx)
        .await?;
        let since = since
            .and_then(|cursor| cursor.strip_prefix(&origin)?.strip_prefix('.')?.parse::<i64>().ok())
            .filter(|since| *since >= 0);
        Ok((tx, format!("{origin}.{next}"), since))
    }
}

pub(crate) type Reading = sqlx::Transaction<'static, sqlx::Postgres>;

async fn gone_since(tx: &mut PgConnection, viewer: &Viewer, since: i64) -> Result<Vec<Uuid>> {
    Ok(sqlx::query_scalar(
        "select id from items where audience = any($1) and trashed_at is not null and changed >= $2::xid8
         union
         select g.item from gone g where g.audience = any($1) and g.changed >= $2::xid8
           and not exists (select from items i where i.id = g.item and i.audience = any($1) and i.trashed_at is null)",
    )
    .bind(viewer.audiences())
    .bind(since.to_string())
    .fetch_all(tx)
    .await?)
}
