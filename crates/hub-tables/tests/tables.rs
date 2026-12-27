//! Tables that people read and change, in a real database.

use std::path::PathBuf;

use hub_home::{Doer, Home, RestorePoints, columns};
use hub_live::{Live, To};
use hub_postgres::{Database, Engine};
use hub_protocol::{
    Audience,
    tables::{ChangedCell, ColumnKind, NewCell, TableCell, TableChange, TableRows, TableView},
};
use hub_tables::{NewField, TableError, Thing, everywhere};
use sqlx::{Connection, PgPool};
use tempfile::TempDir;
use uuid::Uuid;

const OSLO: &str = "Europe/Oslo";
const SERVICES: &str = "boiler_services";

fn cell(column: &str, is: &str) -> NewCell {
    NewCell { column: column.into(), is: Some(is.into()) }
}

fn read(table: &TableRows) -> Vec<Vec<&str>> {
    table.rows.iter().map(|row| row.cells.iter().map(|cell| cell.reads()).collect()).collect()
}

fn refused(result: Result<(), TableError>, words: &str) {
    match result {
        Err(TableError::Refused(why)) => assert!(why.contains(words), "{why}"),
        other => panic!("{other:?} should say {words}"),
    }
}

struct Kit {
    _folder: TempDir,
    _engine: Engine,
    home: Home,
    /// What only one person sees.
    own: Home,
}

impl Kit {
    /// All that this person may see of a table.
    async fn all_of(&self, name: &str, view: TableView) -> TableRows {
        let homes = [(Audience::Home, self.home.clone()), (Audience::Private, self.own.clone())];
        everywhere::table(&homes, name, &view, OSLO).await.unwrap()
    }
}

async fn kit() -> Kit {
    let folder = tempfile::tempdir().unwrap();
    let programs = std::env::var_os("HOMEHUB_POSTGRES_PROGRAMS").map(PathBuf::from);
    let engine = Engine::start(&folder.path().join("postgres"), programs.as_deref(), "admin").await.unwrap();
    let admin = engine.admin().clone();
    let administrator = PgPool::connect_with(admin.clone()).await.unwrap();
    let open = async |name: &'static str| {
        let database = Database { name, role: name, password: "home", max_connections: 20 };
        database.ensure(&administrator).await.unwrap();
        let restore_points = RestorePoints::new(admin.clone(), &database, &Live::default(), To::Everyone);
        Home::open(database.pool(&admin), &restore_points, &Live::default(), To::Everyone).await.unwrap()
    };
    let (home, own) = (open("hub_home").await, open("hub_own").await);
    administrator.close().await;
    Kit { _folder: folder, _engine: engine, home, own }
}

