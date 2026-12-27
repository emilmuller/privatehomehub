//! What is in the databases, as a copy that somebody takes out of the hub and can bring to another one: lists, projects,
//! details about people, and everything that the assistant made.
//!
//! `hub_home` takes and brings whole tables without knowing what they are for. What has to be known about them is here:
//! what each hub works out by itself, and what is the same thing in both hubs.

use std::collections::{BTreeSet, HashMap, HashSet};

use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Path, Query, State},
    routing::{get, post},
};
use hub_home::{Home, PrivateHomes, bring, columns::details_of, rename, take};
use hub_protocol::{
    Audience,
    data::{BroughtData, DATA_FORMAT, DataCopy, TableCopy},
};
use hub_web::{ApiError, SignedIn};
use serde::Deserialize;
use serde_json::{Value, json, value::RawValue};
use sqlx::AssertSqlSafe;
use uuid::Uuid;

use crate::app::App;

/// What a hub works out by itself, or what only means something together with an account or a file that it has. A new table
/// comes along unless it is named here.
const STAYS: [&str; 12] = [
    "connected_calendars",
    "connected_events",
    "day_words",
    "home_looks",
    "home_opened",
    "home_pages",
    "imported_events",
    "notice_kinds",
    "notices",
    "offered_calendars",
    "plan_natures",
    "to_do_sources",
];

/// Other programs can read these, but for another hub they are about files that have other ids there. It reads the letters
/// again if somebody wants that.
const ONLY_TO_READ: [&str; 2] = ["papers", "paper_proposals"];

/// These are in databases of their own, and the hub gives each one that it has a row in `entities`. One from another hub only
/// needs a row if something else in the copy mentions it, such as a fact about a photo.
const ELSEWHERE: [&str; 6] = ["album", "file", "folder", "photo", "post", "video"];

/// Every hub begins with some of these. If both have one with the same name, what is in them comes together.
const BEGINS_WITH: [&str; 2] = ["calendar", "list"];

/// In bytes. The rows of a large home are some megabytes.
const LARGEST: usize = 512 << 20;

pub fn router() -> Router<App> {
    Router::new()
        .route("/data", post(bring_data).layer(DefaultBodyLimit::max(LARGEST)))
        .route("/data/{audience}", get(take_data))
}

/// Whose database it is, if whoever asks may see it.
async fn home_of(home: Home, private: &PrivateHomes, me: &SignedIn, audience: Audience) -> Result<Home, ApiError> {
    Ok(match private.owner(audience, me.user_id, me.person_id)? {
        Some(owner) => private.open(owner).await?.home,
        None => home,
    })
}

async fn take_data(
    State(home): State<Home>,
    State(private): State<PrivateHomes>,
    me: SignedIn,
    Path(audience): Path<Audience>,
) -> Result<Json<DataCopy>, ApiError> {
    let home = home_of(home, &private, &me, audience).await?;
    Ok(Json(take(&home, me.person_id, audience, &STAYS).await?))
}

#[derive(Deserialize)]
struct Bring {
    /// Who can see it from now on.
    #[serde(default = "nobody_else")]
    to: Audience,
}

fn nobody_else() -> Audience {
    Audience::Private
}

async fn bring_data(
    State(family): State<Home>,
    State(private): State<PrivateHomes>,
    me: SignedIn,
    Query(Bring { to }): Query<Bring>,
    Json(mut copy): Json<DataCopy>,
) -> Result<Json<BroughtData>, ApiError> {
    if copy.format > DATA_FORMAT {
        return Err(ApiError::bad_request("This export is from a newer version. Update this hub and try again"));
    }
    let home = home_of(family.clone(), &private, &me, to).await?;
    copy.tables.retain(|table| ![&STAYS[..], &ONLY_TO_READ].concat().contains(&table.name.as_str()));
    without_built_in(&mut copy);
    without_what_is_elsewhere(&mut copy);
    let people = same_people(&copy, me.person_id, &family).await?;
    for (_, (id, name)) in &people {
        home.ensure_person(*id, name).await?;
    }
    let mut same: HashMap<Uuid, Uuid> = people.iter().map(|(theirs, (ours, _))| (*theirs, *ours)).collect();
    same.extend(same_things(&copy, &home).await?);
    let contacts = make_it_fit(&mut copy, &people.keys().copied().collect());
    rename(&mut copy, &same);
    whose(&mut copy, me.person_id, &family).await?;
    let brought = bring(&home, &copy).await?;
    add_contacts(&home, contacts).await?;
    Ok(Json(brought))
}

type Row = serde_json::Map<String, Value>;

fn read(row: &RawValue) -> Row {
    serde_json::from_str(row.get()).unwrap_or_default()
}

fn id(row: &Row, column: &str) -> Option<Uuid> {
    row.get(column)?.as_str()?.parse().ok()
}

