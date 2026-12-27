//! Files that somebody uploaded without saying where they belong, and what helps to find their place. The assistant puts
//! them away. This only knows which ones wait for that.

use std::{collections::HashMap, time::Duration};

use hub_protocol::{File, FolderPlace};
use jiff::Timestamp;
use jiff_sqlx::Timestamp as SqlTimestamp;
use sqlx::PgConnection;
use uuid::Uuid;

use crate::{
    Files, Result, Viewer,
    items::{Item, items},
};

/// Whoever uploads several files sends them one after the other. When nothing came for so long, those were all.
const TOGETHER: Duration = Duration::from_secs(3);
/// Nobody looks for them where they belong after that, so they stay where they are.
const DAYS: i32 = 7;
/// So many can be put away together.
const MOST: i64 = 300;
/// Of what is in a folder, so many names show what it is for.
const EXAMPLES: i64 = 5;

/// What waits for somebody's assistant.
pub struct Unsorted {
    /// The oldest first, each with when it was uploaded. A folder stands for everything in it.
    pub files: Vec<(File, Timestamp)>,
    /// Whether another one is on its way.
    pub is_more_coming: bool,
}

/// A folder and what it is for.
pub struct Shelf {
    pub folder: FolderPlace,
    /// How many things are right in it.
    pub count: u64,
    /// Some of their names, the newest first.
    pub examples: Vec<String>,
}

pub(crate) async fn mark(tx: &mut PgConnection, item: Uuid, by: Uuid) -> sqlx::Result<()> {
    sqlx::query("update items set unsorted_at = now(), unsorted_by = $2 where id = $1")
        .bind(item)
        .bind(by)
        .execute(tx)
        .await?;
    Ok(())
}

impl Files {
    /// Waits until somebody has uploaded something that needs a place. Only one may wait.
    pub async fn until_unsorted(&self) {
        self.0.new_unsorted.notified().await;
    }

    /// Whose assistants have something to put away.
    pub async fn who_has_unsorted(&self) -> Result<Vec<Uuid>> {
        let users = sqlx::query_scalar(
            "select distinct unsorted_by from items
             where unsorted_at > now() - make_interval(days => $1) and trashed_at is null and unsorted_by is not null",
        );
        Ok(users.bind(DAYS).fetch_all(&self.0.pool).await?)
    }

    pub async fn unsorted(&self, viewer: &Viewer) -> Result<Unsorted> {
        let items: Vec<Item> = sqlx::query_as(items!(
            "where i.unsorted_by = $1 and i.unsorted_at > now() - make_interval(days => $2) and i.trashed_at is null
               and i.audience = any($3) order by i.unsorted_at, i.id limit $4"
        ))
        .bind(viewer.user)
        .bind(DAYS)
        .bind(viewer.audiences())
        .bind(MOST)
        .fetch_all(&self.0.pool)
        .await?;
        let since: HashMap<Uuid, SqlTimestamp> =
            sqlx::query_as("select id, unsorted_at from items where unsorted_by = $1 and unsorted_at is not null")
                .bind(viewer.user)
                .fetch_all(&self.0.pool)
                .await?
                .into_iter()
                .collect();
        let files = items.into_iter().filter_map(|item| Some((since.get(&item.id)?.to_jiff(), item)));
        let files = files.map(|(since, item)| (item.show(viewer), since)).collect();
        let arriving: Vec<Uuid> = self.0.busy.lock().iter().copied().collect();
        let is_more_coming: bool = sqlx::query_scalar(
            "select exists (select from items where unsorted_by = $1 and unsorted_at > now() - make_interval(secs => $2))
                 or exists (select from uploads where user_id = $1 and id = any($3) and request->>'unsorted' = 'true')",
        )
        .bind(viewer.user)
        .bind(TOGETHER.as_secs_f64())
        .bind(arriving)
        .fetch_one(&self.0.pool)
        .await?;
        Ok(Unsorted { files, is_more_coming })
    }

    /// They have a place now, or stay where they are.
    pub async fn are_sorted(&self, ids: &[Uuid]) -> Result<()> {
        sqlx::query(
            "update items set unsorted_at = null, unsorted_by = null where id = any($1) and unsorted_at is not null",
        )
        .bind(ids)
        .execute(&self.0.pool)
        .await?;
        Ok(())
    }

    /// Every folder with what it is for, so that somebody can tell where something belongs without opening them. Without
    /// those that are shared by other homes.
    pub async fn shelves(&self, viewer: &Viewer) -> Result<Vec<Shelf>> {
        #[derive(sqlx::FromRow)]
        struct Row {
            id: Uuid,
            audience: Uuid,
            parent: Option<Uuid>,
            name: String,
            count: i64,
            examples: Vec<String>,
        }
        let rows: Vec<Row> = sqlx::query_as(
            "select f.id, f.audience, f.parent, f.name, i.count, i.examples from items f cross join lateral (
                 select count(*) as count, coalesce((array_agg(c.name order by c.added_at desc, c.id))[:$2], '{}') as examples
                 from items c where c.parent = f.id and c.trashed_at is null and c.kind in ('folder', 'photo', 'video', 'file')
             ) i where f.audience = any($1) and f.kind = 'folder' and f.trashed_at is null",
        )
        .bind(viewer.audiences())
        .bind(EXAMPLES)
        .fetch_all(&self.0.pool)
        .await?;
        let shelf = |row: Row| Shelf {
            folder: FolderPlace {
                id: row.id,
                space: viewer.space(row.audience),
                parent: row.parent,
                name: row.name,
                home: None,
            },
            count: row.count as u64,
            examples: row.examples,
        };
        Ok(rows.into_iter().map(shelf).collect())
    }

    /// The file with exactly this content that somebody can see already. Of several, the first one that came. `content`
    /// is its BLAKE3.
    pub async fn with_content(&self, viewer: &Viewer, content: &[u8]) -> Result<Option<File>> {
        let item: Option<Item> = sqlx::query_as(items!(
            "where b.content = $1 and b.len > 0 and i.audience = any($2) and i.trashed_at is null
               and i.kind in ('photo', 'video', 'file') order by i.added_at, i.id limit 1"
        ))
        .bind(content)
        .bind(viewer.audiences())
        .fetch_optional(&self.0.pool)
        .await?;
        Ok(item.map(|item| item.show(viewer)))
    }

    /// Which of these files are there already with exactly the same content, and where. Of several new ones that are the
    /// same, the first counts as the one that is there.
    pub async fn there_already(&self, viewer: &Viewer, ids: &[Uuid]) -> Result<HashMap<Uuid, File>> {
        let pairs: Vec<(Uuid, Uuid)> = sqlx::query_as(
            "select distinct on (n.id) n.id, o.id
             from items n join blobs nb on nb.id = n.blob join blobs ob on ob.content = nb.content and ob.audience = any($2)
             join items o on o.blob = ob.id
             where n.id = any($1) and nb.len > 0 and o.id <> n.id and o.trashed_at is null
                 and o.kind in ('photo', 'video', 'file')
                 and (o.id <> all($1) or (o.added_at, o.id) < (n.added_at, n.id))
             order by n.id, o.id = any($1), o.added_at, o.id",
        )
        .bind(ids)
        .bind(viewer.audiences())
        .fetch_all(&self.0.pool)
        .await?;
        let mut there = HashMap::new();
        for (new, old) in pairs {
            there.insert(new, self.file(viewer, old).await?);
        }
        Ok(there)
    }
}
