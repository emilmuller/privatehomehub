//! Rows of any table as things that people know.
//!
//! Most things have their name in `entities` and the rest in a table of their own, so rows are put together by the thing
//! they are about. A table that the assistant made works the same way.

use std::collections::{HashMap, HashSet};

use hub_dates::{repeats_in, written_time};
use hub_home::undo::NewTable;
use hub_protocol::changes::{ChangedThing, Field, How, Said};
use hub_words::{capital, cut, plain};
use jiff::{
    civil::{Date, Time},
    tz::TimeZone,
};
use serde_json::{Map, Value};
use uuid::Uuid;

use crate::Over;

/// What the database knows about the things in some rows.
#[derive(Default)]
pub struct Names {
    /// Their kind and their name.
    pub of: HashMap<Uuid, (String, String)>,
    /// The first versions of what is in [`VERSIONS`].
    pub first_versions: HashSet<Uuid>,
}

type Columns = Map<String, Value>;

/// Longer texts are cut.
const LONGEST: usize = 200;

/// A row that somebody has changed.
pub struct Row {
    pub table: String,
    was: Option<Columns>,
    became: Option<Columns>,
}

/// The columns that say what a row is called. The first one that is there does.
const NAMES: &[&str] = &["name", "title", "what", "text"];

/// Nobody reads these.
const HIDDEN: &[&str] = &[
    "id",
    "kind",
    "version",
    "uid",
    "file",
    "created_at",
    "updated_at",
    "added_by",
    "changed_at",
    "edited_at",
    "modified_at",
    "added_at",
    "created_by",
    "made_by",
    "by_assistant",
    "original",
    "series_id",
    "first_due",
    "moved_from",
    "turn_of",
    "away",
    "by_hand",
    "repeat_of",
    "copy_of",
    "screen",
    "automation",
    "brings",
    "code",
    "removed",
    "undone_at",
    "rank",
    "chosen",
];

/// What the hub remembers for itself about something. It is undone with the rest, but tells people nothing.
const UNSAID: &[&str] = &[
    "followed_calendars",
    "imported_events",
    "connected_calendars",
    "connected_events",
    "paper_proposals",
    "to_do_sources",
    "to_do_trips",
];

/// Nothing is said about a document but that somebody deleted it. What else happens to one is how the hub reads it.
const DOCUMENT: &str = "paper";

/// What says most about something, in this order. When it is new or gone, nothing else is said about it.
const TELLING: &[&str] = &["starts", "due", "birthday", "phones", "calendar_id", "list", "who"];

/// How people call what is in these columns. Others are called what they are called.
const FIELDS: &[(&str, &str)] = &[
    ("about", "Description"),
    ("busy", "Busy"),
    ("calendar_id", "Calendar"),
    ("content", "Contents"),
    ("done_at", "Completed"),
    ("done_by", "Completed by"),
    ("emails", "Email"),
    ("ends", "End"),
    ("end_time_zone", "Time zone"),
    ("every", "Repeats"),
    ("is_on", "On"),
    ("links", "Website"),
    ("people", "Assignees"),
    ("part", "Controlled by"),
    ("phones", "Phone"),
    ("addresses", "Address"),
    ("repeat", "Repeats"),
    ("skipped", "Deleted occurrences"),
    ("starts", "Start"),
    ("who", "Assigned to"),
    ("why", "Reason"),
];

/// Tables with what is on a day, see [`Told::over`].
pub const DATED: [&str; 2] = ["events", "to_dos"];

/// Tables whose rows have no kind in `entities`.
const KINDS: &[(&str, &str)] =
    &[("to_dos", "task"), ("screens", "page"), ("house_automations", "automation"), ("customizations", "app menu")];

/// Tables in which every version of something is a row, and the column that says of what.
pub const VERSIONS: [(&str, &str); 2] = [("screens", "screen"), ("house_automations", "automation")];

/// The column that says of what the rows in such a table are versions.
fn versions_of(table: &str) -> Option<&'static str> {
    VERSIONS.iter().find(|(known, _)| *known == table).map(|(_, column)| *column)
}

/// What the rows of one deed that belong together are about.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum About {
    Thing(Uuid),
    /// A row with a name of its own.
    Row(Uuid),
    Table,
}

