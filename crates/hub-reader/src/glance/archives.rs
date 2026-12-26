//! Archives: what is in them, without unpacking them.

use std::io::{self, BufReader, Cursor, Read, SeekFrom};

use zip::ZipArchive;

use super::{Glance, MOST_ENTRIES, Source, look};

/// Of something that is packed as a whole, so much is unpacked.
const MOST_UNPACKED: u64 = 8 << 20;
/// Something packed in something packed in something packed is a trap.
const DEEPEST: usize = 2;

pub fn zip(name: &str, source: &mut dyn Source) -> Option<Glance> {
    let mut archive = ZipArchive::new(source).ok()?;
    let mut entries = Vec::new();
    let mut size = 0;
    for index in 0..archive.len().min(MOST_ENTRIES) {
        let Ok(entry) = archive.by_index_raw(index) else { continue };
        size += entry.size();
        if !entry.is_dir() {
            entries.push(entry.name().map(|name| name.into_owned()).unwrap_or_default());
        }
    }
    let kind = match name.rsplit_once('.').map(|(_, ending)| ending.to_lowercase()).as_deref() {
        Some("apk" | "aab") => "Android app",
        Some("jar") => "Java program",
        Some("kmz") => "Map (KMZ)",
        Some("numbers") => "Workbook (Apple Numbers)",
        Some("pages") => "Document (Apple Pages)",
        Some("key") => "Presentation (Apple Keynote)",
        _ => "ZIP archive",
    };
    Some(packed(kind, archive.len(), Some(size), entries))
}

fn packed(kind: &str, count: usize, size: Option<u64>, names: Vec<String>) -> Glance {
    let mut facts = vec![("Files", count.to_string())];
    facts.extend(size.map(|size| ("Unpacked", size_of(size))));
    Glance { kind: kind.into(), facts, others: names, ..Glance::default() }
}

fn size_of(bytes: u64) -> String {
    match bytes {
        0..1_000 => format!("{bytes} bytes"),
        1_000..1_000_000 => format!("{} kB", bytes / 1_000),
        1_000_000..1_000_000_000 => format!("{:.1} MB", bytes as f64 / 1e6),
        _ => format!("{:.1} GB", bytes as f64 / 1e9),
    }
}

pub fn seven(source: &mut dyn Source) -> Option<Glance> {
    source.seek(SeekFrom::Start(0)).ok()?;
    let archive = sevenz_rust2::Archive::read(&mut &mut *source, &sevenz_rust2::Password::empty()).ok()?;
    let files: Vec<_> = archive.files.iter().filter(|file| !file.is_directory()).collect();
    let size = files.iter().map(|file| file.size()).sum();
    let names = files.iter().take(MOST_ENTRIES).map(|file| file.name().to_owned()).collect();
    Some(packed("7-Zip archive", files.len(), Some(size), names))
}

pub fn tar(source: &mut dyn Source) -> Option<Glance> {
    source.seek(SeekFrom::Start(0)).ok()?;
    let mut archive = ::tar::Archive::new(source);
    let (names, size, is_whole) = entries(archive.entries_with_seek().ok()?);
    Some(all_of("TAR archive", names, size, is_whole))
}

/// The files in an archive that has no list of them, as far as it was read.
fn entries<R: Read>(entries: ::tar::Entries<'_, R>) -> (Vec<String>, u64, bool) {
    let (mut names, mut size) = (Vec::new(), 0);
    for entry in entries {
        let Ok(entry) = entry else { return (names, size, false) };
        if names.len() >= MOST_ENTRIES {
            return (names, size, false);
        }
        if entry.header().entry_type().is_file() {
            size += entry.size();
            names.push(String::from_utf8_lossy(&entry.path_bytes()).into_owned());
        }
    }
    (names, size, true)
}

fn all_of(kind: &str, names: Vec<String>, size: u64, is_whole: bool) -> Glance {
    let count = names.len();
    let mut glance = packed(kind, count, is_whole.then_some(size), names);
    if !is_whole {
        glance.facts = vec![("Files", format!("more than {count}"))];
    }
    glance
}

/// A file that was packed on its own, or an archive that was.
pub fn gzip(name: &str, source: &mut dyn Source, depth: usize) -> Option<Glance> {
    if depth >= DEEPEST {
        return None;
    }
    source.seek(SeekFrom::Start(0)).ok()?;
    let mut bytes = Vec::new();
    let mut unpacked = flate2::read::MultiGzDecoder::new(BufReader::new(source)).take(MOST_UNPACKED);
    // What was unpacked before the damage or the end of what may be read is good.
    let _: io::Result<usize> = unpacked.read_to_end(&mut bytes);
    if bytes.is_empty() {
        return None;
    }
    let is_cut = bytes.len() as u64 == MOST_UNPACKED;
    if bytes.get(257..262) == Some(b"ustar") {
        let (names, size, is_whole) = entries(::tar::Archive::new(&bytes[..]).entries().ok()?);
        return Some(all_of("Packed TAR archive", names, size, is_whole && !is_cut));
    }
    let inner = name.strip_suffix(".gz").unwrap_or(name);
    let mut glance = look(inner, "", &mut Cursor::new(bytes), depth + 1).ok()?;
    if is_cut {
        // Whatever was counted is only the part that was unpacked.
        for table in &mut glance.tables {
            table.count = Default::default();
            table.last.clear();
        }
        glance.facts.retain(|(name, _)| *name != "Lines");
    }
    glance.kind += ", packed with gzip";
    Some(glance)
}
