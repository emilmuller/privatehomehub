//! Finds files by what they are called, who is in them, what is written in them and what they show.

use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

use futures::TryStreamExt;
use hub_home::Entry;
use hub_index::Only;
use hub_protocol::{Audience, File, Found};
use hub_search::Folded;
use hub_vision::{Faces, Kind, Vector, Vision};
use jiff_sqlx::ToSqlx;
use tokio::sync::OnceCell;
use uuid::Uuid;

use crate::{
    Files, FilesError, Models, Result, Viewer,
    items::{Item, blob_id, items},
    meanings::Meanings,
};

const MOST: usize = 200;

/// Of so many that fit in the same way, the newest ones, the best are chosen.
const SORTED: i64 = 5000;

/// How much a picture counts for the search for everything if it surely shows what somebody asks for. A question such as
/// "is the dog vaccinated" has something in it that many photos show, and its answer must come before them. With 0.6 it
/// does for nearly as many questions of `hub-eval/lookups` as without any photos.
const PICTURE: f32 = 0.6;
/// And if it is of the right people or from the right place, too.
const PICTURE_OF: f32 = 0.9;
/// How sure it has to be before a picture is suggested among everything else. Whoever looks for “embedding” or “insurance”
/// does not mean a photo, and some photo is always a little like such a word. With 41 of these words, the large model showed
/// 5 of 400 photos of COCO instead of 46 without this, and the small one 19 of 800 instead of 101. Of the 80 things that they
/// can show, 9 in 10 are still found. The search in the photos themselves shows them all.
const LIKELY: f32 = 0.7;
/// The same if somebody names a contact who is in it. Then it fits as well as anything with this name, and a little less if
/// they also say what it should show and it does not.
const NAMED: f32 = 1.0;
/// More of them would hide everything else.
const MOST_SHOWN: usize = 50;

/// What somebody looks for.
struct Wanted {
    /// Everyone that each name in it can stand for.
    people: Vec<Vec<Uuid>>,
    /// As they are written on photos.
    places: Vec<String>,
    /// The rest, which photos can show.
    shows: String,
    /// The contacts that whoever looks can see. No others count, whoever they are in a photo with.
    contacts: Vec<Uuid>,
    /// Whether one of them is among the people.
    names_contact: bool,
}

impl Wanted {
    /// Whether it names nobody and no place.
    fn is_plain(&self) -> bool {
        self.people.is_empty() && self.places.is_empty()
    }
}

/// The model that looks at pictures. It is only downloaded once there is a picture.
pub(crate) struct Eyes {
    /// `None` if the hub should not look at pictures.
    pub folder: Option<PathBuf>,
    /// `None` if it should not read what is written in them.
    pub reading_folder: Option<PathBuf>,
    pub kind: &'static Kind,
    vision: OnceCell<Vision>,
    pub faces: OnceCell<Faces>,
    pub meanings: Meanings,
    /// Whether there may be pictures left that the model has not seen.
    looking: AtomicBool,
}

impl Eyes {
    pub fn new(models: Models) -> Self {
        Self {
            folder: models.search.then(|| models.folder.clone()),
            reading_folder: models.read.then_some(models.folder),
            kind: Kind::for_this_computer(),
            vision: OnceCell::new(),
            faces: OnceCell::new(),
            meanings: Meanings::default(),
            looking: AtomicBool::new(true),
        }
    }

    /// Somebody opens the photos, and may search them next.
    pub fn wake(&self) {
        if let Some(vision) = self.vision.get().cloned() {
            tokio::spawn(async move {
                if let Err(error) = vision.expect_text().await {
                    tracing::warn!("The model for searching photos cannot be loaded: {error}");
                }
            });
        }
    }

    pub fn rest(&self) {
        if let Some(vision) = self.vision.get() {
            vision.release(Duration::from_secs(5 * 60));
        }
        self.meanings.rest();
    }
}

