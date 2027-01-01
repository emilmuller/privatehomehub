use std::{collections::HashSet, iter::Peekable};

use sqlx::migrate::Migrator;
use tokio::sync::Mutex;

use crate::{Home, Part, Result};

/// A table that people have a use for, in words for them. Its comment in the database is for the AI, which writes statements
/// and has to know more. A table of the hub without this is one that the hub keeps for itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ForPeople {
    pub table: &'static str,
    pub title: &'static str,
    pub about: &'static str,
    /// What is in its rows, as in `entities.kind`. The apps have an icon for it.
    pub kind: &'static str,
}

/// Whether this is one of the hub's notes about its own tables, such as `_calendar_migrations`. They are about the whole
/// database, so they have no `seen_by`.
pub fn is_nobodys(table: &str) -> bool {
    table.starts_with('_')
}

/// The tables that a feature brings into the hub's database.
pub struct Tables {
    migrations: fn() -> Migrator,
    list: &'static str,
    needed: &'static [Part],
    for_people: &'static [ForPeople],
    /// Only one at a time, so that nobody sees half of it.
    turn: Mutex<()>,
}

impl Tables {
    /// `list` is the table in which the feature keeps track of what it has done, see [`Home::update`]. The hub relies on
    /// what is `needed`.
    pub const fn new(migrations: fn() -> Migrator, list: &'static str, needed: &'static [Part]) -> Self {
        Self { migrations, list, needed, for_people: &[], turn: Mutex::const_new(()) }
    }

    /// Says which of them people have a use for.
    pub const fn for_people(mut self, tables: &'static [ForPeople]) -> Self {
        self.for_people = tables;
        self
    }

    /// Creates or updates them if necessary, for whoever owns the tables. The others find them there.
    pub async fn furnish(&self, home: &Home) -> Result<()> {
        home.needs(self.needed);
        home.shows(self.for_people);
        home.brings(self.list, || made_by((self.migrations)().iter().map(|migration| migration.sql.as_str())));
        if !home.is_owner() {
            return Ok(());
        }
        let _turn = self.turn.lock().await;
        let is_done = {
            let mut connection = home.connection().await?;
            hub_migrations::is_done(&(self.migrations)(), self.list, &mut connection).await?
        };
        if is_done { Ok(()) } else { home.update((self.migrations)(), self.list).await }
    }
}

/// The tables and views that are there after these statements.
pub fn made_by<'a>(statements: impl IntoIterator<Item = &'a str>) -> HashSet<String> {
    let mut made = HashSet::new();
    for sql in statements {
        let sql: String =
            sql.lines().map(|line| line.split("--").next().unwrap_or_default().to_lowercase() + " ").collect();
        let sql = sql.replace(',', " , ");
        let words = sql.split(|c: char| !(c.is_alphanumeric() || c == '_' || c == ',')).filter(|word| !word.is_empty());
        let mut words = words.peekable();
        while let Some(word) = words.next() {
            match word {
                "create" => {
                    skip(&mut words, &["or", "replace", "unlogged", "materialized"]);
                    if words.next_if(|word| matches!(*word, "table" | "view")).is_some() {
                        skip(&mut words, &["if", "not", "exists"]);
                        made.extend(words.next().map(str::to_owned));
                    }
                }
                "drop" if words.next_if(|word| matches!(*word, "table" | "view")).is_some() => {
                    skip(&mut words, &["if", "exists"]);
                    while let Some(gone) = words.next() {
                        made.remove(gone);
                        if words.next_if_eq(&",").is_none() {
                            break;
                        }
                    }
                }
                "alter" if words.next_if(|word| matches!(*word, "table" | "view")).is_some() => {
                    skip(&mut words, &["if", "exists", "only"]);
                    let before = words.next();
                    if words.next_if_eq(&"rename").is_some() && words.next_if_eq(&"to").is_some() {
                        made.remove(before.unwrap_or_default());
                        made.extend(words.next().map(str::to_owned));
                    }
                }
                _ => {}
            }
        }
    }
    made
}

fn skip<'a>(words: &mut Peekable<impl Iterator<Item = &'a str>>, all: &[&str]) {
    while words.next_if(|word| all.contains(word)).is_some() {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_which_tables_statements_leave_behind() {
        let first = "
            -- Create table nothing, says this line.
            create table chores (id uuid primary key, what text not null);
            create table if not exists rooms(id uuid);
            create unlogged table seen (id uuid);
            create index on chores (what);
            do $$ begin create or replace view calendar_birthdays as select 1; end $$;";
        let then = "
            alter table chores add column who text;
            alter table chores rename to jobs;
            alter table jobs rename column what to title;
            drop table if exists rooms, seen;
            create temporary table for_now (id uuid);";
        let made = made_by([first, then]);
        assert_eq!(made, HashSet::from(["jobs".to_owned(), "calendar_birthdays".to_owned()]));
    }
}
