//! What a file is about, from a small part of it.
//!
//! Nobody has to read a table with a million rows to know what is in it: its columns, a few rows and how many there are
//! say it. The same is true for a database, an archive or a recording. So this reads a few megabytes at most, wherever
//! they are in the file, and it takes as long for a file of a hundred gigabytes as for a small one.
//!
//! What a file is comes from its content. Names are often wrong, and files that a program made may have no ending.

mod archives;
mod documents;
mod lines;
mod parquets;
mod sounds;
mod spss;
mod sqlite;
mod stata;
mod table;
mod workbook;

use std::io::{self, Read, Seek, SeekFrom};

use file_format::FileFormat;

pub use table::{Column, Count, Table};

use crate::{Kind, plain};

/// As much of a file is read at most, all parts together.
const MOST_READ: u64 = 64 << 20;
/// Enough to see what something is.
const START: u64 = 256 << 10;
/// Characters of a document that show what it is about.
const BEGINNING: usize = 4_000;
/// Entries of an archive that somebody could want to see.
const MOST_ENTRIES: usize = 2_000;

/// What a file is about.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Glance {
    /// What kind of file it is, such as "Stata data".
    pub kind: String,
    /// What it says about itself, such as its title or when it was saved.
    pub facts: Vec<(&'static str, String)>,
    pub tables: Vec<Table>,
    /// What else is in it by name, such as sheets for which there was no room.
    pub others: Vec<String>,
    /// How the text in it begins, or words that are somewhere in it.
    pub text: String,
}

/// Something of which a part can be read, wherever it is.
pub trait Source: Read + Seek + Send + Sync {}

impl<T: Read + Seek + Send + Sync> Source for T {}

/// Looks at a file. Takes from milliseconds to a few seconds, and only fails if the file can't be read at all: whatever
/// is damaged or unknown is described as far as possible.
pub fn glance(name: &str, mime: &str, source: impl Source) -> io::Result<Glance> {
    let mut source = Careful { source, left: MOST_READ, trouble: None };
    let glance = look(name, mime, &mut source, 0);
    match source.trouble {
        Some(trouble) => Err(trouble),
        None => glance,
    }
}

/// Reads no more than it should, and knows a disk that fails from a file that is damaged.
struct Careful<S> {
    source: S,
    left: u64,
    trouble: Option<io::Error>,
}

impl<S: Read> Read for Careful<S> {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        if self.left == 0 {
            return Err(io::ErrorKind::QuotaExceeded.into());
        }
        let most = into.len().min(self.left as usize);
        match self.source.read(&mut into[..most]) {
            Ok(count) => {
                self.left -= count as u64;
                Ok(count)
            }
            Err(error) => {
                let kind = error.kind();
                self.trouble = Some(error);
                Err(kind.into())
            }
        }
    }
}

impl<S: Seek> Seek for Careful<S> {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.source.seek(to)
    }
}

/// `depth` is how many packages it is in.
fn look(name: &str, mime: &str, mut source: &mut dyn Source, depth: usize) -> io::Result<Glance> {
    let len = source.seek(SeekFrom::End(0))?;
    if len == 0 {
        return Ok(Glance { kind: "Empty file".into(), ..Glance::default() });
    }
    let start = piece(source, 0, START)?;
    let ending = name.rsplit_once('.').map(|(_, ending)| ending.to_lowercase()).unwrap_or_default();
    let format = FileFormat::from_bytes(&start);
    let seen = match &start[..] {
        [b'P', b'K', 3 | 5, ..] => {
            workbook::new(source).or_else(|| documents::new(name, mime, source)).or_else(|| archives::zip(name, source))
        }
        [0xd0, 0xcf, 0x11, 0xe0, ..] => workbook::old(source, len),
        [0x1f, 0x8b, ..] => archives::gzip(name, source, depth),
        [b'7', b'z', 0xbc, 0xaf, ..] => archives::seven(source),
        [b'$', b'F', b'L', b'2' | b'3', ..] => spss::open(source),
        _ if start.starts_with(b"SQLite format 3\0") => sqlite::open(source),
        _ if start.starts_with(b"PAR1") => parquets::open(&mut source),
        _ if start.starts_with(b"<stata_dta>") || ending == "dta" => stata::open(source),
        _ if start.get(257..262) == Some(b"ustar") => archives::tar(source),
        _ if ending == "pdf" || start.starts_with(b"%PDF") => documents::whole(name, "application/pdf", source, len),
        _ if format == FileFormat::Id3v2 => sounds::open("Audio (MP3)".into(), "mp3", source, len),
        _ if let Some(what) = sound_or_film(format) => {
            let kind = format!("{what} ({})", format.short_name().unwrap_or(format.name()));
            sounds::open(kind, &ending, source, len)
        }
        _ => match text_in(&start, len) {
            Some(_) if matches!(Kind::of(name, mime), Some(Kind::Web | Kind::Mail)) => {
                documents::whole(name, mime, source, len)
            }
            Some(text) => lines::open(&ending, &text, source, len),
            None => None,
        },
    };
    Ok(seen.unwrap_or_else(|| unknown(&start)))
}

fn sound_or_film(format: FileFormat) -> Option<&'static str> {
    use file_format::Kind;
    match format.kind() {
        Kind::Audio => Some("Audio"),
        Kind::Video => Some("Video"),
        // Could hold either, and is nearly always a video.
        _ => (format == FileFormat::Mpeg4Part14).then_some("Video"),
    }
}

/// Something that nobody here can open. Its first bytes often say which program made it, and words in it what it is for.
fn unknown(start: &[u8]) -> Glance {
    let format = FileFormat::from_bytes(start);
    let kind = match format {
        FileFormat::ArbitraryBinaryData | FileFormat::PlainText | FileFormat::Empty => "Unknown kind of file".into(),
        format => format.name().to_owned(),
    };
    Glance { kind, text: words_in(start), ..Glance::default() }
}

