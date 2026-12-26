//! Files and folders: where they are, what kind of thing each one is, and changing a text.

pub mod merge;
pub mod order;
pub mod places;
pub mod text;

use hub_protocol::{File, FileKind};
use hub_words::{many, size};
use jiff::Timestamp;

/// What people look for by date: when it was last changed, or for photos when they came.
pub fn date_of(file: &File) -> Timestamp {
    match file.kind {
        FileKind::File | FileKind::Part | FileKind::Enclosed => file.taken_at,
        FileKind::Folder | FileKind::Photo | FileKind::Video => file.added_at,
    }
}

pub fn things(count: usize) -> String {
    if count == 0 { "Empty".into() } else { many(count, "item", "items") }
}

/// The start of a sentence about some files.
pub fn named(files: &[File]) -> String {
    match files {
        [file] => format!("“{}”", file.name),
        files => things(files.len()),
    }
}

/// How large it is, and for a picture also in pixels.
pub fn size_of(file: &File) -> String {
    let bytes = size(file.size as i64);
    match (file.width, file.height) {
        (Some(width), Some(height)) => format!("{width} × {height}, {bytes}"),
        _ => bytes,
    }
}
