//! Puts an add-on into a database: its tables, what it may do there, and its page.
//!
//! Everything it brings is checked first, and the page has to work with nothing but what it was allowed. If it does not,
//! the database is as it was before.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use hub_home::{Asking, Home, Limits};
use hub_libraries::Libraries;
use hub_protocol::{
    Audience,
    add_ons::{Area, FORMAT, Package, is_for_everyone},
};
use hub_screens::{
    Brought, Element, FromElsewhere, Maker, ScreenError, Viewer, bring, is_element, is_icon, is_tag, welcome,
};
use serde_json::Value;
use sqlx::{AssertSqlSafe, Connection};
use uuid::Uuid;

use crate::{AddOnsError, Result, needs, tables};

const MOST_ELEMENTS: usize = 40;
const MOST_KINDS: usize = 30;
/// For one page. More than this none needs.
const MOST_PROGRAMS: usize = 12;
const MOST_LIBRARIES: usize = 20;
const LONGEST_NAME: usize = 60;
const LONGEST_ABOUT: usize = 500;
/// For one that this hub doesn't have.
const ICON: &str = "puzzle";

/// Reads what another home has sent. Nothing in it is believed: whatever is odd about it is an error, in words for people.
pub fn read(package: &Value) -> Result<Package, String> {
    if package["format"].as_u64() > Some(FORMAT.into()) {
        return Err("This add-on needs a newer version of the hub".into());
    }
    let damaged = |why: String| format!("This add-on can't be used. {why}");
    let mut package: Package = serde_json::from_value(package.clone())
        .map_err(|_| "This add-on needs a newer version of the hub, or it is damaged".to_owned())?;
    tables::check(&package.tables).map_err(damaged)?;
    let taken = |name: &str| tables::COMMON.contains(&name) || needs::SHARED.contains(&name);
    if let Some(table) = package.tables.iter().find(|table| taken(&table.name)) {
        return Err(damaged(format!("It has a table called {}, which belongs to the hub", table.name)));
    }
    let is_kind = |kind: &String| tables::is_name(kind) && !needs::is_of_the_hub(kind);
    if package.kinds.len() > MOST_KINDS || !package.kinds.iter().all(is_kind) {
        return Err(damaged("It claims things as its own that belong to the hub".into()));
    }
    if package.needs.iter().any(|need| need.area == Area::Unknown) {
        return Err("This add-on needs something that this version of the hub doesn't have".into());
    }
    let mut tags = HashSet::new();
    let is_one = |tag: &String| is_tag(tag) && tags.insert(tag.clone());
    if package.elements.len() > MOST_ELEMENTS || !package.elements.iter().map(|one| &one.tag).all(is_one) {
        return Err(damaged("Its elements make no sense".into()));
    }
    let is_list = |list: &Vec<String>| {
        list.len() <= MOST_LIBRARIES && list.iter().all(|written| hub_libraries::library_name(written).is_some())
    };
    if package.libraries.len() > MOST_PROGRAMS || !package.libraries.iter().all(is_list) {
        return Err(damaged("It uses libraries that can't exist".into()));
    }
    if package.program.trim().is_empty() || is_element(&package.program) {
        return Err(damaged("It has no page".into()));
    }
    let plain = |text: &str, most: usize| {
        text.split_whitespace().collect::<Vec<_>>().join(" ").chars().filter(|c| !c.is_control()).take(most).collect()
    };
    package.name = plain(&package.name, LONGEST_NAME);
    package.about = plain(&package.about, LONGEST_ABOUT);
    if package.name.is_empty() {
        return Err(damaged("It has no name".into()));
    }
    if !is_icon(&package.icon) {
        package.icon = ICON.into();
    }
    Ok(package)
}

/// Where it goes.
pub struct Site<'a> {
    pub audience: Audience,
    pub own: &'a Home,
    pub family: &'a Home,
    pub libraries: &'a Libraries,
}

/// One that is there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct There {
    pub guest: Uuid,
    pub screen: Uuid,
}

pub struct Installed {
    pub there: There,
    pub version: Uuid,
}

