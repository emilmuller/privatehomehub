//! What only the AI can tell, because it looks at the photos: whether something is worth an album, what it is called and
//! which photo stands for it, which of nearly equal photos is the best one, and what a photo is that the hub is not sure
//! about.
//!
//! The hub decides everything by itself first, so nothing waits for the AI, and nothing is missing without one. What it
//! shows are the small previews. Those are pictures of their own, which know neither the camera nor the place. Private
//! photos are only shown to the AI that their owner has chosen, and what it says about them stays with them. Unless it runs
//! at home, whoever the photos belong to has to allow it first. Until then, it is as if there were none.

use std::{sync::Arc, time::Instant};

use futures::{TryStreamExt, future::BoxFuture};
use hub_live::To;
use hub_protocol::{Audience, DeedKind, PhotoSort, PhotosWaiting};
use jiff::{Timestamp, ZonedDateTime, tz::TimeZone};
use jiff_sqlx::Timestamp as SqlTimestamp;
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use uuid::Uuid;

use super::{DAY, DiaryDay, lock, note, occasions::Occasion, pick_up, sorts};
use crate::{Files, Result, Viewer, items::blob_id};

/// So much may be spent on photos in a month, in dollars, before somebody is asked: for each person who has private ones,
/// and for all that the home pays for, which are those of everybody and of groups together. It is plenty for new photos. A whole life of photos that somebody brings along can cost more with a large model.
pub const FREELY: f64 = 2.;
/// What a small preview is to a model, in tokens: about one for each 28 × 28 pixels.
const PICTURE: f64 = 300.;
/// The words around the pictures, and the answer.
const WORDS: f64 = 1000.;
const ANSWER: f64 = 400.;

/// What it sees of an album.
const OF_AN_ALBUM: usize = 12;
/// The best of a burst is among the sharpest ones.
const OF_A_BURST: i64 = 8;
const BURSTS: i64 = 6;
const DOUBTFUL: i64 = 24;
/// After so many requests, what is new gets its turn.
const AT_ONCE: usize = 12;

/// The AI that people chose to look at their photos.
pub trait Judge: Send + Sync {
    /// Who looks at the photos of a user or a group, or without either at those of everybody. `None` without an AI.
    fn who(&self, owner: Option<Uuid>) -> BoxFuture<'_, Option<Judging>>;

    /// Shows it something and has it fill in a form.
    fn look(&self, owner: Option<Uuid>, look: Look) -> BoxFuture<'_, Verdict>;
}

#[derive(Debug, Clone, PartialEq)]
pub struct Judging {
    /// Another one may see more.
    pub name: String,
    /// Dollars for a token that it reads, and for one that it writes.
    pub reading: f64,
    pub writing: f64,
    /// Whether the home pays for it, and not a person for their own.
    pub is_shared: bool,
}

/// A question about photos.
pub struct Look {
    /// What it is for, and why, for the people whose photos these are.
    pub title: &'static str,
    pub reason: &'static str,
    pub instructions: &'static str,
    pub shown: Vec<Shown>,
    pub form: Form,
}

pub enum Shown {
    Words(String),
    /// A JPEG.
    Photo(Vec<u8>),
}

/// What it has to fill in. The fields are a JSON Schema.
pub struct Form {
    pub name: &'static str,
    pub about: &'static str,
    pub fields: Value,
}

pub enum Verdict {
    /// The form, and what it cost in dollars.
    Is(Value, f64),
    /// Nobody is there at the moment.
    Later,
    /// It would say the same again.
    Never(f64),
    /// It rejects the question. Most models that do cannot look at pictures.
    Rejected,
}

/// The same for whoever asked.
pub(super) enum Said<T> {
    Is(T),
    Later,
    Never,
}

/// What the AI says about photos that belong together.
#[derive(Debug, Deserialize)]
pub(super) struct AlbumForm {
    pub worth_an_album: bool,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub cover: usize,
}

#[derive(Debug, Deserialize)]
struct BestForm {
    groups: Vec<Best>,
}

