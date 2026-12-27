//! Restore points of two people, in real databases.

use std::path::PathBuf;

use hub_home::{Home, RestorePoints, Tables};
use hub_live::{Live, To};
use hub_postgres::{Database, Engine};
use hub_protocol::RestorePointReason;
use sqlx::{
    Connection, PgConnection, PgPool, SqlSafeStr,
    migrate::{Migration, MigrationType, Migrator},
    postgres::PgConnectOptions,
};

/// Everything that a database can read about all of them.
const ABOUT_DATABASES: &str =
    "select coalesce(string_agg(d::text || coalesce(shobj_description(oid, 'pg_database'), ''), ' '), '')
     || (select coalesce(string_agg(description, ' '), '') from pg_shdescription) from pg_database d";

async fn open(admin: &PgConnectOptions, name: &'static str) -> (Home, RestorePoints) {
    let database = Database { name, role: name, password: "secret", max_connections: 10 };
    let administrator = PgPool::connect_with(admin.clone()).await.unwrap();
    hub_postgres::close_shared_databases(&administrator).await.unwrap();
    database.ensure(&administrator).await.unwrap();
    administrator.close().await;
    let points = RestorePoints::new(admin.clone(), &database, &Live::default(), To::Everyone);
    points.clean_up().await.unwrap();
    let home = Home::open(database.pool(admin), &points, &Live::default(), To::Everyone).await.unwrap();
    (home, points)
}

async fn reads(home: &Home, sql: &'static str) -> String {
    sqlx::query_scalar(sql).fetch_one(&mut *home.connection().await.unwrap()).await.unwrap()
}

#[tokio::test]
async fn nobody_else_reads_what_a_restore_point_is_called() {
    let folder = tempfile::tempdir().unwrap();
    let programs = std::env::var_os("HOMEHUB_POSTGRES_PROGRAMS").map(PathBuf::from);
    let engine = Engine::start(&folder.path().join("postgres"), programs.as_deref(), "admin").await.unwrap();
    let (anna, annas) = open(engine.admin(), "anna").await;
    let (emma, emmas) = open(engine.admin(), "emma").await;

    const LABEL: &str = "Before: Add the surprise trip to Emma's birthday";
    let point = annas.create(LABEL, RestorePointReason::BeforeAiChange).await.unwrap();
    assert!(!reads(&emma, ABOUT_DATABASES).await.contains("surprise"));
    assert!(!reads(&anna, ABOUT_DATABASES).await.contains("surprise"));
    let elsewhere = engine.admin().clone().username("emma").password("secret").database("postgres");
    assert!(PgConnection::connect_with(&elsewhere).await.is_err(), "Emma's database can read the list");
    assert!(emmas.list().await.unwrap().is_empty());

    // One that an earlier version has made says it in the open.
    let mut admin = PgConnection::connect_with(engine.admin()).await.unwrap();
    let copy = format!("anna_restore_{}", point.id.simple());
    let tell = format!(
        "do $$ declare facts text := (select r.facts from restore_points r); begin
        execute format('comment on database {copy} is %L', facts); delete from restore_points; end $$"
    );
    sqlx::raw_sql(sqlx::AssertSqlSafe(tell)).execute(&mut admin).await.unwrap();
    assert!(reads(&emma, ABOUT_DATABASES).await.contains("surprise"));
    annas.clean_up().await.unwrap();
    assert!(!reads(&emma, ABOUT_DATABASES).await.contains("surprise"));
    assert_eq!(annas.list().await.unwrap()[0].label, LABEL);

    // It still brings back what was there, and the version it replaces has a name too.
    sqlx::raw_sql("insert into entities (kind, name) values ('note', 'New')")
        .execute(&mut *anna.connection().await.unwrap())
        .await
        .unwrap();
    let replaced = annas.restore(point.id).await.unwrap();
    assert_eq!(reads(&anna, "select count(*)::text from entities where name = 'New'").await, "0");
    assert_eq!(replaced.label, format!("Before restoring “{LABEL}”"));
    annas.delete(point.id).await.unwrap();
    let left: Vec<_> = annas.list().await.unwrap().into_iter().map(|point| point.id).collect();
    assert_eq!(left, [replaced.id]);

    // One that was interrupted halfway is gone at the next start.
    sqlx::raw_sql("delete from restore_points").execute(&mut admin).await.unwrap();
    annas.clean_up().await.unwrap();
    let copies = "select count(*) from pg_database where datname like 'anna_restore_%'";
    assert_eq!(sqlx::query_scalar::<_, i64>(copies).fetch_one(&mut admin).await.unwrap(), 0);

    drop((anna, emma));
    admin.close().await.unwrap();
    engine.stop().await.unwrap();
}

