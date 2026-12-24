use hub_protocol::plugins::Given;
use sqlx::{FromRow, PgPool, types::Json};
use uuid::Uuid;

use crate::Result;

pub(crate) struct Store(pub PgPool);

/// A plugin that is in use.
#[derive(Debug, Clone, FromRow)]
pub(crate) struct Row {
    pub id: Uuid,
    pub built_in: Option<String>,
    pub given: Json<Given>,
    pub account: Option<String>,
    pub ready: bool,
    pub paused: bool,
    /// Of one that was built here.
    pub code: Option<String>,
}

const ROWS: &str = "select id, built_in, given, account, ready, paused,
        (select code from programs where plugin = p.id order by id desc limit 1) as code
     from plugins p";

impl Store {
    pub async fn all(&self) -> Result<Vec<Row>> {
        Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!("{ROWS} order by added_at, id"))).fetch_all(&self.0).await?)
    }

    pub async fn add(&self, row: &Row, by: Uuid) -> Result<()> {
        sqlx::query(
            "insert into plugins (id, built_in, given, account, ready, paused, added_by)
             values ($1, $2, $3, $4, $5, $6, $7)",
        )
        .bind(row.id)
        .bind(&row.built_in)
        .bind(&row.given)
        .bind(&row.account)
        .bind(row.ready)
        .bind(row.paused)
        .bind(by)
        .execute(&self.0)
        .await?;
        Ok(())
    }

    pub async fn change(&self, row: &Row) -> Result<()> {
        sqlx::query("update plugins set given = $2, account = $3, ready = $4, paused = $5 where id = $1")
            .bind(row.id)
            .bind(&row.given)
            .bind(&row.account)
            .bind(row.ready)
            .bind(row.paused)
            .execute(&self.0)
            .await?;
        Ok(())
    }

    pub async fn add_program(&self, plugin: Uuid, code: &str, why: &str) -> Result<()> {
        sqlx::query("insert into programs (plugin, code, why) values ($1, $2, $3)")
            .bind(plugin)
            .bind(code)
            .bind(why)
            .execute(&self.0)
            .await?;
        Ok(())
    }

    pub async fn remove(&self, id: Uuid) -> Result<()> {
        sqlx::query("delete from plugins where id = $1").bind(id).execute(&self.0).await?;
        Ok(())
    }
}
