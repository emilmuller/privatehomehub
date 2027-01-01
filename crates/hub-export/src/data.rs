//! The tables: lists, projects, details about people, and whatever the assistant made.
//!
//! People get a table for each, with names where the hub has ids. Another hub gets them exactly.

use std::{
    collections::{BTreeMap, HashMap},
    path::Path,
};

use hub_client::{
    Error,
    protocol::{
        Audience,
        data::{DATA, DataCopy, TableCopy},
    },
};
use serde_json::Value;
use uuid::Uuid;

use crate::{Export, Part, files::Placed, json, names::Names};

/// These are in files of their own already, or only hold the others together.
const NOT_FOR_PEOPLE: [&str; 10] = [
    "calendars",
    "customizations",
    "entities",
    "events",
    "followed_calendars",
    "home_wishes",
    "links",
    "organizations",
    "people",
    "screens",
];

impl Export<'_> {
    pub async fn data(&mut self, to: &Path, exact: &Path, files: &[Placed]) -> Result<(), Error> {
        let tops = self.tops().await?;
        let mut copies = Vec::new();
        for (done, (of, top)) in tops.iter().enumerate() {
            self.tell(Part::Data, done, tops.len());
            copies.push((*of, top, self.session.take_data(*of).await?));
        }
        // Things of one database can refer to things of another, such as a private note to a person at home.
        let mut names: HashMap<Uuid, String> =
            files.iter().map(|file| (file.item.id, file.item.name.clone())).collect();
        copies.iter().for_each(|(_, _, copy)| names.extend(names_in(copy)));
        for (of, top, copy) in copies {
            let mut taken = Names::default();
            for table in &copy.tables {
                // Who is in the family is said there.
                let is_said = of != Audience::Home && table.name == "people";
                if table.rows.is_empty() || is_said || NOT_FOR_PEOPLE.contains(&table.name.as_str()) {
                    continue;
                }
                let name = taken.file(&format!("{}.csv", in_words(&table.name)));
                self.write(to.join(top).join(name), readable(table, &names).written()).await?;
            }
            self.write(exact.join(DATA).join(format!("{top}.json")), json(&copy)?).await?;
        }
        Ok(())
    }
}

fn names_in(copy: &DataCopy) -> impl Iterator<Item = (Uuid, String)> + '_ {
    let entities = copy.tables.iter().filter(|table| table.name == "entities");
    entities.flat_map(|table| &table.rows).filter_map(|row| {
        let row: BTreeMap<String, Value> = serde_json::from_str(row.get()).ok()?;
        Some((row.get("id")?.as_str()?.parse().ok()?, row.get("name")?.as_str()?.to_owned()))
    })
}

fn readable(table: &TableCopy, names: &HashMap<Uuid, String>) -> Table {
    let columns: Vec<&str> = table.columns.iter().map(|column| column.name.as_str()).collect();
    let rows = table.rows.iter().filter_map(|row| serde_json::from_str::<BTreeMap<String, Value>>(row.get()).ok());
    let rows: Vec<_> = rows.collect();
    // What a list or a project is called stands somewhere else.
    let own = |row: &BTreeMap<String, Value>| names.get(&row.get("id")?.as_str()?.parse().ok()?).cloned();
    let is_named = !columns.contains(&"name") && rows.iter().any(|row| own(row).is_some());
    let shown: Vec<&str> = columns.into_iter().filter(|column| *column != "id").collect();
    let heads = is_named.then(|| "Name".to_owned()).into_iter().chain(shown.iter().map(|column| in_words(column)));
    let mut readable = Table::new(&heads.collect::<Vec<_>>());
    for row in rows {
        let name = is_named.then(|| own(&row).unwrap_or_default());
        let cells = shown.iter().map(|column| row.get(*column).map(|value| cell(value, names)).unwrap_or_default());
        readable.add(name.into_iter().chain(cells));
    }
    readable
}

