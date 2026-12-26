//! What a list of photos says about itself, and which of them somebody might want to see again.

use std::collections::HashSet;

use hub_protocol::{Album, WallPhoto};
use hub_words::many;
use jiff::{Timestamp, ToSpan, ZonedDateTime, civil::Date, tz::TimeZone};
use uuid::Uuid;

pub mod crop;
pub mod portrait;

/// Brings what the app knows up to date. Both are sorted already, with the newest first.
pub fn merge(old: &[WallPhoto], new: Vec<WallPhoto>, gone: &[Uuid]) -> Vec<WallPhoto> {
    let outdated: HashSet<Uuid> = new.iter().map(|photo| photo.id).chain(gone.iter().copied()).collect();
    let mut all = Vec::with_capacity(old.len() + new.len());
    let mut new = new.into_iter().peekable();
    for photo in old.iter().filter(|photo| !outdated.contains(&photo.id)) {
        let place = (photo.taken_at, photo.id);
        while let Some(newer) = new.next_if(|new| (new.taken_at, new.id) > place) {
            all.push(newer);
        }
        all.push(photo.clone());
    }
    all.extend(new);
    all
}

/// An earlier year with photos from around today.
#[derive(Debug, Clone, PartialEq)]
pub struct Memory {
    pub year: i16,
    pub title: String,
    pub cover: Uuid,
}

/// How far somebody looks back.
const YEARS: i16 = 30;

/// The latest years with photos from around today. `wall` begins with the newest.
pub fn memories<'a>(wall: &'a [WallPhoto], today: Date, zone: &'a TimeZone) -> impl Iterator<Item = Memory> + 'a {
    (1..=YEARS).filter_map(move |ago| {
        let year = today.year() - ago;
        let photos = around(wall, today, year, zone);
        let title = if ago == 1 { "1 year ago".into() } else { format!("{ago} years ago") };
        Some(Memory { year, title, cover: photos.get(photos.len() / 2)?.id })
    })
}

/// The photos of `year` from within three days of today's anniversary. `wall` begins with the newest.
pub fn around<'a>(wall: &'a [WallPhoto], today: Date, year: i16, zone: &TimeZone) -> &'a [WallPhoto] {
    let moment = |days: i64| {
        let day = today.with().year(year).build().or_else(|_| Date::new(year, 2, 28))?.checked_add(days.days())?;
        zone.to_timestamp(day.at(0, 0, 0, 0))
    };
    let (Ok(from), Ok(to)) = (moment(-3), moment(4)) else { return &[] };
    let first = wall.partition_point(|photo| photo.taken_at >= to);
    let last = wall.partition_point(|photo| photo.taken_at >= from);
    &wall[first..last]
}

/// Such as `1,204 photos`. The videos among them count too.
pub fn count(count: u64) -> String {
    if count == 1 { "1 photo".into() } else { format!("{} photos", hub_words::count(count)) }
}

/// Such as `12 photos, 1 video`.
pub fn photos_and_videos(photos: &[WallPhoto]) -> String {
    let videos = photos.iter().filter(|photo| photo.video).count();
    let words = [(photos.len() - videos, "photo", "photos"), (videos, "video", "videos")];
    let words = words.into_iter().filter(|(count, ..)| *count > 0).map(|(count, one, more)| many(count, one, more));
    words.collect::<Vec<_>>().join(", ")
}

/// The days that photos are from, such as `3 May to 9 May 2026`.
pub fn days(photos: &[WallPhoto], zone: &TimeZone) -> Option<String> {
    let moments = || photos.iter().map(|photo| photo.taken_at);
    let (first, last) = (day(moments().min()?, zone), day(moments().max()?, zone));
    let ending = last.strftime("%-d %B %Y");
    Some(match (first == last, first.year() == last.year()) {
        (true, _) => ending.to_string(),
        (_, true) => format!("{} to {ending}", first.strftime("%-d %B")),
        _ => format!("{} to {ending}", first.strftime("%-d %B %Y")),
    })
}

/// What stands above a photo that somebody opened. Its name in the files says nothing to most people.
pub fn title(photo: &WallPhoto, zone: &TimeZone) -> String {
    match &photo.within {
        Some(within) if within.about.is_empty() => within.name.clone(),
        Some(within) => within.about.clone(),
        None => format!("Photo, {}", written(photo.taken_at, zone)),
    }
}

/// What a photo is called in a sentence and in a list of other things, such as `Video from 3 May 2026`.
pub fn called(photo: &WallPhoto, zone: &TimeZone) -> String {
    let what = if photo.video { "Video" } else { "Photo" };
    format!("{what} from {}", written(photo.taken_at, zone))
}

fn written(moment: Timestamp, zone: &TimeZone) -> String {
    day(moment, zone).strftime("%-d %B %Y").to_string()
}

fn day(moment: Timestamp, zone: &TimeZone) -> Date {
    moment.to_zoned_datetime(zone.clone()).date()
}

