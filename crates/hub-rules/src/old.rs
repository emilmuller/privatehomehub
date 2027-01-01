//! What another system did automatically before the home moved here. The hub can't run any of it. It waits in a list until
//! the assistant has written it anew, or somebody dismisses it.

use std::collections::BTreeMap;

use hub_house_line::{Ask, InCode};
use hub_protocol::house::{Meaning, OldAutomation, OldKind, SetRoomHeating, WaitingAutomation};
use serde_json::Value;
use sqlx::types::Json;
use uuid::Uuid;

use crate::{Automations, Result, RulesError, Who, heating::TARGETS};

#[derive(sqlx::FromRow)]
struct Row {
    id: Uuid,
    key: String,
    name: String,
    kind: Json<OldKind>,
    is_on: bool,
    code: String,
    means: Json<Vec<Meaning>>,
}

/// The parts of all devices by their keys in the smart home, with their ids and names.
type Parts = BTreeMap<String, (Uuid, String)>;

impl Row {
    /// The devices of it that the hub hasn't heard yet.
    fn waits_for(&self, parts: &Parts) -> Vec<String> {
        let unknown = self.means.0.iter().filter_map(|one| one.part.as_ref()).filter(|part| !parts.contains_key(*part));
        // It has one part with this number until then.
        let name = |part: &String| Some(parts.get(&format!("{}/0", part.split_once('/')?.0))?.1.clone());
        let mut names: Vec<String> = unknown.filter_map(name).collect();
        names.sort();
        names.dedup();
        names
    }

    /// What a thermostat was made of, if all of it is here. One that cools is something else.
    fn heating(&self, parts: &Parts) -> Option<SetRoomHeating> {
        let code: Value = serde_json::from_str(&self.code).ok().filter(|_| self.kind.0 == OldKind::Thermostat)?;
        let options = &code["options"];
        if code["platform"] != "generic_thermostat" || options["ac_mode"] == true {
            return None;
        }
        let device = |name: &Value| {
            let part = self.means.0.iter().find(|one| *name == *one.name)?.part.as_ref()?;
            parts.get(part).map(|(id, _)| *id)
        };
        // Nobody heats a room to 45 °C.
        let celsius = |target: f64| if target > 45. { (target - 32.) / 1.8 } else { target };
        let target = code["target"].as_f64().map(|target| (celsius(target) * 2.).round() / 2.);
        Some(SetRoomHeating {
            sensors: vec![device(&options["target_sensor"])?],
            heaters: vec![device(&options["heater"])?],
            target: target.filter(|target| TARGETS.contains(target)),
        })
    }
}

impl Automations {
    /// Those that nobody has set up here yet, in the order in which they were there. They concern everyone at home, and
    /// children don't set up anything.
    pub async fn waiting(&self, who: &Who) -> Result<Vec<WaitingAutomation>> {
        if who.is_child {
            return Ok(Vec::new());
        }
        let rows = self.old_rows().await?;
        let mut parts = Parts::new();
        if rows.iter().flat_map(|row| &row.means.0).any(|one| one.part.is_some()) {
            // A plug that a heater is on stands for the heater.
            let there = self.0.plugins.devices().await?;
            let there: BTreeMap<Uuid, Uuid> =
                there.iter().map(|device| (device.id, device.part_of.unwrap_or(device.id))).collect();
            let known = self.0.plugins.devices_by_key().await?;
            let is_there = |(key, (id, name)): (String, (Uuid, String))| Some((key, (*there.get(&id)?, name)));
            parts.extend(known.into_iter().filter_map(is_there));
        }
        let shown = |row: Row| {
            let (heating, waits_for) = (row.heating(&parts), row.waits_for(&parts));
            WaitingAutomation { id: row.id, name: row.name, kind: row.kind.0, is_on: row.is_on, heating, waits_for }
        };
        Ok(rows.into_iter().map(shown).collect())
    }

    /// Those thermostats are done whose heaters an automation here controls now.
    pub(crate) async fn heats_now(&self, who: &Who, heaters: &[Uuid], automation: Uuid) -> Result<()> {
        for waiting in self.waiting(who).await? {
            let is_it = |old: &SetRoomHeating| old.heaters.iter().all(|heater| heaters.contains(heater));
            if waiting.heating.as_ref().is_some_and(is_it) {
                self.is_done(who, waiting.id, Some(automation)).await?;
            }
        }
        Ok(())
    }

    /// One of them with its code, by its name or id.
    pub async fn waiting_one(&self, who: &Who, name: &str) -> Result<Option<(Uuid, OldAutomation)>> {
        if who.is_child {
            return Ok(None);
        }
        let is_it = |row: &Row| row.id.to_string() == name || row.name.to_lowercase() == name.to_lowercase();
        let Some(row) = self.old_rows().await?.into_iter().find(is_it) else { return Ok(None) };
        let (kind, mut means) = (row.kind.0, row.means.0);
        // Whoever writes it anew needs the names here.
        if means.iter().any(|one| one.part.is_some())
            && let Ok(InCode { parts, .. }) = self.0.plugins.ask_smart_home(&Ask::InCode).await
        {
            for one in &mut means {
                if let Some(name) = one.part.as_ref().and_then(|part| parts.get(part)) {
                    one.what += &format!(". Here it's `{name}` from \"devices\"");
                }
            }
        }
        Ok(Some((
            row.id,
            OldAutomation { key: row.key, name: row.name, kind, is_on: row.is_on, code: row.code, means },
        )))
    }

