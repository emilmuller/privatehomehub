//! The rows of a query as people read them. A program words them itself, but a query on a page of the wiki has only this.

use hub_home::sql::{self, Table};
use hub_protocol::tables::TableCard;
use jiff::civil::{Date, DateTime, Time};
use serde_json::Value;

/// What stands where nothing is known.
const NOTHING: &str = "–";

/// Four digits are read at a glance, and a year is no amount.
const SHORT_NUMBER: usize = 4;

/// One column of a table, as it is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shown<'a> {
    at: usize,
    name: &'a str,
    kind: &'a str,
    /// Whether all of its numbers have only zeros behind the point, which say nothing then.
    is_whole: bool,
}

/// The columns that say something to people, which ids do not.
pub fn shown(table: &Table) -> Vec<Shown<'_>> {
    let columns = table.columns.iter().enumerate();
    let is_whole = |at: usize| {
        let mut cells = table.rows.iter().filter_map(|row| row.get(at)?.as_deref()?.split_once('.'));
        cells.all(|(_, rest)| rest.bytes().all(|digit| digit == b'0'))
    };
    let columns = columns.map(|(at, column)| {
        let is_whole = column.kind == "NUMERIC" && is_whole(at);
        Shown { at, name: &column.name, kind: &column.kind, is_whole }
    });
    columns.filter(|column| column.kind != "UUID" && column.kind != "UUID[]").collect()
}

/// What people read instead of the name of a table or a column: `next_service` is “Next service”.
pub fn title(name: &str) -> String {
    TableCard::title_of(name)
}

/// A value of this type beside others in a table.
pub fn in_a_cell(kind: &str, text: &str) -> String {
    written(kind, text, Room::Small)
}

/// How long dates are.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Room {
    /// Beside others in a table.
    Small,
    /// Between the words of a sentence.
    Enough,
}

impl Shown<'_> {
    /// See [`title`]. Whoever wants something else writes it that way behind `as`.
    pub fn title(&self) -> String {
        title(self.name)
    }

    pub fn is_number(&self) -> bool {
        matches!(self.kind, "INT2" | "INT4" | "INT8" | "FLOAT4" | "FLOAT8" | "NUMERIC" | "MONEY")
    }

    pub fn number(&self, row: &[Option<String>]) -> Option<f64> {
        let digits = row.get(self.at)?.as_ref()?.parse::<f64>().ok()?;
        digits.is_finite().then_some(digits)
    }

    pub fn cell(&self, row: &[Option<String>]) -> String {
        self.written(row, Room::Small)
    }

    fn written(&self, row: &[Option<String>], room: Room) -> String {
        let Some(text) = row.get(self.at).and_then(Option::as_deref) else { return String::new() };
        let text = if self.is_whole { text.split('.').next().unwrap_or_default() } else { text };
        written(self.kind, text, room)
    }
}

/// All values in one line, for a place between words.
pub fn in_words(table: &Table) -> String {
    let columns = shown(table);
    let rows = table.rows.iter().map(|row| {
        let cells = columns.iter().map(|column| column.written(row, Room::Enough)).filter(|cell| !cell.is_empty());
        cells.collect::<Vec<_>>().join(" ")
    });
    let mut all: Vec<String> = rows.filter(|row| !row.is_empty()).collect();
    if table.more > 0 {
        all.push("…".into());
    }
    if all.is_empty() { NOTHING.into() } else { all.join(", ") }
}

/// For whoever reads the page as a text.
pub fn as_markdown(table: &Table) -> String {
    let columns = shown(table);
    if table.rows.is_empty() {
        let titles: Vec<String> = columns.iter().map(Shown::title).collect();
        return format!("No rows yet. Columns: {}", titles.join(", "));
    }
    let line = |cells: Vec<String>| {
        let cells =
            cells.into_iter().map(|cell| cell.split_whitespace().collect::<Vec<_>>().join(" ").replace('|', "\\|"));
        format!("| {} |", cells.collect::<Vec<_>>().join(" | "))
    };
    let rule = columns.iter().map(|column| if column.is_number() { "---:|" } else { "---|" }).collect::<String>();
    let mut lines = vec![line(columns.iter().map(Shown::title).collect()), format!("|{rule}")];
    lines.extend(table.rows.iter().map(|row| line(columns.iter().map(|column| column.cell(row)).collect())));
    if table.more > 0 {
        lines.push(format!("\n{} more rows", table.more));
    }
    lines.join("\n")
}

/// A value of the database, by its type.
fn written(kind: &str, text: &str, room: Room) -> String {
    let as_date = |date: Date| match room {
        Room::Small => date.strftime("%-d %b %Y").to_string(),
        Room::Enough => date.strftime("%-d %B %Y").to_string(),
    };
    match kind {
        "BOOL" => if matches!(text, "t" | "true") { "Yes" } else { "No" }.into(),
        "INT2" | "INT4" | "INT8" | "NUMERIC" => grouped(text),
        "FLOAT4" | "FLOAT8" => text.parse::<f64>().map_or_else(|_| text.into(), |number| grouped(&short(number))),
        "DATE" => text.parse().map_or_else(|_| text.into(), as_date),
        "TIME" | "TIMETZ" => text.parse::<Time>().map_or_else(|_| text.into(), clock),
        "TIMESTAMP" | "TIMESTAMPTZ" => moment(text)
            .map_or_else(|| text.into(), |moment| format!("{}, {}", as_date(moment.date()), clock(moment.time()))),
        kind if kind.ends_with("[]") || kind.starts_with("JSON") => in_a_row(kind, &sql::typed(kind, text), room),
        _ => text.trim().into(),
    }
}

