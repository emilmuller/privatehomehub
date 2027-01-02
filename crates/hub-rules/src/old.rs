//! What another system did automatically before the home moved here. The hub can't run any of it. It waits in a list until
//! somebody sets it up. The hub writes what is simple anew itself (`hub-rewrite`), and the assistant writes the rest.

use std::collections::BTreeMap;

use hub_house_line::{Appliance, Ask, InCode};
use hub_protocol::{
    Audience,
    house::{
        Automation, Device, Meaning, OldAutomation, OldKind, SaveAutomation, SetRoomHeating, SetScene,
        WaitingAutomation,
    },
};
use hub_rewrite::{Home, Name, Unknown, Written, rewrite};
use serde_json::Value;
use sqlx::types::Json;
use uuid::Uuid;

use crate::{
    Automations, Result, RulesError, Saved, Who,
    heating::TARGETS,
    old_scenes::{scene, sets},
};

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

/// A part of a device here. If it controls a lamp, it stands for the lamp.
#[derive(Clone)]
pub(crate) struct Part {
    /// How it is called itself.
    pub name: String,
    pub id: Uuid,
    /// Whether that is the one of a lamp, or another appliance.
    pub is_appliance: bool,
}

/// All of them by their keys in the smart home.
pub(crate) type Parts = BTreeMap<String, Part>;

/// The one thing here that a name there stands for. A group can be a lamp here or several, and then it is none of them.
pub(crate) fn device<'a>(one: &Meaning, parts: &'a Parts) -> Option<&'a Part> {
    let keys = || one.part.iter().chain(&one.parts);
    let mut here = keys().filter_map(|key| parts.get(key));
    let first = here.next()?;
    // The third bulb of a lamp may not have connected yet.
    let is_all = first.is_appliance || keys().all(|key| parts.contains_key(key));
    (is_all && here.all(|other| other.id == first.id)).then_some(first)
}

/// How people called it there, which is the first thing that it says about itself.
fn called(one: &Meaning) -> &str {
    one.what.split_once('“').and_then(|(_, rest)| Some(rest.split_once('”')?.0)).unwrap_or(&one.name)
}

/// What is missing if the hub doesn't have it: the device “Hall sensor” rather than its “Occupancy”.
pub(crate) fn missing(one: &Meaning) -> &str {
    let device = one.what.split_once("the device “").and_then(|(_, rest)| rest.split_once('”'));
    device.map_or_else(|| called(one), |(name, _)| name)
}

impl Row {
    /// The devices of it that the hub hasn't heard yet.
    fn waits_for(&self, parts: &Parts) -> Vec<String> {
        let all = self.means.0.iter().flat_map(|one| one.part.iter().chain(&one.parts));
        let unknown = all.filter(|part| !parts.contains_key(*part));
        // It has one part with this number until then.
        let name = |part: &String| Some(parts.get(&format!("{}/0", part.split_once('/')?.0))?.name.clone());
        let mut names: Vec<String> = unknown.filter_map(name).collect();
        names.sort();
        names.dedup();
        names
    }

    /// What the hub makes of an automation itself, or why it can't.
    fn written(&self, parts: &Parts, here: &InCode, home: &Home) -> Option<Result<Written, String>> {
        if self.kind.0 != OldKind::Automation {
            return None;
        }
        let path = |key: &String| match parts.get(key)? {
            part if part.is_appliance => here.parts.get(&Appliance::key(part.id)),
            _ => here.parts.get(key),
        };
        let name = |one: &Meaning| {
            let mut things: Vec<String> = Vec::new();
            for key in one.part.iter().chain(&one.parts) {
                let path = path(key)?;
                // Several bulbs can be one lamp here.
                if !things.contains(path) {
                    things.push(path.clone());
                }
            }
            Some(Name { name: one.name.clone(), called: called(one).into(), things })
        };
        let names: Vec<Name> = self.means.0.iter().filter_map(name).collect();
        Some(rewrite(&self.code, &names, home).map_err(|what| {
            tracing::debug!(%what, "The hub can't write an automation from Home Assistant itself");
            match &what {
                Unknown::Device(name) => match self.means.0.iter().find(|one| one.name == *name) {
                    Some(one) => Unknown::Device(missing(one).into()).words(),
                    None => what.words(),
                },
                _ => what.words(),
            }
        }))
    }

    /// The same for a scene.
    fn scene(&self, parts: &Parts, all: &[Device]) -> Option<Result<SetScene, String>> {
        let is_scene = self.kind.0 == OldKind::Scene;
        is_scene.then(|| {
            scene(&self.name, &self.code, &self.means.0, parts, all).map_err(|what| {
                tracing::debug!(%what, "The hub can't set up a scene from Home Assistant itself");
                match what {
                    Unknown::Action(device) => format!("A scene can't set “{device}” like this"),
                    what => what.words(),
                }
            })
        })
    }

