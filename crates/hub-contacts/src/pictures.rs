//! What contacts look like.
//!
//! A picture that somebody at home chose comes first, then the one that the contact has in their own home, if that is
//! connected with this one, and only then one that the hub or the assistant found. Everybody who can see a contact sees the
//! same picture, and can see where it is from.
//!
//! By itself, the hub only looks for the logos of companies, on the website that stands with the contact. A wrong face is
//! worse than none, so it never guesses what a person looks like. The assistant can look for that when somebody asks.

use std::collections::{HashMap, HashSet};

use futures::StreamExt;
use hub_home::{Asking, Entry};
use hub_live::To;
use hub_logos::{Logo, is_company};
use hub_protocol::{
    Audience,
    contacts::{Contact, ContactPicture, PICTURES, PictureFrom, Ways},
    homes::PersonElsewhere,
};
use jiff::{Timestamp, ToSpan};
use jiff_sqlx::ToSqlx;
use sqlx::{FromRow, types::Json};
use uuid::Uuid;

use crate::{Contacts, ContactsError, Result, Ties};

/// How many websites to ask at the same time.
const TOGETHER: usize = 4;
/// When to look again, in days: after a logo was there, after there was none, and after the website did not answer.
const FOUND: i64 = 60;
const NONE: i64 = 14;
const LATER: i64 = 1;

/// A picture that is not here yet.
pub struct NewPicture {
    /// Square, as a JPEG or a PNG.
    pub content: Vec<u8>,
    pub from: PictureFrom,
}

#[derive(FromRow)]
struct Row {
    contact: Uuid,
    origin: String,
    version: Uuid,
    has_picture: bool,
    source: Option<Json<PictureFrom>>,
}

impl Row {
    fn is_chosen(&self) -> bool {
        self.origin == "chosen"
    }

    fn show(&self) -> Option<ContactPicture> {
        let from = self.source.as_ref().map_or(PictureFrom::Chosen, |source| source.0.clone());
        self.has_picture.then(|| ContactPicture { contact: self.contact, version: self.version.to_string(), from })
    }
}

/// The words of a name in the order of the alphabet, because some write the last one first.
pub(crate) fn words(name: &str) -> Vec<String> {
    let words = name.split(|letter: char| !letter.is_alphanumeric()).filter(|word| !word.is_empty());
    let mut words: Vec<String> = words.map(str::to_lowercase).collect();
    words.sort();
    words.dedup();
    words
}

/// People in connected homes, by what they can be called: `Kari Holm`, or `Kari` in the home `Holm`. One word is not
/// enough, and neither is a name that several of them have.
fn by_name<'p>(
    people: impl IntoIterator<Item = (&'p str, &'p PersonElsewhere)>,
) -> HashMap<Vec<String>, Option<&'p PersonElsewhere>> {
    let mut known: HashMap<Vec<String>, Option<&PersonElsewhere>> = HashMap::new();
    for (home, person) in people {
        let names: HashSet<Vec<String>> =
            [words(&person.name), words(&format!("{} {home}", person.name))].into_iter().collect();
        for name in names.into_iter().filter(|name| name.len() > 1) {
            let one = known.entry(name).or_insert(Some(person));
            *one = one.filter(|one| one.id == person.id);
        }
    }
    known
}

/// Where a company has its website, if the contact is one.
fn company(name: &str, ways: &Ways) -> Option<String> {
    let links = ways.links.iter().filter(|way| is_company(name, way.value.trim(), false));
    let link = links.filter_map(|way| hub_sites::site(way.value.trim())).next();
    let emails =
        || ways.emails.iter().filter(|way| way.value.contains('@') && is_company(name, way.value.trim(), false));
    link.or_else(|| emails().find_map(|way| hub_sites::site_of_mail(way.value.trim())))
}

impl Ties {
    /// Everything that is known about the pictures of these.
    async fn pictures(&self, contacts: &[Uuid]) -> Result<Vec<Row>> {
        Ok(sqlx::query_as(
            "select contact, origin, version, picture is not null as has_picture, source from pictures
             where contact = any($1) order by origin",
        )
        .bind(contacts)
        .fetch_all(&self.0)
        .await?)
    }