fn clock(time: Time) -> String {
    time.strftime("%H:%M").to_string()
}

/// PostgreSQL has put it into the time zone of whoever looks already, so the difference to others at its end says nothing.
fn moment(text: &str) -> Option<DateTime> {
    const DAY: usize = "2026-12-24 ".len();
    let end = text.get(DAY..)?.find(['+', '-']).map_or(text.len(), |at| DAY + at);
    text[..end].parse().ok()
}

/// Two digits behind the point say enough.
fn short(number: f64) -> String {
    let digits = format!("{number:.2}");
    digits.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// Several values, or one that has parts of its own.
fn in_a_row(kind: &str, value: &Value, room: Room) -> String {
    let inside = kind.strip_suffix("[]").unwrap_or("TEXT");
    // The row knows the first day, and this only sees one value.
    if let Some(repeats) = hub_dates::repeats_in(value, None).filter(|repeats| !repeats.words.is_empty()) {
        return repeats.words;
    }
    match value {
        Value::Null => String::new(),
        Value::String(text) => written(inside, text, room),
        Value::Number(number) => grouped(&number.to_string()),
        Value::Bool(is) => if *is { "Yes" } else { "No" }.into(),
        Value::Array(all) => {
            let all = all.iter().map(|one| in_a_row(kind, one, room)).filter(|one| !one.is_empty());
            all.collect::<Vec<_>>().join(", ")
        }
        Value::Object(_) => value.to_string(),
    }
}

/// `1234567.50` with space between the thousands, which is understood in all countries.
pub fn grouped(number: &str) -> String {
    let (sign, digits) = number.strip_prefix('-').map_or(("", number), |digits| ("\u{2212}", digits));
    let (whole, rest) = digits.split_once('.').map_or((digits, ""), |(whole, _)| (whole, &digits[whole.len()..]));
    if whole.len() <= SHORT_NUMBER || !whole.bytes().all(|digit| digit.is_ascii_digit()) {
        return format!("{sign}{digits}");
    }
    let mut spaced = String::new();
    for (at, digit) in whole.chars().enumerate() {
        if at > 0 && (whole.len() - at) % 3 == 0 {
            spaced.push('\u{a0}');
        }
        spaced.push(digit);
    }
    format!("{sign}{spaced}{rest}")
}

#[cfg(test)]
mod tests {
    use hub_home::sql::TableColumn;

    use super::*;

    fn table(columns: &[(&str, &str)], rows: &[&[&str]]) -> Table {
        let column = |(name, kind): &(&str, &str)| TableColumn { name: (*name).into(), kind: (*kind).into() };
        let cell = |cell: &&str| Some((*cell).to_owned()).filter(|cell| cell != "null");
        Table {
            columns: columns.iter().map(column).collect(),
            rows: rows.iter().map(|row| row.iter().map(cell).collect()).collect(),
            more: 0,
        }
    }

    #[test]
    fn values_read_like_words() {
        for (kind, text, words) in [
            ("BOOL", "t", "Yes"),
            ("INT4", "2026", "2026"),
            ("INT8", "-1234567", "\u{2212}1\u{a0}234\u{a0}567"),
            ("NUMERIC", "12500.50", "12\u{a0}500.50"),
            ("NUMERIC", "NaN", "NaN"),
            ("FLOAT8", "0.30000000000000004", "0.3"),
            ("FLOAT8", "120", "120"),
            ("DATE", "2026-12-04", "4 December 2026"),
            ("DATE", "infinity", "infinity"),
            ("TIMESTAMPTZ", "2026-12-04 14:30:12.5+01", "4 December 2026, 14:30"),
            ("TIMESTAMP", "2026-12-04 09:05:00", "4 December 2026, 09:05"),
            ("TIME", "07:15:00", "07:15"),
            ("TEXT[]", "{Emma,\"Leo Berg\",NULL}", "Emma, Leo Berg"),
            ("DATE[]", "{2026-12-04}", "4 December 2026"),
            ("JSONB", "[\"red\", 3]", "red, 3"),
            ("JSONB", "{\"type\": \"rule\", \"rule\": \"FREQ=WEEKLY;BYDAY=SU\"}", "Every Sunday"),
            ("TEXT", " as it is ", "as it is"),
        ] {
            assert_eq!(written(kind, text, Room::Enough), words, "{kind} {text}");
        }
    }

    #[test]
    fn a_table_can_be_read_as_text() {
        let services = table(
            &[("id", "UUID"), ("day", "DATE"), ("paid_in_kr", "NUMERIC"), ("note", "TEXT")],
            &[&["7", "2026-12-04", "12500.00", "A | b\nc"], &["8", "2025-12-01", "null", "null"]],
        );
        let text =
            "| Day | Paid in kr | Note |\n|---|---:|---|\n| 4 Dec 2026 | 12 500 | A \\| b c |\n| 1 Dec 2025 |  |  |";
        assert_eq!(as_markdown(&services), text);
        assert_eq!(in_words(&services), "4 December 2026 12\u{a0}500 A | b\nc, 1 December 2025");
        assert_eq!(as_markdown(&table(&[("day", "DATE")], &[])), "No rows yet. Columns: Day");
        let costs = table(&[("cost", "NUMERIC")], &[&["80.00"], &["9.50"]]);
        assert_eq!(in_words(&costs), "80.00, 9.50");
        assert_eq!(in_words(&table(&[("max", "DATE")], &[&["null"]])), "–");
    }
}
