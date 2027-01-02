//! The floors and rooms of the home, and which device is in which room.
//!
//! This is what people say, or else the system that a device comes from, so it is kept in tables of its own:
//! `house_devices` only follows what the devices do, and going back to a restore point leaves that alone. The name of its
//! room is there as well, for whoever reads that table with a query. [`settle`] writes it after every change.

use std::collections::HashMap;

use hub_home::Home;
use hub_house_line::Rooms;
use hub_protocol::house::{ChangeFloor, ChangeRoom, FLOOR, Floor, Layout, NewFloor, NewRoom, ROOM, Room, is_same};
use serde_json::Value;
use sqlx::{AssertSqlSafe, Connection, PgConnection, types::Json};
use uuid::Uuid;

use crate::{PluginsError, Result, house};

const LONGEST_NAME: usize = 80;

type Done<T> = std::result::Result<T, sqlx::Error>;

/// Two of them at once would both make the same room, or put two at the same place.
async fn takes_turn(tx: &mut PgConnection) -> Done<()> {
    sqlx::query("select pg_advisory_xact_lock(hashtext('hub.layout'))").execute(tx).await.map(drop)
}

/// A name that somebody has given.
pub(crate) fn name_of(what: &str, name: &str) -> Result<String> {
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    match name.chars().count() {
        0 => Err(PluginsError::Refused(format!("Enter a name for the {what}"))),
        1..=LONGEST_NAME => Ok(name),
        _ => Err(PluginsError::Refused(format!("The name of the {what} is too long"))),
    }
}

async fn read(tx: &mut PgConnection) -> Done<Layout> {
    let floors: Vec<(Uuid, String)> =
        sqlx::query_as("select id, name from house_floors f join entities using (id) order by f.rank, name, id")
            .fetch_all(&mut *tx)
            .await?;
    let rooms: Vec<(Uuid, String, Option<Uuid>)> = sqlx::query_as(
        "select r.id, e.name, r.floor from house_rooms r
         join entities e on e.id = r.id left join house_floors f on f.id = r.floor
         left join entities n on n.id = f.id
         order by f.rank nulls last, n.name, f.id, r.rank, e.name, r.id",
    )
    .fetch_all(tx)
    .await?;
    Ok(Layout {
        floors: floors.into_iter().map(|(id, name)| Floor { id, name }).collect(),
        rooms: rooms.into_iter().map(|(id, name, floor)| Room { id, name, floor }).collect(),
    })
}

pub async fn all(home: &Home) -> Result<Layout> {
    Ok(read(&mut *home.connection().await?).await?)
}

/// All of it for the smart home, with the keys that it knows the devices by.
pub async fn rooms(home: &Home) -> Result<Rooms> {
    let mut connection = home.connection().await?;
    let layout = read(&mut connection).await?;
    let places: Vec<(Uuid, String, Uuid, Uuid)> = sqlx::query_as(
        "select d.plugin, d.key, d.id, p.room from house_places p join house_devices d on d.id = p.device
         where p.room is not null",
    )
    .fetch_all(&mut *connection)
    .await?;
    let places = places.into_iter().map(|(plugin, key, id, room)| (house::key_of(plugin, key, id), room)).collect();
    Ok(Rooms { layout, places })
}

/// Writes the names of the rooms into the table with the devices, and which ones are parts of an appliance, wherever that is
/// different there. A plug is where its lamp is.
pub async fn settle(tx: &mut PgConnection) -> Done<()> {
    sqlx::query(
        "update house_devices d set room = n.name, part_of = n.appliance from (
             select d.id, a.appliance, e.name from house_devices d
             left join house_parts a on a.part = d.id
             left join house_places p on p.device = coalesce(a.appliance, d.id) left join entities e on e.id = p.room) n
         where n.id = d.id and (d.room, d.part_of) is distinct from (n.name, n.appliance)",
    )
    .execute(tx)
    .await
    .map(drop)
}

