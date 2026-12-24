//! Two and a half years of photos.
//!
//! They come from Open Images (<https://storage.googleapis.com/openimages/web/index.html>). The people named in
//! `photos.tab` took them and share them under CC BY 2.0. Nobody can be recognised in them.

use std::{collections::HashMap, fs, path::Path, time::UNIX_EPOCH};

use anyhow::Context;
use futures::{StreamExt, TryStreamExt};
use hub_client::{
    Session, Topic,
    protocol::{File, NewAlbum, NewTag, Person, Space},
};
use jiff::{Timestamp, civil::DateTime, tz::TimeZone};

use crate::family::Family;

const ORIGINALS: &str = "https://open-images-dataset.s3.amazonaws.com/validation";

struct Photo {
    name: String,
    taken: DateTime,
    album: &'static str,
    space: Space,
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
            space: if next() == "private" { Space::Private } else { Space::Household },
            id: next(),
        }
    })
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
            set_time(&path, photo.taken)?;
            // What is private is Bob's.
            let who = if photo.space == Space::Private { photographers[0] } else { photographers[n % 3] };
            let file = who.upload(&path, photo.space, None, |_| {}).await?;
            anyhow::Ok((photo, file))
        })
        .buffer_unordered(8)
        .try_collect()
        .await
        .context("the sample photos could not be added")?;
    files.sort_by_key(|(photo, _)| photo.taken);

    let mut albums = HashMap::new();
    for (photo, file) in files.iter().filter(|(photo, _)| !photo.album.is_empty()) {
        if !albums.contains_key(photo.album) {
            let album = NewAlbum { space: Space::Household, name: photo.album.into() };
            albums.insert(photo.album, family.alice.create_album(&album).await?.id);
        }
        family.alice.add_to_album(albums[photo.album], file.id).await?;
    }
    for (name, taken, album, content) in VIDEOS {
        let path = cache.join(name);
        fs::write(&path, content)?;
        set_time(&path, taken.parse()?)?;
        let file = family.bob.upload(&path, Space::Household, None, |_| {}).await?;
        family
            .alice
            .add_to_album(*albums.get(album).context("a video is in an album without photos")?, file.id)
            .await?;
    }
    talk(family, &files).await
}

/// Slow moves over three of the photos.
const VIDEOS: [(&str, &str, &str, &[u8]); 3] = [
    ("MOV_0107.mov", "2026-07-07T15:41", "Road trip to the mountains", include_bytes!("videos/waterfall.mov")),
    ("VID_0108.mp4", "2026-08-10T11:32", "A week by the sea", include_bytes!("videos/kites.mp4")),
    ("VID_0109.mp4", "2026-12-05T13:41", "First snow", include_bytes!("videos/snow.mp4")),
];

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
    let shared: Vec<&(Photo, File)> = files.iter().filter(|(photo, _)| photo.space == Space::Household).collect();
    let who_was_there: [&[&Person]; 7] =
        [&[&emma, &family.leo], &[&bob], &[&alice, &family.leo], &[], &[&rose, &alice], &[&emma], &[&family.leo, &bob]];
    for ((_, file), people) in shared.iter().zip(who_was_there.iter().cycle()) {
        for person in *people {
            let tag = NewTag { person: person.id, home: None, name: person.name.clone(), face: None };
            family.alice.add_tag(file.id, &tag).await?;
        }
    }
    let with = |album: &str, n: usize| shared.iter().filter(|(photo, _)| photo.album == album).nth(n);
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
