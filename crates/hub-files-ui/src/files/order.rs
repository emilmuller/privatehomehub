//! What kind of thing a file is, and in which order files stand.

use hub_client::protocol::{File, FileKind};
use serde::{Deserialize, Serialize};

/// What people sort by, and what the columns of the list say.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Column {
    Name,
    /// The folder it is in.
    Folder,
    Added,
    Kind,
    Size,
}

/// A part of a name. Numbers count as numbers, so that 9 comes before 10.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Part {
    /// Without zeros in front, so a longer one is larger.
    Number(usize, String),
    Words(String),
}

/// To sort names the way people do.
pub fn natural(name: &str) -> Vec<Part> {
    let name = name.to_lowercase();
    let letters: Vec<char> = name.chars().collect();
    let parts = letters.chunk_by(|a, b| a.is_ascii_digit() == b.is_ascii_digit());
    let part = |part: &[char]| {
        let text: String = part.iter().collect();
        if !part[0].is_ascii_digit() {
            return Part::Words(text);
        }
        let number = text.trim_start_matches('0');
        Part::Number(number.len(), number.to_owned())
    };
    parts.map(part).collect()
}

/// Folders first, whichever way the rest goes.
pub fn sort(files: &mut [File], by: Column, down: bool) {
    match by {
        // What is in one folder is told apart by its name.
        Column::Name | Column::Folder => files.sort_by_cached_key(|file| natural(&file.name)),
        Column::Added => files.sort_by_key(|file| file.trashed_at.unwrap_or(file.added_at)),
        Column::Kind => files.sort_by_cached_key(|file| (kind(file), natural(&file.name))),
        Column::Size => files.sort_by_key(|file| file.inside.unwrap_or(file.size)),
    }
    if down {
        files.reverse();
    }
    files.sort_by_key(|file| file.kind != FileKind::Folder);
}

/// What it is, in words.
pub fn kind(file: &File) -> String {
    match file.kind {
        FileKind::Folder => return "Folder".into(),
        FileKind::Photo => return "Photo".into(),
        FileKind::Video => return "Video".into(),
        FileKind::File | FileKind::Part | FileKind::Enclosed => {}
    }
    let ending = file.name.rsplit_once('.').map_or("", |(name, ending)| if name.is_empty() { "" } else { ending });
    let known = match ending.to_lowercase().as_str() {
        "pdf" => "PDF document",
        "doc" | "docx" | "odt" | "rtf" | "pages" => "Document",
        "txt" | "md" | "log" => "Text",
        "xls" | "xlsx" | "ods" | "csv" | "numbers" => "Spreadsheet",
        "ppt" | "pptx" | "odp" | "key" => "Presentation",
        "mp3" | "wav" | "flac" | "m4a" | "ogg" | "opus" | "aac" => "Sound",
        "zip" | "7z" | "rar" | "gz" | "tar" | "zst" | "xz" => "Archive",
        "jpg" | "jpeg" | "png" | "gif" | "webp" | "heic" | "svg" | "psd" | "tif" | "tiff" => "Picture",
        "mp4" | "mov" | "mkv" | "webm" | "avi" => "Video",
        "ics" => "Calendar",
        "vcf" => "Contact",
        "epub" | "mobi" => "Book",
        "html" | "htm" => "Web page",
        "exe" | "msi" | "dmg" | "appimage" | "deb" | "apk" => "Program",
        ending if (1..=5).contains(&ending.len()) => return format!("{} file", ending.to_uppercase()),
        _ => "File",
    };
    known.into()
}

/// Whether the first lines of it can be shown as they are.
pub fn is_text(file: &File) -> bool {
    const TEXTS: [&str; 17] = [
        "txt", "md", "log", "csv", "json", "xml", "yaml", "yml", "toml", "ini", "html", "css", "js", "ts", "rs", "py",
        "sh",
    ];
    let ending = file.name.rsplit_once('.').map_or("", |(_, ending)| ending);
    file.kind == FileKind::File
        && (file.mime.starts_with("text/") || TEXTS.iter().any(|text| ending.eq_ignore_ascii_case(text)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_in_names_count() {
        let mut names = ["Page 10", "page 9", "Page 010 b", "10", "9a", "Älter", "alt", "99999999999999999999999999 x"];
        names.sort_by_cached_key(|name| natural(name));
        let sorted = ["9a", "10", "99999999999999999999999999 x", "alt", "page 9", "Page 10", "Page 010 b", "Älter"];
        assert_eq!(names, sorted);
    }
}
