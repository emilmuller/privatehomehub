//! Recognises people in photos, if they want that.
//!
//! Everybody decides for themselves, and whoever looks after them for those without an account, such as small children.
//! Until then, nothing is recognised. What is kept is only what the faces of those who said yes look like, taken from photos in
//! which somebody said who it is. A face that matches nobody is forgotten right away.
//!
//! What somebody looks like in a private photo is only used for private photos of the same user. Otherwise a name in a
//! shared photo could tell others about it.

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use futures::TryStreamExt;
use hub_home::Entry;
use hub_live::To;
use hub_protocol::{Face, FaceIn, Guess, InPhotos, Person};
use hub_vision::{Faces, Seen, Vector, find_faces};
use image::RgbImage;
use uuid::Uuid;

use crate::{Files, FilesError, Result, Viewer, albums::At, items::blob_id};

/// Two places that share more than this are the same face.
const SAME_PLACE: f32 = 0.3;

fn place(seen: &Seen) -> Face {
    Face { x: seen.x, y: seen.y, width: seen.width, height: seen.height }
}

/// How much of two places is shared, between 0 and 1.
fn overlap(a: &Face, b: &Face) -> f32 {
    let width = (a.x + a.width).min(b.x + b.width) - a.x.max(b.x);
    let height = (a.y + a.height).min(b.y + b.height) - a.y.max(b.y);
    let shared = width.max(0.) * height.max(0.);
    shared / (a.width * a.height + b.width * b.height - shared).max(f32::MIN_POSITIVE)
}

/// Somebody who is in a photo already.
#[derive(sqlx::FromRow)]
struct There {
    id: Uuid,
    person: Uuid,
    confirmed: bool,
    #[sqlx(flatten)]
    at: At,
}

impl Files {
    // Choices

    /// Everybody at home, with how often and where they are in the photos that whoever asks can see.
    pub async fn people_in_photos(&self, viewer: &Viewer) -> Result<Vec<InPhotos>> {
        #[derive(sqlx::FromRow)]
        struct Row {
            id: Uuid,
            item: Uuid,
            person: Uuid,
            confirmed: bool,
            #[sqlx(flatten)]
            at: At,
        }
        let recognised: Vec<Uuid> = sqlx::query_scalar("select person from recognised").fetch_all(&self.0.pool).await?;
        let tags: Vec<Row> = sqlx::query_as(
            "select t.id, t.item, t.person, t.confirmed, t.face_x, t.face_y, t.face_w, t.face_h
             from tags t join items i on i.id = t.item
             where t.home is null and i.audience = any($1) and i.trashed_at is null order by i.taken_at desc, i.id",
        )
        .bind(viewer.audiences())
        .fetch_all(&self.0.pool)
        .await?;
        let mut of: HashMap<Uuid, Vec<Row>> = HashMap::new();
        for tag in tags {
            of.entry(tag.person).or_default().push(tag);
        }
        let people = self.0.home.people().await?;
        let everybody: Vec<Uuid> = people.iter().map(|person| person.id).collect();
        let decides = self.0.vault.decides_for(viewer.user, &everybody).await?;
        let people = people.into_iter().map(|person| {
            let tags = of.remove(&person.id).unwrap_or_default();
            // The largest face among the newest, and any photo at all if there is none.
            let size = |face: &Face| face.width * face.height;
            let face = tags.iter().filter(|tag| tag.confirmed).filter_map(|tag| Some((tag.item, tag.at.face()?)));
            let largest = face.take(12).max_by(|a, b| size(&a.1).total_cmp(&size(&b.1)));
            let portrait = largest.map(|(file, face)| FaceIn { file, face: Some(face) });
            let guesses = tags.iter().filter(|tag| !tag.confirmed);
            InPhotos {
                person: person.id,
                count: tags.len() as u64,
                portrait: portrait.or_else(|| tags.first().map(|tag| FaceIn { file: tag.item, face: tag.at.face() })),
                recognised: recognised.contains(&person.id),
                may_decide: decides.contains(&person.id),
                guesses: guesses
                    .filter_map(|tag| Some(Guess { tag: tag.id, file: tag.item, face: tag.at.face()? }))
                    .take(24)
                    .collect(),
            }
        });
        Ok(people.collect())
    }

