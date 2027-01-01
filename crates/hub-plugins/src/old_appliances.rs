//! Lamps and appliances that come from another system, with the import of a home.
//!
//! What controls them was imported as well, but connects in any order, and the bulb of a lamp that somebody has turned off
//! only after days. So they wait in a table. The first part that is there makes the appliance, and the others join it. From
//! then on it is like any other, and nothing here changes what people have decided about it.

use std::collections::{HashMap, HashSet};

use hub_home::{Doer, Home, Preview};
use hub_protocol::house::{NewAppliance, OWN, OldAppliance};
use sqlx::Connection;
use uuid::Uuid;

use crate::{Result, appliances, house, layout};

#[derive(sqlx::FromRow)]
struct Waiting {
    key: String,
    name: String,
    kind: String,
    what: Option<String>,
    room: Option<String>,
    parts: Vec<String>,
    appliance: Option<Uuid>,
}

/// The keys of all that were ever imported, also of those that somebody has removed since.
pub async fn known(home: &Home) -> Result<HashSet<String>> {
    let keys: Vec<String> =
        sqlx::query_scalar("select key from house_old_appliances").fetch_all(&mut *home.connection().await?).await?;
    Ok(keys.into_iter().collect())
}

/// Lets them wait for their parts. One that is here already stays as it is.
pub async fn add(home: &Home, all: &[OldAppliance]) -> Result<()> {
    let mut connection = home.connection().await?;
    for one in all {
        let parts: Vec<&str> = one.parts.iter().filter_map(|part| part.part.as_deref()).collect();
        if parts.is_empty() {
            continue;
        }
        let query = "insert into house_old_appliances as o (key, name, kind, what, room, parts)
            values ($1, $2, $3, $4, $5, $6)
            on conflict (seen_by, key) do update set name = excluded.name, kind = excluded.kind, what = excluded.what,
                room = excluded.room, parts = excluded.parts
            where o.appliance is null and o.done_at is null";
        let query = sqlx::query(query).bind(&one.key).bind(&one.name).bind(appliances::kind_of(one.kind)?);
        query.bind(&one.what).bind(&one.room).bind(parts).execute(&mut *connection).await?;
    }
    drop(connection);
    settle(home).await
}

/// Goes on with those that have a part here now.
pub(crate) async fn settle(home: &Home) -> Result<()> {
    if Doer::nobody(Preview::none(join(home))).await? {
        appliances::settle_all(home).await?;
    }
    Ok(())
}

/// Says whether there is anything new.
async fn join(home: &Home) -> Result<bool> {
    let mut connection = home.connection().await?;
    let mut tx = connection.begin().await?;
    let waiting = "select key, name, kind, what, room, parts, appliance from house_old_appliances o
        where done_at is null and exists (select from house_devices d where d.plugin = $1 and d.key = any(o.parts))
        order by added_at, key for update";
    let waiting: Vec<Waiting> = sqlx::query_as(waiting).bind(OWN).fetch_all(&mut *tx).await?;
    if waiting.is_empty() {
        return Ok(false);
    }
    let keys: HashMap<String, Uuid> = sqlx::query_as("select key, id from house_devices where plugin = $1")
        .bind(OWN)
        .fetch_all(&mut *tx)
        .await?
        .into_iter()
        .collect();
    let mut wholes: HashMap<Uuid, Uuid> =
        sqlx::query_as("select part, appliance from house_parts").fetch_all(&mut *tx).await?.into_iter().collect();
    let able: HashSet<Uuid> =
        house::all(home).await?.iter().filter(|one| one.can_be_part()).map(|one| one.id).collect();
    let mut is_new = false;
    for one in waiting {
        let is_here = |part: &&String| keys.get(*part).is_some_and(|id| able.contains(id));
        let (here, mut missing): (Vec<&String>, Vec<&String>) = one.parts.iter().partition(is_here);
        let here: Vec<Uuid> = here.into_iter().map(|part| keys[part]).collect();
        if here.is_empty() {
            continue;
        }
        let whole = match (one.appliance, here.iter().find_map(|part| wholes.get(part))) {
            (Some(known), _) => {
                // Somebody can have removed it meanwhile, or use the bulb elsewhere.
                let free: Vec<Uuid> = here.into_iter().filter(|part| !wholes.contains_key(part)).collect();
                if appliances::add_parts(&mut tx, known, &free).await? {
                    wholes.extend(free.into_iter().map(|part| (part, known)));
                }
                known
            }
            // Somebody has set it up here themselves, so they have decided what belongs to it.
            (None, Some(known)) => {
                missing.clear();
                *known
            }
            (None, None) => {
                let room = match &one.room {
                    Some(room) => layout::room_called(&mut tx, room).await.ok(),
                    None => None,
                };
                let kind = serde_json::from_value(one.kind.into()).unwrap_or_default();
                let new = NewAppliance { name: one.name, kind, what: one.what, parts: here.clone(), room };
                let id = appliances::make(&mut tx, home, new).await?;
                wholes.extend(here.into_iter().map(|part| (part, id)));
                id
            }
        };
        let query = "update house_old_appliances set appliance = $2, parts = $3,
            done_at = case when cardinality($3::text[]) = 0 then now() end where key = $1";
        sqlx::query(query).bind(&one.key).bind(whole).bind(&missing).execute(&mut *tx).await?;
        is_new = true;
    }
    tx.commit().await?;
    Ok(is_new)
}
