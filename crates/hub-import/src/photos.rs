//! Photos and videos, from anywhere.
//!
//! What makes it more than copying files is Google Takeout: it puts what people know about a photo (when, where, the
//! caption, whether they love it) into a small JSON file beside it, cuts the name of that file off after 46 characters,
//! numbers files with the same name in its own way, and puts photos into every album they are in once more.

use std::collections::{BTreeMap, HashMap};

use hub_client::protocol::{FileKind, History};
use jiff::Timestamp;
use serde::Deserialize;

use crate::{Bundle, Entry, Hints, Id, Photo, Reader, Taken, Things};

pub struct Photos;

/// Longer clips beside a photo of the same name are videos of their own.
const LARGEST_LIVE: u64 = 40 << 20;

/// Google cuts what comes before `.json` here.
const CUT: usize = 46;

const SIDECAR: &str = ".supplemental-metadata";

/// How the folders begin that Google makes for each year. They are no albums.
const YEARS: [&str; 14] = [
    "photos from ",
    "fotos von ",
    "fotos fra ",
    "bilder fra ",
    "bilder fra\u{e5}n ",
    "foton fr\u{e5}n ",
    "photos de ",
    "fotos de ",
    "foto del ",
    "foto\u{2019}s uit ",
    "foto's uit ",
    "kuvat vuodelta ",
    "zdj\u{119}cia z ",
    "fotos aus ",
];

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Sidecar {
    title: String,
    description: String,
    photo_taken_time: Option<Stamp>,
    geo_data: Option<Geo>,
    geo_data_exif: Option<Geo>,
    favorited: bool,
    people: Vec<Named>,
    trashed: bool,
    /// Older exports describe an album one level deeper.
    album_data: Option<Box<Sidecar>>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct Named {
    name: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct Stamp {
    timestamp: String,
}

#[derive(Debug, Clone, Copy, Default, Deserialize)]
#[serde(default)]
struct Geo {
    latitude: f64,
    longitude: f64,
}

impl Sidecar {
    fn taken_at(&self) -> Option<Timestamp> {
        let seconds: i64 = self.photo_taken_time.as_ref()?.timestamp.parse().ok()?;
        // What has no date gets the first second of 1970.
        (seconds != 0).then(|| Timestamp::from_second(seconds).ok()).flatten()
    }

    fn place(&self) -> Option<(f64, f64)> {
        let known = |geo: Geo| (geo.latitude != 0. || geo.longitude != 0.).then_some((geo.latitude, geo.longitude));
        [self.geo_data, self.geo_data_exif].into_iter().flatten().find_map(known)
    }
}

/// `IMG_1(2).jpg` is the second or third `IMG_1.jpg`.
fn without_number(name: &str) -> (&str, Option<u32>) {
    let number = || {
        let (rest, number) = name.strip_suffix(')')?.rsplit_once('(')?;
        Some((rest, number.parse().ok()?))
    };
    number().map_or((name, None), |(rest, number)| (rest, Some(number)))
}

fn split(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(dot) if dot > 0 => name.split_at(dot),
        _ => (name, ""),
    }
}

/// Whether a file with this name, up to `.json`, describes `media`. The larger the answer, the better it fits.
fn describes(sidecar: &str, media: &str) -> Option<usize> {
    let (said, number) = without_number(sidecar);
    let (stem, ending) = split(media);
    let (stem, own_number) = without_number(stem);
    let fits = |name: &str, number_here: Option<u32>| {
        if number != number_here {
            return None;
        }
        let whole = format!("{name}{SIDECAR}");
        let length = said.chars().count();
        // Either everything of the name is there, or it was so long that Google cut it.
        let is_enough = length >= name.chars().count() || length + 2 >= CUT;
        (whole.starts_with(said) && is_enough).then_some(length)
    };
    // Without its number first, because a photo can really be called `Beach (2).jpg`.
    fits(&format!("{stem}{ending}"), own_number).or_else(|| fits(media, None))
}

struct Media {
    id: Id,
    is_video: bool,
    sidecar: Option<Sidecar>,
}

#[derive(Default)]
struct Folder {
    media: BTreeMap<String, Media>,
    notes: Vec<(String, Sidecar)>,
    /// What the album is called.
    album: Option<String>,
}

/// Where Google's folders are does not depend on which of the zip files they came in, or where somebody unpacked them.
fn place(entry: &Entry) -> String {
    let folder = entry.folder();
    let mut parts = folder.split('/');
    let is_takeout = |part: &str| part.to_lowercase().starts_with("takeout") && !part.contains('-');
    if parts.by_ref().any(is_takeout) {
        return format!("/{}", parts.collect::<Vec<_>>().join("/"));
    }
    format!("{}/{folder}", entry.container)
}

impl Reader for Photos {
    fn read(&self, bundle: &Bundle, _: &Hints, taken: &mut Taken, things: &mut Things) {
        let mut folders: BTreeMap<String, Folder> = BTreeMap::new();
        for (id, entry) in bundle.entries.iter().enumerate() {
            if taken.has(id) {
                continue;
            }
            let ending = entry.ending();
            if ending == "json" {
                // Other services have huge ones about other things.
                let Some(note) = (entry.size < 1 << 20).then(|| bundle.read(id, 1 << 20).ok()).flatten() else {
                    continue;
                };
                let Ok(note) = serde_json::from_slice::<Sidecar>(&note) else { continue };
                let folder = folders.entry(place(entry)).or_default();
                if note.photo_taken_time.is_some() {
                    folder.notes.push((split(entry.name()).0.to_owned(), note));
                } else {
                    let title = note.album_data.map_or(note.title, |album| album.title);
                    folder.album = Some(title).filter(|title| !title.trim().is_empty()).or(folder.album.take());
                }
                continue;
            }
            // The moving part of photos from Pixel phones.
            let is_motion = ending == "mp";
            let (kind, _) = hub_media::kind("", entry.name());
            if is_motion || matches!(kind, FileKind::Photo | FileKind::Video) {
                taken.take(id);
                let is_video = is_motion || kind == FileKind::Video;
                folders.entry(place(entry)).or_default().media.entry(entry.name().to_owned()).or_insert(Media {
                    id,
                    is_video,
                    sidecar: None,
                });
            }
        }
        let mut found = Vec::new();
        for (path, folder) in folders {
            let is_google = path.starts_with('/') || !folder.notes.is_empty();
            let name = path.rsplit('/').next().unwrap_or_default().to_lowercase();
            let is_year = |title: &str| {
                let title = title.to_lowercase();
                YEARS.iter().any(|year| title.strip_prefix(year).is_some_and(|rest| rest.parse::<u16>().is_ok()))
            };
            let album = folder.album.clone().filter(|title| !is_year(title) && !is_year(&name));
            let photos = in_folder(bundle, folder, &mut things.in_trash);
            found.extend(photos.into_iter().map(|(sidecar, main, parts)| {
                let history = History {
                    taken_at: sidecar.as_ref().and_then(Sidecar::taken_at),
                    place: sidecar.as_ref().and_then(Sidecar::place),
                    caption: sidecar.as_ref().map(|note| note.description.trim().to_owned()).unwrap_or_default(),
                    loved: sidecar.as_ref().is_some_and(|note| note.favorited),
                    albums: album.iter().map(|title| title.trim().to_owned()).collect(),
                    people: sidecar.iter().flat_map(|note| &note.people).map(|who| who.name.clone()).collect(),
                    part_of: None,
                    is_complete: sidecar.is_some() || !is_google,
                };
                let name = sidecar.map(|note| note.title).filter(|title| same_ending(title, &bundle.entries[main]));
                let name = name.unwrap_or_else(|| bundle.entries[main].name().to_owned());
                Photo { name, file: main, parts, history, theirs: None }
            }));
        }
        things.photos.extend(once(bundle, found));
    }
}

/// The title has the whole name, which the file may have lost. But people can write anything there.
fn same_ending(title: &str, entry: &Entry) -> bool {
    split(title).1.trim_start_matches('.').eq_ignore_ascii_case(&entry.ending()) && !entry.ending().is_empty()
}

/// Finds out what belongs together in a folder: notes to their photos, and parts to theirs.
fn in_folder(bundle: &Bundle, mut folder: Folder, in_trash: &mut usize) -> Vec<(Option<Sidecar>, Id, Vec<Id>)> {
    for (name, note) in std::mem::take(&mut folder.notes) {
        let (plain, number) = without_number(&name);
        // However much of the ending Google left, the name before it is usually whole.
        let mut wholes = (0..=SIDECAR.len()).rev().filter_map(|length| plain.strip_suffix(&SIDECAR[..length]));
        let exact = wholes.find_map(|whole| {
            let (stem, ending) = split(whole);
            let numbered = number.map(|number| format!("{stem}({number}){ending}"));
            [numbered.as_deref().unwrap_or(whole), &name]
                .into_iter()
                .find(|n| folder.media.contains_key(*n))
                .map(str::to_owned)
        });
        let best = exact.or_else(|| {
            // Names that begin alike stand beside each other.
            let start: String = plain.chars().take(CUT - 6).collect();
            let near = folder.media.range(start.clone()..).take_while(|(media, _)| media.starts_with(&start));
            let fitting = near.filter(|(_, media)| media.sidecar.is_none());
            let fitting = fitting.filter_map(|(media, _)| Some((describes(&name, media)?, media)));
            fitting.max_by_key(|(how_well, media)| (*how_well, std::cmp::Reverse(media.len()))).map(|(_, m)| m.clone())
        });
        if let Some(media) = best.and_then(|name| folder.media.get_mut(&name)) {
            media.sidecar = Some(note);
        }
    }

    // Small letters, because phones write `IMG_1.HEIC` and `IMG_1.mov`.
    let stems: HashMap<String, Vec<String>> = folder.media.iter().filter(|(_, media)| !media.is_video).fold(
        HashMap::new(),
        |mut stems: HashMap<String, Vec<String>>, (name, _)| {
            stems.entry(split(name).0.to_lowercase()).or_default().push(name.clone());
            stems
        },
    );
    // Which photo each part belongs to.
    let mut part_of: BTreeMap<String, String> = BTreeMap::new();
    let mut edited: HashMap<String, String> = HashMap::new();
    for (name, media) in &folder.media {
        if media.sidecar.is_none()
            && let Some(original) = original_of(name).filter(|original| folder.media.contains_key(original))
        {
            edited.insert(original.clone(), name.clone());
            part_of.insert(original, name.clone());
        }
    }
    for (name, media) in folder.media.iter().filter(|(_, media)| media.is_video && media.sidecar.is_none()) {
        if part_of.contains_key(name) || edited.values().any(|other| other == name) {
            continue;
        }
        let (stem, _) = split(name);
        // `PXL_1.MP` moves `PXL_1.MP.jpg`, and `IMG_1.MOV` moves `IMG_1.HEIC`.
        let photo = stems.get(&name.to_lowercase()).or_else(|| stems.get(&stem.to_lowercase()));
        if let Some(photo) = photo.and_then(|photos| photos.first())
            && bundle.entries[media.id].size <= LARGEST_LIVE
        {
            part_of.insert(name.clone(), edited.get(photo).unwrap_or(photo).clone());
        }
    }

    let mut found = Vec::new();
    for (name, media) in &folder.media {
        if part_of.contains_key(name) {
            continue;
        }
        let parts: Vec<&Media> =
            part_of.iter().filter(|(_, whole)| *whole == name).map(|(part, _)| &folder.media[part]).collect();
        let sidecar = media.sidecar.clone().or_else(|| parts.iter().find_map(|part| part.sidecar.clone()));
        if sidecar.as_ref().is_some_and(|note| note.trashed) {
            *in_trash += 1;
            continue;
        }
        found.push((sidecar, media.id, parts.iter().map(|part| part.id).collect()));
    }
    found
}

/// `IMG_1.jpg` for `IMG_1-edited.jpg`, in any language.
fn original_of(name: &str) -> Option<String> {
    let (stem, ending) = split(name);
    let (stem, number) = without_number(stem);
    let (original, word) = stem.rsplit_once('-')?;
    let is_word = word.chars().count() >= 2 && word.chars().all(char::is_alphabetic);
    let number = number.map(|number| format!("({number})")).unwrap_or_default();
    (is_word && !original.is_empty()).then(|| format!("{original}{number}{ending}"))
}

/// A photo in three albums is there four times. That is one photo.
fn once(bundle: &Bundle, found: Vec<Photo>) -> Vec<Photo> {
    /// What two copies have in common.
    #[derive(PartialEq, Eq, Hash)]
    enum Same {
        Content(u32),
        Moment(Timestamp),
    }
    let mut places: HashMap<(String, u64, Same), usize> = HashMap::new();
    let mut photos: Vec<Photo> = Vec::new();
    for photo in found {
        let file = &bundle.entries[photo.file];
        // Without either, only reading them can tell, and then the hub notices.
        let same = file.checksum.map(Same::Content).or(photo.history.taken_at.map(Same::Moment));
        let place = same.map(|same| places.entry((photo.name.clone(), file.size, same)));
        let at = place.map_or(photos.len(), |place| *place.or_insert(photos.len()));
        let Some(first) = photos.get_mut(at) else {
            photos.push(photo);
            continue;
        };
        if !first.history.is_complete && photo.history.is_complete {
            first.history = History { albums: std::mem::take(&mut first.history.albums), ..photo.history.clone() };
        }
        first.history.albums.extend(photo.history.albums);
        first.history.loved |= photo.history.loved;
        if first.history.caption.is_empty() {
            first.history.caption = photo.history.caption;
        }
        if photo.parts.len() > first.parts.len() {
            first.parts = photo.parts;
        }
    }
    for photo in &mut photos {
        photo.history.albums.sort_unstable();
        photo.history.albums.dedup();
    }
    photos
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_find_their_photos() {
        let fits = |note: &str, media: &str| describes(note.strip_suffix(".json").unwrap(), media).is_some();
        assert!(fits("IMG_1.jpg.json", "IMG_1.jpg"));
        assert!(fits("IMG_1.jpg.supplemental-metadata.json", "IMG_1.jpg"));
        assert!(fits("PXL_20240311_183022711.jpg.supplemental-metada.json", "PXL_20240311_183022711.jpg"));
        assert!(fits("IMG_1.jpg.supplemental-metadata(2).json", "IMG_1(2).jpg"));
        assert!(fits("IMG_1.jpg(2).json", "IMG_1(2).jpg"));
        assert!(!fits("IMG_1.jpg.supplemental-metadata.json", "IMG_1(2).jpg"));
        assert!(!fits("IMG_1.jpg.supplemental-metadata(2).json", "IMG_1.jpg"));
        assert!(!fits("IMG_1.jpg.json", "IMG_10.jpg"));
        assert!(!fits("IMG_1.json", "IMG_1.jpg"));
        // So long that not even the name fits.
        let long = "Screenshot_20240311-183022_A_very_long_name_of_an_app.jpg";
        assert!(fits(&format!("{}.json", &long[..46]), long));
        assert!(!fits("Screenshot_20240311.json", long));
    }

    #[test]
    fn edited_photos_have_an_original() {
        assert_eq!(original_of("IMG_1-edited.jpg").as_deref(), Some("IMG_1.jpg"));
        assert_eq!(original_of("IMG_1-redigert(1).jpg").as_deref(), Some("IMG_1(1).jpg"));
        assert_eq!(original_of("2024-05-01.jpg"), None);
    }
}