    /// Says yes or no for somebody. After a no, everything is gone that was known about their face, and all guesses.
    pub async fn recognise(&self, viewer: &Viewer, person: Uuid, yes: bool) -> Result<()> {
        self.0.home.person(person).await?.ok_or(FilesError::NotFound)?;
        if self.0.vault.decides_for(viewer.user, &[person]).await?.is_empty() {
            return Err(FilesError::NotAllowed(
                "Only this person, or someone who manages their account, can change this",
            ));
        }
        if yes {
            sqlx::query("insert into recognised (person, said_by) values ($1, $2) on conflict do nothing")
                .bind(person)
                .bind(viewer.user)
                .execute(&self.0.pool)
                .await?;
            self.0.new_faces.notify_one();
        } else {
            sqlx::query("delete from recognised where person = $1").bind(person).execute(&self.0.pool).await?;
        }
        Ok(())
    }

    /// Somebody is not at home here any more. The photos of them stay, but do not say that it is them.
    /// Somebody belongs to this home now, and everyone there knows them. So whoever sees a photo of them sees who it is.
    pub async fn moved_in(&self, person: &Person) -> Result<()> {
        let mut tx = self.0.pool.begin().await?;
        sqlx::query(
            "insert into tags (item, person, name, face_x, face_y, face_w, face_h, confirmed, tagged_by, created_at)
             select item, contact, $2, face_x, face_y, face_w, face_h, true, tagged_by, created_at
             from contact_tags where contact = $1 on conflict do nothing",
        )
        .bind(person.id)
        .bind(&person.name)
        .execute(&mut *tx)
        .await?;
        sqlx::query("delete from contact_tags where contact = $1").bind(person.id).execute(&mut *tx).await?;
        tx.commit().await?;
        self.0.live.tell(To::Everyone, "tags");
        Ok(())
    }

    /// Somebody doesn't belong to this home any more. Photos still say who it is, but nobody looks for their face.
    pub async fn moved_out(&self, person: Uuid) -> Result<()> {
        let mut tx = self.0.pool.begin().await?;
        sqlx::query(
            "insert into contact_tags (item, contact, face_x, face_y, face_w, face_h, tagged_by, created_at)
             select item, person, face_x, face_y, face_w, face_h, coalesce(tagged_by, $2), created_at
             from tags where person = $1 and home is null and confirmed on conflict do nothing",
        )
        .bind(person)
        .bind(Uuid::nil())
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        self.forget_person(person).await?;
        self.0.live.tell(To::Everyone, "tags");
        Ok(())
    }

    pub async fn forget_person(&self, person: Uuid) -> Result<()> {
        let mut tx = self.0.pool.begin().await?;
        sqlx::query("delete from recognised where person = $1").bind(person).execute(&mut *tx).await?;
        sqlx::query("delete from tags where person = $1 and home is null").bind(person).execute(&mut *tx).await?;
        Ok(tx.commit().await?)
    }

    /// Where faces are in a photo, so that somebody can say whose they are. This recognises nobody and keeps nothing.
    pub async fn faces(&self, viewer: &Viewer, id: Uuid) -> Result<Vec<Face>> {
        let item = self.item(viewer, id).await?;
        let Some(preview) = self.large_preview(item.blob.as_deref().unwrap_or_default()).await? else {
            return Ok(Vec::new());
        };
        let picture = self.picture(&preview, item.audience).await?;
        Ok(find_faces(picture).await?.iter().map(place).collect())
    }

    pub(crate) async fn large_preview(&self, source: &[u8]) -> Result<Option<Vec<u8>>> {
        let preview = sqlx::query_scalar("select blob from previews where source = $1 and size = 'large'");
        Ok(preview.bind(source).fetch_optional(&self.0.pool).await?)
    }

    async fn face_model(&self) -> Result<Option<&Faces>> {
        let Some(folder) = &self.0.eyes.folder else { return Ok(None) };
        Ok(Some(self.0.eyes.faces.get_or_try_init(|| Faces::open(folder)).await?))
    }

    pub(crate) async fn picture(&self, preview: &[u8], audience: Uuid) -> Result<Arc<RgbImage>> {
        let content = self.0.store.read(&blob_id(preview)?, &self.key(audience).await?, 0..u64::MAX).await?;
        let content = content.map_ok(|bytes| bytes.to_vec()).try_concat().await?;
        let picture = tokio::task::spawn_blocking(move || image::load_from_memory(&content).map(|it| it.to_rgb8()));
        Ok(Arc::new(picture.await??))
    }

