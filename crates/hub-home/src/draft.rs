//! The home as it would be after a change that nobody has made yet.
//!
//! A draft is a list of changed rows, the same that [`undo`](crate::undo) keeps, only for the other direction. Nothing is
//! copied and nothing is written. On a connection of [`Home::with_draft`], each table with changes is hidden behind a view
//! of the same name that puts the changes on top of it. So every part of the hub sees them without knowing about drafts,
//! nobody else does, and nobody has to wait. What is below them is the home as it is now.
//!
//! What this trial cannot do: tables without a primary key, tables that a draft makes, and views that were there before,
//! such as the one with the birthdays, which look past it.

use std::collections::BTreeMap;

use hub_postgres::{quote_name, quote_text};
use serde_json::{Map, Value, json};
use sqlx::{Connection, PgConnection};

use crate::{
    Home, HomeConnection, HomeError, Result,
    undo::{self, Change, Recorded},
};

/// Changes to one database that are not made yet.
#[derive(Debug, Clone, Default)]
pub struct Draft {
    changes: Recorded,
}

impl Draft {
    pub fn changes(&self) -> &[Change] {
        &self.changes.rows
    }

    /// Shows the changes on this connection for as long as it is open. Nothing can be written on it.
    pub(crate) async fn show(&self, connection: &mut HomeConnection) -> Result<()> {
        connection.close_on_drop();
        let keys = undo::keys(connection).await?;
        let mut views = String::new();
        for (table, rows) in self.rows(&keys) {
            let (name, rows) = (quote_name(table), quote_text(&Value::from(rows).to_string()));
            let key: Vec<_> =
                keys[table].iter().map(|column| format!("{}, t.{}", quote_text(column), quote_name(column))).collect();
            let key = format!("jsonb_build_object({})", key.join(", "));
            views += &format!(
                "create temp view {name} as
                 with draft as materialized (select d -> 'key' as key, d -> 'new' as new, d -> 'set' as set
                                             from jsonb_array_elements({rows}::jsonb) d)
                 select t.* from public.{name} t where not exists (select from draft where key = {key})
                 union all
                 select r.* from public.{name} t join draft on key = {key} and set <> 'null',
                     lateral jsonb_populate_record(t, set) r
                 union all
                 select r.* from draft, lateral jsonb_populate_record(null::public.{name}, new) r where new <> 'null';"
            );
        }
        views += "set default_transaction_read_only = on";
        sqlx::raw_sql(sqlx::AssertSqlSafe(views)).execute(&mut **connection).await?;
        Ok(())
    }

    /// What has become of each row in the end: its key, and either all of it if it is new, or the columns that are
    /// different. Neither if it is gone.
    fn rows<'a>(&'a self, keys: &std::collections::HashMap<String, Vec<String>>) -> BTreeMap<&'a str, Vec<Value>> {
        type Row = Option<Map<String, Value>>;
        let read = |row: &Option<String>| -> Row { serde_json::from_str(row.as_deref()?).ok() };
        let mut found: BTreeMap<(&str, String), (Value, Row, Row)> = BTreeMap::new();
        for change in &self.changes.rows {
            let Some(columns) = keys.get(&change.table) else { continue };
            let (was, became) = (read(&change.was), read(&change.became));
            let Some(any) = was.as_ref().or(became.as_ref()) else { continue };
            let key: Map<_, _> = columns.iter().map(|column| (column.clone(), any[column].clone())).collect();
            let key = Value::from(key);
            let row = found.entry((&change.table, key.to_string())).or_insert((key, was, None));
            row.2 = became;
        }
        let mut rows: BTreeMap<&str, Vec<Value>> = BTreeMap::new();
        for ((table, _), (key, was, became)) in found {
            let row = match (was, became) {
                (None, None) => continue,
                (None, Some(new)) => json!({ "key": key, "new": new, "set": null }),
                (Some(_), None) => json!({ "key": key, "new": null, "set": null }),
                (Some(was), Some(mut became)) => {
                    became.retain(|column, value| was.get(column) != Some(value));
                    json!({ "key": key, "new": null, "set": became })
                }
            };
            rows.entry(table).or_default().push(row);
        }
        rows
    }

    /// Returns how many changes do not fit any more, because somebody has changed the same things since.
    async fn make(&self, tx: &mut PgConnection) -> Result<usize> {
        Ok(undo::undo(tx, &self.changes.turned_around()).await?)
    }
}

impl Home {
    /// The same home with these changes. It can only be looked at.
    pub fn with_draft(&self, draft: Draft) -> Self {
        Self { draft: Some(draft.into()), ..self.clone() }
    }

    /// Adds what `work` changes to a draft. Nothing of it happens. `None` if it makes tables or changes too much.
    pub async fn try_out<E: From<HomeError> + From<sqlx::Error>>(
        &self,
        draft: &Draft,
        work: impl AsyncFnOnce(&mut PgConnection) -> std::result::Result<(), E>,
    ) -> std::result::Result<Option<Draft>, E> {
        let mut connection = self.connection().await?;
        let mut tx = connection.begin().await?;
        draft.make(&mut tx).await?;
        let recording = undo::record(&mut tx).await?;
        work(&mut tx).await?;
        let recorded = recording.end(&mut tx).await?.filter(|recorded| recorded.tables.is_empty());
        tx.rollback().await?;
        Ok(recorded.map(|recorded| {
            let mut changes = draft.changes.clone();
            changes.rows.extend(recorded.rows);
            Draft { changes }
        }))
    }

    /// Makes the changes for good, all of them or none. Returns how many do not fit any more.
    pub async fn apply(&self, draft: &Draft) -> Result<usize> {
        let mut connection = self.connection().await?;
        let mut tx = connection.begin().await?;
        let misfits = draft.make(&mut tx).await?;
        match misfits {
            0 => tx.commit().await?,
            _ => tx.rollback().await?,
        }
        Ok(misfits)
    }
}
