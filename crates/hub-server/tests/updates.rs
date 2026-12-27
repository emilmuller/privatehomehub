//! What a new version does with a home before it lets anybody in. How one takes the place of another is tested in
//! `hub-keeper`.

mod common;

use common::{TestHub, connect, family, role};
use sqlx::{AssertSqlSafe, Executor};
use uuid::Uuid;

#[tokio::test]
async fn a_new_version_looks_at_everything_with_the_eyes_of_everybody() {
    let hub = TestHub::start().await;
    assert_eq!(hub.running.troubles().await.unwrap(), []);
    family(&hub).await;
    assert_eq!(hub.running.troubles().await.unwrap(), []);
    // It has to work for the home as it is after a while as well.
    let hub = hub.restart().await;
    assert_eq!(hub.running.troubles().await.unwrap(), []);

    hub.home().await.execute("drop table calendars cascade").await.unwrap();
    let troubles = hub.running.troubles().await.unwrap();
    assert!(troubles.iter().any(|trouble| trouble.what.contains("calendars")), "{troubles:?}");
    hub.running.stop().await.unwrap();
}

/// Before the first public version, homes could send each other copies of pages. Each had a role of its own, which held it
/// back. Without that it must not run any more, and what people saved with it stays.
#[tokio::test]
async fn copies_of_pages_from_other_homes_are_gone() {
    let hub = TestHub::start().await;
    let (emil, _) = family(&hub).await;
    emil.screens().await.unwrap();
    let admin =
        async |hub: &TestHub| connect(&role(hub.folder.path(), "admin", "hub_admin").database("postgres")).await;
    let guest = format!("guest_{}", Uuid::now_v7().simple());
    for words in [
        format!("create role {guest} login"),
        // Something that still mentions it, as a restore point does.
        format!("grant connect on database postgres to {guest}"),
        "create role hub_add_ons login".to_owned(),
        "create database add_ons owner hub_add_ons".to_owned(),
        format!("create database home_trying_{}", Uuid::now_v7().simple()),
    ] {
        admin(&hub).await.execute(AssertSqlSafe(words)).await.unwrap();
    }
    let page = AssertSqlSafe(format!(
        r#"create table hub.guests (id uuid primary key, role text not null unique, limits jsonb not null, brought jsonb);
        create function hub.guest_kinds(to_change boolean) returns text[] language sql as $$ select '{{plant}}'::text[] $$;
        alter table entities enable row level security;
        create policy guests_see on entities for select using (kind = any (hub.guest_kinds(false)));
        create table plants (id uuid primary key references entities on delete cascade, days integer);
        with plant as (insert into entities (kind, name) values ('plant', 'Basil') returning id)
            insert into plants (id, days) select id, 3 from plant;
        create schema {guest};
        create view {guest}.entities as select id, name from entities;
        grant usage on schema {guest}, public to {guest};
        grant select on plants, {guest}.entities to {guest};
        grant select (id, kind) on entities to {guest};
        grant connect on database home to {guest};
        insert into hub.guests (id, role, limits)
            values (gen_random_uuid(), '{guest}', '{{"tables": {{"plants": "plants"}}}}');
        insert into screens (screen, name, code, brings) values
            (gen_random_uuid(), 'Plants', 'const view = () => [];', '{{"add_on": "{}"}}'),
            (gen_random_uuid(), 'Our page', 'const view = () => [];', null)"#,
        Uuid::now_v7(),
    ));
    hub.home().await.execute(page).await.unwrap();

    // A restore point can have them as well, and is brought back while the hub runs.
    let pages = async || emil.screens().await.unwrap().into_iter().map(|page| page.name).collect::<Vec<_>>();
    let ours = pages().await;
    assert!(ours.contains(&"Our page".to_owned()) && !ours.contains(&"Plants".to_owned()), "{ours:?}");

    let hub = hub.restart().await;
    assert_eq!(pages().await, ours);
    assert_eq!(hub.running.troubles().await.unwrap(), []);
    let left = "select datname::text from pg_database where datname ~ '^add_ons$|_trying_'
        union all select rolname || ' ' || rolcanlogin from pg_roles where rolname ~ '^guest_|^hub_add_ons$'";
    let left: Vec<String> = sqlx::query_scalar(left).fetch_all(&mut admin(&hub).await).await.unwrap();
    assert_eq!(left, [format!("{guest} false")]);
    let saved = "select name from plants join entities using (id) where not exists (select from screens where brings ? 'add_on')
        and to_regclass('hub.guests') is null and not (select relrowsecurity from pg_class where oid = 'entities'::regclass)";
    assert_eq!(sqlx::query_scalar::<_, String>(saved).fetch_one(&mut hub.home().await).await.unwrap(), "Basil");
    hub.running.stop().await.unwrap();
}
