//! Reading and changing files in one folder.

use std::{collections::BTreeMap, fmt::Write, fs, io, path::Path, sync::Mutex};

use grep_matcher::LineTerminator;
use grep_regex::{RegexMatcher, RegexMatcherBuilder};
use grep_searcher::{BinaryDetection, Searcher, SearcherBuilder, Sink, SinkContext, SinkMatch};
use hub_client::protocol::ai::{
    computer::{Edit, FileAt, FindIn, FolderAt, NewFile},
    computers::{ComputerResult, Step},
};
use ignore::{
    WalkBuilder, WalkState,
    overrides::{Override, OverrideBuilder},
};
use uuid::Uuid;

use crate::{
    LONGEST_OUTPUT, Outcome,
    desk::Desk,
    diff::{self, Hunk},
    edit::apply,
    folder::rules_in,
    history::History,
    lock, pictures,
    place::{inside, name, to_change, walk},
    said,
};

const MOST_FILES: usize = 600;
/// Of each file when there are many finds, so that a single one does not hide all the others.
const FEW_FINDS: usize = 30;
/// Up to this many characters, all finds are shown.
const ALL_FINDS: usize = 12_000;
const LONGEST_LINE: usize = 600;
const LONGEST_FIND: usize = 300;
const LARGEST_FILE: u64 = 20 * 1024 * 1024;

/// Where a call works, and what belongs to its conversation.
pub struct Place<'a> {
    pub folder: &'a Path,
    pub desk: &'a Desk,
    pub history: Option<&'a History>,
    pub step: Step,
    /// The answer that the call belongs to.
    pub answer: Uuid,
}

fn only(place: &Path, files: &str) -> Result<Override, String> {
    let files = files.trim_start_matches("./");
    let mut only = OverrideBuilder::new(place);
    only.add(files).map_err(|error| error.to_string())?;
    only.build().map_err(|error| error.to_string())
}

fn chosen_files(files: &Option<String>) -> Option<&str> {
    files.as_deref().map(str::trim).filter(|files| !files.is_empty())
}

fn size(bytes: u64) -> String {
    match bytes {
        0..1000 => format!("{bytes} bytes"),
        1000..1_000_000 => format!("{} KB", bytes.div_ceil(1000)),
        _ => format!("{:.1} MB", bytes as f64 / 1e6),
    }
}

pub fn list(here: &Place, input: &FolderAt) -> Outcome {
    let (place, root) = (inside(here.folder, &input.path)?, inside(here.folder, "")?);
    if !place.is_dir() {
        return Err(format!("{} isn't a folder", input.path));
    }
    let mut walk = walk(&place);
    let files = chosen_files(&input.files);
    if let Some(files) = files {
        walk.overrides(only(&place, files)?);
    }
    let depth = input.depth.map(|depth| depth.clamp(1, 20)).or(files.is_none().then_some(1));
    let (mut out, mut lines, mut more) = (String::new(), 0, 0);
    for entry in walk.max_depth(depth).build().flatten().skip(1) {
        let about = entry.metadata().ok();
        if files.is_some() && about.as_ref().is_some_and(|about| about.is_dir()) {
            continue;
        }
        if lines == MOST_FILES || out.len() > LONGEST_OUTPUT {
            more += 1;
            continue;
        }
        let name = name(&root, entry.path());
        let _ = match about {
            Some(about) if about.is_file() => writeln!(out, "{name} ({})", size(about.len())),
            Some(about) if about.is_dir() => writeln!(out, "{name}/"),
            _ => writeln!(out, "{name}"),
        };
        lines += 1;
    }
    if more > 0 {
        let _ = writeln!(out, "… and {more} more. Look in a folder, or only for some files");
    }
    said(match (out.trim_end(), files) {
        ("", Some(files)) => format!("No file matches {files}"),
        ("", None) => "The folder is empty".into(),
        (out, _) => out.into(),
    })
}

fn bytes(place: &Path, path: &str) -> Result<Vec<u8>, String> {
    let wrong = |error: io::Error| match error.kind() {
        io::ErrorKind::NotFound => format!("There is no {path}{}", similar(place)),
        _ => format!("{path}: {error}"),
    };
    let about = fs::metadata(place).map_err(wrong)?;
    if about.is_dir() {
        return Err(format!("{path} is a folder"));
    }
    if about.len() > LARGEST_FILE {
        return Err(format!("{path} is too large to read, it has {}", size(about.len())));
    }
    fs::read(place).map_err(wrong)
}