/// Says so if there is no such room.
pub(crate) async fn known_room(tx: &mut PgConnection, id: Uuid) -> Result<Uuid> {
    let room = sqlx::query_scalar("select id from house_rooms where id = $1").bind(id).fetch_optional(tx).await?;
    room.ok_or(PluginsError::NotFound)
}

/// The room that is called like this, or a new one.
pub(crate) async fn room_called(tx: &mut PgConnection, name: &str) -> Result<Uuid> {
    takes_turn(tx).await?;
    let name = name_of("room", name)?;
    match read(tx).await?.rooms.iter().find(|room| is_same(&room.name, &name)) {
        Some(room) => Ok(room.id),
        None => Ok(make_room(tx, &name, None).await?),
    }
}

// Their order

/// The rank of something among others that comes after `at` of them. Nothing if nothing fits between two of them.
fn between(ranks: &[f64], at: usize) -> Option<f64> {
    let (Some(first), Some(last)) = (ranks.first(), ranks.last()) else { return Some(0.) };
    match at {
        0 => Some(first - 1.),
        at if at >= ranks.len() => Some(last + 1.),
        at => {
            let (before, after) = (ranks[at - 1], ranks[at]);
            Some(f64::midpoint(before, after)).filter(|middle| before < *middle && *middle < after)
        }
    }
}

/// `others` are those that it is among, in their order.
async fn put(tx: &mut PgConnection, table: &str, id: Uuid, others: &[Uuid], at: usize) -> Done<()> {
    let ranks =
        format!("select rank from unnest($1::uuid[]) with ordinality o (id, n) join {table} using (id) order by n");
    let ranks: Vec<f64> = sqlx::query_scalar(AssertSqlSafe(ranks)).bind(others).fetch_all(&mut *tx).await?;
    if let Some(rank) = between(&ranks, at) {
        let update = format!("update {table} set rank = $2 where id = $1");
        return sqlx::query(AssertSqlSafe(update)).bind(id).bind(rank).execute(tx).await.map(drop);
    }
    let mut order = others.to_vec();
    order.insert(at.min(order.len()), id);
    let update =
        format!("update {table} t set rank = n from unnest($1::uuid[]) with ordinality o (id, n) where o.id = t.id");
    sqlx::query(AssertSqlSafe(update)).bind(order).execute(tx).await.map(drop)
}

async fn put_room(tx: &mut PgConnection, id: Uuid, floor: Option<Uuid>, at: Option<usize>) -> Done<()> {
    let others: Vec<Uuid> = read(tx).await?.on(floor).map(|room| room.id).filter(|other| *other != id).collect();
    put(tx, "house_rooms", id, &others, at.unwrap_or(others.len())).await
}

async fn put_floor(tx: &mut PgConnection, id: Uuid, at: Option<usize>) -> Done<()> {
    let others: Vec<Uuid> = read(tx).await?.floors.iter().map(|floor| floor.id).filter(|other| *other != id).collect();
    put(tx, "house_floors", id, &others, at.unwrap_or(others.len())).await
}

// Rooms

/// Says so if another room there is called the same, because nobody could tell them apart.
fn is_free(layout: &Layout, name: &str, floor: Option<Uuid>, id: Option<Uuid>) -> Result<()> {
    if layout.on(floor).any(|room| Some(room.id) != id && is_same(&room.name, name)) {
        let place = floor.and_then(|floor| layout.floor(floor)).map(|floor| format!(" on “{}”", floor.name));
        let place = place.unwrap_or_default();
        return Err(PluginsError::Refused(format!("There is already a room called “{name}”{place}")));
    }
    Ok(())
}

fn floor_of(layout: &Layout, floor: Option<Uuid>) -> Result<Option<Uuid>> {
    match floor {
        Some(id) if layout.floor(id).is_none() => Err(PluginsError::NotFound),
        floor => Ok(floor),
    }
}