impl Row {
    pub fn read(change: &hub_home::undo::Change) -> Self {
        let columns = |text: &Option<String>| serde_json::from_str(text.as_deref()?).ok();
        Self { table: change.table.clone(), was: columns(&change.was), became: columns(&change.became) }
    }

    /// The row as it is now, or as it was in the end.
    fn last(&self) -> Option<&Columns> {
        self.became.as_ref().or(self.was.as_ref())
    }

    /// Whatever may have a name.
    pub fn mentions(&self) -> impl Iterator<Item = Uuid> + '_ {
        let values = [&self.was, &self.became].into_iter().flatten().flat_map(Map::values);
        // Several can be in one column, such as those who take turns.
        values.flat_map(|value| value.as_array().map_or(std::slice::from_ref(value), Vec::as_slice)).filter_map(id)
    }

    /// All days that it says something about, before and after.
    pub fn days(&self, zone: &TimeZone) -> impl Iterator<Item = Date> {
        let columns = [&self.was, &self.became].into_iter().flatten().flatten();
        columns.filter(|(column, _)| !HIDDEN.contains(&column.as_str())).filter_map(|(_, value)| {
            let text = value.as_str()?;
            text.parse().ok().filter(|_| text.len() == 10).or_else(|| Some(written_time(text, zone)?.date()))
        })
    }

    /// What would only happen once, on a day that is over already, with this day.
    fn long_over(&self, today: Date) -> Option<(Uuid, Option<String>, Date)> {
        let columns = self.became.as_ref()?;
        let (begins, ends) = match self.table.as_str() {
            "events" => ("starts", "ends"),
            "to_dos" => ("due", "due"),
            _ => return None,
        };
        let is_done = columns.get("done_at").is_some_and(|value| !is_empty(value));
        let goes_on = columns.get("repeat").is_some_and(|value| !is_empty(value));
        // Whoever changes one time of something that repeats has found it on that day.
        let is_one_of_many = columns.get("series_id").is_some_and(|value| !is_empty(value));
        if is_done || goes_on || is_one_of_many {
            return None;
        }
        let day = |of: &Columns, column: &str| of.get(column)?.as_str()?.get(..10)?.parse::<Date>().ok();
        let is_over = |of: &Columns| day(of, ends).or_else(|| day(of, begins)).is_some_and(|day| day < today);
        // What was over before is only corrected.
        if !is_over(columns) || self.was.as_ref().is_some_and(is_over) {
            return None;
        }
        let name = columns.get("name").and_then(Value::as_str).map(str::to_owned);
        Some((id(columns.get("id")?)?, name, day(columns, begins)?))
    }

    fn about(&self, names: &Names) -> About {
        let Some(columns) = self.last() else { return About::Table };
        let of = |column: &str| columns.get(column).and_then(id);
        let is_person = |id: Uuid| names.of.get(&id).is_some_and(|(kind, _)| kind == "person");
        match self.table.as_str() {
            // Somebody attends an event, and that is a change of the event.
            "links" => match (of("from_id"), of("to_id")) {
                (Some(from), Some(to)) if is_person(from) => About::Thing(to),
                (Some(from), _) => About::Thing(from),
                _ => About::Table,
            },
            "entities" => of("id").map_or(About::Table, About::Thing),
            table if let Some(column) = versions_of(table) => of(column).map_or(About::Table, About::Row),
            _ => match of("id") {
                Some(id) if names.of.contains_key(&id) => About::Thing(id),
                Some(id) => About::Row(id),
                // Such as what belongs to a project.
                None => {
                    let mut ids = of("thing_id").into_iter().chain(columns.values().filter_map(id));
                    let known = ids.find(|id| names.of.contains_key(id));
                    known.map_or(About::Table, About::Thing)
                }
            },
        }
    }
}

fn id(value: &Value) -> Option<Uuid> {
    value.as_str().filter(|text| text.len() == 36)?.parse().ok()
}