#[derive(Debug, Deserialize)]
struct Best {
    group: usize,
    best: usize,
}

#[derive(Debug, Deserialize)]
struct SortForm {
    photos: Vec<Sorted>,
}

#[derive(Debug, Deserialize)]
struct Sorted {
    photo: usize,
    is: What,
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum What {
    Photo,
    Screenshot,
    Document,
}

const ALBUM: &str = "\
You look after a family's photo albums. You see some of the photos that someone took one after the other, and what is \
known about them. Say whether they are worth an album, and if so, give it a name and a cover. Call album once.

Worth an album is what people want to look back at: a trip, a party, a celebration, a concert, a day out, a big moment. \
An ordinary day at home is not, and neither are photos of things to sell or repair, or photos that have nothing to do \
with each other. If you are unsure and there is a current name, it is worth one.

The name says what happened, in two to five words, such as “Skiing in Hemsedal” or “Emma’s birthday 2026”. Leave out \
the date, but keep the year if the current name has one. If the current name says it well already, keep it as it is. \
Use the language of the calendar and of the other albums. Names of people and places have to be in what you are told. \
Never guess from a photo who someone is.

The cover is the photo that shows best what it was about: clear, well lit, and people look good in it.";

const BEST: &str = "\
You look after a family's photos. Each group has photos of the same moment that are nearly the same. The best one is \
shown, and the others are behind it. Choose the best of each group: eyes are open, people look good and natural, \
nobody is cut off, and it is sharp. If none is clearly better, choose number 1. Call best once, with all groups.";

const SORT: &str = "\
You look after a family's photos. Screenshots and photos of documents are kept apart from the photos that people want to \
look back at. Say for each of these what it is, and call sort once, with all of them.

- screenshot: a picture of the screen of a phone or a computer.
- document: taken to remember what is written there, such as a receipt, a letter, a form, a ticket, a whiteboard or a \
label.
- photo: everything else, also with words in it: a sign, a menu or a book on a trip, a drawing by a child, a cake with \
a name on it. If you are unsure, it is a photo.";

/// A run of questions about the photos of one audience.
pub(super) struct Asking<'a> {
    files: &'a Files,
    audience: Uuid,
    /// The audience that it counts for.
    pays: Uuid,
    owner: Option<Uuid>,
    judge: Arc<dyn Judge>,
    pub judging: Judging,
    /// How many more may be asked in this run.
    left: usize,
    /// How many dollars are left.
    room: f64,
    /// The albums that there was no money for: how many photos to show, and about how many dollars.
    pub waits: (usize, f64),
    is_away: bool,
    /// Some of the photos have no preview yet, so there is nothing to show.
    is_early: bool,
    /// Not every model can look at pictures. One that cannot still finds names in words.
    pub sees: bool,
}

