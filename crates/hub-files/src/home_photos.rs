//! The photos on Home: what somebody wants to see there, and which ones go well behind words.

use std::{
    collections::HashMap,
    hash::{DefaultHasher, Hash, Hasher},
};

use hub_media::{looks, traits};
use hub_protocol::{HomeChanges, HomeChoice, HomePhoto, HomePhotos, HomeReason, HomeShows, Space, WallPhoto};
use hub_vision::{Vector, Vision};
use image::DynamicImage;
use jiff::{ToSpan, civil::Date, tz::TimeZone};
use jiff_sqlx::Timestamp as SqlTimestamp;
use uuid::Uuid;

use crate::{Files, FilesError, Result, Viewer, order::sorts};

/// As many as an app gets. Enough to change every time for a day.
const MOST: usize = 60;
/// Among how many of the best ones the model looks for what does not belong there.
const LOOKED_AT: usize = 400;
/// Photos of one day tend to look alike.
const FROM_ONE_DAY: usize = 4;
/// Below this, a photo is blurred.
const SHARP: f32 = 0.07;
/// Two pictures that are this similar show the same thing.
const SAME: f32 = 0.93;

/// What people like to look at every day, and what they keep for other reasons.
const NICE: [&str; 8] = [
    "a photo of a landscape",
    "a photo of people having a good time",
    "a photo of a child",
    "a photo of an animal",
    "a photo of flowers and plants",
    "a photo of a city or a building",
    "a photo of food on a table",
    "a photo of a party or a holiday",
];
const NOT_NICE: [&str; 7] = [
    "a screenshot of a phone or a computer",
    "a photo of a document with text",
    "a photo of a receipt",
    "a whiteboard or a page with notes",
    "a photo of a label or a serial number",
    "a diagram or a chart",
    "a medical photo of skin",
];

#[derive(sqlx::FromRow)]
struct Row {
    id: Uuid,
    audience: Uuid,
    name: String,
    blob: Vec<u8>,
    width: Option<i32>,
    height: Option<i32>,
    taken_at: SqlTimestamp,
    glimpse: Vec<u8>,
    sharp: Option<f32>,
    unrest: Option<f32>,
    light: Option<f32>,
    hearts: i64,
    /// How far down the first and the last face are.
    face_top: Option<f32>,
    face_bottom: Option<f32>,
}

struct Candidate {
    row: Row,
    day: Date,
    reason: Option<HomeReason>,
    score: f32,
}

impl Files {
    pub async fn home_choice(&self, viewer: &Viewer) -> Result<HomeChoice> {
        let kept: Option<(Option<Uuid>, Option<Uuid>, bool, String)> =
            sqlx::query_as("select album, item, theme, changes from home_photos where user_id = $1")
                .bind(viewer.user)
                .fetch_optional(&self.0.pool)
                .await?;
        let Some((album, item, theme, changes)) = kept else { return Ok(HomeChoice::default()) };
        let shows = album.map(HomeShows::Album).or(item.map(HomeShows::Photo)).or(theme.then_some(HomeShows::Theme));
        let shows = shows.unwrap_or_default();
        let changes = match changes.as_str() {
            "every_time" => HomeChanges::EveryTime,
            "hourly" => HomeChanges::Hourly,
            _ => HomeChanges::Daily,
        };
        Ok(HomeChoice { shows, changes })
    }

