//! Databases of SQLite, in which many programs and phones keep their data. The file format is described at
//! <https://sqlite.org/fileformat.html>.

use std::io::SeekFrom;

use super::{
    Glance, Source, piece,
    table::{Count, LAST, Rows, Table},
};

/// More tables than that are only named.
const MOST_TABLES: usize = 20;
/// Tables, indexes and so on in the list of the file.
const MOST_ENTRIES: usize = 2_000;
const MOST_ROWS: usize = 40;
/// Pages of the file that are read at most.
const MOST_PAGES: usize = 600;

struct Database<'a> {
    source: &'a mut dyn Source,
    page: u64,
    /// Bytes at the end of each page that are for something else.
    reserved: usize,
    pages: u64,
    left: usize,
}

pub fn open(source: &mut dyn Source) -> Option<Glance> {
    let len = source.seek(SeekFrom::End(0)).ok()?;
    let start = piece(source, 0, 100).ok()?;
    let page = match u16::from_be_bytes([*start.get(16)?, *start.get(17)?]) {
        1 => 65_536,
        size => u64::from(size),
    };
    if page < 512 {
        return None;
    }
    let mut database = Database { source, page, reserved: usize::from(start[20]), pages: len / page, left: MOST_PAGES };
    // Each entry says what it is, what it is called, where it is and how it was made.
    let (entries, _) = database.rows(1, MOST_ENTRIES)?;
    let entries =
        entries.into_iter().filter(|entry| entry.len() >= 5 && entry[0] == "table" && !entry[1].starts_with("sqlite_"));
    let (mut tables, mut others) = (Vec::new(), Vec::new());
    for entry in entries {
        if tables.len() >= MOST_TABLES {
            others.push(format!("Table “{}”", entry[1]));
            continue;
        }
        let (names, own_id) = columns(&entry[4]);
        let place = entry[3].parse().unwrap_or_default();
        let (mut rows, is_whole) = database.rows(place, MOST_ROWS).unwrap_or_default();
        let mut more = if is_whole { Vec::new() } else { database.last_rows(place).unwrap_or_default() };
        for row in rows.iter_mut().chain(&mut more) {
            // The number of a row can be a column, which is empty where it would stand.
            if let Some(at) = own_id.filter(|at| at + 1 < row.len()) {
                row[at] = row[row.len() - 1].clone();
            }
            row.truncate(names.len());
        }
        let count = if is_whole { Count::Exactly(rows.len() as u64 + 1) } else { Count::Unknown };
        let is_empty = rows.is_empty();
        let mut table = Rows { first: [names.clone()].into_iter().chain(rows).collect(), more, count };
        if is_empty {
            // Without rows, nobody could tell the names from cells.
            table.first.push(vec!["-".into(); names.len()]);
        }
        let mut table = table.into_table(Some(entry[1].clone()));
        if is_empty {
            table = Table { first: Vec::new(), last: Vec::new(), ..table };
            table.columns.iter_mut().for_each(|column| column.holds.clear());
        }
        tables.push(table);
    }
    Some(Glance { kind: "SQLite database".into(), tables, others, ..Glance::default() })
}

