//! Databases to try things in, and something in them that the AI could have made.
#![allow(dead_code, reason = "not every test needs all of it")]

use hub_home::{Home, RestorePoints};
use hub_live::{Live, To};
use hub_postgres::Database;
use sqlx::{AssertSqlSafe, PgPool, postgres::PgConnectOptions};

pub async fn open(admin: &PgConnectOptions, name: &'static str) -> Home {
    let database = Database { name, role: name, password: "home", max_connections: 20 };
    let administrator = PgPool::connect_with(admin.clone()).await.unwrap();
    database.ensure(&administrator).await.unwrap();
    administrator.close().await;
    let restore_points = RestorePoints::new(admin.clone(), &database, &Live::default(), To::Everyone);
    Home::open(database.pool(admin), &restore_points, &Live::default(), To::Everyone).await.unwrap()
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
