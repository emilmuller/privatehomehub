//! What something written in SQL or JavaScript is about.

use std::collections::{BTreeSet, HashMap};

use sqlx::PgConnection;

use crate::{Home, Result};

/// What a program names, also by way of views and functions.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Named {
    pub tables: BTreeSet<String>,
    pub views: BTreeSet<String>,
    pub functions: BTreeSet<String>,
}

impl Named {
    pub(crate) fn and(mut self, other: Self) -> Self {
        self.tables.extend(other.tables);
        self.views.extend(other.views);
        self.functions.extend(other.functions);
        self
    }
}

/// The tables that a program reads or changes, also by way of views and functions. It cannot name one without having its
/// name somewhere. So this finds all of them, and at most a few more.
pub async fn tables_in(home: &Home, code: &str) -> Result<BTreeSet<String>> {
    Ok(named_in(&mut *home.connection().await?, code).await?.tables)
}

/// All that a program names, for whoever has to know about views and functions as well.
pub async fn all_in(home: &Home, code: &str) -> Result<Named> {
    named_in(&mut *home.connection().await?, code).await
}

pub(crate) async fn named_in(connection: &mut PgConnection, code: &str) -> Result<Named> {
    const NAMES: &str = "
        select c.relname::text, 'table', null
        from pg_class c where c.relnamespace = 'public'::regnamespace and c.relkind in ('r', 'p', 'f', 'm')
        union all
        select c.relname::text, 'view', pg_get_viewdef(c.oid)
        from pg_class c where c.relnamespace = 'public'::regnamespace and c.relkind in ('v', 'm')
        union all
        select p.proname::text, 'function', p.prosrc from pg_proc p
        where p.pronamespace = 'public'::regnamespace and not exists (
            select from pg_depend d where d.objid = p.oid and d.deptype = 'e')";
    let names: Vec<(String, String, Option<String>)> = sqlx::query_as(NAMES).fetch_all(connection).await?;
    let mut all: HashMap<String, Vec<(String, Option<String>)>> = HashMap::new();
    for (name, kind, inside) in names {
        all.entry(name).or_default().push((kind, inside));
    }
    let (mut named, mut known, mut open) = (Named::default(), BTreeSet::new(), vec![code.to_owned()]);
    while let Some(text) = open.pop() {
        for name in names_in(&text, all.keys()) {
            if !known.insert(name.clone()) {
                continue;
            }
            for (kind, inside) in &all[&name] {
                let list = match kind.as_str() {
                    "table" => &mut named.tables,
                    "view" => &mut named.views,
                    _ => &mut named.functions,
                };
                list.insert(name.clone());
                open.extend(inside.clone());
            }
        }
    }
    Ok(named)
}

/// Those of these names that are somewhere in a program.
pub fn names_in<'a>(text: &str, names: impl Iterator<Item = &'a String>) -> Vec<String> {
    let is_plain = |c: char| c.is_alphanumeric() || c == '_';
    // PostgreSQL does not care how a plain name is written.
    let lower = text.to_lowercase();
    let words: BTreeSet<&str> = lower.split(|c| !is_plain(c)).collect();
    let is_there = |name: &&String| {
        if name.chars().all(is_plain) { words.contains(name.to_lowercase().as_str()) } else { text.contains(*name) }
    };
    names.filter(is_there).cloned().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_names_every_table_it_reads() {
        let names = ["chores", "entities", "people", "Old list"].map(String::from);
        let code =
            "sql`select c.id from Chores c join entities t using (id)`; sql`select * from \"Old list\"`; peoples";
        assert_eq!(names_in(code, names.iter()), ["chores", "entities", "Old list"]);
    }
}