#[tokio::test]
async fn people_read_and_change_a_table() {
    let kit = kit().await;
    let home = &kit.home;
    let script = "
        create type state as enum ('planned', 'done');
        create table boiler_services (
            id uuid primary key default gen_random_uuid(), done_on date not null, work text not null,
            cost numeric(10, 2) check (cost >= 0), paid boolean, state state not null default 'done',
            how text check (how in ('by phone', 'at home')),
            by uuid references entities, noted_at timestamptz default now());
        comment on table boiler_services is 'Every visit of the technician';
        comment on column boiler_services.cost is 'In NOK, with tax';
        insert into entities (id, kind, name) values ('00000000-0000-0000-0000-000000000001', 'person', 'Rune');
        insert into boiler_services (done_on, work, cost, by, noted_at) values
            ('2026-10-14', 'Service', 12290, '00000000-0000-0000-0000-000000000001', '2026-10-14 10:00Z'),
            ('2025-10-21', 'Service_', 2190.50, null, null);
        create table tallies (name text, n int);
        insert into tallies values ('Odd', 1);
        create table noise (n int);
        create view dear as select work, cost from boiler_services where cost > 3000";
    sqlx::raw_sql(script).execute(&mut *home.connection().await.unwrap()).await.unwrap();
    home.announce_new_tables(&mut home.connection().await.unwrap()).await.unwrap();
    home.leave_out_of_changes(&["noise"]).await.unwrap();
    let homes = [(Audience::Home, home.clone())];
    let open = async |view: TableView| everywhere::table(&homes, SERVICES, &view, OSLO).await.unwrap();
    let change = async |change: TableChange| hub_tables::change(home, SERVICES, &change, OSLO).await;

    // What people made comes first, and what only the hub needs says so.
    let all = everywhere::tables(&homes).await.unwrap();
    let titles: Vec<(&str, bool)> = all.iter().map(|card| (card.title.as_str(), card.is_from_hub)).collect();
    assert_eq!(titles[..3], [("Boiler services", false), ("Dear", false), ("Tallies", false)]);
    assert!(
        titles[3..].iter().all(|(_, is_from_hub)| *is_from_hub) && titles.contains(&("Entities", true)),
        "{titles:?}"
    );
    assert_eq!((all[0].about.as_str(), all[0].rows), ("Every visit of the technician", 2));

    // The newest visit comes first, in words, and without its id.
    let table = open(TableView::default()).await;
    let titles: Vec<&str> = table.columns.iter().map(|column| column.title.as_str()).collect();
    assert_eq!(titles, ["Done on", "Work", "Cost", "Paid", "State", "How", "By", "Noted at"]);
    assert_eq!(table.columns[2].about, "In NOK, with tax");
    let choices = |at: usize| -> Vec<&str> { table.columns[at].choices.iter().map(TableCell::reads).collect() };
    assert_eq!((choices(4), choices(5)), (vec!["planned", "done"], vec!["by phone", "at home"]));
    assert_eq!((table.columns[6].kind, choices(6)), (ColumnKind::Thing, vec!["Rune"]));
    let is_required: Vec<bool> = table.columns.iter().map(|column| column.is_required).collect();
    assert_eq!(is_required, [true, true, false, false, false, false, false, false]);
    let rows = read(&table);
    assert_eq!(rows[0], ["14 Oct 2026", "Service", "12\u{a0}290.00", "", "done", "", "Rune", "14 Oct 2026, 12:00"]);
    assert_eq!((rows[1][0], rows[1][2], table.count, table.can_change), ("21 Oct 2025", "2190.50", 2, true));

    // The words that somebody looks for are words, whatever PostgreSQL would make of them.
    assert_eq!(open(TableView { find: "service_".into(), ..TableView::default() }).await.count, 1);
    let cheapest = open(TableView { sort: Some("cost".into()), ..TableView::default() }).await;
    assert_eq!(read(&cheapest)[0][2], "2190.50");

    // People write numbers and days in their way, and hear in words what is wrong.
    let new = |day: &str, cost: &str| TableChange::Add {
        cells: vec![cell("done_on", day), cell("work", "New valve"), cell("cost", cost), cell("paid", "Yes")],
    };
    change(new("3.12.2026", "13 850,50")).await.unwrap();
    refused(change(new("soon", "1")).await, "Enter a date");
    refused(change(new("3 Dec 2026", "much")).await, "Enter a number");
    refused(change(new("3 Dec 2026", "-1")).await, "isn't allowed");
    refused(change(TableChange::Add { cells: vec![cell("work", "Service")] }).await, "“Done on”");
    let table = open(TableView::default()).await;
    let newest = &table.rows[0];
    assert_eq!(read(&table)[0][..4], ["3 Dec 2026", "New valve", "13\u{a0}850.50", "Yes"]);

    // Whoever changes something has seen what stands there now.
    let set = |cell: NewCell, was: Option<&str>| TableChange::Set {
        key: newest.key.clone(),
        cells: vec![ChangedCell { was: was.map(str::to_owned), now: cell }],
    };
    change(set(cell("work", "New pump"), Some("New valve"))).await.unwrap();
    assert!(matches!(change(set(cell("work", "New tap"), Some("New valve"))).await, Err(TableError::Changed)));
    change(set(NewCell { column: "paid".into(), is: None }, Some("true"))).await.unwrap();
    assert_eq!(read(&open(TableView::default()).await)[0][1..4], ["New pump", "13\u{a0}850.50", ""]);

    // A person can be called by their name.
    change(set(cell("by", "rune"), None)).await.unwrap();
    assert_eq!(read(&open(TableView::default()).await)[0][6], "Rune");
    refused(change(set(cell("by", "Nobody"), None)).await, "nothing named “Nobody”");

    // It is somebody's change, so it can be undone.
    let doer = Doer::new(None, false);
    doer.does(change(TableChange::Remove { key: newest.key.clone() })).await.unwrap();
    assert_eq!(open(TableView::default()).await.count, 2);
    Doer::new(None, false).does(home.undo_deed(doer.deed)).await.unwrap().unwrap();
    assert_eq!(open(TableView::default()).await.count, 3);

    // What a table is for stands in the database, where the AI reads it as well.
    let explain = |column: Option<&str>, about: &str| TableChange::Explain {
        column: column.map(str::to_owned),
        about: about.into(),
    };
    change(explain(None, "Rune's  visits")).await.unwrap();
    change(explain(Some("work"), "What was done")).await.unwrap();
    let table = open(TableView::default()).await;
    assert_eq!((table.card.about.as_str(), table.columns[1].about.as_str()), ("Rune's visits", "What was done"));

    // Nobody can change what the hub needs, a view, or a row that nothing tells from others.
    let elsewhere = async |name: &str, change: TableChange| hub_tables::change(home, name, &change, OSLO).await;
    let name = || {
        let cells = vec![ChangedCell { was: None, now: cell("name", "Odd") }];
        TableChange::Set { key: vec!["x".into()], cells }
    };
    refused(elsewhere("entities", name()).await, "can't be edited");
    refused(elsewhere("dear", name()).await, "can't be edited");
    refused(elsewhere("tallies", name()).await, "nothing that tells");
    refused(elsewhere("noise", name()).await, "can't be edited");
    assert!(all.iter().any(|card| card.name == "noise" && card.is_system()));
    assert!(matches!(elsewhere("no\" such", name()).await, Err(TableError::NotFound)));
}