impl Files {
    /// Looks at all pictures the model has not seen, going by their previews. So whatever has a preview can be found.
    pub(crate) async fn look_at_pictures(&self) -> Result<()> {
        let Some(folder) = &self.0.eyes.folder else { return Ok(()) };
        self.0.eyes.looking.store(true, Ordering::Relaxed);
        // Tried again the next time, for example after the disk was away for a while.
        let mut failed: Vec<Vec<u8>> = Vec::new();
        loop {
            let next: Option<(Vec<u8>, Vec<u8>, Uuid)> = sqlx::query_as(
                "select p.source, p.blob, b.audience from previews p join blobs b on b.id = p.source
                 where p.size = 'small' and p.source <> all($2)
                   and not exists (select from meanings m where m.source = p.source and m.model = $1)
                 order by b.added_at desc limit 1",
            )
            .bind(self.0.eyes.kind.name)
            .bind(&failed)
            .fetch_optional(&self.0.pool)
            .await?;
            let open = || self.0.eyes.vision.get_or_try_init(|| Vision::open(self.0.eyes.kind, folder));
            let Some((source, preview, audience)) = next else {
                // After a start there may be nothing new to see, but still something to search.
                let any: bool = sqlx::query_scalar("select exists (select from meanings where model = $1)")
                    .bind(self.0.eyes.kind.name)
                    .fetch_one(&self.0.pool)
                    .await?;
                if any {
                    self.learn_notions(open().await?).await?;
                }
                self.0.eyes.looking.store(!failed.is_empty(), Ordering::Relaxed);
                self.0.new_order.notify_one();
                return Ok(());
            };
            let vision = open().await?;
            let vector = match self.look(vision, &preview, audience).await {
                Ok(vector) => Some(vector),
                Err(FilesError::Picture(error)) => {
                    tracing::warn!("A preview cannot be read: {error}");
                    None
                }
                Err(error) => {
                    if !error.is_missing() {
                        tracing::warn!("Looking at a picture failed: {error}");
                    }
                    failed.push(source);
                    continue;
                }
            };
            // The picture may have been deleted while the model looked at it.
            sqlx::query(
                "insert into meanings (source, model, vector) select id, $2, $3 from blobs where id = $1
                 on conflict do nothing",
            )
            .bind(&source)
            .bind(self.0.eyes.kind.name)
            .bind(vector.as_ref().map(Vector::to_bytes).unwrap_or_default())
            .execute(&self.0.pool)
            .await?;
            if let Some(vector) = vector {
                self.0.eyes.meanings.add(&source, audience, vector).await;
                let said = Entry::hub("photo-search", "Analyzed photos").because("To find them by what they show");
                self.say(audience, said.counting(1, "photo", "photos")).await?;
            }
        }
    }

    async fn look(&self, vision: &Vision, preview: &[u8], audience: Uuid) -> Result<Vector> {
        let content = self.0.store.read(&blob_id(preview)?, &self.key(audience).await?, 0..u64::MAX).await?;
        let content = content.map_ok(|bytes| bytes.to_vec()).try_concat().await?;
        Ok(vision.picture(image::load_from_memory(&content)?).await?)
    }