impl Glance {
    /// Whether it says more than what kind of file it is.
    pub fn is_known(&self) -> bool {
        !self.facts.is_empty() || !self.tables.is_empty() || !self.others.is_empty()
    }

    /// All of it in about as many characters, in a form that people and models can read.
    pub fn show(&self, room: usize) -> String {
        let mut text = self.kind.clone();
        for (name, value) in &self.facts {
            text += &format!("\n{name}: {}", shortened(value, 300));
        }
        text.push('\n');
        let left = |text: &str| room.saturating_sub(text.chars().count());
        for (number, table) in self.tables.iter().enumerate() {
            // Whatever one of them leaves is for the others.
            let share = left(&text) / (self.tables.len() - number);
            text.push('\n');
            text += &table.show(share);
        }
        if !self.others.is_empty() {
            text += &format!("\n{}\n", listed(&self.others, "\n", left(&text)));
        }
        if !self.text.is_empty() && left(&text) > 40 {
            text += &format!("\n{}\n", shortened(&self.text, left(&text)));
        }
        text
    }
}

/// As many as there is room for, and how many more there are.
fn listed(all: &[String], between: &str, room: usize) -> String {
    let mut text = String::new();
    for (index, one) in all.iter().enumerate() {
        if index > 0 && text.chars().count() + one.chars().count() > room {
            return format!("{text}{between}and {} more", all.len() - index);
        }
        if index > 0 {
            text += between;
        }
        text += &shortened(one, 200);
    }
    text
}

/// On one line if it was on one.
fn shortened(text: &str, most: usize) -> String {
    match text.char_indices().nth(most) {
        Some((end, _)) => format!("{}…", text[..end].trim_end()),
        None => text.into(),
    }
}

/// The day so many days after the first one of a year, as most of the world sorts them.
fn date_after(year: i64, days: i64) -> Option<String> {
    // Counted from March, so that the day that only some years have comes last. See "chrono-compatible low-level date
    // algorithms" by Howard Hinnant.
    let before = |year: i64| {
        (year - 1) * 365 + (year - 1).div_euclid(4) - (year - 1).div_euclid(100) + (year - 1).div_euclid(400)
    };
    let days = before(year).checked_add(days)?.checked_add(306)?;
    let era = days.div_euclid(146_097);
    let day = days.rem_euclid(146_097);
    let year = (day - day / 1_460 + day / 36_524 - day / 146_096) / 365;
    let rest = day - (365 * year + year / 4 - year / 100);
    let month = (5 * rest + 2) / 153;
    let day = rest - (153 * month + 2) / 5 + 1;
    let month = if month < 10 { month + 3 } else { month - 9 };
    let year = year + era * 400 + i64::from(month <= 2);
    (0..10_000).contains(&year).then(|| format!("{year}-{month:02}-{day:02}"))
}

/// Some of a file.
fn piece(source: &mut (impl Source + ?Sized), from: u64, len: u64) -> io::Result<Vec<u8>> {
    source.seek(SeekFrom::Start(from))?;
    let mut bytes = Vec::new();
    source.take(len).read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// The beginning of a file as text, if that is what it is.
fn text_in(start: &[u8], len: u64) -> Option<String> {
    if start.starts_with(&[0xff, 0xfe]) || start.starts_with(&[0xfe, 0xff]) {
        return Some(plain(start));
    }
    // The last letter may be cut in two.
    let is_cut = start.len() as u64 > len.min(START) - 1 && (start.len() as u64) < len;
    let known = match str::from_utf8(start) {
        Err(error) if is_cut && error.error_len().is_none() => &start[..error.valid_up_to()],
        _ => start,
    };
    let odd = known.iter().filter(|&&byte| byte < 32 && !matches!(byte, b'\t' | b'\n' | b'\r' | 12 | 27)).count();
    // Whatever uses all kinds of bytes equally is no text of any country.
    let high = known.iter().filter(|&&byte| byte >= 0x80).count();
    let is_text = odd == 0 && (str::from_utf8(known).is_ok() || high * 3 < known.len());
    is_text.then(|| plain(known))
}

/// Words that lie around in something that is no text.
fn words_in(bytes: &[u8]) -> String {
    const SHORTEST: usize = 6;
    const MOST: usize = 40;
    let mut words: Vec<String> = Vec::new();
    let mut add = |run: &str| {
        let run = run.trim();
        // Numbers of a program that happen to be letters look like "=8zQkCw!".
        let same = |a: &u8, b: &u8| {
            [a, b].iter().all(|c| matches!(c, b'a'..=b'z' | b' ')) || a.is_ascii_uppercase() && b.is_ascii_uppercase()
        };
        let is_word = run.as_bytes().chunk_by(same).any(|part| part.len() >= SHORTEST);
        if is_word && !words.iter().any(|word| word == run) {
            words.push(shortened(run, 120));
        }
    };
    // Written with one byte or two for each letter.
    let mut run = String::new();
    for wide in [false, true] {
        let mut letters: Box<dyn Iterator<Item = char>> = match wide {
            false => Box::new(bytes.iter().map(|&byte| char::from(byte)).map(|c| if c.is_ascii() { c } else { '\0' })),
            true => Box::new(bytes.chunks(2).map(|pair| match pair {
                [low, 0] => char::from(*low),
                _ => '\0',
            })),
        };
        for letter in letters.by_ref().chain(['\0']) {
            if letter.is_ascii_graphic() || letter == ' ' {
                run.push(letter);
                continue;
            }
            add(&run);
            run.clear();
        }
    }
    words.truncate(MOST);
    words.join("\n")
}

#[cfg(test)]
mod tests;
