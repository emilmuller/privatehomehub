//! Finds files by what they are called, who is in them and what they show.

use std::{collections::HashSet, path::PathBuf, time::Duration};

use futures::TryStreamExt;
use hub_protocol::{Found, Space};
use hub_vision::{Faces, Kind, Vector, Vision};
use tokio::sync::OnceCell;
use uuid::Uuid;

use crate::{
    Files, FilesError, Result, Viewer,
    items::{Item, blob_id, items},
};

const MOST: usize = 200;

/// The model that looks at pictures. It is only downloaded once there is a picture.
pub(crate) struct Eyes {
    /// `None` if the hub should not look at pictures.
    pub folder: Option<PathBuf>,
    pub kind: &'static Kind,
    vision: OnceCell<Vision>,
    pub faces: OnceCell<Faces>,
}

impl Eyes {
    pub fn new(folder: Option<PathBuf>) -> Self {
        Self { folder, kind: Kind::for_this_computer(), vision: OnceCell::new(), faces: OnceCell::new() }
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
    }
}

impl Files {
    /// Looks at all pictures the model has not seen, going by their previews. So whatever has a preview can be found.
    pub(crate) async fn look_at_pictures(&self) -> Result<()> {
        let Some(folder) = &self.0.eyes.folder else { return Ok(()) };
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
                return Ok(());
            };
            let vision = open().await?;
            let vector = match self.look(vision, &preview, audience).await {
                Ok(vector) => vector.to_bytes(),
                Err(FilesError::Picture(error)) => {
                    tracing::warn!("A preview cannot be read: {error}");
                    Vec::new()
                }
                Err(error) => {
                    tracing::warn!("Looking at a picture failed: {error}");
                    failed.push(source);
                    continue;
                }
            };
            // The picture may have been deleted while the model looked at it.
            sqlx::query(
                "insert into meanings (source, model, vector) select id, $2, $3 from blobs where id = $1
                 on conflict do nothing",
            )
            .bind(source)
            .bind(self.0.eyes.kind.name)
            .bind(vector)
            .execute(&self.0.pool)
            .await?;
        }
    }

    async fn look(&self, vision: &Vision, preview: &[u8], audience: Uuid) -> Result<Vector> {
        let content = self.0.store.read(&blob_id(preview)?, &self.key(audience).await?, 0..u64::MAX).await?;
        let content = content.map_ok(|bytes| bytes.to_vec()).try_concat().await?;
        Ok(vision.picture(image::load_from_memory(&content)?).await?)
    }

    /// The best matches first: everything whose name, folder, albums and people contain all words, then pictures that
    /// show what the text describes. If it names people, such as in "Anna on the beach", all of them must be tagged.
    pub async fn search(&self, viewer: &Viewer, space: Option<Space>, text: &str) -> Result<Found> {
        let audiences = match space {
            Some(space) => vec![viewer.audience(space)],
            None => viewer.audiences().to_vec(),
        };
        let words = words(text);
        if words.is_empty() {
            return Ok(Found { files: Vec::new(), unseen: 0 });
        }
        // Only the names this person can see anyway.
        let names: Vec<(Uuid, String)> = sqlx::query_as(
            "select distinct t.person, t.name from tags t join items i on i.id = t.item
             where i.audience = any($1) and i.trashed_at is null",
        )
        .bind(&audiences)
        .fetch_all(&self.0.pool)
        .await?;
        let (people, rest) = people(&words, &names);

        let meaning = match self.0.eyes.vision.get() {
            Some(vision) if !rest.is_empty() => {
                let text = if people.is_empty() { text.trim().to_owned() } else { rest.join(" ") };
                Some(vision.text(&text).await?)
            }
            _ => None,
        };

        let (persons, groups): (Vec<Uuid>, Vec<i32>) =
            people.iter().enumerate().flat_map(|(n, same)| same.iter().map(move |id| (*id, n as i32))).unzip();
        let mut candidates = sqlx::query_as::<_, (Uuid, bool, Option<Vec<u8>>)>(
            "select id, named, vector from (
                 select i.id, i.taken_at,
                     not exists (select from unnest($2::text[]) word where strpos(lower(concat_ws(' ', i.name,
                         (select f.name from items f where f.id = i.parent),
                         (select string_agg(a.name, ' ') from album_items ai join albums a on a.id = ai.album where ai.item = i.id),
                         (select string_agg(t.name, ' ') from tags t where t.item = i.id))), word) = 0) as named,
                     m.vector,
                     (select count(distinct g.n) from tags t join unnest($4::uuid[], $5::integer[]) g (person, n)
                         on g.person = t.person where t.item = i.id) as people
                 from items i left join meanings m on m.source = i.blob and m.model = $3
                 where i.audience = any($1) and i.trashed_at is null and i.kind <> 'part'
             ) found where named or people = $6 and ($6 > 0 or vector is not null) order by taken_at desc",
        )
        .bind(&audiences)
        .bind(&words)
        .bind(self.0.eyes.kind.name)
        .bind(persons)
        .bind(groups)
        .bind(people.len() as i64)
        .fetch(&self.0.pool);
        let mut found = Vec::new();
        while let Some((id, named, vector)) = candidates.try_next().await? {
            let similarity = match (&meaning, vector) {
                (Some(meaning), Some(vector)) => meaning.similarity(&Vector::from_bytes(&vector)),
                _ => 0.0,
            };
            // Without people, what a picture shows is the only reason left, so it has to be a good one.
            if named || !people.is_empty() || similarity >= self.0.eyes.kind.relevant {
                found.push((id, named, similarity));
            }
        }
        drop(candidates);
        // Stable, so the newest comes first among equals.
        found.sort_by(|a, b| b.1.cmp(&a.1).then(b.2.total_cmp(&a.2)));
        found.truncate(MOST);

        let ids: Vec<Uuid> = found.into_iter().map(|(id, ..)| id).collect();
        let files: Vec<Item> = sqlx::query_as(items!(
            "where i.id = any($1) and i.audience = any($2) and i.trashed_at is null order by array_position($1, i.id)"
        ))
        .bind(ids)
        .bind(&audiences)
        .fetch_all(&self.0.pool)
        .await?;
        let unseen: i64 = match self.0.eyes.folder {
            None => 0,
            Some(_) => {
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
        };
        Ok(Found { files: files.into_iter().map(|item| item.show(viewer)).collect(), unseen: unseen as u64 })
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
