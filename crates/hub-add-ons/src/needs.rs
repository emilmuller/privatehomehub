//! What a page uses that is not its own: which parts of the home, and what the database lets it do there for that.

use std::collections::BTreeSet;

use hub_home::{Lent, LentTable, Limits};
use hub_protocol::add_ons::{Area, Need};

use crate::tables::is_name;

/// What stands behind an [`Area`]: its kinds of things in `entities`, and its tables with the columns that count.
struct Behind {
    area: Area,
    kinds: &'static [&'static str],
    tables: &'static [(&'static str, &'static [&'static str])],
    /// Whether an add-on can be allowed to change it.
    can_change: bool,
}

/// Nothing in here is a secret that somebody would not expect: the address that a calendar comes from is left out.
const BEHIND: &[Behind] = &[
    Behind { area: Area::People, kinds: &["person"], tables: &[("people", &["id", "at_home"])], can_change: false },
    Behind { area: Area::Birthdays, kinds: &["person"], tables: &[("people", &["id", "at_home", "birthday"])], can_change: false },
    Behind {
        area: Area::Calendar,
        kinds: &["calendar", "event"],
        tables: &[
            ("calendars", &["id", "description", "color"]),
            (
                "events",
                &[
                    "id",
                    "calendar_id",
                    "starts",
                    "ends",
                    "time_zone",
                    "end_time_zone",
                    "repeat",
                    "skipped",
                    "series_id",
                    "original",
                    "location",
                    "notes",
                    "color",
                    "busy",
                    "status",
                ],
            ),
        ],
        can_change: false,
    },
    Behind { area: Area::ToDos, kinds: &["list"], tables: &[("to_do_lists", &[]), ("to_dos", &[])], can_change: true },
];

/// Kinds of things that belong to the hub, apart from those above. No add-on can call its own things that.
const OF_THE_HUB: &[&str] = &[
    "person",
    "organization",
    "calendar",
    "event",
    "folder",
    "file",
    "photo",
    "video",
    "enclosed",
    "part",
    "album",
    "device",
    "project",
    "paper",
    "memo",
    "place",
    "post",
    "chat",
    "message",
    "mail",
    "list",
    "feature_request",
];

/// Where every home keeps things of all kinds. Everybody gets to their own there without asking.
pub const SHARED: [&str; 2] = ["entities", "links"];

pub fn is_of_the_hub(kind: &str) -> bool {
    OF_THE_HUB.contains(&kind)
}

/// What the database has to allow for these.
pub fn lent(needs: &[Need]) -> Vec<Lent> {
    let behind = needs.iter().filter_map(|need| Some((need, BEHIND.iter().find(|one| one.area == need.area)?)));
    let lent = behind.map(|(need, behind)| {
        let table = |(name, columns): &(&str, &[&str])| LentTable {
            name: (*name).into(),
            columns: columns.iter().map(|column| (*column).into()).collect(),
        };
        Lent {
            kinds: behind.kinds.iter().map(|kind| (*kind).into()).collect(),
            tables: behind.tables.iter().map(table).collect(),
            can_change: need.changes && behind.can_change,
        }
    });
    lent.collect()
}

/// The same the other way round, for one that is there.
pub fn of_limits(limits: &Limits) -> Vec<Need> {
    let mut needs = Vec::new();
    for lent in &limits.lent {
        let is_this = |behind: &&Behind| {
            let names = lent.tables.iter().map(|table| (table.name.as_str(), table.columns.len()));
            names.eq(behind.tables.iter().map(|(name, columns)| (*name, columns.len())))
        };
        if let Some(behind) = BEHIND.iter().find(is_this) {
            needs.push(Need { area: behind.area, changes: lent.can_change });
        }
    }
    needs
}

