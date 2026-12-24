//! What each person pinned to their Home. It is in their private database, where their AI can change it, too.

use hub_home::{Home, HomeError};
use hub_protocol::screens::Dock;

use crate::ScreenError;

/// More than this does not fit in a dock.
const MOST: usize = 40;

/// Puts the table into a private database.
pub(crate) async fn furnish(own: &Home) -> Result<(), HomeError> {
    let mut connection = own.connection().await?;
    sqlx::raw_sql(include_str!("dock.sql")).execute(&mut *connection).await?;
    own.announce_new_tables(&mut connection).await?;
    drop(connection);
    own.leave_out_of_search(&[("dock", &["*"])]).await
}

pub(crate) async fn read(own: &Home) -> Result<Dock, ScreenError> {
    let query = sqlx::query_scalar("select places from dock limit 1");
    match query.fetch_optional(&mut *own.connection().await?).await {
        // The AI can delete the table like any other. Then nobody has chosen anything.
        Err(sqlx::Error::Database(error)) if matches!(error.code().as_deref(), Some("42P01" | "42703")) => {
            Ok(Dock::default())
        }
        places => Ok(Dock { places: places? }),
    }
}

pub(crate) async fn keep(own: &Home, dock: Dock) -> Result<(), ScreenError> {
    furnish(own).await?;
    let mut connection = own.connection().await?;
    let Some(mut places) = dock.places else {
        sqlx::query("delete from dock").execute(&mut *connection).await?;
        return Ok(());
    };
    places.truncate(MOST);
    let query = "insert into dock (places) values ($1) on conflict (only_one) do update set places = excluded.places";
    sqlx::query(query).bind(places).execute(&mut *connection).await?;
    Ok(())
}
