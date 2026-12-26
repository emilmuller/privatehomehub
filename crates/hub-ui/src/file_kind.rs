//! What the name of a file says about what is in it.

use hub_words::is_text;
use mime_guess::mime;

/// An ending that every computer knows, for files much like those with this one.
pub(crate) fn well_known(ending: &str) -> Option<&'static str> {
    if is_text(&format!(".{ending}")) {
        return Some("txt");
    }
    let kind = mime_guess::from_ext(ending).first()?;
    match (kind.type_(), kind.subtype().as_str()) {
        (mime::IMAGE, _) => Some("png"),
        (mime::VIDEO, _) => Some("mp4"),
        (mime::AUDIO, _) => Some("mp3"),
        (mime::TEXT, _) => Some("txt"),
        (_, "gzip" | "x-7z-compressed" | "x-rar-compressed" | "x-tar" | "x-bzip2" | "x-xz" | "zstd") => Some("zip"),
        _ if kind.suffix().is_some_and(|like| like == mime::XML || like == mime::JSON) => Some("txt"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unusual_files_look_like_usual_ones() {
        let known = ["md", "ts", "gpx", "heic", "mkv", "flac", "7z", "blend"].map(well_known);
        let like = [Some("txt"), Some("txt"), Some("txt"), Some("png"), Some("mp4"), Some("mp3"), Some("zip"), None];
        assert_eq!(known, like);
    }
}