#[tokio::test]
async fn anything_can_have_new_fields() {
    let kit = kit().await;
    let home = &kit.home;
    let [leo, mia, car] = [1, 2, 3].map(Uuid::from_u128);
    home.ensure_person(leo, "Leo").await.unwrap();
    home.ensure_person(mia, "Mia").await.unwrap();
    let script =
        "insert into entities (id, kind, name) values ('00000000-0000-0000-0000-000000000003', 'car', 'The car')";
    sqlx::raw_sql(script).execute(&mut *home.connection().await.unwrap()).await.unwrap();
    let write = async |id: Uuid, title: &str, is: &str| {
        let thing = hub_tables::thing_in(home, id).await?.unwrap();
        let new = NewField { title: title.into(), is: Some(is.into()), ..NewField::default() };
        let mut connection = home.connection().await.unwrap();
        let mut tx = connection.begin().await?;
        let written = hub_tables::write(&mut tx, home, &thing, &new).await?;
        home.note_origins(&mut tx, &[]).await.unwrap();
        tx.commit().await?;
        let now = hub_tables::says(home, id, title, OSLO).await?.map(|(is, _)| is);
        Ok::<_, TableError>((written.at.table, written.at.column, written.before, now.unwrap_or_default()))
    };
    let at = |table: &str, column: &str, before: Option<&str>, now: &str| {
        (table.to_owned(), column.to_owned(), before.map(str::to_owned), now.to_owned())
    };
    let doer = Doer::new(None, false);
    // What leads to a car is called like one, and the table of cars says what a car is.
    let garage = "
        create table garage (id uuid primary key references entities, seats int);
        insert into garage values ('00000000-0000-0000-0000-000000000003', 5);
        create table repairs (id int primary key generated always as identity, car_id uuid references garage);
        insert into repairs (car_id) values ('00000000-0000-0000-0000-000000000003')";
    sqlx::raw_sql(garage).execute(&mut *home.connection().await.unwrap()).await.unwrap();
    let homes = [(Audience::Home, home.clone())];
    let repairs = everywhere::table(&homes, "repairs", &TableView::default(), OSLO).await.unwrap();
    assert_eq!((repairs.columns[1].title.as_str(), read(&repairs)[0][1]), ("Car", "The car"));
    sqlx::raw_sql("drop table repairs, garage").execute(&mut *home.connection().await.unwrap()).await.unwrap();
    // The first one makes a column, and the others use it, however they spell it. The table of the hub stays as it is.
    const DETAILS: &str = "people_details";
    assert_eq!(doer.does(write(leo, "Shoe size", "34")).await.unwrap(), at(DETAILS, "shoe_size", None, "34"));
    let size = write(mia, "shoesize", "38 wide").await.unwrap();
    assert_eq!(size, at(DETAILS, "shoe_size", None, "38 wide"));
    // What the hub knows as well stays a day.
    assert_eq!(write(leo, "Birthday", "2018-05-30").await.unwrap(), at("people", "birthday", None, "30 May 2018"));
    refused(write(leo, "Birthday", "in May").await.map(drop), "Enter a date");
    // Another day stays one too, until somebody writes something else there.
    let passport = write(leo, "Passport expires", "2028-06-14").await.unwrap();
    assert_eq!(passport, at(DETAILS, "passport_expires", None, "14 Jun 2028"));
    let passport = write(mia, "Passport expires", "has none").await.unwrap();
    assert_eq!(passport.3, "has none");
    // A thing that has no table yet gets one.
    let plate = write(car, "Registration", "AB 12345").await.unwrap();
    assert_eq!(plate, at("cars", "registration", None, "AB 12345"));
    // The next one of its kind goes into the same table, but nobody comes to live here this way.
    let new = |kind: &str| Thing {
        id: Uuid::now_v7(),
        kind: kind.into(),
        name: "The other".into(),
        table: None,
        is_at_home: false,
    };
    let plan = async |thing: Thing| {
        let new = NewField { title: "Color".into(), is: Some("Red".into()), ..NewField::default() };
        hub_tables::plan(&mut *home.connection().await.unwrap(), home, &thing, &new).await
    };
    assert_eq!(plan(new("car")).await.unwrap().at.table, "cars");
    refused(plan(new("person")).await.map(drop), "is not there yet");
    let (is, since) = hub_tables::says(home, leo, "Shoe size", OSLO).await.unwrap().unwrap();
    assert!(is == "34" && since.is_some());

    // People see these columns in the table of the hub as well, and change nothing else there.
    let change = async |change: TableChange| hub_tables::change(home, "people", &change, OSLO).await;
    let open = async || everywhere::table(&homes, "people", &TableView::default(), OSLO).await.unwrap();
    let table = open().await;
    let own: Vec<(&str, bool)> = table.columns.iter().map(|column| (column.title.as_str(), column.is_own)).collect();
    let expected = [
        ("Name", false),
        ("Birthday", false),
        ("At home", false),
        ("About", false),
        ("Shoe size", true),
        ("Passport expires", true),
        ("Phones", false),
        ("Emails", false),
        ("Addresses", false),
        ("Links", false),
    ];
    assert_eq!(own, expected);
    assert!(!table.can_change && table.can_add_columns);
    let listed = everywhere::tables(&homes).await.unwrap();
    assert!(!listed.iter().any(|card| card.name == DETAILS) && listed.iter().any(|card| card.name == "cars"));
    let find = TableView { find: "38 WIDE".into(), sort: Some("shoe_size".into()), ..TableView::default() };
    let found = everywhere::table(&homes, "people", &find, OSLO).await.unwrap();
    assert_eq!((found.count, found.rows.len()), (1, 1));
    let set = |column: &str, was: Option<&str>, is: &str| TableChange::Set {
        key: vec![leo.to_string()],
        cells: vec![ChangedCell { was: was.map(str::to_owned), now: cell(column, is) }],
    };
    change(set("shoe_size", Some("34"), "35")).await.unwrap();
    refused(change(set("birthday", Some("2018-05-30"), "2018-05-31")).await, "can't be edited");
    refused(change(TableChange::RemoveColumn { column: "birthday".into() }).await, "The hub needs “Birthday”");
    let rename = |column: &str, title: &str| TableChange::RenameColumn { column: column.into(), title: title.into() };
    refused(change(rename("shoe_size", "Birthday")).await, "already a column");
    change(rename("shoe_size", "Shoes")).await.unwrap();
    // What was done before that can still be undone.
    let add = TableChange::AddColumn { title: "Swims".into(), about: String::new(), kind: ColumnKind::YesOrNo };
    change(add).await.unwrap();
    change(set("swims", None, "yes")).await.unwrap();

    // Whoever removes a column can bring it back, with what it said.
    let doer = Doer::new(None, false);
    doer.does(change(TableChange::RemoveColumn { column: "shoes".into() })).await.unwrap();
    assert!(!open().await.columns.iter().any(|column| column.name == "shoes"));
    Doer::new(None, false).does(home.undo_deed(doer.deed)).await.unwrap().unwrap();
    let table = open().await;
    let shoes = table.columns.iter().position(|column| column.name == "shoes").unwrap();
    let sizes: Vec<&str> = table.rows.iter().map(|row| row.cells[shoes].reads()).collect();
    assert_eq!(sizes.iter().filter(|size| ["35", "38 wide"].contains(size)).count(), 2, "{sizes:?}");

    // Nothing is left of what has moved to other people, and what happened to others meanwhile does not say it either.
    Doer::new(None, false).does(write(leo, "Hidden talent", "Juggling")).await.unwrap();
    Doer::new(None, false).does(write(mia, "Shoes", "39")).await.unwrap();
    const LEFT: &str = "select count(*) from (select to_jsonb(c) from hub.changes c union all
        select to_jsonb(o) from hub.origins o union all select to_jsonb(g) from hub.gone_columns g) as all_of (it)
        where it::text ~* 'talent|juggling'";
    let mut connection = home.connection().await.unwrap();
    let mut tx = connection.begin().await.unwrap();
    assert!(sqlx::query_scalar::<_, i64>(LEFT).fetch_one(&mut *tx).await.unwrap() > 2);
    columns::remove(&mut tx, DETAILS, "hidden_talent").await.unwrap();
    columns::forget(&mut tx, DETAILS, "hidden_talent", leo).await.unwrap();
    assert_eq!(sqlx::query_scalar::<_, i64>(LEFT).fetch_one(&mut *tx).await.unwrap(), 0);
}