fn text<'a>(row: &'a Row, column: &str) -> &'a str {
    row.get(column).and_then(Value::as_str).unwrap_or_default()
}

fn rows<'a>(copy: &'a DataCopy, table: &str) -> impl Iterator<Item = Row> + 'a {
    let tables = copy.tables.iter().filter(move |one| one.name == table).collect::<Vec<_>>();
    tables.into_iter().flat_map(|table| &table.rows).map(|row| read(row))
}

/// Changes the rows of a table, where `change` says so. The others stay as PostgreSQL wrote them.
fn change(copy: &mut DataCopy, table: &str, change: impl Fn(&mut Row) -> bool) {
    for table in copy.tables.iter_mut().filter(|one| one.name == table) {
        for row in &mut table.rows {
            let mut fields = read(row);
            if change(&mut fields)
                && let Ok(changed) = serde_json::value::to_raw_value(&fields)
            {
                *row = changed;
            }
        }
    }
}

/// Every hub has the pages that it came with. Those that somebody changed come along.
fn without_built_in(copy: &mut DataCopy) {
    let changed: HashSet<Uuid> = rows(copy, "screens")
        .filter(|row| row.get("from_hub") != Some(&Value::Bool(true)))
        .filter_map(|row| id(&row, "screen"))
        .collect();
    for table in copy.tables.iter_mut().filter(|table| table.name == "screens") {
        table.rows.retain(|row| id(&read(row), "screen").is_some_and(|screen| changed.contains(&screen)));
    }
}

fn without_what_is_elsewhere(copy: &mut DataCopy) {
    let elsewhere: HashSet<Uuid> = rows(copy, "entities")
        .filter(|row| ELSEWHERE.contains(&text(row, "kind")))
        .filter_map(|row| id(&row, "id"))
        .collect();
    let others = copy.tables.iter().filter(|table| table.name != "entities").flat_map(|table| &table.rows);
    let mentioned: HashSet<Uuid> =
        others.flat_map(|row| ids_in(row.get())).filter(|id| elsewhere.contains(id)).collect();
    for table in copy.tables.iter_mut().filter(|table| table.name == "entities") {
        table
            .rows
            .retain(|row| id(&read(row), "id").is_none_or(|id| !elsewhere.contains(&id) || mentioned.contains(&id)));
    }
}

/// Every id that a text has, such as in the address of a photo.
fn ids_in(text: &str) -> impl Iterator<Item = Uuid> {
    const LENGTH: usize = 36;
    text.match_indices('-').filter_map(|(at, _)| text.get(at.checked_sub(8)?..at - 8 + LENGTH)?.parse().ok())
}

/// Who somebody is here, by their id in the copy. Whoever brings it is the one who took it out, and the others are known by
/// their names.
async fn same_people(copy: &DataCopy, me: Uuid, family: &Home) -> Result<HashMap<Uuid, (Uuid, String)>, ApiError> {
    let here = family.people().await?;
    let is_person: HashSet<Uuid> = rows(copy, "people").filter_map(|row| id(&row, "id")).collect();
    let mut same = HashMap::new();
    for person in rows(copy, "entities") {
        let Some(theirs) = id(&person, "id").filter(|id| is_person.contains(id) || *id == copy.person) else {
            continue;
        };
        let name = text(&person, "name").trim().to_lowercase();
        let ours = match theirs == copy.person {
            true => here.iter().find(|one| one.id == me),
            false => here.iter().find(|one| one.id != me && one.name.trim().to_lowercase() == name),
        };
        if let Some(ours) = ours {
            same.insert(theirs, (ours.id, ours.name.clone()));
        }
    }
    Ok(same)
}

/// What both hubs have, by its id in the copy.
async fn same_things(copy: &DataCopy, home: &Home) -> Result<HashMap<Uuid, Uuid>, ApiError> {
    let mut connection = home.connection().await?;
    let known = "select id, kind, name from entities where kind = any($1)";
    let known: Vec<(Uuid, String, String)> =
        sqlx::query_as(known).bind(BEGINS_WITH.as_slice()).fetch_all(&mut *connection).await?;
    let pages =
        "select distinct on (screen) screen, 'screen', name from screens where from_hub order by screen, id desc";
    let has_pages: bool =
        sqlx::query_scalar("select to_regclass('public.screens') is not null").fetch_one(&mut *connection).await?;
    let pages: Vec<(Uuid, String, String)> = match has_pages {
        true => sqlx::query_as(AssertSqlSafe(pages)).fetch_all(&mut *connection).await?,
        false => Vec::new(),
    };
    let theirs = rows(copy, "entities").filter(|row| BEGINS_WITH.contains(&text(row, "kind")));
    let theirs = theirs.filter_map(|row| Some((id(&row, "id")?, text(&row, "kind").into(), text(&row, "name").into())));
    let screens = rows(copy, "screens").filter(|row| row.get("from_hub") == Some(&Value::Bool(true)));
    let screens = screens.filter_map(|row| Some((id(&row, "screen")?, "screen".into(), text(&row, "name").into())));
    let theirs: Vec<(Uuid, String, String)> = theirs.chain(screens).collect();

    let known: Vec<_> = known.into_iter().chain(pages).collect();
    let ids: HashSet<Uuid> = theirs.iter().map(|(id, ..)| *id).collect();
    let mut taken = BTreeSet::new();
    let mut same = HashMap::new();
    for (theirs, kind, name) in theirs {
        let mut like = known.iter().filter(|(ours, k, n)| {
            // One that came with this copy before is itself.
            *k == kind && n.trim().eq_ignore_ascii_case(name.trim()) && (*ours == theirs || !ids.contains(ours))
        });
        let ours = like.clone().find(|(ours, ..)| *ours == theirs).or_else(|| like.next());
        if let Some((ours, ..)) = ours
            && taken.insert(*ours)
        {
            same.insert(theirs, *ours);
        }
    }
    Ok(same)
}

