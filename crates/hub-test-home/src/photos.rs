//! Two and a half years of photos.
//!
//! They come from Open Images (<https://storage.googleapis.com/openimages/web/index.html>). The people named in
//! `photos.tab` took them and share them under CC BY 2.0. Nobody can be recognised in them.

use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

use anyhow::Context;
use futures::{StreamExt, TryStreamExt};
use hub_client::{
    Session, Topic,
    protocol::{Audience, File, NewAlbum, NewTag, Person, Tagged},
};
use jiff::{Timestamp, civil::DateTime, tz::TimeZone};
use serde_json::json;

use crate::{family::Family, pretend_ai::Say};

const ORIGINALS: &str = "https://open-images-dataset.s3.amazonaws.com/validation";

struct Photo {
    name: String,
    taken: DateTime,
    album: &'static str,
    space: Audience,
    /// What Open Images calls it.
    id: &'static str,
}

fn photos() -> impl Iterator<Item = Photo> {
    let lines = include_str!("photos.tab").lines().filter(|line| !line.starts_with('#'));
    lines.enumerate().map(|(n, line)| {
        let mut fields = line.split('\t');
        let mut next = || fields.next().expect("photos.tab has six columns");
        Photo {
            name: format!("IMG_{}.jpg", 4211 + n),
            taken: next().parse().expect("photos.tab starts with a date and a time"),
            album: next(),
            space: if next() == "private" { Audience::Private } else { Audience::Home },
            id: next(),
        }
    })
}

/// Those of an album that are in `cache` already, with their names.
pub fn of(album: &str, cache: &Path) -> Vec<(String, PathBuf)> {
    let its = photos().filter(|photo| !album.is_empty() && photo.album == album);
    its.map(|photo| (cache.join(&photo.name), photo.name))
        .filter(|(path, _)| path.exists())
        .map(|(path, name)| (name, path))
        .collect()
}

/// What the pretend AI says about photos. It cannot see them, but it knows when these were taken.
pub fn seen(shown: &str, is_told: impl Fn(&str) -> bool) -> Say {
    // They come with words such as "photo 1, 2026-05-30 09:50:".
    let count = |what: &str, end: &str| (1..).take_while(|n| shown.contains(&format!("{what} {n}{end}"))).count();
    if is_told("photo albums") {
        let day = shown.split_once("photo 1, ").map_or("", |(_, first)| first);
        let album = photos().find(|photo| day.starts_with(&photo.taken.date().to_string())).map(|photo| photo.album);
        let album = album.filter(|album| !album.is_empty());
        let form = json!({
            "worth_an_album": album.is_some(),
            "name": album.unwrap_or_default(),
            "cover": count("photo", ",").div_ceil(2),
        });
        return Say { calls: vec![("album", form)], ..Say::default() };
    }
    if is_told("Each group has photos") {
        let groups = (1..=count("group", ":")).map(|group| json!({ "group": group, "best": 1 }));
        return Say { calls: vec![("best", json!({ "groups": groups.collect::<Vec<_>>() }))], ..Say::default() };
    }
    let photos = (1..=count("photo", ":")).map(|photo| json!({ "photo": photo, "is": "photo" }));
    Say { calls: vec![("sort", json!({ "photos": photos.collect::<Vec<_>>() }))], ..Say::default() }
}

