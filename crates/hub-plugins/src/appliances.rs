//! Lamps, heaters and everything else that isn't smart itself, and the devices that work them.
//!
//! What people say about them is kept here, as with rooms, so that it can be undone and comes back with a restore point.
//! How they are is worked out by the smart home, which has all of this as well and goes on without the hub. It says so with
//! a row for each, like for any other device of its own. [`settle`] sees to it that there is always one in `house_devices`.

use std::collections::HashSet;

use hub_home::{Doer, Home, Preview};
use hub_house_line::{Appliance, Guest};
use hub_protocol::house::{APPLIANCE, ChangeAppliance, Device, DeviceKind, KINDS_OF_APPLIANCES, NewAppliance, OWN};
use sqlx::{Connection, PgConnection};
use uuid::Uuid;

use crate::{PluginsError, Result, house, layout, tables};

pub(crate) fn kind_of(kind: DeviceKind) -> Result<String> {
    if !KINDS_OF_APPLIANCES.contains(&kind) {
        return Err(PluginsError::Refused("An appliance is a light, a fan or a switch".into()));
    }
    let kind = serde_json::to_value(kind).ok().and_then(|kind| Some(kind.as_str()?.to_owned()));
    kind.ok_or(PluginsError::NotFound)
}

/// Programs go by it, so it's a word like those that devices say themselves.
fn what_of(what: Option<String>) -> Result<Option<String>> {
    let what = what.map(|what| what.trim().to_lowercase().replace([' ', '-'], "_")).filter(|what| !what.is_empty());
    match what {
        Some(what) if !tables::is_name(&what) => {
            Err(PluginsError::Refused(format!("“{what}” has to be a word such as floor_lamp")))
        }
        what => Ok(what),
    }
}

/// Makes these the parts of an appliance, in this order, and nothing else.
async fn put_parts(tx: &mut PgConnection, home: &Home, id: Uuid, parts: &[Uuid]) -> Result<()> {
    let mut known = HashSet::new();
    let parts: Vec<Uuid> = parts.iter().copied().filter(|part| known.insert(*part)).collect();
    let all = house::all(home).await?;
    for part in &parts {
        let device = all.iter().find(|device| device.id == *part).ok_or(PluginsError::NotFound)?;
        if !device.can_be_part() {
            let why = match &device.details.made_by {
                _ if device.is_appliance() => "is an appliance itself",
                Some(_) => "is a virtual device of an automation",
                None => "can't be turned on and off, or isn't a light, switch or fan",
            };
            let why = format!("“{}” can't control an appliance, because it {why}", device.name);
            return Err(PluginsError::Refused(why));
        }
    }
    let query = sqlx::query("delete from house_parts where appliance = $1 and part <> all($2)");
    query.bind(id).bind(&parts).execute(&mut *tx).await?;
    sqlx::query(
        "insert into house_parts as p (part, appliance, rank)
         select part, $1, n from unnest($2::uuid[]) with ordinality o (part, n)
         on conflict (part) do update set appliance = excluded.appliance, rank = excluded.rank
         where (p.appliance, p.rank) is distinct from (excluded.appliance, excluded.rank)",
    )
    .bind(id)
    .bind(&parts)
    .execute(tx)
    .await?;
    Ok(())
}

/// Gives an appliance these parts as well, which belong to none yet. False if it isn't there any more.
pub(crate) async fn add_parts(tx: &mut PgConnection, id: Uuid, parts: &[Uuid]) -> Result<bool> {
    let added = sqlx::query(
        "insert into house_parts (part, appliance, rank)
         select part, a.id, n + (select coalesce(max(rank), 0) from house_parts where appliance = a.id)
         from house_appliances a, unnest($2::uuid[]) with ordinality o (part, n) where a.id = $1",
    );
    Ok(added.bind(id).bind(parts).execute(tx).await?.rows_affected() > 0)
}

pub async fn add(home: &Home, new: NewAppliance) -> Result<Device> {
    let mut connection = home.connection().await?;
    let mut tx = connection.begin().await?;
    let id = make(&mut tx, home, new).await?;
    tx.commit().await?;
    drop(connection);
    settle_all(home).await?;
    Ok(house::one(home, id).await?.0)
}

/// It is all there once [`settle_all`] has run.
pub(crate) async fn make(tx: &mut PgConnection, home: &Home, new: NewAppliance) -> Result<Uuid> {
    let (kind, what) = (kind_of(new.kind)?, what_of(new.what)?);
    let name = layout::name_of("device", &new.name)?;
    let id = layout::make(tx, APPLIANCE, &name).await?;
    let query = sqlx::query("insert into house_appliances (id, kind, what) values ($1, $2, $3)");
    query.bind(id).bind(kind).bind(what).execute(&mut *tx).await?;
    put_parts(tx, home, id, &new.parts).await?;
    let room = match new.room {
        Some(room) => Some(layout::known_room(tx, room).await?),
        None => {
            sqlx::query_scalar(
                "select r.room from house_parts p join house_places r on r.device = p.part
                 where p.appliance = $1 and r.room is not null order by p.rank limit 1",
            )
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?
        }
    };
    if let Some(room) = room {
        let query = sqlx::query("insert into house_places (device, room, chosen) values ($1, $2, true)");
        query.bind(id).bind(room).execute(tx).await?;
    }
    Ok(id)
}