/// Somebody who lived in the other home and not in this one is a contact here. And a calendar from an account elsewhere is
/// one like all others, because the account did not come along. Returns the new contacts with their birthdays.
fn make_it_fit(copy: &mut DataCopy, here: &HashSet<Uuid>) -> HashMap<Uuid, Option<String>> {
    let people = rows(copy, "people").filter_map(|person| {
        let birthday = person.get("birthday").and_then(Value::as_str).map(str::to_owned);
        Some((id(&person, "id").filter(|id| !here.contains(id))?, birthday))
    });
    let gone: HashMap<Uuid, Option<String>> = people.collect();
    for table in copy.tables.iter_mut().filter(|table| table.name == "people") {
        table.rows.retain(|row| id(&read(row), "id").is_none_or(|id| !gone.contains_key(&id)));
    }
    move_details(copy, &gone);
    change(copy, "entities", |row| {
        let is_gone = id(row, "id").is_some_and(|id| gone.contains_key(&id));
        if is_gone {
            row.insert("kind".into(), "contact".into());
        }
        is_gone
    });
    change(copy, "calendars", |row| {
        let kind = row.get("content").and_then(|content| content.get("type")).and_then(Value::as_str);
        let is_elsewhere = matches!(kind, Some("connected" | "shared"));
        if is_elsewhere {
            row.insert("content".into(), json!({ "type": "events" }));
        }
        is_elsewhere
    });
    gone
}

/// What was added about somebody is beside the table that they are in, so it moves to the other one with them.
fn move_details(copy: &mut DataCopy, gone: &HashMap<Uuid, Option<String>>) {
    let (people, contacts) = (details_of("people"), details_of("contacts"));
    let Some(beside) = copy.tables.iter_mut().find(|table| table.name == people) else { return };
    let mut moved = beside.clone();
    let is_gone = |row: &RawValue| id(&read(row), "id").is_some_and(|id| gone.contains_key(&id));
    beside.rows.retain(|row| !is_gone(row));
    moved.rows.retain(|row| is_gone(row));
    if moved.rows.is_empty() {
        return;
    }
    match copy.tables.iter_mut().find(|table| table.name == contacts) {
        Some(there) => {
            moved.columns.retain(|column| !there.columns.iter().any(|known| known.name == column.name));
            there.columns.append(&mut moved.columns);
            there.rows.append(&mut moved.rows);
        }
        None => {
            let rules = moved.rules.iter().map(|rule| rule.replace(&people, &contacts)).collect();
            copy.tables.push(TableCopy { name: contacts, rules, ..moved });
        }
    }
}

/// Everybody who can be reached has a row of their own.
async fn add_contacts(home: &Home, new: HashMap<Uuid, Option<String>>) -> Result<(), ApiError> {
    let (ids, birthdays): (Vec<Uuid>, Vec<Option<String>>) = new.into_iter().unzip();
    let contacts = "insert into contacts (id, birthday)
        select n.id, n.birthday::date from unnest($1::uuid[], $2::text[]) n (id, birthday) join entities using (id)
        on conflict (id) do nothing";
    sqlx::query(contacts).bind(ids).bind(birthdays).execute(&mut *home.connection().await?).await?;
    Ok(())
}

/// Whoever brings something that nobody here added has added it. Otherwise nobody could hide it from the others again.
async fn whose(copy: &mut DataCopy, me: Uuid, family: &Home) -> Result<(), ApiError> {
    let here: HashSet<Uuid> = family.people().await?.into_iter().map(|person| person.id).collect();
    change(copy, "entities", |row| {
        let is_nobody = id(row, "added_by").is_some_and(|who| !here.contains(&who));
        if is_nobody {
            row.insert("added_by".into(), json!(me));
        }
        is_nobody
    });
    Ok(())
}