/// All that these rows are about, with what matters most in front. Nothing if people would not recognize any of it.
pub fn things(rows: &[Row], names: &Names, zone: &TimeZone) -> Vec<ChangedThing> {
    let mut order: Vec<(String, About)> = Vec::new();
    let mut of: HashMap<(String, About), Vec<&Row>> = HashMap::new();
    for row in rows.iter().filter(|row| !UNSAID.contains(&row.table.as_str())) {
        let about = row.about(names);
        // The rows of a thing are in several tables, and those of a table are not all the same thing.
        let key = match about {
            About::Thing(_) => (String::new(), about),
            _ => (row.table.clone(), about),
        };
        if !of.contains_key(&key) {
            order.push(key.clone());
        }
        of.entry(key).or_default().push(row);
    }
    let things = order.iter().filter_map(|key| thing(&key.0, &key.1, &of[key], names, zone));
    let mut things: Vec<ChangedThing> = things.collect();
    // A new list matters more than what is on it.
    things.sort_by_key(|thing| {
        let is_part = KINDS.iter().any(|(_, kind)| *kind == thing.kind);
        (thing.how == How::Changed, is_part)
    });
    things
}

fn thing(table: &str, about: &About, rows: &[&Row], names: &Names, zone: &TimeZone) -> Option<ChangedThing> {
    let text = |columns: &Columns, column: &str| columns.get(column).and_then(Value::as_str).map(str::to_owned);
    let (id, is_main): (Option<Uuid>, fn(&Row) -> bool) = match about {
        About::Thing(id) => (Some(*id), |row| row.table == "entities"),
        About::Row(id) => (Some(*id), |_| true),
        About::Table => (None, |_| false),
    };
    let main: Vec<&&Row> = rows.iter().filter(|row| is_main(row)).collect();
    let last = main.last().and_then(|row| row.last());
    let known = id.and_then(|id| names.of.get(&id));
    let kind = match KINDS.iter().find(|(known, _)| *known == table) {
        Some((_, kind)) => (*kind).to_owned(),
        None => {
            let own = last.filter(|_| table.is_empty()).and_then(|columns| text(columns, "kind"));
            own.or_else(|| known.map(|(kind, _)| kind.clone())).unwrap_or_else(|| singular(table))
        }
    };
    if kind == DOCUMENT && main.last().is_none_or(|row| row.became.is_some()) {
        return None;
    }
    let named = |columns: &Columns| NAMES.iter().find_map(|column| text(columns, column));
    let name = last.and_then(named).or_else(|| known.map(|(_, name)| name.clone())).unwrap_or_default();
    let how = match (main.first(), main.last()) {
        (Some(first), Some(last)) => match (&first.was, &last.became) {
            (None, None) => return None,
            // One occurrence of an event that repeats is a row of its own.
            (None, Some(_)) if rows.iter().any(|row| is_occurrence(row)) => How::Changed,
            (None, Some(_)) => How::Added,
            (Some(_), None) => How::Deleted,
            (Some(_), Some(_)) => How::Changed,
        },
        _ => How::Changed,
    };
    let is_taken_out =
        |row: &Row| row.became.as_ref().is_some_and(|columns| columns.get("removed") == Some(&true.into()));
    let has_versions = versions_of(table).is_some();
    let how = match main.last() {
        Some(row) if has_versions && is_taken_out(row) => How::Deleted,
        _ if has_versions && !is_first_version(rows, names) => How::Changed,
        // The apps show all of them together.
        _ if table == "customizations" => How::Changed,
        _ => how,
    };
    let fields = fields(id, rows, how, names, zone);
    // Such as the time at which something was looked at.
    if how == How::Changed && fields.is_empty() {
        return None;
    }
    // Without a name, nobody knows what it is, unless its kind says so.
    let is_unnamed = name.trim().is_empty() && kind.trim().is_empty();
    (!is_unnamed).then(|| ChangedThing { id, kind, name: cut(name.trim(), LONGEST), how, fields })
}