    pub async fn choose_for_home(&self, viewer: &Viewer, choice: HomeChoice) -> Result<()> {
        let (album, item) = match choice.shows {
            HomeShows::Mix | HomeShows::Theme => (None, None),
            HomeShows::Album(album) => {
                self.album_audience(viewer, album).await?;
                (Some(album), None)
            }
            HomeShows::Photo(item) => {
                if self.item(viewer, item).await?.kind != "photo" {
                    return Err(FilesError::BadRequest("Home only shows photos".into()));
                }
                (None, Some(item))
            }
        };
        let changes = match choice.changes {
            HomeChanges::EveryTime => "every_time",
            HomeChanges::Hourly => "hourly",
            HomeChanges::Daily => "daily",
        };
        sqlx::query(
            "insert into home_photos (user_id, album, item, theme, changes) values ($1, $2, $3, $4, $5)
             on conflict (user_id) do update set album = excluded.album, item = excluded.item, theme = excluded.theme,
                 changes = excluded.changes",
        )
        .bind(viewer.user)
        .bind(album)
        .bind(item)
        .bind(choice.shows == HomeShows::Theme)
        .bind(changes)
        .execute(&self.0.pool)
        .await?;
        if let Some(item) = item {
            // They changed their mind about it.
            self.allow_on_home(viewer, item).await?;
        }
        Ok(())
    }

