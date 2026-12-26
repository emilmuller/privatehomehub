//! Keeps photos in order without anybody asking: albums for trips and parties, the best of nearly equal photos in front,
//! screenshots and papers set apart. See `0023_order.sql`.
//!
//! The hub works all of it out from times, places and what the pictures show, which costs nothing. The AI that people
//! chose then looks at the photos where the hub cannot tell, see `judge.rs`. Each audience is looked at on its own: what
//! is private never decides anything for the others.

mod activity;
mod alike;
mod copies;
mod judge;
mod occasions;
pub(crate) mod sorts;

use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError},
    time::{Duration, Instant},
};

use futures::future::BoxFuture;
use hub_places::Atlas;
use hub_protocol::{Audience, Deed, DeedKind, KeepsOrder, PhotoSort, PhotosWaiting, clean_name};
use hub_vision::Vector;
use jiff::{Timestamp, ToSpan, civil::Date, tz::TimeZone};
use jiff_sqlx::{Timestamp as SqlTimestamp, ToSqlx};
use uuid::Uuid;

pub use self::judge::{FREELY, Form, Judge, Judging, Look, Shown, Verdict};
use self::{
    judge::{Asking, Said},
    occasions::{Occasion, Shot},
};
use crate::{Files, FilesError, Result, Viewer};

/// So many photos are looked at together.
const BATCH: i64 = 400;
/// Another number has the hub look at everything again.
const VERSION: u32 = 2;
/// What happens within half a day is one thing to look at, and to take back.
const TOGETHER: &str = "12 hours";
/// What has the same name and is no further apart, in days, is one album. Christmas goes on for days.
const NEAR: i32 = 4;
const DAY: Duration = Duration::from_hours(24);
/// So many photos of a deed are shown.
const SHOWN: usize = 8;

/// What the rest of the hub knows about a day.
pub trait Diary: Send + Sync {
    /// What went on between two days, the most important first: holidays, birthdays, events. For everybody, or also what
    /// only one user can see.
    fn between(&self, user: Option<Uuid>, first: Date, last: Date) -> BoxFuture<'_, Vec<DiaryDay>>;
}

#[derive(Debug, Clone, PartialEq)]
pub struct DiaryDay {
    pub name: String,
    pub first: Date,
    pub last: Date,
    /// If it does not take the whole day.
    pub time: Option<(Timestamp, Timestamp)>,
}

#[derive(Default)]
pub(crate) struct Order {
    diary: OnceLock<Arc<dyn Diary>>,
    judge: OnceLock<Arc<dyn Judge>>,
    /// Whether a model can look at pictures, by its name, and when that turned out.
    sees: Mutex<HashMap<String, (bool, Instant)>>,
    /// What each audience has that the AI has not seen, because it would cost more than what is spent without asking.
    waits: Mutex<HashMap<Uuid, PhotosWaiting>>,
    /// What each audience had when its albums were last made.
    seen: Mutex<HashMap<Uuid, Seen>>,
}

#[derive(Default, Clone)]
struct Seen {
    /// Changes with every photo.
    state: String,
    /// The marks of all occasions, with or without an album.
    occasions: HashSet<u64>,
    /// When it last looked at all of them, and not only at what is new.
    all_at: Option<Instant>,
    /// Which AI looked at them, and whether there was money for it. Another one may see more.
    judge: Option<(String, bool)>,
    /// How many photos the AI has not seen because of the money, and about what that costs.
    waits: (usize, f64),
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(sqlx::FromRow)]
struct Fresh {
    id: Uuid,
    name: String,
    uploaded_by: Uuid,
    parent: Option<Uuid>,
    taken_at: SqlTimestamp,
    vector: Vec<u8>,
    sharp: Option<f32>,
    hearts: i64,
    moves: bool,
    stack: Option<Uuid>,
    is_new: bool,
    /// A person or the AI has said what it is.
    is_sorted: bool,
    stacked_by_hand: bool,
    is_copy: bool,
    sort: Option<String>,
}

impl Files {
    /// Without a diary, only trips get albums.
    pub fn set_diary(&self, diary: Arc<dyn Diary>) {
        let _ = self.0.order.diary.set(diary);
        self.0.new_order.notify_one();
    }

    pub(crate) async fn keep_order(&self) -> Result<()> {
        let audiences: Vec<(Uuid, Option<Uuid>)> = sqlx::query_as(
            "select id, owner from audiences where id not in (select audience from unordered) order by owner nulls first",
        )
        .fetch_all(&self.0.pool)
        .await?;
        for (audience, owner) in audiences {
            while self.find_copies(audience).await? {}
            if self.0.eyes.folder.is_some() {
                while self.sort_some(audience).await? {}
            }
            let mut asking = self.asking(audience, owner).await?;
            self.make_albums(audience, owner, &mut asking).await?;
            let Some(asking) = &mut asking else {
                self.now_waiting(audience, None).await?;
                continue;
            };
            self.show_albums(audience, owner, asking).await?;
            self.show_doubtful(asking).await?;
            // What has arrived since goes first.
            if asking.is_tired() {
                self.0.new_order.notify_one();
            }
        }
        Ok(())
    }