/// A value the way somebody reads it.
fn cell(value: &Value, names: &HashMap<Uuid, String>) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(text) => match text.parse().ok().and_then(|id: Uuid| names.get(&id)) {
            Some(name) => name.clone(),
            None => text.clone(),
        },
        Value::Array(values) if values.iter().all(|value| !value.is_object() && !value.is_array()) => {
            values.iter().map(|value| cell(value, names)).collect::<Vec<_>>().join(", ")
        }
        other => other.to_string(),
    }
}

/// `to_do_lists` is `To do lists`.
fn in_words(name: &str) -> String {
    let words = name.replace('_', " ");
    let mut letters = words.chars();
    letters.next().map(|first| first.to_uppercase().chain(letters).collect()).unwrap_or_default()
}

/// A table that every spreadsheet opens (RFC 4180).
pub struct Table {
    text: String,
    is_empty: bool,
}

impl Table {
    pub fn new(heads: &[impl AsRef<str>]) -> Self {
        // Without this mark, Excel takes every letter that is not English for two others.
        let mut table = Self { text: "\u{feff}".into(), is_empty: true };
        table.add(heads.iter().map(|head| head.as_ref().to_owned()));
        table.is_empty = true;
        table
    }

    pub fn add(&mut self, cells: impl IntoIterator<Item = String>) {
        let cells: Vec<String> = cells.into_iter().map(|cell| quoted(&cell)).collect();
        self.text += &cells.join(",");
        self.text += "\r\n";
        self.is_empty = false;
    }

    pub fn is_empty(&self) -> bool {
        self.is_empty
    }

    pub fn written(self) -> String {
        self.text
    }
}

/// Spreadsheets run what begins like a formula, and somebody outside may have written it.
fn quoted(cell: &str) -> String {
    let is_formula = cell.starts_with(['=', '@', '\t', '\r'])
        || cell.starts_with(['+', '-']) && cell.chars().any(|letter| letter.is_alphabetic() || letter == '(');
    let cell = if is_formula { format!("'{cell}") } else { cell.to_owned() };
    match cell.contains(['"', ',', '\n', '\r', ';']) {
        true => format!("\"{}\"", cell.replace('"', "\"\"")),
        false => cell,
    }
}

#[cfg(test)]
mod tests {
    use hub_client::protocol::data::ColumnCopy;
    use serde_json::value::RawValue;

    use super::*;

    #[test]
    fn people_read_names_and_not_ids() {
        let (list, leo) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let names = HashMap::from([(list, "Shopping".to_owned()), (leo, "Leo".to_owned())]);
        let column = |name: &str| ColumnCopy { name: name.into(), made: String::new() };
        let row = |row: String| RawValue::from_string(row).unwrap();
        let table = |name: &str, columns: &[&str], rows: Vec<String>| TableCopy {
            name: name.into(),
            about: String::new(),
            columns: columns.iter().map(|name| column(name)).collect(),
            rules: vec![],
            rows: rows.into_iter().map(row).collect(),
        };
        let to_dos = table(
            "to_dos",
            &["id", "list", "name", "who", "done_at", "people"],
            vec![format!(
                r#"{{"id": "{}", "list": "{list}", "name": "Milk, 2 l", "who": null, "done_at": null, "people": ["{leo}", "{leo}"]}}"#,
                Uuid::from_u128(3)
            )],
        );
        assert_eq!(
            readable(&to_dos, &names).written(),
            "\u{feff}List,Name,Who,Done at,People\r\nShopping,\"Milk, 2 l\",,,\"Leo, Leo\"\r\n"
        );
        let lists = table("to_do_lists", &["id", "kind"], vec![format!(r#"{{"id": "{list}", "kind": "shopping"}}"#)]);
        assert_eq!(readable(&lists, &names).written(), "\u{feff}Name,Kind\r\nShopping,shopping\r\n");
    }

    #[test]
    fn a_table_runs_nothing() {
        assert_eq!(quoted("=1+1"), "'=1+1");
        assert_eq!(quoted("-cmd|x"), "'-cmd|x");
        assert_eq!(quoted("+47 22 33"), "+47 22 33");
        assert_eq!(quoted("-5.2"), "-5.2");
        assert_eq!(quoted("say \"hi\""), "\"say \"\"hi\"\"\"");
    }
}
