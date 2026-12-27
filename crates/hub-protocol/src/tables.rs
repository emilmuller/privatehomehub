//! The tables of the databases, as the wiki shows them.

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{Audience, Person, wiki::WikiSource};

/// A table without its rows. Somebody sees it once, although everyone at home, each group and each person have a table of
/// this name in a database of their own.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableCard {
    /// Who has rows in it, the most people first. If nobody of the hub has made it, it is everybody who has such a table.
    pub seen_by: Vec<Audience>,
    /// As the database calls it, such as `boiler_services`.
    pub name: String,
    /// The same for people.
    pub title: String,
    /// What it is for. Empty if nobody has said that.
    pub about: String,
    /// Not exact if there are very many.
    pub rows: u64,
    /// Every hub has it, and an app of its own to change what is in there, such as the calendar for events.
    pub is_from_hub: bool,
    /// What a row of it is, such as `event`, if it is one from the hub that people have a use for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
}

impl TableCard {
    /// Whether the hub keeps it for itself.
    pub fn is_system(&self) -> bool {
        self.is_from_hub && self.kind.is_none()
    }
}

impl TableCard {
    /// What people read instead of the name of a table or a column: `next_service` is “Next service”.
    pub fn title_of(name: &str) -> String {
        let words = name.replace('_', " ");
        let mut letters = words.trim().chars();
        letters.next().map_or_else(String::new, |first| first.to_uppercase().chain(letters).collect())
    }

    /// The other way around: what the database calls a column with this title. Empty if there is no letter in it.
    pub fn name_of(title: &str) -> String {
        /// PostgreSQL cuts off the rest.
        const LONGEST: usize = 63;
        let letters: String =
            title.chars().map(|letter| if letter.is_alphanumeric() { letter } else { ' ' }).collect::<String>();
        let name = letters.to_lowercase().split_whitespace().collect::<Vec<_>>().join("_");
        let end = name.floor_char_boundary(LONGEST);
        let name = name[..end].trim_end_matches('_');
        // A name that begins with a number is hard to write in a statement.
        match name.chars().next() {
            Some(first) if first.is_numeric() && name.len() < LONGEST => format!("_{name}"),
            _ => name.to_owned(),
        }
    }
}

/// A part of a table, with everything that somebody needs to change it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableRows {
    pub card: TableCard,
    pub columns: Vec<TableColumn>,
    pub rows: Vec<TableRow>,
    /// How many there are with what somebody looks for, on all pages.
    pub count: u64,
    /// Whether rows can be added and removed. In other tables, only [own](TableColumn::is_own) columns can be changed.
    pub can_change: bool,
    #[serde(default)]
    pub can_add_columns: bool,
    /// Whether each row is about a thing, such as a person or a car. What was added to one is a [`Field`] of it.
    #[serde(default)]
    pub is_about_things: bool,
    /// Everybody who has a table of this name, the most people first. A new row or column is for one of them.
    #[serde(default)]
    pub of: Vec<Audience>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableColumn {
    pub name: String,
    pub title: String,
    /// What it means. Empty if nobody has said that.
    pub about: String,
    pub kind: ColumnKind,
    /// A new row needs something here.
    pub is_required: bool,
    /// The database fills it in, and nobody can change it.
    pub is_fixed: bool,
    /// The database fills it in if nobody does.
    #[serde(default)]
    pub has_default: bool,
    /// Somebody at home or the assistant has added it, so it can be renamed and removed. An app of the hub has a use for
    /// the others.
    #[serde(default)]
    pub is_own: bool,
    /// Who can see what is in it, if that isn't everybody who sees the table.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub only: Vec<Audience>,
    /// What can stand here, if there are only a few things. For a [`Thing`](ColumnKind::Thing) there can be others too.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<TableCell>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ColumnKind {
    Text,
    Number,
    YesOrNo,
    Date,
    Time,
    /// A date with a time.
    Moment,
    /// A person or another thing of the home, by its id.
    Thing,
    /// Something that only a program would write, such as JSON.
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableRow {
    /// Who can see it.
    pub of: Audience,
    /// What tells it from all others. Empty if nothing does, and then nobody can change it.
    pub key: Vec<String>,
    pub cells: Vec<TableCell>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableCell {
    /// As the database writes it. Nothing if nobody knows it.
    pub is: Option<String>,
    /// As people read it, if that is different.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reads: Option<String>,
    /// This is only its beginning, because it is very long.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_cut: bool,
    /// Who can see it, if that isn't everybody who sees the row, such as what somebody has noted about a person for themselves.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub of: Option<Audience>,
    /// What the same column says for other people.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub others: Vec<TableCell>,
}

impl TableCell {
    pub fn reads(&self) -> &str {
        self.reads.as_deref().or(self.is.as_deref()).unwrap_or_default()
    }
}

/// Where some values of a row are from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RowOrigin {
    /// The columns with these values, as people read them. Empty if it is all of the row.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub columns: Vec<String>,
    /// What says so. Nothing if nobody has named anything.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<WikiSource>,
    /// The words there that say it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub quote: String,
    /// Who wrote it into the table, or for whom the assistant did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<Person>,
    #[serde(default)]
    pub by_assistant: bool,
    pub at: Timestamp,
}

/// Which rows of a table somebody wants to see.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableView {
    /// The rows before these.
    #[serde(default)]
    pub from: u64,
    /// Only those with these words.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub find: String,
    /// The column that they are in the order of. The newest come first otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sort: Option<String>,
    #[serde(default)]
    pub descending: bool,
    /// How many of them, up to [`MOST_TABLE_ROWS`]. Otherwise it is [`TABLE_ROWS`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub most: Option<u64>,
}

