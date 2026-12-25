//! What something written in SQL or JavaScript is about.

use std::collections::{BTreeSet, HashMap};

use crate::{Home, Result};

/// The tables that a program reads or changes, also by way of views and functions. It cannot name one without having its
/// name somewhere. So this finds all of them, and at most a few more.
pub async fn tables_in(home: &Home, code: &str) -> Result<BTreeSet<String>> {
    const NAMES: &str = "
        select c.relname::text, null
        from pg_class c where c.relnamespace = 'public'::regnamespace and c.relkind in ('r', 'p', 'f', 'm')
        union all
        select c.relname::text, pg_get_viewdef(c.oid)
        from pg_class c where c.relnamespace = 'public'::regnamespace and c.relkind in ('v', 'm')
        union all
        select p.proname::text, p.prosrc from pg_proc p
        where p.pronamespace = 'public'::regnamespace and not exists (
            select from pg_depend d where d.objid = p.oid and d.deptype = 'e')";
    let names: Vec<(String, Option<String>)> = sqlx::query_as(NAMES).fetch_all(&mut *home.connection().await?).await?;
    let mut insides: HashMap<String, Vec<Option<String>>> = HashMap::new();
    for (name, inside) in names {
        insides.entry(name).or_default().push(inside);
    }
    let (mut tables, mut known, mut open) = (BTreeSet::new(), BTreeSet::new(), vec![code.to_owned()]);
    while let Some(text) = open.pop() {
        for name in names_in(&text, insides.keys()) {
            if !known.insert(name.clone()) {
                continue;
            }
            for inside in &insides[&name] {
                match inside {
                    Some(inside) => open.push(inside.clone()),
                    None => drop(tables.insert(name.clone())),
                }
            }
        }
    }
    Ok(tables)
}

fn names_in<'a>(text: &str, names: impl Iterator<Item = &'a String>) -> Vec<String> {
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