    /// Somebody does not want to see this one there again.
    pub async fn never_on_home(&self, viewer: &Viewer, item: Uuid) -> Result<()> {
        self.item(viewer, item).await?;
        let mut tx = self.0.pool.begin().await?;
        sqlx::query("insert into never_on_home (user_id, item) values ($1, $2) on conflict do nothing")
            .bind(viewer.user)
            .bind(item)
            .execute(&mut *tx)
            .await?;
        sqlx::query("update home_photos set item = null where user_id = $1 and item = $2")
            .bind(viewer.user)
            .bind(item)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn allow_on_home(&self, viewer: &Viewer, item: Uuid) -> Result<()> {
        sqlx::query("delete from never_on_home where user_id = $1 and item = $2")
            .bind(viewer.user)
            .bind(item)
            .execute(&self.0.pool)
            .await?;
        Ok(())
    }

    /// What Home can show on this day. If what somebody chose is empty or in the trash, they see the mix until it is
    /// back.
    pub async fn home_photos(&self, viewer: &Viewer, today: Date) -> Result<HomePhotos> {
        let choice = self.home_choice(viewer).await?;
        let mut photos = match choice.shows {
            HomeShows::Theme => return Ok(HomePhotos { choice, photos: Vec::new() }),
            HomeShows::Mix => Vec::new(),
            shows => self.chosen_for_home(viewer, shows, today).await?,
        };
        if photos.is_empty() {
            photos = self.mix_for_home(viewer, today).await?;
        }
        let photos = photos.into_iter().map(|photo| photo.show(viewer)).collect();
        Ok(HomePhotos { choice, photos })
    }

    async fn chosen_for_home(&self, viewer: &Viewer, shows: HomeShows, today: Date) -> Result<Vec<Candidate>> {
        // The album or the photo may be private, because this person picked it.
        let mut found = self.candidates(viewer, &viewer.audiences(), shows, today).await?;
        // An upright photo only shows a small part of itself in a window, so those come last.
        found.sort_by(|a, b| b.row.fills().cmp(&a.row.fills()).then(b.score.total_cmp(&a.score)));
        found.truncate(MOST);
        Ok(found)
    }

    async fn mix_for_home(&self, viewer: &Viewer, today: Date) -> Result<Vec<Candidate>> {
        let household = [viewer.audience(Space::Household)];
        let mut found = self.candidates(viewer, &household, HomeShows::Mix, today).await?;
        found.retain(|it| {
            it.row.fills() && it.row.sharp.is_none_or(|sharp| sharp >= SHARP) && !is_screenshot(&it.row.name)
        });
        found.sort_by(|a, b| b.score.total_cmp(&a.score));
        found.truncate(LOOKED_AT);

        let taste = self.taste(found.iter().map(|it| it.row.blob.as_slice()).collect()).await?;
        let mut kept: Vec<Candidate> = Vec::new();
        for it in found {
            if !taste.is_nice(&it.row.blob) {
                continue;
            }
            let taken = it.row.taken_at.to_jiff();
            let is_same = |other: &Candidate| {
                let apart = taken.duration_since(other.row.taken_at.to_jiff()).abs().as_secs();
                apart < 20 || taste.is_same(&it.row.blob, &other.row.blob)
            };
            let from_that_day = kept.iter().filter(|other| other.day == it.day).count();
            if from_that_day < FROM_ONE_DAY && !kept.iter().any(is_same) {
                kept.push(it);
            }
            if kept.len() == MOST {
                break;
            }
        }
        Ok(kept)
    }

    /// What the model makes of these pictures.
    pub(crate) async fn taste(&self, blobs: Vec<&[u8]>) -> Result<Taste> {
        let model = self.0.eyes.kind.name;
        let pictures: Vec<(Vec<u8>, Vec<u8>)> = sqlx::query_as(
            "select source, vector from meanings where source = any($1) and model = $2 and vector <> ''",
        )
        .bind(blobs)
        .bind(model)
        .fetch_all(&self.0.pool)
        .await?;
        Ok(Taste {
            pictures: pictures.into_iter().map(|(source, bytes)| (source, Vector::from_bytes(&bytes))).collect(),
            notions: self.notions().await?,
        })
    }

    async fn candidates(
        &self,
        viewer: &Viewer,
        audiences: &[Uuid],
        shows: HomeShows,
        today: Date,
    ) -> Result<Vec<Candidate>> {
        let (album, item) = match shows {
            HomeShows::Mix | HomeShows::Theme => (None, None),
            HomeShows::Album(album) => (Some(album), None),
            HomeShows::Photo(item) => (None, Some(item)),
        };
        let rows: Vec<Row> = sqlx::query_as(
            "select i.id, i.audience, i.name, i.blob, i.width, i.height, i.taken_at, p.glimpse,
                    l.sharp, l.unrest, l.light, (select count(*) from hearts h where h.item = i.id) as hearts,
                    f.face_top, f.face_bottom
             from items i join previews p on p.source = i.blob and p.size = 'small' and p.glimpse is not null
             left join looks l on l.source = i.blob
             left join lateral (select min(t.face_y) as face_top, max(t.face_y + t.face_h) as face_bottom
                                from tags t where t.item = i.id) f on true
             where i.audience = any($1) and i.kind = 'photo' and i.trashed_at is null
               and ($2::uuid is not null or $3::uuid is not null
                    or (i.parent = any(array(select id from out_of_photos))) is not true and i.sort is null
                       and (i.stack is null or i.stack = i.id))
               and ($2::uuid is null or exists (select from album_items ai where ai.album = $2 and ai.item = i.id))
               and ($3::uuid is null or i.id = $3)
               and not exists (select from never_on_home n where n.user_id = $4 and n.item = i.id)",
        )
        .bind(audiences)
        .bind(album)
        .bind(item)
        .bind(viewer.user)
        .fetch_all(&self.0.pool)
        .await?;
        let zone = TimeZone::system();
        let rate = |row: Row| {
            let day = row.taken_at.to_jiff().to_zoned_datetime(zone.clone()).date();
            let (reason, fitting) = fitting(day, today);
            let score = fitting + row.beauty() + 0.4 * luck(row.id, viewer.user, today);
            Candidate { row, day, reason, score }
        };
        Ok(rows.into_iter().map(rate).collect())
    }

    /// Looks at previews that have not been measured.
    pub(crate) async fn measure_pictures(&self) -> Result<()> {
        let mut measured = false;
        // Tried again the next time, for example because the hub is still getting its files back from a backup.
        let mut missing: Vec<Vec<u8>> = Vec::new();
        loop {
            let next: Option<(Vec<u8>, Vec<u8>, Uuid)> = sqlx::query_as(
                "select p.source, p.blob, b.audience from previews p join blobs b on b.id = p.source
                 where p.size = 'large' and p.source <> all($1)
                   and not exists (select from looks l where l.source = p.source)
                   and exists (select from items i where i.blob = p.source and i.kind = 'photo') limit 1",
            )
            .bind(&missing)
            .fetch_optional(&self.0.pool)
            .await?;
            let Some((source, preview, audience)) = next else {
                if measured {
                    self.0.new_order.notify_one();
                }
                return Ok(());
            };
            measured = true;
            let seen = match self.picture(&preview, audience).await {
                Ok(picture) => {
                    let picture = DynamicImage::from(std::sync::Arc::unwrap_or_clone(picture));
                    tokio::task::spawn_blocking(move || looks(&picture)).await?
                }
                Err(FilesError::Picture(error)) => {
                    tracing::warn!("A preview cannot be read: {error}");
                    hub_media::Looks { sharp: 0., unrest: 1., light: 1., focus: (0.5, 0.5), print: Vec::new() }
                }
                Err(FilesError::Storage(hub_blobs::Error::NotFound(_))) => {
                    missing.push(source);
                    continue;
                }
                Err(error) => return Err(error),
            };
            sqlx::query(
                "insert into looks (source, sharp, unrest, light, print, traits, focus_x, focus_y) select id, $2, $3, $4, $5, $6, $7, $8 from blobs where id = $1
                 on conflict do nothing",
            )
            .bind(source)
            .bind(seen.sharp)
            .bind(seen.unrest)
            .bind(seen.light)
            .bind(&seen.print)
            .bind(traits(&seen.print))
            .bind(seen.focus.0)
            .bind(seen.focus.1)
            .execute(&self.0.pool)
            .await?;
        }
    }

    /// What the model makes of the texts that pictures are compared with.
    pub(crate) async fn notions(&self) -> Result<HashMap<String, Vector>> {
        let notions: Vec<(String, Vec<u8>)> = sqlx::query_as("select words, vector from notions where model = $1")
            .bind(self.0.eyes.kind.name)
            .fetch_all(&self.0.pool)
            .await?;
        Ok(notions.into_iter().map(|(words, bytes)| (words, Vector::from_bytes(&bytes))).collect())
    }

    /// Asks the model once what it makes of the texts above.
    pub(crate) async fn learn_notions(&self, vision: &Vision) -> Result<()> {
        let model = self.0.eyes.kind.name;
        let known: Vec<String> = sqlx::query_scalar("select words from notions where model = $1")
            .bind(model)
            .fetch_all(&self.0.pool)
            .await?;
        let all = NICE.into_iter().chain(NOT_NICE).chain(sorts::texts());
        for words in all.filter(|words| !known.iter().any(|known| known == words)) {
            let vector = vision.text(words).await?.to_bytes();
            sqlx::query("insert into notions (model, words, vector) values ($1, $2, $3) on conflict do nothing")
                .bind(model)
                .bind(words)
                .bind(vector)
                .execute(&self.0.pool)
                .await?;
        }
        Ok(())
    }
}

/// Which photos people want to look at, and which ones show the same thing. A picture that the model has not seen yet is
/// nice, and like no other.
pub(crate) struct Taste {
    pictures: HashMap<Vec<u8>, Vector>,
    notions: HashMap<String, Vector>,
}

impl Taste {
    pub fn is_nice(&self, blob: &[u8]) -> bool {
        let Some(picture) = self.pictures.get(blob) else { return true };
        let closest = |words: &[&str]| {
            let known = words.iter().filter_map(|words| self.notions.get(*words));
            known.map(|words| picture.similarity(words)).fold(f32::NEG_INFINITY, f32::max)
        };
        closest(&NOT_NICE) <= closest(&NICE)
    }

