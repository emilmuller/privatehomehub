//! What can stand in a column, and how people read and write it.

use gpui_kit::SharedString;
use hub_client::protocol::tables::{ColumnKind, TableCell, TableColumn};

/// There may be more things than the list to choose from has.
const MOST_CHOICES: usize = 200;

/// Everything that can stand in this column, if somebody chooses it from a list. Nothing is among it where that is fine.
pub fn choices(column: &TableColumn) -> Vec<TableCell> {
    let words =
        |is: &str, reads: &str| TableCell { is: Some(is.into()), reads: Some(reads.into()), ..TableCell::default() };
    let mut all = match column.kind {
        ColumnKind::YesOrNo => vec![words("true", "Yes"), words("false", "No")],
        _ if column.choices.len() >= MOST_CHOICES => Vec::new(),
        _ => column.choices.clone(),
    };
    if !all.is_empty() && !column.is_required {
        all.push(TableCell::default());
    }
    all
}

/// The words that somebody changes. A number has no spaces between its digits there.
pub fn to_write(column: &TableColumn, cell: &TableCell) -> SharedString {
    match column.kind {
        ColumnKind::Date | ColumnKind::Time | ColumnKind::Moment | ColumnKind::Thing => cell.reads().to_owned().into(),
        _ => cell.is.clone().unwrap_or_default().into(),
    }
}

/// What somebody could write in an empty field.
pub fn example(column: &TableColumn) -> &'static str {
    match column.kind {
        _ if column.has_default => "Automatic",
        ColumnKind::Date => "Such as 14 Oct 2026",
        ColumnKind::Time => "Such as 14:30",
        ColumnKind::Moment => "Such as 14 Oct 2026, 14:30",
        _ => "",
    }
}

/// What can stand in a column, for people.
pub fn kind_of(column: &TableColumn) -> &'static str {
    match column.kind {
        ColumnKind::Text if !column.choices.is_empty() => "Choice",
        kind => name_of(kind),
    }
}

pub fn name_of(kind: ColumnKind) -> &'static str {
    match kind {
        ColumnKind::Text => "Text",
        ColumnKind::Number => "Number",
        ColumnKind::YesOrNo => "Yes or no",
        ColumnKind::Date => "Date",
        ColumnKind::Time => "Time",
        ColumnKind::Moment => "Date and time",
        ColumnKind::Thing => "Person or thing",
        ColumnKind::Other => "Data",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn column(kind: ColumnKind, is_required: bool) -> TableColumn {
        TableColumn {
            name: "paid".into(),
            title: "Paid".into(),
            about: String::new(),
            kind,
            is_required,
            is_fixed: false,
            has_default: false,
            is_own: true,
            only: Vec::new(),
            choices: Vec::new(),
        }
    }

    #[test]
    fn a_value_is_chosen_where_there_are_only_a_few() {
        let words = |column: &TableColumn| -> Vec<String> {
            choices(column).iter().map(|choice| choice.reads().to_owned()).collect()
        };
        assert_eq!(words(&column(ColumnKind::YesOrNo, true)), ["Yes", "No"]);
        assert_eq!(words(&column(ColumnKind::YesOrNo, false)), ["Yes", "No", ""]);
        assert!(words(&column(ColumnKind::Text, false)).is_empty());
    }

    #[test]
    fn dates_are_changed_the_way_they_are_read_and_numbers_without_spaces() {
        let cell = |is: &str, reads: &str| TableCell {
            is: Some(is.into()),
            reads: Some(reads.into()),
            ..TableCell::default()
        };
        let date = to_write(&column(ColumnKind::Date, false), &cell("2026-10-14", "14 Oct 2026"));
        let number = to_write(&column(ColumnKind::Number, false), &cell("12290.00", "12\u{a0}290.00"));
        assert_eq!((date.as_ref(), number.as_ref()), ("14 Oct 2026", "12290.00"));
    }
}
