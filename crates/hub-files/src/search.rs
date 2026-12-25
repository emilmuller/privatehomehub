//! Finds files by what they are called, who is in them, what is written in them and what they show.

use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

use futures::TryStreamExt;
use hub_protocol::{File, Found, Space};
use hub_search::Folded;
use hub_vision::{Faces, Kind, Vector, Vision};
use jiff::Timestamp;
use jiff_sqlx::ToSqlx;
use tokio::sync::OnceCell;
use uuid::Uuid;

use crate::{
    Files, FilesError, Models, Result, Viewer,
    items::{Item, blob_id, items},
    meanings::Meanings,
};

const MOST: usize = 200;
/// Only files that are like this.
#[derive(Debug, Clone, Default)]
pub struct Only {
    /// Taken on or after this moment, and before the other one.
    pub from: Option<Timestamp>,
    pub until: Option<Timestamp>,
    pub album: Option<Uuid>,
    /// All of them are in it.
    pub people: Vec<Uuid>,
    /// Photos and videos, or everything else. Both if it is not set.
    pub photos: Option<bool>,
}

/// Of so many that fit in the same way, the newest ones, the best are chosen.
const SORTED: i64 = 5000;

/// How much a picture counts for the search for everything if it surely shows what somebody asks for. A question such as
/// "is the dog vaccinated" has something in it that many photos show, and its answer must come before them. With 0.6 it
/// does for nearly as many questions of `hub-eval/lookups` as without any photos.
const PICTURE: f32 = 0.6;
/// And if it is of the right people or from the right place, too.
const PICTURE_OF: f32 = 0.9;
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