    pub fn is_same(&self, one: &[u8], other: &[u8]) -> bool {
        let similar = |one: &Vector, other: &Vector| one.similarity(other) > SAME;
        one == other
            || matches!((self.pictures.get(one), self.pictures.get(other)), (Some(a), Some(b)) if similar(a, b))
    }
}

/// Computers and phones say so in the name. The model finds the others.
pub(crate) fn is_screenshot(name: &str) -> bool {
    sorts::is_named_screenshot(name) || name.to_lowercase().starts_with("scan")
}

impl Row {
    /// Wide enough for a window, and large enough to look at.
    fn fills(&self) -> bool {
        let (Some(width), Some(height)) = (self.width, self.height) else { return false };
        let shape = f64::from(width) / f64::from(height.max(1));
        width >= 1000 && (1.25..2.6).contains(&shape)
    }

    /// A window is wider than a photo, and its lower part is for other things, so not all of a photo is in view.
    fn fits_faces(&self) -> bool {
        const IN_VIEW: f32 = 0.5;
        self.face_top.zip(self.face_bottom).is_none_or(|(top, bottom)| bottom - top < IN_VIEW)
    }

    fn beauty(&self) -> f32 {
        // One that was not measured yet is worth as much as most.
        let (sharp, unrest, light) =
            (self.sharp.unwrap_or(0.3), self.unrest.unwrap_or(0.25), self.light.unwrap_or(0.5));
        // Words and buttons go well with a photo in which not too much goes on. The words are white.
        let calm = 1. - 1.5 * unrest - 0.3 * (light - 0.5).max(0.);
        let loved = 0.15 * self.hearts.min(3) as f32;
        calm.max(0.) + 0.3 * sharp.min(0.5) + loved - if self.fits_faces() { 0. } else { 0.4 }
    }
}

impl Candidate {
    fn show(self, viewer: &Viewer) -> HomePhoto {
        let row = self.row;
        let photo = WallPhoto {
            id: row.id,
            space: viewer.space(row.audience),
            video: false,
            seconds: None,
            width: row.width.map(|n| n as u32),
            height: row.height.map(|n| n as u32),
            taken_at: row.taken_at.to_jiff(),
            glimpse: Some(row.glimpse.into()),
            moves: false,
            alike: 0,
            away: false,
            within: None,
            focus: None,
        };
        let faces = row.face_top.zip(row.face_bottom).map(|(top, bottom)| (top + bottom) / 2.);
        HomePhoto { photo, reason: self.reason, faces }
    }
}

/// How well a day goes with today, and why.
fn fitting(day: Date, today: Date) -> (Option<HomeReason>, f32) {
    let years = i32::from(today.year()) - i32::from(day.year());
    // Around the turn of the year, the same time of the year may belong to the next or the last one.
    let nearest = (years - 1..=years + 1).filter_map(|years| {
        let then = today.checked_sub(i64::from(years).years()).ok()?;
        Some((then.until(day).ok()?.get_days().abs(), years))
    });
    match nearest.min() {
        Some((0..=3, years @ 1..)) => (Some(HomeReason::YearsAgo(years as u16)), 1.),
        Some((away @ 0..=45, _)) => (Some(HomeReason::Season), 0.4 * (1. - away as f32 / 46.)),
        _ => (None, 0.),
    }
}

/// Between 0 and 1, and another one every day, so that nobody sees the same few photos all the time.
fn luck(photo: Uuid, user: Uuid, today: Date) -> f32 {
    let mut hasher = DefaultHasher::new();
    (photo, user, today).hash(&mut hasher);
    (hasher.finish() >> 40) as f32 / (1 << 24) as f32
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;

    #[test]
    fn memories_and_seasons() {
        let today = date(2026, 1, 2);
        let of = |year, month, day| fitting(date(year, month, day), today).0;
        assert_eq!(of(2025, 1, 4), Some(HomeReason::YearsAgo(1)));
        assert_eq!(of(2020, 12, 31), Some(HomeReason::YearsAgo(5)));
        assert_eq!(of(2026, 1, 1), Some(HomeReason::Season));
        assert_eq!(of(2025, 12, 31), Some(HomeReason::Season));
        assert_eq!(of(2023, 2, 1), Some(HomeReason::Season));
        assert_eq!(of(2025, 7, 2), None);
        // Nobody was born on the 29th of February only.
        assert_eq!(fitting(date(2024, 2, 29), date(2026, 2, 28)).0, Some(HomeReason::YearsAgo(2)));
    }
}
