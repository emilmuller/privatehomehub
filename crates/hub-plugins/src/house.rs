//! The devices of the house, whichever plugins they come from.

use std::collections::{BTreeSet, HashMap};

use hub_home::Home;
use hub_house_line::{Guest, GuestNow, InOtherApps, Row};
use hub_protocol::house::{AUTOMATIC, ChangeDevice, Device, LATER, OWN};
use serde_json::{Value, json};
use sqlx::{AssertSqlSafe, types::Json};
use uuid::Uuid;

use crate::{
    PluginsError, Result,
    layout::{self, To},
};

/// All of them, as [`Device`] reads them. The key is only for the plugin.
const DEVICES: &str = "select jsonb_build_object(
        'id', d.id, 'plugin', d.plugin, 'key', d.key, 'name', coalesce(e.name, d.their_name, d.key), 'kind', d.kind,
        'what', d.what, 'room', r.name, 'room_id', r.id, 'state', d.state, 'is_on', d.is_on, 'level', d.level,
        'value', d.value, 'unit', d.unit, 'target', d.target, 'mode', d.mode,
        'details', d.details || coalesce(d.from_smart_home, '{}'),
        'can', d.can || case when d.from_smart_home ? 'by_hand' then $3 else '{}'::text[] end
            || case when d.from_smart_home ? 'later' then $4 else '{}'::text[] end, 'careful', d.careful,
        'reachable', d.reachable, 'minor', d.minor, 'hidden', d.hidden, 'changed_at', d.changed_at,
        'silent_since', d.silent_since, 'part_of', a.appliance,
        'parts', case when d.id in (select id from house_appliances) then
            (select coalesce(jsonb_agg(o.part order by o.rank), '[]') from house_parts o where o.appliance = d.id) end)
    from house_devices d join entities e on e.id = d.id
    left join house_parts a on a.part = d.id
    left join house_places p on p.device = coalesce(a.appliance, d.id) left join entities r on r.id = p.room where";

/// What the plugins call some of their devices.
pub type Keys = BTreeSet<(Uuid, String)>;

enum Which<'a> {
    All,
    /// Also those that are missing for a while.
    Ever,
    One(Uuid),
    /// Those that plugins brought, all of them or some. One that is missing for a while is here too.
    OfPlugins(Option<&'a Keys>),
}

async fn rows(home: &Home, which: Which<'_>) -> Result<Vec<Value>> {
    let (condition, some): (_, (Vec<Uuid>, Vec<&str>)) = match which {
        Which::All => ("d.missing_since is null", Default::default()),
        Which::Ever => ("true", Default::default()),
        Which::One(id) => ("d.missing_since is null and d.id = any($1)", (vec![id], vec![])),
        Which::OfPlugins(None) => ("d.plugin <> all($1)", (vec![OWN], vec![])),
        Which::OfPlugins(Some(keys)) => (
            "(d.plugin, d.key) in (select * from unnest($1, $2))",
            keys.iter().map(|(plugin, key)| (*plugin, key.as_str())).unzip(),
        ),
    };
    let query = format!("{DEVICES} {condition} order by e.name, d.id");
    let query = sqlx::query_scalar(AssertSqlSafe(query)).bind(some.0).bind(some.1).bind([AUTOMATIC]).bind([LATER]);
    Ok(query.fetch_all(&mut *home.connection().await?).await?.into_iter().map(|Json(row)| row).collect())
}

fn read(row: Value) -> Option<Device> {
    serde_json::from_value(row).inspect_err(|error| tracing::warn!("A device cannot be read: {error}")).ok()
}

pub async fn all(home: &Home) -> Result<Vec<Device>> {
    Ok(rows(home, Which::All).await?.into_iter().filter_map(read).collect())
}

/// Those that plugins brought, all or `some` of them, as the smart home gets them. One that is missing for a while is
/// still there, because automations may use it. `name` says what a plugin is called.
pub async fn guests(home: &Home, some: Option<&Keys>, name: impl Fn(Uuid) -> Option<String>) -> Result<Vec<Guest>> {
    let as_guest = |device: Device| {
        let mut details = device.details;
        (details.inside, details.graph, details.by_hand, details.later) = (None, None, None, Vec::new());
        let row = Row {
            key: Guest::key(device.id),
            name: device.name,
            kind: device.kind,
            what: device.what,
            room: None,
            floor: None,
            room_id: None,
            state: device.state,
            is_on: device.is_on,
            level: device.level,
            value: device.value,
            unit: device.unit,
            target: device.target,
            mode: device.mode,
            details,
            can: device.can.into_iter().filter(|command| command != AUTOMATIC && command != LATER).collect(),
            careful: device.careful,
            reachable: device.reachable,
        };
        Guest { id: device.id, row, through: name(device.plugin).unwrap_or_else(|| "A plugin".into()) }
    };
    Ok(rows(home, Which::OfPlugins(some)).await?.into_iter().filter_map(read).map(as_guest).collect())
}