impl Only {
    pub fn is_everything(&self) -> bool {
        let Self { from, until, album, people, photos } = self;
        from.is_none() && until.is_none() && album.is_none() && people.is_empty() && photos.is_none()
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
    pub async fn search(&self, viewer: &Viewer, space: Option<Space>, text: &str) -> Result<Found> {
        self.search_only(viewer, space, text, &Only::default()).await
    }

    /// The same among fewer files. Without a text, the newest come first.
    pub async fn search_only(&self, viewer: &Viewer, space: Option<Space>, text: &str, only: &Only) -> Result<Found> {
        let audiences = match space {
            Some(space) => vec![viewer.audience(space)],
            None => viewer.audiences().to_vec(),
        };
        let words = words(text);
        if words.is_empty() {
            let newest = match only.is_everything() {
                true => Vec::new(),
                false => self.those_like(&audiences, None, only, MOST as i64).await?,
            };
            return Ok(Found { files: self.found(viewer, &audiences, newest).await?, unseen: 0 });
        }
        let wanted = self.wanted(&audiences, text, &words).await?;
        let meaning = self.meaning(&wanted);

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
            closest.truncate(if only.is_everything() { MOST * 5 } else { SORTED as usize });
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
            let those = self.with_people(&audiences, &wanted, None, SORTED).await?;
            those.into_iter().map(|(id, blob)| (id, blob, false)).collect()
        };
        found.extend(more.into_iter().filter(|(id, ..)| known.insert(*id)));
        if !only.is_everything() {
            let ids = found.iter().map(|(id, ..)| *id).collect();
            let fits = self.those_like(&audiences, Some(ids), only, i64::MAX).await?;
            let fits: HashSet<Uuid> = fits.into_iter().collect();
            found.retain(|(id, ..)| fits.contains(id));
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
    async fn wanted(&self, audiences: &[Uuid], text: &str, words: &[String]) -> Result<Wanted> {
        // Only the names these people can see anyway.
        let names: Vec<(Uuid, String)> = sqlx::query_as(
            "select distinct t.person, t.name from tags t join items i on i.id = t.item
             where i.audience = any($1) and i.trashed_at is null",
        )
        .bind(audiences)
        .fetch_all(&self.0.pool)
        .await?;
        let (people, rest) = people(words, &names);
        let (places, rest) = self.places_in(audiences, &rest).await?;
        let shows = if people.is_empty() && places.is_empty() { text.trim().to_owned() } else { rest.join(" ") };
        Ok(Wanted { people, places, shows })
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
        most: i64,
    ) -> Result<Vec<(Uuid, Option<Vec<u8>>)>> {
        let people = wanted.people.iter().enumerate();
        let (persons, groups): (Vec<Uuid>, Vec<i32>) =
            people.flat_map(|(n, same)| same.iter().map(move |id| (*id, n as i32))).unzip();
        let items = sqlx::query_as(
            "select i.id, i.blob
             from items i
             where i.audience = any($1) and i.trashed_at is null and i.kind <> 'part'
               and ($4 = 0 or i.id in (
                   select t.item from tags t join unnest($2::uuid[], $3::integer[]) g (person, n) on g.person = t.person
                   group by t.item having count(distinct g.n) = $4))
               and ($6::text[] = '{}' or i.location = any($6))
               and ($7::bytea[] is null or i.blob = any($7))
             order by i.taken_at desc limit $5",
        )
        .bind(audiences)
        .bind(persons)
        .bind(groups)
        .bind(wanted.people.len() as i64)
        .bind(most)
        .bind(&wanted.places)
        .bind(blobs);
        Ok(items.fetch_all(&self.0.pool).await?)
    }

    /// The pictures that show what a text says, the best first, and how well each fits from 0 to 1. If it names people or
    /// places, they have to be of those.
    pub(crate) async fn shown(&self, audience: Uuid, text: &str) -> Result<Vec<(Uuid, f32)>> {
        let (audiences, words) = ([audience], words(text));
        // Nobody has looked at any picture yet.
        if words.is_empty() || self.0.eyes.vision.get().is_none() {
            return Ok(Vec::new());
        }
        let wanted = self.wanted(&audiences, text, &words).await?;
        let Some(meaning) = self.meaning(&wanted).await? else { return Ok(Vec::new()) };
        let similar = self.similar(&audiences, &meaning, self.0.eyes.kind.relevant).await?;
        let blobs = similar.keys().map(|source| source.to_vec()).collect();
        let most = if wanted.is_plain() { PICTURE } else { PICTURE_OF };
        let mut shown: HashMap<Vec<u8>, (Uuid, f32)> = HashMap::new();
        for (id, blob) in self.with_people(&audiences, &wanted, Some(blobs), SORTED).await? {
            let Some(blob) = blob else { continue };
            if let Some(similarity) = similar.get(blob.as_slice()) {
                // The same picture twice says nothing more. The oldest is the original.
                shown.insert(blob, (id, most * self.0.eyes.kind.sure(*similarity)));
            }
        }
        let mut shown: Vec<(Uuid, f32)> = shown.into_values().collect();
        shown.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
        shown.truncate(MOST_SHOWN);
        Ok(shown)
    }

    /// Those of some items, or of all, that are like this. The newest first.
    async fn those_like(&self, audiences: &[Uuid], of: Option<Vec<Uuid>>, only: &Only, most: i64) -> Result<Vec<Uuid>> {
        let ids = sqlx::query_scalar(
            "select i.id from items i
             where i.audience = any($1) and i.trashed_at is null and i.kind <> 'part'
               and ($2::uuid[] is null or i.id = any($2))
               and ($3::timestamptz is null or i.taken_at >= $3) and ($4::timestamptz is null or i.taken_at < $4)
               and ($5::uuid is null or i.id in (select item from album_items where album = $5))
               and ($6::uuid[] = '{}' or i.id in (
                   select item from tags where person = any($6) group by item having count(distinct person) = cardinality($6)))
               and ($7::boolean is null or (i.kind in ('photo', 'video')) = $7)
             order by i.taken_at desc, i.id desc limit $8",
        )
        .bind(audiences)
        .bind(of)
        .bind(only.from.map(|at| at.to_sqlx()))
        .bind(only.until.map(|at| at.to_sqlx()))
        .bind(only.album)
        .bind(&only.people)
        .bind(only.photos)
        .bind(most);
        Ok(ids.fetch_all(&self.0.pool).await?)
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