impl Asking<'_> {
    /// Whether there was more to ask than this run had time for.
    pub fn is_tired(&self) -> bool {
        self.left == 0 && !self.is_away
    }

    /// Whether it has seen all that it may see, so that nothing comes of asking again.
    pub fn is_done(&self) -> bool {
        self.left > 0 && !self.is_away && !self.is_early
    }

    /// Who looks, and whether there is money for it. When that changes, there may be more to see.
    pub fn state(&self) -> (String, bool) {
        (self.judging.name.clone(), self.can_pay(OF_AN_ALBUM))
    }

    fn can_pay(&self, photos: usize) -> bool {
        let dollars = self.judging.costs(photos);
        dollars <= 0. || dollars <= self.room
    }

    fn may_ask(&self, photos: usize) -> bool {
        !self.is_away && self.left > 0 && self.can_pay(photos)
    }

    async fn ask<T: DeserializeOwned>(&mut self, look: Look) -> Result<Said<T>> {
        self.left -= 1;
        let sees = &self.files.0.order.sees;
        let has_photos = look.shown.iter().any(|shown| matches!(shown, Shown::Photo(_)));
        let (said, dollars) = match self.judge.look(self.owner, look).await {
            Verdict::Is(form, dollars) => {
                if has_photos {
                    lock(sees).insert(self.judging.name.clone(), (true, Instant::now()));
                }
                match serde_json::from_value(form) {
                    Ok(form) => (Said::Is(form), dollars),
                    Err(error) => {
                        tracing::info!("The AI did not fill in the form about photos correctly: {error}");
                        (Said::Never, dollars)
                    }
                }
            }
            Verdict::Never(dollars) => (Said::Never, dollars),
            Verdict::Rejected => {
                // Whoever has looked at others has something against these.
                let has_seen = lock(sees).get(&self.judging.name).is_some_and(|(sees, _)| *sees);
                if !has_photos || has_seen {
                    return Ok(Said::Never);
                }
                tracing::info!("{} cannot look at photos", self.judging.name);
                lock(sees).insert(self.judging.name.clone(), (false, Instant::now()));
                self.sees = false;
                return Ok(Said::Later);
            }
            Verdict::Later => {
                self.is_away = true;
                return Ok(Said::Later);
            }
        };
        self.room -= dollars;
        self.files.note_cost(self.pays, dollars, FREELY).await?;
        Ok(said)
    }

    /// What it says about an album, with the photo that it wants as the cover.
    pub async fn album(
        &mut self,
        name: Option<&str>,
        occasion: &Occasion,
        days: &[DiaryDay],
    ) -> Result<Said<(AlbumForm, Option<Uuid>)>> {
        let all: Vec<Uuid> = occasion.shots.iter().map(|shot| shot.item).collect();
        let most = all.len().min(OF_AN_ALBUM);
        if !self.can_pay(most) {
            self.waits.0 += most;
            self.waits.1 += self.judging.costs(most);
        }
        // The rest is only looked up if somebody is there.
        if !self.may_ask(most) || !self.sees && name.is_none() {
            return Ok(Said::Later);
        }
        if self.sees && self.files.are_arriving(&all).await? {
            self.is_early = true;
            return Ok(Said::Later);
        }
        let photos = if self.sees { self.files.some_of(&all).await? } else { Vec::new() };
        if self.sees && photos.is_empty() {
            return Ok(Said::Never);
        }
        let people = self.files.people_in(&all).await?;
        let others: Vec<String> =
            sqlx::query_scalar("select name from albums where audience = $1 order by created_at desc limit 6")
                .bind(self.audience)
                .fetch_all(&self.files.0.pool)
                .await?;
        let zone = TimeZone::system();
        let (first, last) = (occasion.first().day, occasion.last().day);
        let mut facts = match name {
            Some(name) => format!("Current name: {name}\n"),
            None => "There is no album yet.\n".into(),
        };
        facts += &format!("From {first} to {last}, {} photos", all.len());
        if !self.sees {
            facts += ". You cannot see them, so go by the rest";
        }
        if !people.is_empty() {
            facts += &format!("\nPeople in them: {}", people.join(", "));
        }
        if !days.is_empty() {
            let days: Vec<String> = days.iter().take(12).map(|day| format!("{} ({})", day.name, day.first)).collect();
            facts += &format!("\nIn the calendar: {}", days.join("; "));
        }
        if !others.is_empty() {
            facts += &format!("\nOther albums: {}", others.join("; "));
        }
        let mut shown = vec![Shown::Words(facts)];
        for (n, photo) in photos.iter().enumerate() {
            shown.push(Shown::Words(photo.caption(n + 1, &zone)));
            shown.push(Shown::Photo(photo.jpeg.clone()));
        }
        let look = Look {
            title: "Looked at photos for an album",
            reason: "To give the album a name and a cover",
            instructions: ALBUM,
            shown,
            form: Form {
                name: "album",
                about: "Says whether the photos are worth an album, and what it is like.",
                fields: json!({
                    "type": "object",
                    "properties": {
                        "worth_an_album": { "type": "boolean" },
                        "name": { "type": "string", "description": "Empty if it is not worth an album." },
                        "cover": { "type": "integer", "description": "The number of the photo. 0 if it is not worth an album." },
                    },
                    "required": ["worth_an_album", "name", "cover"],
                    "additionalProperties": false,
                }),
            },
        };
        Ok(match self.ask::<AlbumForm>(look).await? {
            Said::Is(form) => {
                let cover = form.cover.checked_sub(1).and_then(|at| photos.get(at)).map(|photo| photo.id);
                Said::Is((form, cover))
            }
            // It has just turned out that it cannot look at them.
            Said::Later if !photos.is_empty() && !self.sees => Box::pin(self.album(name, occasion, days)).await?,
            Said::Later => Said::Later,
            Said::Never => Said::Never,
        })
    }

    /// Asks about photos that may be a screenshot or a paper. Returns whether there may be more.
    pub async fn sort(&mut self) -> Result<bool> {
        let files = self.files;
        let doubtful: Vec<Uuid> = sqlx::query_scalar(
            "select i.id from items i where i.audience = $1 and i.sort_in_doubt and i.trashed_at is null
               and exists (select from previews p where p.source = i.blob and p.size = 'small')
             order by i.taken_at desc, i.id limit $2",
        )
        .bind(self.audience)
        .bind(DOUBTFUL)
        .fetch_all(&files.0.pool)
        .await?;
        if doubtful.is_empty() || !self.sees || !self.may_ask(doubtful.len()) {
            return Ok(false);
        }
        let photos = files.previews_of(&doubtful).await?;
        let mut shown = Vec::new();
        for (n, photo) in photos.iter().enumerate() {
            shown.push(Shown::Words(format!("Photo {}:", n + 1)));
            shown.push(Shown::Photo(photo.jpeg.clone()));
        }
        let look = Look {
            title: "Sorted out screenshots and documents",
            reason: "Your hub wasn't sure what these photos show",
            instructions: SORT,
            shown,
            form: Form {
                name: "sort",
                about: "Says what each photo is.",
                fields: json!({
                    "type": "object",
                    "properties": { "photos": { "type": "array", "items": {
                        "type": "object",
                        "properties": {
                            "photo": { "type": "integer" },
                            "is": { "type": "string", "enum": ["photo", "screenshot", "document"] },
                        },
                        "required": ["photo", "is"],
                        "additionalProperties": false,
                    } } },
                    "required": ["photos"],
                    "additionalProperties": false,
                }),
            },
        };
        let said = match self.ask::<SortForm>(look).await? {
            Said::Later => return Ok(false),
            Said::Never => Vec::new(),
            Said::Is(form) => form.photos,
        };
        let of = |what: What| -> Vec<Uuid> {
            let these = said.iter().filter(|sorted| sorted.is == what);
            these.filter_map(|sorted| photos.get(sorted.photo.checked_sub(1)?)).map(|photo| photo.id).collect()
        };
        files.sorted_by_ai(self.audience, &doubtful, [What::Photo, What::Screenshot, What::Document].map(of)).await?;
        Ok(true)
    }

    /// Asks which of nearly equal photos is the best. Returns whether there may be more.
    pub async fn best(&mut self) -> Result<bool> {
        let files = self.files;
        // What people chose stays, and one alone is the best anyway.
        sqlx::query(
            "update items set best_in_doubt = false where audience = $1 and best_in_doubt
               and (stack is null or stack in (select stack from items where best_by_hand and stack is not null)
                    or (select count(*) from items s where s.stack = items.stack and s.trashed_at is null
                          and s.copy_of is null) < 2)",
        )
        .bind(self.audience)
        .execute(&files.0.pool)
        .await?;
        let stacks: Vec<Uuid> = sqlx::query_scalar(
            "select stack from items where audience = $1 and best_in_doubt group by stack
             order by max(taken_at) desc, stack limit $2",
        )
        .bind(self.audience)
        .bind(BURSTS)
        .fetch_all(&files.0.pool)
        .await?;
        let mut groups = Vec::new();
        for stack in &stacks {
            let ids: Vec<Uuid> = sqlx::query_scalar(
                "select i.id from items i left join looks l on l.source = i.blob
                 where i.stack = $1 and i.trashed_at is null and i.copy_of is null
                 order by i.id = $1 desc, l.sharp desc nulls last, i.id limit $2",
            )
            .bind(stack)
            .bind(OF_A_BURST)
            .fetch_all(&files.0.pool)
            .await?;
            groups.push(ids);
        }
        let all: Vec<Uuid> = groups.iter().flatten().copied().collect();
        if all.is_empty() || !self.sees || !self.may_ask(all.len()) {
            return Ok(false);
        }
        let photos = files.previews_of(&all).await?;
        let mut shown = Vec::new();
        for (n, group) in groups.iter().enumerate() {
            shown.push(Shown::Words(format!("Group {}:", n + 1)));
            for (at, id) in group.iter().enumerate() {
                let Some(photo) = photos.iter().find(|photo| photo.id == *id) else { continue };
                shown.push(Shown::Words(format!("Number {}:", at + 1)));
                shown.push(Shown::Photo(photo.jpeg.clone()));
            }
        }
        let look = Look {
            title: "Chose the best of similar photos",
            reason: "To show the best one in front of the others",
            instructions: BEST,
            shown,
            form: Form {
                name: "best",
                about: "Says which photo of each group is the best.",
                fields: json!({
                    "type": "object",
                    "properties": { "groups": { "type": "array", "items": {
                        "type": "object",
                        "properties": { "group": { "type": "integer" }, "best": { "type": "integer" } },
                        "required": ["group", "best"],
                        "additionalProperties": false,
                    } } },
                    "required": ["groups"],
                    "additionalProperties": false,
                }),
            },
        };
        let said = match self.ask::<BestForm>(look).await? {
            Said::Later => return Ok(false),
            Said::Never => Vec::new(),
            Said::Is(form) => form.groups,
        };
        let best = said.iter().filter_map(|said| {
            let group = said.group.checked_sub(1)?;
            Some((*stacks.get(group)?, *groups[group].get(said.best.checked_sub(1)?)?))
        });
        files.best_by_ai(self.audience, &stacks, best.collect()).await?;
        Ok(true)
    }
}