#[tokio::test]
async fn an_old_restore_point_gets_the_tables_of_today() {
    let folder = tempfile::tempdir().unwrap();
    let programs = std::env::var_os("HOMEHUB_POSTGRES_PROGRAMS").map(PathBuf::from);
    let engine = Engine::start(&folder.path().join("postgres"), programs.as_deref(), "admin").await.unwrap();
    let (home, points) = open(engine.admin(), "home").await;
    let does = async |sql: &'static str| {
        sqlx::raw_sql(sql).execute(&mut *home.connection().await.unwrap()).await.unwrap();
    };
    does("insert into entities (kind, name) values ('note', 'Old')").await;
    let old = points.create("Old", RestorePointReason::Manual).await.unwrap();
    does("delete from entities where name = 'Old'").await;

    // A new version has a feature with a table of its own.
    let feature = |sql: &'static str| {
        points.clone().with_update(move |home| {
            Box::pin(async move {
                sqlx::raw_sql(sql).execute(&mut *home.connection().await?).await?;
                Ok(())
            })
        })
    };
    let broken = feature("create table wishes (id int); select 1 / 0");
    let error = broken.restore(old.id).await.unwrap_err();
    assert!(matches!(error, hub_home::HomeError::OldRestorePoint), "{error}");
    assert_eq!(reads(&home, "select count(*)::text from entities where name = 'Old'").await, "0");
    assert_eq!(points.list().await.unwrap().len(), 1);

    feature("create table if not exists wishes (id int)").restore(old.id).await.unwrap();
    assert_eq!(reads(&home, "select count(*)::text from entities where name = 'Old'").await, "1");
    assert_eq!(reads(&home, "select count(*)::text from wishes").await, "0");

    drop(home);
    engine.stop().await.unwrap();
}

/// Going back to a time before a feature was there takes its tables away. Whoever needs them next makes them again.
#[tokio::test]
async fn a_feature_gets_its_tables_back_after_somebody_restored_an_older_version() {
    static GARDEN: Tables = Tables::new(migrations, "_garden_migrations", &[]);
    fn migrations() -> Migrator {
        let sql = "create table plants (name text)".into_sql_str();
        let first = Migration::new(20270101000000, "plants".into(), MigrationType::Simple, sql, false);
        Migrator::with_migrations(vec![first])
    }
    let folder = tempfile::tempdir().unwrap();
    let programs = std::env::var_os("HOMEHUB_POSTGRES_PROGRAMS").map(PathBuf::from);
    let engine = Engine::start(&folder.path().join("postgres"), programs.as_deref(), "admin").await.unwrap();
    let (home, points) = open(engine.admin(), "home").await;
    let before = points.create("Before the garden", RestorePointReason::BeforeAiChange).await.unwrap();
    GARDEN.furnish(&home).await.unwrap();
    GARDEN.furnish(&home).await.unwrap();
    assert_eq!(reads(&home, "select count(*)::text from plants").await, "0");
    points.restore(before.id).await.unwrap();
    assert_eq!(reads(&home, "select (to_regclass('plants') is null)::text").await, "true");
    GARDEN.furnish(&home).await.unwrap();
    assert_eq!(reads(&home, "select count(*)::text from plants").await, "0");
}