    /// The best matches first: everything whose name, folder, albums, people and text contain all words, then pictures that
    /// show what the text describes. If it names people, such as in "Anna on the beach", all of them must be tagged.
    /// `photos` asks for photos and videos alone, or for everything else.
    pub async fn search(
        &self,
        viewer: &Viewer,
        space: Option<Audience>,
        text: &str,
        photos: Option<bool>,
    ) -> Result<Found> {
        let audiences = match space {
            Some(space) => vec![viewer.audience(space)?],
            None => viewer.audiences().to_vec(),
        };
        let words = words(text);
        if words.is_empty() {
            return Ok(Found { files: Vec::new(), unseen: 0 });
        }
        let contacts = self.contacts_to_find(viewer).await?;
        let wanted = self.wanted(&audiences, text, &words, &contacts).await?;
        let meaning = self.meaning(&wanted);
        let called = (1..).zip(&words).flat_map(|(n, word)| {
            let called = contacts.iter().filter(move |(_, name)| name.to_lowercase().contains(word));
            called.map(move |(id, _)| (n, *id))
        });
        let called: (Vec<i64>, Vec<Uuid>) = called.unzip();

        let mut written: (Vec<i64>, Vec<Vec<u8>>) = Default::default();
        for (n, word) in (1..).zip(&words) {
            for source in self.with_word(&audiences, &Folded::new(word).text).await? {
                written.0.push(n);
                written.1.push(source);
            }
        }
        // Whose name, folder, albums, people and text contain all words. For what is in a document, also its caption.
        let named = sqlx::query_as(
            "with words as (select * from unnest($2::text[]) with ordinality words (word, n)),
             said as (
                 select w.n, i.id, true as own from words w join items i on strpos(lower(i.name), w.word) > 0
                 where i.audience = any($1) and i.trashed_at is null
                   and (i.kind <> 'enclosed' or i.name not like 'Picture %')
                 union
                 select w.n, i.id, true from words w join items f on f.kind = 'folder' and strpos(lower(f.name), w.word) > 0
                 join items i on i.parent = f.id
                 where f.audience = any($1)
                 union
                 select w.n, ai.item, true from words w join albums a on strpos(lower(a.name), w.word) > 0
                 join album_items ai on ai.album = a.id
                 union
                 select w.n, t.item, true from words w join tags t on strpos(lower(t.name), w.word) > 0
                 union
                 select w.n, t.item, true from unnest($6::bigint[], $7::uuid[]) w (n, contact)
                 join contact_tags t on t.contact = w.contact
                 union
                 select w.n, i.id, true from unnest($4::bigint[], $5::bytea[]) w (n, source)
                 join items i on i.blob = w.source
                 where i.audience = any($1) and i.trashed_at is null
                 union
                 select w.n, e.item, true from words w join enclosed e
                   on strpos(lower(concat_ws(' ', e.about, e.under)), w.word) > 0
                 union
                 -- The name of a document is no reason to show all pictures in it, but it helps to say which one.
                 select w.n, i.id, false from words w join items d on strpos(lower(d.name), w.word) > 0
                 join items i on i.parent = d.id and i.kind = 'enclosed'
                 where d.audience = any($1)
             )
             select i.id, i.blob, true
             from (select id from said group by id
                   having count(distinct n) = cardinality($2) and bool_or(own)) all_said
             join items i on i.id = all_said.id
             where i.audience = any($1) and i.trashed_at is null and i.kind <> 'part'
             order by i.taken_at desc limit $3",
        )
        .bind(&audiences)
        .bind(&words)
        .bind(SORTED)
        .bind(written.0)
        .bind(written.1)
        .bind(called.0)
        .bind(called.1)
        .fetch_all(&self.0.pool);
        let named = async { Ok::<Vec<(Uuid, Option<Vec<u8>>, bool)>, FilesError>(named.await?) };
        // The model takes the most time, so the database looks for names meanwhile.
        let (meaning, mut found) = tokio::try_join!(meaning, named)?;
        let mut known: HashSet<Uuid> = found.iter().map(|(id, ..)| *id).collect();

        // Without people, what a picture shows is the only reason left, so it has to be a good one.
        let is_plain = wanted.is_plain();
        let least = if is_plain { self.0.eyes.kind.relevant } else { f32::MIN };
        let similar: HashMap<[u8; 32], f32> = match &meaning {
            Some(meaning) => self.similar(&audiences, meaning, least).await?,
            None => HashMap::new(),
        };
        let more: Vec<(Uuid, Option<Vec<u8>>, bool)> = if is_plain {
            let mut closest: Vec<_> = similar.iter().collect();
            closest.sort_unstable_by(|a, b| b.1.total_cmp(a.1));
            // Some may be in the trash.
            closest.truncate(if photos.is_none() { MOST * 5 } else { SORTED as usize });
            sqlx::query_as(
                "select id, blob, false from items
                 where blob = any($2) and audience = any($1) and trashed_at is null and kind <> 'part'
                 order by taken_at desc",
            )
            .bind(&audiences)
            .bind(closest.into_iter().map(|(source, _)| source.to_vec()).collect::<Vec<_>>())
            .fetch_all(&self.0.pool)
            .await?
        } else {
            let those = self.with_people(&audiences, &wanted, None, &Only::default()).await?;
            those.into_iter().map(|(id, blob)| (id, blob, false)).collect()
        };
        found.extend(more.into_iter().filter(|(id, ..)| known.insert(*id)));
        if let Some(photos) = photos {
            let fit =
                sqlx::query_scalar("select id from items where id = any($1) and (kind in ('photo', 'video')) = $2")
                    .bind(found.iter().map(|(id, ..)| *id).collect::<Vec<_>>())
                    .bind(photos);
            let fit: HashSet<Uuid> = fit.fetch_all(&self.0.pool).await?.into_iter().collect();
            found.retain(|(id, ..)| fit.contains(id));
        }
        let mut found: Vec<(Uuid, bool, f32)> = found
            .into_iter()
            .map(|(id, blob, named)| {
                let similarity = blob.and_then(|blob| similar.get(blob.as_slice()).copied());
                (id, named, similarity.unwrap_or_default())
            })
            .collect();
        // Stable, so the newest comes first among equals.
        found.sort_by(|a, b| b.1.cmp(&a.1).then(b.2.total_cmp(&a.2)));
        found.truncate(MOST);

        let ids: Vec<Uuid> = found.into_iter().map(|(id, ..)| id).collect();
        let files = self.found(viewer, &audiences, ids).await?;
        let unseen: i64 = match self.0.eyes.folder {
            Some(_) if self.0.eyes.looking.load(Ordering::Relaxed) => {
                sqlx::query_scalar(
                    "select count(*) from items i where i.audience = any($1) and i.trashed_at is null
                       and exists (select from previews p where p.source = i.blob)
                       and not exists (select from meanings m where m.source = i.blob and m.model = $2)",
                )
                .bind(&audiences)
                .bind(self.0.eyes.kind.name)
                .fetch_one(&self.0.pool)
                .await?
            }
            _ => 0,
        };
        Ok(Found { files, unseen: unseen as u64 })
    }