impl Judging {
    /// About how many dollars a question about so many photos costs.
    fn costs(&self, photos: usize) -> f64 {
        (photos as f64 * PICTURE + WORDS) * self.reading + ANSWER * self.writing
    }

    /// The same for all that waits, a request at a time.
    fn costs_in_all(&self, photos: usize, at_once: usize) -> f64 {
        photos.div_ceil(at_once) as f64 * self.costs(0) + photos as f64 * PICTURE * self.reading
    }
}

/// A photo to show.
struct Preview {
    id: Uuid,
    at: Timestamp,
    location: String,
    /// The names of those who are in it, as far as people said so.
    people: Vec<String>,
    jpeg: Vec<u8>,
}

impl Preview {
    fn caption(&self, number: usize, zone: &TimeZone) -> String {
        let at = self.at.to_zoned_datetime(zone.clone());
        let mut caption = format!("Photo {number}, {}", at.strftime("%Y-%m-%d %H:%M"));
        if !self.location.is_empty() {
            caption += &format!(", {}", self.location);
        }
        if !self.people.is_empty() {
            caption += &format!(", with {}", self.people.join(" and "));
        }
        caption + ":"
    }
}

impl Files {
    /// The AI that looks at the photos of people. Without one, the hub goes by what it can tell itself.
    pub fn set_judge(&self, judge: Arc<dyn Judge>) {
        let _ = self.0.order.judge.set(judge);
        self.0.new_order.notify_one();
    }

