//! Everything somebody can see at once, for computers that keep a copy of the tree, and what has changed since they last
//! asked. See `0020_tree.sql`.

use hub_protocol::{Audience, FileKind, Tree, TreeItem, TreeSpace};
use jiff_sqlx::Timestamp as SqlTimestamp;
use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

use crate::{Files, Result, Viewer, items::clean_file_name};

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
    /// `cursor` is the one of the last reply. One that was not made in this era gets everything.
    pub async fn tree(&self, viewer: &Viewer, cursor: Option<&str>) -> Result<Tree> {
        let is_known_there = cursor.is_some();
        let Moment { mut tx, cursor, since, lost_from } = self.moment(viewer, cursor).await?;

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
        // Otherwise a computer could not tell what somebody deleted from what the hub has lost.
        let gone = if is_known_there { gone_since(&mut tx, viewer, since.unwrap_or(0)).await? } else { vec![] };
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
        let lost_from = lost_from.map(|revision| revision as u64);
        let spaces = self.spaces(viewer).await?.into_iter().map(|(space, name)| TreeSpace { space, name }).collect();
        Ok(Tree { cursor, complete: since.is_none(), spaces, items, gone, lost_from })
    }

    /// What a folder is called that holds everything of an audience, for each one that somebody belongs to.
    pub(crate) async fn spaces(&self, viewer: &Viewer) -> Result<Vec<(Audience, String)>> {
        let circles = self.0.private_homes.circles().of(viewer.person);
        let home = if circles.is_empty() { vec![] } else { self.names().await? };
        let mut spaces: Vec<(Audience, String)> = Vec::new();
        for (space, _) in viewer.spaces() {
            let label = clean_file_name(&space.label(viewer.person, &home, &circles))?;
            let is_new = |name: &String| !spaces.iter().any(|(_, other)| other.to_lowercase() == name.to_lowercase());
            let mut names = std::iter::once(label.clone()).chain((2..).map(|n| format!("{label} ({n})")));
            spaces.push((space, names.find(is_new).unwrap_or(label)));
        }
        Ok(spaces)
    }

    /// Everyone with an account on this hub.
    async fn names(&self) -> Result<Vec<(Uuid, String)>> {
        let accounts = self.0.vault.accounts().await?;
        let people = self.0.home.people().await?.into_iter();
        let people = people.filter(|person| accounts.iter().any(|(id, _)| *id == person.id));
        Ok(people.map(|person| (person.id, person.name)).collect())
    }

    /// Begins to read everything as it is now.
    pub(crate) async fn moment(&self, viewer: &Viewer, cursor: Option<&str>) -> Result<Moment> {
        let mut tx = self.0.pool.begin().await?;
        // Everything that follows has to see the same moment.
        sqlx::query("set transaction isolation level repeatable read, read only").execute(&mut *tx).await?;
        let (next, first): (i64, i64) = sqlx::query_as(
            "select pg_snapshot_xmin(pg_current_snapshot())::text::bigint, first::text::bigint from eras where id = $1",
        )
        .bind(self.0.era)
        .fetch_one(&mut *tx)
        .await?;
        let last = cursor.and_then(Cursor::parse);
        let of_this_era = last.as_ref().filter(|last| last.era == self.0.era);
        // Somebody who came into a circle or went out of one has to hear everything again.
        let sees = viewer.mark();
        let since = of_this_era.filter(|last| last.sees == sees).map(|last| last.next);
        let lost_from = match last.as_ref().filter(|_| of_this_era.is_none()) {
            None => None,
            Some(last) => {
                let ended: Option<i64> = sqlx::query_scalar(
                    "select min(next.first::text::bigint) from eras next join eras last on next.number > last.number
                     where last.id = $1",
                )
                .bind(last.era)
                .fetch_one(&mut *tx)
                .await?;
                // An era that is unknown here began from the same backup or from another one, so what it had in common
                // with this one ends at the latest where the first of the two began.
                Some(ended.unwrap_or(first.min(last.first)))
            }
        };
        let cursor = Cursor { era: self.0.era, next, first, sees }.to_string();
        Ok(Moment { tx, cursor, since, lost_from })
    }
}

/// Stands for what somebody has seen of the files.
struct Cursor {
    era: Uuid,
    /// The oldest transaction that may still have been going on then.
    next: i64,
    /// The first one of the era.
    first: i64,
    /// See [`Viewer::mark`].
    sees: u64,
}

impl Cursor {
    fn parse(cursor: &str) -> Option<Self> {
        let mut parts = cursor.split('.');
        let era = parts.next()?.parse().ok()?;
        let mut number = || parts.next()?.parse().ok().filter(|number| *number >= 0);
        let (next, first) = (number()?, number()?);
        Some(Self { era, next, first, sees: u64::from_str_radix(parts.next()?, 16).ok()? })
    }
}

impl std::fmt::Display for Cursor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}.{}.{:x}", self.era, self.next, self.first, self.sees)
    }
}

/// Everything as it is at one moment.
pub(crate) struct Moment {
    pub tx: sqlx::Transaction<'static, sqlx::Postgres>,
    /// Stands for this moment.
    pub cursor: String,
    /// The change from which on to say what is new. `None` for everything.
    pub since: Option<i64>,
    /// The first change that was lost, for somebody who last asked in another era.
    pub lost_from: Option<i64>,
}

/// Notes from where on the changes of this era count. Has to happen right after the database started.
pub(crate) async fn begin_era(pool: &PgPool, era: Uuid) -> Result<()> {
    // The last checkpoint is the one after everything from the backup was put right. It says which transaction comes
    // next as `epoch:number`.
    sqlx::query(
        "insert into eras (id, first)
         select $1, ((split_part(next_xid, ':', 1)::bigint << 32) + split_part(next_xid, ':', 2)::bigint)::text::xid8
         from pg_control_checkpoint() on conflict do nothing",
    )
    .bind(era)
    .execute(pool)
    .await?;
    Ok(())
}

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
