//! The photo on Home, another one every day.

use std::sync::Arc;

use gpui_kit::{App, Context, Entity, RenderImage, SharedString, Task};
use hub_app::{Loaded, show};
use hub_client::protocol::{PreviewSize, WallPhoto};
use jiff::{Timestamp, ToSpan, ZonedDateTime, civil::Date, tz::TimeZone};

use crate::{pictures::Pictures, viewer::Viewer};

/// Fills Home with a photo: one from around this day in an earlier year, or else one that goes well behind words.
pub struct PhotoOfTheDay {
    wall: Loaded<Vec<WallPhoto>>,
    pictures: Entity<Pictures>,
    chosen: Option<Chosen>,
    /// How often somebody asked for another one.
    turn: usize,
    /// What it was chosen for, to choose again tomorrow.
    day: Date,
    _midnight: Task<()>,
}

struct Chosen {
    photo: WallPhoto,
    words: SharedString,
}

/// Among how many of the best ones it changes.
const BEST: usize = 40;

impl PhotoOfTheDay {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Loaded::follow(cx, &["files"], |this: &mut Self| &mut this.wall, async |session| session.wall().await);
        let pictures = Pictures::of(cx);
        cx.observe(&pictures, |_, _, cx| cx.notify()).detach();
        // Whenever the list arrives. Choosing the same one again changes nothing.
        cx.observe_self(|this, cx| this.choose(cx)).detach();
        let midnight = cx.spawn(async move |this, cx| {
            loop {
                let now = ZonedDateTime::now();
                let next = now.start_of_day().and_then(|day| day.checked_add(1.day())).map(|day| day.timestamp());
                let wait = next.map_or(3600, |next| next.as_second() - now.timestamp().as_second() + 1);
                cx.background_executor().timer(std::time::Duration::from_secs(wait.max(1) as u64)).await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        });
        Self { wall: Loaded::Loading, pictures, chosen: None, turn: 0, day: Date::default(), _midnight: midnight }
    }

    fn choose(&mut self, cx: &mut Context<Self>) {
        let Some(wall) = self.wall.ready() else { return };
        let today = ZonedDateTime::now().date();
        // As long as it is there, it stays for the day, whatever else arrives.
        let stays = self.day == today
            && self.chosen.as_ref().is_some_and(|chosen| wall.iter().any(|photo| photo.id == chosen.photo.id));
        if stays {
            return;
        }
        self.day = today;
        let fits: Vec<&WallPhoto> = wall.iter().filter(|photo| fits(photo)).collect();
        let around = |photo: &&&WallPhoto| years_since(day(photo.taken_at), today).is_some();
        let memories: Vec<&WallPhoto> = fits.iter().filter(around).copied().collect();
        let mut choice = if memories.is_empty() || self.turn > 0 { fits } else { memories };
        choice.sort_by_cached_key(|photo| (unrest(photo) * 1000.) as u32);
        choice.truncate(BEST);
        let index = (i64::from(today.day_of_year()) + self.turn as i64) as usize;
        let photo = (!choice.is_empty()).then(|| choice[index % choice.len()].clone());
        self.chosen = photo.map(|photo| Chosen { words: words(&photo, today), photo });
        cx.notify();
    }

    /// The picture, as good as it is there by now.
    pub fn image(&self, cx: &mut App) -> Option<Arc<RenderImage>> {
        let photo = &self.chosen.as_ref()?.photo;
        self.pictures.update(cx, |pictures, cx| {
            let large = pictures.get(photo.id, PreviewSize::Large, cx).map(|picture| picture.image);
            large.or_else(|| pictures.glimpse(photo.id, photo.glimpse.as_ref()?.as_ref()))
        })
    }

    /// When it was taken, seen from today.
    pub fn words(&self) -> Option<SharedString> {
        Some(self.chosen.as_ref()?.words.clone())
    }

    /// Opens it in a window of its own.
    pub fn open(&self, cx: &mut App) {
        let Some(chosen) = &self.chosen else { return };
        if let Some(thing) = Viewer::apart(Arc::new(vec![chosen.photo.clone()]), 0, Vec::new()) {
            show(thing, cx);
        }
    }

    pub fn another(&mut self, cx: &mut Context<Self>) {
        self.turn += 1;
        self.day = Date::default();
        self.choose(cx);
    }
}

/// Wide enough to fill a window, and sharp enough to look at.
fn fits(photo: &WallPhoto) -> bool {
    let (Some(width), Some(height)) = (photo.width, photo.height) else { return false };
    let shape = f64::from(width) / f64::from(height.max(1));
    !photo.video && photo.glimpse.is_some() && width >= 1000 && (1.25..2.6).contains(&shape)
}

/// How much goes on where the words are, in the upper left. A calm sky is best.
fn unrest(photo: &WallPhoto) -> f32 {
    let glimpse = photo.glimpse.as_ref().and_then(|hash| thumbhash::thumb_hash_to_rgba(hash.as_ref()).ok());
    let Some((width, height, pixels)) = glimpse else { return 1. };
    let light: Vec<f32> = (0..height / 2)
        .flat_map(|y| (0..width * 11 / 20).map(move |x| (y * width + x) * 4))
        .map(|at| {
            (0.21 * f32::from(pixels[at]) + 0.72 * f32::from(pixels[at + 1]) + 0.07 * f32::from(pixels[at + 2])) / 255.
        })
        .collect();
    let count = light.len().max(1) as f32;
    let middle = light.iter().sum::<f32>() / count;
    let spread = (light.iter().map(|light| (light - middle).powi(2)).sum::<f32>() / count).sqrt();
    // White words want it a little darker, too.
    spread + 0.25 * (middle - 0.45).max(0.)
}

fn day(moment: Timestamp) -> Date {
    moment.to_zoned_datetime(TimeZone::system()).date()
}

/// How many years ago it was, if it was around this day.
fn years_since(day: Date, today: Date) -> Option<i16> {
    (1..=60).find(|years| {
        let then = today.checked_sub(i64::from(*years).years());
        then.is_ok_and(|then| then.until(day).is_ok_and(|away| away.get_days().abs() <= 3))
    })
}

fn words(photo: &WallPhoto, today: Date) -> SharedString {
    let taken = day(photo.taken_at);
    match years_since(taken, today) {
        Some(1) => "A year ago around this day".into(),
        Some(years) => format!("{years} years ago around this day").into(),
        None if taken == today => "Today".into(),
        None => taken.strftime("%B %Y").to_string().into(),
    }
}