    async fn keep_picture(&self, contact: Uuid, picture: &NewPicture, by: Option<Uuid>) -> Result<()> {
        let is_chosen = picture.from == PictureFrom::Chosen;
        sqlx::query(
            "insert into pictures (contact, origin, picture, source, added_by) values ($1, $2, $3, $4, $5)
             on conflict (contact, origin) do update set picture = excluded.picture, source = excluded.source,
                 added_by = excluded.added_by, added_at = now(), version = gen_random_uuid()",
        )
        .bind(contact)
        .bind(if is_chosen { "chosen" } else { "found" })
        .bind(&picture.content)
        .bind((!is_chosen).then(|| Json(&picture.from)))
        .bind(by)
        .execute(&self.0)
        .await?;
        Ok(())
    }

    async fn same_people(&self, contacts: &[Uuid]) -> Result<HashMap<Uuid, Option<Uuid>>> {
        let said: Vec<(Uuid, Option<Uuid>)> =
            sqlx::query_as("select contact, person from same_people where contact = any($1)")
                .bind(contacts)
                .fetch_all(&self.0)
                .await?;
        Ok(said.into_iter().collect())
    }

    async fn say_who(&self, contact: Uuid, person: Option<Uuid>, by: Uuid) -> Result<()> {
        sqlx::query(
            "insert into same_people (contact, person, said_by) values ($1, $2, $3)
             on conflict (contact) do update set person = excluded.person, said_by = excluded.said_by",
        )
        .bind(contact)
        .bind(person)
        .bind(by)
        .execute(&self.0)
        .await?;
        Ok(())
    }

    /// Nobody can see these contacts any more, and nobody can bring them back.
    pub(crate) async fn forget_pictures(&self, contacts: &[Uuid]) -> Result<()> {
        for table in ["pictures", "same_people", "looked_for"] {
            let delete = format!("delete from {table} where contact = any($1)");
            sqlx::query(sqlx::AssertSqlSafe(delete)).bind(contacts).execute(&self.0).await?;
        }
        Ok(())
    }
}

impl Contacts {
    /// The pictures of all contacts that somebody can see.
    pub async fn pictures(&self, me: Asking) -> Result<Vec<ContactPicture>> {
        let contacts = self.all(me).await?.contacts;
        let pictures = self.pictures_of(&contacts).await?;
        self.look_for_logos(me, contacts);
        Ok(pictures)
    }

    async fn pictures_of(&self, contacts: &[Contact]) -> Result<Vec<ContactPicture>> {
        let ids: Vec<Uuid> = contacts.iter().map(|contact| contact.id).collect();
        let mut rows: HashMap<Uuid, Vec<Row>> = HashMap::new();
        for row in self.ties.pictures(&ids).await? {
            rows.entry(row.contact).or_default().push(row);
        }
        let (people, said) = (self.homes.people_elsewhere().await?, self.ties.same_people(&ids).await?);
        let called = by_name(people.iter().map(|(home, person)| (home.name.as_str(), person)));
        let elsewhere = |contact: &Contact| {
            let person = match said.get(&contact.id) {
                Some(said) => people.iter().map(|(_, person)| person).find(|person| Some(person.id) == *said),
                None => called.get(&words(&contact.name)).copied().flatten(),
            }?;
            let from = PictureFrom::Elsewhere { person: person.id };
            Some(ContactPicture { contact: contact.id, version: person.picture.clone()?, from })
        };
        let picture = |contact: &Contact| {
            let rows = rows.get(&contact.id).map(Vec::as_slice).unwrap_or_default();
            let own = |chosen| rows.iter().find(|row| row.is_chosen() == chosen).and_then(Row::show);
            own(true).or_else(|| elsewhere(contact)).or_else(|| own(false))
        };
        Ok(contacts.iter().filter_map(picture).collect())
    }