    // In the background

    /// Learns from what people said, then looks for those who want to be found.
    pub(crate) async fn recognise_people(&self) -> Result<()> {
        let anybody: bool =
            sqlx::query_scalar("select exists (select from recognised)").fetch_one(&self.0.pool).await?;
        if !anybody {
            return Ok(());
        }
        let Some(faces) = self.face_model().await? else { return Ok(()) };
        // Tried again the next time.
        let mut failed: Vec<Vec<u8>> = Vec::new();
        loop {
            self.learn_faces(faces).await?;
            let next: Option<(Vec<u8>, Vec<u8>, Uuid, i64)> = sqlx::query_as(
                "select p.source, p.blob, b.audience, r.round from previews p join blobs b on b.id = p.source,
                     face_rounds r
                 where p.size = 'large' and p.source <> all($1)
                   and exists (select from known_faces where length(vector) > 0)
                   and exists (select from items i where i.blob = p.source and i.trashed_at is null
                       and i.kind <> 'file' and (i.parent = any(array(select id from out_of_photos))) is not true)
                   and not exists (select from looked_for_faces l where l.source = p.source and l.round >= r.round)
                 order by b.added_at desc limit 1",
            )
            .bind(&failed)
            .fetch_optional(&self.0.pool)
            .await?;
            let Some((source, preview, audience, round)) = next else { return Ok(()) };
            if let Err(error) = self.look_for_people(faces, &source, &preview, audience).await {
                tracing::warn!("Looking for people in a photo failed: {error}");
                failed.push(source);
                continue;
            }
            sqlx::query(
                "insert into looked_for_faces (source, round) select id, $2 from blobs where id = $1
                 on conflict (source) do update set round = excluded.round",
            )
            .bind(source)
            .bind(round)
            .execute(&self.0.pool)
            .await?;
            let said = Entry::hub("faces", "Looked for people in photos").because("Someone turned on face recognition");
            self.say(audience, said.counting(1, "photo", "photos")).await?;
        }
    }

    /// Notes what the faces look like of which somebody said whose they are.
    async fn learn_faces(&self, faces: &Faces) -> Result<()> {
        type Row = (Uuid, Uuid, Uuid, Vec<u8>, Uuid);
        let new: Vec<Row> = sqlx::query_as(
            "select t.id, t.person, t.item, p.blob, i.audience from tags t
             join recognised r on r.person = t.person
             join items i on i.id = t.item and i.trashed_at is null
             join previews p on p.source = i.blob and p.size = 'large'
             where t.home is null and t.confirmed and not exists (select from known_faces k where k.tag = t.id)
             order by t.created_at desc",
        )
        .fetch_all(&self.0.pool)
        .await?;
        for (tag, person, item, preview, audience) in new {
            let picture = match self.picture(&preview, audience).await {
                // Tried again the next time, for example because the hub is still getting its files back from a backup.
                Err(FilesError::Storage(hub_blobs::Error::NotFound(_))) => continue,
                picture => picture?,
            };
            let seen = find_faces(picture.clone()).await?;
            let there = self.there(item).await?;
            let marked = there.iter().find(|it| it.id == tag).and_then(|it| it.at.face());
            let face = match (marked, &seen[..]) {
                (Some(marked), _) => seen.iter().find(|face| overlap(&place(face), &marked) > SAME_PLACE).copied(),
                // Nobody said which face it is, but there is only one, and only one person.
                (None, [only]) if there.iter().filter(|it| it.confirmed).count() == 1 => Some(*only),
                _ => None,
            };
            let vector = match face {
                Some(face) => {
                    if marked.is_none() {
                        self.mark(tag, &place(&face)).await?;
                    }
                    faces.describe(picture, face).await?.to_bytes()
                }
                None => Vec::new(),
            };
            // They may have changed their mind in the meantime.
            sqlx::query(
                "insert into known_faces (tag, person, model, vector)
                 select t.id, r.person, $3, $4 from tags t, recognised r where t.id = $1 and r.person = $2
                 on conflict do nothing",
            )
            .bind(tag)
            .bind(person)
            .bind(Faces::MODEL)
            .bind(vector)
            .execute(&self.0.pool)
            .await?;
        }
        Ok(())
    }