/// Something new with a name.
pub(crate) async fn make(tx: &mut PgConnection, kind: &str, name: &str) -> Done<Uuid> {
    let id = Uuid::now_v7();
    let query = sqlx::query("insert into entities (id, kind, name) values ($1, $2, $3)");
    query.bind(id).bind(kind).bind(name).execute(tx).await?;
    Ok(id)
}

async fn rename(tx: &mut PgConnection, id: Uuid, name: &str) -> Done<()> {
    let query = sqlx::query("update entities set name = $2, updated_at = now() where id = $1 and name <> $2");
    query.bind(id).bind(name).execute(tx).await.map(drop)
}

async fn make_room(tx: &mut PgConnection, name: &str, floor: Option<Uuid>) -> Done<Uuid> {
    let id = make(tx, ROOM, name).await?;
    sqlx::query("insert into house_rooms (id, floor) values ($1, $2)").bind(id).bind(floor).execute(&mut *tx).await?;
    put_room(tx, id, floor, None).await?;
    Ok(id)
}

pub async fn add_room(home: &Home, new: NewRoom) -> Result<Room> {
    let mut connection = home.connection().await?;
    let mut tx = connection.begin().await?;
    takes_turn(&mut tx).await?;
    let layout = read(&mut tx).await?;
    let (name, floor) = (name_of("room", &new.name)?, floor_of(&layout, new.floor)?);
    is_free(&layout, &name, floor, None)?;
    let id = make_room(&mut tx, &name, floor).await?;
    tx.commit().await?;
    Ok(Room { id, name, floor })
}

pub async fn change_room(home: &Home, id: Uuid, change: ChangeRoom) -> Result<Room> {
    let mut connection = home.connection().await?;
    let mut tx = connection.begin().await?;
    takes_turn(&mut tx).await?;
    let layout = read(&mut tx).await?;
    let before = layout.room(id).ok_or(PluginsError::NotFound)?;
    let name = change.name.map_or_else(|| Ok(before.name.clone()), |name| name_of("room", &name))?;
    let floor = floor_of(&layout, change.floor.unwrap_or(before.floor))?;
    if name != before.name || floor != before.floor {
        is_free(&layout, &name, floor, Some(id))?;
    }
    rename(&mut tx, id, &name).await?;
    if floor != before.floor {
        let query = sqlx::query("update house_rooms set floor = $2 where id = $1");
        query.bind(id).bind(floor).execute(&mut *tx).await?;
    }
    if floor != before.floor || change.at.is_some() {
        put_room(&mut tx, id, floor, change.at).await?;
    }
    settle(&mut tx).await?;
    tx.commit().await?;
    Ok(Room { id, name, floor })
}

/// The devices in it are in no room afterwards. The systems that they come from don't bring it back.
pub async fn remove_room(home: &Home, id: Uuid) -> Result<()> {
    let mut connection = home.connection().await?;
    let mut tx = connection.begin().await?;
    takes_turn(&mut tx).await?;
    let query = sqlx::query("delete from entities where id = $1 and id in (select id from house_rooms)");
    if query.bind(id).execute(&mut *tx).await?.rows_affected() == 0 {
        return Err(PluginsError::NotFound);
    }
    settle(&mut tx).await?;
    Ok(tx.commit().await?)
}

// Floors

async fn make_floor(tx: &mut PgConnection, name: &str, at: Option<usize>) -> Done<Uuid> {
    let id = make(tx, FLOOR, name).await?;
    sqlx::query("insert into house_floors (id) values ($1)").bind(id).execute(&mut *tx).await?;
    put_floor(tx, id, at).await?;
    Ok(id)
}

fn is_free_for_floor(layout: &Layout, name: &str, id: Option<Uuid>) -> Result<()> {
    match layout.floors.iter().any(|floor| Some(floor.id) != id && is_same(&floor.name, name)) {
        true => Err(PluginsError::Refused(format!("There is already a floor called “{name}”"))),
        false => Ok(()),
    }
}