impl Database<'_> {
    /// The first rows of a table, each with its number at the end, and whether that is all of them.
    fn rows(&mut self, root: u64, most: usize) -> Option<(Vec<Vec<String>>, bool)> {
        let mut rows = Vec::new();
        let mut next = vec![root];
        while let Some(number) = next.pop() {
            if rows.len() >= most {
                return Some((rows, false));
            }
            let Some(page) = self.page(number) else { return Some((rows, false)) };
            // The first page begins with the header of the file.
            let start = if number == 1 { 100 } else { 0 };
            let short = |at: usize| Some(usize::from(u16::from_be_bytes([*page.get(at)?, *page.get(at + 1)?])));
            let count = short(start + 3)?;
            match page[start] {
                // It says where the others are.
                5 => {
                    let below = |at: usize| Some(u64::from(u32::from_be_bytes(page.get(at..at + 4)?.try_into().ok()?)));
                    let mut pages = Vec::new();
                    for index in 0..count {
                        pages.push(below(short(start + 12 + index * 2)?)?);
                    }
                    pages.push(below(start + 8)?);
                    next.extend(pages.into_iter().rev());
                }
                13 => {
                    for index in 0..count {
                        if rows.len() >= most {
                            return Some((rows, false));
                        }
                        let at = short(start + 8 + index * 2)?;
                        rows.extend(self.row(&page, at));
                    }
                }
                // Tables that are kept like an index.
                _ => return Some((rows, false)),
            }
        }
        Some((rows, true))
    }

    /// The newest ones, as each gets a higher number than those before.
    fn last_rows(&mut self, root: u64) -> Option<Vec<Vec<String>>> {
        let mut number = root;
        for _ in 0..20 {
            let page = self.page(number)?;
            let start = if number == 1 { 100 } else { 0 };
            if page[start] == 5 {
                number = u32::from_be_bytes(page[start + 8..start + 12].try_into().ok()?).into();
                continue;
            }
            let count = usize::from(u16::from_be_bytes([page[start + 3], page[start + 4]]));
            let places = (count.saturating_sub(LAST)..count).map(|index| start + 8 + index * 2);
            let row = |at: usize| {
                let at = u16::from_be_bytes([*page.get(at)?, *page.get(at + 1)?]);
                self.row(&page, at.into())
            };
            return (page[start] == 13).then(|| places.filter_map(row).collect());
        }
        None
    }

    fn page(&mut self, number: u64) -> Option<Vec<u8>> {
        if number == 0 || number > self.pages || self.left == 0 {
            return None;
        }
        self.left -= 1;
        let page = piece(self.source, (number - 1) * self.page, self.page).ok()?;
        (page.len() as u64 == self.page).then_some(page)
    }

    fn row(&self, page: &[u8], mut at: usize) -> Option<Vec<String>> {
        let len = varint(page, &mut at)? as usize;
        let id = varint(page, &mut at)?;
        // Of a long row, only the beginning is here, and the rest is on pages of its own.
        let usable = self.page as usize - self.reserved;
        let most = usable - 35;
        let here = if len <= most {
            len
        } else {
            let least = (usable - 12) * 32 / 255 - 23;
            let fits = least + (len - least) % (usable - 4);
            if fits <= most { fits } else { least }
        };
        let row = page.get(at..at + here)?;
        let mut head = 0;
        let end = varint(row, &mut head)? as usize;
        let mut body = end;
        let mut cells = Vec::new();
        while head < end {
            let kind = varint(row, &mut head)?;
            let size = match kind {
                0 | 8 | 9 => 0,
                1..=4 => kind as usize,
                5 => 6,
                6 | 7 => 8,
                kind => (kind.checked_sub(12)? / 2) as usize,
            };
            let cell = row.get(body.min(row.len())..body.saturating_add(size).min(row.len()))?;
            body = body.saturating_add(size);
            let number = || {
                let sign = if cell.first().is_some_and(|byte| byte & 0x80 != 0) { -1_i64 } else { 0 };
                cell.iter().fold(sign, |number, &byte| number << 8 | i64::from(byte))
            };
            cells.push(match kind {
                0 => String::new(),
                1..=6 if cell.len() == size => number().to_string(),
                7 => f64::from_be_bytes(cell.try_into().ok()?).to_string(),
                8 => "0".into(),
                9 => "1".into(),
                kind if kind % 2 == 1 => String::from_utf8_lossy(cell).into_owned(),
                _ if size == 0 => String::new(),
                _ => format!("[{size} bytes]"),
            });
        }
        cells.push(id.to_string());
        Some(cells)
    }
}

/// A number that takes as few bytes as it needs.
fn varint(bytes: &[u8], at: &mut usize) -> Option<u64> {
    let mut number = 0;
    for index in 0..9 {
        let byte = *bytes.get(*at)?;
        *at += 1;
        if index == 8 {
            return Some(number << 8 | u64::from(byte));
        }
        number = number << 7 | u64::from(byte & 0x7f);
        if byte & 0x80 == 0 {
            break;
        }
    }
    Some(number)
}

/// The names of the columns in the statement that made a table, and which of them is the number of the row.
fn columns(statement: &str) -> (Vec<String>, Option<usize>) {
    let inside = statement.split_once('(').map_or("", |(_, inside)| inside);
    let inside = inside.rsplit_once(')').map_or(inside, |(inside, _)| inside);
    let (mut parts, mut depth, mut quote) = (vec![String::new()], 0, None);
    for letter in inside.chars() {
        match (letter, quote) {
            (letter, Some(end)) => {
                if letter == end {
                    quote = None;
                }
            }
            ('"' | '`' | '\'', None) => quote = Some(letter),
            ('[', None) => quote = Some(']'),
            ('(', None) => depth += 1,
            (')', None) => depth -= 1,
            (',', None) if depth == 0 => {
                parts.push(String::new());
                continue;
            }
            _ => {}
        }
        parts.last_mut().expect("there is one from the start").push(letter);
    }
    let (mut names, mut own_id) = (Vec::new(), None);
    for part in parts {
        let part = part.trim();
        let (name, rest) = match part.chars().next() {
            Some(open @ ('"' | '`' | '[' | '\'')) => {
                let end = if open == '[' { ']' } else { open };
                part[1..].split_once(end).unwrap_or((&part[1..], ""))
            }
            _ => part.split_once(char::is_whitespace).unwrap_or((part, "")),
        };
        let is_rule = ["constraint", "primary", "unique", "check", "foreign"];
        if name.is_empty() || part.starts_with(name) && is_rule.contains(&name.to_lowercase().as_str()) {
            continue;
        }
        let rest = rest.to_lowercase();
        if rest.trim_start().starts_with("integer") && rest.contains("primary key") {
            own_id = Some(names.len());
        }
        names.push(name.to_owned());
    }
    (names, own_id)
}
