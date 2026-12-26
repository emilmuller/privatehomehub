//! Copies of photos, put behind the original: smaller ones that came back out of a chat, or the same file from two
//! phones. Nothing of that is deleted unless somebody says so.

use std::{cmp::Reverse, collections::HashMap};

use hub_media::is_copy;
use hub_protocol::DeedKind;
use jiff::Timestamp;
use jiff_sqlx::Timestamp as SqlTimestamp;
use uuid::Uuid;

use super::{alike::PAUSE, note};
use crate::{Files, FilesError, Result, Viewer};

const BATCH: i64 = 200;
/// Another number has the hub look for all copies again.
const VERSION: &str = "1";
/// The shape of a smaller copy is a little different, because pixels are whole.
const SHAPE: f32 = 0.015;

#[derive(sqlx::FromRow)]
struct Found {
    /// The new photo that this one may be the same as. Itself, too.
    like: Uuid,
    id: Uuid,
    blob: Vec<u8>,
    print: Vec<u8>,
    width: Option<i32>,
    height: Option<i32>,
    len: i64,
    taken_at: SqlTimestamp,
    has_place: bool,
    moves: bool,
    stack: Option<Uuid>,
}

impl Found {
    fn pixels(&self) -> i64 {
        i64::from(self.width.unwrap_or(0)) * i64::from(self.height.unwrap_or(0))
    }

    fn shape(&self) -> f32 {
        self.width.unwrap_or(1).max(1) as f32 / self.height.unwrap_or(1).max(1) as f32
    }

    fn is_same(&self, other: &Self) -> bool {
        if self.blob == other.blob {
            return true;
        }
        // Somebody pressed the button twice and nothing moved. These are two photos, however equal they are.
        let apart = self.taken_at.to_jiff().duration_since(other.taken_at.to_jiff()).abs();
        let is_burst = self.pixels() == other.pixels() && !apart.is_zero() && apart <= PAUSE;
        let shapes = self.shape() / other.shape();
        !is_burst && (shapes - 1.).abs() <= SHAPE && is_copy(&self.print, &other.print)
    }

    /// The largest one is the original, and among those of one size the one that knows more.
    fn rank(&self) -> (i64, bool, bool, i64, Reverse<Timestamp>, Reverse<Uuid>) {
        let (taken, id) = (Reverse(self.taken_at.to_jiff()), Reverse(self.id));
        (self.pixels(), self.moves, self.has_place, self.len, taken, id)
    }
}

impl Files {
    /// Looks for copies of photos that are new. Returns whether there may be more.
    pub(super) async fn find_copies(&self, audience: Uuid) -> Result<bool> {
        let mut tx = self.0.pool.begin().await?;
        let fresh: Vec<Uuid> = sqlx::query_scalar(
            "select i.id from items i where i.audience = $1 and i.kind in ('photo', 'video') and i.trashed_at is null
               and i.copies_with is distinct from $2 and not i.stacked_by_hand and i.sort is null
               and i.id not in (select id from motions)
               and (i.parent = any(array(select id from out_of_photos))) is not true
               and (i.kind = 'video' or exists (select from looks l where l.source = i.blob))
             order by i.taken_at desc, i.id limit $3",
        )
        .bind(audience)
        .bind(VERSION)
        .bind(BATCH)
        .fetch_all(&mut *tx)
        .await?;
        if fresh.is_empty() {
            return Ok(false);
        }
        let found: Vec<Found> = sqlx::query_as(
            "select f.id as like, i.id, i.blob, coalesce(l.print, '') as print, i.width, i.height, b.len, i.taken_at,
                    i.latitude is not null as has_place, i.motion is not null or i.motion_at is not null as moves, i.stack
             from items f
             cross join lateral (
                 select o.id from items o where o.blob = f.blob
                 union
                 select o.id from looks l join items o on o.blob = l.source
                 where l.traits && (select traits from looks where source = f.blob) and f.kind = 'photo'
             ) near
             join items i on i.id = near.id join blobs b on b.id = i.blob left join looks l on l.source = i.blob
             where f.id = any($1) and i.audience = f.audience and i.kind = f.kind and i.trashed_at is null
               and not i.stacked_by_hand and i.sort is null and i.id not in (select id from motions)
               and (i.parent = any(array(select id from out_of_photos))) is not true",
        )
        .bind(&fresh)
        .fetch_all(&mut *tx)
        .await?;
        let (mut items, mut bests) = (Vec::new(), Vec::new());
        for group in groups(&found) {
            let original = group[0];
            let ids: Vec<Uuid> = group.iter().map(|one| one.id).collect();
            // It may stand among photos that are nearly the same already, and its copies go there with it.
            let stack = original.stack.filter(|best| !ids[1..].contains(best)).unwrap_or(original.id);
            let before: Vec<Uuid> = group.iter().filter_map(|one| one.stack).filter(|it| *it != stack).collect();
            let changed = sqlx::query(
                "update items set copy_of = case when id <> $2 then $2 end, stack = $3
                 where id = any($1) and (copy_of, stack) is distinct from (case when id <> $2 then $2 end, $3)",
            )
            .bind(&ids)
            .bind(original.id)
            .bind(stack)
            .execute(&mut *tx)
            .await?;
            if changed.rows_affected() == 0 {
                continue;
            }
            // Whatever stood behind one of the copies.
            sqlx::query("update items set stack = $2 where stack = any($1)")
                .bind(before)
                .bind(stack)
                .execute(&mut *tx)
                .await?;
            sqlx::query("update items set changed = pg_current_xact_id() where id = $1")
                .bind(stack)
                .execute(&mut *tx)
                .await?;
            bests.extend(ids.iter().map(|_| original.id));
            items.extend(ids);
        }
        note(&mut tx, audience, DeedKind::Copies, &items, &bests).await?;
        sqlx::query("update items set copies_with = $2 where id = any($1)")
            .bind(&fresh)
            .bind(VERSION)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(fresh.len() as i64 == BATCH)
    }