/// A table that is not there yet, and what would be in it. Nobody knows what belongs in there, so each row says all of it.
pub fn new_table(table: &NewTable, rows: &[Row], names: &Names, zone: &TimeZone) -> Vec<ChangedThing> {
    let about = table.about.as_deref().map(str::trim).filter(|about| !about.is_empty());
    let contains =
        about.map(|about| Field { name: "Contains".into(), was: None, became: Some(Said::Text(cut(about, LONGEST))) });
    let itself = ChangedThing {
        id: None,
        kind: "table".into(),
        name: label(&table.name),
        how: How::Added,
        fields: contains.into_iter().collect(),
    };
    let what = |row: &Row| {
        let about = match row.about(names) {
            About::Thing(id) => Some(id),
            About::Row(_) | About::Table => None,
        };
        let mut fields = fields(about, &[row], How::Changed, names, zone);
        // It belongs to something that people know, such as the shoe size of somebody.
        if let Some((id, (kind, name))) = about.and_then(|id| Some((id, names.of.get(&id)?))) {
            return ChangedThing { id: Some(id), kind: kind.clone(), name: name.clone(), how: How::Changed, fields };
        }
        let columns = row.last();
        let name = NAMES.iter().find_map(|column| {
            let name = columns?.get(*column)?.as_str()?.trim();
            (!name.is_empty()).then(|| (label(column), cut(name, LONGEST)))
        });
        let name = name.map(|(label, name)| {
            fields.retain(|field| field.name != label);
            name
        });
        ChangedThing { id: None, kind: singular(&table.name), name: name.unwrap_or_default(), how: How::Added, fields }
    };
    [itself].into_iter().chain(rows.iter().map(what)).collect()
}

fn is_occurrence(row: &Row) -> bool {
    row.table == "events" && row.last().is_some_and(|columns| columns.get("series_id").is_some_and(|id| !id.is_null()))
}

fn is_first_version(rows: &[&Row], names: &Names) -> bool {
    let id = |row: &&Row| row.last()?.get("id").and_then(id);
    rows.iter().filter_map(id).any(|id| names.first_versions.contains(&id))
}

/// What is different in all of these rows together, which are about the thing with this id.
fn fields(about: Option<Uuid>, rows: &[&Row], how: How, names: &Names, zone: &TimeZone) -> Vec<Field> {
    let mut all: Vec<Field> = Vec::new();
    let nothing = Columns::new();
    for row in rows {
        if row.table == "links" {
            let other = |columns: &Columns| {
                let ends = ["from_id", "to_id"].map(|column| columns.get(column).and_then(id));
                let known = ends.into_iter().flatten().filter_map(|id| names.of.get(&id));
                known.min_by_key(|(kind, _)| kind != "person").cloned()
            };
            let Some((kind, name)) = row.last().and_then(other) else { continue };
            let label = if kind == "person" { "People" } else { "Linked to" };
            let said = Some(Said::Text(name));
            let (was, became) = if row.became.is_some() { (None, said) } else { (said, None) };
            all.push(Field { name: label.into(), was, became });
            continue;
        }
        let (was, became) = (row.was.as_ref().unwrap_or(&nothing), row.became.as_ref().unwrap_or(&nothing));
        let mut columns: Vec<&String> =
            was.keys().chain(became.keys().filter(|column| !was.contains_key(*column))).collect();
        columns.retain(|column| {
            let is_hidden = HIDDEN.contains(&column.as_str()) || column.as_str() == "name" && how != How::Changed;
            let counts = how == How::Changed || TELLING.contains(&column.as_str());
            let [was, became] = [was, became].map(|columns| columns.get(*column).unwrap_or(&Value::Null));
            // Such as the file in the row that says to which project it belongs.
            let is_itself = [was, became].into_iter().filter_map(id).any(|id| Some(id) == about);
            !is_hidden && counts && !is_itself && was != became && !(is_empty(was) && is_empty(became))
        });
        // What says most comes first.
        columns.sort_by_key(|column| TELLING.iter().position(|one| one == column).unwrap_or(TELLING.len()));
        for column in columns {
            let say = |columns: &Columns| {
                let value = columns.get(column)?;
                match repeats_in(value, first_day(columns)) {
                    Some(repeats) => (!repeats.words.is_empty()).then_some(Said::Text(repeats.words)),
                    None => said(column, value, names, zone),
                }
            };
            let field = Field { name: label(column), was: say(was), became: say(became) };
            // Two versions of the same thing are one change.
            match all.iter_mut().find(|known| known.name == field.name && row.table != "links") {
                Some(known) if known.name != "People" => known.became = field.became,
                _ => all.push(field),
            }
        }
    }
    all.retain(|field| field.was.is_none() && field.became.is_none() || field.was != field.became);
    all
}