/// Names in the same folder that could have been meant.
fn similar(place: &Path) -> String {
    let (Some(folder), Some(wanted)) = (place.parent(), place.file_stem()) else { return String::new() };
    let wanted = wanted.to_string_lossy().to_lowercase();
    let there = fs::read_dir(folder).into_iter().flatten().flatten();
    let names = there.map(|entry| entry.file_name().to_string_lossy().into_owned()).filter(|name| {
        let name = name.to_lowercase();
        let stem = name.split('.').next().unwrap_or_default();
        !stem.is_empty() && (stem.contains(&wanted) || wanted.contains(stem))
    });
    match names.take(5).collect::<Vec<_>>() {
        names if names.is_empty() => String::new(),
        names => format!(". The same folder has {}", names.join(", ")),
    }
}

fn is_text(bytes: &[u8]) -> bool {
    !bytes.iter().take(8000).any(|byte| *byte == 0)
}

pub fn short(line: &str) -> String {
    cut(line, LONGEST_LINE)
}

pub fn cut(line: &str, longest: usize) -> String {
    match line.char_indices().nth(longest) {
        Some((end, _)) => format!("{}…", &line[..end]),
        None => line.into(),
    }
}

pub fn read(here: &Place, input: &FileAt) -> Outcome {
    let place = inside(here.folder, &input.path)?;
    let bytes = bytes(&place, &input.path)?;
    if let Some(picture) = pictures::read(&bytes) {
        let (picture, width, height) = picture?;
        let output = format!("{} is a picture of {width} × {height} pixels, see below", input.path);
        return Ok(ComputerResult { output, pictures: vec![picture], ..Default::default() });
    }
    if !is_text(&bytes) {
        return Err(format!("{} isn't a text file. It has {}", input.path, size(bytes.len() as u64)));
    }
    // Files that are not UTF-8 are readable at least, but writing them back would break them, see `edit`.
    let text = String::from_utf8_lossy(&bytes);
    here.desk.has_read(&place, here.answer, &text);
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);

    let from = input.from_line.unwrap_or(1).max(1);
    let all = text.lines().count();
    if all == 0 {
        return said("The file is empty");
    }
    let mut out = String::new();
    let mut last = from - 1;
    for (number, line) in text.lines().enumerate().skip(from - 1).take(input.lines.unwrap_or(usize::MAX).max(1)) {
        let line = short(line);
        if out.len() + line.len() > LONGEST_OUTPUT {
            break;
        }
        let _ = writeln!(out, "{}\t{line}", number + 1);
        last = number + 1;
    }
    if last < from {
        return Err(format!("The file only has {all} lines"));
    }
    if last < all {
        let _ = writeln!(out, "[{} more lines. Continue with from_line {}]", all - last, last + 1);
    }
    out.push_str(&rules_on_the_way(here, &place));
    said(out.trim_end())
}

/// What the project wants for this part of it. The rules of the folder itself are known from the beginning.
fn rules_on_the_way(here: &Place, place: &Path) -> String {
    let Ok(root) = inside(here.folder, "") else { return String::new() };
    let mut out = String::new();
    for folder in place.ancestors().skip(1).take_while(|folder| *folder != root) {
        let Some((file, text)) = rules_in(folder) else { continue };
        if here.desk.is_news(&file) && file != place {
            let (file, folder) = (name(&root, &file), name(&root, folder));
            let _ = write!(out, "\n[Rules for everything in {folder}, from {file}:]\n{text}\n");
        }
    }
    out
}

/// What was found in one file.
#[derive(Default)]
struct Finds {
    lines: String,
    /// Where the first few of them end.
    few: Option<usize>,
    shown: usize,
    count: usize,
    /// Lines around the finds, which are not next to each other.
    gap: bool,
}

struct Collect<'a> {
    finds: &'a mut Finds,
    only_count: bool,
}

impl Collect<'_> {
    fn line(&mut self, number: Option<u64>, sign: char, line: &[u8]) {
        if std::mem::take(&mut self.finds.gap) {
            self.finds.lines.push_str("--\n");
        }
        for (at, line) in String::from_utf8_lossy(line).lines().enumerate() {
            let number = number.unwrap_or_default() as usize + at;
            let _ = writeln!(self.finds.lines, "{number}{sign} {}", cut(line, LONGEST_FIND));
        }
    }
}