    /// Somebody chose another model, which may see more. Apps show which one it is.
    pub fn judge_changed(&self) {
        self.0.live.tell(To::Everyone, "order");
        self.0.new_order.notify_one();
    }

    pub(super) async fn asking(&self, audience: Uuid, owner: Option<Uuid>) -> Result<Option<Asking<'_>>> {
        let Some(judge) = self.0.order.judge.get().cloned() else { return Ok(None) };
        let Some(judging) = judge.who(owner).await else { return Ok(None) };
        let pays = if judging.is_shared { self.audience_of(None).await? } else { audience };
        let (dollars, most) = self.shown_this_month(pays).await?;
        let room = most - dollars;
        // Somebody may have replaced the model behind the name since.
        let is_known = |(sees, at): &(bool, Instant)| *sees || at.elapsed() < DAY;
        let sees = lock(&self.0.order.sees).get(&judging.name).filter(|it| is_known(it)).is_none_or(|(sees, _)| *sees);
        Ok(Some(Asking {
            files: self,
            audience,
            pays,
            owner,
            judge,
            judging,
            left: AT_ONCE,
            room,
            waits: (0, 0.),
            is_away: false,
            is_early: false,
            sees,
        }))
    }

    /// Shows it what the hub was not sure about.
    pub(super) async fn show_doubtful(&self, asking: &mut Asking<'_>) -> Result<()> {
        while asking.sort().await? {}
        while asking.best().await? {}
        // What there is no money for, people can see and allow.
        let (sorts, bests): (i64, i64) = sqlx::query_as(
            "select count(*) filter (where sort_in_doubt), count(*) filter (where best_in_doubt) from items
             where audience = $1 and (sort_in_doubt or best_in_doubt) and trashed_at is null",
        )
        .bind(asking.audience)
        .fetch_one(&self.0.pool)
        .await?;
        let (mut photos, mut dollars) = asking.waits;
        for (count, at_once) in [(sorts as usize, DOUBTFUL as usize), (bests as usize, BURSTS as usize * 3)] {
            if count > 0 && asking.sees && !asking.can_pay(count.min(at_once)) {
                photos += count;
                dollars += asking.judging.costs_in_all(count, at_once);
            }
        }
        let waits = (photos > 0).then_some(PhotosWaiting { photos: photos as u32, dollars });
        self.now_waiting(asking.audience, waits).await
    }

    /// What waits because it would cost more than what is spent without asking.
    pub(super) async fn now_waiting(&self, audience: Uuid, waits: Option<PhotosWaiting>) -> Result<()> {
        let before = {
            let mut all = lock(&self.0.order.waits);
            match waits {
                Some(waits) => all.insert(audience, waits),
                None => all.remove(&audience),
            }
        };
        if before != waits {
            sqlx::query("select tell('order', $1)").bind(audience).execute(&self.0.pool).await?;
        }
        Ok(())
    }

    /// Somebody wants the AI to see all that waits, whatever that costs.
    pub async fn show_waiting(&self, viewer: &Viewer, space: Audience) -> Result<()> {
        let audience = viewer.audience(space)?;
        let Some(waits) = lock(&self.0.order.waits).get(&audience).copied() else { return Ok(()) };
        let pays = if space == Audience::Private { audience } else { self.audience_of(None).await? };
        let (dollars, _) = self.shown_this_month(pays).await?;
        // It is only an estimate, and photos may still arrive.
        self.note_cost(pays, 0., dollars + 1.5 * waits.dollars + FREELY).await?;
        self.now_waiting(audience, None).await?;
        self.0.new_order.notify_one();
        Ok(())
    }

    /// What it has cost this month, and how much it may cost.
    async fn shown_this_month(&self, pays: Uuid) -> Result<(f64, f64)> {
        let known = sqlx::query_as("select dollars, most from shown_to_ai where audience = $1 and month = $2");
        Ok(known.bind(pays).bind(month()).fetch_optional(&self.0.pool).await?.unwrap_or((0., FREELY)))
    }

    async fn note_cost(&self, pays: Uuid, dollars: f64, most: f64) -> Result<()> {
        sqlx::query(
            "insert into shown_to_ai as known (audience, month, dollars, most) values ($1, $2, $3, $4)
             on conflict (audience) do update set month = excluded.month,
                 dollars = case when known.month = excluded.month then known.dollars else 0 end + excluded.dollars,
                 most = case when known.month = excluded.month then greatest(known.most, excluded.most)
                        else excluded.most end",
        )
        .bind(pays)
        .bind(month())
        .bind(dollars)
        .bind(most)
        .execute(&self.0.pool)
        .await?;
        Ok(())
    }

    /// Whether there is any photo or video of this account or circle.
    pub async fn has_photos(&self, owner: Uuid) -> Result<bool> {
        let any = sqlx::query_scalar(
            "select exists (select from items i join audiences a on a.id = i.audience
                 where a.owner = $1 and i.kind in ('photo', 'video') and i.trashed_at is null)",
        );
        Ok(any.bind(owner).fetch_one(&self.0.pool).await?)
    }

    /// Whether some of them have only just come and get their previews in a moment.
    async fn are_arriving(&self, items: &[Uuid]) -> Result<bool> {
        let any = sqlx::query_scalar(
            "select exists (select from items i where i.id = any($1) and i.added_at > now() - interval '1 hour'
                 and not exists (select from previews p where p.source = i.blob and p.size = 'small'))",
        );
        Ok(any.bind(items).fetch_one(&self.0.pool).await?)
    }

    /// Some photos that say what all of them are about, in the order in which they were taken.
    async fn some_of(&self, items: &[Uuid]) -> Result<Vec<Preview>> {
        let rated: Vec<(Uuid, i64)> = sqlx::query_as(
            "select i.id, rank() over (order by least((select count(*) from hearts h where h.item = i.id), 2) desc,
                                       exists (select from tags t where t.item = i.id and t.confirmed) desc,
                                       i.kind = 'photo' desc, l.sharp desc nulls last, i.id) as rank
             from items i left join looks l on l.source = i.blob
             where i.id = any($1) and i.trashed_at is null and i.sort is null and i.copy_of is null
               and (i.stack is null or i.stack = i.id)
               and exists (select from previews p where p.source = i.blob and p.size = 'small')
             order by i.taken_at, i.id",
        )
        .bind(items)
        .fetch_all(&self.0.pool)
        .await?;
        // The best one of each stretch.
        let count = rated.len().min(OF_AN_ALBUM);
        let stretch = |n: usize| &rated[n * rated.len() / count..(n + 1) * rated.len() / count];
        let best = (0..count).filter_map(|n| stretch(n).iter().min_by_key(|(_, rank)| *rank));
        self.previews_of(&best.map(|(id, _)| *id).collect::<Vec<_>>()).await
    }

    /// In the same order, without those that cannot be read.
    async fn previews_of(&self, items: &[Uuid]) -> Result<Vec<Preview>> {
        type Row = (Uuid, Uuid, SqlTimestamp, Option<String>, Vec<u8>, Vec<String>);
        let rows: Vec<Row> = sqlx::query_as(
            "select i.id, i.audience, i.taken_at, i.location, p.blob,
                    array(select t.name from tags t where t.item = i.id and t.confirmed order by t.face_x)
             from unnest($1::uuid[]) with ordinality wanted (id, n) join items i on i.id = wanted.id
             join previews p on p.source = i.blob and p.size = 'small' order by wanted.n",
        )
        .bind(items)
        .fetch_all(&self.0.pool)
        .await?;
        let mut photos = Vec::new();
        for (id, audience, at, location, blob, people) in rows {
            let read = async {
                let content = self.0.store.read(&blob_id(&blob)?, &self.key(audience).await?, 0..u64::MAX).await?;
                Result::<_>::Ok(content.map_ok(|bytes| bytes.to_vec()).try_concat().await?)
            };
            match read.await {
                Ok(jpeg) => {
                    let location = location.unwrap_or_default();
                    photos.push(Preview { id, at: at.to_jiff(), location, people, jpeg });
                }
                Err(error) => tracing::warn!("The AI cannot see a photo, because its preview cannot be read: {error}"),
            }
        }
        Ok(photos)
    }

    /// The names of those who are in these, as far as people said so. First those who are in most of them.
    async fn people_in(&self, items: &[Uuid]) -> Result<Vec<String>> {
        let names = sqlx::query_scalar(
            "select name from tags where item = any($1) and confirmed group by name order by count(*) desc limit 8",
        );
        Ok(names.bind(items).fetch_all(&self.0.pool).await?)
    }

    /// Follows what the AI said about those that it was `shown`.
    async fn sorted_by_ai(
        &self,
        audience: Uuid,
        shown: &[Uuid],
        [photos, screens, papers]: [Vec<Uuid>; 3],
    ) -> Result<()> {
        let mut tx = self.0.pool.begin().await?;
        sqlx::query("update items set sort_in_doubt = false, sorted_by_ai = true where id = any($1)")
            .bind(shown)
            .execute(&mut *tx)
            .await?;
        let kinds = [
            (photos, None, None),
            (screens, Some(PhotoSort::Screenshot), Some(DeedKind::Screenshots)),
            (papers, Some(PhotoSort::Paper), Some(DeedKind::Papers)),
        ];
        let mut new_photos = false;
        for (these, sort, what) in kinds {
            // A photo now finds those that are nearly equal to it, and everything else leaves them.
            let moved: Vec<(Uuid, Option<Uuid>)> = sqlx::query_as(
                "update items set sort = $2, stack = case when $2::text is null then stack end,
                     ordered_with = case when $2::text is null then null else ordered_with end
                 where id = any($1) and not sorted_by_hand and trashed_at is null and sort is distinct from $2
                 returning id, old.stack",
            )
            .bind(&these)
            .bind(sort.map(sorts::name))
            .fetch_all(&mut *tx)
            .await?;
            let (moved, stacks): (Vec<Uuid>, Vec<Option<Uuid>>) = moved.into_iter().unzip();
            sqlx::query(
                "update deeds set items = array(select item from unnest(items) item where item <> all($2))
                 where audience = $1 and what in ('screenshots', 'papers') and items && $2",
            )
            .bind(audience)
            .bind(&moved)
            .execute(&mut *tx)
            .await?;
            match what {
                Some(what) => {
                    note(&mut tx, audience, what, &moved, &[]).await?;
                    for stack in stacks.into_iter().flatten() {
                        pick_up(&mut tx, stack).await?;
                    }
                }
                None => new_photos = !moved.is_empty(),
            }
        }
        tx.commit().await?;
        if new_photos {
            self.0.new_order.notify_one();
        }
        Ok(())
    }

    /// Follows what the AI said about some `stacks`: which one is the best of each.
    async fn best_by_ai(&self, audience: Uuid, stacks: &[Uuid], best: Vec<(Uuid, Uuid)>) -> Result<()> {
        let mut tx = self.0.pool.begin().await?;
        sqlx::query("update items set best_in_doubt = false where stack = any($1)")
            .bind(stacks)
            .execute(&mut *tx)
            .await?;
        for (stack, best) in best.into_iter().filter(|(stack, best)| stack != best) {
            // Somebody may have chosen one, or deleted this one, while the AI was looking.
            let changed = sqlx::query(
                "update items set stack = $2 where stack = $1
                   and not exists (select from items h where h.stack = $1 and h.best_by_hand)
                   and exists (select from items b where b.id = $2 and b.stack = $1 and b.trashed_at is null)",
            )
            .bind(stack)
            .bind(best)
            .execute(&mut *tx)
            .await?;
            if changed.rows_affected() > 0 {
                sqlx::query(
                    "update deeds set bests = array_replace(bests, $2, $3)
                     where audience = $1 and what = 'alike' and $2 = any(bests)",
                )
                .bind(audience)
                .bind(stack)
                .bind(best)
                .execute(&mut *tx)
                .await?;
            }
        }
        tx.commit().await?;
        Ok(())
    }
}

/// This month, for the limit.
fn month() -> String {
    ZonedDateTime::now().strftime("%Y-%m").to_string()
}