    /// What a thermostat was made of, if all of it is here.
    fn heating(&self, parts: &Parts) -> Option<SetRoomHeating> {
        let code: Value = serde_json::from_str(&self.code).ok().filter(|_| self.kind.0 == OldKind::Thermostat)?;
        let options = &code["options"];
        if code["platform"] != "generic_thermostat" {
            return None;
        }
        let device = |name: &Value| {
            let one = self.means.0.iter().find(|one| *name == *one.name)?;
            device(one, parts).map(|part| part.id)
        };
        // Nobody heats a room to 45 °C.
        let celsius = |target: f64| if target > 45. { (target - 32.) / 1.8 } else { target };
        let target = code["target"].as_f64().map(|target| (celsius(target) * 2.).round() / 2.);
        // Home Assistant calls it a heater there, too, when it cools.
        let (heater, cools) = (device(&options["heater"])?, options["ac_mode"] == true);
        Some(SetRoomHeating {
            sensors: vec![device(&options["target_sensor"])?],
            heaters: if cools { vec![] } else { vec![heater] },
            coolers: if cools { vec![heater] } else { vec![] },
            target: target.filter(|target| TARGETS.contains(target)),
            ..SetRoomHeating::default()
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
        let is_known = |one: &Meaning| one.part.is_some() || !one.parts.is_empty();
        let parts = match rows.iter().flat_map(|row| &row.means.0).any(is_known) {
            true => self.parts().await?,
            false => Parts::new(),
        };
        let here = self.in_code(&parts).await;
        let home = Home::read(&here.types);
        let devices = match rows.iter().any(|row| row.kind.0 == OldKind::Scene) {
            true => self.0.plugins.devices().await?,
            false => Vec::new(),
        };
        let shown = |row: Row| {
            let (heating, waits_for) = (row.heating(&parts), row.waits_for(&parts));
            let written = row.written(&parts, &here, &home).map(|written| written.map(|written| written.about));
            let scene = || row.scene(&parts, &devices).map(|scene| scene.map(|scene| sets(&scene, &devices)));
            let (does, unknown) = match written.or_else(scene) {
                Some(Ok(does)) => (Some(does), None),
                Some(Err(why)) => (None, Some(why)),
                None => (None, None),
            };
            WaitingAutomation {
                id: row.id,
                name: row.name,
                kind: row.kind.0,
                is_on: row.is_on,
                heating,
                does,
                unknown,
                waits_for,
            }
        };
        Ok(rows.into_iter().map(shown).collect())
    }

    /// The names in code, if there is something to name and the smart home runs.
    async fn in_code(&self, parts: &Parts) -> InCode {
        if parts.is_empty() {
            return InCode::default();
        }
        self.0.plugins.ask_smart_home(&Ask::InCode).await.unwrap_or_default()
    }

    /// Makes one of them an automation of this home, without the assistant.
    pub async fn set_up(&self, who: &Who, id: Uuid) -> Result<Automation> {
        let row = self.old_rows().await?.into_iter().find(|row| row.id == id).ok_or(RulesError::NotFound)?;
        let parts = self.parts().await?;
        let refused = |why: Option<String>| {
            let why = why.map(|why| format!(" {why}.")).unwrap_or_default();
            Err(RulesError::Refused(format!("The assistant has to set up “{}”.{why}", row.name)))
        };
        if let Some(scene) = row.scene(&parts, &self.0.plugins.devices().await?) {
            let scene = match scene {
                Ok(scene) => scene,
                Err(why) => return refused(Some(why)),
            };
            let made = self.set_scene(who, None, scene).await?.automation;
            self.is_done(who, id, Some(made)).await?;
            return Ok(self.look(who, made).await?.automation);
        }
        let here = self.in_code(&parts).await;
        let written = match row.written(&parts, &here, &Home::read(&here.types)) {
            Some(Ok(written)) => written,
            why => return refused(why.and_then(Result::err)),
        };
        let save = SaveAutomation {
            name: Some(row.name),
            about: Some(written.about),
            code: Some(written.code),
            is_on: Some(row.is_on),
            audience: Some(Audience::Home),
            why: "Set up from Home Assistant".into(),
            ..SaveAutomation::default()
        };
        let Saved { automation, checked, .. } = self.save_as(who, save, true).await?;
        let Some(automation) = automation else {
            let why = checked.mistakes.into_iter().next().map(|mistake| mistake.words).unwrap_or_default();
            return Err(RulesError::Refused(why));
        };
        self.is_done(who, id, Some(automation.id)).await?;
        Ok(automation)
    }

    async fn parts(&self) -> Result<Parts> {
        let there = self.0.plugins.devices().await?;
        let there: BTreeMap<Uuid, Option<Uuid>> = there.iter().map(|one| (one.id, one.part_of)).collect();
        let known = self.0.plugins.devices_by_key().await?;
        let part = |(key, (id, name)): (String, (Uuid, String))| {
            let whole = there.get(&id)?;
            Some((key, Part { name, id: whole.unwrap_or(id), is_appliance: whole.is_some() }))
        };
        Ok(known.into_iter().filter_map(part).collect())
    }

    /// Those thermostats are done whose heaters an automation here controls now.
    pub(crate) async fn heats_now(&self, who: &Who, now: &SetRoomHeating, automation: Uuid) -> Result<()> {
        for waiting in self.waiting(who).await? {
            let is_it = |old: &SetRoomHeating| {
                old.heaters.iter().all(|it| now.heaters.contains(it))
                    && old.coolers.iter().all(|it| now.coolers.contains(it))
            };
            if waiting.heating.as_ref().is_some_and(is_it) {
                self.is_done(who, waiting.id, Some(automation)).await?;
            }
        }
        Ok(())
    }

    /// One of them with its code, by its name or id, and the code that the hub would write for it.
    pub async fn waiting_one(&self, who: &Who, name: &str) -> Result<Option<(Uuid, OldAutomation, Option<String>)>> {
        if who.is_child {
            return Ok(None);
        }
        let is_it = |row: &Row| row.id.to_string() == name || row.name.to_lowercase() == name.to_lowercase();
        let Some(row) = self.old_rows().await?.into_iter().find(is_it) else { return Ok(None) };
        let parts = self.parts().await?;
        let here = self.in_code(&parts).await;
        let written = row.written(&parts, &here, &Home::read(&here.types));
        let code = written.and_then(Result::ok).map(|written| written.code);
        let (kind, mut means) = (row.kind.0, row.means.0);
        // Whoever writes it anew needs the names here.
        for one in &mut means {
            let name = match device(one, &parts) {
                Some(part) if part.is_appliance => here.parts.get(&Appliance::key(part.id)),
                _ => one.part.as_ref().and_then(|part| here.parts.get(part)),
            };
            if let Some(name) = name {
                one.what += &format!(". Here it's `{name}` from \"devices\"");
            }
        }
        let old = OldAutomation { key: row.key, name: row.name, kind, is_on: row.is_on, code: row.code, means };
        Ok(Some((row.id, old, code)))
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

    /// Nobody has to hear again of those that are set up here or dismissed.
    pub(crate) async fn without_done(&self, all: &mut Vec<OldAutomation>) -> Result<()> {
        let query = "select key from house_old_automations where done_at is not null";
        let done: Vec<String> = sqlx::query_scalar(query).fetch_all(&mut *self.0.family.connection().await?).await?;
        all.retain(|one| !done.contains(&one.key));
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
        let part = |key: &str, id, name: &str| (key.to_owned(), Part { name: name.into(), id, is_appliance: false });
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
        let setup = |target| {
            let (sensors, heaters) = (vec![sensor], vec![heater]);
            Some(SetRoomHeating { sensors, heaters, target, ..SetRoomHeating::default() })
        };
        assert_eq!(of(usual.clone(), json!(18.5)), setup(Some(18.5)));
        assert_eq!(of(usual.clone(), json!(68)), setup(Some(20.)), "in °F");
        assert_eq!(of(usual, json!(35)), setup(None), "too warm for a room");
        assert_eq!(of(json!({ "heater": "fan.a", "target_sensor": "sensor.air" }), json!(20)), None, "not here");
        let cools = json!({ "heater": "switch.heater", "target_sensor": "sensor.air", "ac_mode": true });
        let cooled = SetRoomHeating { heaters: vec![], coolers: vec![heater], ..setup(Some(24.)).unwrap() };
        assert_eq!(of(cools, json!(24)), Some(cooled));
    }

    #[test]
    fn it_names_the_device_that_is_missing() {
        let of = |what: &str| {
            let one = Meaning { name: "sensor.a".into(), what: what.into(), ..Meaning::default() };
            (called(&one).to_owned(), missing(&one).to_owned())
        };
        let both = |one: &str, other: &str| (one.to_owned(), other.to_owned());
        assert_eq!(of("“Occupancy” of the device “Hall”, from Matter"), both("Occupancy", "Hall"));
        assert_eq!(of("the device “Lamp”, from Zigbee"), both("Lamp", "Lamp"));
        assert_eq!(of("“Upstairs”, a group"), both("Upstairs", "Upstairs"));
        assert_eq!(of(""), both("sensor.a", "sensor.a"));
    }

    #[test]
    fn a_group_is_one_lamp_or_none() {
        let (lamp, bulb) = (Uuid::now_v7(), Uuid::now_v7());
        let part = |id, is_appliance| Part { name: "Bulb".into(), id, is_appliance };
        let of = |all: &[(&str, Part)], keys: &[&str]| {
            let parts = all.iter().map(|(key, part)| ((*key).to_owned(), part.clone())).collect();
            let parts_there = keys.iter().map(|&key| key.to_owned()).collect();
            device(&Meaning { parts: parts_there, ..Meaning::default() }, &parts).map(|part| part.id)
        };
        let both = [("one/1", part(lamp, true)), ("two/1", part(lamp, true))];
        assert_eq!(of(&both, &["one/1", "two/1"]), Some(lamp));
        assert_eq!(of(&both, &["one/1", "two/1", "three/1"]), Some(lamp), "a bulb that hasn't connected yet");
        let apart = [("one/1", part(lamp, true)), ("two/1", part(bulb, false))];
        assert_eq!(of(&apart, &["one/1", "two/1"]), None);
        assert_eq!(of(&apart, &["two/1", "three/1"]), None, "nobody knows yet what the other one belongs to");
        assert_eq!(of(&apart, &[]), None);
    }
}