    /// Looks at photos that are new. Returns whether there may be more.
    async fn sort_some(&self, audience: Uuid) -> Result<bool> {
        let model = self.0.eyes.kind.name;
        let version = format!("{model} {VERSION} {}", self.0.eyes.kind.same);
        // Together with those that were taken just before and after.
        let photos: Vec<Fresh> = sqlx::query_as(
            "with fresh as (
                 select i.id, i.uploaded_by, i.taken_at from items i
                 where i.audience = $1 and i.kind = 'photo' and i.trashed_at is null
                   and i.ordered_with is distinct from $2
                   and (i.parent = any(array(select id from out_of_photos))) is not true
                   and exists (select from meanings m where m.source = i.blob and m.model = $3 and m.vector <> '')
                 order by i.taken_at desc, i.id limit $4
             )
             select i.id, i.name, i.uploaded_by, i.parent, i.taken_at, m.vector, l.sharp, i.stack, i.sort,
                    i.sorted_by_hand or i.sorted_by_ai as is_sorted, i.stacked_by_hand, i.copy_of is not null as is_copy, i.motion is not null or i.motion_at is not null as moves,
                    (select count(*) from hearts h where h.item = i.id) as hearts,
                    i.id in (select id from fresh) as is_new
             from items i join meanings m on m.source = i.blob and m.model = $3 and m.vector <> ''
             left join looks l on l.source = i.blob
             where i.audience = $1 and i.kind = 'photo' and i.trashed_at is null
               and (i.parent = any(array(select id from out_of_photos))) is not true
               and exists (select from fresh f where f.uploaded_by = i.uploaded_by
                           and i.taken_at between f.taken_at - interval '3 minutes' and f.taken_at + interval '3 minutes')
             order by i.uploaded_by, i.taken_at, i.id",
        )
        .bind(audience)
        .bind(&version)
        .bind(model)
        .bind(BATCH)
        .fetch_all(&self.0.pool)
        .await?;
        let fresh: Vec<Uuid> = photos.iter().filter(|photo| photo.is_new).map(|photo| photo.id).collect();
        if fresh.is_empty() {
            return Ok(false);
        }
        let notions = self.notions().await?;
        let taught = self.taught(audience).await?;
        let mut sorts: HashMap<Uuid, Option<PhotoSort>> = HashMap::new();
        let mut doubtful: Vec<Uuid> = Vec::new();
        let mut people: HashMap<(Uuid, Option<Uuid>), Vec<alike::Shot>> = HashMap::new();
        for photo in &photos {
            let vector = Vector::from_bytes(&photo.vector);
            let mut sort = photo.sort.as_deref().and_then(sorts::from_name);
            if photo.is_new && !photo.is_sorted {
                let is_sure;
                (sort, is_sure) = sorts::of(&photo.name, &vector, &notions, &taught);
                sorts.insert(photo.id, sort);
                doubtful.extend((!is_sure).then_some(photo.id));
            }
            if sort.is_none() && !photo.stacked_by_hand && !photo.is_copy {
                let score =
                    photo.sharp.unwrap_or(0.3) + 0.5 * photo.hearts.min(2) as f32 + 0.05 * f32::from(photo.moves);
                people.entry((photo.uploaded_by, photo.parent)).or_default().push(alike::Shot {
                    item: photo.id,
                    at: photo.taken_at.to_jiff(),
                    vector,
                    score,
                    stack: photo.stack,
                });
            }
        }

