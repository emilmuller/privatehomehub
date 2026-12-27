//! Turning, straightening and cropping. Every program gets the photo the way it was edited, and the photo as it was
//! taken stays with it, so that somebody can go back or decide differently.

use futures::StreamExt;
use hub_protocol::{Edit, Edited, File};
use sqlx::types::Json;
use uuid::Uuid;

use crate::{
    Files, FilesError, Result, Viewer,
    items::{Item, add_blob, blob_id},
};

/// The photo as it was taken.
struct Taken {
    blob: Vec<u8>,
    width: Option<i32>,
    height: Option<i32>,
    /// Where it is, if the photo is edited already, and how.
    before: Option<Edited>,
}

impl Taken {
    fn aspect(&self) -> f32 {
        self.width.zip(self.height).map_or(1., |(width, height)| width.max(1) as f32 / height.max(1) as f32)
    }
}

impl Files {
    pub(crate) async fn edit_of(&self, photo: Uuid) -> Result<Option<Edited>> {
        let found: Option<(Uuid, Json<Edit>)> = sqlx::query_as(
            "select o.id, i.edit from items i join items o on o.parent = i.id and o.edited_from
             where i.id = $1 and i.edit is not null",
        )
        .bind(photo)
        .fetch_optional(&self.0.pool)
        .await?;
        Ok(found.map(|(from, Json(edit))| Edited { from, edit }))
    }

    async fn taken(&self, photo: &Item) -> Result<Taken> {
        let blob = photo.blob.clone().ok_or(FilesError::NotFound)?;
        let Some(before) = self.edit_of(photo.id).await? else {
            return Ok(Taken { blob, width: photo.width, height: photo.height, before: None });
        };
        let (blob, width, height) = sqlx::query_as("select blob, width, height from items where id = $1")
            .bind(before.from)
            .fetch_one(&self.0.pool)
            .await?;
        Ok(Taken { blob, width, height, before: Some(before) })
    }