/// What a page needs because of these tables and kinds, which are not its own. Or the first one that it cannot have in
/// another home.
pub fn needs(code: &str, tables: &BTreeSet<String>, kinds: &BTreeSet<String>) -> Result<Vec<Need>, String> {
    let mut areas = BTreeSet::new();
    let has_birthday = words(code).any(|word| word == "birthday");
    for table in tables.iter().filter(|table| !SHARED.contains(&table.as_str())) {
        let behind = BEHIND.iter().find(|behind| behind.tables.iter().any(|(name, _)| name == table));
        areas.insert(match behind.map(|behind| behind.area) {
            Some(Area::People) if has_birthday => Area::Birthdays,
            Some(area) => area,
            None if table == "notices" => return Err("notifications".into()),
            None => return Err(table.replace('_', " ")),
        });
    }
    for kind in kinds {
        let behind = BEHIND.iter().find(|behind| behind.kinds.contains(&kind.as_str()));
        match behind.map(|behind| behind.area) {
            // Birthdays come with the names of those who have them.
            Some(Area::People) if areas.contains(&Area::Birthdays) => {}
            Some(area) => drop(areas.insert(area)),
            None => return Err(format!("things of the kind {kind}")),
        }
    }
    let changes = |area: Area| {
        let behind = BEHIND.iter().find(|behind| behind.area == area);
        behind.is_some_and(|behind| behind.tables.iter().any(|(table, _)| is_changed(code, table)))
    };
    let needs: Vec<Need> = areas.into_iter().map(|area| Need { area, changes: changes(area) }).collect();
    let is_too_much = |need: &&Need| need.changes && !BEHIND.iter().any(|one| one.area == need.area && one.can_change);
    match needs.iter().find(is_too_much) {
        Some(need) => Err(format!("changes to {}", need.area)),
        None => Ok(needs),
    }
}

fn words(code: &str) -> impl Iterator<Item = String> + '_ {
    code.split(|c: char| !(c.is_alphanumeric() || c == '_')).filter(|word| !word.is_empty()).map(str::to_lowercase)
}

/// Whether a statement in this program adds, changes or deletes rows there.
fn is_changed(code: &str, table: &str) -> bool {
    let words: Vec<String> = words(code).collect();
    words.windows(3).any(|three| {
        let [a, b, c] = three else { return false };
        (c == table && matches!((a.as_str(), b.as_str()), ("insert" | "merge", "into") | ("delete", "from")))
            || (b == table && a == "update")
            || (c == table && a == "update" && b == "only")
    })
}

/// The kinds of things that a program names, such as `plant` in `insert into entities (kind, name) values ('plant', …)`.
/// `known` are those that are there already: one of them counts wherever it stands.
pub fn kinds_in(code: &str, known: &BTreeSet<String>) -> BTreeSet<String> {
    if !words(code).any(|word| word == "entities") {
        return BTreeSet::new();
    }
    let mut kinds: BTreeSet<String> = known
        .iter()
        .filter(|kind| !is_of_the_hub(kind))
        .filter(|kind| ["'", "\"", "`"].iter().any(|quote| code.contains(&format!("{quote}{kind}{quote}"))))
        .cloned()
        .collect();
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    for (at, _) in code.match_indices("kind") {
        let (before, after) = (&code[..at], &code[at + "kind".len()..]);
        if before.ends_with(is_word) || after.starts_with(is_word) {
            continue;
        }
        let after = after.trim_start();
        let compared = ["=", "<>", "!="].iter().find_map(|sign| after.strip_prefix(sign));
        let listed = || {
            let rest = after.strip_prefix("not ").unwrap_or(after).trim_start().strip_prefix("in")?;
            rest.trim_start().strip_prefix('(')?.split_once(')').map(|(list, _)| list)
        };
        if let Some(rest) = compared {
            let rest = rest.trim_start();
            let rest = rest.strip_prefix("any").map_or(rest, str::trim_start);
            kinds.extend(first_text(rest.trim_start_matches('(')));
        } else if let Some(list) = listed() {
            kinds.extend(list.split(',').filter_map(|one| first_text(one.trim())));
        } else {
            kinds.extend(inserted(before, after));
        }
    }
    kinds.retain(|kind| is_name(kind));
    kinds
}

