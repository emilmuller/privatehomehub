//! What a command has printed.

use std::{
    borrow::Cow,
    fmt::Write,
    fs::{self, File},
    io::{self, Seek, Write as _},
    path::{Path, PathBuf},
};

use encoding_rs::WINDOWS_1252;
use regex::Regex;

use crate::files::short;

/// Of very long outputs the beginning and the end are kept, because that is where the reasons are. In bytes.
const START: usize = 1024 * 1024;
const END: usize = 2 * 1024 * 1024;
/// How much of it the AI gets at once, in characters.
const SHOWN_START: usize = 8000;
const SHOWN_END: usize = 14_000;
/// How much of it is on disk.
const LARGEST_COPY: usize = 4 * 1024 * 1024;

/// Both outputs in the order in which they came.
#[derive(Default)]
pub struct Printed {
    start: Vec<u8>,
    end: Vec<u8>,
    left_out: usize,
}

impl Printed {
    pub fn add(&mut self, bytes: &[u8]) {
        let room = START.saturating_sub(self.start.len()).min(bytes.len());
        self.start.extend_from_slice(&bytes[..room]);
        self.end.extend_from_slice(&bytes[room..]);
        // Not every time, because moving it is slow.
        if self.end.len() > 2 * END {
            let over = self.end.len() - END;
            self.end.drain(..over);
            self.left_out += over;
        }
    }

    /// How many bytes came.
    pub fn count(&self) -> usize {
        self.start.len() + self.left_out + self.end.len()
    }

    fn text(&self, from: usize) -> String {
        let end = &self.end[from.saturating_sub(self.start.len() + self.left_out).min(self.end.len())..];
        match self.start.get(from..) {
            Some(start) if self.left_out == 0 => readable(&[start, end].concat()),
            Some(start) if !start.is_empty() => {
                format!("{}\n[… {} bytes omitted …]\n{}", readable(start), self.left_out, readable(end))
            }
            _ => readable(end),
        }
    }

    /// What came after so many bytes. The middle is left out when it is long, and how to get it is written there.
    pub fn since(&self, from: usize, number: u32) -> String {
        let text = self.text(from);
        if text.len() <= SHOWN_START + SHOWN_END {
            return text;
        }
        let start = &text[..text.floor_char_boundary(SHOWN_START)];
        let start = &start[..start.rfind('\n').map_or(start.len(), |end| end + 1)];
        let end = &text[text.ceil_char_boundary(text.len() - SHOWN_END)..];
        let end = &end[end.find('\n').map_or(0, |start| start + 1)..];
        let left_out = &text[start.len()..text.len() - end.len()];
        let lines = left_out.lines().count();
        // Counted in everything it has ever printed, the same as in `lines`.
        let line = self.text(0).len() - text.len();
        let line = self.text(0)[..line].lines().count() + start.lines().count() + 1;
        format!(
            "{start}[… {lines} lines omitted. look_at_command shows them with number {number} and from_line {line}, \
             or with find …]\n{end}"
        )
    }

    /// Its lines with their numbers, from one on or only those that fit.
    pub fn lines(&self, from: usize, find: Option<&Regex>) -> String {
        let text = self.text(0);
        let all = text.lines().count();
        let mut out = String::new();
        let wanted = text.lines().enumerate().skip(from.saturating_sub(1));
        for (at, line) in wanted.filter(|(_, line)| find.is_none_or(|find| find.is_match(line))) {
            if out.len() > SHOWN_START + SHOWN_END {
                let _ = writeln!(out, "[There is more. Continue with from_line {}, it has {all} lines]", at + 1);
                break;
            }
            let _ = writeln!(out, "{}\t{}", at + 1, short(line));
        }
        out
    }