    /// The picture of one contact, and where it is from.
    pub async fn picture(&self, me: Asking, id: Uuid) -> Result<(Vec<u8>, ContactPicture)> {
        let contact = self.one(me, id).await?;
        let shown = self.pictures_of(std::slice::from_ref(&contact)).await?.pop().ok_or(ContactsError::NotFound)?;
        let content = match &shown.from {
            PictureFrom::Elsewhere { person } => self.homes.picture(*person).await?,
            from => {
                let origin = if *from == PictureFrom::Chosen { "chosen" } else { "found" };
                let query = "select picture from pictures where contact = $1 and origin = $2";
                let picture = sqlx::query_scalar(query).bind(id).bind(origin);
                picture.fetch_optional(&self.ties.0).await?.flatten()
            }
        };
        Ok((content.ok_or(ContactsError::NotFound)?, shown))
    }

    /// Somebody chooses a picture. It counts more than any other.
    pub async fn choose_picture(&self, me: Asking, id: Uuid, content: Vec<u8>) -> Result<()> {
        let contact = self.one(me, id).await?;
        let content = tokio::task::spawn_blocking(move || hub_media::face(&content)).await;
        let content = content
            .ok()
            .and_then(Result::ok)
            .ok_or_else(|| ContactsError::Refused("This image can't be used".into()))?;
        self.keep_picture(me, &contact, NewPicture { content, from: PictureFrom::Chosen }).await
    }

    /// Takes over the photos that came with contacts from a phone, by the name of each in small letters. Whoever has chosen
    /// another picture here keeps that.
    pub(crate) async fn take_photos(
        &self,
        me: Asking,
        contacts: &[Contact],
        photos: Vec<(String, Vec<u8>)>,
    ) -> Result<()> {
        let ids: Vec<Uuid> = contacts.iter().map(|contact| contact.id).collect();
        let have = self.ties.pictures(&ids).await?.into_iter().filter(Row::is_chosen).map(|row| row.contact);
        let mut have: HashSet<Uuid> = have.collect();
        for (name, photo) in photos {
            let contact = contacts.iter().find(|contact| contact.name.to_lowercase() == name);
            let Some(contact) = contact.filter(|contact| have.insert(contact.id)) else { continue };
            // Phones keep all kinds of files there. One that nobody can open is no reason to leave out the contact.
            let Ok(Ok(content)) = tokio::task::spawn_blocking(move || hub_media::face(&photo)).await else { continue };
            let picture = NewPicture { content, from: PictureFrom::Chosen };
            self.ties.keep_picture(contact.id, &picture, Some(me.person)).await?;
            self.tell_of_picture(me, contact.audience);
        }
        Ok(())
    }

    /// Puts a picture aside for a contact that `me` can see. It stays behind those that count more.
    pub async fn keep_picture(&self, me: Asking, contact: &Contact, picture: NewPicture) -> Result<()> {
        self.ties.keep_picture(contact.id, &picture, Some(me.person)).await?;
        self.tell_of_picture(me, contact.audience);
        Ok(())
    }

    /// The contact is this person of a connected home, and looks like they do there.
    pub async fn is_person(&self, me: Asking, id: Uuid, person: Uuid) -> Result<()> {
        let contact = self.one(me, id).await?;
        if !self.homes.people_elsewhere().await?.iter().any(|(_, other)| other.id == person) {
            return Err(ContactsError::NotFound);
        }
        self.ties.say_who(id, Some(person), me.person).await?;
        // Somebody wants to see that picture now, and not the one that they chose before.
        let query = "delete from pictures where contact = $1 and origin = 'chosen'";
        sqlx::query(query).bind(id).execute(&self.ties.0).await?;
        self.tell_of_picture(me, contact.audience);
        Ok(())
    }

    /// Takes away the picture that a contact has now. The one that counts less shows up instead, if there is one.
    pub async fn remove_picture(&self, me: Asking, id: Uuid) -> Result<()> {
        let contact = self.one(me, id).await?;
        let shown = self.pictures_of(std::slice::from_ref(&contact)).await?.pop().ok_or(ContactsError::NotFound)?;
        match shown.from {
            PictureFrom::Elsewhere { .. } => self.ties.say_who(id, None, me.person).await?,
            PictureFrom::Chosen => {
                let query = "delete from pictures where contact = $1 and origin = 'chosen'";
                sqlx::query(query).bind(id).execute(&self.ties.0).await?;
            }
            _ => {
                let query = "update pictures set picture = null where contact = $1 and origin = 'found'";
                sqlx::query(query).bind(id).execute(&self.ties.0).await?;
            }
        }
        self.tell_of_picture(me, contact.audience);
        Ok(())
    }