pub async fn add_floor(home: &Home, new: NewFloor) -> Result<Floor> {
    let mut connection = home.connection().await?;
    let mut tx = connection.begin().await?;
    takes_turn(&mut tx).await?;
    let name = name_of("floor", &new.name)?;
    is_free_for_floor(&read(&mut tx).await?, &name, None)?;
    let id = make_floor(&mut tx, &name, new.at).await?;
    tx.commit().await?;
    Ok(Floor { id, name })
}

pub async fn change_floor(home: &Home, id: Uuid, change: ChangeFloor) -> Result<Floor> {
    let mut connection = home.connection().await?;
    let mut tx = connection.begin().await?;
    takes_turn(&mut tx).await?;
    let layout = read(&mut tx).await?;
    let before = layout.floor(id).ok_or(PluginsError::NotFound)?;
    let name = change.name.map_or_else(|| Ok(before.name.clone()), |name| name_of("floor", &name))?;
    if name != before.name {
        is_free_for_floor(&layout, &name, Some(id))?;
        rename(&mut tx, id, &name).await?;
    }
    if change.at.is_some() {
        put_floor(&mut tx, id, change.at).await?;
    }
    tx.commit().await?;
    Ok(Floor { id, name })
}

/// Its rooms stay, and are on none afterwards.
pub async fn remove_floor(home: &Home, id: Uuid) -> Result<()> {
    let mut connection = home.connection().await?;
    let mut tx = connection.begin().await?;
    takes_turn(&mut tx).await?;
    let query = sqlx::query("delete from entities where id = $1 and id in (select id from house_floors)");
    if query.bind(id).execute(&mut *tx).await?.rows_affected() == 0 {
        return Err(PluginsError::NotFound);
    }
    Ok(tx.commit().await?)
}

// Devices

/// Where somebody wants a device to be.
pub enum To {
    Room(Uuid),
    /// Only with `may_add`, there can be a new one.
    Called {
        name: String,
        may_add: bool,
    },
    Nowhere,
}

/// Puts a device into a room because somebody at home says so, with everything else that is the same thing and was in the
/// same room. `only_this_part` is for a switch with two buttons that turn on lamps in two rooms.
pub async fn place(home: &Home, device: Uuid, to: To, only_this_part: bool) -> Result<()> {
    let mut connection = home.connection().await?;
    let mut tx = connection.begin().await?;
    takes_turn(&mut tx).await?;
    let layout = read(&mut tx).await?;
    // Whoever moves a plug moves the lamp on it.
    let appliance: Option<Uuid> = sqlx::query_scalar("select appliance from house_parts where part = $1")
        .bind(device)
        .fetch_optional(&mut *tx)
        .await?;
    let device = appliance.unwrap_or(device);
    let now: Option<Uuid> = sqlx::query_scalar("select room from house_places where device = $1")
        .bind(device)
        .fetch_optional(&mut *tx)
        .await?
        .flatten();
    let room = match to {
        To::Nowhere => None,
        To::Room(id) => Some(layout.room(id).ok_or(PluginsError::NotFound)?.id),
        To::Called { name, may_add } => {
            let name = name_of("room", &name)?;
            let mut known = layout.rooms.iter().filter(|room| is_same(&room.name, &name));
            // It is in one of these already.
            let is_here = now.filter(|now| known.clone().any(|room| room.id == *now));
            match is_here.or(known.next().map(|room| room.id)) {
                Some(id) => Some(id),
                None if may_add => Some(make_room(&mut tx, &name, None).await?),
                None => return Err(PluginsError::Refused(format!("There is no room called “{name}”"))),
            }
        }
    };
    sqlx::query(
        "insert into house_places (device, room, chosen)
         select o.id, $2, true from house_devices d join house_devices o on o.id = d.id
             or not $3 and o.plugin = d.plugin
                and (o.details ->> 'inside' = d.details ->> 'inside' or o.details ->> 'thing' = d.details ->> 'thing')
                and (select p.room from house_places p where p.device = o.id) is not distinct from $4
                and o.id not in (select part from house_parts)
         where d.id = $1
         on conflict (device) do update set room = excluded.room, chosen = true",
    )
    .bind(device)
    .bind(room)
    .bind(only_this_part)
    .bind(now)
    .execute(&mut *tx)
    .await?;
    settle(&mut tx).await?;
    Ok(tx.commit().await?)
}

