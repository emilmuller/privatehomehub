use std::{collections::HashSet, iter::Peekable};

use sqlx::{AssertSqlSafe, migrate::Migrator};
use tokio::sync::Mutex;

use crate::{Home, Part, Result};

/// The tables that a feature brings into the database of the family and into each private one.
pub struct Tables {
    migrations: fn() -> Migrator,
    list: &'static str,
    needed: &'static [Part],
    /// Only one at a time, so that nobody sees half of it.
    turn: Mutex<()>,
}

impl Tables {
    /// `list` is the table in which the feature keeps track of what it has done, see [`Home::update`]. The hub relies on
    /// what is `needed`, and the AI can change everything else.
    pub const fn new(migrations: fn() -> Migrator, list: &'static str, needed: &'static [Part]) -> Self {
        Self { migrations, list, needed, turn: Mutex::const_new(()) }
    }

    /// Creates or updates them if a database needs it. Cheap after the first time, so it is done for every request: going
    /// back to an old restore point can take the tables away while the hub runs.
    pub async fn furnish(&self, home: &Home) -> Result<()> {
        home.needs(self.needed);
        home.brings(self.list, || made_by((self.migrations)().iter().map(|migration| migration.sql.as_str())));
        if !self.are_there(home).await? {
            let _one = self.turn.lock().await;
            if !self.are_there(home).await? {
                home.update((self.migrations)(), self.list).await?;
            }
        }
        Ok(())
    }

    async fn are_there(&self, home: &Home) -> Result<bool> {
        let mut connection = home.connection().await?;
        let is_known: bool = sqlx::query_scalar("select to_regclass($1) is not null")
            .bind(self.list)
            .fetch_one(&mut *connection)
            .await?;
        if !is_known {
            return Ok(false);
        }
        let done = format!("select max(version) from {} where success", self.list);
        let done: Option<i64> = sqlx::query_scalar(AssertSqlSafe(done)).fetch_one(&mut *connection).await?;
        Ok(done >= (self.migrations)().iter().map(|migration| migration.version).max())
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