    /// The whole lines after so many bytes that fit, and how many bytes there are with the last one of them.
    pub fn new_lines(&self, from: usize, find: &Regex) -> (Vec<String>, usize) {
        let last = |bytes: &[u8]| bytes.iter().rposition(|byte| *byte == b'\n').map(|at| at + 1);
        let in_end = last(&self.end).map(|at| self.start.len() + self.left_out + at);
        let until = in_end.or_else(|| last(&self.start)).unwrap_or(0);
        if until <= from {
            return (Vec::new(), from);
        }
        let text = self.text(from);
        let whole = &text[..text.rfind('\n').map_or(0, |at| at + 1)];
        (whole.lines().filter(|line| find.is_match(line)).map(short).collect(), until)
    }

    /// Only the end, for people who watch.
    pub fn end(&self, longest: usize) -> String {
        // Enough for every sign, and for some colors that go away.
        let text = self.text(self.count().saturating_sub(longest * 5));
        let cut = text.ceil_char_boundary(text.len().saturating_sub(longest));
        let is_whole = cut == 0 || text[..cut].ends_with('\n');
        let end = &text[cut..];
        if is_whole { end.into() } else { end[end.find('\n').map_or(0, |start| start + 1)..].into() }
    }
}

/// The end of it on disk as well, for when this program ends before the command does.
pub struct Copy {
    path: PathBuf,
    file: Option<File>,
    size: usize,
}

impl Copy {
    pub fn new(path: PathBuf) -> Self {
        Self { path, file: None, size: 0 }
    }

    /// `all` is everything until now, with these bytes.
    pub fn add(&mut self, bytes: &[u8], all: &Printed) {
        // Nobody misses it as long as nothing goes wrong, so a full disk is no trouble here.
        if let Err(error) = self.write(bytes, all) {
            tracing::debug!("What a command prints cannot be kept: {error}");
        }
    }

    fn write(&mut self, bytes: &[u8], all: &Printed) -> io::Result<()> {
        let file = match &mut self.file {
            Some(file) => file,
            None => {
                if let Some(folder) = self.path.parent() {
                    fs::create_dir_all(folder)?;
                }
                self.file.insert(File::create(&self.path)?)
            }
        };
        let bytes = if self.size + bytes.len() > LARGEST_COPY {
            file.set_len(0)?;
            file.rewind()?;
            self.size = 0;
            &all.end[all.end.len().saturating_sub(SHOWN_END * 5)..]
        } else {
            bytes
        };
        file.write_all(bytes)?;
        self.size += bytes.len();
        Ok(())
    }
}

/// What a [`Copy`] has kept. Nothing if there was nothing.
pub fn end_of_file(path: &Path) -> Option<String> {
    let mut printed = Printed::default();
    printed.add(&fs::read(path).ok()?);
    Some(printed.end(SHOWN_END)).filter(|end| !end.trim().is_empty())
}

/// Lines that are not in UTF-8 come from programs that still write the way Windows did for a long time.
fn letters(bytes: &[u8]) -> Cow<'_, str> {
    // It may have been cut in the middle of a letter.
    let rest = bytes.iter().take(3).take_while(|byte| **byte & 0b1100_0000 == 0b1000_0000).count();
    let bytes = match str::from_utf8(bytes) {
        Ok(text) => return text.into(),
        Err(error) if error.valid_up_to() == 0 => &bytes[rest..],
        Err(_) => bytes,
    };
    let lines = bytes.split_inclusive(|byte| *byte == b'\n').map(|line| match str::from_utf8(line) {
        Ok(text) => text.into(),
        // The last letter is still on its way.
        Err(error) if error.error_len().is_none() => String::from_utf8_lossy(&line[..error.valid_up_to()]),
        Err(_) => WINDOWS_1252.decode_without_bom_handling(line).0,
    });
    lines.collect::<String>().into()
}