/// The text at the very beginning, if there is one.
fn first_text(words: &str) -> Option<String> {
    words.strip_prefix('\'')?.split_once('\'').map(|(text, _)| text.to_owned())
}

/// What an `insert` puts into the column that stands between these two.
fn inserted(before: &str, after: &str) -> Option<String> {
    let (_, list) = before.rsplit_once('(')?;
    if list.contains(')') || !list.chars().all(|c| c.is_alphanumeric() || " ,_\n\r\t".contains(c)) {
        return None;
    }
    let place = list.matches(',').count();
    let rest = after.split_once(')')?.1.trim_start();
    let lower = rest.get(..6)?.to_lowercase();
    let rest = match lower.as_str() {
        "values" => rest[6..].trim_start().strip_prefix('(')?,
        "select" => &rest[6..],
        _ => return None,
    };
    first_text(nth(rest, place)?.trim())
}

/// One of several expressions with commas between them.
fn nth(words: &str, place: usize) -> Option<&str> {
    let (mut depth, mut is_text, mut count, mut start) = (0, false, 0, 0);
    for (at, c) in words.char_indices() {
        match c {
            '\'' => is_text = !is_text,
            _ if is_text => {}
            '(' | '{' | '[' => depth += 1,
            ')' | '}' | ']' if depth > 0 => depth -= 1,
            ')' => return (count == place).then(|| &words[start..at]),
            ',' if depth == 0 => {
                if count == place {
                    return Some(&words[start..at]);
                }
                (count, start) = (count + 1, at + 1);
            }
            _ => {}
        }
    }
    (count == place).then(|| &words[start..])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(names: &[&str]) -> BTreeSet<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn kinds_are_found_where_they_stand() {
        let code = r#"
            const plants = sql`select e.id, e.name from entities e join plants using (id) where e.kind = 'plant'`;
            sql`insert into entities (id, kind, name) values (${id}, 'watering_can', ${name})`;
            sql`with new as (insert into entities (kind, name) select 'pot', ${name} returning id) select 1`;
            const all = sql`select * from entities where kind in ('seed', 'pot') and name <> 'open'`;
            const KIND = "gardener"; const kindness = 'x';
            sql`select from entities where kind = ${KIND}`;
        "#;
        let known = set(&["gardener", "person", "car"]);
        assert_eq!(kinds_in(code, &known), set(&["gardener", "plant", "pot", "seed", "watering_can"]));
        assert_eq!(kinds_in("sql`select kind from to_do_lists where kind = 'shopping'`", &known), set(&[]));
    }

    #[test]
    fn needs_are_what_the_program_does() {
        let code =
            "sql`select birthday from people`; sql`update to_dos set done_at = now()`; sql`select 1 from events`";
        let needs_of = |tables: &[&str], kinds: &[&str]| needs(code, &set(tables), &set(kinds));
        let found = needs_of(&["people", "to_dos", "events", "entities"], &["person"]).unwrap();
        let words: Vec<String> = found.iter().map(ToString::to_string).collect();
        assert_eq!(words, ["View birthdays", "View events in the calendar", "View and edit to-do lists"]);
        assert_eq!(needs_of(&["photos"], &[]), Err("photos".into()));
        assert_eq!(needs_of(&["entities"], &["memo"]), Err("things of the kind memo".into()));
        assert!(needs("sql`delete from events`", &set(&["events"]), &set(&[])).is_err());
    }

    #[test]
    fn whoever_only_looks_changes_nothing() {
        let looks = lent(&[Need { area: Area::ToDos, changes: false }, Need { area: Area::Calendar, changes: true }]);
        assert!(looks.iter().all(|lent| !lent.can_change));
        assert!(lent(&[Need { area: Area::ToDos, changes: true }])[0].can_change);
    }
}