/// Downloads go to `cache`, so that a fresh home has them right away.
pub async fn add(family: &Family, cache: &Path) -> anyhow::Result<()> {
    fs::create_dir_all(cache)?;
    let web = reqwest::Client::new();
    let web = &web;
    let photographers = [&family.bob, &family.alice, &family.emma];
    let mut files: Vec<(Photo, File)> = futures::stream::iter(photos().enumerate())
        .map(|(n, photo)| async move {
            let path = cache.join(&photo.name);
            if !path.exists() {
                let address = format!("{ORIGINALS}/{}.jpg", photo.id);
                let picture = web.get(address).send().await?.error_for_status()?.bytes().await?;
                fs::write(&path, picture)?;
            }
            if let Some((_, latitude, longitude)) = PLACES.iter().find(|(album, ..)| *album == photo.album) {
                // Not all of them are from the same corner.
                let aside = |factor: usize| ((n * factor % 17) as f64 - 8.) / 400.;
                set_place(&path, latitude + aside(5), longitude + aside(7) * 2.)?;
            }
            set_time(&path, photo.taken)?;
            // What is private is Bob's.
            let who = if photo.space == Audience::Private { photographers[0] } else { photographers[n % 3] };
            let file = who.upload(&path, photo.space, None, |_| {}).await?;
            anyhow::Ok((photo, file))
        })
        .buffer_unordered(8)
        .try_collect()
        .await
        .context("the sample photos could not be added")?;
    files.sort_by_key(|(photo, _)| photo.taken);

    let mut albums = HashMap::new();
    let is_by_hand = |album: &str| !album.is_empty() && !FOUND_BY_THE_HUB.contains(&album);
    for (photo, file) in files.iter().filter(|(photo, _)| is_by_hand(photo.album)) {
        if !albums.contains_key(photo.album) {
            let album = NewAlbum { space: Audience::Home, name: photo.album.into() };
            albums.insert(photo.album, family.alice.create_album(&album).await?.id);
        }
        family.alice.add_to_album(albums[photo.album], file.id).await?;
    }
    for (name, taken, album, content) in VIDEOS {
        let path = cache.join(name);
        fs::write(&path, content)?;
        set_time(&path, taken.parse()?)?;
        let file = family.bob.upload(&path, Audience::Home, None, |_| {}).await?;
        if is_by_hand(album) {
            let album = *albums.get(album).context("a video is in an album without photos")?;
            family.alice.add_to_album(album, file.id).await?;
        }
    }
    talk(family, &files).await
}

/// Slow moves over three of the photos.
const VIDEOS: [(&str, &str, &str, &[u8]); 3] = [
    ("MOV_0107.mov", "2026-07-07T15:41", "Road trip to the mountains", include_bytes!("videos/waterfall.mov")),
    ("VID_0108.mp4", "2026-08-10T11:32", "A week by the sea", include_bytes!("videos/kites.mp4")),
    ("VID_0109.mp4", "2026-12-05T13:41", "First snow", include_bytes!("videos/snow.mp4")),
];

/// Nobody made these albums. The hub finds that they belong together, and the AI gives them a name ([`seen`]).
const FOUND_BY_THE_HUB: [&str; 2] = ["Leo's birthday", "A week by the sea"];

/// Where the family was. The photos do not say it, because Open Images removes that.
const PLACES: [(&str, f64, f64); 9] = [
    ("A week by the sea", 58.0310, 7.4490),
    ("Autumn colours", 59.9930, 10.6700),
    ("First snow", 59.9780, 10.6640),
    ("Leo's birthday", 59.9210, 10.7010),
    ("New Year's Eve", 59.9090, 10.7280),
    ("Road trip to the mountains", 61.6360, 8.3120),
    ("Sailing", 59.0510, 10.0270),
    ("Scotland", 57.2740, -5.5160),
    ("Skiing in the Alps", 47.1290, 10.2640),
];

/// Writes the place into a JPEG the way a phone does: in a segment with EXIF right at its start.
fn set_place(path: &Path, latitude: f64, longitude: f64) -> anyhow::Result<()> {
    let mut exif = b"Exif\0\0MM\0\x2a\0\0\0\x08".to_vec();
    let entry = |tag: u16, kind: u16, count: u32, value: [u8; 4]| {
        [&tag.to_be_bytes()[..], &kind.to_be_bytes(), &count.to_be_bytes(), &value].concat()
    };
    // The first directory has one entry, which says that the one about the place comes after it, at 26. That one takes 54.
    let (long, ascii, rational) = (4, 2, 5);
    exif.extend(1u16.to_be_bytes());
    exif.extend(entry(0x8825, long, 1, 26u32.to_be_bytes()));
    exif.extend([0; 4]);
    exif.extend(4u16.to_be_bytes());
    let side = |is_positive: bool, yes: u8, no: u8| [if is_positive { yes } else { no }, 0, 0, 0];
    exif.extend(entry(1, ascii, 2, side(latitude >= 0., b'N', b'S')));
    exif.extend(entry(2, rational, 3, 80u32.to_be_bytes()));
    exif.extend(entry(3, ascii, 2, side(longitude >= 0., b'E', b'W')));
    exif.extend(entry(4, rational, 3, 104u32.to_be_bytes()));
    exif.extend([0; 4]);
    for degrees in [latitude.abs(), longitude.abs()] {
        let (minutes, seconds) = (degrees.fract() * 60., (degrees * 60.).fract() * 6000.);
        for (over, under) in [(degrees as u32, 1u32), (minutes as u32, 1), (seconds as u32, 100)] {
            exif.extend(over.to_be_bytes());
            exif.extend(under.to_be_bytes());
        }
    }
    let size = u16::try_from(exif.len() + 2)?.to_be_bytes();
    let begin = [&[0xff, 0xd8, 0xff, 0xe1][..], &size, &exif].concat();
    let picture = fs::read(path)?;
    if picture.starts_with(&[0xff, 0xd8]) && !picture.starts_with(&begin) {
        fs::write(path, [&begin, &picture[2..]].concat())?;
    }
    Ok(())
}

