//! The devices of the house, whichever plugins they come from.

use std::collections::HashMap;

use hub_home::Home;
use hub_protocol::house::{ChangeDevice, Device};
use serde_json::Value;
use sqlx::{AssertSqlSafe, types::Json};
use uuid::Uuid;

use crate::{PluginsError, Result};

/// All of them, as [`Device`] reads them. The key is only for the plugin.
const DEVICES: &str = "select jsonb_build_object(
        'id', d.id, 'plugin', d.plugin, 'key', d.key, 'name', coalesce(e.name, d.their_name, d.key), 'kind', d.kind,
        'what', d.what, 'room', d.room, 'state', d.state, 'is_on', d.is_on, 'level', d.level, 'value', d.value,
        'unit', d.unit, 'target', d.target, 'mode', d.mode, 'details', d.details, 'can', d.can, 'careful', d.careful,
        'reachable', d.reachable, 'minor', d.minor, 'hidden', d.hidden, 'changed_at', d.changed_at,
        'silent_since', d.silent_since)
    from house_devices d join entities e on e.id = d.id
    where d.missing_since is null and ($1::uuid is null or d.id = $1)
    order by e.name, d.id";

async fn rows(home: &Home, one: Option<Uuid>) -> Result<Vec<Value>> {
    let query = sqlx::query_scalar(AssertSqlSafe(DEVICES)).bind(one);
    Ok(query.fetch_all(&mut *home.connection().await?).await?.into_iter().map(|Json(row)| row).collect())
}

fn read(row: Value) -> Option<Device> {
    serde_json::from_value(row).inspect_err(|error| tracing::warn!("A device cannot be read: {error}")).ok()
}

pub async fn all(home: &Home) -> Result<Vec<Device>> {
    Ok(rows(home, None).await?.into_iter().filter_map(read).collect())
}

/// The names and ids of those that this plugin brought, by the keys that they have there.
pub async fn by_key(home: &Home, plugin: Uuid) -> Result<HashMap<String, (Uuid, String)>> {
    let query =
        "select d.key, d.id, coalesce(e.name, d.their_name, d.key) from house_devices d join entities e on e.id = d.id
        where d.plugin = $1";
    let rows: Vec<(String, Uuid, String)> =
        sqlx::query_as(query).bind(plugin).fetch_all(&mut *home.connection().await?).await?;
    Ok(rows.into_iter().map(|(key, id, name)| (key, (id, name))).collect())
}

/// One, and how its plugin sees it.
pub async fn one(home: &Home, id: Uuid) -> Result<(Device, Value)> {
    let row = rows(home, Some(id)).await?.pop().ok_or(PluginsError::NotFound)?;
    let device = read(row.clone()).ok_or(PluginsError::NotFound)?;
    Ok((device, row))
}

pub async fn change(home: &Home, id: Uuid, change: ChangeDevice) -> Result<Device> {
    one(home, id).await?;
    let mut connection = home.connection().await?;
    if let Some(name) = change.name.as_deref().map(str::trim) {
        // Without a name it gets back the one it came with.
        sqlx::query(
            "update entities e set name = coalesce(nullif($2, ''), d.their_name, e.name), updated_at = now()
             from house_devices d where e.id = $1 and d.id = $1",
        )
        .bind(id)
        .bind(name)
        .execute(&mut *connection)
        .await?;
    }
    sqlx::query(
        "update house_devices set
             room = case when $2::text is null then room else nullif(trim($2), '') end,
             hidden = coalesce($3, hidden)
         where id = $1",
    )
    .bind(id)
    .bind(change.room)
    .bind(change.hidden)
    .execute(&mut *connection)
    .await?;
    drop(connection);
    Ok(one(home, id).await?.0)
}
