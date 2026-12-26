//! Contacts in photos.
//!
//! A photo is for some people, and a contact for others. Only those who can see both get to know that the contact is in the
//! photo. That is why these tags are apart from the others, and have no name: only the contacts of whoever looks know it.
//!
//! Nobody's face is learned from them. Whoever lives here says yes to that first, and a contact was never asked.

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use hub_contacts::{ContactsError, NewPicture};
use hub_home::Asking;
use hub_index::Audience as Shelf;
use hub_live::To;
use hub_protocol::{
    Audience, ContactInPhotos, Face, FaceIn, NewTag, Tag, Tagged,
    contacts::{Contact, PictureFrom},
};
use uuid::Uuid;

use crate::{Files, FilesError, Result, Viewer, albums::At, items::Item};

#[derive(sqlx::FromRow)]
struct Row {
    id: Uuid,
    item: Uuid,
    contact: Uuid,
    #[sqlx(flatten)]
    at: At,
}

impl Row {
    fn show(&self, contact: &Contact) -> Tag {
        let tag = NewTag { who: Tagged::Contact(contact.id), name: contact.name.clone(), face: self.at.face() };
        Tag { id: self.id, tag, confirmed: true, seen_by: Some(contact.audience) }
    }
}

/// `None` for somebody from another home. They get to see no contacts.
fn asking(viewer: &Viewer) -> Option<Asking> {
    (!viewer.user.is_nil()).then_some(Asking { user: viewer.user, person: viewer.person })
}

impl Files {
    /// All that somebody can see.
    async fn contacts_of(&self, viewer: &Viewer) -> Result<Vec<Contact>> {
        match asking(viewer) {
            Some(me) => Ok(self.0.contacts.all(me).await?.contacts),
            None => Ok(Vec::new()),
        }
    }

    async fn contact(&self, viewer: &Viewer, id: Uuid) -> Result<Option<Contact>> {
        let Some(me) = asking(viewer) else { return Ok(None) };
        match self.0.contacts.one(me, id).await {
            Err(ContactsError::NotFound) => Ok(None),
            contact => Ok(Some(contact?)),
        }
    }

    /// Whom this id is for, as far as whoever asks can know: somebody who lives here, or one of their contacts.
    pub async fn whom(&self, viewer: &Viewer, id: Uuid) -> Result<Tagged> {
        if self.0.home.person(id).await?.is_some() {
            return Ok(Tagged::Person(id));
        }
        self.contact(viewer, id).await?.map(|contact| Tagged::Contact(contact.id)).ok_or(FilesError::NotFound)
    }

    pub(crate) async fn sees_contact(&self, viewer: &Viewer, id: Uuid) -> Result<bool> {
        // Mostly it is somebody who lives here.
        let is_tagged = "select exists (select from contact_tags where contact = $1)";
        let is_tagged: bool = sqlx::query_scalar(is_tagged).bind(id).fetch_one(&self.0.pool).await?;
        Ok(is_tagged && self.contact(viewer, id).await?.is_some())
    }

    /// The contacts in a photo that whoever looks can see. They have made sure that they can see the photo.
    pub(crate) async fn contact_tags(&self, viewer: &Viewer, item: Uuid) -> Result<Vec<Tag>> {
        let rows: Vec<Row> = sqlx::query_as("select * from contact_tags where item = $1 order by face_x, created_at")
            .bind(item)
            .fetch_all(&self.0.pool)
            .await?;
        if rows.is_empty() {
            return Ok(Vec::new());
        }
        let known: HashMap<Uuid, Contact> =
            self.contacts_of(viewer).await?.into_iter().map(|contact| (contact.id, contact)).collect();
        Ok(rows.iter().filter_map(|row| Some(row.show(known.get(&row.contact)?))).collect())
    }