/// Everyone at home has a database, and so has each person. Nobody has to know that to find something.
#[tokio::test]
async fn everybody_sees_a_table_once() {
    let kit = kit().await;
    let run = async |home: &Home, script: &'static str| {
        sqlx::raw_sql(script).execute(&mut *home.connection().await.unwrap()).await.unwrap();
        home.announce_new_tables(&mut home.connection().await.unwrap()).await.unwrap();
    };
    let [leo, mia, ada] = [1, 2, 3].map(Uuid::from_u128);
    for (home, person, name) in
        [(&kit.home, leo, "Leo"), (&kit.home, mia, "mia"), (&kit.own, leo, "Leo"), (&kit.own, ada, "Ada")]
    {
        home.ensure_person(person, name).await.unwrap();
    }
    let everyone = "
        create table people_details (id uuid primary key references people, shoe_size text, swims boolean);
        insert into people_details values ('00000000-0000-0000-0000-000000000001', '34', true);
        create table payments (id int primary key generated always as identity, paid_on date, what text, amount numeric);
        insert into payments (paid_on, what, amount) values
            ('2026-03-01', 'Power', 900), ('2026-01-01', 'Water', 1200), (null, 'Later', null)";
    let private = "
        create table people_details (id uuid primary key references people, shoe_size text, number text);
        insert into people_details values ('00000000-0000-0000-0000-000000000001', '35', '300518 12345');
        create table payments (id int primary key generated always as identity, paid_on date, what text, amount numeric,
            secret text);
        comment on table payments is 'What was paid';
        insert into payments (paid_on, what, amount, secret) values
            ('2026-02-01', 'A ring', 10000, 'For her birthday'), ('2025-12-01', 'Flowers', 300, null);
        create table wishes (what text primary key)";
    run(&kit.home, everyone).await;
    run(&kit.own, private).await;

    let homes = [(Audience::Home, kit.home.clone()), (Audience::Private, kit.own.clone())];
    let tables = everywhere::tables(&homes).await.unwrap();
    let card = |name: &str| {
        let mut called = tables.iter().filter(|card| card.name == name);
        let card = called.next().unwrap_or_else(|| panic!("no {name}"));
        assert!(called.next().is_none(), "{name} is there twice");
        card
    };
    const BOTH: [Audience; 2] = [Audience::Home, Audience::Private];
    assert_eq!((card("payments").rows, &card("payments").seen_by[..]), (5, &BOTH[..]));
    assert_eq!(card("payments").about, "What was paid");
    assert_eq!((card("wishes").rows, &card("wishes").seen_by[..]), (0, &BOTH[1..]));
    // Leo is one person, although both know them.
    let people = card("people");
    assert_eq!((people.rows, people.title.as_str(), people.kind.as_deref()), (3, "People", Some("person")));
    assert_eq!(people.seen_by, BOTH);
    assert!(!people.is_system() && card("entities").is_system());

    // The rows of both are in one order, and each says who sees it.
    let rows = |table: &TableRows, columns: &[usize]| -> Vec<String> {
        let row = |row: &hub_protocol::tables::TableRow| {
            let cells: Vec<&str> = columns.iter().map(|at| row.cells[*at].reads()).collect();
            format!("{} {}", row.of, cells.join(" "))
        };
        table.rows.iter().map(row).collect()
    };
    let table = kit.all_of("payments", TableView::default()).await;
    let what = |table: &TableRows| table.columns.iter().position(|column| column.name == "what").unwrap();
    let newest_first = ["home Power", "private A ring", "home Water", "private Flowers", "home Later"];
    assert_eq!(rows(&table, &[what(&table)]), newest_first);
    assert_eq!((table.count, table.can_change, table.is_about_things), (5, true, false));
    let only: Vec<(&str, &[Audience])> =
        table.columns.iter().filter(|column| !column.only.is_empty()).map(|c| (c.name.as_str(), &c.only[..])).collect();
    assert_eq!(only, [("secret", &BOTH[1..])]);
    let view = TableView { sort: Some("amount".into()), from: 1, most: Some(3), ..TableView::default() };
    let table = kit.all_of("payments", view).await;
    assert_eq!(
        (rows(&table, &[what(&table)]), table.count),
        (["home Power", "home Water", "private A ring"].map(String::from).into(), 5)
    );
    let view = TableView { find: "birthday".into(), ..TableView::default() };
    let table = kit.all_of("payments", view).await;
    assert_eq!((rows(&table, &[what(&table)]), table.count), (vec!["private A ring".into()], 1));

    // What only this person knows about Leo stands in the row that everyone has.
    let people = async |view: TableView| kit.all_of("people", view).await;
    let table = people(TableView::default()).await;
    let titles: Vec<&str> = table.columns.iter().map(|column| column.title.as_str()).collect();
    let added = titles.iter().filter(|title| ["Shoe size", "Swims", "Number"].contains(title));
    assert_eq!(added.collect::<Vec<_>>(), [&"Shoe size", &"Swims", &"Number"]);
    assert!(titles.contains(&"At home") && !titles.contains(&"Stands in"));
    assert_eq!(rows(&table, &[0]), ["private Ada", "home Leo", "home mia"]);
    assert!(table.is_about_things && table.count == 3 && table.of == BOTH && table.card.rows == 3);
    let [size, swims, number] = ["Shoe size", "Swims", "Number"]
        .map(|title| &table.rows[1].cells[titles.iter().position(|one| *one == title).unwrap()]);
    assert_eq!((size.reads(), size.of, size.others.len()), ("34", None, 1));
    assert_eq!((size.others[0].reads(), size.others[0].of), ("35", Some(Audience::Private)));
    assert_eq!(
        (swims.reads(), swims.of, number.reads(), number.of),
        ("Yes", None, "300518 12345", Some(Audience::Private))
    );
    assert!(table.rows[1].cells[0].others.is_empty(), "the name is the same");
    let found = people(TableView { find: "300518".into(), ..TableView::default() }).await;
    assert_eq!((rows(&found, &[0]), found.count), (vec!["home Leo".into()], 1));
    let last = people(TableView { sort: Some("id".into()), descending: true, ..TableView::default() }).await;
    assert_eq!(rows(&last, &[0]), ["home mia", "home Leo", "private Ada"]);

    // Who is only there to have such a detail is not somebody else.
    let forget = "delete from entities where id = '00000000-0000-0000-0000-000000000003'";
    run(&kit.own, forget).await;
    let tables = everywhere::tables(&homes).await.unwrap();
    let listed = tables.iter().find(|card| card.name == "people").unwrap();
    let table = people(TableView::default()).await;
    for card in [listed, &table.card] {
        assert_eq!((card.rows, &card.seen_by[..]), (2, &BOTH[..1]));
    }
}