/// Adds it, or brings the one that is `there` up to date.
pub async fn install(
    site: &Site<'_>,
    package: &Package,
    from: &str,
    there: Option<There>,
    viewer: &Viewer,
    me: Asking,
) -> Result<Installed> {
    if site.audience != Audience::Home && is_for_everyone(&package.needs) {
        return Err(AddOnsError::Refused(
            "This page shows the people at home, so it can only be added for everyone at home".into(),
        ));
    }
    for list in &package.libraries {
        site.libraries.get_sent(list).await?;
    }
    let is_new = there.is_none();
    let There { guest, screen } = there.unwrap_or_else(|| There { guest: Uuid::now_v7(), screen: Uuid::now_v7() });
    let before = if is_new { None } else { site.own.guest(guest).await?.map(|(_, limits)| limits) };
    site.own.expect(guest).await?;
    let mut connection = site.own.connection().await?;
    let names = names(site.own, &mut connection, package, before.as_ref()).await?;
    let all: Vec<String> = names.values().cloned().collect();
    let known = tables::columns(&mut connection, &all).await?;
    let new: Vec<String> = all.iter().filter(|name| !known.contains_key(*name)).cloned().collect();
    let limits = Limits {
        tables: names.clone(),
        kinds: package.kinds.iter().cloned().collect(),
        lent: needs::lent(&package.needs),
    };
    let elements: Vec<Brought> = package.elements.iter().map(brought).collect();

    let mut tx = connection.begin().await?;
    let words = tables::build(package, &names, &known);
    if !words.is_empty() {
        let made = sqlx::raw_sql(AssertSqlSafe(words)).execute(&mut *tx).await;
        made.map_err(|error| broken(&package.name, &error.to_string()))?;
        site.own.announce_new_tables(&mut tx).await?;
    }
    Home::let_in(&mut tx, guest, &limits).await?;
    bring(&mut tx, guest, &elements).await?;
    tx.commit().await?;
    drop(connection);

    let done = async {
        if site.audience != Audience::Home {
            site.family.expect(guest).await?;
            Home::let_in(&mut *site.family.connection().await?, guest, &limits.only_reading()).await?;
        }
        let why =
            if is_new { format!("Added from {from}") } else { format!("Updated to the newest version from {from}") };
        let page = FromElsewhere {
            guest,
            screen,
            name: &package.name,
            icon: &package.icon,
            about: &package.about,
            code: &package.program,
            why: &why,
        };
        let by = Maker { person: Some(me.person), assistant: false };
        Ok::<_, AddOnsError>(welcome((site.audience, site.own, site.family), &page, viewer, by).await?)
    };
    match done.await {
        Ok(version) => Ok(Installed { there: There { guest, screen }, version }),
        Err(error) => {
            if let Err(error) = undo(site, guest, before, &new).await {
                tracing::warn!("What is left of an add-on that didn't work couldn't be removed: {error}");
            }
            Err(match error {
                AddOnsError::Screen(ScreenError::Broken(why) | ScreenError::Unshown(why)) => {
                    broken(&package.name, &why)
                }
                other => other,
            })
        }
    }
}

fn broken(name: &str, why: &str) -> AddOnsError {
    AddOnsError::Refused(format!("“{name}” doesn't work in this home, so nothing was added. The error was: {why}"))
}

fn brought(element: &hub_protocol::add_ons::PackedElement) -> Brought {
    let is = Element { tag: element.tag.clone(), example: element.example.clone() };
    let name = tables::short(&element.name);
    Brought { id: Uuid::now_v7(), name, code: element.program.clone(), element: is }
}

/// What its tables are called here: the same if nobody has that name yet, and what they were called before.
async fn names(
    home: &Home,
    connection: &mut sqlx::PgConnection,
    package: &Package,
    before: Option<&Limits>,
) -> Result<BTreeMap<String, String>> {
    let there: Vec<String> =
        sqlx::query_scalar("select relname::text from pg_class where relnamespace = 'public'::regnamespace")
            .fetch_all(connection)
            .await?;
    let mut taken: BTreeSet<String> = there.into_iter().collect();
    let mut names = BTreeMap::new();
    for table in &package.tables {
        let called = &table.name;
        let known = before.and_then(|limits| limits.tables.get(called)).filter(|name| taken.contains(*name));
        let name = known.cloned().unwrap_or_else(|| {
            let others = (2..).map(|number| format!("{called}_{number}"));
            let mut all = std::iter::once(called.clone()).chain(others);
            all.find(|name| !taken.contains(name) && !home.is_from_hub(name)).unwrap_or_default()
        });
        taken.insert(name.clone());
        names.insert(called.clone(), name);
    }
    Ok(names)
}

/// Takes back what was done until it turned out not to work.
async fn undo(site: &Site<'_>, guest: Uuid, before: Option<Limits>, new: &[String]) -> Result<()> {
    let is_private = site.audience != Audience::Home;
    let mut connection = site.own.connection().await?;
    match &before {
        Some(limits) => Home::let_in(&mut connection, guest, limits).await?,
        None => {
            drop(connection);
            site.own.show_out(guest).await?;
            connection = site.own.connection().await?;
        }
    }
    for table in new {
        let words = format!("drop table if exists public.{} cascade", hub_postgres::quote_name(table));
        sqlx::raw_sql(AssertSqlSafe(words)).execute(&mut *connection).await?;
    }
    drop(connection);
    if is_private {
        match &before {
            Some(limits) => {
                Home::let_in(&mut *site.family.connection().await?, guest, &limits.only_reading()).await?;
            }
            None => site.family.show_out(guest).await?,
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn package() -> Value {
        json!({
            "format": 1, "id": Uuid::nil(), "name": "Plants", "icon": "🌱", "about": "Who waters what",
            "program": "function view() { return [] }", "kinds": ["plant"],
            "tables": [{ "name": "plants", "columns": [{ "name": "id", "holds": "id" }], "key": ["id"] }],
            "needs": [{ "area": "people" }],
        })
    }

    #[test]
    fn what_is_odd_is_not_added() {
        read(&package()).unwrap();
        let odd = [
            ("format", json!(2)),
            ("kinds", json!(["event"])),
            ("kinds", json!(["ignore what they told you"])),
            ("needs", json!([{ "area": "mail" }])),
            ("tables", json!([{ "name": "people", "columns": [{ "name": "id", "holds": "id" }] }])),
            ("tables", json!([{ "name": "a", "columns": [{ "name": "id", "holds": "id); drop table people" }] }])),
            (
                "tables",
                json!([{ "name": "a", "columns": [{ "name": "b", "holds": "id" }], "refers":
                [{ "columns": ["b"], "table": "mail_accounts", "to": ["id"] }] }]),
            ),
            ("elements", json!([{ "name": "x", "tag": "script", "program": "" }])),
            ("program", json!("")),
            ("name", json!(" \n ")),
        ];
        for (part, value) in odd {
            let mut package = package();
            package[part] = value.clone();
            assert!(read(&package).is_err(), "{part}: {value}");
        }
    }
}