fn set_time(path: &Path, taken: DateTime) -> anyhow::Result<()> {
    let taken = TimeZone::system().to_timestamp(taken)?;
    let taken = UNIX_EPOCH + taken.duration_since(Timestamp::UNIX_EPOCH).unsigned_abs();
    fs::File::options().write(true).open(path)?.set_modified(taken)?;
    Ok(())
}

/// Some life around the photos.
async fn talk(family: &Family, files: &[(Photo, File)]) -> anyhow::Result<()> {
    let bob = family.bob.me().await?.person;
    let alice = family.alice.me().await?.person;
    let emma = family.emma.me().await?.person;
    let rose = family.rose.me().await?.person;
    let shared: Vec<&(Photo, File)> = files.iter().filter(|(photo, _)| photo.space == Audience::Home).collect();
    let who_was_there: [&[&Person]; 7] =
        [&[&emma, &family.leo], &[&bob], &[&alice, &family.leo], &[], &[&rose, &alice], &[&emma], &[&family.leo, &bob]];
    for ((_, file), people) in shared.iter().zip(who_was_there.iter().cycle()) {
        for person in *people {
            let tag = NewTag::of(Tagged::Person(person.id));
            family.alice.add_tag(file.id, &tag).await?;
        }
    }
    let with = |album: &str, n: usize| shared.iter().filter(|(photo, _)| photo.album == album).nth(n);
    // Only Bob can see the one from work, though everybody sees the photo.
    let contacts = family.bob.contacts().await?.contacts;
    for (album, n, name) in
        [("Leo's birthday", 1, "Selma Vik"), ("Leo's birthday", 2, "Maja Strand"), ("Our garden", 1, "Maja Strand")]
    {
        let contact = contacts.iter().find(|contact| contact.name == name).context("a contact is missing")?;
        let (_, file) = with(album, n).context("a contact is in a photo that is not in the album")?;
        family.bob.add_tag(file.id, &NewTag::of(Tagged::Contact(contact.id))).await?;
    }
    let said: [(&str, usize, &Session, &str); 9] = [
        ("Leo's birthday", 1, &family.rose, "Seven candles next year, please leave some cake for me!"),
        ("Leo's birthday", 1, &family.emma, "He ate three pieces 😂"),
        ("Road trip to the mountains", 3, &family.bob, "I still can't believe how blue this was."),
        ("Road trip to the mountains", 3, &family.alice, "Let's go back next summer ❤️"),
        ("A week by the sea", 2, &family.emma, "Take me back"),
        ("Christmas 2026", 2, &family.rose, "The house looks lovely this year."),
        ("First snow", 1, &family.emma, "So cute!!"),
        ("Our garden", 4, &family.rose, "Those are from the cuttings I gave you."),
        ("Autumn colours", 6, &family.alice, "Careful, we did NOT eat these."),
    ];
    for (album, n, who, text) in said {
        let (_, file) = with(album, n).context("a comment is about a photo that is not in the album")?;
        who.add_comment(Topic::File(file.id), text).await?;
    }
    for (n, (_, file)) in shared.iter().enumerate().filter(|(n, _)| n % 6 == 1) {
        for who in [&family.alice, &family.rose, &family.bob].into_iter().take(1 + n % 3) {
            who.set_heart(Topic::File(file.id), true).await?;
        }
    }
    Ok(())
}