    /// Whether a contact has no picture, and nobody took one away.
    pub async fn wants_picture(&self, contact: &Contact) -> Result<bool> {
        let is_known = !self.ties.pictures(&[contact.id]).await?.is_empty();
        Ok(!is_known && self.pictures_of(std::slice::from_ref(contact)).await?.is_empty())
    }

    /// A photo does not say any more who is in it, so the picture that came from it goes.
    pub async fn forget_photo(&self, me: Asking, contact: &Contact, photo: Uuid) -> Result<()> {
        let gone =
            sqlx::query("delete from pictures where contact = $1 and origin = 'found' and source ->> 'photo' = $2")
                .bind(contact.id)
                .bind(photo.to_string())
                .execute(&self.ties.0)
                .await?;
        if gone.rows_affected() > 0 {
            self.tell_of_picture(me, contact.audience);
        }
        Ok(())
    }

    /// These are gone for good, and with them the faces that were cut out of them.
    pub async fn forget_photos(&self, photos: &[Uuid]) -> Result<()> {
        let photos: Vec<String> = photos.iter().map(Uuid::to_string).collect();
        let gone = "delete from pictures where origin = 'found' and source ->> 'photo' = any($1)";
        if sqlx::query(gone).bind(photos).execute(&self.ties.0).await?.rows_affected() > 0 {
            self.live.tell(To::Everyone, PICTURES);
        }
        Ok(())
    }

    fn tell_of_picture(&self, me: Asking, seen_by: Audience) {
        let to = match seen_by {
            Audience::Home => To::Everyone,
            Audience::Private => To::User(me.user),
            Audience::Circle(circle) => To::User(circle),
        };
        self.live.tell(to, PICTURES);
    }

    // The logos of companies

    /// Looks for the logos of those that are companies, while nobody waits for it.
    fn look_for_logos(&self, me: Asking, contacts: Vec<Contact>) {
        let all = self.clone();
        tokio::spawn(async move {
            // One time is enough, however many apps ask.
            let Ok(_turn) = all.looking.try_lock() else { return };
            if let Err(error) = all.find_logos(me, contacts).await {
                tracing::info!("The logos of contacts have to wait: {error}");
            }
        });
    }