/// What is new or was moved, although its day is over already.
pub fn long_over(rows: &[Row], names: &Names, today: Date) -> Vec<Over> {
    let over = rows.iter().filter_map(|row| row.long_over(today));
    over.map(|(id, name, on)| {
        // An event has its name in another row.
        let name = name.or_else(|| Some(names.of.get(&id)?.1.clone())).unwrap_or_default();
        Over { id, name, on }
    })
    .collect()
}

/// The day from which the repeats of a row are counted.
fn first_day(row: &Columns) -> Option<Date> {
    ["first_due", "starts", "due"].iter().find_map(|column| row.get(*column)?.as_str()?.get(..10)?.parse().ok())
}

/// A text that was never filled in and one that is empty are the same to people.
fn is_empty(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::String(text) => text.trim().is_empty(),
        Value::Array(all) => all.is_empty(),
        Value::Object(all) => all.is_empty(),
        Value::Bool(_) | Value::Number(_) => false,
    }
}

fn said(column: &str, value: &Value, names: &Names, zone: &TimeZone) -> Option<Said> {
    let text = match value {
        Value::Null | Value::Object(_) => return (column == "done_at").then(|| Said::Text("No".into())),
        _ if column == "done_at" => "Yes".into(),
        Value::Bool(is_so) => if *is_so { "Yes" } else { "No" }.into(),
        Value::Number(number) => match number.as_f64() {
            Some(digits) if number.is_f64() => plain(digits),
            _ => number.to_string(),
        },
        Value::Array(all) => {
            // Such as phone numbers with what they are.
            let one = |value: &Value| match value {
                value if id(value).is_some() => Some(names.of.get(&id(value)?)?.1.clone()),
                Value::String(text) => {
                    Some(written_time(text, zone).map_or_else(|| text.clone(), |time| time.date().to_string()))
                }
                value => value.get("value")?.as_str().map(str::to_owned),
            };
            all.iter().filter_map(one).collect::<Vec<_>>().join(", ")
        }
        Value::String(text) => match id(value) {
            Some(id) => names.of.get(&id)?.1.clone(),
            None => {
                if let Ok(day) = text.parse::<Date>()
                    && text.len() == 10
                {
                    return Some(Said::Day(day));
                }
                match written_time(text, zone) {
                    // Whole days begin at midnight.
                    Some(time) if time.time() == Time::midnight() => return Some(Said::Day(time.date())),
                    Some(time) => return Some(Said::Time(time)),
                    // The database writes the seconds as well.
                    None if column == "time" => {
                        text.parse::<Time>().map_or_else(|_| text.clone(), |time| time.strftime("%H:%M").to_string())
                    }
                    None => text.trim().to_owned(),
                }
            }
        },
    };
    (!text.is_empty()).then(|| Said::Text(cut(&text, LONGEST)))
}

/// Such as `Time zone` for `time_zone`.
fn label(column: &str) -> String {
    if let Some((_, label)) = FIELDS.iter().find(|(name, _)| *name == column) {
        return (*label).into();
    }
    capital(&column.trim_end_matches("_id").replace('_', " "))
}