/// Writes down what the smart home knows about devices of plugins.
pub async fn keep(home: &Home, guests: &[GuestNow]) -> Result<()> {
    let (ids, known): (Vec<_>, Vec<_>) = guests
        .iter()
        .map(|GuestNow { id, graph, by_hand, later }| {
            let mut known = json!({ "inside": id });
            graph.iter().for_each(|graph| known["graph"] = json!(graph));
            by_hand.iter().for_each(|by_hand| known["by_hand"] = json!(by_hand));
            later.iter().for_each(|later| known["later"] = json!(later));
            (*id, Json(known))
        })
        .unzip();
    sqlx::query(
        "update house_devices d set from_smart_home = n.known from unnest($1::uuid[], $2::jsonb[]) n (id, known)
         where d.id = n.id and d.from_smart_home is distinct from n.known",
    )
    .bind(ids)
    .bind(known)
    .execute(&mut *home.connection().await?)
    .await?;
    Ok(())
}

/// The key that the smart home knows a device by.
pub fn key_of(plugin: Uuid, key: String, id: Uuid) -> String {
    if plugin == OWN { key } else { Guest::key(id) }
}

/// The names and ids of all, by the keys that they have in the smart home.
pub async fn by_key(home: &Home) -> Result<HashMap<String, (Uuid, String)>> {
    let query = "select d.plugin, d.key, d.id, coalesce(e.name, d.their_name, d.key)
         from house_devices d join entities e on e.id = d.id";
    let rows: Vec<(Uuid, String, Uuid, String)> =
        sqlx::query_as(query).fetch_all(&mut *home.connection().await?).await?;
    let with_key = |(plugin, key, id, name)| (key_of(plugin, key, id), (id, name));
    Ok(rows.into_iter().map(with_key).collect())
}

/// Those that other apps see, such as Apple Home: their ids, and what the smart home has to know.
pub async fn in_other_apps(home: &Home) -> Result<Vec<(Uuid, InOtherApps)>> {
    // One that is missing for a while stays there. Otherwise people would have to put it into its room again in each app.
    let query = "select id, plugin, key, in_other_apps from house_devices";
    let said: Vec<(Uuid, Uuid, String, Option<bool>)> =
        sqlx::query_as(query).fetch_all(&mut *home.connection().await?).await?;
    let mut known: HashMap<_, _> = said.into_iter().map(|(id, plugin, key, said)| (id, (plugin, key, said))).collect();
    let devices: Vec<Device> = rows(home, Which::Ever).await?.into_iter().filter_map(read).collect();
    let is_there = |device: &Device, said: Option<bool>| match said {
        Some(said) => said && device.fits_other_apps(),
        None => device.is_in_other_apps(),
    };
    let shown: Vec<_> = devices
        .into_iter()
        .filter_map(|device| {
            let (plugin, key, said) = known.remove(&device.id)?;
            is_there(&device, said).then(|| (key_of(plugin, key, device.id), device))
        })
        .collect();
    let mut names: HashMap<String, usize> = HashMap::new();
    shown.iter().for_each(|(_, device)| *names.entry(device.name.clone()).or_default() += 1);
    let with_name = |(row, Device { id, name, room, .. }): (String, Device)| {
        // Nobody could tell two apart that are called the same.
        let name = match room.filter(|_| names.get(&name).is_some_and(|count| *count > 1)) {
            Some(room) => format!("{room} {name}"),
            None => name,
        };
        (id, InOtherApps { row, name })
    };
    Ok(shown.into_iter().map(with_name).collect())
}

/// From now on, other apps see these, or don't see them any more.
pub async fn show_in_other_apps(home: &Home, ids: &[Uuid], shows: bool) -> Result<()> {
    if ids.is_empty() {
        return Ok(());
    }
    let query = sqlx::query("update house_devices set in_other_apps = $2 where id = any($1)").bind(ids).bind(shows);
    query.execute(&mut *home.connection().await?).await?;
    Ok(())
}

/// One, and how its plugin sees it.
pub async fn one(home: &Home, id: Uuid) -> Result<(Device, Value)> {
    let row = rows(home, Which::One(id)).await?.pop().ok_or(PluginsError::NotFound)?;
    let device = read(row.clone()).ok_or(PluginsError::NotFound)?;
    Ok((device, row))
}

/// A room that nobody knows yet is only made if whoever asks `may_add` one.
pub async fn change(home: &Home, id: Uuid, change: ChangeDevice, may_add: bool) -> Result<Device> {
    one(home, id).await?;
    let to = match (change.room_id, change.room) {
        (Some(room), _) => Some(To::Room(room)),
        (None, Some(name)) if name.trim().is_empty() => Some(To::Nowhere),
        (None, Some(name)) => Some(To::Called { name, may_add }),
        (None, None) => None,
    };
    if let Some(to) = to {
        layout::place(home, id, to, change.only_this_part).await?;
    }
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
    if let Some(hidden) = change.hidden {
        let query = sqlx::query("update house_devices set hidden = $2 where id = $1");
        query.bind(id).bind(hidden).execute(&mut *connection).await?;
    }
    drop(connection);
    Ok(one(home, id).await?.0)
}