    async fn old_rows(&self) -> Result<Vec<Row>> {
        let query = "select id, key, name, to_jsonb(kind) as kind, is_on, code, means from house_old_automations
            where done_at is null order by added_at, id";
        Ok(sqlx::query_as(query).fetch_all(&mut *self.0.family.connection().await?).await?)
    }

    /// Puts them into the list. One that somebody has dismissed or set up stays away.
    pub(crate) async fn add_old(&self, all: &[OldAutomation]) -> Result<()> {
        let mut connection = self.0.family.connection().await?;
        for old in all {
            let kind = serde_json::to_value(old.kind).ok().and_then(|kind| Some(kind.as_str()?.to_owned()));
            let query = "insert into house_old_automations (key, name, kind, is_on, code, means)
                values ($1, $2, $3, $4, $5, $6)
                on conflict (seen_by, key) do update set name = excluded.name, is_on = excluded.is_on, code = excluded.code,
                    means = excluded.means";
            let query = sqlx::query(query).bind(&old.key).bind(&old.name).bind(kind.unwrap_or_default());
            query.bind(old.is_on).bind(&old.code).bind(Json(&old.means)).execute(&mut *connection).await?;
        }
        Ok(())
    }

    /// It's done by an automation here now, or nobody wants it any more.
    pub async fn is_done(&self, who: &Who, id: Uuid, by: Option<Uuid>) -> Result<()> {
        if who.is_child {
            return Err(RulesError::Refused("Ask a parent to do this".into()));
        }
        let query =
            "update house_old_automations set done_at = now(), automation = $2 where id = $1 and done_at is null";
        let query = sqlx::query(query).bind(id).bind(by);
        let done = query.execute(&mut *self.0.family.connection().await?).await?;
        if done.rows_affected() == 0 {
            return Err(RulesError::NotFound);
        }
        Ok(())
    }

    /// Those wait again whose automation isn't there any more, such as after an undo. `all` are those that there are.
    pub(crate) async fn wait_again(&self, all: &[Uuid]) -> Result<()> {
        let mut connection = self.0.family.connection().await?;
        let query = "select id from house_old_automations where automation <> all($1)";
        let without: Vec<Uuid> = sqlx::query_scalar(query).bind(all).fetch_all(&mut *connection).await?;
        // Even an update of nothing tells every app to look.
        if !without.is_empty() {
            let query = "update house_old_automations set done_at = null, automation = null where id = any($1)";
            sqlx::query(query).bind(without).execute(&mut *connection).await?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_thermostat_says_what_it_was_made_of() {
        let (sensor, heater) = (Uuid::now_v7(), Uuid::now_v7());
        let part = |key: &str, id, name: &str| (key.to_owned(), (id, name.to_owned()));
        let parts = Parts::from([
            part("one/1", sensor, "Air"),
            part("two/1", heater, "Heater"),
            part("three/0", Uuid::now_v7(), "Fan"),
        ]);
        let of = |options: Value, target: Value| {
            let means =
                |name: &str, part: &str| Meaning { name: name.into(), part: Some(part.into()), ..Meaning::default() };
            let code =
                json!({ "platform": "generic_thermostat", "name": "Room", "options": options, "target": target });
            let row = Row {
                id: Uuid::nil(),
                key: "thermostat 1".into(),
                name: "Room".into(),
                kind: Json(OldKind::Thermostat),
                is_on: true,
                code: code.to_string(),
                means: Json(vec![
                    means("sensor.air", "one/1"),
                    means("switch.heater", "two/1"),
                    means("fan.a", "three/1"),
                ]),
            };
            assert_eq!(row.waits_for(&parts), ["Fan"]);
            row.heating(&parts)
        };
        let usual = json!({ "heater": "switch.heater", "target_sensor": "sensor.air", "ac_mode": false });
        let setup = |target| Some(SetRoomHeating { sensors: vec![sensor], heaters: vec![heater], target });
        assert_eq!(of(usual.clone(), json!(18.5)), setup(Some(18.5)));
        assert_eq!(of(usual.clone(), json!(68)), setup(Some(20.)), "in °F");
        assert_eq!(of(usual, json!(35)), setup(None), "too warm for a room");
        assert_eq!(of(json!({ "heater": "fan.a", "target_sensor": "sensor.air" }), json!(20)), None, "not here");
        let cools = json!({ "heater": "switch.heater", "target_sensor": "sensor.air", "ac_mode": true });
        assert_eq!(of(cools, json!(20)), None);
    }
}