/// Such as `wine cellar` for `wine_cellars`.
fn singular(table: &str) -> String {
    let words = table.replace('_', " ");
    match words.strip_suffix("ies") {
        Some(rest) => format!("{rest}y"),
        None => words.strip_suffix('s').filter(|rest| !rest.ends_with('s')).unwrap_or(&words).to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use hub_home::undo::Change;
    use serde_json::json;

    use super::*;

    fn row(table: &str, was: Value, became: Value) -> Row {
        let text = |value: Value| (!value.is_null()).then(|| value.to_string());
        Row::read(&Change { table: table.into(), was: text(was), became: text(became) })
    }

    fn names(all: &[(u128, &str, &str)]) -> Names {
        let of = all.iter().map(|(id, kind, name)| (Uuid::from_u128(*id), ((*kind).into(), (*name).into())));
        Names { of: of.collect(), ..Names::default() }
    }

    fn id(number: u128) -> Value {
        Uuid::from_u128(number).to_string().into()
    }

    /// Such as `added event Dentist, Start: 2027-01-06T14:15:00`.
    fn told(rows: &[Row], names: &Names) -> Vec<String> {
        tell(things(rows, names, &TimeZone::get("Europe/Oslo").unwrap()))
    }

    fn tell(things: Vec<ChangedThing>) -> Vec<String> {
        let said = |said: &Option<Said>| match said {
            None => String::new(),
            Some(Said::Text(text)) => text.clone(),
            Some(Said::Day(day)) => day.to_string(),
            Some(Said::Time(time)) => time.to_string(),
        };
        let field = |field: &Field| format!(", {}: {}>{}", field.name, said(&field.was), said(&field.became));
        let told = |thing: ChangedThing| {
            let how = format!("{:?}", thing.how).to_lowercase();
            format!("{how} {} {}{}", thing.kind, thing.name, thing.fields.iter().map(field).collect::<String>())
        };
        things.into_iter().map(told).collect()
    }

    #[test]
    fn a_task_says_how_it_repeats_and_who_takes_turns() {
        let names = names(&[(3, "person", "Leo"), (4, "person", "Emma")]);
        let task = |more: Value| {
            let mut task = json!({ "id": id(5), "name": "Bins", "due": "2027-01-02", "people": null, "repeat": null });
            task.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            task
        };
        let weekly = json!({ "type": "rule", "rule": "FREQ=WEEKLY;BYDAY=SA", "after_done": true });
        let changed = task(json!({ "people": [id(3), id(4)], "repeat": weekly, "moved_from": "2027-01-01" }));
        assert_eq!(
            told(&[row("to_dos", task(json!({})), changed)], &names),
            ["changed task Bins, Assignees: >Leo, Emma, Repeats: >1 week after completion"]
        );
    }

    #[test]
    fn what_is_put_on_a_day_that_is_over_stands_out() {
        let names = names(&[(1, "event", "Plumber")]);
        let event = |starts: &str, repeat: Value| json!({ "id": id(1), "starts": starts, "ends": starts, "repeat": repeat, "notes": "" });
        let task = |due: &str, done: Value| json!({ "id": id(5), "name": "Bins", "due": due, "done_at": done });
        let over = |table: &str, was: Value, became: Value| {
            let all = long_over(&[row(table, was, became)], &names, "2026-12-27".parse().unwrap());
            all.into_iter().map(|one| format!("{} {}", one.name, one.on)).collect::<Vec<_>>()
        };
        let past = event("2026-01-11T09:00:00", Value::Null);
        assert_eq!(over("events", Value::Null, past.clone()), ["Plumber 2026-01-11"]);
        assert_eq!(over("events", event("2027-01-11T09:00:00", Value::Null), past.clone()), ["Plumber 2026-01-11"]);
        assert_eq!(over("to_dos", Value::Null, task("2026-01-11", Value::Null)), ["Bins 2026-01-11"]);
        let mut noted = past.clone();
        noted["notes"] = "Ask for the bill".into();
        let mut one_of_many = past.clone();
        one_of_many["series_id"] = id(7).to_string().into();
        for (table, was, became) in [
            ("events", Value::Null, one_of_many),
            ("events", Value::Null, event("2026-12-27T09:00:00", Value::Null)),
            ("events", Value::Null, event("2026-01-05T09:00:00", json!({ "type": "rule", "rule": "FREQ=WEEKLY" }))),
            ("events", past.clone(), noted),
            ("events", past.clone(), event("2026-01-12T10:00:00", Value::Null)),
            ("events", past, Value::Null),
            ("to_dos", Value::Null, task("2026-01-11", "2026-01-12T08:00:00+00:00".into())),
        ] {
            assert!(over(table, was.clone(), became.clone()).is_empty(), "{was} {became}");
        }
    }

    #[test]
    fn an_event_is_one_thing_in_several_tables() {
        let names = names(&[(1, "event", "Dentist"), (2, "calendar", "Family"), (3, "person", "Leo")]);
        let entity =
            json!({ "id": id(1), "kind": "event", "name": "Dentist", "created_at": "2027-01-02T10:00:00+00:00" });
        let event = json!({ "id": id(1), "calendar_id": id(2), "starts": "2027-01-06T14:15:00", "notes": "" });
        let link = json!({ "id": id(9), "from_id": id(3), "relation": "attends", "to_id": id(1) });
        let added = [
            row("entities", Value::Null, entity.clone()),
            row("events", Value::Null, event.clone()),
            row("links", Value::Null, link),
        ];
        assert_eq!(
            told(&added, &names),
            ["added event Dentist, Start: >2027-01-06T14:15:00, Calendar: >Family, People: >Leo"]
        );

        let mut later = event.clone();
        later["starts"] = "2027-01-07T00:00:00".into();
        later["version"] = 2.into();
        assert_eq!(
            told(&[row("events", event.clone(), later)], &names),
            ["changed event Dentist, Start: 2027-01-06T14:15:00>2027-01-07"]
        );
        let mut counted = event.clone();
        counted["version"] = 3.into();
        assert!(told(&[row("events", event.clone(), counted)], &names).is_empty());
        let mut unfilled = event.clone();
        unfilled["notes"] = Value::Null;
        assert!(told(&[row("events", event, unfilled)], &names).is_empty());
        // It was there only for a moment.
        assert!(
            told(&[row("entities", Value::Null, entity.clone()), row("entities", entity, Value::Null)], &names)
                .is_empty()
        );
    }

    #[test]
    fn lists_come_before_what_is_on_them() {
        let names = names(&[(1, "list", "Groceries"), (4, "person", "Anna")]);
        let task = |name: &str, done: Value| json!({ "id": id(5), "list": id(1), "name": name, "who": id(4), "done_at": done });
        let list = json!({ "id": id(1), "kind": "list", "name": "Groceries" });
        let all = [row("to_dos", task("Milk", Value::Null), Value::Null), row("entities", list, Value::Null)];
        assert_eq!(
            told(&all, &names),
            ["deleted list Groceries", "deleted task Milk, List: Groceries>, Assigned to: Anna>"]
        );
        let done = row("to_dos", task("Milk", Value::Null), task("Milk", "2027-01-02T10:00:00+00:00".into()));
        assert_eq!(told(&[done], &names), ["changed task Milk, Completed: No>Yes"]);
    }

    #[test]
    fn tables_of_the_assistant_work_too() {
        let cellar = |bottles: u32| json!({ "id": id(7), "name": "Barolo", "bottles_left": bottles, "opened": "2027-01-02T23:30:00+00:00" });
        assert_eq!(
            told(&[row("wine_bottles", cellar(3), cellar(2))], &Names::default()),
            ["changed wine bottle Barolo, Bottles left: 3>2"]
        );
        let names_of_projects = names(&[(1, "file", "Plan.pdf"), (2, "project", "Bathroom")]);
        let member = json!({ "project_id": id(2), "thing_id": id(1), "added_at": "2027-01-02T10:00:00+00:00" });
        let told_of_it = told(&[row("project_things", Value::Null, member)], &names_of_projects);
        assert_eq!(told_of_it, ["changed file Plan.pdf, Project: >Bathroom"]);
        let table =
            NewTable { name: "shoe_sizes".into(), about: Some("Who wears which size".into()), ..NewTable::default() };
        let rows = [
            row("shoe_sizes", Value::Null, json!({ "id": id(3), "shoes": "29", "note": null })),
            row("shoe_sizes", Value::Null, json!({ "id": 1, "name": "Guests", "shoes": "42" })),
        ];
        let known = names(&[(3, "person", "Leo")]);
        assert_eq!(
            tell(new_table(&table, &rows, &known, &TimeZone::UTC)),
            [
                "added table Shoe sizes, Contains: >Who wears which size",
                "changed person Leo, Shoes: >29",
                "added shoe size Guests, Shoes: >42"
            ]
        );
        let phones = |number: &str| json!({ "id": id(8), "phones": [{ "label": "Work", "value": number }] });
        let names = names(&[(8, "organization", "City Clinic")]);
        let told = told(&[row("organizations", phones("1"), phones("2"))], &names);
        assert_eq!(told, ["changed organization City Clinic, Phone: 1>2"]);
    }
}
