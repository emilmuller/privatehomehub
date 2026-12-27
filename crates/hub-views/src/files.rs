//! Files and folders: where they are, what kind of thing each one is, what can be done with it, and changing a text.

pub mod deeds;
pub mod merge;
pub mod order;
pub mod organized;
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

#[cfg(test)]
pub(crate) mod tests {
    use hub_protocol::Audience;
    use uuid::Uuid;

    use super::*;

    pub fn file(name: &str, kind: FileKind) -> File {
        File {
            id: Uuid::new_v4(),
            home: None,
            space: Audience::Home,
            parent: None,
            kind,
            name: name.into(),
            mime: String::new(),
            size: 0,
            width: None,
            height: None,
            seconds: None,
            taken_at: Timestamp::UNIX_EPOCH,
            place: None,
            location: String::new(),
            has_preview: false,
            glimpse: None,
            inside: None,
            keep_out_of_photos: false,
            moves: false,
            motion: None,
            within: None,
            about: String::new(),
            unsorted: false,
            uploaded_by: Uuid::nil(),
            added_at: Timestamp::UNIX_EPOCH,
            trashed_at: None,
            became: None,
        }
    }

    #[test]
    fn some_files_are_named_and_many_are_counted() {
        let letter = file("letter.pdf", FileKind::File);
        assert_eq!(named(&[letter.clone()]), "“letter.pdf”");
        assert_eq!(named(&[letter.clone(), letter]), "2 items");
    }
}