        let mut tx = self.0.pool.begin().await?;
        for (what, sort) in [(DeedKind::Screenshots, PhotoSort::Screenshot), (DeedKind::Papers, PhotoSort::Paper)] {
            let these: Vec<Uuid> = sorts.iter().filter(|(_, it)| **it == Some(sort)).map(|(id, _)| *id).collect();
            let moved: Vec<Uuid> = sqlx::query_scalar(
                "update items set sort = $2, stack = null
                 where id = any($1) and not sorted_by_hand and sort is distinct from $2 returning id",
            )
            .bind(these)
            .bind(sorts::name(sort))
            .fetch_all(&mut *tx)
            .await?;
            note(&mut tx, audience, what, &moved, &[]).await?;
        }
        sqlx::query(
            "update items set sort_in_doubt = id = any($2) where id = any($1) and sort_in_doubt <> (id = any($2))",
        )
        .bind(&fresh)
        .bind(&doubtful)
        .execute(&mut *tx)
        .await?;
        let (mut stacked, mut bests) = (Vec::new(), Vec::new());
        for shots in people.values() {
            for group in alike::groups(shots, self.0.eyes.kind.same) {
                let best = group[0].item;
                let ids: Vec<Uuid> = group.iter().map(|shot| shot.item).collect();
                let changed: Vec<Uuid> = sqlx::query_scalar(
                    "update items set stack = $2 where id = any($1) and not stacked_by_hand and trashed_at is null
                       and stack is distinct from $2 returning id",
                )
                .bind(&ids)
                .bind(best)
                .fetch_all(&mut *tx)
                .await?;
                if !changed.is_empty() {
                    sqlx::query("update items set changed = pg_current_xact_id() where id = $1")
                        .bind(best)
                        .execute(&mut *tx)
                        .await?;
                    sqlx::query("update items set best_in_doubt = true where stack = $1")
                        .bind(best)
                        .execute(&mut *tx)
                        .await?;
                    // Copies stay where their original is.
                    sqlx::query("update items set stack = $2 where copy_of = any($1) and stack is distinct from $2")
                        .bind(&ids)
                        .bind(best)
                        .execute(&mut *tx)
                        .await?;
                    bests.extend(ids.iter().map(|_| best));
                    stacked.extend(ids);
                }
            }
        }
        note(&mut tx, audience, DeedKind::Alike, &stacked, &bests).await?;
        sqlx::query("update items set ordered_with = $2 where id = any($1)")
            .bind(&fresh)
            .bind(&version)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(fresh.len() as i64 == BATCH)
    }

    /// What people of this audience sorted by hand, for photos like that.
    async fn taught(&self, audience: Uuid) -> Result<Vec<(Option<PhotoSort>, Vector)>> {
        let rows: Vec<(Option<String>, Vec<u8>)> = sqlx::query_as(
            "select i.sort, m.vector from items i join meanings m on m.source = i.blob and m.model = $2 and m.vector <> ''
             where i.audience = $1 and i.sorted_by_hand order by i.taken_at desc limit 500",
        )
        .bind(audience)
        .bind(self.0.eyes.kind.name)
        .fetch_all(&self.0.pool)
        .await?;
        let read = |(sort, vector): (Option<String>, Vec<u8>)| {
            (sort.as_deref().and_then(sorts::from_name), Vector::from_bytes(&vector))
        };
        Ok(rows.into_iter().map(read).collect())
    }

    async fn make_albums(&self, audience: Uuid, owner: Option<Uuid>, asking: &mut Option<Asking<'_>>) -> Result<()> {
        // Nothing to think about if no photo came or went.
        let state: String = sqlx::query_scalar(
            "select concat_ws(' ', count(*), max(changed::text::bigint)) from items
             where audience = $1 and kind in ('photo', 'video')",
        )
        .bind(audience)
        .fetch_one(&self.0.pool)
        .await?;
        let mut before = lock(&self.0.order.seen).get(&audience).cloned().unwrap_or_default();
        if before.judge != asking.as_ref().map(Asking::state) {
            before = Seen::default();
        }
        if before.state == state {
            if let Some(asking) = asking {
                asking.waits = before.waits;
            }
            return Ok(());
        }
        // Somebody may have put what happened then into the calendar since.
        let all_at = before.all_at.filter(|at| at.elapsed() < DAY).unwrap_or_else(|| {
            before.occasions.clear();
            Instant::now()
        });
        let zone = TimeZone::system();
        let rows: Vec<(Uuid, Uuid, SqlTimestamp, Option<f64>, Option<f64>)> = sqlx::query_as(
            "select i.id, i.uploaded_by, i.taken_at, i.latitude, i.longitude from items i
             where i.audience = $1 and i.kind in ('photo', 'video') and i.trashed_at is null and i.sort is null
               and i.id not in (select id from motions)
               and (i.parent = any(array(select id from out_of_photos))) is not true
             order by i.taken_at, i.id",
        )
        .bind(audience)
        .fetch_all(&self.0.pool)
        .await?;
        let shots: Vec<Shot> = rows
            .into_iter()
            .map(|(item, by, at, latitude, longitude)| {
                let at = at.to_jiff();
                Shot { item, by, at, day: at.to_zoned_datetime(zone.clone()).date(), place: latitude.zip(longitude) }
            })
            .collect();
        let home = self.0.home.location().await?.map(|at| (at.latitude, at.longitude));
        let found = tokio::task::spawn_blocking(move || {
            let mut found = occasions::find(&shots, home);
            found.retain(|one| one.is_trip || one.shots.len() > 2);
            let marks: HashSet<u64> = found.iter().map(Occasion::mark).collect();
            let found = occasions::changed(found, &before.occasions, NEAR);
            let atlas = found.iter().any(|one| one.is_trip).then(Atlas::open);
            let named = found.into_iter().map(|one| {
                let to = atlas.as_ref().filter(|_| one.is_trip).and_then(|atlas| one.destination(atlas));
                (one, to)
            });
            (named.collect::<Vec<_>>(), marks)
        });
        let (found, occasions) = found.await.expect("looking at times and places does not panic");
        // The newest first, because there may be more than the AI can look at in a while.
        for (name, occasion) in self.named(owner, found).await.into_iter().rev() {
            self.make_album(audience, owner, name.as_deref(), &occasion, asking.as_mut()).await?;
        }
        // What the AI did not get to comes again.
        if asking.as_ref().is_none_or(Asking::is_done) {
            let (judge, waits) = asking.as_ref().map(|asking| (asking.state(), asking.waits)).unzip();
            let waits = waits.unwrap_or_default();
            let seen = Seen { state, occasions, all_at: Some(all_at), judge, waits };
            lock(&self.0.order.seen).insert(audience, seen);
        }
        Ok(())
    }

    /// Trips are called after where they went, everything else after what the calendar says about that day. For what has
    /// no name after that, the AI may see one in the photos.
    async fn named(
        &self,
        owner: Option<Uuid>,
        found: Vec<(Occasion, Option<String>)>,
    ) -> Vec<(Option<String>, Occasion)> {
        let mut named: Vec<(Option<String>, Occasion)> = Vec::new();
        // Asked for a year at a time, because twelve questions are answered sooner than one for each of a thousand parties.
        let ends: Vec<Date> = found.iter().map(|(one, _)| one.last().day).collect();
        let mut known: Option<(Date, Vec<DiaryDay>)> = None;
        for (mut occasion, to) in found {
            let name = match to {
                Some(to) => Some(occasions::with_year(&to, occasion.last().day)),
                None if occasion.is_trip => None,
                None => match self.0.order.diary.get() {
                    Some(diary) => {
                        let (first, last) = (occasion.first().day, occasion.last().day);
                        if known.as_ref().is_none_or(|(until, _)| *until < last) {
                            let year = first.saturating_add(1.year());
                            let until =
                                ends.iter().filter(|day| **day <= year).max().map_or(last, |day| last.max(*day));
                            known = Some((until, diary.between(owner, first, until).await));
                        }
                        let days = known.as_ref().map_or(&[][..], |(_, days)| days);
                        occasion_day(days, &occasion).map(|day| occasions::with_year(&day.name, day.last))
                    }
                    None => None,
                },
            };
            let is_same = |(other, before): &&mut (Option<String>, Occasion)| {
                let days = before.last().day.until(occasion.first().day).map_or(99, |span| span.get_days());
                name.is_some() && *other == name && days.abs() <= NEAR
            };
            match named.iter_mut().rev().take(3).find(is_same) {
                Some((_, before)) => before.shots.append(&mut occasion.shots),
                None => named.push((name, occasion)),
            }
        }
        named.retain(|(_, occasion)| occasion.shots.len() >= occasions::FEW);
        named
    }

    /// Without a good name there is no album: nobody misses one that is called "Tuesday".
    async fn make_album(
        &self,
        audience: Uuid,
        owner: Option<Uuid>,
        name: Option<&str>,
        occasion: &Occasion,
        mut asking: Option<&mut Asking<'_>>,
    ) -> Result<()> {
        let (began, ended) = (occasion.first().at.to_sqlx(), occasion.last().at.to_sqlx());
        let items: Vec<Uuid> = occasion.shots.iter().map(|shot| shot.item).collect();
        let known: Option<(Uuid, Option<Uuid>, Option<i32>)> = sqlx::query_as(
            "select id, album, declined_with from occasions where audience = $1 and began <= $3 and ended >= $2
             order by album is null, declined_with is not null, began limit 1",
        )
        .bind(audience)
        .bind(began)
        .bind(ended)
        .fetch_optional(&self.0.pool)
        .await?;
        match known {
            Some((occasion, Some(album), _)) => {
                let mut tx = self.0.pool.begin().await?;
                let added = put_into(&mut tx, album, &items).await?;
                if added > 0 {
                    sqlx::query(
                        "update occasions set began = least(began, $2), ended = greatest(ended, $3) where id = $1",
                    )
                    .bind(occasion)
                    .bind(began)
                    .bind(ended)
                    .execute(&mut *tx)
                    .await?;
                }
                tx.commit().await?;
                return Ok(());
            }
            // Somebody did not want it.
            Some((_, None, None)) => return Ok(()),
            // The AI saw nothing in it, and there is not much more to see.
            Some((_, None, Some(before))) if items.len() < 2 * before as usize => return Ok(()),
            _ => {}
        }
        // Somebody made one already.
        let in_albums: i64 = sqlx::query_scalar("select count(distinct item) from album_items where item = any($1)")
            .bind(&items)
            .fetch_one(&self.0.pool)
            .await?;
        if in_albums as usize * 2 >= items.len() {
            return Ok(());
        }
        let name = match name {
            Some(name) => Some(self.free_name(audience, name, occasion).await?),
            None => None,
        };
        let said = match &mut asking {
            Some(asking) => {
                let days = self.days_of(owner, occasion).await;
                Some(asking.album(name.as_deref(), occasion, &days).await?)
            }
            None => None,
        };
        // Without the AI, only what has many photos gets an album.
        let sure = |name: Option<String>| name.filter(|_| occasions::is_large(items.len()));
        // Somebody may allow it later, or choose one that can look at them.
        let mut in_doubt = asking.is_none_or(|asking| !asking.sees);
        let (name, cover) = match said {
            Some(Said::Is((form, cover))) => {
                let better = good_name(&form.name).filter(|_| form.worth_an_album);
                let Some(better) = better else { return self.decline(audience, occasion).await };
                let is_new = name.as_ref() != Some(&better);
                (if is_new { self.free_name(audience, &better, occasion).await? } else { better }, cover)
            }
            // It looks at this one another time.
            Some(Said::Later) => {
                let Some(name) = sure(name) else { return Ok(()) };
                in_doubt = true;
                (name, None)
            }
            Some(Said::Never) => match sure(name) {
                Some(name) => (name, None),
                None => return self.decline(audience, occasion).await,
            },
            None => match sure(name) {
                Some(name) => (name, None),
                None => return Ok(()),
            },
        };
        let mut tx = self.0.pool.begin().await?;
        let album: Uuid = sqlx::query_scalar(
            "insert into albums (audience, name, created_by, named_by_hub, cover, in_doubt)
             values ($1, $2, $3, true, $4, $5) returning id",
        )
        .bind(audience)
        .bind(&name)
        .bind(occasion.first().by)
        .bind(cover)
        .bind(in_doubt)
        .fetch_one(&mut *tx)
        .await?;
        put_into(&mut tx, album, &items).await?;
        // What was declined before is worth an album now.
        sqlx::query(
            "delete from occasions where audience = $1 and began <= $3 and ended >= $2 and declined_with is not null",
        )
        .bind(audience)
        .bind(began)
        .bind(ended)
        .execute(&mut *tx)
        .await?;
        sqlx::query("insert into occasions (audience, began, ended, album) values ($1, $2, $3, $4)")
            .bind(audience)
            .bind(began)
            .bind(ended)
            .bind(album)
            .execute(&mut *tx)
            .await?;
        sqlx::query("insert into deeds (audience, what, items, album, name) values ($1, 'album', $2, $3, $4)")
            .bind(audience)
            .bind(&items)
            .bind(album)
            .bind(&name)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        self.home_changed();
        Ok(())
    }

    /// Remembers that the AI saw nothing in it that is worth an album.
    async fn decline(&self, audience: Uuid, occasion: &Occasion) -> Result<()> {
        let (began, ended) = (occasion.first().at.to_sqlx(), occasion.last().at.to_sqlx());
        sqlx::query(
            "with before as (
                 delete from occasions where audience = $1 and began <= $3 and ended >= $2 and declined_with is not null
             ) insert into occasions (audience, began, ended, declined_with) values ($1, $2, $3, $4)",
        )
        .bind(audience)
        .bind(began)
        .bind(ended)
        .bind(occasion.shots.len() as i32)
        .execute(&self.0.pool)
        .await?;
        Ok(())
    }

    /// The name, or with the months if there is an album with that name already.
    async fn free_name(&self, audience: Uuid, name: &str, occasion: &Occasion) -> Result<String> {
        let is_taken: bool =
            sqlx::query_scalar("select exists (select from albums where audience = $1 and lower(name) = lower($2))")
                .bind(audience)
                .bind(name)
                .fetch_one(&self.0.pool)
                .await?;
        Ok(match is_taken {
            true => occasions::with_months(name, occasion.first().day, occasion.last().day),
            false => name.to_owned(),
        })
    }

    async fn days_of(&self, owner: Option<Uuid>, occasion: &Occasion) -> Vec<DiaryDay> {
        match self.0.order.diary.get() {
            Some(diary) => diary.between(owner, occasion.first().day, occasion.last().day).await,
            None => Vec::new(),
        }
    }

    /// Lets the AI see the albums that the hub made without it, for a better name and a cover.
    async fn show_albums(&self, audience: Uuid, owner: Option<Uuid>, asking: &mut Asking<'_>) -> Result<()> {
        let albums: Vec<(Uuid, String)> = sqlx::query_as(
            "select a.id, a.name from albums a where a.audience = $1 and a.in_doubt order by a.created_at desc",
        )
        .bind(audience)
        .fetch_all(&self.0.pool)
        .await?;
        for (album, name) in albums {
            if !asking.sees {
                break;
            }
            let rows: Vec<(Uuid, Uuid, SqlTimestamp)> = sqlx::query_as(
                "select i.id, i.uploaded_by, i.taken_at from items i join album_items ai on ai.item = i.id
                 where ai.album = $1 and i.trashed_at is null order by i.taken_at, i.id",
            )
            .bind(album)
            .fetch_all(&self.0.pool)
            .await?;
            let zone = TimeZone::system();
            let shots: Vec<Shot> = rows
                .into_iter()
                .map(|(item, by, at)| {
                    let at = at.to_jiff();
                    Shot { item, by, at, day: at.to_zoned_datetime(zone.clone()).date(), place: None }
                })
                .collect();
            let said = if shots.is_empty() {
                Said::Never
            } else {
                let occasion = Occasion { shots, is_trip: false };
                let days = self.days_of(owner, &occasion).await;
                asking.album(Some(&name), &occasion, &days).await?
            };
            let (better, cover) = match said {
                // People have seen the album, so it stays in any case.
                Said::Is((form, cover)) => (good_name(&form.name).filter(|_| form.worth_an_album), cover),
                Said::Later => continue,
                Said::Never => (None, None),
            };
            sqlx::query(
                "update albums set in_doubt = false, cover = case when cover_by_hand then cover else $3 end,
                     name = case when named_by_hub then coalesce($2, name) else name end
                 where id = $1",
            )
            .bind(album)
            .bind(better)
            .bind(cover)
            .execute(&self.0.pool)
            .await?;
            self.home_changed();
        }
        Ok(())
    }

    /// What the hub has done lately, the last first.
    pub async fn deeds(&self, viewer: &Viewer) -> Result<Vec<Deed>> {
        #[derive(sqlx::FromRow)]
        struct Row {
            id: Uuid,
            audience: Uuid,
            what: String,
            name: Option<String>,
            album: Option<Uuid>,
            at: SqlTimestamp,
            undone: bool,
            shown: Vec<Uuid>,
            count: i64,
            copies: i64,
            bytes: i64,
        }
        let rows: Vec<Row> = sqlx::query_as(
            "select d.id, d.audience, d.what, coalesce(a.name, d.name) as name, d.album, d.at,
                    d.undone_at is not null as undone, there.shown[1:$2] as shown, there.count,
                    there.copies, coalesce((select sum(b.len) from blobs b where b.id = any(there.blobs)), 0)::int8 as bytes
             from deeds d left join albums a on a.id = d.album
             cross join lateral (
                 select coalesce(array_agg(i.id order by i.id = any(d.bests) desc, i.taken_at desc), '{}') as shown,
                        count(*) as count, count(o.id) as copies,
                        array_agg(distinct i.blob) filter (where o.blob <> i.blob) as blobs
                 from items i
                 left join items o on o.id = i.copy_of and o.trashed_at is null and d.what = 'copies'
                 where i.id = any(d.items) and i.trashed_at is null and i.audience = d.audience
                   and (i.parent = any(array(select id from out_of_photos))) is not true
             ) there
             where d.audience = any($1) and there.count > 0 and (d.what <> 'copies' or there.copies > 0 or d.undone_at is not null) and (d.what <> 'album' or d.album is not null or d.undone_at is not null)
             order by d.at desc limit 100",
        )
        .bind(viewer.audiences())
        .bind(SHOWN as i32)
        .fetch_all(&self.0.pool)
        .await?;
        let shown =
            self.these(viewer, &rows.iter().flat_map(|row| row.shown.iter().copied()).collect::<Vec<_>>()).await?;
        let show = |row: Row| {
            Some(Deed {
                id: row.id,
                space: viewer.space(row.audience),
                at: row.at.to_jiff(),
                what: kind_from(&row.what)?,
                name: row.name,
                album: row.album,
                photos: row.shown.iter().filter_map(|id| shown.get(id).cloned()).collect(),
                count: if row.what == "copies" { row.copies } else { row.count } as u64,
                bytes: row.bytes as u64,
                undone: row.undone,
            })
        };
        Ok(rows.into_iter().filter_map(show).collect())
    }

    /// Takes back something the hub did, or does it after all.
    pub async fn undo_deed(&self, viewer: &Viewer, id: Uuid, undone: bool) -> Result<()> {
        type Row = (String, Vec<Uuid>, Vec<Uuid>, Option<Uuid>, Option<String>, Uuid, bool);
        let mut tx = self.0.pool.begin().await?;
        let deed: Option<Row> = sqlx::query_as(
            "select what, items, bests, album, name, audience, undone_at is not null from deeds
             where id = $1 and audience = any($2) for update",
        )
        .bind(id)
        .bind(viewer.audiences())
        .fetch_optional(&mut *tx)
        .await?;
        let (what, items, bests, album, name, audience, was) = deed.ok_or(FilesError::NotFound)?;
        if was == undone {
            return Ok(());
        }
        let what = kind_from(&what).ok_or(FilesError::NotFound)?;
        let mut new_album = None;
        match what {
            DeedKind::Album if undone => {
                // The occasion stays, without an album, so that it is not made again.
                sqlx::query("delete from albums where id = $1").bind(album).execute(&mut *tx).await?;
            }
            DeedKind::Album => {
                let made: Uuid = sqlx::query_scalar(
                    "insert into albums (audience, name, created_by) values ($1, $2, $3) returning id",
                )
                .bind(audience)
                .bind(name.unwrap_or_else(|| "Album".into()))
                .bind(viewer.user)
                .fetch_one(&mut *tx)
                .await?;
                put_into(&mut tx, made, &items).await?;
                sqlx::query(
                    "update occasions set album = $2 where album is null and audience = $1
                       and began <= (select max(taken_at) from items where id = any($3))
                       and ended >= (select min(taken_at) from items where id = any($3))",
                )
                .bind(audience)
                .bind(made)
                .bind(&items)
                .execute(&mut *tx)
                .await?;
                new_album = Some(made);
            }
            DeedKind::Screenshots | DeedKind::Papers => {
                let sort = if what == DeedKind::Papers { PhotoSort::Paper } else { PhotoSort::Screenshot };
                sqlx::query("update items set sort = $2, sorted_by_hand = true where id = any($1) and audience = $3")
                    .bind(&items)
                    .bind((!undone).then(|| sorts::name(sort)))
                    .bind(audience)
                    .execute(&mut *tx)
                    .await?;
            }
            DeedKind::Alike | DeedKind::Copies => {
                sqlx::query(
                    "update items i set stacked_by_hand = true, stack = case when $4 then null else s.best end,
                         copy_of = case when $5 and not $4 and s.item <> s.best then s.best end
                     from unnest($1::uuid[], $2::uuid[]) s (item, best) where i.id = s.item and i.audience = $3",
                )
                .bind(&items)
                .bind(&bests)
                .bind(audience)
                .bind(undone)
                .bind(what == DeedKind::Copies)
                .execute(&mut *tx)
                .await?;
            }
        }
        sqlx::query(
            "update deeds set undone_at = case when $2 then now() end, album = coalesce($3, album) where id = $1",
        )
        .bind(id)
        .bind(undone)
        .bind(new_album)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        self.home_changed();
        Ok(())
    }

    /// Which photos the hub keeps in order.
    pub async fn orders(&self, viewer: &Viewer) -> Result<Vec<KeepsOrder>> {
        let not: Vec<Uuid> = sqlx::query_scalar("select audience from unordered where audience = any($1)")
            .bind(viewer.audiences())
            .fetch_all(&self.0.pool)
            .await?;
        let waits = lock(&self.0.order.waits);
        let keeps = |(space, id)| {
            let on = !not.contains(&id);
            KeepsOrder { space, on, waits: waits.get(&id).copied().filter(|_| on) }
        };
        Ok(viewer.spaces().map(keeps).collect())
    }

    pub async fn set_orders(&self, viewer: &Viewer, space: Audience, orders: bool) -> Result<()> {
        let query = match orders {
            true => "delete from unordered where audience = $1",
            false => "insert into unordered (audience) values ($1) on conflict do nothing",
        };
        sqlx::query(query).bind(viewer.audience(space)?).execute(&self.0.pool).await?;
        self.0.new_order.notify_one();
        Ok(())
    }

    /// Somebody says what a photo is. The hub follows that, also with photos that look like it.
    pub async fn sort_by_hand(&self, viewer: &Viewer, id: Uuid, sort: Option<PhotoSort>) -> Result<()> {
        self.item(viewer, id).await?;
        let mut tx = self.0.pool.begin().await?;
        let stack: Option<Option<Uuid>> = sqlx::query_scalar(
            "update items set sort = $2, sorted_by_hand = true, sort_in_doubt = false,
                 stack = case when $2::text is null then stack end
             where id = $1 and kind in ('photo', 'video') returning old.stack",
        )
        .bind(id)
        .bind(sort.map(sorts::name))
        .fetch_optional(&mut *tx)
        .await?;
        // Those behind it are still photos.
        if let (Some(Some(stack)), Some(_)) = (stack, sort) {
            pick_up(&mut tx, stack).await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Somebody likes another one of nearly equal photos better.
    pub async fn choose_best(&self, viewer: &Viewer, id: Uuid) -> Result<()> {
        let Some(stack) = self.item(viewer, id).await?.stack else { return Ok(()) };
        // Photos that come later still find their place here, so nobody has to do it all again.
        sqlx::query("update items set stack = $2, best_by_hand = id = $2, best_in_doubt = false where stack = $1")
            .bind(stack)
            .bind(id)
            .execute(&self.0.pool)
            .await?;
        Ok(())
    }

    /// Somebody wants to see one of nearly equal photos on its own.
    pub async fn stand_alone(&self, viewer: &Viewer, id: Uuid) -> Result<()> {
        let Some(stack) = self.item(viewer, id).await?.stack else { return Ok(()) };
        let mut tx = self.0.pool.begin().await?;
        sqlx::query("update items set stack = null, stacked_by_hand = true, best_by_hand = false where id = $1")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        pick_up(&mut tx, stack).await?;
        tx.commit().await?;
        Ok(())
    }
}

/// What is left of a stack after one of its photos went finds its best one again.
async fn pick_up(tx: &mut sqlx::PgConnection, stack: Uuid) -> Result<()> {
    let left: Vec<Uuid> = sqlx::query_scalar(
        "select id from items where stack = $1 and trashed_at is null order by id = $1 desc, taken_at",
    )
    .bind(stack)
    .fetch_all(&mut *tx)
    .await?;
    // One alone is no stack.
    let best = left.first().filter(|_| left.len() > 1);
    sqlx::query("update items set stack = $2, changed = pg_current_xact_id() where stack = $1")
        .bind(stack)
        .bind(best)
        .execute(tx)
        .await?;
    Ok(())
}

/// The name that the AI gave, if it is one. Small models like to answer with a whole sentence.
fn good_name(text: &str) -> Option<String> {
    let text = text.trim().trim_matches(['"', '“', '”', '.']).trim();
    let is_short = text.chars().count() <= 50 && text.split_whitespace().count() <= 8 && !text.contains(['\n', ':']);
    clean_name(text).ok().filter(|_| is_short)
}

/// The entry of the calendar that photos of one day belong to.
fn occasion_day<'a>(days: &'a [DiaryDay], occasion: &Occasion) -> Option<&'a DiaryDay> {
    let (first, last) = (occasion.first(), occasion.last());
    let mut that_day = days.iter().filter(|day| day.first <= last.day && first.day <= day.last);
    that_day.find(|day| match day.time {
        // Most photos were taken while it was going on.
        Some((begins, ends)) => {
            let (from, to) = (begins - 1.hour(), ends + 2.hours());
            let during = occasion.shots.iter().filter(|shot| (from..to).contains(&shot.at)).count();
            during * 10 >= occasion.shots.len() * 7
        }
        None => true,
    })
}