/// A floor as a plugin says it: only its name, or also how high it is, from 0 for the one on the ground.
fn read_floor(floor: &Value) -> Option<(String, Option<f64>)> {
    let name = floor.as_str().or(floor["name"].as_str())?;
    Some((name_of("floor", name).ok()?, floor["level"].as_f64()))
}

/// Follows where a plugin says that its devices are, before that is written into `house_devices`. What somebody at home has
/// decided stays, and so do the names of rooms and floors: here, they are only what the plugin knows them by.
pub async fn follow(tx: &mut PgConnection, plugin: Uuid, rows: &[Value]) -> Done<()> {
    if rows.iter().any(|row| row["room_id"].is_string()) {
        // What an automation makes, and it knows the rooms of the hub themselves.
        let placed = sqlx::query(
            "insert into house_places as p (device, room)
             select d.id, h.id from jsonb_to_recordset($2) r (key text, room_id text)
             join house_devices d on d.plugin = $1 and d.key = r.key join house_rooms h on h.id::text = r.room_id
             on conflict (device) do update set room = excluded.room
             where not p.chosen and p.room is distinct from excluded.room",
        );
        if placed.bind(plugin).bind(Json(rows)).execute(&mut *tx).await?.rows_affected() > 0 {
            settle(tx).await?;
        }
    }
    #[derive(sqlx::FromRow)]
    struct Moved {
        id: Uuid,
        room: Option<String>,
        floor: Option<Json<Value>>,
        their_floor: Option<Json<Value>>,
    }
    let moved: Vec<Moved> = sqlx::query_as(
        "select d.id, nullif(trim(r.room), '') as room, r.floor, d.their_floor
         from jsonb_to_recordset($2) r (key text, room text, floor jsonb)
         join house_devices d on d.plugin = $1 and d.key = r.key left join house_places p on p.device = d.id
         where (r.room is distinct from d.their_room or r.floor is distinct from d.their_floor
                or r.room is not null and p.device is null) and p.chosen is not true",
    )
    .bind(plugin)
    .bind(Json(rows))
    .fetch_all(&mut *tx)
    .await?;
    if moved.is_empty() {
        return Ok(());
    }
    takes_turn(&mut *tx).await?;
    let mut places: HashMap<Option<String>, Vec<Moved>> = HashMap::new();
    for one in moved {
        places.entry(one.room.as_ref().map(|room| room.to_lowercase())).or_default().push(one);
    }
    for devices in places.into_values() {
        let ids: Vec<Uuid> = devices.iter().map(|one| one.id).collect();
        let room = match devices[0].room.as_ref().and_then(|room| name_of("room", room).ok()) {
            Some(name) => Some(their_room(tx, plugin, &name, &ids).await?),
            None => None,
        };
        let said = |floor: &Option<Json<Value>>| read_floor(&floor.as_ref()?.0);
        if let Some((room, floor)) = room.zip(devices.iter().find_map(|one| said(&one.floor))) {
            let before = devices.iter().find_map(|one| said(&one.their_floor));
            on_their_floor(tx, room, floor, before.map(|(name, _)| name)).await?;
        }
        sqlx::query(
            "insert into house_places (device, room) select unnest($1::uuid[]), $2
             on conflict (device) do update set room = excluded.room",
        )
        .bind(&ids)
        .bind(room)
        .execute(&mut *tx)
        .await?;
    }
    settle(tx).await
}