    async fn there(&self, item: Uuid) -> Result<Vec<There>> {
        Ok(sqlx::query_as("select id, person, confirmed, face_x, face_y, face_w, face_h from tags where item = $1")
            .bind(item)
            .fetch_all(&self.0.pool)
            .await?)
    }

    async fn mark(&self, tag: Uuid, face: &Face) -> Result<()> {
        sqlx::query("update tags set face_x = $2, face_y = $3, face_w = $4, face_h = $5 where id = $1")
            .bind(tag)
            .bind(face.x)
            .bind(face.y)
            .bind(face.width)
            .bind(face.height)
            .execute(&self.0.pool)
            .await?;
        Ok(())
    }

    async fn look_for_people(&self, faces: &Faces, source: &[u8], preview: &[u8], audience: Uuid) -> Result<()> {
        let known: Vec<(Uuid, Vec<u8>)> = sqlx::query_as(
            "select k.person, k.vector from known_faces k
             join tags t on t.id = k.tag join items i on i.id = t.item join audiences a on a.id = i.audience
             where k.model = $1 and length(k.vector) > 0 and (i.audience = $2 or a.owner is null)",
        )
        .bind(Faces::MODEL)
        .bind(audience)
        .fetch_all(&self.0.pool)
        .await?;
        if known.is_empty() {
            return Ok(());
        }
        let known: Vec<(Uuid, Vector)> =
            known.iter().map(|(person, bytes)| (*person, Vector::from_bytes(bytes))).collect();
        let picture = self.picture(preview, audience).await?;
        let mut matches: Vec<(f32, Uuid, usize)> = Vec::new();
        let seen = find_faces(picture.clone()).await?;
        for (n, face) in seen.iter().enumerate() {
            let vector = faces.describe(picture.clone(), *face).await?;
            let similar = known.iter().map(|(person, known)| (known.similarity(&vector), *person, n));
            matches.extend(similar.filter(|(similarity, ..)| *similarity >= Faces::SAME));
        }
        // The surest first. Nobody is in a photo twice, and no face belongs to two people.
        matches.sort_by(|a, b| b.0.total_cmp(&a.0));

        let items: Vec<Uuid> = sqlx::query_scalar(
            "select i.id from items i where i.blob = $1 and i.trashed_at is null
               and (i.parent = any(array(select id from out_of_photos))) is not true",
        )
        .bind(source)
        .fetch_all(&self.0.pool)
        .await?;
        for item in items {
            let there = self.there(item).await?;
            let wrong: Vec<Uuid> = sqlx::query_scalar("select person from not_them where item = $1")
                .bind(item)
                .fetch_all(&self.0.pool)
                .await?;
            let mut people: HashSet<Uuid> = wrong.into_iter().collect();
            let mut taken: Vec<Face> = there.iter().filter_map(|it| it.at.face()).collect();
            for (_, person, n) in &matches {
                let face = place(&seen[*n]);
                if people.contains(person) || taken.iter().any(|other| overlap(other, &face) > SAME_PLACE) {
                    continue;
                }
                match there.iter().find(|it| it.person == *person) {
                    // Somebody said that they are here, but not where.
                    Some(tag) if tag.at.face().is_none() => self.mark(tag.id, &face).await?,
                    Some(_) => continue,
                    None => self.guess(item, *person, &face).await?,
                }
                people.insert(*person);
                taken.push(face);
            }
        }
        Ok(())
    }

    async fn guess(&self, item: Uuid, person: Uuid, face: &Face) -> Result<()> {
        let Some(person) = self.0.home.person(person).await? else { return Ok(()) };
        // They may have changed their mind in the meantime.
        sqlx::query(
            "insert into tags (item, person, name, face_x, face_y, face_w, face_h, confirmed)
             select $1, r.person, $3, $4, $5, $6, $7, false from recognised r where r.person = $2
             on conflict do nothing",
        )
        .bind(item)
        .bind(person.id)
        .bind(person.name)
        .bind(face.x)
        .bind(face.y)
        .bind(face.width)
        .bind(face.height)
        .execute(&self.0.pool)
        .await?;
        Ok(())
    }
}
