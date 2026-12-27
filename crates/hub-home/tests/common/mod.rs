//! Databases to try things in, and something in them that the AI could have made.
#![allow(dead_code, reason = "not every test needs all of it")]

use std::{
    path::{Path, PathBuf},
    time::Instant,
};

use hub_home::{
    Home,
    rooms::{Kept, Rooms},
};
use hub_live::Live;
use hub_postgres::{Database, Engine};
use sqlx::{
    AssertSqlSafe, Connection, PgPool,
    postgres::{PgConnectOptions, PgPoolOptions},
};

pub async fn open(admin: &PgConnectOptions, name: &'static str) -> Home {
    let database = Database { name, role: name, password: "home", max_connections: 20 };
    let administrator = PgPool::connect_with(admin.clone()).await.unwrap();
    database.ensure(&administrator).await.unwrap();
    administrator.close().await;
    Home::open(database.pool(admin), &Live::default()).await.unwrap()
}

pub async fn run(home: &Home, sql: &str) {
    let mut connection = home.connection().await.unwrap();
    sqlx::raw_sql(AssertSqlSafe(sql.to_owned())).execute(&mut *connection).await.unwrap();
    home.announce_new_tables(&mut connection).await.unwrap();
}

/// Every row of a query as text.
pub async fn all(home: &Home, sql: &str) -> Vec<String> {
    let rows = format!("set timezone = 'UTC'; select to_jsonb(q)::text from ({sql}) q order by 1");
    let (_, rows) = rows.split_once("; ").unwrap();
    let mut connection = home.connection().await.unwrap();
    sqlx::query_scalar(AssertSqlSafe(rows.to_owned())).fetch_all(&mut *connection).await.unwrap()
}

pub async fn has(home: &Home, table: &str) -> bool {
    all(home, &format!("select to_regclass('{table}') is not null as is_there")).await[0].contains("true")
}

/// The whole hub, and not only the part that somebody sees.
pub struct Hub {
    pub engine: Engine,
    /// Whoever owns the tables, and sees everything.
    pub owner: PgPool,
    pub rooms: Rooms,
}

/// With these tables, as if a feature had brought them.
pub async fn hub(folder: &Path, tables: &'static str) -> Hub {
    let programs = std::env::var_os("HOMEHUB_POSTGRES_PROGRAMS").map(PathBuf::from);
    let engine = Engine::start(folder, programs.as_deref(), "admin").await.unwrap();
    let furnish = move |home: Home| async move {
        run(&home, tables).await;
        Ok(())
    };
    let began = Instant::now();
    let rooms = Rooms::open(engine.admin(), |_| Ok("secret".into()), &Live::default(), tables, furnish).await.unwrap();
    println!("opened in {:.0?}", began.elapsed());
    let options = engine.admin().clone().username("hub_owner").password("secret").database("hub");
    let owner = PgPoolOptions::new().max_connections(2).connect_with(options).await.unwrap();
    Hub { engine, owner, rooms }
}

/// Every row of a query, for whoever sees everything.
pub async fn whole(owner: &PgPool, sql: &str) -> Vec<String> {
    let rows = format!("select to_jsonb(q)::text from ({sql}) q order by 1");
    sqlx::query_scalar(AssertSqlSafe(rows)).fetch_all(owner).await.unwrap()
}

/// What a program does in a room.
pub async fn does(room: &Home, sql: &str) -> Result<bool, sqlx::Error> {
    let mut connection = room.connection().await.unwrap();
    let mut tx = connection.begin().await?;
    let recording = room.begins(&mut tx).await.unwrap();
    sqlx::raw_sql(AssertSqlSafe(sql.to_owned())).execute(&mut *tx).await?;
    Ok(matches!(room.keeps(tx, recording).await.unwrap(), Kept::Yes))
}

/// The same for what has to work.
pub async fn must(room: &Home, sql: &str) {
    assert!(does(room, sql).await.unwrap(), "{sql}");
}

/// What the AI could have made for somebody who collects books.
pub const BOOKS: &str = "
    create type mood as enum ('sad', 'funny ''ha''');
    create table shelves (id int generated always as identity primary key, name text not null unique);
    comment on table shelves is 'Where the books are, says \"Leo\"';
    create table books (
        id uuid primary key references entities on delete cascade,
        shelf int references shelves on delete set null,
        reader uuid references people,
        gift_of uuid references entities on delete set null,
        mood mood not null default 'sad',
        moods mood[],
        price numeric(30, 20) check (price > 0),
        read_at timestamptz,
        cover bytea,
        after uuid references books,
        loud text generated always as (upper(coalesce(price::text, 'free'))) stored,
        added_at timestamptz not null default now()
    );
    create index books_by_price on books (price desc) where price is not null;
    comment on column books.price is '100% exact';
    create table \"Reading notes\" (n serial primary key, book uuid not null references books on delete cascade, words text);
    create function count_notes() returns trigger language plpgsql as $$
        begin update shelves set name = name || '+' where id = (select shelf from books b where b.id = new.book); return null; end $$;
    create trigger counts after insert on \"Reading notes\" for each row execute function count_notes();
    create view long_books as select e.name, b.price from books b join entities e using (id);
    create function dearest() returns text language sql stable as 'select name from long_books order by price desc limit 1';";
