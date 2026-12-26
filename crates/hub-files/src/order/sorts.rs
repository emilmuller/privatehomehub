//! Which photos are not really photos: people take pictures of their screens and of papers, and do not want to find them
//! between those of their children.

use std::collections::HashMap;

use hub_protocol::PhotoSort;
use hub_vision::Vector;

/// What people want to look at.
const PHOTOS: [&str; 12] = [
    "a photo of a landscape",
    "a photo of people having a good time",
    "a photo of a child",
    "a photo of an animal",
    "a photo of flowers and plants",
    "a photo of a city or a building",
    "a photo of food on a table",
    "a photo of a party or a holiday",
    "a photo of a car",
    "a photo of a room",
    "a photo of a thing",
    "a photo of sports",
];
const SCREENS: [&str; 3] =
    ["a screenshot of a phone or a computer", "a screenshot of an app", "a screenshot of a website"];
const PAPERS: [&str; 4] = [
    "a photo of a document with text",
    "a photo of a receipt",
    "a scan of a letter",
    "a whiteboard or a page with notes",
];
/// These have words on them too, but belong to a trip or a day.
const WORDS: [&str; 3] = ["a photo of a road sign", "a photo of a menu", "a photo of a book cover"];

/// So much closer to a screen or a paper than to anything else. Finds more than eight of ten, and takes one of three hundred
/// other photos for one of them.
const CLEARLY: f32 = 0.012;
/// What is this close to that line on either side could be the other thing. The AI has a look at it.
const DOUBTFUL: std::ops::Range<f32> = -0.01..0.02;
/// A photo that is so close to one that a person sorted is the same kind of thing.
const LIKE_TAUGHT: f32 = 0.9;

pub fn texts() -> impl Iterator<Item = &'static str> {
    PHOTOS.into_iter().chain(SCREENS).chain(PAPERS).chain(WORDS)
}

pub fn name(sort: PhotoSort) -> &'static str {
    match sort {
        PhotoSort::Screenshot => "screenshot",
        PhotoSort::Paper => "paper",
    }
}

pub fn from_name(text: &str) -> Option<PhotoSort> {
    [PhotoSort::Screenshot, PhotoSort::Paper].into_iter().find(|sort| name(*sort) == text)
}

/// What it is, and whether that is certain. `taught` are photos that people sorted by hand.
pub fn of(
    file_name: &str,
    vector: &Vector,
    notions: &HashMap<String, Vector>,
    taught: &[(Option<PhotoSort>, Vector)],
) -> (Option<PhotoSort>, bool) {
    let closest = taught.iter().map(|(sort, other)| (sort, other.similarity(vector)));
    let closest = closest.max_by(|a, b| a.1.total_cmp(&b.1)).filter(|(_, similarity)| *similarity >= LIKE_TAUGHT);
    if let Some((sort, _)) = closest {
        return (*sort, true);
    }
    if is_named_screenshot(file_name) {
        return (Some(PhotoSort::Screenshot), true);
    }
    let likeness = |texts: &[&str]| {
        let known = texts.iter().filter_map(|text| notions.get(*text));
        known.map(|text| vector.similarity(text)).fold(f32::NEG_INFINITY, f32::max)
    };
    let [photo, screen, paper, words] = [likeness(&PHOTOS), likeness(&SCREENS), likeness(&PAPERS), likeness(&WORDS)];
    let clearly = screen.max(paper) - photo.max(words) - CLEARLY;
    let sort = match clearly > 0. {
        true if screen >= paper => Some(PhotoSort::Screenshot),
        true => Some(PhotoSort::Paper),
        false => None,
    };
    (sort, !DOUBTFUL.contains(&clearly))
}

/// Computers and phones say so in the name.
pub fn is_named_screenshot(name: &str) -> bool {
    const NAMES: [&str; 8] = [
        "screenshot",
        "screen shot",
        "screen_shot",
        "skjermbilde",
        "skærmbillede",
        "skärmbild",
        "bildschirmfoto",
        "schermafbeelding",
    ];
    let name = name.to_lowercase();
    NAMES.iter().any(|word| name.starts_with(word))
}
