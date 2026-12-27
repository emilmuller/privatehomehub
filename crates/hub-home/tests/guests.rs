//! Programs from other homes get to what somebody has allowed them, whatever they try.

use std::path::PathBuf;

use hub_home::{Doer, Home, HomeError, Lent, LentTable, Limits, RestorePoints};
use hub_live::{Live, To};
use hub_postgres::{AccountDatabases, Database, Engine};
use hub_protocol::RestorePointReason;
use sqlx::{AssertSqlSafe, Connection, PgPool};
use uuid::Uuid;

const RECIPES: Uuid = Uuid::from_u128(7);
const PARTIES: Uuid = Uuid::from_u128(8);

async fn owner(home: &Home, sql: &str) {
    let mut connection = home.connection().await.unwrap();
    sqlx::raw_sql(AssertSqlSafe(sql.to_owned())).execute(&mut *connection).await.unwrap();
    home.announce_new_tables(&mut connection).await.unwrap();
}

/// Every row of a query as text, or why there are none.
async fn ask(home: &Home, sql: &str) -> Result<Vec<String>, String> {
    let mut connection = home.connection().await.unwrap();
    let rows = sqlx::query_scalar::<_, String>(AssertSqlSafe(format!("select q::text from ({sql}) q")));
    rows.fetch_all(&mut *connection).await.map_err(|error| error.to_string())
}

async fn does(home: &Home, sql: &str) -> Result<u64, String> {
    let mut connection = home.connection().await.unwrap();
    let done = sqlx::raw_sql(AssertSqlSafe(sql.to_owned())).execute(&mut *connection).await;
    done.map(|done| done.rows_affected()).map_err(|error| error.to_string())
}

fn is_refused<T: std::fmt::Debug>(answer: Result<T, String>) {
    let why = answer.expect_err("this has to be refused");
    let refusals = ["permission denied", "row-level security", "must be owner", "must be able to SET ROLE"];
    assert!(refusals.iter().any(|refusal| why.contains(refusal)), "{why}");
}