/// Albums that stand together.
#[derive(Debug, Clone, PartialEq)]
pub struct Shelf<'a> {
    /// A year, or the home that shares them.
    pub heading: Option<String>,
    pub albums: Vec<&'a Album>,
}

/// Our own first, and then those of each home that shares some.
pub fn albums_by_home(albums: &[Album]) -> Vec<&Album> {
    let mut albums: Vec<&Album> = albums.iter().collect();
    albums.sort_by_key(|album| album.home.as_ref().map(|home| (home.name.to_lowercase(), home.id)));
    albums
}

/// All albums under the year they are from. After a few years there are hundreds of them. `photo` finds one on the wall.
pub fn shelves<'a>(
    albums: &'a [Album],
    photo: impl Fn(Uuid) -> Option<&'a WallPhoto>,
    now: &ZonedDateTime,
) -> Vec<Shelf<'a>> {
    /// So few are all in view, and need no headings.
    const FEW: usize = 12;
    let albums = albums_by_home(albums);
    if albums.len() <= FEW {
        return vec![Shelf { heading: None, albums }];
    }
    let mut shelves: Vec<Shelf> = Vec::new();
    for album in albums {
        let heading = match (&album.home, album.cover) {
            (Some(home), _) => Some(format!("From {}", home.name)),
            (None, Some(newest)) => {
                photo(newest).map(|photo| now.time_zone().to_datetime(photo.taken_at).year().to_string())
            }
            // Somebody has just made it.
            (None, None) => Some(now.year().to_string()),
        };
        match shelves.last_mut() {
            Some(last) if heading.is_none() || heading == last.heading => last.albums.push(album),
            _ => shelves.push(Shelf { heading, albums: vec![album] }),
        }
    }
    shelves
}

#[cfg(test)]
mod tests {
    use hub_protocol::Audience;
    use jiff::civil::date;

    use super::*;

    fn photo(id: u128, taken_at: Timestamp) -> WallPhoto {
        WallPhoto {
            id: Uuid::from_u128(id),
            space: Audience::Home,
            video: false,
            seconds: None,
            width: None,
            height: None,
            taken_at,
            glimpse: None,
            moves: false,
            alike: 0,
            away: false,
            within: None,
            focus: None,
        }
    }

    fn at(id: u128, second: i64) -> WallPhoto {
        photo(id, Timestamp::from_second(second).unwrap())
    }

    fn on(id: u128, day: Date) -> WallPhoto {
        photo(id, TimeZone::UTC.to_timestamp(day.at(12, 0, 0, 0)).unwrap())
    }

    #[test]
    fn new_changed_and_deleted_photos_find_their_place() {
        let old = [at(1, 90), at(2, 80), at(3, 70), at(4, 60)];
        // One from before, one that is the newest, one that was taken at another time, and one is gone.
        let new = vec![at(6, 95), at(2, 65), at(5, 10)];
        let all = merge(&old, new, &[Uuid::from_u128(1), Uuid::from_u128(77)]);
        let ids: Vec<u128> = all.iter().map(|photo| photo.id.as_u128()).collect();
        assert_eq!(ids, [6, 3, 2, 4, 5]);
    }

    #[test]
    fn earlier_years_come_back_around_the_same_day() {
        // The newest first. In 2027 there is no 29 February.
        let wall =
            [on(1, date(2028, 2, 29)), on(2, date(2027, 3, 2)), on(3, date(2027, 2, 27)), on(4, date(2026, 6, 1))];
        let today = date(2028, 2, 29);
        let years: Vec<_> = memories(&wall, today, &TimeZone::UTC).map(|memory| (memory.year, memory.title)).collect();
        assert_eq!(years, [(2027, "1 year ago".to_owned())]);
        assert_eq!(around(&wall, today, 2027, &TimeZone::UTC).len(), 2);
    }

    #[test]
    fn a_list_of_photos_says_when_they_are_from() {
        let days = |all: &[Date]| {
            let photos: Vec<_> = all.iter().map(|day| on(1, *day)).collect();
            super::days(&photos, &TimeZone::UTC)
        };
        assert_eq!(days(&[]), None);
        assert_eq!(days(&[date(2026, 5, 3)]).unwrap(), "3 May 2026");
        assert_eq!(days(&[date(2026, 5, 9), date(2026, 5, 3)]).unwrap(), "3 May to 9 May 2026");
        assert_eq!(days(&[date(2026, 1, 1), date(2025, 12, 31)]).unwrap(), "31 December 2025 to 1 January 2026");
        let video = WallPhoto { video: true, ..on(2, date(2026, 5, 3)) };
        assert_eq!(called(&video, &TimeZone::UTC), "Video from 3 May 2026");
        assert_eq!(photos_and_videos(&[on(1, date(2026, 5, 3)), video]), "1 photo, 1 video");
    }
}
