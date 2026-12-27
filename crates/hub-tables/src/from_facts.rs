//! Details about people had a table of their own once. They are fields of the people now, like those of anything else.

use hub_home::{Home, sql::Trouble};
use sqlx::Connection;
use uuid::Uuid;

use crate::{NewField, Result, fields::write, thing_in};

/// Makes a field of each of them, once in each database. The table of the migrations says whether somebody has done it, because
/// the AI can make a table called `facts` at any time.
pub async fn take_over_facts(home: &Home) -> Result<()> {
    let mut connection = home.connection().await.map_err(Trouble::Home)?;
    let is_done = "select to_regclass('public._facts_migrations') is null or to_regclass('public.facts') is null";
    if sqlx::query_scalar(is_done).fetch_one(&mut *connection).await? {
        return Ok(());
    }
    let facts: Vec<(Uuid, String, String)> = sqlx::query_as(
        "select f.about, e.name, f.value from facts f join entities e on e.id = f.id where f.about is not null order by f.id",
    )
    .fetch_all(&mut *connection)
    .await?;
    let mut tx = connection.begin().await?;
    for (about, title, value) in facts {
        let Some(person) = thing_in(home, about).await? else { continue };
        let field = NewField { title, is: Some(value), ..NewField::default() };
        if let Err(error) = write(&mut tx, home, &person, &field).await {
            // The table stays, and nothing is lost.
            tracing::error!("A detail about somebody has not become a field: {error}");
            return Ok(());
        }
    }
    sqlx::raw_sql("delete from entities where kind = 'fact'; drop table facts; drop table _facts_migrations")
        .execute(&mut *tx)
        .await?;
    Ok(tx.commit().await?)
}