    async fn find_logos(&self, me: Asking, contacts: Vec<Contact>) -> Result<()> {
        let ids: Vec<Uuid> = contacts.iter().map(|contact| contact.id).collect();
        let known: Vec<(Uuid, String, bool)> =
            sqlx::query_as("select contact, site, look_again_at < now() from looked_for where contact = any($1)")
                .bind(&ids)
                .fetch_all(&self.ties.0)
                .await?;
        let known: HashMap<Uuid, (String, bool)> =
            known.into_iter().map(|(contact, site, is_due)| (contact, (site, is_due))).collect();
        // Nobody wants back what they took away, or a logo in the place of something better.
        let has_other = |row: &Row| {
            !row.is_chosen() && !matches!(row.source.as_deref(), Some(PictureFrom::Logo { .. }) if row.has_picture)
        };
        let others: HashSet<Uuid> =
            self.ties.pictures(&ids).await?.iter().filter(|row| has_other(row)).map(|row| row.contact).collect();
        let mut wanted: Vec<(Contact, String)> = vec![];
        for contact in contacts {
            match (company(&contact.name, &contact.ways), known.get(&contact.id)) {
                (Some(site), Some((before, false))) if site == *before => {}
                (Some(site), _) if !others.contains(&contact.id) => wanted.push((contact, site)),
                // It is no company any more, or has another website.
                (None, Some(_)) => self.forget_logo(me, &contact).await?,
                _ => {}
            }
        }
        let mut asked: HashMap<Audience, Vec<(String, bool)>> = HashMap::new();
        let find = |(contact, site): (Contact, String)| async move { (self.logos.find(&site).await, contact, site) };
        let mut found = futures::stream::iter(wanted).map(find).buffer_unordered(TOGETHER);
        while let Some((logo, contact, site)) = found.next().await {
            let is_other = known.get(&contact.id).is_some_and(|(before, _)| *before != site);
            asked.entry(contact.audience).or_default().push((site.clone(), matches!(logo, Ok(Some(_)))));
            let days = match logo {
                Ok(Some(Logo { picture, .. })) => {
                    let from = PictureFrom::Logo { site: site.clone() };
                    // Somebody may have done something about it in the meantime.
                    if self.ties.pictures(&[contact.id]).await?.iter().all(|row| !has_other(row)) {
                        self.ties.keep_picture(contact.id, &NewPicture { content: picture, from }, None).await?;
                        self.tell_of_picture(me, contact.audience);
                    }
                    FOUND
                }
                Ok(None) => {
                    if is_other {
                        self.forget_logo(me, &contact).await?;
                    }
                    NONE
                }
                Err(problem) => {
                    tracing::debug!("The logo of a contact did not arrive: {problem}");
                    LATER
                }
            };
            let again = Timestamp::now().checked_add((days * 24).hours()).unwrap_or(Timestamp::MAX);
            sqlx::query(
                "insert into looked_for (contact, site, look_again_at) values ($1, $2, $3)
                 on conflict (contact) do update set site = excluded.site, look_again_at = excluded.look_again_at",
            )
            .bind(contact.id)
            .bind(site)
            .bind(again.to_sqlx())
            .execute(&self.ties.0)
            .await?;
        }
        for (audience, sites) in asked {
            let found = sites.iter().filter(|(_, found)| *found).count() as u64;
            let entry = Entry::hub("contact-logos", "Looked for logos of businesses in your contacts")
                .because("They make it easier to find a contact")
                .counting(found, "logo", "logos");
            let sent =
                |entry: Entry, (site, _): &(String, bool)| entry.sent(site, "Requests for the logo on its website");
            self.journal.add(self.private.owner(audience, me.user, me.person)?, sites.iter().fold(entry, sent));
        }
        Ok(())
    }

    async fn forget_logo(&self, me: Asking, contact: &Contact) -> Result<()> {
        sqlx::query("delete from looked_for where contact = $1").bind(contact.id).execute(&self.ties.0).await?;
        let gone =
            sqlx::query("delete from pictures where contact = $1 and origin = 'found' and source ->> 'type' = 'logo'")
                .bind(contact.id)
                .execute(&self.ties.0)
                .await?;
        if gone.rows_affected() > 0 {
            self.tell_of_picture(me, contact.audience);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use hub_protocol::contacts::Way;

    use super::*;

    #[test]
    fn people_elsewhere_are_found_by_their_whole_name() {
        let person =
            |name: &str| PersonElsewhere { id: Uuid::new_v4(), account: None, name: name.into(), picture: None };
        let people = [
            ("Holm", person("Kari")),
            ("Berg family", person("Nora Berg")),
            ("Lund", person("Per Dahl")),
            ("Dahl", person("Per")),
        ];
        let known = by_name(people.iter().map(|(home, person)| (*home, person)));
        let find = |name: &str| known.get(&words(name)).copied().flatten().map(|person| person.name.as_str());
        assert_eq!((find("Kari Holm"), find("berg, nora")), (Some("Kari"), Some("Nora Berg")));
        // There are two of them, and nobody goes by a first name alone.
        assert_eq!((find("Per Dahl"), find("Kari"), find("Ola Nordmann")), (None, None, None));
    }

    #[test]
    fn only_companies_have_a_website_with_a_logo() {
        let way = |value: &str| vec![Way { label: String::new(), value: value.into() }];
        let find = |name: &str, link: &str, email: &str| {
            company(name, &Ways { links: way(link), emails: way(email), ..Ways::default() })
        };
        assert_eq!(find("Fjell Sushi", "www.fjellsushi.no/meny", "").as_deref(), Some("fjellsushi.no"));
        assert_eq!(
            find("Fjell Sushi", "https://facebook.com/fjellsushi", "post@fjellsushi.no").as_deref(),
            Some("fjellsushi.no")
        );
        assert_eq!(find("Nora Berg", "", "nora.berg@clinic.example"), None);
        assert_eq!(find("Fjell Sushi", "", "fjellsushi@gmail.com"), None);
    }
}