pub async fn change(home: &Home, id: Uuid, change: ChangeAppliance) -> Result<Device> {
    let mut connection = home.connection().await?;
    let mut tx = connection.begin().await?;
    let there = sqlx::query_scalar::<_, Uuid>("select id from house_appliances where id = $1 for update");
    there.bind(id).fetch_optional(&mut *tx).await?.ok_or(PluginsError::NotFound)?;
    if let Some(kind) = change.kind {
        let query = sqlx::query("update house_appliances set kind = $2 where id = $1 and kind <> $2");
        query.bind(id).bind(kind_of(kind)?).execute(&mut *tx).await?;
    }
    if let Some(what) = change.what {
        let query = sqlx::query("update house_appliances set what = $2 where id = $1 and what is distinct from $2");
        query.bind(id).bind(what_of(what)?).execute(&mut *tx).await?;
    }
    if let Some(parts) = change.parts {
        put_parts(&mut tx, home, id, &parts).await?;
    }
    tx.commit().await?;
    drop(connection);
    settle_all(home).await?;
    Ok(house::one(home, id).await?.0)
}

/// What works it stays, and is on its own again.
pub async fn remove(home: &Home, id: Uuid) -> Result<()> {
    let query = sqlx::query("delete from entities where id = $1 and id in (select id from house_appliances)");
    if query.bind(id).execute(&mut *home.connection().await?).await?.rows_affected() == 0 {
        return Err(PluginsError::NotFound);
    }
    settle_all(home).await
}

/// Gives each of them a row in `house_devices`, until the smart home says how it is.
pub(crate) async fn settle(tx: &mut PgConnection) -> Result<(), sqlx::Error> {
    sqlx::query(
        "insert into house_devices (id, plugin, key, kind, what, their_name)
         select a.id, $1, a.id || $2, a.kind, a.what, e.name from house_appliances a join entities e using (id)
         where a.id not in (select id from house_devices) on conflict do nothing",
    )
    .bind(OWN)
    .bind(format!("/{}", Guest::PART))
    .execute(tx)
    .await
    .map(drop)
}

/// That and everything else that follows from what people have said. Nobody has to undo it.
pub(crate) async fn settle_all(home: &Home) -> Result<()> {
    Doer::nobody(Preview::none(async {
        let mut connection = home.connection().await?;
        let mut tx = connection.begin().await?;
        settle(&mut tx).await?;
        layout::settle(&mut tx).await?;
        Ok(tx.commit().await?)
    }))
    .await
}

/// All of them, as the smart home gets them.
pub async fn all(home: &Home) -> Result<Vec<Appliance>> {
    let rows: Vec<(Uuid, String, String, Option<String>, Vec<Uuid>, Vec<Uuid>, Vec<String>)> = sqlx::query_as(
        "select a.id, e.name, a.kind, a.what,
             coalesce(array_agg(d.id order by p.rank) filter (where d.id is not null), '{}'),
             coalesce(array_agg(d.plugin order by p.rank) filter (where d.id is not null), '{}'),
             coalesce(array_agg(d.key order by p.rank) filter (where d.id is not null), '{}')
         from house_appliances a join entities e using (id)
         left join house_parts p on p.appliance = a.id left join house_devices d on d.id = p.part
         group by a.id, e.name, a.kind, a.what order by a.id",
    )
    .fetch_all(&mut *home.connection().await?)
    .await?;
    let appliance =
        |(id, name, kind, what, parts, plugins, keys): (_, _, String, _, Vec<Uuid>, Vec<Uuid>, Vec<String>)| {
            let keys = parts.into_iter().zip(plugins).zip(keys);
            let key = |((part, plugin), key)| if plugin == OWN { key } else { Guest::key(part) };
            let kind = serde_json::from_value(kind.into()).unwrap_or_default();
            Appliance { id, name, kind, what, parts: keys.map(key).collect() }
        };
    Ok(rows.into_iter().map(appliance).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_it_is_becomes_a_word() {
        assert_eq!(what_of(Some(" Floor lamp".into())).unwrap().as_deref(), Some("floor_lamp"));
        assert_eq!(what_of(Some(" ".into())).unwrap(), None);
        assert!(what_of(Some("lamp; drop".into())).is_err());
        assert!(kind_of(DeviceKind::Lock).is_err());
        assert_eq!(kind_of(DeviceKind::Light).unwrap(), "light");
    }
}