/// Returns how many were not in it yet. What somebody took out stays out.
async fn put_into(tx: &mut sqlx::PgConnection, album: Uuid, items: &[Uuid]) -> Result<u64> {
    let added = sqlx::query(
        "insert into album_items (album, item)
         select $1, i.id from items i join albums a on a.id = $1 and a.audience = i.audience
         where i.id = any($2) and not exists (select from not_in_albums n where n.album = $1 and n.item = i.id)
         on conflict do nothing",
    )
    .bind(album)
    .bind(items)
    .execute(tx)
    .await?;
    Ok(added.rows_affected())
}

/// Writes down what the hub did, together with what it did just before.
async fn note(
    tx: &mut sqlx::PgConnection,
    audience: Uuid,
    what: DeedKind,
    items: &[Uuid],
    bests: &[Uuid],
) -> Result<()> {
    if items.is_empty() {
        return Ok(());
    }
    let what = kind_name(what);
    let added = sqlx::query(
        "update deeds set items = items || $3, bests = bests || $4, at = now()
         where id = (select id from deeds where audience = $1 and what = $2 and undone_at is null
                       and at > now() - $5::interval order by at desc limit 1)",
    )
    .bind(audience)
    .bind(what)
    .bind(items)
    .bind(bests)
    .bind(TOGETHER)
    .execute(&mut *tx)
    .await?;
    if added.rows_affected() == 0 {
        sqlx::query("insert into deeds (audience, what, items, bests) values ($1, $2, $3, $4)")
            .bind(audience)
            .bind(what)
            .bind(items)
            .bind(bests)
            .execute(tx)
            .await?;
    }
    Ok(())
}

fn kind_name(what: DeedKind) -> &'static str {
    match what {
        DeedKind::Album => "album",
        DeedKind::Screenshots => "screenshots",
        DeedKind::Papers => "papers",
        DeedKind::Alike => "alike",
        DeedKind::Copies => "copies",
    }
}

fn kind_from(name: &str) -> Option<DeedKind> {
    let all = [DeedKind::Album, DeedKind::Screenshots, DeedKind::Papers, DeedKind::Alike, DeedKind::Copies];
    all.into_iter().find(|kind| kind_name(*kind) == name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_other_answers() {
        for (text, name) in [
            ("“Emma in Rome”", "Emma in Rome"),
            ("Ida og Pers bryllup.", "Ida og Pers bryllup"),
            (" Christmas at the cabin 2026\n", "Christmas at the cabin 2026"),
        ] {
            assert_eq!(good_name(text).as_deref(), Some(name));
        }
        for other in ["", "“”", "Name: Rome", "I think that Rome would be a really good name", "Rome\nOslo"] {
            assert_eq!(good_name(other), None, "{other}");
        }
    }
}