    /// Makes a photo look like this. It always begins with the photo as it was taken, whatever was done to it before.
    pub async fn edit(&self, viewer: &Viewer, id: Uuid, edit: Edit) -> Result<File> {
        let photo = self.item(viewer, id).await?;
        if photo.kind != "photo" || photo.trashed_at.is_some() {
            return Err(FilesError::BadRequest("Only photos can be edited".into()));
        }
        if !edit.is_valid() {
            return Err(FilesError::BadRequest("This edit isn't possible".into()));
        }
        let taken = self.taken(&photo).await?;
        if edit.is_nothing() {
            return self.as_taken(viewer, &photo, &taken).await;
        }
        if taken.before.is_some_and(|before| before.edit == edit) {
            return self.file(viewer, id).await;
        }

        let key = self.key(photo.audience).await?;
        let content = self.whole(&taken.blob, &key).await?;
        let made = tokio::task::spawn_blocking(move || {
            let made = hub_media::edited(&content, &edit)?;
            // At once, so that nobody sees the photo as it was, or nothing at all.
            let previews = hub_media::previews(made.content.clone())?;
            Ok::<_, hub_media::MediaError>((made, previews))
        });
        let (made, previews) = made
            .await
            .map_err(|_| FilesError::BadRequest("This photo can't be edited".into()))?
            .map_err(|error| FilesError::BadRequest(format!("This photo can't be edited: {error}")))?;
        let name = match photo.name.rsplit_once('.') {
            Some((stem, _)) if photo.mime != made.mime => format!("{stem}.{}", made.ending),
            _ => photo.name.clone(),
        };

        let stored = self.0.store.put(&key, futures::stream::iter([Ok(made.content.into())]).boxed()).await?;
        let mut tx = self.0.pool.begin().await?;
        let blob = add_blob(&mut tx, photo.audience, &stored).await?;
        if taken.before.is_none() {
            sqlx::query(
                "insert into items (audience, parent, kind, name, mime, blob, width, height, taken_at, latitude, longitude,
                                    uploaded_by, live_name, motion_at, motion_len, edited_at, edited_from)
                 select audience, id, 'part', name, mime, blob, width, height, taken_at, latitude, longitude, uploaded_by,
                        live_name, motion_at, motion_len, edited_at, true
                 from items where id = $1 and blob = $2",
            )
            .bind(id)
            .bind(&photo.blob)
            .execute(&mut *tx)
            .await?;
        }
        let changed = sqlx::query(
            "update items set blob = $3, name = $4, mime = $5, width = $6, height = $7, edit = $8, motion_at = null,
                              motion_len = null
             where id = $1 and blob = $2 and trashed_at is null",
        )
        .bind(id)
        .bind(&photo.blob)
        .bind(blob.as_bytes())
        .bind(name)
        .bind(made.mime)
        .bind(made.width as i32)
        .bind(made.height as i32)
        .bind(Json(edit))
        .execute(&mut *tx)
        .await?;
        if changed.rows_affected() == 0 {
            drop(tx);
            self.0.store.delete(&stored.id).await?;
            // Somebody was quicker.
            return Err(FilesError::Conflict);
        }
        self.move_faces(&mut tx, id, &taken, edit).await?;
        sqlx::query("insert into preview_jobs (blob) values ($1) on conflict do nothing")
            .bind(blob.as_bytes())
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        if blob != stored.id {
            self.0.store.delete(&stored.id).await?;
        }
        self.keep_previews(photo.audience, blob.as_bytes(), previews).await?;
        self.0.new_pictures.notify_one();
        self.home_changed();
        self.file(viewer, id).await
    }

    async fn as_taken(&self, viewer: &Viewer, photo: &Item, taken: &Taken) -> Result<File> {
        let Some(before) = taken.before else { return self.file(viewer, photo.id).await };
        let mut tx = self.0.pool.begin().await?;
        self.move_faces(&mut tx, photo.id, taken, Edit::default()).await?;
        // Its name may have been changed since, but not what kind of file it is.
        sqlx::query(
            r"update items i set blob = o.blob, mime = o.mime, width = o.width, height = o.height, edit = null,
                  motion_at = o.motion_at, motion_len = o.motion_len, edited_at = o.edited_at,
                  name = case when i.mime = o.mime then i.name
                              else regexp_replace(i.name, '\.[^.]*$', '') || coalesce(substring(o.name from '\.[^.]*$'), '')
                         end
              from items o where i.id = $1 and o.id = $2",
        )
        .bind(photo.id)
        .bind(before.from)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        self.0.new_pictures.notify_one();
        self.home_changed();
        self.file(viewer, photo.id).await
    }

    /// Who is where in the photo moves along. Whoever was cut off is still in it, but nowhere to be seen.
    async fn move_faces(&self, tx: &mut sqlx::PgConnection, photo: Uuid, taken: &Taken, edit: Edit) -> Result<()> {
        let before = taken.before.map(|before| before.edit).unwrap_or_default();
        let aspect = taken.aspect();
        let faces: Vec<(Uuid, f32, f32, f32, f32)> = sqlx::query_as(
            "select id, face_x, face_y, face_w, face_h
             from (select id, item, face_x, face_y, face_w, face_h from tags
                   union all select id, item, face_x, face_y, face_w, face_h from contact_tags) t
             where item = $1 and face_x is not null and face_y is not null and face_w is not null and face_h is not null",
        )
        .bind(photo)
        .fetch_all(&mut *tx)
        .await?;
        for (tag, x, y, width, height) in faces {
            let corners = [(x, y), (x + width, y), (x, y + height), (x + width, y + height)]
                .map(|corner| edit.forward(before.backward(corner, aspect), aspect));
            let (left, right) = ends(corners.map(|(x, _)| x));
            let (top, bottom) = ends(corners.map(|(_, y)| y));
            let middle = ((left + right) / 2., (top + bottom) / 2.);
            let is_seen = [middle.0, middle.1].into_iter().all(|n| (0.0..=1.0).contains(&n));
            let inside = is_seen.then(|| {
                let (left, top) = (left.max(0.), top.max(0.));
                [left, top, right.min(1.) - left, bottom.min(1.) - top]
            });
            // An id is in one of the two.
            sqlx::query(
                "with moved as (
                     update contact_tags set face_x = $2, face_y = $3, face_w = $4, face_h = $5 where id = $1)
                 update tags set face_x = $2, face_y = $3, face_w = $4, face_h = $5 where id = $1",
            )
            .bind(tag)
            .bind(inside.map(|face| face[0]))
            .bind(inside.map(|face| face[1]))
            .bind(inside.map(|face| face[2]))
            .bind(inside.map(|face| face[3]))
            .execute(&mut *tx)
            .await?;
        }
        Ok(())
    }

    async fn whole(&self, blob: &[u8], key: &hub_blobs::Key) -> Result<Vec<u8>> {
        use futures::TryStreamExt;
        let len: i64 =
            sqlx::query_scalar("select len from blobs where id = $1").bind(blob).fetch_one(&self.0.pool).await?;
        if len as u64 > hub_media::MAX_PICTURE {
            return Err(FilesError::BadRequest("This photo is too large to edit".into()));
        }
        let content = self.0.store.read(&blob_id(blob)?, key, 0..len as u64).await?;
        Ok(content.map_ok(|bytes| bytes.to_vec()).try_concat().await?)
    }
}

fn ends(all: [f32; 4]) -> (f32, f32) {
    (all.into_iter().fold(f32::MAX, f32::min), all.into_iter().fold(f32::MIN, f32::max))
}