    /// Moves copies that the hub found into the trash, now that somebody has seen them. The original takes their place in
    /// albums. Copies about which people said something stay. Returns what is gone.
    pub async fn clear_copies(&self, viewer: &Viewer, deed: Uuid) -> Result<Vec<Uuid>> {
        let mut tx = self.0.pool.begin().await?;
        let copies: Vec<(Uuid, Uuid)> = sqlx::query_as(
            "select i.id, o.id from deeds d join items i on i.id = any(d.items) and i.audience = d.audience
             join items o on o.id = i.copy_of and o.audience = i.audience and o.trashed_at is null
             where d.id = $1 and d.audience = any($2) and d.what = 'copies' and d.undone_at is null
               and i.trashed_at is null and not exists (select from comments c where c.item = i.id)",
        )
        .bind(deed)
        .bind(viewer.audiences())
        .fetch_all(&mut *tx)
        .await?;
        if copies.is_empty() {
            return Err(FilesError::NotFound);
        }
        let (ids, originals): (Vec<Uuid>, Vec<Uuid>) = copies.into_iter().unzip();
        sqlx::query(
            "insert into album_items (album, item)
             select distinct a.album, c.original from unnest($1::uuid[], $2::uuid[]) c (copy, original)
             join album_items a on a.item = c.copy
             where not exists (select from not_in_albums n where n.album = a.album and n.item = c.original)
             on conflict do nothing",
        )
        .bind(&ids)
        .bind(&originals)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        for id in &ids {
            self.move_to_trash(viewer, *id, None, true).await?;
        }
        self.home_changed();
        Ok(ids)
    }
}

/// Photos that are the same, the original of each group first.
fn groups(found: &[Found]) -> Vec<Vec<&Found>> {
    let by_id: HashMap<Uuid, &Found> = found.iter().map(|one| (one.id, one)).collect();
    // Each points at another one of its group, or at itself.
    let mut leads: HashMap<Uuid, Uuid> = by_id.keys().map(|id| (*id, *id)).collect();
    fn lead(leads: &HashMap<Uuid, Uuid>, mut id: Uuid) -> Uuid {
        while leads[&id] != id {
            id = leads[&id];
        }
        id
    }
    for one in found {
        let Some(fresh) = by_id.get(&one.like) else { continue };
        let (a, b) = (lead(&leads, fresh.id), lead(&leads, one.id));
        if a != b && fresh.is_same(one) {
            leads.insert(b, a);
        }
    }
    let mut groups: HashMap<Uuid, Vec<&Found>> = HashMap::new();
    for one in by_id.values() {
        groups.entry(lead(&leads, one.id)).or_default().push(one);
    }
    let mut groups: Vec<Vec<&Found>> = groups.into_values().filter(|group| group.len() > 1).collect();
    for group in &mut groups {
        group.sort_by_key(|one| Reverse(one.rank()));
    }
    // Always in the same order, or two hubs with one database could wait for each other.
    groups.sort_by_key(|group| group[0].id);
    groups
}
