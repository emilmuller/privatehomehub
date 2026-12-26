//! Photos that belong together because of something that is not an album, such as a post.
//!
//! The feature that has it gives it an id, decides who sees it, and carries it to other homes. With an album it shares
//! the way in which other homes get the photos: [`crate::elsewhere`] answers for every set that a home may see.

use std::collections::{HashMap, HashSet};

use hub_protocol::{Audience, ChangeFile, Destination, HomeOf, WallPhoto};
use sqlx::types::Json;
use uuid::Uuid;

use crate::{
    Files, FilesError, Result, Viewer,
    elsewhere::{LentPhoto, Theirs},
    items::{Item, items},
};

impl Files {
    /// Makes a set of these photos and videos, in this order, or gives one others. Those that not everybody at home sees
    /// are shared with them.
    pub async fn put_together(&self, viewer: &Viewer, area: &str, set: Uuid, photos: &[Uuid]) -> Result<()> {
        let mut private = Vec::new();
        for id in photos {
            let item = self.item(viewer, *id).await?;
            if item.trashed_at.is_some() {
                return Err(FilesError::NotFound);
            }
            if !matches!(item.kind.as_str(), "photo" | "video") {
                return Err(FilesError::BadRequest("Only photos and videos can be added here".into()));
            }
            if viewer.space(item.audience) != Audience::Home {
                private.push(item.id);
            }
        }
        for id in private {
            let move_to = Some(Destination { space: Audience::Home, parent: None });
            self.change(viewer, id, ChangeFile { move_to, whole: true, ..ChangeFile::default() }).await?;
        }
        let mut tx = self.0.pool.begin().await?;
        sqlx::query("insert into sets (id, area) values ($1, $2) on conflict do nothing")
            .bind(set)
            .bind(area)
            .execute(&mut *tx)
            .await?;
        sqlx::query("delete from set_items where set_id = $1 and item <> all($2)")
            .bind(set)
            .bind(photos)
            .execute(&mut *tx)
            .await?;
        sqlx::query(
            "insert into set_items (set_id, item, place)
             select $1, item, min(place) from unnest($2::uuid[]) with ordinality as t (item, place) group by item
             on conflict (set_id, item) do update set place = excluded.place",
        )
        .bind(set)
        .bind(photos)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Forgets a set. The photos stay.
    pub async fn take_apart(&self, set: Uuid) -> Result<()> {
        sqlx::query("delete from sets where id = $1").bind(set).execute(&self.0.pool).await?;
        Ok(())
    }

    async fn items_of_sets(&self, sets: &[Uuid]) -> Result<Vec<(Uuid, Item)>> {
        #[derive(sqlx::FromRow)]
        struct Within {
            set_id: Uuid,
            item: Uuid,
        }
        let within: Vec<Within> =
            sqlx::query_as("select set_id, item from set_items where set_id = any($1) order by set_id, place, item")
                .bind(sets)
                .fetch_all(&self.0.pool)
                .await?;
        let ids: Vec<Uuid> = within.iter().map(|within| within.item).collect();
        let household = self.viewer_of_the_home().await?.audience(Audience::Home)?;
        let query = items!("where i.id = any($1) and i.audience = $2 and i.trashed_at is null");
        let items: Vec<Item> = sqlx::query_as(query).bind(ids).bind(household).fetch_all(&self.0.pool).await?;
        let items: HashMap<Uuid, Item> = items.into_iter().map(|item| (item.id, item)).collect();
        // A photo can be in several of them.
        let found = |Within { set_id, item }| Some((set_id, items.get(&item)?.clone()));
        Ok(within.into_iter().filter_map(found).collect())
    }

    /// What is in these sets. Anybody at home may see them.
    pub async fn sets(&self, sets: &[Uuid]) -> Result<HashMap<Uuid, Vec<WallPhoto>>> {
        let viewer = self.viewer_of_the_home().await?;
        let mut photos: HashMap<Uuid, Vec<WallPhoto>> = HashMap::new();
        for (set, item) in self.items_of_sets(sets).await? {
            photos.entry(set).or_default().extend(WallPhoto::of(&item.show(&viewer)));
        }
        Ok(photos)
    }

    // Between homes

    /// What is in these sets, for another home. It gets the photos themselves once it may see the set.
    pub async fn lent_sets(&self, sets: &[Uuid]) -> Result<HashMap<Uuid, Vec<LentPhoto>>> {
        let viewer = self.viewer_of_the_home().await?;
        let mut photos: HashMap<Uuid, Vec<LentPhoto>> = HashMap::new();
        for (set, item) in self.items_of_sets(sets).await? {
            photos.entry(set).or_default().push(LentPhoto::new(item, &viewer));
        }
        Ok(photos)
    }

    /// Keeps the list of the photos in a set of another home, which calls it `theirs`. The photos stay over there.
    pub async fn keep_set(&self, area: &str, home: Uuid, theirs: Uuid, photos: Vec<LentPhoto>) -> Result<()> {
        let mut seen = HashSet::new();
        let photos = photos.into_iter().filter(|photo| seen.insert(photo.id)).map(LentPhoto::checked).collect();
        let share = Theirs { id: Uuid::now_v7(), home, area, theirs, name: "", can_edit: false };
        self.keep_album(share, "", photos).await
    }

    /// Forgets all sets of another home but these.
    pub async fn keep_only_sets(&self, area: &str, home: Uuid, theirs: &[Uuid]) -> Result<()> {
        sqlx::query("delete from albums_elsewhere where home = $1 and area = $2 and theirs <> all($3)")
            .bind(home)
            .bind(area)
            .bind(theirs)
            .execute(&self.0.pool)
            .await?;
        self.0.shared_otherwise.notify_one();
        Ok(())
    }

    /// What is in the sets of other homes. They are named by the home and what it calls them.
    pub async fn sets_elsewhere(
        &self,
        area: &str,
        sets: &[(Uuid, Uuid)],
    ) -> Result<HashMap<(Uuid, Uuid), Vec<WallPhoto>>> {
        let (homes, theirs): (Vec<Uuid>, Vec<Uuid>) = sets.iter().copied().unzip();
        let rows: Vec<(Uuid, Uuid, Uuid, Json<LentPhoto>)> = sqlx::query_as(
            "select a.home, a.theirs, i.id, i.about from items_elsewhere i join albums_elsewhere a on a.id = i.album
             where a.area = $1 and (a.home, a.theirs) in (select * from unnest($2::uuid[], $3::uuid[]))
             order by a.id, i.place",
        )
        .bind(area)
        .bind(homes)
        .bind(theirs)
        .fetch_all(&self.0.pool)
        .await?;
        let mut photos: HashMap<(Uuid, Uuid), Vec<WallPhoto>> = HashMap::new();
        for (home, theirs, id, Json(photo)) in rows {
            let file = photo.show(id, None, HomeOf { id: home, name: String::new(), can_edit: false });
            photos.entry((home, theirs)).or_default().extend(WallPhoto::of(&file));
        }
        Ok(photos)
    }
}