    /// Tagging the same one again moves the tag.
    pub(crate) async fn tag_contact(
        &self,
        viewer: &Viewer,
        photo: &Item,
        contact: Uuid,
        face: Option<Face>,
    ) -> Result<Tag> {
        let contact = self.contact(viewer, contact).await?.ok_or(FilesError::NotFound)?;
        let row: Row = sqlx::query_as(
            "insert into contact_tags as t (item, contact, face_x, face_y, face_w, face_h, tagged_by)
             values ($1, $2, $3, $4, $5, $6, $7)
             on conflict (item, contact) do update set tagged_by = excluded.tagged_by,
                 face_x = coalesce(excluded.face_x, t.face_x), face_y = coalesce(excluded.face_y, t.face_y),
                 face_w = coalesce(excluded.face_w, t.face_w), face_h = coalesce(excluded.face_h, t.face_h)
             returning *",
        )
        .bind(photo.id)
        .bind(contact.id)
        .bind(face.map(|face| face.x))
        .bind(face.map(|face| face.y))
        .bind(face.map(|face| face.width))
        .bind(face.map(|face| face.height))
        .bind(viewer.user)
        .fetch_one(&self.0.pool)
        .await?;
        self.tell_of_contact(viewer, photo, contact.audience);
        if let Some(face) = row.at.face() {
            self.look_like(viewer, photo, contact.clone(), face);
        }
        Ok(row.show(&contact))
    }

    /// Whether the tag was that of a contact. Whoever cannot see the contact does not hear that there is one.
    pub(crate) async fn untag_contact(&self, viewer: &Viewer, photo: &Item, tag: Uuid) -> Result<bool> {
        let contact: Option<Uuid> = sqlx::query_scalar("select contact from contact_tags where id = $1 and item = $2")
            .bind(tag)
            .bind(photo.id)
            .fetch_optional(&self.0.pool)
            .await?;
        let Some(contact) = contact else { return Ok(false) };
        let Some(contact) = self.contact(viewer, contact).await? else { return Ok(false) };
        sqlx::query("delete from contact_tags where id = $1").bind(tag).execute(&self.0.pool).await?;
        self.tell_of_contact(viewer, photo, contact.audience);
        if let Some(me) = asking(viewer) {
            self.0.contacts.forget_photo(me, &contact, photo.id).await?;
        }
        Ok(true)
    }

    /// Shows a contact who has no picture with their face from this photo, while nobody waits for it.
    fn look_like(&self, viewer: &Viewer, photo: &Item, contact: Contact, face: Face) {
        // Everybody who can see the contact will see this part of the photo.
        let seen_by = viewer.space(photo.audience);
        let is_seen = contact.audience == Audience::Private || [Audience::Home, contact.audience].contains(&seen_by);
        let (Some(me), Some(blob), true) = (asking(viewer), photo.blob.clone(), is_seen) else { return };
        let (files, audience, photo) = (self.clone(), photo.audience, photo.id);
        tokio::spawn(async move {
            if let Err(error) = files.cut_out(me, &contact, (photo, blob, audience), face).await {
                tracing::warn!("A contact stays without the picture from a photo: {error}");
            }
        });
    }

    async fn cut_out(
        &self,
        me: Asking,
        contact: &Contact,
        (photo, blob, audience): (Uuid, Vec<u8>, Uuid),
        face: Face,
    ) -> Result<()> {
        if !self.0.contacts.wants_picture(contact).await? {
            return Ok(());
        }
        let Some(preview) = self.large_preview(&blob).await? else { return Ok(()) };
        let picture = Arc::unwrap_or_clone(self.picture(&preview, audience).await?).into();
        let place = [face.x, face.y, face.width, face.height];
        if let Ok(content) = tokio::task::spawn_blocking(move || hub_media::face_at(&picture, place)).await? {
            let picture = NewPicture { content, from: PictureFrom::Photo { photo } };
            self.0.contacts.keep_picture(me, contact, picture).await?;
        }
        Ok(())
    }

    /// Only the apps of those who can see the contact hear that there is something new.
    fn tell_of_contact(&self, viewer: &Viewer, photo: &Item, seen_by: Audience) {
        let audience = if seen_by == Audience::Home { viewer.space(photo.audience) } else { seen_by };
        let to = match audience {
            Audience::Home => To::Everyone,
            Audience::Private => To::User(viewer.user),
            Audience::Circle(id) => To::User(id),
        };
        self.0.live.tell(to, "tags");
    }

