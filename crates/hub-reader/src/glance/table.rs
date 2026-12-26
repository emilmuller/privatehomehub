//! Tables: what their columns are and what stands in them, from some of their rows.

use std::collections::BTreeSet;

use super::{listed, shortened};

/// Rows at the beginning that somebody gets to see.
pub const FIRST: usize = 5;
/// And at the end. Lists usually go on with time, so the last ones say until when.
pub const LAST: usize = 2;
/// As many rows of a table are enough to say what is in its columns.
pub const ENOUGH: usize = 400;
/// Characters of a cell.
const CELL: usize = 60;
/// With so many different words, a column is no choice between a few.
const FEW: usize = 8;

/// How many rows there are.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Count {
    Exactly(u64),
    /// Worked out from how long those are that were read.
    About(u64),
    #[default]
    Unknown,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Column {
    pub name: String,
    /// What stands in it, such as "number" or "date, 2024-01-03 to 2024-12-30".
    pub holds: String,
    /// What it means, if the file says so.
    pub about: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Table {
    /// What the sheet or the table in a database is called.
    pub name: Option<String>,
    pub count: Count,
    /// Empty if it is no real table, such as a form in a workbook.
    pub columns: Vec<Column>,
    /// What stands above the names of the columns.
    pub above: String,
    pub first: Vec<Vec<String>>,
    pub last: Vec<Vec<String>>,
}

/// Rows of a file that doesn't say what its columns are.
#[derive(Default)]
pub struct Rows {
    /// From the beginning, one after the other.
    pub first: Vec<Vec<String>>,
    /// From further on.
    pub more: Vec<Vec<String>>,
    /// All of them, with what stands above and the names of the columns.
    pub count: Count,
}

impl Rows {
    /// Works out which row has the names of the columns.
    pub fn into_table(self, name: Option<String>) -> Table {
        let Self { mut first, mut more, count } = self;
        let filled = |row: &Vec<String>| row.iter().filter(|cell| !cell.trim().is_empty()).count();
        first.retain(|row| filled(row) > 0);
        more.retain(|row| filled(row) > 0);
        let width = usual(first.iter().take(ENOUGH).map(filled));
        // Notes above a table are shorter than its rows, and its first row is as long as the others or longer.
        let top = first.iter().position(|row| filled(row) * 10 >= width * 7).unwrap_or_default();
        let is_named = width > 1
            && first.len() > top + 1
            && first[top].iter().all(|cell| matches!(Holds::of(cell), Holds::Text | Holds::Nothing));
        if !is_named {
            // Every bank writes its lists in the same way, and leaves out what stands above.
            let is_even = width > 1 && first.len() > 2 && first.iter().all(|row| filled(row) * 10 >= width * 7);
            let columns = if is_even {
                let most = first.iter().map(Vec::len).max().unwrap_or_default();
                (0..most).map(|at| Column { name: format!("Column {}", at + 1), ..column(at, &first, &more) }).collect()
            } else {
                Vec::new()
            };
            let last = more.split_off(more.len().saturating_sub(LAST));
            first.truncate(if is_even { FIRST } else { 30 });
            return Table { name, count, columns, above: String::new(), first, last };
        }
        let mut rows = first.split_off(top);
        let names = rows.remove(0);
        let above: Vec<String> = first.iter().map(|row| row.join(" ").trim().to_owned()).collect();
        let columns = names.iter().enumerate();
        let columns = columns.filter(|(at, name)| !name.trim().is_empty() || rows.iter().any(|row| has(row, *at)));
        let columns = columns.map(|(at, name)| Column { name: name.trim().into(), ..column(at, &rows, &more) });
        let columns: Vec<Column> = columns.collect();
        let without = |count: u64| count.saturating_sub(top as u64 + 1);
        let count = match count {
            Count::Exactly(count) => Count::Exactly(without(count)),
            Count::About(count) => Count::About(without(count)),
            Count::Unknown => Count::Unknown,
        };
        if more.is_empty() && count == Count::Exactly(rows.len() as u64) && rows.len() > FIRST {
            more = rows.split_off(FIRST.max(rows.len().saturating_sub(LAST)));
        }
        let last = more.split_off(more.len().saturating_sub(LAST));
        rows.truncate(FIRST);
        Table { name, count, columns, above: above.join("\n"), first: rows, last }
    }
}

fn has(row: &[String], at: usize) -> bool {
    row.get(at).is_some_and(|cell| !cell.trim().is_empty())
}

/// What most of them are, and the largest of those if there are several.
pub fn usual(all: impl Iterator<Item = usize>) -> usize {
    let mut all: Vec<usize> = all.collect();
    all.sort_unstable();
    let runs = all.chunk_by(|a, b| a == b);
    runs.max_by_key(|run| run.len()).map_or(0, |run| run[0])
}

fn column(at: usize, first: &[Vec<String>], more: &[Vec<String>]) -> Column {
    let cells = first.iter().chain(more).filter_map(|row| row.get(at)).map(|cell| cell.trim());
    Column { holds: holds(cells.filter(|cell| !cell.is_empty())), ..Column::default() }
}

/// What the cells of a column are.
pub fn holds<'a>(cells: impl Iterator<Item = &'a str>) -> String {
    let cells: Vec<&str> = cells.collect();
    let kinds: Vec<Holds> = cells.iter().map(|cell| Holds::of(cell)).collect();
    let Some(&kind) = kinds.first() else { return "empty".into() };
    // A few cells often say something else, such as "unknown".
    let same = kinds.iter().filter(|&&other| other == kind).count();
    let kind = if same * 10 >= kinds.len() * 9 { kind } else { Holds::Text };
    let few: BTreeSet<&str> = cells.iter().copied().take(ENOUGH).collect();
    let is_choice = cells.len() >= 8 && few.len() <= FEW && few.len() * 2 <= cells.len();
    let choice = || {
        let few: Vec<String> = few.iter().map(|word| shortened(word, 30)).collect();
        format!("one of {}", few.join(", "))
    };
    match kind {
        Holds::Date => match span(&cells) {
            Some((from, to)) if from != to => format!("date, {from} to {to}"),
            _ => "date".into(),
        },
        Holds::Text if is_choice && few.iter().all(|word| word.chars().count() <= 40) => choice(),
        Holds::Number if is_choice && few.len() <= 4 => format!("number, {}", choice()),
        kind => kind.name().into(),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Holds {
    Nothing,
    Number,
    Date,
    Time,
    Answer,
    Text,
}

impl Holds {
    fn of(cell: &str) -> Self {
        let cell = cell.trim();
        if cell.is_empty() {
            return Self::Nothing;
        }
        if matches!(cell.to_ascii_lowercase().as_str(), "true" | "false" | "yes" | "no") {
            return Self::Answer;
        }
        if day(cell).is_some() {
            return Self::Date;
        }
        let digits = cell.chars().filter(char::is_ascii_digit).count();
        if digits > 0 && cell.split(':').count() > 1 && cell.chars().all(|c| c.is_ascii_digit() || c == ':') {
            return Self::Time;
        }
        // In any country's way of writing them, and with the sign of a currency or for percent.
        let is_part = |c: char| c.is_ascii_digit() || " \u{a0}\u{202f}.,'’+-−()%eE€$£¥".contains(c);
        let is_number =
            digits > 0 && cell.chars().all(is_part) && cell.parse::<f64>().is_ok() | (digits * 2 > cell.len());
        if is_number { Self::Number } else { Self::Text }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Nothing => "empty",
            Self::Number => "number",
            Self::Date => "date",
            Self::Time => "time",
            Self::Answer => "yes or no",
            Self::Text => "text",
        }
    }
}

/// The three numbers of a date, in the order in which they are written.
fn day(cell: &str) -> Option<[u16; 3]> {
    let day = cell.split([' ', 'T']).next()?;
    let mark = day.chars().find(|c| !c.is_ascii_digit()).filter(|mark| "-./".contains(*mark))?;
    let mut parts = day.split(mark);
    let mut part = || parts.next().filter(|part| part.len() <= 4 && !part.is_empty())?.parse::<u16>().ok();
    let numbers = [part()?, part()?, part()?];
    let is_done = parts.next().is_none();
    let (first, last) = (day.find(mark)?, day.len() - day.rfind(mark)? - 1);
    let fits = match (first, last) {
        (4, 1 | 2) => numbers[1] <= 12 && numbers[2] <= 31,
        // Versions of programs have three numbers too.
        (1 | 2, 4) | (2, 2) => numbers[0] <= 31 && numbers[1] <= 31 && (numbers[0] <= 12 || numbers[1] <= 12),
        _ => false,
    };
    (is_done && fits && numbers.iter().all(|&number| number > 0 || last == 2)).then_some(numbers)
}

/// The earliest and the latest day, as they are written.
fn span<'a>(cells: &[&'a str]) -> Option<(&'a str, &'a str)> {
    let days: Vec<([u16; 3], &str)> =
        cells.iter().filter_map(|cell| Some((day(cell)?, cell.split([' ', 'T']).next()?))).collect();
    let starts_with_month = days.iter().any(|(numbers, _)| numbers[0] <= 12 && (13..32).contains(&numbers[1]));
    let starts_with_day = days.iter().any(|(numbers, _)| (13..32).contains(&numbers[0]));
    let order = |numbers: [u16; 3]| match numbers {
        [year, month, day] if year > 31 => Some((year, month, day)),
        [day, month, year] if !starts_with_month && (starts_with_day || cells[0].contains('.')) => {
            Some((year, month, day))
        }
        [month, day, year] if starts_with_month && !starts_with_day => Some((year, month, day)),
        // Nobody can tell which is which.
        _ => None,
    };
    let days: Option<Vec<_>> = days.into_iter().map(|(numbers, text)| Some((order(numbers)?, text))).collect();
    let days = days?;
    Some((days.iter().min()?.1, days.iter().max()?.1))
}