    /// What a text is about, as far as names in it can say. `words` are the words in it.
    /// `contacts` are those that whoever looks can see.
    async fn wanted(
        &self,
        audiences: &[Uuid],
        text: &str,
        words: &[String],
        contacts: &[(Uuid, String)],
    ) -> Result<Wanted> {
        // Only the names these people can see anyway.
        let mut names: Vec<(Uuid, String)> = sqlx::query_as(
            "select distinct t.person, t.name from tags t join items i on i.id = t.item
             where i.audience = any($1) and i.trashed_at is null",
        )
        .bind(audiences)
        .fetch_all(&self.0.pool)
        .await?;
        names.extend_from_slice(contacts);
        let (people, rest) = people(words, &names);
        let (places, rest) = self.places_in(audiences, &rest).await?;
        let shows = if people.is_empty() && places.is_empty() { text.trim().to_owned() } else { rest.join(" ") };
        let contacts: Vec<Uuid> = contacts.iter().map(|(id, _)| *id).collect();
        let names_contact = people.iter().flatten().any(|id| contacts.contains(id));
        Ok(Wanted { people, places, shows, contacts, names_contact })
    }

    /// What pictures have to show, if there is anything and a model that knows.
    async fn meaning(&self, wanted: &Wanted) -> Result<Option<Vector>> {
        Ok(match self.0.eyes.vision.get() {
            Some(vision) if !wanted.shows.is_empty() => Some(vision.text(&wanted.shows).await?),
            _ => None,
        })
    }

