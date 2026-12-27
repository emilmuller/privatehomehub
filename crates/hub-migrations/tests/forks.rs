//! A home that goes from one version to another, of the official hub and of a fork.

use std::path::PathBuf;

use hub_migrations::{Error, is_done, update};
use hub_postgres::Engine;
use sqlx::{
    PgPool,
    migrate::{Migration, MigrationType, Migrator},
};

const PETS: (i64, &str, &str) = (1, "pets", "create table pets (id int primary key, name text not null)");
const AGES: (i64, &str, &str) = (2, "ages", "alter table pets add age int");
const VETS: (i64, &str, &str) = (3, "vets", "create table vets (name text not null)");
/// What a fork adds to the feature. The number is a date, so no number of the official version is ever the same.
const TOYS: (i64, &str, &str) = (20270103120000, "fork toys", "alter table pets add toy text");

/// A version with these migrations.
fn version(migrations: &[(i64, &'static str, &'static str)]) -> Migrator {
    let migrations = migrations.iter().map(|&(number, name, sql)| {
        Migration::new(number, name.into(), MigrationType::Simple, sqlx::SqlStr::from_static(sql), false)
    });
    Migrator::with_migrations(migrations.collect())
}

#[tokio::test]
async fn a_home_goes_to_a_fork_and_back() {
    let folder = tempfile::tempdir().unwrap();
    let programs = std::env::var_os("HOMEHUB_POSTGRES_PROGRAMS").map(PathBuf::from);
    let engine = Engine::start(&folder.path().join("postgres"), programs.as_deref(), "admin").await.unwrap();
    let pool = PgPool::connect_with(engine.admin().clone()).await.unwrap();

    update(version(&[PETS]), &pool).await.unwrap();
    update(version(&[PETS, TOYS]), &pool).await.unwrap();
    sqlx::query("insert into pets values (1, 'Rex', 'ball')").execute(&pool).await.unwrap();

    // A feature that brings its tables when somebody needs them looks at this first.
    let mut connection = pool.acquire().await.unwrap();
    for (version, is_there) in [(version(&[PETS]), true), (version(&[PETS, AGES]), false)] {
        assert_eq!(is_done(&version, "_sqlx_migrations", &mut connection).await.unwrap(), is_there);
    }
    assert!(!is_done(&version(&[PETS]), "never_heard_of", &mut connection).await.unwrap());

    // The official version has gone on meanwhile. It leaves the toys alone, and can still add pets.
    update(version(&[PETS, AGES]), &pool).await.unwrap();
    sqlx::query("insert into pets (id, name, age) values (2, 'Momo', 3)").execute(&pool).await.unwrap();

    // The fork takes in what is new, although it has had a higher number already.
    update(version(&[PETS, AGES, TOYS]), &pool).await.unwrap();
    let pets: Vec<(String, Option<i32>, Option<String>)> =
        sqlx::query_as("select name, age, toy from pets order by id").fetch_all(&pool).await.unwrap();
    assert_eq!(pets, [("Rex".into(), None, Some("ball".into())), ("Momo".into(), Some(3), None)]);

    // An older version doesn't know what a newer one relies on, whoever made it.
    update(version(&[PETS, AGES, VETS]), &pool).await.unwrap();
    for older in [version(&[PETS, AGES]), version(&[PETS, AGES, TOYS])] {
        assert!(matches!(is_done(&older, "_sqlx_migrations", &mut connection).await, Err(Error::Newer)));
        assert!(matches!(update(older, &pool).await, Err(Error::Newer)));
    }
    update(version(&[PETS, AGES, VETS, TOYS]), &pool).await.unwrap();

    drop(connection);
    pool.close().await;
    engine.stop().await.unwrap();
}