    /// Those that are in photos, with how often, the ones in most photos first.
    pub async fn contacts_in_photos(&self, viewer: &Viewer) -> Result<Vec<ContactInPhotos>> {
        let rows: Vec<Row> = sqlx::query_as(
            "select t.* from contact_tags t join items i on i.id = t.item
             where i.audience = any($1) and i.trashed_at is null order by i.taken_at desc, i.id",
        )
        .bind(viewer.audiences())
        .fetch_all(&self.0.pool)
        .await?;
        if rows.is_empty() {
            return Ok(Vec::new());
        }
        let mut of: HashMap<Uuid, Vec<Row>> = HashMap::new();
        for row in rows {
            of.entry(row.contact).or_default().push(row);
        }
        let shown = self.contacts_of(viewer).await?.into_iter().filter_map(|contact| {
            let tags = of.remove(&contact.id)?;
            let face = tags.iter().find(|tag| tag.at.face().is_some()).or(tags.first())?;
            Some(ContactInPhotos {
                contact: contact.id,
                name: contact.name,
                audience: contact.audience,
                count: tags.len() as u64,
                portrait: FaceIn { file: face.item, face: face.at.face() },
            })
        });
        let mut shown: Vec<_> = shown.collect();
        // Stable, so equals stay in the order of their names.
        shown.sort_by_key(|contact| std::cmp::Reverse(contact.count));
        Ok(shown)
    }

    /// Which contacts a search can be about: those that whoever searches can see and that are in photos.
    pub(crate) async fn contacts_to_find(&self, viewer: &Viewer) -> Result<Vec<(Uuid, String)>> {
        let tagged = self.tagged_contacts().await?;
        if tagged.is_empty() {
            return Ok(Vec::new());
        }
        let known = self.contacts_of(viewer).await?.into_iter().filter(|contact| tagged.contains(&contact.id));
        Ok(known.map(|contact| (contact.id, contact.name)).collect())
    }

    /// The same for the search for everything, which knows the shelves that somebody can reach and not who it is.
    pub(crate) async fn contacts_on_shelves(&self, shelves: &[Shelf]) -> Result<Vec<(Uuid, String)>> {
        let tagged = self.tagged_contacts().await?;
        let mut known = Vec::new();
        if !tagged.is_empty() {
            for shelf in shelves {
                let owner = match shelf {
                    Shelf::Home => None,
                    Shelf::Own(id) => Some(*id),
                };
                known.extend(self.0.contacts.names(owner).await?);
            }
            known.retain(|(id, _)| tagged.contains(id));
        }
        Ok(known)
    }

    /// The photos with those of these ids that are contacts on this shelf.
    pub(crate) async fn photos_with_contacts(&self, shelf: Shelf, ids: &[Uuid]) -> Result<Vec<Uuid>> {
        let photos: Vec<(Uuid, Uuid)> =
            sqlx::query_as("select contact, item from contact_tags where contact = any($1)")
                .bind(ids)
                .fetch_all(&self.0.pool)
                .await?;
        if photos.is_empty() {
            return Ok(Vec::new());
        }
        let known: HashSet<Uuid> = self.contacts_on_shelves(&[shelf]).await?.into_iter().map(|(id, _)| id).collect();
        Ok(photos.into_iter().filter(|(contact, _)| known.contains(contact)).map(|(_, item)| item).collect())
    }

    /// Nobody else could see these contacts, so nobody can see their tags any more.
    pub(crate) async fn forget_contacts_of(&self, owner: Uuid) -> Result<()> {
        let contacts: Vec<Uuid> = self.0.contacts.names(Some(owner)).await?.into_iter().map(|(id, _)| id).collect();
        sqlx::query("delete from contact_tags where contact = any($1)").bind(contacts).execute(&self.0.pool).await?;
        Ok(())
    }

    async fn tagged_contacts(&self) -> Result<HashSet<Uuid>> {
        let tagged: Vec<Uuid> =
            sqlx::query_scalar("select distinct contact from contact_tags").fetch_all(&self.0.pool).await?;
        Ok(tagged.into_iter().collect())
    }
}