impl Sink for Collect<'_> {
    type Error = io::Error;

    fn matched(&mut self, _: &Searcher, found: &SinkMatch<'_>) -> Result<bool, io::Error> {
        self.finds.count += 1;
        if !self.only_count && self.finds.lines.len() <= ALL_FINDS {
            if self.finds.shown == FEW_FINDS {
                self.finds.few = Some(self.finds.lines.len());
            }
            self.finds.shown += 1;
            self.line(found.line_number(), ':', found.bytes());
        }
        Ok(true)
    }

    fn context(&mut self, _: &Searcher, around: &SinkContext<'_>) -> Result<bool, io::Error> {
        if !self.only_count && self.finds.shown == self.finds.count {
            self.line(around.line_number(), '-', around.bytes());
        }
        Ok(true)
    }

    fn context_break(&mut self, _: &Searcher) -> Result<bool, io::Error> {
        self.finds.gap = self.finds.shown > 0;
        Ok(true)
    }
}

/// Also returns whether it goes over several lines, and whether it had to be taken as plain text.
fn matcher(pattern: &str) -> Result<(RegexMatcher, bool, bool), String> {
    let several_lines = pattern.contains("\\n") || pattern.contains('\n');
    let mut builder = RegexMatcherBuilder::new();
    builder.multi_line(true).crlf(!several_lines);
    match builder.build(pattern) {
        Ok(matcher) => Ok((matcher, several_lines, false)),
        // A bracket that never closes is usually meant as it is.
        Err(error) => match builder.fixed_strings(true).build(pattern) {
            Ok(matcher) => Ok((matcher, several_lines, true)),
            Err(_) => Err(error.to_string()),
        },
    }
}

pub fn search(here: &Place, input: &FindIn) -> Outcome {
    let (matcher, several_lines, is_plain) = matcher(&input.pattern)?;
    let (place, root) = (inside(here.folder, &input.path)?, inside(here.folder, "")?);
    if !place.exists() {
        return Err(format!("There is no {}", input.path));
    }
    let mut walk: WalkBuilder = walk(&place);
    if let Some(files) = chosen_files(&input.files) {
        walk.overrides(only(if place.is_dir() { &place } else { &root }, files)?);
    }
    let around = input.around.unwrap_or(0).min(20);
    let found = Mutex::new(BTreeMap::new());
    let ending = if several_lines { LineTerminator::byte(b'\n') } else { LineTerminator::crlf() };
    walk.build_parallel().run(|| {
        let mut searcher = SearcherBuilder::new()
            .line_terminator(ending)
            .binary_detection(BinaryDetection::quit(0))
            .before_context(around)
            .after_context(around)
            .multi_line(several_lines)
            .build();
        let (matcher, found, root) = (&matcher, &found, &root);
        Box::new(move |entry| {
            let Ok(entry) = entry else { return WalkState::Continue };
            let small = |entry: &ignore::DirEntry| entry.metadata().is_ok_and(|about| about.len() <= LARGEST_FILE);
            if entry.file_type().is_some_and(|kind| kind.is_file()) && small(&entry) {
                let mut finds = Finds::default();
                let sink = Collect { finds: &mut finds, only_count: input.only_names };
                let _ = searcher.search_path(matcher, entry.path(), sink);
                if finds.count > 0 {
                    lock(found).insert(name(root, entry.path()), finds);
                }
            }
            WalkState::Continue
        })
    });
    let mut found = found.into_inner().unwrap_or_default();
    // Everything if it is not much, so that nobody has to read the files as well. Otherwise a few from each.
    if found.values().map(|finds: &Finds| finds.lines.len()).sum::<usize>() > ALL_FINDS {
        for finds in found.values_mut() {
            if let Some(end) = finds.few {
                finds.lines.truncate(end);
                finds.shown = FEW_FINDS;
            }
        }
    }

    let mut out = String::new();
    if is_plain {
        out.push_str("[This isn't a valid regular expression, so it was searched for as plain text]\n");
    }
    if found.is_empty() {
        out.push_str("No results");
        return said(out);
    }
    let mut left = Vec::new();
    for (name, finds) in &found {
        if out.len() + finds.lines.len() > LONGEST_OUTPUT {
            left.push(format!("{name} ({})", finds.count));
        } else if input.only_names {
            let _ = writeln!(out, "{name} ({})", finds.count);
        } else {
            let _ = write!(out, "{name}\n{}", finds.lines);
            if finds.count > finds.shown {
                let _ = writeln!(out, "… and {} more in this file", finds.count - finds.shown);
            }
            out.push('\n');
        }
    }
    if !left.is_empty() {
        let names = left.iter().take(40).map(String::as_str).collect::<Vec<_>>().join(", ");
        let more = if left.len() > 40 { format!(" and {} more files", left.len() - 40) } else { String::new() };
        let _ = write!(out, "The results from {names}{more} don't fit. Search for something narrower");
    }
    said(out.trim_end())
}