/// The room that a plugin calls like this, for these devices.
async fn their_room(tx: &mut PgConnection, plugin: Uuid, name: &str, devices: &[Uuid]) -> Done<Uuid> {
    // Where the others are that it says the same about, whatever the room is called here by now.
    let known: Option<Uuid> = sqlx::query_scalar(
        "select p.room from house_devices d join house_places p on p.device = d.id
         where d.plugin = $1 and lower(trim(d.their_room)) = lower($2) and not p.chosen and p.room is not null
         group by p.room order by count(*) desc limit 1",
    )
    .bind(plugin)
    .bind(name)
    .fetch_optional(&mut *tx)
    .await?;
    if let Some(known) = known {
        return Ok(known);
    }
    if let Some(room) = read(tx).await?.rooms.into_iter().find(|room| is_same(&room.name, name)) {
        return Ok(room.id);
    }
    // All that was in a room is in one with another name now, so somebody has renamed it there. Here, it only has the new
    // name if nobody has given it another one.
    let renamed: Option<Uuid> = sqlx::query_scalar(
        "select p.room from house_places p join house_devices d on d.id = p.device join entities e on e.id = p.room
         where p.room in (select room from house_places where device = any($1))
         group by p.room, e.name
         having bool_and(p.device = any($1)) and count(*) = cardinality($1)
            and bool_and(lower(trim(d.their_room)) = lower(e.name))",
    )
    .bind(devices)
    .fetch_optional(&mut *tx)
    .await?;
    match renamed {
        Some(room) => {
            rename(tx, room, name).await?;
            Ok(room)
        }
        None => make_room(tx, name, None).await,
    }
}

/// Puts a room on the floor where a plugin says that it is, unless somebody has put it on another one than the plugin has
/// said `before`.
async fn on_their_floor(
    tx: &mut PgConnection,
    room: Uuid,
    (name, level): (String, Option<f64>),
    before: Option<String>,
) -> Done<()> {
    let layout = read(tx).await?;
    let now = layout.room(room).and_then(|room| layout.floor(room.floor?)).map(|floor| &floor.name);
    if now.is_some_and(|now| is_same(now, &name) || !before.is_some_and(|before| is_same(now, &before))) {
        return Ok(());
    }
    let floor = match layout.floors.iter().find(|floor| is_same(&floor.name, &name)) {
        Some(floor) => floor.id,
        None => {
            let id = make_floor(tx, &name, None).await?;
            if let Some(level) = level {
                let query = sqlx::query("update house_floors set rank = $2 where id = $1");
                query.bind(id).bind(level).execute(&mut *tx).await?;
            }
            id
        }
    };
    sqlx::query("update house_rooms set floor = $2 where id = $1").bind(room).bind(floor).execute(&mut *tx).await?;
    put_room(tx, room, Some(floor), None).await
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn everything_fits_between_two_others() {
        assert_eq!((between(&[], 3), between(&[4.], 0), between(&[4.], 1)), (Some(0.), Some(3.), Some(5.)));
        assert_eq!((between(&[1., 2.], 1), between(&[1., 2.], 9)), (Some(1.5), Some(3.)));
        // They have to be counted again.
        assert_eq!((between(&[1., 1.], 1), between(&[1., 1. + f64::EPSILON], 1)), (None, None));
    }

    #[test]
    fn floors_come_with_or_without_their_height() {
        assert_eq!(read_floor(&json!(" Upstairs ")), Some(("Upstairs".into(), None)));
        assert_eq!(read_floor(&json!({ "name": "Basement", "level": -1 })), Some(("Basement".into(), Some(-1.))));
        assert_eq!((read_floor(&json!("")), read_floor(&json!(2)), read_floor(&Value::Null)), (None, None, None));
    }

    #[test]
    fn names_are_tidy() {
        assert_eq!(name_of("room", "  Living   room ").unwrap(), "Living room");
        assert!(name_of("room", " ").is_err() && name_of("room", &"a".repeat(81)).is_err());
    }
}