    /// The items, or those of them with these blobs, that have all people in them and were made at one of the places. The
    /// newest first.
    async fn with_people(
        &self,
        audiences: &[Uuid],
        wanted: &Wanted,
        blobs: Option<Vec<Vec<u8>>>,
        only: &Only,
    ) -> Result<Vec<(Uuid, Option<Vec<u8>>)>> {
        let people = wanted.people.iter().enumerate();
        let (persons, groups): (Vec<Uuid>, Vec<i32>) =
            people.flat_map(|(n, same)| same.iter().map(move |id| (*id, n as i32))).unzip();
        let with = only.with.iter().enumerate();
        let (with, one_of): (Vec<Uuid>, Vec<i32>) =
            with.flat_map(|(n, any)| any.iter().map(move |id| (*id, n as i32))).unzip();
        let items = sqlx::query_as(
            "with who as (select item, person from tags
                          union all select item, contact from contact_tags where contact = any($13))
             select i.id, i.blob
             from items i
             where i.audience = any($1) and i.trashed_at is null and i.kind <> 'part'
               and ($4 = 0 or i.id in (
                   select t.item from who t join unnest($2::uuid[], $3::integer[]) g (person, n) on g.person = t.person
                   group by t.item having count(distinct g.n) = $4))
               and ($6::text[] = '{}' or i.location = any($6))
               and ($7::bytea[] is null or i.blob = any($7))
               and ($8::timestamptz is null or i.taken_at >= $8) and ($9::timestamptz is null or i.taken_at <= $9)
               and ($12 = 0 or i.id in (
                   select a.item from (select item, person as id from who
                                       union all select item, album from album_items
                                       union all select id, parent from items where parent is not null
                                       union all select id, id from items) a
                   join unnest($10::uuid[], $11::integer[]) g (id, n) on g.id = a.id
                   group by a.item having count(distinct g.n) = $12))
             order by i.taken_at desc limit $5",
        )
        .bind(audiences)
        .bind(persons)
        .bind(groups)
        .bind(wanted.people.len() as i64)
        .bind(SORTED)
        .bind(&wanted.places)
        .bind(blobs)
        .bind(only.from.map(|at| at.to_sqlx()))
        .bind(only.until.map(|at| at.to_sqlx()))
        .bind(with)
        .bind(one_of)
        .bind(only.with.len() as i64)
        .bind(&wanted.contacts);
        Ok(items.fetch_all(&self.0.pool).await?)
    }

    /// The pictures that show what a text says, the best first, and how well each fits from 0 to 1. If it names people or
    /// places, they have to be of those.
    pub(crate) async fn shown(&self, audience: Uuid, text: &str, only: &Only) -> Result<Vec<(Uuid, f32)>> {
        let (audiences, words) = ([audience], words(text));
        if words.is_empty() {
            return Ok(Vec::new());
        }
        let contacts = self.contacts_on_shelves(&only.reach).await?;
        // Nobody has looked at any picture yet.
        if contacts.is_empty() && self.0.eyes.vision.get().is_none() {
            return Ok(Vec::new());
        }
        let wanted = self.wanted(&audiences, text, &words, &contacts).await?;
        let similar = match self.meaning(&wanted).await? {
            Some(meaning) => self.similar(&audiences, &meaning, self.0.eyes.kind.relevant).await?,
            // Of everybody else in a photo the index knows the name. It must not know those of contacts.
            None if wanted.names_contact => HashMap::new(),
            None => return Ok(Vec::new()),
        };
        let blobs = (!wanted.names_contact).then(|| similar.keys().map(|source| source.to_vec()).collect());
        let most = if wanted.is_plain() { PICTURE } else { PICTURE_OF };
        // Whoever names people or wants photos and nothing else can see more of them.
        let is_for_everything = wanted.is_plain() && only.kinds.is_empty() && only.with.is_empty();
        let least = if is_for_everything { LIKELY } else { 0.0 };
        let mut shown: HashMap<Vec<u8>, (Uuid, f32)> = HashMap::new();
        for (id, blob) in self.with_people(&audiences, &wanted, blobs, only).await? {
            let Some(blob) = blob else { continue };
            let sure = similar.get(blob.as_slice()).map(|similarity| self.0.eyes.kind.sure(*similarity));
            let fits = match sure {
                Some(sure) if wanted.names_contact => Some(most + (NAMED - most) * sure),
                None if wanted.names_contact => Some(if wanted.shows.is_empty() { NAMED } else { most }),
                sure => sure.filter(|sure| *sure >= least).map(|sure| most * sure),
            };
            if let Some(fits) = fits {
                // The same picture twice says nothing more. The oldest is the original.
                shown.insert(blob, (id, fits));
            }
        }
        let mut shown: Vec<(Uuid, f32)> = shown.into_values().collect();
        shown.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
        shown.truncate(MOST_SHOWN);
        Ok(shown)
    }

    /// These items in this order, without photos that are nearly equal to a better one of them.
    async fn found(&self, viewer: &Viewer, audiences: &[Uuid], ids: Vec<Uuid>) -> Result<Vec<File>> {
        let files: Vec<Item> = sqlx::query_as(items!(
            "where i.id = any($1) and i.audience = any($2) and i.trashed_at is null
               and i.id not in (select id from motions)
               and (i.stack is null or i.stack = i.id or i.stack <> all($1)) order by array_position($1, i.id)"
        ))
        .bind(ids)
        .bind(audiences)
        .fetch_all(&self.0.pool)
        .await?;
        Ok(files.into_iter().map(|item| item.show(viewer)).collect())
    }
}