impl Count {
    fn show(self) -> Option<String> {
        let rows = |count: u64| if count == 1 { "1 row".into() } else { format!("{count} rows") };
        match self {
            Self::Exactly(count) => Some(rows(count)),
            Self::About(count) => {
                // Two digits are as much as anybody knows.
                let step = 10_u64.pow(count.max(1).ilog10().saturating_sub(1));
                Some(format!("about {}", rows((count + step / 2) / step * step)))
            }
            Self::Unknown => None,
        }
    }
}

impl Table {
    pub fn show(&self, room: usize) -> String {
        let mut text = match &self.name {
            Some(name) => format!("Table “{}”", shortened(name, 80)),
            None => "Table".into(),
        };
        let columns = (!self.columns.is_empty()).then(|| match self.columns.len() {
            1 => "1 column".to_owned(),
            count => format!("{count} columns"),
        });
        let size: Vec<String> = self.count.show().into_iter().chain(columns).collect();
        if !size.is_empty() {
            text += &format!(": {}", size.join(", "));
        }
        text.push('\n');
        if !self.above.is_empty() {
            text += &format!("Above it: {}\n", shortened(&self.above, room / 8));
        }
        let left = |text: &str| room.saturating_sub(text.chars().count());
        let mut names = self.columns.iter();
        // Rows need some room as well, and say more than the last of many columns.
        let most = left(&text) * 3 / 5;
        let mut used = 0;
        while let Some(column) = names.as_slice().first() {
            let line = column.show();
            used += line.chars().count();
            if used > most {
                break;
            }
            names.next();
            text += &line;
        }
        let others: Vec<String> = names.map(|column| shortened(&column.name, 40)).collect();
        if !others.is_empty() {
            text += &format!("- More columns: {}\n", listed(&others, ", ", left(&text) / 2));
        }
        for (title, rows) in [("First rows", &self.first), ("Last rows", &self.last)] {
            // The others are in the other half.
            let room = if title == "First rows" && !self.last.is_empty() { left(&text) * 2 / 3 } else { left(&text) };
            let title = if self.columns.is_empty() { "What is written in it" } else { title };
            text += &rows_in(rows, title, room);
        }
        text
    }
}

fn rows_in(rows: &[Vec<String>], title: &str, room: usize) -> String {
    let mut text = String::new();
    for row in rows {
        let cells: Vec<String> =
            row.iter().map(|cell| shortened(&cell.replace(['\n', '\r', '\t'], " "), CELL)).collect();
        let line = shortened(cells.join(" | ").trim_end_matches([' ', '|']), 600);
        if text.chars().count() + line.chars().count() + title.len() + 3 > room {
            break;
        }
        text += &format!("{line}\n");
    }
    if text.is_empty() { text } else { format!("{title}:\n{text}") }
}

impl Column {
    fn show(&self) -> String {
        let holds = if self.holds.is_empty() { String::new() } else { format!(" ({})", self.holds) };
        let about = if self.about.is_empty() { String::new() } else { format!(": {}", shortened(&self.about, 120)) };
        format!("- {}{holds}{about}\n", shortened(&self.name, 80))
    }
}