/// Puts the new content in place in one go, so that nothing is ever half written.
pub fn put(place: &Path, path: &str, content: &[u8]) -> Result<(), String> {
    let wrong = |error: io::Error| format!("{path}: {error}");
    let name = place.file_name().ok_or_else(|| format!("{path} isn't a file"))?.to_string_lossy().into_owned();
    if let Some(parent) = place.parent() {
        fs::create_dir_all(parent).map_err(wrong)?;
    }
    let beside = place.with_file_name(format!(".{name}.homehub"));
    fs::write(&beside, content).map_err(wrong)?;
    if let Ok(about) = fs::metadata(place) {
        let _ = fs::set_permissions(&beside, about.permissions());
    }
    fs::rename(&beside, place).map_err(|error| {
        let _ = fs::remove_file(&beside);
        wrong(error)
    })
}

/// Writes it, and remembers how it was before.
fn replace(here: &Place, place: &Path, old: Option<&[u8]>, new: &str, change: Option<Hunk>, output: String) -> Outcome {
    let path = name(&inside(here.folder, "")?, place);
    put(place, &path, new.as_bytes())?;
    here.desk.has_changed(place, here.answer, old.and_then(|old| str::from_utf8(old).ok()), new, change);
    if let Some(history) = here.history {
        history.keep(&here.step, here.folder, &path, old, Some(new.as_bytes()));
    }
    let changes = vec![diff::change(path, old, Some(new.as_bytes()))];
    Ok(ComputerResult { output, changes, ..Default::default() })
}

/// `done` says what happened to the file.
fn written(input: &NewFile, done: &str) -> String {
    let last = input.text.lines().enumerate().last();
    match last.filter(|_| input.unfinished) {
        Some((at, line)) => format!(
            "{done}, but only up to line {0}, because your answer became too long there. This is the last line:\n\
             {0}\t{line}\nWrite the rest with edit_file, not all of it in one answer: replace this line with itself and \
             what comes after it.",
            at + 1
        ),
        None => done.into(),
    }
}

pub fn write(here: &Place, input: &NewFile) -> Outcome {
    let place = to_change(here.folder, &input.path)?;
    let old = place.exists().then(|| bytes(&place, &input.path)).transpose()?;
    let Some(old) = old.as_ref().filter(|old| !old.is_empty()) else {
        return replace(here, &place, old.as_deref(), &input.text, None, written(input, "File created"));
    };
    let now = String::from_utf8_lossy(old);
    let now = now.strip_prefix('\u{feff}').unwrap_or(&now);
    match here.desk.newest(&place) {
        Some(seen) if *seen == *now => {}
        Some(_) => return Err(format!("{} has changed since you read it. Read it again first", input.path)),
        None => {
            let what = if is_text(old) { format!("{} lines", now.lines().count()) } else { size(old.len() as u64) };
            let path = &input.path;
            return Err(format!("There is already a {path} with {what} that you have not read. Read it first"));
        }
    }
    // The AI does not see how lines end on Windows.
    let windows = now.contains("\r\n") && !input.text.contains("\r\n");
    let new = if windows { input.text.replace('\n', "\r\n") } else { input.text.clone() };
    replace(here, &place, Some(old), &new, None, written(input, "File replaced"))
}

pub fn edit(here: &Place, input: &Edit) -> Outcome {
    let place = to_change(here.folder, &input.path)?;
    let old = bytes(&place, &input.path)?;
    let text = str::from_utf8(&old).map_err(|_| format!("{} isn't a UTF-8 text file", input.path))?;
    match apply(text, &here.desk.seen(&place, here.answer, text), input) {
        Ok(edited) => replace(here, &place, Some(&old), &edited.text, Some(edited.change), edited.summary),
        Err(problem) => {
            // It has just seen how it is now.
            here.desk.has_read(&place, here.answer, text);
            Err(problem)
        }
    }
}