fn words(text: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    let words = text.split(|c: char| !c.is_alphanumeric()).filter(|word| !word.is_empty()).map(str::to_lowercase);
    words.filter(|word| seen.insert(word.clone())).collect()
}

/// Finds the people a text names, by their full or first name. Returns everyone each name can stand for, and the words
/// that are not names.
fn people(text: &[String], names: &[(Uuid, String)]) -> (Vec<Vec<Uuid>>, Vec<String>) {
    // How many words of the text name this person.
    let matching = |name: &[String]| match name.iter().take_while(|word| text.contains(word)).count() {
        all if all == name.len() => all,
        0 => 0,
        _ => 1,
    };
    let mut named: Vec<(Vec<String>, Uuid)> = names
        .iter()
        .map(|(id, name)| (words(name), *id))
        .filter_map(|(mut name, id)| {
            name.truncate(matching(&name));
            (!name.is_empty()).then_some((name, id))
        })
        .collect();
    // "Anna Berg" means her, and not every Anna.
    named.sort_by_key(|(name, _)| std::cmp::Reverse(name.len()));
    let mut groups: Vec<(Vec<String>, Vec<Uuid>)> = Vec::new();
    for (name, id) in named {
        match groups.iter_mut().find(|(other, _)| name.iter().any(|word| other.contains(word))) {
            Some((other, same)) if *other == name => same.push(id),
            Some(_) => {}
            None => groups.push((name, vec![id])),
        }
    }
    let rest = text.iter().filter(|word| !groups.iter().any(|(name, _)| name.contains(word))).cloned().collect();
    (groups.into_iter().map(|(_, same)| same).collect(), rest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_in_a_search() {
        let [berg, holm, leo] = [1, 2, 3].map(Uuid::from_u128);
        let names = [(berg, "Anna Berg".into()), (holm, "Anna Holm".into()), (leo, "Leo".into())];
        let find = |text| people(&words(text), &names);
        assert_eq!(find("Anna, on the beach"), (vec![vec![berg, holm]], words("on the beach")));
        assert_eq!(find("anna berg and LEO"), (vec![vec![berg], vec![leo]], words("and")));
        assert_eq!(find("Leopard on a berg"), (vec![], words("leopard on a berg")));
    }
}
