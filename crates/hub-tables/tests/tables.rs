//! Tables that people read and change, in a real database.

use std::path::PathBuf;

use hub_home::{Doer, Home, RestorePoints};
use hub_live::{Live, To};
use hub_postgres::{Database, Engine};
use hub_protocol::{
    Audience,
    tables::{ChangedCell, ColumnKind, NewCell, TableCell, TableChange, TableRows, TableView},
};
use hub_tables::TableError;
use sqlx::PgPool;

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

#[tokio::test]
async fn people_read_and_change_a_table() {
    let folder = tempfile::tempdir().unwrap();
    let programs = std::env::var_os("HOMEHUB_POSTGRES_PROGRAMS").map(PathBuf::from);
    let engine = Engine::start(&folder.path().join("postgres"), programs.as_deref(), "admin").await.unwrap();
    let admin = engine.admin().clone();
    let database = Database { name: "home", role: "hub_home", password: "home", max_connections: 20 };
    let administrator = PgPool::connect_with(admin.clone()).await.unwrap();
    database.ensure(&administrator).await.unwrap();
    administrator.close().await;
    let restore_points = RestorePoints::new(admin.clone(), &database, &Live::default(), To::Everyone);
    let home = Home::open(database.pool(&admin), &restore_points, &Live::default(), To::Everyone).await.unwrap();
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
    let of = Audience::Home;
    let open = async |view: TableView| hub_tables::open(&home, of, SERVICES, &view, OSLO).await.unwrap();
    let change = async |change: TableChange| hub_tables::change(&home, of, SERVICES, &change, OSLO).await;

    // What people made comes first, and what only the hub needs is not there.
    let all = hub_tables::all(&home, of).await.unwrap();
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
    let elsewhere = async |name: &str, change: TableChange| hub_tables::change(&home, of, name, &change, OSLO).await;
    let name = || {
        let cells = vec![ChangedCell { was: None, now: cell("name", "Odd") }];
        TableChange::Set { key: vec!["x".into()], cells }
    };
    refused(elsewhere("entities", name()).await, "can't be edited");
    refused(elsewhere("dear", name()).await, "can't be edited");
    refused(elsewhere("tallies", name()).await, "nothing that tells");
    assert!(matches!(elsewhere("noise", name()).await, Err(TableError::NotFound)));
    assert!(matches!(elsewhere("no\" such", name()).await, Err(TableError::NotFound)));
}