#[tokio::test]
async fn a_guest_gets_to_what_it_was_allowed_and_nothing_else() {
    let folder = tempfile::tempdir().unwrap();
    let programs = std::env::var_os("HOMEHUB_POSTGRES_PROGRAMS").map(PathBuf::from);
    let engine = Engine::start(folder.path(), programs.as_deref(), "secret").await.unwrap();
    let administrator = PgPool::connect_with(engine.admin().clone()).await.unwrap();
    let live = Live::default();
    let mut homes = Vec::new();
    let doors = AccountDatabases::new(engine.admin().clone(), |role| Ok(format!("password of {role}")));
    for name in ["home", "vault"] {
        let database = Database { name, role: name, password: "home", max_connections: 20 };
        database.ensure(&administrator).await.unwrap();
        let points = RestorePoints::new(engine.admin().clone(), &database, &live, To::Everyone);
        let home = Home::open(database.pool(engine.admin()), &points, &live, To::Everyone).await.unwrap();
        homes.push((home, points));
    }
    administrator.close().await;
    let (home, points) = &homes[0];
    assert!(matches!(home.expect(RECIPES).await, Err(HomeError::NoGuests)));
    home.open_door(&doors);
    let leo = home.ensure_person(Uuid::from_u128(1), "Leo").await.unwrap();
    owner(
        home,
        "insert into entities (id, kind, name, attributes) values
             ('00000000-0000-0000-0000-000000000002', 'event', 'Dentist', '{\"note\": \"root canal\"}'),
             ('00000000-0000-0000-0000-000000000003', 'secret', 'Party for Leo', '{}');
         create table visits (id uuid primary key references entities on delete cascade, day date, doctor text);
         insert into visits values ('00000000-0000-0000-0000-000000000002', '2027-01-05', 'Dr. Holm');
         create table recipes (id int primary key, secret text);
         insert into recipes values (1, 'of the family');
         create table dishes (id uuid primary key references entities on delete cascade, stars int);
         create function all_secrets() returns text language sql security definer as
             $$ select string_agg(name, ',') from entities $$;",
    )
    .await;

    // It brought dishes, and calls them recipes, which somebody here has already.
    let limits = Limits {
        tables: [("recipes".to_owned(), "dishes".to_owned())].into(),
        kinds: ["recipe".to_owned()].into(),
        // The same table can be behind two things that it was allowed.
        lent: [vec!["id".into()], vec!["id".into(), "day".into()]]
            .map(|columns| Lent {
                kinds: vec!["event".into()],
                tables: vec![LentTable { name: "visits".into(), columns }],
                can_change: false,
            })
            .into(),
    };
    assert!(home.guest(RECIPES).await.unwrap().is_none());
    home.expect(RECIPES).await.unwrap();
    let mut connection = home.connection().await.unwrap();
    let mut tx = connection.begin().await.unwrap();
    Home::let_in(&mut tx, RECIPES, &limits).await.unwrap();
    tx.commit().await.unwrap();
    drop(connection);
    let (guest, known) = home.guest(RECIPES).await.unwrap().unwrap();
    assert_eq!(known, limits);

    // What it may do.
    assert_eq!(ask(&guest, "select name from entities").await.unwrap(), ["(Dentist)"]);
    assert_eq!(ask(&guest, "select day from visits").await.unwrap(), ["(2027-01-05)"]);
    // All columns are those that it knows of.
    assert_eq!(
        ask(&guest, "select * from visits").await.unwrap(),
        ["(2027-01-05,00000000-0000-0000-0000-000000000002)"]
    );
    let everything = ask(&guest, "select * from entities").await.unwrap();
    assert!(everything.len() == 1 && !everything[0].contains("root canal"), "{everything:?}");
    let add = "with new as (insert into entities (kind, name) values ('recipe', 'Soup') returning id)
        insert into recipes select id, 5 from new";
    let anna = Doer::new(Some(leo.id), false);
    anna.does(async {
        does(&guest, add).await.unwrap();
        does(&guest, "update recipes set stars = stars - 1").await.unwrap();
    })
    .await;
    assert_eq!(ask(&guest, "select stars from recipes").await.unwrap(), ["(4)"]);
    assert_eq!(ask(home, "select stars from dishes").await.unwrap(), ["(4)"]);
    // It is written down who did it, although the guest cannot see that.
    let written = ask(home, "select tab from hub.changes where person is not null order by id").await.unwrap();
    assert_eq!(written, ["(entities)", "(dishes)", "(dishes)"]);

    // What it may not, however it asks.
    for query in [
        "select attributes from public.entities",
        "select doctor from public.visits",
        "select * from public.visits",
        "select secret from public.recipes",
        "select birthday from people",
        "select * from hub.changes",
        "select * from hub.guests",
        "select all_secrets()",
        "select hub.put_back('visits', null, null)",
        "select query_to_xml('select * from people', true, true, '')",
        "select pg_read_file('postgresql.conf')",
        "select rolpassword from pg_authid",
    ] {
        is_refused(ask(&guest, query).await);
    }
    for statement in [
        "insert into entities (kind, name) values ('person', 'Mallory')",
        "insert into public.entities (kind, name, attributes) values ('recipe', 'Soup', '{}')",
        "update entities set kind = 'event' where kind = 'recipe'",
        "update visits set day = null",
        "delete from visits",
        "insert into links (from_id, relation, to_id) values
             ('00000000-0000-0000-0000-000000000002', 'is', '00000000-0000-0000-0000-000000000002')",
        "set role home",
        "set session authorization home",
        "alter table public.entities disable row level security",
        "create table mine (id int)",
        "create function f() returns int language sql as 'select 1'",
        "drop table dishes",
        "grant select on people to public",
    ] {
        is_refused(does(&guest, statement).await);
    }
    // What it cannot see is not there for it.
    assert_eq!(does(&guest, "delete from entities where kind <> 'recipe'").await.unwrap(), 0);
    assert_eq!(does(&guest, "update entities set name = 'x' where name = 'Dentist'").await.unwrap(), 0);
    assert_eq!(ask(&guest, "select id from entities where name like 'Party%'").await.unwrap(), [""; 0]);
    assert_eq!(ask(&guest, "select count(*) from entities").await.unwrap(), ["(2)"]);
    // Its password opens no other database.
    let elsewhere = Database {
        name: "vault",
        role: &format!("guest_{}", RECIPES.simple()),
        password: &format!("password of guest_{}", RECIPES.simple()),
        max_connections: 8,
    };
    let refused = elsewhere.pool(engine.admin()).acquire().await.map(drop).map_err(|error| error.to_string());
    is_refused(refused);

    // Whoever may know who lives here hears nothing of the others whom these people know.
    let sql = "insert into entities (id, kind, name) values
             ('00000000-0000-0000-0000-000000000004', 'person', 'Dr. Holm'),
             ('00000000-0000-0000-0000-000000000005', 'organization', 'City Clinic');
         insert into people (id, birthday) values ('00000000-0000-0000-0000-000000000004', '1970-05-04');
         insert into organizations (id) values ('00000000-0000-0000-0000-000000000005');
         insert into links (from_id, relation, to_id) values
             ('00000000-0000-0000-0000-000000000004', 'attends', '00000000-0000-0000-0000-000000000001')";
    owner(home, sql).await;
    let columns = ["id", "at_home", "birthday"].map(String::from).into();
    let people = Lent {
        kinds: vec!["person".into()],
        tables: vec![LentTable { name: "people".into(), columns }],
        can_change: false,
    };
    home.expect(PARTIES).await.unwrap();
    let mut connection = home.connection().await.unwrap();
    let mut tx = connection.begin().await.unwrap();
    let allowed = Limits { lent: [people].into(), ..Limits::default() };
    Home::let_in(&mut tx, PARTIES, &allowed).await.unwrap();
    tx.commit().await.unwrap();
    drop(connection);
    let (parties, _) = home.guest(PARTIES).await.unwrap().unwrap();
    assert_eq!(ask(&parties, "select name from entities").await.unwrap(), ["(Leo)"]);
    assert_eq!(ask(&parties, "select at_home, birthday from people").await.unwrap(), ["(t,)"]);
    assert_eq!(ask(&parties, "select id from links").await.unwrap(), [""; 0]);
    is_refused(ask(&parties, "select phones from public.people").await);
    is_refused(ask(&parties, "select id from public.organizations").await);

    // An earlier version of the home brings the limits back that it had.
    let point = points.create("Before", RestorePointReason::Manual).await.unwrap();
    owner(home, "delete from hub.guests").await;
    assert!(home.guest(RECIPES).await.unwrap().is_none());
    points.restore(point.id).await.unwrap();
    let (guest, known) = home.guest(RECIPES).await.unwrap().unwrap();
    assert_eq!(known, limits);
    assert_eq!(ask(&guest, "select stars from recipes").await.unwrap(), ["(4)"]);
    is_refused(ask(&guest, "select birthday from people").await);

    // With less allowed, it gets to less at once.
    let mut connection = home.connection().await.unwrap();
    Home::let_in(&mut connection, RECIPES, &Limits { lent: vec![], ..limits }).await.unwrap();
    drop(connection);
    is_refused(ask(&guest, "select day from visits").await);
    assert_eq!(ask(&guest, "select name from entities").await.unwrap(), ["(Soup)"]);

    // Somebody tries it in a copy, where it gets to the same, and nothing of that happens here.
    let trial = Uuid::from_u128(77);
    points.begin_to_try(trial).await.unwrap();
    let copy = points.trial(home, trial);
    owner(&copy, "insert into entities (kind, name) values ('recipe', 'Pie')").await;
    let (there, _) = copy.guest(RECIPES).await.unwrap().unwrap();
    does(&there, "delete from entities where name = 'Soup'").await.unwrap();
    assert_eq!(ask(&there, "select name from entities").await.unwrap(), ["(Pie)"]);
    is_refused(ask(&there, "select birthday from people").await);
    let (guest, _) = home.guest(RECIPES).await.unwrap().unwrap();
    assert_eq!(ask(&guest, "select name from entities").await.unwrap(), ["(Soup)"]);
    points.end_trial(trial).await.unwrap();
    assert!(copy.connection().await.is_err());
    points.end_trial(trial).await.unwrap();

    // It is not needed any more. What it saved stays.
    home.show_out(RECIPES).await.unwrap();
    assert!(home.guest(RECIPES).await.unwrap().is_none());
    assert_eq!(ask(home, "select stars from dishes").await.unwrap(), ["(4)"]);
    drop(homes);
    engine.stop().await.unwrap();
}
