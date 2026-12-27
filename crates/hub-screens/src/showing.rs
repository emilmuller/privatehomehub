//! Finds the page for something of which somebody has only the id, such as an item of a list that the wiki names as a
//! source.

use hub_home::{Asking, Home, reads::tables_in};
use sqlx::AssertSqlSafe;
use uuid::Uuid;

use crate::{ScreenError, Screens, list};

impl Screens {
    /// The page that shows what is in this row of the database. If several do, it is the one that is about the least else.
    pub(crate) async fn showing(&self, asking: Asking, id: Uuid) -> Result<Option<Uuid>, ScreenError> {
        for (_, home) in self.databases(asking).await? {
            let Some(place) = Place::of(id, &home).await? else { continue };
            let mut best: Option<(usize, Uuid)> = None;
            for row in list(&home).await?.into_iter().filter(|row| row.broken.is_none() && row.brings().page) {
                let tables = tables_in(&home, &row.code).await?;
                let is_shown = match place.tables.is_empty() {
                    true => {
                        ['\'', '"', '`'].iter().any(|mark| row.code.contains(&format!("{mark}{}{mark}", place.kind)))
                    }
                    false => place.tables.iter().any(|table| tables.contains(table)),
                };
                if is_shown && best.is_none_or(|(fewest, _)| tables.len() < fewest) {
                    best = Some((tables.len(), row.screen));
                }
            }
            // Everybody knows the people who live here, but only some have a page about them.
            if let Some((_, screen)) = best {
                return Ok(Some(screen));
            }
        }
        Ok(None)
    }
}

/// Where something is in a database.
struct Place {
    /// Those with a row for it, without `entities`, where everything is.
    tables: Vec<String>,
    /// What it is, if it is an entity.
    kind: String,
}

impl Place {
    async fn of(id: Uuid, home: &Home) -> Result<Option<Self>, ScreenError> {
        let mut connection = home.room().await?.connection().await?;
        // The AI can make and change tables at any time.
        let all: Vec<String> = sqlx::query_scalar(
            "select c.relname::text from pg_class c join pg_attribute a on a.attrelid = c.oid
             where c.relnamespace = 'public'::regnamespace and c.relkind in ('r', 'p') and not c.relispartition
                 and a.attname = 'id' and a.atttypid = 'uuid'::regtype and c.relname not in ('links', 'screens')",
        )
        .fetch_all(&mut *connection)
        .await?;
        if all.is_empty() {
            return Ok(None);
        }
        let has_it = |table: &String| {
            let (name, text) = (table.replace('"', "\"\""), table.replace('\'', "''"));
            format!("select '{text}' from \"{name}\" where id = $1")
        };
        let query = all.iter().map(has_it).collect::<Vec<_>>().join(" union all ");
        let mut tables: Vec<String> =
            sqlx::query_scalar(AssertSqlSafe(query)).bind(id).fetch_all(&mut *connection).await?;
        if tables.is_empty() {
            return Ok(None);
        }
        let count = tables.len();
        tables.retain(|table| table != "entities");
        let kind = match tables.len() < count {
            true => {
                let kind = sqlx::query_scalar("select kind from entities where id = $1").bind(id);
                kind.fetch_optional(&mut *connection).await?.unwrap_or_default()
            }
            false => String::new(),
        };
        Ok(Some(Self { tables, kind }))
    }
}