/// Without colors, and with only the last state of lines that were written again and again, such as how far a download
/// has come.
fn readable(bytes: &[u8]) -> String {
    let text = letters(bytes);
    let mut plain = String::with_capacity(text.len());
    let mut signs = text.chars().peekable();
    while let Some(sign) = signs.next() {
        match sign {
            '\u{1b}' => match signs.next() {
                Some('[') => while signs.next().is_some_and(|sign| !('\u{40}'..='\u{7e}').contains(&sign)) {},
                Some(']') => {
                    while let Some(sign) = signs.next() {
                        if sign == '\u{7}' || (sign == '\u{1b}' && signs.next_if_eq(&'\\').is_some()) {
                            break;
                        }
                    }
                }
                Some('(' | ')') => drop(signs.next()),
                _ => {}
            },
            '\r' if signs.peek() == Some(&'\n') => {}
            '\r' => {
                let line = plain.rfind('\n').map_or(0, |end| end + 1);
                // The last one is all there is when nothing else follows.
                if signs.peek().is_some() {
                    plain.truncate(line);
                }
            }
            '\n' | '\t' => plain.push(sign),
            sign if sign.is_control() => {}
            sign => plain.push(sign),
        }
    }
    plain
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_and_old_progress_go_away() {
        let printed = b"\x1b[32mgreen\x1b[0m\r\n10%\r50%\r100%\ndone\x1b]0;title\x07!\r\n";
        assert_eq!(readable(printed), "green\n100%\ndone!\n");
        assert_eq!(readable(b"50%\r"), "50%");
    }

    #[test]
    fn old_letters_are_read_too() {
        assert_eq!(readable("blåbær\n".as_bytes()), "blåbær\n");
        assert_eq!(readable(b"bl\xe5b\xe6r\nbl\xc3\xa5\n"), "blåbær\nblå\n");
        // Cut in the middle of a letter, at both ends.
        assert_eq!(readable(b"\xa5b\xc3\xa6r og bl\xc3"), "bær og bl");
    }

    #[test]
    fn the_middle_of_long_outputs_is_left_out_but_can_be_found() {
        let mut printed = Printed::default();
        printed.add(b"before\n");
        let from = printed.count();
        (1..=5000).for_each(|line| printed.add(format!("line {line}\n").as_bytes()));
        let shown = printed.since(from, 7);
        assert!(shown.starts_with("line 1\n") && shown.ends_with("line 5000\n") && shown.len() < 23_000);
        let line: usize = shown.split("from_line ").nth(1).unwrap().split(',').next().unwrap().parse().unwrap();
        let first = printed.lines(line, None);
        let last_shown = shown[..shown.find("[…").unwrap()].lines().last().unwrap().to_owned();
        let next = format!("line {}", last_shown[5..].parse::<usize>().unwrap() + 1);
        assert!(first.starts_with(&format!("{line}\t{next}\n")), "{next}: {}", &first[..40]);
        assert_eq!(printed.lines(1, Some(&Regex::new("^line 4711$").unwrap())), "4712\tline 4711\n");
        assert_eq!(printed.end(20), "line 4999\nline 5000\n");
    }

    #[test]
    fn only_whole_new_lines_are_heard_once() {
        let find = Regex::new("(?i)error").unwrap();
        let mut printed = Printed::default();
        printed.add(b"an old error\n");
        let heard = printed.count();
        printed.add(b"all is fine\n\x1b[31mError: no");
        assert_eq!(printed.new_lines(heard, &find), (vec![], heard + 12));
        printed.add(b" such file\x1b[0m\r\nand");
        let (lines, heard) = printed.new_lines(heard + 12, &find);
        assert_eq!(lines, ["Error: no such file"]);
        assert_eq!(printed.new_lines(heard, &find), (vec![], heard));
        // Also in what is no longer all there.
        printed.add(&vec![b'x'; START]);
        printed.add(b"\none more error\n");
        assert_eq!(printed.new_lines(heard, &Regex::new("^one more").unwrap()).0, ["one more error"]);
    }

    #[test]
    fn endless_outputs_need_only_some_room() {
        let mut printed = Printed::default();
        let block = vec![b'x'; 1024 * 1024];
        (0..20).for_each(|_| printed.add(&block));
        assert_eq!(printed.count(), 20 * 1024 * 1024);
        assert!(printed.end.len() <= 2 * END);
        assert!(printed.text(0).contains("bytes omitted"));
        assert_eq!(printed.text(printed.count() - 3), "xxx");
    }
}