/// How many rows come at once.
pub const TABLE_ROWS: u64 = 100;

/// Somebody who has gone far down in a table gets as many again when something in it changes.
pub const MOST_TABLE_ROWS: u64 = 2_000;

/// One change to a table by hand.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "change", rename_all = "snake_case")]
pub enum TableChange {
    /// What is left out gets what the database says.
    Add {
        cells: Vec<NewCell>,
    },
    /// Changes some values of a row.
    Set {
        key: Vec<String>,
        cells: Vec<ChangedCell>,
    },
    Remove {
        key: Vec<String>,
    },
    /// What a column means, or the whole table without one.
    Explain {
        column: Option<String>,
        about: String,
    },
    AddColumn {
        title: String,
        #[serde(default)]
        about: String,
        kind: ColumnKind,
    },
    RenameColumn {
        column: String,
        title: String,
    },
    /// With everything that is in it.
    RemoveColumn {
        column: String,
    },
}

/// One value of a thing, such as the shoe size of a person: a column of the row that the thing has in a table. Whatever
/// people and the assistant have added is shown like this, so no app has to know it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Field {
    /// Who sees it. The same thing can have rows in the databases of several groups.
    pub of: Audience,
    pub table: String,
    pub column: TableColumn,
    pub is: TableCell,
}

/// Something in the databases that somebody may see, such as a person or a car.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NamedThing {
    pub id: Uuid,
    pub kind: String,
    pub name: String,
}

/// All of a thing that somebody may see.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThingFields {
    pub fields: Vec<Field>,
    /// The titles of other fields that things of this kind have, for whoever adds one.
    #[serde(default)]
    pub others: Vec<String>,
}

/// A new or another value for a field of a thing. The field is made if there is none.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetField {
    pub of: Audience,
    pub title: String,
    /// The way somebody has written it. Nothing removes it.
    pub is: Option<String>,
    /// Of a new one. Otherwise the value says it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<ColumnKind>,
    /// The field that this was until now, for other people or with another title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<FieldBefore>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FieldBefore {
    pub of: Audience,
    pub table: String,
    pub column: String,
    /// What stood there, so that nothing gets lost that somebody else wrote in the meantime.
    pub is: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::TableCard;

    #[test]
    fn a_title_becomes_a_name_and_the_other_way_around() {
        for (title, name) in
            [("Shoe size", "shoe_size"), ("  Skostørrelse (EU) ", "skostørrelse_eu"), ("2nd phone", "_2nd_phone")]
        {
            assert_eq!(TableCard::name_of(title), name);
        }
        assert_eq!(TableCard::title_of("shoe_size"), "Shoe size");
        assert_eq!(TableCard::title_of("_2nd_phone"), "2nd phone");
        assert_eq!(TableCard::name_of("–"), "");
    }
}

/// What came of a change by hand.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableChanged {
    /// To undo it. A new meaning has none, and is changed back like any other.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deed: Option<Uuid>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewCell {
    pub column: String,
    /// The way somebody has written it. Nothing if nobody knows it. For a thing, this is its id or its name.
    pub is: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangedCell {
    /// What stood there, so that nothing gets lost that somebody else wrote in the meantime.
    pub was: Option<String>,
    #[serde(flatten)]
    pub now: NewCell,
}
